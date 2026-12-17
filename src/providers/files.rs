use crate::config::{Config, expand_tilde};
use crate::model::{ActionSpec, ExecOutcome, IconSource, MediaKind, PreviewContent, SearchItem};
use crate::util::{open_url, spawn_in_terminal};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn query_files(raw: &str, explicit_mode: bool, cfg: &Config) -> Vec<SearchItem> {
    let trimmed = raw.trim();
    let (base_dir, pattern, max_res) = if let Some(rest) = trimmed.strip_prefix("~/") {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let full = home.join(rest);
        if full.is_dir() {
            (full, String::new(), 35)
        } else {
            let parent = full.parent().map(PathBuf::from).unwrap_or(home);
            let pat = full
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            (parent, pat, 35)
        }
    } else if trimmed.starts_with('/') {
        let full = PathBuf::from(trimmed);
        if full.is_dir() {
            (full, String::new(), 35)
        } else {
            let parent = full
                .parent()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/"));
            let pat = full
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            (parent, pat, 35)
        }
    } else if explicit_mode {
        let base = if cfg.behavior.fd_search_dir == "~" {
            dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
        } else {
            expand_tilde(&cfg.behavior.fd_search_dir)
        };
        let pat = trimmed.strip_prefix("f ").unwrap_or(trimmed).trim().to_string();
        (base, pat, 35)
    } else if cfg.behavior.enable_files_in_unified && trimmed.chars().count() >= 2 {
        let base = if cfg.behavior.fd_search_dir == "~" {
            dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
        } else {
            expand_tilde(&cfg.behavior.fd_search_dir)
        };
        (base, trimmed.to_string(), cfg.behavior.fd_max_results_unified.max(1))
    } else {
        return Vec::new();
    };

    let mut cmd = Command::new("fd");
    cmd.args(["--max-results", &max_res.to_string(), "--ignore-case"]);
    if explicit_mode {
        cmd.arg("--hidden");
    } else if !cfg.behavior.unified_include_dirs {
        cmd.args(["--type", "f"]);
    }
    for ex in &cfg.behavior.fd_exclude {
        cmd.args(["--exclude", ex]);
    }
    if pattern.is_empty() {
        cmd.args(["--max-depth", "1", "."]);
    } else {
        cmd.args(["--fixed-strings", &pattern]);
    }
    cmd.arg(&base_dir);

    let Ok(out) = cmd.output() else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }

    let base_score = if explicit_mode { 900 } else { 115 };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .enumerate()
        .map(|(idx, line)| path_to_item(line.trim(), base_score - idx as i64))
        .collect()
}

pub fn path_to_item(path_str: &str, score: i64) -> SearchItem {
    let expanded = expand_tilde(path_str);
    let p = PathBuf::from(path_str);
    let name = p
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| path_str.to_string());

    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_img = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp");
    let is_pdf = ext == "pdf";
    let is_video = matches!(
        ext.as_str(),
        "mp4" | "mkv" | "webm" | "avi" | "mov" | "m4v" | "flv" | "wmv" | "ts"
    );
    let is_dir_hint = path_str.ends_with('/') || expanded.is_dir();

    let icon = if is_dir_hint {
        IconSource::ThemeName("folder".into())
    } else if is_img {
        IconSource::FilePath(path_str.to_string())
    } else if is_pdf {
        IconSource::ThemeName("application-pdf".into())
    } else if is_video {
        IconSource::ThemeName("video-x-generic".into())
    } else {
        IconSource::ThemeName("text-x-generic".into())
    };

    SearchItem {
        id: format!("file:{path_str}"),
        provider_id: "files",
        badge: if is_dir_hint {
            "DIR"
        } else if is_pdf {
            "PDF"
        } else if is_video {
            "VIDEO"
        } else {
            "FILE"
        },
        title: name,
        subtitle: path_str.to_string(),
        icon,
        copy_value: Some(path_str.to_string()),
        payload: path_str.to_string(),
        score,
        preview: PreviewContent::LazyFile(path_str.to_string()),
        actions: vec![
            ActionSpec {
                id: "open".into(),
                label: "Open".into(),
                shortcut: "Enter".into(),
                closes_launcher: true,
            },
            ActionSpec {
                id: "terminal".into(),
                label: "Open Dir in Terminal".into(),
                shortcut: "Shift+Enter".into(),
                closes_launcher: true,
            },
            ActionSpec {
                id: "folder".into(),
                label: "Open Folder".into(),
                shortcut: "Alt+O".into(),
                closes_launcher: true,
            },
            ActionSpec {
                id: "vscode".into(),
                label: if is_dir_hint {
                    "Open in VS Code".into()
                } else {
                    "Open Folder in VS Code".into()
                },
                shortcut: "Alt+V".into(),
                closes_launcher: true,
            },
            ActionSpec {
                id: "copy".into(),
                label: "Copy Path".into(),
                shortcut: "Ctrl+C".into(),
                closes_launcher: true,
            },
        ],
    }
}

/// Resolves rich preview content lazily for only the single currently selected file.
pub fn resolve_file_preview(path_str: &str) -> PreviewContent {
    let p = expand_tilde(path_str);
    let resolved_str = p.to_string_lossy().to_string();
    let is_dir = p.is_dir();

    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_img = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp");
    let is_pdf = ext == "pdf";
    let is_video = matches!(
        ext.as_str(),
        "mp4" | "mkv" | "webm" | "avi" | "mov" | "m4v" | "flv" | "wmv" | "ts"
    );

    if is_img {
        if p.is_file() {
            PreviewContent::Image { path: resolved_str }
        } else {
            PreviewContent::None
        }
    } else if is_pdf {
        if p.is_file() {
            PreviewContent::FileMedia {
                path: resolved_str,
                kind: MediaKind::Pdf,
            }
        } else {
            PreviewContent::None
        }
    } else if is_video {
        if p.is_file() {
            PreviewContent::FileMedia {
                path: resolved_str,
                kind: MediaKind::Video,
            }
        } else {
            PreviewContent::None
        }
    } else if !is_dir {
        if let Some(snippet) = read_text_preview(&p) {
            PreviewContent::Text {
                heading: String::new(),
                body: snippet,
                meta: Vec::new(),
            }
        } else {
            PreviewContent::None
        }
    } else if let Some(dir_body) = list_dir_preview(&p) {
        PreviewContent::Text {
            heading: String::new(),
            body: dir_body,
            meta: Vec::new(),
        }
    } else {
        PreviewContent::None
    }
}

fn read_text_preview(p: &Path) -> Option<String> {
    let mut f = fs::File::open(p).ok()?;
    let mut buf = [0u8; 2048];
    let n = f.read(&mut buf).ok()?;
    if n == 0 || buf[..n].contains(&0) {
        return None;
    }
    let text = std::str::from_utf8(&buf[..n]).ok()?;
    let lines: Vec<&str> = text.lines().take(24).collect();
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

fn list_dir_preview(p: &Path) -> Option<String> {
    let entries = fs::read_dir(p).ok()?;
    let mut names: Vec<String> = entries
        .flatten()
        .take(22)
        .map(|e| {
            let mut n = e.file_name().to_string_lossy().to_string();
            if e.path().is_dir() {
                n.push('/');
            }
            n
        })
        .collect();
    names.sort();
    if names.is_empty() {
        None
    } else {
        Some(names.join("\n"))
    }
}

pub fn execute_file(
    payload: &str,
    action: &str,
    terminal: &str,
    vscode_binary: &str,
) -> Result<ExecOutcome, String> {
    let p = expand_tilde(payload);
    let resolved = p.to_string_lossy().to_string();
    if action == "copy" {
        return Ok(ExecOutcome::CopyText(resolved));
    }
    if action == "vscode" {
        let dir = if p.is_dir() {
            p.clone()
        } else {
            p.parent().map(PathBuf::from).unwrap_or_else(|| p.clone())
        };
        let (bin, _) = crate::providers::vscode::resolve_vscode_target(vscode_binary);
        let cmd = format!("{bin} '{}'", dir.to_string_lossy().replace('\'', "'\\''"));
        crate::util::spawn_detached_shell(&cmd)?;
        return Ok(ExecOutcome::Close);
    }
    if action == "folder" {
        let dir = if p.is_dir() {
            p.clone()
        } else {
            p.parent().map(PathBuf::from).unwrap_or_else(|| p.clone())
        };
        let spawned = if p.is_dir() {
            Command::new("dolphin")
                .arg(&dir)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .is_ok()
        } else {
            Command::new("dolphin")
                .args(["--select"])
                .arg(&p)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .is_ok()
        };
        if !spawned {
            open_url(&dir.to_string_lossy())?;
        }
        return Ok(ExecOutcome::Close);
    }
    if action == "terminal" {
        let dir = if p.is_dir() {
            p
        } else {
            p.parent().map(PathBuf::from).unwrap_or(p)
        };
        let cmd = format!("cd '{}' && exec $SHELL", dir.to_string_lossy().replace('\'', "'\\''"));
        spawn_in_terminal(terminal, &cmd, false)?;
        return Ok(ExecOutcome::Close);
    }
    open_url(&resolved)?;
    Ok(ExecOutcome::Close)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_actions_include_open_folder_and_binary_hides_preview() {
        let item = path_to_item("/bin/ls", 100);
        assert!(item.actions.iter().any(|a| a.id == "folder"));
        let file_vscode = item.actions.iter().find(|a| a.id == "vscode").expect("file vscode action");
        assert_eq!(file_vscode.label, "Open Folder in VS Code");

        let dir_item = path_to_item("/tmp", 100);
        assert_eq!(dir_item.badge, "DIR");
        let dir_vscode = dir_item.actions.iter().find(|a| a.id == "vscode").expect("dir vscode action");
        assert_eq!(dir_vscode.label, "Open in VS Code");

        // Non-text binary ELF file has no preview
        let prev = resolve_file_preview("/bin/ls");
        assert!(matches!(prev, PreviewContent::None));

        // Plain text file has heading-free, meta-free preview
        let txt_prev = resolve_file_preview("/etc/hosts");
        match txt_prev {
            PreviewContent::Text { heading, body, meta } => {
                assert!(heading.is_empty());
                assert!(!body.is_empty());
                assert!(meta.is_empty());
            }
            _ => panic!("expected text preview for /etc/hosts"),
        }
    }
}

use crate::config::{Config, expand_tilde};
use crate::model::{ActionSpec, ExecOutcome, IconSource, MediaKind, PreviewContent, SearchItem};
use crate::util::{open_url, spawn_in_terminal};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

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
    let is_dir_hint = path_str.ends_with('/') || (ext.is_empty() && p.is_dir());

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
    let p = PathBuf::from(path_str);
    let is_dir = p.is_dir();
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

    let size_str = fs::metadata(&p)
        .map(|m| {
            if is_dir {
                "Directory".to_string()
            } else if m.len() < 1024 {
                format!("{} B", m.len())
            } else if m.len() < 1024 * 1024 {
                format!("{:.1} KiB", m.len() as f64 / 1024.0)
            } else if m.len() < 1024 * 1024 * 1024 {
                format!("{:.1} MiB", m.len() as f64 / (1024.0 * 1024.0))
            } else {
                format!("{:.2} GiB", m.len() as f64 / (1024.0 * 1024.0 * 1024.0))
            }
        })
        .unwrap_or_else(|_| String::new());

    let meta = vec![
        (
            "Type".into(),
            if is_dir {
                "Folder".into()
            } else if is_pdf {
                "PDF Document".into()
            } else if is_video {
                format!("{} Video", ext.to_ascii_uppercase())
            } else if ext.is_empty() {
                "File".into()
            } else {
                format!("{} File", ext.to_ascii_uppercase())
            },
        ),
        ("Size".into(), size_str),
        ("Path".into(), path_str.to_string()),
    ];

    if is_img {
        PreviewContent::Image {
            path: path_str.to_string(),
            heading: name,
            meta,
        }
    } else if is_pdf {
        PreviewContent::FileMedia {
            path: path_str.to_string(),
            kind: MediaKind::Pdf,
            heading: name,
            meta,
        }
    } else if is_video {
        PreviewContent::FileMedia {
            path: path_str.to_string(),
            kind: MediaKind::Video,
            heading: name,
            meta,
        }
    } else if !is_dir {
        if let Some(snippet) = read_text_preview(&p) {
            PreviewContent::Text {
                heading: name,
                body: snippet,
                meta,
            }
        } else {
            PreviewContent::Text {
                heading: name,
                body: path_str.to_string(),
                meta,
            }
        }
    } else {
        let dir_body = list_dir_preview(&p);
        PreviewContent::Text {
            heading: name,
            body: dir_body,
            meta,
        }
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
    let lines: Vec<&str> = text.lines().take(20).collect();
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

fn list_dir_preview(p: &Path) -> String {
    let Ok(entries) = fs::read_dir(p) else {
        return p.to_string_lossy().to_string();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .take(18)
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
        "(empty directory)".to_string()
    } else {
        names.join("\n")
    }
}

pub fn execute_file(payload: &str, action: &str, terminal: &str) -> Result<ExecOutcome, String> {
    if action == "copy" {
        return Ok(ExecOutcome::CopyText(payload.to_string()));
    }
    if action == "terminal" {
        let p = PathBuf::from(payload);
        let dir = if p.is_dir() {
            p
        } else {
            p.parent().map(PathBuf::from).unwrap_or(p)
        };
        let cmd = format!("cd '{}' && exec $SHELL", dir.to_string_lossy().replace('\'', "'\\''"));
        spawn_in_terminal(terminal, &cmd, false)?;
        return Ok(ExecOutcome::Close);
    }
    open_url(payload)?;
    Ok(ExecOutcome::Close)
}

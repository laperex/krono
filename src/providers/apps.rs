use crate::model::{ActionSpec, ExecOutcome, IconSource, PreviewContent, SearchItem};
use crate::util::spawn_detached_shell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct DesktopApp {
    pub id: String,
    pub name: String,
    pub generic_name: String,
    pub comment: String,
    pub exec: String,
    pub exec_bin: String,
    pub icon: String,
    pub keywords: String,
    pub wm_class: String,
    pub terminal: bool,
    pub desktop_path: String,
}

#[derive(Debug, Default)]
pub struct AppIndex {
    pub apps: Vec<DesktopApp>,
    pub wm_icon_map: HashMap<String, String>,
}

impl AppIndex {
    pub fn load() -> Self {
        let mut dirs_to_scan: Vec<PathBuf> = Vec::new();
        if let Some(data_local) = dirs::data_local_dir() {
            dirs_to_scan.push(data_local.join("applications"));
            dirs_to_scan.push(data_local.join("flatpak/exports/share/applications"));
        }
        dirs_to_scan.push(PathBuf::from("/usr/local/share/applications"));
        dirs_to_scan.push(PathBuf::from("/usr/share/applications"));
        dirs_to_scan.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));

        let mut seen_ids = HashSet::new();
        let mut apps = Vec::new();
        let mut wm_icon_map = HashMap::new();

        for dir in dirs_to_scan {
            if !dir.is_dir() {
                continue;
            }
            collect_desktop_files(&dir, &dir, &mut seen_ids, &mut apps, &mut wm_icon_map);
        }

        apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Self { apps, wm_icon_map }
    }

    pub fn icon_for_app_id(&self, app_id: &str) -> Option<String> {
        let key = app_id.trim().to_ascii_lowercase();
        if key.is_empty() {
            return None;
        }
        if let Some(icon) = self.wm_icon_map.get(&key) {
            return Some(icon.clone());
        }
        let short = key.rsplit('.').next().unwrap_or(&key);
        if let Some(icon) = self.wm_icon_map.get(short) {
            return Some(icon.clone());
        }
        None
    }
}

fn collect_desktop_files(
    root: &Path,
    dir: &Path,
    seen_ids: &mut HashSet<String>,
    apps: &mut Vec<DesktopApp>,
    wm_icon_map: &mut HashMap<String, String>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_desktop_files(root, &path, seen_ids, apps, wm_icon_map);
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('/', "-");
        if !seen_ids.insert(rel.clone()) {
            continue;
        }
        if let Some(app) = parse_desktop_file(&path, &rel) {
            if !app.icon.is_empty() {
                let stem = rel.trim_end_matches(".desktop").to_ascii_lowercase();
                wm_icon_map.entry(stem.clone()).or_insert_with(|| app.icon.clone());
                if let Some(short) = stem.rsplit('.').next() {
                    wm_icon_map
                        .entry(short.to_string())
                        .or_insert_with(|| app.icon.clone());
                }
                if !app.wm_class.is_empty() {
                    wm_icon_map
                        .entry(app.wm_class.to_ascii_lowercase())
                        .or_insert_with(|| app.icon.clone());
                }
                wm_icon_map
                    .entry(app.name.to_ascii_lowercase())
                    .or_insert_with(|| app.icon.clone());
            }
            apps.push(app);
        }
    }
}

pub fn parse_desktop_file(path: &Path, id: &str) -> Option<DesktopApp> {
    let content = fs::read_to_string(path).ok()?;
    let mut in_entry = false;
    let mut name = String::new();
    let mut generic_name = String::new();
    let mut comment = String::new();
    let mut exec = String::new();
    let mut icon = String::new();
    let mut keywords = String::new();
    let mut wm_class = String::new();
    let mut no_display = false;
    let mut hidden = false;
    let mut terminal = false;
    let mut entry_type = String::new();

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            if in_entry {
                break; // Only parse [Desktop Entry]
            }
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "Type" => entry_type = val.to_string(),
            "Name" => name = val.to_string(),
            "GenericName" => generic_name = val.to_string(),
            "Comment" => comment = val.to_string(),
            "Exec" => exec = val.to_string(),
            "Icon" => icon = val.to_string(),
            "Keywords" => keywords = val.to_string(),
            "StartupWMClass" => wm_class = val.to_string(),
            "NoDisplay" => no_display = val.eq_ignore_ascii_case("true"),
            "Hidden" => hidden = val.eq_ignore_ascii_case("true"),
            "Terminal" => terminal = val.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }

    if entry_type != "Application" || no_display || hidden || name.is_empty() || exec.is_empty() {
        return None;
    }

    let cleaned_exec = strip_field_codes(&exec);
    let exec_bin = extract_exec_commands(&cleaned_exec);

    Some(DesktopApp {
        id: id.to_string(),
        name,
        generic_name,
        comment,
        exec: cleaned_exec,
        exec_bin,
        icon,
        keywords,
        wm_class,
        terminal,
        desktop_path: path.to_string_lossy().to_string(),
    })
}

/// Extracts executable binary basename(s) from a desktop `Exec=` line without env vars or directory paths.
pub fn extract_exec_commands(exec: &str) -> String {
    let tokens = split_shell_words(exec);
    let mut bins: Vec<String> = Vec::new();
    let mut idx = 0usize;

    // Skip leading VAR=value assignments and wrapper commands
    while idx < tokens.len() {
        let t = &tokens[idx];
        if let Some((k, _)) = t.split_once('=') {
            if !k.is_empty()
                && k.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                idx += 1;
                continue;
            }
        }
        let base = Path::new(t)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(t.as_str());
        if matches!(base, "env" | "nohup" | "setsid" | "dbus-launch") {
            idx += 1;
            continue;
        }
        if !base.is_empty() {
            bins.push(base.to_string());
        }
        idx += 1;
        break;
    }

    // If wrapped in a terminal emulator, also pick the wrapped command basename (skip terminal flags & titles)
    if let Some(first) = bins.first().cloned() {
        if matches!(
            first.as_str(),
            "foot" | "alacritty" | "kitty" | "wezterm" | "ghostty" | "xterm" | "sh" | "bash"
        ) {
            let mut skip_next = false;
            for t in tokens.iter().skip(idx) {
                if skip_next {
                    skip_next = false;
                    continue;
                }
                if matches!(t.as_str(), "-T" | "--title" | "--class" | "-a" | "--app-id" | "-c" | "-o") {
                    skip_next = true;
                    continue;
                }
                if t.starts_with('-') || t.contains('=') {
                    continue;
                }
                let base = Path::new(t)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(t.as_str());
                if !base.is_empty() && base != first {
                    bins.push(base.to_string());
                }
            }
        }
    }

    bins.join(" ")
}

fn split_shell_words(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escape = false;

    for ch in input.chars() {
        if escape {
            cur.push(ch);
            escape = false;
            continue;
        }
        if ch == '\\' && quote != Some('\'') {
            escape = true;
            continue;
        }
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                cur.push(ch);
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch.is_whitespace() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn strip_field_codes(exec: &str) -> String {
    let mut out = String::with_capacity(exec.len());
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            if let Some(&next) = chars.peek() {
                if matches!(
                    next,
                    'f' | 'F' | 'u' | 'U' | 'd' | 'D' | 'n' | 'N' | 'i' | 'c' | 'k' | 'v' | 'm'
                ) {
                    chars.next();
                    continue;
                } else if next == '%' {
                    chars.next();
                    out.push('%');
                    continue;
                }
            }
        }
        out.push(c);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn app_to_item(app: &DesktopApp, score: i64) -> SearchItem {
    let icon = if app.icon.is_empty() {
        IconSource::ThemeName("application-x-executable".to_string())
    } else if app.icon.starts_with('/') {
        IconSource::FilePath(app.icon.clone())
    } else {
        IconSource::ThemeName(app.icon.clone())
    };

    let subtitle = if !app.comment.is_empty() {
        app.comment.clone()
    } else if !app.generic_name.is_empty() {
        app.generic_name.clone()
    } else {
        app.exec.clone()
    };

    let payload = serde_json::json!({
        "exec": app.exec,
        "terminal": app.terminal,
        "desktop": app.desktop_path,
    })
    .to_string();

    SearchItem {
        id: format!("app:{}", app.id),
        provider_id: "apps",
        badge: "APP",
        title: app.name.clone(),
        subtitle,
        icon,
        copy_value: Some(app.exec.clone()),
        payload,
        score,
        preview: PreviewContent::None,
        actions: vec![
            ActionSpec {
                id: "launch".into(),
                label: "Launch".into(),
                shortcut: "Enter".into(),
                closes_launcher: true,
            },
            ActionSpec {
                id: "copy_exec".into(),
                label: "Copy Command".into(),
                shortcut: "Ctrl+C".into(),
                closes_launcher: true,
            },
        ],
    }
}

pub fn execute_app(payload: &str, action: &str, terminal: &str) -> Result<ExecOutcome, String> {
    let v: serde_json::Value = serde_json::from_str(payload).unwrap_or_default();
    let exec = v.get("exec").and_then(|x| x.as_str()).unwrap_or(payload);
    let needs_term = v.get("terminal").and_then(|x| x.as_bool()).unwrap_or(false);

    if action == "copy_exec" {
        return Ok(ExecOutcome::CopyText(exec.to_string()));
    }

    if needs_term {
        crate::util::spawn_in_terminal(terminal, exec, false)?;
    } else {
        spawn_detached_shell(exec)?;
    }
    Ok(ExecOutcome::Close)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_codes_works() {
        assert_eq!(strip_field_codes("firefox %u"), "firefox");
        assert_eq!(strip_field_codes("code --new-window %F"), "code --new-window");
        assert_eq!(
            strip_field_codes("env FOO=100%% bar %f"),
            "env FOO=100% bar"
        );
        assert_eq!(
            extract_exec_commands(
                r#"CEFSHIM_PATCHES="/home/laperex/.local/share/cefshim.patch" spotify --uri=%u"#
            ),
            "spotify"
        );
        assert_eq!(
            extract_exec_commands(r#"foot -H -T "Legion GPU Switch: dGPU" legion-mux dgpu"#),
            "foot legion-mux dgpu"
        );
    }
}

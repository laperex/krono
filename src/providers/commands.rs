use crate::config::{Config, CustomCommand, expand_tilde, load_custom_commands};
use crate::model::{ActionSpec, ExecOutcome, IconSource, PreviewContent, SearchItem};
use crate::util::{spawn_detached_shell, spawn_in_terminal};
use std::collections::HashSet;
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct CommandEntry {
    pub id: String,
    pub name: String,
    pub description: String,
    pub exec: String,
    pub icon: String,
    pub keywords: String,
    pub terminal: bool,
    pub source: &'static str,
}

#[derive(Debug, Default)]
pub struct CommandIndex {
    pub user_commands: Vec<CommandEntry>,
    pub path_bins: Vec<String>,
}

impl CommandIndex {
    pub fn load(cfg: &Config) -> Self {
        let mut user_commands = Vec::new();
        let mut seen_names = HashSet::new();

        // 1. Custom entries from ~/.config/krono/commands.toml
        for c in load_custom_commands() {
            if seen_names.insert(c.name.to_ascii_lowercase()) {
                user_commands.push(from_custom(c));
            }
        }

        // 2. Auto-discovered executable scripts in ~/.local/bin/scripts, ~/.local/bin, etc.
        for raw_dir in &cfg.behavior.script_dirs {
            let dir = expand_tilde(raw_dir);
            if !dir.is_dir() {
                continue;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !is_executable_file(&path) {
                    continue;
                }
                let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if fname.starts_with('.') {
                    continue;
                }
                if !seen_names.insert(fname.to_ascii_lowercase()) {
                    continue;
                }
                let desc = extract_script_description(&path)
                    .unwrap_or_else(|| path.to_string_lossy().to_string());
                let icon = guess_script_icon(fname);
                user_commands.push(CommandEntry {
                    id: format!("script:{fname}"),
                    name: fname.to_string(),
                    description: desc,
                    exec: format!("'{}'", path.to_string_lossy().replace('\'', "'\\''")),
                    icon,
                    keywords: format!("script bin {fname}"),
                    terminal: false,
                    source: "script",
                });
            }
        }

        user_commands.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

        // 3. Index $PATH binaries for `> ` runner
        let mut path_bins = Vec::new();
        let mut seen_bins = HashSet::new();
        if let Ok(path_var) = env::var("PATH") {
            for pdir in env::split_paths(&path_var) {
                if let Ok(entries) = fs::read_dir(pdir) {
                    for entry in entries.flatten() {
                        let p = entry.path();
                        if is_executable_file(&p) {
                            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                                if seen_bins.insert(name.to_string()) {
                                    path_bins.push(name.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }
        path_bins.sort();

        Self {
            user_commands,
            path_bins,
        }
    }
}

fn from_custom(c: CustomCommand) -> CommandEntry {
    CommandEntry {
        id: format!("custom:{}", c.name),
        name: c.name,
        description: if c.description.is_empty() {
            c.exec.clone()
        } else {
            c.description
        },
        exec: c.exec,
        icon: c.icon.unwrap_or_else(|| "utilities-terminal".into()),
        keywords: c.keywords.join(" "),
        terminal: c.terminal,
        source: "command",
    }
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
}

fn extract_script_description(path: &Path) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    for line in content.lines().take(10) {
        let t = line.trim();
        if t.is_empty() || t.starts_with("#!") || t.starts_with("set -") {
            continue;
        }
        if let Some(comment) = t.strip_prefix('#') {
            let clean = comment.trim().trim_start_matches('-').trim();
            if !clean.is_empty() && !clean.starts_with("Copyright") {
                return Some(clean.to_string());
            }
        } else {
            break;
        }
    }
    None
}

fn guess_script_icon(name: &str) -> String {
    let low = name.to_ascii_lowercase();
    if low.contains("qr") {
        "qr-code".into()
    } else if low.contains("clip") {
        "edit-paste".into()
    } else if low.contains("screen") || low.contains("shot") {
        "camera-photo".into()
    } else if low.contains("power") || low.contains("lock") {
        "system-shutdown".into()
    } else if low.contains("wifi") || low.contains("net") || low.contains("bt") {
        "network-wireless".into()
    } else if low.contains("music") || low.contains("volume") || low.contains("player") {
        "multimedia-volume-control".into()
    } else if low.contains("theme") || low.contains("wall") {
        "preferences-desktop-theme".into()
    } else {
        "utilities-terminal".into()
    }
}

pub fn command_to_item(c: &CommandEntry, score: i64) -> SearchItem {
    let payload = serde_json::json!({
        "exec": c.exec,
        "terminal": c.terminal,
    })
    .to_string();

    SearchItem {
        id: c.id.clone(),
        provider_id: "commands",
        badge: if c.source == "script" { "SCRIPT" } else { "CMD" },
        title: c.name.clone(),
        subtitle: c.description.clone(),
        icon: if c.icon.starts_with('/') {
            IconSource::FilePath(c.icon.clone())
        } else {
            IconSource::ThemeName(c.icon.clone())
        },
        copy_value: Some(c.exec.clone()),
        payload,
        score,
        preview: PreviewContent::Text {
            heading: c.name.clone(),
            body: c.exec.clone(),
            meta: vec![
                ("Source".into(), c.source.into()),
                (
                    "Terminal".into(),
                    if c.terminal { "Yes (foot)" } else { "Background" }.into(),
                ),
            ],
        },
        actions: vec![
            ActionSpec {
                id: "run".into(),
                label: "Run".into(),
                shortcut: "Enter".into(),
                closes_launcher: true,
            },
            ActionSpec {
                id: "run_term".into(),
                label: "Run in Terminal".into(),
                shortcut: "Shift+Enter".into(),
                closes_launcher: true,
            },
            ActionSpec {
                id: "copy".into(),
                label: "Copy Command".into(),
                shortcut: "Ctrl+C".into(),
                closes_launcher: true,
            },
        ],
    }
}

pub fn shell_run_item(cmd: &str, score: i64) -> SearchItem {
    let payload = serde_json::json!({
        "exec": cmd,
        "terminal": false,
    })
    .to_string();

    SearchItem {
        id: format!("shell:{cmd}"),
        provider_id: "commands",
        badge: "SHELL",
        title: format!("Run: {cmd}"),
        subtitle: "Enter: Background  ·  Shift+Enter: Run in terminal".into(),
        icon: IconSource::Glyph("".into()),
        copy_value: Some(cmd.to_string()),
        payload,
        score,
        preview: PreviewContent::Text {
            heading: "Shell Execution".into(),
            body: cmd.to_string(),
            meta: vec![("Shell".into(), "/bin/sh -c".into())],
        },
        actions: vec![
            ActionSpec {
                id: "run".into(),
                label: "Run Detached".into(),
                shortcut: "Enter".into(),
                closes_launcher: true,
            },
            ActionSpec {
                id: "run_term".into(),
                label: "Run in Terminal (Hold)".into(),
                shortcut: "Shift+Enter".into(),
                closes_launcher: true,
            },
            ActionSpec {
                id: "copy".into(),
                label: "Copy Command".into(),
                shortcut: "Ctrl+C".into(),
                closes_launcher: true,
            },
        ],
    }
}

pub fn execute_command(payload: &str, action: &str, terminal: &str) -> Result<ExecOutcome, String> {
    let v: serde_json::Value = serde_json::from_str(payload).unwrap_or_default();
    let exec = v.get("exec").and_then(|x| x.as_str()).unwrap_or(payload);
    let default_term = v.get("terminal").and_then(|x| x.as_bool()).unwrap_or(false);

    if action == "copy" {
        return Ok(ExecOutcome::CopyText(exec.to_string()));
    }

    if action == "run_term" {
        spawn_in_terminal(terminal, exec, true)?;
    } else if default_term {
        spawn_in_terminal(terminal, exec, false)?;
    } else {
        spawn_detached_shell(exec)?;
    }
    Ok(ExecOutcome::Close)
}

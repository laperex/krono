use crate::model::{ActionSpec, ExecOutcome, IconSource, PreviewContent, SearchItem};
use crate::util::spawn_detached_shell;
use rusqlite::{Connection, OpenFlags};
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct VscodeWorkspace {
    pub name: String,
    pub path: String,
    pub binary: &'static str,
}

pub fn resolve_vscode_target(vscode_binary: &str) -> (&'static str, &'static str) {
    match vscode_binary.trim().to_ascii_lowercase().as_str() {
        "code" => ("code", "Code/User/globalStorage"),
        _ => ("code-insiders", "Code - Insiders/User/globalStorage"),
    }
}

fn vscode_storage_dirs(vscode_binary: &str) -> (&'static str, Vec<PathBuf>) {
    let (bin, rel_cfg) = resolve_vscode_target(vscode_binary);
    let mut dirs = Vec::new();
    if let Some(home) = dirs::home_dir() {
        let shared = if bin == "code" {
            ".vscode-shared/sharedStorage"
        } else {
            ".vscode-insiders-shared/sharedStorage"
        };
        dirs.push(home.join(shared));
    }
    if let Some(cfg) = dirs::config_dir() {
        dirs.push(cfg.join(rel_cfg));
    }
    (bin, dirs)
}

pub fn load_vscode_workspaces(vscode_binary: &str) -> Vec<VscodeWorkspace> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let (bin, dirs) = vscode_storage_dirs(vscode_binary);

    for dir in dirs {
        // 1. Modern VS Code stores recent paths in state.vscdb (ItemTable key: history.recentlyOpenedPathsList)
        let db = dir.join("state.vscdb");
        if db.is_file() {
            if let Ok(conn) = Connection::open_with_flags(
                &db,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            ) {
                if let Ok(raw) = conn.query_row::<String, _, _>(
                    "SELECT value FROM ItemTable WHERE key = 'history.recentlyOpenedPathsList'",
                    [],
                    |row| row.get(0),
                ) {
                    collect_from_json(&raw, bin, &mut seen, &mut out);
                }
            }
        }

        // 2. Fallback: storage.json
        let sj = dir.join("storage.json");
        if let Ok(raw) = fs::read_to_string(&sj) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(sub) = v.get("openedPathsList") {
                    collect_from_json(&sub.to_string(), bin, &mut seen, &mut out);
                }
            }
        }
    }

    out
}

fn collect_from_json(
    raw: &str,
    bin: &'static str,
    seen: &mut HashSet<String>,
    out: &mut Vec<VscodeWorkspace>,
) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) else {
        return;
    };
    let Some(entries) = v.get("entries").and_then(|e| e.as_array()) else {
        return;
    };
    for e in entries {
        let uri = e
            .get("folderUri")
            .or_else(|| e.get("fileUri"))
            .or_else(|| e.get("workspace").and_then(|w| w.get("configPath")))
            .and_then(|u| u.as_str());
        let Some(uri) = uri else {
            continue;
        };
        let path = uri.strip_prefix("file://").unwrap_or(uri).to_string();
        if path.is_empty() || !seen.insert(format!("{bin}:{path}")) {
            continue;
        }
        let name = PathBuf::from(&path)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| path.clone());
        out.push(VscodeWorkspace {
            name,
            path,
            binary: bin,
        });
    }
}

pub fn vscode_to_item(ws: &VscodeWorkspace, score: i64) -> SearchItem {
    let payload = serde_json::json!({
        "bin": ws.binary,
        "path": ws.path,
    })
    .to_string();

    SearchItem {
        id: format!("vscode:{}:{}", ws.binary, ws.path),
        provider_id: "vscode",
        badge: "CODE",
        title: ws.name.clone(),
        subtitle: format!("{} · {}", ws.binary, ws.path),
        icon: IconSource::ThemeName(if ws.binary == "code-insiders" {
            "vscode-insiders".into()
        } else {
            "visual-studio-code".into()
        }),
        copy_value: Some(ws.path.clone()),
        payload,
        score,
        preview: PreviewContent::None,
        actions: vec![
            ActionSpec {
                id: "open".into(),
                label: "Open Workspace".into(),
                shortcut: "Enter".into(),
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

pub fn execute_vscode(payload: &str, action: &str) -> Result<ExecOutcome, String> {
    let v: serde_json::Value = serde_json::from_str(payload).unwrap_or_default();
    let bin = v.get("bin").and_then(|x| x.as_str()).unwrap_or("code");
    let path = v.get("path").and_then(|x| x.as_str()).unwrap_or("");
    if action == "copy" {
        return Ok(ExecOutcome::CopyText(path.to_string()));
    }
    let cmd = format!("{bin} '{}'", path.replace('\'', "'\\''"));
    spawn_detached_shell(&cmd)?;
    Ok(ExecOutcome::Close)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vscode_target_switches_between_code_and_insiders() {
        assert_eq!(
            resolve_vscode_target("code-insiders"),
            ("code-insiders", "Code - Insiders/User/globalStorage")
        );
        assert_eq!(
            resolve_vscode_target("code"),
            ("code", "Code/User/globalStorage")
        );
        assert_eq!(crate::config::Config::default().vscode_binary, "code-insiders");
        let (bin, dirs) = vscode_storage_dirs("code-insiders");
        assert_eq!(bin, "code-insiders");
        assert!(dirs.iter().any(|d| d.ends_with(".vscode-insiders-shared/sharedStorage")));
        let item = vscode_to_item(
            &VscodeWorkspace {
                name: "krono".into(),
                path: "/home/laperex/Programming/krono".into(),
                binary: "code-insiders",
            },
            100,
        );
        assert_eq!(item.icon, IconSource::ThemeName("vscode-insiders".into()));
    }
}

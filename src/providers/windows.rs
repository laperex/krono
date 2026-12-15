use crate::model::{ActionSpec, ExecOutcome, IconSource, PreviewContent, SearchItem};
use crate::providers::apps::AppIndex;
use serde::Deserialize;
use std::collections::HashMap;
use std::env;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::process::Command;

#[derive(Debug, Clone)]
pub struct WindowEntry {
    pub backend: &'static str,
    pub id: String,
    pub title: String,
    pub app_id: String,
    pub workspace: String,
    pub is_focused: bool,
}

#[derive(Debug, Deserialize)]
struct NiriWorkspace {
    id: u64,
    idx: u64,
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct NiriWindow {
    id: u64,
    title: Option<String>,
    app_id: Option<String>,
    workspace_id: Option<u64>,
    is_focused: bool,
}

#[derive(Debug, Deserialize)]
struct HyprClient {
    address: String,
    title: String,
    class: String,
    workspace: HyprWs,
    #[serde(rename = "focusHistoryID")]
    focus_history_id: i64,
}

#[derive(Debug, Deserialize)]
struct HyprWs {
    name: String,
}

pub fn list_windows() -> Vec<WindowEntry> {
    if let Ok(sock) = env::var("NIRI_SOCKET") {
        if !sock.is_empty() {
            if let Some(wins) = list_niri_windows(&sock) {
                return wins;
            }
        }
    }

    if env::var("MANGO_INSTANCE_SIGNATURE")
        .map(|s| !s.is_empty())
        .unwrap_or(false)
    {
        if let Some(wins) = list_mango_windows() {
            return wins;
        }
    }

    if env::var("HYPRLAND_INSTANCE_SIGNATURE").is_ok() {
        if let Some(wins) = list_hypr_windows() {
            return wins;
        }
    }

    if is_kwin_active() {
        if let Some(wins) = list_kwin_windows() {
            return wins;
        }
    }

    Vec::new()
}

fn niri_rpc(sock_path: &str, request_json: &str) -> Option<serde_json::Value> {
    let mut stream = UnixStream::connect(sock_path).ok()?;
    stream.write_all(request_json.as_bytes()).ok()?;
    stream.write_all(b"\n").ok()?;
    stream.flush().ok()?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    serde_json::from_str::<serde_json::Value>(&line).ok()
}

fn list_niri_windows(sock_path: &str) -> Option<Vec<WindowEntry>> {
    let ws_resp = niri_rpc(sock_path, "\"Workspaces\"")?;
    let mut ws_names: HashMap<u64, String> = HashMap::new();
    if let Some(arr) = ws_resp
        .get("Ok")
        .and_then(|o| o.get("Workspaces"))
        .and_then(|w| w.as_array())
    {
        for item in arr {
            if let Ok(ws) = serde_json::from_value::<NiriWorkspace>(item.clone()) {
                let label = ws.name.unwrap_or_else(|| format!("WS {}", ws.idx));
                ws_names.insert(ws.id, label);
            }
        }
    }

    let win_resp = niri_rpc(sock_path, "\"Windows\"")?;
    let arr = win_resp
        .get("Ok")
        .and_then(|o| o.get("Windows"))
        .and_then(|w| w.as_array())?;

    let mut out = Vec::new();
    for item in arr {
        if let Ok(w) = serde_json::from_value::<NiriWindow>(item.clone()) {
            let ws_label = w
                .workspace_id
                .and_then(|id| ws_names.get(&id).cloned())
                .unwrap_or_else(|| "-".to_string());
            out.push(WindowEntry {
                backend: "niri",
                id: w.id.to_string(),
                title: w.title.unwrap_or_else(|| "(untitled)".to_string()),
                app_id: w.app_id.unwrap_or_default(),
                workspace: ws_label,
                is_focused: w.is_focused,
            });
        }
    }
    Some(out)
}

fn list_mango_windows() -> Option<Vec<WindowEntry>> {
    let out = Command::new("mmsg").args(["get", "all-clients"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let focus_out = Command::new("mmsg")
        .args(["get", "focusing-client"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string());
    parse_mango_windows(&String::from_utf8_lossy(&out.stdout), focus_out.as_deref())
}

fn json_id_string(v: &serde_json::Value) -> Option<String> {
    v.as_u64()
        .map(|n| n.to_string())
        .or_else(|| v.as_i64().map(|n| n.to_string()))
        .or_else(|| v.as_str().map(str::to_string))
}

fn format_mango_workspace(item: &serde_json::Value) -> String {
    if let Some(ws) = item.get("workspace").and_then(|v| v.as_str()) {
        if !ws.is_empty() {
            return ws.to_string();
        }
    }
    if let Some(tag) = item.get("tags").and_then(|v| v.as_u64()) {
        if tag > 0 {
            let idx = tag.trailing_zeros() + 1;
            return format!("Tag {idx}");
        }
    } else if let Some(arr) = item.get("tags").and_then(|v| v.as_array()) {
        let joined: Vec<String> = arr.iter().filter_map(json_id_string).collect();
        if !joined.is_empty() {
            return format!("Tag {}", joined.join(","));
        }
    }
    if let Some(mon) = item.get("monitor").and_then(|v| v.as_str()) {
        if !mon.is_empty() {
            return mon.to_string();
        }
    }
    "-".to_string()
}

pub fn parse_mango_windows(all_clients_json: &str, focusing_json: Option<&str>) -> Option<Vec<WindowEntry>> {
    let root: serde_json::Value = serde_json::from_str(all_clients_json).ok()?;
    let arr = root
        .as_array()
        .or_else(|| root.get("clients").and_then(|c| c.as_array()))?;

    let focused_id = focusing_json
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
        .and_then(|v| {
            v.get("id")
                .or_else(|| v.get("client").and_then(|c| c.get("id")))
                .and_then(json_id_string)
        });

    let mut out = Vec::new();
    for item in arr {
        let Some(id) = item.get("id").and_then(json_id_string) else {
            continue;
        };
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("(untitled)")
            .to_string();
        let app_id = item
            .get("appid")
            .or_else(|| item.get("app_id"))
            .or_else(|| item.get("class"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let is_focused = item
            .get("is_focused")
            .or_else(|| item.get("focused"))
            .and_then(|v| v.as_bool())
            .unwrap_or_else(|| focused_id.as_deref() == Some(id.as_str()));

        out.push(WindowEntry {
            backend: "mango",
            id,
            title,
            app_id,
            workspace: format_mango_workspace(item),
            is_focused,
        });
    }
    Some(out)
}

fn list_hypr_windows() -> Option<Vec<WindowEntry>> {
    let out = Command::new("hyprctl").args(["clients", "-j"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let clients: Vec<HyprClient> = serde_json::from_slice(&out.stdout).ok()?;
    Some(
        clients
            .into_iter()
            .map(|c| WindowEntry {
                backend: "hypr",
                id: c.address,
                title: c.title,
                app_id: c.class,
                workspace: c.workspace.name,
                is_focused: c.focus_history_id == 0,
            })
            .collect(),
    )
}

fn is_kwin_active() -> bool {
    env::var("XDG_CURRENT_DESKTOP")
        .map(|d| d.to_ascii_lowercase().contains("kde"))
        .unwrap_or(false)
        || Command::new("qdbus6")
            .args(["org.kde.KWin"])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
}

fn list_kwin_windows() -> Option<Vec<WindowEntry>> {
    // Try kdotool if present first (fast & clean)
    if let Ok(out) = Command::new("kdotool").args(["search", "."]).output() {
        if out.status.success() {
            let mut wins = Vec::new();
            for wid in String::from_utf8_lossy(&out.stdout).lines() {
                let wid = wid.trim();
                if wid.is_empty() {
                    continue;
                }
                let title = Command::new("kdotool")
                    .args(["getwindowname", wid])
                    .output()
                    .ok()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .unwrap_or_default();
                let cls = Command::new("kdotool")
                    .args(["getwindowclassname", wid])
                    .output()
                    .ok()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .unwrap_or_default();
                wins.push(WindowEntry {
                    backend: "kwin_kdotool",
                    id: wid.to_string(),
                    title: if title.is_empty() { cls.clone() } else { title },
                    app_id: cls,
                    workspace: "Plasma".to_string(),
                    is_focused: false,
                });
            }
            if !wins.is_empty() {
                return Some(wins);
            }
        }
    }

    // Fallback: KWin Scripting via qdbus6 / temp script + journalctl
    let script = r#"
for (const w of workspace.windowList()) {
    if (w.normalWindow || w.dialog) {
        const active = (workspace.activeWindow && workspace.activeWindow.internalId == w.internalId) ? "1" : "0";
        const desk = (w.desktops && w.desktops.length > 0) ? w.desktops[0].name : "All";
        print("KRONOWIN|" + w.internalId + "|" + active + "|" + desk + "|" + w.resourceClass + "|" + w.caption);
    }
}
"#;
    let tmp = env::temp_dir().join("krono-kwin-list.js");
    std::fs::write(&tmp, script).ok()?;
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();

    let load = Command::new("qdbus6")
        .args([
            "org.kde.KWin",
            "/Scripting",
            "org.kde.kwin.Scripting.loadScript",
            tmp.to_string_lossy().as_ref(),
            "krono_list",
        ])
        .output()
        .ok()?;
    if !load.status.success() {
        return None;
    }
    let script_id = String::from_utf8_lossy(&load.stdout).trim().to_string();
    let obj_path = format!("/Scripting/Script{script_id}");
    let _ = Command::new("qdbus6")
        .args(["org.kde.KWin", &obj_path, "org.kde.kwin.Script.run"])
        .output();
    let _ = Command::new("qdbus6")
        .args(["org.kde.KWin", &obj_path, "org.kde.kwin.Script.stop"])
        .output();
    let _ = Command::new("qdbus6")
        .args([
            "org.kde.KWin",
            "/Scripting",
            "org.kde.kwin.Scripting.unloadScript",
            "krono_list",
        ])
        .output();

    let logs = Command::new("journalctl")
        .args([
            "--user",
            "_COMM=kwin_wayland",
            "-o",
            "cat",
            "--since",
            &format!("@{since}"),
        ])
        .output()
        .ok()?;
    let mut out = Vec::new();
    for line in String::from_utf8_lossy(&logs.stdout).lines() {
        if let Some(rest) = line.split("KRONOWIN|").nth(1) {
            let parts: Vec<&str> = rest.splitn(5, '|').collect();
            if parts.len() == 5 {
                out.push(WindowEntry {
                    backend: "kwin_dbus",
                    id: parts[0].to_string(),
                    is_focused: parts[1] == "1",
                    workspace: parts[2].to_string(),
                    app_id: parts[3].to_string(),
                    title: parts[4].to_string(),
                });
            }
        }
    }
    Some(out)
}

pub fn window_to_item(w: &WindowEntry, apps: &AppIndex, score: i64) -> SearchItem {
    let icon_name = apps
        .icon_for_app_id(&w.app_id)
        .unwrap_or_else(|| {
            if w.app_id.is_empty() {
                "window".to_string()
            } else {
                w.app_id.to_ascii_lowercase()
            }
        });

    let focus_tag = if w.is_focused { " · active" } else { "" };
    let subtitle = format!("{} · [{}]{}", w.app_id, w.workspace, focus_tag);
    let payload = serde_json::json!({
        "backend": w.backend,
        "id": w.id,
        "title": w.title,
    })
    .to_string();

    SearchItem {
        id: format!("win:{}:{}", w.backend, w.id),
        provider_id: "windows",
        badge: "WIN",
        title: w.title.clone(),
        subtitle,
        icon: if icon_name.starts_with('/') {
            IconSource::FilePath(icon_name)
        } else {
            IconSource::ThemeName(icon_name)
        },
        copy_value: Some(w.title.clone()),
        payload,
        score,
        preview: PreviewContent::None,
        actions: vec![
            ActionSpec {
                id: "focus".into(),
                label: "Focus Window".into(),
                shortcut: "Enter".into(),
                closes_launcher: true,
            },
            ActionSpec {
                id: "close".into(),
                label: "Close Window".into(),
                shortcut: "Alt+D".into(),
                closes_launcher: false,
            },
        ],
    }
}

pub fn execute_window(payload: &str, action: &str) -> Result<ExecOutcome, String> {
    let v: serde_json::Value = serde_json::from_str(payload).unwrap_or_default();
    let backend = v.get("backend").and_then(|x| x.as_str()).unwrap_or("");
    let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("");

    match backend {
        "niri" => {
            let sock = env::var("NIRI_SOCKET").map_err(|_| "NIRI_SOCKET not set".to_string())?;
            let wid: u64 = id.parse().map_err(|_| "invalid niri window id".to_string())?;
            let req = if action == "close" {
                serde_json::json!({ "Action": { "CloseWindow": { "id": wid } } })
            } else {
                serde_json::json!({ "Action": { "FocusWindow": { "id": wid } } })
            };
            niri_rpc(&sock, &req.to_string()).ok_or_else(|| "niri IPC failed".to_string())?;
            if action == "close" {
                Ok(ExecOutcome::KeepOpenAndRefresh)
            } else {
                Ok(ExecOutcome::Close)
            }
        }
        "mango" => {
            if action == "close" {
                let target = format!("client,{id}");
                let ok = Command::new("mmsg")
                    .args(["dispatch", "killclient", &target])
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false);
                if !ok {
                    return Err("mmsg killclient failed".into());
                }
                Ok(ExecOutcome::KeepOpenAndRefresh)
            } else {
                let arg = format!("focusid,{id}");
                let ok = Command::new("mmsg")
                    .args(["dispatch", &arg])
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false);
                if !ok {
                    let target = format!("client,{id}");
                    let _ = Command::new("mmsg")
                        .args(["dispatch", "focusid", &target])
                        .spawn();
                }
                Ok(ExecOutcome::Close)
            }
        }
        "hypr" => {
            let arg = format!("address:{id}");
            let cmd = if action == "close" {
                "closewindow"
            } else {
                "focuswindow"
            };
            let _ = Command::new("hyprctl").args(["dispatch", cmd, &arg]).spawn();
            Ok(if action == "close" {
                ExecOutcome::KeepOpenAndRefresh
            } else {
                ExecOutcome::Close
            })
        }
        "kwin_kdotool" => {
            let sub = if action == "close" {
                "windowclose"
            } else {
                "windowactivate"
            };
            let _ = Command::new("kdotool").args([sub, id]).spawn();
            Ok(if action == "close" {
                ExecOutcome::KeepOpenAndRefresh
            } else {
                ExecOutcome::Close
            })
        }
        "kwin_dbus" => {
            let escaped = id.replace('"', "\\\"");
            let js = if action == "close" {
                format!(
                    r#"for (const w of workspace.windowList()) {{ if (String(w.internalId) === "{escaped}") {{ w.closeWindow(); break; }} }}"#
                )
            } else {
                format!(
                    r#"for (const w of workspace.windowList()) {{ if (String(w.internalId) === "{escaped}") {{ workspace.activeWindow = w; break; }} }}"#
                )
            };
            let tmp = env::temp_dir().join("krono-kwin-act.js");
            std::fs::write(&tmp, js).map_err(|e| e.to_string())?;
            if let Ok(load) = Command::new("qdbus6")
                .args([
                    "org.kde.KWin",
                    "/Scripting",
                    "org.kde.kwin.Scripting.loadScript",
                    tmp.to_string_lossy().as_ref(),
                    "krono_act",
                ])
                .output()
            {
                let sid = String::from_utf8_lossy(&load.stdout).trim().to_string();
                let obj = format!("/Scripting/Script{sid}");
                let _ = Command::new("qdbus6")
                    .args(["org.kde.KWin", &obj, "org.kde.kwin.Script.run"])
                    .output();
                let _ = Command::new("qdbus6")
                    .args([
                        "org.kde.KWin",
                        "/Scripting",
                        "org.kde.kwin.Scripting.unloadScript",
                        "krono_act",
                    ])
                    .output();
            }
            Ok(if action == "close" {
                ExecOutcome::KeepOpenAndRefresh
            } else {
                ExecOutcome::Close
            })
        }
        _ => Err("unsupported window backend".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_mango_windows_supports_clients_object_and_focusing_id() {
        let json = r#"{"clients":[{"id":4,"title":"nvim","appid":"foot","tags":2},{"id":7,"title":"Docs","app_id":"firefox","monitor":"eDP-1"}]}"#;
        let focus = r#"{"id":7,"title":"Docs"}"#;
        let wins = parse_mango_windows(json, Some(focus)).expect("mango JSON should parse");
        assert_eq!(wins.len(), 2);
        assert_eq!(wins[0].backend, "mango");
        assert_eq!(wins[0].id, "4");
        assert_eq!(wins[0].app_id, "foot");
        assert_eq!(wins[0].workspace, "Tag 2");
        assert!(!wins[0].is_focused);
        assert_eq!(wins[1].id, "7");
        assert_eq!(wins[1].workspace, "eDP-1");
        assert!(wins[1].is_focused);
    }
}

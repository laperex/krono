use crate::model::LauncherMode;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum IpcCommand {
    Toggle {
        mode: LauncherMode,
        query: Option<String>,
    },
    Show {
        mode: LauncherMode,
        query: Option<String>,
    },
    Hide,
    ReloadTheme,
    Ping,
    Quit,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum IpcReply {
    Ok(String),
    Err(String),
}

pub fn socket_path() -> PathBuf {
    let runtime = dirs::runtime_dir().unwrap_or_else(|| PathBuf::from("/tmp"));
    runtime.join("krono.sock")
}

pub fn send_command(cmd: &IpcCommand) -> Result<IpcReply, String> {
    let path = socket_path();
    let mut stream =
        UnixStream::connect(&path).map_err(|e| format!("failed to connect to {}: {e}", path.display()))?;
    let payload = serde_json::to_string(cmd).map_err(|e| e.to_string())?;
    stream
        .write_all(format!("{payload}\n").as_bytes())
        .map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| e.to_string())?;
    if line.trim().is_empty() {
        return Ok(IpcReply::Ok("sent".into()));
    }
    serde_json::from_str::<IpcReply>(line.trim()).map_err(|e| e.to_string())
}

pub fn bind_listener() -> Result<UnixListener, String> {
    let path = socket_path();
    if path.exists() {
        // Only remove stale socket if nothing is listening
        if UnixStream::connect(&path).is_ok() {
            return Err(format!("krono daemon already running at {}", path.display()));
        }
        let _ = std::fs::remove_file(&path);
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    UnixListener::bind(&path).map_err(|e| format!("failed to bind {}: {e}", path.display()))
}

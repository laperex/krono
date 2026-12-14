use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub fn log_msg(msg: &str) {
    let dir = dirs::state_dir()
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("/tmp"))
                .join(".local/state")
        })
        .join("krono");
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("krono.log");
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() > 262_144 {
            let _ = fs::write(&path, "");
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{ts}] {msg}");
    }
}

pub fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    if let Ok(mut child) = Command::new("wl-copy")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        let _ = child.wait();
        return Ok(());
    }

    if let Ok(mut child) = Command::new("xclip")
        .args(["-selection", "clipboard"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        let _ = child.wait();
        return Ok(());
    }

    Err("neither wl-copy nor xclip available".into())
}

pub fn copy_png_to_clipboard(png_bytes: &[u8]) -> Result<(), String> {
    let mut child = Command::new("wl-copy")
        .args(["-t", "image/png"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("failed to run wl-copy: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(png_bytes)
            .map_err(|e| format!("failed to write png to wl-copy: {e}"))?;
    }
    let _ = child.wait();
    Ok(())
}

pub fn spawn_detached_shell(cmd: &str) -> Result<(), String> {
    Command::new("sh")
        .args(["-c", cmd])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("failed to launch '{cmd}': {e}"))
}

pub fn spawn_in_terminal(terminal: &str, cmd: &str, hold_open: bool) -> Result<(), String> {
    let wrapped = if hold_open {
        format!("{cmd}; printf '\\n[Press Enter to close]'; read -r _")
    } else {
        cmd.to_string()
    };

    let res = match terminal {
        "foot" => Command::new("foot")
            .args(["-e", "sh", "-lc", &wrapped])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn(),
        "alacritty" => Command::new("alacritty")
            .args(["-e", "sh", "-lc", &wrapped])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn(),
        "kitty" => Command::new("kitty")
            .args(["sh", "-lc", &wrapped])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn(),
        other => Command::new(other)
            .args(["-e", "sh", "-lc", &wrapped])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn(),
    };

    res.map(|_| ())
        .map_err(|e| format!("failed to open terminal '{terminal}': {e}"))
}

pub fn open_url(url: &str) -> Result<(), String> {
    Command::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("xdg-open failed: {e}"))
}

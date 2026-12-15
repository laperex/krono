use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

fn runtime_dir() -> PathBuf {
    env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn socket_path() -> PathBuf {
    runtime_dir().join("krono.sock")
}

fn kill_active_dmenu() {
    let path = runtime_dir().join("krono-dmenu.pid");
    let Ok(raw) = fs::read_to_string(&path) else {
        return;
    };
    if let Ok(pid) = raw.trim().parse::<u32>() {
        let comm_ok = fs::read_to_string(format!("/proc/{pid}/comm"))
            .map(|c| c.trim().starts_with("krono"))
            .unwrap_or(false);
        if comm_ok {
            let _ = Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
    let _ = fs::remove_file(&path);
}

fn normalize_mode(s: &str) -> &'static str {
    match s.trim().to_ascii_lowercase().as_str() {
        "app" | "apps" | "drun" => "apps",
        "win" | "window" | "windows" => "windows",
        "cb" | "clip" | "clipboard" => "clipboard",
        "qr" | "qrcode" => "qr",
        "calc" | "math" => "calc",
        "emoji" | "emojis" => "emoji",
        "ssh" => "ssh",
        "ff" | "firefox" | "tabs" | "fftabs" => "firefox",
        "cmd" | "cmds" | "command" | "commands" | "run" | "scripts" => "commands",
        "file" | "files" => "files",
        "code" | "vscode" => "vscode",
        "sys" | "system" | "power" => "power",
        "dmenu" => "dmenu",
        _ => "all",
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn send_raw(json_line: &str) -> Result<(), ()> {
    let mut stream = UnixStream::connect(socket_path()).map_err(|_| ())?;
    stream
        .write_all(format!("{json_line}\n").as_bytes())
        .map_err(|_| ())?;
    stream.flush().map_err(|_| ())?;
    let mut reader = BufReader::new(stream);
    let mut reply = String::new();
    let _ = reader.read_line(&mut reply);
    Ok(())
}

fn parse_mode_query(args: &[String]) -> (&'static str, Option<String>) {
    let mut mode = "all";
    let mut rest = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--mode" || args[i] == "-m" {
            if let Some(v) = args.get(i + 1) {
                mode = normalize_mode(v);
                i += 2;
                continue;
            }
        } else if let Some(v) = args[i].strip_prefix("--mode=") {
            mode = normalize_mode(v);
            i += 1;
            continue;
        }
        rest.push(args[i].clone());
        i += 1;
    }
    let query = if rest.is_empty() {
        None
    } else {
        Some(rest.join(" "))
    };
    (mode, query)
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let sub = args.first().map(String::as_str).unwrap_or("toggle");

    match sub {
        "-V" | "--version" | "version" => {
            println!("krono-ctl {}", env!("CARGO_PKG_VERSION"));
        }
        "hide" => {
            let _ = send_raw("\"Hide\"");
        }
        "quit" => {
            let _ = send_raw("\"Quit\"");
        }
        "reload-theme" => {
            let _ = send_raw("\"ReloadTheme\"");
        }
        "show" | "toggle" => {
            kill_active_dmenu();
            let (mode, query) = parse_mode_query(args.get(1..).unwrap_or(&[]));
            let q_json = query
                .as_deref()
                .map(json_escape)
                .unwrap_or_else(|| "null".to_string());
            let variant = if sub == "show" { "Show" } else { "Toggle" };
            let payload = format!("{{\"{variant}\":{{\"mode\":\"{mode}\",\"query\":{q_json}}}}}");
            if send_raw(&payload).is_err() {
                let daemon_bin = env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(|d| d.join("krono")))
                    .filter(|p| p.is_file())
                    .unwrap_or_else(|| PathBuf::from("krono"));
                let _ = Command::new(daemon_bin)
                    .arg("daemon")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
                let show_payload = format!("{{\"Show\":{{\"mode\":\"{mode}\",\"query\":{q_json}}}}}");
                for _ in 0..120 {
                    thread::sleep(Duration::from_millis(5));
                    if send_raw(&show_payload).is_ok() {
                        return;
                    }
                }
                eprintln!("krono-ctl: failed to contact or start krono daemon");
                std::process::exit(1);
            }
        }
        _ => {
            kill_active_dmenu();
            let (mode, query) = parse_mode_query(&args);
            let q_json = query
                .as_deref()
                .map(json_escape)
                .unwrap_or_else(|| "null".to_string());
            let payload = format!("{{\"Toggle\":{{\"mode\":\"{mode}\",\"query\":{q_json}}}}}");
            let _ = send_raw(&payload);
        }
    }
}

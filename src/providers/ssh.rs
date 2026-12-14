use crate::model::{ActionSpec, ExecOutcome, IconSource, PreviewContent, SearchItem};
use crate::util::spawn_in_terminal;
use std::collections::HashSet;
use std::fs;

#[derive(Debug, Clone)]
pub struct SshHost {
    pub alias: String,
    pub hostname: String,
    pub user: String,
    pub port: String,
    pub source: &'static str,
}

pub fn load_ssh_hosts() -> Vec<SshHost> {
    let mut hosts = Vec::new();
    let mut seen = HashSet::new();
    let Some(home) = dirs::home_dir() else {
        return hosts;
    };

    // 1. Parse ~/.ssh/config
    let cfg_path = home.join(".ssh/config");
    if let Ok(content) = fs::read_to_string(&cfg_path) {
        let mut current: Option<SshHost> = None;
        for raw in content.lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split_whitespace();
            let Some(key) = parts.next() else {
                continue;
            };
            let rest: Vec<&str> = parts.collect();
            if rest.is_empty() {
                continue;
            }
            match key.to_ascii_lowercase().as_str() {
                "host" => {
                    if let Some(h) = current.take() {
                        if seen.insert(h.alias.clone()) {
                            hosts.push(h);
                        }
                    }
                    let alias = rest[0];
                    if !alias.contains('*') && !alias.contains('?') {
                        current = Some(SshHost {
                            alias: alias.to_string(),
                            hostname: String::new(),
                            user: String::new(),
                            port: "22".to_string(),
                            source: "ssh/config",
                        });
                    }
                }
                "hostname" => {
                    if let Some(ref mut h) = current {
                        h.hostname = rest[0].to_string();
                    }
                }
                "user" => {
                    if let Some(ref mut h) = current {
                        h.user = rest[0].to_string();
                    }
                }
                "port" => {
                    if let Some(ref mut h) = current {
                        h.port = rest[0].to_string();
                    }
                }
                _ => {}
            }
        }
        if let Some(h) = current.take() {
            if seen.insert(h.alias.clone()) {
                hosts.push(h);
            }
        }
    }

    // 2. Parse ~/.ssh/known_hosts (non-hashed)
    let kh_path = home.join(".ssh/known_hosts");
    if let Ok(content) = fs::read_to_string(&kh_path) {
        for raw in content.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("|1|") {
                continue;
            }
            let Some(first) = line.split_whitespace().next() else {
                continue;
            };
            for token in first.split(',') {
                let (host, port) = if let Some(inner) = token.strip_prefix('[') {
                    if let Some((h, p)) = inner.split_once("]:") {
                        (h, p)
                    } else {
                        (token, "22")
                    }
                } else {
                    (token, "22")
                };
                if !host.is_empty() && seen.insert(host.to_string()) {
                    hosts.push(SshHost {
                        alias: host.to_string(),
                        hostname: host.to_string(),
                        user: String::new(),
                        port: port.to_string(),
                        source: "known_hosts",
                    });
                }
            }
        }
    }

    hosts
}

pub fn ssh_to_item(h: &SshHost, score: i64) -> SearchItem {
    let target = if h.source == "ssh/config" {
        h.alias.clone()
    } else if !h.user.is_empty() {
        format!("{}@{}", h.user, h.alias)
    } else {
        h.alias.clone()
    };

    let cmd = if h.source == "known_hosts" && h.port != "22" {
        format!("ssh -p {} {}", h.port, target)
    } else {
        format!("ssh {target}")
    };

    let mut sub = Vec::new();
    if !h.user.is_empty() {
        sub.push(format!("user: {}", h.user));
    }
    if !h.hostname.is_empty() && h.hostname != h.alias {
        sub.push(h.hostname.clone());
    }
    if h.port != "22" {
        sub.push(format!("port {}", h.port));
    }
    sub.push(h.source.to_string());

    SearchItem {
        id: format!("ssh:{}", h.alias),
        provider_id: "ssh",
        badge: "SSH",
        title: h.alias.clone(),
        subtitle: sub.join(" · "),
        icon: IconSource::ThemeName("utilities-terminal".into()),
        copy_value: Some(cmd.clone()),
        payload: cmd.clone(),
        score,
        preview: PreviewContent::Text {
            heading: format!("SSH: {}", h.alias),
            body: cmd,
            meta: vec![
                ("Host".into(), if h.hostname.is_empty() { h.alias.clone() } else { h.hostname.clone() }),
                ("User".into(), if h.user.is_empty() { "(default)".into() } else { h.user.clone() }),
                ("Port".into(), h.port.clone()),
                ("Source".into(), h.source.into()),
            ],
        },
        actions: vec![
            ActionSpec {
                id: "connect".into(),
                label: "Connect in Terminal".into(),
                shortcut: "Enter".into(),
                closes_launcher: true,
            },
            ActionSpec {
                id: "copy".into(),
                label: "Copy SSH Command".into(),
                shortcut: "Ctrl+C".into(),
                closes_launcher: true,
            },
        ],
    }
}

pub fn execute_ssh(payload: &str, action: &str, terminal: &str) -> Result<ExecOutcome, String> {
    if action == "copy" {
        return Ok(ExecOutcome::CopyText(payload.to_string()));
    }
    spawn_in_terminal(terminal, payload, false)?;
    Ok(ExecOutcome::Close)
}

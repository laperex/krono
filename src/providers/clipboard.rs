use crate::model::{ActionSpec, ExecOutcome, IconSource, PreviewContent, SearchItem};
use crate::util::copy_text_to_clipboard;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

#[derive(Debug, Clone)]
pub struct ClipEntry {
    pub id: String,
    pub raw_line: String,
    pub display: String,
    pub thumb_path: Option<String>,
}

fn thumb_cache_dir() -> PathBuf {
    dirs::runtime_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("krono-clip-thumbs")
}

pub fn load_clipboard_entries(limit: usize) -> Vec<ClipEntry> {
    let Ok(out) = Command::new("cliphist").arg("list").output() else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }

    let cache = thumb_cache_dir();
    let _ = fs::create_dir_all(&cache);

    let text = String::from_utf8_lossy(&out.stdout);
    let mut entries = Vec::new();

    for line in text.lines().take(limit) {
        let Some((id, rest)) = line.split_once('\t') else {
            continue;
        };
        let image_ext = detect_binary_image_ext(rest);
        let thumb_path = if let Some(ref ext) = image_ext {
            let p = cache.join(format!("{id}.{ext}"));
            if !p.exists() {
                if let Ok(dec) = Command::new("cliphist").args(["decode", id]).output() {
                    if dec.status.success() && !dec.stdout.is_empty() {
                        let _ = fs::write(&p, &dec.stdout);
                    }
                }
            }
            if p.exists() {
                Some(p.to_string_lossy().to_string())
            } else {
                None
            }
        } else {
            None
        };

        let display = rest.split_whitespace().collect::<Vec<_>>().join(" ");
        entries.push(ClipEntry {
            id: id.to_string(),
            raw_line: line.to_string(),
            display,
            thumb_path,
        });
    }
    entries
}

fn detect_binary_image_ext(rest: &str) -> Option<String> {
    if !rest.starts_with("[[ binary data ") {
        return None;
    }
    let low = rest.to_ascii_lowercase();
    for ext in ["png", "jpg", "jpeg", "webp", "bmp", "gif"] {
        if low.contains(&format!(" {ext} ")) {
            return Some(ext.to_string());
        }
    }
    None
}

pub fn clip_to_item(entry: &ClipEntry, score: i64) -> SearchItem {
    let (icon, preview) = if let Some(ref path) = entry.thumb_path {
        (
            IconSource::FilePath(path.clone()),
            PreviewContent::Image { path: path.clone() },
        )
    } else {
        (
            IconSource::Glyph("󰅌".into()),
            PreviewContent::ClipboardText {
                id: entry.id.clone(),
                fallback_text: entry.display.clone(),
            },
        )
    };

    let title = if entry.display.chars().count() > 72 {
        format!("{}…", entry.display.chars().take(72).collect::<String>())
    } else {
        entry.display.clone()
    };

    SearchItem {
        id: format!("clip:{}", entry.id),
        provider_id: "clipboard",
        badge: "CLIP",
        title,
        subtitle: format!("Clipboard #{}", entry.id),
        icon,
        copy_value: if entry.thumb_path.is_none() {
            Some(entry.display.clone())
        } else {
            None
        },
        payload: entry.raw_line.clone(),
        score,
        preview,
        actions: vec![
            ActionSpec {
                id: "copy".into(),
                label: "Copy".into(),
                shortcut: "Enter".into(),
                closes_launcher: true,
            },
            ActionSpec {
                id: "qr".into(),
                label: "Generate QR".into(),
                shortcut: "Ctrl+Q".into(),
                closes_launcher: false,
            },
            ActionSpec {
                id: "delete".into(),
                label: "Delete Entry".into(),
                shortcut: "Alt+D".into(),
                closes_launcher: false,
            },
        ],
    }
}

pub fn clear_clipboard_item() -> SearchItem {
    SearchItem {
        id: "clip:wipe".into(),
        provider_id: "clipboard",
        badge: "CLIP",
        title: "Clear Clipboard History".into(),
        subtitle: "Wipe all cliphist entries and cached thumbnails".into(),
        icon: IconSource::ThemeName("edit-clear-all".into()),
        copy_value: None,
        payload: "__WIPE__".into(),
        score: 50,
        preview: PreviewContent::None,
        actions: vec![ActionSpec {
            id: "wipe".into(),
            label: "Wipe History".into(),
            shortcut: "Enter".into(),
            closes_launcher: false,
        }],
    }
}

pub fn execute_clipboard(payload: &str, action: &str) -> Result<ExecOutcome, String> {
    if payload == "__WIPE__" {
        let _ = Command::new("cliphist").arg("wipe").output();
        let _ = fs::remove_dir_all(thumb_cache_dir());
        return Ok(ExecOutcome::KeepOpenAndRefresh);
    }

    let id = payload.split('\t').next().unwrap_or("");
    if action == "delete" {
        if let Ok(mut child) = Command::new("cliphist")
            .arg("delete")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(format!("{payload}\n").as_bytes());
            }
            let _ = child.wait();
        }
        let cache = thumb_cache_dir();
        if let Ok(entries) = fs::read_dir(&cache) {
            for e in entries.flatten() {
                if e.file_name().to_string_lossy().starts_with(&format!("{id}.")) {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
        return Ok(ExecOutcome::KeepOpenAndRefresh);
    }

    if action == "qr" {
        if let Ok(dec) = Command::new("cliphist").args(["decode", id]).output() {
            if let Ok(s) = String::from_utf8(dec.stdout) {
                return Ok(ExecOutcome::CopyQr(s.trim().to_string()));
            }
        }
    }

    // Copy decoded entry to wl-copy
    if let Ok(dec) = Command::new("cliphist").args(["decode", id]).output() {
        if dec.status.success() {
            if let Ok(mut copy) = Command::new("wl-copy")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                if let Some(mut stdin) = copy.stdin.take() {
                    let _ = stdin.write_all(&dec.stdout);
                }
                let _ = copy.wait();
                return Ok(ExecOutcome::Close);
            }
        }
    }

    if let Some((_, rest)) = payload.split_once('\t') {
        copy_text_to_clipboard(rest)?;
    }
    Ok(ExecOutcome::Close)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_item_uses_clipboard_text_and_clean_image_previews() {
        let text_entry = ClipEntry {
            id: "42".into(),
            raw_line: "42\thttps://archlinux.org".into(),
            display: "https://archlinux.org".into(),
            thumb_path: None,
        };
        let it = clip_to_item(&text_entry, 100);
        assert!(matches!(
            it.preview,
            PreviewContent::ClipboardText { ref id, ref fallback_text }
                if id == "42" && fallback_text == "https://archlinux.org"
        ));

        let img_entry = ClipEntry {
            id: "43".into(),
            raw_line: "43\t[[ binary data 10 KiB png 100x100 ]]".into(),
            display: "[[ binary data 10 KiB png 100x100 ]]".into(),
            thumb_path: Some("/tmp/43.png".into()),
        };
        let img_it = clip_to_item(&img_entry, 100);
        assert!(matches!(
            img_it.preview,
            PreviewContent::Image { ref path } if path == "/tmp/43.png"
        ));
    }
}

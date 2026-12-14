use crate::model::{ActionSpec, ExecOutcome, IconSource, PreviewContent, SearchItem};
use crate::util::copy_png_to_clipboard;
use gtk4::gdk;
use gtk4::prelude::TextureExt;
use qrcode::{Color, QrCode};
use std::fs;
use std::process::Command;

pub struct RenderedQr {
    pub width: i32,
    pub height: i32,
    pub rgba: Vec<u8>,
}

/// Renders QR code in memory with crisp integer pixel scaling (zero anti-alias blur).
pub fn render_qr_rgba(payload: &str, target_px: i32) -> Result<RenderedQr, String> {
    let code = QrCode::new(payload.as_bytes()).map_err(|e| format!("QR encode error: {e}"))?;
    let modules = code.width() as i32;
    let quiet = 2i32;
    let total_mods = modules + quiet * 2;
    let scale = (target_px / total_mods).max(4);
    let size = total_mods * scale;

    let mut rgba = vec![255u8; (size * size * 4) as usize];
    for my in 0..modules {
        for mx in 0..modules {
            if code[(mx as usize, my as usize)] == Color::Dark {
                let px0 = (mx + quiet) * scale;
                let py0 = (my + quiet) * scale;
                for dy in 0..scale {
                    for dx in 0..scale {
                        let idx = (((py0 + dy) * size + (px0 + dx)) * 4) as usize;
                        rgba[idx] = 0;
                        rgba[idx + 1] = 0;
                        rgba[idx + 2] = 0;
                        rgba[idx + 3] = 255;
                    }
                }
            }
        }
    }
    Ok(RenderedQr {
        width: size,
        height: size,
        rgba,
    })
}

pub fn render_qr_texture(payload: &str, target_px: i32) -> Result<gdk::MemoryTexture, String> {
    let qr = render_qr_rgba(payload, target_px)?;
    let bytes = gtk4::glib::Bytes::from_owned(qr.rgba);
    Ok(gdk::MemoryTexture::new(
        qr.width,
        qr.height,
        gdk::MemoryFormat::R8g8b8a8,
        &bytes,
        (qr.width * 4) as usize,
    ))
}

pub fn render_qr_png(payload: &str, target_px: i32) -> Result<Vec<u8>, String> {
    let tex = render_qr_texture(payload, target_px)?;
    Ok(tex.save_to_png_bytes().to_vec())
}

pub fn current_clipboard_text() -> Option<String> {
    let out = Command::new("wl-paste")
        .args(["-n"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

pub fn build_qr_item(payload: &str, subtitle: &str, score: i64) -> SearchItem {
    let display = if payload.len() > 54 {
        format!("{}…", &payload.chars().take(54).collect::<String>())
    } else {
        payload.to_string()
    };

    SearchItem {
        id: format!("qr:{}", payload),
        provider_id: "qr",
        badge: "QR",
        title: format!("QR: {display}"),
        subtitle: subtitle.to_string(),
        icon: IconSource::Glyph("󰐲".to_string()),
        copy_value: Some(payload.to_string()),
        payload: payload.to_string(),
        score,
        preview: PreviewContent::QrCode {
            payload: payload.to_string(),
            subtitle: subtitle.to_string(),
        },
        actions: vec![
            ActionSpec {
                id: "copy_png".into(),
                label: "Copy QR PNG".into(),
                shortcut: "Enter".into(),
                closes_launcher: true,
            },
            ActionSpec {
                id: "save_png".into(),
                label: "Save to ~/Pictures/QR".into(),
                shortcut: "Ctrl+S".into(),
                closes_launcher: true,
            },
            ActionSpec {
                id: "copy_text".into(),
                label: "Copy Payload".into(),
                shortcut: "Ctrl+C".into(),
                closes_launcher: true,
            },
        ],
    }
}

pub fn query_qr(text: &str, explicit_mode: bool) -> Vec<SearchItem> {
    let trimmed = text.trim();
    if explicit_mode && trimmed.is_empty() {
        if let Some(clip) = current_clipboard_text() {
            return vec![build_qr_item(
                &clip,
                "From current clipboard (type to replace)",
                980,
            )];
        }
        return vec![build_qr_item(
            "https://archlinux.org",
            "Sample QR — type any text or URL",
            500,
        )];
    }

    if let Some(rest) = trimmed
        .strip_prefix("qr ")
        .or_else(|| trimmed.strip_prefix("QR "))
    {
        let payload = rest.trim();
        if payload.is_empty() {
            if let Some(clip) = current_clipboard_text() {
                return vec![build_qr_item(&clip, "From current clipboard", 980)];
            }
            return Vec::new();
        }
        return vec![build_qr_item(
            payload,
            "Enter: Copy PNG to clipboard",
            1000,
        )];
    }

    if explicit_mode && !trimmed.is_empty() {
        return vec![build_qr_item(
            trimmed,
            "Enter: Copy PNG to clipboard",
            1000,
        )];
    }

    // Unified mode: always offer a live "Generate QR" entry whose preview shows the current search text
    if trimmed.is_empty() {
        if let Some(clip) = current_clipboard_text() {
            return vec![build_qr_item(
                &clip,
                "Generate QR from clipboard (or type text)",
                40,
            )];
        }
        return vec![build_qr_item(
            "https://archlinux.org",
            "Type text in search bar to generate QR",
            35,
        )];
    }

    let score = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        430
    } else {
        45
    };
    vec![build_qr_item(
        trimmed,
        "Generate QR for current search text · Enter: Copy PNG",
        score,
    )]
}

pub fn execute_qr(payload: &str, action: &str) -> Result<ExecOutcome, String> {
    match action {
        "copy_text" => Ok(ExecOutcome::CopyText(payload.to_string())),
        "save_png" => {
            let png = render_qr_png(payload, 512)?;
            let dir = dirs::picture_dir()
                .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join("Pictures"))
                .join("QR");
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let out = dir.join(format!("qr_{ts}.png"));
            fs::write(&out, &png).map_err(|e| e.to_string())?;
            let _ = copy_png_to_clipboard(&png);
            Ok(ExecOutcome::ShowNotice(format!(
                "Saved & copied QR: {}",
                out.display()
            )))
        }
        _ => {
            let png = render_qr_png(payload, 420)?;
            copy_png_to_clipboard(&png)?;
            Ok(ExecOutcome::Close)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_rgba_generates_crisp_square_matrix() {
        let qr = render_qr_rgba("https://archlinux.org", 280).unwrap();
        assert_eq!(qr.width, qr.height);
        assert!(qr.width >= 100);
        assert_eq!(qr.rgba.len(), (qr.width * qr.height * 4) as usize);
        // Should contain both black and white pixels
        assert!(qr.rgba.chunks_exact(4).any(|px| px[0] == 0));
        assert!(qr.rgba.chunks_exact(4).any(|px| px[0] == 255));
    }
}

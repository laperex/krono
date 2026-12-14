use crate::model::{MediaKind, PreviewContent};
use crate::providers::firefox::sha1_hex;
use crate::providers::qr::render_qr_texture;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, ContentFit, DrawingArea, Label, Orientation, Picture};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub fn update_preview(
    container: &GtkBox,
    preview: &PreviewContent,
    tex_cache: &mut HashMap<String, gtk4::gdk::Texture>,
    thumb_seq: &Arc<AtomicU64>,
    thumb_pending: &Arc<Mutex<Option<u64>>>,
) {
    let seq = thumb_seq.fetch_add(1, Ordering::SeqCst) + 1;
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }

    match preview {
        PreviewContent::None => {
            container.set_visible(false);
            return;
        }
        PreviewContent::QrCode { payload, subtitle } => {
            container.set_visible(true);
            let title = Label::new(Some("LIVE QR CODE"));
            title.add_css_class("krono-preview-title");
            title.set_xalign(0.0);
            container.append(&title);

            if let Ok(mem_tex) = render_qr_texture(payload, 520) {
                let frame = GtkBox::new(Orientation::Vertical, 0);
                frame.add_css_class("krono-qr-frame");
                frame.set_halign(Align::Center);

                let pic = Picture::for_paintable(&mem_tex);
                pic.set_size_request(260, 260);
                pic.set_content_fit(ContentFit::Contain);
                pic.set_can_shrink(false);
                frame.append(&pic);
                container.append(&frame);
            }

            let sub_lbl = Label::new(Some(subtitle));
            sub_lbl.add_css_class("krono-row-sub");
            sub_lbl.set_xalign(0.0);
            sub_lbl.set_wrap(true);
            container.append(&sub_lbl);

            let body = Label::new(Some(payload));
            body.add_css_class("krono-preview-body");
            body.set_xalign(0.0);
            body.set_wrap(true);
            body.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            body.set_selectable(true);
            body.set_margin_top(6);
            container.append(&body);

            append_meta(
                container,
                &[
                    ("Enter".into(), "Copy PNG to clipboard".into()),
                    ("Ctrl+S".into(), "Save to ~/Pictures/QR/".into()),
                ],
            );
        }
        PreviewContent::Image {
            path,
            heading,
            meta,
        } => {
            container.set_visible(true);
            let title = Label::new(Some(heading));
            title.add_css_class("krono-preview-title");
            title.set_xalign(0.0);
            title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            container.append(&title);

            let tex = if let Some(cached) = tex_cache.get(path) {
                Some(cached.clone())
            } else {
                let f = gtk4::gio::File::for_path(path);
                if let Ok(t) = gtk4::gdk::Texture::from_file(&f) {
                    tex_cache.insert(path.clone(), t.clone());
                    Some(t)
                } else {
                    None
                }
            };

            if let Some(t) = tex {
                let pic = Picture::for_paintable(&t);
                pic.set_size_request(370, 260);
                pic.set_content_fit(ContentFit::Contain);
                pic.set_margin_top(6);
                pic.set_margin_bottom(8);
                container.append(&pic);
            }
            append_meta(container, meta);
        }
        PreviewContent::FileMedia {
            path,
            kind,
            heading,
            meta,
        } => {
            container.set_visible(true);
            let title = Label::new(Some(heading));
            title.add_css_class("krono-preview-title");
            title.set_xalign(0.0);
            title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            container.append(&title);

            let thumb_path = thumb_file_for(path, *kind);
            if thumb_path.is_file() {
                let key = thumb_path.to_string_lossy().to_string();
                let tex = if let Some(cached) = tex_cache.get(&key) {
                    Some(cached.clone())
                } else {
                    let f = gtk4::gio::File::for_path(&thumb_path);
                    if let Ok(t) = gtk4::gdk::Texture::from_file(&f) {
                        tex_cache.insert(key, t.clone());
                        Some(t)
                    } else {
                        None
                    }
                };
                if let Some(t) = tex {
                    let pic = Picture::for_paintable(&t);
                    pic.set_size_request(360, 270);
                    pic.set_content_fit(ContentFit::Contain);
                    pic.set_margin_top(6);
                    pic.set_margin_bottom(8);
                    container.append(&pic);
                }
            } else {
                let status = Label::new(Some(match kind {
                    MediaKind::Pdf => "Rendering PDF preview…",
                    MediaKind::Video => "Generating video frame…",
                }));
                status.add_css_class("krono-row-sub");
                status.set_xalign(0.0);
                status.set_margin_top(12);
                status.set_margin_bottom(12);
                container.append(&status);

                let src_path = path.clone();
                let out_path = thumb_path.clone();
                let media_kind = *kind;
                let seq_ref = thumb_seq.clone();
                let pend_ref = thumb_pending.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(45));
                    if seq_ref.load(Ordering::SeqCst) != seq {
                        return;
                    }
                    if generate_media_thumb(&src_path, &out_path, media_kind)
                        && seq_ref.load(Ordering::SeqCst) == seq
                    {
                        if let Ok(mut slot) = pend_ref.lock() {
                            *slot = Some(seq);
                        }
                    }
                });
            }
            append_meta(container, meta);
        }
        PreviewContent::Color { hex, rgb, hsl } => {
            container.set_visible(true);
            let title = Label::new(Some("COLOR SWATCH"));
            title.add_css_class("krono-preview-title");
            title.set_xalign(0.0);
            container.append(&title);

            let (r, g, b) = *rgb;
            let swatch = DrawingArea::new();
            swatch.set_content_width(370);
            swatch.set_content_height(130);
            swatch.set_margin_top(6);
            swatch.set_margin_bottom(10);
            swatch.set_draw_func(move |_, cr, w, h| {
                cr.set_source_rgb(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
                let _ = cr.rectangle(0.0, 0.0, w as f64, h as f64);
                let _ = cr.fill();
            });
            container.append(&swatch);

            append_meta(
                container,
                &[
                    ("HEX".into(), hex.clone()),
                    ("RGB".into(), format!("rgb({r}, {g}, {b})")),
                    ("HSL".into(), hsl.clone()),
                ],
            );
        }
        PreviewContent::GlyphZoom {
            glyph,
            name,
            codepoint,
            category,
        } => {
            container.set_visible(true);
            let zoom = Label::new(Some(glyph));
            zoom.add_css_class("krono-emoji-zoom");
            zoom.set_halign(Align::Center);
            zoom.set_margin_top(12);
            zoom.set_margin_bottom(12);
            container.append(&zoom);

            let title = Label::new(Some(name));
            title.add_css_class("krono-preview-title");
            title.set_xalign(0.0);
            title.set_wrap(true);
            container.append(&title);

            append_meta(
                container,
                &[
                    ("Codepoint".into(), codepoint.clone()),
                    ("Category".into(), category.clone()),
                ],
            );
        }
        PreviewContent::Text {
            heading,
            body,
            meta,
        } => {
            container.set_visible(true);
            let title = Label::new(Some(heading));
            title.add_css_class("krono-preview-title");
            title.set_xalign(0.0);
            title.set_wrap(true);
            title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            container.append(&title);

            let body_lbl = Label::new(Some(body));
            body_lbl.add_css_class("krono-preview-body");
            body_lbl.set_xalign(0.0);
            body_lbl.set_wrap(true);
            body_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            body_lbl.set_selectable(true);
            body_lbl.set_max_width_chars(38);
            body_lbl.set_margin_bottom(10);
            container.append(&body_lbl);

            append_meta(container, meta);
        }
    }
}

fn append_meta(container: &GtkBox, meta: &[(String, String)]) {
    if meta.is_empty() {
        return;
    }
    let box_meta = GtkBox::new(Orientation::Vertical, 4);
    box_meta.set_margin_top(6);
    for (k, v) in meta {
        let row = GtkBox::new(Orientation::Horizontal, 8);
        let kl = Label::new(Some(k));
        kl.add_css_class("krono-preview-meta-key");
        kl.set_xalign(0.0);
        kl.set_width_chars(10);

        let vl = Label::new(Some(v));
        vl.add_css_class("krono-preview-meta-val");
        vl.set_xalign(0.0);
        vl.set_hexpand(true);
        vl.set_wrap(true);
        vl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);

        row.append(&kl);
        row.append(&vl);
        box_meta.append(&row);
    }
    container.append(&box_meta);
}

fn thumb_file_for(path: &str, kind: MediaKind) -> PathBuf {
    let dir = dirs::runtime_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("krono-file-thumbs");
    let _ = fs::create_dir_all(&dir);
    let mtime = fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let tag = match kind {
        MediaKind::Pdf => "pdf",
        MediaKind::Video => "vid",
    };
    let key = sha1_hex(format!("{tag}:{path}:{mtime}").as_bytes());
    dir.join(format!("{key}.png"))
}

fn generate_media_thumb(src: &str, out_png: &Path, kind: MediaKind) -> bool {
    if out_png.is_file() {
        return true;
    }
    let tmp_png = out_png.with_extension("part.png");
    let ok = match kind {
        MediaKind::Pdf => {
            let prefix = tmp_png.with_extension("");
            let status = Command::new("pdftoppm")
                .args(["-png", "-f", "1", "-l", "1", "-scale-to", "520", "-singlefile"])
                .arg(src)
                .arg(&prefix)
                .status();
            let generated = prefix.with_extension("png");
            if status.map(|s| s.success()).unwrap_or(false) && generated.is_file() {
                fs::rename(&generated, out_png).is_ok()
            } else {
                let _ = fs::remove_file(&generated);
                false
            }
        }
        MediaKind::Video => {
            let s1 = Command::new("ffmpegthumbnailer")
                .args(["-i", src, "-o"])
                .arg(&tmp_png)
                .args(["-s", "520", "-q", "8"])
                .status();
            if s1.map(|s| s.success()).unwrap_or(false) && tmp_png.is_file() {
                fs::rename(&tmp_png, out_png).is_ok()
            } else {
                let s2 = Command::new("ffmpeg")
                    .args(["-y", "-loglevel", "error", "-ss", "00:00:03", "-i", src, "-frames:v", "1", "-vf", "scale=520:-1"])
                    .arg(&tmp_png)
                    .status();
                if s2.map(|s| s.success()).unwrap_or(false) && tmp_png.is_file() {
                    fs::rename(&tmp_png, out_png).is_ok()
                } else {
                    let _ = fs::remove_file(&tmp_png);
                    false
                }
            }
        }
    };
    ok && out_png.is_file()
}

use crate::model::{MediaKind, PreviewContent};
use crate::providers::files::resolve_file_preview;
use crate::providers::qr::render_qr_texture;
use crate::util::log_msg;
use gtk4::gdk_pixbuf::{InterpType, Pixbuf};
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, ContentFit, DrawingArea, Label, Orientation, Picture, PolicyType,
    ScrolledWindow, gdk, gio, glib,
};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

const PREVIEW_MAX_W: i32 = 760;
const PREVIEW_MAX_H: i32 = 980;
const MAX_TEX_CACHE: usize = 16;

fn scale_pixbuf_crisp(pb: &Pixbuf, max_w: i32, max_h: i32) -> Pixbuf {
    let w = pb.width();
    let h = pb.height();
    if w <= 0 || h <= 0 || (w <= max_w && h <= max_h) {
        return pb.clone();
    }
    let scale = (max_w as f64 / w as f64).min(max_h as f64 / h as f64);
    let nw = ((w as f64 * scale).round() as i32).max(1);
    let nh = ((h as f64 * scale).round() as i32).max(1);
    pb.scale_simple(nw, nh, InterpType::Hyper)
        .unwrap_or_else(|| pb.clone())
}

/// Decodes via GdkPixbuf + Lanczos/Hyper downscaling directly to avoid libglycin bloat.
fn load_crisp_texture(path: &Path) -> Option<gdk::Texture> {
    let is_svg = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("svg"))
        .unwrap_or(false);
    let pb = if is_svg {
        Pixbuf::from_file_at_scale(path, PREVIEW_MAX_W, PREVIEW_MAX_H, true).ok()?
    } else {
        let raw = Pixbuf::from_file(path).ok()?;
        scale_pixbuf_crisp(&raw, PREVIEW_MAX_W, PREVIEW_MAX_H)
    };
    Some(gdk::Texture::for_pixbuf(&pb))
}

fn cache_insert_bounded(
    tex_cache: &mut HashMap<String, gdk::Texture>,
    key: String,
    tex: gdk::Texture,
) {
    if tex_cache.len() >= MAX_TEX_CACHE {
        tex_cache.clear();
    }
    tex_cache.insert(key, tex);
}

fn make_crisp_picture(tex: &gdk::Texture) -> Picture {
    let pic = Picture::for_paintable(tex);
    pic.set_can_shrink(true);
    pic.set_content_fit(ContentFit::Contain);
    pic.set_hexpand(true);
    pic.set_vexpand(true);
    pic.set_halign(Align::Fill);
    pic.set_valign(Align::Fill);
    pic
}

static FAILED_THUMBS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn failed_set() -> &'static Mutex<HashSet<String>> {
    FAILED_THUMBS.get_or_init(|| Mutex::new(HashSet::new()))
}

pub fn update_preview(
    container: &GtkBox,
    preview: &PreviewContent,
    tex_cache: &mut HashMap<String, gtk4::gdk::Texture>,
    thumb_seq: &Arc<AtomicU64>,
    thumb_pending: &Arc<Mutex<Option<u64>>>,
    clipboard_auto_qr: bool,
) {
    let seq = thumb_seq.fetch_add(1, Ordering::SeqCst) + 1;
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }

    let resolved;
    let effective = match preview {
        PreviewContent::LazyFile(p) => {
            resolved = resolve_file_preview(p);
            &resolved
        }
        other => other,
    };

    match effective {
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
        PreviewContent::Image { path } => {
            let tex = if let Some(cached) = tex_cache.get(path) {
                Some(cached.clone())
            } else if let Some(t) = load_crisp_texture(Path::new(path)) {
                cache_insert_bounded(tex_cache, path.clone(), t.clone());
                Some(t)
            } else {
                None
            };

            if let Some(t) = tex {
                container.set_visible(true);
                container.append(&make_crisp_picture(&t));
            } else {
                container.set_visible(false);
            }
        }
        PreviewContent::ClipboardImage { id } => {
            let key = format!("clipimg:{id}");
            let tex = if let Some(cached) = tex_cache.get(&key) {
                Some(cached.clone())
            } else {
                let decoded = Command::new("cliphist")
                    .args(["decode", id])
                    .output()
                    .ok()
                    .filter(|o| o.status.success() && !o.stdout.is_empty());
                if let Some(out) = decoded {
                    let bytes = glib::Bytes::from_owned(out.stdout);
                    let stream = gio::MemoryInputStream::from_bytes(&bytes);
                    if let Ok(raw) = Pixbuf::from_stream(&stream, gio::Cancellable::NONE) {
                        let scaled = scale_pixbuf_crisp(&raw, PREVIEW_MAX_W, PREVIEW_MAX_H);
                        let t = gdk::Texture::for_pixbuf(&scaled);
                        cache_insert_bounded(tex_cache, key, t.clone());
                        Some(t)
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            if let Some(t) = tex {
                container.set_visible(true);
                container.append(&make_crisp_picture(&t));
            } else {
                container.set_visible(false);
            }
        }
        PreviewContent::LazyFile(_) => {
            container.set_visible(false);
            return;
        }
        PreviewContent::FileMedia { path, kind } => {
            if let Some(thumb_path) = find_existing_freedesktop_thumb(path) {
                log_msg(&format!("thumb cache hit: {path} -> {}", thumb_path.display()));
                let key = thumb_path.to_string_lossy().to_string();
                let tex = if let Some(cached) = tex_cache.get(&key) {
                    Some(cached.clone())
                } else if let Some(t) = load_crisp_texture(&thumb_path) {
                    cache_insert_bounded(tex_cache, key, t.clone());
                    Some(t)
                } else {
                    log_msg(&format!("thumb texture load failed: {}", thumb_path.display()));
                    None
                };
                if let Some(t) = tex {
                    container.set_visible(true);
                    container.append(&make_crisp_picture(&t));
                } else {
                    container.set_visible(false);
                }
            } else if path.contains("/mnt/")
                || failed_set()
                    .lock()
                    .map(|s| s.contains(path))
                    .unwrap_or(false)
            {
                container.set_visible(false);
            } else {
                // Preallocate preview pane space while thumbnail generates for existing media files.
                container.set_visible(true);
                let spacer = GtkBox::new(Orientation::Vertical, 0);
                spacer.set_size_request(360, 270);
                spacer.set_hexpand(true);
                spacer.set_vexpand(true);
                container.append(&spacer);

                let src_path = path.clone();
                let out_path = xx_large_freedesktop_thumb_path(path);
                let media_kind = *kind;
                let seq_ref = thumb_seq.clone();
                let pend_ref = thumb_pending.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(30));
                    if seq_ref.load(Ordering::SeqCst) != seq {
                        return;
                    }
                    log_msg(&format!("thumb spawn seq={seq} kind={media_kind:?} src={src_path}"));
                    let ok = generate_media_thumb(&src_path, &out_path, media_kind, seq, &seq_ref);
                    log_msg(&format!("thumb done seq={seq} ok={ok} out={}", out_path.display()));
                    if !ok && seq_ref.load(Ordering::SeqCst) == seq {
                        if let Ok(mut s) = failed_set().lock() {
                            s.insert(src_path);
                        }
                    }
                    if seq_ref.load(Ordering::SeqCst) == seq {
                        if let Ok(mut slot) = pend_ref.lock() {
                            *slot = Some(seq);
                        }
                    }
                });
            }
        }
        PreviewContent::ClipboardText { id, fallback_text } => {
            let decoded = if !id.is_empty() {
                Command::new("cliphist")
                    .args(["decode", id])
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .and_then(|o| String::from_utf8(o.stdout).ok())
                    .map(|s| s.trim_end_matches('\n').to_string())
                    .filter(|s| !s.is_empty())
            } else {
                None
            };
            let full_text = decoded.unwrap_or_else(|| fallback_text.clone());
            if full_text.trim().is_empty() {
                container.set_visible(false);
                return;
            }
            container.set_visible(true);

            if clipboard_auto_qr {
                if let Ok(mem_tex) = render_qr_texture(full_text.trim(), 440) {
                    let frame = GtkBox::new(Orientation::Vertical, 0);
                    frame.add_css_class("krono-qr-frame");
                    frame.set_halign(Align::Center);

                    let pic = Picture::for_paintable(&mem_tex);
                    pic.set_size_request(210, 210);
                    pic.set_content_fit(ContentFit::Contain);
                    pic.set_can_shrink(false);
                    frame.append(&pic);
                    container.append(&frame);
                }
            }

            let scroll = ScrolledWindow::new();
            scroll.add_css_class("krono-scroll");
            scroll.set_policy(PolicyType::Never, PolicyType::External);
            scroll.set_vexpand(true);
            scroll.set_hexpand(true);

            let body_lbl = Label::new(Some(&full_text));
            body_lbl.add_css_class("krono-preview-body");
            body_lbl.set_xalign(0.0);
            body_lbl.set_yalign(0.0);
            body_lbl.set_wrap(true);
            body_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            body_lbl.set_selectable(true);
            body_lbl.set_max_width_chars(38);
            scroll.set_child(Some(&body_lbl));
            container.append(&scroll);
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
            if !heading.trim().is_empty() {
                let title = Label::new(Some(heading));
                title.add_css_class("krono-preview-title");
                title.set_xalign(0.0);
                title.set_wrap(true);
                title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                container.append(&title);
            }

            let scroll = ScrolledWindow::new();
            scroll.add_css_class("krono-scroll");
            scroll.set_policy(PolicyType::Never, PolicyType::External);
            scroll.set_vexpand(true);
            scroll.set_hexpand(true);

            let body_lbl = Label::new(Some(body));
            body_lbl.add_css_class("krono-preview-body");
            body_lbl.set_xalign(0.0);
            body_lbl.set_yalign(0.0);
            body_lbl.set_wrap(true);
            body_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            body_lbl.set_selectable(true);
            body_lbl.set_max_width_chars(38);
            scroll.set_child(Some(&body_lbl));
            container.append(&scroll);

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

fn freedesktop_cache_root() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from("/tmp")).join(".cache"))
        .join("thumbnails")
}

fn freedesktop_thumb_hash(path: &str) -> String {
    let abs = if path.contains("/mnt/") {
        PathBuf::from(path)
    } else {
        fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path))
    };
    let abs_str = abs.to_string_lossy();
    let mut uri = String::from("file://");
    for b in abs_str.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                uri.push(*b as char);
            }
            _ => uri.push_str(&format!("%{b:02X}")),
        }
    }
    md5_hex(uri.as_bytes())
}

fn find_existing_freedesktop_thumb(path: &str) -> Option<PathBuf> {
    let hash = freedesktop_thumb_hash(path);
    let root = freedesktop_cache_root();
    // Require high-res xx-large/x-large (512-1024px) for local media so 128/256px thumbs are upgraded.
    let sizes: &[&str] = if path.contains("/mnt/") {
        &["xx-large", "x-large", "large", "normal"]
    } else {
        &["xx-large", "x-large"]
    };
    for size in sizes {
        let p = root.join(size).join(format!("{hash}.png"));
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn xx_large_freedesktop_thumb_path(path: &str) -> PathBuf {
    let hash = freedesktop_thumb_hash(path);
    let dir = freedesktop_cache_root().join("xx-large");
    let _ = fs::create_dir_all(&dir);
    dir.join(format!("{hash}.png"))
}

fn run_cancellable_cmd(
    mut cmd: Command,
    seq: u64,
    seq_ref: &AtomicU64,
    timeout: std::time::Duration,
) -> bool {
    let Ok(mut child) = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let start = std::time::Instant::now();
    loop {
        if seq_ref.load(Ordering::SeqCst) != seq || start.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        }
        match child.try_wait() {
            Ok(Some(st)) => return st.success(),
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(25)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

fn generate_media_thumb(
    src: &str,
    out_png: &Path,
    kind: MediaKind,
    seq: u64,
    seq_ref: &AtomicU64,
) -> bool {
    if out_png.is_file() {
        return true;
    }
    let abs_src = fs::canonicalize(src).unwrap_or_else(|_| PathBuf::from(src));
    let Some(parent) = out_png.parent() else {
        return false;
    };
    let _ = fs::create_dir_all(parent);
    let stem = out_png
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("thumb");
    let timeout = std::time::Duration::from_secs(8);

    let ok = match kind {
        MediaKind::Pdf => {
            let prefix_path = parent.join(format!(".krono_tmp_{stem}"));
            let generated = parent.join(format!(".krono_tmp_{stem}.png"));
            let mut cmd = Command::new("pdftoppm");
            cmd.args(["-png", "-f", "1", "-l", "1", "-scale-to", "1024", "-singlefile"])
                .arg(&abs_src)
                .arg(&prefix_path);
            if run_cancellable_cmd(cmd, seq, seq_ref, timeout) && generated.is_file() {
                fs::rename(&generated, out_png).is_ok()
            } else {
                let _ = fs::remove_file(&generated);
                false
            }
        }
        MediaKind::Video => {
            let tmp_png = parent.join(format!(".krono_tmp_{stem}.png"));
            let mut c1 = Command::new("ffmpegthumbnailer");
            c1.args(["-i"])
                .arg(&abs_src)
                .arg("-o")
                .arg(&tmp_png)
                .args(["-s", "1024", "-q", "9"]);
            if run_cancellable_cmd(c1, seq, seq_ref, timeout) && tmp_png.is_file() {
                fs::rename(&tmp_png, out_png).is_ok()
            } else if seq_ref.load(Ordering::SeqCst) == seq {
                let mut c2 = Command::new("ffmpeg");
                c2.args(["-y", "-loglevel", "error", "-ss", "00:00:03", "-i"])
                    .arg(&abs_src)
                    .args(["-frames:v", "1", "-vf", "scale=1024:-1"])
                    .arg(&tmp_png);
                if run_cancellable_cmd(c2, seq, seq_ref, timeout) && tmp_png.is_file() {
                    fs::rename(&tmp_png, out_png).is_ok()
                } else {
                    let _ = fs::remove_file(&tmp_png);
                    false
                }
            } else {
                let _ = fs::remove_file(&tmp_png);
                false
            }
        }
    };
    ok && out_png.is_file()
}

fn md5_hex(input: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22,
        5,  9, 14, 20, 5,  9, 14, 20, 5,  9, 14, 20, 5,  9, 14, 20,
        4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
        6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
        0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
        0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
        0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
        0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
        0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
        0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
    ];

    let mut msg = input.to_vec();
    let bit_len = (input.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let mut a0: u32 = 0x67452301;
    let mut b0: u32 = 0xefcdab89;
    let mut c0: u32 = 0x98badcfe;
    let mut d0: u32 = 0x10325476;

    for chunk in msg.chunks_exact(64) {
        let mut m = [0u32; 16];
        for i in 0..16 {
            m[i] = u32::from_le_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let temp = d;
            d = c;
            c = b;
            b = b.wrapping_add(
                a.wrapping_add(f)
                    .wrapping_add(K[i])
                    .wrapping_add(m[g])
                    .rotate_left(S[i]),
            );
            a = temp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    format!(
        "{:08x}{:08x}{:08x}{:08x}",
        a0.swap_bytes(),
        b0.swap_bytes(),
        c0.swap_bytes(),
        d0.swap_bytes()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn freedesktop_md5_matches_dolphin() {
        assert_eq!(
            md5_hex(b"file:///home/laperex/Pictures/Misc/beach%202.png"),
            "1259930f26305a03017eb84e67d127c9"
        );
        assert_eq!(
            freedesktop_thumb_hash("/home/laperex/.temp/test.pdf"),
            "2a3e8fbb414682063412f5d16fdbafb4"
        );
    }
}

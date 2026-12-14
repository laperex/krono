use crate::config::Config;
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Palette {
    pub primary: String,
    pub on_primary: String,
    pub secondary: String,
    pub background: String,
    pub surface: String,
    pub foreground: String,
    pub muted: String,
    pub urgent: String,
    pub alert: String,
    pub warn: String,
    pub success: String,
    pub alpha: f64,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            primary: "#d59298".to_string(),
            on_primary: "#000000".to_string(),
            secondary: "#8abeb7".to_string(),
            background: "#000000".to_string(),
            surface: "#090b10".to_string(),
            foreground: "#f2eef1".to_string(),
            muted: "#7f849c".to_string(),
            urgent: "#f38ba8".to_string(),
            alert: "#ff4d4d".to_string(),
            warn: "#fab387".to_string(),
            success: "#a6e3a1".to_string(),
            alpha: 0.85,
        }
    }
}

pub fn palette_path() -> PathBuf {
    dirs::state_dir()
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("/tmp"))
                .join(".local/state")
        })
        .join("theme-switch")
        .join("palette.json")
}

pub fn load_palette(cfg: &Config) -> Palette {
    let mut pal = Palette::default();
    if cfg.theme.sync_theme_switch {
        if let Ok(raw) = fs::read_to_string(palette_path()) {
            if let Ok(parsed) = serde_json::from_str::<Palette>(&raw) {
                pal = parsed;
            }
        }
    }
    if let Some(ref bg) = cfg.theme.bg_color {
        pal.background = bg.clone();
    }
    if let Some(ref surf) = cfg.theme.surface_color {
        pal.surface = surf.clone();
    }
    if let Some(alpha) = cfg.theme.alpha_override {
        pal.alpha = alpha.clamp(0.2, 1.0);
    } else {
        pal.alpha = pal.alpha.clamp(0.2, 1.0);
    }
    pal
}

pub fn hex_to_rgb(hex: &str) -> (u8, u8, u8) {
    let s = hex.trim().trim_start_matches('#');
    if s.len() == 3 {
        let chars: Vec<char> = s.chars().collect();
        let r = u8::from_str_radix(&format!("{}{}", chars[0], chars[0]), 16).unwrap_or(0);
        let g = u8::from_str_radix(&format!("{}{}", chars[1], chars[1]), 16).unwrap_or(0);
        let b = u8::from_str_radix(&format!("{}{}", chars[2], chars[2]), 16).unwrap_or(0);
        return (r, g, b);
    }
    if s.len() >= 6 {
        let r = u8::from_str_radix(&s[0..2], 16).unwrap_or(0);
        let g = u8::from_str_radix(&s[2..4], 16).unwrap_or(0);
        let b = u8::from_str_radix(&s[4..6], 16).unwrap_or(0);
        return (r, g, b);
    }
    (0, 0, 0)
}

pub fn rgba(hex: &str, alpha: f64) -> String {
    let (r, g, b) = hex_to_rgb(hex);
    let a = alpha.clamp(0.0, 1.0);
    format!("rgba({r}, {g}, {b}, {a:.2})")
}

/// Generates minimal, glassy, strict square-edge (`border-radius: 0px`) GTK4 CSS synced to `palette.json`.
pub fn build_css(pal: &Palette, cfg: &Config) -> String {
    let bg_win = rgba(&pal.background, pal.alpha);
    let bg_preview = rgba(&pal.surface, (pal.alpha * 0.30).clamp(0.10, 0.45));
    let bg_selected = rgba(&pal.primary, 0.14);
    let bg_hover = rgba(&pal.foreground, 0.05);
    let hairline = rgba(&pal.foreground, 0.09);
    let border_outer = rgba(&pal.primary, 0.45);
    let pill_bg = rgba(&pal.foreground, 0.06);
    let font = cfg.theme.font_family.replace('"', "\\\"");
    let mono = cfg.theme.mono_font_family.replace('"', "\\\"");
    let fs = cfg.theme.font_size.max(11);
    let fs_sub = (fs - 2).max(10);
    let fs_badge = (fs - 3).max(10);
    let fs_entry = cfg.theme.entry_font_size.max(12);
    let fs_glyph = fs + 1;
    let bw = cfg.theme.border_width.max(0);
    let shell_border_css = if bw == 0 {
        "border: none;".to_string()
    } else {
        let bcol = cfg
            .theme
            .border_color
            .clone()
            .unwrap_or_else(|| rgba(&pal.primary, 0.45));
        format!("border: {bw}px solid {bcol};")
    };
    let qr_border_css = if bw == 0 {
        "border: none;".to_string()
    } else {
        format!("border: 1px solid {border_outer};")
    };
    let icon_sz = cfg.window.icon_size.clamp(16, 48);
    let row_pad_v = cfg.window.row_padding_v.clamp(2, 20);
    let hdr_pad_v = cfg.window.header_padding_v.clamp(4, 24);

    format!(
        r#"
* {{
    font-family: "{font}", "Inter", "Noto Sans", sans-serif;
    font-size: {fs}px;
    border-radius: 0px;
    box-shadow: none;
    outline: none;
}}

window.krono-window {{
    background-color: transparent;
    color: {fg};
}}

.krono-shell {{
    background-color: {bg_win};
    background-image: none;
    {shell_border_css}
    padding: 0px;
}}

.krono-header {{
    background-color: transparent;
    border-bottom: 1px solid {hairline};
    padding: {hdr_pad_v}px 14px;
}}

.krono-search-icon {{
    font-family: "{mono}", sans-serif;
    color: {muted};
    font-size: {fs_entry}px;
    margin-right: 10px;
}}

.krono-mode-badge {{
    font-family: "{mono}", monospace;
    background-color: {pill_bg};
    border: 1px solid {hairline};
    color: {primary};
    font-weight: 600;
    font-size: {fs_badge}px;
    padding: 2px 7px;
    margin-right: 10px;
    letter-spacing: 0.4px;
}}

.krono-entry {{
    background-color: transparent;
    background-image: none;
    border: none;
    color: {fg};
    caret-color: {primary};
    font-size: {fs_entry}px;
    font-weight: 400;
    padding: 0px;
    min-height: 24px;
}}

.krono-entry text {{
    background-color: transparent;
    color: {fg};
}}

.krono-notice {{
    color: {success};
    font-size: {fs_badge}px;
    font-weight: 600;
    padding-left: 10px;
}}

.krono-body {{
    background-color: transparent;
}}

.krono-scroll {{
    background-color: transparent;
}}

.krono-scroll scrollbar {{
    opacity: 0;
    min-width: 0px;
    min-height: 0px;
    margin: 0px;
    padding: 0px;
}}

listview.krono-list {{
    background-color: transparent;
    padding: 4px 0px;
}}

listview.krono-list > row {{
    background-color: transparent;
    padding: 0px;
    margin: 0px 4px;
    border-left: 2px solid transparent;
}}

listview.krono-list > row:hover {{
    background-color: {bg_hover};
}}

listview.krono-list > row:selected {{
    background-color: {bg_selected};
    border-left: 2px solid {primary};
}}

.krono-row {{
    padding: {row_pad_v}px 10px;
}}

.krono-icon-tile {{
    min-width: {icon_sz}px;
    min-height: {icon_sz}px;
    margin-right: 10px;
}}

.krono-glyph-tile {{
    font-family: "{mono}", "Noto Color Emoji", sans-serif;
    background-color: {pill_bg};
    color: {primary};
    min-width: {icon_sz}px;
    min-height: {icon_sz}px;
    font-size: {fs_glyph}px;
    margin-right: 10px;
}}

.krono-row-title {{
    color: {fg};
    font-size: {fs}px;
    font-weight: 500;
}}

.krono-row-sub {{
    color: {muted};
    font-size: {fs_sub}px;
    font-weight: 400;
}}

.krono-source-tag {{
    font-family: "{mono}", monospace;
    color: {muted};
    font-size: {fs_badge}px;
    font-weight: 600;
    margin-left: 10px;
}}

.krono-tag-win {{ color: #89b4fa; }}
.krono-tag-app {{ color: {primary}; }}
.krono-tag-code {{ color: #74c7ec; }}
.krono-tag-cmd {{ color: {success}; }}
.krono-tag-shell {{ color: #a6e3a1; }}
.krono-tag-clip {{ color: {warn}; }}
.krono-tag-qr {{ color: #f9e2af; }}
.krono-tag-calc {{ color: {secondary}; }}
.krono-tag-ff {{ color: #eba0ac; }}
.krono-tag-file {{ color: #b4befe; }}
.krono-tag-ssh {{ color: #94e2d5; }}
.krono-tag-emoji {{ color: #f5c2e7; }}
.krono-tag-sys {{ color: {urgent}; }}

.krono-preview {{
    background-color: {bg_preview};
    border-left: 1px solid {hairline};
    padding: 10px;
}}

.krono-preview-title {{
    color: {fg};
    font-size: {fs_preview_title}px;
    font-weight: 600;
    margin-bottom: 6px;
}}

.krono-preview-body {{
    font-family: "{mono}", monospace;
    color: {fg};
    font-size: {fs_preview_body}px;
}}

.krono-preview-meta-key {{
    font-family: "{mono}", monospace;
    color: {muted};
    font-size: {fs_badge}px;
}}

.krono-preview-meta-val {{
    color: {fg};
    font-size: {fs_sub}px;
}}

.krono-qr-frame {{
    background-color: #ffffff;
    {qr_border_css}
    padding: 10px;
    margin: 8px 0px;
}}

.krono-emoji-zoom {{
    font-size: 64px;
    padding: 14px;
    background-color: {pill_bg};
}}

.krono-actions-bar {{
    background-color: transparent;
    border-top: 1px solid {hairline};
    padding: 8px 14px;
}}

.krono-action-pill {{
    font-family: "{mono}", monospace;
    background-color: {pill_bg};
    border: 1px solid {hairline};
    color: {fg};
    padding: 4px 10px;
    margin-right: 8px;
    font-size: {fs_sub}px;
}}

.krono-action-pill:hover, .krono-action-pill.active {{
    background-color: {primary};
    color: {on_primary};
    border-color: {primary};
}}

.krono-alt-pill {{
    padding: 3px 8px;
    margin-right: 6px;
    font-size: {fs_badge}px;
}}

.krono-hint-label {{
    font-family: "{mono}", monospace;
    color: {muted};
    font-size: {fs_badge}px;
    margin-right: 10px;
}}

.krono-empty {{
    color: {muted};
    font-size: {fs}px;
    padding: 28px;
}}
"#,
        fg = pal.foreground,
        primary = pal.primary,
        on_primary = pal.on_primary,
        secondary = pal.secondary,
        muted = pal.muted,
        warn = pal.warn,
        urgent = pal.urgent,
        success = pal.success,
        fs_preview_title = fs + 1,
        fs_preview_body = (fs - 2).max(11),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn css_enforces_square_edges_and_alpha() {
        let mut pal = Palette::default();
        pal.alpha = 0.85;
        let cfg = Config::default();
        let css = build_css(&pal, &cfg);
        assert!(css.contains("border-radius: 0px;"));
        assert!(css.contains("background-color: rgba(0, 0, 0,"));
        assert!(css.contains(".krono-header {\n    background-color: transparent;"));
        assert!(css.contains(&pal.primary));
    }
}

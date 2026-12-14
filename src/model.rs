use serde::{Deserialize, Serialize};
use std::fmt;

/// Launcher mode selected via CLI `--mode` or query prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LauncherMode {
    #[default]
    All,
    Apps,
    Windows,
    Clipboard,
    Qr,
    Calc,
    Emoji,
    Ssh,
    Firefox,
    Commands,
    Files,
    Vscode,
    Power,
    Dmenu,
}

impl LauncherMode {
    pub fn from_str_loose(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "all" | "" => Self::All,
            "app" | "apps" | "drun" => Self::Apps,
            "win" | "window" | "windows" => Self::Windows,
            "cb" | "clip" | "clipboard" => Self::Clipboard,
            "qr" | "qrcode" => Self::Qr,
            "calc" | "math" => Self::Calc,
            "emoji" | "emojis" => Self::Emoji,
            "ssh" => Self::Ssh,
            "ff" | "firefox" | "tabs" | "fftabs" => Self::Firefox,
            "cmd" | "cmds" | "command" | "commands" | "run" | "scripts" => Self::Commands,
            "file" | "files" => Self::Files,
            "code" | "vscode" => Self::Vscode,
            "sys" | "system" | "power" => Self::Power,
            "dmenu" => Self::Dmenu,
            _ => Self::All,
        }
    }

    pub fn badge_label(self) -> &'static str {
        match self {
            Self::All => "ALL",
            Self::Apps => "APPS",
            Self::Windows => "WIN",
            Self::Clipboard => "CLIP",
            Self::Qr => "QR",
            Self::Calc => "CALC",
            Self::Emoji => "EMOJI",
            Self::Ssh => "SSH",
            Self::Firefox => "FIREFOX",
            Self::Commands => "CMD",
            Self::Files => "FILES",
            Self::Vscode => "CODE",
            Self::Power => "POWER",
            Self::Dmenu => "PICK",
        }
    }

    pub fn placeholder(self) -> &'static str {
        match self {
            Self::All => "",
            Self::Apps => "apps",
            Self::Windows => "windows",
            Self::Clipboard => "clipboard",
            Self::Qr => "qr",
            Self::Calc => "calc",
            Self::Emoji => "emoji",
            Self::Ssh => "ssh",
            Self::Firefox => "firefox",
            Self::Commands => "commands",
            Self::Files => "files",
            Self::Vscode => "vscode",
            Self::Power => "power",
            Self::Dmenu => "",
        }
    }
}

impl fmt::Display for LauncherMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.badge_label())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IconSource {
    /// XDG icon theme name (e.g. "firefox", "foot", "utilities-terminal")
    ThemeName(String),
    /// Direct file path (PNG/SVG/ICO favicon or clipboard thumbnail)
    FilePath(String),
    /// Monospace Nerd Font / Unicode glyph shown inside a crisp square icon tile
    Glyph(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Pdf,
    Video,
}

#[derive(Debug, Clone)]
pub enum PreviewContent {
    None,
    QrCode {
        payload: String,
        subtitle: String,
    },
    ClipboardText {
        id: String,
        fallback_text: String,
    },
    ClipboardImage {
        id: String,
    },
    Text {
        heading: String,
        body: String,
        meta: Vec<(String, String)>,
    },
    Image {
        path: String,
    },
    FileMedia {
        path: String,
        kind: MediaKind,
    },
    LazyFile(String),
    Color {
        hex: String,
        rgb: (u8, u8, u8),
        hsl: String,
    },
    GlyphZoom {
        glyph: String,
        name: String,
        codepoint: String,
        category: String,
    },
}

#[derive(Debug, Clone)]
pub struct ActionSpec {
    pub id: String,
    pub label: String,
    pub shortcut: String,
    #[allow(dead_code)]
    pub closes_launcher: bool,
}

#[derive(Debug, Clone)]
pub struct SearchItem {
    /// Stable deduplication / frecency key
    pub id: String,
    pub provider_id: &'static str,
    pub badge: &'static str,
    pub title: String,
    pub subtitle: String,
    pub icon: IconSource,
    /// Value copied on Ctrl+C or turned into QR on Ctrl+Q
    pub copy_value: Option<String>,
    /// Data payload for execution
    pub payload: String,
    /// Score computed by QueryRouter (higher = better)
    pub score: i64,
    pub preview: PreviewContent,
    pub actions: Vec<ActionSpec>,
}

impl SearchItem {
    pub fn has_preview(&self) -> bool {
        !matches!(self.preview, PreviewContent::None)
    }
}

#[derive(Debug, Clone)]
pub enum ExecOutcome {
    Close,
    KeepOpenAndRefresh,
    CopyText(String),
    CopyQr(String),
    ShowNotice(String),
    SwitchMode(LauncherMode, String),
    DmenuPrint(String),
}

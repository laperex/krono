use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub window: WindowConfig,
    pub theme: ThemeConfig,
    pub behavior: BehaviorConfig,
    pub firefox: FirefoxConfig,
    pub terminal: String,
    pub vscode_binary: String,
    pub web_search_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowConfig {
    pub width: i32,
    pub max_height: i32,
    pub preview_width: i32,
    pub icon_size: i32,
    pub row_padding_v: i32,
    pub header_padding_v: i32,
    pub anchor_top: bool,
    pub top_margin: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeConfig {
    pub sync_theme_switch: bool,
    pub font_family: String,
    pub mono_font_family: String,
    pub font_size: i32,
    pub entry_font_size: i32,
    pub alpha_override: Option<f64>,
    pub bg_color: Option<String>,
    pub surface_color: Option<String>,
    pub border_color: Option<String>,
    pub border_width: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BehaviorConfig {
    pub max_results: usize,
    pub close_on_focus_loss: bool,
    pub show_preview_pane: bool,
    pub clipboard_auto_qr: bool,
    pub renderer: String,
    pub script_dirs: Vec<String>,
    pub enable_files_in_unified: bool,
    pub unified_include_dirs: bool,
    pub unified_modes: Vec<String>,
    pub fd_search_dir: String,
    pub fd_max_results_unified: usize,
    pub fd_exclude: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FirefoxConfig {
    pub enable_fftabs: bool,
    pub enable_places_db: bool,
    pub max_history_results: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomCommand {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub exec: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub terminal: bool,
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CommandsFile {
    #[serde(default)]
    pub command: Vec<CustomCommand>,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            width: 1280,
            max_height: 560,
            preview_width: 400,
            icon_size: 24,
            row_padding_v: 5,
            header_padding_v: 6,
            anchor_top: false, // dead-center
            top_margin: 90,
        }
    }
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            sync_theme_switch: true,
            font_family: "Adwaita Sans".to_string(),
            mono_font_family: "JetBrainsMono Nerd Font".to_string(),
            font_size: 15,
            entry_font_size: 17,
            alpha_override: Some(0.8),
            bg_color: Some("#000000".to_string()),
            surface_color: Some("#000000".to_string()),
            border_color: None,
            border_width: 0,
        }
    }
}

impl Default for BehaviorConfig {
    fn default() -> Self {
        Self {
            max_results: 150,
            close_on_focus_loss: false,
            show_preview_pane: true,
            clipboard_auto_qr: false,
            renderer: "cairo".to_string(),
            script_dirs: vec![
                "~/.local/bin/scripts".to_string(),
                "~/.local/bin".to_string(),
            ],
            enable_files_in_unified: true,
            unified_include_dirs: false,
            unified_modes: vec![
                "calc".into(),
                "windows".into(),
                "apps".into(),
                "commands".into(),
                "firefox".into(),
                "ssh".into(),
                "vscode".into(),
                "emoji".into(),
                "power".into(),
                "files".into(),
            ],
            fd_search_dir: "~".to_string(),
            fd_max_results_unified: 10,
            fd_exclude: vec![
                ".git".into(),
                "node_modules".into(),
                "target".into(),
                ".cache".into(),
                ".cargo".into(),
                "mnt".into(),
            ],
        }
    }
}

impl BehaviorConfig {
    pub fn unified_has(&self, mode: &str) -> bool {
        self.unified_modes
            .iter()
            .any(|m| m.trim().eq_ignore_ascii_case(mode))
    }
}

impl Default for FirefoxConfig {
    fn default() -> Self {
        Self {
            enable_fftabs: true,
            enable_places_db: true,
            max_history_results: 15,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            window: WindowConfig::default(),
            theme: ThemeConfig::default(),
            behavior: BehaviorConfig::default(),
            firefox: FirefoxConfig::default(),
            terminal: "foot".to_string(),
            vscode_binary: "code-insiders".to_string(),
            web_search_url: "https://duckduckgo.com/?q={query}".to_string(),
        }
    }
}

pub fn config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("~/.config"))
        .join("krono")
}

pub fn data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("~/.local/share"))
        .join("krono")
}

pub fn expand_tilde(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(path)
}

pub fn load_config() -> Config {
    let path = config_dir().join("config.toml");
    if let Ok(content) = fs::read_to_string(&path) {
        if let Ok(cfg) = toml::from_str::<Config>(&content) {
            return cfg;
        }
    }
    Config::default()
}

pub fn load_custom_commands() -> Vec<CustomCommand> {
    let path = config_dir().join("commands.toml");
    load_custom_commands_from(&path)
}

pub fn load_custom_commands_from(path: &Path) -> Vec<CustomCommand> {
    if let Ok(content) = fs::read_to_string(path) {
        if let Ok(parsed) = toml::from_str::<CommandsFile>(&content) {
            return parsed.command;
        }
    }
    Vec::new()
}

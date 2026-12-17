pub mod apps;
pub mod calc;
pub mod clipboard;
pub mod commands;
pub mod emoji;
pub mod files;
pub mod firefox;
pub mod power;
pub mod qr;
pub mod ssh;
pub mod vscode;
pub mod windows;

use crate::config::{Config, data_dir};
use crate::model::{ActionSpec, ExecOutcome, IconSource, LauncherMode, PreviewContent, SearchItem};
use crate::util::copy_text_to_clipboard;
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config as MatcherConfig, Matcher, Utf32Str};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

#[derive(Debug, Default)]
pub struct FrecencyStore {
    counts: HashMap<String, u32>,
    path: PathBuf,
}

impl FrecencyStore {
    pub fn load() -> Self {
        let path = data_dir().join("frecency.json");
        let counts = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<HashMap<String, u32>>(&s).ok())
            .unwrap_or_default();
        Self { counts, path }
    }

    pub fn boost(&self, id: &str) -> i64 {
        let c = self.counts.get(id).copied().unwrap_or(0) as i64;
        (c * 12).min(120)
    }

    pub fn record(&mut self, id: &str) {
        let entry = self.counts.entry(id.to_string()).or_insert(0);
        *entry = entry.saturating_add(1);
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.counts) {
            let _ = fs::write(&self.path, json);
        }
    }
}

pub struct AppState {
    pub cfg: RwLock<Config>,
    pub apps: RwLock<apps::AppIndex>,
    pub commands: RwLock<commands::CommandIndex>,
    pub ssh_hosts: RwLock<Vec<ssh::SshHost>>,
    pub vscode: RwLock<Vec<vscode::VscodeWorkspace>>,
    pub frecency: RwLock<FrecencyStore>,
    apps_loaded: AtomicBool,
    commands_at: RwLock<Option<Instant>>,
    ssh_loaded: AtomicBool,
    vscode_loaded: AtomicBool,
    frecency_loaded: AtomicBool,
    /// Cached per-open session snapshots for fast keystroke filtering
    pub cached_windows: RwLock<Vec<windows::WindowEntry>>,
    pub cached_tabs: RwLock<Vec<firefox::FftabEntry>>,
    pub cached_clip: RwLock<Vec<clipboard::ClipEntry>>,
    pub dmenu_lines: RwLock<Vec<String>>,
    pub dmenu_prompt: RwLock<Option<String>>,
    pub dmenu_mesg: RwLock<Option<String>>,
    pub dmenu_allow_custom: RwLock<bool>,
    pub dmenu_password: RwLock<bool>,
}

impl AppState {
    /// Lightweight constructor: loads nothing until the active mode actually needs it.
    pub fn new(cfg: Config) -> Arc<Self> {
        Arc::new(Self {
            cfg: RwLock::new(cfg),
            apps: RwLock::new(apps::AppIndex::default()),
            commands: RwLock::new(commands::CommandIndex::default()),
            ssh_hosts: RwLock::new(Vec::new()),
            vscode: RwLock::new(Vec::new()),
            frecency: RwLock::new(FrecencyStore::default()),
            apps_loaded: AtomicBool::new(false),
            commands_at: RwLock::new(None),
            ssh_loaded: AtomicBool::new(false),
            vscode_loaded: AtomicBool::new(false),
            frecency_loaded: AtomicBool::new(false),
            cached_windows: RwLock::new(Vec::new()),
            cached_tabs: RwLock::new(Vec::new()),
            cached_clip: RwLock::new(Vec::new()),
            dmenu_lines: RwLock::new(Vec::new()),
            dmenu_prompt: RwLock::new(None),
            dmenu_mesg: RwLock::new(None),
            dmenu_allow_custom: RwLock::new(false),
            dmenu_password: RwLock::new(false),
        })
    }

    pub fn ensure_apps(&self) {
        if !self.apps_loaded.swap(true, Ordering::AcqRel) {
            *self.apps.write().unwrap() = apps::AppIndex::load();
        }
    }

    pub fn ensure_commands(&self) {
        let stale = self
            .commands_at
            .read()
            .unwrap()
            .map(|t| t.elapsed() > Duration::from_secs(120))
            .unwrap_or(true);
        if stale {
            let cfg = self.cfg.read().unwrap().clone();
            *self.commands.write().unwrap() = commands::CommandIndex::load(&cfg);
            *self.commands_at.write().unwrap() = Some(Instant::now());
        }
    }

    pub fn ensure_ssh(&self) {
        if !self.ssh_loaded.swap(true, Ordering::AcqRel) {
            *self.ssh_hosts.write().unwrap() = ssh::load_ssh_hosts();
        }
    }

    pub fn ensure_vscode(&self) {
        if !self.vscode_loaded.swap(true, Ordering::AcqRel) {
            let bin = self.cfg.read().unwrap().vscode_binary.clone();
            *self.vscode.write().unwrap() = vscode::load_vscode_workspaces(&bin);
        }
    }

    pub fn ensure_frecency(&self) {
        if !self.frecency_loaded.swap(true, Ordering::AcqRel) {
            *self.frecency.write().unwrap() = FrecencyStore::load();
        }
    }

    /// Loads only the indexes required by `mode` before displaying results.
    pub fn ensure_for_mode(&self, mode: LauncherMode) {
        match mode {
            LauncherMode::All => {
                // Load desktop apps, frecency, and VS Code workspaces; PATH commands/SSH load async.
                let cfg = self.cfg.read().unwrap().clone();
                if cfg.behavior.unified_has("apps") || cfg.behavior.unified_has("windows") {
                    self.ensure_apps();
                }
                if cfg.behavior.unified_has("vscode") {
                    self.ensure_vscode();
                }
                self.ensure_frecency();
            }
            LauncherMode::Apps | LauncherMode::Windows => {
                self.ensure_apps();
                self.ensure_frecency();
            }
            LauncherMode::Commands => {
                self.ensure_commands();
                self.ensure_frecency();
            }
            LauncherMode::Ssh => {
                self.ensure_ssh();
                self.ensure_frecency();
            }
            LauncherMode::Vscode => {
                self.ensure_vscode();
            }
            LauncherMode::Emoji => {
                self.ensure_frecency();
            }
            LauncherMode::Clipboard => {
                let clip = clipboard::load_clipboard_entries(120);
                *self.cached_clip.write().unwrap() = clip;
            }
            LauncherMode::Calc
            | LauncherMode::Qr
            | LauncherMode::Firefox
            | LauncherMode::Files
            | LauncherMode::Power
            | LauncherMode::Dmenu => {}
        }
    }

    /// Refresh live desktop state asynchronously for the requested mode.
    pub fn refresh_live_for_mode(&self, mode: LauncherMode) {
        match mode {
            LauncherMode::All => {
                let cfg = self.cfg.read().unwrap().clone();
                if cfg.behavior.unified_has("commands") {
                    self.ensure_commands();
                }
                if cfg.behavior.unified_has("ssh") {
                    self.ensure_ssh();
                }
                if cfg.behavior.unified_has("vscode") {
                    self.ensure_vscode();
                }
                if cfg.behavior.unified_has("windows") {
                    let wins = windows::list_windows();
                    *self.cached_windows.write().unwrap() = wins;
                }
                if cfg.behavior.unified_has("firefox") && cfg.firefox.enable_fftabs {
                    let tabs = firefox::fetch_fftabs();
                    *self.cached_tabs.write().unwrap() = tabs;
                }
                if cfg.behavior.unified_has("clipboard") {
                    let clip = clipboard::load_clipboard_entries(120);
                    *self.cached_clip.write().unwrap() = clip;
                }
            }
            LauncherMode::Windows => {
                let wins = windows::list_windows();
                *self.cached_windows.write().unwrap() = wins;
            }
            LauncherMode::Firefox => {
                if self.cfg.read().unwrap().firefox.enable_fftabs {
                    let tabs = firefox::fetch_fftabs();
                    *self.cached_tabs.write().unwrap() = tabs;
                }
            }
            LauncherMode::Clipboard => {
                let clip = clipboard::load_clipboard_entries(120);
                *self.cached_clip.write().unwrap() = clip;
            }
            _ => {}
        }
    }

    /// Refresh live desktop state synchronously (used after mutating actions like close/delete).
    pub fn refresh_live_snapshots(&self) {
        self.refresh_live_for_mode(LauncherMode::All);
    }

    /// Free per-session transient snapshots when hiding the daemon window.
    pub fn clear_transient_snapshots(&self) {
        self.cached_windows.write().unwrap().clear();
        self.cached_tabs.write().unwrap().clear();
        self.cached_clip.write().unwrap().clear();
    }

    #[allow(dead_code)]
    pub fn reload_apps(&self) {
        *self.apps.write().unwrap() = apps::AppIndex::load();
        self.apps_loaded.store(true, Ordering::Release);
    }
}

pub fn detect_prefix_mode(raw: &str, base_mode: LauncherMode) -> (LauncherMode, &str) {
    if base_mode != LauncherMode::All {
        return (base_mode, raw);
    }
    let trimmed = raw.trim_start();
    if let Some(rest) = trimmed.strip_prefix('=') {
        return (LauncherMode::Calc, rest);
    }
    if let Some(rest) = trimmed.strip_prefix(':').or_else(|| trimmed.strip_prefix(';')) {
        return (LauncherMode::Emoji, rest);
    }
    if let Some(rest) = trimmed.strip_prefix('>').or_else(|| trimmed.strip_prefix('$')) {
        return (LauncherMode::Commands, rest);
    }
    if trimmed.starts_with('/') || trimmed.starts_with("~/") {
        return (LauncherMode::Files, trimmed);
    }

    let prefixes: &[(&str, LauncherMode)] = &[
        ("qr ", LauncherMode::Qr),
        ("cb ", LauncherMode::Clipboard),
        ("clip ", LauncherMode::Clipboard),
        ("win ", LauncherMode::Windows),
        ("w ", LauncherMode::Windows),
        ("ff ", LauncherMode::Firefox),
        ("bm ", LauncherMode::Firefox),
        ("ssh ", LauncherMode::Ssh),
        ("cmd ", LauncherMode::Commands),
        ("run ", LauncherMode::Commands),
        ("code ", LauncherMode::Vscode),
        ("f ", LauncherMode::Files),
        ("sys ", LauncherMode::Power),
        ("app ", LauncherMode::Apps),
    ];

    for (pfx, mode) in prefixes {
        if let Some(rest) = trimmed.strip_prefix(pfx) {
            return (*mode, rest);
        }
    }

    (LauncherMode::All, raw)
}

fn fuzzy_score(matcher: &mut Matcher, pattern: &Pattern, haystack: &str) -> Option<i64> {
    if pattern.atoms.is_empty() {
        return Some(100);
    }
    let mut buf = Vec::new();
    let u = Utf32Str::new(haystack, &mut buf);
    pattern.score(u, matcher).map(|s| s as i64)
}

#[derive(Clone, Copy)]
enum FieldRole {
    Primary,
    Secondary,
    Tertiary,
}

#[derive(Clone, Copy)]
struct TieredHit {
    match_score: i64,
    /// Quarter-weight multiplier (0..=4) for applying frecency boost
    frec_quarters: i64,
}

fn is_sep_byte(b: u8) -> bool {
    matches!(b, b' ' | b'-' | b'_' | b'/' | b'.' | b';' | b':' | b',' | b'(' | b')')
}

fn find_boundary_match(hay_low: &str, q_low: &str) -> (bool, bool) {
    // Returns (starts_at_boundary, bounded_both_sides_exact_token)
    let mut any_boundary = false;
    let bytes = hay_low.as_bytes();
    let mut offset = 0usize;
    while let Some(rel) = hay_low[offset..].find(q_low) {
        let start = offset + rel;
        let end = start + q_low.len();
        let left_ok = start == 0 || is_sep_byte(bytes[start - 1]);
        let right_ok = end == bytes.len() || is_sep_byte(bytes[end]);
        if left_ok && right_ok {
            return (true, true);
        }
        if left_ok {
            any_boundary = true;
        }
        offset = start + 1;
        while offset < hay_low.len() && !hay_low.is_char_boundary(offset) {
            offset += 1;
        }
    }
    (any_boundary, false)
}

fn score_single_field(
    matcher: &mut Matcher,
    pattern: &Pattern,
    q_low: &str,
    field: &str,
    role: FieldRole,
) -> Option<TieredHit> {
    let trimmed = field.trim();
    if trimmed.is_empty() {
        return None;
    }
    let raw_s = fuzzy_score(matcher, pattern, trimmed)?;
    let f_low = trimmed.to_ascii_lowercase();
    let is_short = q_low.chars().count() <= 4;

    match role {
        FieldRole::Primary => {
            if f_low == q_low {
                return Some(TieredHit {
                    match_score: raw_s + 260,
                    frec_quarters: 4,
                });
            }
            if f_low.starts_with(q_low) {
                return Some(TieredHit {
                    match_score: raw_s + 175,
                    frec_quarters: 4,
                });
            }
            let (at_bound, exact_tok) = find_boundary_match(&f_low, q_low);
            if exact_tok || at_bound {
                return Some(TieredHit {
                    match_score: raw_s + 135,
                    frec_quarters: 4,
                });
            }
            if f_low.contains(q_low) {
                return Some(TieredHit {
                    match_score: raw_s + 90,
                    frec_quarters: 4,
                });
            }
            Some(TieredHit {
                match_score: raw_s * 75 / 100,
                frec_quarters: 2,
            })
        }
        FieldRole::Secondary => {
            let (at_bound, exact_tok) = find_boundary_match(&f_low, q_low);
            if exact_tok {
                return Some(TieredHit {
                    match_score: raw_s * 85 / 100 + 115,
                    frec_quarters: 4,
                });
            }
            if at_bound || f_low.contains(q_low) {
                return Some(TieredHit {
                    match_score: raw_s * 80 / 100 + 60,
                    frec_quarters: 2,
                });
            }
            if is_short {
                return None;
            }
            Some(TieredHit {
                match_score: raw_s * 45 / 100,
                frec_quarters: 0,
            })
        }
        FieldRole::Tertiary => {
            let (at_bound, exact_tok) = find_boundary_match(&f_low, q_low);
            if exact_tok {
                return Some(TieredHit {
                    match_score: raw_s * 60 / 100 + 55,
                    frec_quarters: 1,
                });
            }
            if at_bound || f_low.contains(q_low) {
                return Some(TieredHit {
                    match_score: raw_s * 45 / 100 + 20,
                    frec_quarters: 0,
                });
            }
            if is_short {
                return None;
            }
            Some(TieredHit {
                match_score: raw_s * 30 / 100,
                frec_quarters: 0,
            })
        }
    }
}

fn score_tiered(
    matcher: &mut Matcher,
    pattern: &Pattern,
    q: &str,
    fields: &[(&str, FieldRole)],
    frec_boost: i64,
    provider_base: i64,
) -> Option<i64> {
    if pattern.atoms.is_empty() {
        return Some(100 + provider_base + frec_boost);
    }
    let q_low = q.to_ascii_lowercase();
    let mut best: Option<TieredHit> = None;
    for &(text, role) in fields {
        if let Some(hit) = score_single_field(matcher, pattern, &q_low, text, role) {
            if best
                .map(|b| hit.match_score > b.match_score)
                .unwrap_or(true)
            {
                best = Some(hit);
            }
        }
    }
    best.map(|b| provider_base + b.match_score + (frec_boost * b.frec_quarters) / 4)
}

fn push_capped(dst: &mut Vec<SearchItem>, mut bucket: Vec<SearchItem>, cap: usize) {
    bucket.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title.cmp(&b.title)));
    bucket.truncate(cap);
    dst.extend(bucket);
}

pub fn query_fast(state: &AppState, base_mode: LauncherMode, raw_query: &str) -> (LauncherMode, String, Vec<SearchItem>) {
    let (eff_mode, sub_query) = detect_prefix_mode(raw_query, base_mode);
    state.ensure_for_mode(eff_mode);
    let q = sub_query.trim();
    let cfg = state.cfg.read().unwrap().clone();
    let frec = state.frecency.read().unwrap();
    let apps_idx = state.apps.read().unwrap();

    let mut matcher = Matcher::new(MatcherConfig::DEFAULT);
    let pattern = Pattern::parse(q, CaseMatching::Ignore, Normalization::Smart);

    let mut items: Vec<SearchItem> = Vec::new();

    match eff_mode {
        LauncherMode::Dmenu => {
            let password = *state.dmenu_password.read().unwrap();
            if password {
                let dots = if raw_query.is_empty() {
                    "Type password…".to_string()
                } else {
                    "•".repeat(raw_query.chars().count())
                };
                items.push(SearchItem {
                    id: "dmenu:password".into(),
                    provider_id: "dmenu",
                    badge: "auth",
                    title: dots,
                    subtitle: "Press Enter to authenticate".into(),
                    icon: IconSource::Glyph("󰌋".into()),
                    copy_value: None,
                    payload: raw_query.to_string(),
                    score: 100,
                    preview: PreviewContent::None,
                    actions: vec![ActionSpec {
                        id: "pick".into(),
                        label: "Submit".into(),
                        shortcut: "Enter".into(),
                        closes_launcher: true,
                    }],
                });
            } else {
                let lines = state.dmenu_lines.read().unwrap();
                let allow_custom = *state.dmenu_allow_custom.read().unwrap();
                let mut scored: Vec<(usize, i64)> = Vec::new();
                for (idx, line) in lines.iter().enumerate() {
                    if let Some(s) = fuzzy_score(&mut matcher, &pattern, line) {
                        scored.push((idx, s + 100));
                    }
                }
                scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                scored.truncate(cfg.behavior.max_results);

                for (idx, score) in scored {
                    let line = &lines[idx];
                    if line.starts_with('/') || line.starts_with("~/") {
                        let mut item = files::path_to_item(line, score);
                        item.id = format!("dmenu:{idx}");
                        item.provider_id = "dmenu";
                        item.payload = line.clone();
                        items.push(item);
                    } else {
                        items.push(SearchItem {
                            id: format!("dmenu:{idx}"),
                            provider_id: "dmenu",
                            badge: "pick",
                            title: line.clone(),
                            subtitle: String::new(),
                            icon: IconSource::Glyph("󰄬".into()),
                            copy_value: Some(line.clone()),
                            payload: line.clone(),
                            score,
                            preview: PreviewContent::None,
                            actions: vec![ActionSpec {
                                id: "pick".into(),
                                label: "Select".into(),
                                shortcut: "Enter".into(),
                                closes_launcher: true,
                            }],
                        });
                    }
                }
                if allow_custom && !q.is_empty() && !lines.iter().any(|l| l == q) {
                    items.push(SearchItem {
                        id: "dmenu:custom".into(),
                        provider_id: "dmenu",
                        badge: "custom",
                        title: q.to_string(),
                        subtitle: "Use custom input".into(),
                        icon: IconSource::Glyph("󰌑".into()),
                        copy_value: Some(q.to_string()),
                        payload: q.to_string(),
                        score: 50,
                        preview: PreviewContent::None,
                        actions: vec![ActionSpec {
                            id: "pick".into(),
                            label: "Submit".into(),
                            shortcut: "Enter".into(),
                            closes_launcher: true,
                        }],
                    });
                }
            }
        }
        LauncherMode::Qr => {
            items.extend(qr::query_qr(raw_query, true));
        }
        LauncherMode::Calc => {
            items.extend(calc::query_calc(q, true));
        }
        LauncherMode::Clipboard => {
            if q.is_empty() {
                items.push(clipboard::clear_clipboard_item());
            }
            let clip = state.cached_clip.read().unwrap();
            for (idx, c) in clip.iter().enumerate() {
                if let Some(s) = fuzzy_score(&mut matcher, &pattern, &c.display) {
                    let recency_boost = (200 - idx as i64).max(0);
                    items.push(clipboard::clip_to_item(c, s + recency_boost));
                }
            }
        }
        LauncherMode::Emoji => {
            for e in emoji::EMOJIS {
                let fb = frec.boost(&format!("emoji:{}", e.glyph));
                if let Some(s) = score_tiered(
                    &mut matcher,
                    &pattern,
                    q,
                    &[
                        (e.name, FieldRole::Primary),
                        (e.keywords, FieldRole::Secondary),
                        (e.category, FieldRole::Tertiary),
                    ],
                    fb,
                    0,
                ) {
                    items.push(emoji::emoji_to_item(e, s));
                }
            }
        }
        LauncherMode::Windows => {
            let wins = state.cached_windows.read().unwrap();
            for w in wins.iter() {
                if let Some(s) = score_tiered(
                    &mut matcher,
                    &pattern,
                    q,
                    &[
                        (&w.title, FieldRole::Primary),
                        (&w.app_id, FieldRole::Secondary),
                        (&w.workspace, FieldRole::Tertiary),
                    ],
                    0,
                    300,
                ) {
                    items.push(windows::window_to_item(w, &apps_idx, s));
                }
            }
        }
        LauncherMode::Apps => {
            for a in &apps_idx.apps {
                let fb = frec.boost(&format!("app:{}", a.id));
                if let Some(s) = score_tiered(
                    &mut matcher,
                    &pattern,
                    q,
                    &[
                        (&a.name, FieldRole::Primary),
                        (&a.keywords, FieldRole::Secondary),
                        (&a.generic_name, FieldRole::Secondary),
                        (&a.exec_bin, FieldRole::Secondary),
                        (&a.comment, FieldRole::Tertiary),
                    ],
                    fb,
                    0,
                ) {
                    items.push(apps::app_to_item(a, s));
                }
            }
        }
        LauncherMode::Ssh => {
            let hosts = state.ssh_hosts.read().unwrap();
            for h in hosts.iter() {
                let fb = frec.boost(&format!("ssh:{}", h.alias));
                if let Some(s) = score_tiered(
                    &mut matcher,
                    &pattern,
                    q,
                    &[
                        (&h.alias, FieldRole::Primary),
                        (&h.hostname, FieldRole::Secondary),
                        (&h.user, FieldRole::Tertiary),
                    ],
                    fb,
                    0,
                ) {
                    items.push(ssh::ssh_to_item(h, s));
                }
            }
            if !q.is_empty() && hosts.iter().all(|h| h.alias != q) {
                let adhoc = ssh::SshHost {
                    alias: q.to_string(),
                    hostname: q.to_string(),
                    user: String::new(),
                    port: "22".to_string(),
                    source: "ad-hoc",
                };
                items.push(ssh::ssh_to_item(&adhoc, 80));
            }
        }
        LauncherMode::Firefox => {
            let tabs = state.cached_tabs.read().unwrap();
            for t in tabs.iter() {
                if let Some(s) = score_tiered(
                    &mut matcher,
                    &pattern,
                    q,
                    &[
                        (&t.title, FieldRole::Primary),
                        (&t.url, FieldRole::Tertiary),
                        (&t.profile, FieldRole::Tertiary),
                    ],
                    0,
                    400,
                ) {
                    items.push(firefox::fftab_to_item(t, s));
                }
            }
            items.extend(firefox::web_search_items(q, &cfg));
        }
        LauncherMode::Commands => {
            let cmd_idx = state.commands.read().unwrap();
            if !q.is_empty() {
                items.push(commands::shell_run_item(q, 550));
            }
            for c in &cmd_idx.user_commands {
                let fb = frec.boost(&c.id);
                if let Some(s) = score_tiered(
                    &mut matcher,
                    &pattern,
                    q,
                    &[
                        (&c.name, FieldRole::Primary),
                        (&c.keywords, FieldRole::Secondary),
                        (&c.description, FieldRole::Tertiary),
                    ],
                    fb,
                    350,
                ) {
                    items.push(commands::command_to_item(c, s));
                }
            }
            if !q.is_empty() {
                let mut bin_hits = 0usize;
                for bin in &cmd_idx.path_bins {
                    if let Some(s) = score_tiered(
                        &mut matcher,
                        &pattern,
                        q,
                        &[(bin, FieldRole::Primary)],
                        0,
                        120,
                    ) {
                        items.push(commands::shell_run_item(bin, s));
                        bin_hits += 1;
                        if bin_hits >= 15 {
                            break;
                        }
                    }
                }
            }
        }
        LauncherMode::Files => {
            // Populated asynchronously by `query_async_extras`
        }
        LauncherMode::Vscode => {
            let ws = state.vscode.read().unwrap();
            for w in ws.iter() {
                let fb = frec.boost(&format!("vscode:{}:{}", w.binary, w.path));
                if let Some(s) = score_tiered(
                    &mut matcher,
                    &pattern,
                    q,
                    &[
                        (&w.name, FieldRole::Primary),
                        (&w.path, FieldRole::Tertiary),
                    ],
                    fb,
                    250,
                ) {
                    items.push(vscode::vscode_to_item(w, s));
                }
            }
        }
        LauncherMode::Power => {
            for p in power::POWER_ACTIONS {
                if let Some(s) = score_tiered(
                    &mut matcher,
                    &pattern,
                    q,
                    &[
                        (p.title, FieldRole::Primary),
                        (p.keywords, FieldRole::Secondary),
                        (p.subtitle, FieldRole::Tertiary),
                    ],
                    0,
                    200,
                ) {
                    items.push(power::power_to_item(p, s));
                }
            }
        }
        LauncherMode::All => {
            // 1. Instant Calculator / Color / Unit result
            if cfg.behavior.unified_has("calc") {
                items.extend(calc::query_calc(q, false));
            }

            // 2. Instant QR
            if cfg.behavior.unified_has("qr") {
                items.extend(qr::query_qr(q, false));
            }

            // 3. Open Windows
            if cfg.behavior.unified_has("windows") {
                let mut win_bucket = Vec::new();
                for w in state.cached_windows.read().unwrap().iter() {
                    let boost = if q.is_empty() { 260 } else { 210 };
                    if let Some(s) = score_tiered(
                        &mut matcher,
                        &pattern,
                        q,
                        &[
                            (&w.title, FieldRole::Primary),
                            (&w.app_id, FieldRole::Secondary),
                            (&w.workspace, FieldRole::Tertiary),
                        ],
                        0,
                        boost,
                    ) {
                        win_bucket.push(windows::window_to_item(w, &apps_idx, s));
                    }
                }
                push_capped(&mut items, win_bucket, if q.is_empty() { 12 } else { 8 });
            }

            // 4. Desktop Applications
            if cfg.behavior.unified_has("apps") {
                let mut app_bucket = Vec::new();
                for a in &apps_idx.apps {
                    let fb = frec.boost(&format!("app:{}", a.id));
                    if let Some(s) = score_tiered(
                        &mut matcher,
                        &pattern,
                        q,
                        &[
                            (&a.name, FieldRole::Primary),
                            (&a.keywords, FieldRole::Secondary),
                            (&a.generic_name, FieldRole::Secondary),
                            (&a.exec_bin, FieldRole::Secondary),
                            (&a.comment, FieldRole::Tertiary),
                        ],
                        fb,
                        170,
                    ) {
                        app_bucket.push(apps::app_to_item(a, s));
                    }
                }
                push_capped(&mut items, app_bucket, if q.is_empty() { 150 } else { 50 });
            }

            // 5. User Commands, Scripts & $PATH Executables
            if cfg.behavior.unified_has("commands") {
                let mut cmd_bucket = Vec::new();
                let cmd_idx = state.commands.read().unwrap();
                for c in &cmd_idx.user_commands {
                    let fb = frec.boost(&c.id);
                    if !q.is_empty() || fb > 0 {
                        if let Some(s) = score_tiered(
                            &mut matcher,
                            &pattern,
                            q,
                            &[
                                (&c.name, FieldRole::Primary),
                                (&c.keywords, FieldRole::Secondary),
                                (&c.description, FieldRole::Tertiary),
                            ],
                            fb,
                            135,
                        ) {
                            cmd_bucket.push(commands::command_to_item(c, s));
                        }
                    }
                }
                if q.chars().count() >= 2 {
                    let mut bin_hits = 0usize;
                    for bin in &cmd_idx.path_bins {
                        if let Some(s) = score_tiered(
                            &mut matcher,
                            &pattern,
                            q,
                            &[(bin, FieldRole::Primary)],
                            0,
                            85,
                        ) {
                            cmd_bucket.push(commands::shell_run_item(bin, s));
                            bin_hits += 1;
                            if bin_hits >= 6 {
                                break;
                            }
                        }
                    }
                }
                push_capped(&mut items, cmd_bucket, if q.is_empty() { 8 } else { 10 });
            }

            // 6. Firefox Open Tabs (fftabs)
            if cfg.behavior.unified_has("firefox") {
                let mut tab_bucket = Vec::new();
                for t in state.cached_tabs.read().unwrap().iter() {
                    let boost = if q.is_empty() { 110 } else { 145 };
                    if let Some(s) = score_tiered(
                        &mut matcher,
                        &pattern,
                        q,
                        &[
                            (&t.title, FieldRole::Primary),
                            (&t.url, FieldRole::Tertiary),
                        ],
                        0,
                        boost,
                    ) {
                        tab_bucket.push(firefox::fftab_to_item(t, s));
                    }
                }
                push_capped(&mut items, tab_bucket, if q.is_empty() { 6 } else { 8 });
            }

            if !q.is_empty() {
                // 7. Clipboard History (only if enabled in unified_modes)
                if cfg.behavior.unified_has("clipboard") && q.chars().count() >= 2 {
                    let mut clip_bucket = Vec::new();
                    for (idx, c) in state.cached_clip.read().unwrap().iter().enumerate() {
                        if let Some(s) = fuzzy_score(&mut matcher, &pattern, &c.display) {
                            let recency = (40 - idx as i64).max(0);
                            clip_bucket.push(clipboard::clip_to_item(c, s + 100 + recency));
                        }
                    }
                    push_capped(&mut items, clip_bucket, 4);
                }

                // 8. SSH Hosts
                if cfg.behavior.unified_has("ssh") {
                    let mut ssh_bucket = Vec::new();
                    for h in state.ssh_hosts.read().unwrap().iter() {
                        let fb = frec.boost(&format!("ssh:{}", h.alias));
                        if let Some(s) = score_tiered(
                            &mut matcher,
                            &pattern,
                            q,
                            &[
                                (&h.alias, FieldRole::Primary),
                                (&h.hostname, FieldRole::Secondary),
                            ],
                            fb,
                            110,
                        ) {
                            ssh_bucket.push(ssh::ssh_to_item(h, s));
                        }
                    }
                    push_capped(&mut items, ssh_bucket, 3);
                }

                // 9. VS Code Workspaces
                if cfg.behavior.unified_has("vscode") {
                    let mut code_bucket = Vec::new();
                    for w in state.vscode.read().unwrap().iter() {
                        let fb = frec.boost(&format!("vscode:{}:{}", w.binary, w.path));
                        if let Some(s) = score_tiered(
                            &mut matcher,
                            &pattern,
                            q,
                            &[
                                (&w.name, FieldRole::Primary),
                                (&w.path, FieldRole::Tertiary),
                            ],
                            fb,
                            135,
                        ) {
                            code_bucket.push(vscode::vscode_to_item(w, s));
                        }
                    }
                    push_capped(&mut items, code_bucket, 3);
                }

                // 10. Emojis & Nerd Glyphs (when query >= 2 chars)
                if cfg.behavior.unified_has("emoji") && q.chars().count() >= 2 {
                    let mut emoji_bucket = Vec::new();
                    for e in emoji::EMOJIS {
                        let fb = frec.boost(&format!("emoji:{}", e.glyph));
                        if let Some(s) = score_tiered(
                            &mut matcher,
                            &pattern,
                            q,
                            &[
                                (e.name, FieldRole::Primary),
                                (e.keywords, FieldRole::Secondary),
                                (e.category, FieldRole::Tertiary),
                            ],
                            fb,
                            65,
                        ) {
                            emoji_bucket.push(emoji::emoji_to_item(e, s));
                        }
                    }
                    push_capped(&mut items, emoji_bucket, 3);
                }

                // 11. Power actions
                if cfg.behavior.unified_has("power") && q.chars().count() >= 3 {
                    let mut pwr_bucket = Vec::new();
                    for p in power::POWER_ACTIONS {
                        if let Some(s) = score_tiered(
                            &mut matcher,
                            &pattern,
                            q,
                            &[
                                (p.title, FieldRole::Primary),
                                (p.keywords, FieldRole::Secondary),
                            ],
                            0,
                            90,
                        ) {
                            pwr_bucket.push(power::power_to_item(p, s));
                        }
                    }
                    push_capped(&mut items, pwr_bucket, 2);
                }

                // 12. Web search fallback
                if cfg.behavior.unified_has("firefox") {
                    items.extend(firefox::web_search_items(q, &cfg));
                }
            }
        }
    }

    items.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title.cmp(&b.title)));
    items.truncate(cfg.behavior.max_results);

    (eff_mode, sub_query.to_string(), items)
}

/// Runs slower I/O providers (fd file search + Firefox places.sqlite) off the UI thread.
pub fn query_async_extras(cfg: &Config, eff_mode: LauncherMode, sub_query: &str) -> Vec<SearchItem> {
    let q = sub_query.trim();
    let mut extras = Vec::new();

    match eff_mode {
        LauncherMode::Files => {
            extras.extend(files::query_files(sub_query, true, cfg));
        }
        LauncherMode::Firefox => {
            if cfg.firefox.enable_places_db && q.chars().count() >= 2 {
                for p in firefox::query_places_db(q, cfg.firefox.max_history_results) {
                    extras.push(firefox::place_to_item(&p, 220 + p.visit_count.min(80)));
                }
            }
        }
        LauncherMode::All => {
            if cfg.behavior.enable_files_in_unified
                && cfg.behavior.unified_has("files")
                && q.chars().count() >= 2
            {
                extras.extend(files::query_files(q, false, cfg));
            }
            if cfg.behavior.unified_has("firefox")
                && cfg.firefox.enable_places_db
                && q.chars().count() >= 2
            {
                for p in firefox::query_places_db(q, 5) {
                    extras.push(firefox::place_to_item(&p, 95 + p.visit_count.min(40)));
                }
            }
        }
        _ => {}
    }
    extras
}

pub fn execute_item(state: &AppState, item: &SearchItem, action: &str) -> Result<ExecOutcome, String> {
    let cfg = state.cfg.read().unwrap().clone();

    if action == "qr" {
        if let Some(ref val) = item.copy_value {
            return Ok(ExecOutcome::SwitchMode(LauncherMode::Qr, val.clone()));
        }
    }

    let outcome = match item.provider_id {
        "apps" => apps::execute_app(&item.payload, action, &cfg.terminal)?,
        "windows" => windows::execute_window(&item.payload, action)?,
        "qr" => qr::execute_qr(&item.payload, action)?,
        "clipboard" => clipboard::execute_clipboard(&item.payload, action)?,
        "calc" => calc::execute_calc(&item.payload, action)?,
        "firefox" => firefox::execute_firefox(&item.payload, action)?,
        "emoji" => emoji::execute_emoji(&item.payload)?,
        "ssh" => ssh::execute_ssh(&item.payload, action, &cfg.terminal)?,
        "commands" => commands::execute_command(&item.payload, action, &cfg.terminal)?,
        "files" => files::execute_file(&item.payload, action, &cfg.terminal, &cfg.vscode_binary)?,
        "vscode" => vscode::execute_vscode(&item.payload, action)?,
        "power" => power::execute_power(&item.payload)?,
        "dmenu" => {
            if matches!(action, "folder" | "terminal" | "copy" | "vscode")
                && (item.payload.starts_with('/') || item.payload.starts_with("~/"))
            {
                files::execute_file(&item.payload, action, &cfg.terminal, &cfg.vscode_binary)?
            } else {
                ExecOutcome::DmenuPrint(item.payload.clone())
            }
        }
        _ => ExecOutcome::Close,
    };

    if matches!(
        outcome,
        ExecOutcome::Close | ExecOutcome::CopyText(_) | ExecOutcome::CopyQr(_)
    ) {
        state.frecency.write().unwrap().record(&item.id);
    }

    if let ExecOutcome::CopyText(ref txt) = outcome {
        copy_text_to_clipboard(txt)?;
        return Ok(ExecOutcome::Close);
    }
    if let ExecOutcome::CopyQr(ref txt) = outcome {
        let png = qr::render_qr_png(txt, 420)?;
        crate::util::copy_png_to_clipboard(&png)?;
        return Ok(ExecOutcome::ShowNotice("Copied QR PNG to clipboard".into()));
    }

    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_routing_works() {
        assert_eq!(detect_prefix_mode("=2+2", LauncherMode::All), (LauncherMode::Calc, "2+2"));
        assert_eq!(detect_prefix_mode(":rocket", LauncherMode::All), (LauncherMode::Emoji, "rocket"));
        assert_eq!(detect_prefix_mode(">ls -la", LauncherMode::All), (LauncherMode::Commands, "ls -la"));
        assert_eq!(detect_prefix_mode("qr hello", LauncherMode::All), (LauncherMode::Qr, "hello"));
        assert_eq!(detect_prefix_mode("ssh prod", LauncherMode::All), (LauncherMode::Ssh, "prod"));
        assert_eq!(detect_prefix_mode("ff wiki", LauncherMode::All), (LauncherMode::Firefox, "wiki"));
    }

    #[test]
    fn unified_search_hits_multiple_categories() {
        let state = AppState::new(Config::default());
        let (mode, _sub, items) = query_fast(&state, LauncherMode::All, "fire");
        assert_eq!(mode, LauncherMode::All);
        let providers: std::collections::HashSet<&str> =
            items.iter().map(|i| i.provider_id).collect();
        // Should include at least emoji (🔥) and web fallback, plus apps/commands if present
        assert!(providers.contains("emoji"));
        assert!(providers.contains("firefox"));
        assert!(!providers.contains("clipboard"));
        assert!(!Config::default().behavior.unified_has("clipboard"));
        assert!(!Config::default().behavior.unified_include_dirs);
    }

    #[test]
    fn mux_and_dotfiles_ranking_prefer_intended_matches() {
        let state = AppState::new(Config::default());
        *state.apps.write().unwrap() = apps::AppIndex {
            apps: vec![
                apps::DesktopApp {
                    id: "spotify.desktop".into(),
                    name: "Spotify".into(),
                    generic_name: "Music Player".into(),
                    comment: String::new(),
                    exec: r#"CEFSHIM_PATCHES="/home/laperex/.local/share/cefshim/cefshim.patch" spotify --uri=%u"#.into(),
                    exec_bin: apps::extract_exec_commands(
                        r#"CEFSHIM_PATCHES="/home/laperex/.local/share/cefshim/cefshim.patch" spotify --uri=%u"#,
                    ),
                    icon: "spotify".into(),
                    keywords: String::new(),
                    wm_class: "spotify".into(),
                    terminal: false,
                    desktop_path: String::new(),
                },
                apps::DesktopApp {
                    id: "legion-mux-dgpu.desktop".into(),
                    name: "Switch GPU: Dedicated (dGPU / NVIDIA)".into(),
                    generic_name: "GPU Mode Switcher".into(),
                    comment: "Switch Lenovo Legion hardware MUX to Dedicated NVIDIA GPU".into(),
                    exec: r#"foot -H -T "Legion GPU Switch: dGPU" legion-mux dgpu"#.into(),
                    exec_bin: apps::extract_exec_commands(
                        r#"foot -H -T "Legion GPU Switch: dGPU" legion-mux dgpu"#,
                    ),
                    icon: "nvidia".into(),
                    keywords: "gpu;mux;nvidia;dgpu;".into(),
                    wm_class: String::new(),
                    terminal: false,
                    desktop_path: String::new(),
                },
            ],
            wm_icon_map: HashMap::new(),
        };
        *state.commands.write().unwrap() = commands::CommandIndex {
            user_commands: vec![commands::CommandEntry {
                id: "script:system-sync".into(),
                name: "system-sync".into(),
                description: "system-sync - Continuously mirror tracked root (/) files into ~/.dotfiles/.root".into(),
                exec: "'/home/laperex/.local/bin/system-sync'".into(),
                icon: "utilities-terminal".into(),
                keywords: "script bin system-sync".into(),
                terminal: false,
                source: "script",
            }],
            path_bins: Vec::new(),
        };
        *state.vscode.write().unwrap() = vec![vscode::VscodeWorkspace {
            name: ".dotfiles".into(),
            path: "/home/laperex/.dotfiles".into(),
            binary: "code-insiders",
        }];
        {
            let mut f = state.frecency.write().unwrap();
            f.counts.insert("app:spotify.desktop".into(), 25);
            f.counts
                .insert("vscode:code-insiders:/home/laperex/.dotfiles".into(), 22);
        }
        state.apps_loaded.store(true, Ordering::Release);
        *state.commands_at.write().unwrap() = Some(Instant::now());
        state.vscode_loaded.store(true, Ordering::Release);
        state.frecency_loaded.store(true, Ordering::Release);

        let (_m, _q, mux_items) = query_fast(&state, LauncherMode::All, "mux");
        assert!(!mux_items.is_empty());
        assert_eq!(mux_items[0].id, "app:legion-mux-dgpu.desktop");

        let (_m, _q, dot_items) = query_fast(&state, LauncherMode::All, ".dotfiles");
        assert!(!dot_items.is_empty());
        assert_eq!(
            dot_items[0].id,
            "vscode:code-insiders:/home/laperex/.dotfiles"
        );
    }

    #[test]
    fn dmenu_password_masks_title_and_hides_copy_value() {
        let state = AppState::new(Config::default());
        *state.dmenu_password.write().unwrap() = true;
        let (_m, _q, items) = query_fast(&state, LauncherMode::Dmenu, "secret12");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "••••••••");
        assert_eq!(items[0].payload, "secret12");
        assert!(items[0].copy_value.is_none());
    }
}

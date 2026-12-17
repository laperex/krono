use crate::ipc::IpcCommand;
use crate::model::{ExecOutcome, IconSource, LauncherMode, SearchItem};
use crate::providers::{AppState, execute_item, query_async_extras, query_fast};
use crate::theme::{build_css, load_palette, palette_path};
use crate::ui::preview::update_preview;
use crate::util::copy_text_to_clipboard;
use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, CssProvider, Entry, EventControllerKey,
    IconTheme, Image, Label, ListScrollFlags, ListView, Orientation, PolicyType, ScrolledWindow,
    SignalListItemFactory, SingleSelection, StringList, StringObject, gdk, glib,
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub struct KronoUi {
    pub app: Application,
    pub window: ApplicationWindow,
    pub entry: Entry,
    pub search_icon: Label,
    pub mode_badge: Label,
    pub notice_label: Label,
    pub list_view: ListView,
    pub selection: SingleSelection,
    pub string_model: StringList,
    pub empty_label: Label,
    pub scroll: ScrolledWindow,
    pub preview_box: GtkBox,
    pub actions_bar: GtkBox,
    pub alt_bar: GtkBox,
    pub css_provider: CssProvider,
    pub state: Arc<AppState>,
    pub base_mode: Cell<LauncherMode>,
    pub allow_alt_filters: Cell<bool>,
    pub items: RefCell<Vec<SearchItem>>,
    pub action_drawer_open: Cell<bool>,
    pub selected_action_idx: Cell<usize>,
    pub user_moved_selection: Cell<bool>,
    pub tex_cache: RefCell<HashMap<String, gdk::Texture>>,
    pub icon_name_cache: RefCell<HashMap<String, String>>,
    pub icon_paintable_cache: RefCell<HashMap<String, gdk::Paintable>>,
    pub query_seq: Arc<AtomicU64>,
    pub async_pending: Arc<Mutex<Option<(u64, Vec<SearchItem>)>>>,
    pub live_seq: Arc<AtomicU64>,
    pub live_pending: Arc<Mutex<Option<u64>>>,
    pub thumb_seq: Arc<AtomicU64>,
    pub thumb_pending: Arc<Mutex<Option<u64>>>,
    pub sync_count: Cell<u64>,
    pub dmenu_mode: bool,
}

impl KronoUi {
    pub fn new(app: &Application, state: Arc<AppState>, dmenu_mode: bool) -> Rc<Self> {
        let cfg = state.cfg.read().unwrap().clone();

        // Install global square-edge CSS & Apple-like unhinted subpixel font smoothing
        let css_provider = CssProvider::new();
        let pal = load_palette(&cfg);
        css_provider.load_from_string(&build_css(&pal, &cfg));
        let (mut win_w, mut win_h) = (cfg.window.width, cfg.window.max_height);
        if let Some(display) = gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &css_provider,
                gtk4::STYLE_PROVIDER_PRIORITY_USER,
            );
            let settings = gtk4::Settings::for_display(&display);
            settings.set_gtk_xft_antialias(1);
            settings.set_gtk_xft_hinting(1);
            settings.set_gtk_xft_hintstyle(Some("hintslight"));
            settings.set_gtk_xft_rgba(Some("rgb"));
            if settings.find_property("gtk-hint-font-metrics").is_some() {
                settings.set_property("gtk-hint-font-metrics", false);
            }
            if let Some(mon) = display
                .monitors()
                .item(0)
                .and_then(|o| o.downcast::<gdk::Monitor>().ok())
            {
                let geom = mon.geometry();
                if geom.width() > 0 && geom.height() > 0 {
                    if win_w > geom.width() - 16 {
                        win_w = (geom.width() - 16).max(320);
                    }
                    if win_h > geom.height() - 16 {
                        win_h = (geom.height() - 16).max(240);
                    }
                }
            }
        }

        let window = ApplicationWindow::builder()
            .application(app)
            .title("krono")
            .decorated(false)
            .resizable(false)
            .default_width(win_w)
            .default_height(win_h)
            .build();
        window.add_css_class("krono-window");
        window.set_size_request(win_w, win_h);

        setup_layer_shell(&window, &cfg);

        // Root shell container (holds background alpha + border)
        let shell = GtkBox::new(Orientation::Vertical, 0);
        shell.add_css_class("krono-shell");
        shell.set_size_request(win_w, win_h);
        shell.set_hexpand(true);
        shell.set_vexpand(true);

        // Minimal glassy header: quiet icon / optional mode badge + transparent empty entry
        let header = GtkBox::new(Orientation::Horizontal, 0);
        header.add_css_class("krono-header");

        let search_icon = Label::new(Some("󰍉"));
        search_icon.add_css_class("krono-search-icon");
        header.append(&search_icon);

        let mode_badge = Label::new(None);
        mode_badge.add_css_class("krono-mode-badge");
        mode_badge.set_visible(false);
        header.append(&mode_badge);

        let entry = Entry::new();
        entry.add_css_class("krono-entry");
        entry.set_hexpand(true);
        entry.set_has_frame(false);
        entry.set_placeholder_text(None);
        header.append(&entry);

        let notice_label = Label::new(None);
        notice_label.add_css_class("krono-notice");
        notice_label.set_visible(false);
        header.append(&notice_label);

        shell.append(&header);

        // Body: Left virtualized list + Right collapsible preview pane (fixed total 960px)
        let body = GtkBox::new(Orientation::Horizontal, 0);
        body.add_css_class("krono-body");
        body.set_vexpand(true);
        body.set_hexpand(true);

        let list_col = GtkBox::new(Orientation::Vertical, 0);
        list_col.set_hexpand(true);
        list_col.set_vexpand(true);

        let string_model = StringList::new(&[]);
        let selection = SingleSelection::new(Some(string_model.clone()));
        selection.set_autoselect(true);
        selection.set_can_unselect(false);

        let factory = SignalListItemFactory::new();
        let list_view = ListView::new(Some(selection.clone()), Some(factory.clone()));
        list_view.add_css_class("krono-list");
        // Disable GTK4 single-click-activate (which enables select-on-hover and steals keyboard focus/selection)
        list_view.set_single_click_activate(false);
        list_view.set_focusable(false);

        let scroll = ScrolledWindow::new();
        scroll.add_css_class("krono-scroll");
        scroll.set_policy(PolicyType::Never, PolicyType::External);
        scroll.set_propagate_natural_width(false);
        scroll.set_propagate_natural_height(false);
        scroll.set_vexpand(true);
        scroll.set_hexpand(true);
        scroll.set_child(Some(&list_view));

        let empty_label = Label::new(Some("No matching results"));
        empty_label.add_css_class("krono-empty");
        empty_label.set_vexpand(true);
        empty_label.set_visible(false);

        list_col.append(&scroll);
        list_col.append(&empty_label);
        body.append(&list_col);

        let preview_box = GtkBox::new(Orientation::Vertical, 0);
        preview_box.add_css_class("krono-preview");
        preview_box.set_size_request(cfg.window.preview_width, -1);
        preview_box.set_hexpand(false);
        preview_box.set_vexpand(true);
        preview_box.set_visible(false);
        body.append(&preview_box);

        shell.append(&body);

        // Inline action drawer (toggled with Tab, avoids Wayland popover glitches)
        let actions_bar = GtkBox::new(Orientation::Horizontal, 0);
        actions_bar.add_css_class("krono-actions-bar");
        actions_bar.set_visible(false);
        shell.append(&actions_bar);

        // Hold-Alt filter mode hint bar (shown in unified mode while Alt is held)
        let alt_bar = GtkBox::new(Orientation::Horizontal, 0);
        alt_bar.add_css_class("krono-actions-bar");
        alt_bar.set_visible(false);
        shell.append(&alt_bar);

        window.set_child(Some(&shell));

        let ui = Rc::new(Self {
            app: app.clone(),
            window,
            entry,
            search_icon,
            mode_badge,
            notice_label,
            list_view,
            selection,
            string_model,
            empty_label,
            scroll,
            preview_box,
            actions_bar,
            alt_bar,
            css_provider,
            state,
            base_mode: Cell::new(if dmenu_mode {
                LauncherMode::Dmenu
            } else {
                LauncherMode::All
            }),
            allow_alt_filters: Cell::new(!dmenu_mode),
            items: RefCell::new(Vec::new()),
            action_drawer_open: Cell::new(false),
            selected_action_idx: Cell::new(0),
            user_moved_selection: Cell::new(false),
            tex_cache: RefCell::new(HashMap::new()),
            icon_name_cache: RefCell::new(HashMap::new()),
            icon_paintable_cache: RefCell::new(HashMap::new()),
            query_seq: Arc::new(AtomicU64::new(0)),
            async_pending: Arc::new(Mutex::new(None)),
            live_seq: Arc::new(AtomicU64::new(0)),
            live_pending: Arc::new(Mutex::new(None)),
            thumb_seq: Arc::new(AtomicU64::new(0)),
            thumb_pending: Arc::new(Mutex::new(None)),
            sync_count: Cell::new(0),
            dmenu_mode,
        });

        setup_factory(&factory, &ui);
        setup_signals(&ui);
        start_theme_watcher(&ui);
        start_async_merger(&ui);

        if !dmenu_mode {
            let ui_weak = Rc::downgrade(&ui);
            glib::idle_add_local_once(move || {
                if let Some(u) = ui_weak.upgrade() {
                    u.prewarm_app_icons();
                }
            });
        }

        ui
    }

    fn prewarm_app_icons(&self) {
        let Some(display) = gdk::Display::default() else {
            return;
        };
        let theme = IconTheme::for_display(&display);
        let icon_sz = self.state.cfg.read().unwrap().window.icon_size.clamp(16, 48);
        let (_, _, items) = query_fast(&self.state, LauncherMode::All, "");
        let mut names = self.icon_name_cache.borrow_mut();
        let mut paintables = self.icon_paintable_cache.borrow_mut();
        for it in items.iter().take(36) {
            if let IconSource::ThemeName(ref raw) = it.icon {
                let _ = lookup_or_decode_icon(&theme, raw, icon_sz, &mut names, &mut paintables);
            }
        }
    }

    pub fn reload_theme(&self) {
        let cfg = self.state.cfg.read().unwrap().clone();
        let pal = load_palette(&cfg);
        self.css_provider.load_from_string(&build_css(&pal, &cfg));
    }

    pub fn show_with_mode(&self, mode: LauncherMode, initial_query: Option<String>) {
        self.allow_alt_filters
            .set(!self.dmenu_mode && mode == LauncherMode::All);
        self.base_mode.set(mode);
        self.action_drawer_open.set(false);
        self.actions_bar.set_visible(false);
        self.alt_bar.set_visible(false);
        let is_pw = self.dmenu_mode && *self.state.dmenu_password.read().unwrap();
        self.entry.set_visibility(!is_pw);
        if let Some(ref msg) = *self.state.dmenu_mesg.read().unwrap() {
            if self.dmenu_mode && !msg.trim().is_empty() {
                self.notice_label.set_text(msg);
                self.notice_label.set_visible(true);
            } else {
                self.notice_label.set_text("");
                self.notice_label.set_visible(false);
            }
        } else {
            self.notice_label.set_text("");
            self.notice_label.set_visible(false);
        }

        let q_text = initial_query.unwrap_or_default();
        let ph = mode.placeholder();
        self.entry
            .set_placeholder_text(if ph.is_empty() { None } else { Some(ph) });
        self.user_moved_selection.set(false);
        self.entry.set_text(&q_text);
        self.entry.set_position(-1);

        self.refresh_results();

        if is_wayland_display() && gtk4_layer_shell::is_supported() {
            self.window.set_keyboard_mode(KeyboardMode::Exclusive);
        }
        self.window.set_visible(true);
        self.window.present();
        self.entry.grab_focus();

        // Refresh live snapshots asynchronously so window appears instantaneously.
        if !self.dmenu_mode
            && matches!(
                mode,
                LauncherMode::All | LauncherMode::Windows | LauncherMode::Firefox
            )
        {
            let lseq = self.live_seq.fetch_add(1, Ordering::SeqCst) + 1;
            let state_cl = self.state.clone();
            let seq_ref = self.live_seq.clone();
            let pend_ref = self.live_pending.clone();
            std::thread::spawn(move || {
                state_cl.refresh_live_for_mode(mode);
                if seq_ref.load(Ordering::SeqCst) == lseq {
                    if let Ok(mut slot) = pend_ref.lock() {
                        *slot = Some(lseq);
                    }
                }
            });
        }
    }

    pub fn hide_window(&self) {
        self.action_drawer_open.set(false);
        self.actions_bar.set_visible(false);
        self.alt_bar.set_visible(false);
        self.query_seq.fetch_add(1, Ordering::SeqCst);
        self.live_seq.fetch_add(1, Ordering::SeqCst);
        self.thumb_seq.fetch_add(1, Ordering::SeqCst);

        if is_wayland_display() && gtk4_layer_shell::is_supported() {
            self.window.set_keyboard_mode(KeyboardMode::None);
        }
        self.window.set_visible(false);

        // Release heavy preview textures & transient snapshots; keep All model warm when idle.
        while let Some(ch) = self.preview_box.first_child() {
            self.preview_box.remove(&ch);
        }
        self.preview_box.set_visible(false);
        {
            let mut cache = self.tex_cache.borrow_mut();
            cache.clear();
            cache.shrink_to_fit();
        }
        self.state.clear_transient_snapshots();
        if self.dmenu_mode || self.base_mode.get() != LauncherMode::All || !self.entry.text().is_empty() {
            self.items.borrow_mut().clear();
            self.string_model
                .splice(0, self.string_model.n_items(), &[]);
        }

        if self.dmenu_mode {
            self.app.quit();
        }
    }

    pub fn toggle_with_mode(&self, mode: LauncherMode, initial_query: Option<String>) {
        if self.window.is_visible() && self.base_mode.get() == mode && initial_query.is_none() {
            self.hide_window();
        } else {
            self.show_with_mode(mode, initial_query);
        }
    }

    pub fn refresh_results(&self) {
        self.user_moved_selection.set(false);
        self.refresh_results_inner(true);
    }

    pub fn refresh_results_live(&self) {
        let reset = !self.user_moved_selection.get();
        self.refresh_results_inner(reset);
    }

    fn refresh_results_inner(&self, reset_selection: bool) {
        let raw = self.entry.text().to_string();
        let seq = self.query_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let (eff_mode, sub_query, results) = query_fast(&self.state, self.base_mode.get(), &raw);

        if eff_mode == LauncherMode::All {
            self.search_icon.set_visible(true);
            self.mode_badge.set_visible(false);
        } else {
            self.search_icon.set_visible(false);
            let label = if eff_mode == LauncherMode::Dmenu {
                self.state
                    .dmenu_prompt
                    .read()
                    .unwrap()
                    .clone()
                    .unwrap_or_else(|| "pick".to_string())
            } else {
                eff_mode.badge_label().to_ascii_lowercase()
            };
            self.mode_badge.set_text(&label);
            self.mode_badge.set_visible(true);
        }

        self.apply_items(results, reset_selection);

        // Kick off non-blocking background fd / places.sqlite search when relevant
        let need_async = eff_mode == LauncherMode::Files
            || ((eff_mode == LauncherMode::All || eff_mode == LauncherMode::Firefox)
                && sub_query.trim().chars().count() >= 2);
        if need_async {
            let cfg = self.state.cfg.read().unwrap().clone();
            let seq_ref = self.query_seq.clone();
            let pending_ref = self.async_pending.clone();
            std::thread::spawn(move || {
                // Short debounce so fast typing skips stale fd spawns
                if eff_mode != LauncherMode::Files {
                    std::thread::sleep(std::time::Duration::from_millis(35));
                }
                if seq_ref.load(Ordering::SeqCst) != seq {
                    return;
                }
                let extras = query_async_extras(&cfg, eff_mode, &sub_query);
                if seq_ref.load(Ordering::SeqCst) == seq && !extras.is_empty() {
                    if let Ok(mut slot) = pending_ref.lock() {
                        *slot = Some((seq, extras));
                    }
                }
            });
        }
    }

    pub fn apply_items(&self, results: Vec<SearchItem>, reset_selection: bool) {
        let prev_id = if !reset_selection {
            let sel = self.selection.selected() as usize;
            self.items.borrow().get(sel).map(|i| i.id.clone())
        } else {
            None
        };

        let is_empty = results.is_empty();
        let prev_len = self.string_model.n_items() as usize;
        let same_ids = !is_empty
            && prev_len == results.len()
            && self
                .items
                .borrow()
                .iter()
                .zip(results.iter())
                .all(|(a, b)| a.id == b.id);
        let sync_before = self.sync_count.get();

        *self.items.borrow_mut() = results;
        if !same_ids {
            let indices: Vec<String> = (0..self.items.borrow().len()).map(|i| i.to_string()).collect();
            let idx_refs: Vec<&str> = indices.iter().map(String::as_str).collect();
            self.string_model
                .splice(0, self.string_model.n_items(), &idx_refs);
        }

        self.scroll.set_visible(!is_empty);
        self.empty_label.set_visible(is_empty);

        if !is_empty {
            let target_pos = prev_id
                .and_then(|id| self.items.borrow().iter().position(|it| it.id == id))
                .unwrap_or(0) as u32;
            self.selection.set_selected(target_pos);
            if reset_selection {
                self.list_view
                    .scroll_to(target_pos, ListScrollFlags::NONE, None);
            }
        }
        if self.sync_count.get() == sync_before {
            self.sync_selection_ui();
        }
    }

    pub fn merge_async_results(&self, extras: Vec<SearchItem>) {
        let max_res = self.state.cfg.read().unwrap().behavior.max_results;
        let mut merged = self.items.borrow().clone();
        let mut seen: HashSet<String> = merged.iter().map(|i| i.id.clone()).collect();
        for item in extras {
            if seen.insert(item.id.clone()) {
                merged.push(item);
            }
        }
        merged.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title.cmp(&b.title)));
        merged.truncate(max_res);
        self.apply_items(merged, !self.user_moved_selection.get());
    }

    pub fn sync_selection_ui(&self) {
        self.sync_count.set(self.sync_count.get().wrapping_add(1));
        let sel = self.selection.selected() as usize;
        let items = self.items.borrow();
        let cfg = self.state.cfg.read().unwrap();
        let show_prev = cfg.behavior.show_preview_pane;
        let clipboard_auto_qr = cfg.behavior.clipboard_auto_qr;
        drop(cfg);

        if let Some(item) = items.get(sel) {
            if show_prev && item.has_preview() {
                let mut cache = self.tex_cache.borrow_mut();
                update_preview(
                    &self.preview_box,
                    &item.preview,
                    &mut cache,
                    &self.thumb_seq,
                    &self.thumb_pending,
                    clipboard_auto_qr,
                );
            } else {
                self.preview_box.set_visible(false);
            }
            self.rebuild_actions_bar(item);
        } else {
            self.preview_box.set_visible(false);
            self.actions_bar.set_visible(false);
        }
    }

    fn rebuild_actions_bar(&self, item: &SearchItem) {
        while let Some(ch) = self.actions_bar.first_child() {
            self.actions_bar.remove(&ch);
        }
        if !self.action_drawer_open.get() || item.actions.is_empty() {
            self.actions_bar.set_visible(false);
            return;
        }
        let active = self
            .selected_action_idx
            .get()
            .min(item.actions.len().saturating_sub(1));
        self.selected_action_idx.set(active);

        let lbl = Label::new(Some("Actions:"));
        lbl.add_css_class("krono-hint-label");
        self.actions_bar.append(&lbl);

        for (idx, act) in item.actions.iter().enumerate() {
            let pill = Label::new(Some(&format!("{} ({})", act.label, act.shortcut)));
            pill.add_css_class("krono-action-pill");
            if idx == active {
                pill.add_css_class("active");
            }
            self.actions_bar.append(&pill);
        }
        self.actions_bar.set_visible(true);
    }

    pub fn switch_filter_mode(&self, target: LauncherMode) {
        let next = next_filter_mode(self.base_mode.get(), target);
        self.base_mode.set(next);
        self.action_drawer_open.set(false);
        self.actions_bar.set_visible(false);
        let ph = next.placeholder();
        self.entry
            .set_placeholder_text(if ph.is_empty() { None } else { Some(ph) });
        self.refresh_results();

        if !self.dmenu_mode
            && matches!(
                next,
                LauncherMode::All | LauncherMode::Windows | LauncherMode::Firefox
            )
        {
            let lseq = self.live_seq.fetch_add(1, Ordering::SeqCst) + 1;
            let state_cl = self.state.clone();
            let seq_ref = self.live_seq.clone();
            let pend_ref = self.live_pending.clone();
            std::thread::spawn(move || {
                state_cl.refresh_live_for_mode(next);
                if seq_ref.load(Ordering::SeqCst) == lseq {
                    if let Ok(mut slot) = pend_ref.lock() {
                        *slot = Some(lseq);
                    }
                }
            });
        }
    }

    pub fn rebuild_alt_bar(&self) {
        while let Some(ch) = self.alt_bar.first_child() {
            self.alt_bar.remove(&ch);
        }
        let lbl = Label::new(Some("Filter (Alt):"));
        lbl.add_css_class("krono-hint-label");
        self.alt_bar.append(&lbl);

        let cur = self.base_mode.get();
        for &(_key, num, name, mode) in ALT_FILTER_MODES {
            let pill = Label::new(Some(&format!("{num} {name}")));
            pill.add_css_class("krono-action-pill");
            pill.add_css_class("krono-alt-pill");
            if mode == cur {
                pill.add_css_class("active");
            }
            self.alt_bar.append(&pill);
        }
    }

    pub fn execute_selected(&self, explicit_action: Option<&str>) {
        let sel = self.selection.selected() as usize;
        let item_opt = self.items.borrow().get(sel).cloned();
        let Some(item) = item_opt else {
            return;
        };

        let action_id = if let Some(act) = explicit_action {
            act.to_string()
        } else if self.action_drawer_open.get() {
            item.actions
                .get(self.selected_action_idx.get())
                .map(|a| a.id.clone())
                .unwrap_or_default()
        } else {
            item.actions
                .first()
                .map(|a| a.id.clone())
                .unwrap_or_default()
        };

        match execute_item(&self.state, &item, &action_id) {
            Ok(ExecOutcome::Close) => self.hide_window(),
            Ok(ExecOutcome::KeepOpenAndRefresh) => {
                self.state.refresh_live_snapshots();
                self.refresh_results();
            }
            Ok(ExecOutcome::ShowNotice(msg)) => {
                self.notice_label.set_text(&msg);
                self.notice_label.set_visible(true);
            }
            Ok(ExecOutcome::SwitchMode(mode, q)) => {
                self.show_with_mode(mode, Some(q));
            }
            Ok(ExecOutcome::DmenuPrint(line)) => {
                println!("{line}");
                let _ = std::io::Write::flush(&mut std::io::stdout());
                self.hide_window();
            }
            Ok(ExecOutcome::CopyText(_)) | Ok(ExecOutcome::CopyQr(_)) => {
                self.hide_window();
            }
            Err(err) => {
                self.notice_label.set_text(&format!("Error: {err}"));
                self.notice_label.set_visible(true);
            }
        }
    }

    pub fn handle_ipc_command(&self, cmd: IpcCommand) -> String {
        match cmd {
            IpcCommand::Toggle { mode, query } => {
                self.toggle_with_mode(mode, query);
                "toggled".into()
            }
            IpcCommand::Show { mode, query } => {
                self.show_with_mode(mode, query);
                "shown".into()
            }
            IpcCommand::Hide => {
                self.hide_window();
                "hidden".into()
            }
            IpcCommand::ReloadTheme => {
                self.reload_theme();
                "reloaded".into()
            }
            IpcCommand::Ping => "pong".into(),
            IpcCommand::Quit => {
                self.app.quit();
                "quitting".into()
            }
        }
    }
}

fn is_wayland_display() -> bool {
    gdk::Display::default()
        .map(|d| d.type_().name().contains("Wayland"))
        .unwrap_or(false)
}

fn setup_layer_shell(window: &ApplicationWindow, cfg: &crate::config::Config) {
    if !is_wayland_display() || !gtk4_layer_shell::is_supported() {
        return;
    }
    window.init_layer_shell();
    window.set_namespace(Some("krono"));
    window.set_layer(Layer::Overlay);
    window.set_exclusive_zone(-1);
    window.set_keyboard_mode(KeyboardMode::None);

    // Dead-center by default, or optional top-center if user configures anchor_top = true
    window.set_anchor(Edge::Left, false);
    window.set_anchor(Edge::Right, false);
    window.set_anchor(Edge::Bottom, false);
    if cfg.window.anchor_top {
        window.set_anchor(Edge::Top, true);
        window.set_margin(Edge::Top, cfg.window.top_margin);
    } else {
        window.set_anchor(Edge::Top, false);
    }
}

fn setup_factory(factory: &SignalListItemFactory, ui: &Rc<KronoUi>) {
    let icon_sz = ui.state.cfg.read().unwrap().window.icon_size.clamp(16, 48);
    let ui_weak_setup = Rc::downgrade(ui);
    factory.connect_setup(move |_, obj| {
        let Some(list_item) = obj.downcast_ref::<gtk4::ListItem>() else {
            return;
        };
        list_item.set_focusable(false);
        let row = GtkBox::new(Orientation::Horizontal, 0);
        row.add_css_class("krono-row");

        let icon_img = Image::new();
        icon_img.add_css_class("krono-icon-tile");
        icon_img.set_pixel_size(icon_sz);

        let glyph_lbl = Label::new(None);
        glyph_lbl.add_css_class("krono-glyph-tile");
        glyph_lbl.set_halign(gtk4::Align::Center);
        glyph_lbl.set_valign(gtk4::Align::Center);
        glyph_lbl.set_visible(false);

        let text_col = GtkBox::new(Orientation::Horizontal, 10);
        text_col.set_hexpand(true);
        text_col.set_valign(gtk4::Align::Center);

        let title_lbl = Label::new(None);
        title_lbl.add_css_class("krono-row-title");
        title_lbl.set_xalign(0.0);
        title_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        let sub_lbl = Label::new(None);
        sub_lbl.add_css_class("krono-row-sub");
        sub_lbl.set_xalign(0.0);
        sub_lbl.set_hexpand(true);
        sub_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);

        text_col.append(&title_lbl);
        text_col.append(&sub_lbl);

        let badge_lbl = Label::new(None);
        badge_lbl.add_css_class("krono-source-tag");
        badge_lbl.set_valign(gtk4::Align::Center);

        row.append(&icon_img);
        row.append(&glyph_lbl);
        row.append(&text_col);
        row.append(&badge_lbl);

        let click = gtk4::GestureClick::new();
        click.set_button(1);
        let ui_weak = ui_weak_setup.clone();
        let li_weak = list_item.downgrade();
        let row_weak = row.downgrade();
        click.connect_released(move |gesture, _, x, y| {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            let (Some(u), Some(li), Some(r)) =
                (ui_weak.upgrade(), li_weak.upgrade(), row_weak.upgrade())
            else {
                return;
            };
            if x < 0.0 || y < 0.0 || x > r.width() as f64 || y > r.height() as f64 {
                return;
            }
            let pos = li.position();
            if pos != gtk4::INVALID_LIST_POSITION {
                u.user_moved_selection.set(true);
                u.selection.set_selected(pos);
                u.execute_selected(None);
            }
        });
        row.add_controller(click);

        list_item.set_child(Some(&row));
    });

    let ui_weak = Rc::downgrade(ui);
    factory.connect_bind(move |_, obj| {
        let Some(ui) = ui_weak.upgrade() else {
            return;
        };
        let icon_sz = ui.state.cfg.read().unwrap().window.icon_size.clamp(16, 48);
        let Some(list_item) = obj.downcast_ref::<gtk4::ListItem>() else {
            return;
        };
        let Some(str_obj) = list_item.item().and_then(|i| i.downcast::<StringObject>().ok()) else {
            return;
        };
        let Ok(idx) = str_obj.string().parse::<usize>() else {
            return;
        };
        let items = ui.items.borrow();
        let Some(item) = items.get(idx) else {
            return;
        };
        let Some(row) = list_item.child().and_then(|c| c.downcast::<GtkBox>().ok()) else {
            return;
        };

        let icon_img = row.first_child().and_then(|w| w.downcast::<Image>().ok());
        let glyph_lbl = icon_img
            .as_ref()
            .and_then(|w| w.next_sibling())
            .and_then(|w| w.downcast::<Label>().ok());
        let text_col = glyph_lbl
            .as_ref()
            .and_then(|w| w.next_sibling())
            .and_then(|w| w.downcast::<GtkBox>().ok());
        let badge_lbl = text_col
            .as_ref()
            .and_then(|w| w.next_sibling())
            .and_then(|w| w.downcast::<Label>().ok());

        if let (Some(img), Some(gl)) = (icon_img, glyph_lbl) {
            match &item.icon {
                IconSource::Glyph(g) => {
                    img.set_visible(false);
                    gl.set_text(g);
                    gl.set_visible(true);
                }
                IconSource::FilePath(p) => {
                    gl.set_visible(false);
                    let mut cache = ui.tex_cache.borrow_mut();
                    let tex = cache.get(p).cloned().or_else(|| {
                        let pb = gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(
                            p,
                            icon_sz * 2,
                            icon_sz * 2,
                            true,
                        )
                        .ok()?;
                        let t = gdk::Texture::for_pixbuf(&pb);
                        if cache.len() >= 48 {
                            cache.clear();
                        }
                        cache.insert(p.clone(), t.clone());
                        Some(t)
                    });
                    if let Some(t) = tex {
                        img.set_paintable(Some(&t));
                    } else {
                        img.set_icon_name(Some("application-x-executable"));
                    }
                    img.set_visible(true);
                }
                IconSource::ThemeName(name) => {
                    gl.set_visible(false);
                    if let Some(cached) = ui.icon_paintable_cache.borrow().get(name).cloned() {
                        img.set_paintable(Some(&cached));
                    } else if let Some(display) = gdk::Display::default() {
                        let theme = IconTheme::for_display(&display);
                        let mut names = ui.icon_name_cache.borrow_mut();
                        let mut cache = ui.icon_paintable_cache.borrow_mut();
                        let paintable = lookup_or_decode_icon(&theme, name, icon_sz, &mut names, &mut cache);
                        img.set_paintable(Some(&paintable));
                    } else {
                        img.set_icon_name(Some(name));
                    }
                    img.set_visible(true);
                }
            }
        }

        if let Some(tc) = text_col {
            if let Some(tl) = tc.first_child().and_then(|w| w.downcast::<Label>().ok()) {
                tl.set_text(&item.title);
            }
            if let Some(sl) = tc.last_child().and_then(|w| w.downcast::<Label>().ok()) {
                if item.subtitle.is_empty() {
                    sl.set_visible(false);
                } else {
                    sl.set_text(&item.subtitle);
                    sl.set_visible(true);
                }
            }
        }

        if let Some(bd) = badge_lbl {
            let label = item.badge.to_ascii_lowercase();
            bd.set_text(&label);
            for cls in BADGE_CLASSES {
                bd.remove_css_class(cls);
            }
            bd.add_css_class(badge_css_class(&label));
        }
    });
}

const BADGE_CLASSES: &[&str] = &[
    "krono-tag-win",
    "krono-tag-app",
    "krono-tag-code",
    "krono-tag-cmd",
    "krono-tag-shell",
    "krono-tag-clip",
    "krono-tag-qr",
    "krono-tag-calc",
    "krono-tag-ff",
    "krono-tag-file",
    "krono-tag-ssh",
    "krono-tag-emoji",
    "krono-tag-sys",
];

fn badge_css_class(label: &str) -> &'static str {
    match label {
        "win" => "krono-tag-win",
        "app" => "krono-tag-app",
        "code" => "krono-tag-code",
        "cmd" | "script" => "krono-tag-cmd",
        "shell" => "krono-tag-shell",
        "clip" => "krono-tag-clip",
        "qr" => "krono-tag-qr",
        "calc" | "unit" | "conv" | "color" => "krono-tag-calc",
        "ff tab" | "ff bm" | "ff hist" | "web" => "krono-tag-ff",
        "file" | "dir" | "pdf" | "video" => "krono-tag-file",
        "ssh" => "krono-tag-ssh",
        "emoji" => "krono-tag-emoji",
        "sys" => "krono-tag-sys",
        _ => "krono-tag-app",
    }
}

fn lookup_or_decode_icon(
    theme: &IconTheme,
    name: &str,
    icon_sz: i32,
    name_cache: &mut HashMap<String, String>,
    tex_cache: &mut HashMap<String, gdk::Paintable>,
) -> gdk::Paintable {
    if let Some(cached) = tex_cache.get(name) {
        return cached.clone();
    }
    let resolved = name_cache
        .entry(name.to_string())
        .or_insert_with(|| resolve_icon_name_with_theme(theme, name))
        .clone();
    let icon_p = theme.lookup_icon(
        &resolved,
        &[],
        icon_sz,
        2,
        gtk4::TextDirection::Ltr,
        gtk4::IconLookupFlags::empty(),
    );
    let paintable: gdk::Paintable = icon_p
        .file()
        .and_then(|f| f.path())
        .and_then(|p| {
            gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(&p, icon_sz * 2, icon_sz * 2, true)
                .ok()
                .map(|pb| gdk::Texture::for_pixbuf(&pb).upcast::<gdk::Paintable>())
        })
        .unwrap_or_else(|| icon_p.upcast::<gdk::Paintable>());
    if tex_cache.len() >= 256 {
        tex_cache.clear();
    }
    tex_cache.insert(name.to_string(), paintable.clone());
    paintable
}

fn resolve_icon_name_with_theme(theme: &IconTheme, name: &str) -> String {
    if theme.has_icon(name) {
        return name.to_string();
    }
    let lower = name.to_ascii_lowercase();
    if theme.has_icon(&lower) {
        return lower;
    }
    if let Some(short) = lower.rsplit('.').next() {
        if theme.has_icon(short) {
            return short.to_string();
        }
    }
    "application-x-executable".to_string()
}

fn setup_signals(ui: &Rc<KronoUi>) {
    let ui_weak = Rc::downgrade(ui);
    ui.entry.connect_changed(move |_| {
        if let Some(u) = ui_weak.upgrade() {
            u.refresh_results();
        }
    });

    let ui_weak = Rc::downgrade(ui);
    ui.selection.connect_selection_changed(move |_, _, _| {
        if let Some(u) = ui_weak.upgrade() {
            u.sync_selection_ui();
        }
    });

    let ui_weak = Rc::downgrade(ui);
    ui.list_view.connect_activate(move |_, pos| {
        if let Some(u) = ui_weak.upgrade() {
            u.selection.set_selected(pos);
            u.execute_selected(None);
        }
    });

    let key_ctrl = EventControllerKey::new();
    key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let ui_weak = Rc::downgrade(ui);
    key_ctrl.connect_key_pressed(move |_, key, _, mods| {
        let Some(u) = ui_weak.upgrade() else {
            return glib::Propagation::Proceed;
        };

        let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
        let alt = mods.contains(gdk::ModifierType::ALT_MASK);
        let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);

        if key == gdk::Key::Escape {
            if u.action_drawer_open.get() {
                u.action_drawer_open.set(false);
                u.sync_selection_ui();
            } else {
                u.hide_window();
            }
            return glib::Propagation::Stop;
        }

        if key == gdk::Key::Tab {
            let open = !u.action_drawer_open.get();
            u.action_drawer_open.set(open);
            u.selected_action_idx.set(0);
            u.sync_selection_ui();
            return glib::Propagation::Stop;
        }

        if u.action_drawer_open.get() && (key == gdk::Key::Left || key == gdk::Key::Right) {
            let sel = u.selection.selected() as usize;
            let len = u
                .items
                .borrow()
                .get(sel)
                .map(|i| i.actions.len())
                .unwrap_or(0);
            if len > 0 {
                let cur = u.selected_action_idx.get();
                let next = if key == gdk::Key::Right {
                    (cur + 1) % len
                } else {
                    (cur + len - 1) % len
                };
                u.selected_action_idx.set(next);
                u.sync_selection_ui();
            }
            return glib::Propagation::Stop;
        }

        if key == gdk::Key::Down || (ctrl && (key == gdk::Key::n || key == gdk::Key::j)) {
            move_selection(&u, 1);
            return glib::Propagation::Stop;
        }
        if key == gdk::Key::Up || (ctrl && (key == gdk::Key::p || key == gdk::Key::k)) {
            move_selection(&u, -1);
            return glib::Propagation::Stop;
        }
        if key == gdk::Key::Page_Down {
            move_selection(&u, 8);
            return glib::Propagation::Stop;
        }
        if key == gdk::Key::Page_Up {
            move_selection(&u, -8);
            return glib::Propagation::Stop;
        }

        if key == gdk::Key::Return || key == gdk::Key::KP_Enter {
            if shift {
                // Secondary terminal / alternate action
                let sel = u.selection.selected() as usize;
                let act = u
                    .items
                    .borrow()
                    .get(sel)
                    .and_then(|it| it.actions.get(1).map(|a| a.id.clone()));
                u.execute_selected(act.as_deref());
            } else {
                u.execute_selected(None);
            }
            return glib::Propagation::Stop;
        }

        if ctrl && (key == gdk::Key::q || key == gdk::Key::Q) {
            if u.base_mode.get() == LauncherMode::Qr {
                let txt = u.entry.text().to_string();
                u.show_with_mode(LauncherMode::All, Some(txt));
            } else {
                let raw = u.entry.text().to_string();
                let txt = if !raw.trim().is_empty() {
                    Some(raw.trim().to_string())
                } else {
                    let sel = u.selection.selected() as usize;
                    u.items
                        .borrow()
                        .get(sel)
                        .and_then(|it| it.copy_value.clone())
                        .or_else(crate::providers::qr::current_clipboard_text)
                };
                u.show_with_mode(LauncherMode::Qr, txt);
            }
            return glib::Propagation::Stop;
        }

        if ctrl && (key == gdk::Key::s || key == gdk::Key::S) {
            u.execute_selected(Some("save_png"));
            return glib::Propagation::Stop;
        }

        if ctrl && (key == gdk::Key::c || key == gdk::Key::C) {
            // If no text is selected in entry, copy the selected item's copy_value
            if u.entry.selection_bounds().is_none() {
                let sel = u.selection.selected() as usize;
                if let Some(val) = u.items.borrow().get(sel).and_then(|it| it.copy_value.clone()) {
                    let _ = copy_text_to_clipboard(&val);
                    u.hide_window();
                    return glib::Propagation::Stop;
                }
            }
        }

        if alt && (key == gdk::Key::o || key == gdk::Key::O) {
            let sel = u.selection.selected() as usize;
            let has_folder = u
                .items
                .borrow()
                .get(sel)
                .map(|it| it.actions.iter().any(|a| a.id == "folder"))
                .unwrap_or(false);
            if has_folder {
                u.execute_selected(Some("folder"));
                return glib::Propagation::Stop;
            }
        }

        if alt && (key == gdk::Key::v || key == gdk::Key::V) {
            let sel = u.selection.selected() as usize;
            let has_vscode = u
                .items
                .borrow()
                .get(sel)
                .map(|it| it.actions.iter().any(|a| a.id == "vscode"))
                .unwrap_or(false);
            if has_vscode {
                u.execute_selected(Some("vscode"));
                return glib::Propagation::Stop;
            }
        }

        if alt && (key == gdk::Key::d || key == gdk::Key::D || key == gdk::Key::Delete) {
            let sel = u.selection.selected() as usize;
            let prov = u
                .items
                .borrow()
                .get(sel)
                .map(|it| it.provider_id);
            let act = match prov {
                Some("clipboard") => Some("delete"),
                Some("windows") => Some("close"),
                Some("firefox") => Some("close_tab"),
                _ => None,
            };
            if let Some(a) = act {
                u.execute_selected(Some(a));
                return glib::Propagation::Stop;
            }
        }

        if u.allow_alt_filters.get() && (key == gdk::Key::Alt_L || key == gdk::Key::Alt_R) {
            u.rebuild_alt_bar();
            u.alt_bar.set_visible(true);
            return glib::Propagation::Proceed;
        }

        if alt {
            if u.allow_alt_filters.get() {
                if let Some(target_mode) = alt_key_to_filter_mode(key) {
                    u.switch_filter_mode(target_mode);
                    u.rebuild_alt_bar();
                    u.alt_bar.set_visible(true);
                    return glib::Propagation::Stop;
                }
            }
        }

        glib::Propagation::Proceed
    });

    let ui_weak_rel = Rc::downgrade(ui);
    key_ctrl.connect_key_released(move |_, key, _, _| {
        let Some(u) = ui_weak_rel.upgrade() else {
            return;
        };
        if key == gdk::Key::Alt_L || key == gdk::Key::Alt_R {
            u.alt_bar.set_visible(false);
        }
    });

    ui.window.add_controller(key_ctrl);

    let ui_weak = Rc::downgrade(ui);
    ui.window.connect_close_request(move |_| {
        if let Some(u) = ui_weak.upgrade() {
            u.hide_window();
        }
        glib::Propagation::Stop
    });
}

fn move_selection(ui: &KronoUi, delta: i32) {
    let total = ui.string_model.n_items();
    if total == 0 {
        return;
    }
    let cur = ui.selection.selected() as i32;
    let next = (cur + delta).rem_euclid(total as i32) as u32;
    ui.user_moved_selection.set(true);
    ui.selection.set_selected(next);
    ui.list_view
        .scroll_to(next, ListScrollFlags::NONE, None);
    ui.entry.grab_focus();
}

fn start_theme_watcher(ui: &Rc<KronoUi>) {
    use std::sync::atomic::{AtomicBool, Ordering};
    let p_path = palette_path();
    let Some(parent) = p_path.parent().map(|p| p.to_path_buf()) else {
        return;
    };
    if !parent.exists() {
        return;
    }
    let dirty = Arc::new(AtomicBool::new(false));
    let dirty_bg = dirty.clone();
    std::thread::spawn(move || {
        let (tx, rx) = std::sync::mpsc::channel();
        let Ok(mut watcher) = RecommendedWatcher::new(tx, notify::Config::default()) else {
            return;
        };
        if watcher.watch(&parent, RecursiveMode::NonRecursive).is_err() {
            return;
        }
        for res in rx {
            if let Ok(ev) = res {
                if matches!(ev.kind, EventKind::Modify(_) | EventKind::Create(_)) {
                    dirty_bg.store(true, Ordering::Relaxed);
                }
            }
        }
    });

    let ui_weak = Rc::downgrade(ui);
    glib::timeout_add_local(std::time::Duration::from_millis(300), move || {
        let Some(u) = ui_weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if dirty.swap(false, Ordering::Relaxed) {
            u.reload_theme();
        }
        glib::ControlFlow::Continue
    });
}

fn start_async_merger(ui: &Rc<KronoUi>) {
    let ui_weak = Rc::downgrade(ui);
    glib::timeout_add_local(std::time::Duration::from_millis(30), move || {
        let Some(u) = ui_weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if !u.window.is_visible() {
            return glib::ControlFlow::Continue;
        }
        let live_ready = u
            .live_pending
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        if let Some(lseq) = live_ready {
            if lseq == u.live_seq.load(Ordering::SeqCst) {
                u.refresh_results_live();
            }
        }
        let pending = u
            .async_pending
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        if let Some((seq, extras)) = pending {
            if seq == u.query_seq.load(Ordering::SeqCst) {
                u.merge_async_results(extras);
            }
        }
        let thumb_ready = u
            .thumb_pending
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        if let Some(tseq) = thumb_ready {
            if tseq == u.thumb_seq.load(Ordering::SeqCst) {
                u.sync_selection_ui();
            }
        }
        glib::ControlFlow::Continue
    });
}

const ALT_FILTER_MODES: &[(gdk::Key, &str, &str, LauncherMode)] = &[
    (gdk::Key::_0, "0", "All", LauncherMode::All),
    (gdk::Key::_1, "1", "Win", LauncherMode::Windows),
    (gdk::Key::_2, "2", "App", LauncherMode::Apps),
    (gdk::Key::_3, "3", "Cmd", LauncherMode::Commands),
    (gdk::Key::_4, "4", "FF", LauncherMode::Firefox),
    (gdk::Key::_5, "5", "Clip", LauncherMode::Clipboard),
    (gdk::Key::_6, "6", "File", LauncherMode::Files),
    (gdk::Key::_7, "7", "Code", LauncherMode::Vscode),
    (gdk::Key::_8, "8", "SSH", LauncherMode::Ssh),
    (gdk::Key::_9, "9", "Emoji", LauncherMode::Emoji),
];

fn alt_key_to_filter_mode(key: gdk::Key) -> Option<LauncherMode> {
    if let Some(&(_, _, _, m)) = ALT_FILTER_MODES.iter().find(|&&(k, _, _, _)| k == key) {
        return Some(m);
    }
    match key {
        gdk::Key::KP_0 => Some(LauncherMode::All),
        gdk::Key::KP_1 => Some(LauncherMode::Windows),
        gdk::Key::KP_2 => Some(LauncherMode::Apps),
        gdk::Key::KP_3 => Some(LauncherMode::Commands),
        gdk::Key::KP_4 => Some(LauncherMode::Firefox),
        gdk::Key::KP_5 => Some(LauncherMode::Clipboard),
        gdk::Key::KP_6 => Some(LauncherMode::Files),
        gdk::Key::KP_7 => Some(LauncherMode::Vscode),
        gdk::Key::KP_8 => Some(LauncherMode::Ssh),
        gdk::Key::KP_9 => Some(LauncherMode::Emoji),
        _ => None,
    }
}

fn next_filter_mode(current: LauncherMode, target: LauncherMode) -> LauncherMode {
    if target != LauncherMode::All && current == target {
        LauncherMode::All
    } else {
        target
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alt_filter_mapping_and_toggle_work() {
        assert_eq!(alt_key_to_filter_mode(gdk::Key::_1), Some(LauncherMode::Windows));
        assert_eq!(alt_key_to_filter_mode(gdk::Key::_2), Some(LauncherMode::Apps));
        assert_eq!(alt_key_to_filter_mode(gdk::Key::_7), Some(LauncherMode::Vscode));
        assert_eq!(alt_key_to_filter_mode(gdk::Key::_0), Some(LauncherMode::All));
        assert_eq!(next_filter_mode(LauncherMode::All, LauncherMode::Windows), LauncherMode::Windows);
        assert_eq!(next_filter_mode(LauncherMode::Windows, LauncherMode::Windows), LauncherMode::All);
        assert_eq!(next_filter_mode(LauncherMode::Windows, LauncherMode::Apps), LauncherMode::Apps);
    }
}

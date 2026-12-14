# `krono` Technical Design Document

## 1. Design Philosophy & Goals

`krono` was designed to eliminate the compromises found across existing Wayland launchers when running across **Niri** and **KDE Plasma Wayland** on a high-DPI (`2560×1600`) desktop:

1. **Zero UI Glitches & Strict Square Geometry:** No GTK4 CSD shadows, no rounded corners (`border-radius: 0px` globally), no floating `GtkPopover` menus (which suffer Wayland clipping/focus-grab bugs), and no outer window resizing when the preview pane opens or closes.
2. **Sub-10ms Response:** Persistent user daemon keeping `.desktop` entries, `$PATH` executables, SSH hosts, VS Code workspaces, theme CSS, and decoded icon/favicon textures warm in RAM.
3. **KRunner × Dux Shell UX:** Single-line compact Milou/KRunner-density rows (`24px` `@2x` icons, inline title + muted subtitle) inside a minimal, transparent dark-glass shell (`#000000`, `0.8` alpha) with a collapsible right-hand context preview pane.
4. **Zero-Latency Typing Under Heavy I/O:** Fast in-memory providers render synchronously in `< 2 ms`, while `fd` file searches and `places.sqlite` queries run asynchronously off the UI thread with monotonic generation-token cancellation.

---

## 2. System Architecture

```mermaid
flowchart TB
    CLI["CLI Client (krono toggle / show / dmenu)"] -->|Unix Socket JSON IPC| Daemon["krono daemon ($XDG_RUNTIME_DIR/krono.sock)"]
    Daemon --> MainThread["GTK4 Main Loop (DAEMON_UI thread_local)"]
    MainThread --> LayerShell["gtk4-layer-shell Overlay\n(1280x560, border-radius: 0px)"]
    Watcher["notify File Watcher\n(palette.json)"] -->|AtomicBool poll| MainThread

    MainThread -->|Keystroke| Router["QueryRouter (query_fast < 2ms)"]
    Router --> FastProviders["Fast Providers\n(Calc, QR, Windows, Apps, Commands, fftabs, Cliphist, SSH, VSCode, Emoji, Power)"]
    MainThread -->|Query >= 2 chars| AsyncWorker["Debounced Worker Thread (AtomicU64 seq)"]
    AsyncWorker --> SlowProviders["Slow I/O Providers\n(fd File Search + Firefox places.sqlite)"]
    SlowProviders -->|Mutex<Option<(seq, items)>>| Merger["30ms GLib Merger -> ListView"]
```

### Module Layout

| File | Responsibility |
| :--- | :--- |
| `src/main.rs` | CLI parsing, auto-daemon spawning, `dmenu` runner, Unix socket IPC server |
| `src/ipc.rs` | `IpcCommand` / `IpcReply` serde JSON protocol over `$XDG_RUNTIME_DIR/krono.sock` |
| `src/config.rs` | `config.toml` & `commands.toml` deserialization with defaults |
| `src/theme.rs` | `palette.json` loader + overrides, strict `0px` CSS generator, category tag classes |
| `src/model.rs` | Core `LauncherMode`, `SearchItem`, `IconSource`, `PreviewContent`, `ExecOutcome` |
| `src/util.rs` | `wl-copy` / `xclip` text & PNG clipboard helpers, `foot`/terminal/detached spawners |
| `src/providers/mod.rs` | `AppState`, `FrecencyStore`, `detect_prefix_mode`, `query_fast`, `query_async_extras`, `execute_item` |
| `src/providers/*.rs` | 12 self-contained search & execution providers |
| `src/ui/window.rs` | Persistent `ApplicationWindow`, `gtk4-layer-shell`, `ListView` factory, keyboard controller, async merger |
| `src/ui/preview.rs` | Context preview renderer (QR texture, image `Picture`, Cairo color swatch, glyph zoom, text metadata) |

---

## 3. Wayland Layer-Shell Lifecycle & Thread Safety

### Layer-Shell Configuration
In `setup_layer_shell`:
- `Layer::Overlay` places `krono` above tiled/floating windows and bars.
- `set_exclusive_zone(-1)` prevents bars from shifting dead-center alignment.
- `Edge::{Left, Right, Top, Bottom}` are `false` by default (dead-center); `anchor_top = true` enables `Edge::Top` with `top_margin`.
- `KeyboardMode::Exclusive` is acquired **only while visible**, and reset to `KeyboardMode::None` on `hide_window()` so keystrokes never leak or lock compositor focus.
- Fixed outer size (`1280×560`) is enforced on both `ApplicationWindow` and root `.krono-shell` `GtkBox`, with `ScrolledWindow::set_propagate_natural_width/height(false)` and `PolicyType::External` (hidden scrollbar, wheel/keyboard scrolling preserved).

### Thread-Safe GTK4 Dispatch
`Rc<KronoUi>` is non-`Send` and stays strictly on the GTK main thread via `thread_local! { static DAEMON_UI: RefCell<Option<Rc<KronoUi>>> }`:
- Background IPC socket reader sends `IpcCommand` into `glib::MainContext::default().invoke(...)`, which reads `DAEMON_UI` on the main thread and replies over an `mpsc` channel.
- Background `notify` theme watcher sets an `Arc<AtomicBool>` polled every `300 ms` on the main thread (zero cross-thread `Rc` cloning).

---

## 4. Query Routing, Scoring & Async Pipeline

### Two-Stage Query Execution
1. **Prefix Resolution (`detect_prefix_mode`):**
   - If `base_mode != All`, stays locked to `base_mode`.
   - Otherwise checks symbol prefixes (`=`, `:`, `;`, `>`, `$`, `/`, `~/`) and keyword prefixes (`qr `, `cb `, `clip `, `win `, `w `, `ff `, `bm `, `ssh `, `cmd `, `run `, `code `, `f `, `sys `, `app `).
2. **Synchronous Fast Pass (`query_fast`):**
   - Refreshes live snapshots (open windows, `fftabs`, `cliphist`, scripts) once per `show_with_mode` open—not per keystroke.
   - Uses `nucleo_matcher::Matcher` (`CaseMatching::Ignore`, `Normalization::Smart`) across cached datasets.
   - In `All` mode, each category passes through `push_capped(dst, bucket, cap)` so high-volume sources (e.g. `apps`: 150 empty / 50 search) never starve `windows`, `commands`, `fftabs`, `clipboard`, `ssh`, `vscode`, `emoji`, or `power`.
   - `FrecencyStore` (`~/.local/share/krono/frecency.json`) increments on execution and adds `min(count * 18, 240)` to ranking.
3. **Asynchronous Slow I/O Pass (`query_async_extras`):**
   - Triggered when `eff_mode == Files`, or when `eff_mode` is `All`/`Firefox` and `query.chars().count() >= 2`.
   - Increments `query_seq: Arc<AtomicU64>`. Worker thread debounces `35 ms` in `All`/`Firefox` mode, checks `seq`, runs `fd --fixed-strings --ignore-case` and/or `places.sqlite` snapshot query, and drops results if `seq` has advanced.
   - Main-loop `start_async_merger` (`30 ms` timer when visible) merges deduplicated extras into `self.items` while preserving the user's currently highlighted item ID (`reset_selection = false`).

---

## 5. Provider Implementation Details

### Window Switcher (`src/providers/windows.rs`)
Auto-detects active compositor in priority order:
1. **Niri (`$NIRI_SOCKET`):** Direct Unix socket JSON RPC (`"Workspaces"`, `"Windows"`, `Action::FocusWindow`, `Action::CloseWindow`).
2. **Hyprland (`$HYPRLAND_INSTANCE_SIGNATURE`):** `hyprctl clients -j` and `hyprctl dispatch focuswindow/closewindow`.
3. **KDE Plasma (`kwin`):** Uses `kdotool` if available, falling back to transient KWin JavaScript loaded/run/unloaded via `qdbus6 org.kde.KWin /Scripting`.

Window `app_id` / `resourceClass` is matched against `AppIndex::wm_icon_map` for crisp app icons.

### In-Memory QR Code Pipeline (`src/providers/qr.rs`)
- Encodes payload via `qrcode::QrCode` into an integer-scaled RGBA buffer (`scale = max(target_px / total_mods, 4)`, 2-module quiet zone) to prevent blurry anti-aliasing.
- Preview renders `520px` `gdk::MemoryTexture` inside a `260×260` `Picture`.
- Copy/save actions encode PNG directly via `gdk4::Texture::save_to_png_bytes()` and pipe to `wl-copy -t image/png` or `~/Pictures/QR/qr_<epoch>.png`.

### Firefox Integration (`src/providers/firefox.rs`)
- **Open Tabs:** Runs `fftabs list --json`, maps `favIconUrl` via pure-Rust `sha1_hex` to `~/.cache/fftabs/icons/<sha1>.{png,svg,jpg,gif,ico}`, and switches/closes tabs via `fftabs switch`/`close`.
- **Bookmarks & History:** Copies `~/.mozilla/firefox/*/places.sqlite` to `$XDG_RUNTIME_DIR/krono-ff-places.sqlite` and opens with `SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NO_MUTEX` to avoid WAL/lock contention with a running Firefox process.

### Commands & Scripts (`src/providers/commands.rs`)
- Parses `[[command]]` entries from `~/.config/krono/commands.toml`.
- Scans `behavior.script_dirs` for executable files and extracts the first header `#` comment line as the description.
- Indexes `$PATH` binaries for `>` / `$` runner mode (`Enter` runs detached via `/bin/sh -c`; `Shift+Enter` runs in `foot` holding output until keypress).

---

## 6. HiDPI Typography & Icon Pipeline

- **GTK4 Font Settings (`window.rs`):** Sets `gtk-xft-antialias = 1`, `gtk-xft-hinting = 1`, `gtk-xft-hintstyle = "hintslight"`, `gtk-xft-rgba = "rgb"`, and `gtk-hint-font-metrics = false`.
- **Retina Theme Icons:** `IconTheme::lookup_icon(&resolved, &[], icon_sz, 2, ...)` forces `@2x` (`48px`) paintable lookup even on `scale = 1` monitors (`2560×1600`), with an in-memory `HashMap<String, gdk::Texture>` cache for decoded file thumbnails and favicons.
- **Zero-Gutter Rows:** `ListView` recycles row widgets (`Image`, glyph `Label`, horizontal `title` + `subtitle` `GtkBox`, color-coded category `Label`). Recycled rows clear all `BADGE_CLASSES` before applying the active `.krono-tag-*` class.

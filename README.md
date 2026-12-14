# krono

**`krono`** is a fast, minimal, glassy, strictly square-edged (`border-radius: 0px`) Wayland application launcher and command palette written in **Rust + GTK4 + `gtk4-layer-shell`**, inspired by **KDE Plasma KRunner** and **Dux Shell (`dms`)**.

It runs as a persistent background user daemon (`systemd --user`) for sub-10ms toggle latency and unifies applications, open windows, user scripts/commands, `fd` file search, clipboard history (`cliphist`), Firefox tabs & history (`fftabs` + `places.sqlite`), inline math/unit/color evaluation, live QR code generation, SSH hosts, VS Code workspaces, emojis, and system power actions in a single keyboard-driven overlay.

---

## Features

- **Minimal Glassy UI (`0px` Square Edges):** Transparent search bar, zero footer keybind clutter, zero rounded corners, subtle hairline dividers, and pure `#000000` translucent dark glass (`0.8` default opacity) synced live with `theme-switch` (`palette.json`).
- **KRunner-Style Unified Search (`All` Mode):** Searches across **all categories simultaneously** with balanced category caps and frecency boosting—not just apps.
- **Color-Coded Category Labels:** Quiet, borderless category tags (`win`, `app`, `code`, `cmd`, `shell`, `clip`, `qr`, `calc`, `ff tab`, `file`, `ssh`, `emoji`, `sys`) for instant visual scanning.
- **Apple-Grade HiDPI Typography & Icons:** Uses `Adwaita Sans` (Inter-based variable UI font) for text, `JetBrainsMono Nerd Font` for monospace badges/code/math, unhinted GTK4 font metrics (`gtk-hint-font-metrics = false`), and `@2x` rasterized XDG theme icons.
- **Context Preview Pane (Right-Hand Drawer):** Automatically expands inside the fixed `1280×560` shell (zero outer window resize flicker) when selecting preview-rich items:
  - **Live QR Code (`Ctrl+Q` / `qr `):** Crisp pixel-exact RGBA `MemoryTexture` (`Enter` copies PNG via `wl-copy`, `Ctrl+S` saves PNG to `~/Pictures/QR/`).
  - **Clipboard (`cliphist`):** Image thumbnails and full text previews (`Enter` copy, `Alt+D` delete, `Ctrl+Q` convert to QR).
  - **Calculator & Color Swatches (`=` or automatic):** Math expressions, hex/bin/oct/dec base conversions, unit conversions, percentages, and live color swatches (`#hex` / `rgb(...)`).
  - **Emoji & Nerd Glyphs (`:` / `;` or unified):** Zoomed glyph + Unicode codepoint + category.
  - **Files (`fd` async worker), Firefox Tabs (`fftabs`), SSH Hosts, Commands:** Metadata and paths without stuttering typing.
- **Cross-Compositor Window Switching:** Native IPC for **Niri** (`$NIRI_SOCKET`), **KDE Plasma KWin** (`kdotool` / D-Bus `org.kde.KWin /Scripting`), and **Hyprland** (`hyprctl`).
- **Commands & Scripts Launcher:** Auto-discovers executables in `~/.local/bin/scripts/` and `~/.local/bin/`, loads custom entries from `~/.config/krono/commands.toml`, indexes `$PATH` binaries, and runs arbitrary shell commands (`>` / `$`) in background (`Enter`) or in `foot` (`Shift+Enter`).
- **Drop-in `dmenu` Mode:** `krono dmenu` reads newline-delimited items from `stdin` and prints the selection to `stdout`.

---

## Installation (Arch Linux)

### Build & Install via `makepkg`

```bash
cd ~/Programming/krono
makepkg -si
```

This installs:
- `/usr/bin/krono`
- `/usr/lib/systemd/user/krono.service`
- `/usr/share/doc/krono/README.md`, `DESIGN.md`, `config.toml.example`, `commands.toml.example`
- `/usr/share/licenses/krono/LICENSE`

### Enable Background Daemon

```bash
systemctl --user enable --now krono.service
```

*(Note: even without the service enabled, `krono toggle` automatically spawns `krono daemon` if `$XDG_RUNTIME_DIR/krono.sock` is not listening.)*

### Build from Source Only (Standalone Testing)

```bash
cargo build --release --offline
./scripts/test-krono.sh
```

---

## CLI Usage & Modes

```text
krono daemon                          Start background launcher daemon
krono toggle [--mode <mode>] [query]  Toggle launcher (auto-starts daemon if needed)
krono show   [--mode <mode>] [query]  Show launcher
krono hide                            Hide launcher
krono reload-theme                    Reload palette.json / config CSS
krono dmenu                           Read stdin lines as picker and print selection
krono quit                            Stop running daemon
```

| Mode (`--mode`) | Query Prefix | Description |
| :--- | :--- | :--- |
| `all` *(default)* | *(none)* | Unified search across all categories |
| `apps` | `app ` | Desktop `.desktop` applications only |
| `windows` | `win ` / `w ` | Open windows (Niri / KWin / Hyprland) |
| `clipboard` | `cb ` / `clip ` | `cliphist` history with image thumbnails |
| `qr` | `qr ` | Live QR code generator (`Ctrl+Q` toggles from any text/item) |
| `calc` | `=` | Math, base, unit, percentage, and color converter |
| `emoji` | `:` / `;` | Unicode emojis and Nerd Font glyphs |
| `ssh` | `ssh ` | Hosts from `~/.ssh/config` and `~/.ssh/known_hosts` |
| `firefox` | `ff ` / `bm ` | `fftabs` open tabs, `places.sqlite` history/bookmarks, web search |
| `commands` | `>` / `$` / `cmd ` | User scripts, `commands.toml`, `$PATH` binaries, shell commands |
| `files` | `/` / `~/` / `f ` | Fast `fd` file & directory search |
| `vscode` | `code ` | Recent VS Code / Code-Insiders workspaces |
| `power` | `sys ` | Lock, Suspend, Hibernate, Logout, Reboot, Shutdown |
| `dmenu` | *(CLI `krono dmenu`)* | Generic stdin line picker |

### Web Search Shortcuts

In unified (`all`) or `firefox` mode, prefix a query with:
- `aw <query>` — ArchWiki
- `gh <query>` — GitHub
- `yt <query>` — YouTube
- `g <query>` — Google
- `ddg <query>` — DuckDuckGo

---

## Keyboard Shortcuts

| Keybind | Action |
| :--- | :--- |
| `Enter` | Execute primary action (Launch / Focus / Copy / Open) |
| `Shift+Enter` | Execute secondary action (e.g. run command/script in `foot` and hold output, or open folder in terminal) |
| `Tab` | Toggle inline action drawer for selected item (`Left`/`Right` to choose action, `Enter` to run) |
| `Ctrl+Q` | Toggle live QR mode using current search bar text (or selected item / clipboard if empty) |
| `Ctrl+S` | Save current QR code PNG to `~/Pictures/QR/` |
| `Ctrl+C` | Copy selected item's payload/value to clipboard (when no text is selected in input) |
| `Alt+D` / `Alt+Del` | Close selected window, close selected Firefox tab, or delete `cliphist` entry |
| `Alt+1` .. `Alt+9` | Quick-execute result #1 through #9 |
| `Up`/`Down` / `Ctrl+P`/`N` / `Ctrl+J`/`K` | Navigate results (`PageUp` / `PageDown` jumps 8 rows) |
| `Esc` | Close action drawer if open, otherwise hide launcher |

---

## Configuration (`~/.config/krono/config.toml`)

Copy the example config to customize dimensions, opacity, colors, fonts, or `fd` behavior:

```bash
mkdir -p ~/.config/krono
cp /usr/share/doc/krono/config.toml.example ~/.config/krono/config.toml
```

### Full Reference

```toml
[window]
width = 1280           # Window width in px (matches rofi launcher.rasi)
max_height = 560       # Window height in px (matches rofi 15-line height)
preview_width = 400    # Collapsible right-hand preview pane width in px
icon_size = 24         # Row icon size in px (rasterized @2x for HiDPI sharpness)
row_padding_v = 5      # Vertical padding per result row in px
header_padding_v = 6   # Vertical padding of search bar in px
anchor_top = false     # false = dead-center, true = top-center (KRunner style)
top_margin = 90        # Top margin in px when anchor_top = true

[theme]
sync_theme_switch = true               # Sync accent/palette from ~/.local/state/theme-switch/palette.json
font_family = "Adwaita Sans"           # Primary UI font
mono_font_family = "JetBrainsMono Nerd Font" # Monospace font for tags, code, math
font_size = 15                         # Row title font size in px
entry_font_size = 17                   # Search input font size in px
alpha_override = 0.8                   # Window glass opacity (0.20 .. 1.00); comment out to use palette.json alpha
bg_color = "#000000"                   # Shell background hex (comment out to use palette.json background)
surface_color = "#000000"              # Preview pane surface hex (comment out to use palette.json surface)
border_width = 0                       # 0 = borderless; set 1+ for square border
# border_color = "#cba6f7"             # Optional border hex when border_width > 0

[behavior]
max_results = 150                      # Max items shown in list
close_on_focus_loss = false
show_preview_pane = true               # Toggle right-hand preview pane globally
script_dirs = ["~/.local/bin/scripts", "~/.local/bin"]
enable_files_in_unified = true         # Run async fd search in unified mode (query >= 2 chars)
fd_search_dir = "~"                    # Root directory for unified fd search
fd_max_results_unified = 10            # Max fd results merged into unified mode
fd_exclude = [".git", "node_modules", "target", ".cache", ".cargo"]

[firefox]
enable_fftabs = true                   # Query live Firefox tabs via `fftabs`
enable_places_db = true                # Query Firefox bookmarks & history (read-only snapshot)
max_history_results = 15

terminal = "foot"                      # Terminal used for SSH, commands, and Shift+Enter
web_search_url = "https://duckduckgo.com/?q={query}"
```

Apply config changes by restarting the daemon:
```bash
systemctl --user restart krono.service
# or if testing standalone:
~/Programming/krono/scripts/test-krono.sh restart
```

---

## Custom Commands & Scripts (`~/.config/krono/commands.toml`)

Any executable file inside `behavior.script_dirs` (`~/.local/bin/scripts/`, `~/.local/bin/`) is automatically discovered on every open, using its top `#` comment line as description.

You can also define custom parameterized entries in `~/.config/krono/commands.toml`:

```toml
[[command]]
name = "Toggle Refresh Rate"
description = "Switch display refresh rate (165Hz / 60Hz)"
exec = "~/.local/bin/scripts/toggle-refresh-rate toggle"
icon = "video-display"
keywords = ["hz", "display", "refresh", "60", "165"]
terminal = false

[[command]]
name = "Watch System Journal"
description = "Tail user systemd logs in terminal"
exec = "journalctl --user -f"
icon = "utilities-terminal"
keywords = ["logs", "journal", "systemd"]
terminal = true
```

---

## Architecture & Design

For internals—daemon IPC protocol, Wayland layer-shell lifecycle, `nucleo` scoring & category balancing, non-blocking async `fd` worker cancellation, QR RGBA rendering, and Firefox/compositor integrations—see [`docs/DESIGN.md`](docs/DESIGN.md).

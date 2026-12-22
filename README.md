# hexwm

Minimalist, lightweight X11 tiling window manager written in Rust using `x11rb`.

> **Status:** Active development (`v0.3.0`). Daily-driver ready with live config reloading and in-place restarts.

## Features

- **Multi-monitor (RandR)** with automatic screen change detection and per-workspace monitor pinning
- **Three layouts per workspace:** Master/Stack Tiling, Monocle, and Floating
- **Smart Borders, Smart Gaps & Urgency Borders** — hides borders (`0px`) on singular tiled/Monocle windows, optionally removes gaps, and highlights windows requesting attention (`WM_HINTS` & `_NET_WM_STATE_DEMANDS_ATTENTION`)
- **Tiled drag & drop** (`Mod + LMB`) — swap windows on the same workspace or drag them straight to another monitor
- **Safe TOML config reload** (`~/.config/hexwm/config.toml`, `Mod + Shift + R`) — keeps your active config intact on syntax errors and notifies via `notify-send`
- **In-place restart** (`hexwmctl restart`) — restart or upgrade `hexwm` live without closing any windows, preserving workspaces, layouts, floating states, docks, and scratchpads
- **Custom keybinds** (`[[binds]]`) including `XF86*` media/brightness keys, `Print`, and raw hex keysyms
- **Window rules** (`[[rules]]`) matching `WM_CLASS` and title (`floating`, `workspace`, `fullscreen`)
- **Built-in & named scratchpads** (`[[scratchpads]]`) with auto-spawning, custom dimensions, and dedicated keybinds
- **Unix socket IPC (`hexwmctl`)** with JSON window/status queries, focus-by-ID, and live NDJSON event streaming (`subscribe`)
- **EWMH & dock support** (`_NET_WM_STRUT_PARTIAL`, workspaces, active window, fullscreen, urgency) — works seamlessly with Polybar

## Installation

### Dependencies (Arch Linux)

- Rust toolchain (`rust` / `cargo`)
- Xorg server and `libxcb` / RandR environment
- Optional: `rofi` (default launcher), `st` or `kitty` (terminal), `polybar`, `picom`, `feh`, `matugen`, `libnotify` (`notify-send`)

### Build & install

```bash
git clone https://github.com/kalugz/hexwm
cd hexwm
cargo build --release
sudo install -Dm755 target/release/hexwm /usr/local/bin/hexwm
sudo install -Dm755 target/release/hexwmctl /usr/local/bin/hexwmctl
```

### Display manager entry (optional)

To launch `hexwm` from SDDM or LightDM, create `/usr/share/xsessions/hexwm.desktop`:

```ini
[Desktop Entry]
Name=hexwm
Comment=Minimal X11 tiling window manager in Rust
Exec=/usr/local/bin/hexwm
Type=Application
DesktopNames=hexwm
```

## Default Keybindings

Default `mod_key` is `super` (`Mod4`).

| Binding | Action |
|---|---|
| `Mod + Enter` | Launch configured terminal |
| `Mod + D` | Launch configured launcher |
| `Mod + Q` | Close focused window |
| `Mod + T` | Cycle layout (`Tiling` → `Monocle` → `Floating`) |
| `Mod + Space` | Toggle floating for focused window |
| `Mod + F` | Toggle fullscreen |
| `Mod + H` / `Mod + L` | Resize master area |
| `Mod + J` / `Mod + K` | Focus next / previous window |
| `Mod + M` | Swap focused window with master |
| `Mod + 1..9` | Switch to workspace 1–9 |
| `Mod + Shift + 1..9` | Move focused window to workspace 1–9 |
| `Mod + ,` / `Mod + .` | Focus previous / next monitor |
| `Mod + Shift + ,` / `Mod + Shift + .` | Move focused window to previous / next monitor |
| `Mod + -` | Toggle general scratchpad |
| `Mod + Shift + -` | Send focused window to scratchpad (or restore it) |
| `Mod + LMB` (drag) | Move floating/scratchpad window, swap tiled windows, or drag across monitors |
| `Mod + RMB` (drag) | Resize floating/scratchpad window |
| `Mod + Shift + R` | Reload `config.toml` safely |
| `Mod + Shift + E` | Exit `hexwm` |

## Configuration

On first launch, `hexwm` generates `$XDG_CONFIG_HOME/hexwm/config.toml` (or `~/.config/hexwm/config.toml`).

```toml
mod_key = "super"

terminal = "st"
launcher = "rofi -show drun"

gap = 8
border_width = 2
smart_borders = true
smart_gaps = false
master_ratio = 0.55
master_step = 0.05

border_active = "#7aa2f7"
border_float_active = "#e0af68"
border_inactive = "#414868"
border_urgent = "#f7768e"

autostart = [
    "~/.config/hexwm/autostart.sh",
]

[[binds]]
mods = ["mod"]
key = "b"
exec = "firefox"

[[binds]]
mods = []
key = "XF86AudioRaiseVolume"
exec = "wpctl set-volume -l 1.5 @DEFAULT_AUDIO_SINK@ 5%+"

[[binds]]
mods = []
key = "XF86AudioLowerVolume"
exec = "wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%-"

[[binds]]
mods = []
key = "XF86AudioMute"
exec = "wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle"

[[binds]]
mods = []
key = "Print"
exec = "flameshot gui"

[[rules]]
class = "pavucontrol"
floating = true

[[rules]]
title = "Picture-in-Picture"
floating = true

# [[rules]]
# class = "discord"
# workspace = 3

[[scratchpads]]
name = "term"
cmd = "st -c scratchpad-term"
class = "scratchpad-term"
mods = ["mod"]
key = "grave"
width = 0.70
height = 0.65

[[scratchpads]]
name = "btop"
cmd = "st -c scratchpad-btop -e btop"
class = "scratchpad-btop"
mods = ["mod", "shift"]
key = "grave"
width = 0.80
height = 0.75
```

## IPC (`hexwmctl`)

`hexwm` listens on `$XDG_RUNTIME_DIR/hexwm.sock` (fallback: `/tmp/hexwm.sock`).

```bash
hexwmctl status [--json]
hexwmctl clients [--json]
hexwmctl subscribe
hexwmctl reload
hexwmctl restart
hexwmctl layout [tiling|monocle|floating|next]
hexwmctl layout-tag
hexwmctl workspace <1-9>
hexwmctl focus <next|prev|win_id>
hexwmctl scratchpad [name]
hexwmctl close
hexwmctl quit
```

### Polybar module

Using `custom/ipc` (minimal layout tag):

```ini
[module/hexwm]
type = custom/ipc
hook-0 = hexwmctl layout-tag 2>/dev/null || echo "[T]"
initial = 1
click-left = hexwmctl layout next
format-foreground = ${colors.accent}
```

Or stream live state updates (layout, scratchpad count, urgent workspaces) with `hexwmctl subscribe` via a `tail = true` script:

```ini
[module/hexwm]
type = custom/script
exec = ~/.local/bin/hexwm-polybar-status
tail = true
click-left = hexwmctl layout next
click-right = ~/.local/bin/hexwm-rofi-windows
```

## Notes

- Find `class` and `title` values for `[[rules]]` and `[[scratchpads]]` with:

```bash
xprop | grep -E "WM_CLASS|_NET_WM_NAME"
```

- Reloading with `Mod + Shift + R` (or `hexwmctl reload`) applies `config.toml` changes, custom binds, rules, and scratchpads immediately without breaking your session if a typo is present.
- After rebuilding and installing a new binary, apply it live without logging out using:

```bash
hexwmctl restart
```

# hexwm

Minimalist, lightweight X11 tiling window manager written in Rust using `x11rb`.

> **Status:** Early development (`v0.2.0`). Usable as a daily driver, but rough edges and bugs are still expected.

## Features

- **Multi-monitor (RandR)** with automatic screen change detection and per-workspace monitor pinning
- **Three layouts per workspace:** Master/Stack Tiling, Monocle, and Floating
- **Tiled drag & drop** (`Mod + LMB`) — swap windows on the same workspace or drag them straight to another monitor
- **TOML config** (`~/.config/hexwm/config.toml`) with live reload (`Mod + Shift + R`)
- **Custom keybinds** (`[[binds]]`) including `XF86*` media/brightness keys, `Print`, and raw hex keysyms
- **Window rules** (`[[rules]]`) matching `WM_CLASS` and title (`floating`, `workspace`, `fullscreen`)
- **Built-in scratchpad** (lightweight show/hide overlay with no extra daemons)
- **Unix socket IPC** via `hexwmctl` for scripts and status bars
- **EWMH & dock support** (`_NET_WM_STRUT_PARTIAL`, workspaces, active window, fullscreen) — works with Polybar

## Installation

### Dependencies (Arch Linux)

- Rust toolchain (`rust` / `cargo`)
- Xorg server and `libxcb` / RandR environment
- Optional: `rofi` (default launcher), `st` or `kitty` (terminal), `polybar`, `picom`, `feh`, `matugen`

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
| `Mod + -` | Toggle scratchpad |
| `Mod + Shift + -` | Send focused window to scratchpad (or restore it) |
| `Mod + LMB` (drag) | Move floating/scratchpad window, swap tiled windows, or drag across monitors |
| `Mod + RMB` (drag) | Resize floating/scratchpad window |
| `Mod + Shift + R` | Reload `config.toml` |
| `Mod + Shift + E` | Exit `hexwm` |

## Configuration

On first launch, `hexwm` generates `$XDG_CONFIG_HOME/hexwm/config.toml` (or `~/.config/hexwm/config.toml`).

```toml
mod_key = "super"

terminal = "kitty"
launcher = "rofi -show drun"

gap = 8
border_width = 2
master_ratio = 0.55
master_step = 0.05

border_active = "#7aa2f7"
border_float_active = "#e0af68"
border_inactive = "#414868"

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
```

## IPC (`hexwmctl`)

`hexwm` listens on `$XDG_RUNTIME_DIR/hexwm.sock` (fallback: `/tmp/hexwm.sock`).

```bash
hexwmctl status
hexwmctl reload
hexwmctl layout [tiling|monocle|floating|next]
hexwmctl layout-tag
hexwmctl workspace <1-9>
hexwmctl focus <next|prev>
hexwmctl scratchpad
hexwmctl close
hexwmctl quit
```

### Polybar module

```ini
[module/hexwm]
type = custom/ipc
hook-0 = hexwmctl layout-tag 2>/dev/null || echo "[T]"
initial = 1
click-left = hexwmctl layout next
format-foreground = ${colors.accent}
```

## Notes

- Find `class` and `title` values for `[[rules]]` with:

```bash
xprop | grep -E "WM_CLASS|_NET_WM_NAME"
```

- Reloading with `Mod + Shift + R` applies `config.toml` changes, custom binds, and window rules immediately. After rebuilding the binary, log out (`Mod + Shift + E`) and back in.

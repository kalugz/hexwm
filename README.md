# hexwm

A minimalist X11 tiling window manager written in Rust using `x11rb`.

## Features

- Master-Stack tiling layout with dynamic master ratio (`Mod + H / L`)
- Per-window floating toggle (`Mod + Space`) and workspace-wide tiling/floating layout toggle (`Mod + T`)
- Auto-floating for dialog and transient windows
- Mouse move and resize for floating windows (`Mod + LMB / RMB`)
- 9 workspaces (`Mod + 1..9`, move window with `Mod + Shift + 1..9`)
- Multi-monitor support via RandR (`Mod + , / .`)
- EWMH support (fullscreen, workspaces, status bars like Polybar via `_NET_WM_STRUT_PARTIAL`)
- TOML configuration at `~/.config/hexwm/config.toml` with live hot-reload (`Mod + Shift + R`)

## Building & Installing

```bash
cargo build --release
sudo install -Dm755 target/release/hexwm /usr/local/bin/hexwm
```

Optionally add a display manager entry at `/usr/share/xsessions/hexwm.desktop`:

```ini
[Desktop Entry]
Name=hexwm
Comment=Minimalist tiling window manager in Rust
Exec=/usr/local/bin/hexwm
Type=Application
DesktopNames=hexwm
```

## Configuration

On first launch, `hexwm` generates `~/.config/hexwm/config.toml`:

```toml
mod_key = "super" # "super" or "alt"
terminal = "st"
launcher = "rofi -show drun"

gap = 8
border_width = 2
master_ratio = 0.55
master_step = 0.05

border_active = "#7aa2f7"
border_float_active = "#e0af68"
border_inactive = "#414868"

autostart = [
    # "picom -b",
    # "feh --bg-fill ~/Pictures/wallpaper.jpg",
]
```

## Default Keybindings

| Keybinding | Action |
|---|---|
| `Mod + Enter` | Launch terminal |
| `Mod + D` | Launch application menu |
| `Mod + Q` | Close focused window |
| `Mod + J / K` | Focus next / previous window |
| `Mod + H / L` | Decrease / increase master ratio |
| `Mod + M` | Promote focused window to master |
| `Mod + F` | Toggle fullscreen |
| `Mod + Space` | Toggle floating for focused window |
| `Mod + T` | Toggle tiling / floating for current workspace |
| `Mod + LMB / RMB` | Move / resize floating window |
| `Mod + 1..9` | Switch workspace |
| `Mod + Shift + 1..9` | Move focused window to workspace |
| `Mod + , / .` | Focus previous / next monitor |
| `Mod + Shift + , / .` | Move focused window to previous / next monitor |
| `Mod + Shift + R` | Hot-reload `config.toml` |
| `Mod + Shift + E` | Exit `hexwm` |

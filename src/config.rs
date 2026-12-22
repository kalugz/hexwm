use serde::Deserialize;
use std::fs;
use std::path::PathBuf;
use x11rb::protocol::xproto::ModMask;

const DEFAULT_CONFIG_TOML: &str = r##"# hexwm configuration — reload with Mod+Shift+R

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
    # "picom -b",
    # "feh --bg-fill ~/Pictures/wallpaper.jpg",
]

# [[binds]]
# mods = []
# key = "XF86AudioRaiseVolume"
# exec = "wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%+"

# [[rules]]
# class = "pavucontrol"
# floating = true

# [[scratchpads]]
# name = "term"
# cmd = "st -c scratchpad-term"
# class = "scratchpad-term"
# mods = ["mod"]
# key = "grave"
# width = 0.70
# height = 0.65
"##;

#[derive(Debug, Clone, Deserialize)]
pub struct KeyBind {
    #[serde(default)]
    pub mods: Vec<String>,
    pub key: String,
    pub exec: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WindowRule {
    pub class: Option<String>,
    pub title: Option<String>,
    pub floating: Option<bool>,
    pub workspace: Option<usize>,
    pub fullscreen: Option<bool>,
}

fn default_sp_width() -> f32 {
    0.65
}

fn default_sp_height() -> f32 {
    0.65
}

#[derive(Debug, Clone, Deserialize)]
pub struct ScratchpadConfig {
    pub name: String,
    pub cmd: String,
    pub class: Option<String>,
    pub title: Option<String>,
    #[serde(default)]
    pub mods: Vec<String>,
    pub key: Option<String>,
    #[serde(default = "default_sp_width")]
    pub width: f32,
    #[serde(default = "default_sp_height")]
    pub height: f32,
}

#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct Config {
    pub mod_key: String,
    pub terminal: String,
    pub launcher: String,
    pub gap: u32,
    pub border_width: u32,
    pub smart_borders: bool,
    pub smart_gaps: bool,
    pub master_ratio: f32,
    pub master_step: f32,
    pub border_active: String,
    pub border_float_active: String,
    pub border_inactive: String,
    pub border_urgent: String,
    pub autostart: Vec<String>,
    pub binds: Vec<KeyBind>,
    pub rules: Vec<WindowRule>,
    pub scratchpads: Vec<ScratchpadConfig>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mod_key: "super".into(),
            terminal: "st".into(),
            launcher: "rofi -show drun".into(),
            gap: 8,
            border_width: 2,
            smart_borders: true,
            smart_gaps: false,
            master_ratio: 0.55,
            master_step: 0.05,
            border_active: "#7aa2f7".into(),
            border_float_active: "#e0af68".into(),
            border_inactive: "#414868".into(),
            border_urgent: "#f7768e".into(),
            autostart: Vec::new(),
            binds: Vec::new(),
            rules: Vec::new(),
            scratchpads: Vec::new(),
        }
    }
}

impl Config {
    pub fn config_path() -> Option<PathBuf> {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            if !xdg.is_empty() {
                return Some(PathBuf::from(xdg).join("hexwm/config.toml"));
            }
        }
        std::env::var("HOME")
            .ok()
            .map(|h| PathBuf::from(h).join(".config/hexwm/config.toml"))
    }

    pub fn try_load() -> Result<Self, String> {
        let Some(path) = Self::config_path() else {
            return Ok(Self::default());
        };

        if !path.exists() {
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if fs::write(&path, DEFAULT_CONFIG_TOML).is_ok() {
                eprintln!("[hexwm] Created default config: {}", path.display());
            }
            return Ok(Self::default());
        }

        let content = fs::read_to_string(&path)
            .map_err(|err| format!("failed to read {}: {}", path.display(), err))?;

        toml::from_str::<Config>(&content)
            .map_err(|err| format!("failed to parse {}: {}", path.display(), err))
    }

    pub fn load() -> Self {
        match Self::try_load() {
            Ok(cfg) => cfg,
            Err(err) => {
                eprintln!("[hexwm] {}, falling back to defaults", err);
                Self::default()
            }
        }
    }

    pub fn mod_mask(&self) -> ModMask {
        match self.mod_key.trim().to_lowercase().as_str() {
            "super" | "mod4" | "win" => ModMask::M4,
            _ => ModMask::M1,
        }
    }

    pub fn parse_mods(&self, mods: &[String]) -> ModMask {
        let mut mask = ModMask::from(0u16);
        for m in mods {
            let bit = match m.trim().to_lowercase().as_str() {
                "mod" => self.mod_mask(),
                "super" | "mod4" | "win" => ModMask::M4,
                "alt" | "mod1" => ModMask::M1,
                "shift" => ModMask::SHIFT,
                "ctrl" | "control" => ModMask::CONTROL,
                _ => ModMask::from(0u16),
            };
            mask = mask | bit;
        }
        mask
    }

    pub fn active_color(&self) -> u32 {
        parse_hex_color(&self.border_active, 0x7aa2f7)
    }

    pub fn float_active_color(&self) -> u32 {
        parse_hex_color(&self.border_float_active, 0xe0af68)
    }

    pub fn inactive_color(&self) -> u32 {
        parse_hex_color(&self.border_inactive, 0x414868)
    }

    pub fn urgent_color(&self) -> u32 {
        parse_hex_color(&self.border_urgent, 0xf7768e)
    }
}

fn parse_hex_color(s: &str, fallback: u32) -> u32 {
    let hex = s.trim().trim_start_matches('#').trim_start_matches("0x");
    u32::from_str_radix(hex, 16).unwrap_or(fallback)
}

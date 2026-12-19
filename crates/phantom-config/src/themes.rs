use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub fn from_hex(hex: &str) -> Option<Self> {
        let s = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
        if s.len() != 6 {
            return None;
        }
        let r = u8::from_str_radix(&s[0..2], 16).ok()?;
        let g = u8::from_str_radix(&s[2..4], 16).ok()?;
        let b = u8::from_str_radix(&s[4..6], 16).ok()?;
        Some(Self { r, g, b })
    }

    pub fn to_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    pub fn to_rgba_u32(self, alpha: u8) -> u32 {
        (self.r as u32) | ((self.g as u32) << 8) | ((self.b as u32) << 16) | ((alpha as u32) << 24)
    }

    pub fn to_wgpu_color(self, alpha: f64) -> [f64; 4] {
        fn srgb_to_linear_f64(c: f64) -> f64 {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        [
            srgb_to_linear_f64(self.r as f64 / 255.0),
            srgb_to_linear_f64(self.g as f64 / 255.0),
            srgb_to_linear_f64(self.b as f64 / 255.0),
            alpha,
        ]
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    pub name: String,
    pub background: RgbColor,
    pub foreground: RgbColor,
    pub cursor: RgbColor,
    pub cursor_text: Option<RgbColor>,
    pub selection_bg: RgbColor,
    pub selection_fg: Option<RgbColor>,
    pub bold_color: Option<RgbColor>,
    pub ui_surface: RgbColor,
    pub ui_border: RgbColor,
    pub accent: RgbColor,
    pub palette: [RgbColor; 16],
    pub palette_ext: BTreeMap<u8, RgbColor>,
}

impl Theme {
    pub fn has_default_colors(&self) -> bool {
        let def = ghostty_default();
        self.background == def.background
            && self.foreground == def.foreground
            && self.cursor == def.cursor
            && self.cursor_text.is_none()
            && self.selection_bg == def.selection_bg
            && self.selection_fg.is_none()
            && self.bold_color.is_none()
            && self.ui_surface == def.ui_surface
            && self.ui_border == def.ui_border
            && self.accent == def.accent
            && self.palette == def.palette
            && self.palette_ext.is_empty()
    }

    pub fn palette_color(&self, idx: u8) -> Option<RgbColor> {
        if (idx as usize) < 16 {
            Some(self.palette[idx as usize])
        } else {
            self.palette_ext.get(&idx).copied()
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        ghostty_default()
    }
}

pub fn builtin_themes() -> Vec<Theme> {
    vec![
        ghostty_default(),
        tokyonight_night(),
        catppuccin_mocha(),
        dracula(),
        gruvbox_dark(),
        nord(),
        rose_pine(),
    ]
}

pub fn resolve_path(raw: &str, base_dir: Option<&Path>) -> PathBuf {
    let trimmed = raw.trim().trim_matches('"');
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    if trimmed == "~"
        && let Some(home) = dirs::home_dir()
    {
        return home;
    }
    let p = PathBuf::from(trimmed);
    if p.is_relative()
        && let Some(base) = base_dir
    {
        return base.join(p);
    }
    p
}

fn user_theme_search_dirs() -> Vec<PathBuf> {
    let mut dirs_out = Vec::new();
    let xdg_base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")));
    if let Some(base) = &xdg_base {
        dirs_out.push(base.join("phantom").join("themes"));
        dirs_out.push(base.join("ghostty").join("themes"));
    }
    if let Some(app_cfg) = dirs::config_dir() {
        dirs_out.push(app_cfg.join("phantom").join("themes"));
        #[cfg(target_os = "macos")]
        dirs_out.push(app_cfg.join("com.mitchellh.ghostty").join("themes"));
    }
    dirs_out
}

fn system_theme_search_dirs() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        vec![PathBuf::from(
            "/Applications/Ghostty.app/Contents/Resources/ghostty/themes",
        )]
    }
    #[cfg(target_os = "linux")]
    {
        vec![PathBuf::from("/usr/share/ghostty/themes")]
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Vec::new()
    }
}

fn search_theme_in_dirs(dirs: &[PathBuf], chosen: &str) -> Option<Theme> {
    for dir in dirs {
        let exact = dir.join(chosen);
        if exact.is_file()
            && let Some(theme) = load_ghostty_theme_file(&exact, chosen)
        {
            return Some(theme);
        }
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file()
                    && let Some(fname) = path.file_name().and_then(|s| s.to_str())
                    && fname.eq_ignore_ascii_case(chosen)
                    && let Some(theme) = load_ghostty_theme_file(&path, fname)
                {
                    return Some(theme);
                }
            }
        }
    }
    None
}

fn shift_color(c: RgbColor, delta: i16) -> RgbColor {
    RgbColor::new(
        (c.r as i16 + delta).clamp(0, 255) as u8,
        (c.g as i16 + delta).clamp(0, 255) as u8,
        (c.b as i16 + delta).clamp(0, 255) as u8,
    )
}

fn load_ghostty_theme_file(path: &Path, display_name: &str) -> Option<Theme> {
    let raw = std::fs::read_to_string(path).ok()?;
    let mut theme = ghostty_default();
    theme.name = display_name.to_string();
    let mut saw_bg = false;
    let mut saw_sel_bg = false;

    for raw_line in raw.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim().trim_matches('"');
        match key {
            "background" => {
                if let Some(c) = RgbColor::from_hex(val) {
                    theme.background = c;
                    saw_bg = true;
                }
            }
            "foreground" => {
                if let Some(c) = RgbColor::from_hex(val) {
                    theme.foreground = c;
                }
            }
            "cursor-color" => {
                if let Some(c) = RgbColor::from_hex(val) {
                    theme.cursor = c;
                }
            }
            "cursor-text" => {
                theme.cursor_text = RgbColor::from_hex(val);
            }
            "selection-background" => {
                if let Some(c) = RgbColor::from_hex(val) {
                    theme.selection_bg = c;
                    saw_sel_bg = true;
                }
            }
            "selection-foreground" => {
                theme.selection_fg = RgbColor::from_hex(val);
            }
            "bold-color" => {
                theme.bold_color = RgbColor::from_hex(val);
            }
            "palette" => {
                if let Some((idx_str, hex_str)) = val.split_once('=')
                    && let (Ok(idx), Some(color)) =
                        (idx_str.trim().parse::<u8>(), RgbColor::from_hex(hex_str))
                {
                    if (idx as usize) < 16 {
                        theme.palette[idx as usize] = color;
                    } else {
                        theme.palette_ext.insert(idx, color);
                    }
                }
            }
            _ => {}
        }
    }

    if saw_bg {
        let lum =
            (theme.background.r as u16) + (theme.background.g as u16) + (theme.background.b as u16);
        theme.ui_surface = if lum > 384 {
            shift_color(theme.background, -12)
        } else {
            shift_color(theme.background, -6)
        };
        if !saw_sel_bg {
            theme.selection_bg = if lum > 384 {
                shift_color(theme.background, -24)
            } else {
                shift_color(theme.background, 24)
            };
        }
    }
    theme.ui_border = theme.palette[8];
    theme.accent = theme.palette[4];
    Some(theme)
}

/// Resolves a Ghostty theme specification (`name`, `dark:A,light:B`, file path, or theme directory entry).
pub fn resolve_theme(spec: &str, base_dir: Option<&Path>, prefer_dark: bool) -> Option<Theme> {
    let raw = spec.trim().trim_matches('"');
    let mut dark_pick: Option<&str> = None;
    let mut light_pick: Option<&str> = None;
    for part in raw.split(',') {
        let p = part.trim();
        if let Some(rest) = p.strip_prefix("dark:") {
            dark_pick = Some(rest.trim());
        } else if let Some(rest) = p.strip_prefix("light:") {
            light_pick = Some(rest.trim());
        }
    }
    let chosen = if dark_pick.is_some() || light_pick.is_some() {
        if prefer_dark {
            dark_pick.or(light_pick).unwrap_or("")
        } else {
            light_pick.or(dark_pick).unwrap_or("")
        }
    } else {
        raw
    }
    .trim()
    .trim_matches('"');

    if chosen.is_empty() || chosen.eq_ignore_ascii_case("default") {
        return Some(ghostty_default());
    }

    let direct_path = resolve_path(chosen, base_dir);
    if direct_path.is_file() {
        let name = direct_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(chosen);
        if let Some(theme) = load_ghostty_theme_file(&direct_path, name) {
            return Some(theme);
        }
    }

    search_theme_in_dirs(&user_theme_search_dirs(), chosen)
        .or_else(|| search_theme_in_dirs(&system_theme_search_dirs(), chosen))
        .or_else(|| by_name(chosen))
}

/// Lists all available theme names across built-in themes, user theme directories,
/// and system Ghostty theme directories (deduplicated and sorted case-insensitively).
pub fn list_available_themes() -> Vec<String> {
    let mut seen = std::collections::BTreeMap::<String, String>::new();
    for theme in builtin_themes() {
        seen.entry(theme.name.to_ascii_lowercase())
            .or_insert(theme.name);
    }
    for dir in user_theme_search_dirs()
        .into_iter()
        .chain(system_theme_search_dirs())
    {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if name.is_empty() || name.starts_with('.') {
                continue;
            }
            seen.entry(name.to_ascii_lowercase())
                .or_insert_with(|| name.to_owned());
        }
    }
    seen.into_values().collect()
}

pub fn by_name(name: &str) -> Option<Theme> {
    let normalized = name.trim().to_ascii_lowercase().replace([' ', '_'], "-");
    let key = if normalized == "default" {
        "ghostty"
    } else {
        normalized.as_str()
    };
    builtin_themes()
        .into_iter()
        .find(|t| t.name.to_ascii_lowercase().replace([' ', '_'], "-") == key)
}

pub fn ghostty_default() -> Theme {
    Theme {
        name: "ghostty".into(),
        background: RgbColor::new(0x28, 0x2c, 0x34),
        foreground: RgbColor::new(0xff, 0xff, 0xff),
        cursor: RgbColor::new(0xff, 0xff, 0xff),
        cursor_text: None,
        selection_bg: RgbColor::new(0x3e, 0x44, 0x51),
        selection_fg: None,
        bold_color: None,
        ui_surface: RgbColor::new(0x21, 0x25, 0x2b),
        ui_border: RgbColor::new(0x3e, 0x44, 0x51),
        accent: RgbColor::new(0x7a, 0xa6, 0xda),
        palette: [
            RgbColor::new(0x1d, 0x1f, 0x21),
            RgbColor::new(0xcc, 0x66, 0x66),
            RgbColor::new(0xb5, 0xbd, 0x68),
            RgbColor::new(0xf0, 0xc6, 0x74),
            RgbColor::new(0x81, 0xa2, 0xbe),
            RgbColor::new(0xb2, 0x94, 0xbb),
            RgbColor::new(0x8a, 0xbe, 0xb7),
            RgbColor::new(0xc5, 0xc8, 0xc6),
            RgbColor::new(0x66, 0x66, 0x66),
            RgbColor::new(0xd5, 0x4e, 0x53),
            RgbColor::new(0xb9, 0xca, 0x4a),
            RgbColor::new(0xe7, 0xc5, 0x47),
            RgbColor::new(0x7a, 0xa6, 0xda),
            RgbColor::new(0xc3, 0x97, 0xd8),
            RgbColor::new(0x70, 0xc0, 0xb1),
            RgbColor::new(0xea, 0xea, 0xea),
        ],
        palette_ext: BTreeMap::new(),
    }
}

pub fn tokyonight_night() -> Theme {
    Theme {
        name: "tokyonight-night".into(),
        background: RgbColor::new(0x1a, 0x1b, 0x26),
        foreground: RgbColor::new(0xc0, 0xca, 0xf5),
        cursor: RgbColor::new(0xc0, 0xca, 0xf5),
        cursor_text: Some(RgbColor::new(0x1a, 0x1b, 0x26)),
        selection_bg: RgbColor::new(0x28, 0x34, 0x57),
        selection_fg: Some(RgbColor::new(0xc0, 0xca, 0xf5)),
        bold_color: None,
        ui_surface: RgbColor::new(0x16, 0x16, 0x1e),
        ui_border: RgbColor::new(0x29, 0x2e, 0x42),
        accent: RgbColor::new(0x7a, 0xa2, 0xf7),
        palette: [
            RgbColor::new(0x15, 0x16, 0x1e),
            RgbColor::new(0xf7, 0x76, 0x8e),
            RgbColor::new(0x9e, 0xce, 0x6a),
            RgbColor::new(0xe0, 0xaf, 0x68),
            RgbColor::new(0x7a, 0xa2, 0xf7),
            RgbColor::new(0xbb, 0x9a, 0xf7),
            RgbColor::new(0x7d, 0xcf, 0xff),
            RgbColor::new(0xa9, 0xb1, 0xd6),
            RgbColor::new(0x41, 0x48, 0x68),
            RgbColor::new(0xf7, 0x76, 0x8e),
            RgbColor::new(0x9e, 0xce, 0x6a),
            RgbColor::new(0xe0, 0xaf, 0x68),
            RgbColor::new(0x7a, 0xa2, 0xf7),
            RgbColor::new(0xbb, 0x9a, 0xf7),
            RgbColor::new(0x7d, 0xcf, 0xff),
            RgbColor::new(0xc0, 0xca, 0xf5),
        ],
        palette_ext: BTreeMap::new(),
    }
}

pub fn catppuccin_mocha() -> Theme {
    Theme {
        name: "catppuccin-mocha".into(),
        background: RgbColor::new(0x1e, 0x1e, 0x2e),
        foreground: RgbColor::new(0xcd, 0xd6, 0xf4),
        cursor: RgbColor::new(0xf5, 0xe0, 0xdc),
        cursor_text: None,
        selection_bg: RgbColor::new(0x45, 0x47, 0x5a),
        selection_fg: None,
        bold_color: None,
        ui_surface: RgbColor::new(0x18, 0x18, 0x25),
        ui_border: RgbColor::new(0x31, 0x32, 0x44),
        accent: RgbColor::new(0x89, 0xb4, 0xfa),
        palette: [
            RgbColor::new(0x45, 0x47, 0x5a),
            RgbColor::new(0xf3, 0x8b, 0xa8),
            RgbColor::new(0xa6, 0xe3, 0xa1),
            RgbColor::new(0xf9, 0xe2, 0xaf),
            RgbColor::new(0x89, 0xb4, 0xfa),
            RgbColor::new(0xf5, 0xc2, 0xe7),
            RgbColor::new(0x94, 0xe2, 0xd5),
            RgbColor::new(0xba, 0xc2, 0xde),
            RgbColor::new(0x58, 0x5b, 0x70),
            RgbColor::new(0xf3, 0x8b, 0xa8),
            RgbColor::new(0xa6, 0xe3, 0xa1),
            RgbColor::new(0xf9, 0xe2, 0xaf),
            RgbColor::new(0x89, 0xb4, 0xfa),
            RgbColor::new(0xf5, 0xc2, 0xe7),
            RgbColor::new(0x94, 0xe2, 0xd5),
            RgbColor::new(0xa6, 0xad, 0xc8),
        ],
        palette_ext: BTreeMap::new(),
    }
}

pub fn dracula() -> Theme {
    Theme {
        name: "dracula".into(),
        background: RgbColor::new(0x28, 0x2a, 0x36),
        foreground: RgbColor::new(0xf8, 0xf8, 0xf2),
        cursor: RgbColor::new(0xf8, 0xf8, 0xf2),
        cursor_text: None,
        selection_bg: RgbColor::new(0x44, 0x47, 0x5a),
        selection_fg: None,
        bold_color: None,
        ui_surface: RgbColor::new(0x21, 0x22, 0x2c),
        ui_border: RgbColor::new(0x44, 0x47, 0x5a),
        accent: RgbColor::new(0xbd, 0x93, 0xf9),
        palette: [
            RgbColor::new(0x21, 0x22, 0x2c),
            RgbColor::new(0xff, 0x55, 0x55),
            RgbColor::new(0x50, 0xfa, 0x7b),
            RgbColor::new(0xf1, 0xfa, 0x8c),
            RgbColor::new(0xbd, 0x93, 0xf9),
            RgbColor::new(0xff, 0x79, 0xc6),
            RgbColor::new(0x8b, 0xe9, 0xfd),
            RgbColor::new(0xf8, 0xf8, 0xf2),
            RgbColor::new(0x62, 0x72, 0xa4),
            RgbColor::new(0xff, 0x6e, 0x6e),
            RgbColor::new(0x69, 0xff, 0x94),
            RgbColor::new(0xff, 0xff, 0xa5),
            RgbColor::new(0xd6, 0xac, 0xff),
            RgbColor::new(0xff, 0x92, 0xdf),
            RgbColor::new(0xa4, 0xff, 0xff),
            RgbColor::new(0xff, 0xff, 0xff),
        ],
        palette_ext: BTreeMap::new(),
    }
}

pub fn gruvbox_dark() -> Theme {
    Theme {
        name: "gruvbox-dark".into(),
        background: RgbColor::new(0x28, 0x28, 0x28),
        foreground: RgbColor::new(0xeb, 0xdb, 0xb2),
        cursor: RgbColor::new(0xeb, 0xdb, 0xb2),
        cursor_text: None,
        selection_bg: RgbColor::new(0x50, 0x49, 0x45),
        selection_fg: None,
        bold_color: None,
        ui_surface: RgbColor::new(0x1d, 0x20, 0x21),
        ui_border: RgbColor::new(0x3c, 0x38, 0x36),
        accent: RgbColor::new(0xfe, 0x80, 0x19),
        palette: [
            RgbColor::new(0x28, 0x28, 0x28),
            RgbColor::new(0xcc, 0x24, 0x1d),
            RgbColor::new(0x98, 0x97, 0x1a),
            RgbColor::new(0xd7, 0x99, 0x21),
            RgbColor::new(0x45, 0x85, 0x88),
            RgbColor::new(0xb1, 0x62, 0x86),
            RgbColor::new(0x68, 0x9d, 0x6a),
            RgbColor::new(0xa8, 0x99, 0x84),
            RgbColor::new(0x92, 0x83, 0x74),
            RgbColor::new(0xfb, 0x49, 0x34),
            RgbColor::new(0xb8, 0xbb, 0x26),
            RgbColor::new(0xfa, 0xbd, 0x2f),
            RgbColor::new(0x83, 0xa5, 0x98),
            RgbColor::new(0xd3, 0x86, 0x9b),
            RgbColor::new(0x8e, 0xc0, 0x7c),
            RgbColor::new(0xeb, 0xdb, 0xb2),
        ],
        palette_ext: BTreeMap::new(),
    }
}

pub fn nord() -> Theme {
    Theme {
        name: "nord".into(),
        background: RgbColor::new(0x2e, 0x34, 0x40),
        foreground: RgbColor::new(0xd8, 0xde, 0xe9),
        cursor: RgbColor::new(0xd8, 0xde, 0xe9),
        cursor_text: None,
        selection_bg: RgbColor::new(0x43, 0x4c, 0x5e),
        selection_fg: None,
        bold_color: None,
        ui_surface: RgbColor::new(0x24, 0x29, 0x33),
        ui_border: RgbColor::new(0x3b, 0x42, 0x52),
        accent: RgbColor::new(0x88, 0xc0, 0xd0),
        palette: [
            RgbColor::new(0x3b, 0x42, 0x52),
            RgbColor::new(0xbf, 0x61, 0x6a),
            RgbColor::new(0xa3, 0xbe, 0x8c),
            RgbColor::new(0xeb, 0xcb, 0x8b),
            RgbColor::new(0x81, 0xa1, 0xc1),
            RgbColor::new(0xb4, 0x8e, 0xad),
            RgbColor::new(0x88, 0xc0, 0xd0),
            RgbColor::new(0xe5, 0xe9, 0xf0),
            RgbColor::new(0x4c, 0x56, 0x6a),
            RgbColor::new(0xbf, 0x61, 0x6a),
            RgbColor::new(0xa3, 0xbe, 0x8c),
            RgbColor::new(0xeb, 0xcb, 0x8b),
            RgbColor::new(0x81, 0xa1, 0xc1),
            RgbColor::new(0xb4, 0x8e, 0xad),
            RgbColor::new(0x8f, 0xbc, 0xbb),
            RgbColor::new(0xec, 0xef, 0xf4),
        ],
        palette_ext: BTreeMap::new(),
    }
}

pub fn rose_pine() -> Theme {
    Theme {
        name: "rose-pine".into(),
        background: RgbColor::new(0x19, 0x17, 0x24),
        foreground: RgbColor::new(0xe0, 0xde, 0xf4),
        cursor: RgbColor::new(0x52, 0x4f, 0x67),
        cursor_text: None,
        selection_bg: RgbColor::new(0x40, 0x3d, 0x52),
        selection_fg: None,
        bold_color: None,
        ui_surface: RgbColor::new(0x1f, 0x1d, 0x2e),
        ui_border: RgbColor::new(0x26, 0x23, 0x3a),
        accent: RgbColor::new(0xeb, 0xbc, 0xba),
        palette: [
            RgbColor::new(0x26, 0x23, 0x3a),
            RgbColor::new(0xeb, 0x6f, 0x92),
            RgbColor::new(0x31, 0x74, 0x8f),
            RgbColor::new(0xf6, 0xc1, 0x77),
            RgbColor::new(0x9c, 0xcf, 0xd8),
            RgbColor::new(0xc4, 0xa7, 0xe7),
            RgbColor::new(0xeb, 0xbc, 0xba),
            RgbColor::new(0xe0, 0xde, 0xf4),
            RgbColor::new(0x6e, 0x6a, 0x86),
            RgbColor::new(0xeb, 0x6f, 0x92),
            RgbColor::new(0x31, 0x74, 0x8f),
            RgbColor::new(0xf6, 0xc1, 0x77),
            RgbColor::new(0x9c, 0xcf, 0xd8),
            RgbColor::new(0xc4, 0xa7, 0xe7),
            RgbColor::new(0xeb, 0xbc, 0xba),
            RgbColor::new(0xe0, 0xde, 0xf4),
        ],
        palette_ext: BTreeMap::new(),
    }
}

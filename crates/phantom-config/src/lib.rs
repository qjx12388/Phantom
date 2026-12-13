pub mod ghostty;
pub mod themes;
pub mod watcher;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use themes::{RgbColor, Theme};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CursorShape {
    #[default]
    Block,
    Underline,
    Bar,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshProfile {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub identity_file: Option<String>,
    pub startup_cmd: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncConfig {
    pub enabled: bool,
    pub lan_addr: Option<String>,
    pub remote_addr: Option<String>,
    pub ws_fallback_url: Option<String>,
    pub auto_attach_default: bool,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            lan_addr: Some("127.0.0.1:7420".into()),
            remote_addr: None,
            ws_fallback_url: Some("ws://127.0.0.1:7421".into()),
            auto_attach_default: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MetricAdjust {
    pub px: f32,
    pub percent: f32,
}

impl MetricAdjust {
    pub fn parse(val: &str) -> Option<Self> {
        let trimmed = val.trim();
        if trimmed.is_empty() {
            return Some(Self::default());
        }
        if let Some(pct) = trimmed.strip_suffix('%') {
            pct.trim()
                .parse::<f32>()
                .ok()
                .map(|percent| Self { px: 0.0, percent })
        } else {
            trimmed
                .parse::<f32>()
                .ok()
                .map(|px| Self { px, percent: 0.0 })
        }
    }

    pub fn apply(self, base: f32, scale: f32) -> f32 {
        base * (1.0 + self.percent / 100.0) + self.px * scale
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeybindRule {
    pub trigger: String,
    pub action: String,
    #[serde(default)]
    pub global: bool,
    #[serde(default)]
    pub unconsumed: bool,
    #[serde(default)]
    pub performable: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub font_family: String,
    pub font_family_fallbacks: Vec<String>,
    pub font_features: Vec<String>,
    pub font_size: f32,
    pub font_thicken: bool,
    pub font_thicken_strength: u8,
    pub ligatures: bool,
    pub adjust_cell_width: MetricAdjust,
    pub adjust_cell_height: MetricAdjust,
    pub adjust_font_baseline: MetricAdjust,
    pub theme: Theme,
    pub opacity: f32,
    pub faint_opacity: f32,
    pub minimum_contrast: f32,
    pub cursor_opacity: f32,
    pub unfocused_split_opacity: f32,
    pub unfocused_split_fill: Option<RgbColor>,
    pub split_divider_color: Option<RgbColor>,
    pub search_foreground: RgbColor,
    pub search_background: RgbColor,
    pub search_selected_foreground: RgbColor,
    pub search_selected_background: RgbColor,
    pub background_blur: bool,
    pub scrollback_lines: usize,
    pub hot_scrollback_lines: usize,
    pub scrollback_compression: bool,
    pub cursor_style: CursorShape,
    pub cursor_blink: bool,
    pub smooth_scroll: bool,
    pub padding_x: f32,
    pub padding_y: f32,
    pub window_padding_balance: bool,
    pub window_vsync: bool,
    pub window_width: u16,
    pub window_height: u16,
    pub window_position_x: Option<i32>,
    pub window_position_y: Option<i32>,
    pub window_decoration: String,
    pub window_theme: String,
    pub window_title: Option<String>,
    pub window_show_tab_bar: String,
    pub maximize: bool,
    pub fullscreen: bool,
    pub macos_titlebar_style: String,
    pub macos_window_buttons: String,
    pub macos_option_as_alt: String,
    pub macos_window_shadow: bool,
    pub macos_non_native_fullscreen: String,
    pub macos_auto_secure_input: bool,
    pub custom_shader_path: Option<String>,
    pub custom_shader_animation: bool,
    pub shell: Option<String>,
    pub initial_command: Option<String>,
    pub working_directory: Option<String>,
    pub env: Vec<(String, String)>,
    pub term: Option<String>,
    pub wait_after_command: bool,
    pub shell_integration: bool,
    pub quit_after_last_window_closed: bool,
    pub confirm_close_surface: String,
    pub keybindings: HashMap<String, String>,
    pub keybind_rules: Vec<KeybindRule>,
    pub keybinds_cleared: bool,
    pub mouse_hide_while_typing: bool,
    pub mouse_scroll_multiplier: f32,
    pub mouse_reporting: bool,
    pub focus_follows_mouse: bool,
    pub copy_on_select: String,
    pub selection_clear_on_typing: bool,
    pub selection_clear_on_copy: bool,
    pub clipboard_trim_trailing_spaces: bool,
    pub clipboard_paste_protection: bool,
    pub scroll_to_bottom_on_keystroke: bool,
    pub scroll_to_bottom_on_output: bool,
    pub ssh_profiles: Vec<SshProfile>,
    pub sync: SyncConfig,
    pub config_default_files: bool,
    pub ghostty_options: BTreeMap<String, Vec<String>>,
    #[serde(skip)]
    pub ghostty_unknown_keys: Vec<String>,
}

pub fn default_font_size() -> f32 {
    if cfg!(target_os = "macos") {
        13.0
    } else {
        12.0
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            font_family: String::new(),
            font_family_fallbacks: Vec::new(),
            font_features: Vec::new(),
            font_size: default_font_size(),
            font_thicken: false,
            font_thicken_strength: 255,
            ligatures: true,
            adjust_cell_width: MetricAdjust::default(),
            adjust_cell_height: MetricAdjust::default(),
            adjust_font_baseline: MetricAdjust::default(),
            theme: Theme::default(),
            opacity: 1.0,
            faint_opacity: 0.5,
            minimum_contrast: 1.0,
            cursor_opacity: 1.0,
            unfocused_split_opacity: 0.7,
            unfocused_split_fill: None,
            split_divider_color: None,
            search_foreground: RgbColor::new(0x00, 0x00, 0x00),
            search_background: RgbColor::new(0xff, 0xe0, 0x82),
            search_selected_foreground: RgbColor::new(0x00, 0x00, 0x00),
            search_selected_background: RgbColor::new(0xf2, 0xa5, 0x7e),
            background_blur: false,
            scrollback_lines: 100_000,
            hot_scrollback_lines: 4096,
            scrollback_compression: true,
            cursor_style: CursorShape::Block,
            cursor_blink: true,
            smooth_scroll: true,
            padding_x: 2.0,
            padding_y: 2.0,
            window_padding_balance: false,
            window_vsync: true,
            window_width: 0,
            window_height: 0,
            window_position_x: None,
            window_position_y: None,
            window_decoration: "auto".into(),
            window_theme: "auto".into(),
            window_title: None,
            window_show_tab_bar: "auto".into(),
            maximize: false,
            fullscreen: false,
            macos_titlebar_style: "transparent".into(),
            macos_window_buttons: "visible".into(),
            macos_option_as_alt: String::new(),
            macos_window_shadow: true,
            macos_non_native_fullscreen: "false".into(),
            macos_auto_secure_input: true,
            custom_shader_path: None,
            custom_shader_animation: true,
            shell: None,
            initial_command: None,
            working_directory: None,
            env: Vec::new(),
            term: None,
            wait_after_command: false,
            shell_integration: true,
            quit_after_last_window_closed: false,
            confirm_close_surface: "true".into(),
            keybindings: default_keybindings(),
            keybind_rules: Vec::new(),
            keybinds_cleared: false,
            mouse_hide_while_typing: false,
            mouse_scroll_multiplier: 3.0,
            mouse_reporting: true,
            focus_follows_mouse: false,
            copy_on_select: "none".into(),
            selection_clear_on_typing: true,
            selection_clear_on_copy: false,
            clipboard_trim_trailing_spaces: true,
            clipboard_paste_protection: true,
            scroll_to_bottom_on_keystroke: true,
            scroll_to_bottom_on_output: false,
            ssh_profiles: Vec::new(),
            sync: SyncConfig::default(),
            config_default_files: true,
            ghostty_options: BTreeMap::new(),
            ghostty_unknown_keys: Vec::new(),
        }
    }
}

fn default_keybindings() -> HashMap<String, String> {
    let mut map = HashMap::new();
    map.insert("cmd+t".into(), "new_tab".into());
    map.insert("cmd+w".into(), "close_surface".into());
    map.insert("cmd+d".into(), "new_split:right".into());
    map.insert("cmd+shift+d".into(), "new_split:down".into());
    map.insert("cmd+shift+p".into(), "toggle_command_palette".into());
    map.insert("cmd+f".into(), "start_search".into());
    map.insert("cmd+k".into(), "clear_screen".into());
    map.insert("cmd+shift+k".into(), "session_switcher".into());
    map.insert("cmd+shift+,".into(), "reload_config".into());
    map.insert("cmd+c".into(), "copy_to_clipboard".into());
    map.insert("cmd+v".into(), "paste_from_clipboard".into());
    map.insert("cmd+=".into(), "increase_font_size:1".into());
    map.insert("cmd++".into(), "increase_font_size:1".into());
    map.insert("cmd+-".into(), "decrease_font_size:1".into());
    map.insert("cmd+0".into(), "reset_font_size".into());
    map.insert("cmd+up".into(), "jump_to_prompt:-1".into());
    map.insert("cmd+down".into(), "jump_to_prompt:1".into());
    map.insert("cmd+q".into(), "quit".into());
    map
}

impl Config {
    pub fn default_config_path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("phantom")
            .join("config.toml")
    }

    /// Returns Phantom-native Ghostty-syntax configuration paths in lowest-to-highest precedence order.
    pub fn phantom_ghostty_config_paths() -> Vec<PathBuf> {
        let mut paths = Vec::new();
        let xdg_base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|h| h.join(".config")));
        if let Some(base) = xdg_base {
            let dir = base.join("phantom");
            for name in ["config", "config.ghostty"] {
                let candidate = dir.join(name);
                if !paths.contains(&candidate) {
                    paths.push(candidate);
                }
            }
        }
        if let Some(app_cfg) = dirs::config_dir() {
            let dir = app_cfg.join("phantom");
            for name in ["config", "config.ghostty"] {
                let candidate = dir.join(name);
                if !paths.contains(&candidate) {
                    paths.push(candidate);
                }
            }
        }
        paths
    }

    /// Resolves the highest-precedence existing configuration file (used for watching/opening).
    pub fn resolve_active_config_path(explicit_path: Option<&Path>) -> PathBuf {
        if let Some(p) = explicit_path {
            return p.to_path_buf();
        }
        let toml_path = Self::default_config_path();
        if toml_path.exists() {
            return toml_path;
        }
        for candidate in Self::phantom_ghostty_config_paths().into_iter().rev() {
            if candidate.exists() {
                return candidate;
            }
        }
        for candidate in ghostty::ghostty_config_paths().into_iter().rev() {
            if candidate.exists() {
                return candidate;
            }
        }
        toml_path
    }

    pub fn load_or_default(explicit_path: Option<&Path>) -> Self {
        if let Some(path) = explicit_path {
            return if path.exists() {
                Self::load_from_path(path).unwrap_or_default()
            } else {
                Self::default()
            };
        }
        let path = Self::default_config_path();
        if path.exists()
            && let Ok(cfg) = Self::load_from_path(&path)
        {
            return cfg;
        }
        // Load Ghostty-syntax configuration files in standard Ghostty precedence order,
        // letting Phantom's own `config` / `config.ghostty` override Ghostty defaults.
        let mut cfg = Self::default();
        for ghostty_path in ghostty::ghostty_config_paths() {
            if ghostty_path.exists() {
                let _ = ghostty::load_ghostty_file(&ghostty_path, &mut cfg);
            }
        }
        for phantom_path in Self::phantom_ghostty_config_paths() {
            if phantom_path.exists() {
                let _ = ghostty::load_ghostty_file(&phantom_path, &mut cfg);
            }
        }
        cfg
    }

    pub fn load_from_path(path: &Path) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let is_toml_ext = path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("toml"));

        if is_toml_ext {
            match toml::from_str::<Self>(&raw) {
                Ok(mut cfg) => {
                    Self::finalize_loaded_toml(&mut cfg, path.parent());
                    return Ok(cfg);
                }
                Err(toml_err) => {
                    if ghostty::looks_like_ghostty_config(&raw) {
                        let mut cfg = Self::default();
                        ghostty::load_ghostty_file(path, &mut cfg).map_err(|e| e.to_string())?;
                        return Ok(cfg);
                    }
                    return Err(toml_err.to_string());
                }
            }
        }

        // Non-.toml path (`config`, `config.ghostty`, etc.): parse Ghostty key=value natively,
        // falling back to TOML only if it looks like a TOML table document and contains no Ghostty syntax.
        let has_toml_section = raw.lines().any(|l| {
            let t = l.trim();
            t.starts_with('[') && t.ends_with(']')
        });
        if has_toml_section
            && !ghostty::looks_like_ghostty_config(&raw)
            && let Ok(mut cfg) = toml::from_str::<Self>(&raw)
        {
            Self::finalize_loaded_toml(&mut cfg, path.parent());
            return Ok(cfg);
        }

        let mut cfg = Self::default();
        ghostty::load_ghostty_file(path, &mut cfg).map_err(|e| e.to_string())?;
        Ok(cfg)
    }

    fn finalize_loaded_toml(cfg: &mut Self, base_dir: Option<&Path>) {
        // Allow specifying theme by name or path in TOML without overriding custom colors.
        if let Some(named) = themes::resolve_theme(&cfg.theme.name, base_dir, true)
            && cfg.theme.has_default_colors()
            && named != Theme::default()
        {
            cfg.theme = named;
        }
    }

    pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let body = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, body).map_err(|e| e.to_string())
    }

    /// Formats the active configuration in Ghostty `key = value` format (`--show-config`).
    pub fn format_ghostty_config(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("font-family = {}\n", self.font_family));
        for fb in &self.font_family_fallbacks {
            out.push_str(&format!("font-family = {fb}\n"));
        }
        out.push_str(&format!("font-size = {}\n", self.font_size));
        out.push_str(&format!("theme = {}\n", self.theme.name));
        out.push_str(&format!(
            "background = {}\n",
            self.theme.background.to_hex()
        ));
        out.push_str(&format!(
            "foreground = {}\n",
            self.theme.foreground.to_hex()
        ));
        out.push_str(&format!("cursor-color = {}\n", self.theme.cursor.to_hex()));
        if let Some(ct) = self.theme.cursor_text {
            out.push_str(&format!("cursor-text = {}\n", ct.to_hex()));
        }
        out.push_str(&format!(
            "selection-background = {}\n",
            self.theme.selection_bg.to_hex()
        ));
        if let Some(sf) = self.theme.selection_fg {
            out.push_str(&format!("selection-foreground = {}\n", sf.to_hex()));
        }
        if let Some(bc) = self.theme.bold_color {
            out.push_str(&format!("bold-color = {}\n", bc.to_hex()));
        }
        for (idx, c) in self.theme.palette.iter().enumerate() {
            out.push_str(&format!("palette = {idx}={}\n", c.to_hex()));
        }
        for (idx, c) in &self.theme.palette_ext {
            out.push_str(&format!("palette = {idx}={}\n", c.to_hex()));
        }
        out.push_str(&format!(
            "cursor-style = {}\n",
            match self.cursor_style {
                CursorShape::Block => "block",
                CursorShape::Underline => "underline",
                CursorShape::Bar => "bar",
            }
        ));
        out.push_str(&format!("cursor-style-blink = {}\n", self.cursor_blink));
        out.push_str(&format!("background-opacity = {}\n", self.opacity));
        out.push_str(&format!("faint-opacity = {}\n", self.faint_opacity));
        out.push_str(&format!(
            "unfocused-split-opacity = {}\n",
            self.unfocused_split_opacity
        ));
        out.push_str(&format!("window-padding-x = {}\n", self.padding_x));
        out.push_str(&format!("window-padding-y = {}\n", self.padding_y));
        out.push_str(&format!("window-width = {}\n", self.window_width));
        out.push_str(&format!("window-height = {}\n", self.window_height));
        out.push_str(&format!(
            "window-show-tab-bar = {}\n",
            self.window_show_tab_bar
        ));
        out.push_str(&format!("window-vsync = {}\n", self.window_vsync));
        out.push_str(&format!(
            "scrollback-limit-lines = {}\n",
            self.scrollback_lines
        ));
        out.push_str(&format!(
            "shell-integration = {}\n",
            if self.shell_integration {
                "detect"
            } else {
                "none"
            }
        ));
        if let Some(cmd) = &self.shell {
            out.push_str(&format!("command = {cmd}\n"));
        }
        if let Some(wd) = &self.working_directory {
            out.push_str(&format!("working-directory = {wd}\n"));
        }
        if let Some(title) = &self.window_title {
            out.push_str(&format!("title = {title}\n"));
        }
        for (k, v) in &self.env {
            out.push_str(&format!("env = {k}={v}\n"));
        }
        for rule in &self.keybind_rules {
            let mut prefix = String::new();
            if rule.global {
                prefix.push_str("global:");
            }
            if rule.unconsumed {
                prefix.push_str("unconsumed:");
            }
            if rule.performable {
                prefix.push_str("performable:");
            }
            out.push_str(&format!(
                "keybind = {prefix}{}={}\n",
                rule.trigger, rule.action
            ));
        }
        for (key, vals) in &self.ghostty_options {
            if matches!(
                key.as_str(),
                "font-family"
                    | "font-size"
                    | "theme"
                    | "background"
                    | "foreground"
                    | "cursor-color"
                    | "cursor-text"
                    | "selection-background"
                    | "selection-foreground"
                    | "bold-color"
                    | "palette"
                    | "cursor-style"
                    | "cursor-style-blink"
                    | "background-opacity"
                    | "faint-opacity"
                    | "unfocused-split-opacity"
                    | "window-padding-x"
                    | "window-padding-y"
                    | "window-width"
                    | "window-height"
                    | "window-show-tab-bar"
                    | "window-vsync"
                    | "scrollback-limit-lines"
                    | "shell-integration"
                    | "command"
                    | "working-directory"
                    | "title"
                    | "env"
                    | "keybind"
            ) {
                continue;
            }
            for v in vals {
                out.push_str(&format!("{key} = {v}\n"));
            }
        }
        out
    }
}

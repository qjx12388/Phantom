pub mod ghostty;
mod ghostty_data;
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

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandPaletteEntry {
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub action: String,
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
    #[serde(default)]
    pub all: bool,
    #[serde(default)]
    pub sequence: Vec<String>,
    #[serde(default)]
    pub key_table: Option<String>,
    #[serde(default)]
    pub chained_actions: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub font_family: String,
    pub font_family_fallbacks: Vec<String>,
    pub font_family_bold: Option<String>,
    pub font_family_italic: Option<String>,
    pub font_family_bold_italic: Option<String>,
    pub font_style: String,
    pub font_style_bold: String,
    pub font_style_italic: String,
    pub font_style_bold_italic: String,
    pub font_synthetic_style: Vec<String>,
    pub font_features: Vec<String>,
    pub font_size: f32,
    pub font_variation: Vec<(String, f32)>,
    pub font_variation_bold: Vec<(String, f32)>,
    pub font_variation_italic: Vec<(String, f32)>,
    pub font_variation_bold_italic: Vec<(String, f32)>,
    pub font_codepoint_map: Vec<(String, String)>,
    pub clipboard_codepoint_map: Vec<(String, String)>,
    pub font_thicken: bool,
    pub font_thicken_strength: u8,
    pub font_shaping_break: Vec<String>,
    pub alpha_blending: String,
    pub ligatures: bool,
    pub adjust_cell_width: MetricAdjust,
    pub adjust_cell_height: MetricAdjust,
    pub adjust_font_baseline: MetricAdjust,
    pub adjust_underline_position: MetricAdjust,
    pub adjust_underline_thickness: MetricAdjust,
    pub adjust_strikethrough_position: MetricAdjust,
    pub adjust_strikethrough_thickness: MetricAdjust,
    pub adjust_overline_position: MetricAdjust,
    pub adjust_overline_thickness: MetricAdjust,
    pub adjust_cursor_thickness: MetricAdjust,
    pub adjust_cursor_height: MetricAdjust,
    pub adjust_box_thickness: MetricAdjust,
    pub adjust_icon_height: MetricAdjust,
    pub grapheme_width_method: String,
    pub freetype_load_flags: Vec<String>,
    pub language: Option<String>,
    pub theme: Theme,
    pub bold_is_bright: bool,
    pub background_image: Option<String>,
    pub background_image_opacity: f32,
    pub background_image_position: String,
    pub background_image_fit: String,
    pub background_image_repeat: bool,
    pub opacity: f32,
    pub background_opacity_cells: bool,
    pub faint_opacity: f32,
    pub minimum_contrast: f32,
    pub palette_generate: bool,
    pub palette_harmonious: bool,
    pub cursor_opacity: f32,
    pub cursor_click_to_move: bool,
    pub unfocused_split_opacity: f32,
    pub unfocused_split_fill: Option<RgbColor>,
    pub split_divider_color: Option<RgbColor>,
    pub split_preserve_zoom: Vec<String>,
    pub search_foreground: RgbColor,
    pub search_background: RgbColor,
    pub search_selected_foreground: RgbColor,
    pub search_selected_background: RgbColor,
    pub background_blur: bool,
    pub background_blur_style: String,
    pub scrollback_lines: usize,
    pub scrollback_limit_bytes: usize,
    pub hot_scrollback_lines: usize,
    pub scrollback_compression: bool,
    pub scrollbar: String,
    pub cursor_style: CursorShape,
    pub cursor_blink: bool,
    pub smooth_scroll: bool,
    pub padding_x: f32,
    pub padding_y: f32,
    pub padding_left: f32,
    pub padding_right: f32,
    pub padding_top: f32,
    pub padding_bottom: f32,
    pub window_padding_balance: bool,
    pub window_padding_color: String,
    pub window_vsync: bool,
    pub window_inherit_working_directory: bool,
    pub tab_inherit_working_directory: bool,
    pub split_inherit_working_directory: bool,
    pub window_inherit_font_size: bool,
    pub window_width: u16,
    pub window_height: u16,
    pub window_position_x: Option<i32>,
    pub window_position_y: Option<i32>,
    pub window_decoration: String,
    pub window_title_font_family: Option<String>,
    pub window_subtitle: String,
    pub window_theme: String,
    pub window_colorspace: String,
    pub window_save_state: String,
    pub window_step_resize: bool,
    pub window_new_tab_position: String,
    pub window_title: Option<String>,
    pub class: Option<String>,
    pub x11_instance_name: Option<String>,
    pub window_show_tab_bar: String,
    pub window_titlebar_background: Option<RgbColor>,
    pub window_titlebar_foreground: Option<RgbColor>,
    pub drag_handle: String,
    pub resize_overlay: String,
    pub resize_overlay_position: String,
    pub resize_overlay_duration_ms: u64,
    pub maximize: bool,
    pub fullscreen: bool,
    pub initial_window: bool,
    pub undo_timeout_ms: u64,
    pub quit_after_last_window_closed_delay_ms: Option<u64>,
    pub macos_titlebar_style: String,
    pub macos_titlebar_proxy_icon: String,
    pub macos_dock_drop_behavior: String,
    pub macos_window_buttons: String,
    pub macos_option_as_alt: String,
    pub macos_window_shadow: bool,
    pub macos_hidden: String,
    pub macos_non_native_fullscreen: String,
    pub macos_auto_secure_input: bool,
    pub macos_secure_input_indication: bool,
    pub macos_applescript: bool,
    pub macos_icon: String,
    pub macos_custom_icon: Option<String>,
    pub macos_icon_frame: String,
    pub macos_icon_ghost_color: Option<RgbColor>,
    pub macos_icon_screen_color: Vec<RgbColor>,
    pub macos_shortcuts: String,
    pub custom_shader_path: Option<String>,
    pub custom_shader_paths: Vec<String>,
    pub custom_shader_animation: bool,
    pub shell: Option<String>,
    pub initial_command: Option<String>,
    pub working_directory: Option<String>,
    pub env: Vec<(String, String)>,
    pub input: Vec<String>,
    pub term: Option<String>,
    pub enquiry_response: String,
    pub wait_after_command: bool,
    pub abnormal_command_exit_runtime: u64,
    pub notify_on_command_finish: String,
    pub notify_on_command_finish_action: Vec<String>,
    pub notify_on_command_finish_after_ms: u64,
    pub shell_integration: bool,
    pub shell_integration_features: Vec<String>,
    pub command_palette_entries: Vec<CommandPaletteEntry>,
    pub command_palette_cleared: bool,
    pub osc_color_report_format: String,
    pub vt_kam_allowed: bool,
    pub vt_window_resize_allowed: bool,
    pub vt_xt_checksum_report: bool,
    pub vt_xt_checksum_extension: Vec<String>,
    pub bell_features: Vec<String>,
    pub bell_audio_path: Option<String>,
    pub bell_audio_volume: f32,
    pub app_notifications: Vec<String>,
    pub desktop_notifications: bool,
    pub progress_style: bool,
    pub title_report: bool,
    pub image_storage_limit: u64,
    pub quick_terminal_position: String,
    pub quick_terminal_size: String,
    pub quick_terminal_screen: String,
    pub quick_terminal_animation_duration: f32,
    pub quick_terminal_autohide: bool,
    pub quick_terminal_space_behavior: String,
    pub quick_terminal_keyboard_interactivity: String,
    pub quit_after_last_window_closed: bool,
    pub confirm_close_surface: String,
    pub keybindings: HashMap<String, String>,
    pub keybind_rules: Vec<KeybindRule>,
    pub keybinds_cleared: bool,
    pub key_remaps: Vec<(String, String)>,
    pub mouse_hide_while_typing: bool,
    pub mouse_shift_capture: String,
    pub mouse_scroll_multiplier: f32,
    pub mouse_reporting: bool,
    pub focus_follows_mouse: bool,
    pub right_click_action: String,
    pub middle_click_action: String,
    pub click_repeat_interval: u32,
    pub copy_on_select: String,
    pub selection_clear_on_typing: bool,
    pub selection_clear_on_copy: bool,
    pub selection_word_chars: String,
    pub clipboard_read: String,
    pub clipboard_write: String,
    pub clipboard_write_limit_bytes: usize,
    pub clipboard_trim_trailing_spaces: bool,
    pub clipboard_paste_protection: bool,
    pub clipboard_paste_bracketed_safe: bool,
    pub custom_links: Vec<String>,
    pub link_url: bool,
    pub link_osc8: bool,
    pub link_previews: String,
    pub scroll_to_bottom_on_keystroke: bool,
    pub scroll_to_bottom_on_output: bool,
    pub auto_update: Option<String>,
    pub auto_update_channel: Option<String>,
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

pub fn default_alpha_blending() -> &'static str {
    if cfg!(target_os = "macos") {
        "native"
    } else {
        "linear-corrected"
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            font_family: String::new(),
            font_family_fallbacks: Vec::new(),
            font_family_bold: None,
            font_family_italic: None,
            font_family_bold_italic: None,
            font_style: "default".into(),
            font_style_bold: "default".into(),
            font_style_italic: "default".into(),
            font_style_bold_italic: "default".into(),
            font_synthetic_style: vec!["bold".into(), "italic".into(), "bold-italic".into()],
            font_features: Vec::new(),
            font_size: default_font_size(),
            font_variation: Vec::new(),
            font_variation_bold: Vec::new(),
            font_variation_italic: Vec::new(),
            font_variation_bold_italic: Vec::new(),
            font_codepoint_map: Vec::new(),
            clipboard_codepoint_map: Vec::new(),
            font_thicken: false,
            font_thicken_strength: 255,
            font_shaping_break: vec!["cursor".into()],
            alpha_blending: default_alpha_blending().into(),
            ligatures: true,
            adjust_cell_width: MetricAdjust::default(),
            adjust_cell_height: MetricAdjust::default(),
            adjust_font_baseline: MetricAdjust::default(),
            adjust_underline_position: MetricAdjust::default(),
            adjust_underline_thickness: MetricAdjust::default(),
            adjust_strikethrough_position: MetricAdjust::default(),
            adjust_strikethrough_thickness: MetricAdjust::default(),
            adjust_overline_position: MetricAdjust::default(),
            adjust_overline_thickness: MetricAdjust::default(),
            adjust_cursor_thickness: MetricAdjust::default(),
            adjust_cursor_height: MetricAdjust::default(),
            adjust_box_thickness: MetricAdjust::default(),
            adjust_icon_height: MetricAdjust::default(),
            grapheme_width_method: "unicode".into(),
            freetype_load_flags: vec!["hinting".into(), "autohint".into(), "light".into()],
            language: None,
            theme: Theme::default(),
            bold_is_bright: false,
            background_image: None,
            background_image_opacity: 1.0,
            background_image_position: "center".into(),
            background_image_fit: "contain".into(),
            background_image_repeat: false,
            opacity: 1.0,
            background_opacity_cells: false,
            faint_opacity: 0.5,
            minimum_contrast: 1.0,
            palette_generate: false,
            palette_harmonious: false,
            cursor_opacity: 1.0,
            cursor_click_to_move: true,
            unfocused_split_opacity: 0.7,
            unfocused_split_fill: None,
            split_divider_color: None,
            split_preserve_zoom: Vec::new(),
            search_foreground: RgbColor::new(0x00, 0x00, 0x00),
            search_background: RgbColor::new(0xff, 0xe0, 0x82),
            search_selected_foreground: RgbColor::new(0x00, 0x00, 0x00),
            search_selected_background: RgbColor::new(0xf2, 0xa5, 0x7e),
            background_blur: false,
            background_blur_style: "false".into(),
            scrollback_lines: 100_000,
            scrollback_limit_bytes: 50_000_000,
            hot_scrollback_lines: 4096,
            scrollback_compression: true,
            scrollbar: "system".into(),
            cursor_style: CursorShape::Block,
            cursor_blink: true,
            smooth_scroll: true,
            padding_x: 2.0,
            padding_y: 2.0,
            padding_left: 2.0,
            padding_right: 2.0,
            padding_top: 2.0,
            padding_bottom: 2.0,
            window_padding_balance: false,
            window_padding_color: "background".into(),
            window_vsync: true,
            window_inherit_working_directory: true,
            tab_inherit_working_directory: true,
            split_inherit_working_directory: true,
            window_inherit_font_size: true,
            window_width: 0,
            window_height: 0,
            window_position_x: None,
            window_position_y: None,
            window_decoration: "auto".into(),
            window_title_font_family: None,
            window_subtitle: "false".into(),
            window_theme: "auto".into(),
            window_colorspace: "srgb".into(),
            window_save_state: "default".into(),
            window_step_resize: false,
            window_new_tab_position: "current".into(),
            window_title: None,
            class: None,
            x11_instance_name: None,
            window_show_tab_bar: "auto".into(),
            window_titlebar_background: None,
            window_titlebar_foreground: None,
            drag_handle: "auto".into(),
            resize_overlay: "after-first".into(),
            resize_overlay_position: "center".into(),
            resize_overlay_duration_ms: 750,
            maximize: false,
            fullscreen: false,
            initial_window: true,
            undo_timeout_ms: 5000,
            quit_after_last_window_closed_delay_ms: None,
            macos_titlebar_style: "transparent".into(),
            macos_titlebar_proxy_icon: "visible".into(),
            macos_dock_drop_behavior: "new-tab".into(),
            macos_window_buttons: "visible".into(),
            macos_option_as_alt: String::new(),
            macos_window_shadow: true,
            macos_hidden: "never".into(),
            macos_non_native_fullscreen: "false".into(),
            macos_auto_secure_input: true,
            macos_secure_input_indication: true,
            macos_applescript: true,
            macos_icon: "official".into(),
            macos_custom_icon: None,
            macos_icon_frame: "aluminum".into(),
            macos_icon_ghost_color: None,
            macos_icon_screen_color: Vec::new(),
            macos_shortcuts: "ask".into(),
            custom_shader_path: None,
            custom_shader_paths: Vec::new(),
            custom_shader_animation: true,
            shell: None,
            initial_command: None,
            working_directory: None,
            env: Vec::new(),
            input: Vec::new(),
            term: None,
            enquiry_response: String::new(),
            wait_after_command: false,
            abnormal_command_exit_runtime: 250,
            notify_on_command_finish: "never".into(),
            notify_on_command_finish_action: vec!["bell".into()],
            notify_on_command_finish_after_ms: 5000,
            shell_integration: true,
            shell_integration_features: vec!["cursor".into(), "title".into(), "path".into()],
            command_palette_entries: Vec::new(),
            command_palette_cleared: false,
            osc_color_report_format: "16-bit".into(),
            vt_kam_allowed: false,
            vt_window_resize_allowed: false,
            vt_xt_checksum_report: false,
            vt_xt_checksum_extension: vec!["negate".into(), "attributes".into(), "trim".into()],
            bell_features: vec!["attention".into(), "title".into()],
            bell_audio_path: None,
            bell_audio_volume: 0.5,
            app_notifications: vec!["clipboard-copy".into(), "config-reload".into()],
            desktop_notifications: true,
            progress_style: true,
            title_report: false,
            image_storage_limit: 320_000_000,
            quick_terminal_position: "top".into(),
            quick_terminal_size: String::new(),
            quick_terminal_screen: "main".into(),
            quick_terminal_animation_duration: 0.2,
            quick_terminal_autohide: cfg!(target_os = "macos"),
            quick_terminal_space_behavior: "move".into(),
            quick_terminal_keyboard_interactivity: "on-demand".into(),
            quit_after_last_window_closed: true,
            confirm_close_surface: "true".into(),
            keybindings: default_keybindings(),
            keybind_rules: Vec::new(),
            keybinds_cleared: false,
            key_remaps: Vec::new(),
            mouse_hide_while_typing: false,
            mouse_shift_capture: "false".into(),
            mouse_scroll_multiplier: 3.0,
            mouse_reporting: true,
            focus_follows_mouse: false,
            right_click_action: "context-menu".into(),
            middle_click_action: "primary-paste".into(),
            click_repeat_interval: 0,
            copy_on_select: "none".into(),
            selection_clear_on_typing: true,
            selection_clear_on_copy: false,
            selection_word_chars: " \t'\"│`|:;,()[]{}<>$".into(),
            clipboard_read: "ask".into(),
            clipboard_write: "allow".into(),
            clipboard_write_limit_bytes: 67_108_864,
            clipboard_trim_trailing_spaces: true,
            clipboard_paste_protection: true,
            clipboard_paste_bracketed_safe: true,
            custom_links: Vec::new(),
            link_url: true,
            link_osc8: true,
            link_previews: "true".into(),
            scroll_to_bottom_on_keystroke: true,
            scroll_to_bottom_on_output: false,
            auto_update: None,
            auto_update_channel: None,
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

    /// Formats a font size cleanly (`13`, `13.5`, `14.25`).
    pub fn format_font_size(size: f32) -> String {
        if (size - size.round()).abs() < 0.005 {
            format!("{}", size.round() as i32)
        } else {
            let s = format!("{size:.2}");
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        }
    }

    /// Resolves the Phantom-owned configuration file to write interactive setting changes to.
    /// Never targets Ghostty's `com.mitchellh.ghostty/config`, so Ghostty layering stays intact.
    pub fn resolve_writable_config_path(explicit_path: Option<&Path>) -> PathBuf {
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
        if let Some(app_cfg) = dirs::config_dir() {
            return app_cfg.join("phantom").join("config");
        }
        let xdg_base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|h| h.join(".config")));
        if let Some(base) = xdg_base {
            return base.join("phantom").join("config");
        }
        PathBuf::from("phantom").join("config")
    }

    /// Surgically persists `font-family` and/or `font-size` in either Ghostty `key = value`
    /// format or TOML format while preserving comments and unrelated settings.
    pub fn persist_font_settings(
        path: &Path,
        font_family: Option<&str>,
        font_size: Option<f32>,
    ) -> Result<(), String> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let raw = if path.exists() {
            std::fs::read_to_string(path).map_err(|e| e.to_string())?
        } else {
            String::new()
        };
        let is_toml_ext = path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("toml"));
        let has_toml_section = raw.lines().any(|l| {
            let t = l.trim();
            t.starts_with('[') && t.ends_with(']')
        });
        let is_toml = is_toml_ext || (has_toml_section && !ghostty::looks_like_ghostty_config(&raw));

        let mut lines: Vec<String> = raw.lines().map(str::to_owned).collect();

        if is_toml {
            let update_toml_key = |lines: &mut Vec<String>, key: &str, value: &str| {
                let first_section = lines
                    .iter()
                    .position(|l| l.trim().starts_with('['));
                let search_end = first_section.unwrap_or(lines.len());
                let new_line = format!("{key} = {value}");
                if let Some(idx) = lines[..search_end].iter().position(|l| {
                    let t = l.trim();
                    if t.is_empty() || t.starts_with('#') {
                        return false;
                    }
                    t.split_once('=').is_some_and(|(k, _)| k.trim() == key)
                }) {
                    lines[idx] = new_line;
                } else if let Some(sec_idx) = first_section {
                    lines.insert(sec_idx, new_line);
                } else {
                    lines.push(new_line);
                }
            };
            if let Some(fam) = font_family {
                let encoded = toml::Value::String(fam.trim().to_owned()).to_string();
                update_toml_key(&mut lines, "font_family", &encoded);
            }
            if let Some(sz) = font_size {
                let clamped = sz.clamp(6.0, 96.0);
                // toml 0.8 + serde rejects bare integers for f32 fields, so always include a decimal.
                let encoded = if (clamped - clamped.round()).abs() < 0.005 {
                    format!("{:.1}", clamped.round())
                } else {
                    Self::format_font_size(clamped)
                };
                update_toml_key(&mut lines, "font_size", &encoded);
            }
        } else {
            fn ghostty_kv(line: &str) -> Option<(&str, &str)> {
                let t = line.trim();
                if t.is_empty() || t.starts_with('#') {
                    return None;
                }
                t.split_once('=').map(|(k, v)| (k.trim(), v.trim()))
            }

            if let Some(fam) = font_family {
                let trimmed = fam.trim();
                if trimmed.is_empty() {
                    let mut kept_first = false;
                    lines.retain_mut(|line| {
                        if ghostty_kv(line).is_some_and(|(k, _)| k == "font-family") {
                            if !kept_first {
                                *line = "font-family =".to_owned();
                                kept_first = true;
                                true
                            } else {
                                false
                            }
                        } else {
                            true
                        }
                    });
                    if !kept_first {
                        lines.push("font-family =".to_owned());
                    }
                } else {
                    let replacement = format!("font-family = {trimmed}");
                    let first_non_empty = lines.iter().position(|line| {
                        ghostty_kv(line)
                            .is_some_and(|(k, v)| k == "font-family" && !v.is_empty())
                    });
                    if let Some(idx) = first_non_empty {
                        lines[idx] = replacement;
                    } else {
                        let mut replaced_empty = false;
                        lines.retain_mut(|line| {
                            if ghostty_kv(line).is_some_and(|(k, _)| k == "font-family") {
                                if !replaced_empty {
                                    *line = replacement.clone();
                                    replaced_empty = true;
                                    true
                                } else {
                                    false
                                }
                            } else {
                                true
                            }
                        });
                        if !replaced_empty {
                            lines.push(replacement);
                        }
                    }
                }
            }

            if let Some(sz) = font_size {
                let clamped = sz.clamp(6.0, 96.0);
                let replacement = format!("font-size = {}", Self::format_font_size(clamped));
                let mut kept_first = false;
                lines.retain_mut(|line| {
                    if ghostty_kv(line).is_some_and(|(k, _)| k == "font-size") {
                        if !kept_first {
                            *line = replacement.clone();
                            kept_first = true;
                            true
                        } else {
                            false
                        }
                    } else {
                        true
                    }
                });
                if !kept_first {
                    lines.push(replacement);
                }
            }
        }

        let mut out = lines.join("\n");
        if !out.is_empty() {
            out.push('\n');
        }
        std::fs::write(path, out).map_err(|e| e.to_string())
    }

    /// Loads a sequence of Ghostty-syntax configuration files in lowest-to-highest precedence order,
    /// discarding all lower-precedence files whenever a higher-precedence file sets
    /// `config-default-files = false`.
    pub fn load_from_layered_paths(paths: &[PathBuf]) -> Self {
        let mut cfg = Self::default();
        for path in paths {
            if !path.exists() {
                continue;
            }
            let mut layer = Self::default();
            if ghostty::load_ghostty_file(path, &mut layer).is_ok() {
                if !layer.config_default_files {
                    cfg = layer;
                } else {
                    let _ = ghostty::load_ghostty_file(path, &mut cfg);
                }
            }
        }
        cfg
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
        // letting Phantom's own `config` / `config.ghostty` override Ghostty defaults,
        // while honoring `config-default-files = false` in any higher-precedence file.
        let mut layered = ghostty::ghostty_config_paths();
        layered.extend(Self::phantom_ghostty_config_paths());
        Self::load_from_layered_paths(&layered)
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

    /// Formats a `KeybindRule` back into Ghostty `keybind = ...` RHS syntax.
    fn format_keybind_rule(rule: &KeybindRule) -> String {
        let mut s = String::new();
        if let Some(table) = &rule.key_table {
            s.push_str(table);
            s.push('/');
        }
        if rule.global {
            s.push_str("global:");
        } else if rule.all {
            s.push_str("all:");
        }
        if rule.unconsumed {
            s.push_str("unconsumed:");
        }
        if rule.performable {
            s.push_str("performable:");
        }
        if rule.sequence.len() > 1 {
            s.push_str(&rule.sequence.join(">"));
        } else {
            s.push_str(&rule.trigger);
        }
        s.push('=');
        s.push_str(&rule.action);
        s
    }

    fn format_metric(m: MetricAdjust) -> String {
        if m.percent != 0.0 {
            format!("{}%", m.percent)
        } else if m.px != 0.0 {
            format!("{}", m.px)
        } else {
            String::new()
        }
    }

    fn format_padding(first: f32, second: f32) -> String {
        if (first - second).abs() < f32::EPSILON {
            format!("{first}")
        } else {
            format!("{first},{second}")
        }
    }

    /// Parses `clipboard_codepoint_map` entries into `(start_cp, end_cp, replacement)` tuples,
    /// decoding `U+XXXX` replacement codepoints to UTF-8 strings.
    pub fn parsed_clipboard_codepoint_map(&self) -> Vec<(u32, u32, String)> {
        let mut out = Vec::new();
        for (range_raw, repl_raw) in &self.clipboard_codepoint_map {
            let Ok(ranges) = ghostty::parse_clipboard_codepoint_ranges(range_raw) else {
                continue;
            };
            let Some(repl) = ghostty::decode_clipboard_replacement(repl_raw) else {
                continue;
            };
            for (start, end) in ranges {
                out.push((start, end, repl.clone()));
            }
        }
        out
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
        if self.bold_is_bright {
            out.push_str("bold-color = bright\n");
        } else if let Some(bc) = self.theme.bold_color {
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
        out.push_str(&format!(
            "background-blur = {}\n",
            if self.background_blur_style.is_empty() {
                if self.background_blur { "true" } else { "false" }
            } else {
                &self.background_blur_style
            }
        ));
        out.push_str(&format!("faint-opacity = {}\n", self.faint_opacity));
        out.push_str(&format!(
            "unfocused-split-opacity = {}\n",
            self.unfocused_split_opacity
        ));
        out.push_str(&format!(
            "window-padding-x = {}\n",
            Self::format_padding(self.padding_left, self.padding_right)
        ));
        out.push_str(&format!(
            "window-padding-y = {}\n",
            Self::format_padding(self.padding_top, self.padding_bottom)
        ));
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
        for link in &self.custom_links {
            out.push_str(&format!("link = {link}\n"));
        }
        if !self.quick_terminal_size.is_empty() {
            out.push_str(&format!(
                "quick-terminal-size = {}\n",
                self.quick_terminal_size
            ));
        }
        if !self.custom_shader_paths.is_empty() {
            for shader in &self.custom_shader_paths {
                out.push_str(&format!("custom-shader = {shader}\n"));
            }
        } else if let Some(shader) = &self.custom_shader_path {
            out.push_str(&format!("custom-shader = {shader}\n"));
        }
        for (from, to) in &self.key_remaps {
            out.push_str(&format!("key-remap = {from}={to}\n"));
        }
        for rule in &self.keybind_rules {
            out.push_str(&format!("keybind = {}\n", Self::format_keybind_rule(rule)));
            for chained in &rule.chained_actions {
                out.push_str(&format!("keybind = chain={chained}\n"));
            }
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
                    | "background-blur"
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
                    | "link"
                    | "quick-terminal-size"
                    | "custom-shader"
                    | "key-remap"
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

    /// Formats only the configuration options that differ from defaults (`+show-config --changes-only`).
    pub fn format_ghostty_changes_only(&self) -> String {
        let def = Self::default();
        let mut out = String::new();
        macro_rules! push_if_ne {
            ($key:expr, $val:expr, $defval:expr) => {
                if $val != $defval {
                    out.push_str(&format!("{} = {}\n", $key, $val));
                }
            };
        }
        macro_rules! push_opt {
            ($key:expr, $val:expr, $defval:expr) => {
                if $val != $defval {
                    out.push_str(&format!("{} = {}\n", $key, $val.as_deref().unwrap_or("")));
                }
            };
        }
        macro_rules! push_metric {
            ($key:expr, $val:expr, $defval:expr) => {
                if $val != $defval {
                    out.push_str(&format!("{} = {}\n", $key, Self::format_metric($val)));
                }
            };
        }
        macro_rules! push_color_opt {
            ($key:expr, $val:expr, $defval:expr) => {
                if $val != $defval {
                    let s = $val.map(RgbColor::to_hex).unwrap_or_default();
                    out.push_str(&format!("{} = {}\n", $key, s));
                }
            };
        }
        macro_rules! push_list {
            ($key:expr, $val:expr, $defval:expr) => {
                if $val != $defval {
                    out.push_str(&format!("{} = {}\n", $key, $val.join(",")));
                }
            };
        }

        push_opt!("language", self.language, def.language);
        if self.font_family != def.font_family || self.font_family_fallbacks != def.font_family_fallbacks {
            if !self.font_family.is_empty() {
                out.push_str(&format!("font-family = {}\n", self.font_family));
            }
            for fb in &self.font_family_fallbacks {
                out.push_str(&format!("font-family = {fb}\n"));
            }
            if self.font_family.is_empty() && self.font_family_fallbacks.is_empty() {
                out.push_str("font-family = \n");
            }
        }
        push_opt!("font-family-bold", self.font_family_bold, def.font_family_bold);
        push_opt!("font-family-italic", self.font_family_italic, def.font_family_italic);
        push_opt!("font-family-bold-italic", self.font_family_bold_italic, def.font_family_bold_italic);
        push_if_ne!("font-style", self.font_style, def.font_style);
        push_if_ne!("font-style-bold", self.font_style_bold, def.font_style_bold);
        push_if_ne!("font-style-italic", self.font_style_italic, def.font_style_italic);
        push_if_ne!("font-style-bold-italic", self.font_style_bold_italic, def.font_style_bold_italic);
        push_list!("font-synthetic-style", self.font_synthetic_style, def.font_synthetic_style);
        if self.font_features != def.font_features {
            for f in &self.font_features {
                out.push_str(&format!("font-feature = {f}\n"));
            }
        }
        if (self.font_size - def.font_size).abs() > f32::EPSILON {
            out.push_str(&format!("font-size = {}\n", self.font_size));
        }
        for (key, list, deflist) in [
            ("font-variation", &self.font_variation, &def.font_variation),
            ("font-variation-bold", &self.font_variation_bold, &def.font_variation_bold),
            ("font-variation-italic", &self.font_variation_italic, &def.font_variation_italic),
            ("font-variation-bold-italic", &self.font_variation_bold_italic, &def.font_variation_bold_italic),
        ] {
            if list != deflist {
                for (axis, val) in list {
                    out.push_str(&format!("{key} = {axis}={val}\n"));
                }
            }
        }
        for (key, list, deflist) in [
            ("font-codepoint-map", &self.font_codepoint_map, &def.font_codepoint_map),
            ("clipboard-codepoint-map", &self.clipboard_codepoint_map, &def.clipboard_codepoint_map),
        ] {
            if list != deflist {
                for (range, target) in list {
                    out.push_str(&format!("{key} = {range}={target}\n"));
                }
            }
        }
        push_if_ne!("font-thicken", self.font_thicken, def.font_thicken);
        push_if_ne!("font-thicken-strength", self.font_thicken_strength, def.font_thicken_strength);
        push_list!("font-shaping-break", self.font_shaping_break, def.font_shaping_break);
        push_if_ne!("alpha-blending", self.alpha_blending, def.alpha_blending);
        push_metric!("adjust-cell-width", self.adjust_cell_width, def.adjust_cell_width);
        push_metric!("adjust-cell-height", self.adjust_cell_height, def.adjust_cell_height);
        push_metric!("adjust-font-baseline", self.adjust_font_baseline, def.adjust_font_baseline);
        push_metric!("adjust-underline-position", self.adjust_underline_position, def.adjust_underline_position);
        push_metric!("adjust-underline-thickness", self.adjust_underline_thickness, def.adjust_underline_thickness);
        push_metric!("adjust-strikethrough-position", self.adjust_strikethrough_position, def.adjust_strikethrough_position);
        push_metric!("adjust-strikethrough-thickness", self.adjust_strikethrough_thickness, def.adjust_strikethrough_thickness);
        push_metric!("adjust-overline-position", self.adjust_overline_position, def.adjust_overline_position);
        push_metric!("adjust-overline-thickness", self.adjust_overline_thickness, def.adjust_overline_thickness);
        push_metric!("adjust-cursor-thickness", self.adjust_cursor_thickness, def.adjust_cursor_thickness);
        push_metric!("adjust-cursor-height", self.adjust_cursor_height, def.adjust_cursor_height);
        push_metric!("adjust-box-thickness", self.adjust_box_thickness, def.adjust_box_thickness);
        push_metric!("adjust-icon-height", self.adjust_icon_height, def.adjust_icon_height);
        push_if_ne!("grapheme-width-method", self.grapheme_width_method, def.grapheme_width_method);
        push_list!("freetype-load-flags", self.freetype_load_flags, def.freetype_load_flags);

        push_if_ne!("theme", self.theme.name, def.theme.name);
        if self.theme.background != def.theme.background {
            out.push_str(&format!("background = {}\n", self.theme.background.to_hex()));
        }
        if self.theme.foreground != def.theme.foreground {
            out.push_str(&format!("foreground = {}\n", self.theme.foreground.to_hex()));
        }
        push_opt!("background-image", self.background_image, def.background_image);
        if (self.background_image_opacity - def.background_image_opacity).abs() > f32::EPSILON {
            out.push_str(&format!("background-image-opacity = {}\n", self.background_image_opacity));
        }
        push_if_ne!("background-image-position", self.background_image_position, def.background_image_position);
        push_if_ne!("background-image-fit", self.background_image_fit, def.background_image_fit);
        push_if_ne!("background-image-repeat", self.background_image_repeat, def.background_image_repeat);
        push_color_opt!("selection-foreground", self.theme.selection_fg, def.theme.selection_fg);
        if self.theme.selection_bg != def.theme.selection_bg {
            out.push_str(&format!("selection-background = {}\n", self.theme.selection_bg.to_hex()));
        }
        push_if_ne!("selection-clear-on-typing", self.selection_clear_on_typing, def.selection_clear_on_typing);
        push_if_ne!("selection-clear-on-copy", self.selection_clear_on_copy, def.selection_clear_on_copy);
        push_if_ne!("selection-word-chars", self.selection_word_chars, def.selection_word_chars);
        if (self.minimum_contrast - def.minimum_contrast).abs() > f32::EPSILON {
            out.push_str(&format!("minimum-contrast = {}\n", self.minimum_contrast));
        }
        for (idx, c) in self.theme.palette.iter().enumerate() {
            if *c != def.theme.palette[idx] {
                out.push_str(&format!("palette = {idx}={}\n", c.to_hex()));
            }
        }
        for (idx, c) in &self.theme.palette_ext {
            if def.theme.palette_ext.get(idx) != Some(c) {
                out.push_str(&format!("palette = {idx}={}\n", c.to_hex()));
            }
        }
        push_if_ne!("palette-generate", self.palette_generate, def.palette_generate);
        push_if_ne!("palette-harmonious", self.palette_harmonious, def.palette_harmonious);
        if self.bold_is_bright != def.bold_is_bright || self.theme.bold_color != def.theme.bold_color {
            if self.bold_is_bright {
                out.push_str("bold-color = bright\n");
            } else {
                let s = self.theme.bold_color.map(RgbColor::to_hex).unwrap_or_default();
                out.push_str(&format!("bold-color = {s}\n"));
            }
        }
        if self.theme.cursor != def.theme.cursor {
            out.push_str(&format!("cursor-color = {}\n", self.theme.cursor.to_hex()));
        }
        if (self.cursor_opacity - def.cursor_opacity).abs() > f32::EPSILON {
            out.push_str(&format!("cursor-opacity = {}\n", self.cursor_opacity));
        }
        if self.cursor_style != def.cursor_style {
            out.push_str(&format!(
                "cursor-style = {}\n",
                match self.cursor_style {
                    CursorShape::Block => "block",
                    CursorShape::Underline => "underline",
                    CursorShape::Bar => "bar",
                }
            ));
        }
        push_if_ne!("cursor-style-blink", self.cursor_blink, def.cursor_blink);
        push_color_opt!("cursor-text", self.theme.cursor_text, def.theme.cursor_text);
        push_if_ne!("cursor-click-to-move", self.cursor_click_to_move, def.cursor_click_to_move);
        push_if_ne!("mouse-hide-while-typing", self.mouse_hide_while_typing, def.mouse_hide_while_typing);
        if self.scroll_to_bottom_on_keystroke != def.scroll_to_bottom_on_keystroke
            || self.scroll_to_bottom_on_output != def.scroll_to_bottom_on_output
        {
            out.push_str(&format!(
                "scroll-to-bottom = {},{}\n",
                if self.scroll_to_bottom_on_keystroke { "keystroke" } else { "no-keystroke" },
                if self.scroll_to_bottom_on_output { "output" } else { "no-output" },
            ));
        }
        push_if_ne!("mouse-shift-capture", self.mouse_shift_capture, def.mouse_shift_capture);
        push_if_ne!("mouse-reporting", self.mouse_reporting, def.mouse_reporting);
        if (self.mouse_scroll_multiplier - def.mouse_scroll_multiplier).abs() > f32::EPSILON {
            out.push_str(&format!("mouse-scroll-multiplier = {}\n", self.mouse_scroll_multiplier));
        }
        if (self.opacity - def.opacity).abs() > f32::EPSILON {
            out.push_str(&format!("background-opacity = {}\n", self.opacity));
        }
        push_if_ne!("background-opacity-cells", self.background_opacity_cells, def.background_opacity_cells);
        if self.background_blur != def.background_blur
            || self.background_blur_style != def.background_blur_style
        {
            let blur_val = if self.background_blur_style.is_empty() {
                if self.background_blur { "true" } else { "false" }
            } else {
                &self.background_blur_style
            };
            out.push_str(&format!("background-blur = {blur_val}\n"));
        }
        if (self.faint_opacity - def.faint_opacity).abs() > f32::EPSILON {
            out.push_str(&format!("faint-opacity = {}\n", self.faint_opacity));
        }
        if (self.unfocused_split_opacity - def.unfocused_split_opacity).abs() > f32::EPSILON {
            out.push_str(&format!("unfocused-split-opacity = {}\n", self.unfocused_split_opacity));
        }
        push_color_opt!("unfocused-split-fill", self.unfocused_split_fill, def.unfocused_split_fill);
        push_color_opt!("split-divider-color", self.split_divider_color, def.split_divider_color);
        push_list!("split-preserve-zoom", self.split_preserve_zoom, def.split_preserve_zoom);
        if self.search_foreground != def.search_foreground {
            out.push_str(&format!("search-foreground = {}\n", self.search_foreground.to_hex()));
        }
        if self.search_background != def.search_background {
            out.push_str(&format!("search-background = {}\n", self.search_background.to_hex()));
        }
        if self.search_selected_foreground != def.search_selected_foreground {
            out.push_str(&format!("search-selected-foreground = {}\n", self.search_selected_foreground.to_hex()));
        }
        if self.search_selected_background != def.search_selected_background {
            out.push_str(&format!("search-selected-background = {}\n", self.search_selected_background.to_hex()));
        }
        push_opt!("command", self.shell, def.shell);
        push_opt!("initial-command", self.initial_command, def.initial_command);
        push_if_ne!("notify-on-command-finish", self.notify_on_command_finish, def.notify_on_command_finish);
        push_list!("notify-on-command-finish-action", self.notify_on_command_finish_action, def.notify_on_command_finish_action);
        if self.notify_on_command_finish_after_ms != def.notify_on_command_finish_after_ms {
            out.push_str(&format!("notify-on-command-finish-after = {}ms\n", self.notify_on_command_finish_after_ms));
        }
        for (k, v) in &self.env {
            out.push_str(&format!("env = {k}={v}\n"));
        }
        for item in &self.input {
            out.push_str(&format!("input = {item}\n"));
        }
        push_if_ne!("wait-after-command", self.wait_after_command, def.wait_after_command);
        push_if_ne!("abnormal-command-exit-runtime", self.abnormal_command_exit_runtime, def.abnormal_command_exit_runtime);
        if self.scrollback_limit_bytes != def.scrollback_limit_bytes {
            if self.scrollback_limit_bytes == usize::MAX {
                out.push_str("scrollback-limit-bytes = unlimited\n");
            } else {
                out.push_str(&format!("scrollback-limit-bytes = {}\n", self.scrollback_limit_bytes));
            }
        }
        push_if_ne!("scrollback-limit-lines", self.scrollback_lines, def.scrollback_lines);
        push_if_ne!("scrollback-compression", self.scrollback_compression, def.scrollback_compression);
        push_if_ne!("scrollbar", self.scrollbar, def.scrollbar);
        for link in &self.custom_links {
            out.push_str(&format!("link = {link}\n"));
        }
        push_if_ne!("link-url", self.link_url, def.link_url);
        push_if_ne!("link-osc8", self.link_osc8, def.link_osc8);
        push_if_ne!("link-previews", self.link_previews, def.link_previews);
        push_if_ne!("maximize", self.maximize, def.maximize);
        push_if_ne!("fullscreen", self.fullscreen, def.fullscreen);
        push_opt!("title", self.window_title, def.window_title);
        push_opt!("class", self.class, def.class);
        push_opt!("x11-instance-name", self.x11_instance_name, def.x11_instance_name);
        push_opt!("working-directory", self.working_directory, def.working_directory);
        if self.keybinds_cleared {
            out.push_str("keybind = clear\n");
        }
        for rule in &self.keybind_rules {
            out.push_str(&format!("keybind = {}\n", Self::format_keybind_rule(rule)));
            for chained in &rule.chained_actions {
                out.push_str(&format!("keybind = chain={chained}\n"));
            }
        }
        for (from, to) in &self.key_remaps {
            out.push_str(&format!("key-remap = {from}={to}\n"));
        }
        if (self.padding_left - def.padding_left).abs() > f32::EPSILON
            || (self.padding_right - def.padding_right).abs() > f32::EPSILON
        {
            out.push_str(&format!(
                "window-padding-x = {}\n",
                Self::format_padding(self.padding_left, self.padding_right)
            ));
        }
        if (self.padding_top - def.padding_top).abs() > f32::EPSILON
            || (self.padding_bottom - def.padding_bottom).abs() > f32::EPSILON
        {
            out.push_str(&format!(
                "window-padding-y = {}\n",
                Self::format_padding(self.padding_top, self.padding_bottom)
            ));
        }
        push_if_ne!("window-padding-balance", self.window_padding_balance, def.window_padding_balance);
        push_if_ne!("window-padding-color", self.window_padding_color, def.window_padding_color);
        push_if_ne!("window-vsync", self.window_vsync, def.window_vsync);
        push_if_ne!("window-inherit-working-directory", self.window_inherit_working_directory, def.window_inherit_working_directory);
        push_if_ne!("tab-inherit-working-directory", self.tab_inherit_working_directory, def.tab_inherit_working_directory);
        push_if_ne!("split-inherit-working-directory", self.split_inherit_working_directory, def.split_inherit_working_directory);
        push_if_ne!("window-inherit-font-size", self.window_inherit_font_size, def.window_inherit_font_size);
        push_if_ne!("window-decoration", self.window_decoration, def.window_decoration);
        push_opt!("window-title-font-family", self.window_title_font_family, def.window_title_font_family);
        push_if_ne!("window-subtitle", self.window_subtitle, def.window_subtitle);
        push_if_ne!("window-theme", self.window_theme, def.window_theme);
        push_if_ne!("window-colorspace", self.window_colorspace, def.window_colorspace);
        push_if_ne!("window-height", self.window_height, def.window_height);
        push_if_ne!("window-width", self.window_width, def.window_width);
        if self.window_position_x != def.window_position_x {
            out.push_str(&format!(
                "window-position-x = {}\n",
                self.window_position_x.map(|v| v.to_string()).unwrap_or_default()
            ));
        }
        if self.window_position_y != def.window_position_y {
            out.push_str(&format!(
                "window-position-y = {}\n",
                self.window_position_y.map(|v| v.to_string()).unwrap_or_default()
            ));
        }
        push_if_ne!("window-save-state", self.window_save_state, def.window_save_state);
        push_if_ne!("window-step-resize", self.window_step_resize, def.window_step_resize);
        push_if_ne!("window-new-tab-position", self.window_new_tab_position, def.window_new_tab_position);
        push_if_ne!("window-show-tab-bar", self.window_show_tab_bar, def.window_show_tab_bar);
        push_color_opt!("window-titlebar-background", self.window_titlebar_background, def.window_titlebar_background);
        push_color_opt!("window-titlebar-foreground", self.window_titlebar_foreground, def.window_titlebar_foreground);
        push_if_ne!("drag-handle", self.drag_handle, def.drag_handle);
        push_if_ne!("resize-overlay", self.resize_overlay, def.resize_overlay);
        push_if_ne!("resize-overlay-position", self.resize_overlay_position, def.resize_overlay_position);
        if self.resize_overlay_duration_ms != def.resize_overlay_duration_ms {
            out.push_str(&format!("resize-overlay-duration = {}ms\n", self.resize_overlay_duration_ms));
        }
        push_if_ne!("focus-follows-mouse", self.focus_follows_mouse, def.focus_follows_mouse);
        push_if_ne!("clipboard-read", self.clipboard_read, def.clipboard_read);
        push_if_ne!("clipboard-write", self.clipboard_write, def.clipboard_write);
        if self.clipboard_write_limit_bytes != def.clipboard_write_limit_bytes {
            if self.clipboard_write_limit_bytes == usize::MAX {
                out.push_str("clipboard-write-limit-bytes = unlimited\n");
            } else {
                out.push_str(&format!("clipboard-write-limit-bytes = {}\n", self.clipboard_write_limit_bytes));
            }
        }
        push_if_ne!("clipboard-trim-trailing-spaces", self.clipboard_trim_trailing_spaces, def.clipboard_trim_trailing_spaces);
        push_if_ne!("clipboard-paste-protection", self.clipboard_paste_protection, def.clipboard_paste_protection);
        push_if_ne!("clipboard-paste-bracketed-safe", self.clipboard_paste_bracketed_safe, def.clipboard_paste_bracketed_safe);
        push_if_ne!("title-report", self.title_report, def.title_report);
        push_if_ne!("image-storage-limit", self.image_storage_limit, def.image_storage_limit);
        push_if_ne!("copy-on-select", self.copy_on_select, def.copy_on_select);
        push_if_ne!("right-click-action", self.right_click_action, def.right_click_action);
        push_if_ne!("middle-click-action", self.middle_click_action, def.middle_click_action);
        push_if_ne!("click-repeat-interval", self.click_repeat_interval, def.click_repeat_interval);
        push_if_ne!("config-default-files", self.config_default_files, def.config_default_files);
        push_if_ne!("confirm-close-surface", self.confirm_close_surface, def.confirm_close_surface);
        push_if_ne!("quit-after-last-window-closed", self.quit_after_last_window_closed, def.quit_after_last_window_closed);
        if self.quit_after_last_window_closed_delay_ms != def.quit_after_last_window_closed_delay_ms {
            let s = self
                .quit_after_last_window_closed_delay_ms
                .map(|ms| format!("{ms}ms"))
                .unwrap_or_default();
            out.push_str(&format!("quit-after-last-window-closed-delay = {s}\n"));
        }
        push_if_ne!("initial-window", self.initial_window, def.initial_window);
        if self.undo_timeout_ms != def.undo_timeout_ms {
            out.push_str(&format!("undo-timeout = {}ms\n", self.undo_timeout_ms));
        }
        push_if_ne!("quick-terminal-position", self.quick_terminal_position, def.quick_terminal_position);
        push_if_ne!("quick-terminal-size", self.quick_terminal_size, def.quick_terminal_size);
        push_if_ne!("quick-terminal-screen", self.quick_terminal_screen, def.quick_terminal_screen);
        if (self.quick_terminal_animation_duration - def.quick_terminal_animation_duration).abs() > f32::EPSILON {
            out.push_str(&format!("quick-terminal-animation-duration = {}\n", self.quick_terminal_animation_duration));
        }
        push_if_ne!("quick-terminal-autohide", self.quick_terminal_autohide, def.quick_terminal_autohide);
        push_if_ne!("quick-terminal-space-behavior", self.quick_terminal_space_behavior, def.quick_terminal_space_behavior);
        push_if_ne!("quick-terminal-keyboard-interactivity", self.quick_terminal_keyboard_interactivity, def.quick_terminal_keyboard_interactivity);
        if self.shell_integration != def.shell_integration {
            out.push_str(&format!(
                "shell-integration = {}\n",
                if self.shell_integration { "detect" } else { "none" }
            ));
        }
        push_list!("shell-integration-features", self.shell_integration_features, def.shell_integration_features);
        if self.command_palette_cleared {
            out.push_str("command-palette-entry = clear\n");
        }
        for entry in &self.command_palette_entries {
            if entry.description.is_empty() {
                out.push_str(&format!(
                    "command-palette-entry = title:\"{}\",action:\"{}\"\n",
                    entry.title, entry.action
                ));
            } else {
                out.push_str(&format!(
                    "command-palette-entry = title:\"{}\",description:\"{}\",action:\"{}\"\n",
                    entry.title, entry.description, entry.action
                ));
            }
        }
        push_if_ne!("osc-color-report-format", self.osc_color_report_format, def.osc_color_report_format);
        push_if_ne!("vt-kam-allowed", self.vt_kam_allowed, def.vt_kam_allowed);
        push_if_ne!("vt-window-resize-allowed", self.vt_window_resize_allowed, def.vt_window_resize_allowed);
        push_if_ne!("vt-xt-checksum-report", self.vt_xt_checksum_report, def.vt_xt_checksum_report);
        push_list!("vt-xt-checksum-extension", self.vt_xt_checksum_extension, def.vt_xt_checksum_extension);
        if !self.custom_shader_paths.is_empty() {
            for shader in &self.custom_shader_paths {
                out.push_str(&format!("custom-shader = {shader}\n"));
            }
        } else if let Some(shader) = &self.custom_shader_path {
            out.push_str(&format!("custom-shader = {shader}\n"));
        }
        push_if_ne!("custom-shader-animation", self.custom_shader_animation, def.custom_shader_animation);
        push_list!("bell-features", self.bell_features, def.bell_features);
        push_opt!("bell-audio-path", self.bell_audio_path, def.bell_audio_path);
        if (self.bell_audio_volume - def.bell_audio_volume).abs() > f32::EPSILON {
            out.push_str(&format!("bell-audio-volume = {}\n", self.bell_audio_volume));
        }
        push_list!("app-notifications", self.app_notifications, def.app_notifications);
        push_if_ne!("desktop-notifications", self.desktop_notifications, def.desktop_notifications);
        push_if_ne!("progress-style", self.progress_style, def.progress_style);
        push_if_ne!("enquiry-response", self.enquiry_response, def.enquiry_response);
        push_if_ne!("macos-non-native-fullscreen", self.macos_non_native_fullscreen, def.macos_non_native_fullscreen);
        push_if_ne!("macos-window-buttons", self.macos_window_buttons, def.macos_window_buttons);
        push_if_ne!("macos-titlebar-style", self.macos_titlebar_style, def.macos_titlebar_style);
        push_if_ne!("macos-titlebar-proxy-icon", self.macos_titlebar_proxy_icon, def.macos_titlebar_proxy_icon);
        push_if_ne!("macos-dock-drop-behavior", self.macos_dock_drop_behavior, def.macos_dock_drop_behavior);
        push_if_ne!("macos-option-as-alt", self.macos_option_as_alt, def.macos_option_as_alt);
        push_if_ne!("macos-window-shadow", self.macos_window_shadow, def.macos_window_shadow);
        push_if_ne!("macos-hidden", self.macos_hidden, def.macos_hidden);
        push_if_ne!("macos-auto-secure-input", self.macos_auto_secure_input, def.macos_auto_secure_input);
        push_if_ne!("macos-secure-input-indication", self.macos_secure_input_indication, def.macos_secure_input_indication);
        push_if_ne!("macos-applescript", self.macos_applescript, def.macos_applescript);
        push_if_ne!("macos-icon", self.macos_icon, def.macos_icon);
        push_opt!("macos-custom-icon", self.macos_custom_icon, def.macos_custom_icon);
        push_if_ne!("macos-icon-frame", self.macos_icon_frame, def.macos_icon_frame);
        push_color_opt!("macos-icon-ghost-color", self.macos_icon_ghost_color, def.macos_icon_ghost_color);
        if self.macos_icon_screen_color != def.macos_icon_screen_color {
            let joined = self
                .macos_icon_screen_color
                .iter()
                .map(|c| c.to_hex())
                .collect::<Vec<_>>()
                .join(",");
            out.push_str(&format!("macos-icon-screen-color = {joined}\n"));
        }
        push_if_ne!("macos-shortcuts", self.macos_shortcuts, def.macos_shortcuts);
        push_opt!("term", self.term, def.term);
        push_opt!("auto-update", self.auto_update, def.auto_update);
        push_opt!("auto-update-channel", self.auto_update_channel, def.auto_update_channel);
        // Include any platform-specific or passthrough Ghostty options recorded in ghostty_options.
        for (key, vals) in &self.ghostty_options {
            if matches!(
                key.as_str(),
                "config-file"
                    | "gtk-quick-terminal-layer"
                    | "gtk-quick-terminal-namespace"
                    | "linux-cgroup"
                    | "linux-cgroup-memory-limit"
                    | "linux-cgroup-processes-limit"
                    | "linux-cgroup-hard-fail"
                    | "gtk-opengl-debug"
                    | "gtk-single-instance"
                    | "gtk-titlebar"
                    | "gtk-tabs-location"
                    | "gtk-tabs-inverted"
                    | "gtk-titlebar-hide-when-maximized"
                    | "gtk-toolbar-style"
                    | "gtk-titlebar-style"
                    | "gtk-wide-tabs"
                    | "gtk-horizontal-tab-scroll"
                    | "gtk-custom-css"
                    | "async-backend"
            ) {
                for v in vals {
                    out.push_str(&format!("{key} = {v}\n"));
                }
            }
        }
        out
    }
}

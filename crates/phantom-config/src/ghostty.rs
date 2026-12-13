use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::themes::{RgbColor, ghostty_default, resolve_path, resolve_theme};
use crate::{Config, CursorShape, KeybindRule, MetricAdjust};

/// Complete set of 211 configuration keys supported by Ghostty 1.4.0 (`ghostty +show-config --default`).
pub const GHOSTTY_KNOWN_KEYS: &[&str] = &[
    "language",
    "font-family",
    "font-family-bold",
    "font-family-italic",
    "font-family-bold-italic",
    "font-style",
    "font-style-bold",
    "font-style-italic",
    "font-style-bold-italic",
    "font-synthetic-style",
    "font-feature",
    "font-size",
    "font-variation",
    "font-variation-bold",
    "font-variation-italic",
    "font-variation-bold-italic",
    "font-codepoint-map",
    "clipboard-codepoint-map",
    "font-thicken",
    "font-thicken-strength",
    "font-shaping-break",
    "alpha-blending",
    "adjust-cell-width",
    "adjust-cell-height",
    "adjust-font-baseline",
    "adjust-underline-position",
    "adjust-underline-thickness",
    "adjust-strikethrough-position",
    "adjust-strikethrough-thickness",
    "adjust-overline-position",
    "adjust-overline-thickness",
    "adjust-cursor-thickness",
    "adjust-cursor-height",
    "adjust-box-thickness",
    "adjust-icon-height",
    "grapheme-width-method",
    "freetype-load-flags",
    "theme",
    "background",
    "foreground",
    "background-image",
    "background-image-opacity",
    "background-image-position",
    "background-image-fit",
    "background-image-repeat",
    "selection-foreground",
    "selection-background",
    "selection-clear-on-typing",
    "selection-clear-on-copy",
    "selection-word-chars",
    "minimum-contrast",
    "palette",
    "palette-generate",
    "palette-harmonious",
    "cursor-color",
    "cursor-opacity",
    "cursor-style",
    "cursor-style-blink",
    "cursor-text",
    "cursor-click-to-move",
    "mouse-hide-while-typing",
    "scroll-to-bottom",
    "mouse-shift-capture",
    "mouse-reporting",
    "mouse-scroll-multiplier",
    "background-opacity",
    "background-opacity-cells",
    "background-blur",
    "unfocused-split-opacity",
    "unfocused-split-fill",
    "split-divider-color",
    "split-preserve-zoom",
    "search-foreground",
    "search-background",
    "search-selected-foreground",
    "search-selected-background",
    "command",
    "initial-command",
    "notify-on-command-finish",
    "notify-on-command-finish-action",
    "notify-on-command-finish-after",
    "env",
    "input",
    "wait-after-command",
    "abnormal-command-exit-runtime",
    "scrollback-limit-bytes",
    "scrollback-limit-lines",
    "scrollback-compression",
    "scrollbar",
    "link-url",
    "link-osc8",
    "link-previews",
    "maximize",
    "fullscreen",
    "title",
    "class",
    "x11-instance-name",
    "working-directory",
    "keybind",
    "key-remap",
    "window-padding-x",
    "window-padding-y",
    "window-padding-balance",
    "window-padding-color",
    "window-vsync",
    "window-inherit-working-directory",
    "tab-inherit-working-directory",
    "split-inherit-working-directory",
    "window-inherit-font-size",
    "window-decoration",
    "window-title-font-family",
    "window-subtitle",
    "window-theme",
    "window-colorspace",
    "window-height",
    "window-width",
    "window-position-x",
    "window-position-y",
    "window-save-state",
    "window-step-resize",
    "window-new-tab-position",
    "window-show-tab-bar",
    "window-titlebar-background",
    "window-titlebar-foreground",
    "drag-handle",
    "resize-overlay",
    "resize-overlay-position",
    "resize-overlay-duration",
    "focus-follows-mouse",
    "clipboard-read",
    "clipboard-write",
    "clipboard-write-limit-bytes",
    "clipboard-trim-trailing-spaces",
    "clipboard-paste-protection",
    "clipboard-paste-bracketed-safe",
    "title-report",
    "image-storage-limit",
    "copy-on-select",
    "right-click-action",
    "middle-click-action",
    "click-repeat-interval",
    "config-file",
    "config-default-files",
    "confirm-close-surface",
    "quit-after-last-window-closed",
    "quit-after-last-window-closed-delay",
    "initial-window",
    "undo-timeout",
    "quick-terminal-position",
    "gtk-quick-terminal-layer",
    "gtk-quick-terminal-namespace",
    "quick-terminal-screen",
    "quick-terminal-animation-duration",
    "quick-terminal-autohide",
    "quick-terminal-space-behavior",
    "quick-terminal-keyboard-interactivity",
    "shell-integration",
    "shell-integration-features",
    "command-palette-entry",
    "osc-color-report-format",
    "vt-kam-allowed",
    "vt-window-resize-allowed",
    "vt-xt-checksum-report",
    "vt-xt-checksum-extension",
    "custom-shader",
    "custom-shader-animation",
    "bell-features",
    "bell-audio-path",
    "bell-audio-volume",
    "app-notifications",
    "macos-non-native-fullscreen",
    "macos-window-buttons",
    "macos-titlebar-style",
    "macos-titlebar-proxy-icon",
    "macos-dock-drop-behavior",
    "macos-option-as-alt",
    "macos-window-shadow",
    "macos-hidden",
    "macos-auto-secure-input",
    "macos-secure-input-indication",
    "macos-applescript",
    "macos-icon",
    "macos-custom-icon",
    "macos-icon-frame",
    "macos-icon-ghost-color",
    "macos-icon-screen-color",
    "macos-shortcuts",
    "linux-cgroup",
    "linux-cgroup-memory-limit",
    "linux-cgroup-processes-limit",
    "linux-cgroup-hard-fail",
    "gtk-opengl-debug",
    "gtk-single-instance",
    "gtk-titlebar",
    "gtk-tabs-location",
    "gtk-tabs-inverted",
    "gtk-titlebar-hide-when-maximized",
    "gtk-toolbar-style",
    "gtk-titlebar-style",
    "gtk-wide-tabs",
    "gtk-horizontal-tab-scroll",
    "gtk-custom-css",
    "desktop-notifications",
    "progress-style",
    "bold-color",
    "faint-opacity",
    "term",
    "enquiry-response",
    "async-backend",
    "auto-update",
    "auto-update-channel",
];

pub fn is_known_ghostty_key(key: &str) -> bool {
    key == "scrollback-limit" || GHOSTTY_KNOWN_KEYS.contains(&key)
}

fn is_repeatable_key(key: &str) -> bool {
    matches!(
        key,
        "font-family"
            | "font-feature"
            | "font-variation"
            | "font-variation-bold"
            | "font-variation-italic"
            | "font-variation-bold-italic"
            | "font-codepoint-map"
            | "clipboard-codepoint-map"
            | "palette"
            | "env"
            | "input"
            | "keybind"
            | "key-remap"
            | "config-file"
            | "command-palette-entry"
            | "custom-shader"
    )
}

/// Heuristic to detect Ghostty `key = value` files (unquoted strings & hyphenated keys).
pub fn looks_like_ghostty_config(input: &str) -> bool {
    for raw_line in input.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
            continue;
        }
        if let Some((k, _)) = line.split_once('=') {
            let key = k.trim();
            if is_known_ghostty_key(key) {
                return true;
            }
        }
    }
    false
}

/// Returns Ghostty configuration file paths in lowest-to-highest precedence order.
pub fn ghostty_config_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let xdg_base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")));
    if let Some(base) = xdg_base {
        let dir = base.join("ghostty");
        for name in ["config", "config.ghostty"] {
            let p = dir.join(name);
            if !paths.contains(&p) {
                paths.push(p);
            }
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(app_support) = dirs::config_dir() {
        let dir = app_support.join("com.mitchellh.ghostty");
        for name in ["config", "config.ghostty"] {
            let p = dir.join(name);
            if !paths.contains(&p) {
                paths.push(p);
            }
        }
    }
    paths
}

fn unquote_ghostty_value(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        let inner = &trimmed[1..trimmed.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => out.push('\r'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(ch);
            }
        }
        out
    } else {
        trimmed.to_string()
    }
}

fn parse_bool_default(val: &str, default: bool) -> bool {
    match val.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" | "" => true,
        "false" | "0" | "no" | "off" => false,
        _ => default,
    }
}

fn normalize_trigger(raw: &str) -> String {
    let mut mods: Vec<&str> = Vec::new();
    let mut key_part = String::new();
    let parts: Vec<&str> = raw.split('+').collect();
    for (idx, part) in parts.iter().enumerate() {
        let low = part.trim().to_ascii_lowercase();
        if idx + 1 < parts.len() {
            match low.as_str() {
                "super" | "cmd" | "command" => {
                    if !mods.contains(&"super") {
                        mods.push("super");
                    }
                }
                "ctrl" | "control" => {
                    if !mods.contains(&"ctrl") {
                        mods.push("ctrl");
                    }
                }
                "alt" | "opt" | "option" => {
                    if !mods.contains(&"alt") {
                        mods.push("alt");
                    }
                }
                "shift" => {
                    if !mods.contains(&"shift") {
                        mods.push("shift");
                    }
                }
                other if !other.is_empty() => {
                    key_part.push_str(other);
                    key_part.push('+');
                }
                _ => {}
            }
        } else {
            key_part = match low.as_str() {
                "plus" => "+".into(),
                "equal" => "=".into(),
                "minus" => "-".into(),
                "comma" => ",".into(),
                "period" => ".".into(),
                "slash" => "/".into(),
                "return" => "enter".into(),
                _ => low,
            };
        }
    }
    let mut ordered = String::new();
    for m in ["ctrl", "alt", "shift", "super"] {
        if mods.contains(&m) {
            ordered.push_str(m);
            ordered.push('+');
        }
    }
    ordered.push_str(&key_part);
    ordered
}

fn parse_keybind_rule(val: &str) -> Option<KeybindRule> {
    let (lhs_raw, rhs_raw) = val.split_once('=')?;
    let action = rhs_raw.trim().to_string();
    let mut lhs = lhs_raw.trim();
    let mut global = false;
    let mut unconsumed = false;
    let mut performable = false;

    loop {
        if let Some(rest) = lhs.strip_prefix("global:") {
            global = true;
            lhs = rest;
        } else if let Some(rest) = lhs.strip_prefix("local:") {
            global = false;
            lhs = rest;
        } else if let Some(rest) = lhs.strip_prefix("unconsumed:") {
            unconsumed = true;
            lhs = rest;
        } else if let Some(rest) = lhs.strip_prefix("performable:") {
            performable = true;
            lhs = rest;
        } else if let Some(rest) = lhs.strip_prefix("all:") {
            lhs = rest;
        } else {
            break;
        }
    }

    let trigger = normalize_trigger(lhs);
    if trigger.is_empty() {
        return None;
    }
    Some(KeybindRule {
        trigger,
        action,
        global,
        unconsumed,
        performable,
    })
}

/// Imports Ghostty-style `key = value` configuration strings.
pub fn apply_ghostty_config_str(input: &str, cfg: &mut Config) {
    let mut visited = HashSet::new();
    apply_ghostty_config_str_with_base(input, cfg, None, &mut visited, 0);
}

pub fn apply_ghostty_config_str_with_base(
    input: &str,
    cfg: &mut Config,
    base_dir: Option<&Path>,
    visited: &mut HashSet<PathBuf>,
    depth: usize,
) {
    let mut saw_font_family = false;

    for raw_line in input.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key_raw, val_raw)) = line.split_once('=') else {
            continue;
        };
        let key = key_raw.trim();
        let val_owned = unquote_ghostty_value(val_raw);
        let val = val_owned.as_str();

        if !is_known_ghostty_key(key) {
            if !cfg.ghostty_unknown_keys.iter().any(|k| k == key) {
                cfg.ghostty_unknown_keys.push(key.to_owned());
            }
            continue;
        }

        if is_repeatable_key(key) {
            if val.is_empty() && key != "keybind" {
                cfg.ghostty_options.remove(key);
            } else {
                cfg.ghostty_options
                    .entry(key.to_owned())
                    .or_default()
                    .push(val.to_owned());
            }
        } else {
            cfg.ghostty_options
                .insert(key.to_owned(), vec![val.to_owned()]);
        }

        match key {
            "config-file" => {
                if !val.is_empty() && depth < 16 {
                    let optional = val.starts_with('?');
                    let raw_inc = val.strip_prefix('?').unwrap_or(val);
                    let inc_path = resolve_path(raw_inc, base_dir);
                    if inc_path.exists() {
                        let _ = load_ghostty_file_inner(&inc_path, cfg, visited, depth + 1);
                    } else if !optional {
                        // Missing required include stays recorded in ghostty_options without crashing startup.
                    }
                }
            }
            "config-default-files" => {
                cfg.config_default_files = parse_bool_default(val, true);
            }
            "font-family" => {
                if val.is_empty() {
                    cfg.font_family.clear();
                    cfg.font_family_fallbacks.clear();
                    saw_font_family = false;
                } else if !saw_font_family && cfg.font_family.is_empty() {
                    cfg.font_family = val.to_owned();
                    saw_font_family = true;
                } else if !saw_font_family {
                    cfg.font_family = val.to_owned();
                    cfg.font_family_fallbacks.clear();
                    saw_font_family = true;
                } else {
                    cfg.font_family_fallbacks.push(val.to_owned());
                }
            }
            "font-size" => {
                if let Ok(sz) = val.parse::<f32>() {
                    cfg.font_size = sz.clamp(6.0, 96.0);
                }
            }
            "font-thicken" => {
                cfg.font_thicken = parse_bool_default(val, false);
            }
            "font-thicken-strength" => {
                if let Ok(s) = val.parse::<u8>() {
                    cfg.font_thicken_strength = s;
                }
            }
            "font-feature" => {
                if val.is_empty() {
                    cfg.font_features.clear();
                    cfg.ligatures = true;
                } else {
                    for feat in val.split(',').map(str::trim).filter(|f| !f.is_empty()) {
                        cfg.font_features.push(feat.to_owned());
                        if matches!(feat, "-liga" | "-calt" | "-dlig") {
                            cfg.ligatures = false;
                        } else if matches!(feat, "+liga" | "liga" | "+calt" | "calt") {
                            cfg.ligatures = true;
                        }
                    }
                }
            }
            "adjust-cell-width" => {
                if let Some(m) = MetricAdjust::parse(val) {
                    cfg.adjust_cell_width = m;
                }
            }
            "adjust-cell-height" => {
                if let Some(m) = MetricAdjust::parse(val) {
                    cfg.adjust_cell_height = m;
                }
            }
            "adjust-font-baseline" => {
                if let Some(m) = MetricAdjust::parse(val) {
                    cfg.adjust_font_baseline = m;
                }
            }
            "window-theme" => {
                if !val.is_empty() {
                    cfg.window_theme = val.to_ascii_lowercase();
                }
            }
            "theme" => {
                let prefer_dark = cfg.window_theme != "light";
                if let Some(theme) = resolve_theme(val, base_dir, prefer_dark) {
                    cfg.theme = theme;
                } else if val.is_empty() {
                    cfg.theme = ghostty_default();
                }
            }
            "background" => {
                if let Some(c) = RgbColor::from_hex(val) {
                    cfg.theme.background = c;
                }
            }
            "foreground" => {
                if let Some(c) = RgbColor::from_hex(val) {
                    cfg.theme.foreground = c;
                }
            }
            "cursor-color" => {
                if let Some(c) = RgbColor::from_hex(val) {
                    cfg.theme.cursor = c;
                }
            }
            "cursor-text" => {
                cfg.theme.cursor_text = RgbColor::from_hex(val);
            }
            "selection-background" => {
                if let Some(c) = RgbColor::from_hex(val) {
                    cfg.theme.selection_bg = c;
                }
            }
            "selection-foreground" => {
                cfg.theme.selection_fg = RgbColor::from_hex(val);
            }
            "bold-color" => {
                if val.eq_ignore_ascii_case("bright") {
                    // Sentinel: empty hex clear while option persists in ghostty_options.
                    cfg.theme.bold_color = None;
                } else {
                    cfg.theme.bold_color = RgbColor::from_hex(val);
                }
            }
            "faint-opacity" => {
                if let Ok(op) = val.parse::<f32>() {
                    cfg.faint_opacity = op.clamp(0.1, 1.0);
                }
            }
            "minimum-contrast" => {
                if let Ok(c) = val.parse::<f32>() {
                    cfg.minimum_contrast = c.clamp(1.0, 21.0);
                }
            }
            "cursor-opacity" => {
                if let Ok(op) = val.parse::<f32>() {
                    cfg.cursor_opacity = op.clamp(0.0, 1.0);
                }
            }
            "unfocused-split-opacity" => {
                if let Ok(op) = val.parse::<f32>() {
                    cfg.unfocused_split_opacity = op.clamp(0.15, 1.0);
                }
            }
            "unfocused-split-fill" => {
                cfg.unfocused_split_fill = RgbColor::from_hex(val);
            }
            "split-divider-color" => {
                cfg.split_divider_color = RgbColor::from_hex(val);
            }
            "search-foreground" => {
                if let Some(c) = RgbColor::from_hex(val) {
                    cfg.search_foreground = c;
                }
            }
            "search-background" => {
                if let Some(c) = RgbColor::from_hex(val) {
                    cfg.search_background = c;
                }
            }
            "search-selected-foreground" => {
                if let Some(c) = RgbColor::from_hex(val) {
                    cfg.search_selected_foreground = c;
                }
            }
            "search-selected-background" => {
                if let Some(c) = RgbColor::from_hex(val) {
                    cfg.search_selected_background = c;
                }
            }
            "palette" => {
                if let Some((idx_str, hex_str)) = val.split_once('=')
                    && let (Ok(idx), Some(color)) =
                        (idx_str.trim().parse::<u8>(), RgbColor::from_hex(hex_str))
                {
                    if (idx as usize) < 16 {
                        cfg.theme.palette[idx as usize] = color;
                    } else {
                        cfg.theme.palette_ext.insert(idx, color);
                    }
                }
            }
            "cursor-style" => {
                cfg.cursor_style = match val {
                    "bar" => CursorShape::Bar,
                    "underline" => CursorShape::Underline,
                    "block" | "block_hollow" => CursorShape::Block,
                    _ => CursorShape::Block,
                };
            }
            "cursor-style-blink" => {
                cfg.cursor_blink = match val {
                    "false" => false,
                    "true" | "" => true,
                    _ => cfg.cursor_blink,
                };
            }
            "background-opacity" => {
                if let Ok(op) = val.parse::<f32>() {
                    cfg.opacity = op.clamp(0.1, 1.0);
                }
            }
            "background-blur" => {
                cfg.background_blur = if let Ok(radius) = val.parse::<i32>() {
                    radius > 0
                } else {
                    parse_bool_default(val, false)
                };
            }
            "scrollback-limit" | "scrollback-limit-lines" => {
                if val.eq_ignore_ascii_case("unlimited") {
                    cfg.scrollback_lines = 100_000;
                } else if let Ok(lines) = val.parse::<usize>() {
                    cfg.scrollback_lines = lines.clamp(512, 1_000_000);
                }
            }
            "scrollback-limit-bytes" => {
                if let Ok(bytes) = val.parse::<usize>() {
                    let approx_lines = (bytes / 128).clamp(512, 1_000_000);
                    cfg.scrollback_lines = approx_lines;
                }
            }
            "scrollback-compression" => {
                cfg.scrollback_compression = parse_bool_default(val, true);
            }
            "custom-shader" => {
                cfg.custom_shader_path = (!val.is_empty()).then(|| val.to_owned());
            }
            "custom-shader-animation" => {
                cfg.custom_shader_animation = !val.eq_ignore_ascii_case("false");
            }
            "shell-integration" => {
                cfg.shell_integration = !val.eq_ignore_ascii_case("none");
            }
            "command" => {
                cfg.shell = (!val.is_empty()).then(|| val.to_owned());
            }
            "initial-command" => {
                cfg.initial_command = (!val.is_empty()).then(|| val.to_owned());
            }
            "working-directory" => {
                cfg.working_directory = (!val.is_empty()).then(|| val.to_owned());
            }
            "env" => {
                if val.is_empty() {
                    cfg.env.clear();
                } else if let Some((ek, ev)) = val.split_once('=') {
                    let key_name = ek.trim().to_owned();
                    cfg.env.retain(|(k, _)| k != &key_name);
                    if !ev.is_empty() {
                        cfg.env.push((key_name, ev.to_owned()));
                    }
                }
            }
            "term" => {
                cfg.term = (!val.is_empty()).then(|| val.to_owned());
            }
            "wait-after-command" => {
                cfg.wait_after_command = parse_bool_default(val, false);
            }
            "quit-after-last-window-closed" => {
                cfg.quit_after_last_window_closed = parse_bool_default(val, false);
            }
            "confirm-close-surface" => {
                if !val.is_empty() {
                    cfg.confirm_close_surface = val.to_ascii_lowercase();
                }
            }
            "window-padding-x" => {
                if let Some(first) = val.split(',').next()
                    && let Ok(px) = first.trim().parse::<f32>()
                {
                    cfg.padding_x = px.clamp(0.0, 64.0);
                }
            }
            "window-padding-y" => {
                if let Some(first) = val.split(',').next()
                    && let Ok(py) = first.trim().parse::<f32>()
                {
                    cfg.padding_y = py.clamp(0.0, 64.0);
                }
            }
            "window-padding-balance" => {
                cfg.window_padding_balance = parse_bool_default(val, false);
            }
            "window-vsync" => {
                cfg.window_vsync = parse_bool_default(val, true);
            }
            "window-width" => {
                if let Ok(w) = val.parse::<u16>() {
                    cfg.window_width = w;
                }
            }
            "window-height" => {
                if let Ok(h) = val.parse::<u16>() {
                    cfg.window_height = h;
                }
            }
            "window-position-x" => {
                cfg.window_position_x = val.parse::<i32>().ok();
            }
            "window-position-y" => {
                cfg.window_position_y = val.parse::<i32>().ok();
            }
            "window-decoration" => {
                if !val.is_empty() {
                    cfg.window_decoration = val.to_ascii_lowercase();
                }
            }
            "window-show-tab-bar" => {
                if !val.is_empty() {
                    cfg.window_show_tab_bar = val.to_ascii_lowercase();
                }
            }
            "title" => {
                cfg.window_title = (!val.is_empty()).then(|| val.to_owned());
            }
            "maximize" => {
                cfg.maximize = parse_bool_default(val, false);
            }
            "fullscreen" => {
                cfg.fullscreen = parse_bool_default(val, false);
            }
            "macos-titlebar-style" => {
                if !val.is_empty() {
                    cfg.macos_titlebar_style = val.to_ascii_lowercase();
                }
            }
            "macos-window-buttons" => {
                if !val.is_empty() {
                    cfg.macos_window_buttons = val.to_ascii_lowercase();
                }
            }
            "macos-option-as-alt" => {
                cfg.macos_option_as_alt = val.to_ascii_lowercase();
            }
            "macos-window-shadow" => {
                cfg.macos_window_shadow = parse_bool_default(val, true);
            }
            "macos-non-native-fullscreen" => {
                if !val.is_empty() {
                    cfg.macos_non_native_fullscreen = val.to_ascii_lowercase();
                }
            }
            "macos-auto-secure-input" => {
                cfg.macos_auto_secure_input = parse_bool_default(val, true);
            }
            "keybind" => {
                if val.eq_ignore_ascii_case("clear") {
                    cfg.keybinds_cleared = true;
                    cfg.keybindings.clear();
                    cfg.keybind_rules.clear();
                } else if let Some(rule) = parse_keybind_rule(val) {
                    if rule.action == "unbind" {
                        cfg.keybindings.remove(&rule.trigger);
                    } else {
                        cfg.keybindings
                            .insert(rule.trigger.clone(), rule.action.clone());
                    }
                    cfg.keybind_rules.push(rule);
                }
            }
            "mouse-hide-while-typing" => {
                cfg.mouse_hide_while_typing = parse_bool_default(val, false);
            }
            "mouse-reporting" => {
                cfg.mouse_reporting = parse_bool_default(val, true);
            }
            "mouse-scroll-multiplier" => {
                if let Ok(m) = val.parse::<f32>() {
                    cfg.mouse_scroll_multiplier = m.clamp(0.1, 20.0);
                } else {
                    for part in val.split(',') {
                        if let Some(d) = part.trim().strip_prefix("discrete:")
                            && let Ok(m) = d.trim().parse::<f32>()
                        {
                            cfg.mouse_scroll_multiplier = m.clamp(0.1, 20.0);
                        }
                    }
                }
            }
            "focus-follows-mouse" => {
                cfg.focus_follows_mouse = parse_bool_default(val, false);
            }
            "copy-on-select" => {
                if !val.is_empty() {
                    cfg.copy_on_select = val.to_ascii_lowercase();
                }
            }
            "selection-clear-on-typing" => {
                cfg.selection_clear_on_typing = parse_bool_default(val, true);
            }
            "selection-clear-on-copy" => {
                cfg.selection_clear_on_copy = parse_bool_default(val, false);
            }
            "clipboard-trim-trailing-spaces" => {
                cfg.clipboard_trim_trailing_spaces = parse_bool_default(val, true);
            }
            "clipboard-paste-protection" => {
                cfg.clipboard_paste_protection = parse_bool_default(val, true);
            }
            "scroll-to-bottom" => {
                for flag in val.split(',').map(|s| s.trim().to_ascii_lowercase()) {
                    match flag.as_str() {
                        "keystroke" => cfg.scroll_to_bottom_on_keystroke = true,
                        "no-keystroke" => cfg.scroll_to_bottom_on_keystroke = false,
                        "output" => cfg.scroll_to_bottom_on_output = true,
                        "no-output" => cfg.scroll_to_bottom_on_output = false,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

fn load_ghostty_file_inner(
    path: &Path,
    cfg: &mut Config,
    visited: &mut HashSet<PathBuf>,
    depth: usize,
) -> std::io::Result<()> {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(canonical) {
        return Ok(());
    }
    let raw = std::fs::read_to_string(path)?;
    apply_ghostty_config_str_with_base(&raw, cfg, path.parent(), visited, depth);
    Ok(())
}

pub fn load_ghostty_file(path: &Path, cfg: &mut Config) -> std::io::Result<()> {
    let mut visited = HashSet::new();
    load_ghostty_file_inner(path, cfg, &mut visited, 0)
}

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::themes::{RgbColor, ghostty_default, resolve_path, resolve_theme};
use crate::{CommandPaletteEntry, Config, CursorShape, KeybindRule, MetricAdjust};

pub use crate::ghostty_data::{
    GHOSTTY_DEFAULT_KEYBINDS, GHOSTTY_KNOWN_ACTIONS, GHOSTTY_KNOWN_KEYS, explain_ghostty_key,
    format_ghostty_default_config,
};

const FONT_SYNTHETIC_STYLE_ALL: &[&str] = &["bold", "italic", "bold-italic"];
const FONT_SHAPING_BREAK_ALL: &[&str] = &["cursor"];
const FREETYPE_LOAD_FLAGS_ALL: &[&str] = &[
    "hinting",
    "force-autohint",
    "monochrome",
    "autohint",
    "light",
];
const FREETYPE_LOAD_FLAGS_DEFAULT: &[&str] = &["hinting", "autohint", "light"];
const SPLIT_PRESERVE_ZOOM_ALL: &[&str] = &["navigation"];
const NOTIFY_ACTION_ALL: &[&str] = &["bell", "notify"];
const NOTIFY_ACTION_DEFAULT: &[&str] = &["bell"];
const SHELL_INTEGRATION_FEATURES_ALL: &[&str] = &[
    "cursor",
    "sudo",
    "title",
    "ssh-env",
    "ssh-terminfo",
    "path",
];
const SHELL_INTEGRATION_FEATURES_DEFAULT: &[&str] = &["cursor", "title", "path"];
const XT_CHECKSUM_EXT_ALL: &[&str] = &["negate", "attributes", "trim", "undrawn", "full"];
const XT_CHECKSUM_EXT_DEFAULT: &[&str] = &["negate", "attributes", "trim"];
const BELL_FEATURES_ALL: &[&str] = &["system", "audio", "attention", "title", "border"];
const BELL_FEATURES_DEFAULT: &[&str] = &["attention", "title"];
const APP_NOTIFICATIONS_ALL: &[&str] = &["clipboard-copy", "config-reload"];

pub fn is_known_ghostty_key(key: &str) -> bool {
    matches!(key, "scrollback-limit" | "link" | "quick-terminal-size")
        || GHOSTTY_KNOWN_KEYS.contains(&key)
}

pub fn is_known_ghostty_action(action: &str) -> bool {
    let trimmed = action.trim();
    if trimmed.is_empty() {
        return false;
    }
    let name = trimmed.split(':').next().unwrap_or(trimmed).trim();
    GHOSTTY_KNOWN_ACTIONS.contains(&name)
}

fn is_repeatable_key(key: &str) -> bool {
    matches!(
        key,
        "font-family"
            | "font-family-bold"
            | "font-family-italic"
            | "font-family-bold-italic"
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
            | "link"
            | "keybind"
            | "key-remap"
            | "config-file"
            | "command-palette-entry"
            | "custom-shader"
            | "gtk-custom-css"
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

fn unescape_quoted(inner: &str) -> String {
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
}

fn unquote_ghostty_value(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        unescape_quoted(&trimmed[1..trimmed.len() - 1])
    } else {
        trimmed.to_string()
    }
}

fn parse_bool_strict(val: &str) -> Option<bool> {
    match val.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn parse_bool_default(val: &str, default: bool) -> bool {
    if val.trim().is_empty() {
        true
    } else {
        parse_bool_strict(val).unwrap_or(default)
    }
}

fn parse_duration_ms(val: &str) -> Option<u64> {
    let s = val.trim();
    if s.is_empty() {
        return None;
    }
    if s == "0" {
        return Some(0);
    }
    let mut chars = s.chars().peekable();
    let mut total_ns: u128 = 0;
    let mut saw_part = false;
    while let Some(&ch) = chars.peek() {
        if ch.is_ascii_whitespace() {
            chars.next();
            continue;
        }
        let mut num_str = String::new();
        while let Some(&d) = chars.peek() {
            if d.is_ascii_digit() {
                num_str.push(d);
                chars.next();
            } else {
                break;
            }
        }
        if num_str.is_empty() {
            return None;
        }
        let amount = num_str.parse::<u128>().ok()?;
        while let Some(&sp) = chars.peek() {
            if sp.is_ascii_whitespace() {
                chars.next();
            } else {
                break;
            }
        }
        let mut unit = String::new();
        while let Some(&u) = chars.peek() {
            if u.is_ascii_alphabetic() || u == 'µ' {
                unit.push(u);
                chars.next();
            } else {
                break;
            }
        }
        let mult_ns: u128 = match unit.as_str() {
            "y" => 365 * 86_400 * 1_000_000_000,
            "d" => 86_400 * 1_000_000_000,
            "h" => 3_600 * 1_000_000_000,
            "m" => 60 * 1_000_000_000,
            "s" => 1_000_000_000,
            "ms" => 1_000_000,
            "us" | "µs" => 1_000,
            "ns" => 1,
            "" if amount == 0 => 0,
            _ => return None,
        };
        total_ns = total_ns.saturating_add(amount.saturating_mul(mult_ns));
        saw_part = true;
    }
    saw_part.then_some((total_ns / 1_000_000).min(u64::MAX as u128) as u64)
}

fn parse_flag_list(
    defaults: &[&str],
    all_flags: &[&str],
    val: &str,
) -> Result<Vec<String>, String> {
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return Ok(defaults.iter().map(|s| (*s).to_owned()).collect());
    }
    let mut enabled: Vec<&str> = defaults.to_vec();
    for raw_tok in trimmed.split(',') {
        let tok = raw_tok.trim().to_ascii_lowercase();
        if tok.is_empty() {
            continue;
        }
        match tok.as_str() {
            "true" => enabled = all_flags.to_vec(),
            "false" => enabled.clear(),
            _ => {
                if let Some(name) = tok.strip_prefix("no-") {
                    if !all_flags.contains(&name) {
                        return Err(format!("unknown flag '{tok}'"));
                    }
                    enabled.retain(|f| *f != name);
                } else {
                    let Some(&canonical) = all_flags.iter().find(|f| **f == tok) else {
                        return Err(format!("unknown flag '{tok}'"));
                    };
                    if !enabled.contains(&canonical) {
                        enabled.push(canonical);
                    }
                }
            }
        }
    }
    Ok(all_flags
        .iter()
        .copied()
        .filter(|f| enabled.contains(f))
        .map(str::to_owned)
        .collect())
}

fn parse_padding_pair(val: &str) -> Result<(f32, f32), String> {
    let mut parts = val.split(',').map(str::trim);
    let first_str = parts.next().unwrap_or("");
    let first = first_str
        .parse::<f32>()
        .map_err(|_| format!("invalid padding value '{first_str}'"))?;
    if !first.is_finite() || first < 0.0 {
        return Err(format!("padding must be non-negative, got '{first_str}'"));
    }
    let first = first.clamp(0.0, 64.0);
    let second = match parts.next() {
        Some(sec_str) => {
            let s = sec_str
                .parse::<f32>()
                .map_err(|_| format!("invalid padding value '{sec_str}'"))?;
            if !s.is_finite() || s < 0.0 {
                return Err(format!("padding must be non-negative, got '{sec_str}'"));
            }
            s.clamp(0.0, 64.0)
        }
        None => first,
    };
    if parts.next().is_some() {
        return Err("padding accepts at most two comma-separated values".into());
    }
    Ok((first, second))
}

fn parse_font_variation(val: &str) -> Result<(String, f32), String> {
    let (axis_raw, num_raw) = val
        .split_once('=')
        .ok_or_else(|| "expected 'axis=value'".to_owned())?;
    let axis = axis_raw.trim();
    if axis.len() != 4 {
        return Err(format!(
            "font variation axis must be 4 characters, got '{axis}'"
        ));
    }
    let num = num_raw
        .trim()
        .parse::<f32>()
        .map_err(|_| format!("invalid variation value '{num_raw}'"))?;
    Ok((axis.to_owned(), num))
}

fn parse_command_palette_entry(val: &str) -> Result<CommandPaletteEntry, String> {
    let mut title: Option<String> = None;
    let mut description = String::new();
    let mut action: Option<String> = None;

    let bytes = val.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let field_start = i;
        while i < bytes.len() && bytes[i] != b':' && bytes[i] != b',' {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b':' {
            return Err("expected 'field:value' in command-palette-entry".into());
        }
        let field = val[field_start..i].trim();
        if field.starts_with('"') {
            return Err("field names in command-palette-entry cannot be quoted".into());
        }
        i += 1; // skip ':'
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let value = if i < bytes.len() && bytes[i] == b'"' {
            i += 1; // skip opening '"'
            let mut inner = String::new();
            let mut closed = false;
            while i < bytes.len() {
                let b = bytes[i];
                if b == b'\\' && i + 1 < bytes.len() {
                    let rest = &val[i..];
                    let mut chs = rest.chars();
                    if let (Some(bs), Some(esc)) = (chs.next(), chs.next()) {
                        inner.push(bs);
                        inner.push(esc);
                        i += bs.len_utf8() + esc.len_utf8();
                        continue;
                    }
                }
                if b == b'"' {
                    i += 1;
                    closed = true;
                    break;
                }
                let ch = val[i..].chars().next().unwrap();
                inner.push(ch);
                i += ch.len_utf8();
            }
            if !closed {
                return Err("unterminated quote in command-palette-entry".into());
            }
            unescape_quoted(&inner)
        } else {
            let v_start = i;
            while i < bytes.len() && bytes[i] != b',' {
                i += 1;
            }
            val[v_start..i].trim().to_owned()
        };
        match field {
            "title" => title = Some(value),
            "description" => description = value,
            "action" => action = Some(value),
            other => return Err(format!("unknown command-palette-entry field '{other}'")),
        }
    }

    let title = title.ok_or_else(|| "command-palette-entry missing 'title'".to_owned())?;
    let action = action.ok_or_else(|| "command-palette-entry missing 'action'".to_owned())?;
    if !is_known_ghostty_action(&action) {
        return Err(format!("unknown command palette action '{action}'"));
    }
    Ok(CommandPaletteEntry {
        title,
        description,
        action,
    })
}

fn normalize_trigger(raw: &str) -> String {
    let trimmed = raw.trim();
    let (mut is_physical, raw) = if trimmed
        .get(..9)
        .is_some_and(|p| p.eq_ignore_ascii_case("physical:"))
    {
        (true, &trimmed[9..])
    } else {
        (false, trimmed)
    };
    let mut mods: Vec<&str> = Vec::new();
    let mut key_part = String::new();
    let (prefix_str, trailing_plus) = if let Some(stripped) = raw.strip_suffix("++") {
        (stripped, true)
    } else if raw == "+" {
        ("", true)
    } else {
        (raw, false)
    };
    let parts: Vec<&str> = if trailing_plus {
        if prefix_str.is_empty() {
            vec!["+"]
        } else {
            let mut p: Vec<&str> = prefix_str.split('+').collect();
            p.push("+");
            p
        }
    } else {
        prefix_str.split('+').collect()
    };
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
            let low = if let Some(stripped) = low.strip_prefix("physical:") {
                is_physical = true;
                stripped.to_owned()
            } else {
                low
            };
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
    if is_physical {
        format!("physical:{ordered}")
    } else {
        ordered
    }
}

fn split_key_sequence(lhs: &str) -> Vec<String> {
    if !lhs.contains('>') || lhs == ">" || lhs.ends_with("+>") {
        return vec![normalize_trigger(lhs)];
    }
    let parts: Vec<&str> = lhs.split('>').collect();
    if parts.iter().any(|p| p.trim().is_empty()) {
        return vec![normalize_trigger(lhs)];
    }
    parts.into_iter().map(normalize_trigger).collect()
}

fn split_keybind_lhs_rhs(val: &str) -> Option<(&str, &str)> {
    let (lhs, rhs) = val.split_once('=')?;
    if (lhs.is_empty()
        || lhs.ends_with('+')
        || lhs.ends_with('>')
        || lhs.ends_with('/')
        || lhs.ends_with(':'))
        && let Some(next_eq) = rhs.find('=')
    {
        let split_at = lhs.len() + 1 + next_eq;
        Some((&val[..split_at], &val[split_at + 1..]))
    } else {
        Some((lhs, rhs))
    }
}

fn parse_keybind_rule(val: &str) -> Option<KeybindRule> {
    let (lhs_raw, rhs_raw) = split_keybind_lhs_rhs(val)?;
    let action = rhs_raw.trim().to_string();
    let mut lhs = lhs_raw.trim();

    let mut key_table = None;
    if let Some((tbl, rest)) = lhs.split_once('/')
        && !tbl.is_empty()
        && !tbl.contains(['+', '>', '=', ':'])
        && !rest.is_empty()
    {
        key_table = Some(tbl.to_owned());
        lhs = rest;
    }

    let mut global = false;
    let mut all = false;
    let mut unconsumed = false;
    let mut performable = false;

    loop {
        if let Some(rest) = lhs.strip_prefix("global:") {
            global = true;
            all = true;
            lhs = rest;
        } else if let Some(rest) = lhs.strip_prefix("all:") {
            all = true;
            lhs = rest;
        } else if let Some(rest) = lhs.strip_prefix("local:") {
            global = false;
            all = false;
            lhs = rest;
        } else if let Some(rest) = lhs.strip_prefix("unconsumed:") {
            unconsumed = true;
            lhs = rest;
        } else if let Some(rest) = lhs.strip_prefix("performable:") {
            performable = true;
            lhs = rest;
        } else {
            break;
        }
    }

    let sequence = split_key_sequence(lhs);
    let trigger = sequence.join(">");
    if trigger.is_empty() {
        return None;
    }
    Some(KeybindRule {
        trigger,
        action,
        global,
        unconsumed,
        performable,
        all,
        sequence,
        key_table,
        chained_actions: Vec::new(),
    })
}

fn parse_unicode_scalar(raw: &str) -> Result<u32, String> {
    let hex = raw
        .trim()
        .strip_prefix("U+")
        .or_else(|| raw.trim().strip_prefix("u+"))
        .ok_or_else(|| format!("expected 'U+XXXX' codepoint, got '{raw}'"))?;
    let cp = u32::from_str_radix(hex, 16)
        .map_err(|_| format!("invalid hex codepoint '{raw}'"))?;
    if cp > 0x10_FFFF {
        return Err(format!("codepoint out of range '{raw}'"));
    }
    Ok(cp)
}

pub(crate) fn parse_clipboard_codepoint_ranges(raw: &str) -> Result<Vec<(u32, u32)>, String> {
    let mut out = Vec::new();
    for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if let Some((start_s, end_s)) = part.split_once('-') {
            let start = parse_unicode_scalar(start_s)?;
            let end = parse_unicode_scalar(end_s)?;
            if start > end {
                return Err(format!("codepoint range start exceeds end in '{part}'"));
            }
            out.push((start, end));
        } else {
            let cp = parse_unicode_scalar(part)?;
            out.push((cp, cp));
        }
    }
    if out.is_empty() {
        return Err("expected at least one codepoint or range".into());
    }
    Ok(out)
}

pub(crate) fn decode_clipboard_replacement(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed.strip_prefix("U+") {
        let cp = u32::from_str_radix(hex, 16).ok()?;
        return char::from_u32(cp).map(|c| c.to_string());
    }
    Some(trimmed.to_owned())
}

fn validate_quick_terminal_size_part(part: &str) -> Result<(), String> {
    if part.is_empty() {
        return Err("quick-terminal-size value cannot be empty".into());
    }
    if let Some(px) = part.strip_suffix("px") {
        px.parse::<u32>()
            .map_err(|_| format!("invalid pixel size '{part}'"))?;
        return Ok(());
    }
    if let Some(pct) = part.strip_suffix('%') {
        let v = pct
            .parse::<f32>()
            .map_err(|_| format!("invalid percentage size '{part}'"))?;
        if !v.is_finite() || v < 0.0 {
            return Err(format!("percentage size must be non-negative, got '{part}'"));
        }
        return Ok(());
    }
    Err(format!("quick-terminal-size requires 'px' or '%' suffix, got '{part}'"))
}

fn validate_quick_terminal_size(val: &str) -> Result<(), String> {
    let mut parts = val.split(',').map(str::trim);
    let primary = parts
        .next()
        .ok_or_else(|| "quick-terminal-size requires a value".to_owned())?;
    validate_quick_terminal_size_part(primary)?;
    if let Some(secondary) = parts.next() {
        validate_quick_terminal_size_part(secondary)?;
    }
    if parts.next().is_some() {
        return Err("quick-terminal-size accepts at most two comma-separated values".into());
    }
    Ok(())
}

fn parse_limit_bytes(val: &str) -> Result<usize, String> {
    if val.eq_ignore_ascii_case("unlimited") {
        Ok(usize::MAX)
    } else {
        val.parse::<usize>()
            .map_err(|_| format!("expected byte count or 'unlimited', got '{val}'"))
    }
}

fn parse_color_list(val: &str) -> Result<Vec<RgbColor>, String> {
    let mut colors = Vec::new();
    for part in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let c = RgbColor::from_hex(part)
            .ok_or_else(|| format!("invalid hex color '{part}'"))?;
        colors.push(c);
    }
    if colors.len() > 64 {
        return Err("at most 64 colors are allowed".into());
    }
    Ok(colors)
}

fn validate_ghostty_entry(key: &str, val: &str) -> Result<(), String> {
    if !is_known_ghostty_key(key) {
        return Err(format!("unknown option '{key}'"));
    }
    if val.is_empty() {
        return Ok(());
    }
    match key {
        "font-thicken"
        | "palette-generate"
        | "palette-harmonious"
        | "cursor-style-blink"
        | "cursor-click-to-move"
        | "mouse-hide-while-typing"
        | "mouse-reporting"
        | "background-image-repeat"
        | "background-opacity-cells"
        | "selection-clear-on-typing"
        | "selection-clear-on-copy"
        | "scrollback-compression"
        | "link-url"
        | "link-osc8"
        | "maximize"
        | "wait-after-command"
        | "window-padding-balance"
        | "window-vsync"
        | "window-inherit-working-directory"
        | "tab-inherit-working-directory"
        | "split-inherit-working-directory"
        | "window-inherit-font-size"
        | "window-step-resize"
        | "focus-follows-mouse"
        | "clipboard-trim-trailing-spaces"
        | "clipboard-paste-protection"
        | "clipboard-paste-bracketed-safe"
        | "title-report"
        | "config-default-files"
        | "quit-after-last-window-closed"
        | "initial-window"
        | "quick-terminal-autohide"
        | "vt-kam-allowed"
        | "vt-window-resize-allowed"
        | "vt-xt-checksum-report"
        | "macos-window-shadow"
        | "macos-auto-secure-input"
        | "macos-secure-input-indication"
        | "macos-applescript"
        | "linux-cgroup-hard-fail"
        | "gtk-opengl-debug"
        | "gtk-titlebar"
        | "gtk-tabs-inverted"
        | "gtk-titlebar-hide-when-maximized"
        | "gtk-wide-tabs"
        | "gtk-horizontal-tab-scroll"
        | "desktop-notifications"
        | "progress-style" => {
            parse_bool_strict(val).ok_or_else(|| format!("invalid boolean '{val}'"))?;
        }
        "font-size" => {
            let v = val
                .parse::<f32>()
                .map_err(|_| format!("invalid font-size '{val}'"))?;
            if !v.is_finite() || v <= 0.0 {
                return Err(format!("font-size must be positive, got '{val}'"));
            }
        }
        "font-thicken-strength" => {
            val.parse::<u8>()
                .map_err(|_| format!("expected 0..=255, got '{val}'"))?;
        }
        "font-variation"
        | "font-variation-bold"
        | "font-variation-italic"
        | "font-variation-bold-italic" => {
            parse_font_variation(val)?;
        }
        "fullscreen" => {
            if !matches!(
                val,
                "false"
                    | "true"
                    | "non-native"
                    | "non-native-visible-menu"
                    | "non-native-padded-notch"
            ) {
                return Err(format!("invalid fullscreen '{val}'"));
            }
        }
        "font-codepoint-map" => {
            if !val.contains('=') {
                return Err("expected 'codepoint=target'".into());
            }
        }
        "clipboard-codepoint-map" => {
            let Some((range_raw, repl_raw)) = val.split_once('=') else {
                return Err("expected 'codepoint=target'".into());
            };
            parse_clipboard_codepoint_ranges(range_raw)?;
            let repl = repl_raw.trim();
            if let Some(hex) = repl.strip_prefix("U+") {
                let cp = u32::from_str_radix(hex, 16)
                    .map_err(|_| format!("invalid replacement codepoint '{repl}'"))?;
                if char::from_u32(cp).is_none() {
                    return Err(format!("invalid Unicode scalar '{repl}'"));
                }
            }
        }
        "font-synthetic-style" => {
            parse_flag_list(FONT_SYNTHETIC_STYLE_ALL, FONT_SYNTHETIC_STYLE_ALL, val)?;
        }
        "font-shaping-break" => {
            parse_flag_list(FONT_SHAPING_BREAK_ALL, FONT_SHAPING_BREAK_ALL, val)?;
        }
        "freetype-load-flags" => {
            parse_flag_list(FREETYPE_LOAD_FLAGS_DEFAULT, FREETYPE_LOAD_FLAGS_ALL, val)?;
        }
        "split-preserve-zoom" => {
            parse_flag_list(&[], SPLIT_PRESERVE_ZOOM_ALL, val)?;
        }
        "notify-on-command-finish-action" => {
            parse_flag_list(NOTIFY_ACTION_DEFAULT, NOTIFY_ACTION_ALL, val)?;
        }
        "shell-integration-features" => {
            parse_flag_list(
                SHELL_INTEGRATION_FEATURES_DEFAULT,
                SHELL_INTEGRATION_FEATURES_ALL,
                val,
            )?;
        }
        "vt-xt-checksum-extension" => {
            parse_flag_list(XT_CHECKSUM_EXT_DEFAULT, XT_CHECKSUM_EXT_ALL, val)?;
        }
        "bell-features" => {
            parse_flag_list(BELL_FEATURES_DEFAULT, BELL_FEATURES_ALL, val)?;
        }
        "app-notifications" => {
            parse_flag_list(APP_NOTIFICATIONS_ALL, APP_NOTIFICATIONS_ALL, val)?;
        }
        "alpha-blending" => {
            if !matches!(val, "native" | "linear" | "linear-corrected") {
                return Err(format!("invalid alpha-blending '{val}'"));
            }
        }
        "grapheme-width-method" => {
            if !matches!(val, "unicode" | "legacy") {
                return Err(format!("invalid grapheme-width-method '{val}'"));
            }
        }
        "adjust-cell-width"
        | "adjust-cell-height"
        | "adjust-font-baseline"
        | "adjust-underline-position"
        | "adjust-underline-thickness"
        | "adjust-strikethrough-position"
        | "adjust-strikethrough-thickness"
        | "adjust-overline-position"
        | "adjust-overline-thickness"
        | "adjust-cursor-thickness"
        | "adjust-cursor-height"
        | "adjust-box-thickness"
        | "adjust-icon-height" => {
            MetricAdjust::parse(val).ok_or_else(|| format!("invalid adjustment '{val}'"))?;
        }
        "background"
        | "foreground"
        | "unfocused-split-fill"
        | "split-divider-color"
        | "window-titlebar-background"
        | "window-titlebar-foreground"
        | "macos-icon-ghost-color" => {
            RgbColor::from_hex(val).ok_or_else(|| format!("invalid color '{val}'"))?;
        }
        "selection-foreground"
        | "selection-background"
        | "cursor-color"
        | "cursor-text"
        | "search-foreground"
        | "search-background"
        | "search-selected-foreground"
        | "search-selected-background" => {
            if !matches!(val, "cell-foreground" | "cell-background")
                && RgbColor::from_hex(val).is_none()
            {
                return Err(format!("invalid color '{val}'"));
            }
        }
        "bold-color" => {
            if !val.eq_ignore_ascii_case("bright") && RgbColor::from_hex(val).is_none() {
                return Err(format!("expected hex color or 'bright', got '{val}'"));
            }
        }
        "macos-icon-screen-color" => {
            parse_color_list(val)?;
        }
        "palette" => {
            let (idx_s, color_s) = val
                .split_once('=')
                .ok_or_else(|| "expected 'index=color'".to_owned())?;
            idx_s
                .trim()
                .parse::<u8>()
                .map_err(|_| format!("invalid palette index '{idx_s}'"))?;
            RgbColor::from_hex(color_s).ok_or_else(|| format!("invalid color '{color_s}'"))?;
        }
        "background-image-position" => {
            if !matches!(
                val,
                "top-left"
                    | "top-center"
                    | "top-right"
                    | "center-left"
                    | "center-center"
                    | "center"
                    | "center-right"
                    | "bottom-left"
                    | "bottom-center"
                    | "bottom-right"
            ) {
                return Err(format!("invalid background-image-position '{val}'"));
            }
        }
        "background-image-fit" => {
            if !matches!(val, "contain" | "cover" | "stretch" | "none") {
                return Err(format!("invalid background-image-fit '{val}'"));
            }
        }
        "background-image-opacity"
        | "background-opacity"
        | "faint-opacity"
        | "cursor-opacity"
        | "unfocused-split-opacity"
        | "bell-audio-volume" => {
            let v = val
                .parse::<f32>()
                .map_err(|_| format!("invalid float '{val}'"))?;
            if !v.is_finite() || !(0.0..=1.0).contains(&v) {
                return Err(format!("expected 0.0..=1.0, got '{val}'"));
            }
        }
        "minimum-contrast" => {
            let v = val
                .parse::<f32>()
                .map_err(|_| format!("invalid float '{val}'"))?;
            if !v.is_finite() || !(1.0..=21.0).contains(&v) {
                return Err(format!("expected 1.0..=21.0, got '{val}'"));
            }
        }
        "background-blur" => {
            if parse_bool_strict(val).is_none()
                && !matches!(val, "macos-glass-regular" | "macos-glass-clear")
                && val.parse::<u8>().is_err()
            {
                return Err(format!(
                    "expected boolean, 0..=255 blur radius, 'macos-glass-regular', or 'macos-glass-clear', got '{val}'"
                ));
            }
        }
        "cursor-style" => {
            if !matches!(val, "block" | "bar" | "underline" | "block_hollow") {
                return Err(format!("invalid cursor-style '{val}'"));
            }
        }
        "mouse-shift-capture" => {
            if !matches!(val, "true" | "false" | "always" | "never") {
                return Err(format!("invalid mouse-shift-capture '{val}'"));
            }
        }
        "mouse-scroll-multiplier" => {
            if val.parse::<f32>().is_err() {
                for part in val.split(',').map(str::trim) {
                    let Some((k, v)) = part.split_once(':') else {
                        return Err(format!("invalid mouse-scroll-multiplier '{val}'"));
                    };
                    if !matches!(k.trim(), "precision" | "discrete")
                        || v.trim().parse::<f32>().is_err()
                    {
                        return Err(format!("invalid mouse-scroll-multiplier '{val}'"));
                    }
                }
            }
        }
        "scroll-to-bottom" => {
            for flag in val.split(',').map(|s| s.trim().to_ascii_lowercase()) {
                if !matches!(
                    flag.as_str(),
                    "true" | "false" | "keystroke" | "no-keystroke" | "output" | "no-output"
                ) {
                    return Err(format!("invalid scroll-to-bottom flag '{flag}'"));
                }
            }
        }
        "notify-on-command-finish" => {
            if !matches!(val, "never" | "unfocused" | "always") {
                return Err(format!("invalid notify-on-command-finish '{val}'"));
            }
        }
        "notify-on-command-finish-after"
        | "resize-overlay-duration"
        | "undo-timeout"
        | "quit-after-last-window-closed-delay" => {
            parse_duration_ms(val).ok_or_else(|| format!("invalid duration '{val}'"))?;
        }
        "abnormal-command-exit-runtime" | "image-storage-limit" => {
            val.parse::<u64>()
                .map_err(|_| format!("invalid integer '{val}'"))?;
        }
        "click-repeat-interval" => {
            val.parse::<u32>()
                .map_err(|_| format!("invalid integer '{val}'"))?;
        }
        "scrollback-limit-bytes" | "clipboard-write-limit-bytes" => {
            parse_limit_bytes(val)?;
        }
        "scrollback-limit" | "scrollback-limit-lines" => {
            if !val.eq_ignore_ascii_case("unlimited") {
                val.parse::<usize>()
                    .map_err(|_| format!("expected line count or 'unlimited', got '{val}'"))?;
            }
        }
        "scrollbar" => {
            if !matches!(val, "system" | "never") {
                return Err(format!("invalid scrollbar '{val}'"));
            }
        }
        "link-previews" => {
            if !matches!(val, "true" | "false" | "osc8") {
                return Err(format!("invalid link-previews '{val}'"));
            }
        }
        "window-padding-x" | "window-padding-y" => {
            parse_padding_pair(val)?;
        }
        "window-padding-color" => {
            if !matches!(val, "background" | "extend" | "extend-always") {
                return Err(format!("invalid window-padding-color '{val}'"));
            }
        }
        "window-decoration" => {
            if !matches!(val, "none" | "auto" | "client" | "server") {
                return Err(format!("invalid window-decoration '{val}'"));
            }
        }
        "window-subtitle" => {
            if !matches!(val, "false" | "working-directory") {
                return Err(format!("invalid window-subtitle '{val}'"));
            }
        }
        "window-theme" => {
            if !matches!(val, "auto" | "system" | "light" | "dark" | "ghostty") {
                return Err(format!("invalid window-theme '{val}'"));
            }
        }
        "window-colorspace" => {
            if !matches!(val, "srgb" | "display-p3") {
                return Err(format!("invalid window-colorspace '{val}'"));
            }
        }
        "window-save-state" => {
            if !matches!(val, "default" | "never" | "always") {
                return Err(format!("invalid window-save-state '{val}'"));
            }
        }
        "window-new-tab-position" => {
            if !matches!(val, "current" | "end") {
                return Err(format!("invalid window-new-tab-position '{val}'"));
            }
        }
        "window-show-tab-bar" => {
            if !matches!(val, "always" | "auto" | "never") {
                return Err(format!("invalid window-show-tab-bar '{val}'"));
            }
        }
        "window-width" | "window-height" => {
            val.parse::<u16>()
                .map_err(|_| format!("invalid integer '{val}'"))?;
        }
        "window-position-x" | "window-position-y" => {
            val.parse::<i32>()
                .map_err(|_| format!("invalid integer '{val}'"))?;
        }
        "drag-handle" => {
            if !matches!(val, "always" | "auto" | "never") {
                return Err(format!("invalid drag-handle '{val}'"));
            }
        }
        "resize-overlay" => {
            if !matches!(val, "always" | "never" | "after-first") {
                return Err(format!("invalid resize-overlay '{val}'"));
            }
        }
        "resize-overlay-position" => {
            if !matches!(
                val,
                "center"
                    | "top-left"
                    | "top-center"
                    | "top-right"
                    | "bottom-left"
                    | "bottom-center"
                    | "bottom-right"
            ) {
                return Err(format!("invalid resize-overlay-position '{val}'"));
            }
        }
        "clipboard-read" | "clipboard-write" => {
            if !matches!(val, "ask" | "allow" | "deny") {
                return Err(format!("invalid {key} '{val}'"));
            }
        }
        "copy-on-select" => {
            if !matches!(val, "none" | "primary" | "clipboard" | "both" | "true" | "false") {
                return Err(format!("invalid copy-on-select '{val}'"));
            }
        }
        "right-click-action" => {
            if !matches!(
                val,
                "context-menu" | "paste" | "copy" | "copy-or-paste" | "ignore"
            ) {
                return Err(format!("invalid right-click-action '{val}'"));
            }
        }
        "middle-click-action" => {
            if !matches!(val, "primary-paste" | "clipboard-paste" | "ignore") {
                return Err(format!("invalid middle-click-action '{val}'"));
            }
        }
        "confirm-close-surface" => {
            if !matches!(val, "true" | "false" | "always") {
                return Err(format!("invalid confirm-close-surface '{val}'"));
            }
        }
        "quick-terminal-position" => {
            if !matches!(val, "top" | "bottom" | "left" | "right" | "center") {
                return Err(format!("invalid quick-terminal-position '{val}'"));
            }
        }
        "quick-terminal-size" => {
            validate_quick_terminal_size(val)?;
        }
        "quick-terminal-screen" => {
            if !matches!(val, "main" | "mouse" | "macos-menu-bar") {
                return Err(format!("invalid quick-terminal-screen '{val}'"));
            }
        }
        "quick-terminal-animation-duration" => {
            let v = val
                .parse::<f32>()
                .map_err(|_| format!("invalid float '{val}'"))?;
            if !v.is_finite() || v < 0.0 {
                return Err(format!("expected non-negative seconds, got '{val}'"));
            }
        }
        "quick-terminal-space-behavior" => {
            if !matches!(val, "move" | "remain") {
                return Err(format!("invalid quick-terminal-space-behavior '{val}'"));
            }
        }
        "quick-terminal-keyboard-interactivity" => {
            if !matches!(val, "none" | "on-demand" | "exclusive") {
                return Err(format!(
                    "invalid quick-terminal-keyboard-interactivity '{val}'"
                ));
            }
        }
        "shell-integration" => {
            if !matches!(
                val,
                "none" | "detect" | "bash" | "elvish" | "fish" | "nushell" | "zsh"
            ) {
                return Err(format!("invalid shell-integration '{val}'"));
            }
        }
        "command-palette-entry" => {
            if !val.eq_ignore_ascii_case("clear") {
                parse_command_palette_entry(val)?;
            }
        }
        "osc-color-report-format" => {
            if !matches!(val, "none" | "8-bit" | "16-bit") {
                return Err(format!("invalid osc-color-report-format '{val}'"));
            }
        }
        "custom-shader-animation" => {
            if !matches!(val, "true" | "false" | "always") {
                return Err(format!("invalid custom-shader-animation '{val}'"));
            }
        }
        "macos-non-native-fullscreen" => {
            if !matches!(val, "true" | "false" | "visible-menu" | "padded-notch") {
                return Err(format!("invalid macos-non-native-fullscreen '{val}'"));
            }
        }
        "macos-window-buttons" | "macos-titlebar-proxy-icon" => {
            if !matches!(val, "visible" | "hidden") {
                return Err(format!("invalid {key} '{val}'"));
            }
        }
        "macos-titlebar-style" => {
            if !matches!(val, "native" | "transparent" | "tabs" | "hidden") {
                return Err(format!("invalid macos-titlebar-style '{val}'"));
            }
        }
        "macos-dock-drop-behavior" => {
            if !matches!(val, "new-tab" | "new-window") {
                return Err(format!("invalid macos-dock-drop-behavior '{val}'"));
            }
        }
        "macos-option-as-alt" => {
            if !matches!(val, "true" | "false" | "left" | "right") {
                return Err(format!("invalid macos-option-as-alt '{val}'"));
            }
        }
        "macos-hidden" => {
            if !matches!(val, "never" | "always") {
                return Err(format!("invalid macos-hidden '{val}'"));
            }
        }
        "macos-icon" => {
            if !matches!(
                val,
                "official"
                    | "blueprint"
                    | "chalkboard"
                    | "microchip"
                    | "glass"
                    | "holographic"
                    | "paper"
                    | "retro"
                    | "xray"
                    | "custom"
                    | "custom-style"
            ) {
                return Err(format!("invalid macos-icon '{val}'"));
            }
        }
        "macos-icon-frame" => {
            if !matches!(val, "aluminum" | "beige" | "plastic" | "chrome") {
                return Err(format!("invalid macos-icon-frame '{val}'"));
            }
        }
        "macos-shortcuts" => {
            if !matches!(val, "ask" | "allow" | "deny") {
                return Err(format!("invalid macos-shortcuts '{val}'"));
            }
        }
        "linux-cgroup" => {
            if !matches!(val, "never" | "always" | "single-instance") {
                return Err(format!("invalid linux-cgroup '{val}'"));
            }
        }
        "gtk-single-instance" => {
            if !matches!(val, "detect" | "true" | "false" | "desktop") {
                return Err(format!("invalid gtk-single-instance '{val}'"));
            }
        }
        "gtk-tabs-location" => {
            if !matches!(val, "top" | "bottom" | "hidden") {
                return Err(format!("invalid gtk-tabs-location '{val}'"));
            }
        }
        "gtk-toolbar-style" => {
            if !matches!(val, "flat" | "raised" | "raised-border") {
                return Err(format!("invalid gtk-toolbar-style '{val}'"));
            }
        }
        "gtk-titlebar-style" => {
            if !matches!(val, "native" | "tabs") {
                return Err(format!("invalid gtk-titlebar-style '{val}'"));
            }
        }
        "gtk-quick-terminal-layer" => {
            if !matches!(val, "overlay" | "top" | "bottom" | "background") {
                return Err(format!("invalid gtk-quick-terminal-layer '{val}'"));
            }
        }
        "async-backend" => {
            if !matches!(val, "auto" | "epoll" | "io_uring") {
                return Err(format!("invalid async-backend '{val}'"));
            }
        }
        "auto-update" => {
            if !matches!(val, "off" | "check" | "download") {
                return Err(format!("invalid auto-update '{val}'"));
            }
        }
        "auto-update-channel" => {
            if !matches!(val, "stable" | "tip") {
                return Err(format!("invalid auto-update-channel '{val}'"));
            }
        }
        "keybind" => {
            if val.eq_ignore_ascii_case("clear") {
                return Ok(());
            }
            if let Some(table) = val.strip_suffix('/')
                && !table.is_empty()
                && !table.contains(['+', '>', '=', ':'])
            {
                return Ok(());
            }
            if let Some(chained) = val.strip_prefix("chain=") {
                if !is_known_ghostty_action(chained) {
                    return Err(format!("unknown keybind action '{chained}'"));
                }
                return Ok(());
            }
            let rule = parse_keybind_rule(val)
                .ok_or_else(|| format!("invalid keybind syntax '{val}'"))?;
            if !is_known_ghostty_action(&rule.action) {
                return Err(format!("unknown keybind action '{}'", rule.action));
            }
        }
        "key-remap" => {
            let Some((from, to)) = val.split_once('=') else {
                return Err("expected 'from=to'".into());
            };
            if from.trim().is_empty() || to.trim().is_empty() {
                return Err("expected non-empty 'from=to'".into());
            }
        }
        "env" if !val.contains('=') => {
            return Err("expected 'KEY=VALUE'".into());
        }
        _ => {}
    }
    Ok(())
}

/// Validates Ghostty-syntax configuration content and returns a list of human-readable error strings.
pub fn validate_ghostty_config_str(input: &str) -> Vec<String> {
    let mut errors = Vec::new();
    for (idx, raw_line) in input.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key_raw, val_raw)) = line.split_once('=') else {
            errors.push(format!("line {line_no}: expected 'key = value'"));
            continue;
        };
        let key = key_raw.trim();
        let val = if key == "selection-word-chars" {
            let after_eq = val_raw.strip_prefix(' ').unwrap_or(val_raw);
            if after_eq.len() >= 2 && after_eq.starts_with('"') && after_eq.ends_with('"') {
                unescape_quoted(&after_eq[1..after_eq.len() - 1])
            } else {
                after_eq.to_owned()
            }
        } else {
            unquote_ghostty_value(val_raw)
        };
        if let Err(msg) = validate_ghostty_entry(key, &val) {
            errors.push(format!("line {line_no}: {msg}"));
        }
    }
    errors
}

fn validate_config_file_inner(
    path: &Path,
    visited: &mut HashSet<PathBuf>,
    depth: usize,
    errors: &mut Vec<String>,
) {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(canonical) || depth > 16 {
        return;
    }
    let raw = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            errors.push(format!("{}: {e}", path.display()));
            return;
        }
    };
    let is_toml_ext = path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("toml"));
    if is_toml_ext {
        if let Err(toml_err) = toml::from_str::<Config>(&raw) {
            if looks_like_ghostty_config(&raw) {
                for err in validate_ghostty_config_str(&raw) {
                    errors.push(format!("{}: {err}", path.display()));
                }
            } else {
                errors.push(format!("{}: {toml_err}", path.display()));
            }
        }
        return;
    }
    let has_toml_section = raw.lines().any(|l| {
        let t = l.trim();
        t.starts_with('[') && t.ends_with(']')
    });
    if has_toml_section && !looks_like_ghostty_config(&raw) {
        if let Err(toml_err) = toml::from_str::<Config>(&raw) {
            errors.push(format!("{}: {toml_err}", path.display()));
        }
        return;
    }
    for err in validate_ghostty_config_str(&raw) {
        errors.push(format!("{}: {err}", path.display()));
    }
    for raw_line in raw.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=')
            && k.trim() == "config-file"
        {
            let val = unquote_ghostty_value(v);
            if val.is_empty() {
                continue;
            }
            let optional = val.starts_with('?');
            let raw_inc = val.strip_prefix('?').unwrap_or(&val);
            let inc_path = resolve_path(raw_inc, path.parent());
            if inc_path.exists() {
                validate_config_file_inner(&inc_path, visited, depth + 1, errors);
            } else if !optional {
                errors.push(format!(
                    "{}: included config file not found: {}",
                    path.display(),
                    inc_path.display()
                ));
            }
        }
    }
}

/// Validates a configuration file (Ghostty or TOML syntax, including `config-file` includes).
pub fn validate_config_file(path: &Path) -> Vec<String> {
    let mut visited = HashSet::new();
    let mut errors = Vec::new();
    validate_config_file_inner(path, &mut visited, 0, &mut errors);
    errors
}

/// Applies Ghostty `--<key>=<value>` CLI flags onto `cfg` atomically.
/// Non-`--` arguments are skipped so callers may pass raw argv slices.
/// If any flag fails validation, `cfg` is left unchanged and all errors are returned.
pub fn apply_ghostty_cli_args(args: &[String], cfg: &mut Config) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    let mut next = cfg.clone();
    let mut visited = HashSet::new();
    let mut saw_font_family = false;

    for arg in args {
        let Some(rest) = arg.strip_prefix("--") else {
            continue;
        };
        let Some((key_raw, val)) = rest.split_once('=') else {
            if is_known_ghostty_key(rest) {
                errors.push(format!("option '--{rest}' requires a value (--{rest}=<value>)"));
            } else {
                errors.push(format!("unknown flag '--{rest}'"));
            }
            continue;
        };
        let key = key_raw.trim();
        if let Err(msg) = validate_ghostty_entry(key, val) {
            errors.push(format!("--{key}={val}: {msg}"));
            continue;
        }
        apply_ghostty_entry(
            key,
            val,
            &mut next,
            None,
            &mut visited,
            0,
            &mut saw_font_family,
        );
    }

    if errors.is_empty() {
        *cfg = next;
        Ok(())
    } else {
        Err(errors)
    }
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
        let val_owned = if key == "selection-word-chars" {
            let after_eq = val_raw.strip_prefix(' ').unwrap_or(val_raw);
            if after_eq.len() >= 2 && after_eq.starts_with('"') && after_eq.ends_with('"') {
                unescape_quoted(&after_eq[1..after_eq.len() - 1])
            } else {
                after_eq.to_owned()
            }
        } else {
            unquote_ghostty_value(val_raw)
        };
        apply_ghostty_entry(
            key,
            val_owned.as_str(),
            cfg,
            base_dir,
            visited,
            depth,
            &mut saw_font_family,
        );
    }
}

fn apply_ghostty_entry(
    key: &str,
    val: &str,
    cfg: &mut Config,
    base_dir: Option<&Path>,
    visited: &mut HashSet<PathBuf>,
    depth: usize,
    saw_font_family: &mut bool,
) {
    if !is_known_ghostty_key(key) {
        if !cfg.ghostty_unknown_keys.iter().any(|k| k == key) {
            cfg.ghostty_unknown_keys.push(key.to_owned());
        }
        return;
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
        "language" => {
            cfg.language = (!val.is_empty()).then(|| val.to_owned());
        }
        "config-file" => {
            if !val.is_empty() && depth < 16 {
                let raw_inc = val.strip_prefix('?').unwrap_or(val);
                let inc_path = resolve_path(raw_inc, base_dir);
                if inc_path.exists() {
                    let _ = load_ghostty_file_inner(&inc_path, cfg, visited, depth + 1);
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
                *saw_font_family = false;
            } else if !*saw_font_family && cfg.font_family.is_empty() {
                cfg.font_family = val.to_owned();
                *saw_font_family = true;
            } else if !*saw_font_family {
                cfg.font_family = val.to_owned();
                cfg.font_family_fallbacks.clear();
                *saw_font_family = true;
            } else {
                cfg.font_family_fallbacks.push(val.to_owned());
            }
        }
        "font-family-bold" => {
            cfg.font_family_bold = (!val.is_empty()).then(|| val.to_owned());
        }
        "font-family-italic" => {
            cfg.font_family_italic = (!val.is_empty()).then(|| val.to_owned());
        }
        "font-family-bold-italic" => {
            cfg.font_family_bold_italic = (!val.is_empty()).then(|| val.to_owned());
        }
        "font-style" => {
            cfg.font_style = if val.is_empty() {
                "default".into()
            } else {
                val.to_owned()
            };
        }
        "font-style-bold" => {
            cfg.font_style_bold = if val.is_empty() {
                "default".into()
            } else {
                val.to_owned()
            };
        }
        "font-style-italic" => {
            cfg.font_style_italic = if val.is_empty() {
                "default".into()
            } else {
                val.to_owned()
            };
        }
        "font-style-bold-italic" => {
            cfg.font_style_bold_italic = if val.is_empty() {
                "default".into()
            } else {
                val.to_owned()
            };
        }
        "font-synthetic-style" => {
            if let Ok(flags) = parse_flag_list(FONT_SYNTHETIC_STYLE_ALL, FONT_SYNTHETIC_STYLE_ALL, val)
            {
                cfg.font_synthetic_style = flags;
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
        "font-shaping-break" => {
            if let Ok(flags) = parse_flag_list(FONT_SHAPING_BREAK_ALL, FONT_SHAPING_BREAK_ALL, val) {
                cfg.font_shaping_break = flags;
            }
        }
        "alpha-blending" => {
            if !val.is_empty() {
                cfg.alpha_blending = val.to_ascii_lowercase();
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
        "font-variation" => {
            if val.is_empty() {
                cfg.font_variation.clear();
            } else if let Ok(pair) = parse_font_variation(val) {
                cfg.font_variation.retain(|(a, _)| a != &pair.0);
                cfg.font_variation.push(pair);
            }
        }
        "font-variation-bold" => {
            if val.is_empty() {
                cfg.font_variation_bold.clear();
            } else if let Ok(pair) = parse_font_variation(val) {
                cfg.font_variation_bold.retain(|(a, _)| a != &pair.0);
                cfg.font_variation_bold.push(pair);
            }
        }
        "font-variation-italic" => {
            if val.is_empty() {
                cfg.font_variation_italic.clear();
            } else if let Ok(pair) = parse_font_variation(val) {
                cfg.font_variation_italic.retain(|(a, _)| a != &pair.0);
                cfg.font_variation_italic.push(pair);
            }
        }
        "font-variation-bold-italic" => {
            if val.is_empty() {
                cfg.font_variation_bold_italic.clear();
            } else if let Ok(pair) = parse_font_variation(val) {
                cfg.font_variation_bold_italic.retain(|(a, _)| a != &pair.0);
                cfg.font_variation_bold_italic.push(pair);
            }
        }
        "font-codepoint-map" => {
            if val.is_empty() {
                cfg.font_codepoint_map.clear();
            } else if let Some((range, font)) = val.split_once('=') {
                cfg.font_codepoint_map
                    .push((range.trim().to_owned(), font.trim().to_owned()));
            }
        }
        "clipboard-codepoint-map" => {
            if val.is_empty() {
                cfg.clipboard_codepoint_map.clear();
            } else if let Some((range, repl)) = val.split_once('=') {
                cfg.clipboard_codepoint_map
                    .push((range.trim().to_owned(), repl.to_owned()));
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
        "adjust-underline-position" => {
            if let Some(m) = MetricAdjust::parse(val) {
                cfg.adjust_underline_position = m;
            }
        }
        "adjust-underline-thickness" => {
            if let Some(m) = MetricAdjust::parse(val) {
                cfg.adjust_underline_thickness = m;
            }
        }
        "adjust-strikethrough-position" => {
            if let Some(m) = MetricAdjust::parse(val) {
                cfg.adjust_strikethrough_position = m;
            }
        }
        "adjust-strikethrough-thickness" => {
            if let Some(m) = MetricAdjust::parse(val) {
                cfg.adjust_strikethrough_thickness = m;
            }
        }
        "adjust-overline-position" => {
            if let Some(m) = MetricAdjust::parse(val) {
                cfg.adjust_overline_position = m;
            }
        }
        "adjust-overline-thickness" => {
            if let Some(m) = MetricAdjust::parse(val) {
                cfg.adjust_overline_thickness = m;
            }
        }
        "adjust-cursor-thickness" => {
            if let Some(m) = MetricAdjust::parse(val) {
                cfg.adjust_cursor_thickness = m;
            }
        }
        "adjust-cursor-height" => {
            if let Some(m) = MetricAdjust::parse(val) {
                cfg.adjust_cursor_height = m;
            }
        }
        "adjust-box-thickness" => {
            if let Some(m) = MetricAdjust::parse(val) {
                cfg.adjust_box_thickness = m;
            }
        }
        "adjust-icon-height" => {
            if let Some(m) = MetricAdjust::parse(val) {
                cfg.adjust_icon_height = m;
            }
        }
        "grapheme-width-method" => {
            if !val.is_empty() {
                cfg.grapheme_width_method = val.to_ascii_lowercase();
            }
        }
        "freetype-load-flags" => {
            if let Ok(flags) =
                parse_flag_list(FREETYPE_LOAD_FLAGS_DEFAULT, FREETYPE_LOAD_FLAGS_ALL, val)
            {
                cfg.freetype_load_flags = flags;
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
                cfg.bold_is_bright = false;
            } else if val.is_empty() {
                cfg.theme = ghostty_default();
                cfg.bold_is_bright = false;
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
        "background-image" => {
            cfg.background_image = (!val.is_empty()).then(|| val.to_owned());
        }
        "background-image-opacity" => {
            if let Ok(op) = val.parse::<f32>() {
                cfg.background_image_opacity = op.clamp(0.0, 1.0);
            }
        }
        "background-image-position" => {
            if !val.is_empty() {
                cfg.background_image_position = val.to_ascii_lowercase();
            }
        }
        "background-image-fit" => {
            if !val.is_empty() {
                cfg.background_image_fit = val.to_ascii_lowercase();
            }
        }
        "background-image-repeat" => {
            cfg.background_image_repeat = parse_bool_default(val, false);
        }
        "cursor-color" => {
            if let Some(c) = RgbColor::from_hex(val) {
                cfg.theme.cursor = c;
            }
        }
        "cursor-text" => {
            cfg.theme.cursor_text = RgbColor::from_hex(val);
        }
        "cursor-click-to-move" => {
            cfg.cursor_click_to_move = parse_bool_default(val, true);
        }
        "selection-background" => {
            if let Some(c) = RgbColor::from_hex(val) {
                cfg.theme.selection_bg = c;
            }
        }
        "selection-foreground" => {
            cfg.theme.selection_fg = RgbColor::from_hex(val);
        }
        "selection-word-chars" => {
            if !val.is_empty() {
                cfg.selection_word_chars = val.to_owned();
            }
        }
        "bold-color" => {
            if val.eq_ignore_ascii_case("bright") {
                cfg.theme.bold_color = None;
                cfg.bold_is_bright = true;
            } else if val.is_empty() {
                cfg.theme.bold_color = None;
                cfg.bold_is_bright = false;
            } else if let Some(c) = RgbColor::from_hex(val) {
                cfg.theme.bold_color = Some(c);
                cfg.bold_is_bright = false;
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
        "split-preserve-zoom" => {
            if let Ok(flags) = parse_flag_list(&[], SPLIT_PRESERVE_ZOOM_ALL, val) {
                cfg.split_preserve_zoom = flags;
            }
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
            if val.is_empty() {
                cfg.theme.palette = ghostty_default().palette;
                cfg.theme.palette_ext.clear();
            } else if let Some((idx_str, hex_str)) = val.split_once('=')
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
        "palette-generate" => {
            cfg.palette_generate = parse_bool_default(val, false);
        }
        "palette-harmonious" => {
            cfg.palette_harmonious = parse_bool_default(val, false);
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
        "background-opacity-cells" => {
            cfg.background_opacity_cells = parse_bool_default(val, false);
        }
        "background-blur" => {
            let low = val.to_ascii_lowercase();
            if val.is_empty() {
                cfg.background_blur = false;
                cfg.background_blur_style = "false".into();
            } else if matches!(low.as_str(), "macos-glass-regular" | "macos-glass-clear") {
                cfg.background_blur = true;
                cfg.background_blur_style = low;
            } else if let Ok(radius) = val.parse::<u8>() {
                cfg.background_blur = radius > 0;
                cfg.background_blur_style = radius.to_string();
            } else if let Some(enabled) = parse_bool_strict(val) {
                cfg.background_blur = enabled;
                cfg.background_blur_style = if enabled { "true" } else { "false" }.into();
            }
        }
        "scrollback-limit" | "scrollback-limit-lines" => {
            if val.eq_ignore_ascii_case("unlimited") {
                cfg.scrollback_lines = 100_000;
            } else if let Ok(lines) = val.parse::<usize>() {
                cfg.scrollback_lines = lines.clamp(512, 1_000_000);
            }
        }
        "scrollback-limit-bytes" => {
            if let Ok(bytes) = parse_limit_bytes(val) {
                cfg.scrollback_limit_bytes = bytes;
                if bytes == usize::MAX {
                    cfg.scrollback_lines = 100_000;
                } else {
                    cfg.scrollback_lines = (bytes / 128).clamp(512, 1_000_000);
                }
            }
        }
        "scrollback-compression" => {
            cfg.scrollback_compression = parse_bool_default(val, true);
        }
        "scrollbar" => {
            if !val.is_empty() {
                cfg.scrollbar = val.to_ascii_lowercase();
            }
        }
        "link" => {
            if val.is_empty() {
                cfg.custom_links.clear();
            } else {
                cfg.custom_links.push(val.to_owned());
            }
        }
        "link-url" => {
            cfg.link_url = parse_bool_default(val, true);
        }
        "link-osc8" => {
            cfg.link_osc8 = parse_bool_default(val, true);
        }
        "link-previews" => {
            if !val.is_empty() {
                cfg.link_previews = val.to_ascii_lowercase();
            }
        }
        "custom-shader" => {
            if val.is_empty() {
                cfg.custom_shader_paths.clear();
                cfg.custom_shader_path = None;
            } else {
                cfg.custom_shader_paths.push(val.to_owned());
                cfg.custom_shader_path = Some(val.to_owned());
            }
        }
        "custom-shader-animation" => {
            cfg.custom_shader_animation = !val.eq_ignore_ascii_case("false");
        }
        "shell-integration" => {
            cfg.shell_integration = !val.eq_ignore_ascii_case("none");
        }
        "shell-integration-features" => {
            if let Ok(flags) = parse_flag_list(
                SHELL_INTEGRATION_FEATURES_DEFAULT,
                SHELL_INTEGRATION_FEATURES_ALL,
                val,
            ) {
                cfg.shell_integration_features = flags;
            }
        }
        "command-palette-entry" => {
            if val.is_empty() {
                cfg.command_palette_entries.clear();
                cfg.command_palette_cleared = false;
            } else if val.eq_ignore_ascii_case("clear") {
                cfg.command_palette_entries.clear();
                cfg.command_palette_cleared = true;
            } else if let Ok(entry) = parse_command_palette_entry(val) {
                cfg.command_palette_entries.push(entry);
            }
        }
        "osc-color-report-format" => {
            if !val.is_empty() {
                cfg.osc_color_report_format = val.to_ascii_lowercase();
            }
        }
        "vt-kam-allowed" => {
            cfg.vt_kam_allowed = parse_bool_default(val, false);
        }
        "vt-window-resize-allowed" => {
            cfg.vt_window_resize_allowed = parse_bool_default(val, false);
        }
        "vt-xt-checksum-report" => {
            cfg.vt_xt_checksum_report = parse_bool_default(val, false);
        }
        "vt-xt-checksum-extension" => {
            if let Ok(flags) = parse_flag_list(XT_CHECKSUM_EXT_DEFAULT, XT_CHECKSUM_EXT_ALL, val) {
                cfg.vt_xt_checksum_extension = flags;
            }
        }
        "bell-features" => {
            if let Ok(flags) = parse_flag_list(BELL_FEATURES_DEFAULT, BELL_FEATURES_ALL, val) {
                cfg.bell_features = flags;
            }
        }
        "bell-audio-path" => {
            cfg.bell_audio_path = (!val.is_empty()).then(|| val.to_owned());
        }
        "bell-audio-volume" => {
            if let Ok(v) = val.parse::<f32>() {
                cfg.bell_audio_volume = v.clamp(0.0, 1.0);
            }
        }
        "app-notifications" => {
            if let Ok(flags) = parse_flag_list(APP_NOTIFICATIONS_ALL, APP_NOTIFICATIONS_ALL, val) {
                cfg.app_notifications = flags;
            }
        }
        "desktop-notifications" => {
            cfg.desktop_notifications = parse_bool_default(val, true);
        }
        "progress-style" => {
            cfg.progress_style = parse_bool_default(val, true);
        }
        "title-report" => {
            cfg.title_report = parse_bool_default(val, false);
        }
        "image-storage-limit" => {
            if let Ok(lim) = val.parse::<u64>() {
                cfg.image_storage_limit = lim;
            }
        }
        "enquiry-response" => {
            cfg.enquiry_response = val.to_owned();
        }
        "command" => {
            cfg.shell = (!val.is_empty()).then(|| val.to_owned());
        }
        "initial-command" => {
            cfg.initial_command = (!val.is_empty()).then(|| val.to_owned());
        }
        "notify-on-command-finish" => {
            if !val.is_empty() {
                cfg.notify_on_command_finish = val.to_ascii_lowercase();
            }
        }
        "notify-on-command-finish-action" => {
            if let Ok(flags) = parse_flag_list(NOTIFY_ACTION_DEFAULT, NOTIFY_ACTION_ALL, val) {
                cfg.notify_on_command_finish_action = flags;
            }
        }
        "notify-on-command-finish-after" => {
            if let Some(ms) = parse_duration_ms(val) {
                cfg.notify_on_command_finish_after_ms = ms;
            }
        }
        "abnormal-command-exit-runtime" => {
            if let Ok(ms) = val.parse::<u64>() {
                cfg.abnormal_command_exit_runtime = ms;
            }
        }
        "input" => {
            if val.is_empty() {
                cfg.input.clear();
            } else {
                cfg.input.push(val.to_owned());
            }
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
            cfg.quit_after_last_window_closed = parse_bool_default(val, true);
        }
        "quit-after-last-window-closed-delay" => {
            if val.is_empty() {
                cfg.quit_after_last_window_closed_delay_ms = None;
            } else if let Some(ms) = parse_duration_ms(val) {
                cfg.quit_after_last_window_closed_delay_ms = Some(ms.max(1000));
            }
        }
        "initial-window" => {
            cfg.initial_window = parse_bool_default(val, true);
        }
        "undo-timeout" => {
            if let Some(ms) = parse_duration_ms(val) {
                cfg.undo_timeout_ms = ms;
            }
        }
        "confirm-close-surface" => {
            if !val.is_empty() {
                cfg.confirm_close_surface = val.to_ascii_lowercase();
            }
        }
        "window-padding-x" => {
            if let Ok((left, right)) = parse_padding_pair(val) {
                cfg.padding_left = left;
                cfg.padding_right = right;
                cfg.padding_x = left;
            }
        }
        "window-padding-y" => {
            if let Ok((top, bottom)) = parse_padding_pair(val) {
                cfg.padding_top = top;
                cfg.padding_bottom = bottom;
                cfg.padding_y = top;
            }
        }
        "window-padding-balance" => {
            cfg.window_padding_balance = parse_bool_default(val, false);
        }
        "window-padding-color" => {
            if !val.is_empty() {
                cfg.window_padding_color = val.to_ascii_lowercase();
            }
        }
        "window-vsync" => {
            cfg.window_vsync = parse_bool_default(val, true);
        }
        "window-inherit-working-directory" => {
            cfg.window_inherit_working_directory = parse_bool_default(val, true);
        }
        "tab-inherit-working-directory" => {
            cfg.tab_inherit_working_directory = parse_bool_default(val, true);
        }
        "split-inherit-working-directory" => {
            cfg.split_inherit_working_directory = parse_bool_default(val, true);
        }
        "window-inherit-font-size" => {
            cfg.window_inherit_font_size = parse_bool_default(val, true);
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
        "window-title-font-family" => {
            cfg.window_title_font_family = (!val.is_empty()).then(|| val.to_owned());
        }
        "window-subtitle" => {
            if !val.is_empty() {
                cfg.window_subtitle = val.to_ascii_lowercase();
            }
        }
        "window-colorspace" => {
            if !val.is_empty() {
                cfg.window_colorspace = val.to_ascii_lowercase();
            }
        }
        "window-save-state" => {
            if !val.is_empty() {
                cfg.window_save_state = val.to_ascii_lowercase();
            }
        }
        "window-step-resize" => {
            cfg.window_step_resize = parse_bool_default(val, false);
        }
        "window-new-tab-position" => {
            if !val.is_empty() {
                cfg.window_new_tab_position = val.to_ascii_lowercase();
            }
        }
        "window-show-tab-bar" => {
            if !val.is_empty() {
                cfg.window_show_tab_bar = val.to_ascii_lowercase();
            }
        }
        "window-titlebar-background" => {
            cfg.window_titlebar_background = RgbColor::from_hex(val);
        }
        "window-titlebar-foreground" => {
            cfg.window_titlebar_foreground = RgbColor::from_hex(val);
        }
        "drag-handle" => {
            if !val.is_empty() {
                cfg.drag_handle = val.to_ascii_lowercase();
            }
        }
        "resize-overlay" => {
            if !val.is_empty() {
                cfg.resize_overlay = val.to_ascii_lowercase();
            }
        }
        "resize-overlay-position" => {
            if !val.is_empty() {
                cfg.resize_overlay_position = val.to_ascii_lowercase();
            }
        }
        "resize-overlay-duration" => {
            if let Some(ms) = parse_duration_ms(val) {
                cfg.resize_overlay_duration_ms = ms;
            }
        }
        "title" => {
            cfg.window_title = (!val.is_empty()).then(|| val.to_owned());
        }
        "class" => {
            cfg.class = (!val.is_empty()).then(|| val.to_owned());
        }
        "x11-instance-name" => {
            cfg.x11_instance_name = (!val.is_empty()).then(|| val.to_owned());
        }
        "maximize" => {
            cfg.maximize = parse_bool_default(val, false);
        }
        "fullscreen" => {
            cfg.fullscreen = !val.is_empty() && !val.eq_ignore_ascii_case("false");
        }
        "quick-terminal-position" => {
            if !val.is_empty() {
                cfg.quick_terminal_position = val.to_ascii_lowercase();
            }
        }
        "quick-terminal-size" => {
            cfg.quick_terminal_size = val.to_owned();
        }
        "quick-terminal-screen" => {
            if !val.is_empty() {
                cfg.quick_terminal_screen = val.to_ascii_lowercase();
            }
        }
        "quick-terminal-animation-duration" => {
            if let Ok(sec) = val.parse::<f32>()
                && sec.is_finite()
                && sec >= 0.0
            {
                cfg.quick_terminal_animation_duration = sec;
            }
        }
        "quick-terminal-autohide" => {
            cfg.quick_terminal_autohide = parse_bool_default(val, cfg!(target_os = "macos"));
        }
        "quick-terminal-space-behavior" => {
            if !val.is_empty() {
                cfg.quick_terminal_space_behavior = val.to_ascii_lowercase();
            }
        }
        "quick-terminal-keyboard-interactivity" => {
            if !val.is_empty() {
                cfg.quick_terminal_keyboard_interactivity = val.to_ascii_lowercase();
            }
        }
        "macos-titlebar-style" => {
            if !val.is_empty() {
                cfg.macos_titlebar_style = val.to_ascii_lowercase();
            }
        }
        "macos-titlebar-proxy-icon" => {
            if !val.is_empty() {
                cfg.macos_titlebar_proxy_icon = val.to_ascii_lowercase();
            }
        }
        "macos-dock-drop-behavior" => {
            if !val.is_empty() {
                cfg.macos_dock_drop_behavior = val.to_ascii_lowercase();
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
        "macos-hidden" => {
            if !val.is_empty() {
                cfg.macos_hidden = val.to_ascii_lowercase();
            }
        }
        "macos-non-native-fullscreen" => {
            if !val.is_empty() {
                cfg.macos_non_native_fullscreen = val.to_ascii_lowercase();
            }
        }
        "macos-auto-secure-input" => {
            cfg.macos_auto_secure_input = parse_bool_default(val, true);
        }
        "macos-secure-input-indication" => {
            cfg.macos_secure_input_indication = parse_bool_default(val, true);
        }
        "macos-applescript" => {
            cfg.macos_applescript = parse_bool_default(val, true);
        }
        "macos-icon" => {
            if !val.is_empty() {
                cfg.macos_icon = val.to_ascii_lowercase();
            }
        }
        "macos-custom-icon" => {
            cfg.macos_custom_icon = (!val.is_empty()).then(|| val.to_owned());
        }
        "macos-icon-frame" => {
            if !val.is_empty() {
                cfg.macos_icon_frame = val.to_ascii_lowercase();
            }
        }
        "macos-icon-ghost-color" => {
            cfg.macos_icon_ghost_color = RgbColor::from_hex(val);
        }
        "macos-icon-screen-color" => {
            if val.is_empty() {
                cfg.macos_icon_screen_color.clear();
            } else if let Ok(colors) = parse_color_list(val) {
                cfg.macos_icon_screen_color = colors;
            }
        }
        "macos-shortcuts" => {
            if !val.is_empty() {
                cfg.macos_shortcuts = val.to_ascii_lowercase();
            }
        }
        "keybind" => {
            if val.eq_ignore_ascii_case("clear") {
                cfg.keybinds_cleared = true;
                cfg.keybindings.clear();
                cfg.keybind_rules.clear();
            } else if let Some(table) = val.strip_suffix('/')
                && !table.is_empty()
                && !table.contains(['+', '>', '=', ':'])
            {
                cfg.keybind_rules
                    .retain(|r| r.key_table.as_deref() != Some(table));
            } else if let Some(chained) = val.strip_prefix("chain=") {
                if let Some(last) = cfg.keybind_rules.last_mut() {
                    last.chained_actions.push(chained.trim().to_owned());
                }
            } else if let Some(rule) = parse_keybind_rule(val) {
                if rule.key_table.is_none() {
                    if rule.action == "unbind" {
                        cfg.keybindings.remove(&rule.trigger);
                    } else {
                        cfg.keybindings
                            .insert(rule.trigger.clone(), rule.action.clone());
                    }
                }
                cfg.keybind_rules.push(rule);
            }
        }
        "key-remap" => {
            if val.is_empty() {
                cfg.key_remaps.clear();
            } else if let Some((from, to)) = val.split_once('=') {
                let from_norm = from.trim().to_ascii_lowercase();
                let to_norm = to.trim().to_ascii_lowercase();
                cfg.key_remaps.retain(|(f, _)| f != &from_norm);
                cfg.key_remaps.push((from_norm, to_norm));
            }
        }
        "mouse-hide-while-typing" => {
            cfg.mouse_hide_while_typing = parse_bool_default(val, false);
        }
        "mouse-shift-capture" => {
            if !val.is_empty() {
                cfg.mouse_shift_capture = val.to_ascii_lowercase();
            }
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
        "right-click-action" => {
            if !val.is_empty() {
                cfg.right_click_action = val.to_ascii_lowercase();
            }
        }
        "middle-click-action" => {
            if !val.is_empty() {
                cfg.middle_click_action = val.to_ascii_lowercase();
            }
        }
        "click-repeat-interval" => {
            if let Ok(ms) = val.parse::<u32>() {
                cfg.click_repeat_interval = ms;
            }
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
        "clipboard-read" => {
            if !val.is_empty() {
                cfg.clipboard_read = val.to_ascii_lowercase();
            }
        }
        "clipboard-write" => {
            if !val.is_empty() {
                cfg.clipboard_write = val.to_ascii_lowercase();
            }
        }
        "clipboard-write-limit-bytes" => {
            if let Ok(lim) = parse_limit_bytes(val) {
                cfg.clipboard_write_limit_bytes = lim;
            }
        }
        "clipboard-trim-trailing-spaces" => {
            cfg.clipboard_trim_trailing_spaces = parse_bool_default(val, true);
        }
        "clipboard-paste-protection" => {
            cfg.clipboard_paste_protection = parse_bool_default(val, true);
        }
        "clipboard-paste-bracketed-safe" => {
            cfg.clipboard_paste_bracketed_safe = parse_bool_default(val, true);
        }
        "scroll-to-bottom" => {
            for flag in val.split(',').map(|s| s.trim().to_ascii_lowercase()) {
                match flag.as_str() {
                    "true" => {
                        cfg.scroll_to_bottom_on_keystroke = true;
                        cfg.scroll_to_bottom_on_output = true;
                    }
                    "false" => {
                        cfg.scroll_to_bottom_on_keystroke = false;
                        cfg.scroll_to_bottom_on_output = false;
                    }
                    "keystroke" => cfg.scroll_to_bottom_on_keystroke = true,
                    "no-keystroke" => cfg.scroll_to_bottom_on_keystroke = false,
                    "output" => cfg.scroll_to_bottom_on_output = true,
                    "no-output" => cfg.scroll_to_bottom_on_output = false,
                    _ => {}
                }
            }
        }
        "auto-update" => {
            cfg.auto_update = (!val.is_empty()).then(|| val.to_ascii_lowercase());
        }
        "auto-update-channel" => {
            cfg.auto_update_channel = (!val.is_empty()).then(|| val.to_ascii_lowercase());
        }
        _ => {}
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

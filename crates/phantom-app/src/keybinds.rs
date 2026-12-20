use phantom_config::ghostty::{GHOSTTY_DEFAULT_KEYBINDS, apply_ghostty_config_str};
use phantom_config::{Config, KeybindRule};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

/// Runtime keybind matching state supporting Ghostty 1.4.0 default binds, user overrides,
/// multi-key sequences (`a>b`), key tables (including one-shot), and `key-remap`.
#[derive(Clone, Debug, Default)]
pub struct KeybindState {
    effective_rules: Vec<KeybindRule>,
    table_stack: Vec<(String, bool /* one_shot */)>,
    pending_sequence: Vec<String>,
    key_remaps: Vec<(String, String)>,
}

/// Resolution result for a single pressed trigger.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeybindMatch {
    /// Consume the event (partial sequence matched; wait for next key).
    PendingSequence,
    /// Execute the matched rule (and optionally its chained actions).
    Rule(KeybindRule),
    /// No rule matched.
    None,
}

impl KeybindState {
    pub fn rebuild_from_config(&mut self, cfg: &Config) {
        self.effective_rules.clear();
        if !cfg.keybinds_cleared {
            let mut base = Config::default();
            let mut text = String::new();
            for &line in GHOSTTY_DEFAULT_KEYBINDS {
                text.push_str("keybind = ");
                text.push_str(line);
                text.push('\n');
            }
            apply_ghostty_config_str(&text, &mut base);
            self.effective_rules.extend(base.keybind_rules);
        }
        self.effective_rules.extend(cfg.keybind_rules.clone());
        self.key_remaps = cfg.key_remaps.clone();
    }

    pub fn effective_rules(&self) -> &[KeybindRule] {
        &self.effective_rules
    }

    pub fn active_table(&self) -> Option<&str> {
        self.table_stack.last().map(|(name, _)| name.as_str())
    }

    /// Returns the winning top-level `super+...` trigger bound to `ghostty_action`, if any.
    pub fn active_super_trigger_for_action(&self, ghostty_action: &str) -> Option<String> {
        let mut seen = std::collections::HashSet::new();
        for rule in self.effective_rules.iter().rev() {
            if rule.key_table.is_some() || rule.sequence.len() > 1 {
                continue;
            }
            let norm = normalize_trigger_token(&rule.trigger);
            if !seen.insert(norm.clone()) {
                continue;
            }
            if matches!(rule.action.as_str(), "unbind" | "ignore") {
                continue;
            }
            if rule.action == ghostty_action && norm.split('+').any(|p| p == "super") {
                return Some(norm);
            }
        }
        None
    }

    /// Returns true if any top-level single-stroke rule explicitly binds or unbinds `trigger`.
    pub fn is_trigger_bound(&self, trigger: &str) -> bool {
        let target = normalize_trigger_token(trigger);
        self.effective_rules.iter().any(|rule| {
            rule.key_table.is_none()
                && rule.sequence.len() <= 1
                && normalize_trigger_token(&rule.trigger) == target
        })
    }

    /// Returns winning `global:` single-stroke bindings as `(normalized_trigger, action)`.
    pub fn global_bindings(&self) -> Vec<(String, String)> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for rule in self.effective_rules.iter().rev() {
            if !rule.global || rule.key_table.is_some() || rule.sequence.len() > 1 {
                continue;
            }
            let norm = normalize_trigger_token(&rule.trigger);
            if !seen.insert(norm.clone()) {
                continue;
            }
            if matches!(rule.action.as_str(), "unbind" | "ignore") {
                continue;
            }
            out.push((norm, rule.action.clone()));
        }
        out
    }

    /// Builds a map from Ghostty action string to display shortcut label,
    /// respecting user overrides and explicit unbinds/ignores.
    pub fn action_shortcuts_map(
        &self,
        macos_style: bool,
        keybinds_cleared: bool,
    ) -> std::collections::HashMap<String, String> {
        let mut seen_triggers = std::collections::HashSet::new();
        let mut chosen: std::collections::HashMap<String, (bool /* has_super */, String)> =
            std::collections::HashMap::new();

        for rule in self.effective_rules.iter().rev() {
            if rule.key_table.is_some() || rule.sequence.len() > 1 {
                continue;
            }
            let norm = normalize_trigger_token(&rule.trigger);
            if !seen_triggers.insert(norm.clone()) {
                continue;
            }
            if matches!(rule.action.as_str(), "unbind" | "ignore") {
                continue;
            }
            let key_part = split_normalized_trigger(&norm).4;
            if matches!(key_part, "copy" | "paste") {
                continue;
            }
            let has_super = split_normalized_trigger(&norm).3;
            let replace = match chosen.get(&rule.action) {
                None => true,
                Some((existing_super, _)) => macos_style && has_super && !*existing_super,
            };
            if replace {
                chosen.insert(rule.action.clone(), (has_super, norm));
            }
        }

        let mut out: std::collections::HashMap<String, String> = chosen
            .into_iter()
            .map(|(action, (_, norm))| (action, format_shortcut_display(&norm, macos_style)))
            .collect();

        if !keybinds_cleared && !out.contains_key("session_switcher") {
            let default_trigger = if macos_style {
                "shift+super+k"
            } else {
                "ctrl+shift+k"
            };
            if !self.is_trigger_bound(default_trigger) {
                out.insert(
                    "session_switcher".to_owned(),
                    format_shortcut_display(default_trigger, macos_style),
                );
            }
        }
        out
    }

    pub fn activate_table(&mut self, name: &str, one_shot: bool) {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            self.table_stack.push((trimmed.to_owned(), one_shot));
        }
    }

    pub fn deactivate_table(&mut self) {
        let _ = self.table_stack.pop();
    }

    pub fn deactivate_all_tables(&mut self) {
        self.table_stack.clear();
    }

    pub fn end_sequence(&mut self) {
        self.pending_sequence.clear();
    }

    pub fn consume_one_shot_table(&mut self) {
        if let Some((_, true)) = self.table_stack.last() {
            let _ = self.table_stack.pop();
        }
    }

    /// Applies configured `key-remap = from=to` rules to modifiers/trigger strings.
    pub fn apply_remaps(&self, mods: ModifiersState) -> ModifiersState {
        if self.key_remaps.is_empty() {
            return mods;
        }
        let mut out = mods;
        for (from, to) in &self.key_remaps {
            let f = from.trim().to_ascii_lowercase();
            let t = to.trim().to_ascii_lowercase();
            let has_from = match f.as_str() {
                "ctrl" | "control" => mods.control_key(),
                "alt" | "option" | "opt" => mods.alt_key(),
                "shift" => mods.shift_key(),
                "super" | "cmd" | "command" => mods.super_key(),
                _ => false,
            };
            if !has_from {
                continue;
            }
            match f.as_str() {
                "ctrl" | "control" => out.remove(ModifiersState::CONTROL),
                "alt" | "option" | "opt" => out.remove(ModifiersState::ALT),
                "shift" => out.remove(ModifiersState::SHIFT),
                "super" | "cmd" | "command" => out.remove(ModifiersState::SUPER),
                _ => {}
            }
            match t.as_str() {
                "ctrl" | "control" => out.insert(ModifiersState::CONTROL),
                "alt" | "option" | "opt" => out.insert(ModifiersState::ALT),
                "shift" => out.insert(ModifiersState::SHIFT),
                "super" | "cmd" | "command" => out.insert(ModifiersState::SUPER),
                _ => {}
            }
        }
        out
    }

    /// Matches a pressed trigger against the active key table and sequence buffer.
    pub fn match_trigger(&mut self, trigger: &str) -> KeybindMatch {
        self.match_trigger_candidates(&[trigger.to_owned()])
    }

    /// Matches the first matching candidate trigger (e.g. logical key, then key without modifiers).
    pub fn match_trigger_candidates(&mut self, candidates: &[String]) -> KeybindMatch {
        if candidates.is_empty() {
            return KeybindMatch::None;
        }
        let active_tbl = self.active_table().map(str::to_owned);
        for trigger in candidates {
            let mut candidate = self.pending_sequence.clone();
            candidate.push(trigger.to_owned());
            match self.lookup_sequence(&candidate, active_tbl.as_deref()) {
                Lookup::Exact(rule) => {
                    self.pending_sequence.clear();
                    self.consume_one_shot_table();
                    return KeybindMatch::Rule(rule);
                }
                Lookup::Prefix => {
                    self.pending_sequence = candidate;
                    return KeybindMatch::PendingSequence;
                }
                Lookup::None => {}
            }
        }

        if !self.pending_sequence.is_empty() {
            self.pending_sequence.clear();
            for trigger in candidates {
                let single = [trigger.to_owned()];
                match self.lookup_sequence(&single, active_tbl.as_deref()) {
                    Lookup::Exact(rule) => {
                        self.consume_one_shot_table();
                        return KeybindMatch::Rule(rule);
                    }
                    Lookup::Prefix => {
                        self.pending_sequence.push(trigger.to_owned());
                        return KeybindMatch::PendingSequence;
                    }
                    Lookup::None => {}
                }
            }
        }
        KeybindMatch::None
    }

    fn lookup_sequence(&self, seq: &[String], active_table: Option<&str>) -> Lookup {
        let mut exact: Option<KeybindRule> = None;
        let mut has_prefix = false;

        for rule in self.effective_rules.iter().rev() {
            if rule.key_table.as_deref() != active_table {
                continue;
            }
            if rule.sequence.is_empty() {
                if seq.len() == 1 && triggers_equal(&rule.trigger, &seq[0]) && exact.is_none() {
                    exact = Some(rule.clone());
                }
            } else if rule.sequence.len() == seq.len()
                && rule
                    .sequence
                    .iter()
                    .zip(seq.iter())
                    .all(|(a, b)| triggers_equal(a, b))
            {
                if exact.is_none() {
                    exact = Some(rule.clone());
                }
            } else if rule.sequence.len() > seq.len()
                && rule
                    .sequence
                    .iter()
                    .take(seq.len())
                    .zip(seq.iter())
                    .all(|(a, b)| triggers_equal(a, b))
            {
                has_prefix = true;
            }
        }

        if let Some(rule) = exact {
            // If unbind/ignore explicitly clears a sequence, honor it immediately.
            Lookup::Exact(rule)
        } else if has_prefix {
            Lookup::Prefix
        } else {
            Lookup::None
        }
    }
}

enum Lookup {
    Exact(KeybindRule),
    Prefix,
    None,
}

/// Normalizes Ghostty trigger aliases (e.g. `arrow_left` vs `left`, `digit_1` vs `1`, `cmd` vs `super`,
/// and `physical:key_a` -> `physical:a`).
pub fn normalize_trigger_token(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    let (mut is_physical, lower) = if let Some(rest) = trimmed.strip_prefix("physical:") {
        (true, rest)
    } else {
        (false, trimmed.as_str())
    };
    let mut parts: Vec<&str> = Vec::new();
    let mut rest = lower;
    loop {
        if rest == "+" {
            parts.push("+");
            break;
        }
        if let Some(idx) = rest.find('+') {
            let head = &rest[..idx];
            if head.is_empty() {
                parts.push("+");
                break;
            }
            parts.push(match head {
                "cmd" | "command" => "super",
                "opt" | "option" => "alt",
                "control" => "ctrl",
                other => other,
            });
            rest = &rest[idx + 1..];
        } else {
            if let Some(stripped) = rest.strip_prefix("physical:") {
                is_physical = true;
                rest = stripped;
            }
            let key = match rest {
                "arrow_left" => "left",
                "arrow_right" => "right",
                "arrow_up" => "up",
                "arrow_down" => "down",
                "return" => "enter",
                "esc" => "escape",
                "digit_0" => "0",
                "digit_1" => "1",
                "digit_2" => "2",
                "digit_3" => "3",
                "digit_4" => "4",
                "digit_5" => "5",
                "digit_6" => "6",
                "digit_7" => "7",
                "digit_8" => "8",
                "digit_9" => "9",
                "backquote" | "grave" | "`" => "grave_accent",
                "plus" => "+",
                "equal" => "=",
                "minus" => "-",
                "comma" => ",",
                "period" => ".",
                "slash" => "/",
                "backslash" => "\\",
                "bracket_left" => "[",
                "bracket_right" => "]",
                "key_a" => "a",
                "key_b" => "b",
                "key_c" => "c",
                "key_d" => "d",
                "key_e" => "e",
                "key_f" => "f",
                "key_g" => "g",
                "key_h" => "h",
                "key_i" => "i",
                "key_j" => "j",
                "key_k" => "k",
                "key_l" => "l",
                "key_m" => "m",
                "key_n" => "n",
                "key_o" => "o",
                "key_p" => "p",
                "key_q" => "q",
                "key_r" => "r",
                "key_s" => "s",
                "key_t" => "t",
                "key_u" => "u",
                "key_v" => "v",
                "key_w" => "w",
                "key_x" => "x",
                "key_y" => "y",
                "key_z" => "z",
                other => other,
            };
            parts.push(key);
            break;
        }
    }
    let key = parts.pop().unwrap_or_default();
    parts.sort_unstable();
    parts.dedup();
    let core = if parts.is_empty() {
        key.to_owned()
    } else {
        format!("{}+{key}", parts.join("+"))
    };
    if is_physical {
        format!("physical:{core}")
    } else {
        core
    }
}

/// Maps a winit `PhysicalKey` to Ghostty's normalized key name for `physical:` triggers
/// and KeymapDarwin-style fallback matching.
pub fn physical_key_to_ghostty_name(physical: PhysicalKey) -> Option<&'static str> {
    let PhysicalKey::Code(code) = physical else {
        return None;
    };
    Some(match code {
        KeyCode::KeyA => "a",
        KeyCode::KeyB => "b",
        KeyCode::KeyC => "c",
        KeyCode::KeyD => "d",
        KeyCode::KeyE => "e",
        KeyCode::KeyF => "f",
        KeyCode::KeyG => "g",
        KeyCode::KeyH => "h",
        KeyCode::KeyI => "i",
        KeyCode::KeyJ => "j",
        KeyCode::KeyK => "k",
        KeyCode::KeyL => "l",
        KeyCode::KeyM => "m",
        KeyCode::KeyN => "n",
        KeyCode::KeyO => "o",
        KeyCode::KeyP => "p",
        KeyCode::KeyQ => "q",
        KeyCode::KeyR => "r",
        KeyCode::KeyS => "s",
        KeyCode::KeyT => "t",
        KeyCode::KeyU => "u",
        KeyCode::KeyV => "v",
        KeyCode::KeyW => "w",
        KeyCode::KeyX => "x",
        KeyCode::KeyY => "y",
        KeyCode::KeyZ => "z",
        KeyCode::Digit0 => "0",
        KeyCode::Digit1 => "1",
        KeyCode::Digit2 => "2",
        KeyCode::Digit3 => "3",
        KeyCode::Digit4 => "4",
        KeyCode::Digit5 => "5",
        KeyCode::Digit6 => "6",
        KeyCode::Digit7 => "7",
        KeyCode::Digit8 => "8",
        KeyCode::Digit9 => "9",
        KeyCode::Backquote => "grave_accent",
        KeyCode::Minus => "-",
        KeyCode::Equal => "=",
        KeyCode::BracketLeft => "[",
        KeyCode::BracketRight => "]",
        KeyCode::Backslash => "\\",
        KeyCode::Semicolon => ";",
        KeyCode::Quote => "'",
        KeyCode::Comma => ",",
        KeyCode::Period => ".",
        KeyCode::Slash => "/",
        KeyCode::Enter => "enter",
        KeyCode::Tab => "tab",
        KeyCode::Backspace => "backspace",
        KeyCode::Escape => "escape",
        KeyCode::Space => "space",
        KeyCode::ArrowUp => "up",
        KeyCode::ArrowDown => "down",
        KeyCode::ArrowLeft => "left",
        KeyCode::ArrowRight => "right",
        KeyCode::Home => "home",
        KeyCode::End => "end",
        KeyCode::PageUp => "page_up",
        KeyCode::PageDown => "page_down",
        KeyCode::Delete => "delete",
        KeyCode::Insert => "insert",
        KeyCode::F1 => "f1",
        KeyCode::F2 => "f2",
        KeyCode::F3 => "f3",
        KeyCode::F4 => "f4",
        KeyCode::F5 => "f5",
        KeyCode::F6 => "f6",
        KeyCode::F7 => "f7",
        KeyCode::F8 => "f8",
        KeyCode::F9 => "f9",
        KeyCode::F10 => "f10",
        KeyCode::F11 => "f11",
        KeyCode::F12 => "f12",
        _ => return None,
    })
}

/// Formats a `physical:` trigger string for a modifier state and physical key.
pub fn format_physical_trigger(mods: ModifiersState, physical: PhysicalKey) -> Option<String> {
    let key_name = physical_key_to_ghostty_name(physical)?;
    let mut out = String::from("physical:");
    if mods.control_key() {
        out.push_str("ctrl+");
    }
    if mods.alt_key() {
        out.push_str("alt+");
    }
    if mods.shift_key() {
        out.push_str("shift+");
    }
    if mods.super_key() {
        out.push_str("super+");
    }
    out.push_str(key_name);
    Some(out)
}

pub fn triggers_equal(a: &str, b: &str) -> bool {
    normalize_trigger_token(a) == normalize_trigger_token(b)
}

fn split_normalized_trigger(normalized: &str) -> (bool, bool, bool, bool, &str) {
    let (mut ctrl, mut alt, mut shift, mut super_k) = (false, false, false, false);
    let mut rest = normalized;
    let key = loop {
        if rest == "+" {
            break "+";
        }
        if let Some(idx) = rest.find('+') {
            let head = &rest[..idx];
            if head.is_empty() {
                break "+";
            }
            match head {
                "ctrl" => ctrl = true,
                "alt" => alt = true,
                "shift" => shift = true,
                "super" => super_k = true,
                _ => {}
            }
            rest = &rest[idx + 1..];
        } else {
            break rest;
        }
    };
    (ctrl, alt, shift, super_k, key)
}

/// Formats a normalized trigger using Apple HIG symbols on macOS (`⌃⌥⇧⌘K`)
/// or `Ctrl+Shift+P` style elsewhere.
pub fn format_shortcut_display(normalized_trigger: &str, macos_style: bool) -> String {
    let (ctrl, alt, shift, super_k, key_part) = split_normalized_trigger(normalized_trigger);
    let mut out = String::new();
    if macos_style {
        if ctrl {
            out.push('⌃');
        }
        if alt {
            out.push('⌥');
        }
        if shift {
            out.push('⇧');
        }
        if super_k {
            out.push('⌘');
        }
        match key_part {
            "up" => out.push('↑'),
            "down" => out.push('↓'),
            "left" => out.push('←'),
            "right" => out.push('→'),
            "enter" => out.push('↩'),
            "backspace" => out.push('⌫'),
            "delete" => out.push('⌦'),
            "tab" => out.push('⇥'),
            "escape" => out.push('⎋'),
            "space" => out.push_str("Space"),
            "page_up" => out.push('⇞'),
            "page_down" => out.push('⇟'),
            "home" => out.push('↖'),
            "end" => out.push('↘'),
            s if s.starts_with('f') && s[1..].parse::<u8>().is_ok() => {
                out.push_str(&s.to_ascii_uppercase());
            }
            s if s.len() == 1 && s.is_ascii() => out.push_str(&s.to_ascii_uppercase()),
            s => out.push_str(s),
        }
    } else {
        let mut parts = Vec::new();
        if ctrl {
            parts.push("Ctrl".to_owned());
        }
        if alt {
            parts.push("Alt".to_owned());
        }
        if shift {
            parts.push("Shift".to_owned());
        }
        if super_k {
            parts.push("Super".to_owned());
        }
        let key_lbl = match key_part {
            "up" => "Up".to_owned(),
            "down" => "Down".to_owned(),
            "left" => "Left".to_owned(),
            "right" => "Right".to_owned(),
            "enter" => "Enter".to_owned(),
            "backspace" => "Backspace".to_owned(),
            "delete" => "Delete".to_owned(),
            "tab" => "Tab".to_owned(),
            "escape" => "Esc".to_owned(),
            "space" => "Space".to_owned(),
            "page_up" => "PgUp".to_owned(),
            "page_down" => "PgDn".to_owned(),
            "home" => "Home".to_owned(),
            "end" => "End".to_owned(),
            s if s.starts_with('f') && s[1..].parse::<u8>().is_ok() => s.to_ascii_uppercase(),
            s if s.len() == 1 && s.is_ascii() => s.to_ascii_uppercase(),
            s => s.to_owned(),
        };
        parts.push(key_lbl);
        out = parts.join("+");
    }
    out
}

pub fn format_ghostty_trigger(mods: ModifiersState, key: &Key) -> Option<String> {
    let key_name = match key {
        Key::Named(n) => match n {
            NamedKey::Enter => "enter".into(),
            NamedKey::Tab => "tab".into(),
            NamedKey::Backspace => "backspace".into(),
            NamedKey::Escape => "escape".into(),
            NamedKey::Space => "space".into(),
            NamedKey::ArrowUp => "up".into(),
            NamedKey::ArrowDown => "down".into(),
            NamedKey::ArrowLeft => "left".into(),
            NamedKey::ArrowRight => "right".into(),
            NamedKey::Home => "home".into(),
            NamedKey::End => "end".into(),
            NamedKey::PageUp => "page_up".into(),
            NamedKey::PageDown => "page_down".into(),
            NamedKey::Delete => "delete".into(),
            NamedKey::Insert => "insert".into(),
            NamedKey::Copy => "copy".into(),
            NamedKey::Paste => "paste".into(),
            NamedKey::F1 => "f1".into(),
            NamedKey::F2 => "f2".into(),
            NamedKey::F3 => "f3".into(),
            NamedKey::F4 => "f4".into(),
            NamedKey::F5 => "f5".into(),
            NamedKey::F6 => "f6".into(),
            NamedKey::F7 => "f7".into(),
            NamedKey::F8 => "f8".into(),
            NamedKey::F9 => "f9".into(),
            NamedKey::F10 => "f10".into(),
            NamedKey::F11 => "f11".into(),
            NamedKey::F12 => "f12".into(),
            _ => return None,
        },
        Key::Character(s) => s.to_ascii_lowercase(),
        _ => return None,
    };
    let mut out = String::new();
    if mods.control_key() {
        out.push_str("ctrl+");
    }
    if mods.alt_key() {
        out.push_str("alt+");
    }
    if mods.shift_key() {
        out.push_str("shift+");
    }
    if mods.super_key() {
        out.push_str("super+");
    }
    out.push_str(&key_name);
    Some(out)
}

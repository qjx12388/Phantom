use phantom_config::ghostty::{GHOSTTY_DEFAULT_KEYBINDS, apply_ghostty_config_str};
use phantom_config::{Config, KeybindRule};
use winit::keyboard::{Key, ModifiersState, NamedKey};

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
        let active_tbl = self.active_table().map(str::to_owned);
        let mut candidate = self.pending_sequence.clone();
        candidate.push(trigger.to_owned());

        let result = self.lookup_sequence(&candidate, active_tbl.as_deref());
        match result {
            Lookup::Exact(rule) => {
                self.pending_sequence.clear();
                self.consume_one_shot_table();
                KeybindMatch::Rule(rule)
            }
            Lookup::Prefix => {
                self.pending_sequence = candidate;
                KeybindMatch::PendingSequence
            }
            Lookup::None => {
                if !self.pending_sequence.is_empty() {
                    self.pending_sequence.clear();
                    // Retry starting fresh with this single trigger.
                    let single = [trigger.to_owned()];
                    match self.lookup_sequence(&single, active_tbl.as_deref()) {
                        Lookup::Exact(rule) => {
                            self.consume_one_shot_table();
                            KeybindMatch::Rule(rule)
                        }
                        Lookup::Prefix => {
                            self.pending_sequence.push(trigger.to_owned());
                            KeybindMatch::PendingSequence
                        }
                        Lookup::None => KeybindMatch::None,
                    }
                } else {
                    KeybindMatch::None
                }
            }
        }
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

/// Normalizes Ghostty trigger aliases (e.g. `arrow_left` vs `left`, `digit_1` vs `1`, `cmd` vs `super`).
pub fn normalize_trigger_token(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    let mut parts: Vec<&str> = Vec::new();
    let mut rest = lower.as_str();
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
                "plus" => "+",
                "equal" => "=",
                "minus" => "-",
                "comma" => ",",
                "period" => ".",
                "slash" => "/",
                "backslash" => "\\",
                "bracket_left" => "[",
                "bracket_right" => "]",
                other => other,
            };
            parts.push(key);
            break;
        }
    }
    let key = parts.pop().unwrap_or_default();
    parts.sort_unstable();
    parts.dedup();
    if parts.is_empty() {
        key.to_owned()
    } else {
        format!("{}+{key}", parts.join("+"))
    }
}

pub fn triggers_equal(a: &str, b: &str) -> bool {
    normalize_trigger_token(a) == normalize_trigger_token(b)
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

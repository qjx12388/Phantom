use std::collections::{HashMap, VecDeque};

use bitflags::bitflags;
use serde::{Deserialize, Serialize};

use crate::page::SemanticZone;
use crate::terminal::MouseTrackingMode;
use crate::zlib::decompress_zlib;

pub const DEFAULT_KITTY_IMAGE_STORAGE_LIMIT: usize = 320_000_000;

bitflags! {
    /// Progressive enhancement flags defined by the Kitty Keyboard Protocol.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub struct KittyKeyboardFlags: u8 {
        const DISAMBIGUATE      = 1 << 0;
        const REPORT_EVENTS     = 1 << 1;
        const REPORT_ALTERNATES = 1 << 2;
        const REPORT_ALL_KEYS   = 1 << 3;
        const REPORT_TEXT       = 1 << 4;
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct KittyKeyboardStack {
    stack: Vec<KittyKeyboardFlags>,
}

impl KittyKeyboardStack {
    pub fn current(&self) -> KittyKeyboardFlags {
        self.stack.last().copied().unwrap_or_default()
    }

    pub fn push(&mut self, flags: KittyKeyboardFlags) {
        if self.stack.len() >= 16 {
            self.stack.remove(0);
        }
        self.stack.push(flags);
    }

    pub fn pop(&mut self, count: usize) {
        let count = count.max(1);
        for _ in 0..count {
            if self.stack.pop().is_none() {
                break;
            }
        }
    }

    pub fn set(&mut self, flags: KittyKeyboardFlags, mode: u16) {
        let cur = self.current();
        let next = match mode {
            1 => flags,
            2 => cur | flags,
            3 => cur & !flags,
            _ => flags,
        };
        if let Some(last) = self.stack.last_mut() {
            *last = next;
        } else {
            self.stack.push(next);
        }
    }
}

bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct KeyMods: u8 {
        const SHIFT = 1 << 0;
        const ALT   = 1 << 1;
        const CTRL  = 1 << 2;
        const SUPER = 1 << 3;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyEventKind {
    Press,
    Repeat,
    Release,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TermKey {
    Char(char),
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Right,
    Left,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    F(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButtonKind {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
    WheelLeft,
    WheelRight,
    None,
}

/// Encodes a mouse event for X10/Normal (`1000`), ButtonEvent (`1002`), AnyEvent (`1003`),
/// and optional SGR (`1006`) wire format. `col` and `row` are 0-based cell coordinates.
#[allow(clippy::too_many_arguments)]
pub fn encode_mouse_event(
    button: MouseButtonKind,
    col: u16,
    row: u16,
    pressed: bool,
    motion: bool,
    mods: KeyMods,
    mode: MouseTrackingMode,
    sgr: bool,
) -> Option<Vec<u8>> {
    let is_wheel = matches!(
        button,
        MouseButtonKind::WheelUp
            | MouseButtonKind::WheelDown
            | MouseButtonKind::WheelLeft
            | MouseButtonKind::WheelRight
    );

    match mode {
        MouseTrackingMode::None => return None,
        MouseTrackingMode::X10 => {
            if motion || button == MouseButtonKind::None {
                return None;
            }
        }
        MouseTrackingMode::ButtonEvent => {
            if motion && button == MouseButtonKind::None {
                return None;
            }
            if !motion && button == MouseButtonKind::None {
                return None;
            }
        }
        MouseTrackingMode::AnyEvent => {
            if !motion && button == MouseButtonKind::None {
                return None;
            }
        }
    }

    if is_wheel && !pressed {
        return None;
    }

    let base_btn: u8 = match button {
        MouseButtonKind::Left => 0,
        MouseButtonKind::Middle => 1,
        MouseButtonKind::Right => 2,
        MouseButtonKind::None => 3,
        MouseButtonKind::WheelUp => 64,
        MouseButtonKind::WheelDown => 65,
        MouseButtonKind::WheelLeft => 66,
        MouseButtonKind::WheelRight => 67,
    };

    let mut mod_bits: u8 = 0;
    if mods.contains(KeyMods::SHIFT) {
        mod_bits |= 4;
    }
    if mods.contains(KeyMods::ALT) {
        mod_bits |= 8;
    }
    if mods.contains(KeyMods::CTRL) {
        mod_bits |= 16;
    }

    let motion_bit: u8 = if motion { 32 } else { 0 };
    let cb = base_btn | mod_bits | motion_bit;

    if sgr {
        let cx = col.saturating_add(1);
        let cy = row.saturating_add(1);
        let suffix = if pressed || motion { 'M' } else { 'm' };
        Some(format!("\x1b[<{cb};{cx};{cy}{suffix}").into_bytes())
    } else {
        let legacy_cb = if !pressed && !motion && !is_wheel {
            3 | mod_bits
        } else {
            cb
        };
        let cx = col.saturating_add(1).min(223) as u8;
        let cy = row.saturating_add(1).min(223) as u8;
        Some(vec![
            0x1B,
            b'[',
            b'M',
            legacy_cb.saturating_add(32),
            cx.saturating_add(32),
            cy.saturating_add(32),
        ])
    }
}

/// Encodes a key event using Kitty keyboard protocol (when active) or standard xterm/VT sequences.
pub fn encode_key_event(
    key: TermKey,
    mods: KeyMods,
    kind: KeyEventKind,
    kitty_flags: KittyKeyboardFlags,
    app_cursor_keys: bool,
) -> Option<Vec<u8>> {
    encode_key_event_full(
        key,
        mods,
        kind,
        kitty_flags,
        app_cursor_keys,
        None,
        None,
        None,
    )
}

/// Encodes a key event with full Kitty Keyboard Protocol support including
/// `REPORT_ALTERNATES` (shifted/base-layout keys) and `REPORT_TEXT` (associated text).
#[allow(clippy::too_many_arguments)]
pub fn encode_key_event_full(
    key: TermKey,
    mods: KeyMods,
    kind: KeyEventKind,
    kitty_flags: KittyKeyboardFlags,
    app_cursor_keys: bool,
    shifted_key: Option<char>,
    base_layout_key: Option<char>,
    text: Option<&str>,
) -> Option<Vec<u8>> {
    if kind == KeyEventKind::Release && !kitty_flags.contains(KittyKeyboardFlags::REPORT_EVENTS) {
        return None;
    }

    let mod_param = 1 + mods.bits();
    let use_kitty_events =
        kitty_flags.contains(KittyKeyboardFlags::REPORT_EVENTS) && kind != KeyEventKind::Press;
    let report_alternates = kitty_flags.contains(KittyKeyboardFlags::REPORT_ALTERNATES);
    let report_text = kitty_flags.contains(KittyKeyboardFlags::REPORT_TEXT)
        && kind != KeyEventKind::Release;
    let printable_text: Option<&str> = if report_text {
        text.filter(|t| !t.is_empty() && t.chars().all(|c| (c as u32) >= 32 && c != '\x7f'))
    } else {
        None
    };

    if (kitty_flags.contains(KittyKeyboardFlags::DISAMBIGUATE)
        || kitty_flags.contains(KittyKeyboardFlags::REPORT_ALL_KEYS)
        || report_alternates
        || report_text
        || use_kitty_events)
        && let Some(code) = kitty_codepoint(key)
    {
        let base_char = match key {
            TermKey::Char(c) => Some(c.to_lowercase().next().unwrap_or(c)),
            _ => None,
        };
        let alt_shifted = if report_alternates {
            shifted_key.filter(|&s| Some(s) != base_char && (s as u32) != code)
        } else {
            None
        };
        let alt_base = if report_alternates {
            base_layout_key.filter(|&b| Some(b) != base_char && (b as u32) != code)
        } else {
            None
        };
        let has_alt = alt_shifted.is_some() || alt_base.is_some();
        let needs_csi_u = kitty_flags.contains(KittyKeyboardFlags::REPORT_ALL_KEYS)
            || use_kitty_events
            || (kitty_flags.contains(KittyKeyboardFlags::DISAMBIGUATE)
                && (!mods.is_empty() || matches!(key, TermKey::Escape)))
            || (has_alt && (!mods.is_empty() || kitty_flags.contains(KittyKeyboardFlags::REPORT_ALL_KEYS)))
            || (printable_text.is_some()
                && (!mods.is_empty() || kitty_flags.contains(KittyKeyboardFlags::REPORT_ALL_KEYS)));

        if needs_csi_u
            && !matches!(
                key,
                TermKey::Up
                    | TermKey::Down
                    | TermKey::Left
                    | TermKey::Right
                    | TermKey::Home
                    | TermKey::End
            )
        {
            let mut out = format!("\x1b[{code}");
            if let Some(s) = alt_shifted {
                out.push(':');
                out.push_str(&(s as u32).to_string());
                if let Some(b) = alt_base {
                    out.push(':');
                    out.push_str(&(b as u32).to_string());
                }
            } else if let Some(b) = alt_base {
                out.push_str("::");
                out.push_str(&(b as u32).to_string());
            }

            if mod_param > 1 || use_kitty_events || printable_text.is_some() {
                out.push(';');
                out.push_str(&mod_param.to_string());
                if use_kitty_events {
                    let ev = match kind {
                        KeyEventKind::Press => 1,
                        KeyEventKind::Repeat => 2,
                        KeyEventKind::Release => 3,
                    };
                    out.push(':');
                    out.push_str(&ev.to_string());
                }
            }
            if let Some(txt) = printable_text {
                out.push(';');
                for (i, ch) in txt.chars().enumerate() {
                    if i > 0 {
                        out.push(':');
                    }
                    out.push_str(&(ch as u32).to_string());
                }
            }
            out.push('u');
            return Some(out.into_bytes());
        }
    }

    if kind == KeyEventKind::Release && !use_kitty_events {
        return None;
    }

    let ev_num = match kind {
        KeyEventKind::Press => 1,
        KeyEventKind::Repeat => 2,
        KeyEventKind::Release => 3,
    };

    let mut buf = Vec::with_capacity(8);
    match key {
        TermKey::Enter => {
            if mods.contains(KeyMods::ALT) {
                buf.push(0x1b);
            }
            buf.push(b'\r');
        }
        TermKey::Tab => {
            if mods.contains(KeyMods::SHIFT) {
                buf.extend_from_slice(b"\x1b[Z");
            } else {
                if mods.contains(KeyMods::ALT) {
                    buf.push(0x1b);
                }
                buf.push(b'\t');
            }
        }
        TermKey::Backspace => {
            if mods.contains(KeyMods::ALT) {
                buf.push(0x1b);
            }
            buf.push(if mods.contains(KeyMods::CTRL) {
                0x08
            } else {
                0x7f
            });
        }
        TermKey::Escape => buf.push(0x1b),
        TermKey::Up
        | TermKey::Down
        | TermKey::Right
        | TermKey::Left
        | TermKey::Home
        | TermKey::End => {
            let suffix = match key {
                TermKey::Up => 'A',
                TermKey::Down => 'B',
                TermKey::Right => 'C',
                TermKey::Left => 'D',
                TermKey::Home => 'H',
                TermKey::End => 'F',
                _ => unreachable!(),
            };
            if mod_param == 1 && !use_kitty_events {
                let prefix = if app_cursor_keys { b"\x1bO" } else { b"\x1b[" };
                buf.extend_from_slice(prefix);
                buf.push(suffix as u8);
            } else if use_kitty_events {
                buf.extend_from_slice(format!("\x1b[1;{mod_param}:{ev_num}{suffix}").as_bytes());
            } else {
                buf.extend_from_slice(format!("\x1b[1;{mod_param}{suffix}").as_bytes());
            }
        }
        TermKey::Insert => push_tilde_ev(&mut buf, 2, mod_param, use_kitty_events.then_some(ev_num)),
        TermKey::Delete => push_tilde_ev(&mut buf, 3, mod_param, use_kitty_events.then_some(ev_num)),
        TermKey::PageUp => push_tilde_ev(&mut buf, 5, mod_param, use_kitty_events.then_some(ev_num)),
        TermKey::PageDown => {
            push_tilde_ev(&mut buf, 6, mod_param, use_kitty_events.then_some(ev_num))
        }
        TermKey::F(n) => match n {
            1..=4 => {
                let ch = (b'P' + (n - 1)) as char;
                if mod_param == 1 && !use_kitty_events {
                    buf.extend_from_slice(format!("\x1bO{ch}").as_bytes());
                } else if use_kitty_events {
                    buf.extend_from_slice(format!("\x1b[1;{mod_param}:{ev_num}{ch}").as_bytes());
                } else {
                    buf.extend_from_slice(format!("\x1b[1;{mod_param}{ch}").as_bytes());
                }
            }
            5 => push_tilde_ev(&mut buf, 15, mod_param, use_kitty_events.then_some(ev_num)),
            6 => push_tilde_ev(&mut buf, 17, mod_param, use_kitty_events.then_some(ev_num)),
            7 => push_tilde_ev(&mut buf, 18, mod_param, use_kitty_events.then_some(ev_num)),
            8 => push_tilde_ev(&mut buf, 19, mod_param, use_kitty_events.then_some(ev_num)),
            9 => push_tilde_ev(&mut buf, 20, mod_param, use_kitty_events.then_some(ev_num)),
            10 => push_tilde_ev(&mut buf, 21, mod_param, use_kitty_events.then_some(ev_num)),
            11 => push_tilde_ev(&mut buf, 23, mod_param, use_kitty_events.then_some(ev_num)),
            12 => push_tilde_ev(&mut buf, 24, mod_param, use_kitty_events.then_some(ev_num)),
            _ => return None,
        },
        TermKey::Char(ch) => {
            if mods.contains(KeyMods::CTRL) {
                let lower = ch.to_ascii_lowercase();
                let ctrl_byte = match lower {
                    'a'..='z' => Some((lower as u8) - b'a' + 1),
                    '@' | ' ' => Some(0),
                    '[' => Some(27),
                    '\\' => Some(28),
                    ']' => Some(29),
                    '^' => Some(30),
                    '_' => Some(31),
                    _ => None,
                };
                let b = ctrl_byte?;
                if mods.contains(KeyMods::ALT) {
                    buf.push(0x1b);
                }
                buf.push(b);
            } else {
                if mods.contains(KeyMods::ALT) {
                    buf.push(0x1b);
                }
                let mut tmp = [0u8; 4];
                buf.extend_from_slice(ch.encode_utf8(&mut tmp).as_bytes());
            }
        }
    }
    Some(buf)
}

fn push_tilde_ev(buf: &mut Vec<u8>, code: u8, mod_param: u8, ev: Option<u8>) {
    if let Some(ev_num) = ev {
        buf.extend_from_slice(format!("\x1b[{code};{mod_param}:{ev_num}~").as_bytes());
    } else if mod_param == 1 {
        buf.extend_from_slice(format!("\x1b[{code}~").as_bytes());
    } else {
        buf.extend_from_slice(format!("\x1b[{code};{mod_param}~").as_bytes());
    }
}

fn kitty_codepoint(key: TermKey) -> Option<u32> {
    match key {
        TermKey::Char(c) => {
            let lower = c.to_lowercase().next().unwrap_or(c);
            Some(lower as u32)
        }
        TermKey::Enter => Some(13),
        TermKey::Tab => Some(9),
        TermKey::Backspace => Some(127),
        TermKey::Escape => Some(27),
        TermKey::Insert => Some(57348),
        TermKey::Delete => Some(57349),
        TermKey::PageUp => Some(57354),
        TermKey::PageDown => Some(57355),
        _ => None,
    }
}

/// Semantic command block recorded via OSC 133 shell integration markers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptBlock {
    pub id: u64,
    pub prompt_row: usize,
    pub command_row: Option<usize>,
    pub output_start_row: Option<usize>,
    pub end_row: Option<usize>,
    pub exit_code: Option<i32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PromptBlockIndex {
    blocks: Vec<PromptBlock>,
    next_id: u64,
    current_zone: SemanticZone,
    #[serde(default)]
    seen_osc133: bool,
}

impl PromptBlockIndex {
    pub fn new() -> Self {
        Self {
            blocks: Vec::new(),
            next_id: 1,
            current_zone: SemanticZone::None,
            seen_osc133: false,
        }
    }

    pub fn current_zone(&self) -> SemanticZone {
        self.current_zone
    }

    pub fn has_seen_osc133(&self) -> bool {
        self.seen_osc133
    }

    pub fn blocks(&self) -> &[PromptBlock] {
        &self.blocks
    }

    pub fn handle_osc133(&mut self, payload: &str, abs_row: usize) {
        self.seen_osc133 = true;
        let mut parts = payload.split(';');
        let marker = parts.next().unwrap_or("");
        match marker {
            "A" => {
                if let Some(last) = self.blocks.last()
                    && last.prompt_row == abs_row
                    && last.output_start_row.is_none()
                    && last.end_row.is_none()
                {
                    self.current_zone = SemanticZone::Prompt;
                    return;
                }
                if let Some(last) = self.blocks.last_mut()
                    && last.end_row.is_none()
                {
                    last.end_row = Some(abs_row.saturating_sub(1));
                }
                let id = self.next_id;
                self.next_id += 1;
                self.blocks.push(PromptBlock {
                    id,
                    prompt_row: abs_row,
                    command_row: None,
                    output_start_row: None,
                    end_row: None,
                    exit_code: None,
                });
                if self.blocks.len() > 4096 {
                    self.blocks.drain(..512);
                }
                self.current_zone = SemanticZone::Prompt;
            }
            "P" => {
                let kind = parts
                    .find_map(|p| p.strip_prefix("k="))
                    .unwrap_or("i");
                self.current_zone = SemanticZone::Prompt;
                if kind == "i"
                    && self
                        .blocks
                        .last()
                        .is_none_or(|b| b.output_start_row.is_some() || b.end_row.is_some())
                {
                    if let Some(last) = self.blocks.last_mut()
                        && last.end_row.is_none()
                    {
                        last.end_row = Some(abs_row.saturating_sub(1));
                    }
                    let id = self.next_id;
                    self.next_id += 1;
                    self.blocks.push(PromptBlock {
                        id,
                        prompt_row: abs_row,
                        command_row: None,
                        output_start_row: None,
                        end_row: None,
                        exit_code: None,
                    });
                    if self.blocks.len() > 4096 {
                        self.blocks.drain(..512);
                    }
                }
            }
            "B" => {
                if let Some(last) = self.blocks.last_mut() {
                    last.command_row = Some(abs_row);
                }
                self.current_zone = SemanticZone::Input;
            }
            "C" => {
                if let Some(last) = self.blocks.last_mut() {
                    last.output_start_row = Some(abs_row);
                }
                self.current_zone = SemanticZone::Output;
            }
            "D" => {
                let exit = parts.next().and_then(|s| s.parse::<i32>().ok());
                if let Some(last) = self.blocks.last_mut() {
                    last.end_row = Some(abs_row);
                    last.exit_code = exit;
                }
                self.current_zone = SemanticZone::None;
            }
            _ => {}
        }
    }

    pub fn jump_prev_prompt(&self, from_row: usize) -> Option<usize> {
        self.blocks
            .iter()
            .rev()
            .find(|b| b.prompt_row < from_row)
            .map(|b| b.prompt_row)
    }

    pub fn jump_next_prompt(&self, from_row: usize) -> Option<usize> {
        self.blocks
            .iter()
            .find(|b| b.prompt_row > from_row)
            .map(|b| b.prompt_row)
    }

    pub fn last_completed_output_range(&self) -> Option<(usize, usize)> {
        self.blocks.iter().rev().find_map(|b| {
            let start = b.output_start_row?;
            let end = b.end_row?;
            (end >= start).then_some((start, end))
        })
    }

    pub fn shift_rows_after_trim(&mut self, removed_rows: usize) {
        if removed_rows == 0 {
            return;
        }
        self.blocks.retain_mut(|b| {
            if b.prompt_row < removed_rows {
                false
            } else {
                b.prompt_row -= removed_rows;
                b.command_row = b.command_row.map(|r| r.saturating_sub(removed_rows));
                b.output_start_row = b.output_start_row.map(|r| r.saturating_sub(removed_rows));
                b.end_row = b.end_row.map(|r| r.saturating_sub(removed_rows));
                true
            }
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum KittyImageFormat {
    Rgb24,
    #[default]
    Rgba32,
    Png,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum KittyAnimationState {
    #[default]
    Stopped,
    Loading,
    Running,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KittyAnimationFrame {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub delay_ms: u32,
    /// 0 = alpha blend (src-over), 1 = overwrite.
    pub composition_mode: u8,
    /// Canvas background fill color encoded as 0xRRGGBBAA.
    pub background_rgba: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KittyImage {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub format: KittyImageFormat,
    pub data: Vec<u8>,
    #[serde(default)]
    pub root_delay_ms: u32,
    /// Frames 2..N following the root frame (`self.data`).
    #[serde(default)]
    pub frames: Vec<KittyAnimationFrame>,
    #[serde(default)]
    pub animation_state: KittyAnimationState,
    /// 0 = root frame (`self.data`), `i >= 1` = `self.frames[i - 1]`.
    #[serde(default)]
    pub current_frame: usize,
    /// `None` = infinite loops; `Some(n)` = remaining loops (0 = exhausted/parked).
    #[serde(default)]
    pub loops_remaining: Option<u32>,
    #[serde(default)]
    pub elapsed_ms: u32,
}

impl KittyImage {
    pub fn active_frame_index(&self) -> usize {
        self.current_frame
    }

    pub fn active_rgba(&self) -> &[u8] {
        if self.current_frame == 0 {
            &self.data
        } else {
            self.frames
                .get(self.current_frame - 1)
                .map(|f| f.rgba.as_slice())
                .unwrap_or(&self.data)
        }
    }

    pub fn active_dims(&self) -> (u32, u32) {
        if self.current_frame == 0 {
            (self.width, self.height)
        } else {
            self.frames
                .get(self.current_frame - 1)
                .map(|f| (f.width, f.height))
                .unwrap_or((self.width, self.height))
        }
    }

    pub fn frame_count(&self) -> usize {
        1 + self.frames.len()
    }

    pub fn frame_delay_ms(&self, index: usize) -> u32 {
        if index == 0 {
            self.root_delay_ms
        } else {
            self.frames
                .get(index - 1)
                .map(|f| f.delay_ms)
                .unwrap_or(0)
        }
    }

    fn set_frame_delay_ms(&mut self, index: usize, delay_ms: u32) {
        if index == 0 {
            self.root_delay_ms = delay_ms;
        } else if let Some(frame) = self.frames.get_mut(index - 1) {
            frame.delay_ms = delay_ms;
        }
    }

    fn total_duration_ms(&self) -> u64 {
        let mut total = self.root_delay_ms as u64;
        for f in &self.frames {
            total = total.saturating_add(f.delay_ms as u64);
        }
        total
    }

    pub fn total_storage_bytes(&self) -> usize {
        let frame_bytes: usize = self.frames.iter().map(|f| f.rgba.len()).sum();
        self.data.len().saturating_add(frame_bytes)
    }

    fn frame_rgba(&self, frame_1based: u32) -> Option<&[u8]> {
        if frame_1based == 1 {
            Some(&self.data)
        } else if frame_1based >= 2 {
            self.frames
                .get((frame_1based - 2) as usize)
                .map(|f| f.rgba.as_slice())
        } else {
            None
        }
    }

    fn frame_rgba_mut(&mut self, frame_1based: u32) -> Option<&mut [u8]> {
        if frame_1based == 1 {
            Some(&mut self.data)
        } else if frame_1based >= 2 {
            self.frames
                .get_mut((frame_1based - 2) as usize)
                .map(|f| f.rgba.as_mut_slice())
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KittyVirtualPlacement {
    pub image_id: u32,
    pub placement_id: u32,
    pub cols: u16,
    pub rows: u16,
    pub source_x: u32,
    pub source_y: u32,
    pub source_w: u32,
    pub source_h: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedUnicodePlacement {
    pub abs_row: usize,
    pub col: u16,
    pub image_id: u32,
    pub placement_id: u32,
    pub image_row: u32,
    pub image_col: u32,
    pub width: u32,
    pub virtual_cols: u16,
    pub virtual_rows: u16,
    pub source_x: u32,
    pub source_y: u32,
    pub source_w: u32,
    pub source_h: u32,
}

/// Codepoint for the Kitty graphics protocol Unicode placeholder character.
pub const KITTY_UNICODE_PLACEHOLDER: char = '\u{10EEEE}';

/// Parsed event from Kitty Clipboard Protocol (`OSC 5522`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KittyClipboardEvent {
    Write {
        id: Option<String>,
        mimes: Vec<String>,
        loc: Option<String>,
    },
    WriteData {
        id: Option<String>,
        mime: Option<String>,
        data: Vec<u8>,
    },
    Read {
        id: Option<String>,
        mimes: Vec<String>,
        loc: Option<String>,
    },
    ReadData {
        id: Option<String>,
        mime: Option<String>,
        data: Vec<u8>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KittyPlacement {
    pub image_id: u32,
    #[serde(default)]
    pub placement_id: u32,
    pub abs_row: usize,
    pub col: u16,
    pub cols: u16,
    pub rows: u16,
    #[serde(default)]
    pub source_x: u32,
    #[serde(default)]
    pub source_y: u32,
    #[serde(default)]
    pub source_w: u32,
    #[serde(default)]
    pub source_h: u32,
    #[serde(default)]
    pub offset_x: u32,
    #[serde(default)]
    pub offset_y: u32,
    #[serde(default)]
    pub z_index: i32,
    #[serde(default)]
    pub cursor_movement: u8,
}

#[derive(Clone, Debug, Default)]
struct PendingKittyUpload {
    id: u32,
    explicit_id: bool,
    placement_id: u32,
    action: u8,
    format: KittyImageFormat,
    compression: u8,
    medium: u8,
    data_size: usize,
    data_offset: u64,
    quiet: u8,
    width: u32,
    height: u32,
    cols: u16,
    rows: u16,
    c_val: u32,
    r_val: u32,
    source_x: u32,
    source_y: u32,
    source_w: u32,
    source_h: u32,
    offset_x: u32,
    offset_y: u32,
    z_index: i32,
    cursor_movement: u8,
    virtual_placement: bool,
    b64_buf: Vec<u8>,
}

/// Parses and stores Kitty Graphics Protocol (`APC G ...`) images and placements.
#[derive(Clone, Debug)]
pub struct KittyGraphicsStore {
    images: HashMap<u32, KittyImage>,
    insertion_order: VecDeque<u32>,
    placements: Vec<KittyPlacement>,
    virtual_placements: HashMap<(u32, u32), KittyVirtualPlacement>,
    pending: Option<PendingKittyUpload>,
    pending_replies: Vec<Vec<u8>>,
    next_auto_id: u32,
    storage_bytes: usize,
    pub max_storage_bytes: usize,
}

impl Default for KittyGraphicsStore {
    fn default() -> Self {
        Self::new()
    }
}

impl KittyGraphicsStore {
    pub fn new() -> Self {
        Self {
            images: HashMap::new(),
            insertion_order: VecDeque::new(),
            placements: Vec::new(),
            virtual_placements: HashMap::new(),
            pending: None,
            pending_replies: Vec::new(),
            next_auto_id: 1,
            storage_bytes: 0,
            max_storage_bytes: DEFAULT_KITTY_IMAGE_STORAGE_LIMIT,
        }
    }

    pub fn images(&self) -> &HashMap<u32, KittyImage> {
        &self.images
    }

    pub fn placements(&self) -> &[KittyPlacement] {
        &self.placements
    }

    pub fn virtual_placements(&self) -> &HashMap<(u32, u32), KittyVirtualPlacement> {
        &self.virtual_placements
    }

    pub(crate) fn lookup_virtual_placement(
        &self,
        image_id: u32,
        placement_id: u32,
    ) -> Option<&KittyVirtualPlacement> {
        if let Some(vp) = self.virtual_placements.get(&(image_id, placement_id)) {
            return Some(vp);
        }
        if placement_id == 0 {
            return self
                .virtual_placements
                .values()
                .find(|vp| vp.image_id == image_id);
        }
        None
    }

    pub fn storage_bytes(&self) -> usize {
        self.storage_bytes
    }

    pub fn set_max_storage_bytes(&mut self, limit: usize) {
        self.max_storage_bytes = limit;
        self.evict_to_fit(0, None);
    }

    pub fn take_replies(&mut self) -> Vec<Vec<u8>> {
        core::mem::take(&mut self.pending_replies)
    }

    /// Returns `true` if any stored image has an active advancing animation.
    pub fn has_active_animations(&self) -> bool {
        self.images.values().any(image_is_animatable)
    }

    /// Advances active Kitty image animations by `dt_ms` milliseconds.
    /// Returns `true` if any image changed its displayed frame.
    pub fn tick_animations(&mut self, dt_ms: u32) -> bool {
        let mut changed = false;
        for img in self.images.values_mut() {
            if !image_is_animatable(img) {
                continue;
            }
            img.elapsed_ms = img.elapsed_ms.saturating_add(dt_ms);
            let cur_delay = img.frame_delay_ms(img.current_frame);
            if img.elapsed_ms < cur_delay {
                continue;
            }

            let count = img.frame_count();
            let mut idx = img.current_frame;
            let mut parked = false;
            loop {
                let next = (idx + 1) % count;
                if next == 0 {
                    if img.animation_state == KittyAnimationState::Loading {
                        parked = true;
                        break;
                    }
                    if let Some(rem) = img.loops_remaining {
                        let next_rem = rem.saturating_sub(1);
                        img.loops_remaining = Some(next_rem);
                        if next_rem == 0 {
                            parked = true;
                            break;
                        }
                    }
                }
                idx = next;
                if img.frame_delay_ms(idx) > 0 {
                    break;
                }
            }
            if parked {
                continue;
            }
            img.elapsed_ms = img.elapsed_ms.saturating_sub(cur_delay);
            let next_delay = img.frame_delay_ms(idx);
            if next_delay > 0 && img.elapsed_ms >= next_delay {
                img.elapsed_ms = 0;
            }
            if idx != img.current_frame {
                img.current_frame = idx;
                changed = true;
            }
        }
        changed
    }

    fn push_reply(&mut self, id: u32, placement_id: u32, quiet: u8, is_err: bool, msg: &str) {
        self.push_reply_with_frame(id, placement_id, 0, quiet, is_err, msg);
    }

    fn push_reply_with_frame(
        &mut self,
        id: u32,
        placement_id: u32,
        frame: u32,
        quiet: u8,
        is_err: bool,
        msg: &str,
    ) {
        if (is_err && quiet >= 2) || (!is_err && quiet >= 1) {
            return;
        }
        if id == 0 && placement_id == 0 {
            return;
        }
        let mut hdr = String::from("\x1b_G");
        let mut prior = false;
        if id != 0 {
            hdr.push_str(&format!("i={id}"));
            prior = true;
        }
        if placement_id != 0 {
            if prior {
                hdr.push(',');
            }
            hdr.push_str(&format!("p={placement_id}"));
            prior = true;
        }
        if frame != 0 {
            if prior {
                hdr.push(',');
            }
            hdr.push_str(&format!("r={frame}"));
        }
        hdr.push(';');
        hdr.push_str(msg);
        hdr.push_str("\x1b\\");
        self.pending_replies.push(hdr.into_bytes());
    }

    fn remove_image(&mut self, id: u32) {
        if let Some(removed) = self.images.remove(&id) {
            self.storage_bytes = self.storage_bytes.saturating_sub(removed.total_storage_bytes());
            self.insertion_order.retain(|&x| x != id);
            self.virtual_placements.retain(|&(img_id, _), _| img_id != id);
        }
    }

    fn prune_unreferenced_images(&mut self, candidates: &[u32]) {
        for &img_id in candidates {
            let has_real = self.placements.iter().any(|p| p.image_id == img_id);
            let has_virt = self
                .virtual_placements
                .values()
                .any(|p| p.image_id == img_id);
            if !has_real && !has_virt {
                self.remove_image(img_id);
            }
        }
    }

    fn evict_to_fit(&mut self, additional: usize, exclude_id: Option<u32>) -> bool {
        let mut i = 0;
        while self.storage_bytes.saturating_add(additional) > self.max_storage_bytes {
            if i >= self.insertion_order.len() {
                return false;
            }
            let oldest_id = self.insertion_order[i];
            if Some(oldest_id) == exclude_id {
                i += 1;
                continue;
            }
            self.insertion_order.remove(i);
            if let Some(removed) = self.images.remove(&oldest_id) {
                self.storage_bytes = self
                    .storage_bytes
                    .saturating_sub(removed.total_storage_bytes());
                self.placements.retain(|p| p.image_id != oldest_id);
                self.virtual_placements
                    .retain(|&(img_id, _), _| img_id != oldest_id);
            }
        }
        true
    }

    pub fn handle_apc(&mut self, apc_bytes: &[u8], cursor_abs_row: usize, cursor_col: u16) {
        let Some(rest) = apc_bytes.strip_prefix(b"G") else {
            return;
        };
        let (header, data_b64) = match memchr::memchr(b';', rest) {
            Some(idx) => (&rest[..idx], &rest[idx + 1..]),
            None => (rest, &[][..]),
        };

        let mut action = b'T';
        let mut format = KittyImageFormat::Rgba32;
        let mut compression = 0u8;
        let mut medium = b'd';
        let mut data_size = 0usize;
        let mut data_offset = 0u64;
        let mut quiet = 0u8;
        let mut id = 0u32;
        let mut explicit_id = false;
        let mut placement_id = 0u32;
        let mut width = 0u32;
        let mut height = 0u32;
        let mut cols = 0u16;
        let mut rows = 0u16;
        let mut c_val = 0u32;
        let mut r_val = 0u32;
        let mut source_x = 0u32;
        let mut source_y = 0u32;
        let mut source_w = 0u32;
        let mut source_h = 0u32;
        let mut offset_x = 0u32;
        let mut offset_y = 0u32;
        let mut z_index = 0i32;
        let mut cursor_movement = 0u8;
        let mut virtual_placement = false;
        let mut more = false;
        let mut delete_target = None;

        if let Ok(hdr_str) = core::str::from_utf8(header) {
            for kv in hdr_str.split(',') {
                let Some((k, v)) = kv.split_once('=') else {
                    continue;
                };
                match k {
                    "a" => action = v.as_bytes().first().copied().unwrap_or(b'T'),
                    "f" => {
                        format = match v {
                            "24" => KittyImageFormat::Rgb24,
                            "100" => KittyImageFormat::Png,
                            _ => KittyImageFormat::Rgba32,
                        };
                    }
                    "o" => compression = v.as_bytes().first().copied().unwrap_or(0),
                    "t" => medium = v.as_bytes().first().copied().unwrap_or(b'd'),
                    "S" => data_size = v.parse().unwrap_or(0),
                    "O" => data_offset = v.parse().unwrap_or(0),
                    "q" => quiet = v.parse().unwrap_or(0),
                    "i" => {
                        id = v.parse().unwrap_or(0);
                        if id != 0 {
                            explicit_id = true;
                        }
                    }
                    "I" => {
                        let num = v.parse().unwrap_or(0);
                        if num != 0 {
                            id = num;
                            explicit_id = true;
                        }
                    }
                    "p" => placement_id = v.parse().unwrap_or(0),
                    "s" => width = v.parse().unwrap_or(0),
                    "v" => height = v.parse().unwrap_or(0),
                    "c" => {
                        c_val = v.parse().unwrap_or(0);
                        cols = c_val.min(u16::MAX as u32) as u16;
                    }
                    "r" => {
                        r_val = v.parse().unwrap_or(0);
                        rows = r_val.min(u16::MAX as u32) as u16;
                    }
                    "x" => source_x = v.parse().unwrap_or(0),
                    "y" => source_y = v.parse().unwrap_or(0),
                    "w" => source_w = v.parse().unwrap_or(0),
                    "h" => source_h = v.parse().unwrap_or(0),
                    "X" => offset_x = v.parse().unwrap_or(0),
                    "Y" => offset_y = v.parse().unwrap_or(0),
                    "z" => z_index = v.parse().unwrap_or(0),
                    "C" => cursor_movement = v.parse().unwrap_or(0),
                    "U" => virtual_placement = v.parse::<u32>().unwrap_or(0) != 0,
                    "m" => more = v == "1",
                    "d" => delete_target = v.as_bytes().first().copied(),
                    _ => {}
                }
            }
        }

        if action == b'd' {
            self.pending = None;
            self.handle_delete(
                delete_target.unwrap_or(b'a'),
                id,
                placement_id,
                source_x,
                source_y,
                z_index,
                cursor_abs_row,
                cursor_col,
            );
            return;
        }

        if let Some(pending) = &mut self.pending {
            let remaining = (16 * 1024 * 1024usize).saturating_sub(pending.b64_buf.len());
            if remaining > 0 {
                let take = data_b64.len().min(remaining);
                pending.b64_buf.extend_from_slice(&data_b64[..take]);
            }
            if more {
                return;
            }
            let finished = self.pending.take().unwrap();
            self.finalize_upload(finished, cursor_abs_row, cursor_col);
            return;
        }

        if id == 0 && !matches!(action, b'q' | b'f' | b'a' | b'c') {
            id = self.next_auto_id;
            self.next_auto_id = self.next_auto_id.wrapping_add(1).max(1);
        }

        let mut upload = PendingKittyUpload {
            id,
            explicit_id,
            placement_id,
            action,
            format,
            compression,
            medium,
            data_size,
            data_offset,
            quiet,
            width,
            height,
            cols,
            rows,
            c_val,
            r_val,
            source_x,
            source_y,
            source_w,
            source_h,
            offset_x,
            offset_y,
            z_index,
            cursor_movement,
            virtual_placement,
            b64_buf: data_b64.to_vec(),
        };

        if more {
            self.pending = Some(upload);
        } else {
            upload.b64_buf.truncate(16 * 1024 * 1024);
            self.finalize_upload(upload, cursor_abs_row, cursor_col);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_delete(
        &mut self,
        target: u8,
        id: u32,
        placement_id: u32,
        x: u32,
        y: u32,
        z_index: i32,
        cursor_abs_row: usize,
        cursor_col: u16,
    ) {
        let free_data = target.is_ascii_uppercase();
        match target.to_ascii_lowercase() {
            b'a' => {
                self.placements.clear();
                self.virtual_placements.clear();
                if free_data {
                    self.images.clear();
                    self.insertion_order.clear();
                    self.storage_bytes = 0;
                }
            }
            b'i' => {
                if id != 0 {
                    self.placements.retain(|p| {
                        !(p.image_id == id && (placement_id == 0 || p.placement_id == placement_id))
                    });
                    self.virtual_placements.retain(|&(img_id, pid), _| {
                        !(img_id == id && (placement_id == 0 || pid == placement_id))
                    });
                    if free_data {
                        self.prune_unreferenced_images(&[id]);
                    }
                }
            }
            b'c' => {
                let mut touched = Vec::new();
                self.placements.retain(|p| {
                    let span_r = p.rows.max(1) as usize;
                    let span_c = p.cols.max(1);
                    let intersects = cursor_abs_row >= p.abs_row
                        && cursor_abs_row < p.abs_row.saturating_add(span_r)
                        && cursor_col >= p.col
                        && cursor_col < p.col.saturating_add(span_c);
                    if intersects {
                        touched.push(p.image_id);
                        false
                    } else {
                        true
                    }
                });
                if free_data {
                    self.prune_unreferenced_images(&touched);
                }
            }
            b'p' => {
                let target_col = if x > 0 {
                    x.saturating_sub(1) as u16
                } else {
                    cursor_col
                };
                let target_row = if y > 0 {
                    y.saturating_sub(1) as usize
                } else {
                    cursor_abs_row
                };
                let mut touched = Vec::new();
                self.placements.retain(|p| {
                    let span_r = p.rows.max(1) as usize;
                    let span_c = p.cols.max(1);
                    let intersects = target_row >= p.abs_row
                        && target_row < p.abs_row.saturating_add(span_r)
                        && target_col >= p.col
                        && target_col < p.col.saturating_add(span_c);
                    if intersects {
                        touched.push(p.image_id);
                        false
                    } else {
                        true
                    }
                });
                if free_data {
                    self.prune_unreferenced_images(&touched);
                }
            }
            b'r' => {
                if x > 0 && y >= x {
                    let mut touched = Vec::new();
                    self.placements.retain(|p| {
                        if p.image_id >= x && p.image_id <= y {
                            touched.push(p.image_id);
                            false
                        } else {
                            true
                        }
                    });
                    self.virtual_placements
                        .retain(|&(img_id, _), _| !(img_id >= x && img_id <= y));
                    if free_data {
                        let range_ids: Vec<u32> = self
                            .images
                            .keys()
                            .copied()
                            .filter(|&img_id| img_id >= x && img_id <= y)
                            .collect();
                        self.prune_unreferenced_images(&range_ids);
                    }
                }
            }
            b'z' => {
                let mut touched = Vec::new();
                self.placements.retain(|p| {
                    if p.z_index == z_index {
                        touched.push(p.image_id);
                        false
                    } else {
                        true
                    }
                });
                if free_data {
                    self.prune_unreferenced_images(&touched);
                }
            }
            _ => {}
        }
    }

    fn record_placement(&mut self, upload: &PendingKittyUpload, abs_row: usize, col: u16) {
        if upload.virtual_placement {
            self.virtual_placements.insert(
                (upload.id, upload.placement_id),
                KittyVirtualPlacement {
                    image_id: upload.id,
                    placement_id: upload.placement_id,
                    cols: upload.cols,
                    rows: upload.rows,
                    source_x: upload.source_x,
                    source_y: upload.source_y,
                    source_w: upload.source_w,
                    source_h: upload.source_h,
                },
            );
        } else {
            self.placements.push(KittyPlacement {
                image_id: upload.id,
                placement_id: upload.placement_id,
                abs_row,
                col,
                cols: upload.cols,
                rows: upload.rows,
                source_x: upload.source_x,
                source_y: upload.source_y,
                source_w: upload.source_w,
                source_h: upload.source_h,
                offset_x: upload.offset_x,
                offset_y: upload.offset_y,
                z_index: upload.z_index,
                cursor_movement: upload.cursor_movement,
            });
        }
    }

    fn finalize_upload(&mut self, upload: PendingKittyUpload, abs_row: usize, col: u16) {
        match upload.action {
            b'a' => {
                self.handle_animation_control(&upload);
                return;
            }
            b'c' => {
                self.handle_animation_compose(&upload);
                return;
            }
            b'f' => {
                self.handle_animation_frame(&upload);
                return;
            }
            b'p' => {
                if !self.images.contains_key(&upload.id) {
                    self.push_reply(
                        upload.id,
                        upload.placement_id,
                        upload.quiet,
                        true,
                        "ENOENT:image not found",
                    );
                    return;
                }
                self.record_placement(&upload, abs_row, col);
                if upload.explicit_id {
                    self.push_reply(upload.id, upload.placement_id, upload.quiet, false, "OK");
                }
                return;
            }
            _ => {}
        }

        let payload = match self.decode_and_decompress(&upload) {
            Ok(p) => p,
            Err(msg) => {
                self.push_reply(upload.id, upload.placement_id, upload.quiet, true, msg);
                return;
            }
        };

        if upload.action == b'q' {
            self.push_reply(upload.id, upload.placement_id, upload.quiet, false, "OK");
            return;
        }

        if payload.len() > self.max_storage_bytes {
            self.push_reply(
                upload.id,
                upload.placement_id,
                upload.quiet,
                true,
                "ENOSPC:image exceeds storage limit",
            );
            return;
        }

        self.remove_image(upload.id);
        self.evict_to_fit(payload.len(), None);

        let image = KittyImage {
            id: upload.id,
            width: upload.width,
            height: upload.height,
            format: upload.format,
            data: payload,
            root_delay_ms: 0,
            frames: Vec::new(),
            animation_state: KittyAnimationState::Stopped,
            current_frame: 0,
            loops_remaining: None,
            elapsed_ms: 0,
        };
        self.storage_bytes = self.storage_bytes.saturating_add(image.total_storage_bytes());
        self.images.insert(upload.id, image);
        self.insertion_order.push_back(upload.id);

        if upload.action == b'T' {
            self.record_placement(&upload, abs_row, col);
        }
        if upload.explicit_id {
            self.push_reply(upload.id, upload.placement_id, upload.quiet, false, "OK");
        }
    }

    fn decode_and_decompress(&self, upload: &PendingKittyUpload) -> Result<Vec<u8>, &'static str> {
        let decoded = match upload.medium {
            b'd' | 0 => decode_base64(&upload.b64_buf).map_err(|()| "EINVAL:invalid base64")?,
            b'f' | b't' => self.read_file_medium(upload)?,
            _ => return Err("ENOTSUP:unsupported transmission medium"),
        };
        if upload.compression == b'z' {
            let cap = self.max_storage_bytes.min(64 * 1024 * 1024);
            decompress_zlib(&decoded, cap).map_err(|_| "EINVAL:invalid zlib payload")
        } else if upload.compression != 0 {
            Err("ENOTSUP:unsupported compression")
        } else {
            Ok(decoded)
        }
    }

    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    fn read_file_medium(&self, upload: &PendingKittyUpload) -> Result<Vec<u8>, &'static str> {
        use std::io::{Read, Seek, SeekFrom};

        let path_bytes = decode_base64(&upload.b64_buf).map_err(|()| "EINVAL:invalid base64")?;
        let path_str = core::str::from_utf8(&path_bytes).map_err(|_| "EINVAL:invalid file path")?;
        if path_str.is_empty() {
            return Err("EINVAL:empty file path");
        }
        let pre_meta = std::fs::metadata(path_str).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "ENOENT:failed to open file"
            } else {
                "EINVAL:failed to stat file"
            }
        })?;
        if !pre_meta.is_file() {
            return Err("EINVAL:not a regular file");
        }

        let delete_path = if upload.medium == b't' {
            let canon =
                std::fs::canonicalize(path_str).map_err(|_| "EINVAL:failed to resolve temp file")?;
            let canon_str = canon.to_string_lossy();
            let in_tmp = [
                std::env::temp_dir(),
                std::path::PathBuf::from("/tmp"),
                std::path::PathBuf::from("/private/tmp"),
                std::path::PathBuf::from("/dev/shm"),
            ]
            .into_iter()
            .filter_map(|p| std::fs::canonicalize(p).ok())
            .any(|dir| canon.starts_with(dir));
            if !in_tmp || !canon_str.contains("tty-graphics-protocol") {
                return Err("EINVAL:invalid temporary file path");
            }
            Some(canon)
        } else {
            None
        };

        let mut file = std::fs::File::open(path_str).map_err(|_| "ENOENT:failed to open file")?;
        let meta = file.metadata().map_err(|_| "EINVAL:failed to stat file")?;
        if !meta.is_file() {
            return Err("EINVAL:not a regular file");
        }

        let read_res = (|| -> Result<Vec<u8>, &'static str> {
            if upload.data_offset > 0 {
                file.seek(SeekFrom::Start(upload.data_offset))
                    .map_err(|_| "EINVAL:invalid file offset")?;
            }
            if upload.data_size > 0 {
                if upload.data_size > self.max_storage_bytes {
                    return Err("ENOSPC:image exceeds storage limit");
                }
                let mut buf = vec![0u8; upload.data_size];
                file.read_exact(&mut buf)
                    .map_err(|_| "EINVAL:failed to read file")?;
                Ok(buf)
            } else {
                let mut buf = Vec::new();
                let limit = self.max_storage_bytes as u64;
                file.take(limit.saturating_add(1))
                    .read_to_end(&mut buf)
                    .map_err(|_| "EINVAL:failed to read file")?;
                if buf.len() > self.max_storage_bytes {
                    return Err("ENOSPC:image exceeds storage limit");
                }
                Ok(buf)
            }
        })();

        if let Some(p) = delete_path {
            let _ = std::fs::remove_file(p);
        }
        read_res
    }

    #[cfg(any(target_os = "ios", target_os = "android"))]
    fn read_file_medium(&self, _upload: &PendingKittyUpload) -> Result<Vec<u8>, &'static str> {
        Err("ENOTSUP:file medium not supported")
    }

    fn ensure_image_rgba(&mut self, id: u32) -> Result<(u32, u32), &'static str> {
        let (fmt, width, height, old_len, new_rgba) = {
            let img = self.images.get(&id).ok_or("ENOENT:image not found")?;
            match img.format {
                KittyImageFormat::Rgba32 => return Ok((img.width, img.height)),
                KittyImageFormat::Png => return Err("ENOTSUP:PNG frame decode not supported"),
                KittyImageFormat::Rgb24 => {
                    let rgba = rgb_to_rgba(&img.data);
                    (img.format, img.width, img.height, img.data.len(), rgba)
                }
            }
        };
        let _ = fmt;
        let delta = new_rgba.len().saturating_sub(old_len);
        if !self.evict_to_fit(delta, Some(id)) {
            return Err("ENOSPC:image exceeds storage limit");
        }
        if let Some(img) = self.images.get_mut(&id) {
            self.storage_bytes = self.storage_bytes.saturating_sub(img.data.len());
            img.data = new_rgba;
            img.format = KittyImageFormat::Rgba32;
            self.storage_bytes = self.storage_bytes.saturating_add(img.data.len());
        }
        Ok((width, height))
    }

    fn handle_animation_frame(&mut self, upload: &PendingKittyUpload) {
        if upload.id == 0 {
            self.push_reply(
                0,
                upload.placement_id,
                upload.quiet,
                true,
                "EINVAL:image ID required",
            );
            return;
        }
        if !self.images.contains_key(&upload.id) {
            self.push_reply_with_frame(
                upload.id,
                upload.placement_id,
                upload.r_val,
                upload.quiet,
                true,
                "ENOENT:image not found",
            );
            return;
        }

        let payload = match self.decode_and_decompress(upload) {
            Ok(p) => p,
            Err(msg) => {
                self.push_reply_with_frame(
                    upload.id,
                    upload.placement_id,
                    upload.r_val,
                    upload.quiet,
                    true,
                    msg,
                );
                return;
            }
        };

        let src_rgba = match upload.format {
            KittyImageFormat::Rgba32 => payload,
            KittyImageFormat::Rgb24 => rgb_to_rgba(&payload),
            KittyImageFormat::Png => {
                self.push_reply_with_frame(
                    upload.id,
                    upload.placement_id,
                    upload.r_val,
                    upload.quiet,
                    true,
                    "ENOTSUP:PNG frame decode not supported",
                );
                return;
            }
        };

        let (img_w, img_h) = match self.ensure_image_rgba(upload.id) {
            Ok(dims) => dims,
            Err(msg) => {
                self.push_reply_with_frame(
                    upload.id,
                    upload.placement_id,
                    upload.r_val,
                    upload.quiet,
                    true,
                    msg,
                );
                return;
            }
        };

        let frame_w = if upload.width > 0 { upload.width } else { img_w };
        let frame_h = if upload.height > 0 {
            upload.height
        } else {
            img_h
        };
        let expected_len = (frame_w as usize)
            .saturating_mul(frame_h as usize)
            .saturating_mul(4);
        if frame_w > img_w || frame_h > img_h || src_rgba.len() != expected_len {
            self.push_reply_with_frame(
                upload.id,
                upload.placement_id,
                upload.r_val,
                upload.quiet,
                true,
                "EINVAL:invalid frame dimensions or data length",
            );
            return;
        }

        let comp_mode: u8 = if upload.offset_x == 1 { 1 } else { 0 };
        let bg_rgba = upload.offset_y;
        let canvas_len = (img_w as usize)
            .saturating_mul(img_h as usize)
            .saturating_mul(4);
        let count = self
            .images
            .get(&upload.id)
            .map(KittyImage::frame_count)
            .unwrap_or(1) as u32;
        let target_num = if upload.r_val == 0 || upload.r_val > count + 1 {
            count + 1
        } else {
            upload.r_val
        };

        if target_num == count + 1 {
            let delay_ms = if upload.z_index > 0 {
                upload.z_index as u32
            } else if upload.z_index < 0 {
                0
            } else {
                40
            };
            let base_bytes = if upload.c_val > 0 {
                let Some(src) = self
                    .images
                    .get(&upload.id)
                    .and_then(|img| img.frame_rgba(upload.c_val))
                else {
                    self.push_reply_with_frame(
                        upload.id,
                        upload.placement_id,
                        target_num,
                        upload.quiet,
                        true,
                        "EINVAL:base frame not found",
                    );
                    return;
                };
                Some(src.to_vec())
            } else {
                None
            };

            if !self.evict_to_fit(canvas_len, Some(upload.id)) {
                self.push_reply_with_frame(
                    upload.id,
                    upload.placement_id,
                    target_num,
                    upload.quiet,
                    true,
                    "ENOSPC:animation frame storage full",
                );
                return;
            }

            let mut canvas = match base_bytes {
                Some(b) => b,
                None => {
                    let mut buf = vec![0u8; canvas_len];
                    fill_rgba_bg(&mut buf, bg_rgba);
                    buf
                }
            };
            compose_rect(
                &mut canvas,
                img_w,
                img_h,
                &src_rgba,
                frame_w,
                frame_h,
                upload.source_x,
                upload.source_y,
                comp_mode,
            );
            if let Some(img) = self.images.get_mut(&upload.id) {
                self.storage_bytes = self.storage_bytes.saturating_add(canvas.len());
                img.frames.push(KittyAnimationFrame {
                    rgba: canvas,
                    width: img_w,
                    height: img_h,
                    delay_ms,
                    composition_mode: comp_mode,
                    background_rgba: bg_rgba,
                });
            }
        } else if let Some(img) = self.images.get_mut(&upload.id) {
            if upload.z_index != 0 {
                let new_delay = if upload.z_index > 0 {
                    upload.z_index as u32
                } else {
                    0
                };
                img.set_frame_delay_ms((target_num - 1) as usize, new_delay);
            }
            if let Some(dst) = img.frame_rgba_mut(target_num) {
                compose_rect(
                    dst,
                    img_w,
                    img_h,
                    &src_rgba,
                    frame_w,
                    frame_h,
                    upload.source_x,
                    upload.source_y,
                    comp_mode,
                );
            }
            if (target_num - 1) as usize == img.current_frame {
                img.elapsed_ms = 0;
            }
        }

        self.push_reply_with_frame(
            upload.id,
            upload.placement_id,
            target_num,
            upload.quiet,
            false,
            "OK",
        );
    }

    fn handle_animation_control(&mut self, upload: &PendingKittyUpload) {
        if upload.id == 0 {
            self.push_reply(
                0,
                upload.placement_id,
                upload.quiet,
                true,
                "EINVAL:image ID required",
            );
            return;
        }
        let Some(img) = self.images.get_mut(&upload.id) else {
            self.push_reply(
                upload.id,
                upload.placement_id,
                upload.quiet,
                true,
                "ENOENT:image not found",
            );
            return;
        };

        let count = img.frame_count();
        if upload.r_val != 0 && (upload.r_val as usize) <= count && upload.z_index != 0 {
            let new_delay = if upload.z_index > 0 {
                upload.z_index as u32
            } else {
                0
            };
            img.set_frame_delay_ms((upload.r_val - 1) as usize, new_delay);
        }
        if upload.c_val != 0
            && (upload.c_val as usize) <= count
            && (upload.c_val - 1) as usize != img.current_frame
        {
            img.current_frame = (upload.c_val - 1) as usize;
            img.elapsed_ms = 0;
        }
        let next_state = match upload.width {
            1 => Some(KittyAnimationState::Stopped),
            2 => Some(KittyAnimationState::Loading),
            3 => Some(KittyAnimationState::Running),
            _ => None,
        };
        if let Some(state) = next_state {
            if img.animation_state == KittyAnimationState::Stopped
                && state != KittyAnimationState::Stopped
            {
                img.elapsed_ms = 0;
            }
            img.animation_state = state;
        }
        if upload.height != 0 {
            img.loops_remaining = if upload.height == 1 {
                None
            } else {
                Some(upload.height - 1)
            };
        }
        // Per Kitty/Ghostty spec, successful a=a commands emit no reply.
    }

    fn handle_animation_compose(&mut self, upload: &PendingKittyUpload) {
        if upload.id == 0 {
            self.push_reply(
                0,
                upload.placement_id,
                upload.quiet,
                true,
                "EINVAL:image ID required",
            );
            return;
        }
        if !self.images.contains_key(&upload.id) {
            self.push_reply(
                upload.id,
                upload.placement_id,
                upload.quiet,
                true,
                "ENOENT:image not found",
            );
            return;
        }
        let (img_w, img_h) = match self.ensure_image_rgba(upload.id) {
            Ok(dims) => dims,
            Err(msg) => {
                self.push_reply(upload.id, upload.placement_id, upload.quiet, true, msg);
                return;
            }
        };

        let src_frame = upload.r_val;
        let dst_frame = upload.c_val;
        let width = if upload.source_w > 0 {
            upload.source_w
        } else {
            img_w
        };
        let height = if upload.source_h > 0 {
            upload.source_h
        } else {
            img_h
        };
        let dst_x = upload.source_x;
        let dst_y = upload.source_y;
        let src_x = upload.offset_x;
        let src_y = upload.offset_y;

        if (dst_x as u64) + (width as u64) > (img_w as u64)
            || (dst_y as u64) + (height as u64) > (img_h as u64)
            || (src_x as u64) + (width as u64) > (img_w as u64)
            || (src_y as u64) + (height as u64) > (img_h as u64)
        {
            self.push_reply(
                upload.id,
                upload.placement_id,
                upload.quiet,
                true,
                "EINVAL:compose rectangle out of bounds",
            );
            return;
        }
        if src_frame == dst_frame {
            let x_overlap = src_x.max(dst_x) < src_x.min(dst_x).saturating_add(width);
            let y_overlap = src_y.max(dst_y) < src_y.min(dst_y).saturating_add(height);
            if x_overlap && y_overlap {
                self.push_reply(
                    upload.id,
                    upload.placement_id,
                    upload.quiet,
                    true,
                    "EINVAL:source and destination rectangles overlap",
                );
                return;
            }
        }

        let comp_mode: u8 = if upload.cursor_movement == 0 { 0 } else { 1 };
        let Some(img) = self.images.get_mut(&upload.id) else {
            return;
        };
        let Some(src_copy) = img.frame_rgba(src_frame).map(|s| s.to_vec()) else {
            self.push_reply(
                upload.id,
                upload.placement_id,
                upload.quiet,
                true,
                "ENOENT:source frame not found",
            );
            return;
        };
        let Some(dst) = img.frame_rgba_mut(dst_frame) else {
            self.push_reply(
                upload.id,
                upload.placement_id,
                upload.quiet,
                true,
                "ENOENT:destination frame not found",
            );
            return;
        };

        compose_canvas_rect(
            dst, &src_copy, img_w, width, height, src_x, src_y, dst_x, dst_y, comp_mode,
        );
        self.push_reply(upload.id, upload.placement_id, upload.quiet, false, "OK");
    }
}

fn image_is_animatable(img: &KittyImage) -> bool {
    if img.animation_state == KittyAnimationState::Stopped || img.frames.is_empty() {
        return false;
    }
    if img.total_duration_ms() == 0 {
        return false;
    }
    if img.loops_remaining == Some(0) {
        return false;
    }
    if img.animation_state == KittyAnimationState::Loading && img.current_frame == img.frames.len()
    {
        return false;
    }
    true
}

fn rgb_to_rgba(rgb: &[u8]) -> Vec<u8> {
    let (chunks, _) = rgb.as_chunks::<3>();
    let mut out = Vec::with_capacity(chunks.len() * 4);
    for chunk in chunks {
        out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
    }
    out
}

fn fill_rgba_bg(dst: &mut [u8], bg_rgba: u32) {
    if bg_rgba == 0 {
        dst.fill(0);
        return;
    }
    let bytes = bg_rgba.to_be_bytes();
    for px in dst.as_chunks_mut::<4>().0 {
        *px = bytes;
    }
}

#[allow(clippy::too_many_arguments)]
fn compose_rect(
    dst: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    src: &[u8],
    src_w: u32,
    src_h: u32,
    x: u32,
    y: u32,
    mode: u8,
) {
    if x >= dst_w || y >= dst_h {
        return;
    }
    let w = (src_w.min(dst_w - x)) as usize;
    let h = (src_h.min(dst_h - y)) as usize;
    for row in 0..h {
        let dst_off = (((y as usize) + row) * (dst_w as usize) + (x as usize)) * 4;
        let src_off = row * (src_w as usize) * 4;
        compose_row(
            &mut dst[dst_off..dst_off + w * 4],
            &src[src_off..src_off + w * 4],
            mode,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn compose_canvas_rect(
    dst: &mut [u8],
    src: &[u8],
    canvas_w: u32,
    width: u32,
    height: u32,
    src_x: u32,
    src_y: u32,
    dst_x: u32,
    dst_y: u32,
    mode: u8,
) {
    let w = width as usize;
    let cw = canvas_w as usize;
    for row in 0..(height as usize) {
        let dst_off = (((dst_y as usize) + row) * cw + (dst_x as usize)) * 4;
        let src_off = (((src_y as usize) + row) * cw + (src_x as usize)) * 4;
        compose_row(
            &mut dst[dst_off..dst_off + w * 4],
            &src[src_off..src_off + w * 4],
            mode,
        );
    }
}

fn compose_row(dst: &mut [u8], src: &[u8], mode: u8) {
    if mode == 1 {
        dst.copy_from_slice(src);
        return;
    }
    for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
        let sa = s[3] as u32;
        if sa == 0 {
            continue;
        }
        let da = d[3] as u32;
        if sa == 255 || da == 0 {
            d.copy_from_slice(s);
            continue;
        }
        let inv_sa = 255 - sa;
        let out_a = sa + (da * inv_sa + 127) / 255;
        if out_a == 0 {
            d.fill(0);
            continue;
        }
        for c in 0..3 {
            let num = (s[c] as u32) * sa + ((d[c] as u32) * da * inv_sa + 127) / 255;
            d[c] = ((num + out_a / 2) / out_a).min(255) as u8;
        }
        d[3] = out_a.min(255) as u8;
    }
}

/// Maps Kitty Unicode placeholder row/column/high-ID diacritics to their 0-based index,
/// matching Ghostty v1.4.0's `src/terminal/kitty/graphics_unicode.zig`.
pub fn kitty_diacritic_index(ch: char) -> Option<u32> {
    let cp = ch as u32;
    DIACRITICS.binary_search(&cp).ok().map(|i| i as u32)
}

const DIACRITICS: &[u32] = &[
    0x0305, 0x030D, 0x030E, 0x0310, 0x0312, 0x033D, 0x033E, 0x033F, 0x0346, 0x034A, 0x034B, 0x034C,
    0x0350, 0x0351, 0x0352, 0x0357, 0x035B, 0x0363, 0x0364, 0x0365, 0x0366, 0x0367, 0x0368, 0x0369,
    0x036A, 0x036B, 0x036C, 0x036D, 0x036E, 0x036F, 0x0483, 0x0484, 0x0485, 0x0486, 0x0487, 0x0592,
    0x0593, 0x0594, 0x0595, 0x0597, 0x0598, 0x0599, 0x059C, 0x059D, 0x059E, 0x059F, 0x05A0, 0x05A1,
    0x05A8, 0x05A9, 0x05AB, 0x05AC, 0x05AF, 0x05C4, 0x0610, 0x0611, 0x0612, 0x0613, 0x0614, 0x0615,
    0x0616, 0x0617, 0x0657, 0x0658, 0x0659, 0x065A, 0x065B, 0x065D, 0x065E, 0x06D6, 0x06D7, 0x06D8,
    0x06D9, 0x06DA, 0x06DB, 0x06DC, 0x06DF, 0x06E0, 0x06E1, 0x06E2, 0x06E4, 0x06E7, 0x06E8, 0x06EB,
    0x06EC, 0x0730, 0x0732, 0x0733, 0x0735, 0x0736, 0x073A, 0x073D, 0x073F, 0x0740, 0x0741, 0x0743,
    0x0745, 0x0747, 0x0749, 0x074A, 0x07EB, 0x07EC, 0x07ED, 0x07EE, 0x07EF, 0x07F0, 0x07F1, 0x07F3,
    0x0816, 0x0817, 0x0818, 0x0819, 0x081B, 0x081C, 0x081D, 0x081E, 0x081F, 0x0820, 0x0821, 0x0822,
    0x0823, 0x0825, 0x0826, 0x0827, 0x0829, 0x082A, 0x082B, 0x082C, 0x082D, 0x0951, 0x0953, 0x0954,
    0x0F82, 0x0F83, 0x0F86, 0x0F87, 0x135D, 0x135E, 0x135F, 0x17DD, 0x193A, 0x1A17, 0x1A75, 0x1A76,
    0x1A77, 0x1A78, 0x1A79, 0x1A7A, 0x1A7B, 0x1A7C, 0x1B6B, 0x1B6D, 0x1B6E, 0x1B6F, 0x1B70, 0x1B71,
    0x1B72, 0x1B73, 0x1CD0, 0x1CD1, 0x1CD2, 0x1CDA, 0x1CDB, 0x1CE0, 0x1DC0, 0x1DC1, 0x1DC3, 0x1DC4,
    0x1DC5, 0x1DC6, 0x1DC7, 0x1DC8, 0x1DC9, 0x1DCB, 0x1DCC, 0x1DD1, 0x1DD2, 0x1DD3, 0x1DD4, 0x1DD5,
    0x1DD6, 0x1DD7, 0x1DD8, 0x1DD9, 0x1DDA, 0x1DDB, 0x1DDC, 0x1DDD, 0x1DDE, 0x1DDF, 0x1DE0, 0x1DE1,
    0x1DE2, 0x1DE3, 0x1DE4, 0x1DE5, 0x1DE6, 0x1DFE, 0x20D0, 0x20D1, 0x20D4, 0x20D5, 0x20D6, 0x20D7,
    0x20DB, 0x20DC, 0x20E1, 0x20E7, 0x20E9, 0x20F0, 0x2CEF, 0x2CF0, 0x2CF1, 0x2DE0, 0x2DE1, 0x2DE2,
    0x2DE3, 0x2DE4, 0x2DE5, 0x2DE6, 0x2DE7, 0x2DE8, 0x2DE9, 0x2DEA, 0x2DEB, 0x2DEC, 0x2DED, 0x2DEE,
    0x2DEF, 0x2DF0, 0x2DF1, 0x2DF2, 0x2DF3, 0x2DF4, 0x2DF5, 0x2DF6, 0x2DF7, 0x2DF8, 0x2DF9, 0x2DFA,
    0x2DFB, 0x2DFC, 0x2DFD, 0x2DFE, 0x2DFF, 0xA66F, 0xA67C, 0xA67D, 0xA6F0, 0xA6F1, 0xA8E0, 0xA8E1,
    0xA8E2, 0xA8E3, 0xA8E4, 0xA8E5, 0xA8E6, 0xA8E7, 0xA8E8, 0xA8E9, 0xA8EA, 0xA8EB, 0xA8EC, 0xA8ED,
    0xA8EE, 0xA8EF, 0xA8F0, 0xA8F1, 0xAAB0, 0xAAB2, 0xAAB3, 0xAAB7, 0xAAB8, 0xAABE, 0xAABF, 0xAAC1,
    0xFE20, 0xFE21, 0xFE22, 0xFE23, 0xFE24, 0xFE25, 0xFE26, 0x10A0F, 0x10A38, 0x1D185, 0x1D186,
    0x1D187, 0x1D188, 0x1D189, 0x1D1AA, 0x1D1AB, 0x1D1AC, 0x1D1AD, 0x1D242, 0x1D243, 0x1D244,
];

pub(crate) fn decode_base64(input: &[u8]) -> Result<Vec<u8>, ()> {
    let mut out = Vec::with_capacity((input.len() * 3) / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for &b in input {
        if b == b'=' || b.is_ascii_whitespace() {
            continue;
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(()),
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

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
}

impl PromptBlockIndex {
    pub fn new() -> Self {
        Self {
            blocks: Vec::new(),
            next_id: 1,
            current_zone: SemanticZone::None,
        }
    }

    pub fn current_zone(&self) -> SemanticZone {
        self.current_zone
    }

    pub fn blocks(&self) -> &[PromptBlock] {
        &self.blocks
    }

    pub fn handle_osc133(&mut self, payload: &str, abs_row: usize) {
        let mut parts = payload.split(';');
        let marker = parts.next().unwrap_or("");
        match marker {
            "A" => {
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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KittyImage {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub format: KittyImageFormat,
    pub data: Vec<u8>,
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
    quiet: u8,
    width: u32,
    height: u32,
    cols: u16,
    rows: u16,
    source_x: u32,
    source_y: u32,
    source_w: u32,
    source_h: u32,
    offset_x: u32,
    offset_y: u32,
    z_index: i32,
    cursor_movement: u8,
    b64_buf: Vec<u8>,
}

/// Parses and stores Kitty Graphics Protocol (`APC G ...`) images and placements.
#[derive(Clone, Debug)]
pub struct KittyGraphicsStore {
    images: HashMap<u32, KittyImage>,
    insertion_order: VecDeque<u32>,
    placements: Vec<KittyPlacement>,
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

    pub fn storage_bytes(&self) -> usize {
        self.storage_bytes
    }

    pub fn set_max_storage_bytes(&mut self, limit: usize) {
        self.max_storage_bytes = limit;
        self.evict_to_fit(0);
    }

    pub fn take_replies(&mut self) -> Vec<Vec<u8>> {
        core::mem::take(&mut self.pending_replies)
    }

    fn push_reply(&mut self, id: u32, placement_id: u32, quiet: u8, is_err: bool, msg: &str) {
        if (is_err && quiet >= 2) || (!is_err && quiet >= 1) {
            return;
        }
        if id == 0 && placement_id == 0 {
            return;
        }
        let reply = if id != 0 && placement_id != 0 {
            format!("\x1b_Gi={id},p={placement_id};{msg}\x1b\\")
        } else if id != 0 {
            format!("\x1b_Gi={id};{msg}\x1b\\")
        } else {
            format!("\x1b_Gp={placement_id};{msg}\x1b\\")
        };
        self.pending_replies.push(reply.into_bytes());
    }

    fn remove_image(&mut self, id: u32) {
        if let Some(removed) = self.images.remove(&id) {
            self.storage_bytes = self.storage_bytes.saturating_sub(removed.data.len());
            self.insertion_order.retain(|&x| x != id);
        }
    }

    fn prune_unreferenced_images(&mut self, candidates: &[u32]) {
        for &img_id in candidates {
            if !self.placements.iter().any(|p| p.image_id == img_id) {
                self.remove_image(img_id);
            }
        }
    }

    fn evict_to_fit(&mut self, additional: usize) {
        while self.storage_bytes.saturating_add(additional) > self.max_storage_bytes {
            let Some(oldest_id) = self.insertion_order.pop_front() else {
                break;
            };
            if let Some(removed) = self.images.remove(&oldest_id) {
                self.storage_bytes = self.storage_bytes.saturating_sub(removed.data.len());
                self.placements.retain(|p| p.image_id != oldest_id);
            }
        }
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
        let mut quiet = 0u8;
        let mut id = 0u32;
        let mut explicit_id = false;
        let mut placement_id = 0u32;
        let mut width = 0u32;
        let mut height = 0u32;
        let mut cols = 0u16;
        let mut rows = 0u16;
        let mut source_x = 0u32;
        let mut source_y = 0u32;
        let mut source_w = 0u32;
        let mut source_h = 0u32;
        let mut offset_x = 0u32;
        let mut offset_y = 0u32;
        let mut z_index = 0i32;
        let mut cursor_movement = 0u8;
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
                    "c" => cols = v.parse().unwrap_or(0),
                    "r" => rows = v.parse().unwrap_or(0),
                    "x" => source_x = v.parse().unwrap_or(0),
                    "y" => source_y = v.parse().unwrap_or(0),
                    "w" => source_w = v.parse().unwrap_or(0),
                    "h" => source_h = v.parse().unwrap_or(0),
                    "X" => offset_x = v.parse().unwrap_or(0),
                    "Y" => offset_y = v.parse().unwrap_or(0),
                    "z" => z_index = v.parse().unwrap_or(0),
                    "C" => cursor_movement = v.parse().unwrap_or(0),
                    "m" => more = v == "1",
                    "d" => delete_target = v.as_bytes().first().copied(),
                    _ => {}
                }
            }
        }

        if action == b'd' {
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
            pending.b64_buf.extend_from_slice(data_b64);
            if more {
                return;
            }
            let finished = self.pending.take().unwrap();
            self.finalize_upload(finished, cursor_abs_row, cursor_col);
            return;
        }

        if id == 0 && action != b'q' {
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
            quiet,
            width,
            height,
            cols,
            rows,
            source_x,
            source_y,
            source_w,
            source_h,
            offset_x,
            offset_y,
            z_index,
            cursor_movement,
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

    fn finalize_upload(&mut self, upload: PendingKittyUpload, abs_row: usize, col: u16) {
        if upload.action == b'p' {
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
            if upload.explicit_id || upload.action == b'q' {
                self.push_reply(upload.id, upload.placement_id, upload.quiet, false, "OK");
            }
            return;
        }

        let decoded = match decode_base64(&upload.b64_buf) {
            Ok(d) => d,
            Err(()) => {
                self.push_reply(
                    upload.id,
                    upload.placement_id,
                    upload.quiet,
                    true,
                    "EINVAL:invalid base64",
                );
                return;
            }
        };

        let payload = if upload.compression == b'z' {
            let cap = self.max_storage_bytes.min(64 * 1024 * 1024);
            match decompress_zlib(&decoded, cap) {
                Ok(inflated) => inflated,
                Err(_) => {
                    self.push_reply(
                        upload.id,
                        upload.placement_id,
                        upload.quiet,
                        true,
                        "EINVAL:invalid zlib payload",
                    );
                    return;
                }
            }
        } else if upload.compression != 0 {
            self.push_reply(
                upload.id,
                upload.placement_id,
                upload.quiet,
                true,
                "ENOTSUP:unsupported compression",
            );
            return;
        } else {
            decoded
        };

        if upload.action == b'q' {
            if upload.explicit_id || upload.action == b'q' {
                self.push_reply(upload.id, upload.placement_id, upload.quiet, false, "OK");
            }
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
        self.evict_to_fit(payload.len());

        let image = KittyImage {
            id: upload.id,
            width: upload.width,
            height: upload.height,
            format: upload.format,
            data: payload,
        };
        self.storage_bytes = self.storage_bytes.saturating_add(image.data.len());
        self.images.insert(upload.id, image);
        self.insertion_order.push_back(upload.id);

        if upload.action == b'T' {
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
        if upload.explicit_id || upload.action == b'q' {
            self.push_reply(upload.id, upload.placement_id, upload.quiet, false, "OK");
        }
    }
}

fn decode_base64(input: &[u8]) -> Result<Vec<u8>, ()> {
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

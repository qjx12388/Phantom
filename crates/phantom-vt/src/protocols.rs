use std::collections::HashMap;

use bitflags::bitflags;
use serde::{Deserialize, Serialize};

use crate::page::SemanticZone;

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

/// Encodes a key event using Kitty keyboard protocol (when active) or standard xterm/VT sequences.
pub fn encode_key_event(
    key: TermKey,
    mods: KeyMods,
    kind: KeyEventKind,
    kitty_flags: KittyKeyboardFlags,
    app_cursor_keys: bool,
) -> Option<Vec<u8>> {
    if kind == KeyEventKind::Release && !kitty_flags.contains(KittyKeyboardFlags::REPORT_EVENTS) {
        return None;
    }

    let mod_param = 1 + mods.bits();
    let use_kitty_events =
        kitty_flags.contains(KittyKeyboardFlags::REPORT_EVENTS) && kind != KeyEventKind::Press;

    if (kitty_flags.contains(KittyKeyboardFlags::DISAMBIGUATE)
        || kitty_flags.contains(KittyKeyboardFlags::REPORT_ALL_KEYS))
        && let Some(code) = kitty_codepoint(key)
    {
        let needs_csi_u = kitty_flags.contains(KittyKeyboardFlags::REPORT_ALL_KEYS)
            || use_kitty_events
            || !mods.is_empty()
            || matches!(key, TermKey::Escape);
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
            if mod_param > 1 || use_kitty_events {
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
            out.push('u');
            return Some(out.into_bytes());
        }
    }

    if kind == KeyEventKind::Release {
        return None;
    }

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
            if mod_param == 1 {
                let prefix = if app_cursor_keys { b"\x1bO" } else { b"\x1b[" };
                buf.extend_from_slice(prefix);
                buf.push(suffix as u8);
            } else {
                buf.extend_from_slice(format!("\x1b[1;{mod_param}{suffix}").as_bytes());
            }
        }
        TermKey::Insert => push_tilde(&mut buf, 2, mod_param),
        TermKey::Delete => push_tilde(&mut buf, 3, mod_param),
        TermKey::PageUp => push_tilde(&mut buf, 5, mod_param),
        TermKey::PageDown => push_tilde(&mut buf, 6, mod_param),
        TermKey::F(n) => match n {
            1..=4 => {
                let ch = (b'P' + (n - 1)) as char;
                if mod_param == 1 {
                    buf.extend_from_slice(format!("\x1bO{ch}").as_bytes());
                } else {
                    buf.extend_from_slice(format!("\x1b[1;{mod_param}{ch}").as_bytes());
                }
            }
            5 => push_tilde(&mut buf, 15, mod_param),
            6 => push_tilde(&mut buf, 17, mod_param),
            7 => push_tilde(&mut buf, 18, mod_param),
            8 => push_tilde(&mut buf, 19, mod_param),
            9 => push_tilde(&mut buf, 20, mod_param),
            10 => push_tilde(&mut buf, 21, mod_param),
            11 => push_tilde(&mut buf, 23, mod_param),
            12 => push_tilde(&mut buf, 24, mod_param),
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
                {
                    let b = ctrl_byte?;
                    if mods.contains(KeyMods::ALT) {
                        buf.push(0x1b);
                    }
                    buf.push(b);
                }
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

fn push_tilde(buf: &mut Vec<u8>, code: u8, mod_param: u8) {
    if mod_param == 1 {
        buf.extend_from_slice(format!("\x1b[{code}~").as_bytes());
    } else {
        buf.extend_from_slice(format!("\x1b[{code};{mod_param}~").as_bytes());
    }
}

fn kitty_codepoint(key: TermKey) -> Option<u32> {
    match key {
        TermKey::Char(c) => Some(c.to_ascii_lowercase() as u32),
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
    pub abs_row: usize,
    pub col: u16,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Clone, Debug, Default)]
struct PendingKittyUpload {
    id: u32,
    action: u8,
    format: KittyImageFormat,
    width: u32,
    height: u32,
    cols: u16,
    rows: u16,
    b64_buf: Vec<u8>,
}

/// Parses and stores Kitty Graphics Protocol (`APC G ...`) images and placements.
#[derive(Clone, Debug, Default)]
pub struct KittyGraphicsStore {
    images: HashMap<u32, KittyImage>,
    placements: Vec<KittyPlacement>,
    pending: Option<PendingKittyUpload>,
    next_auto_id: u32,
}

impl KittyGraphicsStore {
    pub fn new() -> Self {
        Self {
            images: HashMap::new(),
            placements: Vec::new(),
            pending: None,
            next_auto_id: 1,
        }
    }

    pub fn images(&self) -> &HashMap<u32, KittyImage> {
        &self.images
    }

    pub fn placements(&self) -> &[KittyPlacement] {
        &self.placements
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
        let mut id = 0u32;
        let mut width = 0u32;
        let mut height = 0u32;
        let mut cols = 0u16;
        let mut rows = 0u16;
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
                    "i" => id = v.parse().unwrap_or(0),
                    "s" => width = v.parse().unwrap_or(0),
                    "v" => height = v.parse().unwrap_or(0),
                    "c" => cols = v.parse().unwrap_or(0),
                    "r" => rows = v.parse().unwrap_or(0),
                    "m" => more = v == "1",
                    "d" => delete_target = v.as_bytes().first().copied(),
                    _ => {}
                }
            }
        }

        if action == b'd' {
            match delete_target {
                Some(b'i') if id != 0 => {
                    self.placements.retain(|p| p.image_id != id);
                    self.images.remove(&id);
                }
                _ => {
                    self.placements.clear();
                    self.images.clear();
                }
            }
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

        if id == 0 {
            id = self.next_auto_id;
            self.next_auto_id = self.next_auto_id.wrapping_add(1).max(1);
        }

        let mut upload = PendingKittyUpload {
            id,
            action,
            format,
            width,
            height,
            cols,
            rows,
            b64_buf: data_b64.to_vec(),
        };

        if more {
            self.pending = Some(upload);
        } else {
            upload.b64_buf.truncate(16 * 1024 * 1024);
            self.finalize_upload(upload, cursor_abs_row, cursor_col);
        }
    }

    fn finalize_upload(&mut self, upload: PendingKittyUpload, abs_row: usize, col: u16) {
        if upload.action == b'p' {
            self.placements.push(KittyPlacement {
                image_id: upload.id,
                abs_row,
                col,
                cols: upload.cols,
                rows: upload.rows,
            });
            return;
        }

        let Ok(decoded) = decode_base64(&upload.b64_buf) else {
            return;
        };
        let image = KittyImage {
            id: upload.id,
            width: upload.width,
            height: upload.height,
            format: upload.format,
            data: decoded,
        };
        self.images.insert(upload.id, image);

        if upload.action == b'T' {
            self.placements.push(KittyPlacement {
                image_id: upload.id,
                abs_row,
                col,
                cols: upload.cols,
                rows: upload.rows,
            });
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

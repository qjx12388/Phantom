use std::collections::HashMap;

use bitflags::bitflags;
use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

/// Mask for the 21-bit Unicode scalar value (or GraphemeId) inside `Cell::payload`.
pub const PAYLOAD_CODEPOINT_MASK: u32 = 0x001F_FFFF;
pub const FLAG_WIDE: u32 = 1 << 21;
pub const FLAG_WIDE_SPACER: u32 = 1 << 22;
pub const FLAG_GRAPHEME: u32 = 1 << 23;
pub const FLAG_HYPERLINK: u32 = 1 << 24;
pub const FLAG_PROTECTED: u32 = 1 << 25;
pub const FLAG_COMPLEX: u32 = 1 << 26;

/// Compact 8-byte terminal cell designed for cache locality and fast SIMD initialization.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Pod, Zeroable)]
pub struct Cell {
    /// Bits 0..21: Unicode scalar value or GraphemeId (when `FLAG_GRAPHEME` is set).
    /// Bits 21..32: Cell structural flags.
    pub payload: u32,
    /// Interned index into `StyleTable` (`0` = `Style::default()`).
    pub style_id: u16,
    /// Optional `HyperlinkPool` ID (when `FLAG_HYPERLINK` is set; `0` = none).
    pub extra: u16,
}

const _: () = assert!(core::mem::size_of::<Cell>() == 8);

impl Default for Cell {
    #[inline]
    fn default() -> Self {
        Self::blank(0)
    }
}

impl Cell {
    /// Blank space cell with the given interned style.
    #[inline]
    pub const fn blank(style_id: u16) -> Self {
        Self {
            payload: b' ' as u32,
            style_id,
            extra: 0,
        }
    }

    /// Single printable ASCII cell (0x20..=0x7E) with zero extra lookup.
    #[inline]
    pub const fn ascii(byte: u8, style_id: u16, hyperlink_id: u16) -> Self {
        let flags = if hyperlink_id != 0 { FLAG_HYPERLINK } else { 0 };
        Self {
            payload: (byte as u32) | flags,
            style_id,
            extra: hyperlink_id,
        }
    }

    /// Single Unicode scalar cell.
    #[inline]
    pub fn from_char(ch: char, style_id: u16, wide: bool, hyperlink_id: u16) -> Self {
        let mut flags = if !ch.is_ascii() { FLAG_COMPLEX } else { 0 };
        if wide {
            flags |= FLAG_WIDE;
        }
        if hyperlink_id != 0 {
            flags |= FLAG_HYPERLINK;
        }
        Self {
            payload: (ch as u32) | flags,
            style_id,
            extra: hyperlink_id,
        }
    }

    /// Trailing spacer cell placed immediately after a double-width character.
    #[inline]
    pub const fn wide_spacer(style_id: u16, hyperlink_id: u16) -> Self {
        let mut flags = FLAG_WIDE_SPACER;
        if hyperlink_id != 0 {
            flags |= FLAG_HYPERLINK;
        }
        Self {
            payload: (b' ' as u32) | flags,
            style_id,
            extra: hyperlink_id,
        }
    }

    /// Grapheme cluster reference cell (payload bits 0..21 index into `GraphemePool`).
    #[inline]
    pub const fn grapheme(id: u32, style_id: u16, wide: bool, hyperlink_id: u16) -> Self {
        let mut flags = FLAG_GRAPHEME | FLAG_COMPLEX;
        if wide {
            flags |= FLAG_WIDE;
        }
        if hyperlink_id != 0 {
            flags |= FLAG_HYPERLINK;
        }
        Self {
            payload: (id & PAYLOAD_CODEPOINT_MASK) | flags,
            style_id,
            extra: hyperlink_id,
        }
    }

    #[inline]
    pub const fn is_wide(self) -> bool {
        (self.payload & FLAG_WIDE) != 0
    }

    #[inline]
    pub const fn is_wide_spacer(self) -> bool {
        (self.payload & FLAG_WIDE_SPACER) != 0
    }

    #[inline]
    pub const fn is_grapheme(self) -> bool {
        (self.payload & FLAG_GRAPHEME) != 0
    }

    #[inline]
    pub const fn is_protected(self) -> bool {
        (self.payload & FLAG_PROTECTED) != 0
    }

    #[inline]
    pub const fn raw_value(self) -> u32 {
        self.payload & PAYLOAD_CODEPOINT_MASK
    }

    #[inline]
    pub fn as_char(self) -> Option<char> {
        if self.is_grapheme() || self.is_wide_spacer() {
            None
        } else {
            char::from_u32(self.raw_value())
        }
    }

    #[inline]
    pub const fn hyperlink_id(self) -> Option<u16> {
        if (self.payload & FLAG_HYPERLINK) != 0 && self.extra != 0 {
            Some(self.extra)
        } else {
            None
        }
    }

    #[inline]
    pub const fn is_empty_space(self) -> bool {
        !self.is_grapheme()
            && !self.is_wide()
            && !self.is_wide_spacer()
            && self.raw_value() == (b' ' as u32)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Color {
    #[default]
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UnderlineStyle {
    #[default]
    None = 0,
    Single = 1,
    Double = 2,
    Curly = 3,
    Dotted = 4,
    Dashed = 5,
}

bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub struct StyleFlags: u16 {
        const BOLD          = 1 << 0;
        const DIM           = 1 << 1;
        const ITALIC        = 1 << 2;
        const BLINK         = 1 << 3;
        const INVERSE       = 1 << 4;
        const HIDDEN        = 1 << 5;
        const STRIKETHROUGH = 1 << 6;
        const OVERLINE      = 1 << 7;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Style {
    pub fg: Color,
    pub bg: Color,
    pub underline_color: Color,
    pub underline: UnderlineStyle,
    pub flags: StyleFlags,
}

/// Interns unique `Style` combinations into compact `u16` IDs (`0` = `Style::default()`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StyleTable {
    styles: Vec<Style>,
    #[serde(skip)]
    lookup: HashMap<Style, u16>,
    #[serde(skip)]
    last_style: Style,
    #[serde(skip)]
    last_id: u16,
}

impl Default for StyleTable {
    fn default() -> Self {
        Self::new()
    }
}

impl StyleTable {
    pub fn new() -> Self {
        let default = Style::default();
        let mut lookup = HashMap::with_capacity(64);
        lookup.insert(default, 0);
        Self {
            styles: vec![default],
            lookup,
            last_style: default,
            last_id: 0,
        }
    }

    pub fn rebuild_index(&mut self) {
        self.lookup.clear();
        for (idx, style) in self.styles.iter().enumerate() {
            if let Ok(id) = u16::try_from(idx) {
                self.lookup.insert(*style, id);
            }
        }
        self.last_style = Style::default();
        self.last_id = 0;
    }

    #[inline]
    pub fn get(&self, id: u16) -> Style {
        self.styles.get(id as usize).copied().unwrap_or_default()
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.styles.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.styles.is_empty()
    }

    #[inline]
    pub fn intern(&mut self, style: Style) -> u16 {
        if style == Style::default() {
            return 0;
        }
        if style == self.last_style {
            return self.last_id;
        }
        if let Some(&id) = self.lookup.get(&style) {
            self.last_style = style;
            self.last_id = id;
            return id;
        }
        if self.styles.len() >= u16::MAX as usize {
            // Saturated fallback: reuse slot 0 rather than panicking on pathological SGR streams.
            return 0;
        }
        let id = self.styles.len() as u16;
        self.styles.push(style);
        self.lookup.insert(style, id);
        self.last_style = style;
        self.last_id = id;
        id
    }

    pub fn clear(&mut self) {
        self.styles.truncate(1);
        self.lookup.clear();
        self.lookup.insert(Style::default(), 0);
        self.last_style = Style::default();
        self.last_id = 0;
    }
}

/// Sparse storage for multi-codepoint grapheme clusters.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GraphemePool {
    clusters: Vec<String>,
    #[serde(skip)]
    lookup: HashMap<String, u32>,
}

impl GraphemePool {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn intern(&mut self, cluster: &str) -> u32 {
        if let Some(&id) = self.lookup.get(cluster) {
            return id;
        }
        let id = self.clusters.len() as u32;
        if id as usize <= PAYLOAD_CODEPOINT_MASK as usize {
            let owned = cluster.to_owned();
            self.lookup.insert(owned.clone(), id);
            self.clusters.push(owned);
            id
        } else {
            0
        }
    }

    #[inline]
    pub fn get(&self, id: u32) -> Option<&str> {
        self.clusters.get(id as usize).map(String::as_str)
    }

    pub fn rebuild_index(&mut self) {
        self.lookup.clear();
        for (idx, s) in self.clusters.iter().enumerate() {
            self.lookup.insert(s.clone(), idx as u32);
        }
    }

    pub fn clear(&mut self) {
        self.clusters.clear();
        self.lookup.clear();
    }
}

/// Stores OSC 8 hyperlinks keyed by 1-based `u16` ID (`0` reserved for no link).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HyperlinkPool {
    links: Vec<HyperlinkEntry>,
    #[serde(skip)]
    lookup: HashMap<(String, String), u16>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HyperlinkEntry {
    pub id_attr: String,
    pub uri: String,
}

impl HyperlinkPool {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn intern(&mut self, id_attr: &str, uri: &str) -> u16 {
        if uri.is_empty() {
            return 0;
        }
        let key = (id_attr.to_owned(), uri.to_owned());
        if let Some(&id) = self.lookup.get(&key) {
            return id;
        }
        if self.links.len() >= (u16::MAX as usize) - 1 {
            return 0;
        }
        let id = (self.links.len() + 1) as u16;
        self.lookup.insert(key, id);
        self.links.push(HyperlinkEntry {
            id_attr: id_attr.to_owned(),
            uri: uri.to_owned(),
        });
        id
    }

    pub fn get(&self, id: u16) -> Option<&HyperlinkEntry> {
        if id == 0 {
            None
        } else {
            self.links.get((id - 1) as usize)
        }
    }

    pub fn rebuild_index(&mut self) {
        self.lookup.clear();
        for (idx, entry) in self.links.iter().enumerate() {
            self.lookup
                .insert((entry.id_attr.clone(), entry.uri.clone()), (idx + 1) as u16);
        }
    }

    pub fn clear(&mut self) {
        self.links.clear();
        self.lookup.clear();
    }
}

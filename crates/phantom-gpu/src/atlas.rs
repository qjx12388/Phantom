use crate::builtin_glyphs::rasterize_builtin_glyph;
use std::collections::HashMap;

use cosmic_text::{
    Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style as FontStyle, SwashCache,
    SwashContent, Weight,
};

pub const INITIAL_ATLAS_SIZE: u32 = 512;
pub const MAX_ATLAS_SIZE: u32 = 2048;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AtlasGlyph {
    pub u: u16,
    pub v: u16,
    pub w: u16,
    pub h: u16,
    pub left: i16,
    pub top: i16,
    pub is_color: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellMetrics {
    pub cell_w: f32,
    pub cell_h: f32,
    pub baseline_y: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlyphKey {
    pub ch: char,
    pub style_bits: u8, // bit 0: bold, bit 1: italic
    pub ui_scale_px: u16,
}

#[derive(Clone, Debug)]
pub struct PendingUpload {
    pub is_color: bool,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

/// Simple shelf-based 2D texture packer supporting demand-paged growth.
#[derive(Clone, Debug)]
pub struct ShelfPacker {
    pub size: u32,
    cursor_x: u32,
    cursor_y: u32,
    shelf_h: u32,
}

impl ShelfPacker {
    pub fn new(size: u32) -> Self {
        Self {
            size,
            cursor_x: 1,
            cursor_y: 1,
            shelf_h: 0,
        }
    }

    pub fn alloc(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if w == 0 || h == 0 || w + 2 > self.size || h + 2 > self.size {
            return None;
        }
        if self.cursor_x + w + 1 > self.size {
            self.cursor_x = 1;
            self.cursor_y += self.shelf_h + 1;
            self.shelf_h = 0;
        }
        if self.cursor_y + h + 1 > self.size {
            return None;
        }
        let pos = (self.cursor_x, self.cursor_y);
        self.cursor_x += w + 1;
        self.shelf_h = self.shelf_h.max(h);
        Some(pos)
    }

    pub fn reset(&mut self, new_size: u32) {
        self.size = new_size;
        self.cursor_x = 1;
        self.cursor_y = 1;
        self.shelf_h = 0;
    }
}

/// Demand-paged glyph atlas with an O(1) `[Option<AtlasGlyph>; 512]` ASCII fast-path.
pub struct GlyphAtlas {
    font_system: FontSystem,
    swash_cache: SwashCache,
    font_family: String,
    cjk_family: Option<String>,
    primary_has_cjk: bool,
    font_size_px: f32,
    scale_factor: f32,
    cell_adjust: (f32, f32, f32, f32, f32, f32),
    metrics: CellMetrics,
    ascii_fast: [Option<AtlasGlyph>; 128 * 4],
    unicode_map: HashMap<GlyphKey, AtlasGlyph>,
    pub mask_packer: ShelfPacker,
    pub color_packer: ShelfPacker,
    pub color_atlas_allocated: bool,
    pub pending_uploads: Vec<PendingUpload>,
    pub mask_resized_to: Option<u32>,
    pub color_resized_to: Option<u32>,
}

impl GlyphAtlas {
    pub fn new(font_family: &str, font_size_pt: f32, scale_factor: f32) -> Self {
        let mut font_system = FontSystem::new();
        let resolved_family = resolve_monospace_family(&font_system, font_family);
        let cjk_family = resolve_cjk_family(&font_system);
        let swash_cache = SwashCache::new();
        let font_size_px = (font_size_pt * scale_factor).max(8.0);
        let primary_has_cjk =
            family_supports_char(&mut font_system, &resolved_family, '中', font_size_px);
        let metrics = compute_metrics(&mut font_system, &resolved_family, font_size_px);

        Self {
            font_system,
            swash_cache,
            font_family: resolved_family,
            cjk_family,
            primary_has_cjk,
            font_size_px,
            scale_factor,
            cell_adjust: (0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
            metrics,
            ascii_fast: [None; 128 * 4],
            unicode_map: HashMap::with_capacity(256),
            mask_packer: ShelfPacker::new(INITIAL_ATLAS_SIZE),
            color_packer: ShelfPacker::new(INITIAL_ATLAS_SIZE),
            color_atlas_allocated: false,
            pending_uploads: Vec::new(),
            mask_resized_to: None,
            color_resized_to: None,
        }
    }

    pub fn metrics(&self) -> CellMetrics {
        self.metrics
    }

    pub fn reconfigure(&mut self, font_family: &str, font_size_pt: f32, scale_factor: f32) -> bool {
        let resolved_family = resolve_monospace_family(&self.font_system, font_family);
        let new_px = (font_size_pt * scale_factor).max(8.0);
        if self.font_family == resolved_family
            && (self.font_size_px - new_px).abs() < 0.25
            && (self.scale_factor - scale_factor).abs() < 0.01
        {
            return false;
        }
        self.font_family = resolved_family;
        self.font_size_px = new_px;
        self.scale_factor = scale_factor;
        self.primary_has_cjk =
            family_supports_char(&mut self.font_system, &self.font_family, '中', new_px);
        let base = compute_metrics(&mut self.font_system, &self.font_family, new_px);
        self.metrics = apply_cell_adjust(base, self.cell_adjust, self.scale_factor);
        self.clear_cache();
        true
    }

    pub fn set_cell_adjust(
        &mut self,
        w_px: f32,
        w_pct: f32,
        h_px: f32,
        h_pct: f32,
        base_px: f32,
        base_pct: f32,
    ) -> bool {
        let next = (w_px, w_pct, h_px, h_pct, base_px, base_pct);
        let unchanged = (self.cell_adjust.0 - next.0).abs() < 0.01
            && (self.cell_adjust.1 - next.1).abs() < 0.01
            && (self.cell_adjust.2 - next.2).abs() < 0.01
            && (self.cell_adjust.3 - next.3).abs() < 0.01
            && (self.cell_adjust.4 - next.4).abs() < 0.01
            && (self.cell_adjust.5 - next.5).abs() < 0.01;
        if unchanged {
            return false;
        }
        self.cell_adjust = next;
        let base = compute_metrics(&mut self.font_system, &self.font_family, self.font_size_px);
        self.metrics = apply_cell_adjust(base, self.cell_adjust, self.scale_factor);
        self.clear_cache();
        true
    }

    pub fn clear_cache(&mut self) {
        self.ascii_fast = [None; 128 * 4];
        self.unicode_map.clear();
        self.mask_packer.reset(self.mask_packer.size);
        self.color_packer.reset(self.color_packer.size);
        self.pending_uploads.clear();
    }

    /// O(1) array lookup for printable ASCII; rasterizes lazily on first miss.
    #[inline]
    pub fn get_ascii(&mut self, byte: u8, bold: bool, italic: bool) -> Option<AtlasGlyph> {
        if !(0x21..=0x7E).contains(&byte) {
            return None;
        }
        let variant = (bold as usize) | ((italic as usize) << 1);
        let idx = (byte as usize) * 4 + variant;
        if let Some(entry) = self.ascii_fast[idx] {
            return Some(entry);
        }
        let glyph = self.rasterize_char(byte as char, bold, italic, self.font_size_px)?;
        self.ascii_fast[idx] = Some(glyph);
        Some(glyph)
    }

    pub fn get_char(
        &mut self,
        ch: char,
        bold: bool,
        italic: bool,
        custom_px: Option<f32>,
    ) -> Option<AtlasGlyph> {
        if custom_px.is_none() && ch.is_ascii() {
            return self.get_ascii(ch as u8, bold, italic);
        }
        if ch == ' ' || ch.is_control() {
            return None;
        }
        let px = custom_px.unwrap_or(self.font_size_px);
        let key = GlyphKey {
            ch,
            style_bits: (bold as u8) | ((italic as u8) << 1),
            ui_scale_px: px.round() as u16,
        };
        if let Some(&g) = self.unicode_map.get(&key) {
            return Some(g);
        }
        let g = if custom_px.is_none() {
            self.rasterize_builtin(ch)
                .or_else(|| self.rasterize_char(ch, bold, italic, px))?
        } else {
            self.rasterize_char(ch, bold, italic, px)?
        };
        self.unicode_map.insert(key, g);
        Some(g)
    }

    fn rasterize_builtin(&mut self, ch: char) -> Option<AtlasGlyph> {
        let w = self.metrics.cell_w.round().max(1.0) as u32;
        let h = self.metrics.cell_h.round().max(1.0) as u32;
        let data = rasterize_builtin_glyph(ch, w, h)?;
        let (u, v) = self.alloc_mask_slot(w, h)?;
        self.pending_uploads.push(PendingUpload {
            is_color: false,
            x: u,
            y: v,
            w,
            h,
            data,
        });
        Some(AtlasGlyph {
            u: u as u16,
            v: v as u16,
            w: w as u16,
            h: h as u16,
            left: 0,
            top: 0,
            is_color: false,
        })
    }

    pub fn measure_advance(&mut self, ch: char, px: f32) -> f32 {
        if ch == ' ' {
            return px * 0.45;
        }
        let mut buf = Buffer::new(&mut self.font_system, Metrics::new(px, px * 1.25));
        let mut s_buf = [0u8; 4];
        let s = ch.encode_utf8(&mut s_buf);
        let attrs = self.make_attrs_for(ch, false, false);
        buf.set_text(s, &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.font_system, false);
        buf.layout_runs()
            .next()
            .and_then(|r| r.glyphs.first())
            .map(|g| g.w)
            .unwrap_or(px * 0.58)
    }

    fn make_attrs_for(&self, ch: char, bold: bool, italic: bool) -> Attrs<'_> {
        let mut attrs = Attrs::new();
        if is_cjk_char(ch)
            && !self.primary_has_cjk
            && let Some(cjk) = &self.cjk_family
        {
            attrs = attrs.family(Family::Name(cjk));
        } else if !self.font_family.is_empty() {
            attrs = attrs.family(Family::Name(&self.font_family));
        } else {
            attrs = attrs.family(Family::Monospace);
        }
        if bold {
            attrs = attrs.weight(Weight::BOLD);
        }
        if italic {
            attrs = attrs.style(FontStyle::Italic);
        }
        attrs
    }

    fn rasterize_char(
        &mut self,
        ch: char,
        bold: bool,
        italic: bool,
        px: f32,
    ) -> Option<AtlasGlyph> {
        let is_cell_glyph = (px - self.font_size_px).abs() < 0.25;
        let line_h = if is_cell_glyph {
            self.metrics.cell_h
        } else {
            (px * 1.32).ceil()
        };
        let mut buf = Buffer::new(&mut self.font_system, Metrics::new(px, line_h));
        let mut tmp = [0u8; 4];
        let text = ch.encode_utf8(&mut tmp);
        let attrs = self.make_attrs_for(ch, bold, italic);
        buf.set_text(text, &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.font_system, false);

        let run = buf.layout_runs().next()?;
        let layout_glyph = run.glyphs.first()?;
        let phys = layout_glyph.physical((0.0, 0.0), 1.0);
        let img = self
            .swash_cache
            .get_image_uncached(&mut self.font_system, phys.cache_key)?;

        let w = img.placement.width;
        let h = img.placement.height;
        if w == 0 || h == 0 {
            return None;
        }

        let baseline = run.line_y;
        let (left, top) =
            if is_cell_glyph && is_cjk_char(ch) && !('\u{ff61}'..='\u{ffdc}').contains(&ch) {
                let max_left = (2.0 * self.metrics.cell_w - w as f32).max(0.0).round() as i32;
                let advance_pad = ((2.0 * self.metrics.cell_w - layout_glyph.w) * 0.5).max(0.0);
                let l =
                    (phys.x + img.placement.left + advance_pad.round() as i32).clamp(0, max_left);
                let max_top = (self.metrics.cell_h - h as f32).max(0.0).round() as i32;
                let t = (baseline as i32 - img.placement.top).clamp(0, max_top);
                (l as i16, t as i16)
            } else {
                (
                    (phys.x + img.placement.left) as i16,
                    (baseline as i32 - img.placement.top) as i16,
                )
            };

        match img.content {
            SwashContent::Color => {
                self.color_atlas_allocated = true;
                let (u, v) = self.alloc_color_slot(w, h)?;
                self.pending_uploads.push(PendingUpload {
                    is_color: true,
                    x: u,
                    y: v,
                    w,
                    h,
                    data: img.data,
                });
                Some(AtlasGlyph {
                    u: u as u16,
                    v: v as u16,
                    w: w as u16,
                    h: h as u16,
                    left,
                    top,
                    is_color: true,
                })
            }
            SwashContent::Mask => {
                let (u, v) = self.alloc_mask_slot(w, h)?;
                self.pending_uploads.push(PendingUpload {
                    is_color: false,
                    x: u,
                    y: v,
                    w,
                    h,
                    data: img.data,
                });
                Some(AtlasGlyph {
                    u: u as u16,
                    v: v as u16,
                    w: w as u16,
                    h: h as u16,
                    left,
                    top,
                    is_color: false,
                })
            }
            SwashContent::SubpixelMask => {
                // Convert RGB subpixel mask to luminance alpha so single-channel R8 atlas stays 256 KB.
                let alpha_bytes: Vec<u8> = img
                    .data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|px| ((px[0] as u16 + px[1] as u16 + px[2] as u16) / 3) as u8)
                    .collect();
                let (u, v) = self.alloc_mask_slot(w, h)?;
                self.pending_uploads.push(PendingUpload {
                    is_color: false,
                    x: u,
                    y: v,
                    w,
                    h,
                    data: alpha_bytes,
                });
                Some(AtlasGlyph {
                    u: u as u16,
                    v: v as u16,
                    w: w as u16,
                    h: h as u16,
                    left,
                    top,
                    is_color: false,
                })
            }
        }
    }

    fn alloc_mask_slot(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if let Some(pos) = self.mask_packer.alloc(w, h) {
            return Some(pos);
        }
        let next_size = (self.mask_packer.size * 2).min(MAX_ATLAS_SIZE);
        self.mask_packer.reset(next_size);
        self.ascii_fast = [None; 128 * 4];
        self.unicode_map.clear();
        self.mask_resized_to = Some(next_size);
        self.mask_packer.alloc(w, h)
    }

    fn alloc_color_slot(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if let Some(pos) = self.color_packer.alloc(w, h) {
            return Some(pos);
        }
        let next_size = (self.color_packer.size * 2).min(MAX_ATLAS_SIZE);
        self.color_packer.reset(next_size);
        self.unicode_map.retain(|_, g| !g.is_color);
        self.color_resized_to = Some(next_size);
        self.color_packer.alloc(w, h)
    }
}

fn resolve_monospace_family(font_system: &FontSystem, requested: &str) -> String {
    let has_family = |name: &str| {
        font_system.db().faces().any(|face| {
            face.families
                .iter()
                .any(|(fam, _)| fam.eq_ignore_ascii_case(name))
        })
    };

    if !requested.trim().is_empty() && has_family(requested.trim()) {
        return requested.trim().to_owned();
    }
    for fallback in [
        "JetBrainsMono Nerd Font",
        "JetBrains Mono",
        "SF Mono",
        "Menlo",
        "Monaco",
        "DejaVu Sans Mono",
        "Liberation Mono",
        "Consolas",
    ] {
        if has_family(fallback) {
            return fallback.to_owned();
        }
    }
    String::new()
}

pub fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x2e80..=0x303f
            | 0x3040..=0x30ff
            | 0x3100..=0x31ff
            | 0x3200..=0x4dbf
            | 0x4e00..=0x9fff
            | 0xf900..=0xfaff
            | 0xfe30..=0xfe4f
            | 0xff00..=0xffef
            | 0x20000..=0x2fa1f
    )
}

fn resolve_cjk_family(font_system: &FontSystem) -> Option<String> {
    const CANDIDATES: &[&str] = &[
        "PingFang SC",
        "Hiragino Sans GB",
        "STHeiti",
        "Songti SC",
        "Noto Sans CJK SC",
        "Source Han Sans SC",
        "Source Han Sans CN",
        "WenQuanYi Micro Hei",
        "Microsoft YaHei",
        "SimHei",
        "DengXian",
    ];
    for name in CANDIDATES {
        if font_system.db().faces().any(|face| {
            face.families
                .iter()
                .any(|(fam, _)| fam.eq_ignore_ascii_case(name))
        }) {
            return Some((*name).to_owned());
        }
    }
    None
}

fn family_supports_char(font_system: &mut FontSystem, family: &str, ch: char, px: f32) -> bool {
    if family.is_empty() {
        return false;
    }
    let mut buf = Buffer::new(font_system, Metrics::new(px, (px * 1.32).ceil()));
    let mut tmp = [0u8; 4];
    let attrs = Attrs::new().family(Family::Name(family));
    buf.set_text(ch.encode_utf8(&mut tmp), &attrs, Shaping::Advanced, None);
    buf.shape_until_scroll(font_system, false);
    let Some(glyph) = buf.layout_runs().next().and_then(|r| r.glyphs.first()) else {
        return false;
    };
    if glyph.glyph_id == 0 {
        return false;
    }
    font_system.db().face(glyph.font_id).is_some_and(|face| {
        face.families
            .iter()
            .any(|(fam, _)| fam.eq_ignore_ascii_case(family))
    })
}

fn compute_metrics(
    font_system: &mut FontSystem,
    font_family: &str,
    font_size_px: f32,
) -> CellMetrics {
    let line_h = (font_size_px * 1.32).ceil();
    let mut buf = Buffer::new(font_system, Metrics::new(font_size_px, line_h));
    let mut attrs = Attrs::new();
    attrs = if font_family.is_empty() {
        attrs.family(Family::Monospace)
    } else {
        attrs.family(Family::Name(font_family))
    };
    buf.set_text("M", &attrs, Shaping::Advanced, None);
    buf.shape_until_scroll(font_system, false);

    let (cell_w, baseline_y) = buf
        .layout_runs()
        .next()
        .map(|run| {
            let w = run
                .glyphs
                .first()
                .map(|g| g.w)
                .unwrap_or(font_size_px * 0.6);
            (w.ceil().max(4.0), run.line_y)
        })
        .unwrap_or((font_size_px * 0.6, font_size_px));

    CellMetrics {
        cell_w,
        cell_h: line_h,
        baseline_y,
    }
}

fn apply_cell_adjust(
    base: CellMetrics,
    adj: (f32, f32, f32, f32, f32, f32),
    scale: f32,
) -> CellMetrics {
    let (w_px, w_pct, h_px, h_pct, base_px, base_pct) = adj;
    CellMetrics {
        cell_w: (base.cell_w * (1.0 + w_pct / 100.0) + w_px * scale)
            .ceil()
            .max(4.0),
        cell_h: (base.cell_h * (1.0 + h_pct / 100.0) + h_px * scale)
            .ceil()
            .max(6.0),
        baseline_y: base.baseline_y * (1.0 + base_pct / 100.0) + base_px * scale,
    }
}

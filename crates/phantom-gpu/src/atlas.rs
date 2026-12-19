use std::collections::HashMap;

use cosmic_text::{
    Attrs, Buffer, Family, FeatureTag, FontFeatures, FontSystem, Metrics, Shaping,
    Style as FontStyle, SwashCache, SwashContent, Weight,
};

use crate::builtin_glyphs::rasterize_builtin_glyph_with_thickness;
use crate::style::RenderStyleOptions;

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

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ShapedRunKey {
    text: String,
    style_bits: u8,
    cell_count: usize,
    slice_count: usize,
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

/// Demand-paged glyph atlas with O(1) ASCII fast-path, shaped multi-cell ligature & grapheme
/// cluster support, style/fallback/codepoint-map font resolution, and stem thickening.
pub struct GlyphAtlas {
    font_system: FontSystem,
    swash_cache: SwashCache,
    font_family: String,
    font_family_fallbacks: Vec<String>,
    font_family_bold: Option<String>,
    font_family_italic: Option<String>,
    font_family_bold_italic: Option<String>,
    font_codepoint_map: Vec<(u32, u32, String)>,
    font_features_raw: Vec<String>,
    font_features: FontFeatures,
    ligatures: bool,
    font_thicken: bool,
    font_thicken_strength: u8,
    box_thickness_adjust: f32,
    cjk_family: Option<String>,
    primary_has_cjk: bool,
    font_size_px: f32,
    scale_factor: f32,
    cell_adjust: (f32, f32, f32, f32, f32, f32),
    metrics: CellMetrics,
    ascii_fast: [Option<AtlasGlyph>; 128 * 4],
    unicode_map: HashMap<GlyphKey, AtlasGlyph>,
    shaped_run_map: HashMap<ShapedRunKey, Vec<Option<AtlasGlyph>>>,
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
            font_family_fallbacks: Vec::new(),
            font_family_bold: None,
            font_family_italic: None,
            font_family_bold_italic: None,
            font_codepoint_map: Vec::new(),
            font_features_raw: Vec::new(),
            font_features: parse_font_features(&[], true),
            ligatures: true,
            font_thicken: false,
            font_thicken_strength: 255,
            box_thickness_adjust: 0.0,
            cjk_family,
            primary_has_cjk,
            font_size_px,
            scale_factor,
            cell_adjust: (0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
            metrics,
            ascii_fast: [None; 128 * 4],
            unicode_map: HashMap::with_capacity(256),
            shaped_run_map: HashMap::with_capacity(64),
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

    pub fn ligatures_enabled(&self) -> bool {
        self.ligatures
    }

    pub fn has_custom_font_features(&self) -> bool {
        !self.font_features_raw.is_empty()
    }

    pub fn box_thickness_adjust(&self) -> f32 {
        self.box_thickness_adjust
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

    pub fn set_box_thickness(&mut self, adjust_px: f32) -> bool {
        if (self.box_thickness_adjust - adjust_px).abs() < 0.01 {
            return false;
        }
        self.box_thickness_adjust = adjust_px;
        self.clear_cache();
        true
    }

    /// Applies typography fields from `RenderStyleOptions`, returning `true` if glyph caches were invalidated.
    pub fn apply_style_options(&mut self, opts: &RenderStyleOptions) -> bool {
        let resolved_fallbacks: Vec<String> = opts
            .font_family_fallbacks
            .iter()
            .filter_map(|f| resolve_existing_family(&self.font_system, f))
            .collect();
        let resolved_bold = opts
            .font_family_bold
            .as_deref()
            .and_then(|f| resolve_existing_family(&self.font_system, f));
        let resolved_italic = opts
            .font_family_italic
            .as_deref()
            .and_then(|f| resolve_existing_family(&self.font_system, f));
        let resolved_bi = opts
            .font_family_bold_italic
            .as_deref()
            .and_then(|f| resolve_existing_family(&self.font_system, f));
        let resolved_cpmap: Vec<(u32, u32, String)> = opts
            .font_codepoint_map
            .iter()
            .filter_map(|(s, e, fam)| {
                resolve_existing_family(&self.font_system, fam).map(|rf| (*s, *e, rf))
            })
            .collect();

        let unchanged = self.font_family_fallbacks == resolved_fallbacks
            && self.font_family_bold == resolved_bold
            && self.font_family_italic == resolved_italic
            && self.font_family_bold_italic == resolved_bi
            && self.font_codepoint_map == resolved_cpmap
            && self.font_features_raw == opts.font_features
            && self.ligatures == opts.ligatures
            && self.font_thicken == opts.font_thicken
            && self.font_thicken_strength == opts.font_thicken_strength
            && (self.box_thickness_adjust - opts.adjust_box_thickness).abs() < 0.01;

        if unchanged {
            return false;
        }

        self.font_family_fallbacks = resolved_fallbacks;
        self.font_family_bold = resolved_bold;
        self.font_family_italic = resolved_italic;
        self.font_family_bold_italic = resolved_bi;
        self.font_codepoint_map = resolved_cpmap;
        self.font_features_raw = opts.font_features.clone();
        self.font_features = parse_font_features(&opts.font_features, opts.ligatures);
        self.ligatures = opts.ligatures;
        self.font_thicken = opts.font_thicken;
        self.font_thicken_strength = opts.font_thicken_strength;
        self.box_thickness_adjust = opts.adjust_box_thickness;
        self.clear_cache();
        true
    }

    pub fn clear_cache(&mut self) {
        self.ascii_fast = [None; 128 * 4];
        self.unicode_map.clear();
        self.shaped_run_map.clear();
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

    /// Shapes a contiguous same-style multi-cell run (e.g., `->`, `!=`, `===`, `<=`, `|>`)
    /// with `Shaping::Advanced` and slices the rasterized result into `cell_count` per-cell
    /// atlas glyphs so cursor inversion, selection, and search highlights remain strictly per-cell.
    pub fn shape_run(
        &mut self,
        text: &str,
        cell_count: usize,
        bold: bool,
        italic: bool,
    ) -> Vec<Option<AtlasGlyph>> {
        if text.is_empty() || cell_count == 0 {
            return Vec::new();
        }
        let key = ShapedRunKey {
            text: text.to_owned(),
            style_bits: (bold as u8) | ((italic as u8) << 1),
            cell_count,
            slice_count: cell_count,
        };
        if let Some(cached) = self.shaped_run_map.get(&key) {
            return cached.clone();
        }
        let slices = self.rasterize_shaped_run(text, cell_count, cell_count, bold, italic);
        self.shaped_run_map.insert(key, slices.clone());
        slices
    }

    /// Shapes a multi-codepoint grapheme cluster (combining marks, variation selectors, ZWJ emoji,
    /// skin-tone modifiers, flag pairs) into a single `span_cols`-wide atlas glyph.
    pub fn shape_grapheme(
        &mut self,
        cluster: &str,
        span_cols: usize,
        bold: bool,
        italic: bool,
    ) -> Option<AtlasGlyph> {
        let span_cols = span_cols.max(1);
        if cluster.is_empty() {
            return None;
        }
        let key = ShapedRunKey {
            text: cluster.to_owned(),
            style_bits: (bold as u8) | ((italic as u8) << 1),
            cell_count: span_cols,
            slice_count: 1,
        };
        if let Some(cached) = self.shaped_run_map.get(&key) {
            return cached.first().copied().flatten();
        }
        let slices = self.rasterize_shaped_run(cluster, span_cols, 1, bold, italic);
        let result = slices.first().copied().flatten();
        self.shaped_run_map.insert(key, slices);
        result
    }

    fn rasterize_builtin(&mut self, ch: char) -> Option<AtlasGlyph> {
        let w = self.metrics.cell_w.round().max(1.0) as u32;
        let h = self.metrics.cell_h.round().max(1.0) as u32;
        let data = rasterize_builtin_glyph_with_thickness(ch, w, h, self.box_thickness_adjust)?;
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
        let family = self.resolve_family_for(ch, false, false, px);
        let mut buf = Buffer::new(&mut self.font_system, Metrics::new(px, px * 1.25));
        let mut s_buf = [0u8; 4];
        let s = ch.encode_utf8(&mut s_buf);
        let attrs = self.build_attrs(&family, false, false, false);
        buf.set_text(s, &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.font_system, false);
        buf.layout_runs()
            .next()
            .and_then(|r| r.glyphs.first())
            .map(|g| g.w)
            .unwrap_or(px * 0.58)
    }

    fn resolve_family_for(&mut self, ch: char, bold: bool, italic: bool, px: f32) -> String {
        let cp = ch as u32;
        for (start, end, fam) in &self.font_codepoint_map {
            if cp >= *start && cp <= *end {
                return fam.clone();
            }
        }
        if bold
            && italic
            && let Some(ref f) = self.font_family_bold_italic
        {
            if family_supports_char(&mut self.font_system, f, ch, px) {
                return f.clone();
            }
        } else if bold
            && let Some(ref f) = self.font_family_bold
        {
            if family_supports_char(&mut self.font_system, f, ch, px) {
                return f.clone();
            }
        } else if italic
            && let Some(ref f) = self.font_family_italic
            && family_supports_char(&mut self.font_system, f, ch, px)
        {
            return f.clone();
        }

        if !self.font_family.is_empty()
            && (ch.is_ascii()
                || (ch == '中' && self.primary_has_cjk)
                || family_supports_char(&mut self.font_system, &self.font_family, ch, px))
        {
            return self.font_family.clone();
        }

        for i in 0..self.font_family_fallbacks.len() {
            let fb = self.font_family_fallbacks[i].clone();
            if family_supports_char(&mut self.font_system, &fb, ch, px) {
                return fb;
            }
        }

        if is_cjk_char(ch)
            && !self.primary_has_cjk
            && let Some(ref cjk) = self.cjk_family
        {
            return cjk.clone();
        }

        self.font_family.clone()
    }

    fn build_attrs<'a>(
        &self,
        family_name: &'a str,
        bold: bool,
        italic: bool,
        apply_features: bool,
    ) -> Attrs<'a> {
        let mut attrs = Attrs::new();
        if !family_name.is_empty() {
            attrs = attrs.family(Family::Name(family_name));
        } else {
            attrs = attrs.family(Family::Monospace);
        }
        if bold {
            attrs = attrs.weight(Weight::BOLD);
        }
        if italic {
            attrs = attrs.style(FontStyle::Italic);
        }
        if apply_features {
            attrs = attrs.font_features(self.font_features.clone());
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
        let family = self.resolve_family_for(ch, bold, italic, px);
        let mut buf = Buffer::new(&mut self.font_system, Metrics::new(px, line_h));
        let mut tmp = [0u8; 4];
        let text = ch.encode_utf8(&mut tmp);
        let attrs = self.build_attrs(&family, bold, italic, is_cell_glyph);
        buf.set_text(text, &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.font_system, false);

        let run = buf.layout_runs().next()?;
        let layout_glyph = run.glyphs.first()?;
        let phys = layout_glyph.physical((0.0, 0.0), 1.0);
        let mut img = self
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
                if self.font_thicken && is_cell_glyph {
                    apply_font_thickening(&mut img.data, w, h, self.font_thicken_strength);
                }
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
                let mut alpha_bytes: Vec<u8> = img
                    .data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|px| ((px[0] as u16 + px[1] as u16 + px[2] as u16) / 3) as u8)
                    .collect();
                if self.font_thicken && is_cell_glyph {
                    apply_font_thickening(&mut alpha_bytes, w, h, self.font_thicken_strength);
                }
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

    fn rasterize_shaped_run(
        &mut self,
        text: &str,
        cell_count: usize,
        slice_count: usize,
        bold: bool,
        italic: bool,
    ) -> Vec<Option<AtlasGlyph>> {
        let cell_w = self.metrics.cell_w.round().max(1.0) as u32;
        let canvas_w = (cell_count as u32).saturating_mul(cell_w).max(1);
        let canvas_h = self.metrics.cell_h.round().max(1.0) as u32;
        let first_ch = text.chars().next().unwrap_or(' ');
        let family = self.resolve_family_for(first_ch, bold, italic, self.font_size_px);

        let mut buf = Buffer::new(
            &mut self.font_system,
            Metrics::new(self.font_size_px, self.metrics.cell_h),
        );
        let attrs = self.build_attrs(&family, bold, italic, true);
        buf.set_text(text, &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.font_system, false);

        let Some(run) = buf.layout_runs().next() else {
            return vec![None; slice_count];
        };

        let baseline = run.line_y;
        let mut rendered = Vec::with_capacity(run.glyphs.len());
        let mut has_color = false;
        let mut max_glyph_x = 0i32;

        for g in run.glyphs {
            let phys = g.physical((0.0, 0.0), 1.0);
            let Some(img) = self
                .swash_cache
                .get_image_uncached(&mut self.font_system, phys.cache_key)
            else {
                continue;
            };
            if img.placement.width == 0 || img.placement.height == 0 {
                continue;
            }
            if matches!(img.content, SwashContent::Color) {
                has_color = true;
            }
            let gx = phys.x + img.placement.left;
            let gy = baseline.round() as i32 - img.placement.top;
            max_glyph_x = max_glyph_x.max(gx + img.placement.width as i32);
            rendered.push((gx, gy, img));
        }

        if rendered.is_empty() {
            return vec![None; slice_count];
        }

        // Center narrow single-grapheme wide glyphs (e.g., wide emoji) inside their span.
        let shift_x = if slice_count == 1 && cell_count > 1 && max_glyph_x < canvas_w as i32 {
            ((canvas_w as i32 - max_glyph_x) / 2).max(0)
        } else {
            0
        };

        if has_color {
            let mut canvas = vec![0u8; (canvas_w * canvas_h * 4) as usize];
            for (gx, gy, img) in rendered {
                blit_to_rgba(&mut canvas, canvas_w, canvas_h, gx + shift_x, gy, &img);
            }
            self.color_atlas_allocated = true;
            self.upload_sliced_canvas(canvas, canvas_w, canvas_h, slice_count, true)
        } else {
            let mut canvas = vec![0u8; (canvas_w * canvas_h) as usize];
            for (gx, gy, img) in rendered {
                blit_to_mask(&mut canvas, canvas_w, canvas_h, gx + shift_x, gy, &img);
            }
            if self.font_thicken {
                apply_font_thickening(&mut canvas, canvas_w, canvas_h, self.font_thicken_strength);
            }
            self.upload_sliced_canvas(canvas, canvas_w, canvas_h, slice_count, false)
        }
    }

    fn upload_sliced_canvas(
        &mut self,
        canvas: Vec<u8>,
        canvas_w: u32,
        canvas_h: u32,
        slice_count: usize,
        is_color: bool,
    ) -> Vec<Option<AtlasGlyph>> {
        let bpp = if is_color { 4u32 } else { 1u32 };
        let base_slice_w = (canvas_w / slice_count.max(1) as u32).max(1);

        // Retry once if allocating one of the slices forced an atlas grow & packer reset.
        for _attempt in 0..2 {
            let mut results = Vec::with_capacity(slice_count);
            let mut pending_batch = Vec::with_capacity(slice_count);
            let prev_mask_resize = self.mask_resized_to;
            let prev_color_resize = self.color_resized_to;
            let mut resized = false;

            for i in 0..slice_count {
                let x0 = (i as u32) * base_slice_w;
                let sw = if i + 1 == slice_count {
                    canvas_w.saturating_sub(x0)
                } else {
                    base_slice_w.min(canvas_w.saturating_sub(x0))
                };
                if sw == 0 {
                    results.push(None);
                    continue;
                }
                let mut slice_data = Vec::with_capacity((sw * canvas_h * bpp) as usize);
                let mut any_visible = false;
                for row in 0..canvas_h {
                    let row_start = ((row * canvas_w + x0) * bpp) as usize;
                    let row_end = row_start + (sw * bpp) as usize;
                    let seg = &canvas[row_start..row_end];
                    if !any_visible {
                        any_visible = if is_color {
                            seg.as_chunks::<4>().0.iter().any(|p| p[3] > 0)
                        } else {
                            seg.iter().any(|&a| a > 0)
                        };
                    }
                    slice_data.extend_from_slice(seg);
                }
                if !any_visible {
                    results.push(None);
                    continue;
                }

                let pos = if is_color {
                    self.alloc_color_slot(sw, canvas_h)
                } else {
                    self.alloc_mask_slot(sw, canvas_h)
                };
                if self.mask_resized_to != prev_mask_resize
                    || self.color_resized_to != prev_color_resize
                {
                    resized = true;
                    break;
                }
                let Some((u, v)) = pos else {
                    results.push(None);
                    continue;
                };
                pending_batch.push(PendingUpload {
                    is_color,
                    x: u,
                    y: v,
                    w: sw,
                    h: canvas_h,
                    data: slice_data,
                });
                results.push(Some(AtlasGlyph {
                    u: u as u16,
                    v: v as u16,
                    w: sw as u16,
                    h: canvas_h as u16,
                    left: 0,
                    top: 0,
                    is_color,
                }));
            }

            if !resized {
                self.pending_uploads.extend(pending_batch);
                return results;
            }
        }
        vec![None; slice_count]
    }

    fn alloc_mask_slot(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if let Some(pos) = self.mask_packer.alloc(w, h) {
            return Some(pos);
        }
        let next_size = (self.mask_packer.size * 2).min(MAX_ATLAS_SIZE);
        self.mask_packer.reset(next_size);
        self.ascii_fast = [None; 128 * 4];
        self.unicode_map.clear();
        self.shaped_run_map.clear();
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
        self.shaped_run_map
            .retain(|_, v| v.iter().all(|og| og.is_none_or(|g| !g.is_color)));
        self.color_resized_to = Some(next_size);
        self.color_packer.alloc(w, h)
    }
}

/// Parses Ghostty `font-feature` strings (e.g. `"-calt"`, `"+ss01"`, `"liga=0"`, `"cv01=2"`)
/// combined with the `ligatures` toggle into `cosmic_text::FontFeatures`.
pub fn parse_font_features(features: &[String], ligatures: bool) -> FontFeatures {
    let mut ff = FontFeatures::new();
    if !ligatures {
        ff.disable(FeatureTag::STANDARD_LIGATURES);
        ff.disable(FeatureTag::CONTEXTUAL_LIGATURES);
        ff.disable(FeatureTag::CONTEXTUAL_ALTERNATES);
        ff.disable(FeatureTag::DISCRETIONARY_LIGATURES);
    } else {
        ff.enable(FeatureTag::STANDARD_LIGATURES);
        ff.enable(FeatureTag::CONTEXTUAL_LIGATURES);
        ff.enable(FeatureTag::CONTEXTUAL_ALTERNATES);
    }

    for raw in features {
        let s = raw.trim();
        if s.is_empty() {
            continue;
        }
        let (tag_str, val): (&str, u32) = if let Some(rest) = s.strip_prefix('-') {
            (rest.trim(), 0)
        } else if let Some(rest) = s.strip_prefix('+') {
            (rest.trim(), 1)
        } else if let Some((k, v)) = s.split_once('=') {
            (k.trim(), v.trim().parse::<u32>().unwrap_or(1))
        } else {
            (s, 1)
        };
        let bytes = tag_str.as_bytes();
        if bytes.len() == 4 {
            let tag = FeatureTag::new(&[bytes[0], bytes[1], bytes[2], bytes[3]]);
            ff.set(tag, val);
        }
    }
    ff
}

/// Applies stem darkening and soft horizontal dilation to an R8 alpha glyph mask.
/// Guaranteed to be monotonically non-decreasing (`out[i] >= in[i]`).
pub fn apply_font_thickening(data: &mut [u8], w: u32, h: u32, strength: u8) {
    if strength == 0 || w == 0 || h == 0 || data.len() < (w * h) as usize {
        return;
    }
    let s = (strength as f32) / 255.0;
    let gamma = (1.0 - 0.35 * s).max(0.5);
    let neighbor_weight = 0.35 * s;
    let src = data.to_vec();
    let wi = w as usize;
    let hi = h as usize;

    for y in 0..hi {
        let row_off = y * wi;
        for x in 0..wi {
            let orig = src[row_off + x] as f32 / 255.0;
            let left = if x > 0 {
                src[row_off + x - 1] as f32 / 255.0
            } else {
                0.0
            };
            let right = if x + 1 < wi {
                src[row_off + x + 1] as f32 / 255.0
            } else {
                0.0
            };
            let dilated = orig.max(left * neighbor_weight).max(right * neighbor_weight);
            let darkened = dilated.powf(gamma).max(orig);
            data[row_off + x] = (darkened * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
}

fn blit_to_mask(
    canvas: &mut [u8],
    cw: u32,
    ch: u32,
    dst_x: i32,
    dst_y: i32,
    img: &cosmic_text::SwashImage,
) {
    let gw = img.placement.width as i32;
    let gh = img.placement.height as i32;
    for sy in 0..gh {
        let dy = dst_y + sy;
        if dy < 0 || dy >= ch as i32 {
            continue;
        }
        for sx in 0..gw {
            let dx = dst_x + sx;
            if dx < 0 || dx >= cw as i32 {
                continue;
            }
            let src_idx = (sy * gw + sx) as usize;
            let alpha = match img.content {
                SwashContent::Mask => img.data.get(src_idx).copied().unwrap_or(0),
                SwashContent::SubpixelMask => {
                    let o = src_idx * 4;
                    if o + 2 < img.data.len() {
                        ((img.data[o] as u16 + img.data[o + 1] as u16 + img.data[o + 2] as u16) / 3)
                            as u8
                    } else {
                        0
                    }
                }
                SwashContent::Color => img.data.get(src_idx * 4 + 3).copied().unwrap_or(0),
            };
            if alpha == 0 {
                continue;
            }
            let dst_idx = (dy as u32 * cw + dx as u32) as usize;
            let d = canvas[dst_idx] as u32;
            let s = alpha as u32;
            canvas[dst_idx] = (s + (d * (255 - s) + 127) / 255).min(255) as u8;
        }
    }
}

fn blit_to_rgba(
    canvas: &mut [u8],
    cw: u32,
    ch: u32,
    dst_x: i32,
    dst_y: i32,
    img: &cosmic_text::SwashImage,
) {
    let gw = img.placement.width as i32;
    let gh = img.placement.height as i32;
    for sy in 0..gh {
        let dy = dst_y + sy;
        if dy < 0 || dy >= ch as i32 {
            continue;
        }
        for sx in 0..gw {
            let dx = dst_x + sx;
            if dx < 0 || dx >= cw as i32 {
                continue;
            }
            let src_idx = (sy * gw + sx) as usize;
            let (sr, sg, sb, sa) = match img.content {
                SwashContent::Color => {
                    let o = src_idx * 4;
                    if o + 3 >= img.data.len() {
                        continue;
                    }
                    (img.data[o], img.data[o + 1], img.data[o + 2], img.data[o + 3])
                }
                SwashContent::Mask => {
                    let a = img.data.get(src_idx).copied().unwrap_or(0);
                    (255, 255, 255, a)
                }
                SwashContent::SubpixelMask => {
                    let o = src_idx * 4;
                    if o + 2 >= img.data.len() {
                        continue;
                    }
                    let a = ((img.data[o] as u16 + img.data[o + 1] as u16 + img.data[o + 2] as u16)
                        / 3) as u8;
                    (255, 255, 255, a)
                }
            };
            if sa == 0 {
                continue;
            }
            let di = ((dy as u32 * cw + dx as u32) * 4) as usize;
            let sa_f = sa as f32 / 255.0;
            let da_f = canvas[di + 3] as f32 / 255.0;
            let out_a = sa_f + da_f * (1.0 - sa_f);
            if out_a > 1e-5 {
                let blend = |s: u8, d: u8| -> u8 {
                    let sf = s as f32 / 255.0;
                    let df = d as f32 / 255.0;
                    (((sf * sa_f + df * da_f * (1.0 - sa_f)) / out_a) * 255.0)
                        .round()
                        .clamp(0.0, 255.0) as u8
                };
                canvas[di] = blend(sr, canvas[di]);
                canvas[di + 1] = blend(sg, canvas[di + 1]);
                canvas[di + 2] = blend(sb, canvas[di + 2]);
                canvas[di + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

fn resolve_existing_family(font_system: &FontSystem, requested: &str) -> Option<String> {
    let trimmed = requested.trim();
    if trimmed.is_empty() {
        return None;
    }
    font_system
        .db()
        .faces()
        .any(|face| {
            face.families
                .iter()
                .any(|(fam, _)| fam.eq_ignore_ascii_case(trimmed))
        })
        .then(|| trimmed.to_owned())
}

fn resolve_monospace_family(font_system: &FontSystem, requested: &str) -> String {
    if let Some(found) = resolve_existing_family(font_system, requested) {
        return found;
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
        if let Some(found) = resolve_existing_family(font_system, fallback) {
            return found;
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
        if let Some(found) = resolve_existing_family(font_system, name) {
            return Some(found);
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

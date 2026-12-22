use std::collections::{BTreeMap, HashMap};

use cosmic_text::{
    Attrs, Buffer, CacheKey, CacheKeyFlags, Family, FeatureTag, FontFeatures, FontSystem, Metrics,
    Shaping, Style as FontStyle, SwashCache, SwashContent, SwashImage, Weight,
};
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::zeno::{Angle, Format, Transform, Vector};

use crate::builtin_glyphs::rasterize_builtin_glyph_with_thickness;
use crate::style::RenderStyleOptions;

pub const INITIAL_ATLAS_SIZE: u32 = 512;
pub const MAX_ATLAS_SIZE: u32 = 2048;
pub const DEFAULT_BUNDLED_FONT_FAMILY: &str = "JetBrains Mono";
pub const BUNDLED_SYMBOLS_FONT_FAMILY: &str = "Symbols Nerd Font Mono";

const EMBEDDED_JETBRAINS_MONO: &[u8] =
    include_bytes!("../../../assets/fonts/JetBrainsMono[wght].ttf");
const EMBEDDED_JETBRAINS_MONO_ITALIC: &[u8] =
    include_bytes!("../../../assets/fonts/JetBrainsMono-Italic[wght].ttf");
const EMBEDDED_SYMBOLS_NERD_FONT: &[u8] =
    include_bytes!("../../../assets/fonts/SymbolsNerdFontMono-Regular.ttf");

fn load_embedded_fonts(font_system: &mut FontSystem) {
    let db = font_system.db_mut();
    db.load_font_data(EMBEDDED_JETBRAINS_MONO.to_vec());
    db.load_font_data(EMBEDDED_JETBRAINS_MONO_ITALIC.to_vec());
    db.load_font_data(EMBEDDED_SYMBOLS_NERD_FONT.to_vec());
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFamilyInfo {
    pub name: String,
    pub monospaced: bool,
}

fn collect_font_families(font_system: &FontSystem) -> Vec<FontFamilyInfo> {
    let mut map: BTreeMap<String, bool> = BTreeMap::new();
    for face in font_system.db().faces() {
        for (raw_name, _) in &face.families {
            let name = raw_name.trim();
            if name.is_empty() {
                continue;
            }
            #[cfg(target_os = "macos")]
            let (display_name, force_mono) = if name.eq_ignore_ascii_case(".SF NS Mono") {
                ("SF Mono", true)
            } else {
                (name, false)
            };
            #[cfg(not(target_os = "macos"))]
            let (display_name, force_mono) = (name, false);
            if display_name.starts_with('.') {
                continue;
            }
            let known_mono = force_mono
                || display_name.eq_ignore_ascii_case(DEFAULT_BUNDLED_FONT_FAMILY)
                || display_name.eq_ignore_ascii_case(BUNDLED_SYMBOLS_FONT_FAMILY)
                || display_name.eq_ignore_ascii_case("SF Mono")
                || display_name.eq_ignore_ascii_case("Menlo")
                || display_name.eq_ignore_ascii_case("Monaco");
            let entry = map.entry(display_name.to_owned()).or_insert(false);
            *entry |= face.monospaced || known_mono;
        }
    }
    let mut list: Vec<FontFamilyInfo> = map
        .into_iter()
        .map(|(name, monospaced)| FontFamilyInfo { name, monospaced })
        .collect();
    list.sort_by(|a, b| {
        b.monospaced
            .cmp(&a.monospaced)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    list
}

/// Enumerates bundled and installed font families (monospace first, sorted alphabetically).
pub fn list_available_font_families() -> Vec<FontFamilyInfo> {
    let mut font_system = FontSystem::new();
    load_embedded_fonts(&mut font_system);
    collect_font_families(&font_system)
}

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
    font_variations: Vec<(String, f32)>,
    synthetic_bold: bool,
    synthetic_italic: bool,
    synthetic_bold_italic: bool,
    scale_context: ScaleContext,
    #[cfg(target_os = "macos")]
    macos_rasterizer: crate::macos_font::MacFontRasterizer,
    ligatures: bool,
    font_thicken: bool,
    font_thicken_strength: u8,
    box_thickness_adjust: f32,
    disable_bold: bool,
    disable_italic: bool,
    disable_bold_italic: bool,
    symbols_family: Option<String>,
    emoji_family: Option<String>,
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
    pub atlas_reset_gen: u64,
}

impl GlyphAtlas {
    pub fn new(font_family: &str, font_size_pt: f32, scale_factor: f32) -> Self {
        let mut font_system = FontSystem::new();
        load_embedded_fonts(&mut font_system);
        let resolved_family = resolve_monospace_family(&font_system, font_family);
        let symbols_family = resolve_symbols_family(&font_system);
        let emoji_family = resolve_emoji_family(&font_system);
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
            font_variations: Vec::new(),
            synthetic_bold: true,
            synthetic_italic: true,
            synthetic_bold_italic: true,
            scale_context: ScaleContext::new(),
            #[cfg(target_os = "macos")]
            macos_rasterizer: crate::macos_font::MacFontRasterizer::new(),
            ligatures: true,
            font_thicken: false,
            font_thicken_strength: 255,
            box_thickness_adjust: 0.0,
            disable_bold: false,
            disable_italic: false,
            disable_bold_italic: false,
            symbols_family,
            emoji_family,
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
            atlas_reset_gen: 0,
        }
    }

    pub fn metrics(&self) -> CellMetrics {
        self.metrics
    }

    pub fn font_family(&self) -> &str {
        &self.font_family
    }

    pub fn available_font_families(&self) -> Vec<FontFamilyInfo> {
        collect_font_families(&self.font_system)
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

    pub fn font_variations(&self) -> &[(String, f32)] {
        &self.font_variations
    }

    pub fn synthetic_styles(&self) -> (bool, bool, bool) {
        (
            self.synthetic_bold,
            self.synthetic_italic,
            self.synthetic_bold_italic,
        )
    }

    /// Sets OpenType variable font axis settings (e.g. `[("wght", 550.0)]`).
    /// Returns `true` if glyph caches were invalidated.
    pub fn set_font_variations(&mut self, variations: Vec<(String, f32)>) -> bool {
        let unchanged = self.font_variations.len() == variations.len()
            && self
                .font_variations
                .iter()
                .zip(&variations)
                .all(|((ka, va), (kb, vb))| ka == kb && (va - vb).abs() < 1e-4);
        if unchanged {
            return false;
        }
        self.font_variations = variations;
        self.clear_cache();
        true
    }

    /// Enables or disables synthetic bold, synthetic italic, and synthetic bold-italic fallback
    /// styles when a requested font face falls back to regular. Returns `true` if caches cleared.
    pub fn set_synthetic_styles(
        &mut self,
        bold: bool,
        italic: bool,
        bold_italic: bool,
    ) -> bool {
        if self.synthetic_bold == bold
            && self.synthetic_italic == italic
            && self.synthetic_bold_italic == bold_italic
        {
            return false;
        }
        self.synthetic_bold = bold;
        self.synthetic_italic = italic;
        self.synthetic_bold_italic = bold_italic;
        self.clear_cache();
        true
    }

    pub fn reconfigure(&mut self, font_family: &str, font_size_pt: f32, scale_factor: f32) -> bool {
        let resolved_family = resolve_monospace_family(&self.font_system, font_family);
        let new_px = (font_size_pt * scale_factor).max(8.0);
        if self.font_family == resolved_family
            && (self.font_size_px - new_px).abs() < 0.05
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
            && (self.box_thickness_adjust - opts.adjust_box_thickness).abs() < 0.01
            && self.disable_bold == opts.disable_bold
            && self.disable_italic == opts.disable_italic
            && self.disable_bold_italic == opts.disable_bold_italic;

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
        self.disable_bold = opts.disable_bold;
        self.disable_italic = opts.disable_italic;
        self.disable_bold_italic = opts.disable_bold_italic;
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
        #[cfg(target_os = "macos")]
        self.macos_rasterizer.clear();
        self.atlas_reset_gen = self.atlas_reset_gen.wrapping_add(1);
    }

    #[inline]
    fn effective_style(&self, bold: bool, italic: bool) -> (bool, bool) {
        if bold && italic && self.disable_bold_italic {
            (false, false)
        } else {
            (bold && !self.disable_bold, italic && !self.disable_italic)
        }
    }

    /// O(1) array lookup for printable ASCII; rasterizes lazily on first miss.
    #[inline]
    pub fn get_ascii(&mut self, byte: u8, bold: bool, italic: bool) -> Option<AtlasGlyph> {
        let (bold, italic) = self.effective_style(bold, italic);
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
        let (bold, italic) = self.effective_style(bold, italic);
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
        let (bold, italic) = self.effective_style(bold, italic);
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
        let (bold, italic) = self.effective_style(bold, italic);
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

        if is_emoji_codepoint(ch)
            && let Some(emoji) = self.emoji_family.clone()
            && family_supports_char(&mut self.font_system, &emoji, ch, px)
        {
            return emoji;
        }

        if !is_cjk_char(ch)
            && !is_emoji_codepoint(ch)
            && let Some(symbols) = self.symbols_family.clone()
            && family_supports_char(&mut self.font_system, &symbols, ch, px)
        {
            return symbols;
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

    fn synthetic_needed(
        &mut self,
        cache_key: CacheKey,
        bold: bool,
        italic: bool,
    ) -> (bool, bool, bool) {
        let has_axis_bold = self.font_variations.is_empty()
            && self
                .font_system
                .get_font(cache_key.font_id, cache_key.font_weight)
                .is_some_and(|font| {
                    font.as_swash()
                        .variations()
                        .find_by_tag(swash::Tag::from_be_bytes(*b"wght"))
                        .is_some_and(|wght| wght.max_value() >= 600.0)
                });
        let face = self.font_system.db().face(cache_key.font_id);
        let has_var_bold = self
            .font_variations
            .iter()
            .any(|(t, v)| t == "wght" && *v >= 600.0);
        let has_var_italic = self.font_variations.iter().any(|(t, v)| {
            (t == "ital" && *v >= 0.5) || (t == "slnt" && v.abs() >= 1.0)
        });
        let face_bold = face.is_some_and(|f| f.weight.0 >= 600) || has_var_bold || has_axis_bold;
        let face_italic = face
            .is_some_and(|f| matches!(f.style, FontStyle::Italic | FontStyle::Oblique))
            || has_var_italic;

        let need_bold = bold && !face_bold;
        let need_italic = italic && !face_italic;
        let allow_fake_italic = if bold && italic {
            self.synthetic_bold_italic
        } else {
            self.synthetic_italic
        };
        let synth_bold = if bold && italic {
            need_bold && self.synthetic_bold_italic
        } else {
            need_bold && self.synthetic_bold
        };
        let already_sheared = cache_key.flags.contains(CacheKeyFlags::FAKE_ITALIC) && allow_fake_italic;
        let synth_italic = need_italic && allow_fake_italic && !already_sheared;
        (synth_bold, synth_italic, allow_fake_italic)
    }

    fn render_swash_image(
        &mut self,
        cache_key: CacheKey,
        allow_fake_italic: bool,
        synth_italic: bool,
        is_cell_glyph: bool,
    ) -> Option<(SwashImage, bool)> {
        #[cfg(target_os = "macos")]
        if self.font_variations.is_empty() {
            let is_var_font = self
                .font_system
                .get_font(cache_key.font_id, cache_key.font_weight)
                .is_some_and(|font| font.as_swash().variations().next().is_some());
            let ps_name = self
                .font_system
                .db()
                .face(cache_key.font_id)
                .map(|f| f.post_script_name.clone());
            if let Some(ps_name) = ps_name {
                let do_italic = (cache_key.flags.contains(CacheKeyFlags::FAKE_ITALIC)
                    && allow_fake_italic)
                    || synth_italic;
                let smooth = self.font_thicken && self.font_thicken_strength > 0 && is_cell_glyph;
                let size_px = f32::from_bits(cache_key.font_size_bits);
                if let Some(img) = self.macos_rasterizer.rasterize_fontdb_glyph(
                    self.font_system.db(),
                    cache_key.font_id,
                    &ps_name,
                    cache_key.font_weight.0,
                    is_var_font,
                    size_px,
                    cache_key.glyph_id,
                    smooth,
                    do_italic,
                ) {
                    return Some((img, true));
                }
            }
        }
        let _ = (synth_italic, is_cell_glyph);

        let suppress_fake_italic =
            cache_key.flags.contains(CacheKeyFlags::FAKE_ITALIC) && !allow_fake_italic;
        if self.font_variations.is_empty() && !suppress_fake_italic {
            return self
                .swash_cache
                .get_image_uncached(&mut self.font_system, cache_key)
                .map(|img| (img, false));
        }

        let font = self
            .font_system
            .get_font(cache_key.font_id, cache_key.font_weight)?;
        let swash_font = font.as_swash();
        let mut scaler = self
            .scale_context
            .builder(swash_font)
            .size(f32::from_bits(cache_key.font_size_bits))
            .hint(!cache_key.flags.contains(CacheKeyFlags::DISABLE_HINTING));

        let mut settings: Vec<(swash::Tag, f32)> = Vec::with_capacity(self.font_variations.len() + 1);
        let mut has_wght = false;
        for (tag_str, val) in &self.font_variations {
            let b = tag_str.as_bytes();
            if b.len() == 4 {
                if b == b"wght" {
                    has_wght = true;
                }
                settings.push((swash::Tag::from_be_bytes([b[0], b[1], b[2], b[3]]), *val));
            }
        }
        if !has_wght
            && let Some(wght) = swash_font
                .variations()
                .find_by_tag(swash::Tag::from_be_bytes(*b"wght"))
        {
            settings.push((
                swash::Tag::from_be_bytes(*b"wght"),
                f32::from(cache_key.font_weight.0).clamp(wght.min_value(), wght.max_value()),
            ));
        }
        if !settings.is_empty() {
            let coords = swash_font.variations().normalized_coords(settings);
            scaler = scaler.normalized_coords(coords);
        }
        let mut scaler = scaler.build();

        let offset = if cache_key.flags.contains(CacheKeyFlags::PIXEL_FONT) {
            Vector::new(
                cache_key.x_bin.as_float().round(),
                cache_key.y_bin.as_float().round(),
            )
        } else {
            Vector::new(cache_key.x_bin.as_float(), cache_key.y_bin.as_float())
        };
        let transform = if cache_key.flags.contains(CacheKeyFlags::FAKE_ITALIC) && allow_fake_italic
        {
            Some(Transform::skew(
                Angle::from_degrees(14.0),
                Angle::from_degrees(0.0),
            ))
        } else {
            None
        };
        Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ])
        .format(Format::Alpha)
        .offset(offset)
        .transform(transform)
        .render(&mut scaler, cache_key.glyph_id)
        .map(|img| (img, false))
    }

    #[cfg(target_os = "macos")]
    fn is_cjk_overridden_by_user(&mut self, ch: char, bold: bool, italic: bool, px: f32) -> bool {
        let cp = ch as u32;
        if self
            .font_codepoint_map
            .iter()
            .any(|(start, end, _)| cp >= *start && cp <= *end)
        {
            return true;
        }
        let style_family = if bold && italic {
            self.font_family_bold_italic.clone()
        } else if bold {
            self.font_family_bold.clone()
        } else if italic {
            self.font_family_italic.clone()
        } else {
            None
        };
        if let Some(ref f) = style_family
            && family_supports_char(&mut self.font_system, f, ch, px)
        {
            return true;
        }
        if !self.font_family.is_empty()
            && self.primary_has_cjk
            && family_supports_char(&mut self.font_system, &self.font_family, ch, px)
        {
            return true;
        }
        for i in 0..self.font_family_fallbacks.len() {
            let fb = self.font_family_fallbacks[i].clone();
            if family_supports_char(&mut self.font_system, &fb, ch, px) {
                return true;
            }
        }
        false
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

        #[cfg(target_os = "macos")]
        if is_cjk_char(ch)
            && !('\u{ff61}'..='\u{ffdc}').contains(&ch)
            && self.font_variations.is_empty()
            && !self.is_cjk_overridden_by_user(ch, bold, italic, px)
        {
            let fake_italic = italic
                && if bold {
                    self.synthetic_bold_italic
                } else {
                    self.synthetic_italic
                };
            let smooth = self.font_thicken && self.font_thicken_strength > 0 && is_cell_glyph;
            if let Some((img, advance, ascent, descent)) =
                self.macos_rasterizer
                    .rasterize_pingfang_cjk(ch, bold, fake_italic, px, smooth)
            {
                let w = img.placement.width;
                let h = img.placement.height;
                if w > 0 && h > 0 {
                    let (left, top) = if is_cell_glyph {
                        let max_left =
                            (2.0 * self.metrics.cell_w - w as f32).max(0.0).round() as i32;
                        let advance_pad =
                            ((2.0 * self.metrics.cell_w - advance) * 0.5).max(0.0);
                        let l = (img.placement.left + advance_pad.round() as i32)
                            .clamp(0, max_left);
                        let max_top = (self.metrics.cell_h - h as f32).max(0.0).round() as i32;
                        let t = (self.metrics.baseline_y.round() as i32 - img.placement.top)
                            .clamp(0, max_top);
                        (l as i16, t as i16)
                    } else {
                        let ui_baseline =
                            ((line_h - (ascent + descent)) * 0.5 + ascent).round() as i32;
                        (
                            img.placement.left as i16,
                            (ui_baseline - img.placement.top) as i16,
                        )
                    };
                    let (u, v) = self.alloc_mask_slot(w, h)?;
                    self.pending_uploads.push(PendingUpload {
                        is_color: false,
                        x: u,
                        y: v,
                        w,
                        h,
                        data: img.data,
                    });
                    return Some(AtlasGlyph {
                        u: u as u16,
                        v: v as u16,
                        w: w as u16,
                        h: h as u16,
                        left,
                        top,
                        is_color: false,
                    });
                }
            }
        }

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
        let (synth_bold, synth_italic, allow_fake_italic) =
            self.synthetic_needed(phys.cache_key, bold, italic);
        let (mut img, used_coretext) =
            self.render_swash_image(phys.cache_key, allow_fake_italic, synth_italic, is_cell_glyph)?;

        let mut w = img.placement.width;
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
                let t = (baseline.round() as i32 - img.placement.top).clamp(0, max_top);
                (l as i16, t as i16)
            } else {
                (
                    (phys.x + img.placement.left) as i16,
                    (baseline.round() as i32 - img.placement.top) as i16,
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
                if synth_italic && !used_coretext {
                    let (sheared, sw) =
                        apply_synthetic_italic(&img.data, w, h, SYNTHETIC_ITALIC_SHEAR);
                    img.data = sheared;
                    w = sw;
                }
                if synth_bold {
                    apply_synthetic_bold(&mut img.data, &mut w, h);
                }
                if self.font_thicken && is_cell_glyph && !used_coretext {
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
                if synth_italic {
                    let (sheared, sw) =
                        apply_synthetic_italic(&alpha_bytes, w, h, SYNTHETIC_ITALIC_SHEAR);
                    alpha_bytes = sheared;
                    w = sw;
                }
                if synth_bold {
                    apply_synthetic_bold(&mut alpha_bytes, &mut w, h);
                }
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

        // Fast-path: when shaping produced no ligature or contextual offset, reuse per-cell
        // cached glyphs directly instead of slicing subpixel-shifted bitmaps across cell edges.
        if slice_count == cell_count && cell_count >= 2 {
            let chars: Vec<char> = text.chars().collect();
            if chars.len() == cell_count && run.glyphs.len() == cell_count {
                let all_unshaped = run.glyphs.iter().zip(&chars).all(|(g, &ch)| {
                    g.x_offset == 0.0
                        && g.y_offset == 0.0
                        && self
                            .font_system
                            .get_font(g.font_id, g.font_weight)
                            .is_some_and(|f| f.as_swash().charmap().map(ch) == g.glyph_id)
                });
                if all_unshaped {
                    return chars
                        .into_iter()
                        .map(|ch| self.get_char(ch, bold, italic, None))
                        .collect();
                }
            }
        }

        let baseline = run.line_y;
        let mut rendered = Vec::with_capacity(run.glyphs.len());
        let mut has_color = false;
        let mut max_glyph_x = 0i32;
        let mut any_synth_bold = false;
        let mut any_synth_italic = false;
        let mut any_used_coretext = false;

        for g in run.glyphs {
            let phys = g.physical((0.0, 0.0), 1.0);
            let (synth_bold, synth_italic, allow_fake_italic) =
                self.synthetic_needed(phys.cache_key, bold, italic);
            let Some((img, used_coretext)) =
                self.render_swash_image(phys.cache_key, allow_fake_italic, synth_italic, true)
            else {
                continue;
            };
            if img.placement.width == 0 || img.placement.height == 0 {
                continue;
            }
            if matches!(img.content, SwashContent::Color) {
                has_color = true;
            } else {
                any_synth_bold |= synth_bold;
                any_synth_italic |= synth_italic && !used_coretext;
                any_used_coretext |= used_coretext;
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
            if any_synth_italic {
                let (sheared, sw) =
                    apply_synthetic_italic(&canvas, canvas_w, canvas_h, SYNTHETIC_ITALIC_SHEAR);
                canvas = crop_mask_width(&sheared, sw, canvas_w, canvas_h);
            }
            if any_synth_bold {
                apply_synthetic_bold_inplace(&mut canvas, canvas_w, canvas_h);
            }
            if self.font_thicken && !any_used_coretext {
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
            let prev_gen = self.atlas_reset_gen;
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
                if self.atlas_reset_gen != prev_gen {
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
        self.unicode_map.retain(|_, g| g.is_color);
        self.shaped_run_map
            .retain(|_, v| v.iter().all(|og| og.is_none_or(|g| g.is_color)));
        self.pending_uploads.retain(|up| up.is_color);
        self.mask_resized_to = Some(next_size);
        self.atlas_reset_gen = self.atlas_reset_gen.wrapping_add(1);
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
        self.pending_uploads.retain(|up| !up.is_color);
        self.color_resized_to = Some(next_size);
        self.atlas_reset_gen = self.atlas_reset_gen.wrapping_add(1);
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

/// Default oblique shear slope (~14 deg, matching cosmic-text/Ghostty fallback oblique).
pub const SYNTHETIC_ITALIC_SHEAR: f32 = 0.2493;

/// Applies synthetic embolden via a horizontal +1px Porter-Duff alpha blend, widening `w` by 1.
pub fn apply_synthetic_bold(data: &mut Vec<u8>, w: &mut u32, h: u32) {
    if *w == 0 || h == 0 || data.len() < (*w * h) as usize {
        return;
    }
    let old_w = *w as usize;
    let new_w = old_w + 1;
    let hi = h as usize;
    let mut out = vec![0u8; new_w * hi];
    for y in 0..hi {
        let src_row = y * old_w;
        let dst_row = y * new_w;
        for x in 0..new_w {
            let cur = if x < old_w { data[src_row + x] as u32 } else { 0 };
            let prev = if x > 0 { data[src_row + x - 1] as u32 } else { 0 };
            out[dst_row + x] = (cur + (prev * (255 - cur) + 127) / 255).min(255) as u8;
        }
    }
    *data = out;
    *w = new_w as u32;
}

fn apply_synthetic_bold_inplace(data: &mut [u8], w: u32, h: u32) {
    let wi = w as usize;
    let hi = h as usize;
    if wi < 2 || hi == 0 || data.len() < wi * hi {
        return;
    }
    for y in 0..hi {
        let row = y * wi;
        for x in (1..wi).rev() {
            let cur = data[row + x] as u32;
            let prev = data[row + x - 1] as u32;
            data[row + x] = (cur + (prev * (255 - cur) + 127) / 255).min(255) as u8;
        }
    }
}

/// Applies rightward oblique shear to an R8 alpha glyph mask with horizontal bilinear sampling.
/// Returns `(sheared_mask, new_width)`.
pub fn apply_synthetic_italic(data: &[u8], w: u32, h: u32, shear: f32) -> (Vec<u8>, u32) {
    if w == 0 || h == 0 || shear <= 0.0 || data.len() < (w * h) as usize {
        return (data.to_vec(), w);
    }
    let wi = w as usize;
    let hi = h as usize;
    let max_shift = ((h - 1) as f32 * shear).ceil() as u32;
    let new_w = wi + max_shift as usize;
    let mut out = vec![0u8; new_w * hi];

    for y in 0..hi {
        let dx = (hi - 1 - y) as f32 * shear;
        let src_row = y * wi;
        let dst_row = y * new_w;
        for x in 0..new_w {
            let sx = x as f32 - dx;
            if sx < -1.0 || sx >= wi as f32 {
                continue;
            }
            let x0 = sx.floor() as isize;
            let frac = sx - x0 as f32;
            let a0 = if x0 >= 0 && (x0 as usize) < wi {
                data[src_row + x0 as usize] as f32
            } else {
                0.0
            };
            let x1 = x0 + 1;
            let a1 = if x1 >= 0 && (x1 as usize) < wi {
                data[src_row + x1 as usize] as f32
            } else {
                0.0
            };
            out[dst_row + x] = (a0 * (1.0 - frac) + a1 * frac).round().clamp(0.0, 255.0) as u8;
        }
    }
    (out, new_w as u32)
}

fn crop_mask_width(src: &[u8], src_w: u32, dst_w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (dst_w * h) as usize];
    let copy_w = src_w.min(dst_w) as usize;
    for y in 0..h as usize {
        let s = y * src_w as usize;
        let d = y * dst_w as usize;
        out[d..d + copy_w].copy_from_slice(&src[s..s + copy_w]);
    }
    out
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
    let has_family = |name: &str| {
        font_system.db().faces().any(|face| {
            face.families
                .iter()
                .any(|(fam, _)| fam.eq_ignore_ascii_case(name))
        })
    };
    if has_family(trimmed) {
        return Some(trimmed.to_owned());
    }
    #[cfg(target_os = "macos")]
    if (trimmed.eq_ignore_ascii_case("SF Mono") || trimmed.eq_ignore_ascii_case("SFMono"))
        && has_family(".SF NS Mono")
    {
        return Some(".SF NS Mono".to_owned());
    }
    if trimmed.eq_ignore_ascii_case("Symbols Nerd Font") && has_family(BUNDLED_SYMBOLS_FONT_FAMILY)
    {
        return Some(BUNDLED_SYMBOLS_FONT_FAMILY.to_owned());
    }
    if trimmed.eq_ignore_ascii_case(BUNDLED_SYMBOLS_FONT_FAMILY) && has_family("Symbols Nerd Font")
    {
        return Some("Symbols Nerd Font".to_owned());
    }
    None
}

fn resolve_monospace_family(font_system: &FontSystem, requested: &str) -> String {
    if let Some(found) = resolve_existing_family(font_system, requested) {
        return found;
    }
    const FALLBACKS: &[&str] = &[
        "JetBrains Mono",
        "JetBrainsMono Nerd Font",
        "SF Mono",
        ".SF NS Mono",
        "Menlo",
        "Monaco",
        "DejaVu Sans Mono",
        "Liberation Mono",
        "Consolas",
    ];
    for fallback in FALLBACKS {
        if let Some(found) = resolve_existing_family(font_system, fallback) {
            return found;
        }
    }
    String::new()
}

#[inline]
fn is_emoji_codepoint(ch: char) -> bool {
    matches!(ch as u32, 0x1F000..=0x1FAFF)
}

fn resolve_symbols_family(font_system: &FontSystem) -> Option<String> {
    for name in [BUNDLED_SYMBOLS_FONT_FAMILY, "Symbols Nerd Font"] {
        if let Some(found) = resolve_existing_family(font_system, name) {
            return Some(found);
        }
    }
    None
}

fn resolve_emoji_family(font_system: &FontSystem) -> Option<String> {
    #[cfg(target_os = "macos")]
    const CANDIDATES: &[&str] = &["Apple Color Emoji"];
    #[cfg(target_os = "windows")]
    const CANDIDATES: &[&str] = &["Segoe UI Emoji", "Noto Color Emoji"];
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    const CANDIDATES: &[&str] = &["Noto Color Emoji", "Noto Emoji", "Apple Color Emoji"];
    for name in CANDIDATES {
        if let Some(found) = resolve_existing_family(font_system, name) {
            return Some(found);
        }
    }
    None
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_atlas_reset_evicts_mixed_shaped_runs_and_keeps_pure_color_runs() {
        let mut atlas = GlyphAtlas::new("", 13.0, 1.0);
        let mask_g = AtlasGlyph {
            u: 1,
            v: 1,
            w: 8,
            h: 12,
            left: 0,
            top: 0,
            is_color: false,
        };
        let color_g = AtlasGlyph {
            u: 2,
            v: 2,
            w: 16,
            h: 16,
            left: 0,
            top: 0,
            is_color: true,
        };
        let mixed_key = ShapedRunKey {
            text: "A🚀".into(),
            style_bits: 0,
            cell_count: 3,
            slice_count: 3,
        };
        let color_key = ShapedRunKey {
            text: "🚀".into(),
            style_bits: 0,
            cell_count: 2,
            slice_count: 1,
        };
        atlas
            .shaped_run_map
            .insert(mixed_key.clone(), vec![Some(mask_g), Some(color_g), None]);
        atlas
            .shaped_run_map
            .insert(color_key.clone(), vec![Some(color_g)]);

        let oversized = atlas.mask_packer.size + 1;
        let _ = atlas.alloc_mask_slot(oversized, 1);

        assert!(!atlas.shaped_run_map.contains_key(&mixed_key));
        assert!(atlas.shaped_run_map.contains_key(&color_key));
    }
}

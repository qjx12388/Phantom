use phantom_config::themes::RgbColor;

/// Alpha-blending mode matching Ghostty's `alpha-blending` option.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum AlphaBlending {
    /// Gamma-encoded sRGB blending (`native` = 0).
    #[default]
    Native = 0,
    /// Linear RGB blending (`linear` = 1).
    Linear = 1,
    /// Linear RGB blending with Ghostty's luminance contrast weight correction (`linear-corrected` = 2).
    LinearCorrected = 2,
}

impl AlphaBlending {
    pub fn from_ghostty_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "linear" => Self::Linear,
            "linear-corrected" | "linear_corrected" => Self::LinearCorrected,
            _ => Self::Native,
        }
    }

    pub fn as_uniform_f32(self) -> f32 {
        (self as u8) as f32
    }
}

/// Opt-in rendering, typography, decoration, contrast, and shader options matching Ghostty 1.4.0.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderStyleOptions {
    pub cursor_opacity: f32,
    pub focused: bool,
    pub bold_is_bright: bool,
    pub minimum_contrast: f32,
    pub font_thicken: bool,
    pub font_thicken_strength: u8,
    pub font_features: Vec<String>,
    pub ligatures: bool,
    pub font_family_fallbacks: Vec<String>,
    pub font_family_bold: Option<String>,
    pub font_family_italic: Option<String>,
    pub font_family_bold_italic: Option<String>,
    pub disable_bold: bool,
    pub disable_italic: bool,
    pub disable_bold_italic: bool,
    /// Inclusive Unicode codepoint range mappings: `(start_cp, end_cp, family_name)`.
    pub font_codepoint_map: Vec<(u32, u32, String)>,
    pub background_opacity_cells: bool,
    pub alpha_blending_linear: bool,
    /// Pixel offset added to underline Y center (positive moves down).
    pub adjust_underline_pos: f32,
    /// Pixel delta added to underline thickness.
    pub adjust_underline_thickness: f32,
    /// Pixel offset added to strikethrough Y center (positive moves down).
    pub adjust_strikethrough_pos: f32,
    /// Pixel delta added to strikethrough thickness.
    pub adjust_strikethrough_thickness: f32,
    /// Pixel offset added to overline Y center (positive moves down).
    pub adjust_overline_pos: f32,
    /// Pixel delta added to overline thickness.
    pub adjust_overline_thickness: f32,
    /// Pixel delta added to bar/underline/hollow-block cursor stroke thickness.
    pub adjust_cursor_thickness: f32,
    /// Pixel delta added to cursor height (positive grows taller, negative shrinks centered).
    pub adjust_cursor_height: f32,
    /// Pixel delta added to built-in Box Drawing stroke thickness.
    pub adjust_box_thickness: f32,
    pub search_fg: Option<RgbColor>,
    pub search_bg: Option<RgbColor>,
    pub search_selected_fg: Option<RgbColor>,
    pub search_selected_bg: Option<RgbColor>,
    pub custom_shader_animation: bool,
}

impl Default for RenderStyleOptions {
    fn default() -> Self {
        Self {
            cursor_opacity: 1.0,
            focused: true,
            bold_is_bright: false,
            minimum_contrast: 1.0,
            font_thicken: false,
            font_thicken_strength: 255,
            font_features: Vec::new(),
            ligatures: true,
            font_family_fallbacks: Vec::new(),
            font_family_bold: None,
            font_family_italic: None,
            font_family_bold_italic: None,
            disable_bold: false,
            disable_italic: false,
            disable_bold_italic: false,
            font_codepoint_map: Vec::new(),
            background_opacity_cells: false,
            alpha_blending_linear: false,
            adjust_underline_pos: 0.0,
            adjust_underline_thickness: 0.0,
            adjust_strikethrough_pos: 0.0,
            adjust_strikethrough_thickness: 0.0,
            adjust_overline_pos: 0.0,
            adjust_overline_thickness: 0.0,
            adjust_cursor_thickness: 0.0,
            adjust_cursor_height: 0.0,
            adjust_box_thickness: 0.0,
            search_fg: None,
            search_bg: None,
            search_selected_fg: None,
            search_selected_bg: None,
            custom_shader_animation: true,
        }
    }
}

/// Half-open column span `[start_col, end_col)` on `abs_row` for search highlight rendering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchHighlightRange {
    pub abs_row: usize,
    pub start_col: u16,
    pub end_col: u16,
    pub selected: bool,
}

/// Optional per-pane rendering overlays supplied to `Renderer::render_frame_ex`.
#[derive(Clone, Debug)]
pub struct PaneRenderExtras {
    pub search_matches: Vec<SearchHighlightRange>,
    pub hovered_hyperlink_id: Option<u16>,
    /// When true, the render pass clear color already applies this pane's OSC 11 background
    /// override so default-background cells stay transparent and let `background-image` show.
    pub use_clear_bg_override: bool,
    /// Per-pane focus state combined with `RenderStyleOptions::focused`.
    pub focused: bool,
}

impl Default for PaneRenderExtras {
    fn default() -> Self {
        Self {
            search_matches: Vec::new(),
            hovered_hyperlink_id: None,
            use_clear_bg_override: false,
            focused: true,
        }
    }
}

/// Converts a single sRGB channel (`0..=255`) to linear light (`0.0..=1.0`).
#[inline]
fn channel_to_linear(v: u8) -> f32 {
    let c = v as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG 2.1 relative luminance (`0.0..=1.0`).
pub fn relative_luminance(c: RgbColor) -> f32 {
    0.2126 * channel_to_linear(c.r)
        + 0.7152 * channel_to_linear(c.g)
        + 0.0722 * channel_to_linear(c.b)
}

/// WCAG 2.1 contrast ratio (`1.0..=21.0`).
pub fn wcag_contrast_ratio(a: RgbColor, b: RgbColor) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Adjusts `fg` toward black or white so its WCAG relative luminance contrast ratio
/// against `bg` meets at least `min_ratio` (clamped to `1.0..=21.0`), or gets as close
/// as achievable when `min_ratio` exceeds what pure black/white can reach against `bg`.
pub fn enforce_minimum_contrast(fg: RgbColor, bg: RgbColor, min_ratio: f32) -> RgbColor {
    let target_ratio = min_ratio.clamp(1.0, 21.0);
    if target_ratio <= 1.0 + 1e-4 {
        return fg;
    }
    if wcag_contrast_ratio(fg, bg) >= target_ratio {
        return fg;
    }

    let black = RgbColor::new(0, 0, 0);
    let white = RgbColor::new(255, 255, 255);
    let black_ratio = wcag_contrast_ratio(black, bg);
    let white_ratio = wcag_contrast_ratio(white, bg);
    let (target, max_ratio) = if white_ratio >= black_ratio {
        (white, white_ratio)
    } else {
        (black, black_ratio)
    };

    if max_ratio <= target_ratio {
        return target;
    }

    let lerp_rgb = |t: f32| -> RgbColor {
        let mix_u8 = |a: u8, b: u8| -> u8 {
            ((a as f32) + ((b as f32) - (a as f32)) * t)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        RgbColor::new(
            mix_u8(fg.r, target.r),
            mix_u8(fg.g, target.g),
            mix_u8(fg.b, target.b),
        )
    };

    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    for _ in 0..16 {
        let mid = (lo + hi) * 0.5;
        if wcag_contrast_ratio(lerp_rgb(mid), bg) >= target_ratio {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let mut out = lerp_rgb(hi);
    // Step slightly toward target if rounding landed a hair below `target_ratio`.
    if wcag_contrast_ratio(out, bg) < target_ratio {
        let step = if target.r == 255 { 1i16 } else { -1i16 };
        while wcag_contrast_ratio(out, bg) < target_ratio {
            let next = RgbColor::new(
                (out.r as i16 + step).clamp(0, 255) as u8,
                (out.g as i16 + step).clamp(0, 255) as u8,
                (out.b as i16 + step).clamp(0, 255) as u8,
            );
            if next == out {
                break;
            }
            out = next;
        }
    }
    out
}

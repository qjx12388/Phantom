use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::ptr;

use cosmic_text::fontdb::{Database, ID as FontId};
use cosmic_text::{SwashContent, SwashImage};
use swash::zeno::Placement;

type CGFloat = f64;
type CFIndex = isize;
type CGGlyph = u16;
type UniChar = u16;
type CTFontSymbolicTraits = u32;

const K_CT_FONT_TRAIT_COLOR_GLYPHS: CTFontSymbolicTraits = 1 << 13;
const K_CT_FONT_ORIENTATION_HORIZONTAL: u32 = 1;
const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const K_CG_IMAGE_ALPHA_NONE: u32 = 0;
const MAX_BITMAP_DIM: i32 = 512;
const ITALIC_SHEAR: CGFloat = 0.2493;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGPoint {
    x: CGFloat,
    y: CGFloat,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGSize {
    width: CGFloat,
    height: CGFloat,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGAffineTransform {
    a: CGFloat,
    b: CGFloat,
    c: CGFloat,
    d: CGFloat,
    tx: CGFloat,
    ty: CGFloat,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: *const c_void);
    fn CFDataCreate(allocator: *const c_void, bytes: *const u8, length: CFIndex) -> *mut c_void;
    fn CFArrayGetCount(array: *const c_void) -> CFIndex;
    fn CFArrayGetValueAtIndex(array: *const c_void, idx: CFIndex) -> *const c_void;
    fn CFStringCreateWithBytes(
        alloc: *const c_void,
        bytes: *const u8,
        num_bytes: CFIndex,
        encoding: u32,
        is_external_representation: u8,
    ) -> *mut c_void;
    fn CFStringGetCString(
        the_string: *const c_void,
        buffer: *mut c_char,
        buffer_size: CFIndex,
        encoding: u32,
    ) -> u8;
}

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    fn CTFontCreateWithName(
        name: *const c_void,
        size: CGFloat,
        matrix: *const CGAffineTransform,
    ) -> *mut c_void;
    fn CTFontCopyPostScriptName(font: *const c_void) -> *mut c_void;
    fn CTFontManagerCreateFontDescriptorsFromData(data: *const c_void) -> *mut c_void;
    fn CTFontCreateWithFontDescriptor(
        descriptor: *const c_void,
        size: CGFloat,
        matrix: *const CGAffineTransform,
    ) -> *mut c_void;
    fn CTFontGetSymbolicTraits(font: *const c_void) -> CTFontSymbolicTraits;
    fn CTFontGetGlyphsForCharacters(
        font: *const c_void,
        characters: *const UniChar,
        glyphs: *mut CGGlyph,
        count: CFIndex,
    ) -> bool;
    fn CTFontGetBoundingRectsForGlyphs(
        font: *const c_void,
        orientation: u32,
        glyphs: *const CGGlyph,
        bounding_rects: *mut CGRect,
        count: CFIndex,
    ) -> CGRect;
    fn CTFontGetAdvancesForGlyphs(
        font: *const c_void,
        orientation: u32,
        glyphs: *const CGGlyph,
        advances: *mut CGSize,
        count: CFIndex,
    ) -> f64;
    fn CTFontDrawGlyphs(
        font: *const c_void,
        glyphs: *const CGGlyph,
        positions: *const CGPoint,
        count: usize,
        context: *mut c_void,
    );
    fn CTFontGetAscent(font: *const c_void) -> CGFloat;
    fn CTFontGetDescent(font: *const c_void) -> CGFloat;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGColorSpaceCreateDeviceGray() -> *mut c_void;
    fn CGColorSpaceRelease(space: *mut c_void);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: *const c_void,
        bitmap_info: u32,
    ) -> *mut c_void;
    fn CGContextRelease(c: *mut c_void);
    fn CGContextSetAllowsAntialiasing(c: *mut c_void, allows_antialiasing: bool);
    fn CGContextSetShouldAntialias(c: *mut c_void, should_antialias: bool);
    fn CGContextSetAllowsFontSmoothing(c: *mut c_void, allows_font_smoothing: bool);
    fn CGContextSetShouldSmoothFonts(c: *mut c_void, should_smooth_fonts: bool);
    fn CGContextSetAllowsFontSubpixelPositioning(
        c: *mut c_void,
        allows_font_subpixel_positioning: bool,
    );
    fn CGContextSetShouldSubpixelPositionFonts(
        c: *mut c_void,
        should_subpixel_position_fonts: bool,
    );
    fn CGContextSetAllowsFontSubpixelQuantization(
        c: *mut c_void,
        allows_font_subpixel_quantization: bool,
    );
    fn CGContextSetShouldSubpixelQuantizeFonts(
        c: *mut c_void,
        should_subpixel_quantize_fonts: bool,
    );
    fn CGContextSetGrayFillColor(c: *mut c_void, gray: CGFloat, alpha: CGFloat);
    fn CGContextFillRect(c: *mut c_void, rect: CGRect);
    fn CGContextTranslateCTM(c: *mut c_void, tx: CGFloat, ty: CGFloat);
    fn CGContextConcatCTM(c: *mut c_void, transform: CGAffineTransform);
}

/// Native macOS CoreText grayscale glyph rasterizer matching Ghostty's CoreText path
/// and unlocking macOS 15+ reserved system fonts such as `PingFang SC`.
pub(crate) struct MacFontRasterizer {
    gray_cs: *mut c_void,
    ct_fonts: HashMap<(FontId, u16, u32), Option<*mut c_void>>,
    named_fonts: HashMap<(&'static str, u32), Option<*mut c_void>>,
}

impl MacFontRasterizer {
    pub(crate) fn new() -> Self {
        let gray_cs = unsafe { CGColorSpaceCreateDeviceGray() };
        Self {
            gray_cs,
            ct_fonts: HashMap::new(),
            named_fonts: HashMap::new(),
        }
    }

    pub(crate) fn clear(&mut self) {
        for (_, ct) in self.ct_fonts.drain() {
            if let Some(ptr) = ct
                && !ptr.is_null()
            {
                unsafe { CFRelease(ptr) };
            }
        }
        for (_, ct) in self.named_fonts.drain() {
            if let Some(ptr) = ct
                && !ptr.is_null()
            {
                unsafe { CFRelease(ptr) };
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn rasterize_fontdb_glyph(
        &mut self,
        db: &Database,
        font_id: FontId,
        post_script_name: &str,
        font_weight: u16,
        is_var_font: bool,
        size_px: f32,
        glyph_id: u16,
        smooth: bool,
        fake_italic: bool,
    ) -> Option<SwashImage> {
        let ct_font = self.resolve_face_ct_font(
            db,
            font_id,
            post_script_name,
            font_weight,
            is_var_font,
            size_px,
        )?;
        self.rasterize_ct_glyph(ct_font, glyph_id, smooth, fake_italic)
    }

    /// Rasterizes a CJK glyph via macOS CoreText `PingFangSC-Regular` / `PingFangSC-Semibold`.
    /// Returns `(image, advance_px, ascent_px, descent_px)`.
    pub(crate) fn rasterize_pingfang_cjk(
        &mut self,
        ch: char,
        bold: bool,
        fake_italic: bool,
        px: f32,
        smooth: bool,
    ) -> Option<(SwashImage, f32, f32, f32)> {
        let ps_name = if bold {
            "PingFangSC-Semibold"
        } else {
            "PingFangSC-Regular"
        };
        let ct_font = self.resolve_named_pingfang(ps_name, px)?;

        let mut utf16 = [0u16; 2];
        let encoded = ch.encode_utf16(&mut utf16);
        let mut glyphs = [0u16; 2];
        let ok = unsafe {
            CTFontGetGlyphsForCharacters(
                ct_font,
                encoded.as_ptr(),
                glyphs.as_mut_ptr(),
                encoded.len() as CFIndex,
            )
        };
        if !ok || glyphs[0] == 0 {
            return None;
        }
        let gid = glyphs[0];
        let advance = unsafe {
            CTFontGetAdvancesForGlyphs(
                ct_font,
                K_CT_FONT_ORIENTATION_HORIZONTAL,
                &gid,
                ptr::null_mut(),
                1,
            ) as f32
        };
        let ascent = unsafe { CTFontGetAscent(ct_font) as f32 };
        let descent = unsafe { CTFontGetDescent(ct_font) as f32 };
        let img = self.rasterize_ct_glyph(ct_font, gid, smooth, fake_italic)?;
        Some((img, advance, ascent, descent))
    }

    fn resolve_named_pingfang(&mut self, ps_name: &'static str, px: f32) -> Option<*mut c_void> {
        let key = (ps_name, px.to_bits());
        if let Some(&cached) = self.named_fonts.get(&key) {
            return cached;
        }
        let resolved = create_verified_ct_font(ps_name, px as CGFloat, |actual| {
            actual.starts_with("PingFang")
        });
        let checked = resolved.and_then(|ct| {
            if is_color_ct_font(ct) {
                unsafe { CFRelease(ct) };
                None
            } else {
                Some(ct)
            }
        });
        self.named_fonts.insert(key, checked);
        checked
    }

    fn resolve_face_ct_font(
        &mut self,
        db: &Database,
        font_id: FontId,
        post_script_name: &str,
        font_weight: u16,
        is_var_font: bool,
        size_px: f32,
    ) -> Option<*mut c_void> {
        let key = (font_id, font_weight, size_px.to_bits());
        if let Some(&cached) = self.ct_fonts.get(&key) {
            return cached;
        }

        // Skip CTFontCreateWithName for variable fonts (to pick the requested weight instance)
        // and dot-prefixed Apple system fonts (which trigger CoreText warnings & substitute Times).
        let mut ct = if !is_var_font
            && !post_script_name.is_empty()
            && !post_script_name.starts_with('.')
        {
            create_verified_ct_font(post_script_name, size_px as CGFloat, |actual| {
                actual == post_script_name
            })
        } else {
            None
        };

        if ct.is_none() {
            ct = db
                .with_face_data(font_id, |bytes, face_index| unsafe {
                    let cf_data = CFDataCreate(ptr::null(), bytes.as_ptr(), bytes.len() as CFIndex);
                    if cf_data.is_null() {
                        return None;
                    }
                    let arr = CTFontManagerCreateFontDescriptorsFromData(cf_data);
                    CFRelease(cf_data);
                    if arr.is_null() {
                        return None;
                    }
                    let count = CFArrayGetCount(arr);
                    let font = if is_var_font && count > 1 {
                        pick_named_var_instance(arr, count, size_px as CGFloat, font_weight)
                    } else {
                        let idx = face_index as CFIndex;
                        if idx >= 0 && idx < count {
                            let desc = CFArrayGetValueAtIndex(arr, idx);
                            let f = CTFontCreateWithFontDescriptor(
                                desc,
                                size_px as CGFloat,
                                ptr::null(),
                            );
                            (!f.is_null()).then_some(f)
                        } else {
                            None
                        }
                    };
                    CFRelease(arr);
                    font
                })
                .flatten();
        }

        let checked = ct.and_then(|ptr| {
            if is_color_ct_font(ptr) {
                unsafe { CFRelease(ptr) };
                None
            } else {
                Some(ptr)
            }
        });
        self.ct_fonts.insert(key, checked);
        checked
    }

    fn rasterize_ct_glyph(
        &self,
        ct_font: *mut c_void,
        glyph_id: u16,
        smooth: bool,
        fake_italic: bool,
    ) -> Option<SwashImage> {
        if self.gray_cs.is_null() || ct_font.is_null() {
            return None;
        }
        let mut bbox = CGRect::default();
        unsafe {
            CTFontGetBoundingRectsForGlyphs(
                ct_font,
                K_CT_FONT_ORIENTATION_HORIZONTAL,
                &glyph_id,
                &mut bbox,
                1,
            );
        }
        if bbox.size.width <= 0.0 || bbox.size.height <= 0.0 {
            return None;
        }

        let pad = 2i32;
        let (italic_left, italic_right) = if fake_italic {
            let max_y_pos = (bbox.origin.y + bbox.size.height).max(0.0);
            let min_y_neg = (-bbox.origin.y).max(0.0);
            (
                (min_y_neg.ceil() as i32) / 3 + 2,
                (max_y_pos.ceil() as i32) / 3 + 2,
            )
        } else {
            (0, 0)
        };

        let min_x = bbox.origin.x.floor() as i32 - pad - italic_left;
        let max_x = (bbox.origin.x + bbox.size.width).ceil() as i32 + pad + italic_right;
        let min_y = bbox.origin.y.floor() as i32 - pad;
        let max_y = (bbox.origin.y + bbox.size.height).ceil() as i32 + pad;
        let bw = max_x - min_x;
        let bh = max_y - min_y;
        if bw <= 0 || bh <= 0 || bw > MAX_BITMAP_DIM || bh > MAX_BITMAP_DIM {
            return None;
        }

        let bwu = bw as usize;
        let bhu = bh as usize;
        let mut buf = vec![0u8; bwu * bhu];
        unsafe {
            let ctx = CGBitmapContextCreate(
                buf.as_mut_ptr().cast(),
                bwu,
                bhu,
                8,
                bwu,
                self.gray_cs,
                K_CG_IMAGE_ALPHA_NONE,
            );
            if ctx.is_null() {
                return None;
            }
            CGContextSetAllowsAntialiasing(ctx, true);
            CGContextSetShouldAntialias(ctx, true);
            CGContextSetAllowsFontSmoothing(ctx, smooth);
            CGContextSetShouldSmoothFonts(ctx, smooth);
            CGContextSetAllowsFontSubpixelPositioning(ctx, false);
            CGContextSetShouldSubpixelPositionFonts(ctx, false);
            CGContextSetAllowsFontSubpixelQuantization(ctx, false);
            CGContextSetShouldSubpixelQuantizeFonts(ctx, false);

            CGContextSetGrayFillColor(ctx, 0.0, 1.0);
            CGContextFillRect(
                ctx,
                CGRect {
                    origin: CGPoint { x: 0.0, y: 0.0 },
                    size: CGSize {
                        width: bwu as CGFloat,
                        height: bhu as CGFloat,
                    },
                },
            );
            CGContextSetGrayFillColor(ctx, 1.0, 1.0);

            if fake_italic {
                CGContextTranslateCTM(ctx, -min_x as CGFloat, -min_y as CGFloat);
                CGContextConcatCTM(
                    ctx,
                    CGAffineTransform {
                        a: 1.0,
                        b: 0.0,
                        c: ITALIC_SHEAR,
                        d: 1.0,
                        tx: 0.0,
                        ty: 0.0,
                    },
                );
                let pos = CGPoint { x: 0.0, y: 0.0 };
                CTFontDrawGlyphs(ct_font, &glyph_id, &pos, 1, ctx);
            } else {
                let pos = CGPoint {
                    x: -min_x as CGFloat,
                    y: -min_y as CGFloat,
                };
                CTFontDrawGlyphs(ct_font, &glyph_id, &pos, 1, ctx);
            }
            CGContextRelease(ctx);
        }

        let mut x0 = bwu;
        let mut y0 = bhu;
        let mut x1 = 0usize;
        let mut y1 = 0usize;
        let mut any_lit = false;
        for y in 0..bhu {
            let row = &buf[y * bwu..(y + 1) * bwu];
            for (x, &v) in row.iter().enumerate() {
                if v != 0 {
                    any_lit = true;
                    if x < x0 {
                        x0 = x;
                    }
                    if x > x1 {
                        x1 = x;
                    }
                    if y < y0 {
                        y0 = y;
                    }
                    if y > y1 {
                        y1 = y;
                    }
                }
            }
        }
        if !any_lit {
            return None;
        }

        let cw = x1 - x0 + 1;
        let ch = y1 - y0 + 1;
        let mut data = Vec::with_capacity(cw * ch);
        for y in y0..=y1 {
            let start = y * bwu + x0;
            data.extend_from_slice(&buf[start..start + cw]);
        }

        let mut img = SwashImage::new();
        img.content = SwashContent::Mask;
        // Row 0 of CGBitmapContext sits at CG y = max_y; baseline (CG y = 0) sits at row max_y.
        img.placement = Placement {
            left: min_x + x0 as i32,
            top: max_y - y0 as i32,
            width: cw as u32,
            height: ch as u32,
        };
        img.data = data;
        Some(img)
    }
}

impl Drop for MacFontRasterizer {
    fn drop(&mut self) {
        self.clear();
        if !self.gray_cs.is_null() {
            unsafe { CGColorSpaceRelease(self.gray_cs) };
        }
    }
}

fn is_color_ct_font(ct_font: *mut c_void) -> bool {
    unsafe { (CTFontGetSymbolicTraits(ct_font) & K_CT_FONT_TRAIT_COLOR_GLYPHS) != 0 }
}

unsafe fn ct_font_post_script_name(ct: *const c_void) -> Option<String> {
    let actual_cf = unsafe { CTFontCopyPostScriptName(ct) };
    if actual_cf.is_null() {
        return None;
    }
    let mut buf = [0u8; 256];
    let ok = unsafe {
        CFStringGetCString(
            actual_cf,
            buf.as_mut_ptr().cast::<c_char>(),
            buf.len() as CFIndex,
            K_CF_STRING_ENCODING_UTF8,
        )
    };
    unsafe { CFRelease(actual_cf) };
    if ok == 0 {
        return None;
    }
    let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    std::str::from_utf8(&buf[..len]).ok().map(str::to_owned)
}

fn score_var_instance_name(ps_name: &str, font_weight: u16) -> u8 {
    let lower = ps_name.to_ascii_lowercase();
    let s = lower
        .split_once('-')
        .map_or(lower.as_str(), |(_, tail)| tail);
    let is_semi = s.contains("semibold") || s.contains("demibold");
    let is_extra_bold = s.contains("extrabold") || s.contains("ultrabold");
    let is_bold = s.contains("bold") && !is_semi && !is_extra_bold;
    let is_heavy = s.contains("heavy") || s.contains("black");
    let is_medium = s.contains("medium");
    let is_extra_light = s.contains("extralight") || s.contains("ultralight") || s.contains("thin");
    let is_light = s.contains("light") && !is_extra_light;
    let has_weight_mod =
        is_semi || is_extra_bold || is_bold || is_heavy || is_medium || is_extra_light || is_light;
    let is_regular = !has_weight_mod
        && (s.contains("regular")
            || s.contains("normal")
            || s.contains("book")
            || s == "italic"
            || s == "oblique");

    if font_weight >= 750 {
        if is_heavy || is_extra_bold {
            3
        } else if is_bold {
            2
        } else if is_semi {
            1
        } else {
            0
        }
    } else if font_weight >= 650 {
        if is_bold {
            3
        } else if is_semi {
            2
        } else if is_heavy {
            1
        } else {
            0
        }
    } else if font_weight >= 550 {
        if is_semi {
            3
        } else if is_bold {
            2
        } else if is_medium {
            1
        } else {
            0
        }
    } else if font_weight >= 450 {
        if is_medium {
            3
        } else if is_regular {
            2
        } else {
            0
        }
    } else if font_weight >= 350 {
        if is_regular {
            3
        } else if is_medium {
            2
        } else if is_light {
            1
        } else {
            0
        }
    } else if is_light {
        3
    } else if is_extra_light {
        2
    } else if is_regular {
        1
    } else {
        0
    }
}

unsafe fn pick_named_var_instance(
    arr: *const c_void,
    count: CFIndex,
    size: CGFloat,
    font_weight: u16,
) -> Option<*mut c_void> {
    let mut best: Option<(*mut c_void, u8)> = None;
    for idx in 0..count {
        let desc = unsafe { CFArrayGetValueAtIndex(arr, idx) };
        let ct = unsafe { CTFontCreateWithFontDescriptor(desc, size, ptr::null()) };
        if ct.is_null() {
            continue;
        }
        let score = unsafe { ct_font_post_script_name(ct) }
            .map(|name| score_var_instance_name(&name, font_weight))
            .unwrap_or(0);
        if score > 0 && best.is_none_or(|(_, best_score)| score > best_score) {
            if let Some((prev, _)) = best.replace((ct, score)) {
                unsafe { CFRelease(prev) };
            }
        } else {
            unsafe { CFRelease(ct) };
        }
    }
    best.map(|(ct, _)| ct)
}

fn create_verified_ct_font(
    ps_name: &str,
    size: CGFloat,
    accept: impl FnOnce(&str) -> bool,
) -> Option<*mut c_void> {
    unsafe {
        let cf_name = CFStringCreateWithBytes(
            ptr::null(),
            ps_name.as_ptr(),
            ps_name.len() as CFIndex,
            K_CF_STRING_ENCODING_UTF8,
            0,
        );
        if cf_name.is_null() {
            return None;
        }
        let ct = CTFontCreateWithName(cf_name, size, ptr::null());
        CFRelease(cf_name);
        if ct.is_null() {
            return None;
        }
        let matches = ct_font_post_script_name(ct).is_some_and(|s| accept(&s));
        if matches {
            Some(ct)
        } else {
            CFRelease(ct);
            None
        }
    }
}

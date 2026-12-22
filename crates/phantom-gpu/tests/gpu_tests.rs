use phantom_config::themes::{RgbColor, Theme};
use phantom_gpu::atlas::{
    GlyphAtlas, ShelfPacker, apply_font_thickening, apply_synthetic_bold, apply_synthetic_italic,
    parse_font_features,
};
use phantom_gpu::builtin_glyphs::{
    is_builtin_glyph, rasterize_builtin_glyph, rasterize_builtin_glyph_with_thickness,
};
use phantom_gpu::custom_shader::{
    CURSORSTYLE_BAR, CURSORSTYLE_BLOCK, CURSORSTYLE_BLOCK_HOLLOW, CURSORSTYLE_LOCK,
    CURSORSTYLE_UNDERLINE, CustomShaderUniforms, PostUniforms, compile_custom_shader_source,
    current_shader_date, is_glsl_shadertoy, transpile_shadertoy_glsl_to_wgsl,
};
use phantom_gpu::image_pipeline::{
    BackgroundImageFit, BackgroundImagePosition, compute_image_quad,
    compute_unicode_placement_quad, decode_image_to_rgba, decode_png_bytes,
};
use phantom_gpu::renderer::{
    AlphaBlending, FLAG_BLINK, FLAG_CURSOR_BEAM, FLAG_CURSOR_BLOCK, FLAG_CURSOR_HOLLOW,
    FLAG_CURSOR_UNDERLINE, FLAG_CUSTOM_DECO_RGBA, FLAG_DEFAULT_BG, FLAG_HIDDEN,
    FLAG_HYPERLINK_HOVER, FLAG_OVERLINE, FLAG_SELECTED, FLAG_STRIKETHROUGH, GpuCellInstance,
    PaneRenderExtras, RenderStyleOptions, SearchHighlightRange, UiGlyphInstance, UiRectInstance,
    build_pane_cells_ex, enforce_minimum_contrast, hash_kitty_image, wcag_contrast_ratio,
};
use phantom_vt::{Cell, KittyImageFormat, ResolvedUnicodePlacement, Terminal};

#[test]
fn gpu_instance_structs_are_32_bytes() {
    assert_eq!(core::mem::size_of::<GpuCellInstance>(), 32);
    assert_eq!(core::mem::size_of::<UiRectInstance>(), 32);
    assert_eq!(core::mem::size_of::<UiGlyphInstance>(), 32);
    assert_eq!(core::mem::size_of::<PostUniforms>(), 4496);
    assert_eq!(core::mem::size_of::<CustomShaderUniforms>(), 4496);
    assert_eq!(core::mem::size_of::<CustomShaderUniforms>() % 16, 0);
}

#[test]
fn shelf_packer_and_ascii_fast_path_work() {
    let mut packer = ShelfPacker::new(64);
    assert_eq!(packer.alloc(20, 20), Some((1, 1)));
    assert_eq!(packer.alloc(20, 20), Some((22, 1)));
    assert_eq!(packer.alloc(20, 20), Some((43, 1)));
    assert_eq!(packer.alloc(20, 20), Some((1, 22)));

    let mut atlas = GlyphAtlas::new("", 14.0, 2.0);
    let first = atlas.get_ascii(b'A', false, false);
    let second = atlas.get_ascii(b'A', false, false);
    assert_eq!(first, second);
}

#[test]
fn all_wgsl_shaders_validate_with_naga() {
    let shaders = [
        ("cell.wgsl", include_str!("../../../shaders/cell.wgsl")),
        ("image.wgsl", include_str!("../../../shaders/image.wgsl")),
        ("ui.wgsl", include_str!("../../../shaders/ui.wgsl")),
        (
            "ui_text.wgsl",
            include_str!("../../../shaders/ui_text.wgsl"),
        ),
        (
            "post_passthrough.wgsl",
            include_str!("../../../shaders/post_passthrough.wgsl"),
        ),
    ];
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default(),
    );
    for (name, src) in shaders {
        let module = naga::front::wgsl::parse_str(src)
            .unwrap_or_else(|e| panic!("WGSL parse error in {name}: {}", e.emit_to_string(src)));
        validator
            .validate(&module)
            .unwrap_or_else(|e| panic!("WGSL validation error in {name}: {e:?}"));
    }
}

#[test]
fn builtin_powerline_and_block_glyphs_render_edge_to_edge() {
    let w = 16usize;
    let h = 32usize;

    let e0b0 = rasterize_builtin_glyph('\u{e0b0}', w as u32, h as u32).unwrap();
    assert_eq!(e0b0[16 * w], 255);
    assert_eq!(e0b0[w - 1], 0);
    assert_eq!(e0b0[(h - 1) * w + (w - 1)], 0);

    let e0b2 = rasterize_builtin_glyph('\u{e0b2}', w as u32, h as u32).unwrap();
    assert_eq!(e0b2[16 * w + (w - 1)], 255);
    assert_eq!(e0b2[0], 0);
    assert_eq!(e0b2[(h - 1) * w], 0);

    let full_block = rasterize_builtin_glyph('\u{2588}', w as u32, h as u32).unwrap();
    assert!(full_block.iter().all(|&a| a == 255));

    let mut atlas = GlyphAtlas::new("", 13.0, 2.0);
    let metrics = atlas.metrics();
    let g = atlas
        .get_char('\u{e0b0}', false, false, None)
        .expect("Powerline U+E0B0 should rasterize via built-in geometry");
    assert!(!g.is_color);
    assert_eq!(g.left, 0);
    assert_eq!(g.top, 0);
    assert_eq!(g.w, metrics.cell_w.round().max(1.0) as u16);
    assert_eq!(g.h, metrics.cell_h.round().max(1.0) as u16);
}

#[test]
fn builtin_box_drawing_braille_and_sextants_complete_and_thickened() {
    let w = 16u32;
    let h = 32u32;

    // All 128 Box Drawing codepoints (U+2500..=U+257F) must rasterize non-empty.
    for cp in 0x2500u32..=0x257fu32 {
        let ch = char::from_u32(cp).unwrap();
        assert!(is_builtin_glyph(ch), "expected U+{cp:04X} builtin");
        let mask = rasterize_builtin_glyph(ch, w, h)
            .unwrap_or_else(|| panic!("U+{cp:04X} returned None"));
        assert_eq!(mask.len(), (w * h) as usize);
        assert!(mask.iter().any(|&a| a > 0), "U+{cp:04X} mask was blank");
    }

    // Horizontal line ─ spans left-to-right edge seamlessly.
    let hline = rasterize_builtin_glyph('\u{2500}', w, h).unwrap();
    assert_eq!(hline[16 * w as usize], 255);
    assert_eq!(hline[16 * w as usize + (w as usize - 1)], 255);

    // Increasing adjust-box-thickness strictly increases stroke coverage.
    let thin = rasterize_builtin_glyph_with_thickness('\u{253c}', w, h, 0.0).unwrap();
    let thick = rasterize_builtin_glyph_with_thickness('\u{253c}', w, h, 3.0).unwrap();
    let thin_sum: u64 = thin.iter().map(|&v| v as u64).sum();
    let thick_sum: u64 = thick.iter().map(|&v| v as u64).sum();
    assert!(
        thick_sum > thin_sum,
        "expected thick ({thick_sum}) > thin ({thin_sum})"
    );

    // Double corner ╔ leaves an empty interior gap between double lines.
    let dbl = rasterize_builtin_glyph('\u{2554}', w, h).unwrap();
    assert!(dbl.contains(&255));
    assert!(dbl.contains(&0));

    // All 256 Braille Patterns (U+2800..=U+28FF): blank at 0x2800, non-empty otherwise.
    for cp in 0x2800u32..=0x28ffu32 {
        let ch = char::from_u32(cp).unwrap();
        let mask = rasterize_builtin_glyph(ch, w, h).unwrap();
        if cp == 0x2800 {
            assert!(mask.iter().all(|&a| a == 0));
        } else {
            assert!(mask.iter().any(|&a| a > 0), "U+{cp:04X} braille was blank");
        }
    }

    // All 60 Legacy Computing sextants (U+1FB00..=U+1FB3B).
    for cp in 0x1fb00u32..=0x1fb3bu32 {
        let ch = char::from_u32(cp).unwrap();
        let mask = rasterize_builtin_glyph(ch, w, h).unwrap();
        assert!(mask.iter().any(|&a| a > 0), "U+{cp:04X} sextant was blank");
        assert!(mask.contains(&0), "U+{cp:04X} sextant was full");
    }
    // U+1FB00 is top-left sextant only.
    let s0 = rasterize_builtin_glyph('\u{1fb00}', 12, 18).unwrap();
    assert_eq!(s0[12 + 2], 255); // top-left
    assert_eq!(s0[12 + 9], 0); // top-right
    assert_eq!(s0[12 * 14 + 2], 0); // bottom-left
}

#[test]
fn cjk_chinese_glyph_rasterizes_within_two_cells() {
    let mut atlas = GlyphAtlas::new("", 13.0, 2.0);
    let metrics = atlas.metrics();
    let g = atlas
        .get_char('中', false, false, None)
        .expect("CJK fallback should rasterize Chinese glyph");
    assert!(!g.is_color);
    assert!(g.w > 0 && g.h > 0);
    assert!(
        (g.left as f32 + g.w as f32) <= 2.0 * metrics.cell_w + 2.0,
        "glyph ({}+{}) exceeded 2*cell_w ({})",
        g.left,
        g.w,
        2.0 * metrics.cell_w
    );
}

#[test]
fn wcag_minimum_contrast_enforces_ratio() {
    let black = RgbColor::new(0, 0, 0);
    let white = RgbColor::new(255, 255, 255);
    assert!((wcag_contrast_ratio(black, white) - 21.0).abs() < 0.05);

    // Same gray fg/bg adjusted to >= 4.5.
    let mid_gray = RgbColor::new(110, 110, 110);
    let adjusted = enforce_minimum_contrast(mid_gray, mid_gray, 4.5);
    assert!(
        wcag_contrast_ratio(adjusted, mid_gray) >= 4.5,
        "ratio was {}",
        wcag_contrast_ratio(adjusted, mid_gray)
    );

    // Low ratio <= 1.0 leaves color unchanged.
    assert_eq!(enforce_minimum_contrast(mid_gray, mid_gray, 1.0), mid_gray);

    // Dark-on-dark boosts toward white to meet 7.0.
    let dark_bg = RgbColor::new(24, 24, 28);
    let dim_fg = RgbColor::new(40, 42, 48);
    let fixed = enforce_minimum_contrast(dim_fg, dark_bg, 7.0);
    assert!(wcag_contrast_ratio(fixed, dark_bg) >= 7.0);
}

#[test]
fn sgr_cursor_search_bold_bright_and_opacity_cells_parity() {
    let mut term = Terminal::new(20, 5);
    // Row 0: bold indexed red (1 -> 9 when bold_is_bright), underline color red, overline, hidden, blink.
    term.feed(b"\x1b[1;31mA\x1b[0m");
    term.feed(b"\x1b[4;58;2;10;200;30mB\x1b[0m");
    term.feed(b"\x1b[53;8;5mC\x1b[0m");
    term.feed(b"\x1b[44mD\x1b[0m");
    // OSC 8 hyperlink on E
    term.feed(b"\x1b]8;;https://example.com\x07E\x1b]8;;\x07");

    let theme = Theme::default();
    let mut atlas = GlyphAtlas::new("", 13.0, 2.0);
    let mut opts = RenderStyleOptions {
        focused: false,
        bold_is_bright: true,
        background_opacity_cells: true,
        search_bg: Some(RgbColor::new(255, 220, 80)),
        search_fg: Some(RgbColor::new(10, 10, 10)),
        search_selected_bg: Some(RgbColor::new(255, 120, 40)),
        search_selected_fg: Some(RgbColor::new(255, 255, 255)),
        ..Default::default()
    };
    let extras = PaneRenderExtras {
        search_matches: vec![SearchHighlightRange {
            abs_row: 0,
            start_col: 3,
            end_col: 4,
            selected: true,
        }],
        hovered_hyperlink_id: Some(1),
        use_clear_bg_override: false,
        focused: true,
    };

    let mut cells = Vec::new();
    build_pane_cells_ex(&mut term, &theme, 0.5, &opts, &extras, 0.5, &mut atlas, &mut cells);

    let find = |col: u16| cells.iter().find(|c| c.grid_pos == [col, 0]).unwrap();

    // 'A' bold indexed 1 upgraded to bright red palette[9].
    let a = find(0);
    assert_eq!(a.fg_rgba, theme.palette[9].to_rgba_u32(255));
    assert_ne!(a.flags_deco & FLAG_DEFAULT_BG, 0);

    // 'B' has custom underline color (SGR 58).
    let b = find(1);
    assert_ne!(b.flags_deco & FLAG_CUSTOM_DECO_RGBA, 0);
    assert_eq!(b.deco_rgba, RgbColor::new(10, 200, 30).to_rgba_u32(255));

    // 'C' has overline, hidden, and blink flags.
    let c = find(2);
    assert_ne!(c.flags_deco & FLAG_OVERLINE, 0);
    assert_ne!(c.flags_deco & FLAG_HIDDEN, 0);
    assert_ne!(c.flags_deco & FLAG_BLINK, 0);

    // 'D' matches selected search highlight and respects background_opacity_cells (alpha ~128).
    let d = find(3);
    assert_eq!(d.flags_deco & FLAG_DEFAULT_BG, 0);
    assert_eq!(d.bg_rgba, RgbColor::new(255, 120, 40).to_rgba_u32(128));
    assert_eq!(d.fg_rgba, RgbColor::new(255, 255, 255).to_rgba_u32(255));

    // 'E' is OSC 8 hovered hyperlink.
    let e = find(4);
    assert_ne!(e.flags_deco & FLAG_HYPERLINK_HOVER, 0);

    // Cursor at col 5 is unfocused hollow block.
    let cur = find(5);
    assert_ne!(cur.flags_deco & FLAG_CURSOR_BLOCK, 0);
    assert_ne!(cur.flags_deco & FLAG_CURSOR_HOLLOW, 0);

    // When focused, hollow bit is cleared.
    opts.focused = true;
    opts.background_opacity_cells = false;
    cells.clear();
    build_pane_cells_ex(&mut term, &theme, 0.5, &opts, &extras, 0.5, &mut atlas, &mut cells);
    let cur_focused = cells.iter().find(|c| c.grid_pos == [5, 0]).unwrap();
    assert_ne!(cur_focused.flags_deco & FLAG_CURSOR_BLOCK, 0);
    assert_eq!(cur_focused.flags_deco & FLAG_CURSOR_HOLLOW, 0);

    // Selection flag propagates.
    term.selection = Some(phantom_vt::Selection {
        start_abs_row: 0,
        start_col: 0,
        end_abs_row: 0,
        end_col: 1,
    });
    cells.clear();
    build_pane_cells_ex(&mut term, &theme, 0.5, &opts, &extras, 0.5, &mut atlas, &mut cells);
    assert_ne!(cells.iter().find(|c| c.grid_pos == [0, 0]).unwrap().flags_deco & FLAG_SELECTED, 0);
}

#[test]
fn ligature_and_grapheme_cluster_shaping_and_thickening() {
    let mut atlas = GlyphAtlas::new("", 13.0, 2.0);
    let slices = atlas.shape_run("->", 2, false, false);
    assert_eq!(slices.len(), 2);
    assert!(slices.iter().any(Option::is_some));

    let slices3 = atlas.shape_run("===", 3, false, false);
    assert_eq!(slices3.len(), 3);
    assert!(slices3.iter().all(Option::is_some));

    // Combining grapheme cluster (`e` + acute accent).
    let g = atlas.shape_grapheme("e\u{0301}", 1, false, false);
    assert!(g.is_some());

    // Build pane cells with a grapheme cluster directly in GraphemePool.
    let mut term = Terminal::new(16, 2);
    term.feed(b"X -> != === <= |>");
    let gid = term.graphemes.intern("e\u{0301}");
    if let Some((row, _meta)) = term.screen_mut().ring.hot_row_pair_mut(0) {
        row[0] = Cell::grapheme(gid, 0, false, 0);
    }
    let mut cells = Vec::new();
    build_pane_cells_ex(
        &mut term,
        &Theme::default(),
        0.5,
        &RenderStyleOptions::default(),
        &PaneRenderExtras::default(),
        1.0,
        &mut atlas,
        &mut cells,
    );
    assert!(cells.iter().any(|c| c.grid_pos == [0, 0] && c.atlas_uv[2] > 0));

    // Font thickening is monotonic non-decreasing and strengthens strokes.
    let mut mask = vec![0, 0, 128, 0, 0];
    let before = mask.clone();
    apply_font_thickening(&mut mask, 5, 1, 255);
    for (a, b) in before.iter().zip(mask.iter()) {
        assert!(b >= a);
    }
    assert!(mask[2] > before[2]);
    assert!(mask[1] > 0 && mask[3] > 0);

    // Feature parsing disables ligatures when ligatures=false and parses +/-/= tags.
    let ff = parse_font_features(&["-calt".into(), "+ss01".into(), "cv02=3".into()], false);
    assert!(ff.features.iter().any(|f| f.tag.as_bytes() == b"liga" && f.value == 0));
    assert!(ff.features.iter().any(|f| f.tag.as_bytes() == b"ss01" && f.value == 1));
    assert!(ff.features.iter().any(|f| f.tag.as_bytes() == b"cv02" && f.value == 3));
}

#[test]
fn shadertoy_glsl_transpiles_and_validates_with_naga() {
    let crt_glsl = r#"
        #version 330 core
        void mainImage(out vec4 fragColor, in vec2 fragCoord) {
            vec2 uv = fragCoord / iResolution.xy;
            vec4 tex = texture(iChannel0, uv);
            float scan = 0.9 + 0.1 * sin(fragCoord.y * 1.5 + iTime * 2.0);
            float vignette = smoothstep(0.95, 0.2, length(uv - 0.5));
            float m = mod(fragCoord.y, 4.0);
            float f = fract(uv.x * 10.0);
            vec3 col = mix(tex.rgb * scan, tex.rgb * (0.8 + 0.05 * m + 0.02 * f), 0.5);
            fragColor = vec4(col * vignette, tex.a);
        }
    "#;
    assert!(is_glsl_shadertoy(crt_glsl));
    let wgsl = transpile_shadertoy_glsl_to_wgsl(crt_glsl)
        .unwrap_or_else(|e| panic!("CRT GLSL transpile failed: {e}"));
    assert!(compile_custom_shader_source(crt_glsl).is_ok());
    assert!(wgsl.contains("textureSampleLevel"));

    let cursor_glsl = r#"
        #define TRAIL_DECAY 0.25
        float ease(float t) {
            return 1.0 - pow(1.0 - clamp(t, 0.0, 1.0), 3.0);
        }
        mat2 rot2d(float a) {
            float s = sin(a), c = cos(a);
            return mat2(c, -s, s, c);
        }
        void mainImage(out vec4 o, in vec2 p) {
            vec2 uv = p / iResolution.xy;
            vec4 base = texture(iChannel0, uv);
            vec2 cur = iCurrentCursor.xy / iResolution.xy;
            vec2 prev = iPreviousCursor.xy / iResolution.xy;
            float elapsed = (iTime - iTimeCursorChange) / TRAIL_DECAY;
            float t = ease(elapsed);
            vec2 delta = (cur - prev) * rot2d(atan(cur.y, cur.x) + atan(0.5));
            float d = length(uv - mix(prev, cur, t));
            vec3 trail = mix(iPreviousCursorColor.rgb, iCurrentCursorColor.rgb, t);
            float acc = 0.0;
            for (int i = 0; i < 4; i++) {
                acc += float(i) * 0.01;
            }
            float active = iFocus == 1 ? 1.0 : 0.2;
            o = vec4(base.rgb + trail * smoothstep(0.08, 0.0, d) * active * (1.0 + acc + iTimeDelta + float(iFrame) * 0.0 + length(delta) * 0.0), base.a);
        }
    "#;
    compile_custom_shader_source(cursor_glsl)
        .unwrap_or_else(|e| panic!("Cursor GLSL transpile failed: {e}"));

    // Real-world cursor trail shader with vec2+scalar max(), 1.0 - uv, and function-like #define.
    let real_cursor_trail = r#"
        #define HALF(v) ((v) * 0.5)
        const vec4 TRAIL_COLOR = vec4(0.48, 0.64, 0.97, 0.75);
        const float DURATION = 0.25;
        float getSdfRectangle(in vec2 p, in vec2 xy, in vec2 b) {
            vec2 d = abs(p - xy) - b;
            return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0);
        }
        vec2 normalizeCoord(vec2 value, float isPosition) {
            return (value * 2.0 - (iResolution.xy * isPosition)) / iResolution.y;
        }
        void mainImage(out vec4 fragColor, in vec2 fragCoord) {
            vec2 uv = fragCoord / iResolution.xy;
            vec2 inv = 1.0 - uv;
            vec4 base = texture(iChannel0, uv);
            float progress = clamp((iTime - iTimeCursorChange) / DURATION, 0.0, 1.0);
            vec2 vu = normalizeCoord(fragCoord, 1.0);
            vec2 curPos = normalizeCoord(iCurrentCursor.xy, 1.0);
            vec2 curSize = normalizeCoord(iCurrentCursor.zw, 0.0);
            float sdf = getSdfRectangle(vu, curPos + vec2(HALF(curSize.x), -HALF(curSize.y)), HALF(curSize));
            float glow = (1.0 - smoothstep(0.0, 0.03, sdf)) * (1.0 - progress) * clamp(inv.x + inv.y, 0.0, 1.0);
            fragColor = mix(base, TRAIL_COLOR, glow * 0.5);
        }
    "#;
    compile_custom_shader_source(real_cursor_trail)
        .unwrap_or_else(|e| panic!("Real cursor trail GLSL transpile failed: {e}"));

    // Native WGSL shader still passes cleanly.
    let passthrough = include_str!("../../../shaders/post_passthrough.wgsl");
    assert!(!is_glsl_shadertoy(passthrough));
    assert!(compile_custom_shader_source(passthrough).is_ok());

    // Broken shaders fail gracefully without panicking.
    assert!(compile_custom_shader_source("void mainImage(out vec4 c, in vec2 p) { @@@ }").is_err());
    assert!(compile_custom_shader_source("fn broken( -> { }").is_err());
}

#[test]
fn shadertoy_glsl_swizzle_lhs_assignments_validate() {
    let swizzle_glsl = r#"
        void mainImage(out vec4 fragColor, in vec2 fragCoord) {
            vec2 uv = fragCoord / iResolution.xy;
            vec4 col = texture(iChannel0, uv);
            float scan = 0.92 + 0.08 * sin(fragCoord.y * 1.5);
            col.rgb *= scan;
            float edge = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
            if (edge < 0.015) {
                col.rgb = mix(col.rgb, vec3(0.3, 0.9, 0.8), 0.7);
            }
            uv.xy += 0.01;
            fragColor = col;
        }
    "#;
    let wgsl = compile_custom_shader_source(swizzle_glsl)
        .unwrap_or_else(|e| panic!("Swizzle GLSL transpile failed: {e}"));
    assert!(wgsl.contains("let _sw ="));
}

#[test]
fn image_decode_rgb_rgba_png_and_quad_layout() {
    // RGB24 -> RGBA8
    let (w, h, rgba) = decode_image_to_rgba(
        KittyImageFormat::Rgb24,
        2,
        1,
        &[255, 0, 0, 0, 255, 0],
    )
    .unwrap();
    assert_eq!((w, h), (2, 1));
    assert_eq!(rgba, vec![255, 0, 0, 255, 0, 255, 0, 255]);

    // RGBA32 passthrough
    let (_, _, rgba2) = decode_image_to_rgba(
        KittyImageFormat::Rgba32,
        1,
        1,
        &[10, 20, 30, 40],
    )
    .unwrap();
    assert_eq!(rgba2, vec![10, 20, 30, 40]);

    // Real encoded PNG (2x2 RGBA).
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, 2, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&[
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 128,
            ])
            .unwrap();
    }
    let (pw, ph, p_rgba) = decode_png_bytes(&png_bytes).unwrap();
    assert_eq!((pw, ph), (2, 2));
    assert_eq!(p_rgba.len(), 16);
    assert_eq!(&p_rgba[12..16], &[255, 255, 255, 128]);
    assert!(decode_image_to_rgba(KittyImageFormat::Png, 0, 0, &png_bytes).is_ok());
    assert!(decode_png_bytes(b"not a png").is_err());

    // Quad layout modes
    let (dest, uv) = compute_image_quad(
        800.0,
        600.0,
        100.0,
        100.0,
        BackgroundImageFit::Contain,
        BackgroundImagePosition::Center,
        false,
    );
    assert_eq!(dest, [100.0, 0.0, 600.0, 600.0]);
    assert_eq!(uv, [0.0, 0.0, 1.0, 1.0]);

    let (dest_cov, uv_cov) = compute_image_quad(
        800.0,
        400.0,
        100.0,
        100.0,
        BackgroundImageFit::Cover,
        BackgroundImagePosition::Center,
        false,
    );
    assert_eq!(dest_cov, [0.0, 0.0, 800.0, 400.0]);
    assert!((uv_cov[0] - 0.0).abs() < 1e-4);
    assert!((uv_cov[1] - 0.25).abs() < 1e-4);
    assert!((uv_cov[3] - 0.75).abs() < 1e-4);

    let (dest_rep, uv_rep) = compute_image_quad(
        800.0,
        600.0,
        200.0,
        150.0,
        BackgroundImageFit::None,
        BackgroundImagePosition::TopLeft,
        true,
    );
    assert_eq!(dest_rep, [0.0, 0.0, 800.0, 600.0]);
    assert_eq!(uv_rep, [0.0, 0.0, 4.0, 4.0]);
}

#[test]
fn ghostty_v140_test_shaders_and_all_uniforms_validate() {
    // Verbatim copy of Ghostty v1.4.0 src/renderer/shaders/test_shadertoy_crt.glsl
    let ghostty_crt = r#"
vec2 curve(vec2 uv)
{
	uv = (uv - 0.5) * 2.0;
	uv *= 1.1;
	uv.x *= 1.0 + pow((abs(uv.y) / 5.0), 2.0);
	uv.y *= 1.0 + pow((abs(uv.x) / 4.0), 2.0);
	uv  = (uv / 2.0) + 0.5;
	uv =  uv *0.92 + 0.04;
	return uv;
}
void mainImage( out vec4 fragColor, in vec2 fragCoord )
{
    vec2 q = fragCoord.xy / iResolution.xy;
    vec2 uv = q;
    uv = curve( uv );
    vec3 oricol = texture( iChannel0, vec2(q.x,q.y) ).xyz;
    vec3 col;
	float x =  sin(0.3*iTime+uv.y*21.0)*sin(0.7*iTime+uv.y*29.0)*sin(0.3+0.33*iTime+uv.y*31.0)*0.0017;

    col.r = texture(iChannel0,vec2(x+uv.x+0.001,uv.y+0.001)).x+0.05;
    col.g = texture(iChannel0,vec2(x+uv.x+0.000,uv.y-0.002)).y+0.05;
    col.b = texture(iChannel0,vec2(x+uv.x-0.002,uv.y+0.000)).z+0.05;
    col.r += 0.08*texture(iChannel0,0.75*vec2(x+0.025, -0.027)+vec2(uv.x+0.001,uv.y+0.001)).x;
    col.g += 0.05*texture(iChannel0,0.75*vec2(x+-0.022, -0.02)+vec2(uv.x+0.000,uv.y-0.002)).y;
    col.b += 0.08*texture(iChannel0,0.75*vec2(x+-0.02, -0.018)+vec2(uv.x-0.002,uv.y+0.000)).z;

    col = clamp(col*0.6+0.4*col*col*1.0,0.0,1.0);

    float vig = (0.0 + 1.0*16.0*uv.x*uv.y*(1.0-uv.x)*(1.0-uv.y));
	col *= vec3(pow(vig,0.3));

    col *= vec3(0.95,1.05,0.95);
	col *= 2.8;

	float scans = clamp( 0.35+0.35*sin(3.5*iTime+uv.y*iResolution.y*1.5), 0.0, 1.0);

	float s = pow(scans,1.7);
	col = col*vec3( 0.4+0.7*s) ;

    col *= 1.0+0.01*sin(110.0*iTime);
	if (uv.x < 0.0 || uv.x > 1.0)
		col *= 0.0;
	if (uv.y < 0.0 || uv.y > 1.0)
		col *= 0.0;

	col*=1.0-0.65*vec3(clamp((mod(fragCoord.x, 2.0)-1.0)*2.0,0.0,1.0));

    float comp = smoothstep( 0.1, 0.9, sin(iTime) );

    fragColor = vec4(col,1.0);
}
"#;
    compile_custom_shader_source(ghostty_crt)
        .unwrap_or_else(|e| panic!("Ghostty test_shadertoy_crt.glsl failed: {e}"));

    // Verbatim copy of Ghostty v1.4.0 src/renderer/shaders/test_shadertoy_focus.glsl
    let ghostty_focus = r#"
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    vec4 terminal = texture2D(iChannel0, uv);
    vec3 color = terminal.rgb;
    if (iFocus > 0) {
        float timeSinceFocus = iTime - iTimeFocus;
        float fadeOut = max(0.0, 1.0 - (timeSinceFocus / 3.0));
        color = mix(color, vec3(0.0, 1.0, 0.0), fadeOut * 0.4);
        float borderSize = 5.0;
        vec2 pixelCoord = fragCoord;
        bool isBorder = pixelCoord.x < borderSize ||
                       pixelCoord.x > iResolution.x - borderSize ||
                       pixelCoord.y < borderSize ||
                       pixelCoord.y > iResolution.y - borderSize;
        if (isBorder) {
            float pulse = sin(timeSinceFocus * 2.0) * 0.1 + 0.9;
            color = vec3(0.0, 1.0, 1.0) * pulse;
        }
    } else {
        color = mix(color, vec3(1.0, 0.0, 0.0), 0.3);
    }
    fragColor = vec4(color, 1.0);
}
"#;
    compile_custom_shader_source(ghostty_focus)
        .unwrap_or_else(|e| panic!("Ghostty test_shadertoy_focus.glsl failed: {e}"));

    // Full uniform & CURSORSTYLE_* parity shader.
    let all_uniforms = r#"
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iChannelResolution[0].xy;
    vec3 pal = iPalette[1] + iPalette[15].rgb;
    float s = iTime + iTimeDelta + iFrameRate + float(iFrame) + iChannelTime[0] + iSampleRate;
    s += iMouse.x + iDate.x + iDate.w + iTimeCursorChange + iTimeFocus + float(iFocus + iCursorVisible);
    vec3 theme = iBackgroundColor + iForegroundColor + iCursorColor + iCursorText
        + iSelectionForegroundColor + iSelectionBackgroundColor;
    int styleSum = CURSORSTYLE_BLOCK + CURSORSTYLE_BLOCK_HOLLOW + CURSORSTYLE_BAR
        + CURSORSTYLE_UNDERLINE + CURSORSTYLE_LOCK;
    float isBlock = (iCurrentCursorStyle == CURSORSTYLE_BLOCK || iPreviousCursorStyle == CURSORSTYLE_BAR) ? 1.0 : 0.0;
    vec4 cur = iCurrentCursor + iPreviousCursor + iCurrentCursorColor + iPreviousCursorColor;
    vec4 tex = texture2D(iChannel0, uv);
    vec3 col = tex.rgb + (pal + theme + cur.rgb) * 0.0 + vec3(s * 0.0 + float(styleSum) * 0.0 + isBlock * 0.0);
    fragColor = vec4(col, tex.a);
}
"#;
    let wgsl = compile_custom_shader_source(all_uniforms)
        .unwrap_or_else(|e| panic!("All-uniforms GLSL failed: {e}"));
    assert!(wgsl.contains("u.i_palette[1].xyz"));
    assert!(wgsl.contains("u.i_channel_time[0].x"));
    assert!(wgsl.contains("u.i_channel_resolution[0].xyz"));
    assert_eq!(CURSORSTYLE_BLOCK, 0);
    assert_eq!(CURSORSTYLE_BLOCK_HOLLOW, 1);
    assert_eq!(CURSORSTYLE_BAR, 2);
    assert_eq!(CURSORSTYLE_UNDERLINE, 3);
    assert_eq!(CURSORSTYLE_LOCK, 4);

    let date = current_shader_date();
    assert!(date[0] >= 2024.0, "unexpected year: {}", date[0]);
    assert!((1.0..=12.0).contains(&date[1]), "unexpected month: {}", date[1]);
    assert!((1.0..=31.0).contains(&date[2]), "unexpected day: {}", date[2]);
    assert!((0.0..86_400.0).contains(&date[3]), "unexpected secs: {}", date[3]);
}

#[test]
fn alpha_blending_modes_and_linear_corrected_shader() {
    assert_eq!(AlphaBlending::from_ghostty_str("native"), AlphaBlending::Native);
    assert_eq!(AlphaBlending::from_ghostty_str("linear"), AlphaBlending::Linear);
    assert_eq!(
        AlphaBlending::from_ghostty_str("linear-corrected"),
        AlphaBlending::LinearCorrected
    );
    assert_eq!(AlphaBlending::Native.as_uniform_f32(), 0.0);
    assert_eq!(AlphaBlending::Linear.as_uniform_f32(), 1.0);
    assert_eq!(AlphaBlending::LinearCorrected.as_uniform_f32(), 2.0);
    assert!(include_str!("../../../shaders/cell.wgsl").contains("correct_alpha_linear"));
}

#[test]
fn synthetic_bold_italic_and_font_variations() {
    // Synthetic bold widens by +1px and increases total ink coverage via alpha blend.
    let mut mask = vec![0, 200, 0, 0, 200, 0];
    let mut w = 3u32;
    let orig_sum: u32 = mask.iter().map(|&v| v as u32).sum();
    apply_synthetic_bold(&mut mask, &mut w, 2);
    assert_eq!(w, 4);
    let bold_sum: u32 = mask.iter().map(|&v| v as u32).sum();
    assert!(bold_sum > orig_sum);
    assert_eq!(mask[2], 200);

    // Synthetic italic shears top rows rightward relative to bottom row.
    let upright = vec![
        0, 255, 0,
        0, 255, 0,
        0, 255, 0,
        0, 255, 0,
    ];
    let (sheared, sw) = apply_synthetic_italic(&upright, 3, 4, 0.5);
    assert!(sw > 3);
    let top_row = &sheared[..sw as usize];
    let bot_row = &sheared[3 * sw as usize..];
    let top_peak = top_row.iter().enumerate().max_by_key(|(_, v)| **v).unwrap().0;
    let bot_peak = bot_row.iter().enumerate().max_by_key(|(_, v)| **v).unwrap().0;
    assert!(top_peak > bot_peak, "expected top_peak ({top_peak}) > bot_peak ({bot_peak})");

    // GlyphAtlas defaults match Ghostty (synthetic styles enabled) and setters invalidate cache.
    let mut atlas = GlyphAtlas::new("", 13.0, 2.0);
    assert_eq!(atlas.synthetic_styles(), (true, true, true));
    assert!(atlas.set_font_variations(vec![("wght".into(), 600.0)]));
    assert!(!atlas.set_font_variations(vec![("wght".into(), 600.0)]));
    assert!(atlas.get_ascii(b'A', false, false).is_some());
    assert!(atlas.set_synthetic_styles(false, false, false));
    assert_eq!(atlas.synthetic_styles(), (false, false, false));
    assert!(atlas.get_ascii(b'A', true, true).is_some());
}

#[test]
fn builtin_octants_legacy_computing_and_geometric_triangles() {
    let w = 16u32;
    let h = 32u32;

    // All 230 Legacy Computing Supplement octants (U+1CD00..=U+1CDE5).
    for cp in 0x1cd00u32..=0x1cde5u32 {
        let ch = char::from_u32(cp).unwrap();
        assert!(is_builtin_glyph(ch), "expected U+{cp:04X} builtin");
        let mask = rasterize_builtin_glyph(ch, w, h)
            .unwrap_or_else(|| panic!("U+{cp:04X} returned None"));
        assert!(mask.iter().any(|&a| a > 0), "U+{cp:04X} octant was blank");
        assert!(mask.contains(&0), "U+{cp:04X} octant was full");
    }
    // U+1CD00 is OCTANT-3 (left column, second row from top).
    let o0 = rasterize_builtin_glyph('\u{1cd00}', 8, 16).unwrap();
    assert_eq!(o0[8 + 1], 0);
    assert_eq!(o0[5 * 8 + 1], 255);
    assert_eq!(o0[5 * 8 + 6], 0);

    // Symbols for Legacy Computing U+1FB3C..=U+1FBAF (skipping unallocated U+1FB93) & U+1FBBD..=U+1FBBF.
    for cp in (0x1fb3cu32..=0x1fbafu32)
        .filter(|&c| c != 0x1fb93)
        .chain(0x1fbbdu32..=0x1fbbfu32)
    {
        let ch = char::from_u32(cp).unwrap();
        assert!(is_builtin_glyph(ch), "expected U+{cp:04X} builtin");
        let mask = rasterize_builtin_glyph(ch, w, h)
            .unwrap_or_else(|| panic!("U+{cp:04X} returned None"));
        assert!(mask.iter().any(|&a| a > 0), "U+{cp:04X} was blank");
    }
    assert!(!is_builtin_glyph('\u{1fb93}'));
    assert!(rasterize_builtin_glyph('\u{1fb93}', w, h).is_none());

    // Medium shade full block U+1FB90 renders uniformly at alpha 128.
    let med = rasterize_builtin_glyph('\u{1fb90}', w, h).unwrap();
    assert!(med.iter().all(|&a| a == 128));

    // Geometric corner triangles (solid & outlined).
    for cp in (0x25e2u32..=0x25e5u32)
        .chain(0x25f8u32..=0x25fau32)
        .chain(core::iter::once(0x25ffu32))
    {
        let ch = char::from_u32(cp).unwrap();
        let mask = rasterize_builtin_glyph(ch, w, h).unwrap();
        assert!(mask.iter().any(|&a| a > 0), "U+{cp:04X} triangle was blank");
        assert!(mask.contains(&0), "U+{cp:04X} triangle was full");
    }
}

#[test]
fn kitty_image_hash_tracks_frame_index_and_mid_buffer_pixels() {
    let mut buf = vec![0u8; 8192];
    let h0 = hash_kitty_image(32, 64, 0, &buf);
    let h_frame = hash_kitty_image(32, 64, 1, &buf);
    assert_ne!(h0, h_frame);

    buf[4096] = 255;
    let h_mid = hash_kitty_image(32, 64, 0, &buf);
    assert_ne!(h0, h_mid);
}

#[cfg(target_os = "macos")]
#[test]
fn macos_shortcut_symbol_glyphs_rasterize() {
    let mut atlas = GlyphAtlas::new("Menlo", 14.0, 2.0);
    for ch in ['⌘', '⇧', '⌥', '⌃', '↩', '⌫', '↑', '↓'] {
        let g = atlas
            .get_char(ch, false, false, Some(25.0))
            .unwrap_or_else(|| panic!("missing macOS shortcut symbol glyph: {ch}"));
        assert!(g.w > 0 && g.h > 0, "empty glyph for {ch}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn mask_atlas_growth_preserves_color_emoji_slots_and_drops_stale_mask_uploads() {
    let mut atlas = GlyphAtlas::new("", 13.0, 2.0);
    let moons = ['🌑', '🌒', '🌓', '🌔', '🌕', '🌖', '🌗', '🌘'];
    let initial_color_size = atlas.color_packer.size;
    let mut before = Vec::new();
    for ch in moons {
        let g = atlas
            .get_char(ch, false, false, None)
            .unwrap_or_else(|| panic!("missing moon emoji: {ch}"));
        assert!(g.is_color, "expected {ch} to rasterize in color atlas");
        before.push(g);
    }
    assert_eq!(atlas.color_packer.size, initial_color_size);

    // Rasterize enough distinct CJK chars to force mask_packer to grow past color_packer.
    for cp in 0x4e00u32..(0x4e00u32 + 500) {
        if let Some(ch) = char::from_u32(cp) {
            let _ = atlas.get_char(ch, false, false, None);
        }
    }
    assert!(
        atlas.mask_packer.size > atlas.color_packer.size,
        "expected mask atlas ({}) to outgrow color atlas ({})",
        atlas.mask_packer.size,
        atlas.color_packer.size
    );
    assert_eq!(atlas.color_packer.size, initial_color_size);

    // Cached color emoji slots must survive mask atlas growth untouched.
    for (ch, orig) in moons.into_iter().zip(before) {
        let after = atlas.get_char(ch, false, false, None).unwrap();
        assert_eq!(after.u, orig.u, "{ch} u changed");
        assert_eq!(after.v, orig.v, "{ch} v changed");
        assert_eq!(after.w, orig.w, "{ch} w changed");
        assert_eq!(after.h, orig.h, "{ch} h changed");
        assert!(after.is_color);
    }

    // All remaining mask pending uploads must fit strictly inside the resized mask atlas.
    let mask_sz = atlas.mask_packer.size;
    for up in &atlas.pending_uploads {
        if !up.is_color {
            assert!(
                up.x + up.w <= mask_sz && up.y + up.h <= mask_sz,
                "stale mask upload out of bounds: ({}, {}, {}, {}) > {mask_sz}",
                up.x,
                up.y,
                up.w,
                up.h
            );
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn color_atlas_growth_preserves_mask_slots_and_drops_stale_color_uploads() {
    let mut atlas = GlyphAtlas::new("", 13.0, 2.0);
    let mask_chars: Vec<char> = ('A'..='Z').chain(['中', '文']).collect();
    let initial_mask_size = atlas.mask_packer.size;
    let mut before = Vec::new();
    for &ch in &mask_chars {
        let g = atlas
            .get_char(ch, false, false, None)
            .unwrap_or_else(|| panic!("missing mask glyph: {ch}"));
        assert!(!g.is_color, "expected {ch} to rasterize in mask atlas");
        before.push(g);
    }
    assert_eq!(atlas.mask_packer.size, initial_mask_size);

    // Rasterize enough distinct color emojis to force color_packer to grow past mask_packer.
    for cp in (0x1F300u32..=0x1F5FF)
        .chain(0x1F600u32..=0x1F64F)
        .chain(0x1F900u32..=0x1F9FF)
    {
        if atlas.color_packer.size > atlas.mask_packer.size {
            break;
        }
        if let Some(ch) = char::from_u32(cp) {
            let _ = atlas.get_char(ch, false, false, None);
        }
    }
    assert!(
        atlas.color_packer.size > atlas.mask_packer.size,
        "expected color atlas ({}) to outgrow mask atlas ({})",
        atlas.color_packer.size,
        atlas.mask_packer.size
    );
    assert_eq!(atlas.mask_packer.size, initial_mask_size);

    // Cached ASCII & CJK mask slots must survive color atlas growth untouched.
    for (ch, orig) in mask_chars.into_iter().zip(before) {
        let after = atlas.get_char(ch, false, false, None).unwrap();
        assert_eq!(after.u, orig.u, "{ch} u changed");
        assert_eq!(after.v, orig.v, "{ch} v changed");
        assert_eq!(after.w, orig.w, "{ch} w changed");
        assert_eq!(after.h, orig.h, "{ch} h changed");
        assert!(!after.is_color);
    }

    // All remaining color pending uploads must fit strictly inside the resized color atlas.
    let color_sz = atlas.color_packer.size;
    for up in &atlas.pending_uploads {
        if up.is_color {
            assert!(
                up.x + up.w <= color_sz && up.y + up.h <= color_sz,
                "stale color upload out of bounds: ({}, {}, {}, {}) > {color_sz}",
                up.x,
                up.y,
                up.w,
                up.h
            );
        }
    }
}

#[test]
fn unfocused_split_pane_renders_steady_hollow_cursor() {
    use phantom_vt::CursorStyle;

    let theme = Theme::default();
    let mut atlas = GlyphAtlas::new("", 13.0, 2.0);
    let opts = RenderStyleOptions {
        focused: true,
        ..Default::default()
    };

    for (style, expected_flag) in [
        (CursorStyle::Block, FLAG_CURSOR_BLOCK),
        (CursorStyle::Bar, FLAG_CURSOR_BEAM),
        (CursorStyle::Underline, FLAG_CURSOR_UNDERLINE),
    ] {
        let mut term = Terminal::new(10, 2);
        term.screen_mut().cursor.style = style;

        // Focused pane inside focused window renders its requested cursor without hollow bit.
        let mut cells = Vec::new();
        let active_extras = PaneRenderExtras {
            focused: true,
            ..Default::default()
        };
        build_pane_cells_ex(&mut term, &theme, 0.5, &opts, &active_extras, 1.0, &mut atlas, &mut cells);
        let active_cur = cells.iter().find(|c| c.grid_pos == [0, 0]).unwrap();
        assert_ne!(active_cur.flags_deco & expected_flag, 0);
        assert_eq!(active_cur.flags_deco & FLAG_CURSOR_HOLLOW, 0);

        // Inactive split pane inside focused window always renders hollow block cursor.
        cells.clear();
        let inactive_extras = PaneRenderExtras {
            focused: false,
            ..Default::default()
        };
        build_pane_cells_ex(&mut term, &theme, 0.5, &opts, &inactive_extras, 1.0, &mut atlas, &mut cells);
        let inactive_cur = cells.iter().find(|c| c.grid_pos == [0, 0]).unwrap();
        assert_ne!(inactive_cur.flags_deco & FLAG_CURSOR_BLOCK, 0);
        assert_ne!(inactive_cur.flags_deco & FLAG_CURSOR_HOLLOW, 0);
        assert_eq!(inactive_cur.flags_deco & FLAG_CURSOR_BEAM, 0);
        assert_eq!(inactive_cur.flags_deco & FLAG_CURSOR_UNDERLINE, 0);
    }
}

#[test]
fn kitty_unicode_placeholder_cells_suppress_tofu_and_compute_centered_quads() {
    let theme = Theme::default();
    let mut atlas = GlyphAtlas::new("", 13.0, 2.0);
    atlas.pending_uploads.clear();
    let opts = RenderStyleOptions::default();
    let extras = PaneRenderExtras::default();

    let mut term = Terminal::new(10, 2);
    // Bare U+10EEEE and grapheme U+10EEEE+diacritics with underline, fg ID, bg color, and SGR 58.
    term.feed(
        "\x1b[4;38;2;1;2;3;48;2;10;20;30;58;5;7m\u{10EEEE}\u{10EEEE}\u{0305}\u{0305}\x1b[0m"
            .as_bytes(),
    );

    let mut cells = Vec::new();
    build_pane_cells_ex(&mut term, &theme, 0.5, &opts, &extras, 1.0, &mut atlas, &mut cells);
    let deco_mask = 0x7 | FLAG_STRIKETHROUGH | FLAG_OVERLINE | FLAG_CUSTOM_DECO_RGBA;
    let expected_bg = RgbColor::new(10, 20, 30).to_rgba_u32(255);
    for col in [0u16, 1u16] {
        let inst = cells
            .iter()
            .find(|c| c.grid_pos == [col, 0])
            .unwrap_or_else(|| panic!("missing placeholder cell at col {col}"));
        assert_eq!(inst.atlas_uv, [0, 0, 0, 0], "tofu glyph emitted at col {col}");
        assert_eq!(inst.flags_deco & deco_mask, 0, "deco leaked at col {col}");
        assert_eq!(inst.bg_rgba, expected_bg, "bg lost at col {col}");
    }
    assert!(
        atlas.pending_uploads.is_empty(),
        "placeholder cells must not rasterize into glyph atlas"
    );

    let approx = |a: f32, b: f32| (a - b).abs() < 1e-4;
    let run = |image_row, image_col, width, virtual_cols, virtual_rows, sx, sy, sw, sh| {
        ResolvedUnicodePlacement {
            abs_row: 0,
            col: image_col as u16,
            image_id: 1,
            placement_id: 0,
            image_row,
            image_col,
            width,
            virtual_cols,
            virtual_rows,
            source_x: sx,
            source_y: sy,
            source_w: sw,
            source_h: sh,
        }
    };

    // Width-fit vertical centering: 200x100 in 2x4 grid of 10x10 cells (20x40px -> fitted 20x10 at y=15).
    assert_eq!(
        compute_unicode_placement_quad(&run(0, 0, 2, 2, 4, 0, 0, 0, 0), 200, 100, 10.0, 10.0, 5.0, 100.0, 0),
        None
    );
    let (d, uv) = compute_unicode_placement_quad(
        &run(1, 0, 2, 2, 4, 0, 0, 0, 0),
        200,
        100,
        10.0,
        10.0,
        5.0,
        100.0,
        1,
    )
    .unwrap();
    assert!(approx(d[0], 5.0) && approx(d[1], 115.0) && approx(d[2], 20.0) && approx(d[3], 5.0));
    assert!(approx(uv[0], 0.0) && approx(uv[1], 0.0) && approx(uv[2], 1.0) && approx(uv[3], 0.5));

    // Height-fit horizontal centering: 100x200 in 4x2 grid of 10x10 cells (40x20px -> fitted 10x20 at x=15).
    assert_eq!(
        compute_unicode_placement_quad(&run(0, 0, 1, 4, 2, 0, 0, 0, 0), 100, 200, 10.0, 10.0, 0.0, 0.0, 0),
        None
    );
    let (d, uv) = compute_unicode_placement_quad(
        &run(0, 0, 4, 4, 2, 0, 0, 0, 0),
        100,
        200,
        10.0,
        10.0,
        2.0,
        3.0,
        0,
    )
    .unwrap();
    assert!(approx(d[0], 17.0) && approx(d[1], 3.0) && approx(d[2], 10.0) && approx(d[3], 10.0));
    assert!(approx(uv[0], 0.0) && approx(uv[1], 0.0) && approx(uv[2], 1.0) && approx(uv[3], 0.5));

    // Exact-fit multi-row slicing.
    let (d, uv) = compute_unicode_placement_quad(
        &run(1, 0, 2, 4, 2, 0, 0, 0, 0),
        40,
        20,
        10.0,
        10.0,
        10.0,
        20.0,
        1,
    )
    .unwrap();
    assert!(approx(d[0], 10.0) && approx(d[1], 30.0) && approx(d[2], 20.0) && approx(d[3], 10.0));
    assert!(approx(uv[0], 0.0) && approx(uv[1], 0.5) && approx(uv[2], 0.5) && approx(uv[3], 1.0));

    // source_x/y/w/h sub-rect cropping.
    let (d, uv) = compute_unicode_placement_quad(
        &run(0, 0, 4, 4, 2, 20, 30, 40, 20),
        100,
        100,
        10.0,
        10.0,
        0.0,
        0.0,
        0,
    )
    .unwrap();
    assert!(approx(d[0], 0.0) && approx(d[1], 0.0) && approx(d[2], 40.0) && approx(d[3], 10.0));
    assert!(approx(uv[0], 0.2) && approx(uv[1], 0.3) && approx(uv[2], 0.6) && approx(uv[3], 0.4));
}

#[test]
fn font_blending_and_ui_text_uv_shader_contracts() {
    let cell_wgsl = include_str!("../../../shaders/cell.wgsl");
    assert!(cell_wgsl.contains("render_flags"));
    assert!(cell_wgsl.contains("correct_alpha_linear"));

    let ui_wgsl = include_str!("../../../shaders/ui_text.wgsl");
    assert!(ui_wgsl.contains("correct_alpha_linear"));
    assert!(ui_wgsl.contains("uv_min"));
    assert!(ui_wgsl.contains("uv_max"));
    assert!(ui_wgsl.contains("mix(raw_uv0, raw_uv1, c)"));
    assert!(ui_wgsl.contains("clamp(in.uv, in.uv_min, in.uv_max)"));
}

#[test]
fn non_ligature_operator_run_reuses_cached_single_cell_glyph() {
    let mut atlas = GlyphAtlas::new("", 13.0, 1.0);
    let opts = RenderStyleOptions {
        ligatures: false,
        ..Default::default()
    };
    atlas.apply_style_options(&opts);
    let dash = atlas
        .get_ascii(b'-', false, false)
        .expect("dash glyph should rasterize");
    let slices = atlas.shape_run("--", 2, false, false);
    assert_eq!(slices, vec![Some(dash), Some(dash)]);
}

#[cfg(target_os = "macos")]
#[test]
fn macos_pingfang_cjk_regular_and_bold_and_coretext_smoothing() {
    let mut atlas = GlyphAtlas::new("Menlo", 13.0, 1.0);
    let metrics = atlas.metrics();
    let sample_sum = |atlas: &mut GlyphAtlas, ch: char, bold: bool| -> (phantom_gpu::AtlasGlyph, u64) {
        atlas.pending_uploads.clear();
        let g = atlas
            .get_char(ch, bold, false, None)
            .unwrap_or_else(|| panic!("missing CJK glyph {ch} (bold={bold})"));
        assert!(!g.is_color);
        assert!(g.w > 0 && g.h > 0);
        assert!(
            (g.left as f32 + g.w as f32) <= 2.0 * metrics.cell_w + 1.0,
            "glyph {ch} (bold={bold}) exceeded 2*cell_w: {} + {} > {}",
            g.left,
            g.w,
            2.0 * metrics.cell_w
        );
        let sum: u64 = atlas
            .pending_uploads
            .last()
            .expect("expected upload for uncached glyph")
            .data
            .iter()
            .map(|&v| v as u64)
            .sum();
        (g, sum)
    };

    for ch in ['中', '设', '计', '（', '）'] {
        let (_, reg_sum) = sample_sum(&mut atlas, ch, false);
        let (_, bold_sum) = sample_sum(&mut atlas, ch, true);
        assert_ne!(
            reg_sum, bold_sum,
            "expected PingFang SC bold coverage to differ from regular for {ch}"
        );
        assert!(
            bold_sum > reg_sum,
            "expected PingFang SC bold ({bold_sum}) > regular ({reg_sum}) for {ch}"
        );
    }

    // CoreText font smoothing (`font_thicken = true`) increases ink coverage cleanly.
    let mut unthick = GlyphAtlas::new("Menlo", 13.0, 1.0);
    unthick.pending_uploads.clear();
    let g_unthick = unthick.get_ascii(b'E', false, false).unwrap();
    let sum_unthick: u64 = unthick
        .pending_uploads
        .last()
        .unwrap()
        .data
        .iter()
        .map(|&v| v as u64)
        .sum();

    let mut thick = GlyphAtlas::new("Menlo", 13.0, 1.0);
    let opts = RenderStyleOptions {
        font_thicken: true,
        font_thicken_strength: 255,
        ..Default::default()
    };
    assert!(thick.apply_style_options(&opts));
    thick.pending_uploads.clear();
    let g_thick = thick.get_ascii(b'E', false, false).unwrap();
    let sum_thick: u64 = thick
        .pending_uploads
        .last()
        .unwrap()
        .data
        .iter()
        .map(|&v| v as u64)
        .sum();

    assert!(g_thick.w >= g_unthick.w && g_thick.h > 0);
    assert!(
        sum_thick > sum_unthick,
        "expected CoreText smooth coverage ({sum_thick}) > non-smooth ({sum_unthick})"
    );
}

#[test]
fn default_fonts_align_with_ghostty_across_scenarios() {
    let mut atlas = GlyphAtlas::new("", 13.0, 1.0);
    assert_eq!(atlas.font_family(), "JetBrains Mono");

    let sample_sum =
        |atlas: &mut GlyphAtlas, bold: bool, italic: bool| -> (phantom_gpu::AtlasGlyph, u64) {
            atlas.pending_uploads.clear();
            let g = atlas
                .get_ascii(b'E', bold, italic)
                .unwrap_or_else(|| panic!("missing JetBrains Mono 'E' (bold={bold}, italic={italic})"));
            assert!(g.w > 0 && g.h > 0);
            let sum: u64 = atlas
                .pending_uploads
                .last()
                .expect("expected upload for uncached glyph")
                .data
                .iter()
                .map(|&v| v as u64)
                .sum();
            (g, sum)
        };

    let (_, reg_sum) = sample_sum(&mut atlas, false, false);
    let (_, bold_sum) = sample_sum(&mut atlas, true, false);
    let (_, _ital_sum) = sample_sum(&mut atlas, false, true);
    let (_, _bi_sum) = sample_sum(&mut atlas, true, true);
    assert!(
        bold_sum > reg_sum,
        "expected JetBrains Mono Bold coverage ({bold_sum}) > Regular ({reg_sum})"
    );

    // JetBrains Mono ligatures shape cleanly.
    let arrow = atlas.shape_run("->", 2, false, false);
    assert_eq!(arrow.len(), 2);
    assert!(arrow.iter().any(Option::is_some));
    let eq3 = atlas.shape_run("===", 3, false, false);
    assert_eq!(eq3.len(), 3);
    assert!(eq3.iter().all(Option::is_some));

    // Built-in Nerd Font symbols render on both default JetBrains Mono and explicit Menlo.
    let icons = ['\u{e0a0}', '\u{f07b}', '\u{e7a8}', '\u{f179}'];
    for ic in icons {
        let g = atlas
            .get_char(ic, false, false, None)
            .unwrap_or_else(|| panic!("missing Nerd Font icon U+{:04X} on default atlas", ic as u32));
        assert!(!g.is_color && g.w > 0 && g.h > 0);
    }
    let mut menlo = GlyphAtlas::new("Menlo", 13.0, 1.0);
    for ic in icons {
        let g = menlo
            .get_char(ic, false, false, None)
            .unwrap_or_else(|| panic!("missing Nerd Font icon U+{:04X} on Menlo", ic as u32));
        assert!(!g.is_color && g.w > 0 && g.h > 0);
    }

    // "Symbols Nerd Font" alias resolves cleanly in fallbacks/codepoint maps.
    let mut aliased = GlyphAtlas::new("", 13.0, 1.0);
    let alias_opts = RenderStyleOptions {
        font_family_fallbacks: vec!["Symbols Nerd Font".into()],
        font_codepoint_map: vec![(0xE000, 0xF8FF, "Symbols Nerd Font".into())],
        ..Default::default()
    };
    assert!(aliased.apply_style_options(&alias_opts));
    let g_alias = aliased.get_char('\u{e7a8}', false, false, None).unwrap();
    assert!(!g_alias.is_color && g_alias.w > 0 && g_alias.h > 0);

    // font-style-bold/italic = false disables bold/italic styling.
    let mut no_style = GlyphAtlas::new("", 13.0, 1.0);
    let disable_opts = RenderStyleOptions {
        disable_bold: true,
        disable_italic: true,
        ..Default::default()
    };
    assert!(no_style.apply_style_options(&disable_opts));
    let reg = no_style.get_ascii(b'E', false, false).unwrap();
    assert_eq!(no_style.get_ascii(b'E', true, false), Some(reg));
    assert_eq!(no_style.get_ascii(b'E', false, true), Some(reg));
}

#[cfg(target_os = "macos")]
#[test]
fn macos_explicit_sf_mono_still_resolves_with_weights() {
    let mut sf = GlyphAtlas::new("SF Mono", 13.0, 1.0);
    assert!(
        matches!(sf.font_family(), "SF Mono" | ".SF NS Mono"),
        "expected explicit 'SF Mono' to resolve to SF Mono, got {:?}",
        sf.font_family()
    );

    let sample_sum =
        |atlas: &mut GlyphAtlas, bold: bool, italic: bool| -> (phantom_gpu::AtlasGlyph, u64) {
            atlas.pending_uploads.clear();
            let g = atlas
                .get_ascii(b'E', bold, italic)
                .unwrap_or_else(|| panic!("missing SF Mono 'E' (bold={bold}, italic={italic})"));
            assert!(g.w > 0 && g.h > 0);
            let sum: u64 = atlas
                .pending_uploads
                .last()
                .expect("expected upload for uncached glyph")
                .data
                .iter()
                .map(|&v| v as u64)
                .sum();
            (g, sum)
        };

    let (_, reg_sum) = sample_sum(&mut sf, false, false);
    let (_, bold_sum) = sample_sum(&mut sf, true, false);
    let (_, _ital_sum) = sample_sum(&mut sf, false, true);
    let (_, _bi_sum) = sample_sum(&mut sf, true, true);
    assert!(
        bold_sum > reg_sum,
        "expected SF Mono Bold coverage ({bold_sum}) > Regular ({reg_sum})"
    );

    let mut hi_dpi = GlyphAtlas::new("", 14.0, 2.0);
    for ch in ['⌘', '⇧', '⌥', '⌃', '↩', '⌫', '↑', '↓'] {
        let g = hi_dpi
            .get_char(ch, false, false, Some(25.0))
            .unwrap_or_else(|| panic!("missing macOS shortcut symbol glyph on JetBrains Mono: {ch}"));
        assert!(g.w > 0 && g.h > 0, "empty glyph for {ch}");
    }
}

#[test]
fn available_font_families_and_fractional_reconfigure() {
    let mut atlas = GlyphAtlas::new("", 13.0, 1.0);
    let families = atlas.available_font_families();
    let jb = families
        .iter()
        .find(|f| f.name == "JetBrains Mono")
        .expect("bundled JetBrains Mono must be listed");
    assert!(jb.monospaced);
    assert!(
        families.iter().all(|f| !f.name.starts_with('.')),
        "dot-prefixed internal fonts should be excluded"
    );
    // Monospace entries come before proportional entries.
    if let Some(first_prop) = families.iter().position(|f| !f.monospaced) {
        assert!(
            families[first_prop..].iter().all(|f| !f.monospaced),
            "monospace fonts must sort before proportional fonts"
        );
    }

    assert!(atlas.reconfigure("JetBrains Mono", 13.2, 1.0));
    assert!(!atlas.reconfigure("JetBrains Mono", 13.2, 1.0));
    assert!(atlas.reconfigure("Symbols Nerd Font Mono", 13.2, 1.0));
}

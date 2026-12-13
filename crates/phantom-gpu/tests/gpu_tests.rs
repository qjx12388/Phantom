use phantom_gpu::atlas::{GlyphAtlas, ShelfPacker};
use phantom_gpu::builtin_glyphs::rasterize_builtin_glyph;
use phantom_gpu::renderer::{GpuCellInstance, UiGlyphInstance, UiRectInstance};

#[test]
fn gpu_instance_structs_are_32_bytes() {
    assert_eq!(core::mem::size_of::<GpuCellInstance>(), 32);
    assert_eq!(core::mem::size_of::<UiRectInstance>(), 32);
    assert_eq!(core::mem::size_of::<UiGlyphInstance>(), 32);
}

#[test]
fn shelf_packer_and_ascii_fast_path_work() {
    let mut packer = ShelfPacker::new(64);
    assert_eq!(packer.alloc(20, 20), Some((1, 1)));
    assert_eq!(packer.alloc(20, 20), Some((22, 1)));
    assert_eq!(packer.alloc(20, 20), Some((43, 1)));
    // Wraps to next shelf cleanly
    assert_eq!(packer.alloc(20, 20), Some((1, 22)));

    let mut atlas = GlyphAtlas::new("", 14.0, 2.0);
    // Warm ASCII cache (if host system has at least one fallback font)
    let first = atlas.get_ascii(b'A', false, false);
    let second = atlas.get_ascii(b'A', false, false);
    assert_eq!(first, second);
}

#[test]
fn all_wgsl_shaders_validate_with_naga() {
    let shaders = [
        ("cell.wgsl", include_str!("../../../shaders/cell.wgsl")),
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

    let e0b1 = rasterize_builtin_glyph('\u{e0b1}', w as u32, h as u32).unwrap();
    assert!(e0b1.contains(&255));
    assert!(e0b1[16 * w + (w - 1)] > 0);

    let e0b3 = rasterize_builtin_glyph('\u{e0b3}', w as u32, h as u32).unwrap();
    assert!(e0b3.contains(&255));
    assert!(e0b3[16 * w] > 0);

    let e0b4 = rasterize_builtin_glyph('\u{e0b4}', w as u32, h as u32).unwrap();
    assert_eq!(e0b4[16 * w], 255);
    assert_eq!(e0b4[w - 1], 0);

    let e0b6 = rasterize_builtin_glyph('\u{e0b6}', w as u32, h as u32).unwrap();
    assert_eq!(e0b6[16 * w + (w - 1)], 255);
    assert_eq!(e0b6[0], 0);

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

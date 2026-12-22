pub mod atlas;
pub mod builtin_glyphs;
pub mod custom_shader;
pub mod image_pipeline;
#[cfg(target_os = "macos")]
mod macos_font;
pub mod renderer;
pub mod style;

pub use atlas::{AtlasGlyph, CellMetrics, GlyphAtlas, ShelfPacker};
pub use custom_shader::{
    CustomShaderUniforms, PostUniforms, compile_custom_shader_source, current_shader_date,
    is_glsl_shadertoy, transpile_shadertoy_glsl_to_wgsl, validate_wgsl,
};
pub use image_pipeline::{
    BackgroundImageFit, BackgroundImagePosition, compute_image_quad,
    compute_unicode_placement_quad, decode_image_to_rgba, decode_png_bytes, load_image_file,
};
pub use renderer::{
    GpuCellInstance, GpuError, PaneRenderExtras, PaneRenderView, RenderStyleOptions, Renderer,
    SearchHighlightRange, UiGlyphInstance, UiRectInstance, UiTextRun, build_pane_cells_ex,
    enforce_minimum_contrast, wcag_contrast_ratio,
};
pub use style::AlphaBlending;

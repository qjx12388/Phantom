use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use bytemuck::{Pod, Zeroable};
use phantom_config::themes::{RgbColor, Theme};
use phantom_vt::{Color, CursorStyle, KITTY_UNICODE_PLACEHOLDER, KittyPlacement, StyleFlags, Terminal};
use thiserror::Error;
use wgpu::util::DeviceExt;

use crate::atlas::{AtlasGlyph, GlyphAtlas, INITIAL_ATLAS_SIZE};
use crate::custom_shader::{
    CURSORSTYLE_BAR, CURSORSTYLE_BLOCK, CURSORSTYLE_BLOCK_HOLLOW, CURSORSTYLE_UNDERLINE,
    CustomShaderUniforms, compile_custom_shader_source, current_shader_date,
};
use crate::image_pipeline::{
    BackgroundImageFit, BackgroundImagePosition, compute_image_quad,
    compute_unicode_placement_quad, decode_image_to_rgba, load_image_file,
};
pub use crate::style::{
    AlphaBlending, PaneRenderExtras, RenderStyleOptions, SearchHighlightRange,
    enforce_minimum_contrast, wcag_contrast_ratio,
};

const CELL_WGSL: &str = include_str!("../../../shaders/cell.wgsl");
const IMAGE_WGSL: &str = include_str!("../../../shaders/image.wgsl");
const UI_WGSL: &str = include_str!("../../../shaders/ui.wgsl");
const UI_TEXT_WGSL: &str = include_str!("../../../shaders/ui_text.wgsl");
const POST_PASSTHROUGH_WGSL: &str = include_str!("../../../shaders/post_passthrough.wgsl");

const DEFAULT_SEARCH_BG: RgbColor = RgbColor::new(0xFF, 0xE5, 0x7F);
const DEFAULT_SEARCH_FG: RgbColor = RgbColor::new(0x1D, 0x1F, 0x21);
const DEFAULT_SEARCH_SELECTED_BG: RgbColor = RgbColor::new(0xFF, 0x9B, 0x42);
const DEFAULT_SEARCH_SELECTED_FG: RgbColor = RgbColor::new(0x1D, 0x1F, 0x21);

#[derive(Debug, Error)]
pub enum GpuError {
    #[error("failed to create surface: {0}")]
    Surface(String),
    #[error("no suitable GPU adapter found")]
    NoAdapter,
    #[error("GPU device request failed: {0}")]
    Device(String),
}

/// 32-byte GPU instance representing one terminal cell.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct GpuCellInstance {
    pub grid_pos: [u16; 2],
    pub atlas_uv: [u16; 4],
    pub glyph_offset: [i16; 2],
    pub fg_rgba: u32,
    pub bg_rgba: u32,
    pub flags_deco: u32,
    pub deco_rgba: u32,
}

const _: () = assert!(core::mem::size_of::<GpuCellInstance>() == 32);

/// 32-byte GPU instance representing an SDF UI chrome rectangle.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct UiRectInstance {
    pub rect: [f32; 4],
    pub fill_rgba: u32,
    pub border_rgba: u32,
    pub radius_px: f32,
    pub border_width: f32,
}

const _: () = assert!(core::mem::size_of::<UiRectInstance>() == 32);

/// 32-byte GPU instance representing a pixel-positioned UI glyph.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct UiGlyphInstance {
    pub pos_px: [f32; 2],
    pub size_px: [f32; 2],
    pub atlas_uv: [u16; 4],
    pub fg_rgba: u32,
    pub is_color: u32,
}

const _: () = assert!(core::mem::size_of::<UiGlyphInstance>() == 32);

const MAX_PANE_UNIFORMS: usize = 32;

// Bit flags packed into `GpuCellInstance::flags_deco`.
pub const FLAG_STRIKETHROUGH: u32 = 1 << 3;
pub const FLAG_SELECTED: u32 = 1 << 4;
pub const FLAG_CURSOR_BLOCK: u32 = 1 << 5;
pub const FLAG_CURSOR_BEAM: u32 = 1 << 6;
pub const FLAG_CURSOR_UNDERLINE: u32 = 1 << 7;
pub const FLAG_COLOR_GLYPH: u32 = 1 << 8;
pub const FLAG_DEFAULT_BG: u32 = 1 << 9;
pub const FLAG_IS_WIDE: u32 = 1 << 10;
pub const FLAG_OVERLINE: u32 = 1 << 11;
pub const FLAG_HIDDEN: u32 = 1 << 12;
pub const FLAG_BLINK: u32 = 1 << 13;
pub const FLAG_CURSOR_HOLLOW: u32 = 1 << 14;
pub const FLAG_HYPERLINK_HOVER: u32 = 1 << 15;
pub const FLAG_CUSTOM_DECO_RGBA: u32 = 1 << 16;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CellUniforms {
    viewport_size: [f32; 2],
    cell_size: [f32; 2],
    atlas_size: [f32; 2], // [mask_atlas_size, color_atlas_size]
    pane_origin: [f32; 2],
    time_secs: f32,
    cursor_blink: f32,
    cursor_opacity: f32,
    alpha_blending_linear: f32,
    cursor_color: [f32; 4],
    cursor_text_color: [f32; 4],
    selection_bg: [f32; 4],
    underline_adj: [f32; 2],
    strike_adj: [f32; 2],
    overline_adj: [f32; 2],
    cursor_adj: [f32; 2],
    render_flags: [f32; 4], // [default_bg_opaque, 0, 0, 0]
}

const _: () = assert!(core::mem::size_of::<CellUniforms>() == 144);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ImageUniforms {
    viewport_size: [f32; 2],
    opacity: f32,
    repeat_mode: u32,
    dest_rect: [f32; 4],
    uv_rect: [f32; 4],
}

const _: () = assert!(core::mem::size_of::<ImageUniforms>() == 48);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct UiUniforms {
    viewport_size: [f32; 2],
    _pad: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct UiTextUniforms {
    viewport_size: [f32; 2],
    atlas_size: [f32; 2], // [mask_atlas_size, color_atlas_size]
    bg_hint_lin_and_mode: [f32; 4], // [linear ui_surface rgb, alpha_blending_mode]
}

const _: () = assert!(core::mem::size_of::<UiTextUniforms>() == 32);

#[derive(Clone, Debug)]
pub struct UiTextRun {
    pub x: f32,
    pub y: f32,
    pub text: String,
    pub px_size: f32,
    pub rgba: u32,
}

pub struct PaneRenderView<'a> {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub terminal: &'a mut Terminal,
    pub scroll_pixel_offset: f32,
}

struct PostPass {
    pipeline: wgpu::RenderPipeline,
}

struct OffscreenTarget {
    _tex: wgpu::Texture,
    view: wgpu::TextureView,
    bg: wgpu::BindGroup,
}

struct BackgroundImageState {
    _tex: wgpu::Texture,
    bg: wgpu::BindGroup,
    width: u32,
    height: u32,
    opacity: f32,
    position: BackgroundImagePosition,
    fit: BackgroundImageFit,
    repeat: bool,
}

struct CachedKittyTex {
    _tex: wgpu::Texture,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
    active_frame_index: usize,
    fingerprint: u64,
}

struct KittyDrawCmd {
    tex_key: (usize, u32),
    uniform_idx: usize,
    scissor: [u32; 4],
    z_index: i32,
}

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    caps_present_modes: Vec<wgpu::PresentMode>,
    faint_opacity: f32,
    alpha_blending_override: Option<AlphaBlending>,
    style_options: RenderStyleOptions,
    pub atlas: GlyphAtlas,

    mask_tex: wgpu::Texture,
    mask_view: wgpu::TextureView,
    color_tex: wgpu::Texture,
    color_view: wgpu::TextureView,
    atlas_sampler: wgpu::Sampler,

    cell_pipeline: wgpu::RenderPipeline,
    cell_bgl: wgpu::BindGroupLayout,
    cell_bind_group: wgpu::BindGroup,
    cell_uniform_buf: wgpu::Buffer,
    cell_uniform_stride: usize,
    cell_instance_buf: wgpu::Buffer,
    cell_instance_cap: usize,

    image_pipeline: wgpu::RenderPipeline,
    image_bgl: wgpu::BindGroupLayout,
    image_sampler_clamp: wgpu::Sampler,
    image_sampler_repeat: wgpu::Sampler,
    bg_image_uniform_buf: wgpu::Buffer,
    bg_image: Option<BackgroundImageState>,
    kitty_textures: HashMap<(usize, u32), CachedKittyTex>,
    kitty_uniform_buf: wgpu::Buffer,
    kitty_uniform_stride: usize,
    kitty_uniform_cap: usize,

    ui_pipeline: wgpu::RenderPipeline,
    ui_bind_group: wgpu::BindGroup,
    ui_uniform_buf: wgpu::Buffer,
    ui_instance_buf: wgpu::Buffer,
    ui_instance_cap: usize,

    ui_text_pipeline: wgpu::RenderPipeline,
    ui_text_bgl: wgpu::BindGroupLayout,
    ui_text_bind_group: wgpu::BindGroup,
    ui_text_uniform_buf: wgpu::Buffer,
    ui_text_instance_buf: wgpu::Buffer,
    ui_text_instance_cap: usize,

    post_passes: Vec<PostPass>,
    post_bgl: wgpu::BindGroupLayout,
    post_uniform_buf: wgpu::Buffer,
    offscreen_a: Option<OffscreenTarget>,
    offscreen_b: Option<OffscreenTarget>,
    shader_frame: i32,
    shader_frame_rate: f32,
    last_shader_time: f32,
    shader_mouse: [f32; 4],
    time_focus: f32,
    cur_cursor_rect: [f32; 4],
    prev_cursor_rect: [f32; 4],
    cur_cursor_color: [f32; 4],
    prev_cursor_color: [f32; 4],
    cur_cursor_style: i32,
    prev_cursor_style: i32,
    cur_cursor_visible: i32,
    time_cursor_change: f32,
}

impl Renderer {
    pub fn new(
        window: impl Into<wgpu::SurfaceTarget<'static>>,
        width: u32,
        height: u32,
        font_family: &str,
        font_size_pt: f32,
        scale_factor: f32,
    ) -> Result<Self, GpuError> {
        let instance = wgpu::Instance::default();
        let surface = instance
            .create_surface(window)
            .map_err(|e| GpuError::Surface(e.to_string()))?;

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .map_err(|_| GpuError::NoAdapter)?;

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("phantom-device"),
            required_features: wgpu::Features::empty(),
            required_limits:
                wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .map_err(|e| GpuError::Device(e.to_string()))?;

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| {
                matches!(
                    f,
                    wgpu::TextureFormat::Bgra8UnormSrgb | wgpu::TextureFormat::Rgba8UnormSrgb
                )
            })
            .or_else(|| caps.formats.first().copied())
            .ok_or(GpuError::NoAdapter)?;
        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Fifo) {
            wgpu::PresentMode::Fifo
        } else {
            caps.present_modes[0]
        };

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: width.max(1),
            height: height.max(1),
            present_mode,
            alpha_mode: caps.alpha_modes[0],
            color_space: wgpu::SurfaceColorSpace::Auto,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        let atlas = GlyphAtlas::new(font_family, font_size_pt, scale_factor);
        let (mask_tex, mask_view) = create_atlas_texture(
            &device,
            INITIAL_ATLAS_SIZE,
            wgpu::TextureFormat::R8Unorm,
            "mask-atlas",
        );
        // Lazy 1x1 dummy color texture until first color glyph arrives (saves 1 MB+ VRAM when pure text).
        let (color_tex, color_view) = create_atlas_texture(
            &device,
            1,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            "color-atlas-stub",
        );
        let atlas_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("atlas-sampler"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let align = device.limits().min_uniform_buffer_offset_alignment as usize;

        // Cell pipeline (dynamic uniform offset per pane so split views render independently)
        let cell_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cell-wgsl"),
            source: wgpu::ShaderSource::Wgsl(CELL_WGSL.into()),
        });
        let cell_uniform_stride = align.max(256).max(core::mem::size_of::<CellUniforms>());
        let cell_bgl = create_atlas_bgl(&device, "cell-bgl", true);
        let cell_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cell-uniforms"),
            size: (MAX_PANE_UNIFORMS * cell_uniform_stride) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cell_bind_group = build_atlas_bind_group(
            &device,
            &cell_bgl,
            &cell_uniform_buf,
            Some(core::mem::size_of::<CellUniforms>() as u64),
            &mask_view,
            &color_view,
            &atlas_sampler,
        );
        let cell_pl_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cell-pl-layout"),
            bind_group_layouts: &[Some(&cell_bgl)],
            immediate_size: 0,
        });
        let cell_attrs = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint16x2,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint16x4,
                offset: 4,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Sint16x2,
                offset: 12,
                shader_location: 2,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint32,
                offset: 16,
                shader_location: 3,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint32,
                offset: 20,
                shader_location: 4,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint32,
                offset: 24,
                shader_location: 5,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint32,
                offset: 28,
                shader_location: 6,
            },
        ];
        let cell_pipeline = create_instanced_pipeline(
            &device,
            &cell_pl_layout,
            &cell_shader,
            config.format,
            wgpu::VertexBufferLayout {
                array_stride: core::mem::size_of::<GpuCellInstance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &cell_attrs,
            },
            "cell-pipeline",
        );

        // Image pipeline (background image + Kitty Graphics Protocol placements)
        let image_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("image-wgsl"),
            source: wgpu::ShaderSource::Wgsl(IMAGE_WGSL.into()),
        });
        let image_sampler_clamp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("image-sampler-clamp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let image_sampler_repeat = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("image-sampler-repeat"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            ..Default::default()
        });
        let image_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("image-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(
                            core::mem::size_of::<ImageUniforms>() as u64,
                        ),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let image_pl_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("image-pl-layout"),
            bind_group_layouts: &[Some(&image_bgl)],
            immediate_size: 0,
        });
        let image_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("image-pipeline"),
            layout: Some(&image_pl_layout),
            vertex: wgpu::VertexState {
                module: &image_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &image_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let bg_image_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bg-image-uniform"),
            size: core::mem::size_of::<ImageUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let kitty_uniform_stride = align.max(256).max(core::mem::size_of::<ImageUniforms>());
        let kitty_uniform_cap = 32;
        let kitty_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("kitty-uniforms"),
            size: (kitty_uniform_cap * kitty_uniform_stride) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        // UI Rect pipeline
        let ui_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ui-wgsl"),
            source: wgpu::ShaderSource::Wgsl(UI_WGSL.into()),
        });
        let ui_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ui-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let ui_uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("ui-uniforms"),
            contents: bytemuck::bytes_of(&UiUniforms {
                viewport_size: [config.width as f32, config.height as f32],
                _pad: [0.0; 2],
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let ui_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ui-bg"),
            layout: &ui_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: ui_uniform_buf.as_entire_binding(),
            }],
        });
        let ui_pl_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ui-pl-layout"),
            bind_group_layouts: &[Some(&ui_bgl)],
            immediate_size: 0,
        });
        let ui_attrs = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint32,
                offset: 16,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint32,
                offset: 20,
                shader_location: 2,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32,
                offset: 24,
                shader_location: 3,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32,
                offset: 28,
                shader_location: 4,
            },
        ];
        let ui_pipeline = create_instanced_pipeline(
            &device,
            &ui_pl_layout,
            &ui_shader,
            config.format,
            wgpu::VertexBufferLayout {
                array_stride: core::mem::size_of::<UiRectInstance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &ui_attrs,
            },
            "ui-pipeline",
        );

        // UI Text pipeline
        let ui_text_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ui-text-wgsl"),
            source: wgpu::ShaderSource::Wgsl(UI_TEXT_WGSL.into()),
        });
        let ui_text_bgl = create_atlas_bgl(&device, "ui-text-bgl", false);
        let ui_text_uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("ui-text-uniforms"),
            contents: bytemuck::bytes_of(&UiTextUniforms {
                viewport_size: [config.width as f32, config.height as f32],
                atlas_size: [INITIAL_ATLAS_SIZE as f32, INITIAL_ATLAS_SIZE as f32],
                bg_hint_lin_and_mode: [0.0; 4],
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let ui_text_bind_group = build_atlas_bind_group(
            &device,
            &ui_text_bgl,
            &ui_text_uniform_buf,
            None,
            &mask_view,
            &color_view,
            &atlas_sampler,
        );
        let ui_text_pl_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ui-text-pl-layout"),
            bind_group_layouts: &[Some(&ui_text_bgl)],
            immediate_size: 0,
        });
        let ui_text_attrs = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 8,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint16x4,
                offset: 16,
                shader_location: 2,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint32,
                offset: 24,
                shader_location: 3,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint32,
                offset: 28,
                shader_location: 4,
            },
        ];
        let ui_text_pipeline = create_instanced_pipeline(
            &device,
            &ui_text_pl_layout,
            &ui_text_shader,
            config.format,
            wgpu::VertexBufferLayout {
                array_stride: core::mem::size_of::<UiGlyphInstance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &ui_text_attrs,
            },
            "ui-text-pipeline",
        );

        let post_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let post_uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("post-uniforms"),
            contents: bytemuck::bytes_of(&CustomShaderUniforms {
                i_resolution: [config.width as f32, config.height as f32, 1.0],
                ..Default::default()
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let cell_instance_cap = 8192;
        let cell_instance_buf =
            create_instance_buf(&device, cell_instance_cap, 32, "cell-instances");
        let ui_instance_cap = 512;
        let ui_instance_buf = create_instance_buf(&device, ui_instance_cap, 32, "ui-instances");
        let ui_text_instance_cap = 4096;
        let ui_text_instance_buf =
            create_instance_buf(&device, ui_text_instance_cap, 32, "ui-text-instances");

        let caps_present_modes = caps.present_modes.clone();
        Ok(Self {
            device,
            queue,
            surface,
            config,
            caps_present_modes,
            faint_opacity: 0.5,
            alpha_blending_override: None,
            style_options: RenderStyleOptions::default(),
            atlas,
            mask_tex,
            mask_view,
            color_tex,
            color_view,
            atlas_sampler,
            cell_pipeline,
            cell_bgl,
            cell_bind_group,
            cell_uniform_buf,
            cell_uniform_stride,
            cell_instance_buf,
            cell_instance_cap,
            image_pipeline,
            image_bgl,
            image_sampler_clamp,
            image_sampler_repeat,
            bg_image_uniform_buf,
            bg_image: None,
            kitty_textures: HashMap::new(),
            kitty_uniform_buf,
            kitty_uniform_stride,
            kitty_uniform_cap,
            ui_pipeline,
            ui_bind_group,
            ui_uniform_buf,
            ui_instance_buf,
            ui_instance_cap,
            ui_text_pipeline,
            ui_text_bgl,
            ui_text_bind_group,
            ui_text_uniform_buf,
            ui_text_instance_buf,
            ui_text_instance_cap,
            post_passes: Vec::new(),
            post_bgl,
            post_uniform_buf,
            offscreen_a: None,
            offscreen_b: None,
            shader_frame: 0,
            shader_frame_rate: 60.0,
            last_shader_time: 0.0,
            shader_mouse: [0.0; 4],
            time_focus: 0.0,
            cur_cursor_rect: [0.0; 4],
            prev_cursor_rect: [0.0; 4],
            cur_cursor_color: [1.0; 4],
            prev_cursor_color: [1.0; 4],
            cur_cursor_style: CURSORSTYLE_BLOCK,
            prev_cursor_style: CURSORSTYLE_BLOCK,
            cur_cursor_visible: 1,
            time_cursor_change: 0.0,
        })
    }

    pub fn viewport_size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn set_faint_opacity(&mut self, opacity: f32) {
        self.faint_opacity = opacity.clamp(0.1, 1.0);
    }

    pub fn set_style_options(&mut self, opts: RenderStyleOptions) {
        if opts.focused && !self.style_options.focused {
            self.time_focus = self.last_shader_time;
        }
        self.atlas.apply_style_options(&opts);
        self.style_options = opts;
    }

    pub fn set_alpha_blending(&mut self, mode: AlphaBlending) {
        self.alpha_blending_override = Some(mode);
    }

    pub fn alpha_blending(&self) -> AlphaBlending {
        self.alpha_blending_override.unwrap_or(if self.style_options.alpha_blending_linear {
            AlphaBlending::Linear
        } else {
            AlphaBlending::Native
        })
    }

    pub fn set_font_variations(&mut self, variations: Vec<(String, f32)>) {
        self.atlas.set_font_variations(variations);
    }

    pub fn set_synthetic_styles(&mut self, bold: bool, italic: bool, bold_italic: bool) {
        self.atlas.set_synthetic_styles(bold, italic, bold_italic);
    }

    pub fn set_shader_mouse(&mut self, x: f32, y: f32, click_x: f32, click_y: f32) {
        self.shader_mouse = [x, y, click_x, click_y];
    }

    pub fn set_shader_focus(&mut self, focused: bool) {
        if focused && !self.style_options.focused {
            self.time_focus = self.last_shader_time;
        }
        self.style_options.focused = focused;
    }

    pub fn set_background_image(
        &mut self,
        path: Option<&str>,
        opacity: f32,
        position: BackgroundImagePosition,
        fit: BackgroundImageFit,
        repeat: bool,
    ) {
        let Some(raw_path) = path.map(str::trim).filter(|p| !p.is_empty()) else {
            self.bg_image = None;
            return;
        };
        let (w, h, rgba) = match load_image_file(raw_path) {
            Ok(img) => img,
            Err(err) => {
                tracing::warn!("background image load failed ({raw_path}): {err}");
                self.bg_image = None;
                return;
            }
        };
        let (tex, view) = create_rgba_texture(&self.device, &self.queue, w, h, &rgba, "bg-image");
        let sampler = if repeat {
            &self.image_sampler_repeat
        } else {
            &self.image_sampler_clamp
        };
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bg-image-bg"),
            layout: &self.image_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.bg_image_uniform_buf,
                        offset: 0,
                        size: wgpu::BufferSize::new(core::mem::size_of::<ImageUniforms>() as u64),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
        self.bg_image = Some(BackgroundImageState {
            _tex: tex,
            bg,
            width: w,
            height: h,
            opacity: opacity.clamp(0.0, 1.0),
            position,
            fit,
            repeat,
        });
    }

    pub fn set_vsync(&mut self, vsync: bool) {
        let desired = if vsync {
            if self.caps_present_modes.contains(&wgpu::PresentMode::Fifo) {
                wgpu::PresentMode::Fifo
            } else {
                self.caps_present_modes[0]
            }
        } else {
            [
                wgpu::PresentMode::Mailbox,
                wgpu::PresentMode::Immediate,
                wgpu::PresentMode::FifoRelaxed,
            ]
            .into_iter()
            .find(|m| self.caps_present_modes.contains(m))
            .unwrap_or(self.config.present_mode)
        };
        if desired != self.config.present_mode {
            self.config.present_mode = desired;
            self.surface.configure(&self.device, &self.config);
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        if !self.post_passes.is_empty() {
            self.ensure_offscreen_targets();
        }
    }

    pub fn set_custom_shader(&mut self, shader_source: Option<&str>) {
        match shader_source {
            Some(src) => self.set_custom_shaders(&[src.to_owned()]),
            None => self.set_custom_shaders(&[]),
        }
    }

    /// Compiles and stacks one or more WGSL or Ghostty Shadertoy GLSL custom post-process shaders
    /// executed sequentially via ping-pong offscreen textures. Broken shaders are logged and skipped.
    pub fn set_custom_shaders(&mut self, sources: &[String]) {
        self.post_passes.clear();
        let layout = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("post-pl-layout"),
                bind_group_layouts: &[Some(&self.post_bgl)],
                immediate_size: 0,
            });

        for (idx, src) in sources.iter().enumerate() {
            let trimmed = src.trim();
            if trimmed.is_empty() {
                continue;
            }
            let wgsl = match compile_custom_shader_source(trimmed) {
                Ok(code) => code,
                Err(err) => {
                    tracing::warn!("custom shader #{idx} failed to compile/validate: {err}");
                    continue;
                }
            };
            if !has_required_post_entries(&wgsl) {
                tracing::warn!(
                    "custom shader #{idx} is missing required vs_main/fs_main entry points"
                );
                continue;
            }
            let module = self
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("user-post-wgsl"),
                    source: wgpu::ShaderSource::Wgsl(wgsl.into()),
                });
            let pipeline = self
                .device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("post-pipeline"),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &module,
                        entry_point: Some("fs_main"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: self.config.format,
                            blend: Some(wgpu::BlendState::REPLACE),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    multiview_mask: None,
                    cache: None,
                });
            self.post_passes.push(PostPass { pipeline });
        }

        if self.post_passes.is_empty() {
            self.offscreen_a = None;
            self.offscreen_b = None;
        } else {
            self.ensure_offscreen_targets();
        }
    }

    pub fn enable_default_post_shader(&mut self, enable: bool) {
        if enable {
            self.set_custom_shader(Some(POST_PASSTHROUGH_WGSL));
        } else {
            self.set_custom_shader(None);
        }
    }

    fn create_offscreen_target(&self, label: &str) -> OffscreenTarget {
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: self.config.width.max(1),
                height: self.config.height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            texture_binding_view_dimension: None,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post-bg"),
            layout: &self.post_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.post_uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.image_sampler_clamp),
                },
            ],
        });
        OffscreenTarget {
            _tex: tex,
            view,
            bg,
        }
    }

    fn ensure_offscreen_targets(&mut self) {
        self.offscreen_a = Some(self.create_offscreen_target("post-offscreen-a"));
        if self.post_passes.len() >= 2 {
            self.offscreen_b = Some(self.create_offscreen_target("post-offscreen-b"));
        } else {
            self.offscreen_b = None;
        }
    }

    fn sync_atlas_gpu(&mut self) {
        let mut rebind = false;
        if let Some(new_sz) = self.atlas.mask_resized_to.take() {
            let (tex, view) = create_atlas_texture(
                &self.device,
                new_sz,
                wgpu::TextureFormat::R8Unorm,
                "mask-atlas",
            );
            self.mask_tex = tex;
            self.mask_view = view;
            rebind = true;
        }
        if let Some(new_sz) = self.atlas.color_resized_to.take() {
            let (tex, view) = create_atlas_texture(
                &self.device,
                new_sz,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                "color-atlas",
            );
            self.color_tex = tex;
            self.color_view = view;
            rebind = true;
        } else if self.atlas.color_atlas_allocated && self.color_tex.width() == 1 {
            let sz = self.atlas.color_packer.size;
            let (tex, view) = create_atlas_texture(
                &self.device,
                sz,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                "color-atlas",
            );
            self.color_tex = tex;
            self.color_view = view;
            rebind = true;
        }
        if rebind {
            self.cell_bind_group = build_atlas_bind_group(
                &self.device,
                &self.cell_bgl,
                &self.cell_uniform_buf,
                Some(core::mem::size_of::<CellUniforms>() as u64),
                &self.mask_view,
                &self.color_view,
                &self.atlas_sampler,
            );
            self.ui_text_bind_group = build_atlas_bind_group(
                &self.device,
                &self.ui_text_bgl,
                &self.ui_text_uniform_buf,
                None,
                &self.mask_view,
                &self.color_view,
                &self.atlas_sampler,
            );
        }

        for up in self.atlas.pending_uploads.drain(..) {
            let (tex, bpp) = if up.is_color {
                (&self.color_tex, 4)
            } else {
                (&self.mask_tex, 1)
            };
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: up.x,
                        y: up.y,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &up.data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(up.w * bpp),
                    rows_per_image: Some(up.h),
                },
                wgpu::Extent3d {
                    width: up.w,
                    height: up.h,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    fn sync_kitty_graphics(
        &mut self,
        panes: &[PaneRenderView<'_>],
        cell_w: f32,
        cell_h: f32,
    ) -> (Vec<KittyDrawCmd>, Vec<KittyDrawCmd>, Vec<ImageUniforms>) {
        let mut live_keys = HashSet::new();
        let mut behind = Vec::new();
        let mut front = Vec::new();
        let mut uniforms = Vec::new();
        let vp_w = self.config.width as f32;
        let vp_h = self.config.height as f32;

        for pane in panes {
            let term_ptr = pane.terminal as *const Terminal as usize;
            let base_abs = pane
                .terminal
                .screen()
                .viewport_base_abs_row()
                .saturating_sub(pane.terminal.viewport_scroll);
            let scrolled_y = pane.y - pane.scroll_pixel_offset;
            let sx = (pane.x.max(0.0) as u32).min(self.config.width.saturating_sub(1));
            let sy = (pane.y.max(0.0) as u32).min(self.config.height.saturating_sub(1));
            let sw = (pane.w.max(1.0) as u32).min(self.config.width - sx);
            let sh = (pane.h.max(1.0) as u32).min(self.config.height - sy);
            let scissor = [sx, sy, sw, sh];

            for (&id, img) in pane.terminal.graphics.images() {
                let key = (term_ptr, id);
                live_keys.insert(key);
                let active_frame_index = img.active_frame_index();
                let (frame_w, frame_h) = img.active_dims();
                let active_bytes = img.active_rgba();
                let fp = hash_kitty_image(frame_w, frame_h, active_frame_index, active_bytes);
                let needs_upload = self.kitty_textures.get(&key).is_none_or(|c| {
                    c.active_frame_index != active_frame_index || c.fingerprint != fp
                });
                if needs_upload {
                    let decode_fmt = if img.frames.is_empty() {
                        img.format
                    } else {
                        phantom_vt::protocols::KittyImageFormat::Rgba32
                    };
                    match decode_image_to_rgba(decode_fmt, frame_w, frame_h, active_bytes) {
                        Ok((w, h, rgba)) => {
                            let (tex, view) = create_rgba_texture(
                                &self.device,
                                &self.queue,
                                w,
                                h,
                                &rgba,
                                "kitty-image",
                            );
                            self.kitty_textures.insert(
                                key,
                                CachedKittyTex {
                                    _tex: tex,
                                    view,
                                    width: w,
                                    height: h,
                                    active_frame_index,
                                    fingerprint: fp,
                                },
                            );
                        }
                        Err(err) => {
                            tracing::warn!("Kitty image {id} decode failed: {err}");
                        }
                    }
                }
            }

            for placement in pane.terminal.graphics.placements() {
                let key = (term_ptr, placement.image_id);
                let Some(cached) = self.kitty_textures.get(&key) else {
                    continue;
                };
                let vis_row = placement.abs_row as isize - base_abs as isize;
                let dest_x = pane.x + placement.col as f32 * cell_w + placement.offset_x as f32;
                let dest_y = scrolled_y + vis_row as f32 * cell_h + placement.offset_y as f32;
                let img_w = cached.width.max(1) as f32;
                let img_h = cached.height.max(1) as f32;
                let sx0 = (placement.source_x as f32).min(img_w);
                let sy0 = (placement.source_y as f32).min(img_h);
                let sw = if placement.source_w > 0 {
                    (placement.source_w as f32).min((img_w - sx0).max(1.0))
                } else {
                    (img_w - sx0).max(1.0)
                };
                let sh = if placement.source_h > 0 {
                    (placement.source_h as f32).min((img_h - sy0).max(1.0))
                } else {
                    (img_h - sy0).max(1.0)
                };
                let uv_rect = [
                    sx0 / img_w,
                    sy0 / img_h,
                    (sx0 + sw) / img_w,
                    (sy0 + sh) / img_h,
                ];
                let (dest_w, dest_h) = if placement.cols > 0 && placement.rows > 0 {
                    (placement.cols as f32 * cell_w, placement.rows as f32 * cell_h)
                } else if placement.cols > 0 {
                    let dw = placement.cols as f32 * cell_w;
                    let dh = dw * (sh / sw.max(1.0));
                    (dw, dh)
                } else if placement.rows > 0 {
                    let dh = placement.rows as f32 * cell_h;
                    let dw = dh * (sw / sh.max(1.0));
                    (dw, dh)
                } else {
                    (sw, sh)
                };

                if dest_x + dest_w <= pane.x
                    || dest_x >= pane.x + pane.w
                    || dest_y + dest_h <= pane.y
                    || dest_y >= pane.y + pane.h
                {
                    continue;
                }

                let uniform_idx = uniforms.len();
                uniforms.push(ImageUniforms {
                    viewport_size: [vp_w, vp_h],
                    opacity: 1.0,
                    repeat_mode: 0,
                    dest_rect: [dest_x, dest_y, dest_w, dest_h],
                    uv_rect,
                });
                let z = placement_z(placement);
                let cmd = KittyDrawCmd {
                    tex_key: key,
                    uniform_idx,
                    scissor,
                    z_index: z,
                };
                if z < 0 {
                    behind.push(cmd);
                } else {
                    front.push(cmd);
                }
            }

            // Virtual placements referenced by U+10EEEE Unicode placeholder cells draw after
            // cell_pipeline so transparent images blend cleanly over non-default TUI backgrounds.
            for run in pane.terminal.resolve_unicode_placements() {
                let key = (term_ptr, run.image_id);
                let Some(cached) = self.kitty_textures.get(&key) else {
                    continue;
                };
                let vis_row = run.abs_row as isize - base_abs as isize;
                let Some((dest_rect, uv_rect)) = compute_unicode_placement_quad(
                    &run,
                    cached.width,
                    cached.height,
                    cell_w,
                    cell_h,
                    pane.x,
                    scrolled_y,
                    vis_row,
                ) else {
                    continue;
                };
                let [dest_x, dest_y, dest_w, dest_h] = dest_rect;
                if dest_x + dest_w <= pane.x
                    || dest_x >= pane.x + pane.w
                    || dest_y + dest_h <= pane.y
                    || dest_y >= pane.y + pane.h
                {
                    continue;
                }
                let uniform_idx = uniforms.len();
                uniforms.push(ImageUniforms {
                    viewport_size: [vp_w, vp_h],
                    opacity: 1.0,
                    repeat_mode: 0,
                    dest_rect,
                    uv_rect,
                });
                front.push(KittyDrawCmd {
                    tex_key: key,
                    uniform_idx,
                    scissor,
                    z_index: 0,
                });
            }
        }

        // Preserve Kitty z-order ascending inside both behind-text and above-text layers.
        behind.sort_by_key(|c| c.z_index);
        front.sort_by_key(|c| c.z_index);

        // Evict textures for deleted images.
        self.kitty_textures.retain(|k, _| live_keys.contains(k));

        (behind, front, uniforms)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_frame(
        &mut self,
        panes: &mut [PaneRenderView<'_>],
        ui_rects: &[UiRectInstance],
        ui_text_runs: &[UiTextRun],
        theme: &Theme,
        opacity: f32,
        time_secs: f32,
        cursor_blink_on: bool,
    ) {
        self.render_frame_ex(
            panes,
            &[],
            ui_rects,
            ui_text_runs,
            theme,
            opacity,
            time_secs,
            cursor_blink_on,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_frame_ex(
        &mut self,
        panes: &mut [PaneRenderView<'_>],
        extras: &[PaneRenderExtras],
        ui_rects: &[UiRectInstance],
        ui_text_runs: &[UiTextRun],
        theme: &Theme,
        opacity: f32,
        time_secs: f32,
        cursor_blink_on: bool,
    ) {
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex) => tex,
            wgpu::CurrentSurfaceTexture::Suboptimal(tex) => {
                self.surface.configure(&self.device, &self.config);
                tex
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
            _ => return,
        };
        let surface_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let metrics = self.atlas.metrics();
        let vp = [self.config.width as f32, self.config.height as f32];

        // Update cursor tracking state for Shadertoy custom shaders from the active pane.
        let active_idx = extras.iter().position(|e| e.focused).unwrap_or(0);
        if let Some(first_pane) = panes.get(active_idx).or_else(|| panes.first()) {
            let cur = first_pane.terminal.screen().cursor;
            let cw = metrics.cell_w;
            let ch = metrics.cell_h;
            let cx = first_pane.x + cur.col as f32 * cw;
            let top_y = first_pane.y - first_pane.scroll_pixel_offset + cur.row as f32 * ch;
            // Bottom-left origin matching Shadertoy / Ghostty custom-shader convention.
            let next_rect = [cx, vp[1] - top_y, cw, ch];
            let next_cur_rgb = first_pane
                .terminal
                .effective_cursor_override()
                .map(|(r, g, b)| RgbColor::new(r, g, b))
                .unwrap_or(theme.cursor);
            let next_color = rgba_to_f32_array(next_cur_rgb.to_rgba_u32(
                (self.style_options.cursor_opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
            ));
            let active_focused = self.style_options.focused
                && extras.get(active_idx).is_none_or(|e| e.focused);
            let next_style = match cur.style {
                _ if !active_focused => CURSORSTYLE_BLOCK_HOLLOW,
                CursorStyle::Block => CURSORSTYLE_BLOCK,
                CursorStyle::Bar => CURSORSTYLE_BAR,
                CursorStyle::Underline => CURSORSTYLE_UNDERLINE,
            };
            if next_style != self.cur_cursor_style {
                self.prev_cursor_style = self.cur_cursor_style;
                self.cur_cursor_style = next_style;
            }
            self.cur_cursor_visible = i32::from(cur.visible);
            if (next_rect[0] - self.cur_cursor_rect[0]).abs() > 0.1
                || (next_rect[1] - self.cur_cursor_rect[1]).abs() > 0.1
                || (next_rect[2] - self.cur_cursor_rect[2]).abs() > 0.1
                || (next_rect[3] - self.cur_cursor_rect[3]).abs() > 0.1
            {
                self.prev_cursor_rect = self.cur_cursor_rect;
                self.prev_cursor_color = self.cur_cursor_color;
                self.cur_cursor_rect = next_rect;
                self.cur_cursor_color = next_color;
                self.time_cursor_change = time_secs;
            } else {
                self.cur_cursor_color = next_color;
            }
        }

        // 1. Build cell instances across panes and UI text glyphs (populates GlyphAtlas uploads).
        // Retry if an atlas grew/reset mid-frame so earlier instances never carry stale UVs.
        let mut all_cells: Vec<GpuCellInstance> = Vec::new();
        let mut pane_ranges: Vec<(f32, f32, f32, f32, f32, u32, u32)> =
            Vec::with_capacity(panes.len());
        let mut pane_cursor_overrides: Vec<Option<(u8, u8, u8)>> = Vec::with_capacity(panes.len());
        let mut ui_glyphs = Vec::new();
        let pane0_bg_override = panes
            .first()
            .and_then(|p| p.terminal.effective_bg_override());

        let single_pane = panes.len() == 1;
        for _attempt in 0..3 {
            let prev_gen = self.atlas.atlas_reset_gen;
            all_cells.clear();
            pane_ranges.clear();
            pane_cursor_overrides.clear();
            ui_glyphs.clear();

            for (p_idx, pane) in panes.iter_mut().enumerate() {
                let start = all_cells.len() as u32;
                pane_cursor_overrides.push(pane.terminal.effective_cursor_override());
                let mut pane_extra = extras.get(p_idx).cloned().unwrap_or_default();
                if single_pane {
                    pane_extra.use_clear_bg_override = true;
                }
                build_pane_cells_ex(
                    pane.terminal,
                    theme,
                    self.faint_opacity,
                    &self.style_options,
                    &pane_extra,
                    opacity,
                    &mut self.atlas,
                    &mut all_cells,
                );
                let count = (all_cells.len() as u32) - start;
                pane_ranges.push((
                    pane.x,
                    pane.y,
                    pane.y - pane.scroll_pixel_offset,
                    pane.w,
                    pane.h,
                    start,
                    count,
                ));
            }

            for run in ui_text_runs {
                let mut x = run.x;
                for ch in run.text.chars() {
                    if let Some(g) = self.atlas.get_char(ch, false, false, Some(run.px_size)) {
                        ui_glyphs.push(UiGlyphInstance {
                            pos_px: [(x + g.left as f32).round(), (run.y + g.top as f32).round()],
                            size_px: [g.w as f32, g.h as f32],
                            atlas_uv: [g.u, g.v, g.w, g.h],
                            fg_rgba: run.rgba,
                            is_color: g.is_color as u32,
                        });
                    }
                    x += self.atlas.measure_advance(ch, run.px_size);
                }
            }

            if self.atlas.atlas_reset_gen == prev_gen {
                break;
            }
        }

        self.sync_atlas_gpu();
        let (kitty_behind, kitty_front, kitty_uniforms) =
            self.sync_kitty_graphics(panes, metrics.cell_w, metrics.cell_h);

        if kitty_uniforms.len() > self.kitty_uniform_cap {
            self.kitty_uniform_cap = kitty_uniforms.len().next_power_of_two();
            self.kitty_uniform_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("kitty-uniforms"),
                size: (self.kitty_uniform_cap * self.kitty_uniform_stride) as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        for (idx, ku) in kitty_uniforms.iter().enumerate() {
            let offset = (idx * self.kitty_uniform_stride) as u64;
            self.queue
                .write_buffer(&self.kitty_uniform_buf, offset, bytemuck::bytes_of(ku));
        }

        // Pre-build bind groups for Kitty draws (bound against the current kitty_uniform_buf).
        let kitty_bind_groups: Vec<wgpu::BindGroup> = kitty_behind
            .iter()
            .chain(kitty_front.iter())
            .map(|cmd| {
                let cached = &self.kitty_textures[&cmd.tex_key];
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("kitty-draw-bg"),
                    layout: &self.image_bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: &self.kitty_uniform_buf,
                                offset: 0,
                                size: wgpu::BufferSize::new(
                                    core::mem::size_of::<ImageUniforms>() as u64,
                                ),
                            }),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&cached.view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(&self.image_sampler_clamp),
                        },
                    ],
                })
            })
            .collect();

        if let Some(ref bg_img) = self.bg_image {
            let (dest_rect, uv_rect) = compute_image_quad(
                vp[0],
                vp[1],
                bg_img.width as f32,
                bg_img.height as f32,
                bg_img.fit,
                bg_img.position,
                bg_img.repeat,
            );
            self.queue.write_buffer(
                &self.bg_image_uniform_buf,
                0,
                bytemuck::bytes_of(&ImageUniforms {
                    viewport_size: vp,
                    opacity: bg_img.opacity,
                    repeat_mode: u32::from(bg_img.repeat),
                    dest_rect,
                    uv_rect,
                }),
            );
        }

        if all_cells.len() > self.cell_instance_cap {
            self.cell_instance_cap = all_cells.len().next_power_of_two();
            self.cell_instance_buf =
                create_instance_buf(&self.device, self.cell_instance_cap, 32, "cell-instances");
        }
        if !all_cells.is_empty() {
            self.queue
                .write_buffer(&self.cell_instance_buf, 0, bytemuck::cast_slice(&all_cells));
        }

        if ui_rects.len() > self.ui_instance_cap {
            self.ui_instance_cap = ui_rects.len().next_power_of_two();
            self.ui_instance_buf =
                create_instance_buf(&self.device, self.ui_instance_cap, 32, "ui-instances");
        }
        if !ui_rects.is_empty() {
            self.queue
                .write_buffer(&self.ui_instance_buf, 0, bytemuck::cast_slice(ui_rects));
        }

        if ui_glyphs.len() > self.ui_text_instance_cap {
            self.ui_text_instance_cap = ui_glyphs.len().next_power_of_two();
            self.ui_text_instance_buf = create_instance_buf(
                &self.device,
                self.ui_text_instance_cap,
                32,
                "ui-text-instances",
            );
        }
        if !ui_glyphs.is_empty() {
            self.queue.write_buffer(
                &self.ui_text_instance_buf,
                0,
                bytemuck::cast_slice(&ui_glyphs),
            );
        }

        let atlas_sz = [
            self.atlas.mask_packer.size as f32,
            self.atlas.color_packer.size as f32,
        ];
        self.queue.write_buffer(
            &self.ui_uniform_buf,
            0,
            bytemuck::bytes_of(&UiUniforms {
                viewport_size: vp,
                _pad: [0.0; 2],
            }),
        );
        let ui_bg_lin = theme.ui_surface.to_wgpu_color(1.0);
        let blend_mode = self.alpha_blending().as_uniform_f32();
        let default_bg_opaque =
            opacity >= 0.999 && self.bg_image.is_none() && kitty_behind.is_empty();
        self.queue.write_buffer(
            &self.ui_text_uniform_buf,
            0,
            bytemuck::bytes_of(&UiTextUniforms {
                viewport_size: vp,
                atlas_size: atlas_sz,
                bg_hint_lin_and_mode: [
                    ui_bg_lin[0] as f32,
                    ui_bg_lin[1] as f32,
                    ui_bg_lin[2] as f32,
                    blend_mode,
                ],
            }),
        );

        let cur_text_rgba = match theme.cursor_text {
            Some(c) => rgba_to_f32_array(c.to_rgba_u32(255)),
            None => [0.0, 0.0, 0.0, 0.0],
        };
        let sel_bg_rgba = rgba_to_f32_array(theme.selection_bg.to_rgba_u32(255));

        for (idx, &(px, _clip_y, draw_y, _pw, _ph, _start, _count)) in
            pane_ranges.iter().take(MAX_PANE_UNIFORMS).enumerate()
        {
            let pane_focused =
                self.style_options.focused && extras.get(idx).is_none_or(|e| e.focused);
            let pane_cur = pane_cursor_overrides
                .get(idx)
                .copied()
                .flatten()
                .map(|(r, g, b)| RgbColor::new(r, g, b))
                .unwrap_or(theme.cursor);
            let cur_rgb = rgba_to_f32_array(pane_cur.to_rgba_u32(255));
            let offset = (idx * self.cell_uniform_stride) as u64;
            self.queue.write_buffer(
                &self.cell_uniform_buf,
                offset,
                bytemuck::bytes_of(&CellUniforms {
                    viewport_size: vp,
                    cell_size: [metrics.cell_w, metrics.cell_h],
                    atlas_size: atlas_sz,
                    pane_origin: [px.round(), draw_y.round()],
                    time_secs,
                    cursor_blink: if !pane_focused || cursor_blink_on { 1.0 } else { 0.0 },
                    cursor_opacity: self.style_options.cursor_opacity.clamp(0.0, 1.0),
                    alpha_blending_linear: blend_mode,
                    cursor_color: cur_rgb,
                    cursor_text_color: cur_text_rgba,
                    selection_bg: sel_bg_rgba,
                    underline_adj: [
                        self.style_options.adjust_underline_pos,
                        self.style_options.adjust_underline_thickness,
                    ],
                    strike_adj: [
                        self.style_options.adjust_strikethrough_pos,
                        self.style_options.adjust_strikethrough_thickness,
                    ],
                    overline_adj: [
                        self.style_options.adjust_overline_pos,
                        self.style_options.adjust_overline_thickness,
                    ],
                    cursor_adj: [
                        self.style_options.adjust_cursor_thickness,
                        self.style_options.adjust_cursor_height,
                    ],
                    render_flags: [if default_bg_opaque { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0],
                }),
            );
        }

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("phantom-frame"),
            });

        let use_post = !self.post_passes.is_empty() && self.offscreen_a.is_some();
        let target_view = if use_post {
            &self.offscreen_a.as_ref().unwrap().view
        } else {
            &surface_view
        };

        let clear_rgb = if pane_ranges.len() == 1 {
            pane0_bg_override
                .map(|(r, g, b)| RgbColor::new(r, g, b))
                .unwrap_or(theme.background)
        } else {
            theme.background
        };
        let clear = clear_rgb.to_wgpu_color(opacity as f64);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("phantom-main-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: clear[0],
                            g: clear[1],
                            b: clear[2],
                            a: clear[3],
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            // Background image behind all terminal content.
            if let Some(ref bg_img) = self.bg_image {
                pass.set_scissor_rect(0, 0, self.config.width.max(1), self.config.height.max(1));
                pass.set_pipeline(&self.image_pipeline);
                pass.set_bind_group(0, &bg_img.bg, &[0]);
                pass.draw(0..6, 0..1);
            }

            // Kitty graphics with z < 0 behind terminal text.
            if !kitty_behind.is_empty() {
                pass.set_pipeline(&self.image_pipeline);
                for (i, cmd) in kitty_behind.iter().enumerate() {
                    let [sx, sy, sw, sh] = cmd.scissor;
                    pass.set_scissor_rect(sx, sy, sw, sh);
                    let dyn_off = (cmd.uniform_idx * self.kitty_uniform_stride) as u32;
                    pass.set_bind_group(0, &kitty_bind_groups[i], &[dyn_off]);
                    pass.draw(0..6, 0..1);
                }
            }

            if !pane_ranges.is_empty() {
                pass.set_pipeline(&self.cell_pipeline);
                pass.set_vertex_buffer(0, self.cell_instance_buf.slice(..));
                for (idx, (px, clip_y, _draw_y, pw, ph, start, count)) in
                    pane_ranges.into_iter().take(MAX_PANE_UNIFORMS).enumerate()
                {
                    if count == 0 || pw <= 1.0 || ph <= 1.0 {
                        continue;
                    }
                    let dyn_off = (idx * self.cell_uniform_stride) as u32;
                    pass.set_bind_group(0, &self.cell_bind_group, &[dyn_off]);
                    let sx = (px.max(0.0) as u32).min(self.config.width.saturating_sub(1));
                    let sy = (clip_y.max(0.0) as u32).min(self.config.height.saturating_sub(1));
                    let sw = (pw.max(1.0) as u32).min(self.config.width - sx);
                    let sh = (ph.max(1.0) as u32).min(self.config.height - sy);
                    pass.set_scissor_rect(sx, sy, sw, sh);
                    pass.draw(0..6, start..start + count);
                }
            }

            // Kitty graphics with z >= 0 over terminal text.
            if !kitty_front.is_empty() {
                pass.set_pipeline(&self.image_pipeline);
                let base_bg_idx = kitty_behind.len();
                for (i, cmd) in kitty_front.iter().enumerate() {
                    let [sx, sy, sw, sh] = cmd.scissor;
                    pass.set_scissor_rect(sx, sy, sw, sh);
                    let dyn_off = (cmd.uniform_idx * self.kitty_uniform_stride) as u32;
                    pass.set_bind_group(0, &kitty_bind_groups[base_bg_idx + i], &[dyn_off]);
                    pass.draw(0..6, 0..1);
                }
            }

            pass.set_scissor_rect(0, 0, self.config.width.max(1), self.config.height.max(1));

            if !ui_rects.is_empty() {
                pass.set_pipeline(&self.ui_pipeline);
                pass.set_bind_group(0, &self.ui_bind_group, &[]);
                pass.set_vertex_buffer(0, self.ui_instance_buf.slice(..));
                pass.draw(0..6, 0..ui_rects.len() as u32);
            }

            if !ui_glyphs.is_empty() {
                pass.set_pipeline(&self.ui_text_pipeline);
                pass.set_bind_group(0, &self.ui_text_bind_group, &[]);
                pass.set_vertex_buffer(0, self.ui_text_instance_buf.slice(..));
                pass.draw(0..6, 0..ui_glyphs.len() as u32);
            }
        }

        if use_post {
            let animate = self.style_options.custom_shader_animation;
            let (shader_time, time_delta) = if animate {
                let dt = (time_secs - self.last_shader_time).max(0.0);
                self.last_shader_time = time_secs;
                if dt > 1e-5 {
                    self.shader_frame_rate = (1.0 / dt).clamp(1.0, 1000.0);
                }
                (time_secs, dt)
            } else {
                (self.last_shader_time, 0.0)
            };
            let mut u = CustomShaderUniforms {
                i_resolution: [vp[0], vp[1], 1.0],
                i_time: shader_time,
                i_time_delta: time_delta,
                i_frame_rate: self.shader_frame_rate,
                i_frame: self.shader_frame,
                i_channel_time: [[shader_time, 0.0, 0.0, 0.0], [0.0; 4], [0.0; 4], [0.0; 4]],
                i_channel_resolution: [[vp[0], vp[1], 1.0, 0.0], [0.0; 4], [0.0; 4], [0.0; 4]],
                i_mouse: self.shader_mouse,
                i_date: current_shader_date(),
                i_sample_rate: 0.0,
                i_current_cursor: self.cur_cursor_rect,
                i_previous_cursor: self.prev_cursor_rect,
                i_current_cursor_color: self.cur_cursor_color,
                i_previous_cursor_color: self.prev_cursor_color,
                i_current_cursor_style: self.cur_cursor_style,
                i_previous_cursor_style: self.prev_cursor_style,
                i_cursor_visible: self.cur_cursor_visible,
                i_time_cursor_change: self.time_cursor_change,
                i_time_focus: self.time_focus,
                i_focus: i32::from(self.style_options.focused),
                i_background_color: rgba_to_f32_array(
                    pane0_bg_override
                        .map(|(r, g, b)| RgbColor::new(r, g, b))
                        .unwrap_or(theme.background)
                        .to_rgba_u32(255),
                ),
                i_foreground_color: rgba_to_f32_array(
                    panes
                        .first()
                        .and_then(|p| p.terminal.effective_fg_override())
                        .map(|(r, g, b)| RgbColor::new(r, g, b))
                        .unwrap_or(theme.foreground)
                        .to_rgba_u32(255),
                ),
                i_cursor_color: rgba_to_f32_array(
                    panes
                        .first()
                        .and_then(|p| p.terminal.effective_cursor_override())
                        .map(|(r, g, b)| RgbColor::new(r, g, b))
                        .unwrap_or(theme.cursor)
                        .to_rgba_u32(255),
                ),
                i_cursor_text: rgba_to_f32_array(
                    theme.cursor_text.unwrap_or(theme.background).to_rgba_u32(255),
                ),
                i_selection_foreground_color: rgba_to_f32_array(
                    theme
                        .selection_fg
                        .unwrap_or(theme.foreground)
                        .to_rgba_u32(255),
                ),
                i_selection_background_color: rgba_to_f32_array(theme.selection_bg.to_rgba_u32(255)),
                ..Default::default()
            };
            for idx in 0..256usize {
                let rgb = panes
                    .first()
                    .and_then(|p| p.terminal.palette_override(idx as u8))
                    .map(|(r, g, b)| RgbColor::new(r, g, b))
                    .unwrap_or_else(|| indexed_to_rgb(idx as u8, theme));
                u.i_palette[idx] = rgba_to_f32_array(rgb.to_rgba_u32(255));
            }
            self.queue
                .write_buffer(&self.post_uniform_buf, 0, bytemuck::bytes_of(&u));
            if animate {
                self.shader_frame = self.shader_frame.wrapping_add(1);
            }

            let off_a = self.offscreen_a.as_ref().unwrap();
            let off_b = self.offscreen_b.as_ref();
            let pass_count = self.post_passes.len();
            for (i, post) in self.post_passes.iter().enumerate() {
                let src_bg = if i % 2 == 0 {
                    &off_a.bg
                } else {
                    &off_b.unwrap().bg
                };
                let dst_view = if i + 1 == pass_count {
                    &surface_view
                } else if i % 2 == 0 {
                    &off_b.unwrap().view
                } else {
                    &off_a.view
                };
                let mut post_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("phantom-post-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: dst_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                        depth_slice: None,
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                post_pass.set_pipeline(&post.pipeline);
                post_pass.set_bind_group(0, src_bg, &[]);
                post_pass.draw(0..3, 0..1);
            }
        }

        self.queue.submit(Some(encoder.finish()));
        self.queue.present(frame);
    }
}

/// Builds instanced `GpuCellInstance` records for a terminal pane without requiring a GPU device.
#[allow(clippy::too_many_arguments)]
pub fn build_pane_cells_ex(
    term: &mut Terminal,
    theme: &Theme,
    faint_opacity: f32,
    opts: &RenderStyleOptions,
    extras: &PaneRenderExtras,
    window_opacity: f32,
    atlas: &mut GlyphAtlas,
    out: &mut Vec<GpuCellInstance>,
) {
    let rows = term.rows();
    let cols = term.cols();
    let cur = term.screen().cursor;
    let viewport_scroll = term.viewport_scroll;
    let base_abs = term
        .screen()
        .viewport_base_abs_row()
        .saturating_sub(viewport_scroll);
    let sel = term.selection.map(|s| s.normalized());
    let styles = term.styles.clone();
    let graphemes = term.graphemes.clone();
    let fg_override = term.effective_fg_override().map(|(r, g, b)| RgbColor::new(r, g, b));
    let bg_override = term.effective_bg_override().map(|(r, g, b)| RgbColor::new(r, g, b));
    let default_fg_rgb = fg_override.unwrap_or(theme.foreground);
    let default_bg_rgb = bg_override.unwrap_or(theme.background);
    let mut palette_overrides = [None; 256];
    for (idx, slot) in palette_overrides.iter_mut().enumerate() {
        *slot = term.palette_override(idx as u8).map(|(r, g, b)| RgbColor::new(r, g, b));
    }
    let cell_bg_alpha = if opts.background_opacity_cells {
        (window_opacity.clamp(0.0, 1.0) * 255.0).round() as u8
    } else {
        255
    };
    let search_bg = opts.search_bg.unwrap_or(DEFAULT_SEARCH_BG);
    let search_fg = opts.search_fg.unwrap_or(DEFAULT_SEARCH_FG);
    let search_sel_bg = opts.search_selected_bg.unwrap_or(DEFAULT_SEARCH_SELECTED_BG);
    let search_sel_fg = opts.search_selected_fg.unwrap_or(DEFAULT_SEARCH_SELECTED_FG);

    let shape_ops = atlas.ligatures_enabled();
    let shape_all_ascii = atlas.has_custom_font_features();

    let mut shaped_row: Vec<Option<Option<AtlasGlyph>>> = Vec::new();
    let mut run_text = String::new();

    for r in 0..rows {
        let abs_row = base_abs + (r as usize);
        let Some((_meta, row_cells)) = term.visible_row(r) else {
            continue;
        };
        let row_len = (cols as usize).min(row_cells.len());

        // Pre-shape contiguous ligature/feature runs when enabled; keep ASCII fast-path elsewhere.
        shaped_row.clear();
        if shape_ops || shape_all_ascii {
            shaped_row.resize(row_len, None);
            let mut c = 0usize;
            while c < row_len {
                let cell = row_cells[c];
                let Some(ch) = cell.as_char() else {
                    c += 1;
                    continue;
                };
                let eligible = !cell.is_wide()
                    && !cell.is_wide_spacer()
                    && !cell.is_grapheme()
                    && (0x21..=0x7E).contains(&(ch as u32))
                    && (shape_all_ascii || is_ligature_operator(ch));
                if !eligible {
                    c += 1;
                    continue;
                }
                let style_id = cell.style_id;
                let start = c;
                run_text.clear();
                run_text.push(ch);
                c += 1;
                while c < row_len {
                    let next = row_cells[c];
                    let Some(nch) = next.as_char() else {
                        break;
                    };
                    if next.style_id != style_id
                        || next.is_wide()
                        || next.is_wide_spacer()
                        || next.is_grapheme()
                        || !(0x21..=0x7E).contains(&(nch as u32))
                        || !(shape_all_ascii || is_ligature_operator(nch))
                    {
                        break;
                    }
                    run_text.push(nch);
                    c += 1;
                }
                let run_len = c - start;
                if run_len >= 2 {
                    let st = styles.get(style_id);
                    let bold = st.flags.contains(StyleFlags::BOLD);
                    let italic = st.flags.contains(StyleFlags::ITALIC);
                    let slices = atlas.shape_run(&run_text, run_len, bold, italic);
                    for (off, slice) in slices.into_iter().enumerate() {
                        if start + off < row_len {
                            shaped_row[start + off] = Some(slice);
                        }
                    }
                }
            }
        }

        for (c, &cell) in row_cells.iter().enumerate().take(row_len) {
            if cell.is_wide_spacer() && c > 0 && row_cells[c - 1].is_wide() {
                continue;
            }
            let is_wide = cell.is_wide() && c + 1 < (cols as usize);

            let style = styles.get(cell.style_id);
            let bold = style.flags.contains(StyleFlags::BOLD);
            let italic = style.flags.contains(StyleFlags::ITALIC);

            let resolved_fg_color = match style.fg {
                Color::Indexed(idx @ 0..=7) if bold && opts.bold_is_bright => {
                    Color::Indexed(idx + 8)
                }
                other => other,
            };
            let mut fg_rgb = resolve_rgb_with_overrides(
                resolved_fg_color,
                default_fg_rgb,
                theme,
                &palette_overrides,
            );
            if bold
                && style.fg == Color::Default
                && fg_override.is_none()
                && let Some(bc) = theme.bold_color
            {
                fg_rgb = bc;
            }
            let mut bg_rgb = resolve_rgb_with_overrides(
                style.bg,
                default_bg_rgb,
                theme,
                &palette_overrides,
            );
            let mut is_default_bg =
                style.bg == Color::Default && (extras.use_clear_bg_override || bg_override.is_none());

            if style.flags.contains(StyleFlags::INVERSE) {
                core::mem::swap(&mut fg_rgb, &mut bg_rgb);
                is_default_bg = false;
            }

            let mut flags_deco: u32 = style.underline as u32;
            if style.flags.contains(StyleFlags::STRIKETHROUGH) {
                flags_deco |= FLAG_STRIKETHROUGH;
            }
            if style.flags.contains(StyleFlags::OVERLINE) {
                flags_deco |= FLAG_OVERLINE;
            }
            if style.flags.contains(StyleFlags::HIDDEN) {
                flags_deco |= FLAG_HIDDEN;
            }
            if style.flags.contains(StyleFlags::BLINK) {
                flags_deco |= FLAG_BLINK;
            }
            if is_wide {
                flags_deco |= FLAG_IS_WIDE;
            }

            let mut in_selection = false;
            if let Some(((r0, c0), (r1, c1))) = sel {
                let col_in_sel = |col_idx: usize| {
                    (abs_row > r0 && abs_row < r1)
                        || (abs_row == r0
                            && abs_row == r1
                            && (col_idx as u16) >= c0
                            && (col_idx as u16) <= c1)
                        || (abs_row == r0 && abs_row < r1 && (col_idx as u16) >= c0)
                        || (abs_row == r1 && abs_row > r0 && (col_idx as u16) <= c1)
                };
                if col_in_sel(c) || (is_wide && col_in_sel(c + 1)) {
                    flags_deco |= FLAG_SELECTED;
                    in_selection = true;
                    if let Some(sel_fg) = theme.selection_fg {
                        fg_rgb = sel_fg;
                    }
                }
            }

            // Search highlights (selected match takes priority over regular match).
            let mut search_hit: Option<bool> = None;
            for m in &extras.search_matches {
                if m.abs_row == abs_row {
                    let c_u16 = c as u16;
                    let covers = (c_u16 >= m.start_col && c_u16 < m.end_col)
                        || (is_wide && c_u16 + 1 >= m.start_col && c_u16 + 1 < m.end_col);
                    if covers {
                        search_hit = Some(search_hit.unwrap_or(false) || m.selected);
                    }
                }
            }
            if let Some(is_selected_match) = search_hit {
                is_default_bg = false;
                if is_selected_match {
                    bg_rgb = search_sel_bg;
                    fg_rgb = search_sel_fg;
                } else {
                    bg_rgb = search_bg;
                    fg_rgb = search_fg;
                }
            }

            if opts.minimum_contrast > 1.0 && search_hit.is_none() {
                let contrast_bg = if in_selection {
                    theme.selection_bg
                } else {
                    bg_rgb
                };
                fg_rgb = enforce_minimum_contrast(fg_rgb, contrast_bg, opts.minimum_contrast);
            }

            let mut fg = fg_rgb.to_rgba_u32(255);
            if style.flags.contains(StyleFlags::DIM) {
                fg = dim_color(fg, faint_opacity);
            }

            let bg_alpha = if is_default_bg { 0 } else { cell_bg_alpha };
            let bg = bg_rgb.to_rgba_u32(bg_alpha);
            if is_default_bg {
                flags_deco |= FLAG_DEFAULT_BG;
            }

            let mut deco_rgba = fg;
            if style.underline_color != Color::Default {
                let ul_rgb = resolve_rgb_with_overrides(
                    style.underline_color,
                    fg_rgb,
                    theme,
                    &palette_overrides,
                );
                deco_rgba = ul_rgb.to_rgba_u32(255);
                flags_deco |= FLAG_CUSTOM_DECO_RGBA;
            }

            if let Some(hovered_id) = extras.hovered_hyperlink_id
                && cell.hyperlink_id() == Some(hovered_id)
            {
                flags_deco |= FLAG_HYPERLINK_HOVER;
            }

            let is_kitty_placeholder = if cell.is_grapheme() {
                graphemes
                    .get(cell.raw_value())
                    .is_some_and(|s| s.starts_with(KITTY_UNICODE_PLACEHOLDER))
            } else {
                cell.as_char() == Some(KITTY_UNICODE_PLACEHOLDER)
            };

            let glyph = if is_kitty_placeholder {
                // SGR 58 underline_color encodes placement_id; never draw decorations or .notdef tofu.
                flags_deco &= !(0x7 | FLAG_STRIKETHROUGH | FLAG_OVERLINE | FLAG_CUSTOM_DECO_RGBA);
                None
            } else if cell.is_wide_spacer() || cell.is_empty_space() {
                None
            } else if cell.is_grapheme() {
                let span_cols = if is_wide { 2 } else { 1 };
                graphemes
                    .get(cell.raw_value())
                    .and_then(|s| atlas.shape_grapheme(s, span_cols, bold, italic))
            } else if let Some(shaped_opt) = shaped_row.get(c).copied().flatten() {
                shaped_opt
            } else if let Some(ch) = cell.as_char() {
                atlas.get_char(ch, bold, italic, None)
            } else {
                None
            };

            if viewport_scroll == 0
                && cur.visible
                && r == cur.row
                && (cur.col == c as u16 || (is_wide && cur.col == c as u16 + 1))
            {
                let pane_focused = opts.focused && extras.focused;
                if !pane_focused {
                    flags_deco |= FLAG_CURSOR_BLOCK | FLAG_CURSOR_HOLLOW;
                } else {
                    match cur.style {
                        CursorStyle::Block => flags_deco |= FLAG_CURSOR_BLOCK,
                        CursorStyle::Bar => flags_deco |= FLAG_CURSOR_BEAM,
                        CursorStyle::Underline => flags_deco |= FLAG_CURSOR_UNDERLINE,
                    }
                }
            }

            let (atlas_uv, glyph_offset) = if let Some(g) = glyph {
                if g.is_color {
                    flags_deco |= FLAG_COLOR_GLYPH;
                }
                ([g.u, g.v, g.w, g.h], [g.left, g.top])
            } else {
                ([0, 0, 0, 0], [0, 0])
            };

            // Skip completely empty default cells unless cursor/selected/underlined/hovered.
            if is_default_bg && flags_deco == FLAG_DEFAULT_BG && glyph.is_none() {
                continue;
            }

            out.push(GpuCellInstance {
                grid_pos: [c as u16, r],
                atlas_uv,
                glyph_offset,
                fg_rgba: fg,
                bg_rgba: bg,
                flags_deco,
                deco_rgba,
            });
        }
    }
}

#[inline]
fn is_ligature_operator(ch: char) -> bool {
    matches!(
        ch,
        '!' | '#'
            | '$'
            | '%'
            | '&'
            | '*'
            | '+'
            | '-'
            | '.'
            | '/'
            | ':'
            | ';'
            | '<'
            | '='
            | '>'
            | '?'
            | '@'
            | '\\'
            | '^'
            | '_'
            | '|'
            | '~'
    )
}

#[inline]
fn placement_z(placement: &KittyPlacement) -> i32 {
    placement.z_index
}

fn has_required_post_entries(wgsl: &str) -> bool {
    let Ok(module) = naga::front::wgsl::parse_str(wgsl) else {
        return false;
    };
    let has_vs = module
        .entry_points
        .iter()
        .any(|ep| ep.stage == naga::ShaderStage::Vertex && ep.name == "vs_main");
    let has_fs = module
        .entry_points
        .iter()
        .any(|ep| ep.stage == naga::ShaderStage::Fragment && ep.name == "fs_main");
    has_vs && has_fs
}

pub fn hash_kitty_image(width: u32, height: u32, active_frame_index: usize, data: &[u8]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    width.hash(&mut hasher);
    height.hash(&mut hasher);
    active_frame_index.hash(&mut hasher);
    data.len().hash(&mut hasher);
    if data.len() <= 4096 {
        data.hash(&mut hasher);
    } else {
        // Sample evenly across the entire buffer so mid-frame animation changes invalidate cache.
        let step = (data.len() / 64).max(1);
        let mut off = 0usize;
        while off < data.len() {
            let end = (off + 16).min(data.len());
            data[off..end].hash(&mut hasher);
            off += step;
        }
        data[data.len() - 64..].hash(&mut hasher);
    }
    hasher.finish()
}

fn resolve_rgb_with_overrides(
    c: Color,
    default: RgbColor,
    theme: &Theme,
    palette_overrides: &[Option<RgbColor>; 256],
) -> RgbColor {
    match c {
        Color::Default => default,
        Color::Rgb(r, g, b) => RgbColor::new(r, g, b),
        Color::Indexed(idx) => {
            if let Some(ov) = palette_overrides[idx as usize] {
                ov
            } else {
                indexed_to_rgb(idx, theme)
            }
        }
    }
}

fn indexed_to_rgb(idx: u8, theme: &Theme) -> RgbColor {
    if let Some(c) = theme.palette_color(idx) {
        return c;
    }
    match idx {
        0..=15 => theme.palette[idx as usize],
        16..=231 => {
            let v = idx - 16;
            let r = v / 36;
            let g = (v % 36) / 6;
            let b = v % 6;
            let lut = [0, 95, 135, 175, 215, 255];
            RgbColor::new(lut[r as usize], lut[g as usize], lut[b as usize])
        }
        232..=255 => {
            let gray = 8 + (idx - 232) * 10;
            RgbColor::new(gray, gray, gray)
        }
    }
}

fn rgba_to_f32_array(c: u32) -> [f32; 4] {
    [
        (c & 0xff) as f32 / 255.0,
        ((c >> 8) & 0xff) as f32 / 255.0,
        ((c >> 16) & 0xff) as f32 / 255.0,
        ((c >> 24) & 0xff) as f32 / 255.0,
    ]
}

fn dim_color(rgba: u32, faint_opacity: f32) -> u32 {
    let f = faint_opacity.clamp(0.1, 1.0);
    let r = ((((rgba & 0xff) as f32) * f).round() as u32) & 0xff;
    let g = (((((rgba >> 8) & 0xff) as f32) * f).round() as u32) & 0xff;
    let b = (((((rgba >> 16) & 0xff) as f32) * f).round() as u32) & 0xff;
    let a = (rgba >> 24) & 0xff;
    r | (g << 8) | (b << 16) | (a << 24)
}

fn create_rgba_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    width: u32,
    height: u32,
    rgba: &[u8],
    label: &str,
) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        texture_binding_view_dimension: None,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

fn create_atlas_texture(
    device: &wgpu::Device,
    size: u32,
    format: wgpu::TextureFormat,
    label: &str,
) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        texture_binding_view_dimension: None,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

fn create_atlas_bgl(
    device: &wgpu::Device,
    label: &str,
    dynamic_uniform: bool,
) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: dynamic_uniform,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

fn build_atlas_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniform_buf: &wgpu::Buffer,
    uniform_size: Option<u64>,
    mask_view: &wgpu::TextureView,
    color_view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    let uniform_res = match uniform_size.and_then(wgpu::BufferSize::new) {
        Some(size) => wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer: uniform_buf,
            offset: 0,
            size: Some(size),
        }),
        None => uniform_buf.as_entire_binding(),
    };
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("atlas-bg"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_res,
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(mask_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(color_view),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn create_instanced_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    target_format: wgpu::TextureFormat,
    instance_layout: wgpu::VertexBufferLayout<'_>,
    label: &str,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(instance_layout)],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: target_format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn create_instance_buf(
    device: &wgpu::Device,
    cap: usize,
    stride: usize,
    label: &str,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: (cap.max(1) * stride) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

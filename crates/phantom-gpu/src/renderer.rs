use bytemuck::{Pod, Zeroable};
use phantom_config::themes::{RgbColor, Theme};
use phantom_vt::{Color, CursorStyle, StyleFlags, Terminal};
use thiserror::Error;
use wgpu::util::DeviceExt;

use crate::atlas::{GlyphAtlas, INITIAL_ATLAS_SIZE};

const CELL_WGSL: &str = include_str!("../../../shaders/cell.wgsl");
const UI_WGSL: &str = include_str!("../../../shaders/ui.wgsl");
const UI_TEXT_WGSL: &str = include_str!("../../../shaders/ui_text.wgsl");
const POST_PASSTHROUGH_WGSL: &str = include_str!("../../../shaders/post_passthrough.wgsl");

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
    pub _pad: u32,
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

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CellUniforms {
    viewport_size: [f32; 2],
    cell_size: [f32; 2],
    atlas_size: [f32; 2],
    pane_origin: [f32; 2],
    time_secs: f32,
    cursor_blink: f32,
    _pad: [f32; 2],
}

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
    atlas_size: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PostUniforms {
    resolution: [f32; 2],
    time_secs: f32,
    _pad: f32,
}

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

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    caps_present_modes: Vec<wgpu::PresentMode>,
    faint_opacity: f32,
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

    post_pipeline: Option<wgpu::RenderPipeline>,
    post_bgl: wgpu::BindGroupLayout,
    post_uniform_buf: wgpu::Buffer,
    offscreen_tex: Option<(wgpu::Texture, wgpu::TextureView, wgpu::BindGroup)>,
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
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        // Cell pipeline (dynamic uniform offset per pane so split views render independently)
        let cell_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cell-wgsl"),
            source: wgpu::ShaderSource::Wgsl(CELL_WGSL.into()),
        });
        let cell_uniform_stride = (device.limits().min_uniform_buffer_offset_alignment as usize)
            .max(256)
            .max(core::mem::size_of::<CellUniforms>());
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
            contents: bytemuck::bytes_of(&PostUniforms {
                resolution: [config.width as f32, config.height as f32],
                time_secs: 0.0,
                _pad: 0.0,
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
            post_pipeline: None,
            post_bgl,
            post_uniform_buf,
            offscreen_tex: None,
        })
    }

    pub fn viewport_size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn set_faint_opacity(&mut self, opacity: f32) {
        self.faint_opacity = opacity.clamp(0.1, 1.0);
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
        if self.post_pipeline.is_some() {
            self.ensure_offscreen_target();
        }
    }

    pub fn set_custom_shader(&mut self, wgsl_source: Option<&str>) {
        let Some(src) = wgsl_source else {
            self.post_pipeline = None;
            self.offscreen_tex = None;
            return;
        };
        let module = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("user-post-wgsl"),
                source: wgpu::ShaderSource::Wgsl(src.into()),
            });
        let layout = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("post-pl-layout"),
                bind_group_layouts: &[Some(&self.post_bgl)],
                immediate_size: 0,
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
        self.post_pipeline = Some(pipeline);
        self.ensure_offscreen_target();
    }

    pub fn enable_default_post_shader(&mut self, enable: bool) {
        if enable {
            self.set_custom_shader(Some(POST_PASSTHROUGH_WGSL));
        } else {
            self.set_custom_shader(None);
        }
    }

    fn ensure_offscreen_target(&mut self) {
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("post-offscreen"),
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
                    resource: wgpu::BindingResource::Sampler(&self.atlas_sampler),
                },
            ],
        });
        self.offscreen_tex = Some((tex, view, bg));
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
        if self.atlas.color_atlas_allocated && self.color_tex.width() == 1 {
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

        // 1. Build cell instances across panes and UI text glyphs (populates GlyphAtlas uploads).
        let mut all_cells: Vec<GpuCellInstance> = Vec::new();
        let mut pane_ranges: Vec<(f32, f32, f32, f32, u32, u32)> = Vec::with_capacity(panes.len());

        for pane in panes.iter_mut() {
            let start = all_cells.len() as u32;
            build_pane_cells(
                pane.terminal,
                theme,
                self.faint_opacity,
                &mut self.atlas,
                &mut all_cells,
            );
            let count = (all_cells.len() as u32) - start;
            pane_ranges.push((
                pane.x,
                pane.y - pane.scroll_pixel_offset,
                pane.w,
                pane.h,
                start,
                count,
            ));
        }

        let mut ui_glyphs = Vec::new();
        for run in ui_text_runs {
            let mut x = run.x;
            for ch in run.text.chars() {
                if let Some(g) = self.atlas.get_char(ch, false, false, Some(run.px_size)) {
                    ui_glyphs.push(UiGlyphInstance {
                        pos_px: [x + g.left as f32, run.y + g.top as f32],
                        size_px: [g.w as f32, g.h as f32],
                        atlas_uv: [g.u, g.v, g.w, g.h],
                        fg_rgba: run.rgba,
                        is_color: g.is_color as u32,
                    });
                }
                x += self.atlas.measure_advance(ch, run.px_size);
            }
        }

        self.sync_atlas_gpu();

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

        let vp = [self.config.width as f32, self.config.height as f32];
        let atlas_sz = [
            self.atlas.mask_packer.size as f32,
            self.atlas.mask_packer.size as f32,
        ];
        self.queue.write_buffer(
            &self.ui_uniform_buf,
            0,
            bytemuck::bytes_of(&UiUniforms {
                viewport_size: vp,
                _pad: [0.0; 2],
            }),
        );
        self.queue.write_buffer(
            &self.ui_text_uniform_buf,
            0,
            bytemuck::bytes_of(&UiTextUniforms {
                viewport_size: vp,
                atlas_size: atlas_sz,
            }),
        );

        let metrics = self.atlas.metrics();
        for (idx, &(px, py, _pw, _ph, _start, _count)) in
            pane_ranges.iter().take(MAX_PANE_UNIFORMS).enumerate()
        {
            let offset = (idx * self.cell_uniform_stride) as u64;
            self.queue.write_buffer(
                &self.cell_uniform_buf,
                offset,
                bytemuck::bytes_of(&CellUniforms {
                    viewport_size: vp,
                    cell_size: [metrics.cell_w, metrics.cell_h],
                    atlas_size: atlas_sz,
                    pane_origin: [px, py],
                    time_secs,
                    cursor_blink: if cursor_blink_on { 1.0 } else { 0.0 },
                    _pad: [0.0; 2],
                }),
            );
        }

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("phantom-frame"),
            });

        let target_view = if let Some((_, off_view, _)) = &self.offscreen_tex {
            off_view
        } else {
            &surface_view
        };

        let clear = theme.background.to_wgpu_color(opacity as f64);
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

            if !pane_ranges.is_empty() {
                pass.set_pipeline(&self.cell_pipeline);
                pass.set_vertex_buffer(0, self.cell_instance_buf.slice(..));
                for (idx, (px, py, pw, ph, start, count)) in
                    pane_ranges.into_iter().take(MAX_PANE_UNIFORMS).enumerate()
                {
                    if count == 0 || pw <= 1.0 || ph <= 1.0 {
                        continue;
                    }
                    let dyn_off = (idx * self.cell_uniform_stride) as u32;
                    pass.set_bind_group(0, &self.cell_bind_group, &[dyn_off]);
                    let sx = (px.max(0.0) as u32).min(self.config.width.saturating_sub(1));
                    let sy = (py.max(0.0) as u32).min(self.config.height.saturating_sub(1));
                    let sw = (pw.max(1.0) as u32).min(self.config.width - sx);
                    let sh = (ph.max(1.0) as u32).min(self.config.height - sy);
                    pass.set_scissor_rect(sx, sy, sw, sh);
                    pass.draw(0..6, start..start + count);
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

        if let (Some(post_pl), Some((_, _, post_bg))) = (&self.post_pipeline, &self.offscreen_tex) {
            self.queue.write_buffer(
                &self.post_uniform_buf,
                0,
                bytemuck::bytes_of(&PostUniforms {
                    resolution: vp,
                    time_secs,
                    _pad: 0.0,
                }),
            );
            let mut post_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("phantom-post-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &surface_view,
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
            post_pass.set_pipeline(post_pl);
            post_pass.set_bind_group(0, post_bg, &[]);
            post_pass.draw(0..3, 0..1);
        }

        self.queue.submit(Some(encoder.finish()));
        self.queue.present(frame);
    }
}

fn build_pane_cells(
    term: &mut Terminal,
    theme: &Theme,
    faint_opacity: f32,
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

    for r in 0..rows {
        let abs_row = base_abs + (r as usize);
        let Some((_meta, row_cells)) = term.visible_row(r) else {
            continue;
        };
        for (c, &cell) in row_cells
            .iter()
            .enumerate()
            .take((cols as usize).min(row_cells.len()))
        {
            if cell.is_wide_spacer() && c > 0 && row_cells[c - 1].is_wide() {
                continue;
            }
            let is_wide = cell.is_wide() && c + 1 < (cols as usize);

            let style = styles.get(cell.style_id);
            let bold = style.flags.contains(StyleFlags::BOLD);
            let italic = style.flags.contains(StyleFlags::ITALIC);
            let mut fg = resolve_color(style.fg, theme.foreground, theme);
            if bold
                && style.fg == Color::Default
                && let Some(bc) = theme.bold_color
            {
                fg = bc.to_rgba_u32(255);
            }
            let mut bg = resolve_color(style.bg, theme.background, theme);
            if style.flags.contains(StyleFlags::INVERSE) {
                core::mem::swap(&mut fg, &mut bg);
            }
            if style.flags.contains(StyleFlags::DIM) {
                fg = dim_color(fg, faint_opacity);
            }

            let glyph = if cell.is_wide_spacer() || cell.is_empty_space() {
                None
            } else if cell.is_grapheme() {
                graphemes
                    .get(cell.raw_value())
                    .and_then(|s| s.chars().next())
                    .and_then(|ch| atlas.get_char(ch, bold, italic, None))
            } else if let Some(ch) = cell.as_char() {
                atlas.get_char(ch, bold, italic, None)
            } else {
                None
            };

            let mut flags_deco: u32 = style.underline as u32;
            if style.flags.contains(StyleFlags::STRIKETHROUGH) {
                flags_deco |= 1 << 3;
            }
            if is_wide {
                flags_deco |= 1 << 10;
            }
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
                    flags_deco |= 1 << 4;
                    if let Some(sel_fg) = theme.selection_fg {
                        fg = sel_fg.to_rgba_u32(255);
                    }
                }
            }
            if viewport_scroll == 0
                && cur.visible
                && r == cur.row
                && (cur.col == c as u16 || (is_wide && cur.col == c as u16 + 1))
            {
                match cur.style {
                    CursorStyle::Block => flags_deco |= 1 << 5,
                    CursorStyle::Bar => flags_deco |= 1 << 6,
                    CursorStyle::Underline => flags_deco |= 1 << 7,
                }
            }

            let (atlas_uv, glyph_offset) = if let Some(g) = glyph {
                if g.is_color {
                    flags_deco |= 1 << 8;
                }
                ([g.u, g.v, g.w, g.h], [g.left, g.top])
            } else {
                ([0, 0, 0, 0], [0, 0])
            };

            // Skip completely empty default cells unless cursor/selected/underlined for zero-overdraw speed.
            if bg == theme.background.to_rgba_u32(255) && flags_deco == 0 && glyph.is_none() {
                continue;
            }

            out.push(GpuCellInstance {
                grid_pos: [c as u16, r],
                atlas_uv,
                glyph_offset,
                fg_rgba: fg,
                bg_rgba: bg,
                flags_deco,
                _pad: 0,
            });
        }
    }
}

fn resolve_color(c: Color, default: RgbColor, theme: &Theme) -> u32 {
    match c {
        Color::Default => default.to_rgba_u32(255),
        Color::Rgb(r, g, b) => RgbColor::new(r, g, b).to_rgba_u32(255),
        Color::Indexed(idx) => indexed_to_rgba(idx, theme),
    }
}

fn indexed_to_rgba(idx: u8, theme: &Theme) -> u32 {
    if let Some(c) = theme.palette_color(idx) {
        return c.to_rgba_u32(255);
    }
    let rgb = match idx {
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
    };
    rgb.to_rgba_u32(255)
}

fn dim_color(rgba: u32, faint_opacity: f32) -> u32 {
    let f = faint_opacity.clamp(0.1, 1.0);
    let r = ((((rgba & 0xff) as f32) * f).round() as u32) & 0xff;
    let g = (((((rgba >> 8) & 0xff) as f32) * f).round() as u32) & 0xff;
    let b = (((((rgba >> 16) & 0xff) as f32) * f).round() as u32) & 0xff;
    let a = (rgba >> 24) & 0xff;
    r | (g << 8) | (b << 16) | (a << 24)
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

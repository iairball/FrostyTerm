pub mod text;

use crate::config::{CaretShape, Config, relative_luminance};
use crate::terminal::links::DetectedLink;
use crate::terminal::{Pane, PaneId, RectPx, SearchMatch, SplitDivider};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color as TermColor, CursorShape, NamedColor, Rgb};
use bytemuck::{Pod, Zeroable};
use std::collections::HashMap;
use std::sync::Arc;
use text::{CellMetrics, TextEngine};
use winit::window::Window;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GlassUniforms {
    size_px: [f32; 2],
    border_radius: f32,
    inset_offset: f32,
    inset_thickness: f32,
    opacity: f32,
    grain_amount: f32,
    gradient_angle_rad: f32,
    gradient_intensity: f32,
    inset_alpha: f32,
    time_secs: f32,
    blur_refraction_enabled: f32,
    blur_strength: f32,
    refraction_strength: f32,
    has_backdrop_tex: f32,
    _pad1: f32,
    bg_color: [f32; 4],
    accent_color: [f32; 4],
    gradient_color: [f32; 4],
    backdrop_uv_rect: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FrameUniforms {
    size_px: [f32; 2],
    border_radius: f32,
    clip_inset: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PillGlassUniforms {
    pill_rect_px: [f32; 4],
    bg_color: [f32; 4],
    accent_color: [f32; 4],
    gradient_color: [f32; 4],
    surface_size_px: [f32; 2],
    border_radius_px: f32,
    opacity: f32,
    blur_strength: f32,
    refraction_strength: f32,
    grain_amount: f32,
    is_light: f32,
}

struct PillSceneTargets {
    width: u32,
    height: u32,
    _tex: wgpu::Texture,
    view: wgpu::TextureView,
    blit_bind_group: wgpu::BindGroup,
    pill_glass_bind_group: wgpu::BindGroup,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct QuadInstance {
    pub rect: [f32; 4],
    pub uv: [f32; 4],
    pub color: [f32; 4],
    pub mode: u32,
    pub _pad: [u32; 3],
}

impl QuadInstance {
    fn solid(x: f32, y: f32, w: f32, h: f32, color: [f32; 4]) -> Self {
        Self {
            rect: [x, y, w, h],
            uv: [0.0; 4],
            color,
            mode: 0,
            _pad: [0; 3],
        }
    }

    fn glyph(x: f32, y: f32, w: f32, h: f32, uv: [f32; 4], color: [f32; 4], is_color: bool) -> Self {
        Self {
            rect: [x, y, w, h],
            uv,
            color: if is_color {
                [1.0, 1.0, 1.0, color[3]]
            } else {
                color
            },
            mode: if is_color { 2 } else { 1 },
            _pad: [0; 3],
        }
    }

    fn image(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self {
            rect: [x, y, w, h],
            uv: [0.0, 0.0, 1.0, 1.0],
            color: [1.0, 1.0, 1.0, 1.0],
            mode: 2,
            _pad: [0; 3],
        }
    }

    fn premul_image(x: f32, y: f32, w: f32, h: f32, alpha: f32) -> Self {
        Self {
            rect: [x, y, w, h],
            uv: [0.0, 0.0, 1.0, 1.0],
            color: [1.0, 1.0, 1.0, alpha],
            mode: 3,
            _pad: [0; 3],
        }
    }
}

struct CachedGpuImage {
    revision: u64,
    _texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

pub struct GpuContext {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: Arc<wgpu::Device>,
    pub queue: Arc<wgpu::Queue>,
    pub adapter_name: String,
    pub text_engine: TextEngine,
    tex_bind_group_layout: wgpu::BindGroupLayout,
    _atlas_sampler: wgpu::Sampler,
    image_sampler: wgpu::Sampler,
    atlas_texture: wgpu::Texture,
    atlas_bind_group: wgpu::BindGroup,
    frosty_logo_source: Option<(u32, u32, Vec<u8>)>,
    frosty_logo_decode_attempted: bool,
}

impl GpuContext {
    pub fn new_for_window(
        window: Arc<Window>,
        display_handle: Option<Box<dyn wgpu::wgt::WgpuHasDisplayHandle>>,
    ) -> Result<(Self, WindowRenderer), String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY | wgpu::Backends::GL,
            flags: wgpu::InstanceFlags::default(),
            memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
            backend_options: wgpu::BackendOptions::default(),
            display: display_handle,
        });

        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| format!("Failed creating wgpu surface: {e}"))?;

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .map_err(|e| format!("Failed finding compatible GPU adapter: {e}"))?;

        let adapter_name = adapter.get_info().name;

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("frostyterm_device"),
            ..Default::default()
        }))
        .map_err(|e| format!("Failed creating wgpu device: {e}"))?;

        let device = Arc::new(device);
        let queue = Arc::new(queue);
        let text_engine = TextEngine::new();

        let tex_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("term_tex_bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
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
                ],
            });

        let atlas_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("term_atlas_sampler"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let image_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("term_image_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let atlas_dim = TextEngine::atlas_dimensions();
        let atlas_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("glyph_atlas"),
            size: wgpu::Extent3d {
                width: atlas_dim,
                height: atlas_dim,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let atlas_view = atlas_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let atlas_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("atlas_bg"),
            layout: &tex_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Sampler(&atlas_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
            ],
        });

        let gpu = Self {
            instance,
            adapter,
            device,
            queue,
            adapter_name,
            text_engine,
            tex_bind_group_layout,
            _atlas_sampler: atlas_sampler,
            image_sampler,
            atlas_texture,
            atlas_bind_group,
            frosty_logo_source: None,
            frosty_logo_decode_attempted: false,
        };

        let win_renderer = WindowRenderer::from_existing_surface(&gpu, window, surface)?;
        Ok((gpu, win_renderer))
    }

    fn ensure_frosty_logo_source(&mut self) -> Option<(u32, u32, &[u8])> {
        if !self.frosty_logo_decode_attempted {
            self.frosty_logo_source = crate::system::decode_embedded_logo_rgba();
            self.frosty_logo_decode_attempted = true;
        }
        self.frosty_logo_source
            .as_ref()
            .map(|(w, h, rgba)| (*w, *h, rgba.as_slice()))
    }
}

struct EguiMsaaTargets {
    _msaa_tex: wgpu::Texture,
    msaa_view: wgpu::TextureView,
    _resolve_tex: wgpu::Texture,
    resolve_view: wgpu::TextureView,
    resolve_bind_group: wgpu::BindGroup,
}

const EGUI_BLIT_WGSL: &str = r#"
@group(0) @binding(0)
var egui_tex: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    return vec4<f32>(positions[idx], 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(egui_tex, vec2<i32>(pos.xy), 0);
}
"#;

pub struct WindowRenderer {
    pub surface: wgpu::Surface<'static>,
    pub config: wgpu::SurfaceConfiguration,
    pub egui_renderer: egui_wgpu::Renderer,
    egui_msaa_samples: u32,
    egui_blit_pipeline: wgpu::RenderPipeline,
    egui_blit_bgl: wgpu::BindGroupLayout,
    egui_msaa_targets: Option<EguiMsaaTargets>,

    glass_pipeline: wgpu::RenderPipeline,
    glass_uniform_buf: wgpu::Buffer,
    glass_bgl: wgpu::BindGroupLayout,
    glass_bind_group: wgpu::BindGroup,
    backdrop_sampler: wgpu::Sampler,
    _fallback_backdrop_tex: wgpu::Texture,
    fallback_backdrop_view: wgpu::TextureView,
    backdrop_origin: Option<(i32, i32, u32, u32, u64)>,
    backdrop_tex: Option<(u32, u32, wgpu::Texture)>,

    term_pipeline: wgpu::RenderPipeline,
    frame_uniform_buf: wgpu::Buffer,
    frame_bind_group: wgpu::BindGroup,

    instance_buf: wgpu::Buffer,
    instance_capacity: usize,

    image_cache: HashMap<(PaneId, u32), CachedGpuImage>,
    frosty_logo_cache: HashMap<(u32, u32), CachedGpuImage>,
    pill_glass_pipeline: wgpu::RenderPipeline,
    pill_glass_uniform_buf: wgpu::Buffer,
    pill_glass_bgl: wgpu::BindGroupLayout,
    pill_scene_targets: Option<PillSceneTargets>,
    pub needs_reconfigure: bool,
}

impl WindowRenderer {
    pub fn new(gpu: &GpuContext, window: Arc<Window>) -> Result<Self, String> {
        let surface = gpu
            .instance
            .create_surface(window.clone())
            .map_err(|e| format!("Failed creating surface: {e}"))?;
        Self::from_existing_surface(gpu, window, surface)
    }

    fn from_existing_surface(
        gpu: &GpuContext,
        window: Arc<Window>,
        surface: wgpu::Surface<'static>,
    ) -> Result<Self, String> {
        let caps = surface.get_capabilities(&gpu.adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| {
                matches!(
                    f,
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
                )
            })
            .unwrap_or(caps.formats[0]);

        let alpha_mode = if caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
        {
            wgpu::CompositeAlphaMode::PreMultiplied
        } else if caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::Inherit)
        {
            // Crucial on X11 Vulkan (e.g., Mesa RADV) where 32-bit ARGB visual uses Inherit.
            wgpu::CompositeAlphaMode::Inherit
        } else if caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PostMultiplied)
        {
            wgpu::CompositeAlphaMode::PostMultiplied
        } else {
            caps.alpha_modes[0]
        };

        let size = window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);

        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Fifo) {
            wgpu::PresentMode::Fifo
        } else {
            caps.present_modes[0]
        };

        let mut config = surface
            .get_default_config(&gpu.adapter, width, height)
            .ok_or_else(|| "Surface incompatible with GPU adapter".to_string())?;
        config.usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        config.format = format;
        config.present_mode = present_mode;
        config.alpha_mode = alpha_mode;
        config.view_formats = vec![];
        config.desired_maximum_frame_latency = 2;
        surface.configure(&gpu.device, &config);

        let fmt_features = gpu.adapter.get_texture_format_features(format).flags;
        let egui_msaa_samples = if fmt_features.contains(
            wgpu::TextureFormatFeatureFlags::MULTISAMPLE_X4
                | wgpu::TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE,
        ) {
            4
        } else {
            1
        };

        let egui_renderer = egui_wgpu::Renderer::new(
            &gpu.device,
            format,
            egui_wgpu::RendererOptions {
                msaa_samples: egui_msaa_samples,
                depth_stencil_format: None,
                dithering: true,
                predictable_texture_filtering: false,
            },
        );

        let egui_blit_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("egui_blit_shader"),
                source: wgpu::ShaderSource::Wgsl(EGUI_BLIT_WGSL.into()),
            });
        let egui_blit_bgl =
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("egui_blit_bgl"),
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    }],
                });
        let egui_blit_layout =
            gpu.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("egui_blit_layout"),
                    bind_group_layouts: &[Some(&egui_blit_bgl)],
                    immediate_size: 0,
                });
        let egui_blit_pipeline =
            gpu.device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("egui_blit_pipeline"),
                    layout: Some(&egui_blit_layout),
                    vertex: wgpu::VertexState {
                        module: &egui_blit_shader,
                        entry_point: Some("vs_main"),
                        buffers: &[],
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                    },
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &egui_blit_shader,
                        entry_point: Some("fs_main"),
                        targets: &[Some(wgpu::ColorTargetState {
                            format,
                            blend: Some(wgpu::BlendState {
                                color: wgpu::BlendComponent {
                                    src_factor: wgpu::BlendFactor::One,
                                    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                                    operation: wgpu::BlendOperation::Add,
                                },
                                alpha: wgpu::BlendComponent {
                                    src_factor: wgpu::BlendFactor::OneMinusDstAlpha,
                                    dst_factor: wgpu::BlendFactor::One,
                                    operation: wgpu::BlendOperation::Add,
                                },
                            }),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                    }),
                    multiview_mask: None,
                    cache: None,
                });
        let egui_msaa_targets = if egui_msaa_samples > 1 {
            Some(create_egui_msaa_targets(
                &gpu.device,
                &egui_blit_bgl,
                format,
                width,
                height,
                egui_msaa_samples,
            ))
        } else {
            None
        };

        // 1) Glass background pipeline
        let glass_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("glass_shader"),
                source: wgpu::ShaderSource::Wgsl(include_str!("glass.wgsl").into()),
            });

        let glass_uniform_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glass_uniforms"),
            size: std::mem::size_of::<GlassUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let backdrop_sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("backdrop_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let fallback_backdrop_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fallback_backdrop"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &fallback_backdrop_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[0, 0, 0, 0],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let fallback_backdrop_view =
            fallback_backdrop_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let glass_bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("glass_bgl"),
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
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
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
                ],
            });

        let glass_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glass_bg"),
            layout: &glass_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: glass_uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&backdrop_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&fallback_backdrop_view),
                },
            ],
        });

        let glass_layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("glass_pipeline_layout"),
                bind_group_layouts: &[Some(&glass_bgl)],
                immediate_size: 0,
            });

        let glass_pipeline = gpu
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("glass_pipeline"),
                layout: Some(&glass_layout),
                vertex: wgpu::VertexState {
                    module: &glass_shader,
                    entry_point: Some("vs_main"),
                    buffers: &[],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &glass_shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                multiview_mask: None,
                cache: None,
            });

        // 2) Terminal quads + glyph + inline image pipeline
        let term_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("term_shader"),
                source: wgpu::ShaderSource::Wgsl(include_str!("term.wgsl").into()),
            });

        let frame_uniform_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame_uniforms"),
            size: std::mem::size_of::<FrameUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let frame_bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("frame_bgl"),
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

        let frame_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame_bg"),
            layout: &frame_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: frame_uniform_buf.as_entire_binding(),
            }],
        });

        let term_layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("term_pipeline_layout"),
                bind_group_layouts: &[Some(&frame_bgl), Some(&gpu.tex_bind_group_layout)],
                immediate_size: 0,
            });

        let term_pipeline = gpu
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("term_pipeline"),
                layout: Some(&term_layout),
                vertex: wgpu::VertexState {
                    module: &term_shader,
                    entry_point: Some("vs_main"),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<QuadInstance>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &[
                            wgpu::VertexAttribute {
                                offset: 0,
                                shader_location: 0,
                                format: wgpu::VertexFormat::Float32x4,
                            },
                            wgpu::VertexAttribute {
                                offset: 16,
                                shader_location: 1,
                                format: wgpu::VertexFormat::Float32x4,
                            },
                            wgpu::VertexAttribute {
                                offset: 32,
                                shader_location: 2,
                                format: wgpu::VertexFormat::Float32x4,
                            },
                            wgpu::VertexAttribute {
                                offset: 48,
                                shader_location: 3,
                                format: wgpu::VertexFormat::Uint32,
                            },
                        ],
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &term_shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState {
                            color: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::One,
                                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                                operation: wgpu::BlendOperation::Add,
                            },
                            alpha: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::OneMinusDstAlpha,
                                dst_factor: wgpu::BlendFactor::One,
                                operation: wgpu::BlendOperation::Add,
                            },
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                multiview_mask: None,
                cache: None,
            });

        let pill_glass_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("pill_glass_shader"),
                source: wgpu::ShaderSource::Wgsl(include_str!("pill_glass.wgsl").into()),
            });
        let pill_glass_uniform_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pill_glass_uniforms"),
            size: std::mem::size_of::<PillGlassUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let pill_glass_bgl =
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("pill_glass_bgl"),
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
                            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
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
                    ],
                });
        let pill_glass_layout =
            gpu.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("pill_glass_pipeline_layout"),
                    bind_group_layouts: &[Some(&pill_glass_bgl)],
                    immediate_size: 0,
                });
        let pill_glass_pipeline =
            gpu.device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("pill_glass_pipeline"),
                    layout: Some(&pill_glass_layout),
                    vertex: wgpu::VertexState {
                        module: &pill_glass_shader,
                        entry_point: Some("vs_main"),
                        buffers: &[],
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                    },
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &pill_glass_shader,
                        entry_point: Some("fs_main"),
                        targets: &[Some(wgpu::ColorTargetState {
                            format,
                            blend: Some(wgpu::BlendState {
                                color: wgpu::BlendComponent {
                                    src_factor: wgpu::BlendFactor::One,
                                    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                                    operation: wgpu::BlendOperation::Add,
                                },
                                alpha: wgpu::BlendComponent {
                                    src_factor: wgpu::BlendFactor::OneMinusDstAlpha,
                                    dst_factor: wgpu::BlendFactor::One,
                                    operation: wgpu::BlendOperation::Add,
                                },
                            }),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                    }),
                    multiview_mask: None,
                    cache: None,
                });

        let instance_capacity = 4096;
        let instance_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("term_instances"),
            size: (instance_capacity * std::mem::size_of::<QuadInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Ok(Self {
            surface,
            config,
            egui_renderer,
            egui_msaa_samples,
            egui_blit_pipeline,
            egui_blit_bgl,
            egui_msaa_targets,
            glass_pipeline,
            glass_uniform_buf,
            glass_bgl,
            glass_bind_group,
            backdrop_sampler,
            _fallback_backdrop_tex: fallback_backdrop_tex,
            fallback_backdrop_view,
            backdrop_origin: None,
            backdrop_tex: None,
            term_pipeline,
            frame_uniform_buf,
            frame_bind_group,
            instance_buf,
            instance_capacity,
            image_cache: HashMap::new(),
            frosty_logo_cache: HashMap::new(),
            pill_glass_pipeline,
            pill_glass_uniform_buf,
            pill_glass_bgl,
            pill_scene_targets: None,
            needs_reconfigure: false,
        })
    }

    pub fn backdrop_size(&self) -> Option<(u32, u32)> {
        self.backdrop_tex.as_ref().map(|(w, h, _)| (*w, *h))
    }

    pub fn backdrop_origin(&self) -> Option<(i32, i32, u32, u32, u64)> {
        self.backdrop_origin
    }

    pub fn clear_backdrop(&mut self, device: &wgpu::Device) {
        self.backdrop_origin = None;
        if self.backdrop_tex.take().is_some() {
            self.glass_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("glass_bg_fallback"),
                layout: &self.glass_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.glass_uniform_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.backdrop_sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&self.fallback_backdrop_view),
                    },
                ],
            });
        }
    }

    pub fn upload_backdrop(
        &mut self,
        gpu: &GpuContext,
        cap: &crate::system::x11_wayland::CapturedBackdrop,
    ) {
        if cap.width == 0 || cap.height == 0 {
            return;
        }
        let recreate = self
            .backdrop_tex
            .as_ref()
            .is_none_or(|(w, h, _)| *w != cap.width || *h != cap.height);
        if recreate {
            let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("x11_backdrop"),
                size: wgpu::Extent3d {
                    width: cap.width,
                    height: cap.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            self.glass_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("glass_bg_backdrop"),
                layout: &self.glass_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.glass_uniform_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.backdrop_sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                ],
            });
            self.backdrop_tex = Some((cap.width, cap.height, tex));
        }
        self.backdrop_origin = Some((
            cap.origin_x,
            cap.origin_y,
            cap.width,
            cap.height,
            cap.content_rev,
        ));

        if let Some((_, _, tex)) = &self.backdrop_tex {
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &cap.rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(cap.width * 4),
                    rows_per_image: Some(cap.height),
                },
                wgpu::Extent3d {
                    width: cap.width,
                    height: cap.height,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(device, &self.config);
        if self.egui_msaa_samples > 1 {
            self.egui_msaa_targets = Some(create_egui_msaa_targets(
                device,
                &self.egui_blit_bgl,
                self.config.format,
                width,
                height,
                self.egui_msaa_samples,
            ));
        }
        self.pill_scene_targets = None;
        self.needs_reconfigure = false;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_frame(
        &mut self,
        gpu: &mut GpuContext,
        cfg: &Config,
        display_server: crate::system::x11_wayland::DisplayServer,
        scale_factor: f32,
        egui_pixels_per_point: f32,
        dt: f32,
        time_secs: f32,
        window_focused: bool,
        is_snapped_or_tiled: bool,
        window_pos_px: (i32, i32),
        panes_layout: &[(PaneId, RectPx)],
        dividers: &[SplitDivider],
        active_pane_id: PaneId,
        panes: &mut HashMap<PaneId, Pane>,
        hovered_link: Option<(PaneId, &DetectedLink)>,
        search_highlights: Option<(PaneId, &[SearchMatch], usize)>,
        search_bar_rect_px: Option<[f32; 4]>,
        metrics: &CellMetrics,
        egui_primitives: &[egui::ClippedPrimitive],
        egui_textures_delta: &mut egui::TexturesDelta,
    ) {
        if self.config.width == 0 || self.config.height == 0 {
            return;
        }
        if self.needs_reconfigure {
            self.surface.configure(&gpu.device, &self.config);
            self.needs_reconfigure = false;
        }

        let w_px = self.config.width as f32;
        let h_px = self.config.height as f32;
        let effective_border_radius = cfg.effective_border_radius(is_snapped_or_tiled);
        let (native_liquid_glass, blur_refraction_active) =
            resolve_glass_pipeline_modes(display_server, cfg, is_snapped_or_tiled);
        let effective_opacity = effective_glass_fill_opacity(
            cfg.effective_opacity(is_snapped_or_tiled),
            native_liquid_glass,
            cfg.is_light_theme(),
        );
        let has_backdrop = blur_refraction_active && self.backdrop_tex.is_some();

        let backdrop_uv_rect = compute_backdrop_uv_rect(
            self.backdrop_origin,
            window_pos_px,
            (self.config.width, self.config.height),
        );

        // Update uniforms
        let glass_uniforms = GlassUniforms {
            size_px: [w_px, h_px],
            border_radius: effective_border_radius * scale_factor,
            inset_offset: cfg.inset_outline_offset * scale_factor,
            inset_thickness: cfg.inset_outline_thickness * scale_factor,
            opacity: effective_opacity,
            grain_amount: if cfg.glass_grain {
                cfg.grain_intensity
            } else {
                0.0
            },
            gradient_angle_rad: cfg.gradient_angle.to_radians(),
            gradient_intensity: cfg.gradient_intensity,
            inset_alpha: cfg.inset_outline_alpha,
            time_secs,
            blur_refraction_enabled: if blur_refraction_active { 1.0 } else { 0.0 },
            blur_strength: cfg.blur_strength,
            refraction_strength: cfg.refraction_strength,
            has_backdrop_tex: if has_backdrop { 1.0 } else { 0.0 },
            _pad1: 0.0,
            bg_color: rgb_to_vec4(cfg.bg_color, 1.0),
            accent_color: rgb_to_vec4(cfg.accent_color, 1.0),
            gradient_color: rgb_to_vec4(cfg.gradient_color, 1.0),
            backdrop_uv_rect,
        };
        gpu.queue.write_buffer(
            &self.glass_uniform_buf,
            0,
            bytemuck::bytes_of(&glass_uniforms),
        );

        let frame_uniforms = FrameUniforms {
            size_px: [w_px, h_px],
            border_radius: effective_border_radius * scale_factor,
            clip_inset: (cfg.inset_outline_offset + cfg.inset_outline_thickness) * scale_factor,
        };
        gpu.queue.write_buffer(
            &self.frame_uniform_buf,
            0,
            bytemuck::bytes_of(&frame_uniforms),
        );

        // Perform any deferred glyph atlas reset before emitting quads for this frame.
        gpu.text_engine.prepare_frame();

        // Build terminal quads & collect inline image draw batches
        let mut bg_quads: Vec<QuadInstance> = Vec::with_capacity(1024);
        let mut glyph_quads: Vec<QuadInstance> = Vec::with_capacity(2048);
        let mut overlay_quads: Vec<QuadInstance> = Vec::with_capacity(64);
        let mut image_draws: Vec<(RectPx, (PaneId, u32), QuadInstance)> = Vec::new();
        let mut frosty_logo_draws: Vec<(RectPx, (u32, u32), QuadInstance)> = Vec::new();

        // Split dividers
        let acc = rgb_to_vec4(cfg.accent_color, 0.38);
        for div in dividers {
            bg_quads.push(QuadInstance::solid(
                div.rect.x,
                div.rect.y,
                div.rect.w,
                div.rect.h,
                acc,
            ));
        }

        let multi_pane = panes_layout.len() > 1;
        for &(pane_id, rect) in panes_layout {
            let Some(pane) = panes.get_mut(&pane_id) else {
                continue;
            };
            let is_active = pane_id == active_pane_id;
            if multi_pane && !is_active {
                // Dim inactive split slightly
                let dim_a = if cfg.is_light_theme() {
                    0.07
                } else if native_liquid_glass {
                    0.09
                } else {
                    0.14
                };
                bg_quads.push(QuadInstance::solid(
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    [0.0, 0.0, 0.0, dim_a],
                ));
            }
            if multi_pane && is_active {
                let border_c = rgb_to_vec4(cfg.accent_color, 0.55);
                let t = (1.5 * scale_factor).max(1.0);
                bg_quads.push(QuadInstance::solid(rect.x, rect.y, rect.w, t, border_c));
            }

            let link_for_pane = hovered_link.and_then(|(id, l)| if id == pane_id { Some(l) } else { None });
            let search_for_pane =
                search_highlights.and_then(|(id, matches, cur)| {
                    if id == pane_id {
                        Some((matches, cur))
                    } else {
                        None
                    }
                });
            build_pane_quads(
                pane_id,
                pane,
                rect,
                cfg,
                metrics,
                scale_factor,
                dt,
                time_secs,
                is_active && window_focused,
                native_liquid_glass,
                link_for_pane,
                search_for_pane,
                &mut gpu.text_engine,
                &mut bg_quads,
                &mut glyph_quads,
                &mut overlay_quads,
                &mut image_draws,
            );

            // Ensure any inline images in this pane are cached as GPU textures
            for (&img_id, img) in &pane.graphics.images {
                let cache_key = (pane_id, img_id);
                let needs_upload = self
                    .image_cache
                    .get(&cache_key)
                    .is_none_or(|c| c.revision != img.revision);
                if needs_upload {
                    self.image_cache.insert(
                        cache_key,
                        create_cached_gpu_image(
                            gpu,
                            "inline_gfx",
                            img.width_px,
                            img.height_px,
                            &img.rgba,
                            img.revision,
                        ),
                    );
                }
            }

            // Collect dedicated transparent PNG logo quad when `/frosty` is active on this pane
            if let Some(view) = pane.frosty_view.as_ref()
                && let Some((src_w, src_h, _)) = gpu.ensure_frosty_logo_source()
            {
                let (grid_x, grid_y) = crate::system::frosty_fetch::frosty_pane_grid_origin(
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    pane.cols,
                    pane.lines,
                    metrics.cell_w,
                    metrics.cell_h,
                );
                if let Some(logo_rect) = view.info.logo_target_rect(
                    grid_x,
                    grid_y,
                    pane.cols,
                    pane.lines,
                    metrics.cell_w,
                    metrics.cell_h,
                    src_w,
                    src_h,
                ) {
                    frosty_logo_draws.push((
                        rect,
                        (logo_rect.w, logo_rect.h),
                        QuadInstance::premul_image(
                            logo_rect.x,
                            logo_rect.y,
                            logo_rect.w as f32,
                            logo_rect.h as f32,
                            pane.frosty_logo_alpha(),
                        ),
                    ));
                }
            }
        }

        // Upload & retain downscaled premultiplied `/frosty` logo textures only while in use
        if frosty_logo_draws.is_empty() {
            self.frosty_logo_cache.clear();
        } else {
            let mut active_sizes: Vec<(u32, u32)> = Vec::with_capacity(frosty_logo_draws.len());
            for &(_, size_key, _) in &frosty_logo_draws {
                if !active_sizes.contains(&size_key) {
                    active_sizes.push(size_key);
                }
                if !self.frosty_logo_cache.contains_key(&size_key)
                    && let Some((src_w, src_h, src_rgba)) = gpu.frosty_logo_source.as_ref()
                {
                    let premul = crate::system::resample_rgba_premultiplied(
                        *src_w,
                        *src_h,
                        src_rgba,
                        size_key.0,
                        size_key.1,
                        true,
                    );
                    self.frosty_logo_cache.insert(
                        size_key,
                        create_cached_gpu_image(
                            gpu,
                            "frosty_logo",
                            size_key.0,
                            size_key.1,
                            &premul,
                            1,
                        ),
                    );
                }
            }
            self.frosty_logo_cache
                .retain(|size_key, _| active_sizes.contains(size_key));
        }

        // Prune GPU textures for closed panes or evicted inline graphics images
        self.image_cache.retain(|&(pane_id, img_id), _| {
            panes
                .get(&pane_id)
                .is_some_and(|p| p.graphics.images.contains_key(&img_id))
        });

        gpu.text_engine
            .upload_atlas_if_dirty(&gpu.queue, &gpu.atlas_texture);

        let bg_count = bg_quads.len() as u32;
        let glyph_start = bg_count;
        let glyph_count = glyph_quads.len() as u32;
        let images_start = glyph_start + glyph_count;
        let frosty_logo_start = images_start + image_draws.len() as u32;
        let overlay_start = frosty_logo_start + frosty_logo_draws.len() as u32;
        let overlay_count = overlay_quads.len() as u32;

        let mut all_instances = Vec::with_capacity(
            bg_quads.len()
                + glyph_quads.len()
                + image_draws.len()
                + frosty_logo_draws.len()
                + overlay_quads.len(),
        );
        all_instances.extend(bg_quads);
        all_instances.extend(glyph_quads);
        for (_, _, q) in &image_draws {
            all_instances.push(*q);
        }
        for (_, _, q) in &frosty_logo_draws {
            all_instances.push(*q);
        }
        all_instances.extend(overlay_quads);

        if all_instances.len() > self.instance_capacity {
            self.instance_capacity = all_instances.len().next_power_of_two();
            self.instance_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("term_instances"),
                size: (self.instance_capacity * std::mem::size_of::<QuadInstance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !all_instances.is_empty() {
            gpu.queue.write_buffer(
                &self.instance_buf,
                0,
                bytemuck::cast_slice(&all_instances),
            );
        }

        // Acquire swapchain frame
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) => f,
            wgpu::CurrentSurfaceTexture::Suboptimal(f) => {
                self.needs_reconfigure = true;
                f
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&gpu.device, &self.config);
                return;
            }
            _ => return,
        };

        let target_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frostyterm_encoder"),
            });

        // Update egui textures & buffers
        let screen_desc = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.config.width, self.config.height],
            pixels_per_point: egui_pixels_per_point,
        };
        for (id, deltas) in egui_textures_delta.set.drain() {
            for delta in deltas {
                self.egui_renderer
                    .update_texture(&gpu.device, &gpu.queue, id, &delta);
            }
        }
        let user_cmds = self.egui_renderer.update_buffers(
            &gpu.device,
            &gpu.queue,
            &mut encoder,
            egui_primitives,
            &screen_desc,
        );

        // Prepare offscreen scene target only when the refracted find pill is visible
        if let Some(pill_rect) = search_bar_rect_px {
            let needs_new = self
                .pill_scene_targets
                .as_ref()
                .is_none_or(|t| t.width != self.config.width || t.height != self.config.height);
            if needs_new {
                self.pill_scene_targets = Some(create_pill_scene_targets(
                    &gpu.device,
                    &self.egui_blit_bgl,
                    &self.pill_glass_bgl,
                    &self.pill_glass_uniform_buf,
                    &self.backdrop_sampler,
                    self.config.format,
                    self.config.width,
                    self.config.height,
                ));
            }
            let pill_uniforms = PillGlassUniforms {
                pill_rect_px: pill_rect,
                bg_color: rgb_to_vec4(cfg.bg_color, 1.0),
                accent_color: rgb_to_vec4(cfg.accent_color, 1.0),
                gradient_color: rgb_to_vec4(cfg.gradient_color, 1.0),
                surface_size_px: [w_px, h_px],
                border_radius_px: cfg.find_bar_border_radius.clamp(0.0, 24.0) * scale_factor,
                opacity: cfg.find_bar_opacity,
                blur_strength: cfg.find_bar_blur,
                refraction_strength: cfg.find_bar_refraction,
                grain_amount: if cfg.glass_grain {
                    cfg.grain_intensity
                } else {
                    0.0
                },
                is_light: if cfg.is_light_theme() { 1.0 } else { 0.0 },
            };
            gpu.queue.write_buffer(
                &self.pill_glass_uniform_buf,
                0,
                bytemuck::bytes_of(&pill_uniforms),
            );
        } else {
            self.pill_scene_targets = None;
        }

        let scene_target_view: &wgpu::TextureView = self
            .pill_scene_targets
            .as_ref()
            .map_or(&target_view, |s| &s.view);

        // Pass 1: Rounded frosted glass background + gradient + grain + inset accent outline
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("glass_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: scene_target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.glass_pipeline);
            pass.set_bind_group(0, &self.glass_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        // Pass 2: Terminal grid, glyphs, smooth caret, and inline Kitty/Sixel graphics
        if !all_instances.is_empty() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("term_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: scene_target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.term_pipeline);
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            pass.set_bind_group(1, &gpu.atlas_bind_group, &[]);
            pass.set_vertex_buffer(0, self.instance_buf.slice(..));

            if bg_count > 0 {
                pass.draw(0..6, 0..bg_count);
            }
            if glyph_count > 0 {
                pass.draw(0..6, glyph_start..glyph_start + glyph_count);
            }
            // Inline Kitty/Sixel images, strictly clipped per pane
            for (idx, (pane_rect, cache_key, _)) in image_draws.iter().enumerate() {
                if let Some(cached) = self.image_cache.get(cache_key)
                    && let Some((sx, sy, sw, sh)) =
                        clamp_scissor_rect(*pane_rect, self.config.width, self.config.height)
                {
                    pass.set_scissor_rect(sx, sy, sw, sh);
                    pass.set_bind_group(1, &cached.bind_group, &[]);
                    let inst_idx = images_start + idx as u32;
                    pass.draw(0..6, inst_idx..inst_idx + 1);
                }
            }
            // Dedicated `/frosty` transparent PNG logo quads, strictly clipped per pane
            for (idx, (pane_rect, size_key, _)) in frosty_logo_draws.iter().enumerate() {
                if let Some(cached) = self.frosty_logo_cache.get(size_key)
                    && let Some((sx, sy, sw, sh)) =
                        clamp_scissor_rect(*pane_rect, self.config.width, self.config.height)
                {
                    pass.set_scissor_rect(sx, sy, sw, sh);
                    pass.set_bind_group(1, &cached.bind_group, &[]);
                    let inst_idx = frosty_logo_start + idx as u32;
                    pass.draw(0..6, inst_idx..inst_idx + 1);
                }
            }
            if !image_draws.is_empty() || !frosty_logo_draws.is_empty() {
                pass.set_scissor_rect(0, 0, self.config.width, self.config.height);
            }
            if overlay_count > 0 {
                pass.set_bind_group(1, &gpu.atlas_bind_group, &[]);
                pass.draw(0..6, overlay_start..overlay_start + overlay_count);
            }
        }

        // Pass 2.5: Blit captured window+text scene & draw refracted frosted find pill
        if let (Some(pill_rect), Some(scene)) =
            (search_bar_rect_px, self.pill_scene_targets.as_ref())
        {
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("pill_scene_blit_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &target_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                        depth_slice: None,
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.egui_blit_pipeline);
                pass.set_bind_group(0, &scene.blit_bind_group, &[]);
                pass.draw(0..3, 0..1);
            }
            if let Some((sx, sy, sw, sh)) = clamp_scissor_rect(
                RectPx {
                    x: pill_rect[0] - 2.0,
                    y: pill_rect[1] - 2.0,
                    w: pill_rect[2] + 4.0,
                    h: pill_rect[3] + 4.0,
                },
                self.config.width,
                self.config.height,
            ) {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("pill_glass_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &target_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                        depth_slice: None,
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_scissor_rect(sx, sy, sw, sh);
                pass.set_pipeline(&self.pill_glass_pipeline);
                pass.set_bind_group(0, &scene.pill_glass_bind_group, &[]);
                pass.draw(0..3, 0..1);
            }
        }

        // Pass 3: egui frosted overlay UI (4x MSAA resolve + 1:1 blit when supported)
        if !egui_primitives.is_empty() {
            self.render_egui_overlay(
                &mut encoder,
                &target_view,
                egui_primitives,
                &screen_desc,
                false,
            );
        }

        let cmd_buf = encoder.finish();
        gpu.queue
            .submit(user_cmds.into_iter().chain(std::iter::once(cmd_buf)));
        gpu.queue.present(frame);

        for id in egui_textures_delta.free.drain() {
            self.egui_renderer.free_texture(&id);
        }
    }

    pub fn render_egui_overlay(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        egui_primitives: &[egui::ClippedPrimitive],
        screen_desc: &egui_wgpu::ScreenDescriptor,
        clear_target: bool,
    ) {
        let target_load = if clear_target {
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
        } else {
            wgpu::LoadOp::Load
        };
        if let Some(msaa) = &self.egui_msaa_targets {
            {
                let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("egui_msaa_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &msaa.msaa_view,
                        resolve_target: Some(&msaa.resolve_view),
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Discard,
                        },
                        depth_slice: None,
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                self.egui_renderer.render(
                    &mut pass.forget_lifetime(),
                    egui_primitives,
                    screen_desc,
                );
            }
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("egui_blit_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: target_load,
                            store: wgpu::StoreOp::Store,
                        },
                        depth_slice: None,
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.egui_blit_pipeline);
                pass.set_bind_group(0, &msaa.resolve_bind_group, &[]);
                pass.draw(0..3, 0..1);
            }
        } else {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("egui_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: target_load,
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.egui_renderer.render(
                &mut pass.forget_lifetime(),
                egui_primitives,
                screen_desc,
            );
        }
    }
}

fn create_egui_msaa_targets(
    device: &wgpu::Device,
    blit_bgl: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
    samples: u32,
) -> EguiMsaaTargets {
    let w = width.max(1);
    let h = height.max(1);
    let msaa_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("egui_msaa_tex"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let msaa_view = msaa_tex.create_view(&wgpu::TextureViewDescriptor::default());

    let resolve_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("egui_resolve_tex"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let resolve_view = resolve_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let resolve_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("egui_resolve_bg"),
        layout: blit_bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&resolve_view),
        }],
    });
    EguiMsaaTargets {
        _msaa_tex: msaa_tex,
        msaa_view,
        _resolve_tex: resolve_tex,
        resolve_view,
        resolve_bind_group,
    }
}

pub fn compute_backdrop_uv_rect(
    origin: Option<(i32, i32, u32, u32, u64)>,
    win_pos: (i32, i32),
    win_size: (u32, u32),
) -> [f32; 4] {
    if let Some((bx, by, bw, bh, _)) = origin
        && bw > 0
        && bh > 0
    {
        [
            (win_pos.0 - bx) as f32 / bw as f32,
            (win_pos.1 - by) as f32 / bh as f32,
            win_size.0 as f32 / bw as f32,
            win_size.1 as f32 / bh as f32,
        ]
    } else {
        [0.0, 0.0, 1.0, 1.0]
    }
}

/// Scales down the WGSL background wash when native macOS Liquid Glass (`NSGlassEffectView`)
/// renders underneath the transparent Metal surface, preserving refraction clarity without
/// sacrificing glyph contrast.
pub fn effective_glass_fill_opacity(
    effective_opacity: f32,
    native_liquid_glass: bool,
    is_light_theme: bool,
) -> f32 {
    if !native_liquid_glass {
        return effective_opacity;
    }
    if is_light_theme {
        (effective_opacity * 0.48).clamp(0.18, 0.48)
    } else {
        (effective_opacity * 0.34).clamp(0.10, 0.36)
    }
}

/// Slightly reduces explicit ANSI cell background fill alpha under native macOS Liquid Glass so
/// TUI panels keep crisp contrast while showing native depth behind them.
pub fn effective_cell_bg_alpha(native_liquid_glass: bool) -> f32 {
    if native_liquid_glass { 0.78 } else { 0.92 }
}

/// Resolves `(native_liquid_glass, blur_refraction_active)` gated strictly to the active display
/// server so shared `config.toml` values never activate X11 blur on Wayland/macOS or macOS glass
/// on Linux.
pub fn resolve_glass_pipeline_modes(
    display_server: crate::system::x11_wayland::DisplayServer,
    cfg: &Config,
    is_snapped_or_tiled: bool,
) -> (bool, bool) {
    let native_liquid_glass = display_server == crate::system::x11_wayland::DisplayServer::MacOs
        && cfg.effective_macos_liquid_glass(is_snapped_or_tiled);
    let blur_refraction_active = display_server == crate::system::x11_wayland::DisplayServer::X11
        && !native_liquid_glass
        && cfg.effective_blur_refraction(is_snapped_or_tiled);
    (native_liquid_glass, blur_refraction_active)
}

#[allow(clippy::too_many_arguments)]
fn build_pane_quads(
    pane_id: PaneId,
    pane: &mut Pane,
    rect: RectPx,
    cfg: &Config,
    metrics: &CellMetrics,
    scale_factor: f32,
    dt: f32,
    time_secs: f32,
    is_focused_pane: bool,
    native_liquid_glass: bool,
    hovered_link: Option<&DetectedLink>,
    search_for_pane: Option<(&[SearchMatch], usize)>,
    text_engine: &mut TextEngine,
    bg_quads: &mut Vec<QuadInstance>,
    glyph_quads: &mut Vec<QuadInstance>,
    overlay_quads: &mut Vec<QuadInstance>,
    image_draws: &mut Vec<(RectPx, (PaneId, u32), QuadInstance)>,
) {
    let content = pane.term.renderable_content();
    let display_offset = content.display_offset;
    let selection = content.selection;
    let colors = content.colors;
    let cursor = content.cursor;
    let total_screen_lines = pane.term.screen_lines();
    let cols = pane.term.columns();
    let cell_w = metrics.cell_w;
    let cell_h = metrics.cell_h;
    let (origin_x, origin_y) = if pane.has_frosty_view() {
        crate::system::frosty_fetch::frosty_pane_grid_origin(
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            cols,
            total_screen_lines,
            cell_w,
            cell_h,
        )
    } else {
        (rect.x.round(), rect.y.round())
    };

    // Collect viewport cells indexed by [row][col]
    #[derive(Clone)]
    struct VisCell {
        c: char,
        fg: [f32; 4],
        bg: Option<[f32; 4]>,
        bold: bool,
        italic: bool,
        underline: bool,
        strikeout: bool,
    }

    let mut rows: Vec<Vec<VisCell>> = vec![
        vec![
            VisCell {
                c: ' ',
                fg: rgb_to_vec4(cfg.fg_color, 1.0),
                bg: None,
                bold: false,
                italic: false,
                underline: false,
                strikeout: false,
            };
            cols
        ];
        total_screen_lines
    ];

    let sel_bg = rgb_to_vec4(cfg.accent_color, 0.34);

    for indexed in content.display_iter {
        let Some(vp) = alacritty_terminal::term::point_to_viewport(display_offset, indexed.point)
        else {
            continue;
        };
        if vp.line >= total_screen_lines || vp.column.0 >= cols {
            continue;
        }
        let cell = indexed.cell;
        let is_selected = selection.is_some_and(|sel| sel.contains(indexed.point));

        let mut fg_rgb = resolve_term_color(cell.fg, colors, cfg, true);
        let mut bg_opt = match cell.bg {
            TermColor::Named(NamedColor::Background) => None,
            other => Some(resolve_term_color(other, colors, cfg, false)),
        };

        if cell.flags.contains(Flags::INVERSE) {
            let new_fg = bg_opt.unwrap_or(cfg.bg_color);
            let new_bg = fg_rgb;
            fg_rgb = new_fg;
            bg_opt = Some(new_bg);
        } else if cfg.is_light_theme() && bg_opt.is_none() && !is_selected {
            fg_rgb = ensure_readable_on_light(fg_rgb, cfg.bg_color, cfg.fg_color);
        }

        let mut fg_alpha = 1.0;
        if cell.flags.contains(Flags::DIM) {
            fg_alpha = 0.62;
        }
        if cell.flags.contains(Flags::HIDDEN) {
            fg_alpha = 0.0;
        }

        let cell_bg_alpha = effective_cell_bg_alpha(native_liquid_glass);
        let final_bg = if is_selected {
            Some(sel_bg)
        } else {
            bg_opt.map(|c| rgb_to_vec4(c, cell_bg_alpha))
        };

        let ch = if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            ' '
        } else {
            cell.c
        };

        rows[vp.line][vp.column.0] = VisCell {
            c: ch,
            fg: rgb_to_vec4(fg_rgb, fg_alpha),
            bg: final_bg,
            bold: cell.flags.contains(Flags::BOLD),
            italic: cell.flags.contains(Flags::ITALIC),
            underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
            strikeout: cell.flags.contains(Flags::STRIKEOUT),
        };
    }

    // 1) Cell backgrounds, underlines, strikethroughs, and contiguous shaped text runs
    let danger_rgb = if cfg.is_light_theme() {
        ensure_readable_on_light(cfg.palette[1], cfg.bg_color, cfg.palette[1])
    } else {
        cfg.palette[1]
    };
    let danger_tick = rgb_to_vec4(danger_rgb, 0.90);
    let tick_w = (2.5 * scale_factor).max(2.0);
    let match_bg = rgb_to_vec4(cfg.accent_color, 0.28);
    let current_match_bg = rgb_to_vec4(cfg.accent_color, 0.56);

    for (row_idx, row) in rows.iter().enumerate() {
        let y = origin_y + row_idx as f32 * cell_h;
        let grid_line = row_idx as i32 - display_offset as i32;

        // Background rects (coalesced horizontally)
        let mut col = 0;
        while col < row.len() {
            if let Some(bg) = row[col].bg {
                let start_col = col;
                while col + 1 < row.len() && row[col + 1].bg == Some(bg) {
                    col += 1;
                }
                let span = (col - start_col + 1) as f32;
                bg_quads.push(QuadInstance::solid(
                    origin_x + start_col as f32 * cell_w,
                    y,
                    span * cell_w,
                    cell_h,
                    bg,
                ));
            }
            col += 1;
        }

        // In-terminal search match highlight quads
        if let Some((matches, current_idx)) = search_for_pane {
            for (m_idx, m) in matches.iter().enumerate() {
                if m.grid_line == grid_line {
                    let span = (m.end_col_inclusive.saturating_sub(m.start_col) + 1) as f32;
                    let fill = if m_idx == current_idx {
                        current_match_bg
                    } else {
                        match_bg
                    };
                    bg_quads.push(QuadInstance::solid(
                        origin_x + m.start_col as f32 * cell_w,
                        y,
                        span * cell_w,
                        cell_h,
                        fill,
                    ));
                }
            }
        }

        // OSC-133 failed command gutter indicator tick along left edge
        if pane
            .prompt_marks
            .iter()
            .any(|m| m.grid_line == grid_line && m.exit_code.is_some_and(|c| c != 0))
        {
            overlay_quads.push(QuadInstance::solid(
                origin_x,
                y + 2.0,
                tick_w,
                (cell_h - 4.0).max(2.0),
                danger_tick,
            ));
        }

        // Hovered clickable link underline
        if let Some(link) = hovered_link
            && link.row_viewport == row_idx
        {
            let sx = origin_x + link.start_col as f32 * cell_w;
            let sw = (link.end_col_inclusive.saturating_sub(link.start_col) + 1) as f32 * cell_w;
            let link_c = rgb_to_vec4(cfg.accent_color, 0.95);
            overlay_quads.push(QuadInstance::solid(
                sx,
                y + cell_h - (2.0 * scale_factor),
                sw,
                (1.5 * scale_factor).max(1.0),
                link_c,
            ));
        }

        // Text shaping in contiguous non-space style runs
        let mut c = 0;
        while c < row.len() {
            if row[c].c == ' ' && !row[c].underline && !row[c].strikeout {
                c += 1;
                continue;
            }
            let style_fg = row[c].fg;
            let style_bold = row[c].bold;
            let style_italic = row[c].italic;
            let style_ul = row[c].underline;
            let style_strike = row[c].strikeout;

            let mut run_text = String::new();
            let mut run_cols = Vec::new();
            while c < row.len()
                && row[c].fg == style_fg
                && row[c].bold == style_bold
                && row[c].italic == style_italic
                && row[c].underline == style_ul
                && row[c].strikeout == style_strike
            {
                if row[c].c == ' ' {
                    // Break on spaces unless followed immediately by non-space in same style (keep shaping small & snappy)
                    let next_non_space = c + 1 < row.len() && row[c + 1].c != ' ';
                    if !next_non_space && !style_ul && !style_strike {
                        break;
                    }
                }
                if try_emit_box_or_block_quads(
                    row[c].c,
                    (origin_x + c as f32 * cell_w).round(),
                    y.round(),
                    cell_w,
                    cell_h,
                    style_fg,
                    bg_quads,
                ) {
                    run_text.push(' ');
                } else {
                    run_text.push(row[c].c);
                }
                run_cols.push(c);
                c += 1;
            }

            if !run_cols.is_empty() {
                if style_ul {
                    let sx = origin_x + run_cols[0] as f32 * cell_w;
                    let sw = run_cols.len() as f32 * cell_w;
                    overlay_quads.push(QuadInstance::solid(
                        sx,
                        y + cell_h - (2.0 * scale_factor),
                        sw,
                        (1.2 * scale_factor).max(1.0),
                        style_fg,
                    ));
                }
                if style_strike {
                    let sx = origin_x + run_cols[0] as f32 * cell_w;
                    let sw = run_cols.len() as f32 * cell_w;
                    overlay_quads.push(QuadInstance::solid(
                        sx,
                        y + cell_h * 0.5,
                        sw,
                        (1.2 * scale_factor).max(1.0),
                        style_fg,
                    ));
                }

                if run_text.chars().any(|ch| ch != ' ') {
                    let glyphs = text_engine.shape_run(
                        &run_text,
                        &run_cols,
                        cfg,
                        metrics,
                        style_bold,
                        style_italic,
                        origin_x,
                        y,
                    );
                    for (gx, gy, entry) in glyphs {
                        glyph_quads.push(QuadInstance::glyph(
                            gx,
                            gy,
                            entry.width as f32,
                            entry.height as f32,
                            entry.uv,
                            style_fg,
                            entry.is_color,
                        ));
                    }
                }
            }
        }
    }

    // 2) Inline Kitty & Sixel graphics placements in visible viewport
    for p in &pane.graphics.placements {
        let vp_row = p.anchor_line + display_offset as i32;
        if vp_row + (p.rows as i32) < 0 || vp_row >= total_screen_lines as i32 {
            continue;
        }
        let px_x = origin_x + p.anchor_col as f32 * cell_w;
        let px_y = origin_y + vp_row as f32 * cell_h;
        image_draws.push((
            rect,
            (pane_id, p.image_id),
            QuadInstance::image(px_x, px_y, p.pixel_w as f32, p.pixel_h as f32),
        ));
    }

    // 3) Inline "/" command buffer preview at cursor when typing a slash command
    if let Some(slash_buf) = &pane.slash_buf
        && !slash_buf.is_empty()
        && let Some(vp) = alacritty_terminal::term::point_to_viewport(display_offset, cursor.point)
    {
        let sx = origin_x + vp.column.0 as f32 * cell_w;
        let sy = origin_y + vp.line as f32 * cell_h;
        let box_w = (slash_buf.chars().count() as f32) * cell_w;
        overlay_quads.push(QuadInstance::solid(
            sx,
            sy,
            box_w,
            cell_h,
            rgb_to_vec4(cfg.accent_color, 0.22),
        ));
        let cols_vec: Vec<usize> = (0..slash_buf.chars().count()).collect();
        let glyphs = text_engine.shape_run(
            slash_buf,
            &cols_vec,
            cfg,
            metrics,
            true,
            false,
            sx,
            sy,
        );
        let text_col = rgb_to_vec4(
            if cfg.is_light_theme() {
                ensure_readable_on_light(cfg.accent_color, cfg.bg_color, cfg.fg_color)
            } else {
                cfg.accent_color
            },
            1.0,
        );
        for (gx, gy, entry) in glyphs {
            overlay_quads.push(QuadInstance::glyph(
                gx,
                gy,
                entry.width as f32,
                entry.height as f32,
                entry.uv,
                text_col,
                entry.is_color,
            ));
        }
    }

    // 4) Smooth animated/interpolated caret
    if cursor.shape != CursorShape::Hidden
        && let Some(vp) = alacritty_terminal::term::point_to_viewport(display_offset, cursor.point)
    {
        let slash_offset_cols = pane
            .slash_buf
            .as_ref()
            .map(|s| s.chars().count())
            .unwrap_or(0);
        let target_x = origin_x + (vp.column.0 + slash_offset_cols) as f32 * cell_w;
        let target_y = origin_y + vp.line as f32 * cell_h;

        if !pane.caret_initialized || !cfg.smooth_caret {
            pane.caret_visual_x = target_x;
            pane.caret_visual_y = target_y;
            pane.caret_initialized = true;
        } else {
            let dx = target_x - pane.caret_visual_x;
            let dy = target_y - pane.caret_visual_y;
            if dx.abs() > 0.25 || dy.abs() > 0.25 {
                pane.last_caret_move = std::time::Instant::now();
            }
            let alpha = 1.0 - (-cfg.caret_speed * dt.clamp(0.001, 0.05)).exp();
            pane.caret_visual_x += dx * alpha;
            pane.caret_visual_y += dy * alpha;
            if (target_x - pane.caret_visual_x).abs() < 0.3 {
                pane.caret_visual_x = target_x;
            }
            if (target_y - pane.caret_visual_y).abs() < 0.3 {
                pane.caret_visual_y = target_y;
            }
        }

        let mut caret_alpha = if is_focused_pane { 0.92 } else { 0.42 };
        if is_focused_pane && cfg.caret_blink {
            let recently_moved = pane.last_caret_move.elapsed().as_secs_f32() < 0.55;
            if !recently_moved {
                let blink = (time_secs * 3.1).sin() * 0.5 + 0.5;
                caret_alpha *= 0.25 + 0.75 * blink;
            }
        }

        let caret_col = rgb_to_vec4(cfg.accent_color, caret_alpha);
        match cfg.caret_shape {
            CaretShape::Block => {
                if is_focused_pane {
                    overlay_quads.push(QuadInstance::solid(
                        pane.caret_visual_x,
                        pane.caret_visual_y,
                        cell_w,
                        cell_h,
                        rgb_to_vec4(cfg.accent_color, caret_alpha * 0.45),
                    ));
                }
                // Hollow crisp frame for readability
                let t = (1.5 * scale_factor).max(1.0);
                overlay_quads.push(QuadInstance::solid(
                    pane.caret_visual_x,
                    pane.caret_visual_y,
                    cell_w,
                    t,
                    caret_col,
                ));
                overlay_quads.push(QuadInstance::solid(
                    pane.caret_visual_x,
                    pane.caret_visual_y + cell_h - t,
                    cell_w,
                    t,
                    caret_col,
                ));
                overlay_quads.push(QuadInstance::solid(
                    pane.caret_visual_x,
                    pane.caret_visual_y,
                    t,
                    cell_h,
                    caret_col,
                ));
                overlay_quads.push(QuadInstance::solid(
                    pane.caret_visual_x + cell_w - t,
                    pane.caret_visual_y,
                    t,
                    cell_h,
                    caret_col,
                ));
            }
            CaretShape::Bar => {
                let bar_w = (2.4 * scale_factor).max(2.0);
                overlay_quads.push(QuadInstance::solid(
                    pane.caret_visual_x,
                    pane.caret_visual_y + 1.0,
                    bar_w,
                    cell_h - 2.0,
                    caret_col,
                ));
            }
            CaretShape::Underline => {
                let ul_h = (2.6 * scale_factor).max(2.0);
                overlay_quads.push(QuadInstance::solid(
                    pane.caret_visual_x,
                    pane.caret_visual_y + cell_h - ul_h,
                    cell_w,
                    ul_h,
                    caret_col,
                ));
            }
        }
    }
}

pub fn pane_cursor_viewport_pos(
    pane: &Pane,
    rect: RectPx,
    metrics: &CellMetrics,
    scale_factor: f32,
) -> (f32, f32) {
    let cur = pane.term.grid().cursor.point;
    let display_offset = pane.term.grid().display_offset();
    if let Some(vp) = alacritty_terminal::term::point_to_viewport(display_offset, cur) {
        let px_x = rect.x + vp.column.0 as f32 * metrics.cell_w;
        let px_y = rect.y + (vp.line + 1) as f32 * metrics.cell_h;
        (px_x / scale_factor, px_y / scale_factor)
    } else {
        (rect.x / scale_factor, (rect.y + metrics.cell_h) / scale_factor)
    }
}

pub fn viewport_point_from_pixels(
    pane: &Pane,
    rect: RectPx,
    metrics: &CellMetrics,
    px_x: f32,
    px_y: f32,
) -> Option<(usize, usize)> {
    if !rect.contains(px_x, px_y) {
        return None;
    }
    let col = ((px_x - rect.x) / metrics.cell_w).floor().max(0.0) as usize;
    let row = ((px_y - rect.y) / metrics.cell_h).floor().max(0.0) as usize;
    Some((
        col.min(pane.cols.saturating_sub(1)),
        row.min(pane.lines.saturating_sub(1)),
    ))
}

pub fn extract_viewport_line_and_osc8(
    pane: &Pane,
    row_viewport: usize,
    col: usize,
) -> (Vec<char>, Option<(String, usize, usize)>) {
    extract_grid_line_and_osc8(pane.term.grid(), pane.cols, row_viewport, col)
}

fn extract_grid_line_and_osc8(
    grid: &alacritty_terminal::grid::Grid<alacritty_terminal::term::cell::Cell>,
    cols: usize,
    row_viewport: usize,
    col: usize,
) -> (Vec<char>, Option<(String, usize, usize)>) {
    let display_offset = grid.display_offset();
    let p: Point = alacritty_terminal::term::viewport_to_point(
        display_offset,
        Point::new(row_viewport, Column(col)),
    );
    let line = &grid[Line(p.line.0)];
    let mut chars = Vec::with_capacity(cols);
    for c in 0..cols {
        chars.push(line[Column(c)].c);
    }
    let max_col = cols.saturating_sub(1);
    let hover_col = col.min(max_col);
    let osc8 = if cols > 0
        && let Some(link) = line[Column(hover_col)].hyperlink()
    {
        let uri = link.uri().to_string();
        let mut start = hover_col;
        while start > 0
            && line[Column(start - 1)]
                .hyperlink()
                .is_some_and(|h| h.uri() == uri)
        {
            start -= 1;
        }
        let mut end = hover_col;
        while end < max_col
            && line[Column(end + 1)]
                .hyperlink()
                .is_some_and(|h| h.uri() == uri)
        {
            end += 1;
        }
        Some((uri, start, end))
    } else {
        None
    };
    (chars, osc8)
}

fn clamp_scissor_rect(
    rect: RectPx,
    surf_w: u32,
    surf_h: u32,
) -> Option<(u32, u32, u32, u32)> {
    if surf_w == 0 || surf_h == 0 {
        return None;
    }
    let x0 = rect.x.floor().clamp(0.0, surf_w as f32) as u32;
    let y0 = rect.y.floor().clamp(0.0, surf_h as f32) as u32;
    let x1 = (rect.x + rect.w).ceil().clamp(0.0, surf_w as f32) as u32;
    let y1 = (rect.y + rect.h).ceil().clamp(0.0, surf_h as f32) as u32;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some((x0, y0, x1 - x0, y1 - y0))
}

fn create_cached_gpu_image(
    gpu: &GpuContext,
    label: &str,
    width_px: u32,
    height_px: u32,
    rgba: &[u8],
    revision: u64,
) -> CachedGpuImage {
    let w = width_px.max(1);
    let h = height_px.max(1);
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 4),
            rows_per_image: Some(h),
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout: &gpu.tex_bind_group_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Sampler(&gpu.image_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&view),
            },
        ],
    });
    CachedGpuImage {
        revision,
        _texture: texture,
        bind_group: bg,
    }
}

#[allow(clippy::too_many_arguments)]
fn create_pill_scene_targets(
    device: &wgpu::Device,
    egui_blit_bgl: &wgpu::BindGroupLayout,
    pill_glass_bgl: &wgpu::BindGroupLayout,
    pill_glass_uniform_buf: &wgpu::Buffer,
    sampler: &wgpu::Sampler,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
) -> PillSceneTargets {
    let w = width.max(1);
    let h = height.max(1);
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("pill_scene_tex"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let blit_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("pill_scene_blit_bg"),
        layout: egui_blit_bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&view),
        }],
    });
    let pill_glass_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("pill_glass_bg"),
        layout: pill_glass_bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: pill_glass_uniform_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&view),
            },
        ],
    });
    PillSceneTargets {
        width: w,
        height: h,
        _tex: tex,
        view,
        blit_bind_group,
        pill_glass_bind_group,
    }
}

fn ensure_readable_on_light(fg: [u8; 3], bg: [u8; 3], fallback_fg: [u8; 3]) -> [u8; 3] {
    let fg_l = relative_luminance(fg);
    let bg_l = relative_luminance(bg);
    let (hi, lo) = if bg_l > fg_l { (bg_l, fg_l) } else { (fg_l, bg_l) };
    let contrast = (hi + 0.05) / (lo + 0.05);
    if contrast >= 2.4 || fg_l <= 0.45 {
        return fg;
    }
    let max_c = fg[0].max(fg[1]).max(fg[2]);
    let min_c = fg[0].min(fg[1]).min(fg[2]);
    if max_c.saturating_sub(min_c) < 28 {
        return fallback_fg;
    }
    [
        (fg[0] as f32 * 0.55) as u8,
        (fg[1] as f32 * 0.55) as u8,
        (fg[2] as f32 * 0.55) as u8,
    ]
}

fn rgb_to_vec4(rgb: [u8; 3], alpha: f32) -> [f32; 4] {
    [
        rgb[0] as f32 / 255.0,
        rgb[1] as f32 / 255.0,
        rgb[2] as f32 / 255.0,
        alpha,
    ]
}

fn resolve_term_color(
    color: TermColor,
    term_colors: &Colors,
    cfg: &Config,
    is_fg: bool,
) -> [u8; 3] {
    match color {
        TermColor::Spec(Rgb { r, g, b }) => [r, g, b],
        TermColor::Named(named) => {
            if let Some(Rgb { r, g, b }) = term_colors[named] {
                return [r, g, b];
            }
            match named {
                NamedColor::Foreground | NamedColor::BrightForeground => cfg.fg_color,
                NamedColor::Background => cfg.bg_color,
                NamedColor::Black => cfg.palette[0],
                NamedColor::Red => cfg.palette[1],
                NamedColor::Green => cfg.palette[2],
                NamedColor::Yellow => cfg.palette[3],
                NamedColor::Blue => cfg.palette[4],
                NamedColor::Magenta => cfg.palette[5],
                NamedColor::Cyan => cfg.palette[6],
                NamedColor::White => cfg.palette[7],
                NamedColor::BrightBlack => cfg.palette[8],
                NamedColor::BrightRed => cfg.palette[9],
                NamedColor::BrightGreen => cfg.palette[10],
                NamedColor::BrightYellow => cfg.palette[11],
                NamedColor::BrightBlue => cfg.palette[12],
                NamedColor::BrightMagenta => cfg.palette[13],
                NamedColor::BrightCyan => cfg.palette[14],
                NamedColor::BrightWhite => cfg.palette[15],
                NamedColor::Cursor => cfg.accent_color,
                _ => {
                    if is_fg {
                        cfg.fg_color
                    } else {
                        cfg.bg_color
                    }
                }
            }
        }
        TermColor::Indexed(idx) => {
            if let Some(Rgb { r, g, b }) = term_colors[idx as usize] {
                return [r, g, b];
            }
            if (idx as usize) < 16 {
                return cfg.palette[idx as usize];
            }
            xterm_256_color(idx)
        }
    }
}

fn xterm_256_color(idx: u8) -> [u8; 3] {
    if idx < 232 {
        let i = idx - 16;
        let r = i / 36;
        let g = (i % 36) / 6;
        let b = i % 6;
        let to_v = |c: u8| if c == 0 { 0 } else { 55 + c * 40 };
        [to_v(r), to_v(g), to_v(b)]
    } else {
        let v = 8 + (idx - 232) * 10;
        [v, v, v]
    }
}

/// Procedurally renders Unicode Block Elements (`U+2580..=U+259F`) and common Box Drawing
/// characters (`U+2500..=U+257F`) as exact cell-aligned solid quads so pixel art and dividers
/// join seamlessly with zero gaps.
fn try_emit_box_or_block_quads(
    ch: char,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    fg: [f32; 4],
    out: &mut Vec<QuadInstance>,
) -> bool {
    let cp = ch as u32;
    // 1) Block Elements (U+2580..=U+259F)
    if (0x2580..=0x259F).contains(&cp) {
        let half_w = (w * 0.5).round();
        let right_w = (w - half_w).max(1.0);
        let half_h = (h * 0.5).round();
        let bottom_h = (h - half_h).max(1.0);

        match ch {
            '▀' => out.push(QuadInstance::solid(x, y, w, half_h, fg)),
            '▁' | '▂' | '▃' | '▄' | '▅' | '▆' | '▇' => {
                let eighths = (cp - 0x2580) as f32;
                let bh = (h * (eighths / 8.0)).round().max(1.0);
                out.push(QuadInstance::solid(x, y + h - bh, w, bh, fg));
            }
            '█' => out.push(QuadInstance::solid(x, y, w, h, fg)),
            '▉' | '▊' | '▋' | '▌' | '▍' | '▎' | '▏' => {
                let eighths = (8 - (cp - 0x2588)) as f32;
                let bw = (w * (eighths / 8.0)).round().max(1.0);
                out.push(QuadInstance::solid(x, y, bw, h, fg));
            }
            '▐' => out.push(QuadInstance::solid(x + half_w, y, right_w, h, fg)),
            '░' => out.push(QuadInstance::solid(x, y, w, h, [fg[0], fg[1], fg[2], fg[3] * 0.25])),
            '▒' => out.push(QuadInstance::solid(x, y, w, h, [fg[0], fg[1], fg[2], fg[3] * 0.50])),
            '▓' => out.push(QuadInstance::solid(x, y, w, h, [fg[0], fg[1], fg[2], fg[3] * 0.75])),
            '▔' => {
                let th = (h / 8.0).round().max(1.0);
                out.push(QuadInstance::solid(x, y, w, th, fg));
            }
            '▕' => {
                let tw = (w / 8.0).round().max(1.0);
                out.push(QuadInstance::solid(x + w - tw, y, tw, h, fg));
            }
            '▖' | '▗' | '▘' | '▙' | '▚' | '▛' | '▜' | '▝' | '▞' | '▟' => {
                let (tl, tr, bl, br) = match ch {
                    '▖' => (false, false, true, false),
                    '▗' => (false, false, false, true),
                    '▘' => (true, false, false, false),
                    '▙' => (true, false, true, true),
                    '▚' => (true, false, false, true),
                    '▛' => (true, true, true, false),
                    '▜' => (true, true, false, true),
                    '▝' => (false, true, false, false),
                    '▞' => (false, true, true, false),
                    '▟' => (false, true, true, true),
                    _ => (false, false, false, false),
                };
                if tl {
                    out.push(QuadInstance::solid(x, y, half_w, half_h, fg));
                }
                if tr {
                    out.push(QuadInstance::solid(x + half_w, y, right_w, half_h, fg));
                }
                if bl {
                    out.push(QuadInstance::solid(x, y + half_h, half_w, bottom_h, fg));
                }
                if br {
                    out.push(QuadInstance::solid(x + half_w, y + half_h, right_w, bottom_h, fg));
                }
            }
            _ => return false,
        }
        return true;
    }

    // 2) Box Drawing (U+2500..=U+257F)
    if (0x2500..=0x257F).contains(&cp) {
        let light = (w * 0.12).round().max(1.0);
        let heavy = (light * 2.0).round().max(2.0);
        let cx = x + (w * 0.5).floor();
        let cy = y + (h * 0.5).floor();

        let h_bar = |x0: f32, bw: f32, thick: f32, out: &mut Vec<QuadInstance>| {
            let y0 = cy - (thick * 0.5).floor();
            out.push(QuadInstance::solid(x0, y0, bw, thick, fg));
        };
        let v_bar = |y0: f32, bh: f32, thick: f32, out: &mut Vec<QuadInstance>| {
            let x0 = cx - (thick * 0.5).floor();
            out.push(QuadInstance::solid(x0, y0, thick, bh, fg));
        };

        // Arm weights: 0=none, 1=light, 2=heavy, 3=double
        let (l, r, u, d) = match ch {
            '─' | '┈' | '┄' | '╌' => (1, 1, 0, 0),
            '━' | '┉' | '┅' | '╍' => (2, 2, 0, 0),
            '│' | '┆' | '┊' | '╎' => (0, 0, 1, 1),
            '┃' | '┇' | '┋' | '╏' => (0, 0, 2, 2),
            '┌' | '╭' => (0, 1, 0, 1),
            '┏' => (0, 2, 0, 2),
            '┐' | '╮' => (1, 0, 0, 1),
            '┓' => (2, 0, 0, 2),
            '└' | '╰' => (0, 1, 1, 0),
            '┗' => (0, 2, 2, 0),
            '┘' | '╯' => (1, 0, 1, 0),
            '┛' => (2, 0, 2, 0),
            '├' => (0, 1, 1, 1),
            '┣' => (0, 2, 2, 2),
            '┤' => (1, 0, 1, 1),
            '┫' => (2, 0, 2, 2),
            '┬' => (1, 1, 0, 1),
            '┳' => (2, 2, 0, 2),
            '┴' => (1, 1, 1, 0),
            '┻' => (2, 2, 2, 0),
            '┼' => (1, 1, 1, 1),
            '╋' => (2, 2, 2, 2),
            '╴' => (1, 0, 0, 0),
            '╵' => (0, 0, 1, 0),
            '╶' => (0, 1, 0, 0),
            '╷' => (0, 0, 0, 1),
            '╸' => (2, 0, 0, 0),
            '╹' => (0, 0, 2, 0),
            '╺' => (0, 2, 0, 0),
            '╻' => (0, 0, 0, 2),
            '═' => (3, 3, 0, 0),
            '║' => (0, 0, 3, 3),
            '╔' => (0, 3, 0, 3),
            '╗' => (3, 0, 0, 3),
            '╚' => (0, 3, 3, 0),
            '╝' => (3, 0, 3, 0),
            '╠' => (0, 3, 3, 3),
            '╣' => (3, 0, 3, 3),
            '╦' => (3, 3, 0, 3),
            '╩' => (3, 3, 3, 0),
            '╬' => (3, 3, 3, 3),
            _ => return false,
        };

        let gap = (light * 2.0).max(2.0);
        let draw_h_arm = |start_x: f32, width: f32, kind: u8, out: &mut Vec<QuadInstance>| match kind {
            1 => h_bar(start_x, width, light, out),
            2 => h_bar(start_x, width, heavy, out),
            3 => {
                out.push(QuadInstance::solid(start_x, cy - gap, width, light, fg));
                out.push(QuadInstance::solid(start_x, cy + gap - light, width, light, fg));
            }
            _ => {}
        };
        let draw_v_arm = |start_y: f32, height: f32, kind: u8, out: &mut Vec<QuadInstance>| match kind {
            1 => v_bar(start_y, height, light, out),
            2 => v_bar(start_y, height, heavy, out),
            3 => {
                out.push(QuadInstance::solid(cx - gap, start_y, light, height, fg));
                out.push(QuadInstance::solid(cx + gap - light, start_y, light, height, fg));
            }
            _ => {}
        };

        let mid_overlap = if l == 2 || r == 2 || u == 2 || d == 2 {
            (heavy * 0.5).ceil()
        } else {
            (light * 0.5).ceil()
        };

        if l > 0 {
            draw_h_arm(x, (cx - x + mid_overlap).min(w), l, out);
        }
        if r > 0 {
            let sx = (cx - mid_overlap).max(x);
            draw_h_arm(sx, (x + w - sx).max(1.0), r, out);
        }
        if u > 0 {
            draw_v_arm(y, (cy - y + mid_overlap).min(h), u, out);
        }
        if d > 0 {
            let sy = (cy - mid_overlap).max(y);
            draw_v_arm(sy, (y + h - sy).max(1.0), d, out);
        }

        return true;
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_block_and_box_quads_cover_cells() {
        let mut quads = Vec::new();
        let fg = [1.0, 1.0, 1.0, 1.0];
        assert!(try_emit_box_or_block_quads('█', 10.0, 20.0, 9.0, 18.0, fg, &mut quads));
        assert_eq!(quads.len(), 1);
        assert_eq!(quads[0].rect, [10.0, 20.0, 9.0, 18.0]);

        quads.clear();
        assert!(try_emit_box_or_block_quads('─', 0.0, 0.0, 9.0, 18.0, fg, &mut quads));
        assert!(!quads.is_empty());

        assert!(!try_emit_box_or_block_quads('A', 0.0, 0.0, 9.0, 18.0, fg, &mut quads));
    }

    #[test]
    fn light_theme_contrast_guard_darkens_white_text() {
        let bg = [253, 246, 227];
        let fallback = [88, 110, 117];
        assert_eq!(ensure_readable_on_light([255, 255, 255], bg, fallback), fallback);
        // Readable blue stays untouched
        assert_eq!(ensure_readable_on_light([38, 139, 210], bg, fallback), [38, 139, 210]);
    }

    #[test]
    fn glass_uniforms_matches_wgsl_16_byte_alignment() {
        assert_eq!(std::mem::size_of::<GlassUniforms>(), 128);
        assert_eq!(std::mem::size_of::<GlassUniforms>() % 16, 0);
        assert_eq!(std::mem::size_of::<PillGlassUniforms>(), 96);
        assert_eq!(std::mem::size_of::<PillGlassUniforms>() % 16, 0);
    }

    #[test]
    fn backdrop_uv_rect_maps_window_within_monitor() {
        let uv = compute_backdrop_uv_rect(Some((0, 0, 1920, 1080, 1)), (480, 270), (960, 540));
        assert!((uv[0] - 0.25).abs() < 1e-5);
        assert!((uv[1] - 0.25).abs() < 1e-5);
        assert!((uv[2] - 0.5).abs() < 1e-5);
        assert!((uv[3] - 0.5).abs() < 1e-5);
        assert_eq!(compute_backdrop_uv_rect(None, (10, 20), (800, 600)), [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn native_liquid_glass_lowers_bg_fill_without_changing_standard_opacity() {
        assert!((effective_glass_fill_opacity(0.78, false, false) - 0.78).abs() < f32::EPSILON);
        assert!((effective_cell_bg_alpha(false) - 0.92).abs() < f32::EPSILON);

        let dark_alpha = effective_glass_fill_opacity(0.78, true, false);
        let light_alpha = effective_glass_fill_opacity(0.78, true, true);
        assert!((0.10..0.38).contains(&dark_alpha));
        assert!(light_alpha < 0.50 && light_alpha > dark_alpha);
        assert!(effective_cell_bg_alpha(true) < 0.92);
    }

    #[test]
    fn osc8_hyperlink_scans_full_contiguous_span() {
        use alacritty_terminal::Term;
        use alacritty_terminal::event::VoidListener;
        use alacritty_terminal::term::Config as TermConfig;
        use alacritty_terminal::vte::ansi::Processor;

        let dims = crate::terminal::TermDimensions { cols: 40, lines: 10 };
        let mut term = Term::new(TermConfig::default(), &dims, VoidListener);
        let mut proc: Processor = Processor::new();
        proc.advance(
            &mut term,
            b"Click \x1b]8;;https://example.com\x1b\\here today\x1b]8;;\x1b\\ ok",
        );

        let (chars, span) = extract_grid_line_and_osc8(term.grid(), 40, 0, 8);
        assert_eq!(chars[6..16].iter().collect::<String>(), "here today");
        assert_eq!(
            span,
            Some(("https://example.com".to_string(), 6, 15))
        );
        // Hovering outside the hyperlink yields None
        let (_, outside) = extract_grid_line_and_osc8(term.grid(), 40, 0, 2);
        assert_eq!(outside, None);
    }

    #[test]
    fn clamp_scissor_rect_clips_inline_images_within_pane_and_surface() {
        // Split pane inside 1200x800 surface
        let pane_rect = RectPx {
            x: 610.2,
            y: 48.6,
            w: 580.4,
            h: 740.0,
        };
        let (sx, sy, sw, sh) = clamp_scissor_rect(pane_rect, 1200, 800).expect("valid rect");
        assert_eq!(sx, 610);
        assert_eq!(sy, 48);
        assert_eq!(sx + sw, 1191);
        assert_eq!(sy + sh, 789);
        assert!(sx + sw <= 1200 && sy + sh <= 800);

        // Rect extending past surface right/bottom clamps strictly to surface bounds
        let overflow = RectPx {
            x: 900.0,
            y: 700.0,
            w: 500.0,
            h: 300.0,
        };
        assert_eq!(
            clamp_scissor_rect(overflow, 1200, 800),
            Some((900, 700, 300, 100))
        );

        // Off-surface / zero-area rect yields None
        let offscreen = RectPx {
            x: 1300.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
        };
        assert_eq!(clamp_scissor_rect(offscreen, 1200, 800), None);
    }

    #[test]
    fn glass_pipeline_modes_respect_display_server_gating() {
        use crate::system::x11_wayland::DisplayServer;

        let cfg = Config {
            bg_blur_refraction: true,
            macos_liquid_glass: true,
            ..Default::default()
        };

        assert_eq!(
            resolve_glass_pipeline_modes(DisplayServer::X11, &cfg, false),
            (false, true)
        );
        assert_eq!(
            resolve_glass_pipeline_modes(DisplayServer::Wayland, &cfg, false),
            (false, false)
        );
        assert_eq!(
            resolve_glass_pipeline_modes(DisplayServer::MacOs, &cfg, false),
            (true, false)
        );
        assert_eq!(
            resolve_glass_pipeline_modes(DisplayServer::Other, &cfg, false),
            (false, false)
        );
        // Snapped window disables both when opaque_when_snapped is true
        assert_eq!(
            resolve_glass_pipeline_modes(DisplayServer::X11, &cfg, true),
            (false, false)
        );
        assert_eq!(
            resolve_glass_pipeline_modes(DisplayServer::MacOs, &cfg, true),
            (false, false)
        );
    }
}

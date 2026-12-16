// Ported from KiCad: none (Leadframe's wgpu renderer; KiCad's OpenGL GAL plays this part); the least line width from common/gal/graphics_abstraction_layer.cpp (GAL::SetMinLineWidth) and common/gal/shaders/kicad_vert.glsl (u_minLinePixelWidth) @ 2608f6001b
// Deliberate differences: strokes are widened to a pixel from each vertex's offset to its centre line, without the GAL's rounding of line widths to whole pixels.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drawing a scene with wgpu: WebGPU where there is one, WebGL2 in browsers without it, and
//! the native APIs elsewhere.
//!
//! Each drawing layer is one draw call in the scene's order, back to front, in its theme
//! colour. Like KiCad's GAL, each layer has its own depth, and the depth test lets a layer's
//! first triangle at a pixel win, so overlapping items on one layer don't darken where they
//! overlap; later layers sit nearer and blend over earlier ones.
//!
//! Net names show only when zoomed in. Their meshes come with their indices ordered by each
//! item's `ViewGetLOD` scale, so a frame draws the prefix of items whose scale is below the
//! view's (`VIEW::IsShownAtScale`), and skips the draw call when none is. The view's scale
//! is [`Camera::view_scale`], for a window and for a picture alike.
//!
//! Strokes are at least a pixel wide, as KiCad's GAL draws them: each vertex comes with its
//! offset from its stroke's centre line (zero for a fill), in a second vertex buffer, and the
//! vertex shader pushes a vertex nearer than half a pixel out to half a pixel.
//!
//! Reference images draw on their bitmap layers as textured quads, with a pipeline of their
//! own that WebGL2 can run: an RGBA8 texture per image, sampled nearest as KiCad's OpenGL GAL
//! does, with no mipmaps, uploaded once per image stamp.

use std::collections::{HashMap, HashSet};

use bytemuck::{Pod, Zeroable};

use lf_board::PcbLayerId;

use crate::camera::Camera;
use crate::colors::{Color, ColorTheme};
use crate::emphasis::{Class, Emphasis, Resolved, emphasis_color, selected_color};
use crate::layers::{LayerMask, RenderLayer, draw_order};
use crate::mesh_split;
use crate::scene::{LodRuns, Scene, SceneImage};
use crate::view_options::{ViewOptions, ZoneDisplay, fill_borders, layer_color};

/// The maximum error a selected group's name is cut to.
const GROUP_TEXT_ERROR: i32 = 5_000;

/// A mesh on the GPU: a scene layer's, the fill outlines drawn in its place, the triangles of
/// its emphasised items, or the selected groups' boxes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum GpuKey {
    Layer(RenderLayer),
    /// The outlines of a zone layer's fills, for [`ZoneDisplay::Outline`].
    Borders(RenderLayer),
    Emphasis(RenderLayer, Class),
    GroupBoxes,
}

/// What a draw draws.
#[derive(Debug, Clone, Copy, PartialEq)]
enum What {
    /// The reference images on a bitmap layer.
    Images(RenderLayer),
    Mesh(GpuKey),
}

/// One draw call (or a layer's images), in a colour, at its layer's depth.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Draw {
    /// The layer it belongs to, counting from the back: its depth.
    group: u32,
    color: Color,
    what: What,
}

/// A frame's draws, back to front, and how many layers (depths) they span.
struct Draws {
    list: Vec<Draw>,
    groups: u32,
}

/// What the emphasised items' meshes were built for.
#[derive(Debug, Clone, PartialEq)]
struct EmphasisState {
    emphasis: Emphasis,
    zones: ZoneDisplay,
    /// Every scene layer's stamp.
    stamps: Vec<(RenderLayer, u64)>,
}

/// How a part of a layer draws: its mesh, or the outlines of its fill triangles.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Form {
    Plain,
    Borders,
}

/// The scene layers drawn at `layer`'s place in the order, for the zone display mode:
/// `draw( const ZONE* )` strokes a zone's outline on the board layer, or on the zone layer
/// when the fills are hidden (`zoneOutlineOnly`), and always for a rule area; teardrops are
/// always filled.
fn layer_parts(layer: RenderLayer, zones: ZoneDisplay) -> Vec<(RenderLayer, Form)> {
    match layer {
        RenderLayer::Board(l) => {
            let mut parts = vec![(layer, Form::Plain)];
            if zones != ZoneDisplay::Hidden {
                parts.push((RenderLayer::ZoneOutline(l), Form::Plain));
            }
            parts
        }
        RenderLayer::Zone(l) => {
            let mut parts = match zones {
                ZoneDisplay::Filled => vec![(layer, Form::Plain)],
                ZoneDisplay::Outline => vec![(layer, Form::Borders)],
                ZoneDisplay::Hidden => Vec::new(),
            };
            parts.push((RenderLayer::TeardropFill(l), Form::Plain));
            parts.push((RenderLayer::RuleAreaOutline(l), Form::Plain));
            if zones == ZoneDisplay::Hidden {
                parts.push((RenderLayer::ZoneOutline(l), Form::Plain));
            }
            parts
        }
        _ => vec![(layer, Form::Plain)],
    }
}

/// How long `read_pixels` waits for the GPU before giving up.
#[cfg(not(target_arch = "wasm32"))]
const READBACK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// For tests: the next readback's wait counts as timed out.
#[cfg(any(test, feature = "fault-injection"))]
static TIME_OUT_NEXT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// For tests: the next `read_pixels` finds that the GPU wait timed out and returns `None`.
#[cfg(any(test, feature = "fault-injection"))]
#[doc(hidden)]
pub fn time_out_next_readback() {
    TIME_OUT_NEXT.store(true, std::sync::atomic::Ordering::SeqCst);
}
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Why the renderer couldn't start or draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderError {
    /// No GPU adapter is available.
    NoAdapter(String),
    /// The adapter refused a device.
    Device(String),
    /// The surface couldn't be made, or gave no frame.
    Surface(String),
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RenderError::NoAdapter(why) => write!(f, "no GPU adapter: {why}"),
            RenderError::Device(why) => write!(f, "no GPU device: {why}"),
            RenderError::Surface(why) => write!(f, "surface: {why}"),
        }
    }
}

impl std::error::Error for RenderError {}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ViewUniform {
    center: [f32; 2],
    scale: [f32; 2],
    /// Half a pixel in board units: strokes are widened to at least a pixel.
    half_px: f32,
    _pad: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LayerUniform {
    color: [f32; 4],
    depth: f32,
    _pad: [f32; 3],
}

/// A layer mesh on the GPU, and the scene stamp it was uploaded at. A mesh too big for one
/// buffer is several chunks, drawn in order.
struct GpuMesh {
    stamp: u64,
    chunks: Vec<GpuChunk>,
}

/// One vertex buffer and index buffer of a layer mesh.
struct GpuChunk {
    vertices: wgpu::Buffer,
    /// Each vertex's stroke offset, in a buffer of its own.
    offsets: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
    /// For a mesh with levels of detail: each level, lowest first, with the number of indices
    /// that draw once the view's scale is above it. Empty when every index always draws.
    lods: Vec<(f64, u32)>,
}

impl GpuChunk {
    /// How many of the chunk's indices draw at view scale `scale`.
    fn drawn(&self, scale: f64) -> u32 {
        drawn_count(&self.lods, self.count, scale)
    }
}

/// The indices that draw at view scale `scale`, for `count` indices whose levels of detail are
/// `lods` (see [`GpuChunk::lods`]): those of every level below the scale, as
/// `VIEW::IsShownAtScale` keeps an item when `lod < scale`.
fn drawn_count(lods: &[(f64, u32)], count: u32, scale: f64) -> u32 {
    if lods.is_empty() {
        return count;
    }
    match lods.partition_point(|(lod, _)| *lod < scale) {
        0 => 0,
        k => lods[k - 1].1,
    }
}

/// A reference image on the GPU: its texture's bind group and its quad.
struct GpuImage {
    layer: RenderLayer,
    group: wgpu::BindGroup,
    vertices: wgpu::Buffer,
}

/// An image quad's vertex: a board position, a texture coordinate and the image's opacity.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ImageVertex {
    position: [f32; 2],
    uv: [f32; 2],
    opacity: f32,
}

/// Where frames go: a window or canvas, or a texture.
enum Target {
    Surface {
        surface: wgpu::Surface<'static>,
        config: wgpu::SurfaceConfiguration,
    },
    Offscreen {
        texture: wgpu::Texture,
    },
}

/// Draws scenes to a surface or an offscreen texture.
pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    target: Target,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    samples: u32,
    pipeline: wgpu::RenderPipeline,
    view_buffer: wgpu::Buffer,
    view_group: wgpu::BindGroup,
    layer_layout: wgpu::BindGroupLayout,
    layer_buffer: wgpu::Buffer,
    layer_group: wgpu::BindGroup,
    layer_capacity: usize,
    layer_stride: u64,
    msaa: Option<wgpu::TextureView>,
    depth: wgpu::TextureView,
    meshes: HashMap<GpuKey, GpuMesh>,
    /// `draw_order` by active layer.
    orders: HashMap<PcbLayerId, Vec<RenderLayer>>,
    /// What the emphasised items' meshes were last built for.
    emphasis_state: Option<EmphasisState>,
    image_pipeline: wgpu::RenderPipeline,
    image_layout: wgpu::BindGroupLayout,
    image_sampler: wgpu::Sampler,
    /// The images uploaded, by their scene stamp.
    images: HashMap<u64, GpuImage>,
    /// How many images have been uploaded, for tests.
    image_uploads: u64,
    /// The colours layers draw in. Change it to restyle the board.
    pub theme: ColorTheme,
}

impl Renderer {
    /// A renderer for a window or a canvas, `size` pixels across. In a browser it uses WebGL2
    /// unless `webgpu` is true and the browser has WebGPU. (WebGPU stays opt-in until it has
    /// been checked on real desktop GPUs.) Natively `webgpu` makes no difference.
    pub async fn new(
        surface_target: impl Into<wgpu::SurfaceTarget<'static>>,
        size: (u32, u32),
        webgpu: bool,
    ) -> Result<Renderer, RenderError> {
        let instance = new_instance(webgpu).await;
        let surface = instance
            .create_surface(surface_target)
            .map_err(|e| RenderError::Surface(e.to_string()))?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .map_err(|e| RenderError::NoAdapter(e.to_string()))?;
        let (device, queue) = request_device(&adapter).await?;
        let caps = surface.get_capabilities(&adapter);
        // KiCad's colours are sRGB values blended as they are, so a plain format matches it.
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !is_srgb(*f))
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| RenderError::Surface("no surface formats".into()))?;
        let mut config = surface
            .get_default_config(&adapter, size.0.max(1), size.1.max(1))
            .ok_or_else(|| RenderError::Surface("the adapter can't draw to it".into()))?;
        config.format = format;
        config.view_formats = Vec::new();
        surface.configure(&device, &config);
        let samples = sample_count(&adapter, format);
        Ok(Renderer::with_target(
            device,
            queue,
            Target::Surface { surface, config },
            format,
            size,
            samples,
        ))
    }

    /// A renderer that draws into a texture `size` pixels across, for tests and snapshots. It
    /// asks for any adapter, then for the fallback (software) one.
    pub async fn new_offscreen(size: (u32, u32)) -> Result<Renderer, RenderError> {
        let instance = new_instance(false).await;
        // Any adapter first; a software one (such as Mesa's lavapipe) when there is no GPU.
        let adapter = match instance
            .request_adapter(&wgpu::RequestAdapterOptions::default())
            .await
        {
            Ok(adapter) => adapter,
            Err(first) => instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    force_fallback_adapter: true,
                    ..Default::default()
                })
                .await
                .map_err(|e| RenderError::NoAdapter(format!("{first}; fallback: {e}")))?,
        };
        let (device, queue) = request_device(&adapter).await?;
        let texture = offscreen_texture(&device, size);
        let samples = sample_count(&adapter, OFFSCREEN_FORMAT);
        Ok(Renderer::with_target(
            device,
            queue,
            Target::Offscreen { texture },
            OFFSCREEN_FORMAT,
            size,
            samples,
        ))
    }

    fn with_target(
        device: wgpu::Device,
        queue: wgpu::Queue,
        target: Target,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        samples: u32,
    ) -> Renderer {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("board"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });
        let uniform_layout = |dynamic: bool, stage: wgpu::ShaderStages| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: None,
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: stage,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: dynamic,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            })
        };
        let view_layout = uniform_layout(false, wgpu::ShaderStages::VERTEX);
        let layer_layout = uniform_layout(true, wgpu::ShaderStages::VERTEX_FRAGMENT);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("board"),
            bind_group_layouts: &[Some(&view_layout), Some(&layer_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("board"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: 8,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x2],
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: 8,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![1 => Float32x2],
                    }),
                ],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: samples,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let view_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("view"),
            size: std::mem::size_of::<ViewUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let view_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("view"),
            layout: &view_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: view_buffer.as_entire_binding(),
            }],
        });
        let align = u64::from(device.limits().min_uniform_buffer_offset_alignment);
        let layer_stride = (std::mem::size_of::<LayerUniform>() as u64).div_ceil(align) * align;
        let (layer_buffer, layer_group) = layer_uniforms(&device, &layer_layout, 1, layer_stride);
        let (msaa, depth) = frame_textures(&device, format, size, samples);
        let image_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("image"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let image_pipeline = image_pipeline(
            &device,
            &[&view_layout, &layer_layout, &image_layout],
            format,
            samples,
        );
        let image_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("image"),
            // `OPENGL_GAL`'s bitmap cache sets `GL_NEAREST` for both
            // (common/gal/opengl/opengl_gal.cpp, `GL_TEXTURE_MAG_FILTER` and `_MIN_FILTER`).
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        Renderer {
            device,
            queue,
            target,
            format,
            size,
            samples,
            pipeline,
            view_buffer,
            view_group,
            layer_layout,
            layer_buffer,
            layer_group,
            layer_capacity: 1,
            layer_stride,
            msaa,
            depth,
            meshes: HashMap::new(),
            orders: HashMap::new(),
            emphasis_state: None,
            image_pipeline,
            image_layout,
            image_sampler,
            images: HashMap::new(),
            image_uploads: 0,
            theme: ColorTheme::kicad_default(),
        }
    }

    /// The frame size in pixels.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Changes the frame size.
    pub fn resize(&mut self, size: (u32, u32)) {
        let size = (size.0.max(1), size.1.max(1));
        if size == self.size {
            return;
        }
        self.size = size;
        match &mut self.target {
            Target::Surface { surface, config } => {
                config.width = size.0;
                config.height = size.1;
                surface.configure(&self.device, config);
            }
            Target::Offscreen { texture } => *texture = offscreen_texture(&self.device, size),
        }
        let (msaa, depth) = frame_textures(&self.device, self.format, size, self.samples);
        self.msaa = msaa;
        self.depth = depth;
    }

    /// Draws the layers of `scene` that `visible` shows, as `camera` sees them with the view
    /// options `opts`, and `emphasis` over it. The camera is mirrored when `opts` sees the board
    /// from the back (see [`ViewOptions::camera`]). Changing the emphasis or the options
    /// leaves the scene be: emphasised items are drawn again from its meshes.
    pub fn draw(
        &mut self,
        scene: &Scene,
        camera: &Camera,
        visible: &LayerMask,
        opts: &ViewOptions,
        emphasis: &Emphasis,
    ) -> Result<(), RenderError> {
        let camera = opts.camera(camera);
        self.upload(scene);
        self.upload_images(scene);
        let resolved = Resolved::new(scene, emphasis);
        self.update_emphasis(scene, emphasis, &resolved, opts.zone_display);
        if opts.zone_display == ZoneDisplay::Outline {
            self.update_borders(scene);
        }
        // Each layer's images, in the order the scene drew them.
        let mut images: HashMap<RenderLayer, Vec<u64>> = HashMap::new();
        for image in scene.images() {
            if let Some(gpu) = self.images.get(&image.stamp) {
                images.entry(gpu.layer).or_default().push(image.stamp);
            }
        }
        let scale = camera.view_scale();
        let draws = self.draw_list(&images, visible, opts, emphasis, &resolved, &camera, scale);
        self.write_uniforms(&camera, &draws);

        let frame = match &self.target {
            Target::Surface { surface, config } => match surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(t)
                | wgpu::CurrentSurfaceTexture::Suboptimal(t) => Some(t),
                wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                    surface.configure(&self.device, config);
                    return Ok(());
                }
                wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                    return Ok(());
                }
                other => {
                    return Err(RenderError::Surface(format!("{other:?}")));
                }
            },
            Target::Offscreen { .. } => None,
        };
        let view = match (&frame, &self.target) {
            (Some(f), _) => f.texture.create_view(&Default::default()),
            (None, Target::Offscreen { texture }) => texture.create_view(&Default::default()),
            (None, Target::Surface { .. }) => return Ok(()),
        };

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("board"),
            });
        {
            let bg = self.surface_color(self.theme.background);
            let (attachment, resolve) = match &self.msaa {
                Some(msaa) => (msaa, Some(&view)),
                None => (&view, None),
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("board"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: attachment,
                    depth_slice: None,
                    resolve_target: resolve,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: f64::from(bg[0]),
                            g: f64::from(bg[1]),
                            b: f64::from(bg[2]),
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.view_group, &[]);
            for (k, draw) in draws.list.iter().enumerate() {
                let offset = (k as u64 * self.layer_stride) as u32;
                pass.set_bind_group(1, &self.layer_group, &[offset]);
                match draw.what {
                    What::Images(layer) => {
                        for stamp in images.get(&layer).into_iter().flatten() {
                            let Some(image) = self.images.get(stamp) else {
                                continue;
                            };
                            pass.set_pipeline(&self.image_pipeline);
                            pass.set_bind_group(2, &image.group, &[]);
                            pass.set_vertex_buffer(0, image.vertices.slice(..));
                            pass.draw(0..6, 0..1);
                        }
                    }
                    What::Mesh(key) => {
                        let Some(mesh) = self.meshes.get(&key) else {
                            continue;
                        };
                        pass.set_pipeline(&self.pipeline);
                        for chunk in &mesh.chunks {
                            let count = chunk.drawn(scale);
                            if count == 0 {
                                continue;
                            }
                            pass.set_vertex_buffer(0, chunk.vertices.slice(..));
                            pass.set_vertex_buffer(1, chunk.offsets.slice(..));
                            pass.set_index_buffer(
                                chunk.indices.slice(..),
                                wgpu::IndexFormat::Uint32,
                            );
                            pass.draw_indexed(0..count, 0, 0..1);
                        }
                    }
                }
            }
        }
        self.queue.submit([encoder.finish()]);
        if let Some(frame) = frame {
            self.queue.present(frame);
        }
        Ok(())
    }

    /// `draw_order` for the active layer, kept per layer.
    fn order(&mut self, active: PcbLayerId) -> &[RenderLayer] {
        self.orders
            .entry(active)
            .or_insert_with(|| draw_order(active))
    }

    /// What a frame draws, back to front. Each shown layer is one depth: its emphasised items
    /// first, in their emphasis colours, then the rest in the layer's colour faded for a net
    /// highlight or high contrast, which the emphasised items' triangles keep out by the depth
    /// test. Zone layers draw what the zone display mode asks for, and zone outlines draw with
    /// the board layer or, with fills hidden, the zone layer. The selected groups' boxes go on
    /// top, as LAYER_ANCHOR is.
    #[allow(clippy::too_many_arguments)]
    fn draw_list(
        &mut self,
        images: &HashMap<RenderLayer, Vec<u64>>,
        visible: &LayerMask,
        opts: &ViewOptions,
        emphasis: &Emphasis,
        resolved: &Resolved,
        camera: &Camera,
        scale: f64,
    ) -> Draws {
        let theme = self.theme.clone();
        let net = emphasis.net().is_some();
        let order = self.order(opts.active()).to_vec();
        let shows = |key: &GpuKey, meshes: &HashMap<GpuKey, GpuMesh>| {
            meshes
                .get(key)
                .is_some_and(|m| m.chunks.iter().any(|c| c.drawn(scale) > 0))
        };
        let mut draws = Vec::new();
        let mut group = 0u32;
        for layer in order {
            if !visible.shows(layer) {
                continue;
            }
            let start = draws.len();
            if images.contains_key(&layer)
                && let Some(c) = layer_color(
                    layer,
                    theme.render_color(layer),
                    opts,
                    net,
                    theme.background,
                )
            {
                draws.push(Draw {
                    group,
                    color: c,
                    what: What::Images(layer),
                });
            }
            let parts = layer_parts(layer, opts.zone_display);
            for (part, _) in &parts {
                for class in [Class::Brightened, Class::Selected, Class::NetHighlight] {
                    let key = GpuKey::Emphasis(*part, class);
                    if shows(&key, &self.meshes) {
                        let c = emphasis_color(class, *part, theme.render_color(*part));
                        draws.push(Draw {
                            group,
                            color: c,
                            what: What::Mesh(key),
                        });
                    }
                }
            }
            for (part, form) in &parts {
                let key = match form {
                    Form::Plain => GpuKey::Layer(*part),
                    Form::Borders => GpuKey::Borders(*part),
                };
                if !shows(&key, &self.meshes) {
                    continue;
                }
                let base = theme.render_color(*part);
                if let Some(c) = layer_color(*part, base, opts, net, theme.background) {
                    draws.push(Draw {
                        group,
                        color: c,
                        what: What::Mesh(key),
                    });
                }
            }
            if draws.len() > start {
                group += 1;
            }
        }
        // The selected groups' boxes, drawn for this zoom.
        self.meshes.remove(&GpuKey::GroupBoxes);
        if !resolved.groups.is_empty() {
            let boxes = resolved.group_boxes(camera.iu_per_px, GROUP_TEXT_ERROR);
            if !boxes.indices.is_empty() {
                let limit = self.device.limits().max_buffer_size;
                let chunks =
                    self.upload_chunks(&boxes.vertices, &boxes.offsets, &boxes.indices, limit);
                self.meshes
                    .insert(GpuKey::GroupBoxes, GpuMesh { stamp: 0, chunks });
                draws.push(Draw {
                    group,
                    color: selected_color(theme.anchor, false),
                    what: What::Mesh(GpuKey::GroupBoxes),
                });
                group += 1;
            }
        }
        Draws {
            list: draws,
            groups: group,
        }
    }

    /// Rebuilds the emphasised items' meshes when the emphasis, the zone display mode or the
    /// scene has changed since they were built.
    fn update_emphasis(
        &mut self,
        scene: &Scene,
        emphasis: &Emphasis,
        resolved: &Resolved,
        zones: ZoneDisplay,
    ) {
        if !resolved.any() {
            if self.emphasis_state.take().is_some() {
                self.meshes
                    .retain(|k, _| !matches!(k, GpuKey::Emphasis(..)));
            }
            return;
        }
        let mut stamps: Vec<(RenderLayer, u64)> = scene
            .mesh_layers()
            .filter_map(|l| scene.mesh(l).map(|m| (l, m.stamp())))
            .collect();
        stamps.sort();
        let state = EmphasisState {
            emphasis: emphasis.clone(),
            zones,
            stamps,
        };
        if self.emphasis_state.as_ref() == Some(&state) {
            return;
        }
        self.meshes
            .retain(|k, _| !matches!(k, GpuKey::Emphasis(..)));
        let limit = self.device.limits().max_buffer_size;
        for (layer, _) in &state.stamps {
            for (class, mesh, runs) in scene.emphasised(*layer, &|o, i| resolved.class(o, i)) {
                // A zone layer's emphasis takes the form its fill draws in.
                let mesh = match (layer, zones) {
                    (RenderLayer::Zone(_), ZoneDisplay::Hidden) => continue,
                    (RenderLayer::Zone(_), ZoneDisplay::Outline) => {
                        fill_borders(&mesh.vertices, &mesh.indices)
                    }
                    _ => mesh,
                };
                if mesh.indices.is_empty() {
                    continue;
                }
                let chunks = if runs.is_empty() {
                    self.upload_chunks(&mesh.vertices, &mesh.offsets, &mesh.indices, limit)
                } else {
                    self.upload_lod_chunks(
                        &mesh.vertices,
                        &mesh.offsets,
                        &mesh.indices,
                        runs,
                        limit,
                    )
                };
                self.meshes.insert(
                    GpuKey::Emphasis(*layer, class),
                    GpuMesh { stamp: 0, chunks },
                );
            }
        }
        self.emphasis_state = Some(state);
    }

    /// Builds the zone layers' fill outlines for [`ZoneDisplay::Outline`], again whenever a
    /// zone layer's mesh changes.
    fn update_borders(&mut self, scene: &Scene) {
        let limit = self.device.limits().max_buffer_size;
        let zones: Vec<RenderLayer> = scene
            .mesh_layers()
            .filter(|l| matches!(l, RenderLayer::Zone(_)))
            .collect();
        self.meshes.retain(|k, _| match k {
            GpuKey::Borders(l) => zones.contains(l),
            _ => true,
        });
        for layer in zones {
            let Some(mesh) = scene.mesh(layer) else {
                continue;
            };
            let key = GpuKey::Borders(layer);
            if self
                .meshes
                .get(&key)
                .is_some_and(|m| m.stamp == mesh.stamp())
            {
                continue;
            }
            let borders = fill_borders(mesh.vertices(), mesh.indices());
            let chunks =
                self.upload_chunks(&borders.vertices, &borders.offsets, &borders.indices, limit);
            self.meshes.insert(
                key,
                GpuMesh {
                    stamp: mesh.stamp(),
                    chunks,
                },
            );
        }
    }

    /// The offscreen frame as RGBA bytes, row by row. `None` for a surface renderer, or when the
    /// GPU doesn't finish within 30 seconds.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read_pixels(&self) -> Option<Vec<u8>> {
        let Target::Offscreen { texture } = &self.target else {
            return None;
        };
        let (w, h) = self.size;
        let row = (4 * w).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(row) * u64::from(h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([encoder.finish()]);
        let slice = buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r.is_ok());
        });
        // A hung device mustn't hold the caller for ever.
        let waited = self
            .device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(READBACK_TIMEOUT),
            })
            .map(|_| ())
            .map_err(|_| ());
        // wgpu offers no way to make a real wait time out on demand, so a test replaces the
        // wait's result with a timeout.
        #[cfg(any(test, feature = "fault-injection"))]
        let waited = if TIME_OUT_NEXT.swap(false, std::sync::atomic::Ordering::SeqCst) {
            Err(())
        } else {
            waited
        };
        waited.ok()?;
        if !rx.recv().ok()? {
            return None;
        }
        let data = slice.get_mapped_range().ok()?;
        let mut out = Vec::with_capacity((4 * w * h) as usize);
        for y in 0..h as usize {
            let start = y * row as usize;
            out.extend_from_slice(&data[start..start + 4 * w as usize]);
        }
        Some(out)
    }

    /// Uploads layer meshes whose stamp has changed and drops layers the scene no longer has.
    fn upload(&mut self, scene: &Scene) {
        self.meshes.retain(|key, _| match key {
            GpuKey::Layer(layer) => scene.mesh(*layer).is_some(),
            _ => true,
        });
        let limit = self.device.limits().max_buffer_size;
        let layers: Vec<RenderLayer> = scene.mesh_layers().collect();
        for layer in layers {
            let Some(mesh) = scene.mesh(layer) else {
                continue;
            };
            let key = GpuKey::Layer(layer);
            if self
                .meshes
                .get(&key)
                .is_some_and(|m| m.stamp == mesh.stamp())
            {
                continue;
            }
            if mesh.indices().is_empty() {
                self.meshes.remove(&key);
                continue;
            }
            let chunks = match mesh.lod_runs() {
                None => self.upload_chunks(mesh.vertices(), mesh.offsets(), mesh.indices(), limit),
                Some(LodRuns { indices, runs }) => {
                    self.upload_lod_chunks(mesh.vertices(), mesh.offsets(), &indices, runs, limit)
                }
            };
            self.meshes.insert(
                key,
                GpuMesh {
                    stamp: mesh.stamp(),
                    chunks,
                },
            );
        }
    }

    /// A mesh whose indices are in level-of-detail runs (see [`LodRuns`]), as one chunk with
    /// its levels, or a chunk per run when it is too big for one buffer.
    fn upload_lod_chunks(
        &self,
        vertices: &[[f32; 2]],
        offsets: &[[f32; 2]],
        indices: &[u32],
        runs: Vec<(f64, u32)>,
        limit: u64,
    ) -> Vec<GpuChunk> {
        if mesh_split::fits(vertices.len(), indices.len(), limit) {
            let mut chunk = self.upload_chunk(vertices, offsets, indices);
            chunk.lods = runs;
            return vec![chunk];
        }
        // Too big for one buffer: each level's run on its own.
        let mut chunks = Vec::new();
        let mut first = 0;
        for (lod, end) in runs {
            let run = &indices[first as usize..end as usize];
            first = end;
            for mut chunk in self.upload_chunks(vertices, offsets, run, limit) {
                chunk.lods = vec![(lod, chunk.count)];
                chunks.push(chunk);
            }
        }
        chunks
    }

    /// Uploads the scene's images it hasn't seen at their stamp, and drops those it no longer
    /// has.
    fn upload_images(&mut self, scene: &Scene) {
        let live: HashSet<u64> = scene.images().iter().map(|i| i.stamp).collect();
        self.images.retain(|stamp, _| live.contains(stamp));
        for image in scene.images() {
            if self.images.contains_key(&image.stamp) {
                continue;
            }
            if let Some(gpu) = self.upload_image(image) {
                self.images.insert(image.stamp, gpu);
                self.image_uploads += 1;
            }
        }
    }

    /// An image's texture and quad, or `None` when its pixels don't match its size or the
    /// device can't hold it.
    fn upload_image(&self, image: &SceneImage) -> Option<GpuImage> {
        let (w, h) = image.size;
        if w == 0 || h == 0 || image.rgba.len() as u64 != 4 * u64::from(w) * u64::from(h) {
            return None;
        }
        // The scene shrinks images to 2048 pixels a side at decode, which every device takes.
        if w.max(h) > self.device.limits().max_texture_dimension_2d {
            return None;
        }
        let pixels = &image.rgba[..];
        // An sRGB target encodes what the shader returns, so the texture decodes first.
        let format = if is_srgb(self.format) {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let extent = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("image"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        self.queue.write_texture(
            texture.as_image_copy(),
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * w),
                rows_per_image: Some(h),
            },
            extent,
        );
        let view = texture.create_view(&Default::default());
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("image"),
            layout: &self.image_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.image_sampler),
                },
            ],
        });
        let opacity = image.opacity as f32;
        let corner = |i: usize, uv: [f32; 2]| ImageVertex {
            position: [image.quad[i].0 as f32, image.quad[i].1 as f32],
            uv,
            opacity,
        };
        let (tl, tr, br, bl) = (
            corner(0, [0.0, 0.0]),
            corner(1, [1.0, 0.0]),
            corner(2, [1.0, 1.0]),
            corner(3, [0.0, 1.0]),
        );
        let quad = [tl, tr, br, tl, br, bl];
        let vertices = upload_buffer(
            &self.device,
            &self.queue,
            "image vertices",
            bytemuck::cast_slice(&quad),
            wgpu::BufferUsages::VERTEX,
        );
        Some(GpuImage {
            layer: RenderLayer::Bitmap(image.layer),
            group,
            vertices,
        })
    }

    /// A mesh as one chunk, or as several when it is too big for a buffer of `limit` bytes.
    fn upload_chunks(
        &self,
        vertices: &[[f32; 2]],
        offsets: &[[f32; 2]],
        indices: &[u32],
        limit: u64,
    ) -> Vec<GpuChunk> {
        if mesh_split::fits(vertices.len(), indices.len(), limit) {
            vec![self.upload_chunk(vertices, offsets, indices)]
        } else {
            mesh_split::split_mesh(vertices, offsets, indices, limit)
                .iter()
                .map(|c| self.upload_chunk(&c.vertices, &c.offsets, &c.indices))
                .collect()
        }
    }

    fn upload_chunk(
        &self,
        vertices: &[[f32; 2]],
        offsets: &[[f32; 2]],
        indices: &[u32],
    ) -> GpuChunk {
        GpuChunk {
            vertices: upload_buffer(
                &self.device,
                &self.queue,
                "layer vertices",
                bytemuck::cast_slice(vertices),
                wgpu::BufferUsages::VERTEX,
            ),
            offsets: upload_buffer(
                &self.device,
                &self.queue,
                "layer offsets",
                bytemuck::cast_slice(offsets),
                wgpu::BufferUsages::VERTEX,
            ),
            indices: upload_buffer(
                &self.device,
                &self.queue,
                "layer indices",
                bytemuck::cast_slice(indices),
                wgpu::BufferUsages::INDEX,
            ),
            count: indices.len() as u32,
            lods: Vec::new(),
        }
    }

    fn write_uniforms(&mut self, camera: &Camera, draws: &Draws) {
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        let per_px = camera.iu_per_px.max(f64::MIN_POSITIVE);
        // Seen from the back, board X runs leftwards.
        let sx = if camera.mirrored { -1.0 } else { 1.0 };
        let view = ViewUniform {
            center: [camera.center_iu.0 as f32, camera.center_iu.1 as f32],
            scale: [
                (sx * 2.0 / (w * per_px)) as f32,
                (-2.0 / (h * per_px)) as f32,
            ],
            half_px: (per_px / 2.0) as f32,
            _pad: [0.0; 3],
        };
        self.queue
            .write_buffer(&self.view_buffer, 0, bytemuck::bytes_of(&view));

        let needed = draws.list.len().max(1);
        if needed > self.layer_capacity {
            let capacity = needed.next_power_of_two();
            let (buffer, group) = layer_uniforms(
                &self.device,
                &self.layer_layout,
                capacity,
                self.layer_stride,
            );
            self.layer_buffer = buffer;
            self.layer_group = group;
            self.layer_capacity = capacity;
        }
        let stride = self.layer_stride as usize;
        let mut bytes = vec![0u8; stride * needed];
        let n = draws.groups as f32;
        for (k, draw) in draws.list.iter().enumerate() {
            let uniform = LayerUniform {
                color: self.surface_color(draw.color),
                // Later layers are nearer; a layer's draws share its depth.
                depth: 1.0 - (draw.group as f32 + 1.0) / (n + 2.0),
                _pad: [0.0; 3],
            };
            bytes[k * stride..k * stride + std::mem::size_of::<LayerUniform>()]
                .copy_from_slice(bytemuck::bytes_of(&uniform));
        }
        self.queue.write_buffer(&self.layer_buffer, 0, &bytes);
    }

    /// A theme colour as the target format wants it: as it is, or made linear for an sRGB
    /// format that will encode it again.
    fn surface_color(&self, color: Color) -> [f32; 4] {
        let c = color.to_f32();
        if !is_srgb(self.format) {
            return c;
        }
        let lin = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        [lin(c[0]), lin(c[1]), lin(c[2]), c[3]]
    }
}

/// The pipeline that draws reference images: a textured quad at its layer's depth, blended
/// over what is drawn without writing the depth, so later images on a layer cover earlier ones.
fn image_pipeline(
    device: &wgpu::Device,
    layouts: &[&wgpu::BindGroupLayout; 3],
    format: wgpu::TextureFormat,
    samples: u32,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("image"),
        source: wgpu::ShaderSource::Wgsl(include_str!("image.wgsl").into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("image"),
        bind_group_layouts: &layouts.map(Some),
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("image"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<ImageVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32],
            })],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Whether a format encodes colours as sRGB.
fn is_srgb(format: wgpu::TextureFormat) -> bool {
    format.remove_srgb_suffix() != format
}

async fn new_instance(webgpu: bool) -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    #[cfg(target_arch = "wasm32")]
    if !webgpu {
        desc.backends = wgpu::Backends::GL;
        return wgpu::Instance::new(desc);
    }
    let _ = webgpu;
    desc.backends = wgpu::Backends::all();
    wgpu::util::new_instance_with_webgpu_detection(desc).await
}

/// A buffer holding `bytes`, made without mapping it at creation (some WebGPU
/// implementations refuse that for small buffers): its size is rounded up to the copy
/// alignment, with a minimum of four bytes, and the data goes in with `write_buffer`.
fn upload_buffer(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    bytes: &[u8],
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    let size = (bytes.len() as u64)
        .next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
        .max(wgpu::COPY_BUFFER_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    if size == bytes.len() as u64 {
        queue.write_buffer(&buffer, 0, bytes);
    } else {
        let mut padded = bytes.to_vec();
        padded.resize(size as usize, 0);
        queue.write_buffer(&buffer, 0, &padded);
    }
    buffer
}

/// Reports a GPU problem where the developer can see it, instead of panicking.
fn report(message: &str) {
    #[cfg(target_arch = "wasm32")]
    web_sys::console::error_1(&format!("leadframe renderer: {message}").into());
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("leadframe renderer: {message}");
}

async fn request_device(
    adapter: &wgpu::Adapter,
) -> Result<(wgpu::Device, wgpu::Queue), RenderError> {
    adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("leadframe"),
            required_limits: wgpu::Limits::downlevel_webgl2_defaults()
                .using_resolution(adapter.limits()),
            ..Default::default()
        })
        .await
        .map_err(|e| RenderError::Device(e.to_string()))
        .inspect(|(device, _)| {
            device.on_uncaptured_error(std::sync::Arc::new(|error: wgpu::Error| {
                report(&format!("GPU error: {error}"));
            }));
            device.set_device_lost_callback(|reason, message| {
                report(&format!("the GPU device was lost ({reason:?}): {message}"));
            });
        })
}

/// Four samples where the format allows it, for smooth edges; one otherwise.
fn sample_count(adapter: &wgpu::Adapter, format: wgpu::TextureFormat) -> u32 {
    let flags = adapter.get_texture_format_features(format).flags;
    if flags.sample_count_supported(4) {
        4
    } else {
        1
    }
}

fn offscreen_texture(device: &wgpu::Device, size: (u32, u32)) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("offscreen"),
        size: wgpu::Extent3d {
            width: size.0.max(1),
            height: size.1.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: OFFSCREEN_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

/// The multisampled colour target (when sampling more than once) and the depth buffer.
fn frame_textures(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    samples: u32,
) -> (Option<wgpu::TextureView>, wgpu::TextureView) {
    let extent = wgpu::Extent3d {
        width: size.0.max(1),
        height: size.1.max(1),
        depth_or_array_layers: 1,
    };
    let make = |format: wgpu::TextureFormat, label: &str| {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: extent,
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default())
    };
    let msaa = (samples > 1).then(|| make(format, "msaa"));
    (msaa, make(DEPTH_FORMAT, "depth"))
}

fn layer_uniforms(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    capacity: usize,
    stride: u64,
) -> (wgpu::Buffer, wgpu::BindGroup) {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("layers"),
        size: stride * capacity as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("layers"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &buffer,
                offset: 0,
                size: wgpu::BufferSize::new(std::mem::size_of::<LayerUniform>() as u64),
            }),
        }],
    });
    (buffer, group)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WebGL2 lacks `BUFFER_BINDINGS_NOT_16_BYTE_ALIGNED`: a uniform's size must be a multiple
    /// of 16 bytes, in Rust and in the shader, or the pipeline won't build in the browser.
    #[test]
    fn uniforms_are_whole_16_byte_blocks() {
        assert_eq!(std::mem::size_of::<ViewUniform>() % 16, 0);
        assert_eq!(std::mem::size_of::<LayerUniform>() % 16, 0);
        let module = wgpu::naga::front::wgsl::parse_str(include_str!("shader.wgsl")).unwrap();
        for (_, ty) in module.types.iter() {
            if let wgpu::naga::TypeInner::Struct { span, .. } = ty.inner
                && matches!(ty.name.as_deref(), Some("View" | "Layer"))
            {
                assert_eq!(span % 16, 0, "{:?} is {span} bytes", ty.name);
            }
        }
    }

    /// A readback the GPU doesn't finish in time gives up and says so with `None`. Without a
    /// GPU adapter it says so and passes, unless `LEADFRAME_REQUIRE_RENDER` is set.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_readback_that_times_out_returns_none() {
        let renderer = match pollster::block_on(Renderer::new_offscreen((64, 64))) {
            Ok(renderer) => renderer,
            Err(why) => {
                let required = std::env::var("LEADFRAME_REQUIRE_RENDER")
                    .is_ok_and(|v| !v.is_empty() && v != "0");
                assert!(!required, "LEADFRAME_REQUIRE_RENDER is set but: {why}");
                println!("skipping the readback timeout: {why}");
                return;
            }
        };
        assert!(
            renderer.read_pixels().is_some(),
            "a readback normally works"
        );
        time_out_next_readback();
        let pixels = renderer.read_pixels();
        assert!(pixels.is_none());
    }

    /// An image is uploaded once per stamp: drawing again, or updating another item, reuses
    /// its texture; drawing the image again uploads it again, and removing it drops it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_image_uploads_once_per_stamp() {
        use lf_board::{Board, BoardItem, Header, Kiid, ReferenceImage, Track};
        let Ok(mut renderer) = pollster::block_on(Renderer::new_offscreen((16, 16))) else {
            println!("skipping the image uploads: no adapter");
            return;
        };
        let mut board = Board::new(Header {
            version: 20261031,
            generator: "pcbnew".into(),
            generator_version: None,
        });
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(2, 2, image::Rgba([9, 9, 9, 255]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let (img, track) = (Kiid::from_bytes([1; 16]), Kiid::from_bytes([2; 16]));
        let image = ReferenceImage {
            data: png.into_inner(),
            ..ReferenceImage::default()
        };
        board
            .add_item(img, BoardItem::ReferenceImage(Box::new(image)))
            .unwrap();
        board
            .add_item(track, BoardItem::Track(Track::default()))
            .unwrap();
        let mut scene = Scene::build(&board);
        let camera = Camera {
            center_iu: (0.0, 0.0),
            iu_per_px: 1e5,
            mirrored: false,
        };
        let all = LayerMask::all();
        renderer
            .draw(
                &scene,
                &camera,
                &all,
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
        renderer
            .draw(
                &scene,
                &camera,
                &all,
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
        assert_eq!(renderer.image_uploads, 1);
        scene.update_items(&board, &[track]);
        renderer
            .draw(
                &scene,
                &camera,
                &all,
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
        assert_eq!(renderer.image_uploads, 1);
        scene.update_items(&board, &[img]);
        renderer
            .draw(
                &scene,
                &camera,
                &all,
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
        assert_eq!((renderer.image_uploads, renderer.images.len()), (2, 1));
        board.remove_item(&img);
        scene.update_items(&board, &[img]);
        renderer
            .draw(
                &scene,
                &camera,
                &all,
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
        assert!(renderer.images.is_empty());
    }

    /// Net names carry their `ViewGetLOD` scale: a frame below it leaves them out, a frame
    /// above draws them. A track 2 mm wide shows its name above scale 2 (`4 mm / 2 mm`).
    #[test]
    fn lod_hides_below_threshold() {
        use lf_board::{Board, BoardItem, Header, Kiid, PcbLayerId, Track};
        use lf_geom::{Vector2I, mm_to_iu};
        let mut board = Board::new(Header {
            version: 20261031,
            generator: "pcbnew".into(),
            generator_version: None,
        });
        let track = Track {
            start: Vector2I::new(mm_to_iu(-15.0), 0),
            end: Vector2I::new(mm_to_iu(15.0), 0),
            width: mm_to_iu(2.0),
            layer: PcbLayerId::F_CU,
            net: Some("GND".into()),
            ..Track::default()
        };
        board
            .add_item(Kiid::from_bytes([1; 16]), BoardItem::Track(track))
            .unwrap();
        let mut scene = Scene::build(&board);
        let at = |scale: f64| Camera {
            center_iu: (0.0, 0.0),
            iu_per_px: Camera::iu_per_px_at_scale(scale),
            mirrored: false,
        };
        // Laid out for the view above the threshold; the frame below it draws the same scene.
        scene.set_view(&board, at(2.1).viewport((256.0, 64.0)), 2.1);
        let names = RenderLayer::TrackNetnames(PcbLayerId::F_CU);
        let mesh = scene.mesh(names).expect("the track's name");
        let LodRuns {
            indices,
            runs: lods,
        } = mesh.lod_runs().expect("names have a level of detail");
        assert_eq!(lods, vec![(2.0, indices.len() as u32)]);
        let count = indices.len() as u32;
        // `VIEW::IsShownAtScale`: shown when the level is below the scale.
        assert_eq!(drawn_count(&lods, count, at(1.99).view_scale()), 0);
        assert_eq!(drawn_count(&lods, count, at(2.0).view_scale()), 0);
        assert_eq!(drawn_count(&lods, count, at(2.01).view_scale()), count);
        // A mesh with no levels always draws.
        assert_eq!(drawn_count(&[], 9, 0.0), 9);
        // Levels draw as a prefix: the lowest first.
        let two = [(1.0, 6), (3.0, 15)];
        assert_eq!(drawn_count(&two, 15, 2.0), 6);
        assert_eq!(drawn_count(&two, 15, 4.0), 15);

        // On the GPU: the name's light pixels (F.Cu is red, the board dark blue) appear only
        // above the scale. Without an adapter this part is skipped, unless
        // `LEADFRAME_REQUIRE_RENDER` is set.
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut renderer = match pollster::block_on(Renderer::new_offscreen((256, 64))) {
                Ok(renderer) => renderer,
                Err(why) => {
                    let required = std::env::var("LEADFRAME_REQUIRE_RENDER")
                        .is_ok_and(|v| !v.is_empty() && v != "0");
                    assert!(!required, "LEADFRAME_REQUIRE_RENDER is set but: {why}");
                    println!("skipping the frames: {why}");
                    return;
                }
            };
            let mut light = |scale: f64| {
                renderer
                    .draw(
                        &scene,
                        &at(scale),
                        &LayerMask::all(),
                        &Default::default(),
                        &Default::default(),
                    )
                    .unwrap();
                let pixels = renderer.read_pixels().unwrap();
                pixels
                    .chunks(4)
                    .filter(|p| p[1] > 150 && p[2] > 150)
                    .count()
            };
            assert_eq!(light(1.9), 0, "no name below the scale");
            assert!(light(2.1) > 20, "the name above the scale");
        }
    }
}

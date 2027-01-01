// Ported from KiCad: none (Leadframe's wgpu renderer; KiCad's OpenGL GAL plays this part); the least line width from common/gal/graphics_abstraction_layer.cpp (GAL::SetMinLineWidth) and common/gal/shaders/kicad_vert.glsl (u_minLinePixelWidth) @ 97647cd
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
//! Strokes are at least a pixel wide, as KiCad's GAL draws them: each vertex of a mesh with
//! strokes carries its offset from its stroke's centre line (zero for a fill) as two half
//! floats, in a buffer beside its positions, and the vertex shader pushes a vertex nearer than
//! half a pixel out to half a pixel. A mesh of fills alone keeps no offsets: it binds one
//! buffer of zeros, shared by every such mesh, in their place, so every layer draws with the
//! one pipeline.
//!
//! A scene layer's mesh goes to the GPU in buffers with room to spare. The scene changes a
//! layer by adding triangles at its end and blanking the runs of what it removed, until the
//! layer is compacted, so the next frame writes only those into the buffers it has; the layer
//! goes up whole again when it was compacted, outgrew the room, or orders its indices by level
//! of detail (net names).
//!
//! Selection, highlighting and the view options don't touch the scene: emphasised items are
//! copied from its meshes into meshes of their own per layer, rebuilt for a layer when its
//! mesh changes; zone fill outlines and text reflected for a view from the back are built
//! from the scene's meshes as they are first needed. A frame's draw list is kept until the
//! options, the layers shown, the meshes or the theme change.
//!
//! A drag preview ([`Scene::set_preview`]) leaves the scene's meshes and their stamps alone:
//! the runs of index buffers the dragged items drew are blanked in place with
//! `Queue::write_buffer`, again after any upload of their layer, and written back when the
//! preview ends. The preview's own meshes, the moved copies, draw right after each layer's
//! mesh (and its emphasised copies after the layer's emphasised items), at its depth, so a
//! preview frame draws what the committed move would. A mesh cut into chunks has each run
//! written in the chunks it spans, and a zone layer's fill outlines are built a span at a time
//! so a span's outline is blanked with it: nothing is uploaded whole during a preview.
//! A preview shifted from where its copies were drawn ([`crate::Preview::shift`]) draws them
//! through a second view uniform, the camera moved back by the shift, so a drag frame of the
//! same items uploads nothing.
//!
//! The ratsnest (see [`crate::ratsnest`]) draws above every layer with a pipeline of its own,
//! whose vertices carry their offset from the line in pixels: its static and dynamic lines
//! are uploaded when they change, and never for a pan or a zoom.
//!
//! Reference images draw on their bitmap layers as textured quads, with a pipeline of their
//! own that WebGL2 can run: an RGBA8 texture per image, sampled nearest as KiCad's OpenGL GAL
//! does, with no mipmaps, uploaded once per image stamp.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use bytemuck::{Pod, Zeroable};

use lf_board::PcbLayerId;

use crate::camera::Camera;
use crate::colors::{Color, ColorTheme};
use crate::emphasis::{Class, Emphasis, Resolved, emphasis_color, group_text_size, selected_color};
use crate::layers::{LayerMask, RenderLayer, draw_order};
use crate::mesh_split;
use crate::overlay::Overlay;
use crate::ratsnest::{
    LineMesh, LineVertex, Ratsnest, RatsnestLine, RatsnestMode, StaticKey, dynamic_mesh,
    line_colors, static_mesh, visible_copper,
};
use crate::scene::{IndexOrder, LayerMesh, LodRuns, Scene, SceneImage};
use crate::tessellate::{NO_OFFSET, Offset};
use crate::view_options::{ViewOptions, ZoneDisplay, fill_borders, layer_color};

/// Bytes a vertex's offset takes: two half floats.
const OFFSET_BYTES: u64 = std::mem::size_of::<Offset>() as u64;
/// Bytes a vertex's position takes in a vertex buffer.
const VERTEX_BYTES: usize = std::mem::size_of::<[f32; 2]>();
/// Bytes an index takes in an index buffer.
const INDEX_BYTES: usize = std::mem::size_of::<u32>();

/// The maximum error a selected group's name is cut to.
const GROUP_TEXT_ERROR: i32 = 5_000;

/// A mesh on the GPU: a scene layer's, the fill outlines drawn in its place, or the triangles
/// of its emphasised items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum GpuKey {
    Layer(RenderLayer),
    /// The outlines of a zone layer's fills, for [`ZoneDisplay::Outline`].
    Borders(RenderLayer),
    /// A layer with each text reflected to read on a flipped view.
    Flipped(RenderLayer),
    Emphasis(RenderLayer, Class),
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

/// The depth of the overlay's run `k` of `runs`, over a draw list spanning `groups` layers:
/// nearer than the groups' boxes (see [`Renderer::layer_uniform`]), and each run nearer than
/// the one before, so later shapes cover earlier ones.
fn overlay_depth(k: usize, runs: usize, groups: u32) -> f32 {
    let top = 1.0 / (groups as f32 + 3.0);
    top * (1.0 - (k as f32 + 1.0) / (runs as f32 + 1.0))
}

/// The uniform slots the ratsnest takes after the overlay's: the static lines, the highlighted
/// net's static lines and the dynamic lines.
const RATSNEST_SLOTS: usize = 3;

/// The depth of the ratsnest's slot `k` (see [`RATSNEST_SLOTS`]), over a draw list spanning
/// `groups` layers: above the last layer and below the groups' boxes, each slot nearer than
/// the one before, so the highlighted net's lines show whole where plain lines cross them.
fn ratsnest_depth(k: usize, groups: u32) -> f32 {
    let above = 0.4 + 0.15 * k as f32;
    1.0 - (groups as f32 + above) / (groups as f32 + 3.0)
}

/// Ratsnest lines on the GPU. The buffers are kept, and written again when new lines fit in
/// them, so a drag's lines don't make new buffers every frame.
#[derive(Default)]
struct GpuLines {
    vertices: Option<wgpu::Buffer>,
    indices: Option<wgpu::Buffer>,
    count: u32,
    /// For the static lines: the indices of the plain lines, before those of the highlighted
    /// net.
    plain: u32,
}

impl GpuLines {
    /// Puts `mesh` on the GPU, in buffers of at most `limit` bytes. Lines that need a larger
    /// one draw nothing, and say so.
    fn write(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mesh: &LineMesh,
        plain: u32,
        limit: u64,
    ) {
        self.count = mesh.indices.len() as u32;
        self.plain = plain;
        if mesh.indices.is_empty() {
            return;
        }
        let vertices: &[u8] = bytemuck::cast_slice(&mesh.vertices);
        let indices: &[u8] = bytemuck::cast_slice(&mesh.indices);
        if vertices.len() as u64 > limit || indices.len() as u64 > limit {
            report("the ratsnest's lines are too many for one buffer");
            self.count = 0;
            return;
        }
        let usage = wgpu::BufferUsages::VERTEX;
        write_or_grow(
            &mut self.vertices,
            (device, queue),
            "ratsnest vertices",
            vertices,
            usage,
            limit,
        );
        let usage = wgpu::BufferUsages::INDEX;
        write_or_grow(
            &mut self.indices,
            (device, queue),
            "ratsnest indices",
            indices,
            usage,
            limit,
        );
    }

    /// Draws indices `range`, in the uniform at `offset`.
    fn draw(
        &self,
        pass: &mut wgpu::RenderPass,
        group: &wgpu::BindGroup,
        offset: u32,
        range: Range<u32>,
    ) {
        let (Some(vertices), Some(indices)) = (&self.vertices, &self.indices) else {
            return;
        };
        if range.is_empty() {
            return;
        }
        pass.set_bind_group(1, group, &[offset]);
        pass.set_vertex_buffer(0, vertices.slice(..));
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(range, 0, 0..1);
    }
}

/// Writes `bytes` (a whole number of four-byte words, at most `limit`) into the buffer in
/// `slot`, or into a new one with room to spare, up to `limit`, when it has none or they don't
/// fit.
fn write_or_grow(
    slot: &mut Option<wgpu::Buffer>,
    (device, queue): (&wgpu::Device, &wgpu::Queue),
    label: &str,
    bytes: &[u8],
    usage: wgpu::BufferUsages,
    limit: u64,
) {
    let len = bytes.len() as u64;
    match slot {
        Some(buffer) if buffer.size() >= len => queue.write_buffer(buffer, 0, bytes),
        _ => {
            let room = len.next_power_of_two().min(limit).max(len);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: room.max(wgpu::COPY_BUFFER_ALIGNMENT),
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&buffer, 0, bytes);
            *slot = Some(buffer);
        }
    }
}

/// A buffer of `count` zero offsets (wgpu clears a new buffer), for the chunks of fills alone.
fn zero_offsets(device: &wgpu::Device, count: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("zero offsets"),
        size: count.max(1) * OFFSET_BYTES,
        usage: wgpu::BufferUsages::VERTEX,
        mapped_at_creation: false,
    })
}

/// The selected groups' boxes on the GPU, and the emphasis generation, scene generation, name
/// size and preview shift they were built for.
struct GroupBoxes {
    key: (u64, u64, i32, (i32, i32)),
    chunks: Vec<GpuChunk>,
}

/// What a frame's draw list depends on, other than the theme.
#[derive(Debug, Clone, Copy, PartialEq)]
struct DrawKey {
    opts: ViewOptions,
    visible: LayerMask,
    /// Whether a net is highlighted, which dims every layer.
    net: bool,
    /// Whether anything is emphasised.
    emphasised: bool,
    /// The renderer's [`Renderer::mesh_generation`]: which meshes it has.
    meshes: u64,
}

/// A frame's draws, back to front, how many layers (depths) they span, and what they were
/// worked out for. They are kept until that changes.
struct Draws {
    key: DrawKey,
    theme: ColorTheme,
    list: Vec<Draw>,
    groups: u32,
}

/// How a part of a layer draws: its mesh, the outlines of its fill triangles, or with its
/// texts reflected.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Form {
    Plain,
    Borders,
    Flipped,
}

/// The scene layers drawn at a layer's place in the order: at most four.
struct Parts {
    parts: [(RenderLayer, Form); 4],
    len: usize,
}

impl Parts {
    fn new() -> Parts {
        Parts {
            parts: [(RenderLayer::ViaHoles, Form::Plain); 4],
            len: 0,
        }
    }

    fn push(&mut self, layer: RenderLayer, form: Form) {
        self.parts[self.len] = (layer, form);
        self.len += 1;
    }

    fn iter(&self) -> std::slice::Iter<'_, (RenderLayer, Form)> {
        self.parts[..self.len].iter()
    }
}

/// The scene layers drawn at `layer`'s place in the order, for the zone display mode and the
/// side the board is seen from. `draw( const ZONE* )` strokes a zone's outline on the board
/// layer, or on the zone layer when the fills are hidden (`zoneOutlineOnly`), and always for a
/// rule area; teardrops are always filled. Text on a layer of neither side draws as it reads
/// from the side the board is seen from.
fn layer_parts(layer: RenderLayer, zones: ZoneDisplay, from_back: bool) -> Parts {
    let mut parts = Parts::new();
    match layer {
        RenderLayer::Board(l) => {
            parts.push(layer, Form::Plain);
            if zones != ZoneDisplay::Hidden {
                parts.push(RenderLayer::ZoneOutline(l), Form::Plain);
            }
            let form = if from_back {
                Form::Flipped
            } else {
                Form::Plain
            };
            parts.push(RenderLayer::SidelessText(l), form);
        }
        RenderLayer::Zone(l) => {
            match zones {
                ZoneDisplay::Filled => parts.push(layer, Form::Plain),
                ZoneDisplay::Outline => parts.push(layer, Form::Borders),
                ZoneDisplay::Hidden => {}
            }
            parts.push(RenderLayer::TeardropFill(l), Form::Plain);
            parts.push(RenderLayer::RuleAreaOutline(l), Form::Plain);
            if zones == ZoneDisplay::Hidden {
                parts.push(RenderLayer::ZoneOutline(l), Form::Plain);
            }
        }
        _ => parts.push(layer, Form::Plain),
    }
    parts
}

/// Draws a mesh's chunks with as many of their indices as show at view scale `scale`, with
/// the board pipeline, which `bound` says whether is set. A chunk of fills alone binds
/// `zeros` for its offsets.
fn draw_chunks(
    pass: &mut wgpu::RenderPass,
    chunks: &[GpuChunk],
    scale: f64,
    bound: &mut bool,
    (pipeline, zeros): (&wgpu::RenderPipeline, &wgpu::Buffer),
) {
    for chunk in chunks {
        let count = chunk.drawn(scale);
        if count == 0 {
            continue;
        }
        if !*bound {
            pass.set_pipeline(pipeline);
            *bound = true;
        }
        // Only what the chunk holds is bound: its buffers may have room to spare.
        pass.set_vertex_buffer(
            0,
            chunk
                .vertices
                .slice(..u64::from(chunk.vertex_count) * VERTEX_BYTES as u64),
        );
        let offsets = chunk.offsets.as_ref().unwrap_or(zeros);
        pass.set_vertex_buffer(
            1,
            offsets.slice(..u64::from(chunk.vertex_count) * OFFSET_BYTES),
        );
        pass.set_index_buffer(
            chunk
                .indices
                .slice(..u64::from(chunk.count) * INDEX_BYTES as u64),
            wgpu::IndexFormat::Uint32,
        );
        pass.draw_indexed(0..count, 0, 0..1);
    }
}

/// The runs `hidden` of a layer mesh's indices where they lie in its GPU form `gpu`: each
/// one's place in the indices uploaded and what is there.
fn blank_runs(gpu: &GpuMesh, mesh: &LayerMesh, hidden: &[Range<u32>]) -> Vec<(u32, Vec<u32>)> {
    // What the upload holds from `at` on, for `len` indices.
    let uploaded = |at: u32, len: u32| -> Option<Vec<u32>> {
        let kept = gpu.kept.as_ref()?;
        let mut out = Vec::with_capacity(len as usize);
        while (out.len() as u32) < len {
            let (k, local) = gpu.chunk_of(at + out.len() as u32);
            let chunk = kept.get(k)?;
            let n = ((chunk.len() as u32 - local).min(len - out.len() as u32)) as usize;
            out.extend_from_slice(&chunk[local as usize..local as usize + n]);
        }
        Some(out)
    };
    match &gpu.layout {
        Some(Layout::Order(order)) => mesh
            .placed(hidden, *order)
            .into_iter()
            .filter_map(|p| {
                let len = p.from.end - p.from.start;
                let restore = match &gpu.kept {
                    Some(_) => uploaded(p.at, len)?,
                    None => mesh.indices()[p.from.start as usize..p.from.end as usize]
                        .iter()
                        .map(|i| (i64::from(*i) + p.shift) as u32)
                        .collect(),
                };
                Some((p.at, restore))
            })
            .collect(),
        Some(Layout::Spans(spans)) => spans
            .iter()
            .filter(|(from, _, len)| {
                *len > 0
                    && hidden
                        .iter()
                        .any(|r| r.start <= from.start && from.end <= r.end)
            })
            .filter_map(|(_, at, len)| Some((*at, uploaded(*at, *len)?)))
            .collect(),
        None => Vec::new(),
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
    /// For a scene layer's form: how runs of the layer mesh's indices lie in the indices
    /// uploaded (the chunks' in order), so a drag preview can blank them in place.
    layout: Option<Layout>,
    /// Each chunk's indices as uploaded, kept when they can't be worked out from the scene's
    /// mesh: a mesh cut into chunks (whose vertices are numbered again in each) and fill
    /// outlines.
    kept: Option<Vec<Vec<u32>>>,
    /// For a scene layer's mesh uploaded as it is, in one chunk with room to spare: what of
    /// the scene's changes it holds, so the next change writes only what it added and blanked.
    grown: Option<Grown>,
}

/// A scene layer's mesh held in buffers with room to grow (see [`LayerMesh::blanked_since`]).
/// The vertices and indices held are its chunk's `vertex_count` and `count`.
struct Grown {
    /// The mesh's base when it was uploaded.
    base: u64,
    /// How many of the mesh's blanked runs the buffers hold.
    blanked: usize,
    /// How many vertices and indices the buffers have room for.
    vertex_room: u32,
    index_room: u32,
}

/// Room for a mesh of `n` vertices or indices to grow before it has to be uploaded again
/// whole: an eighth more, and at least a few thousand.
fn room_for(n: usize) -> usize {
    n + (n / 8).max(4096)
}

impl GpuMesh {
    /// The chunk that holds position `at` of the indices uploaded, and where in it.
    fn chunk_of(&self, at: u32) -> (usize, u32) {
        let mut start = 0;
        for (k, chunk) in self.chunks.iter().enumerate() {
            if at < start + chunk.count {
                return (k, at - start);
            }
            start += chunk.count;
        }
        (self.chunks.len(), 0)
    }
}

/// How a scene layer's runs of indices lie in one of its GPU forms.
#[derive(Debug, Clone, PartialEq)]
enum Layout {
    /// As [`LayerMesh::placed`] lays them out in this order.
    Order(IndexOrder),
    /// Fill outlines built a span at a time: each live span's run of the mesh's indices, and
    /// where its outline's indices start in the upload and how many there are.
    Spans(Vec<(Range<u32>, u32, u32)>),
}

/// The runs of a scene layer's GPU mesh blanked for a drag preview.
struct Blanked {
    /// The GPU mesh's stamp, and the preview's [`crate::Preview::hidden_stamp`].
    stamp: u64,
    hidden: u64,
    /// Each run written: its chunk, where in the chunk's indices, and what was there.
    writes: Vec<(usize, u32, Vec<u32>)>,
}

/// One vertex buffer and index buffer of a layer mesh.
struct GpuChunk {
    vertices: wgpu::Buffer,
    /// Each vertex's offset from its stroke's centre line, for a chunk with strokes; a chunk
    /// of fills alone has none and binds the renderer's shared zeros.
    offsets: Option<wgpu::Buffer>,
    vertex_count: u32,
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
    /// For meshes without offsets: fills alone.
    /// Zero offsets for the chunks of fills alone, at least as many as the largest has
    /// vertices.
    zeros: wgpu::Buffer,
    /// How many zero offsets the chunks uploaded so far need.
    zeros_needed: std::cell::Cell<u64>,
    view_buffer: wgpu::Buffer,
    view_group: wgpu::BindGroup,
    /// The view for a drag preview's copies: the camera moved back by the preview's shift, so
    /// the copies draw shifted without being drawn again. The same as the view when unshifted.
    preview_view_buffer: wgpu::Buffer,
    preview_view_group: wgpu::BindGroup,
    layer_layout: wgpu::BindGroupLayout,
    layer_buffer: wgpu::Buffer,
    layer_group: wgpu::BindGroup,
    layer_capacity: usize,
    layer_stride: u64,
    msaa: Option<wgpu::TextureView>,
    depth: wgpu::TextureView,
    meshes: HashMap<GpuKey, GpuMesh>,
    /// Changes whenever a mesh or image is added or dropped, so the draw list is worked out
    /// again.
    mesh_generation: u64,
    /// `draw_order` by active layer.
    orders: HashMap<PcbLayerId, Vec<RenderLayer>>,
    /// The last frame's draws, while what they depend on stays the same.
    draws: Option<Draws>,
    /// The emphasis last drawn, and a count of its changes.
    emphasis: Option<Emphasis>,
    emphasis_generation: u64,
    /// What the emphasis meshes are for: the emphasis generation, the zone display mode and
    /// whether the board is seen from the back.
    emphasis_for: Option<(u64, ZoneDisplay, bool)>,
    /// The scene stamp each layer's emphasis meshes were built at.
    emphasis_built: HashMap<RenderLayer, u64>,
    /// The layers whose emphasis meshes the last frame built again, for tests.
    emphasis_rebuilt: Vec<RenderLayer>,
    /// The scene generation, zone display and side the meshes were last brought up to date for.
    scene_seen: Option<(u64, ZoneDisplay, bool)>,
    /// The scene generation the emphasis meshes were last brought up to date for.
    emphasis_scene: Option<u64>,
    /// The items, groups expanded, the emphasis meshes were built for.
    emphasis_members: Option<(Vec<lf_board::ItemId>, Vec<lf_board::ItemId>)>,
    /// How many zone border and reflected text meshes are kept.
    view_meshes: usize,
    /// The selected groups' boxes, and what they were built for.
    group_boxes: Option<GroupBoxes>,
    /// How many times the boxes were built, for tests.
    group_box_builds: u64,
    /// The stamps of the scene's images, in its order, as last uploaded.
    image_stamps: Vec<u64>,
    /// Each bitmap layer's images, in the scene's order.
    image_layers: HashMap<RenderLayer, Vec<u64>>,
    image_pipeline: wgpu::RenderPipeline,
    image_layout: wgpu::BindGroupLayout,
    image_sampler: wgpu::Sampler,
    /// The images uploaded, by their scene stamp.
    images: HashMap<u64, GpuImage>,
    /// How many images have been uploaded, for tests.
    image_uploads: u64,
    /// The shapes drawn over the board, above every layer.
    overlay: Overlay,
    /// The overlay's runs on the GPU, and the zoom and side they were built for.
    overlay_runs: Option<OverlayRuns>,
    /// The ratsnest's lines, and a count of the changes to its static and its dynamic lines
    /// (hidden nets count for both).
    ratsnest: Ratsnest,
    ratsnest_generation: (u64, u64),
    ratsnest_pipeline: wgpu::RenderPipeline,
    /// The static lines on the GPU, and what they were built for.
    static_lines: GpuLines,
    static_key: Option<StaticKey>,
    /// The dynamic lines on the GPU, and the generation and shape they were built for.
    dynamic_lines: GpuLines,
    dynamic_key: Option<(u64, bool)>,
    /// How many times the static and the dynamic lines were uploaded, for tests.
    ratsnest_uploads: (u64, u64),
    /// How long the last frame's [`Renderer::update_ratsnest`] took, in milliseconds.
    ratsnest_ms: f64,
    /// Scene layers' meshes and their forms uploaded whole, for [`Renderer::uploads_since`].
    layer_uploads: std::cell::Cell<u64>,
    /// The bytes of meshes written to buffers, for [`Renderer::uploaded_bytes`].
    uploaded_bytes: std::cell::Cell<u64>,
    /// For tests: the largest buffer the renderer makes, below the device's limit.
    buffer_limit: Option<u64>,
    /// The drag preview's meshes, by the key of the scene mesh each draws after.
    preview_meshes: HashMap<GpuKey, Vec<GpuChunk>>,
    /// The preview's reference images.
    preview_images: Vec<GpuImage>,
    /// The scene's images the preview moves, which don't draw while it lasts.
    hidden_images: HashSet<u64>,
    /// What the preview's meshes were built for: its stamp, the zone display mode, the side
    /// and the emphasis generation.
    preview_for: Option<(u64, ZoneDisplay, bool, u64)>,
    /// The scene meshes' runs blanked for the preview.
    blanked: HashMap<GpuKey, Blanked>,
    /// The preview's hidden stamp the emphasis meshes leave out, and the layers it hides on.
    emphasis_hidden: (u64, Vec<RenderLayer>),
    /// The colours layers draw in. Change it to restyle the board.
    pub theme: ColorTheme,
}

/// The overlay's runs of one colour on the GPU, in drawing order, and the board units a
/// pixel and the side they were built for.
struct OverlayRuns {
    key: (u64, bool),
    runs: Vec<(Color, Vec<GpuChunk>)>,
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
        // A vertex's position, and in a buffer of their own its offset, which a chunk of fills
        // alone takes from the shared zeros.
        let buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: 8,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x2],
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: OFFSET_BYTES,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![1 => Float16x2],
            }),
        ];
        let board_pipeline = |entry: &str, buffers: &[Option<wgpu::VertexBufferLayout>]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("board"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    buffers,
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
            })
        };
        let pipeline = board_pipeline("vs_main", &buffers);
        // A ratsnest vertex: its point on the line and its offset in pixels, side by side.
        let ratsnest_pipeline = board_pipeline(
            "vs_ratsnest",
            &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<LineVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2],
            })],
        );
        let zeros = zero_offsets(&device, 1);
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
        let preview_view_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("preview view"),
            size: std::mem::size_of::<ViewUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let preview_view_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("preview view"),
            layout: &view_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: preview_view_buffer.as_entire_binding(),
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
            zeros,
            zeros_needed: std::cell::Cell::new(1),
            view_buffer,
            view_group,
            preview_view_buffer,
            preview_view_group,
            layer_layout,
            layer_buffer,
            layer_group,
            layer_capacity: 1,
            layer_stride,
            msaa,
            depth,
            meshes: HashMap::new(),
            mesh_generation: 0,
            orders: HashMap::new(),
            draws: None,
            emphasis: None,
            emphasis_generation: 0,
            emphasis_for: None,
            emphasis_built: HashMap::new(),
            emphasis_rebuilt: Vec::new(),
            scene_seen: None,
            emphasis_scene: None,
            emphasis_members: None,
            view_meshes: 0,
            group_boxes: None,
            group_box_builds: 0,
            image_stamps: Vec::new(),
            image_layers: HashMap::new(),
            image_pipeline,
            image_layout,
            image_sampler,
            images: HashMap::new(),
            image_uploads: 0,
            overlay: Overlay::default(),
            overlay_runs: None,
            ratsnest: Ratsnest::default(),
            ratsnest_generation: (0, 0),
            ratsnest_pipeline,
            static_lines: GpuLines::default(),
            static_key: None,
            dynamic_lines: GpuLines::default(),
            dynamic_key: None,
            ratsnest_uploads: (0, 0),
            ratsnest_ms: 0.0,
            layer_uploads: std::cell::Cell::new(0),
            uploaded_bytes: std::cell::Cell::new(0),
            buffer_limit: None,
            preview_meshes: HashMap::new(),
            preview_images: Vec::new(),
            hidden_images: HashSet::new(),
            preview_for: None,
            blanked: HashMap::new(),
            emphasis_hidden: (0, Vec::new()),
            theme: ColorTheme::kicad_default(),
        }
    }

    /// Sets the shapes drawn over the board, above every layer, from the next frame on. An
    /// empty overlay draws nothing.
    pub fn set_overlay(&mut self, overlay: Overlay) {
        if overlay != self.overlay {
            self.overlay = overlay;
            self.overlay_runs = None;
        }
    }

    /// Sets the ratsnest lines, drawn from the next frame on as the view options' `ratsnest`
    /// mode asks. Only the set of lines that changed is uploaded again: the dynamic lines
    /// alone during a drag.
    pub fn set_ratsnest(&mut self, ratsnest: Ratsnest) {
        let hidden = ratsnest.hidden_nets != self.ratsnest.hidden_nets;
        if hidden || ratsnest.lines != self.ratsnest.lines {
            self.ratsnest_generation.0 += 1;
        }
        if hidden || ratsnest.dynamic != self.ratsnest.dynamic {
            self.ratsnest_generation.1 += 1;
        }
        self.ratsnest = ratsnest;
    }

    /// Sets the dynamic lines alone, keeping the static ones: a drag's next step.
    pub fn set_dynamic_ratsnest(&mut self, dynamic: Vec<RatsnestLine>) {
        if dynamic != self.ratsnest.dynamic {
            self.ratsnest_generation.1 += 1;
            self.ratsnest.dynamic = dynamic;
        }
    }

    /// How long the last frame took to build and upload the ratsnest's lines, in
    /// milliseconds. Nothing to upload takes next to nothing.
    pub fn ratsnest_ms(&self) -> f64 {
        self.ratsnest_ms
    }

    /// For tests: how many times the static and the dynamic ratsnest lines have been uploaded.
    #[doc(hidden)]
    pub fn ratsnest_uploads(&self) -> (u64, u64) {
        self.ratsnest_uploads
    }

    /// Keeps the ratsnest's lines on the GPU built for the options, the shown layers and the
    /// highlighted net. The camera plays no part, so a pan or a zoom uploads nothing.
    /// With the ratsnest off (`RatsnestMode::None`) the static lines are those the local
    /// ratsnest tool switched on.
    fn update_ratsnest(&mut self, opts: &ViewOptions, visible: &LayerMask, emphasis: &Emphasis) {
        let start = crate::clock::now_ms();
        self.update_static_lines(opts, visible, emphasis);
        let key = (self.ratsnest_generation.1, opts.ratsnest_curved);
        if self.dynamic_key != Some(key) {
            let mesh = dynamic_mesh(&self.ratsnest, opts.ratsnest_curved);
            let count = mesh.indices.len() as u32;
            let limit = self.limit();
            self.dynamic_lines
                .write(&self.device, &self.queue, &mesh, count, limit);
            self.dynamic_key = Some(key);
            self.ratsnest_uploads.1 += 1;
        }
        self.ratsnest_ms = crate::clock::now_ms() - start;
    }

    /// The static lines' part of [`Renderer::update_ratsnest`].
    fn update_static_lines(
        &mut self,
        opts: &ViewOptions,
        visible: &LayerMask,
        emphasis: &Emphasis,
    ) {
        let shown = (opts.ratsnest == RatsnestMode::Visible).then(|| visible_copper(opts, visible));
        let current = self.static_key.as_ref().is_some_and(|k| {
            k.generation == self.ratsnest_generation.0
                && k.curved == opts.ratsnest_curved
                && k.off == (opts.ratsnest == RatsnestMode::None)
                && k.visible == shown
                && k.highlight.as_deref() == emphasis.net()
        });
        if !current {
            let key = StaticKey {
                generation: self.ratsnest_generation.0,
                curved: opts.ratsnest_curved,
                off: opts.ratsnest == RatsnestMode::None,
                visible: shown,
                highlight: emphasis.net().map(str::to_string),
            };
            let (mesh, plain) = static_mesh(&self.ratsnest, &key);
            let limit = self.limit();
            self.static_lines
                .write(&self.device, &self.queue, &mesh, plain, limit);
            self.static_key = Some(key);
            self.ratsnest_uploads.0 += 1;
        }
    }

    /// Writes the ratsnest's uniforms into the slots from `base`, for a draw list spanning
    /// `groups` layers. `dimStatic`: the static lines fade while there are dynamic lines or a
    /// highlighted net.
    fn write_ratsnest_uniforms(&mut self, base: usize, groups: u32, highlight: bool) {
        let dim = !self.ratsnest.dynamic.is_empty() || highlight;
        let colors = line_colors(self.theme.ratsnest, self.theme.background, dim);
        let slots = [colors.plain, colors.highlighted, colors.dynamic];
        for (k, color) in slots.into_iter().enumerate() {
            let uniform = LayerUniform {
                color: self.surface_color(color),
                depth: ratsnest_depth(k, groups),
                _pad: [0.0; 3],
            };
            self.queue.write_buffer(
                &self.layer_buffer,
                (base + k) as u64 * self.layer_stride,
                bytemuck::bytes_of(&uniform),
            );
        }
    }

    /// How many scene layer meshes, or their reflections or fill outlines, have been uploaded
    /// whole since the count was `mark`: a test counter (`uploads_since(0)` gives the count).
    pub fn uploads_since(&self, mark: u64) -> usize {
        self.layer_uploads.get().saturating_sub(mark) as usize
    }

    /// The bytes of meshes (vertices, their offsets and indices, of every kind of mesh) the
    /// renderer has written to the GPU since it was made, whole or in part: a test counter.
    pub fn uploaded_bytes(&self) -> u64 {
        self.uploaded_bytes.get()
    }

    /// For tests: caps the buffers the renderer makes at `limit` bytes (`None`: the device's
    /// limit), so meshes are cut into chunks as a much larger board's would be. Meshes already
    /// uploaded keep their chunks.
    #[doc(hidden)]
    pub fn set_buffer_limit(&mut self, limit: Option<u64>) {
        self.buffer_limit = limit;
    }

    /// The largest buffer the renderer makes.
    fn limit(&self) -> u64 {
        let device = self.device.limits().max_buffer_size;
        self.buffer_limit.map_or(device, |l| l.min(device))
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
        // The scene, zone display and side as last seen: unchanged, there is nothing to upload.
        let seen = (scene.generation(), opts.zone_display, opts.from_back);
        let fresh = self.scene_seen != Some(seen);
        if fresh {
            self.upload(scene);
            self.upload_images(scene);
        }
        if self.emphasis.as_ref() != Some(emphasis) {
            self.emphasis = Some(emphasis.clone());
            self.emphasis_generation += 1;
        }
        self.update_emphasis(scene, emphasis, opts.zone_display, opts.from_back);
        if fresh {
            if opts.zone_display == ZoneDisplay::Outline {
                self.update_borders(scene);
            } else {
                self.drop_view_meshes(|k| matches!(k, GpuKey::Borders(_)));
            }
            if opts.from_back {
                self.update_flipped(scene);
            } else {
                // Back to the front: the reflections go until the board is turned over again.
                self.drop_view_meshes(|k| matches!(k, GpuKey::Flipped(_)));
            }
            self.scene_seen = Some(seen);
        }
        self.update_preview(scene, emphasis, opts.zone_display, opts.from_back);
        self.update_blanks(scene);
        self.update_overlay(&camera);
        // The static lines are built as the mode asks; a drag's lines show in every mode.
        self.update_ratsnest(opts, visible, emphasis);
        let ratsnest = self.static_lines.count > 0 || self.dynamic_lines.count > 0;
        // Room for the overlay's and the ratsnest's uniforms after the draw list's and the
        // groups' boxes'.
        let overlay_slots = self.overlay_runs.as_ref().map_or(0, |o| o.runs.len());
        if let Some(d) = &self.draws {
            self.reserve_layer_uniforms(d.list.len() + 1 + overlay_slots + RATSNEST_SLOTS);
        }
        self.orders
            .entry(opts.active())
            .or_insert_with(|| draw_order(opts.active()));
        let key = DrawKey {
            opts: *opts,
            visible: *visible,
            net: emphasis.net().is_some(),
            emphasised: !emphasis.is_empty(),
            meshes: self.mesh_generation,
        };
        if self
            .draws
            .as_ref()
            .is_none_or(|d| d.key != key || d.theme != self.theme)
        {
            let draws = self.draw_list(&key);
            self.write_layer_uniforms(&draws.list, draws.groups);
            self.draws = Some(draws);
        }
        // The selected groups' boxes, drawn for this zoom above everything.
        self.update_group_boxes(scene, emphasis, &camera);
        if self
            .group_boxes
            .as_ref()
            .is_some_and(|b| !b.chunks.is_empty())
        {
            let (slot, groups) = self
                .draws
                .as_ref()
                .map_or((0, 0), |d| (d.list.len(), d.groups));
            let color = selected_color(self.theme.anchor, false);
            self.write_layer_uniform(slot, color, groups, groups);
        }
        // The overlay's runs, above the boxes, each nearer than the one before.
        let (overlay_base, groups) = self
            .draws
            .as_ref()
            .map_or((1, 0), |d| (d.list.len() + 1, d.groups));
        let colors: Vec<Color> = self
            .overlay_runs
            .as_ref()
            .map(|o| o.runs.iter().map(|(c, _)| *c).collect())
            .unwrap_or_default();
        for (k, color) in colors.iter().enumerate() {
            let uniform = LayerUniform {
                color: self.surface_color(*color),
                depth: overlay_depth(k, colors.len(), groups),
                _pad: [0.0; 3],
            };
            self.queue.write_buffer(
                &self.layer_buffer,
                (overlay_base + k) as u64 * self.layer_stride,
                bytemuck::bytes_of(&uniform),
            );
        }
        // The ratsnest's, after the overlay's.
        let ratsnest_base = overlay_base + colors.len();
        if ratsnest {
            self.write_ratsnest_uniforms(ratsnest_base, groups, emphasis.net().is_some());
        }
        self.write_view_uniform(&camera);
        // A drag preview's copies, drawn where the preview last drew them, shift on the GPU.
        let shift = scene.preview().map(|p| p.shift()).unwrap_or_default();
        let shifted = Camera {
            center_iu: (
                camera.center_iu.0 - f64::from(shift.x),
                camera.center_iu.1 - f64::from(shift.y),
            ),
            ..camera
        };
        let view = self.view_uniform(&shifted);
        self.queue
            .write_buffer(&self.preview_view_buffer, 0, bytemuck::bytes_of(&view));
        let scale = camera.view_scale();
        if self.zeros.size() < self.zeros_needed.get() * OFFSET_BYTES {
            self.zeros = zero_offsets(&self.device, self.zeros_needed.get());
        }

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
            // Which board pipeline is set: the stroke one (true) or the fill one.
            let mut bound = false;
            let pipelines = (&self.pipeline, &self.zeros);
            let list = self.draws.as_ref().map_or(&[][..], |d| &d.list[..]);
            for (k, draw) in list.iter().enumerate() {
                // A mesh with nothing to show at this zoom (net names zoomed out) is skipped
                // before anything is bound for it.
                let shows = |chunks: &[GpuChunk]| chunks.iter().any(|c| c.drawn(scale) > 0);
                let (mesh, previewed) = match draw.what {
                    What::Mesh(key) => {
                        let mesh = self.meshes.get(&key).filter(|m| shows(&m.chunks));
                        let previewed = self.preview_meshes.get(&key).filter(|c| shows(c));
                        if mesh.is_none() && previewed.is_none() {
                            continue;
                        }
                        (mesh, previewed)
                    }
                    What::Images(_) => (None, None),
                };
                let offset = (k as u64 * self.layer_stride) as u32;
                pass.set_bind_group(1, &self.layer_group, &[offset]);
                match draw.what {
                    What::Images(layer) => {
                        let images = self
                            .image_layers
                            .get(&layer)
                            .into_iter()
                            .flatten()
                            .filter(|stamp| !self.hidden_images.contains(stamp))
                            .filter_map(|stamp| self.images.get(stamp))
                            .map(|i| (i, false));
                        let moved = self
                            .preview_images
                            .iter()
                            .filter(|i| i.layer == layer)
                            .map(|i| (i, true));
                        for (image, previewed) in images.chain(moved) {
                            pass.set_pipeline(&self.image_pipeline);
                            bound = false;
                            if previewed {
                                pass.set_bind_group(0, &self.preview_view_group, &[]);
                            }
                            pass.set_bind_group(2, &image.group, &[]);
                            pass.set_vertex_buffer(0, image.vertices.slice(..));
                            pass.draw(0..6, 0..1);
                            if previewed {
                                pass.set_bind_group(0, &self.view_group, &[]);
                            }
                        }
                    }
                    What::Mesh(_) => {
                        if let Some(mesh) = mesh {
                            draw_chunks(&mut pass, &mesh.chunks, scale, &mut bound, pipelines);
                        }
                        // A preview's copies, after the layer's own and at its depth.
                        if let Some(chunks) = previewed {
                            pass.set_bind_group(0, &self.preview_view_group, &[]);
                            draw_chunks(&mut pass, chunks, scale, &mut bound, pipelines);
                            pass.set_bind_group(0, &self.view_group, &[]);
                        }
                    }
                }
            }
            // The ratsnest, above every layer: the static lines, plain and then the highlighted
            // net's, and the dynamic lines over them.
            if ratsnest {
                pass.set_pipeline(&self.ratsnest_pipeline);
                bound = false;
                let slot = |k: usize| ((ratsnest_base + k) as u64 * self.layer_stride) as u32;
                let lines = &self.static_lines;
                lines.draw(&mut pass, &self.layer_group, slot(0), 0..lines.plain);
                lines.draw(
                    &mut pass,
                    &self.layer_group,
                    slot(1),
                    lines.plain..lines.count,
                );
                let lines = &self.dynamic_lines;
                lines.draw(&mut pass, &self.layer_group, slot(2), 0..lines.count);
            }
            if let Some(chunks) = self
                .group_boxes
                .as_ref()
                .map(|b| &b.chunks[..])
                .filter(|c| !c.is_empty())
            {
                let offset = (list.len() as u64 * self.layer_stride) as u32;
                pass.set_bind_group(1, &self.layer_group, &[offset]);
                draw_chunks(&mut pass, chunks, scale, &mut bound, pipelines);
            }
            for (k, (_, chunks)) in self
                .overlay_runs
                .iter()
                .flat_map(|o| o.runs.iter())
                .enumerate()
            {
                let offset = ((list.len() + 1 + k) as u64 * self.layer_stride) as u32;
                pass.set_bind_group(1, &self.layer_group, &[offset]);
                draw_chunks(&mut pass, chunks, scale, &mut bound, pipelines);
            }
        }
        self.queue.submit([encoder.finish()]);
        if let Some(frame) = frame {
            self.queue.present(frame);
        }
        Ok(())
    }

    /// What a frame draws, back to front, for `key`. Each shown layer is one depth: its
    /// emphasised items first, in their emphasis colours, then the rest in the layer's colour
    /// faded for a net highlight or high contrast, which the emphasised items' triangles keep
    /// out by the depth test. Zone layers draw what the zone display mode asks for, and zone
    /// outlines draw with the board layer or, with fills hidden, the zone layer. A draw whose
    /// mesh shows nothing at the frame's zoom stays in the list and draws nothing.
    fn draw_list(&self, key: &DrawKey) -> Draws {
        let theme = &self.theme;
        let opts = &key.opts;
        let background = theme.background;
        let order = self.orders.get(&opts.active()).map_or(&[][..], |o| &o[..]);
        let mut list = Vec::new();
        let mut group = 0u32;
        for &layer in order {
            let start = list.len();
            let images = self.image_layers.contains_key(&layer)
                || self.preview_images.iter().any(|i| i.layer == layer);
            if images
                && key.visible.shows(layer)
                && let Some(c) =
                    layer_color(layer, theme.render_color(layer), opts, key.net, background)
            {
                list.push(Draw {
                    group,
                    color: c,
                    what: What::Images(layer),
                });
            }
            let parts = layer_parts(layer, opts.zone_display, opts.from_back);
            let parts = parts.iter().filter(|(part, _)| key.visible.shows(*part));
            if key.emphasised {
                for (part, _) in parts.clone() {
                    let base = theme.render_color(*part);
                    for class in [Class::Brightened, Class::Selected, Class::NetHighlight] {
                        let what = GpuKey::Emphasis(*part, class);
                        if self.has_mesh(&what) {
                            list.push(Draw {
                                group,
                                color: emphasis_color(class, *part, base),
                                what: What::Mesh(what),
                            });
                        }
                    }
                }
            }
            for (part, form) in parts {
                let what = match form {
                    Form::Plain => GpuKey::Layer(*part),
                    Form::Borders => GpuKey::Borders(*part),
                    Form::Flipped => GpuKey::Flipped(*part),
                };
                if !self.has_mesh(&what) {
                    continue;
                }
                let base = theme.render_color(*part);
                if let Some(c) = layer_color(*part, base, opts, key.net, background) {
                    list.push(Draw {
                        group,
                        color: c,
                        what: What::Mesh(what),
                    });
                }
            }
            if list.len() > start {
                group += 1;
            }
        }
        Draws {
            key: *key,
            theme: theme.clone(),
            list,
            groups: group,
        }
    }

    /// Keeps the emphasised items' meshes up to date: all of them again when the emphasis or
    /// the zone display mode changes, and a layer's alone when its scene mesh changes (as a
    /// net-name relayout changes the net-name layers and no others).
    fn update_emphasis(
        &mut self,
        scene: &Scene,
        emphasis: &Emphasis,
        zones: ZoneDisplay,
        from_back: bool,
    ) {
        self.emphasis_rebuilt.clear();
        if emphasis.is_empty() {
            if !self.emphasis_built.is_empty() {
                self.meshes
                    .retain(|k, _| !matches!(k, GpuKey::Emphasis(..)));
                self.emphasis_built.clear();
                self.mesh_generation += 1;
            }
            self.emphasis_scene = None;
            return;
        }
        let state = (self.emphasis_generation, zones, from_back);
        if self.emphasis_for != Some(state) {
            self.meshes
                .retain(|k, _| !matches!(k, GpuKey::Emphasis(..)));
            self.emphasis_built.clear();
            self.emphasis_for = Some(state);
            self.emphasis_scene = None;
            self.mesh_generation += 1;
        } else if self.emphasis_scene == Some(scene.generation()) {
            return;
        }
        self.emphasis_scene = Some(scene.generation());
        // A drag preview's items draw from its own meshes: the layers it hides items on, or
        // hid them on, are built again without them.
        let preview = scene.preview();
        let hidden = preview.map_or(0, |p| p.hidden_stamp());
        if self.emphasis_hidden.0 != hidden {
            let mut layers: Vec<RenderLayer> = preview
                .map(|p| p.hidden().iter().map(|(l, _)| *l).collect())
                .unwrap_or_default();
            layers.dedup();
            let old = std::mem::replace(&mut self.emphasis_hidden, (hidden, layers));
            for layer in old.1.iter().chain(&self.emphasis_hidden.1) {
                self.emphasis_built.remove(layer);
            }
        }
        // A group's members changed: what is emphasised changed with no mesh of theirs.
        let resolved = Resolved::new(scene, emphasis);
        let members = resolved.members();
        if self.emphasis_members.as_ref() != Some(&members) {
            if !self.emphasis_built.is_empty() {
                self.meshes
                    .retain(|k, _| !matches!(k, GpuKey::Emphasis(..)));
                self.emphasis_built.clear();
                self.mesh_generation += 1;
            }
            self.emphasis_members = Some(members);
        }
        // Layers the scene no longer has.
        let gone: Vec<RenderLayer> = self
            .emphasis_built
            .keys()
            .filter(|l| scene.mesh(**l).is_none())
            .copied()
            .collect();
        for layer in gone {
            self.emphasis_built.remove(&layer);
            self.drop_emphasis(layer);
        }
        let limit = self.limit();
        let layers: Vec<(RenderLayer, u64)> = scene
            .mesh_layers()
            .filter_map(|l| scene.mesh(l).map(|m| (l, m.stamp())))
            .filter(|(l, stamp)| self.emphasis_built.get(l) != Some(stamp))
            .collect();
        for (layer, stamp) in layers {
            self.drop_emphasis(layer);
            self.emphasis_built.insert(layer, stamp);
            self.emphasis_rebuilt.push(layer);
            let class = |o: &lf_board::ItemId, i: &lf_board::ItemId| {
                if preview.is_some_and(|p| p.moves(o) || p.moves(i)) {
                    None
                } else {
                    resolved.class(o, i)
                }
            };
            for (class, mesh, runs) in scene.emphasised(layer, &class, from_back) {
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
                    GpuKey::Emphasis(layer, class),
                    GpuMesh {
                        stamp,
                        chunks,
                        layout: None,
                        kept: None,
                        grown: None,
                    },
                );
                self.mesh_generation += 1;
            }
        }
    }

    /// Drops a layer's emphasis meshes.
    fn drop_emphasis(&mut self, layer: RenderLayer) {
        for class in [Class::Brightened, Class::Selected, Class::NetHighlight] {
            if self
                .meshes
                .remove(&GpuKey::Emphasis(layer, class))
                .is_some()
            {
                self.mesh_generation += 1;
            }
        }
    }

    /// Builds the text layers' reflections for a view from the back, again whenever a text
    /// layer's mesh changes.
    fn update_flipped(&mut self, scene: &Scene) {
        let limit = self.limit();
        let before = self.meshes.len();
        self.meshes.retain(|k, _| match k {
            GpuKey::Flipped(l) => scene.mesh(*l).is_some(),
            _ => true,
        });
        if self.meshes.len() != before {
            self.mesh_generation += 1;
        }
        let texts: Vec<RenderLayer> = scene
            .mesh_layers()
            .filter(|l| matches!(l, RenderLayer::SidelessText(_)))
            .collect();
        for layer in texts {
            let Some(stamp) = scene.mesh(layer).map(|m| m.stamp()) else {
                continue;
            };
            let key = GpuKey::Flipped(layer);
            if self.meshes.get(&key).is_some_and(|m| m.stamp == stamp) {
                continue;
            }
            // A layer whose texts are all gone keeps an empty mesh at its stamp, which draws
            // nothing and isn't reflected again every frame.
            let gpu = self.build_form(scene, key, stamp, limit);
            if self.meshes.insert(key, gpu).is_none() {
                self.mesh_generation += 1;
                self.view_meshes += 1;
            }
        }
    }

    /// Builds the zone layers' fill outlines for [`ZoneDisplay::Outline`], again whenever a
    /// zone layer's mesh changes.
    fn update_borders(&mut self, scene: &Scene) {
        let limit = self.limit();
        let before = self.meshes.len();
        self.meshes.retain(|k, _| match k {
            GpuKey::Borders(l) => scene.mesh(*l).is_some(),
            _ => true,
        });
        if self.meshes.len() != before {
            self.mesh_generation += 1;
        }
        let zones: Vec<RenderLayer> = scene
            .mesh_layers()
            .filter(|l| matches!(l, RenderLayer::Zone(_)))
            .collect();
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
            let stamp = mesh.stamp();
            let gpu = self.build_form(scene, key, stamp, limit);
            if self.meshes.insert(key, gpu).is_none() {
                self.mesh_generation += 1;
                self.view_meshes += 1;
            }
        }
    }

    /// Drops the meshes `which` picks, which a view option no longer asks for.
    fn drop_view_meshes(&mut self, which: impl Fn(&GpuKey) -> bool) {
        let before = self.meshes.len();
        if self.view_meshes == 0 {
            return;
        }
        self.meshes.retain(|k, _| !which(k));
        self.view_meshes = self
            .meshes
            .keys()
            .filter(|k| matches!(k, GpuKey::Borders(_) | GpuKey::Flipped(_)))
            .count();
        if self.meshes.len() != before {
            self.mesh_generation += 1;
        }
    }

    /// Keeps the selected groups' boxes for the emphasis, the scene's meshes and the size the
    /// view gives their names, built again only when one of them changes.
    fn update_group_boxes(&mut self, scene: &Scene, emphasis: &Emphasis, camera: &Camera) {
        if emphasis.selected.is_empty() {
            self.group_boxes = None;
            return;
        }
        // The scene's generation covers a renamed group and a changed membership, which
        // change no mesh.
        // A drag preview's shift moves a dragged group's box without a new generation.
        let shift = scene.preview().map(|p| p.shift()).unwrap_or_default();
        let key = (
            self.emphasis_generation,
            scene.generation(),
            group_text_size(camera.iu_per_px),
            (shift.x, shift.y),
        );
        if self.group_boxes.as_ref().is_some_and(|b| b.key == key) {
            return;
        }
        let resolved = Resolved::new(scene, emphasis);
        let mesh = resolved.group_boxes(camera.iu_per_px, GROUP_TEXT_ERROR);
        let chunks = if mesh.indices.is_empty() {
            Vec::new()
        } else {
            let limit = self.limit();
            self.upload_chunks(&mesh.vertices, &mesh.offsets, &mesh.indices, limit)
        };
        self.group_boxes = Some(GroupBoxes { key, chunks });
        self.group_box_builds += 1;
    }

    /// Keeps the overlay's meshes built for the camera's zoom and side.
    fn update_overlay(&mut self, camera: &Camera) {
        if self.overlay.is_empty() {
            self.overlay_runs = None;
            return;
        }
        let key = (camera.iu_per_px.to_bits(), camera.mirrored);
        if self.overlay_runs.as_ref().is_some_and(|o| o.key == key) {
            return;
        }
        let limit = self.limit();
        let runs = self
            .overlay
            .runs(camera.iu_per_px, camera.mirrored)
            .into_iter()
            .map(|(color, mesh)| {
                let chunks =
                    self.upload_chunks(&mesh.vertices, &mesh.offsets, &mesh.indices, limit);
                (color, chunks)
            })
            .collect();
        self.overlay_runs = Some(OverlayRuns { key, runs });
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
        let before = self.meshes.len();
        self.meshes.retain(|key, _| match key {
            GpuKey::Layer(layer) => scene.mesh(*layer).is_some(),
            _ => true,
        });
        if self.meshes.len() != before {
            self.mesh_generation += 1;
        }
        let limit = self.limit();
        for layer in scene.mesh_layers() {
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
                if self.meshes.remove(&key).is_some() {
                    self.mesh_generation += 1;
                }
                continue;
            }
            let stamp = mesh.stamp();
            if self.patch(key, mesh, stamp) {
                continue;
            }
            let gpu = self.build_form(scene, key, stamp, limit);
            if self.meshes.insert(key, gpu).is_none() {
                self.mesh_generation += 1;
            }
        }
    }

    /// Whether a draw of `key` has anything to draw from: the scene's mesh or a preview's.
    fn has_mesh(&self, key: &GpuKey) -> bool {
        self.meshes.contains_key(key) || self.preview_meshes.contains_key(key)
    }

    /// A scene layer's GPU form `key` (its mesh, the reflection of its texts or the outlines
    /// of its fills, a span at a time) built from the scene at `stamp`, with how runs of the
    /// layer mesh's indices lie in it. Counted in [`Renderer::uploads_since`].
    fn build_form(&self, scene: &Scene, key: GpuKey, stamp: u64, limit: u64) -> GpuMesh {
        let empty = GpuMesh {
            stamp,
            chunks: Vec::new(),
            layout: None,
            kept: None,
            grown: None,
        };
        let (GpuKey::Layer(layer) | GpuKey::Flipped(layer) | GpuKey::Borders(layer)) = key else {
            return empty;
        };
        let Some(mesh) = scene.mesh(layer) else {
            return empty;
        };
        self.layer_uploads.set(self.layer_uploads.get() + 1);
        // A layer's mesh that keeps track of its changes goes up with room to grow.
        if matches!(key, GpuKey::Layer(_))
            && mesh.base() != 0
            && !mesh.has_lods()
            && let Some(gpu) = self.upload_with_room(mesh, stamp, limit)
        {
            return gpu;
        }
        let (chunks, kept, layout) = match key {
            GpuKey::Layer(_) => match mesh.lod_runs() {
                None => {
                    let (chunks, kept) = self.upload_form(
                        mesh.vertices(),
                        mesh.offsets(),
                        mesh.indices(),
                        None,
                        limit,
                    );
                    (chunks, kept, Layout::Order(IndexOrder::Mesh))
                }
                Some(LodRuns { indices, runs }) => {
                    let (chunks, kept) = self.upload_form(
                        mesh.vertices(),
                        mesh.offsets(),
                        &indices,
                        Some(runs),
                        limit,
                    );
                    (chunks, kept, Layout::Order(IndexOrder::Lod))
                }
            },
            GpuKey::Flipped(_) => {
                let Some(flipped) = scene.flipped(layer).filter(|m| !m.indices.is_empty()) else {
                    return empty;
                };
                let (chunks, kept) = self.upload_form(
                    &flipped.vertices,
                    &flipped.offsets,
                    &flipped.indices,
                    None,
                    limit,
                );
                (chunks, kept, Layout::Order(IndexOrder::Live))
            }
            _ => {
                let (borders, spans) = mesh.borders_by_span();
                if borders.indices.is_empty() {
                    return empty;
                }
                let (chunks, kept) = self.upload_form(
                    &borders.vertices,
                    &borders.offsets,
                    &borders.indices,
                    None,
                    limit,
                );
                // Restoring an outline's run needs its indices: they aren't the mesh's.
                let kept = kept.or_else(|| Some(vec![borders.indices]));
                (chunks, kept, Layout::Spans(spans))
            }
        };
        GpuMesh {
            stamp,
            chunks,
            layout: Some(layout),
            kept,
            grown: None,
        }
    }

    /// A scene layer's mesh as one chunk in buffers with room to grow, or `None` when that
    /// room doesn't fit in a buffer.
    fn upload_with_room(&self, mesh: &LayerMesh, stamp: u64, limit: u64) -> Option<GpuMesh> {
        let (vertices, indices) = (mesh.vertices().len(), mesh.indices().len());
        let room = (room_for(vertices), room_for(indices));
        if !mesh_split::fits(room.0, room.1, limit) {
            return None;
        }
        let chunk = self.upload_chunk_in(mesh.vertices(), mesh.offsets(), mesh.indices(), room);
        Some(GpuMesh {
            stamp,
            chunks: vec![chunk],
            layout: Some(Layout::Order(IndexOrder::Mesh)),
            kept: None,
            grown: Some(Grown {
                base: mesh.base(),
                blanked: mesh.blanked_count(),
                vertex_room: room.0 as u32,
                index_room: room.1 as u32,
            }),
        })
    }

    /// Brings the GPU form of a scene layer's mesh `key` up to `mesh` at `stamp` by writing
    /// only the triangles added since it was uploaded and the runs blanked since, when its
    /// buffers have room and the mesh changed in no other way. Gives whether it did; if not,
    /// the mesh has to be uploaded whole.
    fn patch(&mut self, key: GpuKey, mesh: &LayerMesh, stamp: u64) -> bool {
        let Some(gpu) = self.meshes.get(&key) else {
            return false;
        };
        let (Some(grown), [chunk]) = (&gpu.grown, &gpu.chunks[..]) else {
            return false;
        };
        let Some(blanked) = mesh.blanked_since(grown.base, grown.blanked) else {
            return false;
        };
        let (v0, i0) = (chunk.vertex_count as usize, chunk.count as usize);
        let (v1, i1) = (mesh.vertices().len(), mesh.indices().len());
        if v1 < v0
            || i1 < i0
            || v1 > grown.vertex_room as usize
            || i1 > grown.index_room as usize
            || mesh.has_lods()
        {
            return false;
        }
        // Strokes added to a chunk of fills alone need offsets it doesn't have.
        let offsets = mesh.offsets();
        let fits_offsets = match &chunk.offsets {
            Some(_) => offsets.len() == v1,
            None => offsets
                .get(v0..)
                .is_none_or(|o| o.iter().all(|o| *o == NO_OFFSET)),
        };
        if !fits_offsets {
            return false;
        }
        let blanked = blanked.to_vec();
        // A drag preview's blanks are put back first: what changed is written over them, and
        // the preview blanks its runs again in the mesh as it is now.
        if let Some(old) = self.blanked.remove(&key) {
            self.unblank(key, old);
        }
        let Some(gpu) = self.meshes.get_mut(&key) else {
            return false;
        };
        let chunk = &mut gpu.chunks[0];
        let mut written = 0u64;
        let queue = &self.queue;
        let mut put = |buffer: &wgpu::Buffer, offset: u64, bytes: &[u8]| {
            if !bytes.is_empty() {
                queue.write_buffer(buffer, offset, bytes);
                written += bytes.len() as u64;
            }
        };
        put(
            &chunk.vertices,
            (v0 * VERTEX_BYTES) as u64,
            bytemuck::cast_slice(&mesh.vertices()[v0..v1]),
        );
        if let Some(buffer) = &chunk.offsets {
            put(
                buffer,
                v0 as u64 * OFFSET_BYTES,
                bytemuck::cast_slice(&offsets[v0..v1]),
            );
        }
        put(
            &chunk.indices,
            (i0 * INDEX_BYTES) as u64,
            bytemuck::cast_slice(&mesh.indices()[i0..i1]),
        );
        // Runs blanked among the indices held; those added since went up as they are now.
        for (from, to) in blanked {
            let to = (to as usize).min(i0);
            let from = from as usize;
            if from < to {
                put(
                    &chunk.indices,
                    (from * INDEX_BYTES) as u64,
                    bytemuck::cast_slice(&mesh.indices()[from..to]),
                );
            }
        }
        chunk.vertex_count = v1 as u32;
        chunk.count = i1 as u32;
        if chunk.offsets.is_none() {
            self.zeros_needed
                .set(self.zeros_needed.get().max(v1 as u64));
        }
        if let Some(grown) = &mut gpu.grown {
            grown.blanked = mesh.blanked_count();
        }
        gpu.stamp = stamp;
        self.uploaded_bytes.set(self.uploaded_bytes.get() + written);
        true
    }

    /// A mesh as one chunk (with its levels of detail `runs`, if any), or as several when it
    /// is too big for one buffer, with each chunk's indices kept, as they are numbered again.
    fn upload_form(
        &self,
        vertices: &[[f32; 2]],
        offsets: &[Offset],
        indices: &[u32],
        runs: Option<Vec<(f64, u32)>>,
        limit: u64,
    ) -> (Vec<GpuChunk>, Option<Vec<Vec<u32>>>) {
        if mesh_split::fits(vertices.len(), indices.len(), limit) {
            let mut chunk = self.upload_chunk(vertices, offsets, indices);
            chunk.lods = runs.unwrap_or_default();
            return (vec![chunk], None);
        }
        // Too big for one buffer: each level's run on its own, cut to fit.
        let runs = runs.unwrap_or_else(|| vec![(0.0, indices.len() as u32)]);
        let levels = runs.len() > 1 || runs.first().is_some_and(|(lod, _)| *lod != 0.0);
        let (mut chunks, mut kept) = (Vec::new(), Vec::new());
        let mut first = 0;
        for (lod, end) in runs {
            let run = &indices[first as usize..end as usize];
            first = end;
            for piece in mesh_split::split_mesh(vertices, offsets, run, limit) {
                let mut chunk = self.upload_chunk(&piece.vertices, &piece.offsets, &piece.indices);
                if levels {
                    chunk.lods = vec![(lod, chunk.count)];
                }
                chunks.push(chunk);
                kept.push(piece.indices);
            }
        }
        (chunks, Some(kept))
    }

    /// Keeps the drag preview's meshes built for the preview, the zone display mode, the side
    /// and the emphasis: its copies of each layer in the form the layer draws in, and their
    /// emphasised triangles.
    fn update_preview(
        &mut self,
        scene: &Scene,
        emphasis: &Emphasis,
        zones: ZoneDisplay,
        from_back: bool,
    ) {
        let key = scene
            .preview()
            .map(|p| (p.stamp(), zones, from_back, self.emphasis_generation));
        if key == self.preview_for {
            return;
        }
        self.preview_for = key;
        let before: HashSet<GpuKey> = self.preview_meshes.keys().copied().collect();
        let image_layers = |images: &[GpuImage]| -> HashSet<RenderLayer> {
            images.iter().map(|i| i.layer).collect()
        };
        let had_images = image_layers(&self.preview_images);
        self.preview_meshes.clear();
        self.preview_images.clear();
        self.hidden_images.clear();
        if let Some(preview) = scene.preview() {
            let limit = self.limit();
            let resolved = (!emphasis.is_empty()).then(|| Resolved::new(scene, emphasis));
            for (&layer, mesh) in preview.layers() {
                if mesh.indices().is_empty() {
                    continue;
                }
                let plain = |r: &Renderer| match mesh.lod_runs() {
                    None => r.upload_chunks(mesh.vertices(), mesh.offsets(), mesh.indices(), limit),
                    Some(LodRuns { indices, runs }) => {
                        r.upload_lod_chunks(mesh.vertices(), mesh.offsets(), &indices, runs, limit)
                    }
                };
                let built = match (layer, zones) {
                    (RenderLayer::Zone(_), ZoneDisplay::Hidden) => None,
                    (RenderLayer::Zone(_), ZoneDisplay::Outline) => {
                        // A span at a time, as the scene's layer draws them.
                        let (borders, _) = mesh.borders_by_span();
                        (!borders.indices.is_empty()).then(|| {
                            let chunks = self.upload_chunks(
                                &borders.vertices,
                                &borders.offsets,
                                &borders.indices,
                                limit,
                            );
                            (GpuKey::Borders(layer), chunks)
                        })
                    }
                    (RenderLayer::SidelessText(_), _) if from_back => {
                        preview.flipped(layer).map(|m| {
                            let chunks =
                                self.upload_chunks(&m.vertices, &m.offsets, &m.indices, limit);
                            (GpuKey::Flipped(layer), chunks)
                        })
                    }
                    _ => Some((GpuKey::Layer(layer), plain(self))),
                };
                if let Some((key, chunks)) = built {
                    self.preview_meshes.insert(key, chunks);
                }
                let Some(resolved) = &resolved else {
                    continue;
                };
                for (class, mesh, runs) in
                    preview.emphasised(layer, &|o, i| resolved.class(o, i), from_back)
                {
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
                    self.preview_meshes
                        .insert(GpuKey::Emphasis(layer, class), chunks);
                }
            }
            self.hidden_images = scene
                .images()
                .iter()
                .filter(|i| preview.moves(&i.owner))
                .map(|i| i.stamp)
                .collect();
            self.preview_images = preview
                .images()
                .iter()
                .filter_map(|i| self.upload_image(i))
                .collect();
        }
        let after: HashSet<GpuKey> = self.preview_meshes.keys().copied().collect();
        // The draw list has an images draw for each layer with images, the preview's included.
        if before != after || had_images != image_layers(&self.preview_images) {
            self.mesh_generation += 1;
        }
    }

    /// Blanks the runs of the scene's meshes a drag preview hides, in the index buffers they
    /// are in (each triangle made of vertex 0, which draws nothing), and puts back those it no
    /// longer hides. A run is blanked again after its mesh is uploaded again. No mesh's stamp
    /// changes, and nothing is uploaded whole: a mesh cut into chunks has each run written in
    /// the chunks it spans, and a zone layer's fill outlines, built a span at a time, have the
    /// hidden spans' outlines blanked.
    fn update_blanks(&mut self, scene: &Scene) {
        if self.blanked.is_empty() && scene.preview().is_none() {
            return;
        }
        let preview = scene.preview();
        let hidden = preview.map_or(0, |p| p.hidden_stamp());
        let mut runs: HashMap<RenderLayer, Vec<Range<u32>>> = HashMap::new();
        for (layer, run) in preview.map(|p| p.hidden()).unwrap_or_default() {
            runs.entry(*layer).or_default().push(run.clone());
        }
        let mut wanted: HashMap<GpuKey, u64> = HashMap::new();
        for layer in runs.keys() {
            for key in [
                GpuKey::Layer(*layer),
                GpuKey::Flipped(*layer),
                GpuKey::Borders(*layer),
            ] {
                if let Some(mesh) = self.meshes.get(&key) {
                    wanted.insert(key, mesh.stamp);
                }
            }
        }
        let keys: Vec<GpuKey> = self
            .blanked
            .keys()
            .chain(wanted.keys())
            .copied()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        for key in keys {
            let now = wanted.get(&key).copied();
            if let Some(b) = self.blanked.get(&key)
                && now == Some(b.stamp)
                && b.hidden == hidden
            {
                continue;
            }
            if let Some(old) = self.blanked.remove(&key) {
                self.unblank(key, old);
            }
            let (
                Some(stamp),
                GpuKey::Layer(layer) | GpuKey::Flipped(layer) | GpuKey::Borders(layer),
            ) = (now, key)
            else {
                continue;
            };
            let (Some(gpu), Some(mesh)) = (self.meshes.get(&key), scene.mesh(layer)) else {
                continue;
            };
            let mut writes = Vec::new();
            for (at, restore) in blank_runs(gpu, mesh, &runs[&layer]) {
                // A run may span chunks: each part is written in its own.
                let mut done = 0;
                while done < restore.len() {
                    let (k, local) = gpu.chunk_of(at + done as u32);
                    let Some(chunk) = gpu.chunks.get(k) else {
                        break;
                    };
                    let n = ((chunk.count - local) as usize).min(restore.len() - done);
                    let part = restore[done..done + n].to_vec();
                    self.queue.write_buffer(
                        &chunk.indices,
                        u64::from(local) * 4,
                        bytemuck::cast_slice(&vec![0u32; n]),
                    );
                    writes.push((k, local, part));
                    done += n;
                }
            }
            self.blanked.insert(
                key,
                Blanked {
                    stamp,
                    hidden,
                    writes,
                },
            );
        }
    }

    /// Puts back what `old` blanked in `key`'s mesh, unless the mesh was uploaded again since.
    fn unblank(&mut self, key: GpuKey, old: Blanked) {
        let Some(mesh) = self.meshes.get(&key).filter(|m| m.stamp == old.stamp) else {
            return;
        };
        for (k, at, restore) in &old.writes {
            if let Some(chunk) = mesh.chunks.get(*k) {
                self.queue.write_buffer(
                    &chunk.indices,
                    u64::from(*at) * 4,
                    bytemuck::cast_slice(restore),
                );
            }
        }
    }

    /// A mesh whose indices are in level-of-detail runs (see [`LodRuns`]), as one chunk with
    /// its levels, or a chunk per run when it is too big for one buffer.
    fn upload_lod_chunks(
        &self,
        vertices: &[[f32; 2]],
        offsets: &[Offset],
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
        if scene
            .images()
            .iter()
            .map(|i| i.stamp)
            .eq(self.image_stamps.iter().copied())
        {
            return;
        }
        self.image_stamps = scene.images().iter().map(|i| i.stamp).collect();
        self.mesh_generation += 1;
        let live: HashSet<u64> = self.image_stamps.iter().copied().collect();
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
        self.image_layers.clear();
        for image in scene.images() {
            if let Some(gpu) = self.images.get(&image.stamp) {
                self.image_layers
                    .entry(gpu.layer)
                    .or_default()
                    .push(image.stamp);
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
            (&self.device, &self.queue),
            "image vertices",
            bytemuck::cast_slice(&quad),
            0,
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
        offsets: &[Offset],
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

    fn upload_chunk(&self, vertices: &[[f32; 2]], offsets: &[Offset], indices: &[u32]) -> GpuChunk {
        self.upload_chunk_in(vertices, offsets, indices, (vertices.len(), indices.len()))
    }

    /// A chunk whose buffers have room for `room` vertices and indices, holding these.
    fn upload_chunk_in(
        &self,
        vertices: &[[f32; 2]],
        offsets: &[Offset],
        indices: &[u32],
        room: (usize, usize),
    ) -> GpuChunk {
        let (vertex_room, index_room) = (room.0.max(vertices.len()), room.1.max(indices.len()));
        // A chunk of fills alone keeps no offsets: it draws with the shared zeros.
        let strokes = offsets.len() == vertices.len() && offsets.iter().any(|o| *o != NO_OFFSET);
        let offsets = if strokes {
            Some(upload_buffer(
                (&self.device, &self.queue),
                "layer offsets",
                bytemuck::cast_slice(offsets),
                vertex_room as u64 * OFFSET_BYTES,
                wgpu::BufferUsages::VERTEX,
            ))
        } else {
            let needed = self.zeros_needed.get().max(vertex_room as u64);
            self.zeros_needed.set(needed);
            None
        };
        let bytes = (std::mem::size_of_val(vertices)
            + std::mem::size_of_val(indices)
            + offsets
                .as_ref()
                .map_or(0, |_| vertices.len() * OFFSET_BYTES as usize)) as u64;
        self.uploaded_bytes.set(self.uploaded_bytes.get() + bytes);
        GpuChunk {
            vertices: upload_buffer(
                (&self.device, &self.queue),
                "layer vertices",
                bytemuck::cast_slice(vertices),
                (vertex_room * VERTEX_BYTES) as u64,
                wgpu::BufferUsages::VERTEX,
            ),
            offsets,
            vertex_count: vertices.len() as u32,
            indices: upload_buffer(
                (&self.device, &self.queue),
                "layer indices",
                bytemuck::cast_slice(indices),
                (index_room * INDEX_BYTES) as u64,
                wgpu::BufferUsages::INDEX,
            ),
            count: indices.len() as u32,
            lods: Vec::new(),
        }
    }

    fn write_view_uniform(&mut self, camera: &Camera) {
        let view = self.view_uniform(camera);
        self.queue
            .write_buffer(&self.view_buffer, 0, bytemuck::bytes_of(&view));
    }

    /// The view uniform for `camera` at the frame's size.
    fn view_uniform(&self, camera: &Camera) -> ViewUniform {
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        let per_px = camera.iu_per_px.max(f64::MIN_POSITIVE);
        // Seen from the back, board X runs leftwards.
        let sx = if camera.mirrored { -1.0 } else { 1.0 };
        ViewUniform {
            center: [camera.center_iu.0 as f32, camera.center_iu.1 as f32],
            scale: [
                (sx * 2.0 / (w * per_px)) as f32,
                (-2.0 / (h * per_px)) as f32,
            ],
            half_px: (per_px / 2.0) as f32,
            _pad: [0.0; 3],
        }
    }

    /// Room for `needed` draws' uniforms.
    fn reserve_layer_uniforms(&mut self, needed: usize) {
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
            // The old buffer's uniforms are gone with it.
            self.draws = None;
        }
    }

    /// `LayerUniform` for a draw in `color` on layer `group` of `groups`. One more depth is
    /// kept above the last layer, for the selected groups' boxes.
    fn layer_uniform(&self, color: Color, group: u32, groups: u32) -> LayerUniform {
        LayerUniform {
            color: self.surface_color(color),
            // Later layers are nearer; a layer's draws share its depth.
            depth: 1.0 - (group as f32 + 1.0) / (groups as f32 + 3.0),
            _pad: [0.0; 3],
        }
    }

    /// Writes the uniforms of a draw list spanning `groups` layers, with a slot to spare
    /// after it for the groups' boxes, one for each of the overlay's runs and the ratsnest's.
    fn write_layer_uniforms(&mut self, list: &[Draw], groups: u32) {
        let overlay = self.overlay_runs.as_ref().map_or(0, |o| o.runs.len());
        self.reserve_layer_uniforms(list.len() + 1 + overlay + RATSNEST_SLOTS);
        let stride = self.layer_stride as usize;
        let mut bytes = vec![0u8; stride * list.len()];
        for (k, draw) in list.iter().enumerate() {
            let uniform = self.layer_uniform(draw.color, draw.group, groups);
            bytes[k * stride..k * stride + std::mem::size_of::<LayerUniform>()]
                .copy_from_slice(bytemuck::bytes_of(&uniform));
        }
        if !bytes.is_empty() {
            self.queue.write_buffer(&self.layer_buffer, 0, &bytes);
        }
    }

    /// Writes one draw's uniform, in slot `slot`.
    fn write_layer_uniform(&mut self, slot: usize, color: Color, group: u32, groups: u32) {
        let uniform = self.layer_uniform(color, group, groups);
        self.queue.write_buffer(
            &self.layer_buffer,
            slot as u64 * self.layer_stride,
            bytemuck::bytes_of(&uniform),
        );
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

/// A buffer holding `bytes` at its start, with room for `room` bytes, made without mapping it
/// at creation (some WebGPU implementations refuse that for small buffers): its size is
/// rounded up to the copy alignment, with a minimum of four bytes, and the data goes in with
/// `write_buffer`.
fn upload_buffer(
    (device, queue): (&wgpu::Device, &wgpu::Queue),
    label: &str,
    bytes: &[u8],
    room: u64,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    let size = (bytes.len() as u64)
        .max(room)
        .next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
        .max(wgpu::COPY_BUFFER_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    // Only what is held is written: the room after it stays unwritten until it is used.
    let held = (bytes.len() as u64)
        .next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
        .max(wgpu::COPY_BUFFER_ALIGNMENT);
    if held == bytes.len() as u64 {
        queue.write_buffer(&buffer, 0, bytes);
    } else {
        let mut padded = bytes.to_vec();
        padded.resize(held as usize, 0);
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

    /// A renderer whose test holds the GPU until it drops it. A device per test, made and
    /// dropped on parallel test threads, crashed Mesa's lavapipe on CI now and then (SIGSEGV),
    /// so the tests that draw take turns. The tests read the renderer's own state (its meshes,
    /// uploads and readback), so each still has a renderer of its own.
    #[cfg(not(target_arch = "wasm32"))]
    struct GpuRenderer {
        // Dropped before the turn ends: fields drop in order.
        renderer: Renderer,
        _turn: std::sync::MutexGuard<'static, ()>,
    }

    #[cfg(not(target_arch = "wasm32"))]
    impl std::ops::Deref for GpuRenderer {
        type Target = Renderer;
        fn deref(&self) -> &Renderer {
            &self.renderer
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    impl std::ops::DerefMut for GpuRenderer {
        fn deref_mut(&mut self) -> &mut Renderer {
            &mut self.renderer
        }
    }

    /// [`Renderer::new_offscreen`], once no other test holds the GPU.
    #[cfg(not(target_arch = "wasm32"))]
    fn offscreen(size: (u32, u32)) -> Result<GpuRenderer, RenderError> {
        static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let turn = GPU
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pollster::block_on(Renderer::new_offscreen(size)).map(|renderer| GpuRenderer {
            renderer,
            _turn: turn,
        })
    }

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
        let renderer = match offscreen((64, 64)) {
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
        let Ok(mut renderer) = offscreen((16, 16)) else {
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
        scene.update_items(&board, &lf_board::Flashing::default(), &[track]);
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
        scene.update_items(&board, &lf_board::Flashing::default(), &[img]);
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
        scene.update_items(&board, &lf_board::Flashing::default(), &[img]);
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

    /// With a net highlighted, a net-name relayout (`lay_out_now`) rebuilds the emphasis meshes
    /// of the name layers alone; the copper's stay as they were. A frame that changes
    /// nothing rebuilds none, and works out no new draw list.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_relayout_rebuilds_only_the_name_layers_emphasis() {
        use lf_board::{Board, BoardItem, Header, Kiid, PcbLayerId, Track};
        use lf_geom::{Vector2I, mm_to_iu};
        let mut board = Board::new(Header {
            version: 20261031,
            generator: "pcbnew".into(),
            generator_version: None,
        });
        for (k, y) in [(1u8, 0.0), (2, 40.0)] {
            let track = Track {
                start: Vector2I::new(mm_to_iu(-15.0), mm_to_iu(y)),
                end: Vector2I::new(mm_to_iu(15.0), mm_to_iu(y)),
                width: mm_to_iu(2.0),
                layer: PcbLayerId::F_CU,
                net: Some("GND".into()),
                ..Track::default()
            };
            board
                .add_item(Kiid::from_bytes([k; 16]), BoardItem::Track(track))
                .unwrap();
        }
        let mut scene = Scene::build(&board);
        let mut renderer = match offscreen((256, 64)) {
            Ok(renderer) => renderer,
            Err(why) => {
                let required = std::env::var("LEADFRAME_REQUIRE_RENDER")
                    .is_ok_and(|v| !v.is_empty() && v != "0");
                assert!(!required, "LEADFRAME_REQUIRE_RENDER is set but: {why}");
                return;
            }
        };
        let camera = |y: f64| Camera {
            center_iu: (0.0, mm_to_iu(y) as f64),
            iu_per_px: Camera::iu_per_px_at_scale(2.1),
            mirrored: false,
        };
        let gnd = Emphasis {
            highlight_net: Some("GND".into()),
            ..Emphasis::default()
        };
        let names = RenderLayer::TrackNetnames(PcbLayerId::F_CU);
        let copper = RenderLayer::Board(PcbLayerId::F_CU);
        let frame = |scene: &mut Scene, y: f64, renderer: &mut Renderer| {
            let c = camera(y);
            scene.lay_out_now(&board, c.viewport((256.0, 64.0)), 2.1);
            renderer
                .draw(scene, &c, &LayerMask::all(), &ViewOptions::default(), &gnd)
                .unwrap();
            renderer.emphasis_rebuilt.clone()
        };
        let first = frame(&mut scene, 0.0, &mut renderer);
        assert!(
            first.contains(&copper) && first.contains(&names),
            "{first:?}"
        );
        let copper_mesh = |r: &Renderer| {
            r.meshes
                .get(&GpuKey::Emphasis(copper, Class::NetHighlight))
                .map(|m| m.chunks[0].vertices.clone())
        };
        let before = copper_mesh(&renderer);
        assert!(before.is_some());

        // The same frame again: nothing to build.
        let generation = renderer.mesh_generation;
        assert!(frame(&mut scene, 0.0, &mut renderer).is_empty());
        assert_eq!(renderer.mesh_generation, generation);

        // A pan to the other track lays the names out again.
        let stamp = scene.mesh(names).map(|m| m.stamp());
        let moved = frame(&mut scene, 40.0, &mut renderer);
        assert_ne!(scene.mesh(names).map(|m| m.stamp()), stamp, "a relayout");
        assert_eq!(moved, vec![names]);
        assert_eq!(
            copper_mesh(&renderer),
            before,
            "the copper's emphasis is kept"
        );
    }

    fn test_renderer() -> Option<GpuRenderer> {
        match offscreen((128, 128)) {
            Ok(renderer) => Some(renderer),
            Err(why) => {
                let required = std::env::var("LEADFRAME_REQUIRE_RENDER")
                    .is_ok_and(|v| !v.is_empty() && v != "0");
                assert!(!required, "LEADFRAME_REQUIRE_RENDER is set but: {why}");
                None
            }
        }
    }

    fn test_board() -> lf_board::Board {
        lf_board::Board::new(lf_board::Header {
            version: 20261031,
            generator: "pcbnew".into(),
            generator_version: None,
        })
    }

    /// Seen from the back, a text layer's reflection follows the layer: when its last text is
    /// deleted it draws nothing more, and back on the front view the reflections are let go.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_deleted_text_leaves_no_reflection() {
        use lf_board::{BoardItem, Kiid, PcbLayerId, Text};
        let mut board = test_board();
        let mut text = Text::default();
        text.text.text = "GONE".into();
        text.text.attributes.size = lf_geom::Vector2I::new(1_000_000, 1_000_000);
        text.layer = PcbLayerId::CMTS_USER;
        let id = Kiid::from_bytes([1; 16]);
        board.add_item(id, BoardItem::Text(Box::new(text))).unwrap();
        let mut scene = Scene::build(&board);
        let Some(mut r) = test_renderer() else { return };
        let camera = Camera {
            center_iu: (0.0, 0.0),
            iu_per_px: 50_000.0,
            mirrored: false,
        };
        let back = ViewOptions {
            from_back: true,
            ..ViewOptions::default()
        };
        let none = Emphasis::default();
        let key = GpuKey::Flipped(RenderLayer::SidelessText(PcbLayerId::CMTS_USER));
        let drawn = |r: &Renderer| r.meshes.get(&key).is_some_and(|m| !m.chunks.is_empty());
        r.draw(&scene, &camera, &LayerMask::all(), &back, &none)
            .unwrap();
        assert!(drawn(&r), "the text is reflected");
        board.remove_item(&id);
        scene.update_items(&board, &lf_board::Flashing::default(), &[id]);
        r.draw(&scene, &camera, &LayerMask::all(), &back, &none)
            .unwrap();
        assert!(!drawn(&r), "the deleted text's reflection still draws");
        let pixels = r.read_pixels().unwrap();
        let bg = r
            .surface_color(r.theme.background)
            .map(|c| (c * 255.0).round() as u8);
        assert!(
            pixels.as_chunks::<4>().0.iter().all(|p| p[..3] == bg[..3]),
            "nothing is left on the frame"
        );
        r.draw(
            &scene,
            &camera,
            &LayerMask::all(),
            &ViewOptions::default(),
            &none,
        )
        .unwrap();
        assert!(!r.meshes.keys().any(|k| matches!(k, GpuKey::Flipped(_))));
    }

    /// A change that adds and removes items writes them into the layer's buffers, mid-drag too,
    /// and the frames after it are those a renderer drawing the scene afresh makes.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_change_written_in_place_draws_as_a_fresh_upload() {
        use lf_board::{BoardItem, Kiid, PcbLayerId, Track};
        use lf_geom::Vector2I;
        let track = |y: i32| {
            BoardItem::Track(Track {
                start: Vector2I::new(-2_000_000, y),
                end: Vector2I::new(2_000_000, y),
                width: 300_000,
                layer: PcbLayerId::F_CU,
                ..Track::default()
            })
        };
        let id = |n: u8| Kiid::from_bytes([n; 16]);
        let mut board = test_board();
        // Enough that taking one away leaves the layer uncompacted.
        for n in 1..=8u8 {
            board
                .add_item(id(n), track((i32::from(n) - 4) * 700_000))
                .unwrap();
        }
        let mut scene = Scene::build(&board);
        let Some(mut r) = test_renderer() else { return };
        let camera = Camera {
            center_iu: (0.0, 0.0),
            iu_per_px: 50_000.0,
            mirrored: false,
        };
        let (opts, none) = (ViewOptions::default(), Emphasis::default());
        let draw = |r: &mut Renderer, scene: &Scene| {
            r.draw(scene, &camera, &LayerMask::all(), &opts, &none)
                .unwrap();
            r.read_pixels().unwrap()
        };
        draw(&mut r, &scene);
        // Track 1 is dragged; track 2 goes and track 9 comes while it is.
        scene.set_preview(&board, &[id(1)], Vector2I::new(0, 500_000));
        draw(&mut r, &scene);
        let mark = r.uploads_since(0) as u64;
        board.remove_item(&id(2));
        board.add_item(id(9), track(350_000)).unwrap();
        let flashing = lf_board::Flashing::default();
        scene.update_items(&board, &flashing, &[id(2), id(9)]);
        // And the drag moves on to track 3 before the frame: track 1 draws where it is again.
        scene.set_preview(&board, &[id(3)], Vector2I::new(0, 500_000));
        let previewed = draw(&mut r, &scene);
        assert_eq!(r.uploads_since(mark), 0, "the change went up whole");
        scene.clear_preview();
        let dropped = draw(&mut r, &scene);
        // The same board in a scene of its own goes up whole.
        let mut fresh = Scene::build(&board);
        assert_eq!(dropped, draw(&mut r, &fresh), "after the drag");
        fresh.set_preview(&board, &[id(3)], Vector2I::new(0, 500_000));
        assert_eq!(previewed, draw(&mut r, &fresh), "mid-drag");
    }

    /// A layer patched over many small change sets, as drawing sends them one shape at a time,
    /// draws what a renderer given the same board afresh draws: while the spare room lasts,
    /// when it runs out and the layer goes up again in a bigger buffer, and after the layer is
    /// compacted.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_layer_patched_many_times_draws_as_a_fresh_upload() {
        use lf_board::{BoardItem, Kiid, PcbLayerId, Track};
        use lf_geom::Vector2I;
        // A short track in one of the cells of a 20 by 20 grid that fills the view. Every third
        // is thinner than a pixel, so the shader widens it by its offsets: those the patches
        // write show up in the pixels.
        let track = |n: u32| {
            let (col, row) = ((n % 20) as i32, ((n / 20) % 20) as i32);
            let (x, y) = (-2_900_000 + col * 300_000, -2_900_000 + row * 300_000);
            BoardItem::Track(Track {
                start: Vector2I::new(x, y),
                end: Vector2I::new(x + 150_000, y + 60_000 * (n as i32 % 3)),
                width: if n.is_multiple_of(3) { 20_000 } else { 100_000 },
                layer: PcbLayerId::F_CU,
                ..Track::default()
            })
        };
        let id = |n: u32| {
            let mut bytes = [0u8; 16];
            bytes[..4].copy_from_slice(&n.to_le_bytes());
            bytes[15] = 1;
            Kiid::from_bytes(bytes)
        };
        let mut board = test_board();
        for n in 0..8 {
            board.add_item(id(n), track(n)).unwrap();
        }
        let mut scene = Scene::build(&board);
        let Some(mut r) = test_renderer() else {
            println!("skipping the patched layer: no adapter");
            return;
        };
        // The fresh renderer shares the incremental one's turn on the GPU.
        let mut fresh = pollster::block_on(Renderer::new_offscreen((128, 128))).unwrap();
        let camera = Camera {
            center_iu: (0.0, 0.0),
            iu_per_px: 50_000.0,
            mirrored: false,
        };
        let (opts, none) = (ViewOptions::default(), Emphasis::default());
        let draw = |r: &mut Renderer, scene: &Scene| {
            r.draw(scene, &camera, &LayerMask::all(), &opts, &none)
                .unwrap();
            r.read_pixels().unwrap()
        };
        let flashing = lf_board::Flashing::default();
        draw(&mut r, &scene);
        // Each change set drawn: whether it was written in place.
        let mut written = Vec::new();
        let mut check = |r: &mut Renderer, scene: &Scene, board: &lf_board::Board, what: &str| {
            let mark = r.uploads_since(0) as u64;
            let pixels = draw(r, scene);
            written.push(r.uploads_since(mark) == 0);
            assert!(
                pixels == draw(&mut fresh, &Scene::build(board)),
                "{what} draws as a fresh upload"
            );
        };
        // One track a change set, with one taken away now and then, which blanks it in place.
        for n in 8..360 {
            board.add_item(id(n), track(n)).unwrap();
            let mut changed = vec![id(n)];
            if n % 10 == 0 {
                board.remove_item(&id(n - 5));
                changed.push(id(n - 5));
            }
            scene.update_items(&board, &flashing, &changed);
            check(&mut r, &scene, &board, &format!("track {n}"));
        }
        // Taking away half the tracks compacts the layer; the change sets after it patch it.
        let gone: Vec<_> = (0..360)
            .filter(|n| n % 2 == 0)
            .map(id)
            .filter(|id| board.remove_item(id).is_some())
            .collect();
        scene.update_items(&board, &flashing, &gone);
        check(&mut r, &scene, &board, "the compaction");
        for n in 360..380 {
            board.add_item(id(n), track(n)).unwrap();
            scene.update_items(&board, &flashing, &[id(n)]);
            check(
                &mut r,
                &scene,
                &board,
                &format!("track {n} after the compaction"),
            );
        }
        let (grown, compacted, after) = (&written[..352], written[352], &written[353..]);
        assert!(
            grown.iter().any(|w| *w),
            "some change sets were written in place"
        );
        assert!(
            grown.iter().any(|w| !*w),
            "the spare room ran out and the layer went up again"
        );
        assert!(!compacted, "the compacted layer went up whole");
        assert!(after.iter().all(|w| *w), "the compacted layer was patched");
    }

    /// A selected group's box is built once for a selection and zoom, not every frame.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn group_boxes_are_built_once() {
        use lf_board::{BoardItem, Group, Kiid, PcbLayerId, Track};
        use lf_geom::Vector2I;
        let mut board = test_board();
        let track = Track {
            start: Vector2I::new(-2_000_000, 0),
            end: Vector2I::new(2_000_000, 0),
            width: 200_000,
            layer: PcbLayerId::F_CU,
            ..Track::default()
        };
        let member = Kiid::from_bytes([1; 16]);
        board.add_item(member, BoardItem::Track(track)).unwrap();
        let group = Group {
            members: vec![member],
            ..Group::default()
        };
        let gid = Kiid::from_bytes([2; 16]);
        board
            .add_item(gid, BoardItem::Group(Box::new(group)))
            .unwrap();
        let scene = Scene::build(&board);
        let Some(mut r) = test_renderer() else { return };
        let camera = Camera {
            center_iu: (0.0, 0.0),
            iu_per_px: 50_000.0,
            mirrored: false,
        };
        let selected = Emphasis {
            selected: [gid].into_iter().collect(),
            ..Emphasis::default()
        };
        for _ in 0..3 {
            r.draw(
                &scene,
                &camera,
                &LayerMask::all(),
                &ViewOptions::default(),
                &selected,
            )
            .unwrap();
        }
        assert_eq!(r.group_box_builds, 1);
        assert!(r.group_boxes.as_ref().is_some_and(|b| !b.chunks.is_empty()));
        // A zoom that changes the name's size builds them again.
        let zoomed = Camera {
            iu_per_px: 5_000.0,
            ..camera
        };
        r.draw(
            &scene,
            &zoomed,
            &LayerMask::all(),
            &ViewOptions::default(),
            &selected,
        )
        .unwrap();
        assert_eq!(r.group_box_builds, 2);
        r.draw(
            &scene,
            &zoomed,
            &LayerMask::all(),
            &ViewOptions::default(),
            &Emphasis::default(),
        )
        .unwrap();
        assert!(r.group_boxes.is_none());
    }

    /// A board of tracks across the view at `ys` (mm), all in one group, and the group's id.
    fn grouped_tracks(ys: &[f64]) -> (lf_board::Board, lf_board::Kiid) {
        use lf_board::{BoardItem, Group, Kiid, PcbLayerId, Track};
        use lf_geom::Vector2I;
        let mut board = test_board();
        let mut members = Vec::new();
        for (k, y) in ys.iter().enumerate() {
            let y = (y * 1e6) as i32;
            let track = Track {
                start: Vector2I::new(-2_000_000, y),
                end: Vector2I::new(2_000_000, y),
                width: 200_000,
                layer: PcbLayerId::F_CU,
                ..Track::default()
            };
            let id = Kiid::from_bytes([k as u8 + 1; 16]);
            board.add_item(id, BoardItem::Track(track)).unwrap();
            members.push(id);
        }
        let group = Group {
            name: "G".into(),
            members,
            ..Group::default()
        };
        let gid = Kiid::from_bytes([0xee; 16]);
        board
            .add_item(gid, BoardItem::Group(Box::new(group)))
            .unwrap();
        (board, gid)
    }

    fn edit_group(
        board: &mut lf_board::Board,
        gid: lf_board::Kiid,
        edit: impl Fn(&mut lf_board::Group),
    ) {
        let Some(lf_board::BoardItem::Group(g)) = board.item(&gid) else {
            panic!("no group");
        };
        let mut g = g.clone();
        edit(&mut g);
        board
            .replace_item(&gid, lf_board::BoardItem::Group(g))
            .unwrap();
    }

    const TEST_CAMERA: Camera = Camera {
        center_iu: (0.0, 0.0),
        iu_per_px: 50_000.0,
        mirrored: false,
    };

    /// Renaming a selected group changes no mesh, but its name tab is drawn again.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_renamed_group_builds_its_box_again() {
        let (mut board, gid) = grouped_tracks(&[0.0]);
        let mut scene = Scene::build(&board);
        let Some(mut r) = test_renderer() else { return };
        let selected = Emphasis {
            selected: [gid].into_iter().collect(),
            ..Emphasis::default()
        };
        let all = LayerMask::all();
        let opts = ViewOptions::default();
        r.draw(&scene, &TEST_CAMERA, &all, &opts, &selected)
            .unwrap();
        assert_eq!(r.group_box_builds, 1);
        edit_group(&mut board, gid, |g| g.name = "A much longer name".into());
        scene.update_items(&board, &lf_board::Flashing::default(), &[gid]);
        r.draw(&scene, &TEST_CAMERA, &all, &opts, &selected)
            .unwrap();
        assert_eq!(r.group_box_builds, 2, "the renamed group's box is stale");
    }

    /// A track taken out of a selected group is no longer drawn selected, though no mesh
    /// changed: the frame matches a fresh renderer's.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_track_leaving_a_selected_group_loses_its_emphasis() {
        let (mut board, gid) = grouped_tracks(&[-1.0, 1.0]);
        let mut scene = Scene::build(&board);
        let Some(mut r) = test_renderer() else { return };
        // A second renderer in the same turn, which this test holds already.
        let Ok(mut fresh) = pollster::block_on(Renderer::new_offscreen((128, 128))) else {
            return;
        };
        let selected = Emphasis {
            selected: [gid].into_iter().collect(),
            ..Emphasis::default()
        };
        let all = LayerMask::all();
        let opts = ViewOptions::default();
        r.draw(&scene, &TEST_CAMERA, &all, &opts, &selected)
            .unwrap();
        let before = r.read_pixels().unwrap();
        let second = lf_board::Kiid::from_bytes([2; 16]);
        edit_group(&mut board, gid, |g| g.members.retain(|m| *m != second));
        scene.update_items(&board, &lf_board::Flashing::default(), &[gid]);
        r.draw(&scene, &TEST_CAMERA, &all, &opts, &selected)
            .unwrap();
        let after = r.read_pixels().unwrap();
        fresh
            .draw(&scene, &TEST_CAMERA, &all, &opts, &selected)
            .unwrap();
        let expected = fresh.read_pixels().unwrap();
        assert_ne!(before, expected, "the edit changes the frame");
        assert!(
            after == expected,
            "the track left the group but still draws selected"
        );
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
        scene.lay_out_now(&board, at(2.1).viewport((256.0, 64.0)), 2.1);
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
            let mut renderer = match offscreen((256, 64)) {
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

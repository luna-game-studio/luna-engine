//! The debug draw overlay: world-space lines, triangles, text and retained triangle batches,
//! drawn over the lit frame and depth tested against the scene (or not).
//!
//! [`DebugDraw`] is a World resource. Lines, triangles, text and batch draws are immediate: the
//! render system draws them with the next frame and then clears them, so callers add them every
//! frame. Batches stay until destroyed. An empty overlay adds nothing to the frame.

use glam::{Mat4, Vec3};
use luna_render_graph::{Access, BufferId, PassKind, RenderGraph, TextureId};
use luna_rhi::*;

use crate::bindless::{Binder, Layout};
use crate::gpu::{GpuBuffer, LIGHTING_KINDS, OUTPUT_FORMAT, Variants, compute};
use crate::shaders;

/// A batch made with [`DebugDraw::create_batch`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DebugBatchId(u32);

/// A vertex of a batch, in the batch's local space; `color` is sRGB RGBA8.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DebugDrawVertex {
    pub position: Vec3,
    pub color: [u8; 4],
}

/// Which side of a batch's triangles is not drawn (front faces are counter clockwise).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DebugCull {
    Back,
    Front,
    #[default]
    None,
}

/// A vertex as the shader reads it: position bits, then the color.
pub(crate) type Packed = [u32; 4];

fn pack(p: Vec3, color: [u8; 4]) -> Packed {
    [
        p.x.to_bits(),
        p.y.to_bits(),
        p.z.to_bits(),
        u32::from_le_bytes(color),
    ]
}

fn position(p: Packed) -> Vec3 {
    Vec3::new(
        f32::from_bits(p[0]),
        f32::from_bits(p[1]),
        f32::from_bits(p[2]),
    )
}

struct Text {
    position: Vec3,
    text: String,
    color: [u8; 4],
    height: f32,
    depth_test: bool,
}

#[derive(Clone, Copy)]
struct BatchDraw {
    id: DebugBatchId,
    world_from_local: Mat4,
    color: [u8; 4],
    cull: DebugCull,
    wireframe: bool,
    depth_test: bool,
    cast_shadow: bool,
}

struct Batch {
    vertices: Vec<Packed>,
    triangles: Vec<u32>,
    /// The triangles' edges, two indices each, for wireframe draws.
    lines: Vec<u32>,
    /// Local space bounds of the vertices: min, max.
    bounds: [Vec3; 2],
}

/// Debug geometry for the next frame. Colors are sRGB RGBA8, alpha blended in sRGB-encoded
/// values; triangles are flat shaded by their facing, lines and text are not.
/// Depth-tested items are hidden behind the scene. Triangles and batch draws can also cast a
/// shadow from the first directional light onto the scene.
#[derive(Default)]
pub struct DebugDraw {
    /// Vertex pairs, without and with depth test.
    lines: [Vec<Packed>; 2],
    /// Vertex triples, indexed by [`triangle_list`].
    triangles: [Vec<Packed>; 4],
    texts: Vec<Text>,
    draws: Vec<BatchDraw>,
    /// Ids are never reused; a destroyed batch leaves `None`.
    batches: Vec<Option<Batch>>,
    live_batches: usize,
    /// Changes whenever a batch is created or destroyed.
    generation: u64,
    /// Counts `clear` calls: the frames a consumer took.
    cleared: u64,
}

impl DebugDraw {
    pub fn line(&mut self, from: Vec3, to: Vec3, color: [u8; 4], depth_test: bool) {
        let l = &mut self.lines[depth_test as usize];
        l.push(pack(from, color));
        l.push(pack(to, color));
    }

    /// A triangle whose front is counter clockwise; both sides are drawn.
    pub fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: [u8; 4], depth_test: bool) {
        let t = &mut self.triangles[triangle_list(depth_test, false)];
        t.extend([a, b, c].map(|p| pack(p, color)));
    }

    /// [`triangle`](Self::triangle) that also casts a shadow from the first directional light
    /// onto the scene.
    pub fn triangle_casting_shadow(
        &mut self,
        a: Vec3,
        b: Vec3,
        c: Vec3,
        color: [u8; 4],
        depth_test: bool,
    ) {
        let t = &mut self.triangles[triangle_list(depth_test, true)];
        t.extend([a, b, c].map(|p| pack(p, color)));
    }

    /// Text facing the camera, `height` meters tall, starting at `position` (its lower left
    /// corner), drawn over the scene. Characters outside printable ASCII show as `?`.
    pub fn text(&mut self, position: Vec3, text: &str, color: [u8; 4], height: f32) {
        self.push_text(position, text, color, height, false);
    }

    /// [`text`](Self::text) hidden where the scene is in front of it.
    pub fn text_depth_tested(&mut self, position: Vec3, text: &str, color: [u8; 4], height: f32) {
        self.push_text(position, text, color, height, true);
    }

    fn push_text(&mut self, position: Vec3, text: &str, color: [u8; 4], height: f32, depth: bool) {
        self.texts.push(Text {
            position,
            text: text.to_owned(),
            color,
            height,
            depth_test: depth,
        });
    }

    /// Keeps triangles `indices[3 i..3 i + 3]` of `vertices` until destroyed. Panics when an
    /// index names no vertex or the index count is not a multiple of 3.
    pub fn create_batch(&mut self, vertices: &[DebugDrawVertex], indices: &[u32]) -> DebugBatchId {
        assert!(
            indices.len().is_multiple_of(3),
            "{} indices are no whole triangles",
            indices.len()
        );
        if let Some(&bad) = indices.iter().find(|&&i| i as usize >= vertices.len()) {
            panic!("index {bad} of a batch with {} vertices", vertices.len());
        }
        let lines = indices
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[a, b, c]| [a, b, b, c, c, a])
            .collect();
        let bounds = vertices.iter().fold(
            [Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)],
            |[min, max], v| [min.min(v.position), max.max(v.position)],
        );
        self.batches.push(Some(Batch {
            vertices: vertices.iter().map(|v| pack(v.position, v.color)).collect(),
            triangles: indices.to_vec(),
            lines,
            bounds,
        }));
        self.live_batches += 1;
        self.generation += 1;
        DebugBatchId(self.batches.len() as u32 - 1)
    }

    /// Frees a batch; drawing it afterwards draws nothing.
    pub fn destroy_batch(&mut self, id: DebugBatchId) {
        if let Some(slot) = self.batches.get_mut(id.0 as usize)
            && slot.take().is_some()
        {
            self.live_batches -= 1;
            self.generation += 1;
        }
    }

    /// Draws a batch this frame, placed by `world_from_local`, its vertex colors multiplied by
    /// `color`; `wireframe` draws the triangles' edges.
    pub fn draw_batch(
        &mut self,
        id: DebugBatchId,
        world_from_local: Mat4,
        color: [u8; 4],
        cull: DebugCull,
        wireframe: bool,
        depth_test: bool,
    ) {
        self.draws.push(BatchDraw {
            id,
            world_from_local,
            color,
            cull,
            wireframe,
            depth_test,
            cast_shadow: false,
        });
    }

    /// [`draw_batch`](Self::draw_batch) that also casts a shadow from the first directional
    /// light onto the scene (a wireframe draw casts the shadow of its edges).
    pub fn draw_batch_casting_shadow(
        &mut self,
        id: DebugBatchId,
        world_from_local: Mat4,
        color: [u8; 4],
        cull: DebugCull,
        wireframe: bool,
        depth_test: bool,
    ) {
        self.draw_batch(id, world_from_local, color, cull, wireframe, depth_test);
        self.draws.last_mut().unwrap().cast_shadow = true;
    }

    /// Drops this frame's lines, triangles, text and batch draws; batches stay.
    pub fn clear(&mut self) {
        self.lines.iter_mut().for_each(Vec::clear);
        self.triangles.iter_mut().for_each(Vec::clear);
        self.texts.clear();
        self.draws.clear();
        self.cleared += 1;
    }

    /// How often `clear` ran. A producer that sees it unchanged since its last frame knows
    /// nothing consumed that frame and can stop adding items.
    pub fn cleared(&self) -> u64 {
        self.cleared
    }

    /// True when the next frame has nothing to draw.
    pub fn is_empty(&self) -> bool {
        self.lines.iter().all(Vec::is_empty)
            && self.triangles.iter().all(Vec::is_empty)
            && self.texts.is_empty()
            && self.draws.is_empty()
    }

    /// Batches that exist (drawn this frame or not).
    pub fn batch_count(&self) -> usize {
        self.live_batches
    }

    pub fn lines(&self) -> usize {
        self.lines.iter().map(Vec::len).sum::<usize>() / 2
    }

    pub fn triangles(&self) -> usize {
        self.triangles.iter().map(Vec::len).sum::<usize>() / 3
    }

    pub fn texts(&self) -> usize {
        self.texts.len()
    }

    pub fn batch_draws(&self) -> usize {
        self.draws.len()
    }

    /// Triangles and batch draws this frame that cast a shadow.
    pub fn shadow_casters(&self) -> usize {
        let triangles = (self.triangles[triangle_list(false, true)].len()
            + self.triangles[triangle_list(true, true)].len())
            / 3;
        triangles + self.draws.iter().filter(|d| d.cast_shadow).count()
    }
}

/// Which of `DebugDraw::triangles` holds triangles of this depth mode that do or do not cast
/// shadows.
fn triangle_list(depth_test: bool, cast_shadow: bool) -> usize {
    depth_test as usize + 2 * cast_shadow as usize
}

/// Columns of each glyph of printable ASCII (32..=126), bit 0 the top row of 7.
const FONT: [[u8; 5]; 95] = [
    [0x00, 0x00, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x5F, 0x00, 0x00],
    [0x00, 0x07, 0x00, 0x07, 0x00],
    [0x14, 0x7F, 0x14, 0x7F, 0x14],
    [0x24, 0x2A, 0x7F, 0x2A, 0x12],
    [0x23, 0x13, 0x08, 0x64, 0x62],
    [0x36, 0x49, 0x55, 0x22, 0x50],
    [0x00, 0x05, 0x03, 0x00, 0x00],
    [0x00, 0x1C, 0x22, 0x41, 0x00],
    [0x00, 0x41, 0x22, 0x1C, 0x00],
    [0x08, 0x2A, 0x1C, 0x2A, 0x08],
    [0x08, 0x08, 0x3E, 0x08, 0x08],
    [0x00, 0x50, 0x30, 0x00, 0x00],
    [0x08, 0x08, 0x08, 0x08, 0x08],
    [0x00, 0x60, 0x60, 0x00, 0x00],
    [0x20, 0x10, 0x08, 0x04, 0x02],
    [0x3E, 0x51, 0x49, 0x45, 0x3E],
    [0x00, 0x42, 0x7F, 0x40, 0x00],
    [0x42, 0x61, 0x51, 0x49, 0x46],
    [0x21, 0x41, 0x45, 0x4B, 0x31],
    [0x18, 0x14, 0x12, 0x7F, 0x10],
    [0x27, 0x45, 0x45, 0x45, 0x39],
    [0x3C, 0x4A, 0x49, 0x49, 0x30],
    [0x01, 0x71, 0x09, 0x05, 0x03],
    [0x36, 0x49, 0x49, 0x49, 0x36],
    [0x06, 0x49, 0x49, 0x29, 0x1E],
    [0x00, 0x36, 0x36, 0x00, 0x00],
    [0x00, 0x56, 0x36, 0x00, 0x00],
    [0x08, 0x14, 0x22, 0x41, 0x00],
    [0x14, 0x14, 0x14, 0x14, 0x14],
    [0x00, 0x41, 0x22, 0x14, 0x08],
    [0x02, 0x01, 0x51, 0x09, 0x06],
    [0x32, 0x49, 0x79, 0x41, 0x3E],
    [0x7E, 0x11, 0x11, 0x11, 0x7E],
    [0x7F, 0x49, 0x49, 0x49, 0x36],
    [0x3E, 0x41, 0x41, 0x41, 0x22],
    [0x7F, 0x41, 0x41, 0x22, 0x1C],
    [0x7F, 0x49, 0x49, 0x49, 0x41],
    [0x7F, 0x09, 0x09, 0x09, 0x01],
    [0x3E, 0x41, 0x49, 0x49, 0x7A],
    [0x7F, 0x08, 0x08, 0x08, 0x7F],
    [0x00, 0x41, 0x7F, 0x41, 0x00],
    [0x20, 0x40, 0x41, 0x3F, 0x01],
    [0x7F, 0x08, 0x14, 0x22, 0x41],
    [0x7F, 0x40, 0x40, 0x40, 0x40],
    [0x7F, 0x02, 0x0C, 0x02, 0x7F],
    [0x7F, 0x04, 0x08, 0x10, 0x7F],
    [0x3E, 0x41, 0x41, 0x41, 0x3E],
    [0x7F, 0x09, 0x09, 0x09, 0x06],
    [0x3E, 0x41, 0x51, 0x21, 0x5E],
    [0x7F, 0x09, 0x19, 0x29, 0x46],
    [0x46, 0x49, 0x49, 0x49, 0x31],
    [0x01, 0x01, 0x7F, 0x01, 0x01],
    [0x3F, 0x40, 0x40, 0x40, 0x3F],
    [0x1F, 0x20, 0x40, 0x20, 0x1F],
    [0x3F, 0x40, 0x38, 0x40, 0x3F],
    [0x63, 0x14, 0x08, 0x14, 0x63],
    [0x07, 0x08, 0x70, 0x08, 0x07],
    [0x61, 0x51, 0x49, 0x45, 0x43],
    [0x00, 0x7F, 0x41, 0x41, 0x00],
    [0x02, 0x04, 0x08, 0x10, 0x20],
    [0x00, 0x41, 0x41, 0x7F, 0x00],
    [0x04, 0x02, 0x01, 0x02, 0x04],
    [0x40, 0x40, 0x40, 0x40, 0x40],
    [0x00, 0x01, 0x02, 0x04, 0x00],
    [0x20, 0x54, 0x54, 0x54, 0x78],
    [0x7F, 0x48, 0x44, 0x44, 0x38],
    [0x38, 0x44, 0x44, 0x44, 0x20],
    [0x38, 0x44, 0x44, 0x48, 0x7F],
    [0x38, 0x54, 0x54, 0x54, 0x18],
    [0x08, 0x7E, 0x09, 0x01, 0x02],
    [0x0C, 0x52, 0x52, 0x52, 0x3E],
    [0x7F, 0x08, 0x04, 0x04, 0x78],
    [0x00, 0x44, 0x7D, 0x40, 0x00],
    [0x20, 0x40, 0x44, 0x3D, 0x00],
    [0x7F, 0x10, 0x28, 0x44, 0x00],
    [0x00, 0x41, 0x7F, 0x40, 0x00],
    [0x7C, 0x04, 0x18, 0x04, 0x78],
    [0x7C, 0x08, 0x04, 0x04, 0x78],
    [0x38, 0x44, 0x44, 0x44, 0x38],
    [0x7C, 0x14, 0x14, 0x14, 0x08],
    [0x08, 0x14, 0x14, 0x18, 0x7C],
    [0x7C, 0x08, 0x04, 0x04, 0x08],
    [0x48, 0x54, 0x54, 0x54, 0x20],
    [0x04, 0x3F, 0x44, 0x40, 0x20],
    [0x3C, 0x40, 0x40, 0x20, 0x7C],
    [0x1C, 0x20, 0x40, 0x20, 0x1C],
    [0x3C, 0x40, 0x30, 0x40, 0x3C],
    [0x44, 0x28, 0x10, 0x28, 0x44],
    [0x0C, 0x50, 0x50, 0x50, 0x3C],
    [0x44, 0x64, 0x54, 0x4C, 0x44],
    [0x00, 0x08, 0x36, 0x41, 0x00],
    [0x00, 0x00, 0x7F, 0x00, 0x00],
    [0x00, 0x41, 0x36, 0x08, 0x00],
    [0x08, 0x04, 0x08, 0x10, 0x08],
];

/// Appends two triangles per lit font pixel of `text`, in the plane spanned by `right` and `up`
/// (unit vectors), cells `height / 7` square, glyphs 6 cells apart.
fn text_triangles(t: &Text, right: Vec3, up: Vec3, out: &mut Vec<Packed>) {
    let px = t.height / 7.0;
    let (r, u) = (right * px, up * px);
    for (i, ch) in t.text.chars().enumerate() {
        let code = if (' '..='~').contains(&ch) { ch } else { '?' };
        let glyph = FONT[code as usize - 32];
        for (x, column) in glyph.iter().enumerate() {
            for y in 0..7 {
                if column & (1 << y) == 0 {
                    continue;
                }
                let corner = t.position + r * (6 * i + x) as f32 + u * (6 - y) as f32;
                let q = [corner, corner + r, corner + r + u, corner + u].map(|p| pack(p, t.color));
                out.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
            }
        }
    }
}

/// Pipelines: lines (without, with depth test), then triangles per cull mode (without, with).
const PIPELINES: usize = 8;

fn pipeline_index(lines: bool, cull: DebugCull, depth_test: bool) -> usize {
    let depth = depth_test as usize;
    if lines {
        return depth;
    }
    let cull = match cull {
        DebugCull::None => 0,
        DebugCull::Back => 1,
        DebugCull::Front => 2,
    };
    2 + 2 * cull + depth
}

/// Where a batch's data sits in the pools.
#[derive(Clone, Copy)]
struct Placed {
    base_vertex: u32,
    vertices: u32,
    first_triangle: u32,
    triangles: u32,
    first_line: u32,
    lines: u32,
}

/// One draw of the overlay pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DrawCall {
    pipeline: RenderPipelineHandle,
    vertices: u32,
    item: u32,
}

/// Edge of the shadow map, in texels.
const SHADOW_MAP_SIZE: u32 = 2048;

/// What the shadow pass of a frame draws and how lighting reads it.
#[derive(Clone)]
pub(crate) struct ShadowFrame {
    draws: Vec<DrawCall>,
    /// The lighting pipeline that reads the shadow map.
    lighting: (Layout, ComputePipelineHandle),
}

/// What one frame's overlay pass draws, with the buffers it reads.
#[derive(Clone)]
pub(crate) struct DebugFrame {
    layout: Layout,
    vertices: GpuBuffer,
    indices: GpuBuffer,
    items: GpuBuffer,
    immediate: GpuBuffer,
    draws: Vec<DrawCall>,
    shadow: Option<ShadowFrame>,
}

/// The light's view of the shadow casters: the shadow map's `shadow_from_world` and the
/// view's `shadow` parameters (depth bias, normal offset in meters).
pub(crate) struct ShadowView {
    pub shadow_from_world: Mat4,
    pub params: [f32; 4],
}

/// An orthographic view along `direction` (the way the light travels) enclosing `points`, with
/// depth 0 nearest to the light.
fn shadow_view(direction: Vec3, points: impl Iterator<Item = Vec3>) -> ShadowView {
    let up = if direction.y.abs() < 0.99 {
        Vec3::Y
    } else {
        Vec3::X
    };
    let light_from_world = glam::camera::rh::view::look_to_mat4(Vec3::ZERO, direction, up);
    let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for p in points {
        let q = light_from_world.transform_point3(p);
        (min, max) = (min.min(q), max.max(q));
    }
    // Room around the casters, so none touches the edges or the ends of the depth range.
    let margin = Vec3::splat(0.01 * (max - min).max_element() + 0.01);
    (min, max) = (min - margin, max + margin);
    // The view looks down -z: the caster nearest to the light has the largest z.
    let projection =
        glam::camera::rh::proj::directx::orthographic(min.x, max.x, min.y, max.y, -max.z, -min.z);
    let texel = (max.x - min.x).max(max.y - min.y) / SHADOW_MAP_SIZE as f32;
    ShadowView {
        shadow_from_world: projection * light_from_world,
        // A receiver lying on a caster (a debug shape drawn over its own mesh) stays lit.
        params: [0.03 / (max.z - min.z), 1.5 * texel, 0.0, 0.0],
    }
}

/// The overlay's GPU state: pipelines (made on the first frame with something to draw), the
/// batch pools and the per-frame buffers.
pub(crate) struct DebugGpu {
    layout: Layout,
    pipelines: [RenderPipelineHandle; PIPELINES],
    /// Depth-only shadow map pipelines: lines, triangles.
    shadow_pipelines: [RenderPipelineHandle; 2],
    lighting_shadowed: (Layout, ComputePipelineHandle),
    vertices: GpuBuffer,
    indices: GpuBuffer,
    items: GpuBuffer,
    immediate: GpuBuffer,
    /// The batch generation the pools hold.
    generation: Option<u64>,
    placed: Vec<Option<Placed>>,
    /// Pool entries in use, including those of destroyed batches, and those of destroyed
    /// batches alone: (vertices, indices).
    used: (u32, u32),
    dead: (u32, u32),
    /// Batch pool bytes the last `prepare` wrote.
    pub uploaded_batch_bytes: u64,
}

const STORAGE: BufferUsage = BufferUsage::STORAGE;

impl DebugGpu {
    pub fn new(device: &mut Device, variants: Variants) -> Result<Self> {
        const UNIFORM: BindingKind = BindingKind::UniformBuffer {
            dynamic_offset: false,
        };
        const READ: BindingKind = BindingKind::StorageBuffer {
            read_only: true,
            dynamic_offset: false,
        };
        let (module, layout, pipeline_layout) = variants.layouts(
            device,
            shaders::debug_draw,
            ShaderStages::VERTEX | ShaderStages::FRAGMENT,
            &[UNIFORM, READ, READ, READ, READ],
        )?;
        let mut pipeline = |lines: bool, cull: DebugCull, depth_test: bool| {
            device.create_render_pipeline(&RenderPipelineDesc {
                layout: pipeline_layout,
                vertex: ShaderEntry::new(module, "debug_vs"),
                vertex_buffers: vec![],
                fragment: Some(ShaderEntry::new(
                    module,
                    if lines {
                        "debug_line_fs"
                    } else {
                        "debug_triangle_fs"
                    },
                )),
                color_targets: vec![ColorTarget {
                    format: OUTPUT_FORMAT,
                    blend: BlendMode::Alpha,
                }],
                primitive: PrimitiveState {
                    topology: if lines {
                        Topology::LineList
                    } else {
                        Topology::TriangleList
                    },
                    cull: match cull {
                        DebugCull::None => CullMode::None,
                        DebugCull::Back => CullMode::Back,
                        DebugCull::Front => CullMode::Front,
                    },
                    front_face: FrontFace::Ccw,
                },
                depth: Some(DepthState {
                    format: TextureFormat::Depth32Float,
                    write: false,
                    // Reverse-Z: nearer is greater.
                    compare: if depth_test {
                        CompareFn::GreaterEqual
                    } else {
                        CompareFn::Always
                    },
                }),
            })
        };
        let mut pipelines = [None; PIPELINES];
        for lines in [true, false] {
            for cull in [DebugCull::None, DebugCull::Back, DebugCull::Front] {
                if lines && cull != DebugCull::None {
                    continue;
                }
                for depth in [false, true] {
                    pipelines[pipeline_index(lines, cull, depth)] =
                        Some(pipeline(lines, cull, depth)?);
                }
            }
        }
        let mut shadow_pipeline = |lines: bool| {
            device.create_render_pipeline(&RenderPipelineDesc {
                layout: pipeline_layout,
                vertex: ShaderEntry::new(module, "debug_shadow_vs"),
                vertex_buffers: vec![],
                fragment: None,
                color_targets: vec![],
                primitive: PrimitiveState {
                    topology: if lines {
                        Topology::LineList
                    } else {
                        Topology::TriangleList
                    },
                    cull: CullMode::None,
                    front_face: FrontFace::Ccw,
                },
                depth: Some(DepthState {
                    format: TextureFormat::Depth32Float,
                    write: true,
                    compare: CompareFn::Less,
                }),
            })
        };
        let shadow_pipelines = [shadow_pipeline(true)?, shadow_pipeline(false)?];
        let mut lighting_kinds = LIGHTING_KINDS.to_vec();
        lighting_kinds.push(BindingKind::SampledTexture {
            sample_type: SampleType::Depth,
            dimension: ViewDimension::D2,
        });
        let lighting_shadowed = compute(
            device,
            variants,
            shaders::lighting_shadowed,
            "lighting",
            &lighting_kinds,
        )?;
        Ok(DebugGpu {
            layout,
            // Every (lines, cull, depth) combination was filled above.
            pipelines: pipelines.map(Option::unwrap),
            shadow_pipelines,
            lighting_shadowed,
            vertices: GpuBuffer::new(device, 16, STORAGE)?,
            indices: GpuBuffer::new(device, 16, STORAGE)?,
            items: GpuBuffer::new(device, 16, STORAGE)?,
            immediate: GpuBuffer::new(device, 16, STORAGE)?,
            generation: None,
            placed: vec![],
            used: (0, 0),
            dead: (0, 0),
            uploaded_batch_bytes: 0,
        })
    }

    /// Brings the batch pools up to date: new batches are appended and destroyed ones only
    /// forgotten. The pools are written again from scratch, compacted, only when the new batches
    /// do not fit or destroyed batches take more room than live ones.
    fn update_pools(&mut self, device: &mut Device, debug: &DebugDraw) -> Result<()> {
        for (placed, batch) in self.placed.iter_mut().zip(&debug.batches) {
            if batch.is_none()
                && let Some(p) = placed.take()
            {
                self.dead.0 += p.vertices;
                self.dead.1 += p.triangles + p.lines;
            }
        }
        let new = &debug.batches[self.placed.len()..];
        let (mut vertices, mut indices) = self.used;
        for b in new.iter().flatten() {
            vertices += b.vertices.len() as u32;
            indices += (b.triangles.len() + b.lines.len()) as u32;
        }
        let fits = u64::from(vertices) * 16 <= self.vertices.size()
            && u64::from(indices) * 4 <= self.indices.size();
        let mostly_dead = 2 * self.dead.0 > self.used.0 || 2 * self.dead.1 > self.used.1;
        let (from, mut v, mut i) = if fits && !mostly_dead {
            (self.placed.len(), self.used.0, self.used.1)
        } else {
            self.placed.clear();
            self.dead = (0, 0);
            (0, 0, 0)
        };
        let (first_vertex, first_index) = (v, i);
        let (mut vertex_data, mut index_data): (Vec<Packed>, Vec<u32>) = (vec![], vec![]);
        for b in &debug.batches[from..] {
            self.placed.push(b.as_ref().map(|b| {
                let p = Placed {
                    base_vertex: v,
                    vertices: b.vertices.len() as u32,
                    first_triangle: i,
                    triangles: b.triangles.len() as u32,
                    first_line: i + b.triangles.len() as u32,
                    lines: b.lines.len() as u32,
                };
                vertex_data.extend_from_slice(&b.vertices);
                index_data.extend_from_slice(&b.triangles);
                index_data.extend_from_slice(&b.lines);
                v += p.vertices;
                i += p.triangles + p.lines;
                p
            }));
        }
        let (vertex_bytes, index_bytes) = (
            bytemuck::cast_slice::<Packed, u8>(&vertex_data),
            bytemuck::cast_slice::<u32, u8>(&index_data),
        );
        if from == 0 {
            self.vertices.write(device, vertex_bytes)?;
            self.indices.write(device, index_bytes)?;
        } else {
            let at = |n: u32, size: u64| u64::from(n) * size;
            self.vertices
                .write_at(device, at(first_vertex, 16), vertex_bytes)?;
            self.indices
                .write_at(device, at(first_index, 4), index_bytes)?;
        }
        self.used = (v, i);
        self.uploaded_batch_bytes = (vertex_bytes.len() + index_bytes.len()) as u64;
        Ok(())
    }

    /// Uploads what `debug` draws this frame (and the batch pools when batches changed) and
    /// lists the draws. `right` and `up` are the camera's axes, which text faces along. Shadows
    /// are cast along `light`, the first directional light's direction, when there is one; the
    /// light's view of the casters comes back with the frame.
    pub fn prepare(
        &mut self,
        device: &mut Device,
        debug: &DebugDraw,
        right: Vec3,
        up: Vec3,
        light: Option<Vec3>,
    ) -> Result<(DebugFrame, Option<ShadowView>)> {
        self.uploaded_batch_bytes = 0;
        if self.generation != Some(debug.generation) {
            self.update_pools(device, debug)?;
            self.generation = Some(debug.generation);
        }

        let mut immediate: Vec<Packed> = vec![];
        let mut items: Vec<[u32; 4]> = vec![];
        let mut draws = vec![];
        let mut item = |m: Mat4, color: [u8; 4], first_index: u32, base: u32, unlit: bool| {
            for c in m.to_cols_array_2d() {
                items.push(c.map(f32::to_bits));
            }
            items.push([u32::from_le_bytes(color), first_index, base, unlit as u32]);
            items.len() as u32 / 5 - 1
        };
        const NO_INDEX: u32 = u32::MAX;
        const WHITE: [u8; 4] = [255; 4];
        let mut shadow_draws = vec![];
        let mut casters: Vec<Vec3> = vec![];
        let mut immediate_draw = |draws: &mut Vec<DrawCall>,
                                  vertices: &[&[Packed]],
                                  pipeline: RenderPipelineHandle,
                                  unlit: bool| {
            let count: usize = vertices.iter().map(|v| v.len()).sum();
            if count == 0 {
                return;
            }
            let base = immediate.len() as u32;
            vertices.iter().for_each(|v| immediate.extend_from_slice(v));
            draws.push(DrawCall {
                pipeline,
                vertices: count as u32,
                item: item(Mat4::IDENTITY, WHITE, NO_INDEX, base, unlit),
            });
        };
        for depth in [false, true] {
            let lines = self.pipelines[pipeline_index(true, DebugCull::None, depth)];
            immediate_draw(&mut draws, &[&debug.lines[depth as usize]], lines, true);
            let triangles = self.pipelines[pipeline_index(false, DebugCull::None, depth)];
            let lists = [false, true].map(|c| &debug.triangles[triangle_list(depth, c)][..]);
            immediate_draw(&mut draws, &lists, triangles, false);
        }
        if light.is_some() {
            let cast = [false, true].map(|depth| &debug.triangles[triangle_list(depth, true)][..]);
            immediate_draw(&mut shadow_draws, &cast, self.shadow_pipelines[1], false);
            casters.extend(cast.iter().flat_map(|t| t.iter()).map(|p| position(*p)));
        }
        for depth in [false, true] {
            let mut text = vec![];
            for t in debug.texts.iter().filter(|t| t.depth_test == depth) {
                text_triangles(t, right, up, &mut text);
            }
            let pipeline = self.pipelines[pipeline_index(false, DebugCull::None, depth)];
            immediate_draw(&mut draws, &[&text], pipeline, true);
        }
        for d in &debug.draws {
            let Some(Some(p)) = self.placed.get(d.id.0 as usize).copied() else {
                continue;
            };
            let (first, count) = if d.wireframe {
                (p.first_line, p.lines)
            } else {
                (p.first_triangle, p.triangles)
            };
            if count == 0 {
                continue;
            }
            let call = DrawCall {
                pipeline: self.pipelines[pipeline_index(d.wireframe, d.cull, d.depth_test)],
                vertices: count,
                item: item(
                    d.world_from_local,
                    d.color,
                    first,
                    p.base_vertex,
                    d.wireframe,
                ),
            };
            draws.push(call);
            if d.cast_shadow && light.is_some() {
                shadow_draws.push(DrawCall {
                    pipeline: self.shadow_pipelines[!d.wireframe as usize],
                    ..call
                });
                let [lo, hi] = debug.batches[d.id.0 as usize].as_ref().unwrap().bounds;
                casters.extend((0..8).map(|corner| {
                    let pick = |bit: u32, lo: f32, hi: f32| if corner & bit == 0 { lo } else { hi };
                    let local = Vec3::new(
                        pick(1, lo.x, hi.x),
                        pick(2, lo.y, hi.y),
                        pick(4, lo.z, hi.z),
                    );
                    d.world_from_local.transform_point3(local)
                }));
            }
        }
        self.immediate
            .write(device, bytemuck::cast_slice(&immediate))?;
        self.items.write(device, bytemuck::cast_slice(&items))?;
        let (shadow, view) = match light {
            Some(direction) if !shadow_draws.is_empty() => (
                Some(ShadowFrame {
                    draws: shadow_draws,
                    lighting: self.lighting_shadowed,
                }),
                Some(shadow_view(direction, casters.into_iter())),
            ),
            _ => (None, None),
        };
        let frame = DebugFrame {
            layout: self.layout,
            vertices: self.vertices,
            indices: self.indices,
            items: self.items,
            immediate: self.immediate,
            draws,
            shadow,
        };
        Ok((frame, view))
    }
}

const VS: ShaderStages = ShaderStages::VERTEX;

/// Binds the overlay's buffers and issues `draws`, setting each pipeline once.
fn record_draws(
    ctx: &mut luna_render_graph::PassContext,
    binder: &Binder,
    layout: Layout,
    view: BufferId,
    buffers: [BufferId; 4],
    draws: &[DrawCall],
) -> Result<()> {
    let mut res = vec![BindingResource::whole(ctx.buffer(view))];
    res.extend(buffers.map(|b| BindingResource::whole(ctx.buffer(b))));
    let mut current = None;
    for d in draws {
        if current != Some(d.pipeline) {
            ctx.push(Command::SetRenderPipeline(d.pipeline));
            if current.is_none() {
                binder.bind(ctx, layout, &res)?;
            }
            current = Some(d.pipeline);
        }
        ctx.push(Command::Draw {
            vertex_count: d.vertices,
            instance_count: 1,
            first_vertex: 0,
            first_instance: d.item,
        });
    }
    Ok(())
}

impl DebugFrame {
    /// The overlay's buffers in `g`, for its passes.
    pub fn import(&self, g: &mut RenderGraph<'static>) -> [BufferId; 4] {
        [
            self.vertices.import(g, "debug_vertices"),
            self.indices.import(g, "debug_indices"),
            self.items.import(g, "debug_items"),
            self.immediate.import(g, "debug_immediate"),
        ]
    }

    /// Adds the shadow pass when something casts a shadow: the casters' depth seen from the
    /// light. Returns the shadow map and the lighting pipeline that reads it.
    pub fn add_shadow_pass(
        &self,
        g: &mut RenderGraph<'static>,
        binder: &Binder,
        view: BufferId,
        buffers: [BufferId; 4],
    ) -> Option<(TextureId, (Layout, ComputePipelineHandle))> {
        let shadow = self.shadow.clone()?;
        let map = g.create_texture(
            "debug_shadow_map",
            TextureDesc::d2(
                TextureFormat::Depth32Float,
                SHADOW_MAP_SIZE,
                SHADOW_MAP_SIZE,
                TextureUsage::RENDER_TARGET | TextureUsage::SAMPLED,
            ),
        );
        let mut pass = g
            .add_pass("debug_shadow", PassKind::Render)
            .buffer(view, Access::Uniform(VS));
        for b in buffers {
            pass = pass.buffer(b, Access::StorageRead(VS));
        }
        let (binder, layout) = (binder.clone(), self.layout);
        pass.depth_attachment(map, LoadOp::Clear(1.0), StoreOp::Store, true)
            .record(move |ctx| record_draws(ctx, &binder, layout, view, buffers, &shadow.draws));
        Some((map, self.shadow.as_ref()?.lighting))
    }

    /// Adds the overlay pass: over `output`, depth tested against the scene's `depth`.
    pub fn add_pass(
        self,
        g: &mut RenderGraph<'static>,
        binder: &Binder,
        view: BufferId,
        buffers: [BufferId; 4],
        output: TextureId,
        depth: TextureId,
    ) {
        let mut pass = g
            .add_pass("debug_draw", PassKind::Render)
            .buffer(view, Access::Uniform(VS | ShaderStages::FRAGMENT));
        for b in buffers {
            pass = pass.buffer(b, Access::StorageRead(VS));
        }
        let binder = binder.clone();
        pass.color_attachment(output, LoadOp::Load, StoreOp::Store)
            .depth_attachment(depth, LoadOp::Load, StoreOp::Store, false)
            .record(move |ctx| record_draws(ctx, &binder, self.layout, view, buffers, &self.draws));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 4] = [255, 0, 0, 255];

    #[test]
    fn immediate_items_are_counted_and_cleared_while_batches_stay() {
        let mut d = DebugDraw::default();
        assert!(d.is_empty());
        d.line(Vec3::ZERO, Vec3::X, RED, true);
        d.line(Vec3::ZERO, Vec3::Y, RED, false);
        d.triangle(Vec3::ZERO, Vec3::X, Vec3::Y, RED, true);
        d.text(Vec3::ZERO, "hi", RED, 0.5);
        let v = [DebugDrawVertex::default(); 3];
        let batch = d.create_batch(&v, &[0, 1, 2]);
        d.draw_batch(batch, Mat4::IDENTITY, RED, DebugCull::Back, false, true);
        assert_eq!(
            (
                d.lines(),
                d.triangles(),
                d.texts(),
                d.batch_draws(),
                d.batch_count()
            ),
            (2, 1, 1, 1, 1)
        );
        assert!(!d.is_empty());
        d.clear();
        assert!(d.is_empty());
        assert_eq!(d.batch_count(), 1);
        d.destroy_batch(batch);
        d.destroy_batch(batch);
        assert_eq!(d.batch_count(), 0);
    }

    #[test]
    fn a_batch_keeps_each_triangle_edge_for_wireframe_draws() {
        let mut d = DebugDraw::default();
        let v = [DebugDrawVertex::default(); 4];
        d.create_batch(&v, &[0, 1, 2, 0, 2, 3]);
        let b = d.batches[0].as_ref().unwrap();
        assert_eq!(b.lines, [0, 1, 1, 2, 2, 0, 0, 2, 2, 3, 3, 0]);
    }

    #[test]
    #[should_panic(expected = "index 3 of a batch with 3 vertices")]
    fn a_batch_index_past_its_vertices_is_rejected() {
        DebugDraw::default().create_batch(&[DebugDrawVertex::default(); 3], &[0, 1, 3]);
    }

    fn quads(text: &str, height: f32) -> Vec<Packed> {
        let t = Text {
            position: Vec3::new(1.0, 2.0, 3.0),
            text: text.into(),
            color: RED,
            height,
            depth_test: false,
        };
        let mut out = vec![];
        text_triangles(&t, Vec3::X, Vec3::Y, &mut out);
        out
    }

    #[test]
    fn text_is_two_triangles_per_lit_font_pixel_from_its_lower_left_corner() {
        // `I` lights 2 + 7 + 2 pixels, a space none.
        assert_eq!(quads("I", 7.0).len(), 11 * 6);
        assert!(quads(" ", 7.0).is_empty());
        // Every pixel of `|` is in column 2: one cell wide, 7 tall, from the start position.
        let bar = quads("|", 0.7);
        assert_eq!(bar.len(), 7 * 6);
        let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for &p in &bar {
            min = min.min(position(p));
            max = max.max(position(p));
            assert_eq!(p[3], u32::from_le_bytes(RED));
        }
        assert!(min.abs_diff_eq(Vec3::new(1.2, 2.0, 3.0), 1e-5), "{min}");
        assert!(max.abs_diff_eq(Vec3::new(1.3, 2.7, 3.0), 1e-5), "{max}");
        // The second character starts 6 cells to the right; unknown characters draw `?`.
        let two = quads("||", 0.7);
        assert!(position(two[7 * 6]).abs_diff_eq(Vec3::new(1.8, 2.6, 3.0), 1e-5));
        assert_eq!(quads("é", 7.0), quads("?", 7.0));
    }
}

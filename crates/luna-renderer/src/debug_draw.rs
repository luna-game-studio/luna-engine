//! The debug draw overlay: world-space lines, triangles, text and retained triangle batches,
//! drawn over the lit frame and depth tested against the scene (or not).
//!
//! The overlay is Registry data. A [`LineSet`] entity holds lines, triangles, text and draws of
//! [`DebugBatch`] entities in blobs, drawn every frame until changed or despawned; a
//! [`DebugBatch`] holds triangles in local space. [`DebugDraw`] builds sets in Rust. Without
//! line sets the frame has no overlay pass.

use std::collections::HashMap;

use glam::{Mat4, Vec3};
use luna_ecs::{BlobId, ChangeFeed, ChangeLogKey, Entity, Poll, Registry, component};
use luna_platform::log;
use luna_render_graph::{Access, BufferId, PassKind, RenderGraph, TextureId};
use luna_rhi::*;

use crate::bindless::{Binder, Layout};
use crate::gpu::{GpuBuffer, OUTPUT_FORMAT, Variants, compute, lighting_kinds};
use crate::shaders;

/// Blob of a [`LineSet`]: line vertex pairs, 16 bytes per vertex (little-endian `f32` x, y, z,
/// then sRGB RGBA8).
pub const LINES_BLOB: &str = "luna-renderer::lines";
/// Blob of a [`LineSet`]: triangle vertex triples, laid out as [`LINES_BLOB`]. Counter clockwise
/// is the front; both sides are drawn, shaded flat by their facing.
pub const TRIANGLES_BLOB: &str = "luna-renderer::triangles";
/// Blob of a [`LineSet`]: camera-facing text, records of little-endian `f32` x, y, z (the lower
/// left corner), RGBA8, `f32` height in meters, `u32` byte length, then the UTF-8 bytes padded
/// to 4. Characters outside printable ASCII show as `?`.
pub const TEXT_BLOB: &str = "luna-renderer::text";
/// Blob of a [`LineSet`]: draws of [`DebugBatch`] entities, 80 bytes each: little-endian `u64`
/// entity bits, 16 `f32` of the column-major `world_from_local` matrix, RGBA8 multiplied into
/// the vertex colors, `u32` flags ([`DebugCull`] in bits 0 and 1, wireframe in bit 2).
pub const BATCH_DRAWS_BLOB: &str = "luna-renderer::batch_draws";
/// Blob of a [`DebugBatch`]: its vertices in local space, laid out as [`LINES_BLOB`].
pub const BATCH_VERTICES_BLOB: &str = "luna-renderer::batch_vertices";
/// Blob of a [`DebugBatch`]: little-endian `u32` indices into its vertices, three per triangle.
pub const BATCH_INDICES_BLOB: &str = "luna-renderer::batch_indices";

component! {
    /// Debug geometry drawn over the lit frame every frame until it changes or the entity is
    /// despawned: the entity's [`LINES_BLOB`], [`TRIANGLES_BLOB`], [`TEXT_BLOB`] and
    /// [`BATCH_DRAWS_BLOB`]. Colors are sRGB RGBA8, alpha blended. `depth_test` hides what is
    /// behind the scene; `cast_shadow` makes its triangles and batch draws cast a shadow from the
    /// sun onto the scene (its lines cast none and are not drawn), in a frame whose sun casts no
    /// shadow of its own: the scene's cascades take precedence over the overlay's map.
    pub struct LineSet {
        pub depth_test: bool,
        pub cast_shadow: bool,
    }
}

component! {
    /// Triangles kept for the batch draws of line sets: [`BATCH_VERTICES_BLOB`] and [`BATCH_INDICES_BLOB`].
    /// A batch with an index past its vertices or a count that is not a multiple of 3 is not
    /// drawn. Despawning it frees it.
    pub struct DebugBatch {}
}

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

/// Little-endian `u32` words of `bytes` (a cut off word is dropped).
pub(crate) fn words(bytes: &[u8]) -> Vec<u32> {
    let chunks = bytes.as_chunks::<4>().0;
    chunks.iter().map(|w| u32::from_le_bytes(*w)).collect()
}

fn le_bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// Whole vertices of a vertex blob.
fn read_vertices(bytes: &[u8]) -> Vec<Packed> {
    words(bytes).as_chunks::<4>().0.to_vec()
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
    batch: Entity,
    world_from_local: Mat4,
    color: [u8; 4],
    cull: DebugCull,
    wireframe: bool,
    depth_test: bool,
    cast_shadow: bool,
}

/// Blob ids of the overlay.
#[derive(Clone, Copy)]
struct Blobs {
    lines: BlobId,
    triangles: BlobId,
    text: BlobId,
    draws: BlobId,
    vertices: BlobId,
    indices: BlobId,
}

impl Blobs {
    fn new(registry: &mut Registry) -> Self {
        Blobs {
            lines: registry.register_blob(LINES_BLOB),
            triangles: registry.register_blob(TRIANGLES_BLOB),
            text: registry.register_blob(TEXT_BLOB),
            draws: registry.register_blob(BATCH_DRAWS_BLOB),
            vertices: registry.register_blob(BATCH_VERTICES_BLOB),
            indices: registry.register_blob(BATCH_INDICES_BLOB),
        }
    }
}

/// Spawns a [`DebugBatch`] keeping triangles `indices[3 i..3 i + 3]` of `vertices`. Panics when
/// an index names no vertex or the index count is not a multiple of 3.
pub fn spawn_debug_batch(
    registry: &mut Registry,
    vertices: &[DebugDrawVertex],
    indices: &[u32],
) -> Entity {
    assert!(
        indices.len().is_multiple_of(3),
        "{} indices are no whole triangles",
        indices.len()
    );
    if let Some(&bad) = indices.iter().find(|&&i| i as usize >= vertices.len()) {
        panic!("index {bad} of a batch with {} vertices", vertices.len());
    }
    let b = Blobs::new(registry);
    let e = registry.spawn((DebugBatch {},));
    let packed: Vec<u32> = vertices
        .iter()
        .flat_map(|v| pack(v.position, v.color))
        .collect();
    registry.set_blob(e, b.vertices, le_bytes(&packed));
    registry.set_blob(e, b.indices, le_bytes(indices));
    e
}

/// Debug geometry built in Rust and written into [`LineSet`] entities with
/// [`write`](Self::write), one set per depth test and shadow mode in use. Colors are sRGB
/// RGBA8.
#[derive(Default)]
pub struct DebugDraw {
    /// Vertex pairs, without and with depth test.
    lines: [Vec<Packed>; 2],
    /// Vertex triples, indexed by [`triangle_list`].
    triangles: [Vec<Packed>; 4],
    texts: Vec<Text>,
    draws: Vec<BatchDraw>,
}

/// The modes of the line sets [`DebugDraw::write`] fills, in order: (depth test, cast shadow).
const MODES: [(bool, bool); 4] = [(false, false), (true, false), (false, true), (true, true)];

const CULLS: [DebugCull; 3] = [DebugCull::None, DebugCull::Back, DebugCull::Front];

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

    /// [`triangle`](Self::triangle) that also casts a shadow from the sun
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

    /// Draws [`DebugBatch`] entity `batch` placed by `world_from_local`, its vertex colors
    /// multiplied by `color`; `wireframe` draws the triangles' edges.
    pub fn draw_batch(
        &mut self,
        batch: Entity,
        world_from_local: Mat4,
        color: [u8; 4],
        cull: DebugCull,
        wireframe: bool,
        depth_test: bool,
    ) {
        self.draws.push(BatchDraw {
            batch,
            world_from_local,
            color,
            cull,
            wireframe,
            depth_test,
            cast_shadow: false,
        });
    }

    /// [`draw_batch`](Self::draw_batch) that also casts a shadow from the sun onto the scene (a
    /// wireframe draw casts the shadow of its edges).
    pub fn draw_batch_casting_shadow(
        &mut self,
        batch: Entity,
        world_from_local: Mat4,
        color: [u8; 4],
        cull: DebugCull,
        wireframe: bool,
        depth_test: bool,
    ) {
        self.draw_batch(batch, world_from_local, color, cull, wireframe, depth_test);
        self.draws.last_mut().unwrap().cast_shadow = true;
    }

    /// True when there is nothing to draw.
    pub fn is_empty(&self) -> bool {
        self.lines.iter().all(Vec::is_empty)
            && self.triangles.iter().all(Vec::is_empty)
            && self.texts.is_empty()
            && self.draws.is_empty()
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

    /// Triangles and batch draws that cast a shadow.
    pub fn shadow_casters(&self) -> usize {
        let triangles = (self.triangles[triangle_list(false, true)].len()
            + self.triangles[triangle_list(true, true)].len())
            / 3;
        triangles + self.draws.iter().filter(|d| d.cast_shadow).count()
    }

    /// Writes this geometry into the [`LineSet`] entities `sets`, one per mode in use, spawning
    /// sets as needed and despawning those left over: the overlay then shows exactly this until
    /// the next write.
    pub fn write(&self, registry: &mut Registry, sets: &mut Vec<Entity>) {
        let b = Blobs::new(registry);
        let mut used = 0;
        for (depth_test, cast_shadow) in MODES {
            let lines: &[Packed] = match cast_shadow {
                true => &[],
                false => &self.lines[depth_test as usize],
            };
            let triangles = &self.triangles[triangle_list(depth_test, cast_shadow)];
            let mut text = vec![];
            for t in &self.texts {
                if !cast_shadow && t.depth_test == depth_test {
                    text.extend(t.position.to_array().map(f32::to_bits));
                    text.extend([u32::from_le_bytes(t.color), t.height.to_bits()]);
                    text.push(t.text.len() as u32);
                    let mut bytes = t.text.as_bytes().to_vec();
                    bytes.resize(bytes.len().next_multiple_of(4), 0);
                    text.extend(words(&bytes));
                }
            }
            let mut draws = vec![];
            for d in &self.draws {
                if (d.depth_test, d.cast_shadow) == (depth_test, cast_shadow) {
                    let bits = d.batch.to_bits();
                    draws.extend([bits as u32, (bits >> 32) as u32]);
                    draws.extend(d.world_from_local.to_cols_array().map(f32::to_bits));
                    let cull = CULLS.iter().position(|&c| c == d.cull).unwrap() as u32;
                    let flags = cull | (d.wireframe as u32) << 2;
                    draws.extend([u32::from_le_bytes(d.color), flags]);
                }
            }
            if lines.is_empty() && triangles.is_empty() && text.is_empty() && draws.is_empty() {
                continue;
            }
            let set = LineSet {
                depth_test,
                cast_shadow,
            };
            let e = match sets.get(used) {
                Some(&e) if registry.insert(e, (set,)) => e,
                _ => registry.spawn((set,)),
            };
            match sets.get_mut(used) {
                Some(slot) => *slot = e,
                None => sets.push(e),
            }
            used += 1;
            let flat = |v: &[Packed]| le_bytes(v.as_flattened());
            registry.set_blob(e, b.lines, flat(lines));
            registry.set_blob(e, b.triangles, flat(triangles));
            registry.set_blob(e, b.text, le_bytes(&text));
            registry.set_blob(e, b.draws, le_bytes(&draws));
        }
        for e in sets.drain(used..) {
            registry.despawn(e);
        }
    }

    /// Everything the [`LineSet`] entities `sets` draw.
    pub(crate) fn read(registry: &mut Registry, sets: &[(Entity, LineSet)]) -> Self {
        let b = Blobs::new(registry);
        let mut d = DebugDraw::default();
        for &(e, set) in sets {
            let depth = set.depth_test;
            let blob = |id| registry.blob(e, id).unwrap_or_default();
            if !set.cast_shadow {
                let lines = read_vertices(blob(b.lines));
                d.lines[depth as usize].extend_from_slice(lines.as_chunks::<2>().0.as_flattened());
            }
            let triangles = read_vertices(blob(b.triangles));
            let triangles = triangles.as_chunks::<3>().0.as_flattened();
            d.triangles[triangle_list(depth, set.cast_shadow)].extend_from_slice(triangles);
            let text = words(blob(b.text));
            let mut rest = &text[..];
            while let [x, y, z, color, height, len, tail @ ..] = rest {
                let Some((chars, next)) = tail.split_at_checked((*len as usize).div_ceil(4)) else {
                    break;
                };
                let bytes = le_bytes(chars);
                let [x, y, z, height] = [x, y, z, height].map(|w| f32::from_bits(*w));
                d.texts.push(Text {
                    position: Vec3::new(x, y, z),
                    text: String::from_utf8_lossy(&bytes[..*len as usize]).into_owned(),
                    color: color.to_le_bytes(),
                    height,
                    depth_test: depth,
                });
                rest = next;
            }
            for w in words(blob(b.draws)).as_chunks::<20>().0 {
                let Some(batch) = Entity::from_bits(u64::from(w[0]) | u64::from(w[1]) << 32) else {
                    continue;
                };
                let m: [f32; 16] = std::array::from_fn(|i| f32::from_bits(w[2 + i]));
                d.draws.push(BatchDraw {
                    batch,
                    world_from_local: Mat4::from_cols_array(&m),
                    color: w[18].to_le_bytes(),
                    cull: CULLS.get(w[19] as usize & 3).copied().unwrap_or_default(),
                    wireframe: w[19] & 4 != 0,
                    depth_test: depth,
                    cast_shadow: set.cast_shadow,
                });
            }
        }
        d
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
    /// Local space bounds of the vertices: min, max.
    bounds: [Vec3; 2],
}

/// A batch's data as the pools hold it.
struct Batch {
    vertices: Vec<Packed>,
    triangles: Vec<u32>,
    /// The triangles' edges, two indices each, for wireframe draws.
    lines: Vec<u32>,
}

/// The batch `e` holds, when it is a [`DebugBatch`] with whole triangles of its vertices.
fn load_batch(registry: &Registry, b: Blobs, e: Entity) -> Option<Batch> {
    registry.get::<DebugBatch>(e)?;
    let vertices = read_vertices(registry.blob(e, b.vertices).unwrap_or_default());
    let triangles = words(registry.blob(e, b.indices).unwrap_or_default());
    let n = vertices.len();
    if !triangles.len().is_multiple_of(3) || triangles.iter().any(|&i| i as usize >= n) {
        log::warn!(
            "debug batch {} is not drawn: its indices are no whole triangles of its {n} vertices",
            e.to_bits()
        );
        return None;
    }
    let lines = edges(&triangles);
    Some(Batch {
        vertices,
        triangles,
        lines,
    })
}

/// Each triangle's three edges, two indices each.
fn edges(triangles: &[u32]) -> Vec<u32> {
    let t = triangles.as_chunks::<3>().0;
    t.iter().flat_map(|&[a, b, c]| [a, b, b, c, c, a]).collect()
}

/// One draw of the overlay pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DrawCall {
    pipeline: RenderPipelineHandle,
    vertices: u32,
    item: u32,
}

/// Edge of the shadow map, in texels.
pub(crate) const SHADOW_MAP_SIZE: u32 = 2048;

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
    /// One texel of the map, in meters.
    pub texel: f32,
}

/// An orthographic view along `direction` (the way the light travels) enclosing `points`, with
/// depth 0 nearest to the light.
pub(crate) fn shadow_view(direction: Vec3, points: impl Iterator<Item = Vec3>) -> ShadowView {
    let light_from_world = light_from_world(direction);
    let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for p in points {
        let q = light_from_world.transform_point3(p);
        (min, max) = (min.min(q), max.max(q));
    }
    // Room around the casters, so none touches the edges or the ends of the depth range.
    let margin = Vec3::splat(0.01 * (max - min).max_element() + 0.01);
    box_view(light_from_world, min - margin, max + margin)
}

/// An orthographic view along `direction` enclosing the sphere of `radius` around `centre`, whose
/// texels lie still on the world: the map is as large as the sphere whichever way it is seen from,
/// and it moves across the light's plane a whole texel at a time, so a caster that has not moved is
/// drawn into the same texels wherever `centre` goes. Its depth range moves a texel at a time too,
/// so a `centre` that moves less than a texel any way gives the same view.
pub(crate) fn sphere_shadow_view(
    direction: Vec3,
    centre: Vec3,
    radius: f32,
    // The side of the map the view is drawn into, in texels.
    size: u32,
) -> ShadowView {
    let light_from_world = light_from_world(direction);
    // A hundredth more than the sphere, ten texels a side: room for the texels the filter reads
    // around a point and for the half texel the box moves by below.
    let half = 1.01 * radius;
    let texel = 2.0 * half / size as f32;
    let q = light_from_world.transform_point3(centre);
    let middle = Vec3::new(
        (q.x / texel).round() * texel,
        (q.y / texel).round() * texel,
        (q.z / texel).round() * texel,
    );
    // Half a texel deeper each way, for the half texel the depth range moves by.
    let extent = Vec3::new(half, half, half + 0.5 * texel);
    box_view(light_from_world, middle - extent, middle + extent)
}

/// The light's own frame: it turns with the light and with nothing else.
fn light_from_world(direction: Vec3) -> Mat4 {
    let up = if direction.y.abs() < 0.99 {
        Vec3::Y
    } else {
        Vec3::X
    };
    glam::camera::rh::view::look_to_mat4(Vec3::ZERO, direction, up)
}

/// The orthographic view of the box from `min` to `max` in the light's frame.
fn box_view(light_from_world: Mat4, min: Vec3, max: Vec3) -> ShadowView {
    // The view looks down -z: the caster nearest to the light has the largest z.
    let projection =
        glam::camera::rh::proj::directx::orthographic(min.x, max.x, min.y, max.y, -max.z, -min.z);
    let texel = (max.x - min.x).max(max.y - min.y) / SHADOW_MAP_SIZE as f32;
    ShadowView {
        shadow_from_world: projection * light_from_world,
        // A receiver lying on a caster (a debug shape drawn over its own mesh) stays lit.
        params: [0.03 / (max.z - min.z), 1.5 * texel, 0.0, 0.0],
        texel,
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
    /// The change logs of `DebugBatch` and its blobs.
    logs: ChangeFeed,
    placed: HashMap<Entity, Placed>,
    /// Pool entries in use, including those of freed batches, and those of freed batches
    /// alone: (vertices, indices).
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
        // The same layout the frame builds for a view with one shadow map. This used to be written
        // out here by hand, with the sky and the probes appended in the order the shader expects,
        // and it fell out of step twice when the lighting layout grew -- both times as a faulted
        // module that only showed up as an empty pass list. Asking the frame's own function means
        // there is one place to change.
        let lighting_shadowed = compute(
            device,
            variants,
            shaders::lighting_shadowed,
            "lighting",
            &lighting_kinds(
                &[BindingKind::SampledTexture {
                    sample_type: SampleType::Depth,
                    dimension: ViewDimension::D2,
                }],
                false,
            ),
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
            logs: ChangeFeed::default(),
            placed: HashMap::new(),
            used: (0, 0),
            dead: (0, 0),
            uploaded_batch_bytes: 0,
        })
    }

    /// Brings the batch pools up to date from the change logs: new and changed batches are
    /// appended, freed ones only forgotten. The pools are written again from scratch, compacted,
    /// only when the new batches do not fit or freed batches take more room than live ones.
    fn update_pools(&mut self, device: &mut Device, registry: &mut Registry) -> Result<()> {
        let b = Blobs::new(registry);
        let id = registry.register::<DebugBatch>();
        let changed = match self.logs.poll(registry, |_| {
            vec![
                ChangeLogKey::Component(id),
                ChangeLogKey::Blob(b.vertices),
                ChangeLogKey::Blob(b.indices),
            ]
        }) {
            Poll::Changed(changed) => changed,
            Poll::Nothing => Vec::new(),
            Poll::Missed => {
                let mut all: Vec<Entity> = self.placed.keys().copied().collect();
                registry
                    .query::<(Entity, &DebugBatch)>()
                    .for_each(registry, |(e, _)| all.push(e));
                all.sort_unstable();
                all.dedup();
                all
            }
        };
        if changed.is_empty() {
            return Ok(());
        }
        for e in &changed {
            if let Some(p) = self.placed.remove(e) {
                self.dead.0 += p.vertices;
                self.dead.1 += p.triangles + p.lines;
            }
        }
        let mut new: Vec<(Entity, Batch)> = changed
            .into_iter()
            .filter_map(|e| Some((e, load_batch(registry, b, e)?)))
            .collect();
        let (mut vertices, mut indices) = self.used;
        for (_, b) in &new {
            vertices += b.vertices.len() as u32;
            indices += (b.triangles.len() + b.lines.len()) as u32;
        }
        let fits = u64::from(vertices) * 16 <= self.vertices.size()
            && u64::from(indices) * 4 <= self.indices.size();
        let mostly_dead = 2 * self.dead.0 > self.used.0 || 2 * self.dead.1 > self.used.1;
        let append = fits && !mostly_dead;
        let (mut v, mut i) = if append {
            self.used
        } else {
            // Everything again: the kept batches are unchanged in the Registry.
            let mut kept: Vec<Entity> = self.placed.drain().map(|(e, _)| e).collect();
            kept.sort_unstable();
            let kept = kept
                .into_iter()
                .filter_map(|e| Some((e, load_batch(registry, b, e)?)));
            new = kept.chain(new).collect();
            self.dead = (0, 0);
            (0, 0)
        };
        let (first_vertex, first_index) = (v, i);
        let (mut vertex_data, mut index_data): (Vec<Packed>, Vec<u32>) = (vec![], vec![]);
        for (e, b) in new {
            let bounds = b.vertices.iter().fold(
                [Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)],
                |[min, max], &p| [min.min(position(p)), max.max(position(p))],
            );
            let p = Placed {
                base_vertex: v,
                vertices: b.vertices.len() as u32,
                first_triangle: i,
                triangles: b.triangles.len() as u32,
                first_line: i + b.triangles.len() as u32,
                lines: b.lines.len() as u32,
                bounds,
            };
            vertex_data.extend_from_slice(&b.vertices);
            index_data.extend_from_slice(&b.triangles);
            index_data.extend_from_slice(&b.lines);
            v += p.vertices;
            i += p.triangles + p.lines;
            self.placed.insert(e, p);
        }
        let (vertex_bytes, index_bytes) = (
            bytemuck::cast_slice::<Packed, u8>(&vertex_data),
            bytemuck::cast_slice::<u32, u8>(&index_data),
        );
        if append {
            let at = |n: u32, size: u64| u64::from(n) * size;
            self.vertices
                .write_at(device, at(first_vertex, 16), vertex_bytes)?;
            self.indices
                .write_at(device, at(first_index, 4), index_bytes)?;
        } else {
            self.vertices.write(device, vertex_bytes)?;
            self.indices.write(device, index_bytes)?;
        }
        self.used = (v, i);
        self.uploaded_batch_bytes = (vertex_bytes.len() + index_bytes.len()) as u64;
        Ok(())
    }

    /// Batches in the pools.
    pub fn batches(&self) -> usize {
        self.placed.len()
    }

    /// Uploads what `debug` draws this frame (and the batch pools when the Registry's batches
    /// changed) and lists the draws. `right` and `up` are the camera's axes, which text faces along. Shadows
    /// are cast along `light`, the sun's direction, when there is one; the
    /// light's view of the casters comes back with the frame.
    pub fn prepare(
        &mut self,
        device: &mut Device,
        registry: &mut Registry,
        debug: &DebugDraw,
        right: Vec3,
        up: Vec3,
        light: Option<Vec3>,
    ) -> Result<(DebugFrame, Option<ShadowView>)> {
        self.uploaded_batch_bytes = 0;
        self.update_pools(device, registry)?;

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
            let Some(&p) = self.placed.get(&d.batch) else {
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
                let [lo, hi] = p.bounds;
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

    fn sets(registry: &mut Registry) -> Vec<(Entity, LineSet)> {
        let mut sets = vec![];
        registry
            .query::<(Entity, &LineSet)>()
            .for_each(registry, |(e, s)| sets.push((e, *s)));
        sets
    }

    #[test]
    fn geometry_written_into_line_sets_reads_back_the_same_with_one_set_per_mode() {
        let mut registry = Registry::new();
        let v = [DebugDrawVertex::default(); 3];
        let batch = spawn_debug_batch(&mut registry, &v, &[0, 1, 2]);
        let mut d = DebugDraw::default();
        assert!(d.is_empty());
        d.line(Vec3::ZERO, Vec3::X, RED, true);
        d.line(Vec3::ZERO, Vec3::Y, RED, false);
        d.triangle_casting_shadow(Vec3::ZERO, Vec3::X, Vec3::Y, RED, true);
        d.text(Vec3::new(1.0, 2.0, 3.0), "hi?", RED, 0.5);
        let m = Mat4::from_translation(Vec3::X);
        d.draw_batch(batch, m, RED, DebugCull::Front, true, true);
        let mut written = vec![];
        d.write(&mut registry, &mut written);
        // Without depth test, with depth test, and depth tested casting shadows.
        assert_eq!(written.len(), 3);
        let all = sets(&mut registry);
        let back = DebugDraw::read(&mut registry, &all);
        let counts = |d: &DebugDraw| {
            let n = (d.lines(), d.triangles(), d.texts(), d.batch_draws());
            (n, d.shadow_casters())
        };
        assert_eq!(counts(&back), ((2, 1, 1, 1), 1));
        assert_eq!(back.lines, d.lines);
        assert_eq!(back.triangles, d.triangles);
        let t = &back.texts[0];
        assert_eq!(
            (t.text.as_str(), t.position, t.height),
            ("hi?", Vec3::new(1.0, 2.0, 3.0), 0.5)
        );
        let b = back.draws[0];
        assert_eq!(
            (b.batch, b.world_from_local, b.cull),
            (batch, m, DebugCull::Front)
        );
        assert!(b.wireframe && b.depth_test && !b.cast_shadow);
        // Writing less reuses the first set and despawns the others.
        let mut fewer = DebugDraw::default();
        fewer.line(Vec3::ZERO, Vec3::Z, RED, false);
        let first = written[0];
        fewer.write(&mut registry, &mut written);
        assert_eq!(written, [first]);
        assert_eq!(sets(&mut registry).len(), 1);
        DebugDraw::default().write(&mut registry, &mut written);
        assert!(written.is_empty() && sets(&mut registry).is_empty());
    }

    #[test]
    fn a_batch_keeps_each_triangle_edge_for_wireframe_draws() {
        assert_eq!(
            edges(&[0, 1, 2, 0, 2, 3]),
            [0, 1, 1, 2, 2, 0, 0, 2, 2, 3, 3, 0]
        );
    }

    #[test]
    #[should_panic(expected = "index 3 of a batch with 3 vertices")]
    fn a_batch_index_past_its_vertices_is_rejected() {
        let v = [DebugDrawVertex::default(); 3];
        spawn_debug_batch(&mut Registry::new(), &v, &[0, 1, 3]);
    }

    #[test]
    fn a_batch_entity_with_indices_past_its_vertices_is_not_loaded() {
        let mut registry = Registry::new();
        let v = [DebugDrawVertex::default(); 3];
        let e = spawn_debug_batch(&mut registry, &v, &[0, 1, 2]);
        let b = Blobs::new(&mut registry);
        assert_eq!(load_batch(&registry, b, e).unwrap().triangles, [0, 1, 2]);
        registry.set_blob(e, b.indices, le_bytes(&[0, 1, 3]));
        assert!(load_batch(&registry, b, e).is_none());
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

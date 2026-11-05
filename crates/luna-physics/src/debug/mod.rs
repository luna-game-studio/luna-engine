//! Debug drawing, modeled on Jolt's `DebugRenderer`.
//!
//! [`DebugRenderer`] is the interface a renderer implements: lines, triangles, 3D text and
//! retained triangle batches with levels of detail ([`Geometry`]). Everything else (boxes,
//! spheres, capsules, cones, constraint limits, ...) is a provided method built on those, using
//! the shared geometries in [`DebugGeometryCache`]. [`DebugRendererSimple`] turns batches into
//! lines and triangles for renderers that only draw those; [`DebugRendererRecorder`] and
//! [`DebugRendererPlayback`] record frames into a byte stream and play them back.
//!
//! What the physics objects draw lives next to this module: bodies and shapes
//! ([`BodyDrawSettings`], `PhysicsWorld::draw_bodies`), constraints, the broadphase, contacts,
//! soft bodies, vehicles, characters, skeleton poses and ragdolls.

mod bodies;
mod broadphase;
mod character;
mod constraints;
mod contacts;
mod ragdoll;
mod recorder;
mod shapes;
mod simple;
mod skeleton;
mod soft_body;
mod states;
mod step;
#[cfg(test)]
mod tests;
mod vehicle;

use std::any::Any;
use std::collections::HashMap;
use std::sync::Arc;

pub use bodies::{BodyDrawFilter, BodyDrawSettings, ShapeColor, SoftBodyConstraintColor};
pub(crate) use character::CharacterTrace;
pub use character::{CharacterVirtualDrawSettings, CharacterVirtualTraceSettings};
pub use recorder::{
    DebugRendererPlayback, DebugRendererRecorder, GeometryBlob, LineBlob, RecordedFrame, TextBlob,
    TriangleBlob,
};
pub use shapes::{draw_shape, draw_shape_get_support_function, draw_shape_get_supporting_face};
pub use simple::{DebugRendererSimple, SimpleRenderer};
pub use skeleton::SkeletonPoseDrawSettings;
pub use states::StateDrawer;
pub(crate) use states::{BUILDER_DRAW_SCALE, BuilderStates};
pub use step::{DebugDrawList, DebugDrawRecorder, StepDrawSettings};
pub(crate) use step::{query_draw, query_draws, with_query_draw};

use crate::geometry::{AABox, OrientedBox, Plane};
use crate::math::{
    Affine3A, LARGE_FLOAT, Mat3A, PI, Quat, RVec3, Vec2, Vec3, Vec3A, cos,
    normalized_perpendicular, sin, to_rvec3,
};
use crate::shape::ShapeRef;

/// An RGBA color, 8 bits per channel (sRGB).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const BLACK: Color = Color::new(0, 0, 0);
    pub const DARK_RED: Color = Color::new(128, 0, 0);
    pub const RED: Color = Color::new(255, 0, 0);
    pub const DARK_GREEN: Color = Color::new(0, 128, 0);
    pub const GREEN: Color = Color::new(0, 255, 0);
    pub const DARK_BLUE: Color = Color::new(0, 0, 128);
    pub const BLUE: Color = Color::new(0, 0, 255);
    pub const YELLOW: Color = Color::new(255, 255, 0);
    pub const PURPLE: Color = Color::new(255, 0, 255);
    pub const CYAN: Color = Color::new(0, 255, 255);
    pub const ORANGE: Color = Color::new(255, 128, 0);
    pub const DARK_ORANGE: Color = Color::new(128, 64, 0);
    pub const GREY: Color = Color::new(128, 128, 128);
    pub const LIGHT_GREY: Color = Color::new(192, 192, 192);
    pub const WHITE: Color = Color::new(255, 255, 255);

    /// An opaque color.
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn from_array(c: [u8; 4]) -> Self {
        Self::rgba(c[0], c[1], c[2], c[3])
    }

    pub const fn to_array(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }

    /// Red in the lowest byte, alpha in the highest.
    pub const fn to_u32(self) -> u32 {
        u32::from_le_bytes(self.to_array())
    }

    pub const fn from_u32(c: u32) -> Self {
        Self::from_array(c.to_le_bytes())
    }

    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    /// Every channel multiplied by `intensity` (alpha kept).
    pub fn scaled(self, intensity: f32) -> Self {
        let s = |c: u8| (c as f32 * intensity) as u8;
        Self::rgba(s(self.r), s(self.g), s(self.b), self.a)
    }

    /// Perceived brightness, 0..=255.
    pub fn intensity(self) -> u8 {
        ((self.r as u32 * 54 + self.g as u32 * 183 + self.b as u32 * 19) >> 8) as u8
    }

    /// One of 36 colors that are easy to tell apart, cycling with `index`.
    pub fn distinct(index: u32) -> Self {
        const C: [[u8; 3]; 36] = [
            [255, 0, 0],
            [204, 143, 102],
            [226, 242, 0],
            [41, 166, 124],
            [0, 170, 255],
            [69, 38, 153],
            [153, 38, 130],
            [229, 57, 80],
            [204, 0, 0],
            [255, 170, 0],
            [85, 128, 0],
            [64, 255, 217],
            [0, 75, 140],
            [161, 115, 230],
            [242, 61, 157],
            [178, 101, 89],
            [140, 94, 0],
            [181, 217, 108],
            [64, 242, 255],
            [77, 117, 153],
            [157, 61, 242],
            [140, 0, 56],
            [127, 57, 32],
            [204, 173, 51],
            [64, 255, 64],
            [38, 145, 153],
            [0, 102, 255],
            [242, 0, 226],
            [153, 77, 107],
            [229, 92, 0],
            [140, 126, 70],
            [0, 179, 71],
            [0, 194, 242],
            [27, 0, 204],
            [230, 115, 222],
            [127, 0, 17],
        ];
        let [r, g, b] = C[index as usize % C.len()];
        Self::new(r, g, b)
    }

    /// Green at 0, yellow at 0.5, red at 1.
    pub fn green_red_gradient(value: f32) -> Self {
        if value < 0.0 {
            Self::GREEN
        } else if value < 0.5 {
            Self::new((510.0 * value) as u8, 255, 0)
        } else if value < 1.0 {
            Self::new(255, (510.0 * (1.0 - value)) as u8, 0)
        } else {
            Self::RED
        }
    }
}

/// Channel-wise product, as 8 bit fixed point (`255 * 255 >> 8 = 254`).
impl std::ops::Mul for Color {
    type Output = Color;
    fn mul(self, o: Color) -> Color {
        let m = |a: u8, b: u8| ((a as u32 * b as u32) >> 8) as u8;
        Color::rgba(
            m(self.r, o.r),
            m(self.g, o.g),
            m(self.b, o.b),
            m(self.a, o.a),
        )
    }
}

/// Whether a solid shape casts a shadow (renderers without shadows ignore it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CastShadow {
    On,
    #[default]
    Off,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DrawMode {
    #[default]
    Solid,
    Wireframe,
}

/// Which side of a batch's triangles is not drawn (front faces are counter clockwise).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CullMode {
    #[default]
    CullBackFace,
    CullFrontFace,
    Off,
}

/// A vertex of a triangle batch.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DebugVertex {
    pub position: Vec3,
    pub normal: Vec3,
    pub uv: Vec2,
    pub color: Color,
}

impl DebugVertex {
    pub fn new(position: Vec3, normal: Vec3, uv: Vec2, color: Color) -> Self {
        Self {
            position,
            normal,
            uv,
            color,
        }
    }
}

/// A triangle of a batch, with its own vertices.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DebugTriangle {
    pub v: [DebugVertex; 3],
}

impl DebugTriangle {
    /// A flat triangle with the face normal on every vertex.
    pub fn new(v1: Vec3A, v2: Vec3A, v3: Vec3A, color: Color) -> Self {
        let n = (v2 - v1).cross(v3 - v1);
        let len = n.length();
        let normal = if len > 0.0 { n / len } else { n };
        let vertex = |p: Vec3A| DebugVertex::new(p.into(), normal.into(), Vec2::ZERO, color);
        Self {
            v: [vertex(v1), vertex(v2), vertex(v3)],
        }
    }

    /// As [`new`](Self::new), with texture coordinates projected along `uv_direction` from
    /// `uv_origin` in the triangle's plane.
    pub fn with_uv(
        v1: Vec3A,
        v2: Vec3A,
        v3: Vec3A,
        color: Color,
        uv_origin: Vec3A,
        uv_direction: Vec3A,
    ) -> Self {
        let mut t = Self::new(v1, v2, v3, color);
        let axis2 = Vec3A::from(t.v[0].normal).cross(uv_direction);
        for (v, p) in t.v.iter_mut().zip([v1, v2, v3]) {
            let d = p - uv_origin;
            v.uv = Vec2::new(uv_direction.dot(d), axis2.dot(d));
        }
        t
    }
}

/// A renderer's handle to triangles it keeps (GPU buffers, a copy, an id in a stream).
pub type Batch = Arc<dyn Any + Send + Sync>;

/// One level of detail: drawn while the camera is within `distance` (scaled by the LOD scale).
#[derive(Clone)]
pub struct Lod {
    pub batch: Batch,
    pub distance: f32,
}

/// Triangle batches for several levels of detail, most detailed first, and the local bounds of
/// the most detailed one.
#[derive(Clone)]
pub struct Geometry {
    pub lods: Vec<Lod>,
    pub bounds: AABox,
}

/// Shared geometry; renderers may key caches by its address.
pub type GeometryRef = Arc<Geometry>;

impl Geometry {
    pub fn new(bounds: AABox) -> Self {
        Self {
            lods: Vec::new(),
            bounds,
        }
    }

    /// A geometry with a single level of detail.
    pub fn from_batch(batch: Batch, bounds: AABox) -> Self {
        Self {
            lods: vec![Lod {
                batch,
                distance: LARGE_FLOAT,
            }],
            bounds,
        }
    }

    /// The first level whose distance (times `sqrt(lod_scale_sq)`) reaches the camera, or the
    /// coarsest.
    pub fn lod(&self, camera: Vec3A, world_bounds: &AABox, lod_scale_sq: f32) -> &Lod {
        let dist_sq = world_bounds.sq_distance_to(camera);
        self.lods
            .iter()
            .find(|l| dist_sq <= lod_scale_sq * l.distance * l.distance)
            .unwrap_or_else(|| self.lods.last().expect("a geometry has at least one LOD"))
    }
}

/// Bounds of a list of vertices.
pub fn calculate_bounds(vertices: &[DebugVertex]) -> AABox {
    let mut b = AABox::EMPTY;
    for v in vertices {
        b.encapsulate(v.position.into());
    }
    b
}

/// True when `bounds` lies entirely on the outside (negative side) of one of `planes`; for
/// culling against a view frustum given as inward facing planes.
pub fn is_outside(bounds: &AABox, planes: &[Plane]) -> bool {
    planes.iter().any(|p| {
        let n = p.normal();
        // The box corner farthest along the normal.
        let corner = Vec3A::select(n.cmpge(Vec3A::ZERO), bounds.max, bounds.min);
        p.signed_distance(corner) < 0.0
    })
}

/// Levels of detail made for the built-in geometries, most detailed first.
const MAX_LEVEL: u32 = 4;
/// Distance at which each level is used, for an object of about size 1.
const LOD_DISTANCE_FOR_LEVEL: [f32; 4] = [5.0, 10.0, 40.0, LARGE_FLOAT];

/// The unit shapes the provided draw methods scale into place.
pub struct StandardGeometries {
    pub unit_box: GeometryRef,
    pub sphere: GeometryRef,
    pub capsule_top: GeometryRef,
    pub capsule_mid: GeometryRef,
    pub capsule_bottom: GeometryRef,
    pub open_cone: GeometryRef,
    pub cylinder: GeometryRef,
}

/// Caches of a [`DebugRenderer`]: the standard geometries (made on first use) and geometries
/// made for particular arguments (cone and pyramid limits, pies, tapered cylinders, shapes).
/// Argument and shape geometries not used during a frame are dropped at the next
/// [`DebugRenderer::next_frame`].
#[derive(Default)]
pub struct DebugGeometryCache {
    standard: Option<Arc<StandardGeometries>>,
    current: HashMap<CacheKey, GeometryEntry>,
    previous: HashMap<CacheKey, GeometryEntry>,
}

/// What a cached geometry was made for.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum CacheKey {
    SwingCone([u32; 2]),
    SwingPyramid([u32; 4]),
    Pie(u32),
    TaperedCylinder([u32; 4]),
    /// A shape's triangles by the shape's address and how they are colored.
    Shape(usize, shapes::TriangleColors),
}

struct GeometryEntry {
    geometry: Option<GeometryRef>,
    /// Keeps a cached shape alive, so its address cannot be reused while the entry exists.
    _shape: Option<ShapeRef>,
}

impl DebugGeometryCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Geometries kept for particular arguments or shapes (for tests and stats).
    pub fn cached_geometries(&self) -> usize {
        self.current.len() + self.previous.len()
    }

    /// The geometry made for `key`, moving it to this frame's cache.
    pub(crate) fn get(&mut self, key: CacheKey) -> Option<Option<GeometryRef>> {
        if let Some(e) = self.current.get(&key) {
            return Some(e.geometry.clone());
        }
        let e = self.previous.remove(&key)?;
        let g = e.geometry.clone();
        self.current.insert(key, e);
        Some(g)
    }

    pub(crate) fn insert(
        &mut self,
        key: CacheKey,
        geometry: Option<GeometryRef>,
        shape: Option<ShapeRef>,
    ) {
        self.current.insert(
            key,
            GeometryEntry {
                geometry,
                _shape: shape,
            },
        );
    }

    fn next_frame(&mut self) {
        self.previous = std::mem::take(&mut self.current);
    }
}

/// The interface debug drawing goes through. A renderer implements the required methods; the
/// provided ones draw everything else with them.
///
/// Positions are world space. Batches hold triangles in local space; `draw_geometry` places them
/// with a model matrix, picks a level of detail from `world_bounds` and `lod_scale_sq` and may
/// skip geometry whose `world_bounds` are not visible.
pub trait DebugRenderer {
    fn draw_line(&mut self, from: RVec3, to: RVec3, color: Color);

    fn draw_triangle(
        &mut self,
        v1: RVec3,
        v2: RVec3,
        v3: RVec3,
        color: Color,
        cast_shadow: CastShadow,
    );

    fn create_triangle_batch(&mut self, triangles: &[DebugTriangle]) -> Batch;

    /// A batch of triangles `indices[3 i..3 i + 3]` into `vertices`.
    fn create_triangle_batch_indexed(&mut self, vertices: &[DebugVertex], indices: &[u32])
    -> Batch;

    #[allow(clippy::too_many_arguments)]
    fn draw_geometry(
        &mut self,
        model: &Affine3A,
        world_bounds: &AABox,
        lod_scale_sq: f32,
        color: Color,
        geometry: &GeometryRef,
        cull: CullMode,
        cast_shadow: CastShadow,
        mode: DrawMode,
    );

    /// Text facing the camera, `height` meters tall.
    fn draw_text_3d(&mut self, position: RVec3, text: &str, color: Color, height: f32);

    /// The caches the provided methods use; a renderer owns one.
    fn geometry_cache(&mut self) -> &mut DebugGeometryCache;

    /// Call once per frame: drops argument and shape geometries the last frame did not use.
    fn next_frame(&mut self) {
        self.geometry_cache().next_frame();
    }

    /// [`draw_geometry`](Self::draw_geometry) with bounds and LOD scale taken from the geometry
    /// and the model matrix.
    fn draw_geometry_placed(
        &mut self,
        model: &Affine3A,
        color: Color,
        geometry: &GeometryRef,
        cull: CullMode,
        cast_shadow: CastShadow,
        mode: DrawMode,
    ) {
        let m = &model.matrix3;
        let scale_sq = m
            .x_axis
            .length_squared()
            .max(m.y_axis.length_squared())
            .max(m.z_axis.length_squared());
        let bounds = geometry.bounds.transformed(model);
        self.draw_geometry(
            model,
            &bounds,
            scale_sq,
            color,
            geometry,
            cull,
            cast_shadow,
            mode,
        );
    }

    /// The 12 edges of a box.
    fn draw_wire_box(&mut self, b: &AABox, color: Color) {
        self.draw_wire_box_transformed(&Affine3A::IDENTITY, b, color);
    }

    fn draw_wire_box_oriented(&mut self, b: &OrientedBox, color: Color) {
        let e = b.half_extents;
        self.draw_wire_box_transformed(&b.orientation, &AABox::new(-e, e), color);
    }

    fn draw_wire_box_transformed(&mut self, m: &Affine3A, b: &AABox, color: Color) {
        let v = |x: bool, y: bool, z: bool| {
            let p = Vec3A::new(
                if x { b.max.x } else { b.min.x },
                if y { b.max.y } else { b.min.y },
                if z { b.max.z } else { b.min.z },
            );
            to_rvec3(m.transform_point3a(p))
        };
        let c = [
            v(false, false, false),
            v(false, false, true),
            v(false, true, false),
            v(false, true, true),
            v(true, false, false),
            v(true, false, true),
            v(true, true, false),
            v(true, true, true),
        ];
        for (a, b) in [
            (0, 1),
            (0, 2),
            (0, 4),
            (1, 3),
            (1, 5),
            (2, 3),
            (2, 6),
            (3, 7),
            (4, 5),
            (4, 6),
            (5, 7),
            (6, 7),
        ] {
            self.draw_line(c[a], c[b], color);
        }
    }

    /// Three axis aligned lines of length `2 size` through `position`.
    fn draw_marker(&mut self, position: RVec3, color: Color, size: f32) {
        for axis in [Vec3A::Y, Vec3A::X, Vec3A::Z] {
            let d = to_rvec3(axis * size);
            self.draw_line(position - d, position + d, color);
        }
    }

    /// A line with an arrow head of `size` at `to` (no head when `size` is 0).
    fn draw_arrow(&mut self, from: RVec3, to: RVec3, color: Color, size: f32) {
        self.draw_line(from, to, color);
        if size > 0.0 {
            let mut dir = crate::math::to_vec3a(to - from);
            let len = dir.length();
            dir = if len != 0.0 {
                dir * (size / len)
            } else {
                Vec3A::new(size, 0.0, 0.0)
            };
            let perp = size * normalized_perpendicular(dir);
            self.draw_line(to - to_rvec3(dir - perp), to, color);
            self.draw_line(to - to_rvec3(dir + perp), to, color);
        }
    }

    /// Red, green and blue arrows of length `size` along the X, Y and Z axes of `m`.
    fn draw_coordinate_system(&mut self, m: &Affine3A, size: f32) {
        let origin = to_rvec3(m.translation);
        for (axis, color) in [
            (Vec3A::X, Color::RED),
            (Vec3A::Y, Color::GREEN),
            (Vec3A::Z, Color::BLUE),
        ] {
            let to = to_rvec3(m.transform_point3a(axis * size));
            self.draw_arrow(origin, to, color, 0.1 * size);
        }
    }

    /// A square of half size `size` with its diagonals, and the normal as an arrow.
    fn draw_plane(&mut self, point: RVec3, normal: Vec3A, color: Color, size: f32) {
        let mut perp1 = normal.cross(Vec3A::Y).try_normalize().unwrap_or(Vec3A::X);
        let perp2 = perp1.cross(normal).normalize();
        perp1 = normal.cross(perp2);
        let corner = |a: f32, b: f32| point + to_rvec3(size * (a * perp1 + b * perp2));
        let c = [
            corner(1.0, 1.0),
            corner(1.0, -1.0),
            corner(-1.0, -1.0),
            corner(-1.0, 1.0),
        ];
        self.draw_line(c[0], c[2], color);
        self.draw_line(c[1], c[3], color);
        for i in 0..4 {
            self.draw_line(c[i], c[(i + 1) % 4], color);
        }
        self.draw_arrow(point, point + to_rvec3(size * normal), color, 0.1 * size);
    }

    fn draw_wire_triangle(&mut self, v1: RVec3, v2: RVec3, v3: RVec3, color: Color) {
        self.draw_line(v1, v2, color);
        self.draw_line(v2, v3, color);
        self.draw_line(v3, v1, color);
    }

    /// The closed outline of `vertices` placed by `m`, each edge an arrow of `arrow_size`.
    fn draw_wire_polygon(
        &mut self,
        m: &Affine3A,
        vertices: &[Vec3A],
        color: Color,
        arrow_size: f32,
    ) {
        let n = vertices.len();
        for i in 0..n {
            let a = to_rvec3(m.transform_point3a(vertices[i]));
            let b = to_rvec3(m.transform_point3a(vertices[(i + 1) % n]));
            self.draw_arrow(a, b, color, arrow_size);
        }
    }

    /// A sphere outline made of `8 * 4^level` triangles.
    fn draw_wire_sphere(&mut self, center: RVec3, radius: f32, color: Color, level: u32) {
        let m = Affine3A::from_scale_rotation_translation(
            Vec3::splat(radius),
            Quat::IDENTITY,
            crate::math::to_vec3a(center).into(),
        );
        self.draw_wire_unit_sphere(&m, color, level);
    }

    fn draw_wire_unit_sphere(&mut self, m: &Affine3A, color: Color, level: u32) {
        for sx in [Vec3A::X, -Vec3A::X] {
            for sy in [Vec3A::Y, -Vec3A::Y] {
                for sz in [Vec3A::Z, -Vec3A::Z] {
                    wire_unit_sphere_recursive(self, m, color, sx, sy, sz, level);
                }
            }
        }
    }

    /// A solid (or wireframe) box.
    fn draw_box(&mut self, b: &AABox, color: Color, cast_shadow: CastShadow, mode: DrawMode) {
        self.draw_box_transformed(&Affine3A::IDENTITY, b, color, cast_shadow, mode);
    }

    fn draw_box_transformed(
        &mut self,
        m: &Affine3A,
        b: &AABox,
        color: Color,
        cast_shadow: CastShadow,
        mode: DrawMode,
    ) {
        // A zero edge would make the matrix singular.
        let local = Affine3A::from_scale_rotation_translation(
            b.extent().max(Vec3A::splat(1.0e-6)).into(),
            Quat::IDENTITY,
            b.center().into(),
        );
        let g = standard_geometries(self).unit_box.clone();
        self.draw_geometry_placed(
            &(*m * local),
            color,
            &g,
            CullMode::CullBackFace,
            cast_shadow,
            mode,
        );
    }

    fn draw_sphere(
        &mut self,
        center: RVec3,
        radius: f32,
        color: Color,
        cast_shadow: CastShadow,
        mode: DrawMode,
    ) {
        let m = Affine3A::from_scale_rotation_translation(
            Vec3::splat(radius),
            Quat::IDENTITY,
            crate::math::to_vec3a(center).into(),
        );
        self.draw_unit_sphere(&m, color, cast_shadow, mode);
    }

    fn draw_unit_sphere(
        &mut self,
        m: &Affine3A,
        color: Color,
        cast_shadow: CastShadow,
        mode: DrawMode,
    ) {
        let g = standard_geometries(self).sphere.clone();
        self.draw_geometry_placed(m, color, &g, CullMode::CullBackFace, cast_shadow, mode);
    }

    /// A capsule along the Y axis of `m`.
    fn draw_capsule(
        &mut self,
        m: &Affine3A,
        half_height_of_cylinder: f32,
        radius: f32,
        color: Color,
        cast_shadow: CastShadow,
        mode: DrawMode,
    ) {
        let s = standard_geometries(self);
        let h = half_height_of_cylinder;
        let local = AABox::new(
            Vec3A::new(-radius, -h - radius, -radius),
            Vec3A::new(radius, h + radius, radius),
        );
        let bounds = local.transformed(m);
        let radius_sq = radius * radius;
        let scale = Affine3A::from_scale(Vec3::splat(radius));
        let cull = CullMode::CullBackFace;
        let bottom = *m * Affine3A::from_translation(Vec3::new(0.0, -h, 0.0)) * scale;
        self.draw_geometry(
            &bottom,
            &bounds,
            radius_sq,
            color,
            &s.capsule_bottom,
            cull,
            cast_shadow,
            mode,
        );
        let top = *m * Affine3A::from_translation(Vec3::new(0.0, h, 0.0)) * scale;
        self.draw_geometry(
            &top,
            &bounds,
            radius_sq,
            color,
            &s.capsule_top,
            cull,
            cast_shadow,
            mode,
        );
        let mid = *m * Affine3A::from_scale(Vec3::new(radius, h, radius));
        self.draw_geometry(
            &mid,
            &bounds,
            radius_sq,
            color,
            &s.capsule_mid,
            cull,
            cast_shadow,
            mode,
        );
    }

    /// A cylinder along the Y axis of `m`.
    fn draw_cylinder(
        &mut self,
        m: &Affine3A,
        half_height: f32,
        radius: f32,
        color: Color,
        cast_shadow: CastShadow,
        mode: DrawMode,
    ) {
        let g = standard_geometries(self).cylinder.clone();
        let t = *m * Affine3A::from_scale(Vec3::new(radius, half_height, radius));
        let bounds = g.bounds.transformed(&t);
        self.draw_geometry(
            &t,
            &bounds,
            radius * radius,
            color,
            &g,
            CullMode::CullBackFace,
            cast_shadow,
            mode,
        );
    }

    /// A cone without cap from `top` along `axis` (a negative angle flips it), `length` long.
    #[allow(clippy::too_many_arguments)]
    fn draw_open_cone(
        &mut self,
        top: RVec3,
        axis: Vec3A,
        perpendicular: Vec3A,
        half_angle: f32,
        length: f32,
        color: Color,
        cast_shadow: CastShadow,
        mode: DrawMode,
    ) {
        let axis_v = half_angle.signum() * length * axis;
        let scale = length * crate::math::tan(half_angle.abs());
        if scale != 0.0 {
            let perp1 = scale * perpendicular;
            let perp2 = scale * axis.cross(perpendicular);
            let m = Affine3A::from_mat3_translation(
                Mat3A::from_cols(perp1, axis_v, perp2).into(),
                crate::math::to_vec3a(top).into(),
            );
            let g = standard_geometries(self).open_cone.clone();
            self.draw_geometry_placed(&m, color, &g, CullMode::Off, cast_shadow, mode);
        }
    }

    /// The cone a swing twist constraint lets the X axis of `m` move in (half angles about Y
    /// and Z), `edge_length` long.
    #[allow(clippy::too_many_arguments)]
    fn draw_swing_cone_limits(
        &mut self,
        m: &Affine3A,
        swing_y_half_angle: f32,
        swing_z_half_angle: f32,
        edge_length: f32,
        color: Color,
        cast_shadow: CastShadow,
        mode: DrawMode,
    ) {
        let key = CacheKey::SwingCone([swing_y_half_angle.to_bits(), swing_z_half_angle.to_bits()]);
        let g = cached(self, key, |r| {
            swing_cone_geometry(r, swing_y_half_angle, swing_z_half_angle)
        });
        if let Some(g) = g {
            let t = *m * Affine3A::from_scale(Vec3::splat(edge_length));
            self.draw_geometry_placed(&t, color, &g, CullMode::Off, cast_shadow, mode);
        }
    }

    /// The pyramid a swing twist constraint in pyramid mode lets the X axis of `m` move in.
    #[allow(clippy::too_many_arguments)]
    fn draw_swing_pyramid_limits(
        &mut self,
        m: &Affine3A,
        min_swing_y: f32,
        max_swing_y: f32,
        min_swing_z: f32,
        max_swing_z: f32,
        edge_length: f32,
        color: Color,
        cast_shadow: CastShadow,
        mode: DrawMode,
    ) {
        let key = CacheKey::SwingPyramid(
            [min_swing_y, max_swing_y, min_swing_z, max_swing_z].map(f32::to_bits),
        );
        let g = cached(self, key, |r| {
            Some(swing_pyramid_geometry(
                r,
                min_swing_y,
                max_swing_y,
                min_swing_z,
                max_swing_z,
            ))
        });
        if let Some(g) = g {
            let t = *m * Affine3A::from_scale(Vec3::splat(edge_length));
            self.draw_geometry_placed(&t, color, &g, CullMode::Off, cast_shadow, mode);
        }
    }

    /// A circle sector around `normal` from `min_angle` to `max_angle`, measured from `axis`.
    #[allow(clippy::too_many_arguments)]
    fn draw_pie(
        &mut self,
        center: RVec3,
        radius: f32,
        normal: Vec3A,
        axis: Vec3A,
        min_angle: f32,
        max_angle: f32,
        color: Color,
        cast_shadow: CastShadow,
        mode: DrawMode,
    ) {
        if min_angle >= max_angle {
            return;
        }
        let delta = max_angle - min_angle;
        let g = cached(self, CacheKey::Pie(delta.to_bits()), |r| {
            Some(pie_geometry(r, delta))
        });
        let Some(g) = g else { return };
        let basis = Affine3A::from_mat3_translation(
            Mat3A::from_cols(radius * axis, radius * normal, radius * normal.cross(axis)).into(),
            crate::math::to_vec3a(center).into(),
        );
        let m = basis * Affine3A::from_rotation_y(-min_angle);
        self.draw_geometry_placed(&m, color, &g, CullMode::Off, cast_shadow, mode);
    }

    /// A cylinder along Y from `bottom` to `top` whose radius changes from `bottom_radius` to
    /// `top_radius`.
    #[allow(clippy::too_many_arguments)]
    fn draw_tapered_cylinder(
        &mut self,
        m: &Affine3A,
        top: f32,
        bottom: f32,
        top_radius: f32,
        bottom_radius: f32,
        color: Color,
        cast_shadow: CastShadow,
        mode: DrawMode,
    ) {
        let key =
            CacheKey::TaperedCylinder([top, bottom, top_radius, bottom_radius].map(f32::to_bits));
        let g = cached(self, key, |r| {
            let max_radius = top_radius.max(bottom_radius);
            let mut g = Geometry::new(AABox::new(
                Vec3A::new(-max_radius, bottom, -max_radius),
                Vec3A::new(max_radius, top, max_radius),
            ));
            for level in (1..=MAX_LEVEL).rev() {
                let batch = create_cylinder(r, top, bottom, top_radius, bottom_radius, level);
                g.lods.push(Lod {
                    batch,
                    distance: LOD_DISTANCE_FOR_LEVEL[(MAX_LEVEL - level) as usize],
                });
            }
            Some(Arc::new(g))
        });
        if let Some(g) = g {
            self.draw_geometry_placed(m, color, &g, CullMode::CullBackFace, cast_shadow, mode);
        }
    }

    /// A batch approximating a convex shape from its support function: `8 * 4^level` triangles,
    /// with the batch's local bounds.
    fn create_triangle_batch_for_convex(
        &mut self,
        support: &dyn Fn(Vec3A) -> Vec3A,
        level: u32,
    ) -> (Batch, AABox) {
        let (vertices, indices) = convex_vertices(support, level);
        let bounds = calculate_bounds(&vertices);
        (
            self.create_triangle_batch_indexed(&vertices, &indices),
            bounds,
        )
    }

    /// A geometry with 4 levels of detail approximating a convex shape.
    fn create_triangle_geometry_for_convex(
        &mut self,
        support: &dyn Fn(Vec3A) -> Vec3A,
    ) -> GeometryRef {
        let mut g: Option<Geometry> = None;
        for level in (1..=MAX_LEVEL).rev() {
            let (batch, bounds) = self.create_triangle_batch_for_convex(support, level);
            let distance = LOD_DISTANCE_FOR_LEVEL[(MAX_LEVEL - level) as usize];
            g.get_or_insert_with(|| Geometry::new(bounds))
                .lods
                .push(Lod { batch, distance });
        }
        Arc::new(g.expect("at least one level"))
    }

    /// A batch from positions and triangles (vertex normals averaged from the faces).
    fn create_triangle_batch_from_positions(
        &mut self,
        positions: &[Vec3],
        triangles: &[[u32; 3]],
    ) -> Batch {
        let mut vertices: Vec<DebugVertex> = positions
            .iter()
            .map(|&p| DebugVertex::new(p, Vec3::ZERO, Vec2::ZERO, Color::WHITE))
            .collect();
        for t in triangles {
            let p = t.map(|i| Vec3A::from(vertices[i as usize].position));
            let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
            for &i in t {
                vertices[i as usize].normal += Vec3::from(n);
            }
        }
        for v in &mut vertices {
            v.normal = v.normal.normalize_or_zero();
        }
        let indices: Vec<u32> = triangles.iter().flatten().copied().collect();
        self.create_triangle_batch_indexed(&vertices, &indices)
    }
}

/// Looks `key` up in the renderer's cache, making and storing the geometry when missing.
pub(crate) fn cached<R: DebugRenderer + ?Sized>(
    r: &mut R,
    key: CacheKey,
    make: impl FnOnce(&mut R) -> Option<GeometryRef>,
) -> Option<GeometryRef> {
    if let Some(g) = r.geometry_cache().get(key) {
        return g;
    }
    let g = make(r);
    r.geometry_cache().insert(key, g.clone(), None);
    g
}

/// The renderer's standard geometries, made on first use.
pub fn standard_geometries<R: DebugRenderer + ?Sized>(r: &mut R) -> Arc<StandardGeometries> {
    if let Some(s) = &r.geometry_cache().standard {
        return s.clone();
    }
    let s = Arc::new(create_standard_geometries(r));
    r.geometry_cache().standard = Some(s.clone());
    s
}

fn wire_unit_sphere_recursive<R: DebugRenderer + ?Sized>(
    r: &mut R,
    m: &Affine3A,
    color: Color,
    d1: Vec3A,
    d2: Vec3A,
    d3: Vec3A,
    level: u32,
) {
    if level == 0 {
        let [a, b, c] = [d1, d2, d3].map(|d| to_rvec3(m.transform_point3a(d)));
        r.draw_line(a, b, color);
        r.draw_line(b, c, color);
        r.draw_line(c, a, color);
    } else {
        let c1 = (d1 + d2).normalize();
        let c2 = (d2 + d3).normalize();
        let c3 = (d3 + d1).normalize();
        wire_unit_sphere_recursive(r, m, color, d1, c1, c3, level - 1);
        wire_unit_sphere_recursive(r, m, color, c1, c2, c3, level - 1);
        wire_unit_sphere_recursive(r, m, color, c1, d2, c2, level - 1);
        wire_unit_sphere_recursive(r, m, color, c3, c2, d3, level - 1);
    }
}

const NO_INDEX: u32 = u32::MAX;

#[allow(clippy::too_many_arguments)]
fn eighth_sphere_recursive(
    indices: &mut Vec<u32>,
    vertices: &mut Vec<DebugVertex>,
    dirs: [Vec3A; 3],
    idx: [&mut u32; 3],
    uv: Vec2,
    support: &dyn Fn(Vec3A) -> Vec3A,
    level: u32,
) {
    let [d1, d2, d3] = dirs;
    if level == 0 {
        for (d, i) in dirs.into_iter().zip(idx) {
            if *i == NO_INDEX {
                *i = vertices.len() as u32;
                vertices.push(DebugVertex::new(
                    support(d).into(),
                    d.into(),
                    uv,
                    Color::WHITE,
                ));
            }
            indices.push(*i);
        }
    } else {
        let c1 = (d1 + d2).normalize();
        let c2 = (d2 + d3).normalize();
        let c3 = (d3 + d1).normalize();
        let [i1, i2, i3] = idx;
        let (mut j1, mut j2, mut j3) = (NO_INDEX, NO_INDEX, NO_INDEX);
        let l = level - 1;
        eighth_sphere_recursive(
            indices,
            vertices,
            [d1, c1, c3],
            [i1, &mut j1, &mut j3],
            uv,
            support,
            l,
        );
        eighth_sphere_recursive(
            indices,
            vertices,
            [c1, c2, c3],
            [&mut j1, &mut j2, &mut j3],
            uv,
            support,
            l,
        );
        eighth_sphere_recursive(
            indices,
            vertices,
            [c1, d2, c2],
            [&mut j1, i2, &mut j2],
            uv,
            support,
            l,
        );
        eighth_sphere_recursive(
            indices,
            vertices,
            [c3, c2, d3],
            [&mut j3, &mut j2, i3],
            uv,
            support,
            l,
        );
    }
}

fn eighth_sphere(
    indices: &mut Vec<u32>,
    vertices: &mut Vec<DebugVertex>,
    dirs: [Vec3A; 3],
    uv: Vec2,
    support: &dyn Fn(Vec3A) -> Vec3A,
    level: u32,
) {
    let (mut a, mut b, mut c) = (NO_INDEX, NO_INDEX, NO_INDEX);
    eighth_sphere_recursive(
        indices,
        vertices,
        dirs,
        [&mut a, &mut b, &mut c],
        uv,
        support,
        level,
    );
}

const UV_A: Vec2 = Vec2::new(0.25, 0.25);
const UV_B: Vec2 = Vec2::new(0.25, 0.75);

fn convex_vertices(support: &dyn Fn(Vec3A) -> Vec3A, level: u32) -> (Vec<DebugVertex>, Vec<u32>) {
    let (x, y, z) = (Vec3A::X, Vec3A::Y, Vec3A::Z);
    let (mut v, mut i) = (Vec::new(), Vec::new());
    for (dirs, uv) in [
        ([x, y, z], UV_A),
        ([y, -x, z], UV_B),
        ([-y, x, z], UV_B),
        ([-x, -y, z], UV_A),
        ([y, x, -z], UV_B),
        ([-x, y, -z], UV_A),
        ([x, -y, -z], UV_A),
        ([-y, -x, -z], UV_B),
    ] {
        eighth_sphere(&mut i, &mut v, dirs, uv, support, level);
    }
    (v, i)
}

fn create_cylinder<R: DebugRenderer + ?Sized>(
    r: &mut R,
    top: f32,
    bottom: f32,
    top_radius: f32,
    bottom_radius: f32,
    level: u32,
) -> Batch {
    let (mut v, mut idx) = (Vec::new(), Vec::new());
    let nt = Vec3::Y;
    let nb = -Vec3::Y;
    for q in 0..4 {
        let uv = if q & 1 == 0 { UV_B } else { UV_A };
        let center = v.len() as u32;
        v.push(DebugVertex::new(
            Vec3::new(0.0, top, 0.0),
            nt,
            uv,
            Color::WHITE,
        ));
        v.push(DebugVertex::new(
            Vec3::new(0.0, bottom, 0.0),
            nb,
            uv,
            Color::WHITE,
        ));
        let start = v.len() as u32;
        let parts = 1u32 << level;
        for i in 0..=parts {
            let angle = 0.5 * PI * (q as f32 + i as f32 / parts as f32);
            let (s, c) = (sin(angle), cos(angle));
            let vt = Vec3::new(top_radius * s, top, top_radius * c);
            let vb = Vec3::new(bottom_radius * s, bottom, bottom_radius * c);
            let edge = vt - vb;
            let n = edge.cross(Vec3::new(s, 0.0, c).cross(edge)).normalize();
            v.push(DebugVertex::new(vt, nt, uv, Color::WHITE));
            v.push(DebugVertex::new(vb, nb, uv, Color::WHITE));
            v.push(DebugVertex::new(vt, n, uv, Color::WHITE));
            v.push(DebugVertex::new(vb, n, uv, Color::WHITE));
        }
        for i in 0..parts {
            let s = start + 4 * i;
            idx.extend_from_slice(&[center, s, s + 4]);
            idx.extend_from_slice(&[center + 1, s + 5, s + 1]);
            idx.extend_from_slice(&[s + 2, s + 3, s + 7]);
            idx.extend_from_slice(&[s + 2, s + 7, s + 6]);
        }
    }
    r.create_triangle_batch_indexed(&v, &idx)
}

fn quad(indices: &mut Vec<u32>, vertices: &mut Vec<DebugVertex>, p: [Vec3A; 4]) {
    let start = vertices.len() as u32;
    let n: Vec3 = (p[1] - p[0]).cross(p[2] - p[0]).normalize().into();
    let uvs = [
        Vec2::new(0.0, 0.0),
        Vec2::new(2.0, 0.0),
        Vec2::new(2.0, 2.0),
        Vec2::new(0.0, 2.0),
    ];
    for (p, uv) in p.into_iter().zip(uvs) {
        vertices.push(DebugVertex::new(p.into(), n, uv, Color::WHITE));
    }
    indices.extend_from_slice(&[start, start + 1, start + 2, start, start + 2, start + 3]);
}

fn create_standard_geometries<R: DebugRenderer + ?Sized>(r: &mut R) -> StandardGeometries {
    let unit = AABox::new(Vec3A::splat(-1.0), Vec3A::splat(1.0));
    let unit_box = {
        let (mut v, mut i) = (Vec::new(), Vec::new());
        let p = |x: f32, y: f32, z: f32| Vec3A::new(x, y, z);
        let c = [
            p(-1.0, 1.0, -1.0),
            p(1.0, 1.0, -1.0),
            p(1.0, 1.0, 1.0),
            p(-1.0, 1.0, 1.0),
            p(-1.0, -1.0, -1.0),
            p(1.0, -1.0, -1.0),
            p(1.0, -1.0, 1.0),
            p(-1.0, -1.0, 1.0),
        ];
        for f in [
            [0, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 4, 7, 3],
            [2, 6, 5, 1],
            [3, 7, 6, 2],
            [0, 1, 5, 4],
        ] {
            quad(&mut i, &mut v, f.map(|k| c[k]));
        }
        Arc::new(Geometry::from_batch(
            r.create_triangle_batch_indexed(&v, &i),
            unit,
        ))
    };

    let sphere_support = |d: Vec3A| d;
    let mut sphere = Geometry::new(unit);
    let mut capsule_bottom =
        Geometry::new(AABox::new(Vec3A::splat(-1.0), Vec3A::new(1.0, 0.0, 1.0)));
    let mut capsule_top = Geometry::new(AABox::new(Vec3A::new(-1.0, 0.0, -1.0), Vec3A::splat(1.0)));
    let mut capsule_mid = Geometry::new(unit);
    let mut open_cone = Geometry::new(AABox::new(Vec3A::new(-1.0, 0.0, -1.0), Vec3A::splat(1.0)));
    let mut cylinder = Geometry::new(unit);
    let (x, y, z) = (Vec3A::X, Vec3A::Y, Vec3A::Z);
    for level in (1..=MAX_LEVEL).rev() {
        let distance = LOD_DISTANCE_FOR_LEVEL[(MAX_LEVEL - level) as usize];
        let lod = |g: &mut Geometry, batch| g.lods.push(Lod { batch, distance });

        let (b, _) = r.create_triangle_batch_for_convex(&sphere_support, level);
        lod(&mut sphere, b);

        let mut half = |parts: [([Vec3A; 3], Vec2); 4]| {
            let (mut v, mut i) = (Vec::new(), Vec::new());
            for (dirs, uv) in parts {
                eighth_sphere(&mut i, &mut v, dirs, uv, &sphere_support, level);
            }
            r.create_triangle_batch_indexed(&v, &i)
        };
        let b = half([
            ([-x, -y, z], UV_A),
            ([-y, x, z], UV_B),
            ([x, -y, -z], UV_A),
            ([-y, -x, -z], UV_B),
        ]);
        lod(&mut capsule_bottom, b);
        let b = half([
            ([x, y, z], UV_B),
            ([y, -x, z], UV_A),
            ([y, x, -z], UV_A),
            ([-x, y, -z], UV_B),
        ]);
        lod(&mut capsule_top, b);

        // Capsule middle: the side of a unit cylinder.
        let (mut v, mut i) = (Vec::new(), Vec::new());
        for q in 0..4 {
            let uv = if q & 1 == 0 { UV_A } else { UV_B };
            let start = v.len() as u32;
            let parts = 1u32 << level;
            for k in 0..=parts {
                let angle = 0.5 * PI * (q as f32 + k as f32 / parts as f32);
                let (s, c) = (sin(angle), cos(angle));
                let n = Vec3::new(s, 0.0, c);
                v.push(DebugVertex::new(Vec3::new(s, 1.0, c), n, uv, Color::WHITE));
                v.push(DebugVertex::new(Vec3::new(s, -1.0, c), n, uv, Color::WHITE));
            }
            for k in 0..parts {
                let s = start + 2 * k;
                i.extend_from_slice(&[s, s + 1, s + 3, s, s + 3, s + 2]);
            }
        }
        lod(&mut capsule_mid, r.create_triangle_batch_indexed(&v, &i));

        // Open cone: apex at the origin, rim at y = 1.
        let (mut v, mut i) = (Vec::new(), Vec::new());
        for q in 0..4 {
            let uv = if q & 1 == 0 { UV_A } else { UV_B };
            let start = v.len() as u32;
            let parts = 2u32 << level;
            for k in 0..=parts {
                let angle = 0.5 * PI * (q as f32 + k as f32 / parts as f32);
                let (s, c) = (sin(angle), cos(angle));
                let n = Vec3::new(s, -s * s - c * c, c).normalize();
                v.push(DebugVertex::new(Vec3::ZERO, n, uv, Color::WHITE));
                v.push(DebugVertex::new(Vec3::new(s, 1.0, c), n, uv, Color::WHITE));
            }
            for k in 0..parts {
                let s = start + 2 * k;
                i.extend_from_slice(&[s, s + 1, s + 3]);
            }
        }
        lod(&mut open_cone, r.create_triangle_batch_indexed(&v, &i));

        lod(
            &mut cylinder,
            create_cylinder(r, 1.0, -1.0, 1.0, 1.0, level),
        );
    }
    StandardGeometries {
        unit_box,
        sphere: Arc::new(sphere),
        capsule_top: Arc::new(capsule_top),
        capsule_mid: Arc::new(capsule_mid),
        capsule_bottom: Arc::new(capsule_bottom),
        open_cone: Arc::new(open_cone),
        cylinder: Arc::new(cylinder),
    }
}

/// A fan from the origin to a closed loop of `rim` points, shaded with normals that point away
/// from the loop's center.
fn swing_limit_geometry<R: DebugRenderer + ?Sized>(r: &mut R, rim: &[Vec3A]) -> GeometryRef {
    let n = rim.len();
    let mut v = Vec::with_capacity(2 * n);
    for (i, &pos) in rim.iter().enumerate() {
        let prev = rim[(i + n - 1) % n];
        let next = rim[(i + 1) % n];
        let normal = 0.5
            * (next.cross(pos).try_normalize().unwrap_or(Vec3A::ZERO)
                + pos.cross(prev).try_normalize().unwrap_or(Vec3A::ZERO));
        v.push(DebugVertex::new(
            Vec3::ZERO,
            normal.into(),
            Vec2::ZERO,
            Color::WHITE,
        ));
        v.push(DebugVertex::new(
            pos.into(),
            normal.into(),
            Vec2::ZERO,
            Color::WHITE,
        ));
    }
    let num = 2 * n as u32;
    let mut idx = Vec::with_capacity(3 * n);
    for i in 0..n as u32 {
        let first = 2 * i;
        idx.extend_from_slice(&[first, (first + 3) % num, first + 1]);
    }
    let bounds = calculate_bounds(&v);
    Arc::new(Geometry::from_batch(
        r.create_triangle_batch_indexed(&v, &idx),
        bounds,
    ))
}

fn swing_cone_geometry<R: DebugRenderer + ?Sized>(
    r: &mut R,
    swing_y_half_angle: f32,
    swing_z_half_angle: f32,
) -> Option<GeometryRef> {
    const SEGMENTS: usize = 64;
    let half = SEGMENTS / 2;
    // The quaternion's y and z stay within an ellipse with these radii.
    let e1 = sin(0.5 * swing_z_half_angle);
    let e2 = sin(0.5 * swing_y_half_angle);
    if (e1 <= 0.0 && e2 <= 0.0) || (e2 >= 1.0 && e1 >= 1.0) {
        return None;
    }
    let (e1_sq, e2_sq) = (e1 * e1, e2 * e2);
    let mut rim = Vec::with_capacity(SEGMENTS);
    for side in 0..2 {
        for seg in 0..half {
            let (mut y, mut z);
            if e2_sq > e1_sq {
                y = e2 - 2.0 * seg as f32 * e2 / half as f32;
                let z_sq = e1_sq - e1_sq / e2_sq * y * y;
                z = if z_sq <= 0.0 { 0.0 } else { z_sq.sqrt() };
            } else {
                z = -e1 + 2.0 * seg as f32 * e1 / half as f32;
                let y_sq = e2_sq - e2_sq / e1_sq * z * z;
                y = if y_sq <= 0.0 { 0.0 } else { y_sq.sqrt() };
            }
            if side == 1 {
                y = -y;
                z = -z;
            }
            let w = (1.0 - y * y - z * z).max(0.0).sqrt();
            rim.push(Quat::from_xyzw(0.0, y, z, w) * Vec3A::X);
        }
    }
    Some(swing_limit_geometry(r, &rim))
}

fn swing_pyramid_geometry<R: DebugRenderer + ?Sized>(
    r: &mut R,
    min_y: f32,
    max_y: f32,
    min_z: f32,
    max_z: f32,
) -> GeometryRef {
    const QUARTER: usize = 16;
    // Rotation about Z times rotation about Y with the twist (x) removed, as the swing twist
    // constraint clamps it.
    let axis = |y: f32, z: f32| {
        let (hy, hz) = (0.5 * y, 0.5 * z);
        let (cy, cz) = (cos(hy), cos(hz));
        Quat::from_xyzw(0.0, sin(hy) * cz, cy * sin(hz), cy * cz).normalize() * Vec3A::X
    };
    let f = |i: usize| i as f32 / QUARTER as f32;
    let mut rim = Vec::with_capacity(4 * QUARTER);
    rim.extend((0..QUARTER).map(|i| axis(min_y, max_z - (max_z - min_z) * f(i))));
    rim.extend((0..QUARTER).map(|i| axis(min_y + (max_y - min_y) * f(i), min_z)));
    rim.extend((0..QUARTER).map(|i| axis(max_y, min_z + (max_z - min_z) * f(i))));
    rim.extend((0..QUARTER).map(|i| axis(max_y - (max_y - min_y) * f(i), max_z)));
    swing_limit_geometry(r, &rim)
}

fn pie_geometry<R: DebugRenderer + ?Sized>(r: &mut R, delta: f32) -> GeometryRef {
    let parts = (64.0 * delta / (2.0 * PI)).ceil() as u32;
    let n = Vec3::Y;
    let mut v = vec![DebugVertex::new(Vec3::ZERO, n, Vec2::ZERO, Color::WHITE)];
    for i in 0..=parts {
        let angle = i as f32 / parts as f32 * delta;
        v.push(DebugVertex::new(
            Vec3::new(cos(angle), 0.0, sin(angle)),
            n,
            Vec2::ZERO,
            Color::WHITE,
        ));
    }
    let idx: Vec<u32> = (0..parts).flat_map(|i| [0, i + 1, i + 2]).collect();
    let bounds = calculate_bounds(&v);
    Arc::new(Geometry::from_batch(
        r.create_triangle_batch_indexed(&v, &idx),
        bounds,
    ))
}

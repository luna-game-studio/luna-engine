//! A static triangle mesh in a compressed bounding volume tree.

mod codec;
#[cfg(test)]
mod tests;
mod tree_builder;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub use codec::MAX_TRIANGLES_PER_LEAF;
pub use tree_builder::BuildQuality;

use crate::collision::active_edges::is_edge_active;
use crate::collision::{
    CastRayCollector, CollidePointCollector, CollideSoftBodyVertex, DispatchTable, RayCast,
    RayCastResult, RayCastSettings, ShapeFilter,
};
use crate::geometry::aabox4::sort_reverse;
use crate::geometry::{
    AABox, DEFAULT_VERTEX_WELD_DISTANCE, IndexedTriangle, Plane, Triangle, indexify,
};
use crate::material::{MaterialRef, default_material};
use crate::math::{Affine3A, Quat, Vec3, Vec3A};
use crate::shape::triangle_queries::{self, TriangleVisitor, WalkTriangles};
use crate::shape::{
    MassProperties, Shape, ShapeError, ShapeResult, ShapeSettings, ShapeStats, ShapeSubType,
    ShapeType, SubShapeId, SubShapeIdCreator, SupportingFace, TriangleSink, scale_helpers,
};
use codec::{
    NUM_TRIANGLE_BITS, Quantizer, TRIANGLE_COUNT_MASK, TRIANGLE_COUNT_SHIFT, TriangleDecoder,
    block_offset, header, node, property_offset,
};

/// Triangle flag bits holding the material index; the 3 bits above hold the active edges.
const FLAGS_MATERIAL_BITS: u32 = 5;
const FLAGS_MATERIAL_MASK: u32 = (1 << FLAGS_MATERIAL_BITS) - 1;
const FLAGS_ACTIVE_EDGE_SHIFT: u32 = FLAGS_MATERIAL_BITS;
/// Most materials a mesh can reference.
pub const MAX_MESH_MATERIALS: usize = 1 << FLAGS_MATERIAL_BITS;

/// Default cosine of the angle above which an edge between two triangles is active (5 degrees).
pub const DEFAULT_ACTIVE_EDGE_COS_THRESHOLD_ANGLE: f32 = 0.996195;

/// Settings for a [`MeshShape`].
#[derive(Clone, Debug)]
pub struct MeshShapeSettings {
    pub triangle_vertices: Vec<Vec3>,
    /// Counter clockwise triangles. They are single sided for simulation; queries can opt into
    /// back faces. Degenerate triangles are an error (`sanitize` removes them).
    pub indexed_triangles: Vec<IndexedTriangle>,
    /// Indexed by each triangle's material index (at most 32); empty means all use index 0.
    pub materials: Vec<MaterialRef>,
    /// 1 to 8; fewer is faster, more uses less memory.
    pub max_triangles_per_leaf: u32,
    /// An edge is active when the angle between its triangles is bigger than this (concave
    /// edges never are). Negative makes every edge active.
    pub active_edge_cos_threshold_angle: f32,
    /// Store `IndexedTriangle::user_data` per triangle (about 25% more memory).
    pub per_triangle_user_data: bool,
    pub build_quality: BuildQuality,
    pub user_data: u64,
}

impl Default for MeshShapeSettings {
    fn default() -> Self {
        Self {
            triangle_vertices: Vec::new(),
            indexed_triangles: Vec::new(),
            materials: Vec::new(),
            max_triangles_per_leaf: MAX_TRIANGLES_PER_LEAF,
            active_edge_cos_threshold_angle: DEFAULT_ACTIVE_EDGE_COS_THRESHOLD_ANGLE,
            per_triangle_user_data: false,
            build_quality: BuildQuality::default(),
            user_data: 0,
        }
    }
}

impl MeshShapeSettings {
    /// A mesh from a triangle soup: vertices closer than 0.1 mm are welded.
    pub fn from_triangles(triangles: &[Triangle], materials: Vec<MaterialRef>) -> Self {
        let (vertices, indexed) = indexify(triangles, DEFAULT_VERTEX_WELD_DISTANCE);
        Self::new(vertices, indexed, materials)
    }

    /// A mesh from an indexed triangle list (degenerate and duplicate triangles are removed).
    pub fn new(
        vertices: Vec<Vec3>,
        triangles: Vec<IndexedTriangle>,
        materials: Vec<MaterialRef>,
    ) -> Self {
        let mut settings = Self {
            triangle_vertices: vertices,
            indexed_triangles: triangles,
            materials,
            ..Default::default()
        };
        settings.sanitize();
        settings
    }

    /// Removes degenerate triangles (also after quantization) and duplicates.
    pub fn sanitize(&mut self) {
        let quantizer = Quantizer::new(&self.triangle_vertices, &self.indexed_triangles);
        let mut seen = HashSet::with_capacity(self.indexed_triangles.len());
        for t in (0..self.indexed_triangles.len()).rev() {
            let tri = self.indexed_triangles[t];
            // Out of range indices are left for `create` to report.
            if tri
                .idx
                .iter()
                .any(|&i| i as usize >= self.triangle_vertices.len())
            {
                continue;
            }
            if tri.is_degenerate(&self.triangle_vertices)
                || quantizer.is_degenerate(&self.triangle_vertices, &tri)
                || !seen.insert(tri.lowest_index_first())
            {
                self.indexed_triangles.swap_remove(t);
            }
        }
    }
}

impl ShapeSettings for MeshShapeSettings {
    fn create(&self) -> ShapeResult {
        Ok(Arc::new(MeshShape::new(self)?))
    }
}

/// A static triangle mesh. Its triangles are stored in blocks of up to 8 below a 4-ary tree of
/// half float boxes, with vertices quantized to 21 bits per axis (about 10 bytes per triangle).
/// A sub shape id selects a triangle block and the triangle in it.
#[derive(Clone, Debug)]
pub struct MeshShape {
    tree: Vec<u8>,
    materials: Vec<MaterialRef>,
    user_data: u64,
}

impl MeshShape {
    pub fn new(settings: &MeshShapeSettings) -> Result<Self, ShapeError> {
        let vertices = &settings.triangle_vertices;
        let triangles = &settings.indexed_triangles;
        if triangles.is_empty() {
            return Err(ShapeError::new("Need triangles to create a mesh shape!"));
        }
        if let Some(&idx) = triangles
            .iter()
            .flat_map(|t| &t.idx)
            .find(|&&i| i as usize >= vertices.len())
        {
            return Err(ShapeError::new(format!(
                "Vertex index {idx} is beyond vertex list (size: {})",
                vertices.len()
            )));
        }
        let quantizer = Quantizer::new(vertices, triangles);
        for (t, tri) in triangles.iter().enumerate().rev() {
            if tri.is_degenerate(vertices) || quantizer.is_degenerate(vertices, tri) {
                return Err(ShapeError::new(format!("Triangle {t} is degenerate!")));
            }
        }
        let materials = settings.materials.clone();
        if !materials.is_empty() {
            if materials.len() > MAX_MESH_MATERIALS {
                return Err(ShapeError::new(format!(
                    "Supporting max {MAX_MESH_MATERIALS} materials per mesh"
                )));
            }
            if let Some(t) = triangles
                .iter()
                .find(|t| t.material_index as usize >= materials.len())
            {
                return Err(ShapeError::new(format!(
                    "Triangle material {} is beyond material list (size: {})",
                    t.material_index,
                    materials.len()
                )));
            }
        } else if triangles.iter().any(|t| t.material_index != 0) {
            return Err(ShapeError::new(
                "No materials present, all triangles should have material index 0",
            ));
        }
        if !(1..=MAX_TRIANGLES_PER_LEAF).contains(&settings.max_triangles_per_leaf) {
            return Err(ShapeError::new("Invalid max triangles per leaf"));
        }

        let mut flagged = triangles.clone();
        find_active_edges(
            vertices,
            &mut flagged,
            settings.active_edge_cos_threshold_angle,
        );
        let tree = tree_builder::build(
            vertices,
            &flagged,
            settings.max_triangles_per_leaf,
            settings.build_quality,
        );
        let tree = codec::encode(vertices, &tree, settings.per_triangle_user_data)
            .map_err(ShapeError::new)?;
        let shape = Self {
            tree,
            materials,
            user_data: settings.user_data,
        };
        if shape.sub_shape_id_bits_recursive() > SubShapeId::MAX_BITS {
            return Err(ShapeError::new(
                "Mesh is too big and exceeds the amount of available sub shape ID bits",
            ));
        }
        Ok(shape)
    }

    /// The materials the triangles index into.
    pub fn material_list(&self) -> &[MaterialRef] {
        &self.materials
    }

    /// Material index of triangle `id` (0 when the mesh has no materials).
    pub fn material_index(&self, id: SubShapeId) -> u32 {
        let (block, index) = self.decode_sub_shape_id(id);
        u32::from(TriangleDecoder::new(&self.tree).flags(block, index)) & FLAGS_MATERIAL_MASK
    }

    /// The user data stored for triangle `id` (0 unless `per_triangle_user_data` was set).
    pub fn triangle_user_data(&self, id: SubShapeId) -> u32 {
        let (block, index) = self.decode_sub_shape_id(id);
        TriangleDecoder::new(&self.tree).user_data(block, index)
    }

    /// Serializes the shape: sub type, user data and the packed tree (materials are kept by
    /// the caller and passed back to [`restore_binary_state`](Self::restore_binary_state)).
    pub fn save_binary_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(13 + self.tree.len());
        out.push(ShapeSubType::Mesh as u8);
        out.extend_from_slice(&self.user_data.to_le_bytes());
        out.extend_from_slice(&(self.tree.len() as u32).to_le_bytes());
        out.extend_from_slice(&self.tree);
        out
    }

    /// Restores a shape written by [`save_binary_state`](Self::save_binary_state).
    // shortcut: only the header sizes are validated; a corrupt tree panics (never undefined
    // behavior) on the first query. Validate the walk when loading untrusted files.
    pub fn restore_binary_state(
        data: &[u8],
        materials: Vec<MaterialRef>,
    ) -> Result<Self, ShapeError> {
        let error = || ShapeError::new("Failed to restore shape");
        if data.len() < 13 || data[0] != ShapeSubType::Mesh as u8 {
            return Err(error());
        }
        let user_data = u64::from_le_bytes(data[1..9].try_into().unwrap());
        let len = u32::from_le_bytes(data[9..13].try_into().unwrap()) as usize;
        let tree = data.get(13..13 + len).ok_or_else(error)?.to_vec();
        if tree.len() < codec::NODE_HEADER_SIZE + codec::TRIANGLE_HEADER_SIZE
            || materials.len() > MAX_MESH_MATERIALS
        {
            return Err(error());
        }
        Ok(Self {
            tree,
            materials,
            user_data,
        })
    }

    fn block_id_bits(&self) -> u32 {
        header(&self.tree).block_id_bits
    }

    /// Byte offset of the triangle block and the triangle index in it.
    fn decode_sub_shape_id(&self, id: SubShapeId) -> (usize, u32) {
        let (block_id, rest) = id.pop_id(self.block_id_bits());
        let (index, rest) = rest.pop_id(NUM_TRIANGLE_BITS);
        debug_assert!(rest.is_empty(), "Invalid sub shape id");
        (block_offset(block_id), index)
    }

    fn triangle(&self, id: SubShapeId) -> [Vec3A; 3] {
        let (block, index) = self.decode_sub_shape_id(id);
        TriangleDecoder::new(&self.tree).triangle(block, index)
    }
}

impl WalkTriangles for MeshShape {
    fn walk_triangles<V: TriangleVisitor>(&self, id_creator: SubShapeIdCreator, visitor: &mut V) {
        const STACK_SIZE: usize = 128;
        let header = header(&self.tree);
        let decoder = TriangleDecoder::new(&self.tree);
        // Node properties and the entry distance they were pushed with.
        let mut stack = [(0u32, 0.0f32); STACK_SIZE];
        stack[0] = (header.root_properties, -f32::MAX);
        let mut top = 0;
        loop {
            let properties = stack[top].0;
            let count = properties >> TRIANGLE_COUNT_SHIFT;
            if count == 0 {
                let (bounds, children) = node(&self.tree, property_offset(properties));
                let mut distances = visitor.test_bounds(&bounds);
                for (i, &c) in children.iter().enumerate() {
                    // Unused slots have a far away box that very large queries could touch.
                    if c >> TRIANGLE_COUNT_SHIFT == TRIANGLE_COUNT_MASK {
                        distances[i] = f32::MAX;
                    }
                }
                let (sorted, n) = sort_reverse(distances, visitor.early_out());
                assert!(top + 4 < STACK_SIZE, "mesh tree too deep");
                for (k, &(i, d)) in sorted[..n].iter().enumerate() {
                    stack[top + k] = (children[i as usize], d);
                }
                top += n;
            } else if count != TRIANGLE_COUNT_MASK {
                let block_id = properties & codec::OFFSET_MASK;
                let block = block_offset(block_id);
                let block_creator = id_creator.push_id(block_id, header.block_id_bits);
                for index in 0..count {
                    let v = decoder.triangle(block, index);
                    let active_edges =
                        (decoder.flags(block, index) >> FLAGS_ACTIVE_EDGE_SHIFT) & 0b111;
                    let id = block_creator.push_id(index, NUM_TRIANGLE_BITS).id();
                    visitor.visit_triangle(v, active_edges, id);
                    if visitor.should_abort() {
                        break;
                    }
                }
            }
            if visitor.should_abort() {
                return;
            }
            loop {
                if top == 0 {
                    return;
                }
                top -= 1;
                if stack[top].1 < visitor.early_out() {
                    break;
                }
            }
        }
    }
}

/// Marks the active edges in the flags (material index) of every triangle: unshared edges,
/// edges shared by 3 or more triangles and convex edges sharper than the threshold.
fn find_active_edges(vertices: &[Vec3], triangles: &mut [IndexedTriangle], cos_threshold: f32) {
    let mark = |t: &mut IndexedTriangle, edge: usize| {
        t.material_index |= 1 << (edge as u32 + FLAGS_ACTIVE_EDGE_SHIFT);
    };
    if cos_threshold < 0.0 {
        for t in triangles.iter_mut() {
            t.material_index |= 0b111 << FLAGS_ACTIVE_EDGE_SHIFT;
        }
        return;
    }
    let edge_key = |t: &IndexedTriangle, e: usize| {
        let (a, b) = (t.idx[e], t.idx[(e + 1) % 3]);
        (a.min(b), a.max(b))
    };
    let edge_in = |t: &IndexedTriangle, key: (u32, u32)| {
        (0..3)
            .find(|&e| edge_key(t, e) == key)
            .expect("triangle has the edge")
    };

    // Edge -> the first two triangles using it, and how many do.
    let mut edges: HashMap<(u32, u32), ([usize; 2], u32)> =
        HashMap::with_capacity(3 * triangles.len());
    for (t, triangle) in triangles.iter_mut().enumerate() {
        for e in 0..3 {
            let entry = edges.entry(edge_key(triangle, e)).or_default();
            if entry.1 < 2 {
                entry.0[entry.1 as usize] = t;
                entry.1 += 1;
            } else {
                // A third triangle on an edge makes it active for all of them.
                mark(triangle, e);
                entry.1 = 3;
            }
        }
    }

    let position = |i: u32| Vec3A::from(vertices[i as usize]);
    for (key, (tris, count)) in edges {
        let num_active = match count {
            1 => 1,
            2 => {
                let plane = |t: &IndexedTriangle| {
                    let e = edge_in(t, key);
                    let p = |k: usize| position(t.idx[(e + k) % 3]);
                    (
                        Plane::from_points_ccw(p(0), p(1), p(2)).normal(),
                        p(1) - p(0),
                    )
                };
                let (n1, edge_direction) = plane(&triangles[tris[0]]);
                let (n2, _) = plane(&triangles[tris[1]]);
                if is_edge_active(n1, n2, edge_direction, cos_threshold) {
                    2
                } else {
                    0
                }
            }
            _ => 2,
        };
        for &t in &tris[..num_active] {
            let e = edge_in(&triangles[t], key);
            mark(&mut triangles[t], e);
        }
    }
}

impl Shape for MeshShape {
    fn shape_type(&self) -> ShapeType {
        ShapeType::Mesh
    }
    fn sub_type(&self) -> ShapeSubType {
        ShapeSubType::Mesh
    }
    fn user_data(&self) -> u64 {
        self.user_data
    }
    fn set_user_data(&mut self, user_data: u64) {
        self.user_data = user_data;
    }
    fn must_be_static(&self) -> bool {
        true
    }
    fn local_bounds(&self) -> AABox {
        header(&self.tree).root_bounds
    }
    fn sub_shape_id_bits_recursive(&self) -> u32 {
        self.block_id_bits() + NUM_TRIANGLE_BITS
    }
    fn inner_radius(&self) -> f32 {
        0.0
    }
    /// A mesh need not be closed, so it has no volume or mass; dynamic meshes must be given
    /// their mass properties.
    fn mass_properties(&self) -> MassProperties {
        MassProperties::default()
    }
    fn leaf_shape(&self, id: SubShapeId) -> Option<(&dyn Shape, SubShapeId)> {
        Some((self, id))
    }
    fn material(&self, id: SubShapeId) -> &MaterialRef {
        if self.materials.is_empty() {
            return default_material();
        }
        &self.materials[self.material_index(id) as usize]
    }
    fn surface_normal(&self, id: SubShapeId, _local_surface_position: Vec3A) -> Vec3A {
        let [v1, v2, v3] = self.triangle(id);
        (v3 - v2).cross(v1 - v2).normalize()
    }
    fn supporting_face(
        &self,
        id: SubShapeId,
        _direction: Vec3A,
        scale: Vec3A,
        com_transform: &Affine3A,
        out: &mut SupportingFace,
    ) {
        let mut v = self.triangle(id);
        if scale_helpers::is_inside_out(scale) {
            v.swap(1, 2);
        }
        let transform = *com_transform * Affine3A::from_scale(scale.into());
        out.clear();
        for p in v {
            out.push(transform.transform_point3a(p));
        }
    }
    fn cast_ray(
        &self,
        ray: &RayCast,
        id_creator: SubShapeIdCreator,
        hit: &mut RayCastResult,
    ) -> bool {
        triangle_queries::cast_ray(self, ray, id_creator, hit)
    }
    fn cast_ray_with_collector(
        &self,
        ray: &RayCast,
        settings: &RayCastSettings,
        id_creator: SubShapeIdCreator,
        collector: &mut CastRayCollector,
        filter: &dyn ShapeFilter,
    ) {
        triangle_queries::cast_ray_with_collector(
            self, ray, settings, id_creator, collector, filter,
        );
    }
    /// Only meaningful for closed meshes: counts the triangles above the point.
    fn collide_point(
        &self,
        point: Vec3A,
        id_creator: SubShapeIdCreator,
        collector: &mut CollidePointCollector,
        filter: &dyn ShapeFilter,
    ) {
        triangle_queries::collide_point_using_ray_cast(self, point, id_creator, collector, filter);
    }
    fn collide_soft_body_vertices(
        &self,
        com_transform: &Affine3A,
        scale: Vec3A,
        vertices: &mut [CollideSoftBodyVertex],
        colliding_shape_index: i32,
    ) {
        triangle_queries::collide_soft_body_vertices(
            self,
            com_transform,
            scale,
            vertices,
            colliding_shape_index,
        );
    }
    fn get_triangles(
        &self,
        bounds: &AABox,
        position_com: Vec3A,
        rotation: Quat,
        scale: Vec3A,
        sink: &mut TriangleSink,
    ) {
        triangle_queries::get_triangles(self, bounds, position_com, rotation, scale, sink);
    }
    fn stats(&self) -> ShapeStats {
        struct Counter(u32);
        impl TriangleVisitor for Counter {
            fn test_bounds(&self, _: &crate::geometry::aabox4::Bounds4) -> crate::math::Vec4 {
                crate::math::Vec4::ZERO
            }
            fn visit_triangle(&mut self, _: [Vec3A; 3], _: u8, _: SubShapeId) {
                self.0 += 1;
            }
            fn should_abort(&self) -> bool {
                false
            }
        }
        let mut counter = Counter(0);
        self.walk_triangles(SubShapeIdCreator::new(), &mut counter);
        ShapeStats {
            size_bytes: size_of::<Self>()
                + self.materials.len() * size_of::<MaterialRef>()
                + self.tree.len(),
            num_triangles: counter.0,
        }
    }
    fn volume(&self) -> f32 {
        0.0
    }
}

pub(crate) fn register(table: &mut DispatchTable) {
    triangle_queries::register::<MeshShape>(table, ShapeSubType::Mesh);
}

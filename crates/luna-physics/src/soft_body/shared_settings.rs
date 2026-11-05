//! The particles and constraints of a soft body, shared (immutably, behind an `Arc`) by every soft
//! body made from them, plus the builders that derive constraints and their constants.

use glam::{Mat4, Vec3};

use super::sort::{heap_pop, heap_push, quick_sort};
use crate::geometry::AABox;
use crate::material::{MaterialRef, default_material};
use crate::math::{
    PI, Quat, Vec3A, asin, cos, highest_component_index, lowest_component_index,
    normalized_perpendicular, sin,
};

/// Vertices per parallel update group: constraints whose vertices all lie in one group can be
/// solved at the same time as those of other groups.
pub const VERTEX_CONSTRAINT_BATCH: usize = 256;

/// Shear edges are created when two triangles form a quad within this tolerance (radians).
pub const DEFAULT_ANGLE_TOLERANCE: f32 = 8.0 * (PI / 180.0);

/// Which bend constraints [`SoftBodySharedSettings::create_constraints`] adds between triangles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BendType {
    None,
    /// A distance constraint between the opposite vertices.
    Distance,
    /// A dihedral angle constraint (most expensive; also works for triangles that start bent).
    Dihedral,
}

/// Which long range attachment [`SoftBodySharedSettings::create_constraints`] adds per vertex.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LraType {
    None,
    /// Max distance is the straight distance to the closest kinematic vertex.
    EuclideanDistance,
    /// Max distance is the distance to the closest kinematic vertex along the edges.
    GeodesicDistance,
}

/// Per vertex constraint properties for [`SoftBodySharedSettings::create_constraints`]. Edge
/// compliances average their two vertices; bend compliances average the shared edge's vertices.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VertexAttributes {
    /// Compliance of regular edges; `f32::MAX` creates none for this vertex.
    pub compliance: f32,
    /// Compliance of shear (quad diagonal) edges; `f32::MAX` creates none for this vertex.
    pub shear_compliance: f32,
    /// Compliance of bend constraints; `f32::MAX` creates none for this vertex.
    pub bend_compliance: f32,
    pub lra_type: LraType,
    /// Scales the rest distance of the long range attachment (1.01 allows 1% stretch).
    pub lra_max_distance_multiplier: f32,
}

impl Default for VertexAttributes {
    fn default() -> Self {
        Self::new(0.0, 0.0, f32::MAX, LraType::None)
    }
}

impl VertexAttributes {
    pub fn new(
        compliance: f32,
        shear_compliance: f32,
        bend_compliance: f32,
        lra_type: LraType,
    ) -> Self {
        Self {
            compliance,
            shear_compliance,
            bend_compliance,
            lra_type,
            lra_max_distance_multiplier: 1.0,
        }
    }
}

/// A particle as created; the simulation keeps its own copy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    pub position: Vec3,
    pub velocity: Vec3,
    /// 0 makes the vertex kinematic (pinned unless its velocity moves it).
    pub inv_mass: f32,
}

impl Vertex {
    pub fn new(position: Vec3, inv_mass: f32) -> Self {
        Self {
            position,
            velocity: Vec3::ZERO,
            inv_mass,
        }
    }
}

/// A triangle of the surface (used for pressure and, later, collision).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Face {
    pub vertex: [u32; 3],
    /// Index into [`SoftBodySharedSettings::materials`].
    pub material_index: u32,
}

impl Face {
    pub fn new(v1: u32, v2: u32, v3: u32) -> Self {
        Self {
            vertex: [v1, v2, v3],
            material_index: 0,
        }
    }

    /// True when the face uses a vertex twice.
    pub fn is_degenerate(&self) -> bool {
        let [a, b, c] = self.vertex;
        a == b || a == c || b == c
    }
}

/// Keeps two vertices at the rest length: `|x1 - x0| = rest_length`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    pub vertex: [u32; 2],
    pub rest_length: f32,
    /// Inverse stiffness (0 is rigid).
    pub compliance: f32,
}

impl Edge {
    pub fn new(v1: u32, v2: u32, compliance: f32) -> Self {
        Self {
            vertex: [v1, v2],
            rest_length: 1.0,
            compliance,
        }
    }
}

/// Keeps the angle between triangles (x0, x1, x2) and (x0, x1, x3) around their shared edge
/// x0-x1 at its initial value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DihedralBend {
    /// The shared edge first, then the opposite vertices.
    pub vertex: [u32; 4],
    pub compliance: f32,
    /// Initial angle between the triangle normals (pi minus the dihedral angle).
    pub initial_angle: f32,
}

impl DihedralBend {
    pub fn new(vertex: [u32; 4], compliance: f32) -> Self {
        Self {
            vertex,
            compliance,
            initial_angle: 0.0,
        }
    }
}

/// Keeps the volume of a tetrahedron.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    pub vertex: [u32; 4],
    pub six_rest_volume: f32,
    pub compliance: f32,
}

impl Volume {
    pub fn new(vertex: [u32; 4], compliance: f32) -> Self {
        Self {
            vertex,
            six_rest_volume: 1.0,
            compliance,
        }
    }
}

/// Takes a vertex in bind pose to the local space of a joint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InvBind {
    pub joint_index: u32,
    pub inv_bind: Mat4,
}

/// One joint influence of a skinned vertex.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SkinWeight {
    /// Index into [`SoftBodySharedSettings::inv_bind_matrices`].
    pub inv_bind_index: u32,
    pub weight: f32,
}

/// Limits how far a vertex may move from its skinned position (data only for now: skinning is
/// not simulated yet).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Skinned {
    pub vertex: u32,
    /// The list ends at the first zero weight; weights should add up to 1.
    pub weights: [SkinWeight; Skinned::MAX_SKIN_WEIGHTS],
    /// `f32::MAX` disables the limit, 0 hard skins the vertex.
    pub max_distance: f32,
    /// Disabled when not below `max_distance`.
    pub back_stop_distance: f32,
    pub back_stop_radius: f32,
    /// Start index into the skinned normal faces (low 24 bits) and face count (high 8 bits).
    pub normal_info: u32,
}

impl Skinned {
    pub const MAX_SKIN_WEIGHTS: usize = 4;

    pub fn new(
        vertex: u32,
        max_distance: f32,
        back_stop_distance: f32,
        back_stop_radius: f32,
    ) -> Self {
        Self {
            vertex,
            weights: [SkinWeight::default(); Self::MAX_SKIN_WEIGHTS],
            max_distance,
            back_stop_distance,
            back_stop_radius,
            normal_info: 0,
        }
    }

    /// Scales the weights so they add up to 1.
    pub fn normalize_weights(&mut self) {
        let total: f32 = self.weights.iter().map(|w| w.weight).sum();
        if total > 0.0 {
            self.weights.iter_mut().for_each(|w| w.weight /= total);
        }
    }
}

/// Long range attachment: a dynamic vertex (`vertex[1]`) may not get further than `max_distance`
/// from a kinematic one (`vertex[0]`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lra {
    pub vertex: [u32; 2],
    pub max_distance: f32,
}

impl Lra {
    pub fn new(v1: u32, v2: u32, max_distance: f32) -> Self {
        Self {
            vertex: [v1, v2],
            max_distance,
        }
    }
}

/// A Cosserat rod segment between two vertices with its own orientation; limits stretch and
/// shear. Pair every rod with a [`RodBendTwist`], or its orientation spins freely.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RodStretchShear {
    pub vertex: [u32; 2],
    pub length: f32,
    /// 0 for static rods; by default the smaller vertex inverse mass.
    pub inv_mass: f32,
    pub compliance: f32,
    /// Rest orientation (z along the rod) with no twist relative to connected rods.
    pub bishop: Quat,
}

impl RodStretchShear {
    pub fn new(v1: u32, v2: u32, compliance: f32) -> Self {
        Self {
            vertex: [v1, v2],
            length: 1.0,
            inv_mass: 1.0,
            compliance,
            bishop: ZERO_QUAT,
        }
    }
}

/// Limits bend and twist between two rods (indices into the rod list).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RodBendTwist {
    pub rod: [u32; 2],
    pub compliance: f32,
    /// Rest rotation from rod 1 to rod 2.
    pub omega0: Quat,
}

impl RodBendTwist {
    pub fn new(rod1: u32, rod2: u32, compliance: f32) -> Self {
        Self {
            rod: [rod1, rod2],
            compliance,
            omega0: ZERO_QUAT,
        }
    }
}

pub(super) const ZERO_QUAT: Quat = Quat::from_xyzw(0.0, 0.0, 0.0, 0.0);

/// End indices (exclusive) of each constraint kind in one update group.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct UpdateGroup {
    pub edge_end: u32,
    pub lra_end: u32,
    pub rod_stretch_shear_end: u32,
    pub rod_bend_twist_end: u32,
    pub dihedral_bend_end: u32,
    pub volume_end: u32,
    pub skinned_end: u32,
}

/// Old index to new index per constraint kind, from [`SoftBodySharedSettings::optimize`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OptimizationResults {
    pub edge_remap: Vec<u32>,
    pub lra_remap: Vec<u32>,
    pub rod_stretch_shear_remap: Vec<u32>,
    pub rod_bend_twist_remap: Vec<u32>,
    pub dihedral_bend_remap: Vec<u32>,
    pub volume_remap: Vec<u32>,
    pub skinned_remap: Vec<u32>,
}

#[derive(Clone, Copy, Debug)]
struct ClosestKinematic {
    vertex: u32,
    hops: u32,
    distance: f32,
}

/// Closest kinematic vertex per vertex, computed once and kept until `optimize` (like the
/// reference engine, edits in between do not refresh it). Clones start without it.
#[derive(Debug, Default)]
struct ClosestKinematicCache(Vec<ClosestKinematic>);

impl Clone for ClosestKinematicCache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// Particles, faces and constraints of a soft body. Build it, call [`optimize`](Self::optimize),
/// then share it through an `Arc` with any number of soft bodies.
#[derive(Clone, Debug)]
pub struct SoftBodySharedSettings {
    pub vertices: Vec<Vertex>,
    pub faces: Vec<Face>,
    pub edge_constraints: Vec<Edge>,
    pub dihedral_bend_constraints: Vec<DihedralBend>,
    pub volume_constraints: Vec<Volume>,
    pub skinned_constraints: Vec<Skinned>,
    pub inv_bind_matrices: Vec<InvBind>,
    pub lra_constraints: Vec<Lra>,
    pub rod_stretch_shear_constraints: Vec<RodStretchShear>,
    pub rod_bend_twist_constraints: Vec<RodBendTwist>,
    /// Face materials, indexed by [`Face::material_index`].
    pub materials: Vec<MaterialRef>,
    closest_kinematic: ClosestKinematicCache,
    pub(crate) update_groups: Vec<UpdateGroup>,
    pub(crate) skinned_constraint_normals: Vec<u32>,
}

impl Default for SoftBodySharedSettings {
    fn default() -> Self {
        Self {
            vertices: Vec::new(),
            faces: Vec::new(),
            edge_constraints: Vec::new(),
            dihedral_bend_constraints: Vec::new(),
            volume_constraints: Vec::new(),
            skinned_constraints: Vec::new(),
            inv_bind_matrices: Vec::new(),
            lra_constraints: Vec::new(),
            rod_stretch_shear_constraints: Vec::new(),
            rod_bend_twist_constraints: Vec::new(),
            materials: vec![default_material().clone()],
            closest_kinematic: ClosestKinematicCache::default(),
            update_groups: Vec::new(),
            skinned_constraint_normals: Vec::new(),
        }
    }
}

fn pos(v: &Vertex) -> Vec3A {
    Vec3A::from(v.position)
}

/// Quaternion of the rotation whose columns are `c0`, `c1`, `c2` (same branches as the reference
/// engine, so the sign of the result matches).
fn quat_from_columns(c0: Vec3A, c1: Vec3A, c2: Vec3A) -> Quat {
    let tr = c0.x + c1.y + c2.z;
    if tr >= 0.0 {
        let s = (tr + 1.0).sqrt();
        let is = 0.5 / s;
        return Quat::from_xyzw(
            (c1.z - c2.y) * is,
            (c2.x - c0.z) * is,
            (c0.y - c1.x) * is,
            0.5 * s,
        );
    }
    let diagonal = [c0.x, c1.y, c2.z];
    let mut i = 0;
    if diagonal[1] > diagonal[0] {
        i = 1;
    }
    if diagonal[2] > diagonal[i] {
        i = 2;
    }
    match i {
        0 => {
            let s = (c0.x - (c1.y + c2.z) + 1.0).sqrt();
            let is = 0.5 / s;
            Quat::from_xyzw(
                0.5 * s,
                (c1.x + c0.y) * is,
                (c0.z + c2.x) * is,
                (c1.z - c2.y) * is,
            )
        }
        1 => {
            let s = (c1.y - (c2.z + c0.x) + 1.0).sqrt();
            let is = 0.5 / s;
            Quat::from_xyzw(
                (c1.x + c0.y) * is,
                0.5 * s,
                (c2.y + c1.z) * is,
                (c2.x - c0.z) * is,
            )
        }
        _ => {
            let s = (c2.z - (c0.x + c1.y) + 1.0).sqrt();
            let is = 0.5 / s;
            Quat::from_xyzw(
                (c0.z + c2.x) * is,
                (c2.y + c1.z) * is,
                0.5 * s,
                (c0.y - c1.x) * is,
            )
        }
    }
}

/// The approximate arc cosine the dihedral bend constraint uses at run time.
pub(crate) fn acos_approximate(x: f32) -> f32 {
    let abs_x = x.abs().min(1.0);
    let val = (1.0 - abs_x).sqrt() * (PI / 2.0 - 0.175394 * abs_x);
    if x < 0.0 { PI - val } else { val }
}

/// -1 for negative values, 1 otherwise (also for zero).
pub(crate) fn sign(x: f32) -> f32 {
    if x < 0.0 { -1.0 } else { 1.0 }
}

impl SoftBodySharedSettings {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a face (it must not use a vertex twice).
    pub fn add_face(&mut self, face: Face) {
        debug_assert!(!face.is_degenerate(), "degenerate face");
        self.faces.push(face);
    }

    /// Fills `closest_kinematic` (once) with Dijkstra over the edges and rods.
    fn calculate_closest_kinematic(&mut self) {
        if !self.closest_kinematic.0.is_empty() {
            return;
        }
        let n = self.vertices.len();
        let mut closest = vec![
            ClosestKinematic {
                vertex: u32::MAX,
                hops: u32::MAX,
                distance: f32::MAX,
            };
            n
        ];
        let mut connectivity = vec![Vec::new(); n];
        let pairs = self
            .edge_constraints
            .iter()
            .map(|e| e.vertex)
            .chain(self.rod_stretch_shear_constraints.iter().map(|r| r.vertex));
        for [a, b] in pairs {
            connectivity[a as usize].push(b);
            connectivity[b as usize].push(a);
        }

        // Max heap ordered so the smallest distance is on top.
        let less = |a: &(u32, f32), b: &(u32, f32)| a.1 > b.1;
        let mut to_visit: Vec<(u32, f32)> = Vec::new();
        for (v, vertex) in self.vertices.iter().enumerate() {
            if vertex.inv_mass == 0.0 {
                closest[v] = ClosestKinematic {
                    vertex: v as u32,
                    hops: 0,
                    distance: 0.0,
                };
                to_visit.push((v as u32, 0.0));
                heap_push(&mut to_visit, less);
            }
        }
        while !to_visit.is_empty() {
            heap_pop(&mut to_visit, less);
            let (current, current_distance) = to_visit.pop().unwrap();
            let current_pos = pos(&self.vertices[current as usize]);
            for &v in &connectivity[current as usize] {
                let new_distance =
                    current_distance + (pos(&self.vertices[v as usize]) - current_pos).length();
                if new_distance < closest[v as usize].distance {
                    let from = closest[current as usize];
                    closest[v as usize] = ClosestKinematic {
                        vertex: from.vertex,
                        hops: from.hops + 1,
                        distance: new_distance,
                    };
                    to_visit.push((v, new_distance));
                    heap_push(&mut to_visit, less);
                }
            }
        }
        self.closest_kinematic.0 = closest;
    }

    /// Creates edge, shear, bend and long range attachment constraints from the faces.
    /// `attributes` holds one entry per vertex; the last one repeats for vertices beyond it.
    /// Edges between two kinematic vertices are skipped. Replaces the edge constraints, appends
    /// dihedral bend and LRA constraints.
    pub fn create_constraints(
        &mut self,
        attributes: &[VertexAttributes],
        bend_type: BendType,
        angle_tolerance: f32,
    ) {
        #[derive(Clone, Copy)]
        struct EdgeHelper {
            vertex: [u32; 2],
            edge_index: u32,
        }

        let mut edges = Vec::with_capacity(self.faces.len() * 3);
        for (f, face) in self.faces.iter().enumerate() {
            for i in 0..3 {
                let (v0, v1) = (face.vertex[i], face.vertex[(i + 1) % 3]);
                edges.push(EdgeHelper {
                    vertex: [v0.min(v1), v0.max(v1)],
                    edge_index: f as u32 * 3 + i as u32,
                });
            }
        }
        quick_sort(&mut edges, &mut |a: &EdgeHelper, b: &EdgeHelper| {
            a.vertex < b.vertex
        });

        let attr = |v: u32| attributes[(v as usize).min(attributes.len() - 1)];
        let vertices = &self.vertices;
        let mut new_edges: Vec<Edge> = Vec::with_capacity(edges.len());
        // Only edges with a movable vertex and finite compliances.
        let mut add_edge = |v1: u32, v2: u32, compliance1: f32, compliance2: f32| {
            if (vertices[v1 as usize].inv_mass > 0.0 || vertices[v2 as usize].inv_mass > 0.0)
                && compliance1 < f32::MAX
                && compliance2 < f32::MAX
            {
                let rest_length =
                    (pos(&vertices[v2 as usize]) - pos(&vertices[v1 as usize])).length();
                debug_assert!(rest_length > 0.0);
                new_edges.push(Edge {
                    vertex: [v1, v2],
                    rest_length,
                    compliance: 0.5 * (compliance1 + compliance2),
                });
            }
        };

        let sq_sin_tolerance = sin(angle_tolerance).powi(2);
        let sq_cos_tolerance = cos(angle_tolerance).powi(2);
        let mut i = 0;
        while i < edges.len() {
            let e0 = edges[i];
            let (a0, a1) = (attr(e0.vertex[0]), attr(e0.vertex[1]));
            // Set when two triangles form a quad and this edge is its diagonal.
            let mut is_shear = false;
            for (j, &e1) in edges.iter().enumerate().skip(i + 1) {
                if e0.vertex != e1.vertex {
                    // Continue after the edges shared with this one.
                    i = j - 1;
                    break;
                }
                let f0 = self.faces[(e0.edge_index / 3) as usize];
                let f1 = self.faces[(e1.edge_index / 3) as usize];
                let opposite0 = f0.vertex[((e0.edge_index + 2) % 3) as usize];
                let opposite1 = f1.vertex[((e1.edge_index + 2) % 3) as usize];
                // Two triangles back to back get no shear or bend constraints.
                if opposite0 == opposite1 {
                    continue;
                }
                let p = |v: u32| pos(&vertices[v as usize]);
                let normal = |f: Face| {
                    (p(f.vertex[2]) - p(f.vertex[0])).cross(p(f.vertex[1]) - p(f.vertex[0]))
                };
                let (n0, n1) = (normal(f0), normal(f1));
                let n0_dot_n1 = n0.dot(n1);
                // Roughly in one plane and roughly a square: a shear edge.
                if n0_dot_n1 > 0.0
                    && n0_dot_n1 * n0_dot_n1
                        > sq_cos_tolerance * n0.length_squared() * n1.length_squared()
                {
                    let e0_dir = p(opposite0) - p(e0.vertex[0]);
                    let e1_dir = p(opposite1) - p(e0.vertex[0]);
                    if e0_dir.dot(e1_dir).powi(2)
                        < sq_sin_tolerance * e0_dir.length_squared() * e1_dir.length_squared()
                    {
                        let (o0, o1) = (attr(opposite0), attr(opposite1));
                        add_edge(
                            opposite0,
                            opposite1,
                            o0.shear_compliance,
                            o1.shear_compliance,
                        );
                        is_shear = true;
                    }
                }
                // Bend constraints use the compliance of the shared edge.
                match bend_type {
                    BendType::None => {}
                    BendType::Distance => {
                        if !is_shear {
                            add_edge(opposite0, opposite1, a0.bend_compliance, a1.bend_compliance);
                        }
                    }
                    BendType::Dihedral => {
                        if (vertices[opposite0 as usize].inv_mass > 0.0
                            || vertices[opposite1 as usize].inv_mass > 0.0)
                            && a0.bend_compliance < f32::MAX
                            && a1.bend_compliance < f32::MAX
                        {
                            self.dihedral_bend_constraints.push(DihedralBend::new(
                                [e0.vertex[0], e0.vertex[1], opposite0, opposite1],
                                0.5 * (a0.bend_compliance + a1.bend_compliance),
                            ));
                        }
                    }
                }
            }
            let (c0, c1) = if is_shear {
                (a0.shear_compliance, a1.shear_compliance)
            } else {
                (a0.compliance, a1.compliance)
            };
            add_edge(e0.vertex[0], e0.vertex[1], c0, c1);
            i += 1;
        }
        new_edges.shrink_to_fit();
        self.edge_constraints = new_edges;

        self.calculate_bend_constraint_constants();

        if attributes.iter().all(|a| a.lra_type == LraType::None) {
            return;
        }
        self.calculate_closest_kinematic();
        for v in 0..self.vertices.len() {
            let closest = self.closest_kinematic.0[v];
            if self.vertices[v].inv_mass <= 0.0 || closest.vertex == u32::MAX {
                continue;
            }
            let a = attr(v as u32);
            let distance = match a.lra_type {
                LraType::None => continue,
                LraType::EuclideanDistance => {
                    (pos(&self.vertices[closest.vertex as usize]) - pos(&self.vertices[v])).length()
                }
                LraType::GeodesicDistance => closest.distance,
            };
            self.lra_constraints.push(Lra::new(
                closest.vertex,
                v as u32,
                a.lra_max_distance_multiplier * distance,
            ));
        }
    }

    /// Sets every edge's rest length to its current length.
    pub fn calculate_edge_lengths(&mut self) {
        for e in &mut self.edge_constraints {
            debug_assert!(
                e.vertex[0] != e.vertex[1],
                "edges need two different vertices"
            );
            e.rest_length = (pos(&self.vertices[e.vertex[1] as usize])
                - pos(&self.vertices[e.vertex[0] as usize]))
            .length();
            debug_assert!(e.rest_length > 0.0);
        }
    }

    /// Computes rod lengths, Bishop frames (parallel transported along bend twist connections),
    /// inverse masses (of the heavier vertex) and rest rotations. A rod that points against the
    /// rod it connects to gets its vertices swapped.
    pub fn calculate_rod_properties(&mut self) {
        let rods = &mut self.rod_stretch_shear_constraints;
        let vertices = &self.vertices;
        let mut connections = vec![Vec::new(); rods.len()];
        for c in &self.rod_bend_twist_constraints {
            debug_assert!(
                c.rod[0] != c.rod[1],
                "a bend twist needs two different rods"
            );
            connections[c.rod[1] as usize].push(c.rod[0]);
            connections[c.rod[0] as usize].push(c.rod[1]);
        }
        let p = |v: u32| pos(&vertices[v as usize]);
        let frame = |normal: Vec3A, tangent: Vec3A| {
            quat_from_columns(normal, tangent.cross(normal), tangent).normalize()
        };

        // (from, to) pairs of connected rods still to be framed.
        let mut stack: Vec<(u32, u32)> = Vec::with_capacity(rods.len());
        for r0 in 0..rods.len() {
            if rods[r0].bishop != ZERO_QUAT {
                continue;
            }
            let rod = &mut rods[r0];
            let mut tangent = p(rod.vertex[1]) - p(rod.vertex[0]);
            rod.length = tangent.length();
            debug_assert!(rod.length > 0.0, "rods of zero length are not supported");
            tangent /= rod.length;
            rod.bishop = frame(normalized_perpendicular(tangent), tangent);
            for &r1 in &connections[r0] {
                if rods[r1 as usize].bishop == ZERO_QUAT {
                    stack.push((r0 as u32, r1));
                }
            }

            // Parallel transport of the frame along connected rods (discrete elastic rods).
            while let Some((r1, r2)) = stack.pop() {
                let r1_bishop = rods[r1 as usize].bishop;
                let tangent1 = r1_bishop * Vec3A::Z;
                let normal1 = r1_bishop * Vec3A::X;
                let rod2 = &mut rods[r2 as usize];
                let mut tangent2 = p(rod2.vertex[1]) - p(rod2.vertex[0]);
                if tangent1.dot(tangent2) < 0.0 {
                    rod2.vertex.swap(0, 1);
                    tangent2 = -tangent2;
                }
                rod2.length = tangent2.length();
                debug_assert!(rod2.length > 0.0, "rods of zero length are not supported");
                tangent2 /= rod2.length;
                let mut t1_cross_t2 = tangent1.cross(tangent2);
                let sin_angle = t1_cross_t2.length();
                let mut normal2 = normal1;
                if sin_angle > 1.0e-6 {
                    t1_cross_t2 /= sin_angle;
                    normal2 = Quat::from_axis_angle(t1_cross_t2.into(), asin(sin_angle)) * normal2;
                }
                rod2.bishop = frame(normal2, tangent2);
                for &r3 in &connections[r2 as usize] {
                    if rods[r3 as usize].bishop == ZERO_QUAT {
                        stack.push((r2, r3));
                    }
                }
            }
        }

        for r in rods.iter_mut() {
            debug_assert!(
                r.vertex[0] != r.vertex[1],
                "a rod needs two different vertices"
            );
            r.inv_mass = vertices[r.vertex[0] as usize]
                .inv_mass
                .min(vertices[r.vertex[1] as usize].inv_mass);
        }
        for c in &mut self.rod_bend_twist_constraints {
            c.omega0 = (rods[c.rod[0] as usize].bishop.conjugate()
                * rods[c.rod[1] as usize].bishop)
                .normalize();
        }
    }

    /// Sets every LRA max distance to `multiplier` times the current vertex distance.
    pub fn calculate_lra_lengths(&mut self, multiplier: f32) {
        for l in &mut self.lra_constraints {
            debug_assert!(
                l.vertex[0] != l.vertex[1],
                "LRAs need two different vertices"
            );
            l.max_distance = multiplier
                * (pos(&self.vertices[l.vertex[1] as usize])
                    - pos(&self.vertices[l.vertex[0] as usize]))
                .length();
            debug_assert!(l.max_distance > 0.0);
        }
    }

    /// Sets every dihedral bend's initial angle from the current vertices.
    pub fn calculate_bend_constraint_constants(&mut self) {
        for b in &mut self.dihedral_bend_constraints {
            let [x0, x1, x2, x3] = b.vertex.map(|v| pos(&self.vertices[v as usize]));
            let e0 = x1 - x0;
            let n1 = e0.cross(x2 - x0);
            let n2 = (x3 - x0).cross(e0);
            let denom = (n1.length_squared() * n2.length_squared()).sqrt();
            b.initial_angle = if denom < 1.0e-12 {
                0.0
            } else {
                // The run time uses the same approximation.
                sign(n2.cross(n1).dot(e0)) * acos_approximate(n1.dot(n2) / denom)
            };
        }
    }

    /// Sets every tetrahedron's rest volume from the current vertices.
    pub fn calculate_volume_constraint_volumes(&mut self) {
        for v in &mut self.volume_constraints {
            let [x1, x2, x3, x4] = v.vertex.map(|i| pos(&self.vertices[i as usize]));
            v.six_rest_volume = (x2 - x1).cross(x3 - x1).dot(x4 - x1).abs();
        }
    }

    /// Records, per skinned constraint, the faces whose vertices are all skinned (for its normal).
    pub fn calculate_skinned_constraint_normals(&mut self) {
        self.skinned_constraint_normals.clear();
        if self.skinned_constraints.is_empty() {
            return;
        }
        let mut skinned = vec![false; self.vertices.len()];
        for s in &self.skinned_constraints {
            skinned[s.vertex as usize] = true;
        }
        let mut connected_faces: Vec<Vec<u32>> = vec![Vec::new(); self.vertices.len()];
        for (f, face) in self.faces.iter().enumerate() {
            if face.vertex.iter().all(|&v| skinned[v as usize]) {
                for &v in &face.vertex {
                    connected_faces[v as usize].push(f as u32);
                }
            }
        }
        for s in &mut self.skinned_constraints {
            let start = self.skinned_constraint_normals.len() as u32;
            debug_assert!(start >> 24 == 0);
            // Faces were collected in increasing order.
            let faces = &connected_faces[s.vertex as usize];
            debug_assert!(faces.len() < 256);
            self.skinned_constraint_normals.extend_from_slice(faces);
            s.normal_info = if faces.is_empty() {
                0
            } else {
                start + ((faces.len() as u32) << 24)
            };
        }
        self.skinned_constraint_normals.shrink_to_fit();
    }

    /// Reorders the constraints into groups of up to [`VERTEX_CONSTRAINT_BATCH`] connected
    /// vertices that can be solved in parallel, plus a last group of constraints spanning
    /// groups. Within a group, constraints closest to a kinematic vertex go first. Must be
    /// called before simulating.
    pub fn optimize(&mut self) -> OptimizationResults {
        self.update_groups.clear();
        // Sorting within groups needs it; it does not depend on the grouping.
        self.calculate_closest_kinematic();
        let num_vertices = self.vertices.len();

        // Vertex adjacency with a count per connected vertex.
        let mut connectivity: Vec<Vec<(u32, u32)>> = vec![Vec::new(); num_vertices];
        let mut connect = |a: u32, b: u32| {
            for (from, to) in [(a, b), (b, a)] {
                let list = &mut connectivity[from as usize];
                match list.iter_mut().find(|c| c.0 == to) {
                    Some(c) => c.1 += 1,
                    None => list.push((to, 1)),
                }
            }
        };
        let rods = &self.rod_stretch_shear_constraints;
        for e in &self.edge_constraints {
            connect(e.vertex[0], e.vertex[1]);
        }
        for l in &self.lra_constraints {
            connect(l.vertex[0], l.vertex[1]);
        }
        for r in rods {
            connect(r.vertex[0], r.vertex[1]);
        }
        for c in &self.rod_bend_twist_constraints {
            let (r0, r1) = (
                rods[c.rod[0] as usize].vertex,
                rods[c.rod[1] as usize].vertex,
            );
            connect(r0[0], r1[0]);
            connect(r0[1], r1[0]);
            connect(r0[0], r1[1]);
            connect(r0[1], r1[1]);
        }
        let four_vertex = self
            .dihedral_bend_constraints
            .iter()
            .map(|c| c.vertex)
            .chain(self.volume_constraints.iter().map(|c| c.vertex));
        for v in four_vertex {
            connect(v[0], v[1]);
            connect(v[0], v[2]);
            connect(v[0], v[3]);
            connect(v[1], v[2]);
            connect(v[1], v[3]);
            connect(v[2], v[3]);
        }
        // Skinned constraints touch one vertex and need no connection.

        // Greedy grouping: start at the lowest ungrouped vertex along the longest axis, then add
        // the vertex with most connections into the group (closest to the start on ties).
        let mut group_index = vec![-1i32; num_vertices];
        let mut current_group_index = 0i32;
        let mut current_group: Vec<u32> = Vec::new();
        loop {
            let mut bounds = AABox::EMPTY;
            for (i, v) in self.vertices.iter().enumerate() {
                if group_index[i] == -1 {
                    bounds.encapsulate(pos(v));
                }
            }
            if !bounds.is_valid() {
                break;
            }
            let size = bounds.size();
            let max_axis = highest_component_index(size);
            let mut min_axis = lowest_component_index(size);
            if min_axis == max_axis {
                min_axis = (min_axis + 1) % 3;
            }
            let mid_axis = 3 - min_axis - max_axis;
            let mut current_vertex = u32::MAX;
            let mut current_position = Vec3::splat(f32::MAX);
            for (i, v) in self.vertices.iter().enumerate() {
                if group_index[i] != -1 {
                    continue;
                }
                let (p, c) = (v.position, current_position);
                if p[max_axis] < c[max_axis]
                    || (p[max_axis] == c[max_axis]
                        && (p[mid_axis] < c[mid_axis]
                            || (p[mid_axis] == c[mid_axis] && p[min_axis] < c[min_axis])))
                {
                    current_position = p;
                    current_vertex = i as u32;
                }
            }
            if current_vertex == u32::MAX {
                break;
            }
            current_group.push(current_vertex);
            group_index[current_vertex as usize] = current_group_index;

            loop {
                let mut best_vertex = u32::MAX;
                let mut best_num_connections = 0;
                let mut best_dist_sq = f32::MAX;
                let front = pos(&self.vertices[current_group[0] as usize]);
                for &g in &current_group {
                    for &(v, _) in &connectivity[g as usize] {
                        if group_index[v as usize] != -1 {
                            continue;
                        }
                        let num_connections: u32 = connectivity[v as usize]
                            .iter()
                            .filter(|c| group_index[c.0 as usize] == current_group_index)
                            .map(|c| c.1)
                            .sum();
                        let dist_sq = (pos(&self.vertices[v as usize]) - front).length_squared();
                        if best_vertex == u32::MAX
                            || num_connections > best_num_connections
                            || (num_connections == best_num_connections && dist_sq < best_dist_sq)
                        {
                            best_vertex = v;
                            best_num_connections = num_connections;
                            best_dist_sq = dist_sq;
                        }
                    }
                }
                if best_vertex != u32::MAX {
                    current_group.push(best_vertex);
                    group_index[best_vertex as usize] = current_group_index;
                }
                // Full, or more than half full with nothing connected left: next group.
                if current_group.len() >= VERTEX_CONSTRAINT_BATCH
                    || (current_group.len() > VERTEX_CONSTRAINT_BATCH / 2
                        && best_vertex == u32::MAX)
                {
                    current_group.clear();
                    current_group_index += 1;
                    break;
                }
                if best_vertex == u32::MAX {
                    break;
                }
            }
        }
        // A last group at most half full joins the non-parallel group.
        if current_group.len() > VERTEX_CONSTRAINT_BATCH / 2 {
            current_group_index += 1;
        }
        drop(connectivity);

        #[derive(Clone, Default)]
        struct Group {
            edges: Vec<u32>,
            lras: Vec<u32>,
            rod_stretch_shears: Vec<u32>,
            rod_bend_twists: Vec<u32>,
            dihedral_bends: Vec<u32>,
            volumes: Vec<u32>,
            skinned: Vec<u32>,
        }
        impl Group {
            fn size(&self) -> usize {
                self.edges.len()
                    + self.lras.len()
                    + self.rod_stretch_shears.len()
                    + self.rod_bend_twists.len()
                    + self.dihedral_bends.len()
                    + self.volumes.len()
                    + self.skinned.len()
            }
        }
        // The extra last group holds constraints whose vertices span groups.
        let mut groups = vec![Group::default(); current_group_index as usize + 1];
        let non_parallel = groups.len() - 1;
        let group_of = |vertices: &[u32]| {
            let g = group_index[vertices[0] as usize];
            debug_assert!(vertices.iter().all(|&v| group_index[v as usize] >= 0));
            if vertices.iter().all(|&v| group_index[v as usize] == g) {
                g as usize
            } else {
                non_parallel
            }
        };
        for (i, e) in self.edge_constraints.iter().enumerate() {
            groups[group_of(&e.vertex)].edges.push(i as u32);
        }
        for (i, l) in self.lra_constraints.iter().enumerate() {
            groups[group_of(&l.vertex)].lras.push(i as u32);
        }
        for (i, r) in rods.iter().enumerate() {
            groups[group_of(&r.vertex)]
                .rod_stretch_shears
                .push(i as u32);
        }
        for (i, c) in self.rod_bend_twist_constraints.iter().enumerate() {
            let (r0, r1) = (
                rods[c.rod[0] as usize].vertex,
                rods[c.rod[1] as usize].vertex,
            );
            groups[group_of(&[r0[0], r0[1], r1[0], r1[1]])]
                .rod_bend_twists
                .push(i as u32);
        }
        for (i, d) in self.dihedral_bend_constraints.iter().enumerate() {
            groups[group_of(&d.vertex)].dihedral_bends.push(i as u32);
        }
        for (i, v) in self.volume_constraints.iter().enumerate() {
            groups[group_of(&v.vertex)].volumes.push(i as u32);
        }
        for (i, s) in self.skinned_constraints.iter().enumerate() {
            groups[group_index[s.vertex as usize] as usize]
                .skinned
                .push(i as u32);
        }

        // Big parallel groups first, so they get scheduled first.
        // Sorting indices gives the same permutation as sorting the groups.
        let mut order: Vec<usize> = (0..non_parallel).collect();
        quick_sort(&mut order, &mut |&a: &usize, &b: &usize| {
            groups[a].size() > groups[b].size()
        });
        order.push(non_parallel);
        let mut groups: Vec<Group> = order
            .into_iter()
            .map(|g| std::mem::take(&mut groups[g]))
            .collect();

        let closest = &self.closest_kinematic.0;
        let distance = |v: &[u32]| {
            v.iter()
                .map(|&v| closest[v as usize].distance)
                .fold(f32::MAX, f32::min)
        };
        let min_kinematic =
            |v: &[u32]| v.iter().map(|&v| closest[v as usize].vertex).min().unwrap();
        let min_hops = |v: &[u32]| v.iter().map(|&v| closest[v as usize].hops).min().unwrap();
        let min_index = |v: &[u32]| *v.iter().min().unwrap();
        let edges = &self.edge_constraints;
        let lras = &self.lra_constraints;
        let bend_twists = &self.rod_bend_twist_constraints;
        let dihedral = &self.dihedral_bend_constraints;
        let volumes = &self.volume_constraints;
        let skinned = &self.skinned_constraints;
        let rod_vertices = |c: &RodBendTwist| {
            let (r0, r1) = (
                rods[c.rod[0] as usize].vertex,
                rods[c.rod[1] as usize].vertex,
            );
            [r0[0], r0[1], r1[0], r1[1]]
        };
        for group in &mut groups {
            // Closest to a kinematic vertex first, then lowest vertex, then original order.
            quick_sort(&mut group.edges, &mut |&a, &b| {
                let (e1, e2) = (&edges[a as usize], &edges[b as usize]);
                let (d1, d2) = (distance(&e1.vertex), distance(&e2.vertex));
                if d1 != d2 {
                    return d1 < d2;
                }
                (min_index(&e1.vertex), a) < (min_index(&e2.vertex), b)
            });
            // Longest first, so the shortest (usually one per vertex) has the final say.
            quick_sort(&mut group.lras, &mut |&a, &b| {
                let (l1, l2) = (&lras[a as usize], &lras[b as usize]);
                if l1.max_distance != l2.max_distance {
                    return l1.max_distance > l2.max_distance;
                }
                (min_index(&l1.vertex), a) < (min_index(&l2.vertex), b)
            });
            quick_sort(&mut group.rod_stretch_shears, &mut |&a, &b| {
                let (r1, r2) = (&rods[a as usize], &rods[b as usize]);
                let (d1, d2) = (distance(&r1.vertex), distance(&r2.vertex));
                if d1 != d2 {
                    return d1 < d2;
                }
                (min_kinematic(&r1.vertex), min_index(&r1.vertex), a)
                    < (min_kinematic(&r2.vertex), min_index(&r2.vertex), b)
            });
            // Hops instead of distance, so the interleaving below pairs up consistently.
            quick_sort(&mut group.rod_bend_twists, &mut |&a, &b| {
                let (v1, v2) = (
                    rod_vertices(&bend_twists[a as usize]),
                    rod_vertices(&bend_twists[b as usize]),
                );
                (min_hops(&v1), min_kinematic(&v1), min_index(&v1), a)
                    < (min_hops(&v2), min_kinematic(&v2), min_index(&v2), b)
            });
            // Bilateral interleaving: solving bend twists in sorted order is often unstable.
            let s = group.rod_bend_twists.len();
            let mut i = 1;
            while i < s >> 1 {
                group.rod_bend_twists.swap(i, s - i);
                i += 2;
            }
            quick_sort(&mut group.dihedral_bends, &mut |&a, &b| {
                let (b1, b2) = (&dihedral[a as usize], &dihedral[b as usize]);
                let (d1, d2) = (distance(&b1.vertex), distance(&b2.vertex));
                if d1 != d2 {
                    return d1 < d2;
                }
                (min_index(&b1.vertex), a) < (min_index(&b2.vertex), b)
            });
            quick_sort(&mut group.volumes, &mut |&a, &b| {
                let (v1, v2) = (&volumes[a as usize], &volumes[b as usize]);
                let (d1, d2) = (distance(&v1.vertex), distance(&v2.vertex));
                if d1 != d2 {
                    return d1 < d2;
                }
                (min_index(&v1.vertex), a) < (min_index(&v2.vertex), b)
            });
            quick_sort(&mut group.skinned, &mut |&a, &b| {
                (skinned[a as usize].vertex, a) < (skinned[b as usize].vertex, b)
            });
        }

        fn reorder<T: Copy>(list: &mut Vec<T>, order: &[u32], remap: &mut [u32]) {
            let old = std::mem::take(list);
            list.reserve(old.len());
            for &i in order {
                remap[i as usize] = list.len() as u32;
                list.push(old[i as usize]);
            }
        }
        let mut results = OptimizationResults {
            edge_remap: vec![u32::MAX; self.edge_constraints.len()],
            lra_remap: vec![u32::MAX; self.lra_constraints.len()],
            rod_stretch_shear_remap: vec![u32::MAX; rods.len()],
            rod_bend_twist_remap: vec![u32::MAX; self.rod_bend_twist_constraints.len()],
            dihedral_bend_remap: vec![u32::MAX; self.dihedral_bend_constraints.len()],
            volume_remap: vec![u32::MAX; self.volume_constraints.len()],
            skinned_remap: vec![u32::MAX; self.skinned_constraints.len()],
        };
        let concat = |f: fn(&Group) -> &Vec<u32>| -> Vec<u32> {
            groups.iter().flat_map(|g| f(g).iter().copied()).collect()
        };
        reorder(
            &mut self.edge_constraints,
            &concat(|g| &g.edges),
            &mut results.edge_remap,
        );
        reorder(
            &mut self.lra_constraints,
            &concat(|g| &g.lras),
            &mut results.lra_remap,
        );
        reorder(
            &mut self.rod_stretch_shear_constraints,
            &concat(|g| &g.rod_stretch_shears),
            &mut results.rod_stretch_shear_remap,
        );
        reorder(
            &mut self.rod_bend_twist_constraints,
            &concat(|g| &g.rod_bend_twists),
            &mut results.rod_bend_twist_remap,
        );
        reorder(
            &mut self.dihedral_bend_constraints,
            &concat(|g| &g.dihedral_bends),
            &mut results.dihedral_bend_remap,
        );
        reorder(
            &mut self.volume_constraints,
            &concat(|g| &g.volumes),
            &mut results.volume_remap,
        );
        reorder(
            &mut self.skinned_constraints,
            &concat(|g| &g.skinned),
            &mut results.skinned_remap,
        );
        let mut end = UpdateGroup::default();
        for g in &groups {
            end.edge_end += g.edges.len() as u32;
            end.lra_end += g.lras.len() as u32;
            end.rod_stretch_shear_end += g.rod_stretch_shears.len() as u32;
            end.rod_bend_twist_end += g.rod_bend_twists.len() as u32;
            end.dihedral_bend_end += g.dihedral_bends.len() as u32;
            end.volume_end += g.volumes.len() as u32;
            end.skinned_end += g.skinned.len() as u32;
            self.update_groups.push(end);
        }
        // Bend twists refer to rods, which moved.
        for c in &mut self.rod_bend_twist_constraints {
            c.rod = c.rod.map(|r| results.rod_stretch_shear_remap[r as usize]);
        }
        self.closest_kinematic.0 = Vec::new();
        results
    }

    /// True once [`optimize`](Self::optimize) has grouped the constraints.
    pub fn is_optimized(&self) -> bool {
        !self.update_groups.is_empty()
    }

    /// A cube of `grid_size`³ vertices `grid_spacing` apart around the origin, with edges along
    /// the grid axes, 6 tetrahedra per cell and outward faces, optimized.
    pub fn create_cube(grid_size: u32, grid_spacing: f32) -> Self {
        let offset = Vec3::splat(-0.5 * grid_spacing * (grid_size - 1) as f32);
        let mut s = Self::new();
        for z in 0..grid_size {
            for y in 0..grid_size {
                for x in 0..grid_size {
                    let p = offset
                        + Vec3::splat(grid_spacing) * Vec3::new(x as f32, y as f32, z as f32);
                    s.vertices.push(Vertex::new(p, 1.0));
                }
            }
        }
        let index = |x: u32, y: u32, z: u32| x + y * grid_size + z * grid_size * grid_size;
        for z in 0..grid_size {
            for y in 0..grid_size {
                for x in 0..grid_size {
                    let v = index(x, y, z);
                    if x < grid_size - 1 {
                        s.edge_constraints
                            .push(Edge::new(v, index(x + 1, y, z), 0.0));
                    }
                    if y < grid_size - 1 {
                        s.edge_constraints
                            .push(Edge::new(v, index(x, y + 1, z), 0.0));
                    }
                    if z < grid_size - 1 {
                        s.edge_constraints
                            .push(Edge::new(v, index(x, y, z + 1), 0.0));
                    }
                }
            }
        }
        s.calculate_edge_lengths();

        const TETRA: [[[u32; 3]; 4]; 6] = [
            [[0, 0, 0], [0, 1, 1], [0, 0, 1], [1, 1, 1]],
            [[0, 0, 0], [0, 1, 0], [0, 1, 1], [1, 1, 1]],
            [[0, 0, 0], [0, 0, 1], [1, 0, 1], [1, 1, 1]],
            [[0, 0, 0], [1, 0, 1], [1, 0, 0], [1, 1, 1]],
            [[0, 0, 0], [1, 1, 0], [0, 1, 0], [1, 1, 1]],
            [[0, 0, 0], [1, 0, 0], [1, 1, 0], [1, 1, 1]],
        ];
        for z in 0..grid_size - 1 {
            for y in 0..grid_size - 1 {
                for x in 0..grid_size - 1 {
                    for t in &TETRA {
                        let v = t.map(|[dx, dy, dz]| index(x + dx, y + dy, z + dz));
                        s.volume_constraints.push(Volume::new(v, 0.0));
                    }
                }
            }
        }
        s.calculate_volume_constraint_volumes();

        let last = grid_size - 1;
        for y in 0..last {
            for x in 0..last {
                let mut quad = |a: u32, b: u32, c: u32, d: u32, e: u32| {
                    s.add_face(Face::new(a, b, c));
                    s.add_face(Face::new(a, d, e));
                };
                quad(
                    index(x, y, 0),
                    index(x, y + 1, 0),
                    index(x + 1, y + 1, 0),
                    index(x + 1, y + 1, 0),
                    index(x + 1, y, 0),
                );
                quad(
                    index(x, y, last),
                    index(x + 1, y + 1, last),
                    index(x, y + 1, last),
                    index(x + 1, y, last),
                    index(x + 1, y + 1, last),
                );
                quad(
                    index(x, 0, y),
                    index(x + 1, 0, y + 1),
                    index(x, 0, y + 1),
                    index(x + 1, 0, y),
                    index(x + 1, 0, y + 1),
                );
                quad(
                    index(x, last, y),
                    index(x, last, y + 1),
                    index(x + 1, last, y + 1),
                    index(x + 1, last, y + 1),
                    index(x + 1, last, y),
                );
                quad(
                    index(0, x, y),
                    index(0, x, y + 1),
                    index(0, x + 1, y + 1),
                    index(0, x + 1, y + 1),
                    index(0, x + 1, y),
                );
                quad(
                    index(last, x, y),
                    index(last, x + 1, y + 1),
                    index(last, x, y + 1),
                    index(last, x + 1, y),
                    index(last, x + 1, y + 1),
                );
            }
        }
        s.optimize();
        s
    }
}

//! The shared setup of a hair groom: simulated (guide) and rendered strands, the scalp they are
//! skinned to, materials, and everything `init` derives from them.

use glam::{Mat4, Quat, Vec3, Vec4};
use luna_physics::geometry::AABox;
use luna_physics::geometry::closest_point::{barycentric_triangle, closest_point_on_triangle};
use luna_physics::math::{Vec3A, normalized_perpendicular};

use crate::math::{compress_unit_vec4, quat_from_columns, quat_from_to};

/// How many simulated vertices a render vertex follows.
pub const NUM_SVERTEX_INFLUENCES: usize = 3;
/// `SVertexInfluence::vertex_index` of an unused influence.
pub const NO_INFLUENCE: u32 = u32::MAX;
/// Iterations per second that the step dependent material values are defined at.
pub const DEFAULT_ITERATIONS_PER_SECOND: u32 = 360;

/// How much a scalp vertex is influenced by a joint.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct SkinWeight {
    pub joint_idx: u32,
    pub weight: f32,
}

/// Where a simulated strand is attached to the scalp mesh.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct SkinPoint {
    /// Triangle of the scalp mesh.
    pub triangle_index: u32,
    /// Barycentric coordinates: the point is `u * v0 + v * v1 + (1 - u - v) * v2`.
    pub u: f32,
    pub v: f32,
    /// Compressed rotation from the triangle frame (normal, first edge) to the root's Bishop frame.
    pub to_bishop: u32,
}

/// How a render vertex is influenced by a simulated vertex.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SVertexInfluence {
    /// Simulated vertex, or `NO_INFLUENCE`.
    pub vertex_index: u32,
    /// Offset from the simulated vertex to the render vertex in the simulated vertex's frame.
    pub relative_position: Vec3,
    /// 0 = not attached, 1 = fully attached.
    pub weight: f32,
}

impl Default for SVertexInfluence {
    fn default() -> Self {
        Self {
            vertex_index: NO_INFLUENCE,
            relative_position: Vec3::ZERO,
            weight: 0.0,
        }
    }
}

/// A render vertex.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RVertex {
    pub position: Vec3,
    /// Computed by `init_render_and_simulation_strands` and `init`.
    pub influences: [SVertexInfluence; NUM_SVERTEX_INFLUENCES],
}

/// A simulated vertex of a strand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SVertex {
    /// Position in the modeled pose.
    pub position: Vec3,
    /// 0 fixes the vertex.
    pub inv_mass: f32,
    /// Rest distance to the next vertex of the unloaded strand (computed by `init`).
    pub length: f32,
    /// 0 at the root, 1 at the tip (computed by `init`).
    pub strand_fraction: f32,
    /// Bishop frame of the rod starting here, in the modeled pose (xyzw, computed by `init`).
    pub bishop: Vec4,
    /// Rest rotation from the previous rod's Bishop frame to this one (xyzw, computed by `init`).
    pub omega0: Vec4,
}

impl Default for SVertex {
    fn default() -> Self {
        Self::new(Vec3::ZERO, 1.0)
    }
}

impl SVertex {
    pub fn new(position: Vec3, inv_mass: f32) -> Self {
        Self {
            position,
            inv_mass,
            length: 0.0,
            strand_fraction: 0.0,
            bishop: Vec4::W,
            omega0: Vec4::W,
        }
    }
}

/// A rendered strand: vertices `start_vtx..end_vtx`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RStrand {
    pub start_vtx: u32,
    pub end_vtx: u32,
}

impl RStrand {
    pub fn new(start_vtx: u32, end_vtx: u32) -> Self {
        Self { start_vtx, end_vtx }
    }

    pub fn vertex_count(&self) -> u32 {
        self.end_vtx - self.start_vtx
    }
}

/// A simulated strand: vertices `start_vtx..end_vtx` with one material.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SStrand {
    pub start_vtx: u32,
    pub end_vtx: u32,
    /// Index in `HairSettings::materials`.
    pub material_index: u32,
}

impl SStrand {
    pub fn new(start_vtx: u32, end_vtx: u32, material_index: u32) -> Self {
        Self {
            start_vtx,
            end_vtx,
            material_index,
        }
    }

    pub fn vertex_count(&self) -> u32 {
        self.end_vtx - self.start_vtx
    }

    /// Length of the polyline through the strand's vertices.
    pub fn measure_length(&self, vertices: &[SVertex]) -> f32 {
        (self.start_vtx..self.end_vtx - 1)
            .map(|v| (vertices[v as usize + 1].position - vertices[v as usize].position).length())
            .sum()
    }
}

/// A value along a strand: `min` up to `min_fraction`, `max` from `max_fraction`, linear between.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gradient {
    pub min: f32,
    pub max: f32,
    pub min_fraction: f32,
    pub max_fraction: f32,
}

impl Default for Gradient {
    fn default() -> Self {
        Self::range(0.0, 1.0)
    }
}

impl Gradient {
    pub fn new(min: f32, max: f32, min_fraction: f32, max_fraction: f32) -> Self {
        Self {
            min,
            max,
            min_fraction,
            max_fraction,
        }
    }

    /// From `min` at the root to `max` at the tip.
    pub fn range(min: f32, max: f32) -> Self {
        Self::new(min, max, 0.0, 1.0)
    }

    /// The same value along the whole strand.
    pub fn constant(value: f32) -> Self {
        Self::range(value, value)
    }

    /// A fraction `k` applied per fixed step, converted to a step `time_ratio` times as long:
    /// `x(t + dt) = target + (1 - k)^time_ratio * (x(t) - target)`, so `k' = 1 - (1 - k)^time_ratio`.
    pub fn make_step_dependent(&self, time_ratio: f32) -> Self {
        let f = |v: f32| 1.0 - (1.0 - v).powf(time_ratio);
        Self::new(
            f(self.min),
            f(self.max),
            self.min_fraction,
            self.max_fraction,
        )
    }
}

/// A gradient prepared for sampling, in the form the shaders take.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientSampler {
    multiplier: f32,
    offset: f32,
    min: f32,
    max: f32,
}

impl GradientSampler {
    pub fn new(g: &Gradient) -> Self {
        let multiplier = (g.max - g.min) / (g.max_fraction - g.min_fraction);
        Self {
            multiplier,
            offset: g.min - g.min_fraction * multiplier,
            min: g.min.min(g.max),
            max: g.min.max(g.max),
        }
    }

    /// The value at `fraction` along the strand.
    pub fn sample(&self, fraction: f32) -> f32 {
        self.max
            .min(self.min.max(self.offset + fraction * self.multiplier))
    }

    /// The value at vertex `vertex` of `strand`, by vertex index.
    pub fn sample_strand(&self, strand: &SStrand, vertex: u32) -> f32 {
        self.sample((vertex - strand.start_vtx) as f32 / (strand.vertex_count() - 1) as f32)
    }

    /// (multiplier, offset, min, max), as the shaders read it.
    pub fn to_vec4(&self) -> Vec4 {
        Vec4::new(self.multiplier, self.offset, self.min, self.max)
    }
}

/// Simulation parameters of a strand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    /// Collide the strands with the environment.
    pub enable_collision: bool,
    /// Long range attachments keep the strand within its modeled length of the root, which
    /// prevents excessive stretching when the head moves quickly.
    pub enable_lra: bool,
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub max_linear_velocity: f32,
    pub max_angular_velocity: f32,
    /// 0 = no gravity, 1 = full gravity.
    pub gravity_factor: Gradient,
    /// Collision friction, usually in [0, 1].
    pub friction: f32,
    /// 1 / bend stiffness.
    pub bend_compliance: f32,
    /// Bend compliance multiplier at 0%, 33%, 66% and 100% of the strand.
    pub bend_compliance_multiplier: Vec4,
    /// 1 / stretch stiffness.
    pub stretch_compliance: f32,
    /// Rod mass times this is its inertia.
    pub inertia_multiplier: f32,
    /// Strand radius, used for collision.
    pub hair_radius: Gradient,
    /// How much moving the head moves the hair: 0 = the hair moves with the head as if it had no
    /// inertia, 1 = the hair stays in place in the world and is simulated.
    pub world_transform_influence: Gradient,
    /// Fraction of the grid velocity applied to the vertex velocity per iteration (at
    /// `DEFAULT_ITERATIONS_PER_SECOND`, adjusted for other rates).
    pub grid_velocity_factor: Gradient,
    /// Pushes the hair density towards the neutral density; can give artifacts, so 0 by default.
    pub grid_density_force_factor: f32,
    /// Fraction of the neutral pose applied to the vertex position per iteration (at
    /// `DEFAULT_ITERATIONS_PER_SECOND`, adjusted for other rates).
    pub global_pose: Gradient,
    /// How much the neutral pose follows the scalp skin: 0 = not, 1 = fully.
    pub skin_global_pose: Gradient,
    /// Fraction of strands `init_render_and_simulation_strands` simulates.
    pub simulation_strands_fraction: f32,
    /// How much gravity `init` removes from the modeled pose (1 = no sagging at the start).
    /// Not fully functional, as in the reference.
    pub gravity_preload_factor: f32,
}

impl Default for Material {
    fn default() -> Self {
        Self {
            enable_collision: true,
            enable_lra: true,
            linear_damping: 2.0,
            angular_damping: 2.0,
            max_linear_velocity: 10.0,
            max_angular_velocity: 50.0,
            gravity_factor: Gradient::new(0.1, 1.0, 0.2, 0.8),
            friction: 0.2,
            bend_compliance: 1.0e-7,
            bend_compliance_multiplier: Vec4::new(1.0, 100.0, 100.0, 1.0),
            stretch_compliance: 1.0e-8,
            inertia_multiplier: 10.0,
            hair_radius: Gradient::range(0.001, 0.001),
            world_transform_influence: Gradient::range(0.0, 1.0),
            grid_velocity_factor: Gradient::range(0.05, 0.01),
            grid_density_force_factor: 0.0,
            global_pose: Gradient::new(0.01, 0.0, 0.0, 0.3),
            skin_global_pose: Gradient::new(1.0, 0.0, 0.0, 0.1),
            simulation_strands_fraction: 0.1,
            gravity_preload_factor: 0.0,
        }
    }
}

impl Material {
    /// Whether the velocity/density grid is used.
    pub fn needs_grid(&self) -> bool {
        self.grid_velocity_factor.min != 0.0
            || self.grid_velocity_factor.max != 0.0
            || self.grid_density_force_factor != 0.0
    }

    /// Whether the hair only follows the global pose and needs no simulation.
    pub fn global_pose_only(&self) -> bool {
        !self.enable_collision && self.global_pose.min == 1.0 && self.global_pose.max == 1.0
    }

    /// Bend compliance at `strand_fraction`, interpolating the 4 multipliers.
    pub fn bend_compliance_at(&self, strand_fraction: f32) -> f32 {
        let f = strand_fraction * 3.0;
        let idx = (f as usize).min(2);
        let f = f - idx as f32;
        let m = self.bend_compliance_multiplier;
        (m[idx] * (1.0 - f) + m[idx + 1] * f) * self.bend_compliance
    }
}

/// Maps hair space positions to cells of the simulation grid.
#[derive(Clone, Copy, Debug)]
pub struct GridSampler {
    pub grid_size_min2: [u32; 3],
    pub grid_size_min1: Vec3,
    pub grid_stride: [u32; 3],
    pub offset: Vec3,
    pub scale: Vec3,
}

impl GridSampler {
    pub fn new(settings: &HairSettings) -> Self {
        let [x, y, z] = settings.grid_size;
        let size = Vec3::new(x as f32, y as f32, z as f32);
        Self {
            grid_size_min2: [x - 2, y - 2, z - 2],
            grid_size_min1: size - Vec3::ONE,
            grid_stride: [1, x, x * y],
            offset: settings.simulation_bounds.min.into(),
            scale: size / Vec3::from(settings.simulation_bounds.size()),
        }
    }

    /// Cell index and the fraction within it.
    pub fn position_to_index_and_fraction(&self, position: Vec3) -> ([u32; 3], Vec3) {
        let grid_pos =
            ((position - self.offset).max(Vec3::ZERO) * self.scale).min(self.grid_size_min1);
        let index = [
            (grid_pos.x as u32).min(self.grid_size_min2[0]),
            (grid_pos.y as u32).min(self.grid_size_min2[1]),
            (grid_pos.z as u32).min(self.grid_size_min2[2]),
        ];
        let fraction = grid_pos - Vec3::new(index[0] as f32, index[1] as f32, index[2] as f32);
        (index, fraction)
    }

    /// Calls `f(cell, weight)` for the 8 cells around `position` with trilinear weights.
    pub fn sample(&self, position: Vec3, mut f: impl FnMut(usize, f32)) {
        let (index, fraction) = self.position_to_index_and_fraction(position);
        let fr = [Vec3::ONE - fraction, fraction];
        for z in 0..2 {
            for y in 0..2 {
                for x in 0..2 {
                    let cell = (index[0] + x) * self.grid_stride[0]
                        + (index[1] + y) * self.grid_stride[1]
                        + (index[2] + z) * self.grid_stride[2];
                    f(
                        cell as usize,
                        fr[x as usize].x * fr[y as usize].y * fr[z as usize].z,
                    );
                }
            }
        }
    }
}

/// The setup of a hair groom, shared by any number of `Hair` instances (through an `Arc`).
#[derive(Clone, Debug, PartialEq)]
pub struct HairSettings {
    /// Simulated vertices, used by `sim_strands`.
    pub sim_vertices: Vec<SVertex>,
    pub sim_strands: Vec<SStrand>,
    /// Rendered vertices, used by `render_strands`.
    pub render_vertices: Vec<RVertex>,
    pub render_strands: Vec<RStrand>,

    /// Scalp mesh the strand roots attach to, in the same space as `sim_vertices`.
    pub scalp_vertices: Vec<Vec3>,
    pub scalp_triangles: Vec<[u32; 3]>,
    /// Inverse bind pose per joint (joints in model space).
    pub scalp_inverse_bind_pose: Vec<Mat4>,
    /// `scalp_num_skin_weights_per_vertex` weights per scalp vertex.
    pub scalp_skin_weights: Vec<SkinWeight>,
    pub scalp_num_skin_weights_per_vertex: u32,

    pub num_iterations_per_second: u32,
    /// Longer steps are clamped to this (which slows down time).
    pub max_delta_time: f32,
    /// Grid cells per axis.
    pub grid_size: [u32; 3],
    /// Added on all sides of the neutral pose bounds to get the simulation bounds.
    pub simulation_bounds_padding: Vec3,
    /// Gravity in hair space, used to compute the unloaded rest pose.
    pub initial_gravity: Vec3,
    pub materials: Vec<Material>,

    // Computed by `init`.
    /// Where each simulated strand is attached to the scalp.
    pub skin_points: Vec<SkinPoint>,
    /// Bounds the simulation is supposed to fit in.
    pub simulation_bounds: AABox,
    /// Density grid of the neutral pose.
    pub neutral_density: Vec<f32>,
    /// 1 / the highest neutral density, for drawing.
    pub density_scale: f32,
    /// Longest strand; the GPU buffers are padded to this many vertices per strand.
    pub max_vertices_per_strand: u32,

    /// GPU copies made by `init_compute`.
    pub compute: Option<crate::gpu::SettingsBuffers>,
}

impl Default for HairSettings {
    fn default() -> Self {
        Self {
            sim_vertices: Vec::new(),
            sim_strands: Vec::new(),
            render_vertices: Vec::new(),
            render_strands: Vec::new(),
            scalp_vertices: Vec::new(),
            scalp_triangles: Vec::new(),
            scalp_inverse_bind_pose: Vec::new(),
            scalp_skin_weights: Vec::new(),
            scalp_num_skin_weights_per_vertex: 0,
            num_iterations_per_second: DEFAULT_ITERATIONS_PER_SECOND,
            max_delta_time: 1.0 / 30.0,
            grid_size: [32, 32, 32],
            simulation_bounds_padding: Vec3::splat(0.1),
            initial_gravity: Vec3::new(0.0, -9.81, 0.0),
            materials: Vec::new(),
            skin_points: Vec::new(),
            simulation_bounds: AABox::from_center_radius(Vec3A::ZERO, 1.0),
            neutral_density: Vec::new(),
            density_scale: 0.0,
            max_vertices_per_strand: 0,
            compute: None,
        }
    }
}

impl HairSettings {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes every input strand as a render strand and simulates `simulation_strands_fraction`
    /// of the strands of each material (at least one); every other render vertex follows the
    /// closest vertex of the closest simulated strand of its material. Overwrites the simulated
    /// and rendered vertices and strands.
    pub fn init_render_and_simulation_strands(
        &mut self,
        vertices: &[SVertex],
        strands: &[SStrand],
    ) {
        self.render_vertices = vertices
            .iter()
            .map(|v| RVertex {
                position: v.position,
                ..RVertex::default()
            })
            .collect();
        self.render_strands = strands
            .iter()
            .map(|s| RStrand::new(s.start_vtx, s.end_vtx))
            .collect();
        self.sim_vertices.clear();
        self.sim_strands.clear();

        // Strands ordered by material
        let mut order: Vec<usize> = (0..strands.len()).collect();
        order.sort_by_key(|&i| strands[i].material_index);

        let mut begin = 0;
        while begin < order.len() {
            let material_index = strands[order[begin]].material_index;
            let end = begin
                + order[begin..]
                    .iter()
                    .take_while(|&&i| strands[i].material_index == material_index)
                    .count();

            // Pick the simulated strands at random, then restore their original order.
            // shortcut: a fixed-seed xorshift shuffle, not the reference's mt19937 + std::shuffle,
            // so the chosen subset differs from the reference; upgrade if grooms must match it.
            shuffle(&mut order[begin..end]);
            let fraction = self.materials[material_index as usize].simulation_strands_fraction;
            let num_simulated = ((fraction as f64 * (end - begin) as f64).ceil() as usize).max(1);
            let end_simulation = begin + num_simulated;
            order[begin..end_simulation].sort_unstable();

            for &idx in &order[begin..end_simulation] {
                let s = &strands[idx];
                let start = self.sim_vertices.len() as u32;
                self.sim_strands.push(SStrand::new(
                    start,
                    start + s.vertex_count(),
                    s.material_index,
                ));
                for v in s.start_vtx..s.end_vtx {
                    self.render_vertices[v as usize].influences[0].vertex_index =
                        self.sim_vertices.len() as u32;
                    self.sim_vertices.push(vertices[v as usize]);
                }
            }

            // Attach the remaining strands
            for &idx in &order[end_simulation..end] {
                let render_strand = &strands[idx];
                let closest = self.closest_sim_strand(render_strand);
                for v in render_strand.start_vtx..render_strand.end_vtx {
                    let rv = &mut self.render_vertices[v as usize];
                    let mut closest_d_sq = f32::MAX;
                    for cv in closest.start_vtx..closest.end_vtx {
                        let d_sq = (self.sim_vertices[cv as usize].position - rv.position)
                            .length_squared();
                        if d_sq < closest_d_sq {
                            closest_d_sq = d_sq;
                            rv.influences[0].vertex_index = cv;
                        }
                    }
                }
            }

            begin = end;
        }
    }

    /// The simulated strand of the same material with the smallest summed squared distance from
    /// each render vertex to its closest simulated vertex (assuming strands don't loop back).
    fn closest_sim_strand(&self, render_strand: &SStrand) -> SStrand {
        let mut closest_d_sq = f32::MAX;
        let mut closest = 0;
        for (si, sim_strand) in self.sim_strands.iter().enumerate() {
            if sim_strand.material_index != render_strand.material_index {
                continue;
            }
            let pos = |v: u32| self.sim_vertices[v as usize].position;
            let v_max = sim_strand.end_vtx - 1;
            let mut v = sim_strand.start_vtx;
            let mut v_next = (v + 1).min(v_max);
            let (mut v_pos, mut v_next_pos) = (pos(v), pos(v_next));
            let mut d_sq_total = 0.0;
            for rv in render_strand.start_vtx..render_strand.end_vtx {
                let rv_pos = self.render_vertices[rv as usize].position;
                let mut d_sq = (rv_pos - v_pos).length_squared();
                let mut d_sq_next = (rv_pos - v_next_pos).length_squared();
                while d_sq_next < d_sq {
                    v = v_next;
                    v_next = (v + 1).min(v_max);
                    v_pos = v_next_pos;
                    v_next_pos = pos(v_next);
                    d_sq = d_sq_next;
                    d_sq_next = (rv_pos - v_next_pos).length_squared();
                }
                d_sq_total += d_sq;
                // No point in continuing when this is already worse
                if d_sq_total > closest_d_sq {
                    break;
                }
            }
            if d_sq_total < closest_d_sq {
                closest_d_sq = d_sq_total;
                closest = si;
            }
        }
        self.sim_strands[closest]
    }

    /// Resamples every strand to `num_vertices_per_strand` vertices evenly spaced along its length.
    /// Call before `init`.
    pub fn resample(
        vertices: &mut Vec<SVertex>,
        strands: &mut Vec<SStrand>,
        num_vertices_per_strand: u32,
    ) {
        let in_vertices = std::mem::take(vertices);
        let in_strands = std::mem::take(strands);
        let n = num_vertices_per_strand;
        for strand in &in_strands {
            let start = vertices.len() as u32;
            strands.push(SStrand::new(start, start + n, strand.material_index));

            let length = strand.measure_length(&in_vertices);
            vertices.push(in_vertices[strand.start_vtx as usize]);

            let mut cur_length = 0.0;
            let mut i0 = strand.start_vtx as usize;
            let seg =
                |i0: usize| (in_vertices[i0 + 1].position - in_vertices[i0].position).length();
            let mut segment_length = seg(i0);
            for point in 1..n - 1 {
                let desired = point as f32 * length / (n - 1) as f32;
                while cur_length + segment_length < desired {
                    cur_length += segment_length;
                    i0 += 1;
                    debug_assert!(i0 + 1 < strand.end_vtx as usize);
                    segment_length = seg(i0);
                }
                let (v0, v1) = (&in_vertices[i0], &in_vertices[i0 + 1]);
                let fraction = (desired - cur_length) / segment_length;
                let mut out = *v0;
                out.position = v0.position + (v1.position - v0.position) * fraction;
                out.inv_mass = if v0.inv_mass + (v1.inv_mass - v0.inv_mass) * fraction < 0.5 {
                    0.0
                } else {
                    1.0
                };
                vertices.push(out);
            }

            vertices.push(in_vertices[strand.end_vtx as usize - 1]);
        }
    }

    /// Attaches the roots to the scalp, derives the rest pose of every rod (strand fractions,
    /// lengths, Bishop frames, rest rotations), the simulation bounds, the neutral density grid
    /// and the render vertex influences. Returns the largest squared distance from a root to the
    /// scalp, which tells whether the hair matched the scalp.
    pub fn init(&mut self) -> f32 {
        let mut max_dist_sq_hair_to_scalp = 0.0f32;

        if !self.scalp_triangles.is_empty() {
            self.skin_points.clear();
            self.skin_points.reserve(self.sim_strands.len());
            for s in 0..self.sim_strands.len() {
                let root = self.sim_strands[s].start_vtx as usize;
                let p = Vec3A::from(self.sim_vertices[root].position);
                let (sp, dist_sq) = self.closest_skin_point(p);
                max_dist_sq_hair_to_scalp = max_dist_sq_hair_to_scalp.max(dist_sq);

                // Project the root onto the triangle as the simulation will, so the root's
                // Bishop frame is computed for that position
                let [v0, v1, v2] = self.scalp_triangle(sp.triangle_index);
                self.sim_vertices[root].position = sp.u * v0 + sp.v * v1 + (1.0 - sp.u - sp.v) * v2;
                self.skin_points.push(sp);
            }
        }

        self.max_vertices_per_strand = 0;
        for s in 0..self.sim_strands.len() {
            let strand = self.sim_strands[s];
            self.init_strand(&strand);
        }

        // Finalize the skin points: rotation from the triangle frame to the root's Bishop frame
        for s in 0..self.skin_points.len() {
            let [v0, v1, v2] = self.scalp_triangle(self.skin_points[s].triangle_index);
            let tangent = (v1 - v0).normalize();
            let normal = tangent.cross(v2 - v0).normalize();
            let binormal = tangent.cross(normal);
            let triangle_basis = quat_from_columns(normal, binormal, tangent);
            let root = self.sim_strands[s].start_vtx as usize;
            let to_bishop =
                triangle_basis.conjugate() * Quat::from_vec4(self.sim_vertices[root].bishop);
            self.skin_points[s].to_bishop = compress_unit_vec4(Vec4::from(to_bishop));
        }

        // Simulation bounds
        let mut bounds = AABox::EMPTY;
        for v in &self.sim_vertices {
            bounds.encapsulate(v.position.into());
        }
        bounds.expand_by(self.simulation_bounds_padding.into());
        self.simulation_bounds = bounds;

        // Neutral density grid
        let [gx, gy, gz] = self.grid_size;
        self.neutral_density = vec![0.0; (gx * gy * gz) as usize];
        let sampler = GridSampler::new(self);
        for v in &self.sim_vertices {
            if v.inv_mass > 0.0 {
                let density = &mut self.neutral_density;
                sampler.sample(v.position, |cell, fraction| {
                    density[cell] += fraction / v.inv_mass;
                });
            }
        }
        self.density_scale = self.neutral_density.iter().fold(0.0, |a: f32, &d| a.max(d));
        if self.density_scale > 0.0 {
            self.density_scale = 1.0 / self.density_scale;
        }

        // Render vertices: offsets in the frame of the simulated vertex, inverse distance weights
        for rv in &mut self.render_vertices {
            let mut total_weight = 0.0;
            for inf in &mut rv.influences {
                if inf.vertex_index != NO_INFLUENCE {
                    let sv = &self.sim_vertices[inf.vertex_index as usize];
                    let local = Quat::from_vec4(sv.bishop).inverse() * (rv.position - sv.position);
                    inf.relative_position = local;
                    inf.weight = 1.0 / (local.length() + 1.0e-6);
                    total_weight += inf.weight;
                } else {
                    inf.weight = 0.0;
                }
            }
            if total_weight > 0.0 {
                for inf in &mut rv.influences {
                    if inf.vertex_index != NO_INFLUENCE {
                        inf.weight /= total_weight;
                    }
                }
            }
            // Largest weight first
            rv.influences.sort_by(|a, b| {
                b.weight
                    .partial_cmp(&a.weight)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }

        max_dist_sq_hair_to_scalp
    }

    fn scalp_triangle(&self, triangle: u32) -> [Vec3; 3] {
        self.scalp_triangles[triangle as usize].map(|i| self.scalp_vertices[i as usize])
    }

    /// The closest point on the scalp to `p` and its squared distance.
    // shortcut: tests every triangle instead of walking an AABB tree; equal distances pick the
    // lowest triangle index. Build a tree when grooms with large scalps make `init` slow.
    fn closest_skin_point(&self, p: Vec3A) -> (SkinPoint, f32) {
        let mut sp = SkinPoint::default();
        let mut closest_dist_sq = f32::MAX;
        for t in 0..self.scalp_triangles.len() as u32 {
            let [v0, v1, v2] = self.scalp_triangle(t).map(|v| Vec3A::from(v) - p);
            let (closest, _) = closest_point_on_triangle::<false>(v0, v1, v2);
            let dist_sq = closest.length_squared();
            if dist_sq < closest_dist_sq {
                closest_dist_sq = dist_sq;
                let (u, v, _, _) = barycentric_triangle(v0, v1, v2);
                sp = SkinPoint {
                    triangle_index: t,
                    u,
                    v,
                    to_bishop: 0,
                };
            }
        }
        (sp, closest_dist_sq)
    }

    /// Strand fractions, the unloaded rest pose (gravity preload), lengths, Bishop frames and
    /// rest rotations of one strand.
    fn init_strand(&mut self, strand: &SStrand) {
        let count = strand.vertex_count() as usize;
        let start = strand.start_vtx as usize;
        self.max_vertices_per_strand = self.max_vertices_per_strand.max(count as u32);

        // Strand fraction of each vertex
        let total_length = strand.measure_length(&self.sim_vertices);
        let mut cur_length = 0.0;
        for i in start..start + count - 1 {
            self.sim_vertices[i].strand_fraction = cur_length / total_length;
            cur_length +=
                (self.sim_vertices[i + 1].position - self.sim_vertices[i].position).length();
        }
        self.sim_vertices[start + count - 1].strand_fraction = 1.0;

        // Let r_i be the rest edge from particle i - 1 to i and x_i the deformed edge. The force on
        // particle i is f_i = k_i (r_i - x_i) - k_{i+1} (r_{i+1} - x_{i+1}) with k_i = 1 / compliance_i.
        // Countering gravity (f_i = -m_i g) and solving with Gauss Seidel:
        // x_i = (k_i r_i - k_{i+1} (r_{i+1} - x_{i+1}) - m_i g) / k_i
        let material = self.materials[strand.material_index as usize];
        let gravity = GradientSampler::new(&material.gravity_factor);
        let mut r = vec![Vec3::NAN; count];
        let mut k = vec![Vec3::NAN; count];
        let mut g = vec![Vec3::NAN; count];
        for i in 1..count {
            let (v1, v2) = (
                &self.sim_vertices[start + i - 1],
                &self.sim_vertices[start + i],
            );
            r[i] = v2.position - v1.position;
            const MIN_COMPLIANCE: f32 = 1.0e-10;
            let bend = 1.0 / MIN_COMPLIANCE.max(material.bend_compliance_at(v2.strand_fraction));
            let stretch = 1.0 / MIN_COMPLIANCE.max(material.stretch_compliance);
            k[i] = Vec3::new(bend, bend, stretch);
            g[i] = if v2.inv_mass > 0.0 {
                (material.gravity_preload_factor / v2.inv_mass)
                    * self.initial_gravity
                    * gravity.sample(v2.strand_fraction)
            } else {
                Vec3::ZERO
            };
        }
        let mut x = r.clone();
        if material.gravity_preload_factor > 0.0 {
            for _ in 0..10 {
                // The root is fixed; backwards so x[i + 1] is the latest
                for i in (1..count).rev() {
                    // Frame of this edge, so bend and stretch separate per axis
                    let frame_x = x[i].normalize();
                    let frame_y = Vec3::from(normalized_perpendicular(frame_x.into()));
                    let frame_z = frame_x.cross(frame_y);
                    let to_local =
                        |v: Vec3| Vec3::new(v.dot(frame_y), v.dot(frame_z), v.dot(frame_x));
                    let mut x_local = k[i] * to_local(r[i]) - to_local(g[i]);
                    if i < count - 1 {
                        x_local -= k[i + 1] * to_local(r[i + 1] - x[i + 1]);
                    }
                    let l = x_local / k[i];
                    x[i] = frame_y * l.x + frame_z * l.y + frame_x * l.z;
                }
            }
        }

        // Bishop frame of the first rod
        let mut bishop = vec![Quat::IDENTITY; count];
        {
            let v1 = &mut self.sim_vertices[start];
            let mut tangent = x[1];
            v1.length = tangent.length();
            assert!(v1.length > 0.0, "rods of zero length are not supported");
            tangent /= v1.length;
            let normal = Vec3::from(normalized_perpendicular(tangent.into()));
            let binormal = tangent.cross(normal);
            bishop[0] = quat_from_columns(normal, binormal, tangent).normalize();
            v1.bishop = Vec4::from(bishop[0]);
        }

        // Bishop frames of the other rods, parallel transported along the strand
        for i in 1..count - 1 {
            let tangent1 = bishop[i - 1] * Vec3::Z;
            let normal1 = bishop[i - 1] * Vec3::X;

            let mut tangent2 = x[i + 1];
            let length = tangent2.length();
            assert!(length > 0.0, "rods of zero length are not supported");
            self.sim_vertices[start + i].length = length;
            tangent2 /= length;
            let mut t1_cross_t2 = tangent1.cross(tangent2);
            let sin_angle = t1_cross_t2.length();
            let mut normal2 = normal1;
            if sin_angle > 1.0e-6 {
                t1_cross_t2 /= sin_angle;
                normal2 = Quat::from_axis_angle(t1_cross_t2, sin_angle.min(1.0).asin()) * normal2;
                // Keep normal2 perpendicular to tangent2
                normal2 -= normal2.dot(tangent2) * tangent2;
                normal2 = normal2.normalize();
            }
            let binormal2 = tangent2.cross(normal2);
            bishop[i] = quat_from_columns(normal2, binormal2, tangent2).normalize();

            let v1 = self.sim_vertices[start + i].position;
            let v2 = self.sim_vertices[start + i + 1].position;
            self.sim_vertices[start + i].omega0 =
                Vec4::from((bishop[i - 1].conjugate() * bishop[i]).normalize());

            // The Bishop frame in the modeled pose, to initialize the simulation
            let modeled_tangent2 = (v2 - v1).normalize();
            let modeled = quat_from_to(tangent2, modeled_tangent2) * bishop[i];
            self.sim_vertices[start + i].bishop = Vec4::from(modeled);
        }

        // The last vertex takes the frame of the last rod
        self.sim_vertices[start + count - 1].bishop = self.sim_vertices[start + count - 2].bishop;
    }

    /// The joint matrices for skinning the scalp: `joint_to_hair * joint * inverse_bind_pose`.
    pub fn prepare_for_scalp_skinning(
        &self,
        joint_to_hair: &Mat4,
        joint_matrices: &[Mat4],
    ) -> Vec<Mat4> {
        self.scalp_inverse_bind_pose
            .iter()
            .zip(joint_matrices)
            .map(|(inv_bind, joint)| *joint_to_hair * *joint * *inv_bind)
            .collect()
    }

    /// The scalp vertices skinned to `joint_matrices` (model space), in hair space.
    pub fn skin_scalp_vertices(&self, joint_to_hair: &Mat4, joint_matrices: &[Mat4]) -> Vec<Vec3> {
        let joints = self.prepare_for_scalp_skinning(joint_to_hair, joint_matrices);
        let n = self.scalp_num_skin_weights_per_vertex as usize;
        self.scalp_vertices
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                self.scalp_skin_weights[i * n..(i + 1) * n]
                    .iter()
                    .filter(|w| w.weight > 0.0)
                    .map(|w| w.weight * joints[w.joint_idx as usize].transform_point3(v))
                    .sum()
            })
            .collect()
    }

    /// Number of vertices in the GPU vertex buffers: every strand padded to the longest.
    pub fn num_vertices_padded(&self) -> u32 {
        self.sim_strands.len() as u32 * self.max_vertices_per_strand
    }

    /// Neutral density of grid cell (x, y, z).
    pub fn neutral_density_at(&self, x: u32, y: u32, z: u32) -> f32 {
        let [gx, gy, _] = self.grid_size;
        self.neutral_density[(x + y * gx + z * gx * gy) as usize]
    }
}

/// In-place shuffle with a fixed seed, so settings come out the same every run.
fn shuffle(items: &mut [usize]) {
    let mut state: u32 = 0x9e37_79b9;
    for i in (1..items.len()).rev() {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        items.swap(i, state as usize % (i + 1));
    }
}

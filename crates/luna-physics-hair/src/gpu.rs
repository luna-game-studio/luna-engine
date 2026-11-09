//! GPU mirrors of the WGSL structs, the buffers and dispatches of an update, and the settings'
//! read-only data.

use bytemuck::{Pod, Zeroable};
use luna_rhi::{BufferDesc, BufferHandle, BufferUsage, Device, RhiError};

use crate::math::compress_unit_vec4;
use crate::settings::{HairSettings, NO_INFLUENCE, NUM_SVERTEX_INFLUENCES};
use crate::shaders::Kernel;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuPosition {
    pub position: [f32; 3],
    pub pad: f32,
    pub rotation: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuVelocity {
    pub velocity: [f32; 3],
    pub pad0: f32,
    pub angular_velocity: [f32; 3],
    pub pad1: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuMaterial {
    pub world_transform_influence: [f32; 4],
    pub global_pose: [f32; 4],
    pub skin_global_pose: [f32; 4],
    pub gravity_factor: [f32; 4],
    pub hair_radius: [f32; 4],
    pub bend_compliance_multiplier: [f32; 4],
    pub grid_velocity_factor: [f32; 4],
    pub enable_collision: u32,
    pub enable_lra: u32,
    pub enable_grid: u32,
    pub friction: f32,
    pub exp_linear_damping_delta_time: f32,
    pub exp_angular_damping_delta_time: f32,
    pub bend_compliance_inv_delta_time_sq: f32,
    pub stretch_compliance_inv_delta_time_sq: f32,
    pub grid_density_force_factor: f32,
    pub inertia_multiplier: f32,
    pub max_linear_velocity_sq: f32,
    pub max_angular_velocity_sq: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuCollisionPlane {
    pub plane: [f32; 4],
    pub shape_index: u32,
    pub pad: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuCollisionShape {
    pub center_of_mass: [f32; 3],
    pub pad0: f32,
    pub linear_velocity: [f32; 3],
    pub pad1: f32,
    pub angular_velocity: [f32; 3],
    pub pad2: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuSVertexInfluence {
    pub vertex_index: u32,
    pub pad: [u32; 3],
    pub relative_position: [f32; 3],
    pub weight: f32,
}

/// The `HairUpdateContext` uniform.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuContext {
    pub num_strands: u32,
    pub num_vertices: u32,
    pub num_grid_points: u32,
    pub num_render_vertices: u32,
    pub grid_size_min2: [u32; 3],
    pub two_div_delta_time: f32,
    pub grid_size_min1: [f32; 3],
    pub delta_time: f32,
    pub grid_offset: [f32; 3],
    pub half_delta_time: f32,
    pub grid_scale: [f32; 3],
    pub inv_delta_time_sq: f32,
    pub sub_step_gravity: [f32; 3],
    pub num_skin_vertices: u32,
    pub grid_stride: [u32; 3],
    pub num_skin_weights_per_vertex: u32,
    pub delta_transform: [f32; 16],
    pub scalp_to_head: [f32; 16],
    pub delta_transform_quat: [f32; 4],
    pub static_offsets: [[u32; 4]; 3],
}

/// The `HairIterationContext` uniform; one buffer per iteration.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuIterationContext {
    pub accumulated_delta_time: f32,
    pub iteration_fraction: f32,
    pub pad: [f32; 2],
}

/// A buffer the compute work of a hair binds. The settings buffers hold read-only data of the
/// settings; the others belong to one hair.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HairBuffer {
    /// Fixed bits, strand fractions, strand vertex counts and material indices, initial
    /// positions, Bishop frames, rest rotations, rest lengths and the neutral density, as words.
    StaticData,
    SVertexInfluences,
    SkinPoints,
    ScalpTriangles,
    /// Bind pose scalp vertices, when the settings skin the scalp.
    BindScalpVertices,
    ScalpSkinWeights,
    /// The `HairUpdateContext` uniform.
    Context,
    /// The `HairIterationContext` uniform of an iteration.
    Iteration(u32),
    Materials,
    ScalpJointMatrices,
    CollisionShapes,
    ShapePlanes,
    ShapeVertices,
    ShapeIndices,
    /// Skinned scalp vertices (packed `f32` xyz).
    ScalpVertices,
    TargetPositions,
    TargetGlobalPoseTransforms,
    GlobalPoseTransforms,
    CollisionPlanes,
    PreviousPositions,
    /// Simulated positions and rotations, transposed (vertex v of strand s at `s + v * strands`).
    Positions,
    /// Velocities, transposed like the positions.
    Velocities,
    /// The velocity and density grid.
    VelocityAndDensity,
    /// Render positions, packed `f32` xyz per render vertex.
    RenderPositions,
}

impl HairBuffer {
    /// Bound as a uniform buffer; all others are storage buffers.
    pub fn is_uniform(self) -> bool {
        matches!(self, HairBuffer::Context | HairBuffer::Iteration(_))
    }

    /// Written from the CPU by every update, so updates recorded before the GPU runs them need a
    /// buffer each.
    pub fn per_step(self) -> bool {
        use HairBuffer::*;
        matches!(
            self,
            Context
                | Iteration(_)
                | Materials
                | ScalpJointMatrices
                | CollisionShapes
                | ShapePlanes
                | ShapeVertices
                | ShapeIndices
        )
    }

    /// Read-only data of the settings.
    pub fn is_settings(self) -> bool {
        use HairBuffer::*;
        matches!(
            self,
            StaticData
                | SVertexInfluences
                | SkinPoints
                | ScalpTriangles
                | BindScalpVertices
                | ScalpSkinWeights
        )
    }
}

/// One compute dispatch: `kernel` over `groups` workgroups, binding `bindings` at bindings 0,
/// 1, ... of its group 0.
#[derive(Clone, Debug, PartialEq)]
pub struct HairDispatch {
    pub kernel: Kernel,
    pub bindings: Vec<HairBuffer>,
    pub groups: u32,
}

/// What one update does on the GPU: write `uploads` (whole buffers from offset 0), then run
/// `dispatches` in order, each seeing what the ones before it wrote.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HairStep {
    pub uploads: Vec<(HairBuffer, Vec<u8>)>,
    pub dispatches: Vec<HairDispatch>,
}

/// Usage of every hair storage buffer: written from the host, read back for inspection.
pub(crate) const STORAGE: BufferUsage = BufferUsage::STORAGE
    .union(BufferUsage::COPY_DST)
    .union(BufferUsage::COPY_SRC);

/// The size of a buffer holding `len` bytes: never below 16 bytes (WebGPU binds no empty
/// buffers), whole words.
pub fn buffer_size(len: u64) -> u64 {
    len.max(16).next_multiple_of(4)
}

/// A buffer of `usage` holding `data`, at least `min_size` bytes.
pub(crate) fn create_buffer(
    device: &mut Device,
    data: &[u8],
    min_size: u64,
    usage: BufferUsage,
) -> Result<BufferHandle, RhiError> {
    let buffer = device.create_buffer(&BufferDesc {
        size: buffer_size((data.len() as u64).max(min_size)),
        usage,
    })?;
    if !data.is_empty() {
        device.write_buffer(buffer, 0, data)?;
    }
    Ok(buffer)
}

/// Read-only settings data on the GPU, shared by every hair using the settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SettingsBuffers {
    pub(crate) static_data: BufferHandle,
    pub(crate) svertex_influences: BufferHandle,
    pub(crate) skin_points: Option<BufferHandle>,
    pub(crate) scalp_triangles: Option<BufferHandle>,
    pub(crate) scalp_vertices: Option<BufferHandle>,
    pub(crate) scalp_skin_weights: Option<BufferHandle>,
}

impl SettingsBuffers {
    pub(crate) fn all(&self) -> impl Iterator<Item = BufferHandle> {
        [self.static_data, self.svertex_influences]
            .into_iter()
            .chain(self.skin_points)
            .chain(self.scalp_triangles)
            .chain(self.scalp_vertices)
            .chain(self.scalp_skin_weights)
    }

    /// The buffer of settings buffer `b`, when the settings have it.
    pub(crate) fn get(&self, b: HairBuffer) -> Option<BufferHandle> {
        match b {
            HairBuffer::StaticData => Some(self.static_data),
            HairBuffer::SVertexInfluences => Some(self.svertex_influences),
            HairBuffer::SkinPoints => self.skin_points,
            HairBuffer::ScalpTriangles => self.scalp_triangles,
            HairBuffer::BindScalpVertices => self.scalp_vertices,
            HairBuffer::ScalpSkinWeights => self.scalp_skin_weights,
            _ => None,
        }
    }
}

/// Uploads the settings' read-only data.
pub(crate) fn create_settings_buffers(
    s: &HairSettings,
    device: &mut Device,
) -> Result<SettingsBuffers, RhiError> {
    let mut made = Vec::new();
    for (b, data) in settings_data(s) {
        made.push((b, create_buffer(device, &data, 0, STORAGE)?));
    }
    let get = |b| made.iter().find(|(m, _)| *m == b).map(|(_, h)| *h);
    Ok(SettingsBuffers {
        static_data: get(HairBuffer::StaticData).unwrap(),
        svertex_influences: get(HairBuffer::SVertexInfluences).unwrap(),
        skin_points: get(HairBuffer::SkinPoints),
        scalp_triangles: get(HairBuffer::ScalpTriangles),
        scalp_vertices: get(HairBuffer::BindScalpVertices),
        scalp_skin_weights: get(HairBuffer::ScalpSkinWeights),
    })
}

/// Whether the settings attach the roots to a scalp.
pub(crate) fn has_scalp(s: &HairSettings) -> bool {
    !s.scalp_triangles.is_empty() && !s.skin_points.is_empty()
}

/// Whether the settings skin the scalp themselves (rather than taking skinned vertices from
/// elsewhere).
pub(crate) fn skins_scalp(s: &HairSettings) -> bool {
    has_scalp(s)
        && !s.scalp_vertices.is_empty()
        && !s.scalp_inverse_bind_pose.is_empty()
        && !s.scalp_skin_weights.is_empty()
}

/// Word offsets of the sections of `StaticData`, as the context holds them.
pub(crate) fn static_offsets(s: &HairSettings) -> [[u32; 4]; 3] {
    let num_strands = s.sim_strands.len() as u32;
    let num_vertices = s.num_vertices_padded();
    let sizes = [
        num_vertices.div_ceil(32),
        num_vertices.div_ceil(4),
        num_strands.div_ceil(4),
        num_strands.div_ceil(4),
        3 * num_vertices,
        num_vertices,
        num_vertices,
        num_vertices,
    ];
    let mut o = [0u32; 9];
    for (i, size) in sizes.iter().enumerate() {
        o[i + 1] = o[i] + size;
    }
    [
        [o[0], o[1], o[2], o[3]],
        [o[4], o[5], o[6], o[7]],
        [o[8], 0, 0, 0],
    ]
}

/// The settings' read-only data by buffer: the transposed, packed vertex data and, when the
/// settings have them, the scalp's.
pub(crate) fn settings_data(s: &HairSettings) -> Vec<(HairBuffer, Vec<u8>)> {
    let num_strands = s.sim_strands.len();
    let num_vertices = s.num_vertices_padded() as usize;

    // Per strand bytes, 4 per word
    let mut vertex_counts = vec![0u32; num_strands.div_ceil(4)];
    let mut material_indices = vec![0u32; num_strands.div_ceil(4)];
    for (i, strand) in s.sim_strands.iter().enumerate() {
        assert!(
            strand.vertex_count() < 256,
            "strands have at most 255 vertices"
        );
        assert!(strand.material_index < 256, "at most 256 materials");
        vertex_counts[i >> 2] |= strand.vertex_count() << ((i & 3) << 3);
        material_indices[i >> 2] |= strand.material_index << ((i & 3) << 3);
    }

    // Vertices transposed: the first vertices of all strands, then the second ones, ...
    let mut positions = vec![0.0f32; 3 * num_vertices];
    let mut bishops = vec![0u32; num_vertices];
    let mut omega0s = vec![0u32; num_vertices];
    let mut lengths = vec![0.0f32; num_vertices];
    let mut fixed = vec![0u32; num_vertices.div_ceil(32)];
    let mut fractions = vec![0u32; num_vertices.div_ceil(4)];
    for (si, strand) in s.sim_strands.iter().enumerate() {
        for v in 0..strand.vertex_count() as usize {
            let in_v = &s.sim_vertices[strand.start_vtx as usize + v];
            let idx = v * num_strands + si;
            positions[3 * idx..3 * idx + 3].copy_from_slice(&in_v.position.to_array());
            bishops[idx] = compress_unit_vec4(in_v.bishop);
            omega0s[idx] = compress_unit_vec4(in_v.omega0);
            lengths[idx] = in_v.length;
            if in_v.inv_mass <= 0.0 {
                fixed[idx >> 5] |= 1 << (idx & 31);
            }
            fractions[idx >> 2] |= ((in_v.strand_fraction * 255.0) as u32) << ((idx & 3) << 3);
        }
    }

    // In the order of `static_offsets`
    let mut words: Vec<u32> = Vec::new();
    for section in [
        &fixed[..],
        &fractions,
        &vertex_counts,
        &material_indices,
        bytemuck::cast_slice(&positions),
        &bishops,
        &omega0s,
        bytemuck::cast_slice(&lengths),
        bytemuck::cast_slice(&s.neutral_density),
    ] {
        words.extend_from_slice(section);
    }

    // Simulated vertex of each render vertex, renumbered for the transposed layout
    let mut strand_of_vertex = vec![u32::MAX; s.sim_vertices.len()];
    for (si, strand) in s.sim_strands.iter().enumerate() {
        for v in strand.start_vtx..strand.end_vtx {
            strand_of_vertex[v as usize] = si as u32;
        }
    }
    let mut influences = Vec::with_capacity(s.render_vertices.len() * NUM_SVERTEX_INFLUENCES);
    for rv in &s.render_vertices {
        for inf in &rv.influences {
            // The shader reads the vertex even at weight 0, so it must exist
            let vertex_index = if inf.vertex_index != NO_INFLUENCE {
                let strand_idx = strand_of_vertex[inf.vertex_index as usize];
                let start = s.sim_strands[strand_idx as usize].start_vtx;
                strand_idx + (inf.vertex_index - start) * num_strands as u32
            } else {
                0
            };
            influences.push(GpuSVertexInfluence {
                vertex_index,
                pad: [0; 3],
                relative_position: inf.relative_position.to_array(),
                weight: inf.weight,
            });
        }
    }

    let bytes = |data: &[u8]| data.to_vec();
    let mut out = vec![
        (HairBuffer::StaticData, bytes(bytemuck::cast_slice(&words))),
        (
            HairBuffer::SVertexInfluences,
            bytes(bytemuck::cast_slice(&influences)),
        ),
    ];
    // Roots attached to the scalp
    if has_scalp(s) {
        out.push((
            HairBuffer::ScalpTriangles,
            bytes(bytemuck::cast_slice(&s.scalp_triangles)),
        ));
        out.push((
            HairBuffer::SkinPoints,
            bytes(bytemuck::cast_slice(&s.skin_points)),
        ));
        // The scalp is skinned here, or its skinned vertices come from elsewhere
        if skins_scalp(s) {
            out.push((
                HairBuffer::BindScalpVertices,
                bytes(bytemuck::cast_slice(&s.scalp_vertices)),
            ));
            out.push((
                HairBuffer::ScalpSkinWeights,
                bytes(bytemuck::cast_slice(&s.scalp_skin_weights)),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_offsets_follow_the_section_sizes() {
        let mut s = HairSettings::default();
        let vertices: Vec<_> = (0..7)
            .map(|i| crate::SVertex::new(glam::Vec3::X * i as f32, (i > 0) as u32 as f32))
            .collect();
        s.materials = vec![crate::Material::default()];
        s.init_render_and_simulation_strands(&vertices, &[crate::SStrand::new(0, 7, 0)]);
        s.init();
        let o = static_offsets(&s);
        let words = settings_data(&s)[0].1.len() as u32 / 4;
        // 7 vertices padded: one word of fixed bits, two of fractions, one of counts, one of
        // materials, then positions, Bishop frames, rest rotations, lengths and the density
        let nv = s.num_vertices_padded();
        assert_eq!(
            o[0],
            [
                0,
                nv.div_ceil(32),
                nv.div_ceil(32) + nv.div_ceil(4),
                o[0][2] + 1
            ]
        );
        assert_eq!(o[2][0] + s.neutral_density.len() as u32, words);
    }
}

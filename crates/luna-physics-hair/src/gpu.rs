//! GPU mirrors of the WGSL structs and the settings' read-only GPU buffers.

use bytemuck::{Pod, Zeroable};
use luna_rhi::{BufferDesc, BufferHandle, BufferUsage, Device, RhiError};

use crate::math::compress_unit_vec4;
use crate::settings::{HairSettings, NO_INFLUENCE, NUM_SVERTEX_INFLUENCES};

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

/// The `HairIterationContext` uniform; one per iteration, `ITERATION_STRIDE` bytes apart.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuIterationContext {
    pub accumulated_delta_time: f32,
    pub iteration_fraction: f32,
    pub pad: [f32; 2],
}

/// Dynamic uniform offsets must be multiples of 256 on WebGPU.
pub(crate) const ITERATION_STRIDE: u64 = 256;

/// Usage of every hair storage buffer: written from the host, read back for inspection.
pub(crate) const STORAGE: BufferUsage = BufferUsage::STORAGE
    .union(BufferUsage::COPY_DST)
    .union(BufferUsage::COPY_SRC);

/// A storage buffer holding `data`, never smaller than 16 bytes (WebGPU binds no empty buffers).
pub(crate) fn create_buffer(
    device: &mut Device,
    data: &[u8],
    min_size: u64,
) -> Result<BufferHandle, RhiError> {
    let size = (data.len() as u64)
        .max(min_size)
        .max(16)
        .next_multiple_of(4);
    let buffer = device.create_buffer(&BufferDesc {
        size,
        usage: STORAGE,
    })?;
    if !data.is_empty() {
        device.write_buffer(buffer, 0, data)?;
    }
    Ok(buffer)
}

/// Read-only settings data on the GPU, shared by every hair using the settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SettingsBuffers {
    /// Fixed bits, strand fractions, strand vertex counts and material indices, initial positions,
    /// Bishop frames, rest rotations, rest lengths and the neutral density, as words.
    pub(crate) static_data: BufferHandle,
    pub(crate) static_offsets: [[u32; 4]; 3],
    pub(crate) svertex_influences: BufferHandle,
    pub(crate) skin_points: Option<BufferHandle>,
    pub(crate) scalp_triangles: Option<BufferHandle>,
    /// Bind pose scalp vertices and their weights, when the settings skin the scalp.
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
}

/// Builds the transposed, packed vertex data and uploads it.
pub(crate) fn create_settings_buffers(
    s: &HairSettings,
    device: &mut Device,
) -> Result<SettingsBuffers, RhiError> {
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

    let mut words: Vec<u32> = Vec::new();
    let mut section = |data: &[u32]| {
        let offset = words.len() as u32;
        words.extend_from_slice(data);
        offset
    };
    let o_fixed = section(&fixed);
    let o_fraction = section(&fractions);
    let o_count = section(&vertex_counts);
    let o_material = section(&material_indices);
    let o_position = section(bytemuck::cast_slice(&positions));
    let o_bishop = section(&bishops);
    let o_omega0 = section(&omega0s);
    let o_length = section(bytemuck::cast_slice(&lengths));
    let o_density = section(bytemuck::cast_slice(&s.neutral_density));
    let static_offsets = [
        [o_fixed, o_fraction, o_count, o_material],
        [o_position, o_bishop, o_omega0, o_length],
        [o_density, 0, 0, 0],
    ];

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

    let mut buffers = SettingsBuffers {
        static_data: create_buffer(device, bytemuck::cast_slice(&words), 0)?,
        static_offsets,
        svertex_influences: create_buffer(device, bytemuck::cast_slice(&influences), 0)?,
        skin_points: None,
        scalp_triangles: None,
        scalp_vertices: None,
        scalp_skin_weights: None,
    };

    // Roots attached to the scalp
    if !s.scalp_triangles.is_empty() && !s.skin_points.is_empty() {
        buffers.scalp_triangles = Some(create_buffer(
            device,
            bytemuck::cast_slice(&s.scalp_triangles),
            0,
        )?);
        buffers.skin_points = Some(create_buffer(
            device,
            bytemuck::cast_slice(&s.skin_points),
            0,
        )?);

        // The scalp is skinned here, or its skinned vertices come from elsewhere
        if !s.scalp_vertices.is_empty()
            && !s.scalp_inverse_bind_pose.is_empty()
            && !s.scalp_skin_weights.is_empty()
        {
            buffers.scalp_vertices = Some(create_buffer(
                device,
                bytemuck::cast_slice(&s.scalp_vertices),
                0,
            )?);
            buffers.scalp_skin_weights = Some(create_buffer(
                device,
                bytemuck::cast_slice(&s.scalp_skin_weights),
                0,
            )?);
        }
    }
    Ok(buffers)
}

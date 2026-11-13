//! What a device can do, negotiated per adapter.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BackendKind {
    Null,
    WebGpu,
    Vulkan,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Int64Atomics {
    #[default]
    None,
    /// Only min/max (WebGPU `atomic-vec2u-min-max`).
    MinMax,
    All,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Timestamps {
    #[default]
    None,
    /// Only at render/compute pass begin and end.
    PassBoundaries,
    /// Also `Command::WriteTimestamp` between commands.
    Anywhere,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SubgroupSize {
    pub min: u32,
    pub max: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Limits {
    pub max_bind_groups: u32,
    pub max_buffer_size: u64,
    pub max_storage_buffer_binding_size: u64,
    pub max_storage_buffers_per_stage: u32,
    pub max_compute_workgroup_storage_size: u32,
    pub max_compute_invocations_per_workgroup: u32,
    pub max_compute_workgroups_per_dimension: u32,
    pub max_texture_dimension_2d: u32,
    pub max_color_attachments: u32,
    /// Most descriptors a shader stage reaches through binding arrays other than samplers;
    /// one binding array's `count` is at most this. 0 without `bindless`.
    pub max_binding_array_elements: u32,
    /// The same for sampler binding arrays.
    pub max_binding_array_sampler_elements: u32,
}

impl Limits {
    /// The WebGPU default limits, the floor every backend provides.
    pub const WEBGPU_DEFAULT: Limits = Limits {
        max_bind_groups: 4,
        max_buffer_size: 256 << 20,
        max_storage_buffer_binding_size: 128 << 20,
        max_storage_buffers_per_stage: 8,
        max_compute_workgroup_storage_size: 16384,
        max_compute_invocations_per_workgroup: 256,
        max_compute_workgroups_per_dimension: 65535,
        max_texture_dimension_2d: 8192,
        max_color_attachments: 8,
        max_binding_array_elements: 0,
        max_binding_array_sampler_elements: 0,
    };
}

#[derive(Clone, PartialEq, Debug)]
pub struct Capabilities {
    pub backend: BackendKind,
    pub adapter_name: String,
    /// `DrawIndirect`/`DrawIndexedIndirect` with `count > 1` are certain to run as one GPU
    /// command. Without it they are still valid: the backend may issue one draw per argument
    /// block instead. A recorder never has to read this to draw correctly.
    pub multi_draw_indirect: bool,
    pub draw_indirect_count: bool,
    pub indirect_first_instance: bool,
    /// Push constant / immediate bytes; 0 means none.
    pub immediate_size: u32,
    /// Binding arrays (`BindGroupLayoutEntry::count`): partially bound, updatable after bind and
    /// non-uniformly indexable for sampled textures and storage buffers.
    pub bindless: bool,
    pub subgroups: Option<SubgroupSize>,
    pub int64_atomics: Int64Atomics,
    pub shared_int64_atomics: bool,
    pub image_int64_atomics: bool,
    pub mesh_shader: bool,
    pub timestamps: Timestamps,
    /// Nanoseconds per timestamp tick.
    pub timestamp_period_ns: f32,
    pub async_compute: bool,
    pub shader_f16: bool,
    pub limits: Limits,
}

impl Capabilities {
    /// No optional features, WebGPU default limits.
    pub fn baseline(backend: BackendKind, adapter_name: &str) -> Self {
        Capabilities {
            backend,
            adapter_name: adapter_name.to_owned(),
            multi_draw_indirect: false,
            draw_indirect_count: false,
            indirect_first_instance: false,
            immediate_size: 0,
            bindless: false,
            subgroups: None,
            int64_atomics: Int64Atomics::None,
            shared_int64_atomics: false,
            image_int64_atomics: false,
            mesh_shader: false,
            timestamps: Timestamps::None,
            timestamp_period_ns: 1.0,
            async_compute: false,
            shader_f16: false,
            limits: Limits::WEBGPU_DEFAULT,
        }
    }
}

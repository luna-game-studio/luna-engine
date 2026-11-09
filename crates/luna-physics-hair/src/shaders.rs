//! The hair compute kernels: WGSL modules, their bind group layouts and pipelines.

use luna_rhi::{
    BindGroupLayoutEntry, BindGroupLayoutHandle, BindingKind, ComputePipelineDesc,
    ComputePipelineHandle, Device, RhiError, ShaderEntry, ShaderStages,
};

const COMMON: &str = include_str!("shaders/common.wgsl");
const STATIC_DATA: &str = include_str!("shaders/static_data.wgsl");
const GLOBAL_POSE: &str = include_str!("shaders/global_pose_fn.wgsl");
const INTEGRATE: &str = include_str!("shaders/integrate_fn.wgsl");
const UPDATE_VELOCITY: &str = include_str!("shaders/update_velocity_fn.wgsl");
const KERNELS: &str = include_str!("shaders/kernels.wgsl");

pub(crate) const PER_VERTEX_BATCH: u32 = 64;
pub(crate) const PER_GRID_CELL_BATCH: u32 = 32;
pub(crate) const PER_STRAND_BATCH: u32 = 32;
pub(crate) const PER_RENDER_VERTEX_BATCH: u32 = 128;

/// Every hair compute kernel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kernel {
    Teleport,
    ApplyDeltaTransform,
    SkinVertices,
    SkinRoots,
    ApplyGlobalPose,
    CalculateCollisionPlanes,
    GridClear,
    GridAccumulate,
    GridNormalize,
    Integrate,
    UpdateRoots,
    UpdateStrands,
    UpdateVelocity,
    UpdateVelocityIntegrate,
    CalculateRenderPositions,
}

use Kernel::*;

impl Kernel {
    pub const ALL: [Kernel; 15] = [
        Teleport,
        ApplyDeltaTransform,
        SkinVertices,
        SkinRoots,
        ApplyGlobalPose,
        CalculateCollisionPlanes,
        GridClear,
        GridAccumulate,
        GridNormalize,
        Integrate,
        UpdateRoots,
        UpdateStrands,
        UpdateVelocity,
        UpdateVelocityIntegrate,
        CalculateRenderPositions,
    ];

    fn name(self) -> &'static str {
        match self {
            Teleport => "teleport",
            ApplyDeltaTransform => "apply_delta_transform",
            SkinVertices => "skin_vertices",
            SkinRoots => "skin_roots",
            ApplyGlobalPose => "apply_global_pose",
            CalculateCollisionPlanes => "calculate_collision_planes",
            GridClear => "grid_clear",
            GridAccumulate => "grid_accumulate",
            GridNormalize => "grid_normalize",
            Integrate => "integrate",
            UpdateRoots => "update_roots",
            UpdateStrands => "update_strands",
            UpdateVelocity => "update_velocity",
            UpdateVelocityIntegrate => "update_velocity_integrate",
            CalculateRenderPositions => "calculate_render_positions",
        }
    }

    /// The shared snippets the kernel's section uses, after `COMMON`.
    fn snippets(self) -> &'static [&'static str] {
        match self {
            SkinVertices
            | CalculateCollisionPlanes
            | GridClear
            | GridNormalize
            | UpdateRoots
            | CalculateRenderPositions => &[],
            Teleport | ApplyDeltaTransform | SkinRoots | GridAccumulate | UpdateStrands => {
                &[STATIC_DATA]
            }
            ApplyGlobalPose => &[STATIC_DATA, GLOBAL_POSE],
            Integrate => &[STATIC_DATA, INTEGRATE],
            UpdateVelocity => &[STATIC_DATA, GLOBAL_POSE, UPDATE_VELOCITY],
            UpdateVelocityIntegrate => &[STATIC_DATA, GLOBAL_POSE, INTEGRATE, UPDATE_VELOCITY],
        }
    }

    /// Whether binding 1 is the per iteration uniform.
    pub(crate) fn uses_iteration(self) -> bool {
        matches!(self, UpdateRoots | UpdateVelocity | UpdateVelocityIntegrate)
    }

    /// Writability of the storage buffers after the uniforms, at bindings 1, 2, ... (2, 3, ...
    /// after the per iteration uniform).
    pub(crate) fn storage(self) -> &'static [bool] {
        const R: bool = false;
        const W: bool = true;
        match self {
            Teleport => &[R, W, W],
            ApplyDeltaTransform => &[R, R, W, W],
            SkinVertices => &[R, R, R, W],
            SkinRoots => &[R, R, R, R, W, W],
            ApplyGlobalPose => &[R, R, R, W],
            CalculateCollisionPlanes => &[R, R, R, R, W],
            GridClear | GridNormalize => &[W],
            GridAccumulate => &[R, R, R, W],
            Integrate => &[R, R, R, R, W, W],
            UpdateRoots => &[R, R, W, W],
            UpdateStrands => &[R, R, W],
            UpdateVelocity => &[R, R, R, R, R, R, W, W],
            UpdateVelocityIntegrate => &[R, R, R, R, R, R, W, W],
            CalculateRenderPositions => &[R, R, W],
        }
    }

    /// The WGSL module of the kernel.
    pub fn source(self) -> String {
        let marker = format!("//! kernel {}\n", self.name());
        let start = KERNELS.find(&marker).expect("kernel section") + marker.len();
        let end = KERNELS[start..]
            .find("//! kernel ")
            .map_or(KERNELS.len(), |e| start + e);
        let mut src = String::from(COMMON);
        for s in self.snippets() {
            src.push_str(s);
        }
        src.push_str(&KERNELS[start..end]);
        src
    }
}

/// The kernels compiled for one device; shared by every hair on it.
pub struct HairShaders {
    pub(crate) layouts: Vec<BindGroupLayoutHandle>,
    pub(crate) pipelines: Vec<ComputePipelineHandle>,
}

impl HairShaders {
    /// Compiles every kernel.
    pub fn new(device: &mut Device) -> Result<Self, RhiError> {
        let mut layouts = Vec::new();
        let mut pipelines = Vec::new();
        for kernel in Kernel::ALL {
            let entry = |binding, kind| BindGroupLayoutEntry {
                binding,
                visibility: ShaderStages::COMPUTE,
                kind,
                count: None,
            };
            let uniform = BindingKind::UniformBuffer {
                dynamic_offset: false,
            };
            let uniforms = 1 + kernel.uses_iteration() as u32;
            let mut entries: Vec<_> = (0..uniforms).map(|b| entry(b, uniform)).collect();
            for (i, &writable) in kernel.storage().iter().enumerate() {
                entries.push(entry(
                    uniforms + i as u32,
                    BindingKind::StorageBuffer {
                        read_only: !writable,
                        dynamic_offset: false,
                    },
                ));
            }
            let layout = device.create_bind_group_layout(&entries)?;
            let pipeline_layout = device.create_pipeline_layout(&[layout])?;
            let shader = device.create_shader(&kernel.source())?;
            let pipeline = device.create_compute_pipeline(&ComputePipelineDesc {
                layout: pipeline_layout,
                compute: ShaderEntry::new(shader, "main"),
            })?;
            layouts.push(layout);
            pipelines.push(pipeline);
        }
        Ok(Self { layouts, pipelines })
    }

    pub(crate) fn layout(&self, kernel: Kernel) -> BindGroupLayoutHandle {
        self.layouts[kernel as usize]
    }

    pub(crate) fn pipeline(&self, kernel: Kernel) -> ComputePipelineHandle {
        self.pipelines[kernel as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kernel_is_valid_wgsl_within_webgpu_binding_limits() {
        for kernel in Kernel::ALL {
            let module = naga::front::wgsl::parse_str(&kernel.source())
                .unwrap_or_else(|e| panic!("{kernel:?}: {}", e.emit_to_string(&kernel.source())));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{kernel:?}: {e:?}"));
            // WebGPU's default maxStorageBuffersPerShaderStage
            assert!(kernel.storage().len() <= 8, "{kernel:?}");
            // Every declared binding is in the layout, numbered without gaps as render passes
            // need
            let mut bindings: Vec<u32> = module
                .global_variables
                .iter()
                .filter_map(|(_, v)| v.binding.as_ref().map(|b| b.binding))
                .collect();
            bindings.sort();
            let count = 1 + kernel.uses_iteration() as u32 + kernel.storage().len() as u32;
            assert_eq!(bindings, (0..count).collect::<Vec<_>>(), "{kernel:?}");
        }
    }
}

//! Dynamic meshes: triangle meshes whose vertices change every frame (soft bodies, cloth),
//! uploaded from the CPU each frame and rasterized straight into the G-buffer after the material
//! resolve, so the lighting pass lights them like the rest of the scene. Both sides are lit.
//!
//! A [`DynamicMesh`] entity draws every frame until changed or despawned. Without dynamic meshes
//! the frame has no dynamic mesh pass.

use bytemuck::{Pod, Zeroable};
use luna_ecs::{Entity, Registry, component};
use luna_render_graph::{Access, BufferId, PassKind, RenderGraph, TextureId};
use luna_rhi::*;

use crate::bindless::{Binder, Layout};
use crate::debug_draw::words;
use crate::gpu::{GpuBuffer, Variants};
use crate::shaders;

/// Blob of a [`DynamicMesh`]: its vertices in world space, 24 bytes each (little-endian `f32`
/// position x, y, z, then normal x, y, z), as [`DynamicVertex`] lays them out.
pub const DYNAMIC_VERTICES_BLOB: &str = "luna-renderer::dynamic_vertices";
/// Blob of a [`DynamicMesh`]: little-endian `u32` indices into its vertices, three per triangle.
pub const DYNAMIC_INDICES_BLOB: &str = "luna-renderer::dynamic_indices";

/// One vertex of a dynamic mesh, in world space.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct DynamicVertex {
    pub position: [f32; 3],
    /// Need not be normalized; it is turned to the side the eye sees.
    pub normal: [f32; 3],
}

component! {
    /// A triangle mesh drawn every frame from the entity's [`DYNAMIC_VERTICES_BLOB`] and
    /// [`DYNAMIC_INDICES_BLOB`] with `Material` entity `material` (none: the default material;
    /// its textures are not sampled: dynamic meshes have no texture coordinates). A mesh with an
    /// index past its vertices, or a count that is not a multiple of three, is not drawn.
    pub struct DynamicMesh {
        pub material: Option<Entity>,
    }
}

/// Gives entity `e` the vertices and indices of a [`DynamicMesh`].
pub fn set_dynamic_mesh(
    registry: &mut Registry,
    e: Entity,
    vertices: &[DynamicVertex],
    indices: &[u32],
) {
    let (v, i) = (
        registry.register_blob(DYNAMIC_VERTICES_BLOB),
        registry.register_blob(DYNAMIC_INDICES_BLOB),
    );
    registry.set_blob(e, v, bytemuck::cast_slice::<_, u8>(vertices));
    registry.set_blob(e, i, bytemuck::cast_slice::<_, u8>(indices));
}

/// Every drawable mesh of `meshes` packed into one vertex and one index array (indices rebased
/// onto the packed vertices), with per mesh its first index, index count and material.
#[derive(Default)]
pub(crate) struct Packed {
    vertices: Vec<u8>,
    indices: Vec<u32>,
    draws: Vec<(u32, u32, Option<Entity>)>,
}

impl Packed {
    pub fn new(registry: &mut Registry, meshes: &[(Entity, DynamicMesh)]) -> Self {
        let (vb, ib) = (
            registry.register_blob(DYNAMIC_VERTICES_BLOB),
            registry.register_blob(DYNAMIC_INDICES_BLOB),
        );
        let mut p = Packed::default();
        for &(e, m) in meshes {
            let vertices = registry.blob(e, vb).unwrap_or_default();
            let n = (vertices.len() / size_of::<DynamicVertex>()) as u32;
            let indices = words(registry.blob(e, ib).unwrap_or_default());
            let drawable = !indices.is_empty()
                && indices.len().is_multiple_of(3)
                && indices.iter().all(|&i| i < n);
            if !drawable {
                continue;
            }
            let base = (p.vertices.len() / size_of::<DynamicVertex>()) as u32;
            let first = p.indices.len() as u32;
            p.draws.push((first, indices.len() as u32, m.material));
            p.vertices
                .extend_from_slice(&vertices[..n as usize * size_of::<DynamicVertex>()]);
            p.indices.extend(indices.iter().map(|i| base + i));
        }
        p
    }

    pub fn is_empty(&self) -> bool {
        self.draws.is_empty()
    }
}

/// The dynamic mesh pass's pipeline (made on the first frame with dynamic meshes) and the
/// buffers every mesh's vertices and indices are packed into each frame.
pub(crate) struct DynamicGpu {
    layout: Layout,
    pipeline: RenderPipelineHandle,
    vertices: GpuBuffer,
    indices: GpuBuffer,
}

/// What one frame's dynamic mesh pass draws: per mesh its first index, index count and material.
#[derive(Clone)]
pub(crate) struct DynamicFrame {
    layout: Layout,
    pipeline: RenderPipelineHandle,
    vertices: GpuBuffer,
    indices: GpuBuffer,
    draws: Vec<[u32; 3]>,
}

impl DynamicGpu {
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
            shaders::dynamic_meshes,
            ShaderStages::VERTEX | ShaderStages::FRAGMENT,
            &[UNIFORM, READ, READ, READ],
        )?;
        let target = |format| ColorTarget {
            format,
            blend: BlendMode::Replace,
        };
        let pipeline = device.create_render_pipeline(&RenderPipelineDesc {
            layout: pipeline_layout,
            vertex: ShaderEntry::new(module, "dynamic_vs"),
            vertex_buffers: vec![],
            fragment: Some(ShaderEntry::new(module, "dynamic_fs")),
            color_targets: vec![
                target(TextureFormat::Rgba8Unorm),
                target(TextureFormat::Rgba16Float),
                target(TextureFormat::Rgba16Float),
                target(TextureFormat::R32Uint),
            ],
            primitive: PrimitiveState {
                cull: CullMode::None,
                ..PrimitiveState::default()
            },
            depth: Some(DepthState {
                format: TextureFormat::Depth32Float,
                write: true,
                // Reverse-Z: nearer is greater.
                compare: CompareFn::GreaterEqual,
            }),
        })?;
        Ok(DynamicGpu {
            layout,
            pipeline,
            vertices: GpuBuffer::new(device, 0, BufferUsage::STORAGE)?,
            indices: GpuBuffer::new(device, 0, BufferUsage::STORAGE)?,
        })
    }

    /// Uploads the packed meshes; `material` gives a material entity's index.
    pub fn prepare(
        &mut self,
        device: &mut Device,
        packed: Packed,
        material: impl Fn(Option<Entity>) -> u32,
    ) -> Result<DynamicFrame> {
        let draws = packed.draws.iter();
        let draws = draws
            .map(|&(first, count, m)| [first, count, material(m)])
            .collect();
        self.vertices.write(device, &packed.vertices)?;
        self.indices
            .write(device, bytemuck::cast_slice(&packed.indices))?;
        Ok(DynamicFrame {
            layout: self.layout,
            pipeline: self.pipeline,
            vertices: self.vertices,
            indices: self.indices,
            draws,
        })
    }
}

impl DynamicFrame {
    /// Meshes and triangles.
    pub fn counts(&self) -> (u32, u32) {
        let triangles = self.draws.iter().map(|d| d[1] / 3).sum();
        (self.draws.len() as u32, triangles)
    }

    /// Adds the dynamic mesh pass: into the G-buffer and the visibility buffer, depth tested
    /// against and writing `depth`. One draw per mesh, whatever its size.
    #[allow(clippy::too_many_arguments)]
    pub fn add_pass(
        self,
        g: &mut RenderGraph<'static>,
        binder: &Binder,
        view: BufferId,
        materials: BufferId,
        gbuffer: [TextureId; 3],
        vis: TextureId,
        depth: TextureId,
    ) {
        const VS: ShaderStages = ShaderStages::VERTEX;
        const FS: ShaderStages = ShaderStages::FRAGMENT;
        let vertices = self.vertices.import(g, "dynamic_vertices");
        let indices = self.indices.import(g, "dynamic_indices");
        let mut pass = g
            .add_pass("dynamic_meshes", PassKind::Render)
            .buffer(view, Access::Uniform(VS | FS))
            .buffer(materials, Access::StorageRead(FS))
            .buffer(vertices, Access::StorageRead(VS))
            .buffer(indices, Access::StorageRead(VS));
        for t in gbuffer.into_iter().chain([vis]) {
            pass = pass.color_attachment(t, LoadOp::Load, StoreOp::Store);
        }
        let binder = binder.clone();
        pass.depth_attachment(depth, LoadOp::Load, StoreOp::Store, true)
            .record(move |ctx| {
                let res: Vec<_> = [view, materials, vertices, indices]
                    .iter()
                    .map(|&id| BindingResource::whole(ctx.buffer(id)))
                    .collect();
                ctx.push(Command::SetRenderPipeline(self.pipeline));
                binder.bind(ctx, self.layout, &res)?;
                for &[first, count, material] in &self.draws {
                    ctx.push(Command::Draw {
                        vertex_count: count,
                        instance_count: 1,
                        first_vertex: first,
                        // The shader reads the material from the instance index.
                        first_instance: material,
                    });
                }
                Ok(())
            });
    }
}

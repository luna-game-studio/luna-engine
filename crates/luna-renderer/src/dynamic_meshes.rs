//! Dynamic meshes: triangle meshes whose vertices change every frame (soft bodies, cloth),
//! uploaded from the CPU each frame and rasterized straight into the G-buffer after the material
//! resolve, so the lighting pass lights them like the rest of the scene. Both sides are lit.
//!
//! [`RenderDynamicMeshes`] is a World resource. Its meshes stay until their owner changes or
//! removes them. Without meshes the frame has no dynamic mesh pass.

use std::collections::BTreeMap;

use bytemuck::{Pod, Zeroable};
use luna_render_graph::{Access, BufferId, PassKind, RenderGraph, TextureId};
use luna_rhi::*;

use crate::bindless::{Binder, Layout};
use crate::gpu::{GpuBuffer, Variants};
use crate::shaders;

/// One vertex of a dynamic mesh, in world space.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct DynamicVertex {
    pub position: [f32; 3],
    /// Need not be normalized; it is turned to the side the eye sees.
    pub normal: [f32; 3],
}

/// A triangle mesh drawn with a `Material` entity (none: the default material; its textures are
/// not sampled: dynamic meshes have no texture coordinates).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DynamicMesh {
    pub vertices: Vec<DynamicVertex>,
    /// Three per triangle, into `vertices`. A mesh with an index past its vertices, or a count
    /// that is not a multiple of three, is not drawn.
    pub indices: Vec<u32>,
    pub material: Option<luna_ecs::Entity>,
}

/// The dynamic meshes every frame draws, by an id their owner picks (such as the bits of the
/// entity they belong to). World data.
#[derive(Default)]
pub struct RenderDynamicMeshes(pub BTreeMap<u64, DynamicMesh>);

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

    /// Packs every drawable mesh into the vertex and index buffers (indices rebased onto the
    /// packed vertices) and uploads them.
    pub fn prepare(
        &mut self,
        device: &mut Device,
        meshes: &RenderDynamicMeshes,
        material: impl Fn(Option<luna_ecs::Entity>) -> u32,
    ) -> Result<DynamicFrame> {
        let mut vertices: Vec<DynamicVertex> = vec![];
        let mut indices: Vec<u32> = vec![];
        let mut draws = vec![];
        for m in meshes.0.values().filter(|m| drawable(m)) {
            let base = vertices.len() as u32;
            draws.push([
                indices.len() as u32,
                m.indices.len() as u32,
                material(m.material),
            ]);
            vertices.extend_from_slice(&m.vertices);
            indices.extend(m.indices.iter().map(|i| base + i));
        }
        self.vertices
            .write(device, bytemuck::cast_slice(&vertices))?;
        self.indices.write(device, bytemuck::cast_slice(&indices))?;
        Ok(DynamicFrame {
            layout: self.layout,
            pipeline: self.pipeline,
            vertices: self.vertices,
            indices: self.indices,
            draws,
        })
    }
}

fn drawable(m: &DynamicMesh) -> bool {
    let n = m.vertices.len() as u32;
    !m.indices.is_empty() && m.indices.len().is_multiple_of(3) && m.indices.iter().all(|&i| i < n)
}

/// Whether any mesh would be drawn.
pub(crate) fn any_drawable(meshes: &RenderDynamicMeshes) -> bool {
    meshes.0.values().any(drawable)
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

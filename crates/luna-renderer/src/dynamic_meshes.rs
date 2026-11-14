//! Dynamic meshes: triangle meshes whose vertices change every frame (soft bodies, cloth),
//! uploaded from the CPU each frame and rasterized straight into the G-buffer after the material
//! resolve, so the lighting pass lights them like the rest of the scene. Both sides are lit.
//!
//! A [`DynamicMesh`] entity draws every frame until changed or despawned. Without dynamic meshes
//! the frame has no dynamic mesh pass.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use glam::{Vec3, Vec4};
use luna_ecs::{ChangeFeed, ChangeLogKey, Entity, Poll, Registry, component};
use luna_render_graph::{
    Access, BufferId, PassBuilder, PassContext, PassKind, RenderGraph, TextureId,
};
use luna_rhi::*;

use crate::bindless::{Binder, Layout};
use crate::debug_draw::words;
use crate::gpu::{GpuBuffer, Variants, caster_pipelines};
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
    /// index past its vertices, or a count that is not a multiple of three, is not drawn. It casts
    /// shadows from every light that casts one, and with motion vectors on it writes its own
    /// motion from the vertices it had the frame before (none on its first frame or when its
    /// vertex count changes).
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

/// One mesh of a [`Packed`] frame.
#[derive(Clone, Copy)]
struct PackedDraw {
    entity: Entity,
    first_index: u32,
    indices: u32,
    first_vertex: u32,
    vertices: u32,
    material: Option<Entity>,
}

/// Every drawable mesh of `meshes` packed into one vertex and one index array (indices rebased
/// onto the packed vertices), with per mesh where it lies in them and its material.
#[derive(Default)]
pub(crate) struct Packed {
    vertices: Vec<u8>,
    indices: Vec<u32>,
    draws: Vec<PackedDraw>,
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
            p.draws.push(PackedDraw {
                entity: e,
                first_index: p.indices.len() as u32,
                indices: indices.len() as u32,
                first_vertex: base,
                vertices: n,
                material: m.material,
            });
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

/// Follows the change logs of the dynamic meshes for the shadow maps they cast into: a map is
/// drawn again when a mesh it reaches was written, came or went.
#[derive(Default)]
pub(crate) struct DynamicMoves {
    logs: ChangeFeed,
    /// A sphere around each mesh's vertices as they were last written.
    bounds: HashMap<Entity, Vec4>,
}

impl DynamicMoves {
    /// Spheres around every mesh whose vertices or indices were written, or which came or went,
    /// since the last call: around where it was and where it is. `None` when the logs lost track,
    /// which says that anything may have moved.
    pub fn poll(&mut self, registry: &mut Registry) -> Option<Vec<Vec4>> {
        let (vb, ib) = (
            registry.register_blob(DYNAMIC_VERTICES_BLOB),
            registry.register_blob(DYNAMIC_INDICES_BLOB),
        );
        let id = registry.register::<DynamicMesh>();
        let keys = |_: &mut Registry| {
            vec![
                ChangeLogKey::Component(id),
                ChangeLogKey::Blob(vb),
                ChangeLogKey::Blob(ib),
            ]
        };
        let (changed, lost) = match self.logs.poll(registry, keys) {
            Poll::Changed(changed) => (changed, false),
            Poll::Nothing => return Some(vec![]),
            Poll::Missed => {
                let mut all: Vec<Entity> = self.bounds.keys().copied().collect();
                (registry.query::<(Entity, &DynamicMesh)>())
                    .for_each(registry, |(e, _)| all.push(e));
                (all, true)
            }
        };
        let mut spheres = vec![];
        for e in changed {
            spheres.extend(self.bounds.remove(&e));
            if registry.get::<DynamicMesh>(e).is_none() {
                continue;
            }
            let bytes = registry.blob(e, vb).unwrap_or_default();
            let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for v in bytes.as_chunks::<{ size_of::<DynamicVertex>() }>().0 {
                let v: DynamicVertex = bytemuck::pod_read_unaligned(v);
                let p = Vec3::from(v.position);
                (min, max) = (min.min(p), max.max(p));
            }
            if min.x <= max.x {
                let sphere = ((min + max) / 2.0).extend((max - min).length() / 2.0);
                spheres.push(sphere);
                self.bounds.insert(e, sphere);
            }
        }
        (!lost).then_some(spheres)
    }
}

/// What a draw's second word holds for a mesh the frame before did not draw as it is: the shader
/// then takes the mesh's vertices where they are now for where they were.
const NO_PREVIOUS: u32 = 0x8000_0000;

/// The dynamic mesh pass's pipelines (made on the first frame with dynamic meshes) and the
/// buffers every mesh's vertices and indices are packed into each frame.
pub(crate) struct DynamicGpu {
    layout: Layout,
    pipeline: RenderPipelineHandle,
    /// Draws the meshes again into the motion vectors, each with its own motion.
    motion: RenderPipelineHandle,
    /// Draws them depth-only into a shadow map, one pipeline per map; its layout binds the view,
    /// the vertices and the indices.
    shadow: (Layout, [RenderPipelineHandle; 5]),
    vertices: GpuBuffer,
    /// The vertices of the frame before. The two buffers swap each frame, so a frame's vertices
    /// are written over the frame before last's and nothing is copied.
    previous: GpuBuffer,
    indices: GpuBuffer,
    /// Two words per draw: its material and where its vertices lie in `previous`.
    draws: GpuBuffer,
    /// Where each mesh's vertices start in `previous` and how many it had.
    placed: HashMap<Entity, (u32, u32)>,
}

/// What one frame's dynamic mesh passes draw: per mesh its first index and index count.
#[derive(Clone)]
pub(crate) struct DynamicFrame {
    layout: Layout,
    pipeline: RenderPipelineHandle,
    motion: RenderPipelineHandle,
    shadow: (Layout, [RenderPipelineHandle; 5]),
    buffers: [GpuBuffer; 4],
    draws: Vec<[u32; 2]>,
}

/// A frame's dynamic mesh buffers in its graph: the vertices, the indices, the vertices of the
/// frame before and the draws.
pub(crate) type DynamicBuffers = [BufferId; 4];

impl DynamicGpu {
    pub fn new(device: &mut Device, variants: Variants) -> Result<Self> {
        const UNIFORM: BindingKind = BindingKind::UniformBuffer {
            dynamic_offset: false,
        };
        const READ: BindingKind = BindingKind::StorageBuffer {
            read_only: true,
            dynamic_offset: false,
        };
        let stages = ShaderStages::VERTEX | ShaderStages::FRAGMENT;
        let (module, layout, pipeline_layout) = variants.layouts(
            device,
            shaders::dynamic_meshes,
            stages,
            &[UNIFORM, READ, READ, READ, READ, READ],
        )?;
        let (shadow_module, shadow_layout, shadow_pipeline_layout) = variants.layouts(
            device,
            shaders::dynamic_meshes,
            stages,
            &[UNIFORM, READ, READ],
        )?;
        let shadow = caster_pipelines(
            device,
            shadow_pipeline_layout,
            shadow_module,
            "dynamic",
            Topology::TriangleList,
        )?;
        let target = |format| ColorTarget {
            format,
            blend: BlendMode::Replace,
        };
        let mut pipeline = |fragment, targets, write| {
            device.create_render_pipeline(&RenderPipelineDesc {
                layout: pipeline_layout,
                vertex: ShaderEntry::new(module, "dynamic_vs"),
                vertex_buffers: vec![],
                fragment: Some(ShaderEntry::new(module, fragment)),
                color_targets: targets,
                primitive: PrimitiveState {
                    cull: CullMode::None,
                    ..PrimitiveState::default()
                },
                depth: Some(DepthState {
                    format: TextureFormat::Depth32Float,
                    write,
                    // Reverse-Z: nearer is greater.
                    compare: CompareFn::GreaterEqual,
                }),
            })
        };
        let gbuffer = vec![
            target(TextureFormat::Rgba8Unorm),
            target(TextureFormat::Rgba16Float),
            target(TextureFormat::Rgba16Float),
            target(TextureFormat::R32Uint),
        ];
        let draw = pipeline("dynamic_fs", gbuffer, true)?;
        // Keeps the fragments at the depth the first draw left, so a mesh covers only its own.
        let motion = pipeline(
            "dynamic_motion_fs",
            vec![target(TextureFormat::Rg32Float)],
            false,
        )?;
        Ok(DynamicGpu {
            layout,
            pipeline: draw,
            motion,
            shadow: (shadow_layout, shadow),
            vertices: GpuBuffer::new(device, 0, BufferUsage::STORAGE)?,
            previous: GpuBuffer::new(device, 0, BufferUsage::STORAGE)?,
            indices: GpuBuffer::new(device, 0, BufferUsage::STORAGE)?,
            draws: GpuBuffer::new(device, 0, BufferUsage::STORAGE)?,
            placed: HashMap::new(),
        })
    }

    /// Uploads the packed meshes; `material` gives a material entity's index. A mesh drawn the
    /// frame before with as many vertices finds where they were in the buffer that frame wrote.
    pub fn prepare(
        &mut self,
        device: &mut Device,
        packed: Packed,
        material: impl Fn(Option<Entity>) -> u32,
    ) -> Result<DynamicFrame> {
        std::mem::swap(&mut self.vertices, &mut self.previous);
        let mut items = Vec::with_capacity(2 * packed.draws.len());
        let mut draws = Vec::with_capacity(packed.draws.len());
        let mut placed = HashMap::with_capacity(packed.draws.len());
        for d in &packed.draws {
            let back = match self.placed.get(&d.entity) {
                Some(&(first, n)) if n == d.vertices => {
                    (first as i32).wrapping_sub(d.first_vertex as i32) as u32
                }
                _ => NO_PREVIOUS,
            };
            items.extend([material(d.material), back]);
            draws.push([d.first_index, d.indices]);
            placed.insert(d.entity, (d.first_vertex, d.vertices));
        }
        self.placed = placed;
        self.vertices.write(device, &packed.vertices)?;
        self.indices
            .write(device, bytemuck::cast_slice(&packed.indices))?;
        self.draws.write(device, bytemuck::cast_slice(&items))?;
        Ok(DynamicFrame {
            layout: self.layout,
            pipeline: self.pipeline,
            motion: self.motion,
            shadow: self.shadow,
            buffers: [self.vertices, self.indices, self.previous, self.draws],
            draws,
        })
    }

    /// After a frame that drew no dynamic mesh: the next one finds none drawn the frame before.
    pub fn forget(&mut self) {
        self.placed.clear();
    }
}

impl DynamicFrame {
    /// Meshes and triangles.
    pub fn counts(&self) -> (u32, u32) {
        let triangles = self.draws.iter().map(|d| d[1] / 3).sum();
        (self.draws.len() as u32, triangles)
    }

    /// The frame's buffers in `g`, imported once for every pass that draws the meshes.
    pub fn import(&self, g: &mut RenderGraph<'static>) -> DynamicBuffers {
        let [vertices, indices, previous, draws] = self.buffers;
        [
            vertices.import(g, "dynamic_vertices"),
            indices.import(g, "dynamic_indices"),
            previous.import(g, "dynamic_previous"),
            draws.import(g, "dynamic_draws"),
        ]
    }

    /// Adds the dynamic mesh pass: into the G-buffer and the visibility buffer, depth tested
    /// against and writing `depth`. One draw per mesh, whatever its size.
    #[allow(clippy::too_many_arguments)]
    pub fn add_pass(
        &self,
        g: &mut RenderGraph<'static>,
        binder: &Binder,
        view: BufferId,
        materials: BufferId,
        buffers: DynamicBuffers,
        gbuffer: [TextureId; 3],
        vis: TextureId,
        depth: TextureId,
    ) {
        let mut pass = self.declare(g, "dynamic_meshes", view, materials, buffers);
        for t in gbuffer.into_iter().chain([vis]) {
            pass = pass.color_attachment(t, LoadOp::Load, StoreOp::Store);
        }
        let record = self.recorder(binder, self.pipeline, view, materials, buffers);
        pass.depth_attachment(depth, LoadOp::Load, StoreOp::Store, true)
            .record(record);
    }

    /// Adds the pass that writes each mesh's own motion into `velocity`, over the camera's motion
    /// the motion pass wrote for its pixels: the meshes again, kept where `depth` holds them.
    pub fn add_motion_pass(
        &self,
        g: &mut RenderGraph<'static>,
        binder: &Binder,
        (view, materials): (BufferId, BufferId),
        buffers: DynamicBuffers,
        velocity: TextureId,
        depth: TextureId,
    ) {
        let record = self.recorder(binder, self.motion, view, materials, buffers);
        self.declare(g, "dynamic_motion", view, materials, buffers)
            .color_attachment(velocity, LoadOp::Load, StoreOp::Store)
            .depth_attachment(depth, LoadOp::Load, StoreOp::Store, false)
            // Kept as the motion pass is, for a consumer that reads the map next frame.
            .side_effect()
            .record(record);
    }

    fn declare<'g>(
        &self,
        g: &'g mut RenderGraph<'static>,
        name: &'static str,
        view: BufferId,
        materials: BufferId,
        [vertices, indices, previous, draws]: DynamicBuffers,
    ) -> PassBuilder<'g, 'static> {
        const VS: ShaderStages = ShaderStages::VERTEX;
        const FS: ShaderStages = ShaderStages::FRAGMENT;
        g.add_pass(name, PassKind::Render)
            .buffer(view, Access::Uniform(VS | FS))
            .buffer(materials, Access::StorageRead(FS))
            .buffer(vertices, Access::StorageRead(VS))
            .buffer(indices, Access::StorageRead(VS))
            .buffer(previous, Access::StorageRead(VS))
            .buffer(draws, Access::StorageRead(VS))
    }

    /// What the meshes' shadow draws read, declared on a pass that draws into a shadow map.
    pub fn declare_shadow<'g>(
        pass: PassBuilder<'g, 'static>,
        [vertices, indices, ..]: DynamicBuffers,
    ) -> PassBuilder<'g, 'static> {
        pass.buffer(vertices, Access::StorageRead(ShaderStages::VERTEX))
            .buffer(indices, Access::StorageRead(ShaderStages::VERTEX))
    }

    /// Draws every mesh depth-only into shadow map `map` (a place of `shaders::CASTER_ENTRIES`),
    /// seen through the view block `view` that pass binds.
    pub fn record_shadow(
        &self,
        ctx: &mut PassContext,
        binder: &Binder,
        view: BufferId,
        [vertices, indices, ..]: DynamicBuffers,
        map: usize,
    ) -> Result<()> {
        let res: Vec<_> = [view, vertices, indices]
            .iter()
            .map(|&id| BindingResource::whole(ctx.buffer(id)))
            .collect();
        ctx.push(Command::SetRenderPipeline(self.shadow.1[map]));
        binder.bind(ctx, self.shadow.0, &res)?;
        for &[first, count] in &self.draws {
            ctx.push(Command::Draw {
                vertex_count: count,
                instance_count: 1,
                first_vertex: first,
                first_instance: 0,
            });
        }
        Ok(())
    }

    fn recorder(
        &self,
        binder: &Binder,
        pipeline: RenderPipelineHandle,
        view: BufferId,
        materials: BufferId,
        [vertices, indices, previous, draws]: DynamicBuffers,
    ) -> impl FnOnce(&mut PassContext) -> Result<()> + 'static {
        let (binder, layout, meshes) = (binder.clone(), self.layout, self.draws.clone());
        move |ctx| {
            let res: Vec<_> = [view, vertices, indices, materials, previous, draws]
                .iter()
                .map(|&id| BindingResource::whole(ctx.buffer(id)))
                .collect();
            ctx.push(Command::SetRenderPipeline(pipeline));
            binder.bind(ctx, layout, &res)?;
            for (i, &[first, count]) in meshes.iter().enumerate() {
                ctx.push(Command::Draw {
                    vertex_count: count,
                    instance_count: 1,
                    first_vertex: first,
                    // The shader reads the draw's material and motion from the instance index.
                    first_instance: i as u32,
                });
            }
            Ok(())
        }
    }
}

//! Strands (hair) drawn as camera-facing ribbons straight from GPU buffers other modules write
//! on the renderer's device, lit with the Kajiya-Kay hair model into the HDR image before
//! tonemapping and depth tested against the scene.
//!
//! [`RenderStrands`] is a World resource. Its draws stay until their owner changes or removes
//! them. Without draws the frame has no strand pass.

use std::collections::{BTreeMap, HashMap};

use glam::Mat4;
use luna_render_graph::{Access, BufferId, PassKind, RenderGraph, TextureId};
use luna_rhi::*;

use crate::bindless::{Binder, Layout};
use crate::gpu::{GpuBuffer, Variants};
use crate::shaders;

/// Strands whose vertex positions live in a GPU buffer on the renderer's device.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrandDraw {
    /// Packed `f32` xyz per vertex, local space, with `STORAGE` usage. Compute work submitted
    /// before the frame may write it (it is read in the state compute shaders leave it in).
    pub positions: BufferHandle,
    pub vertices: u32,
    /// One `u32` per segment, `STORAGE` usage: the first of the two consecutive vertices it
    /// joins.
    pub segments: BufferHandle,
    pub segment_count: u32,
    pub world_from_local: Mat4,
    /// Linear RGB.
    pub color: [f32; 3],
    /// Ribbon width in meters; ribbons are never drawn thinner than 1.5 pixels.
    pub width: f32,
}

/// The strands every frame draws, by an id their owner picks (such as the bits of the entity
/// they belong to). Owners remove their draws before freeing the buffers. World data.
#[derive(Default)]
pub struct RenderStrands(pub BTreeMap<u64, StrandDraw>);

/// The strand pass's pipeline (made on the first frame with strands) and its per-draw items.
pub(crate) struct StrandGpu {
    layout: Layout,
    pipeline: RenderPipelineHandle,
    items: GpuBuffer,
}

/// What one frame's strand pass draws.
#[derive(Clone)]
pub(crate) struct StrandFrame {
    layout: Layout,
    pipeline: RenderPipelineHandle,
    items: GpuBuffer,
    draws: Vec<StrandDraw>,
}

impl StrandGpu {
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
            shaders::strands,
            ShaderStages::VERTEX | ShaderStages::FRAGMENT,
            &[UNIFORM, READ, READ, READ, READ],
        )?;
        let pipeline = device.create_render_pipeline(&RenderPipelineDesc {
            layout: pipeline_layout,
            vertex: ShaderEntry::new(module, "strand_vs"),
            vertex_buffers: vec![],
            fragment: Some(ShaderEntry::new(module, "strand_fs")),
            color_targets: vec![ColorTarget {
                format: TextureFormat::Rgba16Float,
                blend: BlendMode::Replace,
            }],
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
        Ok(StrandGpu {
            layout,
            pipeline,
            items: GpuBuffer::new(device, 16, BufferUsage::STORAGE)?,
        })
    }

    /// Uploads each draw's transform, color and width (five `vec4f` per draw).
    pub fn prepare(&mut self, device: &mut Device, strands: &RenderStrands) -> Result<StrandFrame> {
        let draws: Vec<StrandDraw> = strands
            .0
            .values()
            .filter(|d| d.segment_count > 0)
            .copied()
            .collect();
        let mut items: Vec<[f32; 4]> = vec![];
        for d in &draws {
            items.extend(d.world_from_local.to_cols_array_2d());
            items.push([d.color[0], d.color[1], d.color[2], d.width]);
        }
        self.items.write(device, bytemuck::cast_slice(&items))?;
        Ok(StrandFrame {
            layout: self.layout,
            pipeline: self.pipeline,
            items: self.items,
            draws,
        })
    }
}

impl StrandFrame {
    /// Draws and segments.
    pub fn counts(&self) -> (u32, u32) {
        let segments = self.draws.iter().map(|d| d.segment_count).sum();
        (self.draws.len() as u32, segments)
    }

    /// Adds the strand pass: into `hdr`, depth tested against and writing `depth`. One draw per
    /// strand set, whatever its strand count.
    pub fn add_pass(
        self,
        g: &mut RenderGraph<'static>,
        binder: &Binder,
        view: BufferId,
        lights: BufferId,
        hdr: TextureId,
        depth: TextureId,
    ) {
        const VS: ShaderStages = ShaderStages::VERTEX;
        const FS: ShaderStages = ShaderStages::FRAGMENT;
        // Compute shaders write the strand buffers between frames and leave them there.
        let written = ResourceState::ShaderReadWrite(ShaderStages::COMPUTE);
        let items = self.items.import(g, "strand_items");
        let mut imported: HashMap<BufferHandle, BufferId> = HashMap::new();
        let mut import = |g: &mut RenderGraph<'static>, name: &str, handle: BufferHandle, size| {
            *imported.entry(handle).or_insert_with(|| {
                let desc = BufferDesc {
                    size,
                    usage: BufferUsage::STORAGE,
                };
                g.import_buffer(name, handle, desc, written, written)
            })
        };
        let buffers: Vec<(BufferId, BufferId)> = self
            .draws
            .iter()
            .map(|d| {
                (
                    import(
                        g,
                        "strand_positions",
                        d.positions,
                        12 * u64::from(d.vertices),
                    ),
                    import(
                        g,
                        "strand_segments",
                        d.segments,
                        4 * u64::from(d.segment_count),
                    ),
                )
            })
            .collect();
        let mut pass = g
            .add_pass("strands", PassKind::Render)
            .buffer(view, Access::Uniform(VS | FS))
            .buffer(lights, Access::StorageRead(FS))
            .buffer(items, Access::StorageRead(VS | FS));
        for &id in imported.values() {
            pass = pass.buffer(id, Access::StorageRead(VS));
        }
        let binder = binder.clone();
        pass.color_attachment(hdr, LoadOp::Load, StoreOp::Store)
            .depth_attachment(depth, LoadOp::Load, StoreOp::Store, true)
            .record(move |ctx| {
                ctx.push(Command::SetRenderPipeline(self.pipeline));
                for (i, (d, (positions, segments))) in self.draws.iter().zip(&buffers).enumerate() {
                    let ids = [view, lights, items, *positions, *segments];
                    let res: Vec<_> = ids
                        .iter()
                        .map(|&id| BindingResource::whole(ctx.buffer(id)))
                        .collect();
                    binder.bind(ctx, self.layout, &res)?;
                    ctx.push(Command::Draw {
                        vertex_count: 6 * d.segment_count,
                        instance_count: 1,
                        first_vertex: 0,
                        first_instance: i as u32,
                    });
                }
                Ok(())
            });
    }
}

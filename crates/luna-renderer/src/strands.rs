//! Strands (hair) drawn as camera-facing ribbons straight from GPU buffers, lit with the
//! Kajiya-Kay hair model into the HDR image before tonemapping and depth tested against the
//! scene.
//!
//! A [`StrandSet`] entity draws every frame until changed or despawned. Without strand sets the
//! frame has no strand pass.

use glam::Mat4;
use luna_ecs::{Entity, component};
use luna_render_graph::{
    Access, BufferId, PassBuilder, PassContext, PassKind, RenderGraph, TextureId,
};
use luna_rhi::*;

use crate::bindless::{Binder, Layout};
use crate::gpu::{GpuBuffer, Variants, caster_pipelines, sampled};
use crate::shaders;
use crate::slots::Imports;

component! {
    /// Strands drawn from two `GpuBuffer` entities with `STORAGE` usage: `positions` holds
    /// packed little-endian `f32` x, y, z per vertex in local space, `segments` one `u32` per
    /// segment, the first of the two consecutive vertices it joins (its size sets the segment
    /// count). `world_from_local` is column major; `color` linear RGB; `width` the ribbon width
    /// in meters (never drawn thinner than 1.5 pixels). Strands cast shadows from every light that
    /// casts one and are darkened by the shadows of the sun and of every spot and point light that
    /// holds atlas tiles.
    pub struct StrandSet {
        pub positions: Option<Entity>,
        pub segments: Option<Entity>,
        pub world_from_local: [f32; 16],
        pub color: [f32; 3],
        pub width: f32,
    }
}

impl Default for StrandSet {
    fn default() -> Self {
        StrandSet {
            positions: None,
            segments: None,
            world_from_local: Mat4::IDENTITY.to_cols_array(),
            color: [0.5; 3],
            width: 0.005,
        }
    }
}

/// A GPU buffer a strand set reads, with the state it rests in between frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StrandBuffer {
    pub handle: BufferHandle,
    pub size: u64,
    pub state: ResourceState,
}

/// A strand set with its buffers found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StrandDraw {
    pub positions: StrandBuffer,
    pub segments: StrandBuffer,
    pub set: StrandSet,
}

impl StrandDraw {
    fn segment_count(&self) -> u32 {
        (self.segments.size / 4) as u32
    }
}

/// The strand pass's pipeline (made on the first frame with strands), the pipelines that draw the
/// strands depth-only into the shadow maps, and the per-draw items.
pub(crate) struct StrandGpu {
    layout: Layout,
    pipeline: RenderPipelineHandle,
    /// One per shadow map, over a layout that binds the view, the items, the positions and the
    /// segments.
    shadow: (Layout, [RenderPipelineHandle; 5]),
    items: GpuBuffer,
}

/// What one frame's strand pass draws.
#[derive(Clone)]
pub(crate) struct StrandFrame {
    layout: Layout,
    pipeline: RenderPipelineHandle,
    shadow: (Layout, [RenderPipelineHandle; 5]),
    items: GpuBuffer,
    draws: Vec<StrandDraw>,
}

/// A frame's strand buffers in its graph: the items, then each draw's positions and segments.
#[derive(Clone)]
pub(crate) struct StrandBuffers {
    items: BufferId,
    draws: Vec<(BufferId, BufferId)>,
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
        const DEPTH: BindingKind = sampled(SampleType::Depth);
        let stages = ShaderStages::VERTEX | ShaderStages::FRAGMENT;
        let (module, layout, pipeline_layout) = variants.layouts(
            device,
            shaders::strands,
            stages,
            // The view, the items, the positions and segments, the lights, the light grid's two,
            // the prefiltered sky, the sun's four cascades and the local lights' atlas.
            &[
                UNIFORM,
                READ,
                READ,
                READ,
                READ,
                READ,
                READ,
                crate::gpu::SKY_KIND,
                DEPTH,
                DEPTH,
                DEPTH,
                DEPTH,
                DEPTH,
            ],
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
        let (shadow_module, shadow_layout, shadow_pipeline_layout) = variants.layouts(
            device,
            shaders::strands,
            stages,
            &[UNIFORM, READ, READ, READ],
        )?;
        let shadow = caster_pipelines(
            device,
            shadow_pipeline_layout,
            shadow_module,
            "strand",
            Topology::TriangleList,
        )?;
        Ok(StrandGpu {
            layout,
            pipeline,
            shadow: (shadow_layout, shadow),
            items: GpuBuffer::new(device, 16, BufferUsage::STORAGE)?,
        })
    }

    /// Uploads each draw's transform, color and width (five `vec4f` per draw).
    pub fn prepare(&mut self, device: &mut Device, draws: Vec<StrandDraw>) -> Result<StrandFrame> {
        let mut items: Vec<[f32; 4]> = vec![];
        for d in &draws {
            items.extend(Mat4::from_cols_array(&d.set.world_from_local).to_cols_array_2d());
            let [r, g, b] = d.set.color;
            items.push([r, g, b, d.set.width]);
        }
        self.items.write(device, bytemuck::cast_slice(&items))?;
        Ok(StrandFrame {
            layout: self.layout,
            pipeline: self.pipeline,
            shadow: self.shadow,
            items: self.items,
            draws,
        })
    }
}

impl StrandFrame {
    /// Draws and segments.
    pub fn counts(&self) -> (u32, u32) {
        let segments = self.draws.iter().map(StrandDraw::segment_count).sum();
        (self.draws.len() as u32, segments)
    }

    /// The frame's buffers in `g`: its items, and each draw's strand buffers, which come in and
    /// leave in the state they rest in, imported once per frame through `imports`.
    pub fn import(&self, g: &mut RenderGraph<'static>, imports: &mut Imports) -> StrandBuffers {
        let mut import = |g: &mut RenderGraph<'static>, name: &'static str, b: StrandBuffer| {
            let desc = BufferDesc {
                size: b.size,
                usage: BufferUsage::STORAGE,
            };
            imports.buffer(g, name, b.handle, desc, b.state)
        };
        let draws = (self.draws.iter())
            .map(|d| {
                (
                    import(g, "strand_positions", d.positions),
                    import(g, "strand_segments", d.segments),
                )
            })
            .collect();
        StrandBuffers {
            items: self.items.import(g, "strand_items"),
            draws,
        }
    }

    /// Adds the strand pass: into `hdr`, depth tested against and writing `depth`, lit by the
    /// prefiltered sky `sky` as every lit surface is and by `lights` through the view's light grid
    /// (each cluster's run, and the list), the sun blocked by the cascades `maps` and the local
    /// lights by their tiles of `atlas`. One draw per strand set, whatever its strand count.
    #[allow(clippy::too_many_arguments)]
    pub fn add_pass(
        &self,
        g: &mut RenderGraph<'static>,
        binder: &Binder,
        view: BufferId,
        (lights, (runs, list)): (BufferId, (BufferId, BufferId)),
        buffers: &StrandBuffers,
        hdr: TextureId,
        depth: TextureId,
        (sky, maps, atlas): (TextureId, [TextureId; 4], TextureId),
    ) {
        const VS: ShaderStages = ShaderStages::VERTEX;
        const FS: ShaderStages = ShaderStages::FRAGMENT;
        let items = buffers.items;
        let mut pass = g
            .add_pass("strands", PassKind::Render)
            .buffer(view, Access::Uniform(VS | FS))
            .buffer(lights, Access::StorageRead(FS))
            .buffer(runs, Access::StorageRead(FS))
            .buffer(list, Access::StorageRead(FS))
            .buffer(items, Access::StorageRead(VS | FS))
            .texture(sky, Access::Sampled(FS))
            .texture(atlas, Access::Sampled(FS));
        // A map stands in for the cascades past the last, so it may be listed more than once.
        let mut sampled = vec![];
        for map in maps {
            if !sampled.contains(&map) {
                sampled.push(map);
                pass = pass.texture(map, Access::Sampled(FS));
            }
        }
        let mut read = vec![];
        for &(positions, segments) in &buffers.draws {
            for id in [positions, segments] {
                if !read.contains(&id) {
                    read.push(id);
                    pass = pass.buffer(id, Access::StorageRead(VS));
                }
            }
        }
        let (binder, layout, pipeline) = (binder.clone(), self.layout, self.pipeline);
        let (draws, per_draw) = (self.draws.clone(), buffers.draws.clone());
        pass.color_attachment(hdr, LoadOp::Load, StoreOp::Store)
            .depth_attachment(depth, LoadOp::Load, StoreOp::Store, true)
            .record(move |ctx| {
                ctx.push(Command::SetRenderPipeline(pipeline));
                for (i, (d, (positions, segments))) in draws.iter().zip(&per_draw).enumerate() {
                    let ids = [view, items, *positions, *segments, lights, runs, list];
                    let mut res: Vec<_> = ids
                        .iter()
                        .map(|&id| BindingResource::whole(ctx.buffer(id)))
                        .collect();
                    res.push(BindingResource::TextureView(ctx.texture_view(
                        sky,
                        ViewDimension::D2Array,
                        TextureRange::ALL,
                    )?));
                    for t in maps.into_iter().chain([atlas]) {
                        res.push(BindingResource::TextureView(ctx.texture_view(
                            t,
                            ViewDimension::D2,
                            TextureRange::ALL,
                        )?));
                    }
                    binder.bind(ctx, layout, &res)?;
                    ctx.push(Command::Draw {
                        vertex_count: 6 * d.segment_count(),
                        instance_count: 1,
                        first_vertex: 0,
                        first_instance: i as u32,
                    });
                }
                Ok(())
            });
    }

    /// What the strands' shadow draws read, declared on a pass that draws into a shadow map.
    pub fn declare_shadow<'g>(
        pass: PassBuilder<'g, 'static>,
        buffers: &StrandBuffers,
    ) -> PassBuilder<'g, 'static> {
        let mut pass = pass.buffer(buffers.items, Access::StorageRead(ShaderStages::VERTEX));
        let mut read = vec![];
        for &(positions, segments) in &buffers.draws {
            for id in [positions, segments] {
                if !read.contains(&id) {
                    read.push(id);
                    pass = pass.buffer(id, Access::StorageRead(ShaderStages::VERTEX));
                }
            }
        }
        pass
    }

    /// Draws every strand set depth-only into shadow map `map` (a place of
    /// `shaders::CASTER_ENTRIES`), its ribbons turned to the light of the view block `view` the
    /// pass binds.
    pub fn record_shadow(
        &self,
        ctx: &mut PassContext,
        binder: &Binder,
        view: BufferId,
        buffers: &StrandBuffers,
        map: usize,
    ) -> Result<()> {
        ctx.push(Command::SetRenderPipeline(self.shadow.1[map]));
        for (i, (d, (positions, segments))) in self.draws.iter().zip(&buffers.draws).enumerate() {
            let res: Vec<_> = [view, buffers.items, *positions, *segments]
                .iter()
                .map(|&id| BindingResource::whole(ctx.buffer(id)))
                .collect();
            binder.bind(ctx, self.shadow.0, &res)?;
            ctx.push(Command::Draw {
                vertex_count: 6 * d.segment_count(),
                instance_count: 1,
                first_vertex: 0,
                first_instance: i as u32,
            });
        }
        Ok(())
    }
}

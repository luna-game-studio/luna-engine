//! Decals: boxes that paint a material onto the opaque surfaces inside them. A pass of their own
//! draws each box between the material resolve and the lighting, straight into the G-buffer, so a
//! decal costs the pixels its box covers and the lighting pass does not know decals exist.
//!
//! A G-buffer target's alpha holds data (metalness, roughness, the shading), so a blend cannot mix
//! it by the decal's own weight: each decal draws twice, first scaling what it writes by what the
//! surface keeps, then adding its own share.

use bytemuck::{Pod, Zeroable};
use luna_ecs::{Entity, Registry};
use luna_render_graph::{Access, BufferId, PassKind, RenderGraph, TextureId};
use luna_rhi::*;
use luna_scene::GlobalTransform;

use crate::Decal;
use crate::bindless::{Binder, Layout};
use crate::gpu::{READ, Variants, sampled};
use crate::shaders;

/// A decal as the decal pass reads it.
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct DecalGpu {
    /// A world point mapped into the box's own space, where the box is the unit cube.
    pub local_from_world: [f32; 16],
    /// The unit cube placed in the world: the box the pass draws.
    pub world_from_local: [f32; 16],
    /// xyz the box's +Z in world space, w how far a surface may face away from it.
    pub axis: [f32; 4],
    /// x the share of the box's depth that fades out towards each end, then unused.
    pub fade: [f32; 4],
    /// x the material's row, y the channels the decal writes, then unused.
    pub material: [u32; 4],
}

impl DecalGpu {
    /// The box a decal's pose places, with its scale as the half extents, painting the material
    /// in row `material`.
    pub fn of(pose: &GlobalTransform, decal: &Decal, material: u32) -> Self {
        let (scale, rotation, translation) = pose.to_scale_rotation_translation();
        let half = scale.abs().max(glam::Vec3::splat(1e-4));
        let world_from_local =
            glam::Mat4::from_scale_rotation_translation(half, rotation, translation);
        let axis = (rotation * glam::Vec3::Z).normalize_or(glam::Vec3::Z);
        DecalGpu {
            local_from_world: world_from_local.inverse().to_cols_array(),
            world_from_local: world_from_local.to_cols_array(),
            axis: [
                axis.x,
                axis.y,
                axis.z,
                decal.normal_threshold.clamp(-1.0, 1.0),
            ],
            fade: [decal.fade.clamp(0.0, 1.0), 0.0, 0.0, 0.0],
            material: [material, decal.channels, 0, 0],
        }
    }
}

/// Every decal with the pose that places it, in the order they land: by `order`, then by entity,
/// so removing one never reorders the rest.
pub(crate) fn decals_of(registry: &mut Registry) -> Vec<(Entity, GlobalTransform, Decal)> {
    let mut found = vec![];
    registry
        .query::<(Entity, &GlobalTransform, &Decal)>()
        .for_each(registry, |(e, pose, decal)| found.push((e, *pose, *decal)));
    found.sort_by_key(|(e, _, d)| (d.order, e.index()));
    found
}

/// The decal pass's pipelines, made on the first frame with decals: `keep` multiplies what each
/// decal writes by the share the surface keeps, `add` adds the decal's own.
pub(crate) struct DecalPass {
    layout: Layout,
    keep: RenderPipelineHandle,
    add: RenderPipelineHandle,
}

/// What the decal pass reads: the view, the decals, the depth and the visibility buffer, and
/// the visible clusters, clusters, instances and materials a pixel's surface is found through.
pub(crate) struct DecalInputs {
    pub view: BufferId,
    pub decals: BufferId,
    pub depth: TextureId,
    pub vis: TextureId,
    pub visible: BufferId,
    pub clusters: BufferId,
    pub instances: BufferId,
    pub materials: BufferId,
    /// The portable path's material array and sampler; the bindless path reads its own.
    pub material_fetch: Option<(TextureViewHandle, SamplerHandle)>,
}

impl DecalPass {
    pub fn new(device: &mut Device, variants: Variants) -> Result<Self> {
        let kinds = [
            BindingKind::UniformBuffer {
                dynamic_offset: false,
            },
            READ,
            sampled(SampleType::Depth),
            sampled(SampleType::Uint),
            READ,
            READ,
            READ,
            READ,
            BindingKind::SampledTexture {
                sample_type: SampleType::Float,
                dimension: ViewDimension::D2Array,
            },
            BindingKind::Sampler(SamplerKind::Filtering),
        ];
        let stages = ShaderStages::VERTEX | ShaderStages::FRAGMENT;
        let (module, layout, pipeline_layout) =
            variants.layouts(device, shaders::decals, stages, &kinds)?;
        let mut pipeline = |fragment, blend| {
            let target = |format| ColorTarget { format, blend };
            device.create_render_pipeline(&RenderPipelineDesc {
                layout: pipeline_layout,
                vertex: ShaderEntry::new(module, "decal_vs"),
                vertex_buffers: vec![],
                fragment: Some(ShaderEntry::new(module, fragment)),
                color_targets: vec![
                    target(TextureFormat::Rgba8Unorm),
                    target(TextureFormat::Rgba16Float),
                    target(TextureFormat::Rgba16Float),
                ],
                // The far faces, so a box the eye stands in is drawn too, and each pixel once.
                primitive: PrimitiveState {
                    cull: CullMode::Front,
                    ..PrimitiveState::default()
                },
                depth: None,
            })
        };
        Ok(DecalPass {
            layout,
            keep: pipeline("decal_keep_fs", BlendMode::Multiply)?,
            add: pipeline("decal_add_fs", BlendMode::Additive)?,
        })
    }

    /// Adds the pass that paints `count` decals into the G-buffer `gbuffer` (albedo and
    /// metalness, normal and roughness, emission): two draws per decal, whatever it covers.
    // shortcut: every pixel under a box's far faces runs the fragment stage, also where the surface
    // lies far in front of the box; test against the depth with a read-only depth attachment when
    // scenes with large boxes show the cost.
    pub fn add_pass(
        &self,
        g: &mut RenderGraph<'static>,
        binder: &Binder,
        inputs: DecalInputs,
        gbuffer: [TextureId; 3],
        count: u32,
    ) {
        const VS: ShaderStages = ShaderStages::VERTEX;
        const FS: ShaderStages = ShaderStages::FRAGMENT;
        let DecalInputs {
            view,
            decals,
            depth,
            vis,
            visible,
            clusters,
            instances,
            materials,
            material_fetch,
        } = inputs;
        let mut pass = g
            .add_pass("decals", PassKind::Render)
            .buffer(view, Access::Uniform(VS | FS))
            .buffer(decals, Access::StorageRead(VS | FS))
            .texture(depth, Access::Sampled(FS))
            .texture(vis, Access::Sampled(FS))
            .buffer(visible, Access::StorageRead(FS))
            .buffer(clusters, Access::StorageRead(FS))
            .buffer(instances, Access::StorageRead(FS))
            .buffer(materials, Access::StorageRead(FS));
        for t in gbuffer {
            pass = pass.color_attachment(t, LoadOp::Load, StoreOp::Store);
        }
        let (binder, layout, keep, add) = (binder.clone(), self.layout, self.keep, self.add);
        pass.record(move |ctx| {
            let mut res = vec![
                BindingResource::whole(ctx.buffer(view)),
                BindingResource::whole(ctx.buffer(decals)),
            ];
            for t in [depth, vis] {
                let v = ctx.texture_view(t, ViewDimension::D2, TextureRange::ALL)?;
                res.push(BindingResource::TextureView(v));
            }
            for b in [visible, clusters, instances, materials] {
                res.push(BindingResource::whole(ctx.buffer(b)));
            }
            if let Some((view, sampler)) = material_fetch {
                res.push(BindingResource::TextureView(view));
                res.push(BindingResource::Sampler(sampler));
            }
            ctx.push(Command::SetRenderPipeline(keep));
            binder.bind(ctx, layout, &res)?;
            for i in 0..count {
                let draw = Command::Draw {
                    vertex_count: 36,
                    instance_count: 1,
                    first_vertex: 0,
                    // The shader reads the decal from the instance index.
                    first_instance: i,
                };
                if i > 0 {
                    ctx.push(Command::SetRenderPipeline(keep));
                }
                ctx.push(draw.clone());
                ctx.push(Command::SetRenderPipeline(add));
                ctx.push(draw);
            }
            Ok(())
        });
    }
}

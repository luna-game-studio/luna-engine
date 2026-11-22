//! GPU state of the renderer: pipelines, the global geometry pools, per-frame buffers, and the
//! render graph of one frame.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use bytemuck::{Pod, Zeroable};
use glam::{Affine3A, Mat4, Vec2, Vec3, Vec4};
use luna_ecs::{ChangeFeed, ChangeLogKey, Entity, Poll, QueryState, Registry, Symbol};
use luna_platform::log;
use luna_platform_module::NativeWindow;
use luna_render_graph::{
    Access, BufferId, Name, PassBuilder, PassContext, PassKind, RenderGraph, TextureId,
    TransientPool,
};
use luna_resource::{EvictReason, ResourceKey, ResourceRef, VramCache};
use luna_rhi::*;
use luna_vgeo::{VgBvhNode, VgCluster, VgGroup, VgMesh};

use crate::assets::{EntitySlots, RangeAlloc};
use crate::bindless::{Binder, Bindless, Layout};
use crate::debug_draw::{DebugDraw, DebugFrame, DebugGpu, LineSet};
use crate::decals::{DecalGpu, DecalInputs, DecalPass, decals_of};
use crate::dynamic_meshes::{
    DYNAMIC_MESH, DynamicBuffers, DynamicFrame, DynamicGpu, DynamicMesh, DynamicMoves, Packed,
};
use crate::instances::Instances;
use crate::lod::{LodProjection, frustum_planes, perspective};
use crate::post_fx::PostFxVolumes;
use crate::probes::{Captures, Face, PROBE_SLOTS};
use crate::shaders::{self, Shader, Variant};
use crate::slots::{FrameTarget, Imports, Slot, SlotFrame, Slots, Targets};
use crate::strands::{StrandBuffer, StrandBuffers, StrandDraw, StrandFrame, StrandGpu, StrandSet};
use crate::textures::{
    mip_chain, mip_chain_len, mip_count, ready_for_sampling, resize, write_levels,
};
use crate::ui::{SlotTexture, UiFrame, UiGpu, UiImports, UiUploadStats, draw_lists};
use crate::views::{LightGpu, NO_LAYER, ProbeGpu, SceneLights, crowded};
use crate::{
    Camera, DebugView, Fog, GpuTexture, Image, MESH_BLOB, Material, MaterialSlots, Mesh,
    MeshInstance, PIXELS_BLOB, PostFx, Probe, RENDERER, RenderSettings, RendererConfig, Texture,
};
use luna_scene::GlobalTransform;

const MAX_GROUPS_PER_DIM: u32 = 65535;
const ALL_STAGES: ShaderStages = ShaderStages::all();
const CS: ShaderStages = ShaderStages::COMPUTE;
const VS: ShaderStages = ShaderStages::VERTEX;
const FS: ShaderStages = ShaderStages::FRAGMENT;
/// The state imported buffers rest in between frames.
const REST: ResourceState = ResourceState::ShaderRead(ALL_STAGES);
/// The frame output holds sRGB-encoded values (tonemap encodes in its shader), so passes over it
/// blend in encoded space.
pub(crate) const OUTPUT_FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;
/// Edge of each layer of the portable path's material texture array; textures are resized to it.
const LAYER_SIZE: u32 = 1024;
/// How many bytes of evicted textures one frame uploads again when they are drawn; the rest
/// wait for the frames after it. Three 1024 x 1024 textures with their mips fit.
const RELOAD_BYTES: u64 = 16 << 20;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
struct ViewGpu {
    clip_from_world: [f32; 16],
    world_from_clip: [f32; 16],
    prev_clip_from_world: [f32; 16],
    planes: [[f32; 4]; 5],
    eye: [f32; 4],
    viewport: [f32; 4],
    /// The sky's zenith colour, then how much of it the atmosphere scatters.
    sky: [f32; 4],
    counts: [u32; 4],
    budgets: [u32; 4],
    extra: [u32; 4],
    scene_shadow_from_world: [f32; 16],
    scene_shadow: [f32; 4],
    scene_shadow_far_from_world: [f32; 16],
    scene_shadow_far: [f32; 4],
    scene_shadow_c2_from_world: [f32; 16],
    scene_shadow_c2: [f32; 4],
    scene_shadow_c3_from_world: [f32; 16],
    scene_shadow_c3: [f32; 4],
    scene_shadow_split: [f32; 4],
    output: [f32; 4],
    /// This frame's sub-pixel jitter in NDC, then how much it moved since the last frame.
    jitter: [f32; 4],
    /// The sun: xyz the way it travels, w 1 when there is one.
    sun_direction: [f32; 4],
    /// That light's colour, with its illuminance already folded in, then the share of its shadow
    /// distance over which its shadow fades out.
    sun_colour: [f32; 4],
    /// The sky's horizon colour, then unused.
    horizon: [f32; 4],
    /// In the view block of a shadow atlas tile, the light's range in metres, which the tile's
    /// depth is a share of; 0 in every other view block.
    tile_reach: f32,
    pad: u32,
    /// How many probes the frame has.
    probe_count: u32,
    /// The angular radius of the sun's disc in radians, 0 for none.
    sun_disc: f32,
    /// What a material image's gradients are multiplied by, then unused.
    texture_scale: [f32; 4],
    /// The cloud layer: its coverage (0 none), its scale, how far it has drifted, unused.
    clouds: [f32; 4],
    /// The scene's fog: density, the height it is anchored at, height falloff, maximum opacity.
    fog: [f32; 4],
    /// The fog's colour, then unused.
    fog_colour: [f32; 4],
    /// Where along the ray the fog starts and ends (0 for no end), then unused.
    fog_reach: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MeshGpu {
    bounds: [f32; 4],
    node_offset: u32,
    level_count: u32,
    pad: [u32; 2],
    position_min: [f32; 4],
    position_extent: [f32; 4],
    /// Texture coordinates: min, then extent.
    uv: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
struct MaterialGpu {
    base_color: [f32; 4],
    emissive: [f32; 3],
    metallic: f32,
    roughness: f32,
    base_color_tex: u32,
    normal_tex: u32,
    metal_rough_tex: u32,
    /// The shading (0 lit, 1 unlit, 2 transmitting) in bits 0-1, the blend (0 opaque, 1 cutout,
    /// 2 blend, 3 add) in bits 2-3, a cutout's cutoff in 255ths in the second byte.
    modes: u32,
    /// The index of refraction minus one: how far the surface bends the opaque scene behind it;
    /// the shader's struct pads to 64 bytes.
    distortion: f32,
    /// The baked light the surface carries, `NO_TEXTURE` for none.
    lightmap_tex: u32,
    /// An image multiplied into the emission, `NO_TEXTURE` for none.
    emissive_tex: u32,
}

/// What the cull pass counted, read back from the GPU.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuCounters {
    /// Clusters that passed every test, the blended ones among them.
    pub visible_clusters: u32,
    /// Triangles the visibility and shadow passes draw: those of the opaque clusters and the
    /// cutouts. A blended cluster's are drawn by the forward pass alone and are not counted.
    pub visible_triangles: u32,
    pub dropped_clusters: u32,
    pub dropped_triangles: u32,
    /// Clusters in the LOD cut and the frustum that the HZB showed to be hidden.
    pub occluded_clusters: u32,
    /// BVH nodes whose subtree the HZB showed to be hidden.
    pub occluded_nodes: u32,
    /// Instances in the frustum that the HZB showed to be hidden.
    pub occluded_instances: u32,
    /// Clusters the BVH traversal handed to the cluster test.
    pub tested_clusters: u32,
    /// Instances in the frustum and not hidden: their BVHs were traversed.
    pub visible_instances: u32,
    /// Clusters in the LOD cut and the frustum whose normal cone faces away from the eye.
    pub backfacing_clusters: u32,
    /// Transparent triangles not drawn because their depth slice was full.
    pub dropped_transparent_triangles: u32,
    /// Visible clusters whose material is blended: what the transparent gather runs over.
    pub blended_clusters: u32,
}

/// A material texture field that names no texture.
const NO_TEXTURE: u32 = u32::MAX;

/// The geometry pools a mesh is spread over, in the order of [`MeshInfo::ranges`]; `node_bounds`
/// shares the node ranges.
const POOLS: usize = 5;
const CLUSTERS: usize = 0;
const GROUPS: usize = 1;
const NODES: usize = 2;
const VERTICES: usize = 3;
/// In 4-byte words.
const TRIANGLES: usize = 4;
/// Bytes per element of each pool; a node also takes 16 bytes of `node_bounds`.
const POOL_ELEMENT: [u64; POOLS] = [
    size_of::<VgCluster>() as u64,
    size_of::<VgGroup>() as u64,
    size_of::<VgBvhNode>() as u64 + 16,
    size_of::<luna_vgeo::VgVertex>() as u64,
    4,
];

/// Where a mesh sits in the global pools; all zero for a free mesh slot.
#[derive(Clone, Copy, Default)]
struct MeshInfo {
    cluster_count: u32,
    node_count: u32,
    /// Its tallest BVH tree.
    depth: u32,
    /// The mesh-space sphere around it, as its `MeshGpu` holds it.
    bounds: [f32; 4],
    /// First element and element count in each pool.
    ranges: [(u32, u32); POOLS],
}

/// A buffer the renderer keeps across frames.
#[derive(Clone, Copy)]
pub(crate) struct GpuBuffer {
    handle: BufferHandle,
    desc: BufferDesc,
}

/// Smallest buffer size: a storage binding must hold at least one element of the array the
/// shader declares, also while its pool is empty. The post-process block is the biggest struct any
/// shader binds whole, so this follows it.
pub(crate) const MIN_BUFFER_SIZE: u64 = 288;

impl GpuBuffer {
    pub fn new(device: &mut Device, size: u64, usage: BufferUsage) -> Result<Self> {
        let desc = BufferDesc {
            size: size.max(MIN_BUFFER_SIZE),
            usage: usage | BufferUsage::COPY_DST,
        };
        Ok(GpuBuffer {
            handle: device.create_buffer(&desc)?,
            desc,
        })
    }

    /// Writes `data` from offset 0, replacing the buffer with a larger one when it does not fit.
    pub fn write(&mut self, device: &mut Device, data: &[u8]) -> Result<()> {
        if data.len() as u64 > self.desc.size {
            device.destroy(self.handle)?;
            *self = GpuBuffer::new(
                device,
                (data.len() as u64).next_power_of_two(),
                self.desc.usage,
            )?;
        }
        if !data.is_empty() {
            device.write_buffer(self.handle, 0, data)?;
        }
        Ok(())
    }

    /// Writes `data` at byte `offset`, which with `data` must fit in the buffer.
    pub fn write_at(&mut self, device: &mut Device, offset: u64, data: &[u8]) -> Result<()> {
        debug_assert!(offset + data.len() as u64 <= self.desc.size);
        if !data.is_empty() {
            device.write_buffer(self.handle, offset, data)?;
        }
        Ok(())
    }

    /// Makes room for `size` bytes, keeping the contents: a larger buffer is filled by a copy on
    /// the GPU (the usage must include `COPY_SRC`).
    pub fn reserve(&mut self, device: &mut Device, size: u64) -> Result<()> {
        if size <= self.desc.size {
            return Ok(());
        }
        let old = *self;
        *self = GpuBuffer::new(device, size.next_power_of_two(), old.desc.usage)?;
        let barrier = |buffer, before, after| BufferBarrier {
            buffer,
            before,
            after,
        };
        device.submit(&CommandList {
            commands: vec![
                Command::Barrier {
                    buffers: vec![
                        barrier(old.handle, REST, ResourceState::CopySrc),
                        barrier(self.handle, REST, ResourceState::CopyDst),
                    ],
                    textures: vec![],
                },
                Command::CopyBufferToBuffer {
                    src: old.handle,
                    src_offset: 0,
                    dst: self.handle,
                    dst_offset: 0,
                    size: old.desc.size,
                },
                Command::Barrier {
                    buffers: vec![barrier(self.handle, ResourceState::CopyDst, REST)],
                    textures: vec![],
                },
            ],
        })?;
        device.destroy(old.handle)
    }

    pub fn size(&self) -> u64 {
        self.desc.size
    }

    pub fn destroy(self, device: &mut Device) -> Result<()> {
        device.destroy(self.handle)
    }

    pub fn import(&self, graph: &mut RenderGraph, name: &'static str) -> BufferId {
        graph.import_buffer(name, self.handle, self.desc, REST, REST)
    }
}

struct Buffers {
    clusters: GpuBuffer,
    groups: GpuBuffer,
    nodes: GpuBuffer,
    node_bounds: GpuBuffer,
    vertices: GpuBuffer,
    triangles: GpuBuffer,
    meshes: GpuBuffer,
    instances: GpuBuffer,
    lights: GpuBuffer,
    decals: GpuBuffer,
    probes: GpuBuffer,
    materials: GpuBuffer,
}

/// What one camera renders with, kept across frames: its view uniform, cull counters and
/// indirect arguments, and its depth pyramid.
struct ViewState {
    view: GpuBuffer,
    counters: GpuBuffer,
    args: GpuBuffer,
    hzb: Option<Hzb>,
    /// Where each cluster's lights start in the list and how many there are, and the list, for
    /// this view.
    light_runs: GpuBuffer,
    light_indices: GpuBuffer,
    /// What the grid holds: the light block it was built from and the projection it used.
    light_grid_key: Option<(usize, u64, [u32; 2])>,
    /// (cluster, light) pairs the grid holds, what walking every light would cost, and what the
    /// same grid would give with one depth slice -- the last is how the slices are measured.
    light_entries: (u32, u32, u32, u32),
    /// Clusters the list had no room for, which walk every light.
    light_overflow: u32,
    /// Whether this frame built the grid and wrote it, for `render.stats`: 1 or 0.
    light_grid_writes: u32,
    /// The four cascade maps, kept across frames.
    shadows: Option<ShadowMaps>,
    /// Whether this frame has to draw into them: false when nothing that feeds them changed.
    redraw_shadows: bool,
    /// What they were last drawn from: the view block's cascade lanes and the level of detail
    /// the casters were cut at (every other field zero), the maps' side and their number.
    shadows_from: Option<(ViewGpu, u32, usize)>,
    /// The sun's cull chain, which lists what the cascades draw: its view block, counters and
    /// indirect arguments, laid out as the camera's are.
    sun_view: GpuBuffer,
    sun_counters: GpuBuffer,
    sun_args: GpuBuffer,
    /// What `sun_view` holds; it is written only when it changes.
    sun_written: Option<ViewGpu>,
    /// Whether any earlier frame has drawn into them.
    shadows_drawn: bool,
    /// Cascade passes this frame records, for `render.stats`.
    shadow_passes: u32,
    /// What `shadows_drawn` said before this frame decided to draw, which is what the graph build
    /// needs: the barrier starts from nothing only on the first frame that writes.
    shadows_drawn_before: bool,
    /// Views of the HZB: all mips, then each mip.
    hzb_views: Vec<TextureViewHandle>,
    /// What the HZB was rendered with: the last frame's camera and view.
    camera: Option<Entity>,
    /// The last frame's projection, which motion is measured against whether or not that frame
    /// left an HZB worth testing; none before the first frame.
    prev_clip_from_world: Option<Mat4>,
    /// What `view` holds; it is written only when it changes.
    written: Option<ViewGpu>,
    /// Width and height of the output that displays the view, before render scaling.
    output_size: (u32, u32),
    pick_buffer: Option<GpuBuffer>,
    picks: Vec<(Entity, [u32; 2])>,
    /// Eye adaptation's state for this view, which only the GPU reads and writes: the adapted
    /// exposure in EV, as the bits of a float; 1 once a frame has been measured; and two words the
    /// frame's log luminance is summed into, empty between frames.
    exposure: GpuBuffer,
    /// This view's post-process block, written only when it changes.
    fx: GpuBuffer,
    fx_written: Option<PostFxGpu>,
    /// The bloom chain, and views of it: the downsample chain, the upsample chain, then each
    /// mip of each chain.
    bloom: Option<Bloom>,
    bloom_views: Vec<TextureViewHandle>,
    /// Whether this frame's view fits a shadow map around its frustum.
    shadow: bool,
    /// Whether a local light holds a tile of the shadow atlas this frame.
    tiles: bool,
    /// The resolved history of temporal anti-aliasing, and the frame it is on.
    taa: Option<Taa>,
    /// The last frame's reflections, which the temporal resolve blends with this one's.
    reflections: Option<Reflections>,
    /// How many frames this view has drawn: the sampling effects seed their noise with it.
    frame: u32,
}

/// Two resolved images that take turns: this frame reads one and writes the other, so a resolve
/// never reads what it is writing.
struct Taa {
    images: [(TextureHandle, TextureViewHandle); 2],
    size: (u32, u32),
    /// Which of the two the last frame wrote, and therefore what this one reads.
    front: usize,
    /// Set while the front image holds a frame this one may blend with.
    valid: bool,
    /// Index into the jitter sequence.
    frame: u32,
}

/// The two images a view keeps of its last reflections: the resolve reads one and writes the other,
/// so it never reads what it writes.
struct Reflections {
    images: [(TextureHandle, TextureViewHandle); 2],
    size: (u32, u32),
    /// Which of the two the last frame wrote, and therefore what this one reads.
    front: usize,
    /// Set while the front image holds reflections this frame may blend with.
    valid: bool,
}

impl Reflections {
    fn read(&self) -> usize {
        self.front
    }

    fn write(&self) -> usize {
        self.front ^ 1
    }

    fn destroy(self, device: &mut Device) -> Result<()> {
        for (colour, view) in self.images {
            device.destroy(view)?;
            device.destroy(colour)?;
        }
        Ok(())
    }
}

impl Taa {
    fn destroy(self, device: &mut Device) -> Result<()> {
        for (colour, view) in self.images {
            device.destroy(view)?;
            device.destroy(colour)?;
        }
        Ok(())
    }

    fn read(&self) -> usize {
        self.front
    }

    fn write(&self) -> usize {
        1 - self.front
    }
}

impl ViewState {
    fn new(device: &mut Device) -> Result<Self> {
        let storage = BufferUsage::STORAGE | BufferUsage::COPY_SRC;
        // Read back before any frame has run the sun's chain: nothing listed yet.
        let mut sun_counters = GpuBuffer::new(device, 128, storage)?;
        sun_counters.write(device, &[0; 128])?;
        // Not adapted yet: the first measurement is where the adaptation starts.
        let mut exposure = GpuBuffer::new(device, 16, storage)?;
        exposure.write(device, &[0; 16])?;
        Ok(ViewState {
            view: GpuBuffer::new(device, size_of::<ViewGpu>() as u64, BufferUsage::UNIFORM)?,
            counters: GpuBuffer::new(device, 128, storage)?,
            args: GpuBuffer::new(device, 176, storage | BufferUsage::INDIRECT)?,
            hzb: None,
            light_runs: GpuBuffer::new(device, u64::from(LIGHT_CLUSTERS) * 8, storage)?,
            light_indices: GpuBuffer::new(device, u64::from(LIGHT_LIST) * 4, storage)?,
            light_grid_key: None,
            light_entries: (0, 0, 0, 0),
            light_overflow: 0,
            light_grid_writes: 0,
            shadows: None,
            redraw_shadows: true,
            shadows_from: None,
            sun_view: GpuBuffer::new(device, size_of::<ViewGpu>() as u64, BufferUsage::UNIFORM)?,
            sun_counters,
            sun_args: GpuBuffer::new(device, 176, storage | BufferUsage::INDIRECT)?,
            sun_written: None,
            shadows_drawn: false,
            shadows_drawn_before: false,
            shadow_passes: 0,
            hzb_views: vec![],
            camera: None,
            prev_clip_from_world: None,
            written: None,
            output_size: (0, 0),
            pick_buffer: None,
            picks: Vec::new(),
            exposure,
            // A uniform on the portable path, where a stage's storage buffers are counted, and
            // an element of the buffer array on the bindless one.
            fx: GpuBuffer::new(
                device,
                size_of::<PostFxGpu>() as u64,
                BufferUsage::UNIFORM | BufferUsage::STORAGE,
            )?,
            fx_written: None,
            bloom: None,
            bloom_views: vec![],
            taa: None,
            reflections: None,
            frame: 0,
            shadow: false,
            tiles: false,
        })
    }

    /// The bloom chain for a `width` x `height` view; a new one, holding no bloom yet, when the
    /// size changed.
    fn ensure_bloom(&mut self, device: &mut Device, width: u32, height: u32) -> Result<Bloom> {
        let (w, h) = (width.div_ceil(2).max(1), height.div_ceil(2).max(1));
        if let Some(bloom) = self.bloom
            && (bloom.desc.width, bloom.desc.height) == (w, h)
        {
            return Ok(bloom);
        }
        self.drop_bloom(device)?;
        let desc = TextureDesc {
            mip_count: bloom_mips(width, height),
            ..TextureDesc::d2(
                TextureFormat::Rgba16Float,
                w,
                h,
                TextureUsage::SAMPLED | TextureUsage::STORAGE,
            )
        };
        let bloom = Bloom {
            downsample: device.create_texture(&desc)?,
            upsample: device.create_texture(&desc)?,
            desc,
        };
        // Views in the order the passes index them: both whole textures, then every mip of the
        // downsample chain, then every mip of the upsample chain.
        let mut ranges: Vec<(TextureHandle, TextureRange)> = vec![
            (bloom.downsample, TextureRange::ALL),
            (bloom.upsample, TextureRange::ALL),
        ];
        for texture in [bloom.downsample, bloom.upsample] {
            ranges.extend((0..desc.mip_count).map(|mip| (texture, TextureRange::mip(mip))));
        }
        for (texture, range) in ranges {
            self.bloom_views
                .push(device.create_texture_view(&TextureViewDesc {
                    texture,
                    dimension: ViewDimension::D2,
                    range,
                })?);
        }
        self.bloom = Some(bloom);
        Ok(bloom)
    }

    /// The size of the image the passes after the temporal resolve read: the history's while a
    /// view resolves, which is its target's, and otherwise the size of the `frame` as drawn.
    fn resolved_size(&self, frame: (u32, u32)) -> (u32, u32) {
        self.taa.as_ref().map_or(frame, |taa| taa.size)
    }

    /// The history image of temporal anti-aliasing, re-created (and emptied) on a resize.
    fn ensure_taa(
        &mut self,
        device: &mut Device,
        (width, height): (u32, u32),
        same_camera: bool,
    ) -> Result<&mut Taa> {
        let stale = self.taa.as_ref().is_none_or(|t| t.size != (width, height));
        if stale {
            if let Some(old) = self.taa.take() {
                old.destroy(device)?;
            }
            let mut images = Vec::with_capacity(2);
            for _ in 0..2 {
                let colour = device.create_texture(&TextureDesc::d2(
                    TextureFormat::Rgba16Float,
                    width,
                    height,
                    TextureUsage::STORAGE | TextureUsage::SAMPLED,
                ))?;
                let view = device.create_texture_view(&TextureViewDesc {
                    texture: colour,
                    dimension: ViewDimension::D2,
                    range: TextureRange::ALL,
                })?;
                images.push((colour, view));
            }
            let images: [(TextureHandle, TextureViewHandle); 2] =
                images.try_into().expect("two images");
            self.taa = Some(Taa {
                images,
                size: (width, height),
                front: 0,
                valid: false,
                frame: 0,
            });
        }
        let taa = self.taa.as_mut().expect("just created");
        // A camera cut, or a history that was just made: this frame resolves to itself.
        taa.valid &= same_camera;
        Ok(taa)
    }

    /// The reflection history of a view, re-created (and emptied) on a resize.
    fn ensure_reflections(
        &mut self,
        device: &mut Device,
        (width, height): (u32, u32),
        same_camera: bool,
    ) -> Result<&mut Reflections> {
        let stale = self
            .reflections
            .as_ref()
            .is_none_or(|r| r.size != (width, height));
        if stale {
            if let Some(old) = self.reflections.take() {
                old.destroy(device)?;
            }
            let mut images = Vec::with_capacity(2);
            for _ in 0..2 {
                let colour = device.create_texture(&TextureDesc::d2(
                    TextureFormat::Rgba16Float,
                    width,
                    height,
                    TextureUsage::STORAGE | TextureUsage::SAMPLED,
                ))?;
                let view = device.create_texture_view(&TextureViewDesc {
                    texture: colour,
                    dimension: ViewDimension::D2,
                    range: TextureRange::ALL,
                })?;
                images.push((colour, view));
            }
            let images: [(TextureHandle, TextureViewHandle); 2] =
                images.try_into().expect("two images");
            self.reflections = Some(Reflections {
                images,
                size: (width, height),
                front: 0,
                valid: false,
            });
        }
        let reflections = self.reflections.as_mut().expect("just created");
        // A camera cut, or a history that was just made: this frame resolves to itself.
        reflections.valid &= same_camera;
        Ok(reflections)
    }

    fn drop_bloom(&mut self, device: &mut Device) -> Result<()> {
        if let Some(bloom) = self.bloom.take() {
            for view in self.bloom_views.drain(..) {
                device.destroy(view)?;
            }
            for texture in [bloom.downsample, bloom.upsample] {
                device.destroy(texture)?;
            }
        }
        Ok(())
    }

    /// The depth pyramid for a `width` x `height` depth buffer; a new one, holding no depth
    /// yet, when the size changed.
    fn ensure_hzb(&mut self, device: &mut Device, width: u32, height: u32) -> Result<Hzb> {
        let (w, h) = (width.div_ceil(2), height.div_ceil(2));
        if let Some(hzb) = self.hzb
            && (hzb.desc.width, hzb.desc.height) == (w, h)
        {
            return Ok(hzb);
        }
        self.drop_hzb(device)?;
        let desc = TextureDesc {
            mip_count: 32 - w.max(h).leading_zeros(),
            ..TextureDesc::d2(
                TextureFormat::R32Float,
                w,
                h,
                TextureUsage::SAMPLED | TextureUsage::STORAGE,
            )
        };
        let hzb = Hzb {
            texture: device.create_texture(&desc)?,
            desc,
            written: false,
            valid: false,
        };
        let ranges =
            std::iter::once(TextureRange::ALL).chain((0..desc.mip_count).map(TextureRange::mip));
        for range in ranges {
            self.hzb_views
                .push(device.create_texture_view(&TextureViewDesc {
                    texture: hzb.texture,
                    dimension: ViewDimension::D2,
                    range,
                })?);
        }
        self.hzb = Some(hzb);
        Ok(hzb)
    }

    /// Brings this view's light grid up to date with `lights` seen through `clip_from_world`, and
    /// with it the numbers `render.stats` reports. Without `listed`, every cluster walks every
    /// light.
    fn light_grid(
        &mut self,
        device: &mut Device,
        lights: &[LightGpu],
        clip_from_world: Mat4,
        listed: bool,
    ) -> Result<()> {
        self.light_grid_writes = 0;
        // Built and written only when the lights or the projection moved: a still frame reuses the
        // grid. Every number the assignment reads goes into the key -- the whole projection, not
        // just where the eye stands, because turning the camera moves every tile's rectangle.
        const PRIME: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut key = lights.len() as u64;
        let mut mix = |bits: u32| {
            key = (key ^ u64::from(bits)).wrapping_mul(PRIME);
        };
        mix(u32::from(listed));
        for f in clip_from_world.to_cols_array() {
            mix(f.to_bits());
        }
        for l in lights {
            for f in [l.position[0], l.position[1], l.position[2], l.position[3]] {
                mix(f.to_bits());
            }
            // Only the range matters to the assignment, not the colour.
            mix(l.color[3].to_bits());
        }
        let key = (lights.len(), key, [0u32; 2]);
        if self.light_grid_key == Some(key) {
            return Ok(());
        }
        let grid = match listed {
            true => LightGrid::assign(lights, clip_from_world),
            false => LightGrid::every_light(),
        };
        self.light_entries = grid.entries(lights.len() as u32);
        self.light_overflow = grid.overflow;
        self.light_grid_key = Some(key);
        self.light_grid_writes = 1;
        self.light_runs
            .write(device, bytemuck::cast_slice(&grid.runs))?;
        self.light_indices
            .write(device, bytemuck::cast_slice(&grid.indices))?;
        Ok(())
    }

    /// The cascade maps, `count` of them `size` texels a side, made once and kept: a new set when
    /// there were none or the ones held are of another size or number, otherwise the ones already
    /// holding the last frame's shadows.
    fn ensure_shadow_maps(
        &mut self,
        device: &mut Device,
        size: u32,
        count: usize,
    ) -> Result<ShadowMaps> {
        if let Some(maps) = self.shadows {
            if maps.desc.width == size && maps.count == count {
                return Ok(maps);
            }
            self.drop_shadow_maps(device)?;
        }
        let desc = TextureDesc::d2(
            TextureFormat::Depth32Float,
            size,
            size,
            TextureUsage::RENDER_TARGET | TextureUsage::SAMPLED,
        );
        // The lighting declares four maps however many cascades there are: the places past the
        // last cascade name that cascade's map again.
        let mut textures = [device.create_texture(&desc)?; SHADOW_CASCADES];
        for i in 1..SHADOW_CASCADES {
            textures[i] = match i < count {
                true => device.create_texture(&desc)?,
                false => textures[i - 1],
            };
        }
        let maps = ShadowMaps {
            textures,
            count,
            desc,
        };
        self.shadows = Some(maps);
        Ok(maps)
    }

    /// Gives the cascade maps back. New ones hold nothing until a frame has drawn them.
    fn drop_shadow_maps(&mut self, device: &mut Device) -> Result<()> {
        if let Some(maps) = self.shadows.take() {
            for &texture in &maps.textures[..maps.count] {
                device.destroy(texture)?;
            }
        }
        self.shadows_drawn = false;
        Ok(())
    }

    fn drop_hzb(&mut self, device: &mut Device) -> Result<()> {
        if let Some(hzb) = self.hzb.take() {
            for view in self.hzb_views.drain(..) {
                device.destroy(view)?;
            }
            device.destroy(hzb.texture)?;
        }
        Ok(())
    }

    fn destroy(mut self, device: &mut Device) -> Result<()> {
        self.drop_hzb(device)?;
        self.drop_shadow_maps(device)?;
        self.drop_bloom(device)?;
        if let Some(taa) = self.taa.take() {
            taa.destroy(device)?;
        }
        if let Some(reflections) = self.reflections.take() {
            reflections.destroy(device)?;
        }
        if let Some(pick_buffer) = self.pick_buffer.take() {
            pick_buffer.destroy(device)?;
        }
        for b in [
            self.view,
            self.counters,
            self.args,
            self.exposure,
            self.fx,
            self.light_runs,
            self.light_indices,
            self.sun_view,
            self.sun_counters,
            self.sun_args,
        ] {
            b.destroy(device)?;
        }
        Ok(())
    }

    /// Writes the view uniform of a camera at `pose` (`camera` its entity) looking into a
    /// `width` x `height` image when it differs from what the buffer holds. Returns the HZB to
    /// cull against and the camera's clip-from-world.
    #[allow(clippy::too_many_arguments)]
    fn update(
        &mut self,
        device: &mut Device,
        camera: Option<Entity>,
        (pose, cam): (GlobalTransform, Camera),
        (width, height): (u32, u32),
        // The size of the image being written, which the frame is scaled up to.
        output: (u32, u32),
        common: &ViewCommon,
        // The resolved settings.
        fx: &PostFx,
        // What moved among the shadow casters this frame.
        moved: &Moved,
        // The frame's lights, for which tile each reaches.
        lights: &[LightGpu],
        // The side of this view's cascade maps, in texels.
        shadow_map_size: u32,
    ) -> Result<(Hzb, Mat4, PostFxGpu)> {
        self.frame = self.frame.wrapping_add(1);
        let settings = &common.settings;
        let (_, rotation, eye) = pose.to_scale_rotation_translation();
        let world_from_view = Mat4::from_rotation_translation(rotation, eye);
        let near = cam.near.max(1e-4);
        let (proj, fov_y) = perspective(cam.fov_y, width, height, near);
        let unjittered = proj * world_from_view.inverse();
        // Temporal anti-aliasing turns the frame by a fraction of a pixel each frame, which is what
        // turns eight jittered samples into an anti-aliased image.
        // A debug view shows data, not a look: nothing is jittered, blurred or smoothed for it.
        let lit = settings.debug_view == DebugView::Lit as u32;
        let (jitter, previous_jitter) = match fx.antialiasing.antialiasing {
            2 if lit => {
                // The history is as large as the image being written: a frame drawn smaller is
                // scaled up as it is resolved into it.
                let output = (output.0.max(1), output.1.max(1));
                let taa = self.ensure_taa(device, output, camera == self.camera)?;
                // Eight samples to a texel of the history, however many frames that takes.
                let samples = (8 * output.0 * output.1).div_ceil(width * height);
                let now = jitter_pixels(taa.frame, samples);
                taa.frame = taa.frame.wrapping_add(1);
                let past = jitter_pixels(taa.frame.wrapping_sub(2), samples);
                (
                    Vec2::new(now.0, now.1) * Vec2::new(2.0 / width as f32, 2.0 / height as f32),
                    Vec2::new(past.0, past.1) * Vec2::new(2.0 / width as f32, 2.0 / height as f32),
                )
            }
            _ => {
                // A history nobody resolves into is not the previous frame any more, and two
                // images the size of the target are too much to keep for an effect that is off.
                if let Some(taa) = self.taa.take() {
                    taa.destroy(device)?;
                }
                (Vec2::ZERO, Vec2::ZERO)
            }
        };
        let clip_from_world = Mat4::from_translation(jitter.extend(0.0)) * unjittered;
        // A frame the temporal resolve scales up samples its material images as finely as the
        // target's pixels would, a mip bias of the scale's logarithm: the jitter moves its samples
        // across those pixels, so the history gathers the image's detail as it gathers the
        // edges'. Every other frame samples at its own mip.
        let texture_scale = self
            .taa
            .as_ref()
            .map_or(1.0, |taa| width as f32 / taa.size.0 as f32);
        // Which lights reach each tile of this view, from this view's own projection: the grid is
        // per view because a light's screen extent depends on the camera looking at it. Without
        // the jitter, which moves no light to another tile and would rebuild the grid every frame.
        self.light_grid(device, lights, unjittered, common.light_grid)?;
        let planes = frustum_planes(&clip_from_world);
        let lod = LodProjection::new(eye, fov_y, height, near, settings.lod_threshold_px);
        // Reflections average over frames when asked: the history is what they average.
        if fx.reflections.reflections > 0.0 && fx.reflections.reflection_temporal > 0.0 {
            self.ensure_reflections(device, (width, height), camera == self.camera)?;
        } else if let Some(reflections) = self.reflections.take() {
            // As above: frames would go by that this history never saw.
            reflections.destroy(device)?;
        }
        let mut hzb = self.ensure_hzb(device, width, height)?;
        // A camera cut leaves nothing for the previous depth to predict.
        hzb.valid &= settings.occlusion && camera == self.camera;
        // The scene's own directional shadow, fitted to what this camera can see: as many cascades
        // as the settings ask for, each twice as long as the one before it, so the nearest is the
        // densest.
        // The shadow is the sun's own: how far it reaches, how dark it is and whether there is one
        // at all are that light's settings.
        let sun = common.sun.as_ref();
        let sun_direction =
            sun.map(|l| Vec3::from_slice(&l.position[..3]).normalize_or(Vec3::NEG_Z));
        let reach = sun.map_or(0.0, |l| l.cone[0]).max(cam.near);
        let cascade_count = (settings.shadow_cascades as usize).clamp(1, SHADOW_CASCADES);
        let split = cascade_splits(reach, cascade_count);
        let scene_shadow = match (sun.filter(|l| l.casts_shadows()), sun_direction) {
            (Some(_), Some(direction)) => {
                let mut from = 0.0;
                let mut cascades = Vec::with_capacity(cascade_count);
                for to in &split[..cascade_count] {
                    // Fitted without the jitter, so a still camera keeps the same boxes.
                    let range = (from, *to);
                    cascades.push(scene_shadow_view(
                        direction,
                        eye,
                        &unjittered,
                        range,
                        shadow_map_size,
                    ));
                    from = *to;
                }
                Some(cascades)
            }
            _ => None,
        };
        self.shadow = scene_shadow.is_some();
        self.tiles = common.tiles;
        // The maps are held only while this view casts the sun's shadow: they are far too large
        // to keep for an effect that is off.
        if self.shadow {
            self.ensure_shadow_maps(device, shadow_map_size, cascade_count)?;
        } else {
            self.drop_shadow_maps(device)?;
        }
        // The ground bounces the fog's colour, whether or not there is a fog.
        let fog_colour = common.fog.unwrap_or_default().color;
        let view = ViewGpu {
            clip_from_world: clip_from_world.to_cols_array(),
            world_from_clip: clip_from_world.inverse().to_cols_array(),
            // A camera cut, or the first frame, has no previous frame to have moved from.
            prev_clip_from_world: match self.prev_clip_from_world {
                Some(previous) if camera == self.camera => previous,
                _ => clip_from_world,
            }
            .to_cols_array(),
            planes: planes.map(|p| p.to_array()),
            eye: eye.extend(near).to_array(),
            viewport: [
                width as f32,
                height as f32,
                lod.proj_scale,
                settings.lod_threshold_px,
            ],
            sky: [
                common.sky.zenith[0],
                common.sky.zenith[1],
                common.sky.zenith[2],
                common.sky.atmosphere.clamp(0.0, 1.0),
            ],
            counts: [
                common.instance_slots,
                common.lights,
                settings.debug_view,
                common.max_clusters,
            ],
            budgets: [
                common.max_triangles,
                hzb.valid as u32,
                common.node_capacity,
                common.mesh_slots,
            ],
            extra: [
                common.materials,
                settings.backface_culling as u32,
                0,
                common.fog.is_some_and(|f| f.shadows) as u32,
            ],
            scene_shadow_from_world: cascade(scene_shadow.as_ref(), 0, |c| c.shadow_from_world)
                .to_cols_array(),
            scene_shadow_far_from_world: cascade(scene_shadow.as_ref(), 1, |c| c.shadow_from_world)
                .to_cols_array(),
            scene_shadow_c2_from_world: cascade(scene_shadow.as_ref(), 2, |c| c.shadow_from_world)
                .to_cols_array(),
            scene_shadow_c3_from_world: cascade(scene_shadow.as_ref(), 3, |c| c.shadow_from_world)
                .to_cols_array(),
            jitter: [
                jitter.x,
                jitter.y,
                jitter.x - previous_jitter.x,
                jitter.y - previous_jitter.y,
            ],
            sun_direction: sun_direction.map_or([0.0; 4], |d| [d.x, d.y, d.z, 1.0]),
            sun_colour: sun.map_or([0.0; 4], |l| {
                [
                    l.color[0],
                    l.color[1],
                    l.color[2],
                    l.cone[1].clamp(0.0, 1.0),
                ]
            }),
            horizon: [
                common.sky.horizon[0],
                common.sky.horizon[1],
                common.sky.horizon[2],
                0.0,
            ],
            tile_reach: 0.0,
            pad: 0,
            probe_count: common.probes,
            sun_disc: common.sky.sun_disc.max(0.0),
            texture_scale: [texture_scale, 0.0, 0.0, 0.0],
            clouds: common.clouds,
            fog: common.fog.map_or([0.0; 4], |f| {
                [
                    f.density.max(0.0),
                    f.height,
                    f.height_falloff.max(0.0),
                    f.max_opacity.clamp(0.0, 1.0),
                ]
            }),
            fog_colour: [fog_colour[0], fog_colour[1], fog_colour[2], 0.0],
            fog_reach: common.fog.map_or([0.0; 4], |f| {
                [
                    f.start_distance.max(0.0),
                    f.cutoff_distance.max(0.0),
                    0.0,
                    0.0,
                ]
            }),
            scene_shadow: shadow_params(scene_shadow.as_ref(), 0, sun),
            scene_shadow_far: shadow_params(scene_shadow.as_ref(), 1, sun),
            scene_shadow_c2: shadow_params(scene_shadow.as_ref(), 2, sun),
            scene_shadow_c3: shadow_params(scene_shadow.as_ref(), 3, sun),
            scene_shadow_split: match scene_shadow.is_some() {
                true => split,
                false => [0.0; 4],
            },
            // z is how strongly the lens flares, w how hard the scale-up sharpens: the two effects
            // that live in the passes after this one. A debug view shows data, which is not
            // sharpened.
            output: [
                output.0.max(1) as f32,
                output.1.max(1) as f32,
                fx.artifacts.lens_flare.max(0.0),
                match lit {
                    true => fx.antialiasing.sharpen.max(0.0),
                    false => 0.0,
                },
            ],
        };
        // The cascades hold what the sun's own list looked like from the sun. They are still right
        // when nothing they were drawn from changed: a frame that moved no caster inside the box
        // they are culled by and wrote no material row, whose cascades have the same transforms
        // and lanes (the sun's direction,
        // distance, strength, fade and bias are in them), whose maps have the same side and
        // number, and whose casters are cut at the same level of detail. The cascades snap to
        // their texels, so a camera moving inside a texel of the finest one keeps them. Anything
        // else in the view block -- the camera's own projection, its jitter, the lights, decals and
        // probes -- feeds no map. Maps no frame has drawn yet are drawn: a stale shadow is worse
        // than a repeated pass.
        let drawn_from = ViewGpu {
            viewport: [0.0, 0.0, view.viewport[2], view.viewport[3]],
            scene_shadow_from_world: view.scene_shadow_from_world,
            scene_shadow: view.scene_shadow,
            scene_shadow_far_from_world: view.scene_shadow_far_from_world,
            scene_shadow_far: view.scene_shadow_far,
            scene_shadow_c2_from_world: view.scene_shadow_c2_from_world,
            scene_shadow_c2: view.scene_shadow_c2,
            scene_shadow_c3_from_world: view.scene_shadow_c3_from_world,
            scene_shadow_c3: view.scene_shadow_c3,
            scene_shadow_split: view.scene_shadow_split,
            sun_direction: view.sun_direction,
            ..ViewGpu::zeroed()
        };
        let drawn_from = (drawn_from, shadow_map_size, cascade_count);
        let geometry_changed = (scene_shadow.as_ref())
            .is_some_and(|cascades| moved.reaches(&sun_cull_planes(cascades)));
        self.redraw_shadows =
            geometry_changed || !self.shadows_drawn || self.shadows_from != Some(drawn_from);
        self.shadows_from = Some(drawn_from);
        // What the graph build sees: whether the contents are already there.
        self.shadows_drawn_before = self.shadows_drawn;
        self.shadow_passes = match (self.redraw_shadows, self.shadow) {
            (true, true) => cascade_count as u32,
            _ => 0,
        };
        if let (true, Some(cascades)) = (self.redraw_shadows, &scene_shadow) {
            // The frame about to be built is the one that draws them. A frame with the shadows
            // off records no cascade pass, so it leaves the maps as they were.
            self.shadows_drawn = true;
            // The sun's cull chain is the camera's, run once against the box around every
            // cascade: the first pass only, since a depth pyramid of the camera's hides nothing
            // from the sun, and no cone test, since a cluster facing away from the camera may face
            // the sun. The level-of-detail cut is the camera's -- its eye and projection scale --
            // so what casts is cut as what receives is. Its lists have budgets of their own and no
            // room for blended clusters, which cast nothing.
            let sun_view = ViewGpu {
                planes: sun_cull_planes(cascades).map(|p| p.to_array()),
                counts: [
                    view.counts[0],
                    view.counts[1],
                    view.counts[2],
                    sun_list(common.max_clusters),
                ],
                budgets: [
                    sun_list(common.max_triangles),
                    0,
                    view.budgets[2],
                    view.budgets[3],
                ],
                extra: [view.extra[0], 0, 1, view.extra[3]],
                ..view
            };
            if self.sun_written != Some(sun_view) {
                self.sun_view.write(device, bytemuck::bytes_of(&sun_view))?;
                self.sun_written = Some(sun_view);
            }
        }
        if self.written != Some(view) {
            self.view.write(device, bytemuck::bytes_of(&view))?;
            self.written = Some(view);
        }
        // No bloom chain and no grading reach a debug view either.
        // The bloom is collected from what the resolve wrote, at the size it wrote it.
        let resolved = self.resolved_size((width, height));
        let bloom_width = resolved.0.div_ceil(2).max(1);
        let mips = match lit && fx.bloom.bloom_intensity > 0.0 {
            true => {
                self.ensure_bloom(device, resolved.0, resolved.1)?
                    .desc
                    .mip_count
            }
            false => 0,
        };
        let fx = PostFxGpu::new(
            fx,
            bloom_width,
            mips.max(1),
            common.time,
            common.dt,
            Temporal {
                antialiasing: self.taa.as_ref().is_some_and(|t| t.valid),
                reflections: self.reflections.as_ref().is_some_and(|r| r.valid),
                frame: self.frame,
                seconds: common.frame_seconds,
            },
        );
        let fx = match mips {
            0 => PostFxGpu {
                bloom: [0.0; 4],
                ..fx
            },
            _ => fx,
        };
        if self.fx_written != Some(fx) {
            self.fx.write(device, bytemuck::bytes_of(&fx))?;
            self.fx_written = Some(fx);
        }
        self.output_size = output;
        Ok((hzb, clip_from_world, fx))
    }

    /// After a frame rendered with `hzb`: it holds this frame's depth for the next one.
    fn rendered(&mut self, hzb: Hzb, occlusion: bool, camera: Option<Entity>, clip: Mat4) {
        self.hzb = Some(Hzb {
            written: true,
            valid: occlusion,
            ..hzb
        });
        self.camera = camera;
        self.prev_clip_from_world = Some(clip);
    }

    fn queue_pick(&mut self, entity: Entity, [x, y]: [f32; 2]) -> bool {
        let Some(view) = self.written.as_ref() else {
            return false;
        };
        let (out_width, out_height) = (self.output_size.0 as f32, self.output_size.1 as f32);
        if !(0.0..out_width).contains(&x) || !(0.0..out_height).contains(&y) {
            return false;
        }
        let [width, height, _, _] = view.viewport;
        let x = ((x / out_width * width) as u32).min(width as u32 - 1);
        let y = ((y / out_height * height) as u32).min(height as u32 - 1);
        self.picks.push((entity, [x, y]));
        true
    }
}

/// What moved among the shadow casters in a frame, for which shadow maps have to be drawn again.
#[derive(Default)]
struct Moved {
    /// Something moved that could be anywhere: every map is drawn again.
    everywhere: bool,
    /// Spheres around what moved, where it was and where it is now.
    spheres: Vec<Vec4>,
}

impl Moved {
    /// Whether something moved inside the space `planes` bound, whose normals point inside.
    fn reaches(&self, planes: &[Vec4; 5]) -> bool {
        self.everywhere
            || (self.spheres.iter())
                .any(|s| (planes.iter()).all(|p| p.truncate().dot(s.truncate()) + p.w >= -s.w))
    }
}

/// What every view's uniform shares in a frame.
struct ViewCommon {
    settings: RenderSettings,
    /// Whether the views walk only the lights each cluster lists.
    light_grid: bool,
    instance_slots: u32,
    lights: u32,
    max_clusters: u32,
    max_triangles: u32,
    node_capacity: u32,
    mesh_slots: u32,
    materials: u32,
    /// Seconds since the renderer started; only the film grain's clock reads it.
    time: f32,
    /// Seconds since the frame before, which eye adaptation steps over; 0 on the first frame.
    dt: f32,
    /// The sun's record, when there is a directional light: the way it travels, the colour it
    /// shines with and the shadow it casts. The passes that cannot bind the light list still light
    /// what they draw with it.
    sun: Option<LightGpu>,
    /// The scene's sky.
    sky: crate::Sky,
    /// The view block's cloud lanes: coverage, scale and how far the layer has drifted. A layer
    /// that is not there has not drifted, so a still sky's lanes stay the same frame to frame.
    clouds: [f32; 4],
    /// How many seconds of the scene's clock lie between the last frame and this one, which turns
    /// the motion since the last frame into motion per second.
    frame_seconds: f32,
    /// Whether a local light holds a tile of the shadow atlas.
    tiles: bool,
    /// How many probes the frame has. Their buffer only grows, so the passes that walk them stop
    /// at this count instead of at the buffer's end.
    probes: u32,
    /// The scene's fog, which every view looks through.
    fog: Option<Fog>,
}

/// Where a view's tonemapped image goes.
#[derive(Clone, Copy)]
enum ViewTarget {
    /// The frame output (the main view).
    Output(Output),
    /// A `GpuTexture` entity's texture, in the state the frame finds it in.
    Texture(SlotTexture),
    /// A face of a probe: the lit image before the tone map, copied into the probe array.
    Probe(Face),
}

/// Which view state a view of a frame uses.
#[derive(Clone, Copy)]
enum ViewOf {
    Main,
    /// A camera with a target texture.
    Camera(Entity),
    /// A probe's capture: one view state for every probe, as one face is drawn a frame.
    Probe,
}

/// The buffers one cull chain writes and the passes after it read: its view block, counters,
/// indirect arguments, and the visible clusters and triangles it lists.
#[derive(Clone, Copy)]
struct Lists {
    view: BufferId,
    counters: BufferId,
    args: BufferId,
    visible: BufferId,
    visible_triangles: BufferId,
}

/// One view of a frame's graph.
#[derive(Clone, Copy)]
struct ViewPlan {
    f: Frame,
    of: ViewOf,
    hzb: Hzb,
    target: ViewTarget,
    /// Bloom mips this view's chain has; 0 when it draws none.
    mips: u32,
    /// The settings `fx` was folded from, for `render.stats`.
    fx_settings: PostFx,
    /// The debug view this frame draws, so a pass that only serves one can skip itself.
    debug_view: u32,
    /// Whether the renderer sharpens, which a lit view does in the scale-up pass.
    sharpens: bool,
    /// 1 when the view recorded a motion-vector pass.
    motion_vectors: u32,
    /// The four cascade maps this view keeps between frames.
    shadows: Option<ShadowMaps>,
    /// Whether this frame draws into them.
    redraw_shadows: bool,
    /// Whether an earlier frame already did, which the first barrier depends on.
    shadows_drawn: bool,
    /// Cascade passes the view records, for `render.stats`.
    shadow_passes: u32,
    /// Whether this view makes the prefiltered sky: the texture holds another sky than this
    /// view's when its passes run.
    prefilter_sky: bool,
    /// Whether this view draws the shadow atlas's tiles, which every view reads: the frame's first
    /// does.
    draws_tiles: bool,
    /// The grading table the tone map applies, when it applies one.
    grading_lut: Option<(TextureHandle, TextureViewHandle, TextureDesc)>,
}

impl ViewPlan {
    /// Whether the view draws the lit image: a debug view shows data, so the passes that only
    /// make a look (blurs, smoothing, the eye's adaptation) leave it alone.
    fn lit(&self) -> bool {
        self.debug_view == DebugView::Lit as u32
    }
}

/// Whether a view needs the motion-vector pass: for an effect that reprojects with it, or to show
/// it.
fn wants_velocity(fx: &PostFx, debug_view: u32) -> bool {
    let lit = debug_view == DebugView::Lit as u32;
    (lit && (fx.motion_blur.motion_blur > 0.0 || fx.antialiasing.antialiasing == 2))
        || (fx.reflections.reflections > 0.0 && fx.reflections.reflection_temporal > 0.0)
        || debug_view == DebugView::Velocity as u32
}

pub(crate) type Compute = (Layout, ComputePipelineHandle);
pub(crate) type Render = (Layout, RenderPipelineHandle);

#[derive(Clone, Copy)]
struct Pipelines {
    instance_cull_first: Compute,
    instance_cull_second: Compute,
    instance_args: Compute,
    traverse_seeds: Compute,
    traverse_candidates: Compute,
    traverse_next: Compute,
    traverse_first: Compute,
    traverse_second: Compute,
    cull_first: Compute,
    cull_second: Compute,
    finalize_first: Compute,
    finalize_second: Compute,
    expand_first: Compute,
    expand_second: Compute,
    /// Lists the triangles of the clusters the cull listed as blended, each with its depth.
    transparent_gather: Compute,
    /// Count the gathered triangles by depth slice, give each slice its room, and move each
    /// triangle into the room of its slice.
    transparent_count: Compute,
    transparent_sum: Compute,
    transparent_place: Compute,
    transparent_scatter: Compute,
    hzb_from_depth: Compute,
    sky_prefilter: Compute,
    probe_prefilter: Compute,
    hzb_from_mip: Compute,
    bloom_bright: Compute,
    bloom_down: Compute,
    bloom_up: Compute,
    exposure_measure: Compute,
    exposure_adapt: Compute,
    fxaa: Render,
    dof: Compute,
    /// The opaque range of the visible triangles, back faces culled.
    raster: Render,
    /// The cutout range: the stage that samples the material's image and drops fragments.
    raster_cutout: Render,
    /// The cutout range with back-face culling off.
    raster_cutout_all: Render,
    /// The scene's shadow map: depth only, both faces drawn. The opaque range's pipeline, which has
    /// no fragment stage, then the cutout range's, whose stage drops what the raster pass drops.
    scene_shadow: (Render, Render),
    scene_shadow_far: (Render, Render),
    scene_shadow_c2: (Render, Render),
    scene_shadow_c3: (Render, Render),
    /// A tile of the shadow atlas: the same triangles, seen from the light whose view block is
    /// bound. Then the pipeline that empties a tile before it is drawn again.
    shadow_tile: (Render, Render),
    shadow_tile_clear: Render,
    /// Puts a depth slice's transparent entries in order after the gather.
    sort_transparent: Compute,
    /// Transparent geometry, blended over the lit image.
    forward: Render,
    /// The forward pipeline with back faces drawn.
    forward_all: Render,
    /// Every triangle drawn, with back-face culling off.
    raster_all: Render,
    resolve: Compute,
    pick: Compute,
    highlight: Render,
    lighting: Compute,
    /// Lighting whose sun the scene's own shadow map can block.
    lighting_scene_shadowed: Compute,
    /// Ambient occlusion from the depth and the normals, and its blur.
    ao: Compute,
    ao_blur: Compute,
    /// Per-pixel motion between this frame and the last.
    velocity: Compute,
    /// The smear along that motion.
    motion_blur: Compute,
    /// The temporal anti-aliasing resolve.
    taa: Compute,
    /// Screen-space reflections.
    ssr: Compute,
    /// Adding the reflection to the lit image.
    ssr_add: Compute,
    ssr_resolve: Compute,
    tonemap: Render,
    upscale: Render,
    /// The scene's depth at the target's size, for the debug overlay over a frame the temporal
    /// resolve scaled up.
    overlay_depth: Render,
}

/// How much of the resolved history a temporal anti-aliasing frame keeps.
const TAA_HISTORY: f32 = 0.9;

/// The jitter of frame `i` in pixels of the frame: a Halton(2, 3) sequence, which spreads its
/// `samples` evenly over a pixel and then repeats. Eight cover a pixel resolved at its own size; a
/// frame scaled up as it is resolved takes as many times more as it has fewer pixels.
fn jitter_pixels(i: u32, samples: u32) -> (f32, f32) {
    fn halton(mut i: u32, base: u32) -> f32 {
        let mut f = 1.0;
        let mut r = 0.0;
        while i > 0 {
            f /= base as f32;
            r += f * (i % base) as f32;
            i /= base;
        }
        r
    }
    let i = i % samples + 1;
    (halton(i, 2) - 0.5, halton(i, 3) - 0.5)
}

/// The side of a view's cascade maps, in texels: what the settings ask for, between a map too
/// small to filter and the largest side every backend's device takes.
fn shadow_map_size(setting: u32) -> u32 {
    setting.clamp(16, 8192)
}

/// The side of the cascade maps of a view drawn into a `width` x `height` texture: the smaller of
/// the setting and twice the texture's longer side, rounded up to a power of two. A cascade's map
/// is between one and one and a half times as wide as the view is at the far end of the cascade's
/// range, so at twice the view's pixels a texel is about as wide as a pixel of the view where the
/// cascade's range starts and narrower from there on: a larger map holds detail the view has no
/// pixels to show.
fn texture_view_shadow_map_size(setting: u32, width: u32, height: u32) -> u32 {
    shadow_map_size(setting.min((2 * width.max(height)).next_power_of_two()))
}

const UNIFORM: BindingKind = BindingKind::UniformBuffer {
    dynamic_offset: false,
};
/// The bindings of the lighting shader.
/// The prefiltered sky, read at its last mip for the indirect term.
pub(crate) const SKY_KIND: BindingKind = BindingKind::SampledTexture {
    sample_type: SampleType::UnfilterableFloat,
    dimension: ViewDimension::D2Array,
};

pub(crate) const LIGHTING_KINDS: [BindingKind; 9] = [
    UNIFORM,
    sampled(SampleType::Depth),
    sampled(SampleType::Float),
    sampled(SampleType::Float),
    sampled(SampleType::Float),
    READ,
    UNIFORM,
    // The ambient occlusion target.
    sampled(SampleType::UnfilterableFloat),
    storage_texture(TextureFormat::Rgba16Float),
];

/// The lighting layout of a variant: the common kinds, then the variant's own shadow maps, then
/// the prefiltered sky -- so the sky's binding is 9 with no maps and 13 with four.
pub(crate) fn lighting_kinds(maps: &[BindingKind], spot: bool) -> Vec<BindingKind> {
    let mut kinds = LIGHTING_KINDS.to_vec();
    kinds.extend_from_slice(maps);
    kinds.push(SKY_KIND);
    // The probes a surface may stand in, so the ambient term can take one.
    kinds.push(READ);
    // The shadowing spot's map, after the probes, so the bindings before it keep their numbers.
    if spot {
        kinds.push(sampled(SampleType::Depth));
    }
    // The cluster grid, last so every binding before it keeps its number: how many lights reach
    // each tile and which ones, so the shader stops visiting every light in the frame.
    kinds.push(READ);
    kinds.push(READ);
    // The probes' captured faces, after the grid.
    kinds.push(SKY_KIND);
    kinds
}
pub(crate) const READ: BindingKind = BindingKind::StorageBuffer {
    read_only: true,
    dynamic_offset: false,
};
const WRITE: BindingKind = BindingKind::StorageBuffer {
    read_only: false,
    dynamic_offset: false,
};

pub(crate) const fn sampled(sample_type: SampleType) -> BindingKind {
    BindingKind::SampledTexture {
        sample_type,
        dimension: ViewDimension::D2,
    }
}

const fn storage_texture(format: TextureFormat) -> BindingKind {
    BindingKind::StorageTexture {
        format,
        access: StorageAccess::WriteOnly,
        dimension: ViewDimension::D2,
    }
}

/// One bind group layout with `kinds` at bindings 0.., visible to `stages`.
fn layout(
    device: &mut Device,
    stages: ShaderStages,
    kinds: &[BindingKind],
) -> Result<BindGroupLayoutHandle> {
    let entries: Vec<_> = kinds
        .iter()
        .enumerate()
        .map(|(i, &kind)| BindGroupLayoutEntry {
            binding: i as u32,
            visibility: stages,
            kind,
            count: None,
        })
        .collect();
    device.create_bind_group_layout(&entries)
}

/// `layout` with the bindings from `fragment_from` on visible to the fragment stage only, and the
/// ones before it to the vertex stage only. A stage binds a limited number of storage buffers, so a
/// pass whose stages need different ones cannot declare them all to both.
fn layout_split(
    device: &mut Device,
    stages: ShaderStages,
    kinds: &[BindingKind],
    fragment_from: usize,
) -> Result<BindGroupLayoutHandle> {
    let entries: Vec<_> = kinds
        .iter()
        .enumerate()
        .map(|(i, &kind)| BindGroupLayoutEntry {
            binding: i as u32,
            // The view uniform is read by both stages of a pass that draws and shades; everything
            // else belongs to exactly one, which is what lets a pass draw with one set of storage
            // buffers and shade with another.
            visibility: if i == 0 {
                stages & (ShaderStages::VERTEX | ShaderStages::FRAGMENT)
            } else if i >= fragment_from {
                stages & ShaderStages::FRAGMENT
            } else {
                stages & ShaderStages::VERTEX
            },
            kind,
            count: None,
        })
        .collect();
    device.create_bind_group_layout(&entries)
}

/// Which shader variant pipelines are made of; bindless pipelines share the layouts of the global
/// arrays (group 0) and the pass slot table (group 1).
#[derive(Clone, Copy)]
pub(crate) struct Variants {
    pub variant: Variant,
    bindless: Option<(BindGroupLayoutHandle, PipelineLayoutHandle)>,
}

impl Variants {
    /// The shader's source, its group 0 layout and its pipeline layout; portable layouts come
    /// from `kinds`, the bindings of the portable shader.
    pub fn layouts(
        self,
        device: &mut Device,
        shader: fn(Variant) -> Shader,
        stages: ShaderStages,
        kinds: &[BindingKind],
    ) -> Result<(ShaderHandle, Layout, PipelineLayoutHandle)> {
        self.layouts_split(device, shader, stages, kinds, None)
    }

    /// `layouts` where the bindings from `fragment_from` on are visible to the fragment stage only
    /// and the ones before it to the vertex stage only. A pass whose stages need different buffers
    /// cannot declare them all to both: a stage has a limited number of storage bindings.
    pub fn layouts_split(
        self,
        device: &mut Device,
        shader: fn(Variant) -> Shader,
        stages: ShaderStages,
        kinds: &[BindingKind],
        fragment_from: Option<usize>,
    ) -> Result<(ShaderHandle, Layout, PipelineLayoutHandle)> {
        let split = fragment_from;
        let shader = shader(self.variant);
        let module = device.create_shader(&shader.source)?;
        Ok(match self.bindless {
            Some((group, pipeline_layout)) => (
                module,
                Layout::bindless(group, &shader.arrays),
                pipeline_layout,
            ),
            None => {
                let bgl = match split {
                    Some(at) => layout_split(device, stages, kinds, at)?,
                    None => layout(device, stages, kinds)?,
                };
                let pipeline_layout = device.create_pipeline_layout(&[bgl])?;
                (module, Layout::portable(bgl), pipeline_layout)
            }
        })
    }
}

pub(crate) fn compute(
    device: &mut Device,
    variants: Variants,
    shader: fn(Variant) -> Shader,
    entry: &str,
    kinds: &[BindingKind],
) -> Result<Compute> {
    let (module, layout, pipeline_layout) = variants.layouts(device, shader, CS, kinds)?;
    let pipeline = device.create_compute_pipeline(&ComputePipelineDesc {
        layout: pipeline_layout,
        compute: ShaderEntry::new(module, entry),
    })?;
    Ok((layout, pipeline))
}

struct RenderDesc<'s> {
    shader: fn(Variant) -> Shader,
    vertex: &'s str,
    fragment: Option<&'s str>,
    stages: ShaderStages,
    kinds: &'s [BindingKind],
    target: TextureFormat,
    depth: Option<DepthState>,
    cull: CullMode,
    /// How the pass combines with what the target already holds.
    blend: BlendMode,
    /// Bindings from this index on belong to the fragment stage, the ones before it to the vertex
    /// stage. `None` gives every binding both.
    fragment_from: Option<usize>,
}

/// The depth-only pipelines a caster outside the cluster lists is drawn into the shadow maps
/// with, one per place of `shaders::CASTER_ENTRIES`, through the entry points
/// `shaders::caster_entries(name)` makes: every face drawn and the nearer one kept, as the
/// clusters' own shadow pipelines do.
pub(crate) fn caster_pipelines(
    device: &mut Device,
    layout: PipelineLayoutHandle,
    module: ShaderHandle,
    name: &str,
    topology: Topology,
) -> Result<[RenderPipelineHandle; 5]> {
    let mut pipelines = vec![];
    for entry in shaders::CASTER_ENTRIES {
        pipelines.push(device.create_render_pipeline(&RenderPipelineDesc {
            layout,
            vertex: ShaderEntry::new(module, &format!("{name}_{entry}")),
            vertex_buffers: vec![],
            fragment: None,
            color_targets: vec![],
            primitive: PrimitiveState {
                topology,
                cull: CullMode::None,
                ..PrimitiveState::default()
            },
            depth: Some(DepthState {
                format: TextureFormat::Depth32Float,
                write: true,
                compare: CompareFn::Less,
            }),
        })?);
    }
    Ok(pipelines.try_into().expect("one pipeline per entry"))
}

fn render(device: &mut Device, variants: Variants, d: RenderDesc) -> Result<Render> {
    let (module, layout, pipeline_layout) =
        variants.layouts_split(device, d.shader, d.stages, d.kinds, d.fragment_from)?;
    let pipeline = device.create_render_pipeline(&RenderPipelineDesc {
        layout: pipeline_layout,
        vertex: ShaderEntry::new(module, d.vertex),
        vertex_buffers: vec![],
        fragment: d.fragment.map(|entry| ShaderEntry::new(module, entry)),
        color_targets: vec![ColorTarget {
            format: d.target,
            blend: d.blend,
        }],
        primitive: PrimitiveState {
            cull: d.cull,
            ..PrimitiveState::default()
        },
        depth: d.depth,
    })?;
    Ok((layout, pipeline))
}

/// The forward pass's pipeline: shader `shader`, whose vertex stage `vertex` draws the clusters'
/// see-through triangles or the see-through dynamic meshes, culling `cull`.
pub(crate) fn forward_pipeline(
    device: &mut Device,
    v: Variants,
    shader: fn(Variant) -> Shader,
    vertex: &str,
    cull: CullMode,
) -> Result<Render> {
    render(
        device,
        v,
        RenderDesc {
            shader,
            vertex,
            fragment: Some("forward_fs"),
            stages: VS | FS,
            // The vertex stage takes the geometry and the material, the fragment stage the
            // lights and the post-process block: two sets of bindings, one per stage.
            fragment_from: Some(9),
            // The four cascade maps, then the light list, the post-process block, the
            // scene behind, the light grid's two and the prefiltered sky. The vertex stage
            // binds eight storage buffers of the eight a stage may, the fragment stage
            // four: the lights, the light grid's two and the probes. Bindless, the pass's
            // slot table holds bindings 0 to 21 of its 24; the material images are the
            // global arrays' own.
            kinds: &[
                UNIFORM,
                READ,
                READ,
                READ,
                READ,
                READ,
                READ,
                READ,
                READ,
                sampled(SampleType::Depth),
                sampled(SampleType::Depth),
                sampled(SampleType::Depth),
                sampled(SampleType::Depth),
                READ,
                UNIFORM,
                // The scene before this pass drew, which a distorting surface bends.
                sampled(SampleType::UnfilterableFloat),
                // The light grid: each cluster's run, and the list.
                READ,
                READ,
                // The prefiltered sky.
                SKY_KIND,
                // The images the materials name, so a see-through surface can show its own
                // art instead of one flat colour.
                BindingKind::SampledTexture {
                    sample_type: SampleType::Float,
                    dimension: ViewDimension::D2Array,
                },
                BindingKind::Sampler(SamplerKind::Filtering),
                // The shadow atlas, so a local light's shadow darkens glass as it darkens
                // a wall.
                sampled(SampleType::Depth),
                // The probes and their captured faces, so glass takes the light of the place it
                // stands in.
                READ,
                SKY_KIND,
            ],
            target: TextureFormat::Rgba16Float,
            depth: Some(DepthState {
                format: TextureFormat::Depth32Float,
                // The scene's own depth, read but not written: a transparent surface behind
                // an opaque one is hidden, and transparent surfaces do not hide each other.
                write: false,
                compare: CompareFn::GreaterEqual,
            }),
            cull,
            // The fragment stage multiplies by its alpha itself: a surface that bends the
            // scene weighs what it adds and what it keeps of the attachment separately.
            blend: BlendMode::PremultipliedAlpha,
        },
    )
}

impl Pipelines {
    fn new(device: &mut Device, v: Variants) -> Result<Self> {
        let hzb = sampled(SampleType::UnfilterableFloat);
        let traverse = [UNIFORM, READ, READ, READ, READ, WRITE, WRITE, WRITE, hzb];
        // The materials come last: the cull reads them to tell which path a cluster takes.
        let cull = [UNIFORM, READ, READ, READ, WRITE, WRITE, WRITE, hzb, READ];
        let bloom_mip = storage_texture(TextureFormat::Rgba16Float);
        let hzb_mip = storage_texture(TextureFormat::R32Float);
        let finalize = [UNIFORM, WRITE, WRITE];
        let instance_cull = [UNIFORM, READ, READ, WRITE, WRITE, WRITE, hzb];
        let instance = |device: &mut Device, entry| {
            compute(device, v, shaders::instance_cull, entry, &instance_cull)
        };
        // Every cascade draws the same triangles depth-only; only the entry point differs, because
        // each one projects with the transform of the cascade it is filling. The opaque range has
        // no fragment stage; the cutout range's samples the material images, bound as the raster
        // pass binds them: the material table makes eight storage buffers on the portable variant,
        // which is as many as a stage may have.
        let shadow = |device: &mut Device, vertex, fragment: Option<&str>, cmp| -> Result<Render> {
            let (module, layout, pipeline_layout) = v.layouts(
                device,
                shaders::shadow,
                VS | FS,
                &[
                    UNIFORM,
                    READ,
                    READ,
                    READ,
                    READ,
                    READ,
                    READ,
                    READ,
                    READ,
                    BindingKind::SampledTexture {
                        sample_type: SampleType::Float,
                        dimension: ViewDimension::D2Array,
                    },
                    BindingKind::Sampler(SamplerKind::Filtering),
                ],
            )?;
            let pipeline = device.create_render_pipeline(&RenderPipelineDesc {
                layout: pipeline_layout,
                vertex: ShaderEntry::new(module, vertex),
                vertex_buffers: vec![],
                fragment: fragment.map(|entry| ShaderEntry::new(module, entry)),
                color_targets: vec![],
                primitive: PrimitiveState {
                    // Every face, so the nearest one to the sun wins the depth test: culling the
                    // front faces would store the far side of a closed mesh and never shadow
                    // anything.
                    cull: CullMode::None,
                    ..PrimitiveState::default()
                },
                depth: Some(DepthState {
                    format: TextureFormat::Depth32Float,
                    write: true,
                    compare: cmp,
                }),
            })?;
            Ok((layout, pipeline))
        };
        let shadow_pair = |device: &mut Device, opaque, cutout| -> Result<(Render, Render)> {
            Ok((
                shadow(device, opaque, None, CompareFn::Less)?,
                shadow(device, cutout, Some("shadow_cutout_fs"), CompareFn::Less)?,
            ))
        };
        // The visibility pass has a pipeline for each range of the visible triangles, over one set
        // of bindings: the opaque one's stages read the geometry alone.
        let raster = |device: &mut Device, vertex, fragment, cull| {
            render(
                device,
                v,
                RenderDesc {
                    shader: shaders::raster,
                    vertex,
                    fragment: Some(fragment),
                    // A cutout's fragment stage reads the instance and its material to drop
                    // fragments, so both stages bind the same buffers.
                    stages: VS | FS,
                    // The images a material names, so a cutout can drop its transparent fragments
                    // here and stay in the deferred path rather than being blended by the forward
                    // one. Sampled, so they sit outside the eight storage bindings a stage has.
                    kinds: &[
                        UNIFORM,
                        READ,
                        READ,
                        READ,
                        READ,
                        READ,
                        READ,
                        READ,
                        READ,
                        BindingKind::SampledTexture {
                            sample_type: SampleType::Float,
                            dimension: ViewDimension::D2Array,
                        },
                        BindingKind::Sampler(SamplerKind::Filtering),
                    ],
                    target: TextureFormat::R32Uint,
                    blend: BlendMode::Replace,
                    fragment_from: None,
                    depth: Some(DepthState {
                        format: TextureFormat::Depth32Float,
                        write: true,
                        compare: CompareFn::Greater,
                    }),
                    cull,
                },
            )
        };
        // The forward pipeline, culling back faces or drawing both: a see-through surface shows the
        // faces an opaque one would.
        let forward = |device: &mut Device, cull| {
            forward_pipeline(device, v, shaders::forward, "forward_vs", cull)
        };
        Ok(Pipelines {
            instance_cull_first: instance(device, "instance_cull_first")?,
            instance_cull_second: instance(device, "instance_cull_second")?,
            instance_args: compute(device, v, shaders::finalize, "instance_args", &finalize)?,
            traverse_seeds: compute(device, v, shaders::finalize, "traverse_seeds", &finalize)?,
            traverse_candidates: compute(
                device,
                v,
                shaders::finalize,
                "traverse_candidates",
                &finalize,
            )?,
            traverse_next: compute(device, v, shaders::finalize, "traverse_next", &finalize)?,
            traverse_first: compute(device, v, shaders::traverse, "traverse_first", &traverse)?,
            traverse_second: compute(device, v, shaders::traverse, "traverse_second", &traverse)?,
            cull_first: compute(device, v, shaders::cull, "cull_first", &cull)?,
            cull_second: compute(device, v, shaders::cull, "cull_second", &cull)?,
            finalize_first: compute(device, v, shaders::finalize, "finalize_first", &finalize)?,
            finalize_second: compute(device, v, shaders::finalize, "finalize_second", &finalize)?,
            expand_first: compute(
                device,
                v,
                shaders::expand,
                "expand_first",
                &[UNIFORM, READ, READ, WRITE],
            )?,
            expand_second: compute(
                device,
                v,
                shaders::expand,
                "expand_second",
                &[UNIFORM, READ, READ, WRITE],
            )?,
            // The view, then the six lists it reads, then the two it writes.
            transparent_gather: compute(
                device,
                v,
                shaders::transparent,
                "transparent_gather",
                &[UNIFORM, READ, READ, READ, READ, READ, READ, WRITE, WRITE],
            )?,
            hzb_from_depth: compute(
                device,
                v,
                shaders::hzb_from_depth,
                "hzb",
                &[sampled(SampleType::Depth), hzb_mip],
            )?,
            // The prefilter reads the view, the lights and the post block, and writes the six
            // layers of one mip of the face array.
            sky_prefilter: compute(
                device,
                v,
                shaders::sky_prefilter,
                "sky_prefilter",
                &[
                    UNIFORM,
                    READ,
                    UNIFORM,
                    BindingKind::StorageTexture {
                        format: TextureFormat::Rgba16Float,
                        access: StorageAccess::WriteOnly,
                        dimension: ViewDimension::D2Array,
                    },
                ],
            )?,
            // The probe prefilter reads mip 0 of one probe's six layers and writes the six layers
            // of one of its other mips.
            probe_prefilter: compute(
                device,
                v,
                shaders::probe_prefilter,
                "probe_prefilter",
                &[
                    SKY_KIND,
                    BindingKind::StorageTexture {
                        format: TextureFormat::Rgba16Float,
                        access: StorageAccess::WriteOnly,
                        dimension: ViewDimension::D2Array,
                    },
                ],
            )?,
            hzb_from_mip: compute(device, v, shaders::hzb_from_mip, "hzb", &[hzb, hzb_mip])?,
            bloom_bright: compute(
                device,
                v,
                shaders::bloom_bright,
                "main",
                &[UNIFORM, sampled(SampleType::Float), bloom_mip, READ],
            )?,
            bloom_down: compute(
                device,
                v,
                shaders::bloom_down,
                "main",
                &[UNIFORM, sampled(SampleType::Float), bloom_mip],
            )?,
            bloom_up: compute(
                device,
                v,
                shaders::bloom_up,
                "main",
                &[
                    UNIFORM,
                    sampled(SampleType::Float),
                    sampled(SampleType::Float),
                    bloom_mip,
                ],
            )?,
            exposure_measure: compute(
                device,
                v,
                shaders::exposure_measure,
                "main",
                &[sampled(SampleType::Float), WRITE],
            )?,
            exposure_adapt: compute(
                device,
                v,
                shaders::exposure_adapt,
                "main",
                &[UNIFORM, sampled(SampleType::Float), WRITE],
            )?,
            dof: compute(
                device,
                v,
                shaders::dof,
                "dof",
                &[
                    UNIFORM,
                    UNIFORM,
                    sampled(SampleType::Depth),
                    sampled(SampleType::Float),
                    storage_texture(TextureFormat::Rgba16Float),
                ],
            )?,
            fxaa: render(
                device,
                v,
                RenderDesc {
                    shader: shaders::fxaa,
                    vertex: "fullscreen",
                    fragment: Some("fxaa"),
                    stages: FS,
                    kinds: &[sampled(SampleType::Float)],
                    target: OUTPUT_FORMAT,
                    depth: None,
                    cull: CullMode::None,
                    blend: BlendMode::Replace,
                    fragment_from: None,
                },
            )?,
            raster: raster(device, "raster_vs", "raster_fs", CullMode::Back)?,
            raster_all: raster(device, "raster_vs", "raster_fs", CullMode::None)?,
            raster_cutout: raster(device, "cutout_vs", "cutout_fs", CullMode::Back)?,
            raster_cutout_all: raster(device, "cutout_vs", "cutout_fs", CullMode::None)?,
            velocity: compute(
                device,
                v,
                shaders::velocity,
                "velocity",
                &[
                    UNIFORM,
                    sampled(SampleType::Uint),
                    sampled(SampleType::Depth),
                    READ,
                    READ,
                    storage_texture(TextureFormat::Rg32Float),
                ],
            )?,
            ssr: compute(
                device,
                v,
                shaders::ssr,
                "ssr",
                &[
                    UNIFORM,
                    UNIFORM,
                    sampled(SampleType::Depth),
                    sampled(SampleType::UnfilterableFloat),
                    sampled(SampleType::UnfilterableFloat),
                    sampled(SampleType::UnfilterableFloat),
                    storage_texture(TextureFormat::Rgba16Float),
                    READ,
                    // The prefiltered sky, the environment a hit replaces.
                    BindingKind::SampledTexture {
                        sample_type: SampleType::UnfilterableFloat,
                        dimension: ViewDimension::D2Array,
                    },
                    // The probes a surface may stand in, and their captured faces.
                    READ,
                    SKY_KIND,
                ],
            )?,
            ssr_add: compute(
                device,
                v,
                shaders::ssr_add,
                "ssr_add",
                &[
                    sampled(SampleType::UnfilterableFloat),
                    sampled(SampleType::UnfilterableFloat),
                    storage_texture(TextureFormat::Rgba16Float),
                ],
            )?,
            ssr_resolve: compute(
                device,
                v,
                shaders::ssr_resolve,
                "ssr_resolve",
                &[
                    UNIFORM,
                    UNIFORM,
                    sampled(SampleType::UnfilterableFloat),
                    sampled(SampleType::UnfilterableFloat),
                    sampled(SampleType::UnfilterableFloat),
                    storage_texture(TextureFormat::Rgba16Float),
                    // The depth and the normals, which say which neighbours share a surface.
                    sampled(SampleType::Depth),
                    sampled(SampleType::UnfilterableFloat),
                ],
            )?,
            taa: compute(
                device,
                v,
                shaders::taa,
                "taa",
                &[
                    UNIFORM,
                    UNIFORM,
                    sampled(SampleType::UnfilterableFloat),
                    sampled(SampleType::UnfilterableFloat),
                    sampled(SampleType::UnfilterableFloat),
                    storage_texture(TextureFormat::Rgba16Float),
                    sampled(SampleType::Depth),
                ],
            )?,
            motion_blur: compute(
                device,
                v,
                shaders::motion_blur,
                "motion_blur",
                &[
                    UNIFORM,
                    UNIFORM,
                    sampled(SampleType::UnfilterableFloat),
                    sampled(SampleType::Depth),
                    sampled(SampleType::UnfilterableFloat),
                    storage_texture(TextureFormat::Rgba16Float),
                ],
            )?,
            forward: forward(device, CullMode::Back)?,
            forward_all: forward(device, CullMode::None)?,
            scene_shadow: shadow_pair(device, "shadow_vs", "shadow_cutout_vs")?,
            scene_shadow_far: shadow_pair(device, "shadow_far_vs", "shadow_cutout_far_vs")?,
            scene_shadow_c2: shadow_pair(device, "shadow_c2_vs", "shadow_cutout_c2_vs")?,
            scene_shadow_c3: shadow_pair(device, "shadow_c3_vs", "shadow_cutout_c3_vs")?,
            shadow_tile: shadow_pair(device, "shadow_tile_vs", "shadow_cutout_tile_vs")?,
            // Writes the far end whatever a texel held.
            shadow_tile_clear: shadow(device, "shadow_tile_clear_vs", None, CompareFn::Always)?,
            // The list and the slices; the pass that gives the slices their room also counts what
            // it drops.
            transparent_count: compute(
                device,
                v,
                shaders::order_transparent,
                "transparent_count",
                &[WRITE, WRITE],
            )?,
            transparent_sum: compute(
                device,
                v,
                shaders::order_transparent,
                "transparent_sum",
                &[WRITE, WRITE],
            )?,
            transparent_place: compute(
                device,
                v,
                shaders::order_transparent,
                "transparent_place",
                &[WRITE, WRITE, WRITE],
            )?,
            transparent_scatter: compute(
                device,
                v,
                shaders::order_transparent,
                "transparent_scatter",
                &[WRITE, WRITE],
            )?,
            sort_transparent: compute(
                device,
                v,
                shaders::sort_transparent,
                "transparent_sort",
                &[WRITE, READ, READ],
            )?,
            resolve: compute(
                device,
                v,
                shaders::resolve,
                "resolve",
                &[
                    UNIFORM,
                    sampled(SampleType::Uint),
                    READ,
                    READ,
                    READ,
                    READ,
                    READ,
                    READ,
                    storage_texture(TextureFormat::Rgba8Unorm),
                    storage_texture(TextureFormat::Rgba16Float),
                    storage_texture(TextureFormat::Rgba16Float),
                    READ,
                    BindingKind::SampledTexture {
                        sample_type: SampleType::Float,
                        dimension: ViewDimension::D2Array,
                    },
                    BindingKind::Sampler(SamplerKind::Filtering),
                ],
            )?,
            pick: compute(
                device,
                v,
                shaders::pick,
                "pick",
                &[
                    sampled(SampleType::Uint),
                    sampled(SampleType::Depth),
                    READ,
                    WRITE,
                ],
            )?,
            highlight: render(
                device,
                v,
                RenderDesc {
                    shader: shaders::highlight,
                    vertex: "fullscreen",
                    fragment: Some("highlight"),
                    stages: FS,
                    kinds: &[sampled(SampleType::Uint), READ, READ, READ],
                    target: TextureFormat::Rgba16Float,
                    depth: None,
                    cull: CullMode::None,
                    blend: BlendMode::PremultipliedAlpha,
                    fragment_from: None,
                },
            )?,
            lighting: compute(
                device,
                v,
                shaders::lighting,
                "lighting",
                &lighting_kinds(&[], false),
            )?,
            lighting_scene_shadowed: {
                let maps = vec![sampled(SampleType::Depth); SHADOW_CASCADES];
                let kinds = lighting_kinds(&maps, true);
                compute(
                    device,
                    v,
                    shaders::lighting_scene_shadowed,
                    "lighting",
                    &kinds,
                )?
            },
            ao: compute(
                device,
                v,
                shaders::ao,
                "ao",
                &[
                    UNIFORM,
                    UNIFORM,
                    sampled(SampleType::Depth),
                    sampled(SampleType::UnfilterableFloat),
                    storage_texture(TextureFormat::R32Float),
                ],
            )?,
            ao_blur: compute(
                device,
                v,
                shaders::ao_blur,
                "ao_blur",
                &[
                    UNIFORM,
                    sampled(SampleType::Depth),
                    sampled(SampleType::UnfilterableFloat),
                    sampled(SampleType::UnfilterableFloat),
                    storage_texture(TextureFormat::R32Float),
                ],
            )?,
            overlay_depth: {
                let (module, layout, pipeline_layout) = v.layouts(
                    device,
                    shaders::overlay_depth,
                    FS,
                    &[UNIFORM, sampled(SampleType::Depth)],
                )?;
                let pipeline = device.create_render_pipeline(&RenderPipelineDesc {
                    layout: pipeline_layout,
                    vertex: ShaderEntry::new(module, "fullscreen"),
                    vertex_buffers: vec![],
                    fragment: Some(ShaderEntry::new(module, "overlay_depth")),
                    color_targets: vec![],
                    primitive: PrimitiveState {
                        cull: CullMode::None,
                        ..PrimitiveState::default()
                    },
                    depth: Some(DepthState {
                        format: TextureFormat::Depth32Float,
                        write: true,
                        compare: CompareFn::Always,
                    }),
                })?;
                (layout, pipeline)
            },
            upscale: render(
                device,
                v,
                RenderDesc {
                    shader: shaders::upscale,
                    vertex: "fullscreen",
                    fragment: Some("upscale"),
                    stages: FS,
                    kinds: &[UNIFORM, sampled(SampleType::Float)],
                    target: OUTPUT_FORMAT,
                    depth: None,
                    cull: CullMode::None,
                    blend: BlendMode::Replace,
                    fragment_from: None,
                },
            )?,
            tonemap: render(
                device,
                v,
                RenderDesc {
                    shader: shaders::tonemap,
                    vertex: "fullscreen",
                    fragment: Some("tonemap"),
                    stages: FS,
                    kinds: &[
                        UNIFORM,
                        sampled(SampleType::Float),
                        sampled(SampleType::Float),
                        sampled(SampleType::Float),
                        sampled(SampleType::Uint),
                        READ,
                        READ,
                        READ,
                        UNIFORM,
                        sampled(SampleType::Float),
                        sampled(SampleType::UnfilterableFloat),
                        sampled(SampleType::UnfilterableFloat),
                        BindingKind::SampledTexture {
                            sample_type: SampleType::UnfilterableFloat,
                            dimension: ViewDimension::D2Array,
                        },
                        READ,
                        sampled(SampleType::UnfilterableFloat),
                    ],
                    target: OUTPUT_FORMAT,
                    depth: None,
                    cull: CullMode::None,
                    blend: BlendMode::Replace,
                    fragment_from: None,
                },
            )?,
        })
    }
}

/// The offscreen image every frame is tonemapped into; the window shows a copy of it.
#[derive(Clone, Copy)]
struct Output {
    texture: TextureHandle,
    view: TextureViewHandle,
    desc: TextureDesc,
    /// False until the first frame wrote it.
    written: bool,
}

impl Output {
    fn import(&self, graph: &mut RenderGraph) -> luna_render_graph::TextureId {
        let rest = ResourceState::ShaderRead(FS);
        let initial = if self.written {
            rest
        } else {
            ResourceState::Undefined
        };
        graph.import_texture("output", self.texture, self.desc, initial, rest)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct FrameCamera {
    pub entity: Entity,
    pub pose: GlobalTransform,
    pub settings: Camera,
    pub clip_from_world: Mat4,
}

/// The cascade maps, kept between frames so a still scene does not redraw what has not moved.
#[derive(Clone, Copy)]
struct ShadowMaps {
    /// One map for each of the `count` cascades; the places past them repeat the last one.
    textures: [TextureHandle; SHADOW_CASCADES],
    count: usize,
    desc: TextureDesc,
}

impl ShadowMaps {
    /// Where the maps rest between frames: the lighting pass reads them.
    const REST: ResourceState = ResourceState::ShaderRead(CS);

    /// `drawn` is whether any earlier frame put depth in; until one has, the first barrier has to
    /// start from nothing rather than from the state the texture rests in.
    fn import(&self, graph: &mut RenderGraph<'static>, index: usize, drawn: bool) -> TextureId {
        let initial = if drawn {
            Self::REST
        } else {
            ResourceState::Undefined
        };
        graph.import_texture(
            SHADOW_MAP_NAMES[index],
            self.textures[index],
            self.desc,
            initial,
            Self::REST,
        )
    }
}

/// How many tiles the shadow atlas holds.
const ATLAS_TILES: usize = (shaders::ATLAS_COLUMNS * shaders::ATLAS_ROWS) as usize;

/// The local lights' shadow atlas: one depth texture of the renderer's, which every view of a frame
/// reads, cut into tiles of `ATLAS_TILE` texels a side, `ATLAS_COLUMNS` across and `ATLAS_ROWS`
/// down. Each shadow-casting spot a view sees holds a tile, and each point light a block of six,
/// while it ranks inside the budget, and keeps the same tiles (`Lights::assign_tiles`), so what is
/// drawn into a tile is kept between frames and drawn again only when what it was drawn from
/// changed.
struct ShadowAtlas {
    /// Held while a light holds a tile.
    texture: Option<TextureHandle>,
    /// Whether the texture was made this frame, so it holds nothing yet.
    fresh: bool,
    /// The light holding each tile: a point light holds the six of its block.
    holders: [Option<(Entity, crate::views::Kind)>; ATLAS_TILES],
    /// Each tile's view block, which its cull chain and its draw read, and what the tile was drawn
    /// with; none for a tile that holds nothing.
    views: Vec<(GpuBuffer, Option<ViewGpu>)>,
    /// The tiles this frame draws.
    redraw: Vec<usize>,
    /// The counters and indirect arguments every tile's cull chain uses in turn.
    counters: GpuBuffer,
    args: GpuBuffer,
    /// Casters a view sees that hold no tile.
    left_out: u32,
}

impl ShadowAtlas {
    const DESC: TextureDesc = TextureDesc {
        format: TextureFormat::Depth32Float,
        dimension: TextureDimension::D2,
        width: shaders::ATLAS_COLUMNS * shaders::ATLAS_TILE,
        height: shaders::ATLAS_ROWS * shaders::ATLAS_TILE,
        depth_or_layers: 1,
        mip_count: 1,
        usage: TextureUsage::RENDER_TARGET.union(TextureUsage::SAMPLED),
    };
    /// Where it rests between frames: the lighting pass reads it.
    const REST: ResourceState = ResourceState::ShaderRead(CS);

    fn new(device: &mut Device) -> Result<Self> {
        let storage = BufferUsage::STORAGE | BufferUsage::COPY_SRC;
        let mut views = vec![];
        for _ in 0..ATLAS_TILES {
            let block = GpuBuffer::new(device, size_of::<ViewGpu>() as u64, BufferUsage::UNIFORM)?;
            views.push((block, None));
        }
        Ok(ShadowAtlas {
            texture: None,
            fresh: false,
            holders: [None; ATLAS_TILES],
            views,
            redraw: vec![],
            counters: GpuBuffer::new(device, 128, storage)?,
            args: GpuBuffer::new(device, 176, storage | BufferUsage::INDIRECT)?,
            left_out: 0,
        })
    }

    /// Holds the texture while a light holds a tile, writes the view block of each tile that is
    /// held, and lists the tiles to draw: those whose light, or level of detail, changed since they
    /// were drawn, and every one whose frustum something `moved` in, as the cascades are kept.
    /// `lights` carry their tiles; `template` is the block every tile's starts from.
    fn prepare(
        &mut self,
        device: &mut Device,
        lights: &[LightGpu],
        template: &ViewGpu,
        moved: &Moved,
    ) -> Result<()> {
        let held = self.holders.iter().any(Option::is_some);
        self.fresh = false;
        match (held, self.texture) {
            (true, None) => {
                self.texture = Some(device.create_texture(&Self::DESC)?);
                self.fresh = true;
                self.views.iter_mut().for_each(|v| v.1 = None);
            }
            (false, Some(texture)) => {
                device.destroy(texture)?;
                self.texture = None;
            }
            _ => {}
        }
        // A tile nobody holds keeps nothing: whoever takes it next draws it.
        for (holder, view) in self.holders.iter().zip(&mut self.views) {
            if holder.is_none() {
                view.1 = None;
            }
        }
        self.redraw.clear();
        // shortcut: an instance, a mesh or a material row written redraws every held tile; test
        // what was written against each tile's frustum, as a dynamic mesh is, when scenes with
        // many tiles and moving objects show the cost.
        for light in lights.iter().filter(|l| l.shadow[3] > 0.0) {
            let first = light.shadow[3] as usize - 1;
            let faces = if light.is_spot() { 1 } else { 6 };
            for (face, offset) in shaders::POINT_FACE_TILES[..faces].iter().enumerate() {
                let tile = first + offset;
                let block = tile_view(light, face, template);
                let (buffer, drawn) = &mut self.views[tile];
                if moved.reaches(&block.planes.map(Vec4::from_array)) || *drawn != Some(block) {
                    self.redraw.push(tile);
                }
                if *drawn != Some(block) {
                    buffer.write(device, bytemuck::bytes_of(&block))?;
                    *drawn = Some(block);
                }
            }
        }
        self.redraw.sort_unstable();
        Ok(())
    }

    fn import(&self, graph: &mut RenderGraph<'static>) -> Option<TextureId> {
        let initial = match self.fresh {
            true => ResourceState::Undefined,
            false => Self::REST,
        };
        let texture = self.texture?;
        Some(graph.import_texture("shadow_atlas", texture, Self::DESC, initial, Self::REST))
    }

    /// Tiles held.
    fn held(&self) -> u32 {
        self.holders.iter().filter(|h| h.is_some()).count() as u32
    }
}

/// The view block a local light's tile `face` is drawn with, and its casters culled with: the
/// light's projection and the planes of its frustum, out to its range; its level of detail cut
/// from the light, for a tile's texels across its field of view; the sun's chain's switches,
/// budgets and lists.
fn tile_view(light: &LightGpu, face: usize, template: &ViewGpu) -> ViewGpu {
    let (forward, tan_half) = shadow_face(light, face);
    let projection = shadow_face_matrix(light, forward, tan_half);
    let tile = shaders::ATLAS_TILE as f32;
    ViewGpu {
        clip_from_world: projection.to_cols_array(),
        planes: frustum_planes(&projection).map(|p| p.to_array()),
        eye: [
            light.position[0],
            light.position[1],
            light.position[2],
            SPOT_NEAR,
        ],
        viewport: [tile, tile, tile / (2.0 * tan_half), template.viewport[3]],
        tile_reach: light.color[3].max(0.1),
        ..*template
    }
}

/// The sky prefiltered into six cube faces with a mip chain. The prefilter reads nothing of a
/// camera, so the views of a frame share one texture, and it is made again only when what it was
/// made from changes.
struct Sky {
    texture: TextureHandle,
    /// What the texture holds; none until a frame has written it.
    key: Option<SkyKey>,
    /// Whether the texture held nothing when the last frame was planned, which is the state that
    /// frame's graph finds it in.
    fresh: bool,
}

impl Sky {
    const DESC: TextureDesc = TextureDesc {
        format: TextureFormat::Rgba16Float,
        dimension: TextureDimension::D2,
        width: shaders::SKY_FACE_SIZE,
        height: shaders::SKY_FACE_SIZE,
        depth_or_layers: shaders::SKY_FACES,
        mip_count: shaders::SKY_MIPS,
        usage: TextureUsage::STORAGE.union(TextureUsage::SAMPLED),
    };
    /// Where it rests between frames: the lighting pass reads it.
    const REST: ResourceState = ResourceState::ShaderRead(CS);

    fn import(&self, graph: &mut RenderGraph) -> TextureId {
        let initial = match self.fresh {
            true => ResourceState::Undefined,
            false => Self::REST,
        };
        graph.import_texture("sky_faces", self.texture, Self::DESC, initial, Self::REST)
    }
}

/// The probes' captured faces: one array, six layers a slot (layer = slot x 6 + face), each with
/// its chain of prefiltered mips. Made when the first probe appears and kept: 128 x 128 faces of
/// four half floats with 8 mips are 1 MiB a slot, 8 MiB for the eight.
struct ProbeFaces {
    texture: TextureHandle,
    /// Whether no frame has run with it yet.
    fresh: bool,
}

impl ProbeFaces {
    const DESC: TextureDesc = TextureDesc {
        format: TextureFormat::Rgba16Float,
        dimension: TextureDimension::D2,
        width: shaders::PROBE_FACE_SIZE,
        height: shaders::PROBE_FACE_SIZE,
        depth_or_layers: 6 * PROBE_SLOTS as u32,
        mip_count: shaders::PROBE_MIPS,
        usage: TextureUsage::STORAGE
            .union(TextureUsage::SAMPLED)
            .union(TextureUsage::COPY_DST),
    };

    fn import(&self, graph: &mut RenderGraph) -> TextureId {
        let initial = match self.fresh {
            true => ResourceState::Undefined,
            false => Sky::REST,
        };
        graph.import_texture("probe_faces", self.texture, Self::DESC, initial, Sky::REST)
    }
}

/// Where a capture view looks from: the turn of a camera drawing face `face` of a cube, whose
/// axes the shaders' `face_basis` holds as columns (right, up, the way it looks).
fn face_turn(face: u32) -> glam::Quat {
    let (right, up, forward) = match face {
        0 => (Vec3::Z, Vec3::Y, Vec3::X),
        1 => (Vec3::NEG_Z, Vec3::Y, Vec3::NEG_X),
        2 => (Vec3::X, Vec3::Z, Vec3::Y),
        3 => (Vec3::X, Vec3::NEG_Z, Vec3::NEG_Y),
        4 => (Vec3::NEG_X, Vec3::Y, Vec3::Z),
        _ => (Vec3::X, Vec3::Y, Vec3::NEG_Z),
    };
    glam::Quat::from_mat3(&glam::Mat3::from_cols(right, up, -forward))
}

/// Everything the sky's colour in a direction is computed from, which is everything the
/// prefilter reads: a view whose key differs from the texture's makes the sky again. None of it
/// belongs to a view, so the views of a frame agree, and a sky whose clouds drift differs every
/// frame and is made once in each.
#[derive(Clone, Copy, PartialEq)]
struct SkyKey {
    zenith: [f32; 4],
    horizon: [f32; 4],
    clouds: [f32; 4],
    sun_direction: [f32; 4],
    sun_colour: [f32; 4],
}

impl SkyKey {
    fn of(view: &ViewGpu) -> Self {
        SkyKey {
            zenith: view.sky,
            horizon: view.horizon,
            clouds: view.clouds,
            sun_direction: view.sun_direction,
            sun_colour: view.sun_colour,
        }
    }
}

/// The depth pyramid occlusion culling tests against: R32Float, half the output size at mip 0,
/// down to 1 x 1. Between frames it holds the last frame's depth.
#[derive(Clone, Copy)]
struct Hzb {
    texture: TextureHandle,
    desc: TextureDesc,
    /// False until a frame put it in its resting state.
    written: bool,
    /// Holds the depth of the previous frame (seen with `Gpu::prev_clip_from_world`).
    valid: bool,
}

impl Hzb {
    const REST: ResourceState = ResourceState::ShaderRead(CS);

    fn import(&self, graph: &mut RenderGraph) -> TextureId {
        let initial = if self.written {
            Self::REST
        } else {
            ResourceState::Undefined
        };
        graph.import_texture("hzb", self.texture, self.desc, initial, Self::REST)
    }

    fn mip_size(&self, mip: u32) -> (u32, u32) {
        (
            (self.desc.width >> mip).max(1),
            (self.desc.height >> mip).max(1),
        )
    }
}

/// The post-process block one view renders with, as the effects' shaders read it: the resolved
/// settings of the view, so every effect reads the same numbers.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug, Pod, Zeroable)]
pub(crate) struct PostFxGpu {
    /// Bloom intensity (0 turns it off), luminance threshold, threshold knee, highlight clamp.
    pub bloom: [f32; 4],
    /// Base mip mix, high mip mix, mip 0 width, mip count.
    pub bloom_mips: [f32; 4],
    /// The artist's exposure in EV, tone mapping mode, how much of the eye's adapted exposure the
    /// view takes (0 to 1), 1 when the image is balanced or graded at all and 0 when it is not.
    pub tone: [f32; 4],
    /// What the white balance multiplies the image by, and the vignette's intensity.
    pub white: [f32; 4],
    /// Vignette shape, film grain, grain particle size as a share of the frame's height, grain
    /// speed.
    pub artifacts: [f32; 4],
    /// Chromatic aberration (how far red and blue are read apart at the frame's edge, as a share
    /// of its height), screen fade, time in seconds, the reflection sample's index (0 when
    /// reflections do not sample).
    pub lens: [f32; 4],
    /// Shadow range, with the grade of the whole image folded in: saturation, contrast, gamma, gain.
    pub shadows: [f32; 4],
    /// Shadow range: offset, luma where shadows end, ambient occlusion strength, its radius.
    pub shadows_end: [f32; 4],
    /// Midtone range, folded the same way: saturation, contrast, gamma, gain.
    pub midtones: [f32; 4],
    /// Midtone range: offset, then unused.
    pub midtones_extra: [f32; 4],
    /// Highlight range, folded the same way: saturation, contrast, gamma, gain.
    pub highlights: [f32; 4],
    /// Highlight range: offset, luma where highlights start, unused, unused.
    pub highlights_start: [f32; 4],
    /// Depth of field, in meters from the eye: where the sharp region starts and where it ends,
    /// how long the near transition is and how long the far one is.
    pub dof: [f32; 4],
    /// Depth of field's widest blur radius as a share of the frame's height (0 turns it off), then
    /// unused.
    pub dof_blur: [f32; 4],
    /// What the motion since the last frame is multiplied by to give the smear (0 turns motion
    /// blur off), the longest smear as a share of the frame's height, whether the temporal
    /// history is valid, how much of it to keep.
    pub motion: [f32; 4],
    /// Reflection strength (0 turns it off), how far a ray reaches, the roughness it stops at,
    /// how much of the previous frame's reflection to keep.
    pub reflections: [f32; 4],
    /// Eye adaptation: the lowest and the highest exposure in EV it reaches, and how far towards
    /// its target this frame steps while the scene got brighter and while it got darker, as speed
    /// times seconds.
    pub adaptation: [f32; 4],
    /// How much of the grading table the tone map mixes in (0 none), then unused.
    pub grading_lut: [f32; 4],
}

/// A blackbody's colour at a temperature in kelvin, from Helland's fit: red is at full below
/// 6600 K and blue at full above it, and green runs between the two.
fn kelvin_rgb(temp: f32) -> [f32; 3] {
    let t = temp / 100.0;
    let r = match t > 66.0 {
        true => 329.698_73 * (t - 60.0).powf(-0.133_204_76),
        false => 255.0,
    };
    let g = match t > 66.0 {
        true => 288.122_17 * (t - 60.0).powf(-0.075_514_85),
        false => 99.470_8 * t.ln() - 161.119_57,
    };
    let b = match t {
        t if t >= 66.0 => 255.0,
        t if t > 19.0 => 138.517_73 * (t - 10.0).ln() - 305.044_8,
        _ => 0.0,
    };
    [r, g, b].map(|c| c.clamp(0.0, 255.0) / 255.0)
}

/// What the white balance multiplies the image by. `temp` and `tint` are the white the image is
/// balanced for, as the settings are in Flax and Unreal: the colour of the light that should come
/// out white. Balancing for a hotter, bluer light warms the image, for a cooler one cools it, and
/// for a greener one (a positive tint) leans it magenta. The default's own colour over itself
/// makes 6500 K with no tint exactly one. Below 2000 K the fit has no blue left to divide by.
fn white_balance(temp: f32, tint: f32) -> [f32; 3] {
    let tint = tint.clamp(-1.0, 1.0);
    let lean = [1.0 - 0.5 * tint, 1.0, 1.0 - 0.5 * tint];
    let neutral = kelvin_rgb(6500.0);
    let white = kelvin_rgb(temp.clamp(2000.0, 40000.0));
    std::array::from_fn(|i| neutral[i] / (white[i] * lean[i]))
}

/// What the temporal effects of a view have to work with this frame: each one's history, and the
/// frame's index, which the sampling effects seed their noise with.
#[derive(Clone, Copy)]
struct Temporal {
    /// Temporal anti-aliasing has a resolved frame to blend with.
    antialiasing: bool,
    /// Reflections have a frame to blend with.
    reflections: bool,
    frame: u32,
    /// How many seconds of the scene's clock lie between the last frame and this one.
    seconds: f32,
}

impl PostFxGpu {
    /// The block of a view whose bloom chain starts at `bloom_width` and is `mips` long, `dt`
    /// seconds after the frame before.
    fn new(
        fx: &PostFx,
        bloom_width: u32,
        mips: u32,
        time: f32,
        dt: f32,
        temporal: Temporal,
    ) -> PostFxGpu {
        let PostFx {
            bloom,
            exposure,
            tone_mapping,
            grading: g,
            artifacts,
            depth_of_field: dof,
            motion_blur,
            antialiasing: _,
            ambient_occlusion: ao,
            reflections,
        } = fx;
        // The grade of the whole image is multiplied into each tonal range here, and its offset
        // added, as Flax does: the shader then corrects each range once, and a gain over the whole
        // image cannot move a pixel from one range into another.
        let range = |saturation: f32, contrast: f32, gamma: f32, gain: f32| {
            [
                g.saturation * saturation,
                g.contrast * contrast,
                g.gamma * gamma,
                g.gain * gain,
            ]
        };
        let ranges = [
            range(
                g.saturation_shadows,
                g.contrast_shadows,
                g.gamma_shadows,
                g.gain_shadows,
            ),
            range(
                g.saturation_midtones,
                g.contrast_midtones,
                g.gamma_midtones,
                g.gain_midtones,
            ),
            range(
                g.saturation_highlights,
                g.contrast_highlights,
                g.gamma_highlights,
                g.gain_highlights,
            ),
        ];
        let offsets =
            [g.offset_shadows, g.offset_midtones, g.offset_highlights].map(|o| g.offset + o);
        let white = white_balance(tone_mapping.white_temp, tone_mapping.white_tint);
        // A look that changes nothing is skipped in the shader instead of being computed.
        let graded = white != [1.0; 3] || ranges != [[1.0; 4]; 3] || offsets != [0.0; 3];
        PostFxGpu {
            bloom: [
                bloom.bloom_intensity.max(0.0),
                bloom.bloom_threshold,
                bloom.bloom_threshold_knee.max(0.0),
                bloom.bloom_clamp.max(0.0),
            ],
            bloom_mips: [
                bloom.bloom_base_mix,
                bloom.bloom_high_mix,
                bloom_width.max(1) as f32,
                mips.max(1) as f32,
            ],
            tone: [
                exposure.exposure,
                tone_mapping.tonemap as f32,
                // Apart from the artist's exposure: the bloom's threshold is a level of the
                // adapted scene, so this one is applied before it and that one after. As much of
                // the adaptation as `auto_exposure` says, so a volume fades it in.
                exposure.auto_exposure.clamp(0.0, 1.0),
                graded as u8 as f32,
            ],
            white: [
                white[0],
                white[1],
                white[2],
                artifacts.vignette.clamp(0.0, 1.0),
            ],
            artifacts: [
                artifacts.vignette_shape,
                artifacts.grain.max(0.0),
                artifacts.grain_size.max(0.0),
                artifacts.grain_speed,
            ],
            // The grain needs the clock; the frame writes the block again when it moves.
            lens: [
                artifacts.chromatic_aberration.max(0.0),
                artifacts.fade.clamp(0.0, 1.0),
                if artifacts.grain > 0.0 { time } else { 0.0 },
                // A fresh sample every frame while reflections average over frames: the resolve
                // averages them, and a block that never changed would sample one direction
                // forever. Counted from 1 and wrapped while a float still holds it exactly; 0 says
                // nothing averages, and the ray then follows the mirror direction every frame.
                if reflections.reflections > 0.0 && reflections.reflection_temporal > 0.0 {
                    (1 + temporal.frame % 0xffff) as f32
                } else {
                    0.0
                },
            ],
            shadows: ranges[0],
            shadows_end: [
                offsets[0],
                g.shadows_max.max(1e-3),
                ao.ambient_occlusion.clamp(0.0, 1.0),
                ao.ao_radius.max(1e-3),
            ],
            midtones: ranges[1],
            midtones_extra: [offsets[1], 0.0, 0.0, 0.0],
            highlights: ranges[2],
            highlights_start: [offsets[2], g.highlights_min.clamp(0.0, 1.0), 0.0, 0.0],
            dof: [
                (dof.dof_focus - 0.5 * dof.dof_region.max(0.0)).max(0.0),
                dof.dof_focus.max(0.0) + 0.5 * dof.dof_region.max(0.0),
                dof.dof_near.max(1e-3),
                dof.dof_far.max(1e-3),
            ],
            dof_blur: [dof.dof_blur.max(0.0), 0.0, 0.0, 0.0],
            motion: [
                // The shutter stays open `motion_blur` seconds, so the smear is the motion per
                // second times that, whatever the frame rate.
                motion_blur.motion_blur.max(0.0) / temporal.seconds,
                motion_blur.motion_blur_max.max(0.0),
                // Whether the resolve has a history to read, and how much of it to keep.
                temporal.antialiasing as u8 as f32,
                TAA_HISTORY,
            ],
            reflections: [
                reflections.reflections.clamp(0.0, 1.0),
                reflections.reflection_distance.max(0.1),
                reflections.reflection_roughness.clamp(0.0, 1.0),
                // How much of the last frame's reflection to keep, and nothing at all when there is
                // no frame to keep.
                match temporal.reflections {
                    true => reflections.reflection_temporal.clamp(0.0, 0.95),
                    false => 0.0,
                },
            ],
            // The steps change every frame, so they are left out while nothing adapts and the block
            // stays unwritten.
            adaptation: match exposure.auto_exposure > 0.0 {
                true => [
                    exposure.exposure_min.min(exposure.exposure_max),
                    exposure.exposure_min.max(exposure.exposure_max),
                    exposure.adapt_to_bright.max(0.0) * dt,
                    exposure.adapt_to_dark.max(0.0) * dt,
                ],
                false => [0.0; 4],
            },
            grading_lut: [g.grading_lut_weight.clamp(0.0, 1.0), 0.0, 0.0, 0.0],
        }
    }

    /// Whether this view collects a bloom chain at all.
    fn blooms(&self) -> bool {
        self.bloom[0] > 0.0
    }
}

#[cfg(test)]
mod post_fx_block_tests {
    use super::*;
    use crate::{ColorGradingSettings, ExposureSettings, ReflectionSettings, ToneMappingSettings};
    use luna_ecs::Registry;

    /// Settings the CPU acts on itself (which passes a frame records, the table the tone map
    /// binds), and the two the view block carries to the passes after the tone map.
    const NOT_IN_THE_BLOCK: [&str; 4] = ["antialiasing", "grading_lut", "sharpen", "lens_flare"];

    fn block(fx: &PostFx, frame: u32) -> PostFxGpu {
        let temporal = Temporal {
            antialiasing: true,
            reflections: true,
            frame,
            seconds: 1.0 / 60.0,
        };
        PostFxGpu::new(fx, 48, 3, 2.0, 1.0, temporal)
    }

    /// The settings `values` names, by name, whatever their group, on top of zeros.
    fn written(values: &serde_json::Value) -> PostFx {
        let mut registry = Registry::new();
        let holder = registry.singleton(crate::RENDERER);
        PostFx::NEUTRAL.insert(&mut registry, holder);
        for desc in PostFx::descriptors() {
            let id = registry.component_id_by_name(&desc.name).unwrap();
            let fields: serde_json::Map<_, _> = (values.as_object().unwrap().iter())
                .filter(|(k, _)| desc.fields.iter().any(|f| f.name == **k))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let mut bytes = vec![0u8; desc.size as usize];
            luna_app::reflect::write(&mut registry, &desc, &fields.into(), &mut bytes).unwrap();
            registry.insert_raw(holder, &[(id, &bytes)]).unwrap();
        }
        crate::post_fx::post_fx_defaults(&registry)
    }

    #[test]
    fn every_setting_an_effect_reads_changes_the_block_and_no_other_does() {
        // Every number at 0.6 and every switch off: inside every limit the block applies, so a
        // step to 1.7 or to on moves whatever lane the setting reaches. The white's temperature,
        // held to 2000 K and above, is ten thousand times that.
        let kelvin = |v: f64| serde_json::json!(v * 10000.0);
        let mut base = PostFx::NEUTRAL.to_json();
        for (name, value) in base.as_object_mut().unwrap() {
            let settled = match &*value {
                _ if name == "white_temp" => kelvin(0.6),
                // An entity: none.
                v if v.is_u64() || v.is_null() => serde_json::json!(0),
                _ => serde_json::json!(0.6),
            };
            *value = settled;
        }
        let before = block(&written(&base), 7);
        let names: Vec<String> = base.as_object().unwrap().keys().cloned().collect();
        let settings: usize = (PostFx::descriptors().iter())
            .map(|d| d.fields.len() / 2)
            .sum();
        assert_eq!(names.len(), settings, "every setting of every group");
        for name in names {
            let mut changed = base.clone();
            changed[&name] = match &base[&name] {
                _ if name == "white_temp" => kelvin(1.7),
                v if v.is_u64() || v.is_null() => serde_json::json!(1),
                _ => serde_json::json!(1.7),
            };
            let reaches = block(&written(&changed), 7) != before;
            assert_eq!(
                reaches,
                !NOT_IN_THE_BLOCK.contains(&name.as_str()),
                "`{name}` and the block the shaders read"
            );
        }
    }

    #[test]
    fn a_neutral_block_asks_for_no_grading_and_any_grading_setting_asks_for_it() {
        let neutral = PostFx::NEUTRAL;
        assert_eq!(block(&neutral, 0).tone[3], 0.0);
        let grading = |g: ColorGradingSettings| PostFx {
            grading: g,
            ..neutral
        };
        let n = ColorGradingSettings::NEUTRAL;
        let graded = [
            grading(ColorGradingSettings {
                saturation: 0.5,
                ..n
            }),
            grading(ColorGradingSettings { offset: 0.1, ..n }),
            grading(ColorGradingSettings {
                gamma_shadows: 2.0,
                ..n
            }),
            grading(ColorGradingSettings {
                contrast_midtones: 1.5,
                ..n
            }),
            grading(ColorGradingSettings {
                gain_highlights: 0.5,
                ..n
            }),
        ];
        for settings in graded {
            assert_eq!(block(&settings, 0).tone[3], 1.0, "{settings:?}");
        }
        // The cutoffs between the ranges grade nothing by themselves.
        let cut = grading(ColorGradingSettings {
            shadows_max: 0.3,
            highlights_min: 0.7,
            ..n
        });
        assert_eq!(block(&cut, 0).tone[3], 0.0);
    }

    #[test]
    fn the_block_takes_as_much_of_the_adapted_exposure_as_the_settings_ask_for() {
        let with = |auto_exposure: f32| {
            let settings = PostFx {
                exposure: ExposureSettings {
                    auto_exposure,
                    ..ExposureSettings::NEUTRAL
                },
                ..PostFx::NEUTRAL
            };
            block(&settings, 0).tone[2]
        };
        assert_eq!(with(0.0), 0.0);
        assert_eq!(with(1.0), 1.0);
        assert_eq!(with(0.5), 0.5);
        assert_eq!(with(3.0), 1.0, "an amount above one is all of it");
    }

    #[test]
    fn the_adaptation_lane_holds_the_limits_in_order_and_this_frames_steps() {
        let exposure = ExposureSettings {
            auto_exposure: 1.0,
            exposure_min: 4.0,
            exposure_max: -3.0,
            adapt_to_bright: 3.0,
            adapt_to_dark: 10.0,
            ..ExposureSettings::NEUTRAL
        };
        let temporal = Temporal {
            antialiasing: false,
            reflections: false,
            frame: 0,
            seconds: 1.0 / 60.0,
        };
        let at = |exposure: ExposureSettings, dt: f32| {
            let settings = PostFx {
                exposure,
                ..PostFx::NEUTRAL
            };
            PostFxGpu::new(&settings, 48, 3, 0.0, dt, temporal).adaptation
        };
        // Limits given the other way round still bound the exposure.
        assert_eq!(at(exposure, 0.5), [-3.0, 4.0, 1.5, 5.0]);
        assert_eq!(
            at(exposure, 0.0)[2..],
            [0.0; 2],
            "the first frame steps nowhere"
        );
        // Off, the lane stays the same from frame to frame, so the block is not written again.
        let off = ExposureSettings {
            auto_exposure: 0.0,
            ..exposure
        };
        assert_eq!(at(off, 0.5), at(off, 0.25));
    }

    #[test]
    fn the_white_balance_reaches_the_block_as_what_it_multiplies_the_image_by() {
        let with = |white_temp: f32, white_tint: f32| {
            let temporal = Temporal {
                antialiasing: false,
                reflections: false,
                frame: 0,
                seconds: 1.0 / 60.0,
            };
            let settings = PostFx {
                tone_mapping: ToneMappingSettings {
                    white_temp,
                    white_tint,
                    ..ToneMappingSettings::NEUTRAL
                },
                ..PostFx::NEUTRAL
            };
            PostFxGpu::new(&settings, 48, 3, 0.0, 0.0, temporal)
        };
        let neutral = with(6500.0, 0.0);
        assert_eq!(neutral.white[..3], [1.0; 3], "the neutral white is exact");
        assert_eq!(neutral.tone[3], 0.0, "and asks for no pass over the image");
        // Balanced for a hotter light the image warms: red up against blue.
        let warm = with(12000.0, 0.0);
        assert!(warm.white[0] > warm.white[2], "{:?}", warm.white);
        assert_eq!(warm.tone[3], 1.0);
        // Balanced for a greener one it leans magenta: red and blue up against green.
        let magenta = with(6500.0, 1.0);
        assert_eq!(magenta.white[..3], [2.0, 1.0, 2.0]);
    }

    #[test]
    fn the_master_grade_is_folded_into_each_tonal_range() {
        let settings = PostFx {
            grading: ColorGradingSettings {
                saturation: 0.5,
                contrast: 1.5,
                gamma: 2.0,
                gain: 4.0,
                offset: 0.1,
                saturation_shadows: 0.5,
                contrast_midtones: 2.0,
                gamma_highlights: 0.5,
                gain_shadows: 0.5,
                offset_midtones: 0.2,
                ..ColorGradingSettings::NEUTRAL
            },
            ..PostFx::NEUTRAL
        };
        let b = block(&settings, 0);
        assert_eq!(b.shadows, [0.25, 1.5, 2.0, 2.0]);
        assert_eq!(b.midtones, [0.5, 3.0, 2.0, 4.0]);
        assert_eq!(b.highlights, [0.5, 1.5, 1.0, 4.0]);
        assert_eq!(b.shadows_end[0], 0.1);
        assert_eq!(b.midtones_extra[0], 0.1 + 0.2);
        assert_eq!(b.highlights_start[0], 0.1);
    }

    #[test]
    fn the_reflection_sample_index_still_changes_every_frame_after_days_of_frames() {
        let with = |reflection_temporal: f32| PostFx {
            reflections: ReflectionSettings {
                reflections: 1.0,
                reflection_temporal,
                ..ReflectionSettings::NEUTRAL
            },
            ..PostFx::NEUTRAL
        };
        let sampling = with(0.9);
        // Past 2^24 a float no longer holds every whole number.
        let late = 1 << 25;
        assert_ne!(
            block(&sampling, late).lens[3],
            block(&sampling, late + 1).lens[3]
        );
        // With nothing averaging the frames there is no sample to index.
        let still = with(0.0);
        assert_eq!(block(&still, late).lens[3], 0.0);
        assert_ne!(block(&sampling, 0).lens[3], 0.0);
    }
}

/// The sun's view of everything a camera can see between `range.0` and `range.1` meters from the
/// eye: an orthographic box around the smallest sphere on the view's axis that holds that part of
/// the view. The sphere's size comes from the range and the lens alone, so the map covers the same
/// ground however the camera turns, and its texels lie still on the world while the camera moves.
fn scene_shadow_view(
    sun: Vec3,
    eye: Vec3,
    clip_from_world: &Mat4,
    range: (f32, f32),
    // The side of the map, in texels.
    size: u32,
) -> crate::debug_draw::ShadowView {
    let (from, to) = (range.0.max(0.0), range.1);
    // The lens is read off the matrix's rows, which hold no position: a ray unprojected from a
    // camera far from the world's origin is too coarse to give the same sphere twice. The last
    // row is the view's axis, and the first two are as long as the view is narrow across and up.
    // shortcut: the lens is taken as centred on its axis, which every camera's is; an off-centre
    // projection needs the widest of its four corners instead.
    let row = |i: usize| clip_from_world.row(i).truncate();
    let forward = row(3).normalize_or(Vec3::NEG_Z);
    // How far the view's widest rays, its corners, lean from its axis.
    let cosine = (1.0 + row(0).length_squared().recip() + row(1).length_squared().recip())
        .sqrt()
        .recip()
        .max(1e-3);
    // A cascade is chosen by distance from the eye, so what it has to hold is the view between
    // two spheres around the eye, and the points of that farthest from any point of the axis are
    // on the corner rays, `from` and `to` along them. A wide view is held by the sphere through
    // its four far corners; a narrow one needs a larger sphere, further out, that passes through
    // the near corners as well.
    let (along, radius) = if 2.0 * to * cosine * cosine <= from + to {
        (to * cosine, to * (1.0 - cosine * cosine).sqrt())
    } else {
        let along = (from + to) / (2.0 * cosine);
        (along, (along * along - from * to).sqrt())
    };
    crate::debug_draw::sphere_shadow_view(sun, eye + forward * along, radius, size)
}

/// Half the field of view a spot light's shadow map is drawn with: its cone's outer angle, and
/// never more than eighty degrees. A texel's width grows with the tangent of this angle, without
/// bound towards a quarter turn, so a wider cone casts its shadows inside those eighty degrees and
/// none in the rim outside them.
fn spot_shadow_half_angle(light: &LightGpu) -> f32 {
    let half = light.cone[3].clamp(-1.0, 1.0).acos();
    half.clamp(0.005, 80f32.to_radians())
}

/// The direction a local light's tile `face` looks down and the tangent of half its field of
/// view. A spot's one tile looks down its cone, which is the field of view, so what the light
/// reaches is what the tile covers, up to the widest view a tile is drawn with. A point light's six
/// look down the axes in the order of `POINT_FACE_TILES`, each a quarter turn wide and a little
/// more: the filter's texels past a face's edge are in its own tile.
fn shadow_face(light: &LightGpu, face: usize) -> (Vec3, f32) {
    if light.is_spot() {
        let dir = Vec3::new(light.cone[0], light.cone[1], light.cone[2]);
        return (
            dir.normalize_or(Vec3::NEG_Z),
            spot_shadow_half_angle(light).tan(),
        );
    }
    let mut axis = Vec3::ZERO;
    axis[face / 2] = if face.is_multiple_of(2) { 1.0 } else { -1.0 };
    (axis, shaders::POINT_FACE_TAN)
}

/// The projection a local light's tile draws with: from the light, looking down `forward`, with
/// `tan_half` the tangent of half its field of view, out to the light's range.
fn shadow_face_matrix(light: &LightGpu, forward: Vec3, tan_half: f32) -> Mat4 {
    let eye = Vec3::new(light.position[0], light.position[1], light.position[2]);
    let fov = 2.0 * tan_half.atan();
    let hint = match forward.y.abs() > 0.99 {
        true => Vec3::Z,
        false => Vec3::Y,
    };
    let right = forward.cross(hint).normalize_or(Vec3::X);
    let up = right.cross(forward);
    let view = Mat4::from_cols_array_2d(&[
        [right.x, up.x, -forward.x, 0.0],
        [right.y, up.y, -forward.y, 0.0],
        [right.z, up.z, -forward.z, 0.0],
        [-right.dot(eye), -up.dot(eye), forward.dot(eye), 1.0],
    ]);
    let reach = light.color[3].max(0.1);
    let projection = glam::camera::rh::proj::directx::perspective(fov, 1.0, SPOT_NEAR, reach);
    projection * view
}

/// Every probe with the pose that places it.
fn probes_of(registry: &mut luna_ecs::Registry) -> Vec<(Entity, GlobalTransform, Probe)> {
    let mut found = vec![];
    registry
        .query::<(Entity, &GlobalTransform, &Probe)>()
        .for_each(registry, |(e, pose, probe)| found.push((e, *pose, *probe)));
    // In entity order, which is the order free capture slots are handed out in.
    found.sort_by_key(|p| p.0.to_bits());
    found
}

/// The scene's fog: of several, the one on the entity with the lowest id.
fn fog_of(registry: &mut luna_ecs::Registry) -> Option<Fog> {
    let mut found: Option<(Entity, Fog)> = None;
    registry
        .query::<(Entity, &Fog)>()
        .for_each(registry, |(e, fog)| {
            if found.is_none_or(|(held, _)| e < held) {
                found = Some((e, *fog));
            }
        });
    found.map(|(_, fog)| fog)
}

#[cfg(test)]
mod fog_tests {
    use super::*;

    #[test]
    fn of_several_fogs_the_one_on_the_lowest_entity_is_used() {
        let mut registry = Registry::new();
        registry.register::<Fog>();
        assert!(fog_of(&mut registry).is_none());
        let fog = |density| Fog {
            density,
            ..Fog::default()
        };
        let first = registry.spawn((fog(1.0),));
        let second = registry.spawn((fog(2.0),));
        registry.spawn((fog(3.0),));
        assert!(first < second);
        assert_eq!(fog_of(&mut registry).map(|f| f.density), Some(1.0));
        registry.despawn(first);
        assert_eq!(fog_of(&mut registry).map(|f| f.density), Some(2.0));
    }
}

/// The size the frame is drawn at: the target's size times `render_scale`, never empty. The tonemap
/// writes the target at its own size, so a scale below one is what scales the frame back up.
fn scaled(width: u32, height: u32, scale: f32) -> (u32, u32) {
    let scale = scale.clamp(0.05, 1.0);
    let scaled = |n: u32| ((n as f32 * scale).round() as u32).max(1);
    (scaled(width), scaled(height))
}

/// The frustum planes of a camera drawing a `width` x `height` view, a pixel wider on every
/// side than the view is: temporal anti-aliasing turns the view by less than that.
fn drawn_planes(pose: &GlobalTransform, camera: &Camera, (width, height): (u32, u32)) -> [Vec4; 5] {
    let (_, rotation, eye) = pose.to_scale_rotation_translation();
    let world_from_view = Mat4::from_rotation_translation(rotation, eye);
    let (proj, _) = perspective(camera.fov_y, width, height, camera.near.max(1e-4));
    let narrower = |n: u32| (1.0 - 2.0 / n as f32).max(0.0);
    let wider = Mat4::from_scale(Vec3::new(narrower(width), narrower(height), 1.0));
    frustum_planes(&(wider * proj * world_from_view.inverse()))
}

/// Depth slices the transparent triangles are sorted into. The shaders declare the same numbers;
/// `the_transparent_slicing_matches_the_shader` holds them together.
pub(crate) const TRANSPARENT_BUCKETS: u32 = 65536;
/// Transparent triangles a view blends: one budget, shared by every depth.
pub(crate) const TRANSPARENT_TOTAL: u32 = 262144;
/// Words before the first region of the transparent list, and before the first slice's words.
pub(crate) const TRANSPARENT_LIST_HEADER: u32 = 16;
pub(crate) const TRANSPARENT_SLICE_HEADER: u32 = 260;
/// Blended clusters a view lists for the gather, after its visible clusters; the shaders declare
/// the same number. A cluster holds at least one triangle, so this many is all a view can blend.
pub(crate) const BLENDED_CLUSTERS: u32 = TRANSPARENT_TOTAL;

/// The near plane of a spot's projection, in metres from the light.
const SPOT_NEAR: f32 = 0.05;

/// Tiles the screen is split into across and down, for the lights that reach each of them. A tile
/// is the unit clustered lighting works in: the shader walks the lights assigned to its own tile
/// instead of every light in the frame.
pub(crate) const LIGHT_TILES: u32 = 16;
/// Depth slices each tile is cut into. Without them a light far behind a surface in the same tile
/// is still visited.
pub(crate) const LIGHT_SLICES: u32 = 8;
/// Entries of a view's light list, which holds every cluster's lights end to end: 65 536 of them,
/// 256 KB, which is 32 lights in every cluster at once. A cluster lists as many lights as reach
/// it while the list has room; one whose lights no longer fit walks every light instead of
/// dropping one, and `render.stats` counts it.
pub(crate) const LIGHT_LIST: u32 = 65536;
/// Octaves of view depth the slices span, starting at one metre: slice boundaries at 1, 2.8, 8, 22,
/// 64, 181, 512 and 1448 m. Both sides derive a slice from `log2(distance)` with this one number,
/// so they cannot disagree.
pub(crate) const LIGHT_OCTAVES: f32 = 12.0;

/// The depth slice a surface at `distance` from the eye falls in. The same formula runs on the CPU
/// for a light's near and far corners, which is what keeps the two halves of the grid in step.
pub(crate) fn light_slice(distance: f32) -> u32 {
    let t = ((distance.max(1.0).log2() / LIGHT_OCTAVES) * LIGHT_SLICES as f32).floor();
    (t.max(0.0) as u32).min(LIGHT_SLICES - 1)
}

/// How many clusters the grid holds.
pub(crate) const LIGHT_CLUSTERS: u32 = LIGHT_TILES * LIGHT_TILES * LIGHT_SLICES;
/// A cluster's count when the light list had no room for its lights.
pub(crate) const LIGHT_SENTINEL: u32 = u32::MAX;

/// Which lights reach each cluster of a view: where each cluster's run starts in the list and how
/// many lights it holds, then the list.
struct LightGrid {
    runs: Vec<[u32; 2]>,
    indices: Vec<u32>,
    /// What one depth slice would have held: each light counted once per tile it covers.
    tile_only: u32,
    /// Clusters the list had no room for, which walk every light.
    overflow: u32,
}

impl LightGrid {
    /// Worked out here rather than on the GPU: the assignment is a projection and a rectangle per
    /// light, and doing it on the CPU keeps it unit-testable and off the second compute pass.
    /// Over-assignment costs time and never light -- the per-pixel range and cone tests still run
    /// -- so the only thing that would be wrong is a *missing* light, which is why a light whose
    /// box crosses the eye's plane, and so has no rectangle, lands in every tile of the slices it
    /// reaches.
    fn assign(lights: &[LightGpu], clip_from_world: Mat4) -> Self {
        let tiles = LIGHT_CLUSTERS as usize;
        let mut lists = vec![vec![]; tiles];
        let mut tile_only = 0u32;
        let mut push = |tile: usize, light: u32| lists[tile].push(light);
        for (i, light) in lights.iter().enumerate() {
            let i = i as u32;
            let (centre, radius) = match light.position[3] {
                0.0 => {
                    // A sun reaches every tile: there is no position to project.
                    for tile in 0..tiles {
                        push(tile, i);
                    }
                    tile_only += LIGHT_TILES * LIGHT_TILES;
                    continue;
                }
                _ => (
                    Vec3::new(light.position[0], light.position[1], light.position[2]),
                    light.color[3].max(1e-3),
                ),
            };
            let mut lo = Vec2::splat(f32::INFINITY);
            let mut hi = Vec2::splat(f32::NEG_INFINITY);
            // How close and how far the light's own box is, which is the span of depth slices it
            // can reach: `clip.w` is the distance along the view axis.
            let mut near = f32::INFINITY;
            let mut far = f32::NEG_INFINITY;
            let mut behind = 0;
            for corner in 0..8 {
                let offset = Vec3::new(
                    if corner & 1 == 0 { -radius } else { radius },
                    if corner & 2 == 0 { -radius } else { radius },
                    if corner & 4 == 0 { -radius } else { radius },
                );
                let clip = clip_from_world * (centre + offset).extend(1.0);
                far = far.max(clip.w);
                if clip.w <= 1e-3 {
                    behind += 1;
                    continue;
                }
                let ndc = Vec2::new(clip.x / clip.w, clip.y / clip.w);
                lo = lo.min(ndc);
                hi = hi.max(ndc);
                near = near.min(clip.w);
            }
            // Wholly behind the eye: nothing the view draws is in its range.
            if behind == 8 {
                continue;
            }
            // Straddling the eye: no rectangle describes it, so every tile has it, from the eye
            // out to as deep as its range goes.
            if behind > 0 {
                (lo, hi, near) = (Vec2::splat(-1.0), Vec2::splat(1.0), 0.0);
            }
            let to_tile = |v: Vec2| {
                let t = (v * 0.5 + Vec2::splat(0.5)) * LIGHT_TILES as f32;
                let t = t
                    .floor()
                    .clamp(Vec2::ZERO, Vec2::splat(LIGHT_TILES as f32 - 1.0));
                (t.x as u32, t.y as u32)
            };
            let (x0, y0) = to_tile(lo);
            let (x1, y1) = to_tile(hi);
            tile_only += (x1 - x0 + 1) * (y1 - y0 + 1);
            let (s0, s1) = (light_slice(near), light_slice(far));
            for s in s0..=s1 {
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        push(((s * LIGHT_TILES + y) * LIGHT_TILES + x) as usize, i);
                    }
                }
            }
        }
        // The runs end to end, in cluster order. shortcut: the clusters after the list is full
        // walk every light whatever their own count, nearest slices first; hand out the room by
        // count, or grow the list, when a scene shows it.
        let mut runs = Vec::with_capacity(tiles);
        let mut indices = vec![];
        let mut overflow = 0;
        for list in lists {
            if indices.len() + list.len() > LIGHT_LIST as usize {
                runs.push([0, LIGHT_SENTINEL]);
                overflow += 1;
                continue;
            }
            runs.push([indices.len() as u32, list.len() as u32]);
            indices.extend(list);
        }
        Self {
            runs,
            indices,
            tile_only,
            overflow,
        }
    }

    /// A grid every cluster of which walks every light: the baseline the grid is measured against.
    fn every_light() -> Self {
        Self {
            runs: vec![[0, LIGHT_SENTINEL]; LIGHT_CLUSTERS as usize],
            indices: vec![],
            tile_only: 0,
            overflow: 0,
        }
    }

    /// Four numbers about a grid of `lights` lights: the (cluster, light) pairs a frame walks with
    /// it, what walking every light everywhere would cost, what the same grid would hold with a
    /// single depth slice, and the clusters that hold any light. The third is how the slices are
    /// measured, since the sun fills every cluster and would otherwise swamp a comparison between
    /// scenes; the last is the divisor for how many lights a pixel walks.
    fn entries(&self, lights: u32) -> (u32, u32, u32, u32) {
        (
            // A cluster the list had no room for walks every light.
            self.runs
                .iter()
                .map(|&[_, n]| if n == LIGHT_SENTINEL { lights } else { n })
                .sum(),
            lights * LIGHT_CLUSTERS,
            self.tile_only,
            self.runs.iter().filter(|&&[_, n]| n != 0).count() as u32,
        )
    }
}

/// The most cascades the scene's directional shadow is split into, which is how many maps the
/// lighting declares and how many transforms the view block carries.
const SHADOW_CASCADES: usize = 4;

/// One graph pass name per cascade. Two passes of one graph may not share a name.
const SHADOW_PASS_NAMES: [&str; SHADOW_CASCADES] = [
    "scene_shadow",
    "scene_shadow_far",
    "scene_shadow_c2",
    "scene_shadow_c3",
];

/// The sun's cull chain lists this share of what a camera's may: its lists are its own, held only
/// by a frame that redraws the cascades. At the default budgets a quarter is 4 MiB of clusters and
/// 16 MiB of triangles a view.
const SUN_LIST_SHARE: u32 = 4;

/// The sun's budget for a list a camera may fill with `camera` entries.
fn sun_list(camera: u32) -> u32 {
    (camera / SUN_LIST_SHARE).max(1)
}

/// The planes the sun's cull chain tests against: the box in the light's frame around every
/// cascade's, by its four sides and its far end. It is open towards the sun, since anything between
/// a cascade and the sun can shadow what the cascade holds.
fn sun_cull_planes(cascades: &[crate::debug_draw::ShadowView]) -> [Vec4; 5] {
    // Every cascade is the same box turned the same way, so each side of the box around them all
    // is the farthest out of theirs.
    let mut planes = frustum_planes(&cascades[0].shadow_from_world);
    for cascade in &cascades[1..] {
        let theirs = frustum_planes(&cascade.shadow_from_world);
        for (plane, other) in planes.iter_mut().zip(theirs) {
            if other.w > plane.w {
                *plane = other;
            }
        }
    }
    planes
}
const SHADOW_MAP_NAMES: [&str; SHADOW_CASCADES] = [
    "scene_shadow_map",
    "scene_shadow_map_c1",
    "scene_shadow_map_c2",
    "scene_shadow_map_c3",
];

/// Where each of `count` cascades ends, in meters from the eye: the last at the whole range and
/// each one before it at half of the next, so with four they end at an eighth, a quarter, a half
/// and all of it. Each one covers twice the distance of the previous one at the same map
/// resolution and is therefore half as dense. Every boundary is a fraction of the distance the
/// shadows reach, never of the scene's contents, so nothing crawls when geometry enters or leaves
/// the view. The places past the last cascade hold the whole range again, so a pixel is never sent
/// to a cascade there is not.
fn cascade_splits(distance: f32, count: usize) -> [f32; SHADOW_CASCADES] {
    // Never less than 0.8 m in all, so the first of four cascades is at least 10 cm long: a
    // shorter range would hand an object close to the eye a cascade too thin to hold it.
    let distance = distance.max(0.8);
    let last = count.clamp(1, SHADOW_CASCADES) - 1;
    std::array::from_fn(|i| distance / (1u32 << last.saturating_sub(i)) as f32)
}

/// The `index`-th cascade's view, or the identity while the shadows are off. A place past the last
/// cascade holds the last one's, as its map does.
fn cascade(
    cascades: Option<&Vec<crate::debug_draw::ShadowView>>,
    index: usize,
    field: impl Fn(&crate::debug_draw::ShadowView) -> Mat4,
) -> Mat4 {
    cascades.map_or(Mat4::IDENTITY, |c| match c.get(index).or(c.last()) {
        Some(c) => field(c),
        None => Mat4::IDENTITY,
    })
}

/// One cascade's uniform lanes, from the sun that casts into it: the shadow's strength, the share
/// of the cascade's range that fades into the next cascade, one texel in meters, extra bias.
fn shadow_params(
    cascades: Option<&Vec<crate::debug_draw::ShadowView>>,
    index: usize,
    sun: Option<&LightGpu>,
) -> [f32; 4] {
    cascades
        .zip(sun)
        .map_or([0.0; 4], |(c, sun)| match c.get(index).or(c.last()) {
            Some(c) => [
                sun.shadow[0],
                sun.cone[2].clamp(0.0, 0.9),
                c.texel,
                sun.shadow[1],
            ],
            None => [0.0; 4],
        })
}

/// How many mips the bloom chain of a view has: half its smaller dimension, halved until it is at
/// most 16 pixels, so the widest mip covers the same share of a frame of any size.
fn bloom_mips(width: u32, height: u32) -> u32 {
    // The chain starts at half the view, so its mip 0 is half the smaller dimension.
    let mut smallest = width.div_ceil(2).max(1).min(height.div_ceil(2).max(1));
    let mut mips = 1;
    while smallest > 16 {
        smallest /= 2;
        mips += 1;
    }
    mips
}

/// A view's bloom chain: two half-resolution textures of `mip_count` mips each, one holding the
/// downsample chain, the other the upsample chain.
#[derive(Clone, Copy)]
struct Bloom {
    /// The downsample chain the bright pass starts.
    downsample: TextureHandle,
    /// The upsample chain the tonemap reads at mip 0.
    upsample: TextureHandle,
    desc: TextureDesc,
}

impl Bloom {
    const REST: ResourceState = ResourceState::ShaderRead(CS);

    /// Every mip a pass reads this frame was written this frame, so the contents never carry
    /// over: the graph starts from `Undefined` and puts the textures back in their resting state.
    fn import(
        &self,
        graph: &mut RenderGraph,
        name: &'static str,
        texture: TextureHandle,
    ) -> TextureId {
        graph.import_texture(
            name,
            texture,
            self.desc,
            ResourceState::Undefined,
            Self::REST,
        )
    }
}

/// The portable path's material textures: one layer per texture index, `LAYER_SIZE` square
/// with mips, or one white texel and no `layers` while there are none.
#[derive(Clone, Copy)]
struct MaterialArray {
    texture: TextureHandle,
    view: TextureViewHandle,
    desc: TextureDesc,
    layers: u32,
}

/// Fills a layer of the portable material array from a render target, mip by mip: its group 0
/// layout, pipeline and the (linear, clamped) sampler it reads the target with.
type LayerCopy = (BindGroupLayoutHandle, ComputePipelineHandle, SamplerHandle);

/// Every texel of the storage image bound at 2 sampled at its centre from the image at 0.
// shortcut: smaller mips sample the target bilinearly instead of averaging it; average them
// if distant panels shimmer.
const LAYER_COPY: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;
@group(0) @binding(2) var dst: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(dst);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let uv = (vec2f(id.xy) + 0.5) / vec2f(size);
    textureStore(dst, id.xy, textureSampleLevel(src, src_sampler, uv, 0.0));
}
"#;

/// A render target's copy on the bindless path: source texture, copy, its view and description.
type TargetCopy = (TextureHandle, TextureHandle, TextureViewHandle, TextureDesc);

/// Whether `e` is a `GpuTexture` UI roots draw into that materials may sample.
fn render_target(registry: &Registry, e: Entity) -> bool {
    registry.get::<GpuTexture>(e).is_some_and(|t| {
        let usage = GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED;
        t.usage & usage == usage && matches!(t.format, GpuTexture::RGBA8 | GpuTexture::RGBA16F)
    })
}

struct Surface {
    handle: SurfaceHandle,
    size: (u32, u32),
    /// Set when the surface is configured.
    present: Option<Render>,
}

/// The parameters one frame's graph is built from.
#[derive(Clone, Copy)]
struct Frame {
    width: u32,
    height: u32,
    /// Instance slots the instance cull covers.
    instance_slots: u32,
    /// BVH nodes of all instances: each is queued at most once, and left from pass 1 for pass 2
    /// (or seeded by pass 2) at most once.
    nodes: u32,
    /// Clusters of all instances: each is queued for the cluster test at most once, and left from
    /// pass 1 for pass 2 at most once.
    clusters: u32,
    /// BVH levels: traversal passes per cull pass.
    bvh_depth: u32,
    occlusion: bool,
    backface_culling: bool,
}

/// CPU-side numbers of the last frame.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FrameStats {
    pub frames: u64,
    pub frame_ms: f32,
    pub width: u32,
    pub height: u32,
    pub instances: u32,
    /// Instance slots written to the GPU this frame.
    pub uploaded_instances: u32,
    /// Instance entities the CPU looked at this frame: the changed ones, not every instance.
    pub scanned_instances: u32,
    /// Commands the frame recorded; independent of the instance count.
    pub commands: u32,
    /// Cascade passes this frame recorded: four in a frame that redraws the maps, none in one that
    /// found them still right, which is the whole point of keeping them.
    pub shadow_passes: u32,
    /// Cascade maps the frame's views hold: four for a view whose shadows are on, none otherwise.
    pub shadow_maps: u32,
    /// Shadow atlas tiles held, tiles drawn this frame, and the casters a view sees that hold no
    /// tile because the atlas has no more.
    pub shadow_tiles: u32,
    pub shadow_tile_passes: u32,
    pub shadow_casters_left_out: u32,
    /// History images the frame's views hold: two for temporal anti-aliasing and two for the
    /// reflection resolve, each only while its effect is on.
    pub history_images: u32,
    /// (cluster, light) pairs the light grid holds, and what walking every light at every tile
    /// would have cost. The gap between them is what clustering buys.
    pub light_entries: u32,
    pub light_entries_flat: u32,
    /// What the same grid would hold with one depth slice: the tiles a light covers, once.
    pub light_entries_tiles: u32,
    /// Clusters holding at least one light, so the pairs divide into what a pixel walks.
    pub light_occupied: u32,
    /// Clusters the light list had no room for, which walk every light.
    pub light_overflow: u32,
    /// Light grids built and written this frame: none in a frame whose lights and camera stood
    /// still.
    pub light_grid_writes: u32,
    pub lights: u32,
    /// What the debug draw overlay drew.
    pub debug_lines: u32,
    pub debug_triangles: u32,
    pub debug_texts: u32,
    pub debug_batches: u32,
    pub debug_batch_draws: u32,
    /// What the strand pass drew.
    pub strand_draws: u32,
    pub strand_segments: u32,
    /// What the dynamic mesh pass drew.
    pub dynamic_meshes: u32,
    pub dynamic_triangles: u32,
    /// What the decal pass drew.
    pub decals: u32,
    /// Bytes of batch vertices and indices uploaded for the frame.
    pub debug_uploaded_batch_bytes: u64,
    /// Mesh entities on the GPU, those uploaded this frame and their geometry bytes.
    pub meshes: u32,
    pub uploaded_meshes: u32,
    pub uploaded_mesh_bytes: u64,
    /// Geometry pool bytes up to the last mesh in use.
    pub mesh_pool_bytes: u64,
    pub materials: u32,
    /// Texture indices in use: the material textures resident in the VRAM cache and the
    /// render targets a material samples.
    pub textures: u32,
    /// Bytes of the resident material textures and grading tables in the VRAM cache, the
    /// policy's budget every consumer of it shares, how many of them this frame drew or applied
    /// (those are pinned), and the uploads and evictions since the renderer started, with the
    /// evictions of each reason.
    pub texture_bytes: u64,
    pub texture_budget_bytes: u64,
    pub texture_pinned: u64,
    pub texture_uploads: u64,
    /// Uploads, of those, of a texture that was evicted and drawn again; and the textures
    /// this frame drew without, their upload waiting for a later frame.
    pub texture_reloads: u64,
    pub texture_uploads_deferred: u32,
    pub texture_evicted: u64,
    pub texture_evicted_idle: u64,
    pub texture_evicted_budget: u64,
    /// Whether the resident textures weigh more than the budget.
    pub texture_over_budget: bool,
    /// Portable: the layers the material array is allocated with, of which `textures` are in
    /// use, and the bytes it holds.
    pub texture_array_layers: u32,
    pub texture_array_bytes: u64,
    /// Render-slot passes the frame recorded, and pass shaders it compiled.
    pub slot_passes: u32,
    pub compiled_slot_passes: u32,
    /// Bytes of UI draw lists and textures uploaded, and the `ui` pass's draws.
    pub ui_uploaded_bytes: u64,
    pub ui_draws: u32,
    /// Bytes the frame wrote to GPU buffers and textures.
    pub uploaded_bytes: u64,
    /// Bind groups the frame created.
    pub bind_groups: u64,
    /// Microseconds spent building and compiling the frame's render graph.
    pub graph_build_us: f32,
    /// Views rendered: the main one, one per camera with a target texture, and a probe face.
    pub views: u32,
    /// Volumes that blended into the main view's post-process block.
    pub post_fx_volumes: u32,
    /// The post-process settings the main view rendered with.
    pub post_fx: PostFx,
    /// Bloom passes the frame recorded: 0 when no view collects bloom.
    pub bloom_passes: u32,
    /// Motion-vector passes the frame recorded: 0 when no view asked for one.
    pub motion_vector_passes: u32,
    /// The frame's probes; those holding a capture; those with no capture slot, which show their
    /// colour; those a pixel may leave out, past the probes it takes; and the probe faces the frame
    /// drew, one at most.
    pub probes: u32,
    pub probes_captured: u32,
    pub probes_left_out: u32,
    pub probe_overflow: u32,
    pub probe_faces_drawn: u32,
}

/// The queries `render` reads per-frame drawables with, kept from frame to frame.
struct SceneQueries {
    line_sets: QueryState<(Entity, &'static LineSet)>,
    dynamic_meshes: QueryState<(Entity, &'static DynamicMesh)>,
    strand_sets: QueryState<(Entity, &'static StrandSet)>,
    skies: QueryState<(Entity, &'static crate::Sky)>,
}

impl SceneQueries {
    fn new(registry: &mut Registry) -> Self {
        SceneQueries {
            line_sets: registry.query(),
            dynamic_meshes: registry.query(),
            strand_sets: registry.query(),
            skies: registry.query(),
        }
    }
}

/// The components of each entity `q` matches, by entity.
fn sorted<C: luna_ecs::Component>(
    registry: &mut Registry,
    q: &mut QueryState<(Entity, &'static C)>,
) -> Vec<(Entity, C)> {
    let mut all = vec![];
    q.for_each(registry, |(e, c)| all.push((e, *c)));
    all.sort_unstable_by_key(|(e, _)| *e);
    all
}

/// One material texture resident in the VRAM cache: its GPU objects (bindless only) and its
/// texture index (the material array's layer on the portable path). A grading table's are its own
/// on both paths.
struct TextureGpu {
    texture: Option<(TextureHandle, TextureViewHandle)>,
}

/// What a texture entity is resident in the VRAM cache as: an image may be a material's and a
/// grading table at once, and each use has its own GPU copy.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum TextureUse {
    Material,
    GradingLut,
}

/// The consumer names the renderer's entries of the VRAM cache carry, by [`TextureUse`].
const TEXTURE_CONSUMERS: [&str; 2] = ["luna-renderer.textures", "luna-renderer.grading_luts"];

/// The renderer's material textures and grading tables in the engine's VRAM cache: their entries
/// there, under the budget every consumer shares, and their GPU objects here, since only the
/// renderer can free them.
struct Resident {
    cache: Arc<Mutex<VramCache>>,
    /// Whether `cache` is the Registry's yet: a private one until the first frame.
    attached: bool,
    consumers: [Symbol; 2],
    gpu: HashMap<(Entity, TextureUse), TextureGpu>,
    /// The renderer's entries evicted so far: all, by idle time, by budget.
    evicted: [u64; 3],
}

impl Default for Resident {
    fn default() -> Self {
        Resident {
            cache: Arc::default(),
            attached: false,
            consumers: [Symbol(u32::MAX); 2],
            gpu: HashMap::new(),
            evicted: [0; 3],
        }
    }
}

impl Resident {
    /// Takes the Registry's VRAM cache, before anything is resident.
    fn attach(&mut self, registry: &mut Registry) {
        if !self.attached {
            self.cache = luna_resource::vram(registry);
            self.consumers = TEXTURE_CONSUMERS.map(|name| registry.intern(name));
            self.attached = true;
        }
    }

    fn key(&self, (e, use_): (Entity, TextureUse)) -> ResourceKey {
        ResourceKey {
            consumer: self.consumers[use_ as usize],
            id: e.to_bits(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VramCache> {
        self.cache.lock().unwrap()
    }

    fn find(&mut self, key: &(Entity, TextureUse)) -> Option<ResourceRef> {
        let k = self.key(*key);
        self.lock().find(&k)
    }

    fn get(&self, key: &(Entity, TextureUse)) -> Option<&TextureGpu> {
        self.gpu.get(key)
    }

    fn insert(
        &mut self,
        key: (Entity, TextureUse),
        value: TextureGpu,
        bytes: u64,
        now: u64,
    ) -> ResourceRef {
        self.gpu.insert(key, value);
        let k = self.key(key);
        self.lock().insert(k, bytes, now)
    }

    /// Takes `key` out of the cache and returns its GPU objects for the caller to free.
    fn remove_key(&mut self, key: &(Entity, TextureUse)) -> Option<TextureGpu> {
        let k = self.key(*key);
        self.lock().remove_key(&k);
        self.gpu.remove(key)
    }

    fn acquire(&mut self, r: ResourceRef, now: u64) -> bool {
        self.lock().acquire(r, now)
    }

    fn release(&mut self, r: ResourceRef, now: u64) {
        self.lock().release(r, now);
    }

    /// The bytes every consumer's entries hold: the one budget is theirs together.
    fn bytes(&self) -> u64 {
        self.lock().bytes()
    }

    fn set_policy(&mut self, budget_bytes: u64, idle_ms: u64) {
        self.lock().set_policy(budget_bytes, idle_ms);
    }

    fn sweep_due(&self, now: u64) -> bool {
        self.lock().sweep_due(now)
    }

    /// Sweeps the cache at `now` (any consumer's entries may go), or only collects what sweeps
    /// by others evicted, and returns the renderer's evicted entries with their GPU objects.
    fn evicted(&mut self, now: Option<u64>) -> Vec<((Entity, TextureUse), TextureGpu)> {
        let mut cache = self.cache.lock().unwrap();
        if let Some(now) = now {
            cache.sweep(now);
        }
        let mut out = vec![];
        for (use_, consumer) in [TextureUse::Material, TextureUse::GradingLut]
            .into_iter()
            .zip(self.consumers)
        {
            for e in cache.take_evicted(consumer) {
                let key = (
                    Entity::from_bits(e.key.id).expect("a renderer key is an entity"),
                    use_,
                );
                let Some(gpu) = self.gpu.remove(&key) else {
                    continue;
                };
                self.evicted[0] += 1;
                match e.reason {
                    EvictReason::Idle => self.evicted[1] += 1,
                    EvictReason::Budget => self.evicted[2] += 1,
                }
                out.push((key, gpu));
            }
        }
        out
    }

    /// The renderer's resident bytes and pinned entries.
    fn usage(&self) -> (u64, u64) {
        let cache = self.lock();
        let (mut bytes, mut pinned) = (0, 0);
        for (r, key, _, b) in cache.iter() {
            if self.consumers.contains(&key.consumer) {
                bytes += b;
                pinned += u64::from(cache.info(r).is_some_and(|i| i.2 > 0));
            }
        }
        (bytes, pinned)
    }
}

impl Drop for Resident {
    /// A renderer that goes leaves no entry behind in the cache it shared.
    fn drop(&mut self) {
        let keys: Vec<_> = self.gpu.keys().map(|&k| self.key(k)).collect();
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        for k in keys {
            cache.remove_key(&k);
        }
        for c in self.consumers {
            cache.take_evicted(c);
        }
    }
}

/// Everything the renderer owns on the GPU. Dropping it releases the device and all objects.
pub(crate) struct Gpu {
    pub device: Device,
    pool: TransientPool,
    variants: Variants,
    binder: Binder,
    pipelines: Pipelines,
    buffers: Buffers,
    /// `Mesh` entities by mesh slot (the index of their `MeshGpu`) and what each slot holds.
    mesh_slots: EntitySlots,
    meshes: Vec<MeshInfo>,
    pools: [RangeAlloc; POOLS],
    mesh_logs: ChangeFeed,
    /// Height of the tallest BVH tree of any mesh.
    bvh_depth: u32,
    /// Meshes and geometry bytes uploaded this frame.
    mesh_uploads: (u32, u64),
    /// Whether this frame wrote a material row: a row decides whether its surfaces cast.
    material_rows_written: bool,
    /// What the materials buffer holds (the default material first, at index 0); empty before
    /// the first upload.
    materials: Vec<MaterialGpu>,
    /// Index of each `Material` or `MaterialSlots` entity's slot 0 in the materials buffer.
    material_index: HashMap<Entity, u32>,
    /// Ranges of the materials buffer: one entry for a material, one per slot for a list.
    material_ranges: RangeAlloc,
    /// Each `MaterialSlots` entity's slots up to its last material, and the lists naming each
    /// material entity.
    material_slots: HashMap<Entity, Vec<Option<Entity>>>,
    material_users: HashMap<Entity, Vec<Entity>>,
    material_logs: ChangeFeed,
    /// `Texture` entities by texture index.
    texture_slots: EntitySlots,
    texture_logs: ChangeFeed,
    /// The textures each `Material` or `MaterialSlots` entity names, for those that name any.
    material_textures: HashMap<Entity, Vec<Entity>>,
    /// Material textures and grading tables resident in the VRAM cache, and the references that
    /// pin the textures the last frame drew and the tables its views applied.
    textures: Resident,
    texture_refs: HashMap<Entity, ResourceRef>,
    lut_refs: HashMap<Entity, ResourceRef>,
    /// Textures the policy evicted, until they are uploaded again or their texels change.
    textures_evicted: HashSet<Entity>,
    /// Textures whose upload failed, not tried again until their texels change.
    textures_failed: HashSet<Entity>,
    started: luna_platform::Instant,
    texture_uploads: u64,
    texture_reloads: u64,
    /// Evicted textures this frame drew and left for a later frame to upload.
    texture_deferred: u32,
    /// Portable: every material texture in one array texture.
    material_array: Option<MaterialArray>,
    /// When, on the resource caches' clock, at most half the array's layers were first seen in
    /// use; `None` while more are.
    array_slack_since: Option<u64>,
    /// Linear, repeating, mipmapped: how material textures are sampled.
    sampler: SamplerHandle,
    output: Option<Output>,
    /// The camera that drew the pixels in the frame output.
    output_camera: Option<FrameCamera>,
    /// The main view, into `output`.
    main: ViewState,
    /// Views of cameras with a target texture, by camera entity.
    targets: Vec<(Entity, ViewState)>,
    /// The local lights' shadow atlas, which every view reads.
    atlas: ShadowAtlas,
    /// The commands the last frame recorded.
    pub last_commands: Vec<Command>,
    surface: Option<Surface>,
    /// The surfaces of native windows, by window id (`NativeWindow` entity bits).
    natives: HashMap<u64, Surface>,
    /// The views of the last frame, the main one last.
    last_views: Vec<ViewPlan>,
    sky: Sky,
    /// The probes' captured faces, which slot each probe holds, and the view that draws them.
    probe_faces: Option<ProbeFaces>,
    captures: Captures,
    capture: Option<ViewState>,
    instances: Instances,
    /// Cameras and lights, followed from change logs.
    extract: SceneLights,
    /// The post-process volumes, followed from change logs, folded per view.
    post_fx: PostFxVolumes,
    /// When the last frame started, in seconds since the renderer did: eye adaptation steps over
    /// the time between two frames.
    last_time: Option<f32>,
    pub stats: FrameStats,
    /// Cull counters on their way back from earlier frames, oldest first: the main view's, then
    /// those of its sun's cull chain.
    counter_reads: [std::collections::VecDeque<PendingRead>; 2],
    /// The newest cull counters that arrived.
    pub recent_counters: Option<GpuCounters>,
    /// The newest counters of the main view's sun cull chain that arrived: those of the last frame
    /// that ran it.
    pub recent_shadow_counters: Option<GpuCounters>,
    max_clusters: u32,
    max_triangles: u32,
    /// Whether the views walk only the lights each cluster lists; `Renderer::walk_every_light`
    /// turns it off for the reference frame the grid is tested against.
    pub(crate) light_grid: bool,
    /// The debug draw overlay, made on the first frame that draws something.
    debug: Option<DebugGpu>,
    /// What the last frame's overlay drew; `None` when it drew nothing.
    last_debug: Option<DebugFrame>,
    /// The strand pass, made on the first frame with strands.
    strands: Option<StrandGpu>,
    /// What the last frame's strand pass drew; `None` when it drew nothing.
    last_strands: Option<StrandFrame>,
    /// The strand sets the last frame drew, and the change logs of the buffers they read: the
    /// shadow maps are drawn again when either changes.
    drawn_strands: Vec<StrandDraw>,
    strand_logs: ChangeFeed,
    /// The dynamic mesh pass, made on the first frame with dynamic meshes.
    dynamic: Option<DynamicGpu>,
    /// The decal pass, made on the first frame with decals, and how many decals the last frame
    /// drew.
    decal_pass: Option<DecalPass>,
    decal_draws: u32,
    /// The dynamic meshes' change logs, for the shadow maps they reach.
    dynamic_moves: DynamicMoves,
    /// What the last frame's dynamic mesh pass drew; `None` when it drew nothing.
    last_dynamic: Option<DynamicFrame>,
    /// The `ui` pass, made on the first frame with a `UiDrawList`.
    ui: Option<UiGpu>,
    /// What the last frame's `ui` pass drew; `None` when it drew nothing.
    last_ui: Option<UiFrame>,
    /// Render-slot GPU data and pass shaders.
    slots: Slots,
    /// Bindless: by material texture index, the render-slot texture copied each frame into an
    /// owned texture of its size and format (a render target bound in the global arrays could
    /// not be drawn into), with that copy's view and description.
    target_copies: HashMap<u32, TargetCopy>,
    /// Material texture indices held by render targets this frame, with their textures.
    target_slots: Vec<(u32, SlotTexture)>,
    /// Portable: made when a material first samples a render target.
    layer_copy: Option<LayerCopy>,
    /// The slot passes the last frame recorded.
    last_slots: SlotFrame,
    /// Made on the first frame.
    scene: Option<SceneQueries>,
}

impl Gpu {
    pub fn new(mut device: Device, config: &RendererConfig) -> Result<Self> {
        let sampler = device.create_sampler(&SamplerDesc {
            mag_filter: Filter::Linear,
            min_filter: Filter::Linear,
            mip_filter: Filter::Linear,
            address_mode: AddressMode::Repeat,
            compare: None,
        })?;
        let main = ViewState::new(&mut device)?;
        let atlas = ShadowAtlas::new(&mut device)?;
        let sky = Sky {
            texture: device.create_texture(&Sky::DESC)?,
            key: None,
            fresh: true,
        };
        let caps = device.capabilities();
        let bindless = config.bindless
            && caps.bindless
            && caps.limits.max_binding_array_elements >= shaders::MATERIAL_SLOTS;
        let (variants, binder) = if bindless {
            let b = Bindless::new(&mut device, main.view.handle, sampler)?;
            let variants = Variants {
                variant: Variant::Bindless,
                bindless: Some((b.layout, b.pipeline_layout)),
            };
            (variants, Binder::Bindless(Arc::new(Mutex::new(b))))
        } else {
            let variants = Variants {
                variant: Variant::Portable,
                bindless: None,
            };
            (variants, Binder::Portable)
        };
        let pipelines = Pipelines::new(&mut device, variants)?;
        let slots = Slots::new(&mut device)?;
        let storage = BufferUsage::STORAGE;
        // Pools grow by a copy on the GPU.
        let pool = storage | BufferUsage::COPY_SRC;
        let mut buffer = |size, usage| GpuBuffer::new(&mut device, size, usage);
        let buffers = Buffers {
            clusters: buffer(0, pool)?,
            groups: buffer(0, pool)?,
            nodes: buffer(0, pool)?,
            node_bounds: buffer(0, pool)?,
            vertices: buffer(0, pool)?,
            triangles: buffer(0, pool)?,
            meshes: buffer(0, pool)?,
            instances: buffer(0, storage)?,
            lights: buffer(0, storage)?,
            decals: buffer(0, storage)?,
            probes: buffer(0, storage)?,
            materials: buffer(0, storage)?,
        };
        Ok(Gpu {
            device,
            pool: TransientPool::default(),
            variants,
            binder,
            pipelines,
            buffers,
            mesh_slots: EntitySlots::default(),
            meshes: vec![],
            pools: Default::default(),
            mesh_logs: ChangeFeed::default(),
            bvh_depth: 0,
            mesh_uploads: (0, 0),
            material_rows_written: false,
            materials: vec![],
            material_index: HashMap::new(),
            material_ranges: RangeAlloc::default(),
            material_slots: HashMap::new(),
            material_users: HashMap::new(),
            material_logs: ChangeFeed::default(),
            texture_slots: EntitySlots::default(),
            texture_logs: ChangeFeed::default(),
            material_textures: HashMap::new(),
            textures: Resident::default(),
            texture_refs: HashMap::new(),
            lut_refs: HashMap::new(),
            textures_evicted: HashSet::new(),
            textures_failed: HashSet::new(),
            started: luna_platform::Instant::now(),
            texture_uploads: 0,
            texture_reloads: 0,
            texture_deferred: 0,
            material_array: None,
            array_slack_since: None,
            sampler,
            output: None,
            output_camera: None,
            main,
            targets: vec![],
            atlas,
            last_commands: vec![],
            surface: None,
            natives: HashMap::new(),
            last_views: vec![],
            sky,
            probe_faces: None,
            captures: Captures::default(),
            capture: None,
            instances: Instances::default(),
            extract: SceneLights::default(),
            post_fx: PostFxVolumes::default(),
            last_time: None,
            stats: FrameStats::default(),
            counter_reads: Default::default(),
            recent_counters: None,
            recent_shadow_counters: None,
            // A visible cluster index must fit in 25 bits of the visibility buffer, below the
            // ids that mark no triangle and dynamic meshes.
            // A cluster's slot shares a word with a triangle's 7 bits, and the blended clusters'
            // slots follow these.
            max_clusters: config
                .max_visible_clusters
                .clamp(1, (1 << 25) - BLENDED_CLUSTERS),
            max_triangles: config.max_visible_triangles.max(1),
            light_grid: true,
            debug: None,
            last_debug: None,
            strands: None,
            last_strands: None,
            drawn_strands: vec![],
            strand_logs: ChangeFeed::default(),
            dynamic: None,
            decal_pass: None,
            decal_draws: 0,
            dynamic_moves: DynamicMoves::default(),
            last_dynamic: None,
            ui: None,
            last_ui: None,
            slots,
            target_copies: HashMap::new(),
            target_slots: vec![],
            layer_copy: None,
            last_slots: SlotFrame::default(),
            scene: None,
        })
    }

    /// Bindless: whether passes read their resources from the global binding arrays.
    pub fn bindless(&self) -> bool {
        self.variants.variant == Variant::Bindless
    }

    /// Follows the Registry's mesh, texture and material entities from their change logs: uploads
    /// the meshes that were added or changed, writes the material rows, frees what was removed.
    /// Textures are uploaded once the frame knows what it draws (`sync_drawn_textures`).
    fn sync_assets(&mut self, registry: &mut Registry) -> Result<()> {
        self.mesh_uploads = (0, 0);
        let meshes_changed = self.sync_meshes(registry)?;
        self.textures.attach(registry);
        // What other consumers' sweeps evicted since the last frame goes before rows are written.
        let evicted = self.evict_textures(None)?;
        // Before any texture comes or goes, so the array is judged by what the last frame left.
        let moved = self.shrink_material_array(registry)?;
        let rows_stale = self.sync_textures(registry)?;
        self.sync_materials(registry, rows_stale || moved || evicted)?;
        if meshes_changed {
            // shortcut: every instance is looked at again when meshes come or go, so instances
            // of a removed mesh stop and waiting ones start drawing; keep instances per mesh
            // once scenes add meshes while many instances exist.
            self.instances.invalidate();
        }
        Ok(())
    }

    /// Returns whether a mesh slot was filled or freed.
    fn sync_meshes(&mut self, registry: &mut Registry) -> Result<bool> {
        let (tag, blob) = (
            registry.register::<Mesh>(),
            registry.register_blob(MESH_BLOB),
        );
        let changed = match self.mesh_logs.poll(registry, |_| {
            vec![ChangeLogKey::Component(tag), ChangeLogKey::Blob(blob)]
        }) {
            Poll::Changed(changed) => changed,
            Poll::Nothing => Vec::new(),
            Poll::Missed => {
                let mut all: Vec<Entity> = self.mesh_slots.entities().collect();
                registry
                    .query::<(Entity, &Mesh)>()
                    .for_each(registry, |(e, _)| all.push(e));
                all.sort_unstable();
                all.dedup();
                all
            }
        };
        let mut any = false;
        for e in changed {
            if let Some(slot) = self.mesh_slots.remove(e) {
                let info = std::mem::take(&mut self.meshes[slot as usize]);
                for (pool, (start, len)) in self.pools.iter_mut().zip(info.ranges) {
                    pool.free(start, len);
                }
                any = true;
            }
            let Some(bytes) = registry
                .blob(e, blob)
                .filter(|_| registry.get::<Mesh>(e).is_some())
            else {
                continue;
            };
            match VgMesh::from_bytes(bytes) {
                Ok(mesh) => {
                    self.upload_mesh(e, &mesh)?;
                    any = true;
                }
                Err(err) => log::warn!("mesh entity {} is not drawn: {err}", e.to_bits()),
            }
        }
        if any {
            self.bvh_depth = self.meshes.iter().map(|m| m.depth).max().unwrap_or(0);
        }
        Ok(any)
    }

    /// Puts `m` into free ranges of the pools (growing a full pool by a copy on the GPU) and its
    /// `MeshGpu` into a free mesh slot. Writes only this mesh's bytes.
    fn upload_mesh(&mut self, e: Entity, m: &VgMesh) -> Result<()> {
        let counts = [
            m.clusters.len(),
            m.groups.len(),
            m.nodes.len(),
            m.vertices.len(),
            m.triangles.len().div_ceil(4),
        ]
        .map(|n| n as u32);
        let mut ranges = [(0, 0); POOLS];
        for (i, &n) in counts.iter().enumerate() {
            ranges[i] = (self.pools[i].alloc(n), n);
        }
        let start = |pool: usize| ranges[pool].0;
        let (cluster_offset, group_base) = (start(CLUSTERS), start(GROUPS));
        let (node_offset, vertex_base) = (start(NODES), start(VERTICES));
        let triangle_base = 4 * start(TRIANGLES);
        let clusters: Vec<VgCluster> = m
            .clusters
            .iter()
            .map(|c| VgCluster {
                vertex_offset: c.vertex_offset + vertex_base,
                triangle_offset: c.triangle_offset + triangle_base,
                group: c.group + group_base,
                ..*c
            })
            .collect();
        let groups: Vec<VgGroup> = m
            .groups
            .iter()
            .map(|g| VgGroup {
                first_cluster: g.first_cluster + cluster_offset,
                ..*g
            })
            .collect();
        let nodes: Vec<VgBvhNode> = m
            .nodes
            .iter()
            .map(|n| VgBvhNode {
                child_offset: n.child_offset + node_offset,
                group: if n.child_count == 0 {
                    n.group + group_base
                } else {
                    n.group
                },
                ..*n
            })
            .collect();
        let (bounds, depth) = bvh_bounds(m);
        let node_bounds: Vec<[f32; 4]> = bounds.iter().map(|b| b.to_array()).collect();
        let mut triangles = m.triangles.clone();
        triangles.resize(4 * counts[TRIANGLES] as usize, 0);
        let slot = self.mesh_slots.insert(e);
        let mesh = MeshGpu {
            bounds: mesh_bounds(m).to_array(),
            node_offset,
            level_count: m.level_count,
            pad: [0; 2],
            position_min: Vec3::from_array(m.quantization.position_min)
                .extend(0.0)
                .to_array(),
            position_extent: Vec3::from_array(m.quantization.position_extent)
                .extend(0.0)
                .to_array(),
            uv: [
                m.quantization.uv_min[0],
                m.quantization.uv_min[1],
                m.quantization.uv_extent[0],
                m.quantization.uv_extent[1],
            ],
        };
        let (d, b) = (&mut self.device, &mut self.buffers);
        let mut put = |buffer: &mut GpuBuffer, element: usize, at: u32, data: &[u8]| {
            let offset = element as u64 * u64::from(at);
            buffer.reserve(d, offset + data.len() as u64)?;
            buffer.write_at(d, offset, data)
        };
        put(
            &mut b.clusters,
            size_of::<VgCluster>(),
            start(CLUSTERS),
            bytemuck::cast_slice(&clusters),
        )?;
        put(
            &mut b.groups,
            size_of::<VgGroup>(),
            start(GROUPS),
            bytemuck::cast_slice(&groups),
        )?;
        put(
            &mut b.nodes,
            size_of::<VgBvhNode>(),
            node_offset,
            bytemuck::cast_slice(&nodes),
        )?;
        put(
            &mut b.node_bounds,
            16,
            node_offset,
            bytemuck::cast_slice(&node_bounds),
        )?;
        put(
            &mut b.vertices,
            size_of::<luna_vgeo::VgVertex>(),
            vertex_base,
            bytemuck::cast_slice(&m.vertices),
        )?;
        put(&mut b.triangles, 4, start(TRIANGLES), &triangles)?;
        put(
            &mut b.meshes,
            size_of::<MeshGpu>(),
            slot,
            bytemuck::bytes_of(&mesh),
        )?;
        if self.meshes.len() <= slot as usize {
            self.meshes.resize(slot as usize + 1, MeshInfo::default());
        }
        self.meshes[slot as usize] = MeshInfo {
            cluster_count: counts[CLUSTERS],
            node_count: counts[NODES],
            depth,
            bounds: mesh.bounds,
            ranges,
        };
        let bytes: u64 = counts
            .iter()
            .zip(POOL_ELEMENT)
            .map(|(&n, s)| u64::from(n) * s)
            .sum();
        self.mesh_uploads.0 += 1;
        self.mesh_uploads.1 += bytes;
        Ok(())
    }

    /// Geometry pool bytes up to the last mesh in use.
    fn mesh_pool_bytes(&self) -> u64 {
        self.pools
            .iter()
            .zip(POOL_ELEMENT)
            .map(|(p, s)| u64::from(p.end()) * s)
            .sum()
    }

    /// Frees the textures whose `Texture`, texels or `GpuTexture` changed or are gone. A texture
    /// gets its index, and its texels their upload, in the first frame that draws a material
    /// naming it: an image no drawn material names holds nothing here. Returns whether material
    /// rows have to be looked at again.
    fn sync_textures(&mut self, registry: &mut Registry) -> Result<bool> {
        let (texture, blob) = (
            registry.register::<Texture>(),
            registry.register_blob(PIXELS_BLOB),
        );
        let target = registry.register::<GpuTexture>();
        let changed = match self.texture_logs.poll(registry, |_| {
            vec![
                ChangeLogKey::Component(texture),
                ChangeLogKey::Blob(blob),
                ChangeLogKey::Component(target),
            ]
        }) {
            Poll::Changed(changed) => changed,
            Poll::Nothing => Vec::new(),
            Poll::Missed => {
                let mut all: Vec<Entity> = self.texture_slots.entities().collect();
                all.extend(self.textures_evicted.iter().chain(&self.textures_failed));
                registry
                    .query::<(Entity, &Texture)>()
                    .for_each(registry, |(e, _)| all.push(e));
                registry
                    .query::<(Entity, &GpuTexture)>()
                    .for_each(registry, |(e, _)| all.push(e));
                all.sort_unstable();
                all.dedup();
                all
            }
        };
        let mut any = false;
        for e in changed {
            // Whatever it holds now was never evicted and never failed to upload.
            self.textures_evicted.remove(&e);
            self.textures_failed.remove(&e);
            if render_target(registry, e) {
                // Drawn on the GPU: one that has an index is bound or copied into its layer
                // every frame, whatever changed about it.
                any |= self.texture_slots.get(e).is_none();
                continue;
            }
            self.free_grading_lut(e)?;
            let resident = self.texture_slots.get(e).is_some()
                || self.textures.find(&(e, TextureUse::Material)).is_some();
            if resident {
                self.free_texture(e)?;
            }
            any |= resident || texels(registry, e, blob).is_some();
        }
        Ok(any)
    }

    /// What a `width` x `height` texture holds on the GPU: its own chain, or its layer of the
    /// portable array.
    fn texture_bytes(&self, width: u32, height: u32) -> u64 {
        (match self.bindless() {
            true => mip_chain_len(width, height),
            false => mip_chain_len(LAYER_SIZE, LAYER_SIZE),
        }) as u64
    }

    /// Uploads texture `e` and inserts it into the resource cache. The entity must have no slot
    /// yet, and has none again when the upload fails.
    fn upload_texture(
        &mut self,
        registry: &Registry,
        e: Entity,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<()> {
        let slot = self.texture_slots.insert(e);
        let uploaded = self.upload_texture_at(registry, slot, e, width, height, rgba);
        if uploaded.is_err() {
            // A texture that is not on the GPU holds no index for a material row to point at.
            self.texture_slots.remove(e);
        }
        uploaded
    }

    fn upload_texture_at(
        &mut self,
        registry: &Registry,
        slot: u32,
        e: Entity,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<()> {
        let now = luna_resource::now_ms(registry);
        let bytes = self.texture_bytes(width, height);
        let texture = if self.bindless() {
            let d = &mut self.device;
            let mips = mip_count(width, height);
            let texture = d.create_texture(&TextureDesc {
                mip_count: mips,
                ..TextureDesc::d2(
                    TextureFormat::Rgba8Unorm,
                    width,
                    height,
                    TextureUsage::SAMPLED | TextureUsage::COPY_DST,
                )
            })?;
            write_levels(d, texture, 0, &mip_chain(width, height, rgba))?;
            ready_for_sampling(d, &[texture])?;
            let view = d.create_texture_view(&TextureViewDesc::whole(texture))?;
            if let Binder::Bindless(bindless) = &self.binder {
                bindless
                    .lock()
                    .unwrap()
                    .set_material_texture(d, slot, view)?;
            }
            Some((texture, view))
        } else {
            // A layer the array has is written now, alone. An index past its last layer is
            // written when the array is built again, larger.
            if let Some(array) = self.material_array.filter(|a| slot < a.layers) {
                let d = &mut self.device;
                write_layer(d, array.texture, slot, width, height, rgba)?;
                d.submit(&CommandList {
                    commands: vec![Command::Barrier {
                        buffers: vec![],
                        textures: vec![TextureBarrier {
                            texture: array.texture,
                            range: TextureRange {
                                base_layer: slot,
                                layer_count: 1,
                                ..TextureRange::ALL
                            },
                            before: ResourceState::CopyDst,
                            after: ResourceState::ShaderRead(CS),
                        }],
                    }],
                })?;
            }
            None
        };
        let key = (e, TextureUse::Material);
        self.textures
            .insert(key, TextureGpu { texture }, bytes, now);
        self.texture_uploads += 1;
        Ok(())
    }

    /// Frees texture `e`: its GPU objects, slot and cache entry.
    fn free_texture(&mut self, e: Entity) -> Result<()> {
        self.texture_refs.remove(&e);
        let slot = self.texture_slots.remove(e);
        if let Some(res) = self.textures.remove_key(&(e, TextureUse::Material))
            && let (Some(slot), Some(texture)) = (slot, res.texture)
        {
            self.destroy_texture(slot, texture)?;
        }
        Ok(())
    }

    /// Destroys the GPU objects of the material texture at index `slot`, which no frame binds
    /// from here on.
    fn destroy_texture(
        &mut self,
        slot: u32,
        (texture, view): (TextureHandle, TextureViewHandle),
    ) -> Result<()> {
        if let Binder::Bindless(bindless) = &self.binder {
            bindless.lock().unwrap().clear_material_texture(slot, view);
        }
        // Frames in flight may still sample it.
        self.device.wait_idle()?;
        self.device.destroy(view)?;
        self.device.destroy(texture)
    }

    /// Makes the material textures this frame draws resident and lets the others go, by the
    /// resource policy. A texture is drawn when a material that names it belongs to an
    /// instance inside the frustum of one of `views`, hidden behind something or not. A
    /// shadow map's view is none of them: it draws whole triangles and samples no texture.
    /// The textures the UI shows from the renderer's copies (`ui_shown`) are drawn too.
    ///
    /// A drawn texture is pinned for the frame. One that is not is released, so its idle time
    /// and its place in the budget's order run from the last frame that drew it. A drawn
    /// texture that is not resident is uploaded from its blob: at once when it never was, and
    /// when the policy had evicted it, while the frame's returning textures fit in
    /// `RELOAD_BYTES` (the first one always goes). An upload that would cross the budget
    /// evicts for its room first. Then the cache is swept, and the material rows are written
    /// again if a texture came or went: a row names no texture while its texture is away, so
    /// the surface shows the material's own factors, never the texels of whatever took the
    /// index.
    fn sync_drawn_textures(
        &mut self,
        registry: &mut Registry,
        views: &[[Vec4; 5]],
        ui_shown: &[Entity],
    ) -> Result<()> {
        let now = luna_resource::now_ms(registry);
        let policy = luna_resource::settings(registry);
        self.textures
            .set_policy(policy.vram_budget_bytes(), u64::from(policy.idle_ms));

        // The material rows that name a texture, and which of them an instance in view names.
        let rows = &self.material_index;
        let named: Vec<(usize, &Vec<Entity>)> = (self.material_textures.iter())
            .filter_map(|(e, textures)| Some((*rows.get(e)? as usize, textures)))
            .collect();
        let mut wanted = vec![false; self.materials.len()];
        for (row, _) in &named {
            wanted[*row] = true;
        }
        let meshes = &self.meshes;
        self.instances
            .find_drawn(|mesh| meshes[mesh as usize].bounds, views, &mut wanted);
        // A decal's material is drawn while the sphere around its box is inside a view.
        for (_, pose, decal) in decals_of(registry) {
            let Some(&row) = decal.material.and_then(|e| rows.get(&e)) else {
                continue;
            };
            let (scale, _, centre) = pose.to_scale_rotation_translation();
            let radius = scale.abs().length();
            let inside = |planes: &[Vec4; 5]| {
                (planes.iter()).all(|p| p.truncate().dot(centre) + p.w >= -radius)
            };
            if views.iter().any(inside) {
                wanted[row as usize] = false;
            }
        }
        let mut drawn: Vec<Entity> = (named.iter())
            .filter(|(row, _)| !wanted[*row])
            .flat_map(|(_, textures)| textures.iter().copied())
            .chain(ui_shown.iter().copied())
            .collect();
        drawn.sort_unstable();
        drawn.dedup();

        let released: Vec<(Entity, ResourceRef)> = (self.texture_refs.iter())
            .filter(|(e, _)| drawn.binary_search(e).is_err())
            .map(|(e, r)| (*e, *r))
            .collect();
        for (e, r) in released {
            self.textures.release(r, now);
            self.texture_refs.remove(&e);
        }

        // Before anything is evicted to make room, so nothing this frame draws can go.
        for &e in &drawn {
            self.pin_texture(e, now);
        }
        let blob = registry.register_blob(PIXELS_BLOB);
        let budget = policy.vram_budget_bytes();
        let mut changed = false;
        let mut failed = Ok(());
        let mut reloaded = 0;
        self.texture_deferred = 0;
        for &e in &drawn {
            // A render target is bound, not uploaded.
            if self.texture_refs.contains_key(&e)
                || self.textures_failed.contains(&e)
                || render_target(registry, e)
            {
                continue;
            }
            let Some((width, height, rgba)) = texels(registry, e, blob) else {
                continue;
            };
            let returning = self.textures_evicted.contains(&e);
            let bytes = self.texture_bytes(width, height);
            if returning && reloaded > 0 && reloaded + bytes > RELOAD_BYTES {
                self.texture_deferred += 1;
                continue;
            }
            // Room is made first, so the upload takes the index, and on the portable path the
            // array layer, that a texture evicted for it leaves.
            if budget > 0 && self.textures.bytes() + bytes > budget {
                let room = budget.saturating_sub(bytes).max(1);
                self.textures.set_policy(room, u64::from(policy.idle_ms));
                changed |= self.evict_textures(Some(now))?;
                self.textures.set_policy(budget, u64::from(policy.idle_ms));
            }
            if self.texture_slots.get(e).is_some() {
                self.free_texture(e)?;
            }
            if let Err(error) = self.upload_texture(registry, e, width, height, rgba) {
                // The frame reports it once; the frames after it draw without the texture.
                self.textures_failed.insert(e);
                failed = failed.and(Err(error));
                continue;
            }
            if returning {
                reloaded += bytes;
                self.texture_reloads += 1;
                self.textures_evicted.remove(&e);
            }
            self.pin_texture(e, now);
            changed = true;
        }
        if self.textures.sweep_due(now) {
            changed |= self.evict_textures(Some(now))?;
        }
        if changed {
            let written = self.material_rows_written;
            self.sync_materials(registry, true)?;
            self.material_rows_written |= written;
        }
        // The portable array is built again when a texture index has no layer in it. A texture
        // that left (evicted, despawned) leaves a layer no row points at, for the next upload.
        let layers = self.material_array.map(|a| a.layers);
        if !self.bindless() && layers.is_none_or(|n| n < self.texture_slots.capacity()) {
            self.rebuild_material_array(registry, blob)?;
        }
        failed
    }

    /// Pins texture `e`, which the frame draws, if it is resident and not pinned yet.
    fn pin_texture(&mut self, e: Entity, now: u64) {
        if !self.texture_refs.contains_key(&e)
            && let Some(r) = self.textures.find(&(e, TextureUse::Material))
            && self.textures.acquire(r, now)
        {
            self.texture_refs.insert(e, r);
        }
    }

    /// Makes resident the grading table each of `views` applies and lets the others go by the
    /// resource policy, as material textures go: a table a view applies is pinned. A view applies
    /// its table when its weight is above 0, it draws the lit image and the image is a strip of
    /// slices, `n` slices of `n` x `n` side by side; any other shape is no table. Each table is a
    /// texture of its own, one level, which the tone map filters itself, so a slice never bleeds
    /// into its neighbour.
    fn sync_grading_luts(&mut self, registry: &mut Registry, views: &mut [ViewPlan]) -> Result<()> {
        let now = luna_resource::now_ms(registry);
        let blob = registry.register_blob(PIXELS_BLOB);
        let mut applied = vec![];
        for plan in views.iter_mut() {
            let s = plan.fx_settings.grading;
            let Some(e) = s
                .grading_lut
                .filter(|_| s.grading_lut_weight > 0.0 && plan.lit())
            else {
                continue;
            };
            let Some((width, height, rgba)) =
                texels(registry, e, blob).filter(|&(w, h, _)| h >= 2 && w == h * h)
            else {
                continue;
            };
            let desc = TextureDesc::d2(
                TextureFormat::Rgba8Unorm,
                width,
                height,
                TextureUsage::SAMPLED | TextureUsage::COPY_DST,
            );
            let key = (e, TextureUse::GradingLut);
            let r = match self.textures.find(&key) {
                Some(r) => r,
                None => {
                    let d = &mut self.device;
                    let texture = d.create_texture(&desc)?;
                    write_levels(d, texture, 0, &[(width, height, rgba.to_vec())])?;
                    ready_for_sampling(d, &[texture])?;
                    let view = d.create_texture_view(&TextureViewDesc::whole(texture))?;
                    let resident = TextureGpu {
                        texture: Some((texture, view)),
                    };
                    self.texture_uploads += 1;
                    self.textures
                        .insert(key, resident, u64::from(4 * width * height), now)
                }
            };
            if !self.lut_refs.contains_key(&e) && self.textures.acquire(r, now) {
                self.lut_refs.insert(e, r);
            }
            let gpu = self.textures.get(&key).and_then(|t| t.texture);
            plan.grading_lut = gpu.map(|(texture, view)| (texture, view, desc));
            applied.push(e);
        }
        let released: Vec<(Entity, ResourceRef)> = (self.lut_refs.iter())
            .filter(|(e, _)| !applied.contains(e))
            .map(|(e, r)| (*e, *r))
            .collect();
        for (e, r) in released {
            self.textures.release(r, now);
            self.lut_refs.remove(&e);
        }
        Ok(())
    }

    /// Frees the grading table made from `e`, whose texels changed or are gone.
    fn free_grading_lut(&mut self, e: Entity) -> Result<()> {
        self.lut_refs.remove(&e);
        if let Some(resident) = self.textures.remove_key(&(e, TextureUse::GradingLut))
            && let Some((texture, view)) = resident.texture
        {
            // Frames in flight may still read it.
            self.device.wait_idle()?;
            self.device.destroy(view)?;
            self.device.destroy(texture)?;
        }
        Ok(())
    }

    /// Sweeps the cache by its policy at `now`, or without it only collects what other
    /// consumers' sweeps evicted, and frees the renderer's entries that went: the GPU objects
    /// after a device idle, and the texture index. Returns whether a texture went.
    fn evict_textures(&mut self, now: Option<u64>) -> Result<bool> {
        let mut any = false;
        for (key, value) in self.textures.evicted(now) {
            let e = match key {
                (e, TextureUse::Material) => e,
                (_, TextureUse::GradingLut) => {
                    // No view applies it, or it would be pinned; one that does uploads it again.
                    if let Some((texture, view)) = value.texture {
                        self.device.wait_idle()?;
                        self.device.destroy(view)?;
                        self.device.destroy(texture)?;
                    }
                    continue;
                }
            };
            if let (Some(slot), Some(texture)) = (self.texture_slots.remove(e), value.texture) {
                self.destroy_texture(slot, texture)?;
            }
            self.textures_evicted.insert(e);
            any = true;
        }
        Ok(any)
    }

    /// Finds the material texture indices render targets hold this frame and marks their
    /// textures used. Bindless: binds each index to an owned copy of its render-slot texture
    /// (made again with that texture). Portable: makes the layer copy on first use.
    fn sync_render_targets(&mut self, registry: &Registry, frame: &mut SlotFrame) -> Result<()> {
        self.target_slots.clear();
        let mut copies = std::mem::take(&mut self.target_copies);
        let entities: Vec<Entity> = self.texture_slots.entities().collect();
        for e in entities {
            let Some(t) = self
                .slots
                .render_target(e)
                .filter(|_| render_target(registry, e))
            else {
                continue;
            };
            let slot = self.texture_slots.get(e).unwrap();
            frame.use_texture(t.0);
            self.target_slots.push((slot, t));
            let Binder::Bindless(bindless) = &self.binder else {
                continue;
            };
            let copy = match copies.remove(&slot) {
                Some(c) if c.0 == t.0 => c,
                old => {
                    let d = &mut self.device;
                    if let Some((_, texture, view, _)) = old {
                        d.wait_idle()?;
                        d.destroy(view)?;
                        d.destroy(texture)?;
                    }
                    let usage = TextureUsage::SAMPLED | TextureUsage::COPY_DST;
                    let desc = TextureDesc::d2(t.1.format, t.1.width, t.1.height, usage);
                    let texture = d.create_texture(&desc)?;
                    d.submit(&CommandList {
                        commands: vec![Command::Barrier {
                            buffers: vec![],
                            textures: vec![TextureBarrier {
                                texture,
                                range: TextureRange::ALL,
                                before: ResourceState::Undefined,
                                after: ResourceState::ShaderRead(CS),
                            }],
                        }],
                    })?;
                    let view = d.create_texture_view(&TextureViewDesc::whole(texture))?;
                    bindless
                        .lock()
                        .unwrap()
                        .set_material_texture(d, slot, view)?;
                    (t.0, texture, view, desc)
                }
            };
            self.target_copies.insert(slot, copy);
        }
        for (slot, (_, texture, view, _)) in copies {
            self.destroy_texture(slot, (texture, view))?;
        }
        if !self.bindless() && !self.target_slots.is_empty() && self.layer_copy.is_none() {
            let d = &mut self.device;
            let bgl = layout(
                d,
                CS,
                &[
                    sampled(SampleType::Float),
                    BindingKind::Sampler(SamplerKind::Filtering),
                    storage_texture(TextureFormat::Rgba8Unorm),
                ],
            )?;
            let pipeline_layout = d.create_pipeline_layout(&[bgl])?;
            let module = d.create_shader(LAYER_COPY)?;
            let pipeline = d.create_compute_pipeline(&ComputePipelineDesc {
                layout: pipeline_layout,
                compute: ShaderEntry::new(module, "main"),
            })?;
            let sampler = d.create_sampler(&SamplerDesc {
                mag_filter: Filter::Linear,
                min_filter: Filter::Linear,
                mip_filter: Filter::Linear,
                address_mode: AddressMode::ClampToEdge,
                compare: None,
            })?;
            self.layer_copy = Some((bgl, pipeline, sampler));
        }
        Ok(())
    }

    /// Portable: gives the array's free layers back. Once at most half its layers have been
    /// in use for the resource policy's idle time (the default one where idle eviction is
    /// off), the textures move down into the lowest indices and the array is dropped, to be
    /// built again with a layer for each. Returns whether that happened: every material row
    /// is then written again. A count that hovers builds nothing back and forth: the time
    /// starts again whenever more than half are in use, and the smaller array has no free
    /// layer, so it shrinks again only after half of what it then holds has gone.
    fn shrink_material_array(&mut self, registry: &Registry) -> Result<bool> {
        let Some(array) = self.material_array.filter(|a| a.layers > 0) else {
            return Ok(false);
        };
        if self.texture_slots.len() * 2 > array.layers {
            self.array_slack_since = None;
            return Ok(false);
        }
        let now = luna_resource::now_ms(registry);
        let wait = match luna_resource::settings(registry).idle_ms {
            0 => luna_resource::DEFAULT_IDLE_MS,
            ms => ms,
        };
        let since = *self.array_slack_since.get_or_insert(now);
        if now.saturating_sub(since) < u64::from(wait) {
            return Ok(false);
        }
        self.array_slack_since = None;
        self.texture_slots.compact();
        self.material_array = None;
        self.device.destroy(array.view)?;
        self.device.destroy(array.texture)?;
        Ok(true)
    }

    /// The portable path's array texture: one `LAYER_SIZE` layer per texture index (a freed
    /// index's layer is left blank), or one white texel without textures. Every texture's
    /// texels are uploaded again from its blob.
    fn rebuild_material_array(
        &mut self,
        registry: &Registry,
        blob: luna_ecs::BlobId,
    ) -> Result<()> {
        let d = &mut self.device;
        if let Some(old) = self.material_array.take() {
            d.destroy(old.view)?;
            d.destroy(old.texture)?;
        }
        let layers = self.texture_slots.capacity();
        let size = if layers == 0 { 1 } else { LAYER_SIZE };
        let desc = TextureDesc {
            depth_or_layers: layers.max(1),
            mip_count: 32 - size.leading_zeros(),
            ..TextureDesc::d2(
                TextureFormat::Rgba8Unorm,
                size,
                size,
                // Render targets are copied into their layers by a compute pass.
                TextureUsage::SAMPLED | TextureUsage::COPY_DST | TextureUsage::STORAGE,
            )
        };
        let texture = d.create_texture(&desc)?;
        if layers == 0 {
            write_levels(d, texture, 0, &mip_chain(1, 1, &[255; 4]))?;
        }
        for layer in 0..layers {
            let texels = self
                .texture_slots
                .entity(layer)
                .and_then(|e| texels(registry, e, blob));
            if let Some((width, height, rgba)) = texels {
                write_layer(d, texture, layer, width, height, rgba)?;
            }
        }
        ready_for_sampling(d, &[texture])?;
        let view = d.create_texture_view(&TextureViewDesc {
            texture,
            dimension: ViewDimension::D2Array,
            range: TextureRange::ALL,
        })?;
        self.material_array = Some(MaterialArray {
            texture,
            view,
            desc,
            layers,
        });
        Ok(())
    }

    /// Follows the logs of `Material` and `MaterialSlots`: each changed material or list (and
    /// each list naming a changed material) gets its range of the materials buffer rewritten,
    /// and only entries that differ are uploaded. A list that changes its length moves, and
    /// every instance is resolved again.
    fn sync_materials(&mut self, registry: &mut Registry, textures_changed: bool) -> Result<()> {
        let (material, lists) = (
            registry.register::<Material>(),
            registry.register::<MaterialSlots>(),
        );
        let polled = self.material_logs.poll(registry, |_| {
            vec![
                ChangeLogKey::Component(material),
                ChangeLogKey::Component(lists),
            ]
        });
        let first = self.materials.is_empty();
        if first {
            // Index 0 is the default material.
            self.material_ranges.alloc(1);
            self.materials.push(MaterialGpu::zeroed());
        }
        let mut changed = match polled {
            // shortcut: a texture index change looks at every material; follow materials per
            // texture once scenes swap textures often.
            Poll::Changed(changed) if !textures_changed && !first => changed,
            Poll::Nothing if !textures_changed && !first => Vec::new(),
            _ => {
                let mut all: Vec<Entity> = self.material_index.keys().copied().collect();
                registry
                    .query::<(Entity, &Material)>()
                    .for_each(registry, |(e, _)| all.push(e));
                registry
                    .query::<(Entity, &MaterialSlots)>()
                    .for_each(registry, |(e, _)| all.push(e));
                all
            }
        };
        let users: Vec<Entity> = changed
            .iter()
            .filter_map(|e| self.material_users.get(e))
            .flatten()
            .copied()
            .collect();
        changed.extend(users);
        changed.sort_unstable();
        changed.dedup();

        // What each one names is kept for the frame's test of what it draws. A render target
        // gets its texture index here, drawn or not: it is bound, not uploaded. Any other
        // texture gets its index from the frame that draws it, and its row names none until
        // then.
        for &e in &changed {
            let named = material_textures_of(registry, e);
            for &t in &named {
                if render_target(registry, t) && self.texture_slots.get(t).is_none() {
                    self.texture_slots.insert(t);
                }
            }
            match named.is_empty() {
                true => self.material_textures.remove(&e),
                false => self.material_textures.insert(e, named),
            };
        }
        let slots = &self.texture_slots;
        let texture = |t: Option<Entity>| t.and_then(|t| slots.get(t)).unwrap_or(NO_TEXTURE);
        let gpu_of = |m: &Material| MaterialGpu {
            base_color: m.base_color,
            emissive: m.emissive,
            metallic: m.metallic,
            roughness: m.roughness,
            base_color_tex: texture(m.base_color_tex),
            normal_tex: texture(m.normal_tex),
            metal_rough_tex: texture(m.metal_rough_tex),
            lightmap_tex: texture(m.lightmap_tex),
            emissive_tex: texture(m.emissive_tex),
            // The two modes and the cutoff share one word: the row has no spare slot, and each is a
            // few bits. The cutoff is kept for a cutout alone, which is what makes one.
            modes: m.shading.min(2)
                | m.blend.min(3) << 2
                | match m.blend {
                    Material::CUTOUT => ((m.alpha_cutoff.clamp(0.0, 1.0) * 255.0) as u32) << 8,
                    _ => 0,
                },
            distortion: m.distortion,
        };
        let mut dirty = vec![];
        if first {
            self.materials[0] = gpu_of(&Material::default());
            dirty.push(0);
        }
        let mut moved = false;
        for e in changed {
            let list: Option<Vec<Option<Entity>>> = registry.get::<MaterialSlots>(e).map(|l| {
                let n = l
                    .materials
                    .iter()
                    .rposition(Option::is_some)
                    .map_or(1, |i| i + 1);
                l.materials[..n].to_vec()
            });
            let old_list = self.material_slots.remove(&e);
            let old_len = old_list.as_ref().map_or(1, Vec::len) as u32;
            for s in old_list.iter().flatten().flatten() {
                if let Some(u) = self.material_users.get_mut(s) {
                    u.retain(|&x| x != e);
                }
            }
            for &s in list.iter().flatten().flatten() {
                self.material_users.entry(s).or_default().push(e);
            }
            let slot = |s: &Option<Entity>| {
                let m = s.and_then(|s| registry.get::<Material>(s).copied());
                gpu_of(&m.unwrap_or_default())
            };
            let entries: Option<Vec<MaterialGpu>> = match &list {
                Some(list) => Some(list.iter().map(slot).collect()),
                None => registry.get::<Material>(e).map(|m| vec![gpu_of(m)]),
            };
            if let Some(list) = list {
                self.material_slots.insert(e, list);
            }
            let old = self.material_index.get(&e).map(|&i| (i, old_len));
            let start = match (old, &entries) {
                (Some((i, n)), Some(new)) if n == new.len() as u32 => i,
                _ => {
                    if let Some((i, n)) = old {
                        self.material_ranges.free(i, n);
                        self.material_index.remove(&e);
                    }
                    moved = true;
                    let Some(new) = &entries else { continue };
                    let i = self.material_ranges.alloc(new.len() as u32);
                    self.material_index.insert(e, i);
                    i
                }
            };
            let new = entries.unwrap();
            let end = start as usize + new.len();
            if self.materials.len() < end {
                self.materials.resize(end, MaterialGpu::zeroed());
            }
            for (i, m) in new.into_iter().enumerate() {
                let at = start as usize + i;
                if self.materials[at] != m {
                    self.materials[at] = m;
                    dirty.push(at as u32);
                }
            }
        }
        self.material_users.retain(|_, u| !u.is_empty());
        if moved {
            self.instances.invalidate();
        }
        self.material_rows_written = !dirty.is_empty();
        let bytes = size_of::<MaterialGpu>() as u64;
        let b = &mut self.buffers.materials;
        if bytes * self.materials.len() as u64 > b.desc.size {
            b.write(&mut self.device, bytemuck::cast_slice(&self.materials))?;
        } else {
            for r in crate::instances::ranges(dirty) {
                let data = &self.materials[r.start as usize..r.end as usize];
                let offset = bytes * u64::from(r.start);
                b.write_at(&mut self.device, offset, bytemuck::cast_slice(data))?;
            }
        }
        Ok(())
    }

    fn ensure_output(&mut self, width: u32, height: u32) -> Result<Output> {
        if let Some(o) = self.output
            && (o.desc.width, o.desc.height) == (width, height)
        {
            return Ok(o);
        }
        if let Some(o) = self.output.take() {
            self.device.destroy(o.view)?;
            self.device.destroy(o.texture)?;
        }
        let desc = TextureDesc::d2(
            OUTPUT_FORMAT,
            width,
            height,
            TextureUsage::RENDER_TARGET | TextureUsage::SAMPLED | TextureUsage::COPY_SRC,
        );
        let texture = self.device.create_texture(&desc)?;
        let output = Output {
            texture,
            view: self
                .device
                .create_texture_view(&TextureViewDesc::whole(texture))?,
            desc,
            written: false,
        };
        self.output = Some(output);
        Ok(output)
    }

    /// The window's surface, created on first use and reconfigured when the size changes.
    fn ensure_surface(
        &mut self,
        window: &Arc<luna_platform::Window>,
        size: (u32, u32),
    ) -> Result<()> {
        if self.surface.is_none() {
            let handle = self.device.create_surface(Box::new(window.clone()))?;
            self.surface = Some(Surface {
                handle,
                size: (0, 0),
                present: None,
            });
        }
        let surface = self.surface.as_mut().unwrap();
        configure(&mut self.device, self.variants, surface, size)
    }

    /// The native windows that show a texture this frame, each with its surface (made on first
    /// use, reconfigured on resize) and that texture; surfaces of closed windows are destroyed.
    fn native_surfaces(&mut self, registry: &mut Registry) -> Result<Vec<NativeTarget>> {
        let services = luna_platform_module::services(registry);
        let mut shown = vec![];
        registry
            .query::<(Entity, &NativeWindow)>()
            .for_each(registry, |(e, w)| {
                shown.extend(w.present.map(|t| (e.to_bits(), t)))
            });
        let mut out = vec![];
        for (id, texture) in shown {
            let (Some(window), Some(t)) = (
                services.as_ref().and_then(|s| s.native_window(id)),
                self.slots.render_target(texture),
            ) else {
                continue;
            };
            let size = window.inner_size();
            if size.width == 0 || size.height == 0 {
                continue;
            }
            if !self.natives.contains_key(&id) {
                let handle = self.device.create_surface(Box::new(window))?;
                let s = Surface {
                    handle,
                    size: (0, 0),
                    present: None,
                };
                self.natives.insert(id, s);
            }
            let surface = self.natives.get_mut(&id).unwrap();
            configure(
                &mut self.device,
                self.variants,
                surface,
                (size.width, size.height),
            )?;
            out.push((id, t));
        }
        let gone: Vec<u64> = (self.natives.keys())
            .filter(|id| !out.iter().any(|o| o.0 == **id))
            .copied()
            .collect();
        for id in gone {
            let s = self.natives.remove(&id).unwrap();
            self.device.destroy(s.handle)?;
        }
        out.into_iter()
            .map(|(id, t)| {
                let s = &self.natives[&id];
                let present = s.present.ok_or(RhiError::Unsupported(
                    "presenting to an unconfigured surface",
                ))?;
                Ok((
                    self.device.acquire_frame(s.handle)?,
                    present,
                    s.size,
                    t,
                    s.handle,
                ))
            })
            .collect()
    }
}

/// Configures `surface` for `size` (and its present pipeline for the format it gets) when the
/// size changed.
fn configure(
    device: &mut Device,
    variants: Variants,
    surface: &mut Surface,
    size: (u32, u32),
) -> Result<()> {
    if surface.size != size {
        let format = device.configure_surface(
            surface.handle,
            &SurfaceConfig {
                width: size.0,
                height: size.1,
                vsync: true,
            },
        )?;
        let srgb = matches!(
            format,
            TextureFormat::Rgba8UnormSrgb | TextureFormat::Bgra8UnormSrgb
        );
        surface.present = Some(render(
            device,
            variants,
            RenderDesc {
                shader: shaders::present,
                vertex: "fullscreen",
                fragment: Some(if srgb {
                    "present_srgb"
                } else {
                    "present_linear"
                }),
                stages: FS,
                kinds: &[sampled(SampleType::Float)],
                target: format,
                depth: None,
                cull: CullMode::None,
                blend: BlendMode::Replace,
                fragment_from: None,
            },
        )?);
        surface.size = size;
    }
    Ok(())
}

/// A native window's frame this frame: the acquired image, its present pipeline and size, the
/// render-slot texture it shows, and its surface.
type NativeTarget = (SurfaceFrame, Render, (u32, u32), SlotTexture, SurfaceHandle);

impl Gpu {
    /// Gathers the scene from the Registry, uploads it and renders one frame.
    pub fn render(
        &mut self,
        registry: &mut luna_ecs::Registry,
        config: &RendererConfig,
    ) -> Result<()> {
        let window = match config.target {
            crate::Target::Offscreen { width, height } => Some((width.max(1), height.max(1), None)),
            crate::Target::Window => luna_platform_module::main_window(registry).and_then(|w| {
                let size = w.inner_size();
                (size.width > 0 && size.height > 0).then(|| (size.width, size.height, Some(w)))
            }),
        };
        let Some((width, height, window)) = window else {
            return Ok(());
        };
        self.device.begin_frame()?;
        // The frame's CPU time, without the wait for the GPU above.
        let start = luna_platform::Instant::now();
        if let Some(window) = &window {
            self.ensure_surface(window, (width, height))?;
        }
        let uploaded_before = self.device.uploaded_bytes();
        let bind_groups_before = self.device.created_bind_groups();
        self.sync_assets(registry)?;
        // A strand set's positions are kept for a frame, for the strands' own motion.
        let scene = self
            .scene
            .get_or_insert_with(|| SceneQueries::new(registry));
        let strand_sets = sorted(registry, &mut scene.strand_sets);
        let kept: Vec<Entity> = strand_sets
            .iter()
            .filter_map(|(_, s)| s.positions)
            .collect();
        let mut slots = self.slots.prepare(&mut self.device, registry, &kept)?;
        self.sync_render_targets(registry, &mut slots)?;
        let settings = registry
            .find_singleton(RENDERER)
            .and_then(|e| registry.get::<RenderSettings>(e))
            .copied()
            .unwrap_or_default();

        // The post-process volumes, and the block every view starts from, folded per view below.
        let defaults = crate::post_fx::post_fx_defaults(registry);
        self.post_fx.sync(registry);

        // Cameras and lights: only those that changed are looked at.
        self.extract.sync(registry);
        let (cam_entity, cam_t, cam) = match self.extract.cameras.main() {
            Some((e, t, c)) => (Some(e), t, c),
            None => (None, GlobalTransform::default(), Camera::default()),
        };
        let (_, cam_rotation, _) = cam_t.to_scale_rotation_translation();

        // Instance slots: only those that changed are written.
        let material_count = self.materials.len() as u32;
        let (meshes, materials) = (&self.mesh_slots, &self.material_index);
        let dirty = self.instances.sync(registry, |m: &MeshInstance| {
            let material = m.material.and_then(|e| materials.get(&e).copied());
            Some((meshes.get(m.mesh?)?, material.unwrap_or(0)))
        });
        let instance_bytes = size_of::<crate::instances::InstanceGpu>() as u64;
        let needed = instance_bytes * u64::from(self.instances.slot_count());
        let b = &mut self.buffers.instances;
        let mut uploaded = 0;
        if needed > b.desc.size {
            // A new buffer holds nothing yet: write every slot.
            let all = self.instances.bytes(0..self.instances.slot_count());
            b.write(&mut self.device, all)?;
            uploaded = self.instances.slot_count();
        } else {
            for r in &dirty {
                let offset = instance_bytes * u64::from(r.start);
                self.device
                    .write_buffer(b.handle, offset, self.instances.bytes(r.clone()))?;
                uploaded += r.len() as u32;
            }
        }
        // The cameras with a target texture, which draw a view each before the main one.
        let wanted: Vec<_> = self
            .extract
            .cameras
            .with_targets()
            .filter_map(|(e, t, c)| Some((e, t, c, self.slots.render_target(c.target?)?)))
            // Tonemapping writes the output format.
            .filter(|(.., target)| target.1.format == OUTPUT_FORMAT)
            .collect();
        // A probe's face this frame draws, from where and how: the textures it shows and the
        // local lights it sees are wanted as a camera's are.
        let found = probes_of(registry);
        let centres: Vec<_> = (found.iter())
            .map(|(e, pose, p)| (*e, Vec3::from(pose.translation), p.update))
            .collect();
        let capture_face = self.captures.plan(&centres);
        let capture = capture_face.map(|face| {
            let turn = face_turn(face.face);
            let pose = glam::Affine3A::from_rotation_translation(turn, face.centre);
            let camera = Camera {
                fov_y: std::f32::consts::FRAC_PI_2,
                near: 0.05,
                active: 1,
                target: None,
            };
            (face, GlobalTransform::from_affine(pose), camera)
        });
        let face_size = (shaders::PROBE_FACE_SIZE, shaders::PROBE_FACE_SIZE);
        // Material textures follow what those views and the main one draw.
        let frusta: Vec<[Vec4; 5]> = (wanted.iter())
            .map(|(_, t, c, target)| (t, c, (target.1.width, target.1.height)))
            .chain([(&cam_t, &cam, (width, height))])
            .map(|(t, c, (w, h))| drawn_planes(t, c, scaled(w, h, settings.render_scale)))
            .chain(
                capture
                    .iter()
                    .map(|(_, t, c)| drawn_planes(t, c, face_size)),
            )
            .collect();
        // The UI samples the bindless path's copy of a material texture it shows; the portable
        // path's array layer is not one it can sample, so the UI uploads its own there.
        let ui_shown = match self.bindless() {
            true => crate::ui::shown_textures(registry),
            false => vec![],
        };
        self.sync_drawn_textures(registry, &frusta, &ui_shown)?;
        // The geometry outside the cluster lists, which casts into the shadow maps as the clusters
        // do: the debug overlay's casters, the strands and the dynamic meshes. Without any of
        // them no pass is added and nothing is uploaded.
        let scene = self
            .scene
            .get_or_insert_with(|| SceneQueries::new(registry));
        let sets = sorted(registry, &mut scene.line_sets);
        let mut overlay_moved = false;
        let d = match sets.is_empty() {
            true => DebugDraw::default(),
            false => DebugDraw::read(registry, &sets),
        };
        let debug = match d.is_empty() {
            false => {
                if self.debug.is_none() {
                    self.debug = Some(DebugGpu::new(&mut self.device, self.variants)?);
                }
                let rotation = cam_rotation;
                let gpu = self.debug.as_mut().unwrap();
                let (right, up) = (rotation * Vec3::X, rotation * Vec3::Y);
                Some(gpu.prepare(&mut self.device, registry, &d, right, up)?)
            }
            true => {
                // Casters the maps hold from the frame before are gone with the overlay.
                overlay_moved = self.debug.as_mut().is_some_and(DebugGpu::casters_gone);
                None
            }
        };
        let batches = self.debug.as_ref().map_or(0, DebugGpu::batches);
        let debug_counts = [
            d.lines(),
            d.triangles(),
            d.texts(),
            batches,
            d.batch_draws(),
        ]
        .map(|n| n as u32);
        let debug = debug.map(|(frame, changed)| {
            overlay_moved = changed;
            frame
        });
        // No strands add no pass.
        let slot_data = &self.slots;
        let buffer = |e: Option<Entity>| {
            let (handle, size) = slot_data.storage_buffer(e?)?;
            Some(StrandBuffer {
                handle,
                size,
                state: REST,
            })
        };
        let draws: Vec<StrandDraw> = strand_sets
            .into_iter()
            .filter_map(|(entity, set)| {
                let (positions, segments) = (buffer(set.positions)?, buffer(set.segments)?);
                let draw = StrandDraw {
                    entity,
                    positions,
                    // Positions no pass wrote this frame are where they were.
                    previous: slots.previous(positions.handle).unwrap_or(positions.handle),
                    segments,
                    set,
                };
                (segments.size >= 4).then_some(draw)
            })
            .collect();
        // Strands move their shadows when a set changed, came or went, when the data of a buffer
        // they read was set, and in every frame a render slot's pass binds the buffer their
        // positions are in, which it may write on the GPU.
        let (gpu_buffer, data) = (
            registry.register::<crate::slots::GpuBuffer>(),
            registry.register_blob(crate::slots::DATA_BLOB),
        );
        let written = match self.strand_logs.poll(registry, |_| {
            vec![
                ChangeLogKey::Component(gpu_buffer),
                ChangeLogKey::Blob(data),
            ]
        }) {
            Poll::Changed(changed) => Some(changed),
            Poll::Nothing => Some(vec![]),
            Poll::Missed => None,
        };
        let strands_moved = draws != self.drawn_strands
            || draws.iter().any(|d| {
                slots.binds_buffer(d.positions.handle)
                    || written.as_ref().is_none_or(|w| {
                        [d.set.positions, d.set.segments]
                            .iter()
                            .any(|e| e.is_some_and(|e| w.contains(&e)))
                    })
            });
        self.drawn_strands.clone_from(&draws);
        let strands = match draws.is_empty() {
            false => {
                if self.strands.is_none() {
                    self.strands = Some(StrandGpu::new(&mut self.device, self.variants)?);
                }
                let gpu = self.strands.as_mut().unwrap();
                Some(gpu.prepare(&mut self.device, draws)?)
            }
            true => {
                if let Some(gpu) = &mut self.strands {
                    gpu.forget();
                }
                None
            }
        };
        let strand_counts = strands.as_ref().map_or((0, 0), StrandFrame::counts);
        // No dynamic meshes add no pass.
        let meshes = sorted(registry, &mut self.scene.as_mut().unwrap().dynamic_meshes);
        let packed = match meshes.is_empty() {
            true => Packed::default(),
            false => Packed::new(registry, &meshes),
        };
        let dynamic = match packed.is_empty() {
            false => {
                if self.dynamic.is_none() {
                    self.dynamic = Some(DynamicGpu::new(&mut self.device, self.variants)?);
                }
                let gpu = self.dynamic.as_mut().unwrap();
                let (index, rows) = (&self.material_index, &self.materials);
                // A mesh's path is its material's blend, read from the row as the shaders read
                // it. shortcut: a cutout is kept or dropped whole, by its own alpha, since a
                // dynamic mesh has no texture coordinates to read an image's by; drop fragments
                // with `cut_away` in its passes and the shadow maps' once it has them.
                let route = |e: Option<Entity>| {
                    let i = e.and_then(|e| index.get(&e).copied()).unwrap_or(0);
                    let m = &rows[i as usize];
                    let blend = (m.modes >> 2) & 3;
                    let cutoff = ((m.modes >> 8) & 0xff) as f32 / 255.0;
                    let cut = blend == Material::CUTOUT && m.base_color[3] < cutoff;
                    (!cut).then_some((i, blend >= Material::BLEND))
                };
                let (_, _, eye) = cam_t.to_scale_rotation_translation();
                let view = (eye, cam_rotation * Vec3::NEG_Z);
                Some(gpu.prepare(&mut self.device, packed, route, view)?)
            }
            true => {
                if let Some(gpu) = &mut self.dynamic {
                    gpu.forget();
                }
                None
            }
        };
        let dynamic_counts = dynamic.as_ref().map_or((0, 0), DynamicFrame::counts);
        // What the shadow maps' cache asks: a frame that wrote no instance, uploaded no mesh and
        // wrote no material row cannot have moved a cluster or made one see-through, and one that
        // did has to redraw every map. A strand set or an overlay caster that changed redraws them
        // all too; a dynamic mesh that was written, came or went redraws the maps that reach where
        // it was or where it is.
        let dynamic_moved = self.dynamic_moves.poll(registry);
        let moved = Moved {
            everywhere: uploaded > 0
                || self.mesh_uploads.0 > 0
                || self.material_rows_written
                || strands_moved
                || overlay_moved
                || dynamic_moved.is_none(),
            spheres: dynamic_moved.unwrap_or_default(),
        };
        let (mut node_capacity, mut cluster_capacity) = (0, 0);
        for (mesh, &n) in self.meshes.iter().zip(self.instances.per_mesh()) {
            node_capacity += n * mesh.node_count;
            cluster_capacity += n * mesh.cluster_count;
        }

        // The shadow atlas's tiles go to the local lights that cast and that a view sees, by how
        // large their reach looks from the nearest such view, before the lights are written: a
        // record carries the first tile its light holds.
        let eyes: Vec<Vec3> = (wanted.iter().map(|(_, t, ..)| t))
            .chain([&cam_t])
            .chain(capture.iter().map(|(_, t, _)| t))
            .map(|t| t.to_scale_rotation_translation().2)
            .collect();
        self.atlas.left_out = self
            .extract
            .lights
            .assign_tiles(&mut self.atlas.holders, |l| {
                let (centre, reach) = (Vec3::from_slice(&l.position[..3]), l.color[3]);
                (frusta.iter().zip(&eyes))
                    .filter(|(planes, _)| {
                        (planes.iter()).all(|p| p.truncate().dot(centre) + p.w >= -reach)
                    })
                    .map(|(_, eye)| reach / eye.distance(centre).max(1e-3))
                    .max_by(f32::total_cmp)
            });

        // Lights: only those that changed are written.
        let dirty = self.extract.lights.take_dirty();
        let lights = self.extract.lights.gpu();
        let light_bytes = size_of::<LightGpu>() as u64;
        let b = &mut self.buffers.lights;
        if light_bytes * lights.len() as u64 > b.desc.size {
            b.write(&mut self.device, bytemuck::cast_slice(lights))?;
        } else {
            let live = dirty.into_iter().filter(|&i| (i as usize) < lights.len());
            for r in crate::instances::ranges(live.collect()) {
                let bytes = bytemuck::cast_slice(&lights[r.start as usize..r.end as usize]);
                b.write_at(&mut self.device, light_bytes * u64::from(r.start), bytes)?;
            }
        }
        let light_count = lights.len() as u32;
        // Decals are few and cheap to collect, so every frame writes them all rather than tracking
        // which one moved.
        let mut decals = vec![];
        for (_, pose, decal) in decals_of(registry) {
            let material = decal
                .material
                .and_then(|e| self.material_index.get(&e).copied());
            decals.push(DecalGpu::of(&pose, &decal, material.unwrap_or(0)));
        }
        if !decals.is_empty() {
            self.buffers
                .decals
                .write(&mut self.device, bytemuck::cast_slice(&decals))?;
            if self.decal_pass.is_none() {
                self.decal_pass = Some(DecalPass::new(&mut self.device, self.variants)?);
            }
        }
        self.decal_draws = decals.len() as u32;
        // Probes are few too, and a reflection that finds one needs it this frame. A probe takes
        // its faces from the array once it holds a capture; the list puts small probes first,
        // which are the ones a pixel reached by more than its bound keeps.
        let mut probes: Vec<ProbeGpu> = (found.iter())
            .map(|(e, pose, p)| ProbeGpu::of(pose, p, self.captures.layer(*e).unwrap_or(NO_LAYER)))
            .collect();
        probes.sort_by(|a, b| a.size().total_cmp(&b.size()));
        let probe_overflow = crowded(&probes);
        if !found.is_empty() && self.probe_faces.is_none() {
            self.probe_faces = Some(ProbeFaces {
                texture: self.device.create_texture(&ProbeFaces::DESC)?,
                fresh: true,
            });
        }
        if !probes.is_empty() {
            self.buffers
                .probes
                .write(&mut self.device, bytemuck::cast_slice(&probes))?;
        }
        // The tiles' view blocks: the sun's chain's budgets and switches, with no camera in them,
        // so every view shares the tiles and a tile is drawn again only when its light changed.
        let template = ViewGpu {
            viewport: [0.0, 0.0, 0.0, settings.lod_threshold_px],
            counts: [
                self.instances.slot_count(),
                0,
                0,
                sun_list(self.max_clusters),
            ],
            budgets: [
                sun_list(self.max_triangles),
                0,
                node_capacity,
                self.mesh_slots.capacity(),
            ],
            extra: [material_count, 0, 1, 0],
            ..ViewGpu::zeroed()
        };
        (self.atlas).prepare(&mut self.device, lights, &template, &moved)?;
        // The list keeps the sun at its head.
        let sun_record = lights.first().filter(|l| l.is_directional()).copied();

        let scene = self
            .scene
            .get_or_insert_with(|| SceneQueries::new(registry));
        // One sky a scene: the lowest entity's, or the default one.
        let sky = sorted(registry, &mut scene.skies)
            .first()
            .map_or_else(crate::Sky::default, |(_, s)| *s);
        // The clouds drift with the scene's clock, so a paused scene's sky holds still.
        let clock = registry
            .find_singleton(luna_ecs::CORE)
            .and_then(|core| registry.get::<luna_ecs::Time>(core))
            .copied()
            .unwrap_or_default();
        let elapsed = clock.elapsed;
        // A clock that did not move, or no clock, counts a frame as a sixtieth of a second: what
        // moved since the last frame then still moved in some time.
        let frame_seconds = match clock.delta > 0.0 {
            true => clock.delta as f32,
            false => 1.0 / 60.0,
        };
        let clouds = match sky.cloud_coverage > 0.0 {
            true => [
                sky.cloud_coverage.min(1.0),
                sky.cloud_scale.max(1e-3),
                // shortcut: the drift is never wrapped, so after days of running the noise's hash
                // loses precision; wrap it with a noise that repeats when a sky runs that long.
                (sky.cloud_speed as f64 * elapsed) as f32,
                0.0,
            ],
            false => [0.0; 4],
        };

        // Views: one per camera with a target texture, then the main view.
        let base = Frame {
            width,
            height,
            instance_slots: self.instances.slot_count(),
            nodes: node_capacity,
            clusters: cluster_capacity,
            bvh_depth: self.bvh_depth,
            occlusion: settings.occlusion,
            backface_culling: settings.backface_culling,
        };
        let time = self.started.elapsed().as_secs_f32();
        let common = ViewCommon {
            settings,
            light_grid: self.light_grid,
            instance_slots: self.instances.slot_count(),
            lights: light_count,
            max_clusters: self.max_clusters,
            max_triangles: self.max_triangles,
            node_capacity,
            mesh_slots: self.mesh_slots.capacity(),
            materials: material_count,
            time,
            dt: self.last_time.replace(time).map_or(0.0, |last| time - last),
            tiles: self.atlas.texture.is_some(),
            probes: probes.len() as u32,
            sun: sun_record,
            sky,
            clouds,
            frame_seconds,
            fog: fog_of(registry),
        };
        let mut kept = vec![];
        for (e, state) in std::mem::take(&mut self.targets) {
            match wanted.iter().any(|w| w.0 == e) {
                true => kept.push((e, state)),
                false => state.destroy(&mut self.device)?,
            }
        }
        self.targets = kept;
        let mut views = vec![];
        let mut clips = vec![];
        // The sky the texture holds as each view's passes run: a view asking for another makes it
        // again, so the views of a frame that agree share one prefilter and a still frame has none.
        let mut sky = self.sky.key;
        self.sky.fresh = sky.is_none();
        // A probe's face, first, so the views after it light with the capture it completes. It is
        // drawn as a camera would draw it, lit and before the tone map, with no post-process
        // volume, eye adaptation or debug view, and without the overlay, strands and dynamic
        // meshes, which only the main view draws.
        if let Some((face, pose, camera)) = capture {
            let state = match &mut self.capture {
                Some(state) => state,
                None => self.capture.insert(ViewState::new(&mut self.device)?),
            };
            let lit = ViewCommon {
                settings: RenderSettings {
                    debug_view: DebugView::Lit as u32,
                    ..settings
                },
                ..common
            };
            let size = face_size;
            let fx_settings = PostFx::NEUTRAL;
            let (hzb, clip, _) = state.update(
                &mut self.device,
                Some(face.probe),
                (pose, camera),
                size,
                size,
                &lit,
                &fx_settings,
                &moved,
                lights,
                texture_view_shadow_map_size(settings.shadow_map_size, size.0, size.1),
            )?;
            let view_sky = SkyKey::of(state.written.as_ref().expect("just written"));
            views.push(ViewPlan {
                prefilter_sky: sky.replace(view_sky) != Some(view_sky),
                f: Frame {
                    width: size.0,
                    height: size.1,
                    ..base
                },
                of: ViewOf::Probe,
                hzb,
                target: ViewTarget::Probe(face),
                mips: 0,
                fx_settings,
                debug_view: DebugView::Lit as u32,
                sharpens: false,
                motion_vectors: 0,
                shadows: state.shadows,
                redraw_shadows: state.redraw_shadows,
                shadows_drawn: state.shadows_drawn_before,
                shadow_passes: state.shadow_passes,
                draws_tiles: true,
                grading_lut: None,
            });
            clips.push(clip);
        }
        for (e, t, c, target) in wanted {
            let desc = target.1;
            let i = match self.targets.iter().position(|v| v.0 == e) {
                Some(i) => i,
                None => {
                    self.targets.push((e, ViewState::new(&mut self.device)?));
                    self.targets.len() - 1
                }
            };
            let size = scaled(desc.width, desc.height, settings.render_scale);
            let view = &mut self.targets[i].1;
            let (_, _, eye) = t.to_scale_rotation_translation();
            let (fx_settings, _) = self.post_fx.resolve(defaults, eye);
            let (hzb, clip, fx) = view.update(
                &mut self.device,
                Some(e),
                (t, c),
                size,
                (desc.width, desc.height),
                &common,
                &fx_settings,
                &moved,
                lights,
                texture_view_shadow_map_size(settings.shadow_map_size, desc.width, desc.height),
            )?;
            let view_sky = SkyKey::of(view.written.as_ref().expect("just written"));
            views.push(ViewPlan {
                prefilter_sky: sky.replace(view_sky) != Some(view_sky),
                f: Frame {
                    width: size.0,
                    height: size.1,
                    ..base
                },
                of: ViewOf::Camera(e),
                hzb,
                target: ViewTarget::Texture(target),
                mips: match (fx.blooms(), view.resolved_size(size)) {
                    (true, (width, height)) => bloom_mips(width, height),
                    (false, _) => 0,
                },
                fx_settings,
                debug_view: settings.debug_view,
                sharpens: fx_settings.antialiasing.sharpen > 0.0,
                motion_vectors: wants_velocity(&fx_settings, settings.debug_view) as u32,
                shadows: view.shadows,
                redraw_shadows: view.redraw_shadows,
                shadows_drawn: view.shadows_drawn_before,
                shadow_passes: view.shadow_passes,
                draws_tiles: views.is_empty(),
                grading_lut: None,
            });
            clips.push(clip);
            slots.use_texture(target.0);
        }
        let size = scaled(width, height, settings.render_scale);
        let main = (cam_t, cam);
        let (_, _, eye) = cam_t.to_scale_rotation_translation();
        let (fx_settings, blended) = self.post_fx.resolve(defaults, eye);
        let (hzb, clip, fx) = self.main.update(
            &mut self.device,
            cam_entity,
            main,
            size,
            (width, height),
            &common,
            &fx_settings,
            &moved,
            lights,
            shadow_map_size(settings.shadow_map_size),
        )?;
        let view_sky = SkyKey::of(self.main.written.as_ref().expect("just written"));
        let output = self.ensure_output(width, height)?;
        views.push(ViewPlan {
            prefilter_sky: sky.replace(view_sky) != Some(view_sky),
            f: Frame {
                width: size.0,
                height: size.1,
                ..base
            },
            of: ViewOf::Main,
            hzb,
            target: ViewTarget::Output(output),
            mips: match (fx.blooms(), self.main.resolved_size(size)) {
                (true, (width, height)) => bloom_mips(width, height),
                (false, _) => 0,
            },
            fx_settings,
            debug_view: settings.debug_view,
            sharpens: fx_settings.antialiasing.sharpen > 0.0,
            motion_vectors: wants_velocity(&fx_settings, settings.debug_view) as u32,
            shadows: self.main.shadows,
            redraw_shadows: self.main.redraw_shadows,
            shadows_drawn: self.main.shadows_drawn_before,
            shadow_passes: self.main.shadow_passes,
            draws_tiles: views.is_empty(),
            grading_lut: None,
        });
        clips.push(clip);
        self.sync_grading_luts(registry, &mut views)?;
        self.prepare_picks(registry, cam_entity)?;

        let lists = draw_lists(registry);
        if self.ui.is_none() && !lists.is_empty() {
            self.ui = Some(UiGpu::new(&mut self.device, self.variants, registry)?);
        }
        let shared: BTreeMap<Entity, crate::ui::Shared> = (ui_shown.iter())
            .filter_map(|&e| {
                let (texture, view) = self.textures.get(&(e, TextureUse::Material))?.texture?;
                let t = registry.get::<Texture>(e)?;
                let desc = TextureDesc {
                    mip_count: mip_count(t.width, t.height),
                    ..TextureDesc::d2(
                        TextureFormat::Rgba8Unorm,
                        t.width,
                        t.height,
                        TextureUsage::SAMPLED | TextureUsage::COPY_DST,
                    )
                };
                Some((e, (texture, view, desc)))
            })
            .collect();
        let slot_data = &self.slots;
        let (ui, ui_stats) = match &mut self.ui {
            Some(gpu) => gpu.prepare(
                &mut self.device,
                registry,
                &lists,
                (width, height),
                |e| slot_data.render_target(e),
                &shared,
            )?,
            None => (None, UiUploadStats::default()),
        };
        for t in ui.iter().flat_map(UiFrame::targets) {
            slots.use_texture(t.0);
        }
        let target = match &self.surface {
            Some(s) if window.is_some() => {
                let present = s.present.ok_or(RhiError::Unsupported(
                    "presenting to an unconfigured surface",
                ))?;
                Some((self.device.acquire_frame(s.handle)?, present, s.handle))
            }
            _ => None,
        };
        let natives = match window {
            Some(_) => self.native_surfaces(registry)?,
            None => vec![],
        };
        if let Binder::Bindless(b) = &self.binder {
            b.lock().unwrap().begin_frame(&mut self.device)?;
        }
        let build = luna_platform::Instant::now();
        let storage = self.pool.graph();
        let graph = self.graph(
            storage,
            &views,
            target.map(|(f, p, _)| (f, p)),
            debug.clone(),
            strands.clone(),
            dynamic.clone(),
            ui.clone(),
            &natives,
            &slots,
        );
        let compiled = graph.compile();
        let graph_build_us = build.elapsed().as_secs_f32() * 1e6;
        let result = compiled.and_then(|g| g.execute(&mut self.device, &mut self.pool));
        // The output now holds these pixels even if presenting or picking fails.
        if result.is_ok()
            && let Some(output) = &mut self.output
        {
            output.written = true;
            self.output_camera = cam_entity.map(|entity| FrameCamera {
                entity,
                pose: GlobalTransform::from_affine(Affine3A::from_rotation_translation(
                    cam_rotation,
                    eye,
                )),
                settings: cam,
                clip_from_world: clip,
            });
        }
        if let Some((_, _, surface)) = target {
            self.device.present(surface)?;
        }
        for n in &natives {
            self.device.present(n.4)?;
        }
        let list = result?;
        self.finish_picks(registry, dynamic.as_ref())?;
        if let Binder::Bindless(b) = &self.binder {
            b.lock().unwrap().end_frame(&mut self.device);
        }
        let commands = list.commands.len() as u32;
        self.last_commands = list.commands;
        self.read_counters_async();
        self.slots.finish(&mut self.device, registry, &slots);
        for (plan, clip) in views.iter().zip(clips) {
            let (state, camera) = match plan.of {
                ViewOf::Main => (&mut self.main, cam_entity),
                ViewOf::Camera(e) => {
                    let i = self.targets.iter().position(|v| v.0 == e).unwrap();
                    (&mut self.targets[i].1, Some(e))
                }
                ViewOf::Probe => (self.capture.as_mut().unwrap(), None),
            };
            // A capture's next face looks another way, so its depth hides nothing there.
            let occlusion = settings.occlusion && !matches!(plan.of, ViewOf::Probe);
            state.rendered(plan.hzb, occlusion, camera, clip);
            // A frame that resolved a temporal image leaves one for the next to reproject.
            if plan.fx_settings.antialiasing.antialiasing == 2
                && plan.lit()
                && let Some(taa) = state.taa.as_mut()
            {
                taa.front = taa.write();
                taa.valid = true;
            }
            if plan.fx_settings.reflections.reflections > 0.0
                && plan.fx_settings.reflections.reflection_temporal > 0.0
                && let Some(reflections) = state.reflections.as_mut()
            {
                reflections.front = reflections.write();
                reflections.valid = true;
            }
        }
        self.last_views = views;
        // The frame ran, so the texture holds what its last view asked for, and the probe array the
        // face it drew.
        self.sky.key = sky;
        if let Some(faces) = &mut self.probe_faces {
            faces.fresh = false;
        }
        if let Some(face) = capture_face {
            self.captures.drawn(face);
        }
        self.last_debug = debug;
        self.last_strands = strands;
        self.last_dynamic = dynamic;
        self.last_ui = ui;
        let slot_passes = slots.passes();
        self.last_slots = slots;
        let (texture_bytes, texture_pinned) = self.textures.usage();
        let all_bytes = self.textures.bytes();
        let budget = luna_resource::settings(registry).vram_budget_bytes();
        self.stats = FrameStats {
            frames: self.stats.frames + 1,
            frame_ms: start.elapsed().as_secs_f32() * 1000.0,
            width,
            height,
            instances: self.instances.len(),
            uploaded_instances: uploaded,
            scanned_instances: self.instances.scanned,
            commands,
            shadow_passes: self.last_views.iter().map(|v| v.shadow_passes).sum(),
            shadow_maps: (self.last_views.iter())
                .map(|v| v.shadows.map_or(0, |maps| maps.count as u32))
                .sum(),
            shadow_tiles: self.atlas.held(),
            shadow_tile_passes: self.atlas.redraw.len() as u32,
            shadow_casters_left_out: self.atlas.left_out,
            history_images: (self.targets.iter().map(|t| &t.1))
                .chain([&self.main])
                .map(|v| 2 * (v.taa.is_some() as u32 + v.reflections.is_some() as u32))
                .sum(),
            light_entries: self.main.light_entries.0,
            light_entries_flat: self.main.light_entries.1,
            light_entries_tiles: self.main.light_entries.2,
            light_occupied: self.main.light_entries.3,
            light_overflow: self.main.light_overflow,
            light_grid_writes: self.main.light_grid_writes,
            lights: light_count,
            debug_lines: debug_counts[0],
            debug_triangles: debug_counts[1],
            debug_texts: debug_counts[2],
            debug_batches: debug_counts[3],
            debug_batch_draws: debug_counts[4],
            strand_draws: strand_counts.0,
            strand_segments: strand_counts.1,
            dynamic_meshes: dynamic_counts.0,
            dynamic_triangles: dynamic_counts.1,
            decals: self.decal_draws,
            debug_uploaded_batch_bytes: match (&self.last_debug, &self.debug) {
                (Some(_), Some(d)) => d.uploaded_batch_bytes,
                _ => 0,
            },
            meshes: self.mesh_slots.len(),
            uploaded_meshes: self.mesh_uploads.0,
            uploaded_mesh_bytes: self.mesh_uploads.1,
            mesh_pool_bytes: self.mesh_pool_bytes(),
            materials: self.material_index.len() as u32,
            textures: self.texture_slots.len(),
            texture_bytes,
            texture_budget_bytes: budget,
            texture_pinned,
            texture_uploads: self.texture_uploads,
            texture_reloads: self.texture_reloads,
            texture_uploads_deferred: self.texture_deferred,
            texture_evicted: self.textures.evicted[0],
            texture_evicted_idle: self.textures.evicted[1],
            texture_evicted_budget: self.textures.evicted[2],
            texture_over_budget: budget > 0 && all_bytes > budget,
            texture_array_layers: self.material_array.map_or(0, |a| a.layers),
            texture_array_bytes: self.material_array.map_or(0, |a| {
                let d = a.desc;
                (mip_chain_len(d.width, d.height) * d.depth_or_layers as usize) as u64
            }),
            slot_passes,
            compiled_slot_passes: self.slots.compiled,
            ui_uploaded_bytes: ui_stats.uploaded_bytes,
            ui_draws: ui_stats.draws,
            uploaded_bytes: self.device.uploaded_bytes() - uploaded_before,
            bind_groups: self.device.created_bind_groups() - bind_groups_before,
            graph_build_us,
            views: self.last_views.len() as u32,
            post_fx_volumes: blended,
            post_fx: self
                .last_views
                .last()
                .map_or(PostFx::NEUTRAL, |v| v.fx_settings),
            bloom_passes: self
                .last_views
                .iter()
                .map(|v| match v.mips {
                    0 => 0,
                    mips => 2 * mips - 1,
                })
                .sum(),
            motion_vector_passes: self.last_views.iter().map(|v| v.motion_vectors).sum(),
            probes: found.len() as u32,
            probes_captured: (found.iter())
                .filter(|p| self.captures.layer(p.0).is_some())
                .count() as u32,
            probes_left_out: found.iter().filter(|p| !self.captures.holds(p.0)).count() as u32,
            probe_overflow,
            probe_faces_drawn: capture_face.is_some() as u32,
        };
        Ok(())
    }

    /// The last frame's graph, compiled but not run, as `describe()` JSON.
    pub fn describe_frame(&self) -> Result<serde_json::Value> {
        if self.last_views.is_empty() {
            return Err(RhiError::Validation(
                "no frame has been rendered yet".into(),
            ));
        }
        let graph = self.graph(
            RenderGraph::new(),
            &self.last_views,
            None,
            self.last_debug.clone(),
            self.last_strands.clone(),
            self.last_dynamic.clone(),
            self.last_ui.clone(),
            &[],
            &self.last_slots,
        );
        Ok(graph.compile()?.describe())
    }

    /// Reads the cull pass's counters of the last frame. Native only (blocking readback).
    pub fn counters(&mut self) -> Result<GpuCounters> {
        let bytes = self.device.read_buffer(self.main.counters.handle, 0, 128)?;
        Ok(Self::parse_counters(&bytes, self.max_clusters))
    }

    /// Reads the counters of the main view's sun cull chain, as the last frame that ran it left
    /// them. Native only (blocking readback).
    pub fn shadow_counters(&mut self) -> Result<GpuCounters> {
        let bytes = self
            .device
            .read_buffer(self.main.sun_counters.handle, 0, 128)?;
        Ok(Self::parse_counters(&bytes, sun_list(self.max_clusters)))
    }

    /// Keeps `recent_counters` and `recent_shadow_counters` up to date without waiting: takes the
    /// reads that arrived and starts one each for the frame just submitted, with at most three of
    /// each in flight.
    fn read_counters_async(&mut self) {
        // The null backend runs no shaders, so its counters say nothing about visibility.
        if self.device.capabilities().backend == BackendKind::Null {
            return;
        }
        self.device.poll();
        let lists = [
            (self.main.counters.handle, self.max_clusters),
            (self.main.sun_counters.handle, sun_list(self.max_clusters)),
        ];
        for (i, (buffer, budget)) in lists.into_iter().enumerate() {
            let reads = &mut self.counter_reads[i];
            let mut arrived = None;
            while let Some(result) = reads.front().and_then(PendingRead::take) {
                reads.pop_front();
                arrived = result.ok().or(arrived);
            }
            if reads.len() < 3
                && let Ok(read) = self.device.read_buffer_async(buffer, 0, 128)
            {
                reads.push_back(read);
            }
            if let Some(bytes) = arrived {
                let recent = match i {
                    0 => &mut self.recent_counters,
                    _ => &mut self.recent_shadow_counters,
                };
                *recent = Some(Self::parse_counters(&bytes, budget));
            }
        }
    }

    /// The counters a cull chain whose visible-cluster budget is `budget` left in `bytes`.
    fn parse_counters(bytes: &[u8], budget: u32) -> GpuCounters {
        let c: [u32; 32] = bytemuck::pod_read_unaligned(bytes);
        let blended_clusters = c[23].min(BLENDED_CLUSTERS);
        GpuCounters {
            visible_clusters: c[0].min(budget) + blended_clusters,
            // The opaque range and the cutout range.
            visible_triangles: c[2] + c[24],
            dropped_clusters: c[3],
            dropped_triangles: c[4],
            occluded_clusters: c[5],
            occluded_nodes: c[17],
            occluded_instances: c[20],
            tested_clusters: c[16],
            visible_instances: c[18],
            backfacing_clusters: c[21],
            dropped_transparent_triangles: c[22],
            blended_clusters,
        }
    }

    /// The exposure shift eye adaptation holds for the main view (`camera` `None`) or for camera
    /// `camera`'s view into its target, in EV; `None` before that view measured a frame. Native
    /// only (blocking readback).
    pub fn adapted_exposure(&mut self, camera: Option<Entity>) -> Result<Option<f32>> {
        let state = match camera {
            None => &self.main,
            Some(e) => match self.targets.iter().find(|v| v.0 == e) {
                Some(view) => &view.1,
                None => return Err(RhiError::Validation("no view of that camera".into())),
            },
        };
        let bytes = self.device.read_buffer(state.exposure.handle, 0, 8)?;
        let [ev, measured] = bytemuck::pod_read_unaligned::<[u32; 2]>(&bytes);
        Ok((measured != 0).then_some(f32::from_bits(ev)))
    }

    fn camera_view(&self, camera: Option<Entity>) -> Option<&ViewState> {
        match camera {
            None => Some(&self.main),
            Some(camera) if self.main.camera == Some(camera) => Some(&self.main),
            Some(camera) => self
                .targets
                .iter()
                .find(|(entity, _)| *entity == camera)
                .map(|(_, view)| view),
        }
    }

    pub(crate) fn camera_ray(
        &self,
        camera: Option<Entity>,
        point: [f32; 2],
    ) -> std::result::Result<crate::CameraRay, i32> {
        use luna_abi::status::{INVALID, NOT_FOUND};
        let state = self.camera_view(camera).ok_or(NOT_FOUND)?;
        let view = state.written.as_ref().ok_or(NOT_FOUND)?;
        let (width, height) = (state.output_size.0 as f32, state.output_size.1 as f32);
        let [x, y] = point;
        if !(0.0..width).contains(&x) || !(0.0..height).contains(&y) {
            return Err(INVALID);
        }
        let world_from_clip = Mat4::from_cols_array(&view.world_from_clip);
        let origin = Vec4::from_array(view.eye).truncate();
        let near =
            world_from_clip * Vec4::new(x / width * 2.0 - 1.0, 1.0 - y / height * 2.0, 1.0, 1.0);
        let direction = (near.truncate() / near.w - origin)
            .try_normalize()
            .ok_or(NOT_FOUND)?;
        Ok(crate::CameraRay {
            origin: origin.to_array(),
            direction: direction.to_array(),
        })
    }

    pub(crate) fn camera_project(
        &self,
        camera: Option<Entity>,
        position: [f32; 3],
    ) -> std::result::Result<crate::CameraProjection, i32> {
        use luna_abi::status::{INVALID, NOT_FOUND};
        let position = Vec3::from_array(position);
        if !position.is_finite() {
            return Err(INVALID);
        }
        let state = self.camera_view(camera).ok_or(NOT_FOUND)?;
        let view = state.written.as_ref().ok_or(NOT_FOUND)?;
        let clip = Mat4::from_cols_array(&view.clip_from_world) * position.extend(1.0);
        if clip.w <= 0.0 || clip.z > clip.w {
            return Err(NOT_FOUND);
        }
        let ndc = clip.truncate() / clip.w;
        let (width, height) = state.output_size;
        let point = [
            (ndc.x + 1.0) * 0.5 * width as f32,
            (1.0 - ndc.y) * 0.5 * height as f32,
        ];
        if !point.into_iter().all(f32::is_finite) {
            return Err(INVALID);
        }
        Ok(crate::CameraProjection { point })
    }

    fn prepare_picks(&mut self, registry: &mut Registry, main: Option<Entity>) -> Result<()> {
        if cfg!(target_arch = "wasm32") {
            return Ok(());
        }
        for view in
            std::iter::once(&mut self.main).chain(self.targets.iter_mut().map(|(_, view)| view))
        {
            view.picks.clear();
        }
        let mut requests = Vec::new();
        registry
            .query::<(Entity, &crate::RenderPick)>()
            .for_each(registry, |(entity, request)| {
                requests.push((entity, *request))
            });
        for (entity, request) in requests {
            let view = match request.camera {
                None => Some(&mut self.main),
                camera if camera == main => Some(&mut self.main),
                Some(camera) => self
                    .targets
                    .iter_mut()
                    .find(|(e, _)| *e == camera)
                    .map(|(_, view)| view),
            };
            if !view.is_some_and(|view| view.queue_pick(entity, request.point)) {
                registry.remove::<crate::RenderPick>(entity);
                registry.insert(entity, (crate::RenderPickResult::default(),));
            }
        }
        for view in
            std::iter::once(&mut self.main).chain(self.targets.iter_mut().map(|(_, view)| view))
        {
            if view.picks.is_empty() {
                continue;
            }
            let mut data = vec![[view.picks.len() as u32, 0, 0, 0]];
            data.extend(view.picks.iter().map(|(_, [x, y])| [*x, *y, u32::MAX, 0]));
            if view.pick_buffer.is_none() {
                view.pick_buffer = Some(GpuBuffer::new(
                    &mut self.device,
                    16 * data.len() as u64,
                    BufferUsage::STORAGE | BufferUsage::COPY_SRC,
                )?);
            }
            view.pick_buffer
                .as_mut()
                .unwrap()
                .write(&mut self.device, bytemuck::cast_slice(&data))?;
        }
        Ok(())
    }

    fn finish_picks(
        &mut self,
        registry: &mut Registry,
        dynamic: Option<&DynamicFrame>,
    ) -> Result<()> {
        for state in
            std::iter::once(&mut self.main).chain(self.targets.iter_mut().map(|(_, view)| view))
        {
            if state.picks.is_empty() {
                continue;
            }
            let buffer = state.pick_buffer.unwrap().handle;
            let data = self
                .device
                .read_buffer(buffer, 16, 16 * state.picks.len() as u64)?;
            let view = state.written.as_ref().unwrap();
            let world = Mat4::from_cols_array(&view.world_from_clip);
            let [width, height, _, _] = view.viewport;
            let (rows, _) = data.as_chunks::<16>();
            for (&(request, _), row) in state.picks.iter().zip(rows) {
                let [x, y, slot, bits] = bytemuck::pod_read_unaligned::<[u32; 4]>(row);
                let entity = if slot < DYNAMIC_MESH {
                    self.instances.entity(slot)
                } else if slot == u32::MAX {
                    None
                } else {
                    dynamic.and_then(|frame| frame.entity(slot))
                };
                let result = entity.map_or_else(crate::RenderPickResult::default, |entity| {
                    let depth = f32::from_bits(bits);
                    let x = (x as f32 + 0.5) / width * 2.0 - 1.0;
                    let y = 1.0 - (y as f32 + 0.5) / height * 2.0;
                    let hit = world * Vec4::new(x, y, depth, 1.0);
                    crate::RenderPickResult {
                        entity: Some(entity),
                        depth,
                        position: (hit.truncate() / hit.w).to_array(),
                    }
                });
                registry.remove::<crate::RenderPick>(request);
                registry.insert(request, (result,));
            }
        }
        Ok(())
    }

    /// The contents of `GpuBuffer` entity `e` with `STORAGE` usage, `None` without one. Native
    /// only (blocking readback).
    pub fn read_buffer(&mut self, e: Entity) -> Option<Result<Vec<u8>>> {
        let (handle, size) = self.slots.storage_buffer(e)?;
        Some(self.device.read_buffer(handle, 0, size))
    }

    /// The last frame as tightly packed sRGB RGBA8 rows and its camera. Native only.
    pub fn read_output(&mut self) -> Result<(Image, Option<FrameCamera>)> {
        let output = self
            .output
            .filter(|o| o.written)
            .ok_or(RhiError::Validation(
                "no frame has been rendered yet".into(),
            ))?;
        let (width, height) = (output.desc.width, output.desc.height);
        let row = (width * 4).next_multiple_of(256);
        let desc = BufferDesc {
            size: u64::from(row * height),
            usage: BufferUsage::COPY_DST | BufferUsage::COPY_SRC,
        };
        let readback = self.device.create_buffer(&desc)?;
        let mut graph = RenderGraph::new();
        let texture = output.import(&mut graph);
        let dst = graph.import_buffer(
            "readback",
            readback,
            desc,
            ResourceState::Undefined,
            ResourceState::CopyDst,
        );
        graph
            .add_pass("readback", PassKind::Transfer)
            .texture(texture, Access::CopySrc)
            .buffer(dst, Access::CopyDst)
            .record(move |ctx| {
                let src = TextureRegion {
                    texture: ctx.texture(texture),
                    mip: 0,
                    origin: [0; 3],
                    size: [width, height, 1],
                };
                let dst = ctx.buffer(dst);
                ctx.push(Command::CopyTextureToBuffer {
                    src,
                    dst,
                    dst_offset: 0,
                    bytes_per_row: row,
                });
                Ok(())
            });
        let result = graph
            .compile()
            .and_then(|g| g.execute(&mut self.device, &mut self.pool))
            .and_then(|_| self.device.read_buffer(readback, 0, desc.size));
        self.device.destroy(readback)?;
        let bytes = result?;
        let rgba = bytes
            .chunks(row as usize)
            .flat_map(|r| &r[..width as usize * 4])
            .copied()
            .collect();
        Ok((
            Image {
                width,
                height,
                rgba,
            },
            self.output_camera,
        ))
    }

    /// One frame's graph: the scene buffers once, then each view's passes, the main view
    /// (last in `views`) with the overlays, slot passes and presenting.
    #[allow(clippy::too_many_arguments)]
    fn graph(
        &self,
        mut g: RenderGraph<'static>,
        views: &[ViewPlan],
        surface: Option<(SurfaceFrame, Render)>,
        debug: Option<DebugFrame>,
        strands: Option<StrandFrame>,
        dynamic: Option<DynamicFrame>,
        ui: Option<UiFrame>,
        natives: &[NativeTarget],
        slots: &SlotFrame,
    ) -> RenderGraph<'static> {
        let b = &self.buffers;
        let scene = Scene {
            clusters: b.clusters.import(&mut g, "clusters"),
            groups: b.groups.import(&mut g, "groups"),
            vertices: b.vertices.import(&mut g, "vertices"),
            triangles: b.triangles.import(&mut g, "triangles"),
            instances: b.instances.import(&mut g, "instances"),
            nodes: b.nodes.import(&mut g, "nodes"),
            node_bounds: b.node_bounds.import(&mut g, "node_bounds"),
            meshes: b.meshes.import(&mut g, "meshes"),
            lights: b.lights.import(&mut g, "lights"),
            decals: b.decals.import(&mut g, "decals"),
            probes: b.probes.import(&mut g, "probes"),
            materials: b.materials.import(&mut g, "materials"),
            sky_faces: self.sky.import(&mut g),
            probe_faces: match &self.probe_faces {
                Some(faces) => faces.import(&mut g),
                None => g.create_texture(
                    "no_probe_faces",
                    TextureDesc::d2(TextureFormat::Rgba16Float, 1, 1, TextureUsage::SAMPLED),
                ),
            },
            atlas: self.atlas.import(&mut g),
        };
        let mut imports = Imports::default();
        // UI roots drawing into textures go first, so every view samples them this frame.
        let binder = &self.binder;
        let ui = ui.map(|ui| {
            let imported = ui.import(&mut g, |g, t| imports.texture(g, t));
            ui.add_offscreen_passes(&mut g, binder, &imported, |g, t| imports.texture(g, t));
            (ui, imported)
        });
        // Native windows show their roots' textures, drawn just above.
        for &(frame, present, (width, height), t, _) in natives {
            let src = imports.texture(&mut g, t);
            let desc = TextureDesc::d2(OUTPUT_FORMAT, width, height, TextureUsage::RENDER_TARGET);
            let undefined = ResourceState::Undefined;
            let swapchain = g.import_texture(
                "native_swapchain",
                frame.texture,
                desc,
                undefined,
                ResourceState::Present,
            );
            g.add_pass("present_native", PassKind::Render)
                .texture(src, Access::Sampled(FS))
                .color_attachment(swapchain, LoadOp::Clear([0.0; 4]), StoreOp::Store)
                .record({
                    let binder = binder.clone();
                    move |ctx| {
                        let res = [tex(ctx, src)?];
                        ctx.push(Command::SetRenderPipeline(present.1));
                        binder.bind(ctx, present.0, &res)?;
                        ctx.push(fullscreen());
                        Ok(())
                    }
                });
        }
        // Render targets reach the material resolve through copies: on the bindless path an
        // owned texture per target, on the portable one their layers of the material array.
        let rest = ResourceState::ShaderRead(CS);
        let material_targets: Vec<(u32, TextureId)> = (self.target_slots.iter())
            .map(|&(slot, t)| (slot, imports.texture(&mut g, t)))
            .collect();
        let mut sampled_targets = vec![];
        for &(slot, target) in &material_targets {
            let Some(&(_, copy, _, desc)) = self.target_copies.get(&slot) else {
                continue;
            };
            let id = g.import_texture("material_target", copy, desc, rest, rest);
            g.add_pass("material_target", PassKind::Transfer)
                .texture(target, Access::CopySrc)
                .texture(id, Access::CopyDst)
                .record(move |ctx| {
                    let region = |texture| TextureRegion {
                        texture,
                        mip: 0,
                        origin: [0; 3],
                        size: [desc.width, desc.height, 1],
                    };
                    let (src, dst) = (region(ctx.texture(target)), region(copy));
                    ctx.push(Command::CopyTextureToTexture { src, dst });
                    Ok(())
                });
            sampled_targets.push(id);
        }
        if let (Some(copy), Some(array)) = (self.layer_copy, self.material_array)
            && !self.bindless()
            && !material_targets.is_empty()
        {
            let id = g.import_texture("material_textures", array.texture, array.desc, rest, rest);
            copy_layers(&mut g, copy, id, array.desc, &material_targets);
            sampled_targets.push(id);
        }
        // What casts into the shadow maps besides the clusters, imported once for every view.
        // shortcut: the atlas tiles are drawn in the frame's first view, so with a camera target
        // drawn before the main view they read strand positions before the main view's slot passes
        // write them: a frame late, or two in a frame a pass writes them, whose buffer then still
        // holds the frame before last's; draw the tiles after the slot passes if a scene shows it.
        let casters = Casters {
            dynamic: dynamic.map(|d| {
                let buffers = d.import(&mut g);
                (d, buffers)
            }),
            strands: strands.map(|s| {
                let buffers = s.import(&mut g, &mut imports);
                (s, buffers)
            }),
            debug: debug.map(|d| {
                let buffers = d.import(&mut g);
                (d, buffers)
            }),
        };
        let (main, cameras) = views.split_last().expect("a frame has a main view");
        let none = SlotFrame::default();
        for plan in cameras {
            let extras = (None, &casters, false, None);
            let sampled = &sampled_targets;
            self.view_passes(&mut g, &scene, plan, &mut imports, sampled, extras, &none);
        }
        let extras = (surface, &casters, true, ui);
        let sampled = &sampled_targets;
        self.view_passes(&mut g, &scene, main, &mut imports, sampled, extras, slots);
        g
    }

    /// The passes of one view: culling, raster, material resolve, lighting and tonemapping into
    /// the view's target, with the `extras` (the main view's) and `slots` passes in between.
    #[allow(clippy::too_many_arguments)]
    fn view_passes(
        &self,
        g: &mut RenderGraph<'static>,
        scene: &Scene,
        plan: &ViewPlan,
        imports: &mut Imports,
        sampled_targets: &[TextureId],
        (surface, casters, main_view, ui): Extras,
        slots: &SlotFrame,
    ) {
        // The main view draws the overlay, the strands and the dynamic meshes; every view's
        // shadow maps take what they cast.
        let (debug, strands, dynamic) = (
            casters.debug.as_ref().filter(|_| main_view),
            casters.strands.as_ref().filter(|_| main_view),
            casters.dynamic.as_ref().filter(|_| main_view),
        );
        let p = self.pipelines;
        let binder = &self.binder;
        let (f, hzb_state) = (plan.f, plan.hzb);
        let state = match plan.of {
            ViewOf::Main => &self.main,
            ViewOf::Camera(e) => &self.targets.iter().find(|v| v.0 == e).unwrap().1,
            ViewOf::Probe => self.capture.as_ref().unwrap(),
        };
        let hzb_view = state.hzb_views[0];
        let mip_views = &state.hzb_views[1..];
        // The portable resolve binds the material array texture and its sampler.
        let material_fetch = match (binder, self.material_array) {
            (Binder::Portable, Some(a)) => Some((a.view, self.sampler)),
            _ => None,
        };
        let indirect_count = self.device.capabilities().draw_indirect_count;
        let Scene {
            clusters,
            groups,
            vertices,
            triangles,
            instances,
            nodes,
            node_bounds,
            meshes,
            lights,
            decals,
            probes,
            materials,
            sky_faces,
            probe_faces,
            atlas,
        } = *scene;
        let view = state.view.import(g, "view");
        // This view's own light grid: built from its projection, so each camera has its own.
        let light_runs = state.light_runs.import(g, "light_runs");
        let light_indices = state.light_indices.import(g, "light_indices");
        // The post-process block the lighting (fog, sky) and tonemap passes read.
        let fx_buffer = state.fx.import(g, "post_fx");
        // Pass 1 queues each node at most once from 0; from `f.nodes` pass 1 leaves (or pass 2
        // seeds) each node at most once.
        let node_queue = g.create_buffer(
            "node_queue",
            BufferDesc {
                size: 16 * u64::from(f.nodes.max(1).next_power_of_two()),
                usage: BufferUsage::STORAGE,
            },
        );
        let instance_candidates = g.create_buffer(
            "instance_candidates",
            BufferDesc {
                size: 4 * u64::from(f.instance_slots.max(1).next_power_of_two()),
                usage: BufferUsage::STORAGE,
            },
        );
        let counters = state.counters.import(g, "counters");
        let args = state.args.import(g, "args");
        // The clusters the visibility pass draws, then the blended ones the gather reads.
        let visible = g.create_buffer(
            "visible_clusters",
            BufferDesc {
                size: 16 * u64::from(self.max_clusters + BLENDED_CLUSTERS),
                usage: BufferUsage::STORAGE,
            },
        );
        let work = g.create_buffer(
            "cluster_work",
            BufferDesc {
                size: 16 * u64::from(f.clusters.max(1).next_power_of_two()),
                usage: BufferUsage::STORAGE,
            },
        );
        let visible_triangles = g.create_buffer(
            "visible_triangles",
            BufferDesc {
                size: 4 * u64::from(self.max_triangles),
                usage: BufferUsage::STORAGE,
            },
        );
        // The transparent triangles: a header, then four regions of TRANSPARENT_TOTAL words -- the
        // entries as gathered (in the end, in the order they are drawn), their depths (then keys),
        // the entries moved to their slices, and those entries' keys. The shaders index by the
        // same numbers; a test holds the two in step, because changing one and not the other
        // writes past these buffers and the forward pass then silently draws nothing.
        let transparent = g.create_buffer(
            "transparent",
            BufferDesc {
                size: 4 * u64::from(TRANSPARENT_LIST_HEADER + 4 * TRANSPARENT_TOTAL),
                usage: BufferUsage::STORAGE | BufferUsage::COPY_DST,
            },
        );
        // The dispatches of the passes that put the list in order, which the gather writes. Apart
        // from the list, because a pass cannot bind the buffer its dispatch is read from.
        let transparent_args = g.create_buffer(
            "transparent_args",
            BufferDesc {
                size: 32,
                usage: BufferUsage::STORAGE | BufferUsage::INDIRECT | BufferUsage::COPY_DST,
            },
        );
        // The forward pass's draw and the sums of the pass that gives the slices their room,
        // then three words a slice: its count, where its room starts and how many it keeps. The
        // draw and the counts start every frame at zero.
        let slices_cleared = 4 * u64::from(TRANSPARENT_SLICE_HEADER + TRANSPARENT_BUCKETS);
        let transparent_slices = g.create_buffer(
            "transparent_slices",
            BufferDesc {
                size: 4 * u64::from(TRANSPARENT_SLICE_HEADER + 3 * TRANSPARENT_BUCKETS),
                usage: BufferUsage::STORAGE | BufferUsage::INDIRECT | BufferUsage::COPY_DST,
            },
        );
        // Frame images by `FrameTarget`, for the passes of render slots.
        let mut targets: Targets = [None; 6];
        let mut texture = |name: &'static str, format, usage| {
            let desc = TextureDesc::d2(format, f.width, f.height, usage | TextureUsage::SAMPLED);
            let id = g.create_texture(name, desc);
            if let Some(t) = FrameTarget::ALL.iter().find(|t| t.name() == name) {
                targets[*t as usize] = Some((id, desc));
            }
            id
        };
        let target = TextureUsage::RENDER_TARGET;
        let storage = TextureUsage::STORAGE;
        let vis = texture("vis", TextureFormat::R32Uint, target);
        let depth = texture(
            "depth",
            TextureFormat::Depth32Float,
            target | TextureUsage::COPY_SRC,
        );
        // Dynamic meshes draw into the G-buffer after the material resolve.
        let albedo = texture("albedo_metal", TextureFormat::Rgba8Unorm, storage | target);
        let normal = texture("normal_rough", TextureFormat::Rgba16Float, storage | target);
        let emissive = texture("emissive", TextureFormat::Rgba16Float, storage | target);
        // Strands draw into it after lighting.
        // Copied so the transparent pass can read what it is about to draw over, which it cannot do
        // from the attachment it writes.
        let hdr = texture(
            "hdr",
            TextureFormat::Rgba16Float,
            storage | target | TextureUsage::COPY_SRC,
        );
        let (out, out_desc, output_view) = match plan.target {
            ViewTarget::Output(o) => (o.import(g), o.desc, Some(o.view)),
            ViewTarget::Texture(t) => (imports.texture(g, t), t.1, None),
            // A capture ends before the tone map, and no slot's passes run in it.
            ViewTarget::Probe(_) => {
                let (id, desc) = targets[FrameTarget::Hdr as usize].unwrap();
                (id, desc, None)
            }
        };
        targets[FrameTarget::Output as usize] = Some((out, out_desc));
        let hzb = hzb_state.import(g);
        // A slot's passes may replace frame images; later passes take the current ones.
        let slot = |g: &mut RenderGraph<'static>, s: Slot, t: &mut Targets, i: &mut Imports| {
            slots.add_passes(g, s, t, i);
            FrameTarget::ALL.map(|f| t[f as usize].unwrap().0)
        };
        slot(g, Slot::Simulate, &mut targets, imports);

        g.add_pass("clear", PassKind::Transfer)
            .buffer(counters, Access::CopyDst)
            .record(move |ctx| {
                let buffer = ctx.buffer(counters);
                ctx.push(Command::ClearBuffer {
                    buffer,
                    offset: 0,
                    size: 128,
                });
                Ok(())
            });

        // The camera's cull chain, and the sun's further down, bind the same scene with lists of
        // their own.
        let camera = Lists {
            view,
            counters,
            args,
            visible,
            visible_triangles,
        };
        // Tests the clusters the traversal queued (pass 2: and those pass 1 left), dispatched
        // indirectly by the last traversal setup.
        let cull =
            |g: &mut RenderGraph<'static>, l: Lists, name: &'static str, pipeline: Compute| {
                let Lists {
                    view,
                    counters,
                    args,
                    visible,
                    ..
                } = l;
                g.add_pass(name, PassKind::Compute)
                    .buffer(args, Access::IndirectArgs)
                    .buffer(view, Access::Uniform(CS))
                    .buffer(clusters, Access::StorageRead(CS))
                    .buffer(groups, Access::StorageRead(CS))
                    .buffer(instances, Access::StorageRead(CS))
                    .buffer(work, Access::StorageWrite(CS))
                    .buffer(visible, Access::StorageWrite(CS))
                    .buffer(counters, Access::StorageWrite(CS))
                    .texture(hzb, Access::Sampled(CS))
                    .buffer(materials, Access::StorageRead(CS))
                    .record({
                        let binder = binder.clone();
                        move |ctx| {
                            let ids = [view, clusters, groups, instances, work, visible, counters];
                            let mut res = buffers(ctx, &ids);
                            res.push(BindingResource::TextureView(hzb_view));
                            res.push(BindingResource::whole(ctx.buffer(materials)));
                            let buffer = ctx.buffer(args);
                            ctx.push(Command::SetComputePipeline(pipeline.1));
                            binder.bind(ctx, pipeline.0, &res)?;
                            ctx.push(Command::DispatchIndirect { buffer, offset: 32 });
                            Ok(())
                        }
                    });
            };

        let finalize = |g: &mut RenderGraph<'static>, l: Lists, name: Name, pipeline: Compute| {
            let Lists {
                view,
                counters,
                args,
                ..
            } = l;
            g.add_pass(name, PassKind::Compute)
                .buffer(view, Access::Uniform(CS))
                .buffer(counters, Access::StorageWrite(CS))
                .buffer(args, Access::StorageWrite(CS))
                .record({
                    let binder = binder.clone();
                    move |ctx| {
                        let res = buffers(ctx, &[view, counters, args]);
                        ctx.push(Command::SetComputePipeline(pipeline.1));
                        binder.bind(ctx, pipeline.0, &res)?;
                        ctx.push(Command::Dispatch { x: 1, y: 1, z: 1 });
                        Ok(())
                    }
                });
        };

        // One indirect pass per BVH level, each after a setup pass that turns the queue counters
        // into its node range; the last setup also sizes the cluster cull.
        let traverse =
            |g: &mut RenderGraph<'static>, l: Lists, prefix: [&'static str; 2], start, pipeline| {
                let Lists {
                    view,
                    counters,
                    args,
                    ..
                } = l;
                for level in 0..=f.bvh_depth {
                    let setup = if level == 0 { start } else { p.traverse_next };
                    finalize(g, l, Name::indexed(prefix[0], level.into()), setup);
                    if level == f.bvh_depth {
                        break;
                    }
                    let pipeline: Compute = pipeline;
                    g.add_pass(Name::indexed(prefix[1], level.into()), PassKind::Compute)
                        .buffer(args, Access::IndirectArgs)
                        .buffer(view, Access::Uniform(CS))
                        .buffer(groups, Access::StorageRead(CS))
                        .buffer(instances, Access::StorageRead(CS))
                        .buffer(nodes, Access::StorageRead(CS))
                        .buffer(node_bounds, Access::StorageRead(CS))
                        .buffer(node_queue, Access::StorageWrite(CS))
                        .buffer(work, Access::StorageWrite(CS))
                        .buffer(counters, Access::StorageWrite(CS))
                        .texture(hzb, Access::Sampled(CS))
                        .record({
                            let binder = binder.clone();
                            move |ctx| {
                                let ids = [
                                    view,
                                    groups,
                                    instances,
                                    nodes,
                                    node_bounds,
                                    node_queue,
                                    work,
                                    counters,
                                ];
                                let mut res = buffers(ctx, &ids);
                                res.push(BindingResource::TextureView(hzb_view));
                                let buffer = ctx.buffer(args);
                                ctx.push(Command::SetComputePipeline(pipeline.1));
                                binder.bind(ctx, pipeline.0, &res)?;
                                ctx.push(Command::DispatchIndirect { buffer, offset: 80 });
                                Ok(())
                            }
                        });
                }
            };

        // Pass 1 covers every instance slot; pass 2 the instances pass 1 left, dispatched
        // indirectly.
        let instance_cull = |g: &mut RenderGraph<'static>,
                             l: Lists,
                             name: &'static str,
                             pipeline: Compute,
                             second| {
            let Lists {
                view,
                counters,
                args,
                ..
            } = l;
            let slots = f.instance_slots.div_ceil(64);
            g.add_pass(name, PassKind::Compute)
                .buffer(args, Access::IndirectArgs)
                .buffer(view, Access::Uniform(CS))
                .buffer(meshes, Access::StorageRead(CS))
                .buffer(instances, Access::StorageRead(CS))
                .buffer(node_queue, Access::StorageWrite(CS))
                .buffer(instance_candidates, Access::StorageWrite(CS))
                .buffer(counters, Access::StorageWrite(CS))
                .texture(hzb, Access::Sampled(CS))
                .record({
                    let binder = binder.clone();
                    move |ctx| {
                        let ids = [
                            view,
                            meshes,
                            instances,
                            node_queue,
                            instance_candidates,
                            counters,
                        ];
                        let mut res = buffers(ctx, &ids);
                        res.push(BindingResource::TextureView(hzb_view));
                        let buffer = ctx.buffer(args);
                        ctx.push(Command::SetComputePipeline(pipeline.1));
                        binder.bind(ctx, pipeline.0, &res)?;
                        ctx.push(if second {
                            Command::DispatchIndirect { buffer, offset: 96 }
                        } else {
                            Command::Dispatch {
                                x: slots.clamp(1, MAX_GROUPS_PER_DIM),
                                y: slots.div_ceil(MAX_GROUPS_PER_DIM).max(1),
                                z: 1,
                            }
                        });
                        Ok(())
                    }
                });
        };

        let expand = |g: &mut RenderGraph<'static>,
                      l: Lists,
                      name: &'static str,
                      pipeline: Compute,
                      offset| {
            let Lists {
                view,
                counters,
                args,
                visible,
                visible_triangles,
            } = l;
            g.add_pass(name, PassKind::Compute)
                .buffer(args, Access::IndirectArgs)
                .buffer(view, Access::Uniform(CS))
                .buffer(counters, Access::StorageRead(CS))
                .buffer(visible, Access::StorageRead(CS))
                .buffer(visible_triangles, Access::StorageWrite(CS))
                .record({
                    let binder = binder.clone();
                    move |ctx| {
                        let res = buffers(ctx, &[view, counters, visible, visible_triangles]);
                        let buffer = ctx.buffer(args);
                        ctx.push(Command::SetComputePipeline(pipeline.1));
                        binder.bind(ctx, pipeline.0, &res)?;
                        ctx.push(Command::DispatchIndirect { buffer, offset });
                        Ok(())
                    }
                });
        };

        let (raster, cutout) = if f.backface_culling {
            (p.raster, p.raster_cutout)
        } else {
            (p.raster_all, p.raster_cutout_all)
        };
        // One draw record per range of the visible triangles, counted on the GPU where draws can
        // be: where `second` picks the records of the second cull pass, `cutout` those of the
        // cutout range.
        let draw_range = move |buffer, second: bool, cutout: bool| {
            let (offset, count_offset) = match (cutout, second) {
                (false, false) => (0, 112),
                (false, true) => (64, 116),
                (true, false) => (144, 120),
                (true, true) => (160, 124),
            };
            if indirect_count {
                Command::DrawIndirectCount {
                    buffer,
                    offset,
                    count_buffer: buffer,
                    count_offset,
                    max_count: 1,
                }
            } else {
                Command::DrawIndirect {
                    buffer,
                    offset,
                    count: 1,
                }
            }
        };
        // Pass 2 draws on top of pass 1.
        let raster = |g: &mut RenderGraph<'static>, name: &'static str, second: bool| {
            let (vis_load, depth_load) = if second {
                (LoadOp::Load, LoadOp::Load)
            } else {
                (
                    LoadOp::Clear([f64::from(u32::MAX), 0.0, 0.0, 0.0]),
                    LoadOp::Clear(0.0),
                )
            };
            g.add_pass(name, PassKind::Render)
                .buffer(args, Access::IndirectArgs)
                .buffer(view, Access::Uniform(VS))
                .buffer(visible_triangles, Access::StorageRead(VS))
                .buffer(visible, Access::StorageRead(VS))
                .buffer(clusters, Access::StorageRead(VS))
                .buffer(vertices, Access::StorageRead(VS))
                .buffer(triangles, Access::StorageRead(VS))
                .buffer(instances, Access::StorageRead(VS | FS))
                .buffer(meshes, Access::StorageRead(VS))
                .buffer(materials, Access::StorageRead(VS | FS))
                .color_attachment(vis, vis_load, StoreOp::Store)
                .depth_attachment(depth, depth_load, StoreOp::Store, true)
                .record({
                    let binder = binder.clone();
                    move |ctx| {
                        let ids = [
                            view,
                            visible_triangles,
                            visible,
                            clusters,
                            vertices,
                            triangles,
                            instances,
                            meshes,
                            materials,
                        ];
                        let mut res = buffers(ctx, &ids);
                        if let Some((view, sampler)) = material_fetch {
                            res.push(BindingResource::TextureView(view));
                            res.push(BindingResource::Sampler(sampler));
                        }
                        let buffer = ctx.buffer(args);
                        // The opaque range, whose fragment stage only writes the id, then the
                        // cutouts, whose stage samples and drops.
                        for (pipeline, cutouts) in [(raster, false), (cutout, true)] {
                            ctx.push(Command::SetRenderPipeline(pipeline.1));
                            binder.bind(ctx, pipeline.0, &res)?;
                            ctx.push(draw_range(buffer, second, cutouts));
                        }
                        Ok(())
                    }
                });
        };

        // One pass per mip: mip 0 from the depth buffer, each further mip from the one before.
        let build_hzb = |g: &mut RenderGraph<'static>, prefix: &'static str| {
            for mip in 0..hzb_state.desc.mip_count {
                let (w, h) = hzb_state.mip_size(mip);
                let pass = g
                    .add_pass(Name::indexed(prefix, mip.into()), PassKind::Compute)
                    .subresource(hzb, TextureRange::mip(mip), Access::StorageWrite(CS));
                let pass = if mip == 0 {
                    pass.texture(depth, Access::Sampled(CS))
                } else {
                    pass.subresource(hzb, TextureRange::mip(mip - 1), Access::Sampled(CS))
                };
                let binder = binder.clone();
                let src_view = mip.checked_sub(1).map(|m| mip_views[m as usize]);
                let dst_view = mip_views[mip as usize];
                pass.record(move |ctx| {
                    let (src, pipeline) = match src_view {
                        None => (tex(ctx, depth)?, p.hzb_from_depth),
                        Some(v) => (BindingResource::TextureView(v), p.hzb_from_mip),
                    };
                    let dst = BindingResource::TextureView(dst_view);
                    ctx.push(Command::SetComputePipeline(pipeline.1));
                    binder.bind(ctx, pipeline.0, &[src, dst])?;
                    ctx.push(Command::Dispatch {
                        x: w.div_ceil(8),
                        y: h.div_ceil(8),
                        z: 1,
                    });
                    Ok(())
                });
            }
        };

        instance_cull(g, camera, "instance_cull", p.instance_cull_first, false);
        traverse(
            g,
            camera,
            ["bvh_args_", "bvh_"],
            p.traverse_seeds,
            p.traverse_first,
        );
        cull(g, camera, "cluster_cull", p.cull_first);
        finalize(g, camera, "finalize_args".into(), p.finalize_first);
        expand(g, camera, "expand", p.expand_first, 16);
        raster(g, "raster", false);
        if f.occlusion {
            build_hzb(g, "hzb_");
            finalize(g, camera, "instance_args_2".into(), p.instance_args);
            instance_cull(g, camera, "instance_cull_2", p.instance_cull_second, true);
            traverse(
                g,
                camera,
                ["bvh_2_args_", "bvh_2_"],
                p.traverse_candidates,
                p.traverse_second,
            );
            cull(g, camera, "cluster_cull_2", p.cull_second);
            finalize(g, camera, "finalize_args_2".into(), p.finalize_second);
            expand(g, camera, "expand_2", p.expand_second, 48);
            raster(g, "raster_2", true);
            // What the next frame's pass 1 tests against.
            build_hzb(g, "next_hzb_");
        }

        let (gx, gy) = (f.width.div_ceil(8), f.height.div_ceil(8));
        let mut resolve = g.add_pass("material_resolve", PassKind::Compute);
        for &id in sampled_targets {
            resolve = resolve.texture(id, Access::Sampled(CS));
        }
        resolve
            .buffer(view, Access::Uniform(CS))
            .texture(vis, Access::Sampled(CS))
            .buffer(visible, Access::StorageRead(CS))
            .buffer(clusters, Access::StorageRead(CS))
            .buffer(vertices, Access::StorageRead(CS))
            .buffer(triangles, Access::StorageRead(CS))
            .buffer(instances, Access::StorageRead(CS))
            .buffer(materials, Access::StorageRead(CS))
            .texture(albedo, Access::StorageWrite(CS))
            .texture(normal, Access::StorageWrite(CS))
            .texture(emissive, Access::StorageWrite(CS))
            .buffer(meshes, Access::StorageRead(CS))
            .record({
                let binder = binder.clone();
                move |ctx| {
                    let ids = [visible, clusters, vertices, triangles, instances, materials];
                    let mut res = vec![BindingResource::whole(ctx.buffer(view)), tex(ctx, vis)?];
                    res.extend(buffers(ctx, &ids));
                    for t in [albedo, normal, emissive] {
                        res.push(tex(ctx, t)?);
                    }
                    res.push(BindingResource::whole(ctx.buffer(meshes)));
                    if let Some((view, sampler)) = material_fetch {
                        res.push(BindingResource::TextureView(view));
                        res.push(BindingResource::Sampler(sampler));
                    }
                    ctx.push(Command::SetComputePipeline(p.resolve.1));
                    binder.bind(ctx, p.resolve.0, &res)?;
                    ctx.push(Command::Dispatch { x: gx, y: gy, z: 1 });
                    Ok(())
                }
            });

        if let Some((dynamic, buffers)) = &dynamic {
            let gbuffer = [albedo, normal, emissive];
            dynamic.add_pass(g, binder, view, materials, *buffers, gbuffer, vis, depth);
        }
        if !state.picks.is_empty() {
            let output = state.pick_buffer.unwrap().import(g, "pick_results");
            let groups = (state.picks.len() as u32).div_ceil(32);
            let binder = binder.clone();
            g.add_pass("pick", PassKind::Compute)
                .texture(vis, Access::Sampled(CS))
                .texture(depth, Access::Sampled(CS))
                .buffer(visible, Access::StorageRead(CS))
                .buffer(output, Access::StorageWrite(CS))
                .record(move |ctx| {
                    let bindings = [
                        tex(ctx, vis)?,
                        tex(ctx, depth)?,
                        BindingResource::whole(ctx.buffer(visible)),
                        BindingResource::whole(ctx.buffer(output)),
                    ];
                    ctx.push(Command::SetComputePipeline(p.pick.1));
                    binder.bind(ctx, p.pick.0, &bindings)?;
                    ctx.push(Command::Dispatch {
                        x: groups,
                        y: 1,
                        z: 1,
                    });
                    Ok(())
                });
        }
        if let Some(pass) = self.decal_pass.as_ref().filter(|_| self.decal_draws > 0) {
            let inputs = DecalInputs {
                view,
                decals,
                depth,
                vis,
                visible,
                clusters,
                instances,
                materials,
                material_fetch,
            };
            let gbuffer = [albedo, normal, emissive];
            pass.add_pass(g, binder, inputs, gbuffer, self.decal_draws);
        }
        let [_, albedo, normal, emissive, ..] = slot(g, Slot::AfterGbuffer, &mut targets, imports);

        // Motion between this frame and the last, for anything that reprojects: the debug view asks
        // for it directly, and a temporal effect will.
        let mut velocity = None;
        if plan.motion_vectors != 0 {
            let map = g.create_texture(
                "velocity",
                TextureDesc::d2(
                    TextureFormat::Rg32Float,
                    f.width,
                    f.height,
                    TextureUsage::STORAGE | TextureUsage::SAMPLED | TextureUsage::RENDER_TARGET,
                ),
            );
            g.add_pass("velocity", PassKind::Compute)
                .buffer(view, Access::Uniform(CS))
                .texture(vis, Access::Sampled(CS))
                .texture(depth, Access::Sampled(CS))
                .buffer(visible, Access::StorageRead(CS))
                .buffer(instances, Access::StorageRead(CS))
                .texture(map, Access::StorageWrite(CS))
                // Kept for the temporal consumer that reads it next frame; the debug view reads it
                // in this one.
                .side_effect()
                .record({
                    let binder = binder.clone();
                    move |ctx| {
                        // In the order the shader declares them: view, vis, depth, visible,
                        // instances, the map it writes.
                        let mut res = buffers(ctx, &[view, visible, instances]);
                        let (v0, v1, v2) = (tex(ctx, vis)?, tex(ctx, depth)?, tex(ctx, map)?);
                        let (b0, b1, b2) = (res.remove(0), res.remove(0), res.remove(0));
                        let res = vec![b0, v0, v1, b1, b2, v2];
                        ctx.push(Command::SetComputePipeline(p.velocity.1));
                        binder.bind(ctx, p.velocity.0, &res)?;
                        ctx.push(Command::Dispatch {
                            x: f.width.div_ceil(8),
                            y: f.height.div_ceil(8),
                            z: 1,
                        });
                        Ok(())
                    }
                });
            // A dynamic mesh moves by its own vertices, which only its own draw knows.
            if let Some((dynamic, buffers)) = &dynamic {
                dynamic.add_motion_pass(g, binder, (view, materials), *buffers, map, depth);
            }
            velocity = Some(map);
        }
        // The tonemap's debug branch reads it; a frame without one binds a 1 x 1 placeholder so the
        // binding type does not change.

        // The scene's shadow maps: the sun's own list, seen from the sun, once per cascade. Each
        // cascade draws through its own entry point, so it projects with the transform it was
        // fitted to. Each tile of the atlas draws its own light's list, with that light's view
        // block bound.
        let mut scene_shadow_map = None;
        // A frame that casts no sun shadow may still cast a local one, so either opens this block.
        if state.shadow || state.tiles {
            // A frame draws the cutout range into the maps only while an instance is drawn with a
            // material that is a cutout, by the row as the cull reads it; otherwise the
            // range is empty and its draw is not recorded.
            let any_cutout = self.materials.iter().enumerate().any(|(index, m)| {
                (m.modes >> 2) & 3 == Material::CUTOUT && self.instances.uses_material(index as u32)
            });
            let pipelines = [
                p.scene_shadow,
                p.scene_shadow_far,
                p.scene_shadow_c2,
                p.scene_shadow_c3,
            ];
            // The cascades are the view's own, kept between frames: a frame that has to draw them
            // takes them as attachments, and one that does not takes the same textures and only
            // reads them, so the lighting and forward passes see last frame's shadows.
            let maps: Vec<TextureId> = match plan.shadows {
                Some(cache) => {
                    let own: Vec<TextureId> = (0..cache.count)
                        .map(|i| cache.import(g, i, plan.shadows_drawn))
                        .collect();
                    // The places past the last cascade read that cascade's map.
                    (0..SHADOW_CASCADES)
                        .map(|i| own[i.min(own.len() - 1)])
                        .collect()
                }
                // A local light's shadow with no sun: the lighting pass still declares four
                // cascade maps, and with the split at zero it reads none of them.
                None => {
                    let placeholder = g.create_texture(
                        "no_scene_shadow",
                        TextureDesc::d2(
                            TextureFormat::Depth32Float,
                            1,
                            1,
                            TextureUsage::RENDER_TARGET | TextureUsage::SAMPLED,
                        ),
                    );
                    vec![placeholder; SHADOW_CASCADES]
                }
            };
            // A tile of the atlas keeps what the other tiles hold: its pass loads the atlas, draws
            // inside the tile alone and empties it first.
            let clear = p.shadow_tile_clear;
            let shadow = |g: &mut RenderGraph<'static>,
                          l: Lists,
                          name: Name,
                          (opaque, cutout): (Render, Render),
                          map,
                          // The place of `shaders::CASTER_ENTRIES` the map is.
                          place: usize,
                          tile: Option<usize>| {
                let Lists {
                    view,
                    args,
                    visible,
                    visible_triangles,
                    ..
                } = l;
                let load = match tile {
                    Some(_) => LoadOp::Load,
                    None => LoadOp::Clear(1.0),
                };
                // The geometry outside the cluster lists draws into the same map after them.
                let others = casters.clone();
                let pass = g.add_pass(name, PassKind::Render);
                casters
                    .declare(pass)
                    .buffer(args, Access::IndirectArgs)
                    .buffer(view, Access::Uniform(VS))
                    .buffer(visible_triangles, Access::StorageRead(VS))
                    .buffer(visible, Access::StorageRead(VS | FS))
                    .buffer(clusters, Access::StorageRead(VS))
                    .buffer(vertices, Access::StorageRead(VS))
                    .buffer(triangles, Access::StorageRead(VS))
                    .buffer(instances, Access::StorageRead(VS | FS))
                    .buffer(meshes, Access::StorageRead(VS))
                    .buffer(materials, Access::StorageRead(FS))
                    .depth_attachment(map, load, StoreOp::Store, true)
                    .record({
                        let binder = binder.clone();
                        move |ctx| {
                            let ids = [
                                view,
                                visible_triangles,
                                visible,
                                clusters,
                                vertices,
                                triangles,
                                instances,
                                meshes,
                                materials,
                            ];
                            let mut res = buffers(ctx, &ids);
                            if let Some((view, sampler)) = material_fetch {
                                res.push(BindingResource::TextureView(view));
                                res.push(BindingResource::Sampler(sampler));
                            }
                            let buffer = ctx.buffer(args);
                            if let Some(tile) = tile {
                                let size = shaders::ATLAS_TILE;
                                let (x, y) = (
                                    tile as u32 % shaders::ATLAS_COLUMNS,
                                    tile as u32 / shaders::ATLAS_COLUMNS,
                                );
                                let (x, y) = (x * size, y * size);
                                ctx.push(Command::SetViewport {
                                    x,
                                    y,
                                    width: size,
                                    height: size,
                                });
                                ctx.push(Command::SetScissor {
                                    x,
                                    y,
                                    width: size,
                                    height: size,
                                });
                                ctx.push(Command::SetRenderPipeline(clear.1));
                                binder.bind(ctx, clear.0, &res)?;
                                ctx.push(Command::Draw {
                                    vertex_count: 3,
                                    instance_count: 1,
                                    first_vertex: 0,
                                    first_instance: 0,
                                });
                            }
                            // The opaque range, then the cutouts, whose stage samples and drops. A
                            // blended cluster is in neither.
                            let ranges = [(opaque, false), (cutout, true)];
                            for (pipeline, cutouts) in &ranges[..1 + usize::from(any_cutout)] {
                                ctx.push(Command::SetRenderPipeline(pipeline.1));
                                binder.bind(ctx, pipeline.0, &res)?;
                                ctx.push(draw_range(buffer, false, *cutouts));
                            }
                            others.record(ctx, &binder, view, place)
                        }
                    });
            };
            let cascade_count = plan.shadows.map_or(0, |cache| cache.count);
            // The cascades are skipped, and the sun's cull chain with them, while their maps still
            // hold what they would draw.
            let clear_counters = |g: &mut RenderGraph<'static>, name, counters| {
                g.add_pass(name, PassKind::Transfer)
                    .buffer(counters, Access::CopyDst)
                    .record(move |ctx| {
                        let buffer = ctx.buffer(counters);
                        ctx.push(Command::ClearBuffer {
                            buffer,
                            offset: 0,
                            size: 128,
                        });
                        Ok(())
                    });
            };
            let list = |g: &mut RenderGraph<'static>, name, size| {
                let usage = BufferUsage::STORAGE;
                g.create_buffer(name, BufferDesc { size, usage })
            };
            let (seeds, first) = (p.traverse_seeds, p.traverse_first);
            if plan.redraw_shadows && cascade_count > 0 {
                let sun_counters = state.sun_counters.import(g, "sun_counters");
                clear_counters(g, "shadow_clear", sun_counters);
                let sun = Lists {
                    view: state.sun_view.import(g, "sun_view"),
                    counters: sun_counters,
                    args: state.sun_args.import(g, "sun_args"),
                    visible: list(
                        g,
                        "sun_visible_clusters",
                        16 * u64::from(sun_list(self.max_clusters)),
                    ),
                    visible_triangles: list(
                        g,
                        "sun_visible_triangles",
                        4 * u64::from(sun_list(self.max_triangles)),
                    ),
                };
                instance_cull(g, sun, "shadow_instance_cull", p.instance_cull_first, false);
                traverse(g, sun, ["shadow_bvh_args_", "shadow_bvh_"], seeds, first);
                cull(g, sun, "shadow_cluster_cull", p.cull_first);
                finalize(g, sun, "shadow_finalize_args".into(), p.finalize_first);
                expand(g, sun, "shadow_expand", p.expand_first, 16);
                for (index, map) in maps.iter().enumerate().take(cascade_count) {
                    let name = SHADOW_PASS_NAMES[index].into();
                    shadow(g, sun, name, pipelines[index], *map, index, None);
                }
            }
            // The atlas's tiles, drawn in the frame's first view, which lends them its cull work
            // buffers: each tile runs the sun's chain from its own light's view block, with
            // counters, arguments and lists every tile uses in turn, and is then drawn.
            if let (true, Some(atlas)) = (plan.draws_tiles, atlas)
                && !self.atlas.redraw.is_empty()
            {
                let counters = self.atlas.counters.import(g, "tile_counters");
                let args = self.atlas.args.import(g, "tile_args");
                let visible = list(
                    g,
                    "tile_visible_clusters",
                    16 * u64::from(sun_list(self.max_clusters)),
                );
                let visible_triangles = list(
                    g,
                    "tile_visible_triangles",
                    4 * u64::from(sun_list(self.max_triangles)),
                );
                for &tile in &self.atlas.redraw {
                    let l = Lists {
                        view: self.atlas.views[tile].0.import(g, "tile_view"),
                        counters,
                        args,
                        visible,
                        visible_triangles,
                    };
                    clear_counters(g, "tile_clear", counters);
                    instance_cull(g, l, "tile_instance_cull", p.instance_cull_first, false);
                    traverse(g, l, ["tile_bvh_args_", "tile_bvh_"], seeds, first);
                    cull(g, l, "tile_cluster_cull", p.cull_first);
                    finalize(g, l, "tile_finalize_args".into(), p.finalize_first);
                    expand(g, l, "tile_expand", p.expand_first, 16);
                    let name = Name::indexed("shadow_tile_", tile as u64);
                    shadow(g, l, name, p.shadow_tile, atlas, 4, Some(tile));
                }
            }
            scene_shadow_map = Some(maps);
        }

        // The forward pass declares the four cascade maps either way; with no shadow map bound it
        // gets four 1 x 1 placeholders and the visibility test returns 1, since the split is zero.
        let forward_maps = match &scene_shadow_map {
            Some(maps) => [maps[0], maps[1], maps[2], maps[3]],
            None => {
                let placeholder = g.create_texture(
                    "no_scene_shadow",
                    TextureDesc::d2(
                        TextureFormat::Depth32Float,
                        1,
                        1,
                        TextureUsage::RENDER_TARGET | TextureUsage::SAMPLED,
                    ),
                );
                [placeholder; 4]
            }
        };
        // The lighting and forward passes declare the atlas either way; a frame in which no light
        // holds a tile binds a 1 x 1 placeholder, which reads as fully lit.
        let atlas = match atlas {
            Some(atlas) => atlas,
            None => g.create_texture(
                "no_shadow_atlas",
                TextureDesc::d2(
                    TextureFormat::Depth32Float,
                    1,
                    1,
                    TextureUsage::RENDER_TARGET | TextureUsage::SAMPLED,
                ),
            ),
        };
        // A view whose block asked for the scene's shadow reads its maps; a view with none uses
        // the plain pipeline.
        let scene_shadowed = scene_shadow_map.is_some();
        let lighting = match scene_shadowed {
            true => p.lighting_scene_shadowed,
            false => p.lighting,
        };
        let shadow_map = scene_shadow_map;
        // The sky prefiltered into six cube faces: one texture with a mip chain, mip 0 the sky
        // itself and the last mip its irradiance. One pass writes every mip, each declared as
        // its own subresource, so no barrier has to order one mip against another. It runs only
        // in a view that finds another sky in the texture than its own.
        let sky_range = |mip| TextureRange {
            base_mip: mip,
            mip_count: 1,
            base_layer: 0,
            layer_count: shaders::SKY_FACES,
        };
        if plan.prefilter_sky {
            let mut pass = g
                .add_pass("sky_prefilter", PassKind::Compute)
                .buffer(view, Access::Uniform(CS))
                .buffer(lights, Access::StorageRead(CS))
                .buffer(fx_buffer, Access::Uniform(CS));
            for mip in 0..shaders::SKY_MIPS {
                pass = pass.subresource(sky_faces, sky_range(mip), Access::StorageWrite(CS));
            }
            pass.record({
                let binder = binder.clone();
                move |ctx| {
                    ctx.push(Command::SetComputePipeline(p.sky_prefilter.1));
                    for mip in 0..shaders::SKY_MIPS {
                        let dst =
                            ctx.texture_view(sky_faces, ViewDimension::D2Array, sky_range(mip))?;
                        let res = [
                            BindingResource::whole(ctx.buffer(view)),
                            BindingResource::whole(ctx.buffer(lights)),
                            BindingResource::whole(ctx.buffer(fx_buffer)),
                            BindingResource::TextureView(dst),
                        ];
                        binder.bind(ctx, p.sky_prefilter.0, &res)?;
                        let size = (shaders::SKY_FACE_SIZE >> mip).max(1).div_ceil(8);
                        ctx.push(Command::Dispatch {
                            x: size,
                            y: size,
                            z: shaders::SKY_FACES,
                        });
                    }
                    Ok(())
                }
            });
        }

        // Ambient occlusion: the open share of each opaque pixel's hemisphere, then the same
        // filtered over its own surface, which the lighting reads. With occlusion off the lighting
        // binds a 1 x 1 placeholder and reads nothing from it.
        let occlusion = if plan.fx_settings.ambient_occlusion.ambient_occlusion > 0.0 {
            let target = |g: &mut RenderGraph, name| {
                g.create_texture(
                    name,
                    TextureDesc::d2(
                        TextureFormat::R32Float,
                        f.width,
                        f.height,
                        TextureUsage::STORAGE | TextureUsage::SAMPLED,
                    ),
                )
            };
            let (noisy, occlusion) = (target(g, "ao_noisy"), target(g, "ao"));
            let (x, y) = (f.width.div_ceil(8), f.height.div_ceil(8));
            let binder_blur = binder.clone();
            g.add_pass("ao", PassKind::Compute)
                .buffer(view, Access::Uniform(CS))
                .buffer(fx_buffer, Access::Uniform(CS))
                .texture(depth, Access::Sampled(CS))
                .texture(normal, Access::Sampled(CS))
                .texture(noisy, Access::StorageWrite(CS))
                .record({
                    let binder = binder.clone();
                    move |ctx| {
                        let mut res = buffers(ctx, &[view, fx_buffer]);
                        res.push(tex(ctx, depth)?);
                        res.push(tex(ctx, normal)?);
                        res.push(tex(ctx, noisy)?);
                        ctx.push(Command::SetComputePipeline(p.ao.1));
                        binder.bind(ctx, p.ao.0, &res)?;
                        ctx.push(Command::Dispatch { x, y, z: 1 });
                        Ok(())
                    }
                });
            g.add_pass("ao_blur", PassKind::Compute)
                .buffer(view, Access::Uniform(CS))
                .texture(depth, Access::Sampled(CS))
                .texture(normal, Access::Sampled(CS))
                .texture(noisy, Access::Sampled(CS))
                .texture(occlusion, Access::StorageWrite(CS))
                .record(move |ctx| {
                    let mut res = buffers(ctx, &[view]);
                    for t in [depth, normal, noisy, occlusion] {
                        res.push(tex(ctx, t)?);
                    }
                    ctx.push(Command::SetComputePipeline(p.ao_blur.1));
                    binder_blur.bind(ctx, p.ao_blur.0, &res)?;
                    ctx.push(Command::Dispatch { x, y, z: 1 });
                    Ok(())
                });
            occlusion
        } else {
            g.create_texture(
                "no_ao",
                TextureDesc::d2(
                    TextureFormat::R32Float,
                    1,
                    1,
                    TextureUsage::STORAGE | TextureUsage::SAMPLED,
                ),
            )
        };
        let mut lighting_pass = g
            .add_pass("lighting", PassKind::Compute)
            .texture(sky_faces, Access::Sampled(CS))
            .buffer(probes, Access::StorageRead(CS))
            .buffer(view, Access::Uniform(CS))
            .texture(depth, Access::Sampled(CS))
            .texture(albedo, Access::Sampled(CS))
            .texture(normal, Access::Sampled(CS))
            .texture(emissive, Access::Sampled(CS))
            .buffer(lights, Access::StorageRead(CS))
            .buffer(fx_buffer, Access::Uniform(CS))
            .buffer(light_runs, Access::StorageRead(CS))
            .buffer(light_indices, Access::StorageRead(CS))
            .texture(occlusion, Access::Sampled(CS))
            .texture(probe_faces, Access::Sampled(CS))
            .texture(hdr, Access::StorageWrite(CS));
        if let Some(maps) = &shadow_map {
            for map in maps {
                lighting_pass = lighting_pass.texture(*map, Access::Sampled(CS));
            }
        }
        if scene_shadowed {
            lighting_pass = lighting_pass.texture(atlas, Access::Sampled(CS));
        }
        lighting_pass.record({
            let binder = binder.clone();
            move |ctx| {
                let mut res = vec![BindingResource::whole(ctx.buffer(view))];
                for t in [depth, albedo, normal, emissive] {
                    res.push(tex(ctx, t)?);
                }
                res.push(BindingResource::whole(ctx.buffer(lights)));
                res.push(BindingResource::whole(ctx.buffer(fx_buffer)));
                res.push(tex(ctx, occlusion)?);
                res.push(tex(ctx, hdr)?);
                if let Some(maps) = &shadow_map {
                    for map in maps {
                        res.push(tex(ctx, *map)?);
                    }
                }
                // After the maps, so the sky's binding matches the variant's layout.
                res.push(BindingResource::TextureView(ctx.texture_view(
                    sky_faces,
                    ViewDimension::D2Array,
                    TextureRange::ALL,
                )?));
                res.push(BindingResource::whole(ctx.buffer(probes)));
                if scene_shadowed {
                    res.push(tex(ctx, atlas)?);
                }
                // The cluster grid, after everything the variant already declared.
                res.push(BindingResource::whole(ctx.buffer(light_runs)));
                res.push(BindingResource::whole(ctx.buffer(light_indices)));
                res.push(faces_view(ctx, probe_faces)?);
                ctx.push(Command::SetComputePipeline(lighting.1));
                binder.bind(ctx, lighting.0, &res)?;
                ctx.push(Command::Dispatch { x: gx, y: gy, z: 1 });
                Ok(())
            }
        });

        // Screen-space reflections: march each shiny pixel's reflected ray through the depth buffer
        // into a buffer of its own, then add it. Two passes, so the reflection alone can be looked
        // at (the debug view) and denoised later without touching the lit image. They are added
        // before anything see-through is drawn, so glass and strands cover a reflection as they
        // cover the surface that carries it, and the scene a distorting surface bends holds it.
        let mut reflection_buffer = None;
        let wants_reflections = plan.fx_settings.reflections.reflections > 0.0
            || plan.debug_view == DebugView::Reflections as u32;
        let hdr = if wants_reflections {
            let found = g.create_texture(
                "ssr",
                TextureDesc::d2(
                    TextureFormat::Rgba16Float,
                    f.width,
                    f.height,
                    TextureUsage::STORAGE | TextureUsage::SAMPLED,
                ),
            );
            // The frame from here on, so it is made as `hdr` is: the forward pass and the strands
            // draw into it, and a slot's passes find it as the HDR image.
            let hdr_desc = targets[FrameTarget::Hdr as usize].unwrap().1;
            let combined = g.create_texture("hdr_ssr", hdr_desc);
            targets[FrameTarget::Hdr as usize] = Some((combined, hdr_desc));
            let binder = binder.clone();
            let (x, y) = (f.width.div_ceil(8), f.height.div_ceil(8));
            let source = hdr;
            let binder_add = binder.clone();
            let binder_resolve = binder.clone();
            g.add_pass("ssr", PassKind::Compute)
                .buffer(view, Access::Uniform(CS))
                .buffer(fx_buffer, Access::Uniform(CS))
                .texture(depth, Access::Sampled(CS))
                .texture(normal, Access::Sampled(CS))
                .texture(albedo, Access::Sampled(CS))
                .texture(source, Access::Sampled(CS))
                .texture(found, Access::StorageWrite(CS))
                .buffer(lights, Access::StorageRead(CS))
                .texture(sky_faces, Access::Sampled(CS))
                .buffer(probes, Access::StorageRead(CS))
                .texture(probe_faces, Access::Sampled(CS))
                .record(move |ctx| {
                    let mut res = buffers(ctx, &[view]);
                    res.push(BindingResource::whole(ctx.buffer(fx_buffer)));
                    res.push(tex(ctx, depth)?);
                    res.push(tex(ctx, normal)?);
                    res.push(tex(ctx, albedo)?);
                    res.push(tex(ctx, source)?);
                    res.push(tex(ctx, found)?);
                    res.push(BindingResource::whole(ctx.buffer(lights)));
                    // Every mip: the roughness picks one per pixel, so a single-mip view will not do.
                    res.push(BindingResource::TextureView(ctx.texture_view(
                        sky_faces,
                        ViewDimension::D2Array,
                        TextureRange::ALL,
                    )?));
                    res.push(BindingResource::whole(ctx.buffer(probes)));
                    res.push(faces_view(ctx, probe_faces)?);
                    ctx.push(Command::SetComputePipeline(p.ssr.1));
                    binder.bind(ctx, p.ssr.0, &res)?;
                    ctx.push(Command::Dispatch { x, y, z: 1 });
                    Ok(())
                });
            // One sample per frame is noise until the frames are averaged: the resolve blends this
            // frame's reflections with the last frame's, taken where this pixel's surface was.
            let mut reflected = found;
            if let Some(history) = state.reflections.as_ref()
                && plan.fx_settings.reflections.reflection_temporal > 0.0
                && let Some(map) = velocity
            {
                let desc = TextureDesc::d2(
                    TextureFormat::Rgba16Float,
                    history.size.0,
                    history.size.1,
                    TextureUsage::STORAGE | TextureUsage::SAMPLED,
                );
                let (read, _) = history.images[history.read()];
                let (written, _) = history.images[history.write()];
                let past = g.import_texture(
                    "ssr_history",
                    read,
                    desc,
                    ResourceState::ShaderRead(CS),
                    ResourceState::ShaderRead(CS),
                );
                let kept = g.import_texture(
                    "ssr_history_out",
                    written,
                    desc,
                    ResourceState::ShaderRead(CS),
                    ResourceState::ShaderRead(CS),
                );
                g.add_pass("ssr_resolve", PassKind::Compute)
                    .buffer(view, Access::Uniform(CS))
                    .buffer(fx_buffer, Access::Uniform(CS))
                    .texture(map, Access::Sampled(CS))
                    .texture(found, Access::Sampled(CS))
                    .texture(past, Access::Sampled(CS))
                    .texture(kept, Access::StorageWrite(CS))
                    .texture(depth, Access::Sampled(CS))
                    .texture(normal, Access::Sampled(CS))
                    .record(move |ctx| {
                        let mut res = buffers(ctx, &[view]);
                        res.push(BindingResource::whole(ctx.buffer(fx_buffer)));
                        res.push(tex(ctx, map)?);
                        res.push(tex(ctx, found)?);
                        res.push(tex(ctx, past)?);
                        res.push(tex(ctx, kept)?);
                        res.push(tex(ctx, depth)?);
                        res.push(tex(ctx, normal)?);
                        ctx.push(Command::SetComputePipeline(p.ssr_resolve.1));
                        binder_resolve.bind(ctx, p.ssr_resolve.0, &res)?;
                        ctx.push(Command::Dispatch { x, y, z: 1 });
                        Ok(())
                    });
                // What the resolve wrote is both the next frame's history and this frame's
                // reflection.
                reflected = kept;
            }
            g.add_pass("ssr_add", PassKind::Compute)
                .texture(source, Access::Sampled(CS))
                .texture(reflected, Access::Sampled(CS))
                .texture(combined, Access::StorageWrite(CS))
                .side_effect()
                .record({
                    move |ctx| {
                        let mut res = buffers(ctx, &[]);
                        res.push(tex(ctx, source)?);
                        res.push(tex(ctx, reflected)?);
                        res.push(tex(ctx, combined)?);
                        ctx.push(Command::SetComputePipeline(p.ssr_add.1));
                        binder_add.bind(ctx, p.ssr_add.0, &res)?;
                        ctx.push(Command::Dispatch { x, y, z: 1 });
                        Ok(())
                    }
                });
            reflection_buffer = Some(reflected);
            combined
        } else {
            hdr
        };

        // Transparency: the triangles of the clusters the cull listed as blended, which no pass
        // before this drew, blended onto what the lighting pass wrote, and the dynamic meshes
        // whose material blends or adds between them. A frame adds these passes only while an
        // instance is drawn with a material the cull lists: one that blends or adds, by the row
        // as the shader reads it, or such a dynamic mesh is drawn. A see-through material nothing
        // names, or a cutout, adds none.
        let any_transparent = self.materials.iter().enumerate().any(|(index, m)| {
            (m.modes >> 2) & 3 >= Material::BLEND && self.instances.uses_material(index as u32)
        });
        let blended = dynamic.filter(|(d, _)| d.blends());
        if any_transparent || blended.is_some() {
            // The list, the slices' counts and the dispatch start empty, and the list's header
            // takes how many blended clusters the cull listed, now that both culling passes have
            // run: the gather's dispatch is a grid, which can be longer than that list.
            g.add_pass("transparent_clear", PassKind::Transfer)
                .buffer(counters, Access::CopySrc)
                .buffer(transparent, Access::CopyDst)
                .buffer(transparent_args, Access::CopyDst)
                .buffer(transparent_slices, Access::CopyDst)
                .record(move |ctx| {
                    let list = ctx.buffer(transparent);
                    for (buffer, size) in [
                        (list, 4 * u64::from(TRANSPARENT_LIST_HEADER)),
                        (ctx.buffer(transparent_args), 32),
                        (ctx.buffer(transparent_slices), slices_cleared),
                    ] {
                        ctx.push(Command::ClearBuffer {
                            buffer,
                            offset: 0,
                            size,
                        });
                    }
                    // Word 23 of the counters to word 2 of the header.
                    ctx.push(Command::CopyBufferToBuffer {
                        src: ctx.buffer(counters),
                        src_offset: 92,
                        dst: list,
                        dst_offset: 8,
                        size: 4,
                    });
                    Ok(())
                });
            // Gather the transparent triangles, each with its depth: a workgroup per listed
            // cluster. The last finalize pass sized the dispatch.
            g.add_pass("transparent_gather", PassKind::Compute)
                .buffer(args, Access::IndirectArgs)
                .buffer(view, Access::Uniform(CS))
                .buffer(visible, Access::StorageRead(CS))
                .buffer(clusters, Access::StorageRead(CS))
                .buffer(vertices, Access::StorageRead(CS))
                .buffer(triangles, Access::StorageRead(CS))
                .buffer(instances, Access::StorageRead(CS))
                .buffer(meshes, Access::StorageRead(CS))
                .buffer(transparent, Access::StorageWrite(CS))
                .buffer(transparent_args, Access::StorageWrite(CS))
                .record({
                    let binder = binder.clone();
                    move |ctx| {
                        let ids = [
                            view,
                            visible,
                            clusters,
                            vertices,
                            triangles,
                            instances,
                            meshes,
                            transparent,
                            transparent_args,
                        ];
                        let res = buffers(ctx, &ids);
                        let buffer = ctx.buffer(args);
                        ctx.push(Command::SetComputePipeline(p.transparent_gather.1));
                        binder.bind(ctx, p.transparent_gather.0, &res)?;
                        ctx.push(Command::DispatchIndirect {
                            buffer,
                            offset: 128,
                        });
                        Ok(())
                    }
                });
            // Put the list in the order it is drawn: count the triangles by depth slice, give
            // each slice the room it counted (two passes of one workgroup), move each triangle
            // into its slice's room, and put each slice in order -- equal depths by what `visible`
            // says each entry is. The gather wrote the dispatches of all five, so a frame that
            // gathered nothing dispatches no workgroup.
            let order = |g: &mut RenderGraph<'static>,
                         name: &'static str,
                         pipeline: Compute,
                         offset: u64,
                         counted: bool| {
                let mut ids = vec![transparent, transparent_slices];
                // The pass that settles what each slice keeps counts what it drops.
                ids.extend(counted.then_some(counters));
                let mut pass = g
                    .add_pass(name, PassKind::Compute)
                    .buffer(transparent_args, Access::IndirectArgs);
                for &id in &ids {
                    pass = pass.buffer(id, Access::StorageWrite(CS));
                }
                pass.record({
                    let binder = binder.clone();
                    move |ctx| {
                        let res = buffers(ctx, &ids);
                        let buffer = ctx.buffer(transparent_args);
                        ctx.push(Command::SetComputePipeline(pipeline.1));
                        binder.bind(ctx, pipeline.0, &res)?;
                        ctx.push(Command::DispatchIndirect { buffer, offset });
                        Ok(())
                    }
                });
            };
            order(g, "transparent_count", p.transparent_count, 0, false);
            order(g, "transparent_sum", p.transparent_sum, 16, false);
            order(g, "transparent_place", p.transparent_place, 16, true);
            order(g, "transparent_scatter", p.transparent_scatter, 0, false);
            g.add_pass("transparent_sort", PassKind::Compute)
                .buffer(transparent_args, Access::IndirectArgs)
                .buffer(transparent, Access::StorageWrite(CS))
                .buffer(transparent_slices, Access::StorageRead(CS))
                .buffer(visible, Access::StorageRead(CS))
                .record({
                    let binder = binder.clone();
                    move |ctx| {
                        let res = buffers(ctx, &[transparent, transparent_slices, visible]);
                        let buffer = ctx.buffer(transparent_args);
                        ctx.push(Command::SetComputePipeline(p.sort_transparent.1));
                        binder.bind(ctx, p.sort_transparent.0, &res)?;
                        ctx.push(Command::DispatchIndirect { buffer, offset: 0 });
                        Ok(())
                    }
                });
            // Where the see-through dynamic meshes go in the ordered list: each is drawn whole,
            // after the triangles farther than its middle and before the nearer ones.
            let blended = blended.map(|(d, buffers)| {
                let lists = (transparent, transparent_slices);
                let splits = d.add_split_pass(g, binder, view, lists, *buffers);
                (d.clone(), *buffers, splits)
            });
            // The scene as the transparent pass finds it, copied before it draws: a distorting
            // surface bends this, and the attachment it writes cannot be read.
            let behind = {
                let copy = g.create_texture(
                    "behind",
                    TextureDesc::d2(
                        TextureFormat::Rgba16Float,
                        f.width,
                        f.height,
                        TextureUsage::COPY_DST | TextureUsage::SAMPLED,
                    ),
                );
                g.add_pass("behind_copy", PassKind::Transfer)
                    .texture(hdr, Access::CopySrc)
                    .texture(copy, Access::CopyDst)
                    .record(move |ctx| {
                        let region = |texture| TextureRegion {
                            texture,
                            mip: 0,
                            origin: [0; 3],
                            size: [f.width, f.height, 1],
                        };
                        ctx.push(Command::CopyTextureToTexture {
                            src: region(ctx.texture(hdr)),
                            dst: region(ctx.texture(copy)),
                        });
                        Ok(())
                    });
                copy
            };
            // Back faces as the raster pass has them: the cull dropped the clusters that face
            // wholly away, so drawing the back faces of the rest would put a second layer on
            // patches of a closed surface and not on others.
            let forward = if f.backface_culling {
                p.forward
            } else {
                p.forward_all
            };
            let drawn = blended.as_ref().map(|(_, b, splits)| (*b, *splits));
            DynamicFrame::declare_forward(g.add_pass("forward", PassKind::Render), drawn)
                .buffer(transparent_slices, Access::IndirectArgs)
                .buffer(view, Access::Uniform(VS | ShaderStages::FRAGMENT))
                .buffer(transparent, Access::StorageRead(VS))
                .buffer(visible, Access::StorageRead(VS))
                .buffer(clusters, Access::StorageRead(VS))
                .buffer(vertices, Access::StorageRead(VS))
                .buffer(triangles, Access::StorageRead(VS))
                .buffer(instances, Access::StorageRead(VS))
                .buffer(meshes, Access::StorageRead(VS))
                .buffer(materials, Access::StorageRead(VS))
                .texture(forward_maps[0], Access::Sampled(FS))
                .texture(forward_maps[1], Access::Sampled(FS))
                .texture(forward_maps[2], Access::Sampled(FS))
                .texture(forward_maps[3], Access::Sampled(FS))
                .buffer(lights, Access::StorageRead(FS))
                .buffer(fx_buffer, Access::Uniform(FS))
                .texture(behind, Access::Sampled(FS))
                .buffer(light_runs, Access::StorageRead(FS))
                .buffer(light_indices, Access::StorageRead(FS))
                .texture(sky_faces, Access::Sampled(FS))
                .texture(atlas, Access::Sampled(FS))
                .buffer(probes, Access::StorageRead(FS))
                .texture(probe_faces, Access::Sampled(FS))
                .color_attachment(hdr, LoadOp::Load, StoreOp::Store)
                .depth_attachment(depth, LoadOp::Load, StoreOp::Store, false)
                .record({
                    let binder = binder.clone();
                    move |ctx| {
                        let ids = [
                            view,
                            transparent,
                            visible,
                            clusters,
                            vertices,
                            triangles,
                            instances,
                            meshes,
                            materials,
                        ];
                        let mut res = buffers(ctx, &ids);
                        for map in forward_maps {
                            res.push(tex(ctx, map)?);
                        }
                        res.push(BindingResource::whole(ctx.buffer(lights)));
                        res.push(BindingResource::whole(ctx.buffer(fx_buffer)));
                        res.push(tex(ctx, behind)?);
                        res.push(BindingResource::whole(ctx.buffer(light_runs)));
                        res.push(BindingResource::whole(ctx.buffer(light_indices)));
                        res.push(BindingResource::TextureView(ctx.texture_view(
                            sky_faces,
                            ViewDimension::D2Array,
                            TextureRange::ALL,
                        )?));
                        if let Some((view, sampler)) = material_fetch {
                            res.push(BindingResource::TextureView(view));
                            res.push(BindingResource::Sampler(sampler));
                        }
                        // Last, after the material images the portable variant binds.
                        res.push(tex(ctx, atlas)?);
                        res.push(BindingResource::whole(ctx.buffer(probes)));
                        res.push(faces_view(ctx, probe_faces)?);
                        if let Some((d, buffers, splits)) = &blended {
                            let clusters = (forward, &res[..]);
                            let own = (*buffers, materials);
                            return d.record_forward(ctx, &binder, clusters, own, *splits);
                        }
                        ctx.push(Command::SetRenderPipeline(forward.1));
                        binder.bind(ctx, forward.0, &res)?;
                        // One draw of the whole list, which is in order farthest first: a draw
                        // rasterises its triangles in the order they are listed, so the far ones
                        // are laid down first and the near ones blend over them.
                        ctx.push(Command::DrawIndirect {
                            buffer: ctx.buffer(transparent_slices),
                            offset: 0,
                            count: 1,
                        });
                        Ok(())
                    }
                });
        }

        let [.., hdr, _] = slot(g, Slot::AfterLighting, &mut targets, imports);
        if let Some((strands, buffers)) = strands {
            let grid = (light_runs, light_indices);
            strands.add_pass(
                g,
                binder,
                view,
                (lights, grid),
                buffers,
                hdr,
                depth,
                (sky_faces, forward_maps, atlas),
            );
            // A strand moves by its own positions and transform, which only its own draw knows.
            if let Some(map) = velocity {
                strands.add_motion_pass(g, binder, view, buffers, map, depth);
            }
        }

        let dynamic_outline = dynamic
            .as_ref()
            .is_some_and(|(frame, _)| frame.highlighted());
        if (self.instances.highlighted() || dynamic_outline)
            && plan.lit()
            && !matches!(plan.of, ViewOf::Probe)
        {
            let binder = binder.clone();
            let pass = g
                .add_pass("highlight", PassKind::Render)
                .texture(vis, Access::Sampled(FS))
                .buffer(visible, Access::StorageRead(FS))
                .buffer(instances, Access::StorageRead(FS))
                .color_attachment(hdr, LoadOp::Load, StoreOp::Store);
            let (pass, dynamic_draws) = if let Some((_, buffers)) = &dynamic {
                (pass.buffer(buffers[3], Access::StorageRead(FS)), buffers[3])
            } else {
                // The shader only reads this binding for a pixel with a dynamic draw ID.
                (pass, instances)
            };
            pass.record(move |ctx| {
                let bindings = [
                    tex(ctx, vis)?,
                    BindingResource::whole(ctx.buffer(visible)),
                    BindingResource::whole(ctx.buffer(instances)),
                    BindingResource::whole(ctx.buffer(dynamic_draws)),
                ];
                ctx.push(Command::SetRenderPipeline(p.highlight.1));
                binder.bind(ctx, p.highlight.0, &bindings)?;
                ctx.push(fullscreen());
                Ok(())
            });
        }
        let [.., hdr, _] = slot(g, Slot::PostProcess, &mut targets, imports);
        if let ViewTarget::Probe(face) = plan.target {
            capture_passes(g, binder, p.probe_prefilter, probe_faces, hdr, face);
            return;
        }
        let mut scene_hdr = hdr;

        // Eye adaptation, on the GPU and per view: the lit image as the post-process slot left it
        // (with the reflections in it, and before depth of field, motion blur and the temporal
        // resolve) is summed to its mean log luminance, and the view's adapted exposure steps
        // towards what that asks for, before the bloom and the tonemap read it.
        let exposure = state.exposure.import(g, "exposure");
        if plan.fx_settings.exposure.auto_exposure > 0.0 && plan.lit() {
            let tiles = (f.width.div_ceil(64), f.height.div_ceil(64));
            let binder_measure = binder.clone();
            g.add_pass("exposure_measure", PassKind::Compute)
                .texture(hdr, Access::Sampled(CS))
                .buffer(exposure, Access::StorageWrite(CS))
                .record(move |ctx| {
                    ctx.push(Command::SetComputePipeline(p.exposure_measure.1));
                    let res = [tex(ctx, hdr)?, BindingResource::whole(ctx.buffer(exposure))];
                    binder_measure.bind(ctx, p.exposure_measure.0, &res)?;
                    ctx.push(Command::Dispatch {
                        x: tiles.0,
                        y: tiles.1,
                        z: 1,
                    });
                    Ok(())
                });
            let binder = binder.clone();
            g.add_pass("exposure_adapt", PassKind::Compute)
                .buffer(fx_buffer, Access::Uniform(CS))
                .texture(hdr, Access::Sampled(CS))
                .buffer(exposure, Access::StorageWrite(CS))
                .record(move |ctx| {
                    ctx.push(Command::SetComputePipeline(p.exposure_adapt.1));
                    let res = [
                        BindingResource::whole(ctx.buffer(fx_buffer)),
                        tex(ctx, hdr)?,
                        BindingResource::whole(ctx.buffer(exposure)),
                    ];
                    binder.bind(ctx, p.exposure_adapt.0, &res)?;
                    ctx.push(Command::Dispatch { x: 1, y: 1, z: 1 });
                    Ok(())
                });
        }

        // Depth of field blurs the image before bloom, so a defocused highlight glows through the
        // blur; the passes after it read `scene_hdr`.
        if plan.fx_settings.depth_of_field.dof_blur > 0.0 && plan.lit() {
            let blurred = g.create_texture(
                "hdr_dof",
                TextureDesc::d2(
                    TextureFormat::Rgba16Float,
                    f.width,
                    f.height,
                    TextureUsage::STORAGE | TextureUsage::SAMPLED,
                ),
            );
            let binder = binder.clone();
            let (x, y) = (f.width.div_ceil(8), f.height.div_ceil(8));
            let source = scene_hdr;
            g.add_pass("dof", PassKind::Compute)
                .buffer(view, Access::Uniform(CS))
                .buffer(fx_buffer, Access::Uniform(CS))
                .texture(depth, Access::Sampled(CS))
                .texture(source, Access::Sampled(CS))
                .texture(blurred, Access::StorageWrite(CS))
                .record(move |ctx| {
                    let res = [
                        BindingResource::whole(ctx.buffer(view)),
                        BindingResource::whole(ctx.buffer(fx_buffer)),
                        tex(ctx, depth)?,
                        tex(ctx, source)?,
                        tex(ctx, blurred)?,
                    ];
                    ctx.push(Command::SetComputePipeline(p.dof.1));
                    binder.bind(ctx, p.dof.0, &res)?;
                    ctx.push(Command::Dispatch { x, y, z: 1 });
                    Ok(())
                });
            scene_hdr = blurred;
        }

        // Motion blur smears along the velocity, after DoF so a defocused background smears too.
        if plan.fx_settings.motion_blur.motion_blur > 0.0
            && plan.lit()
            && let Some(map) = velocity
        {
            let smeared = g.create_texture(
                "hdr_motion",
                TextureDesc::d2(
                    TextureFormat::Rgba16Float,
                    f.width,
                    f.height,
                    TextureUsage::STORAGE | TextureUsage::SAMPLED,
                ),
            );
            let binder = binder.clone();
            let (x, y) = (f.width.div_ceil(8), f.height.div_ceil(8));
            let source = scene_hdr;
            g.add_pass("motion_blur", PassKind::Compute)
                .buffer(view, Access::Uniform(CS))
                .buffer(fx_buffer, Access::Uniform(CS))
                .texture(map, Access::Sampled(CS))
                .texture(depth, Access::Sampled(CS))
                .texture(source, Access::Sampled(CS))
                .texture(smeared, Access::StorageWrite(CS))
                .record(move |ctx| {
                    let mut res = buffers(ctx, &[view]);
                    res.push(BindingResource::whole(ctx.buffer(fx_buffer)));
                    res.push(tex(ctx, map)?);
                    res.push(tex(ctx, depth)?);
                    res.push(tex(ctx, source)?);
                    res.push(tex(ctx, smeared)?);
                    ctx.push(Command::SetComputePipeline(p.motion_blur.1));
                    binder.bind(ctx, p.motion_blur.0, &res)?;
                    ctx.push(Command::Dispatch { x, y, z: 1 });
                    Ok(())
                });
            scene_hdr = smeared;
        }

        // Temporal anti-aliasing: blend this frame with the reprojected last one. The two history
        // images take turns, so the resolve never reads what it writes; `post.motion.z` says
        // whether the one it reads holds a frame worth blending with. They are as large as the
        // target, so a frame drawn smaller leaves this pass scaled up, and every pass after it
        // works at `resolved_size`.
        let mut resolved_size = (f.width, f.height);
        if plan.fx_settings.antialiasing.antialiasing == 2
            && plan.lit()
            && let Some(taa) = state.taa.as_ref()
            && let Some(map) = velocity
        {
            let desc = TextureDesc::d2(
                TextureFormat::Rgba16Float,
                taa.size.0,
                taa.size.1,
                TextureUsage::STORAGE | TextureUsage::SAMPLED,
            );
            let (read, read_view) = taa.images[taa.read()];
            let (written, _) = taa.images[taa.write()];
            let history = g.import_texture(
                "taa_history",
                read,
                desc,
                ResourceState::ShaderRead(CS),
                ResourceState::ShaderRead(CS),
            );
            let resolved = g.import_texture(
                "hdr_taa",
                written,
                desc,
                ResourceState::ShaderRead(CS),
                ResourceState::ShaderRead(CS),
            );
            let binder = binder.clone();
            let (x, y) = (taa.size.0.div_ceil(8), taa.size.1.div_ceil(8));
            let source = scene_hdr;
            g.add_pass("taa", PassKind::Compute)
                .buffer(view, Access::Uniform(CS))
                .buffer(fx_buffer, Access::Uniform(CS))
                .texture(map, Access::Sampled(CS))
                .texture(source, Access::Sampled(CS))
                .texture(history, Access::Sampled(CS))
                .texture(resolved, Access::StorageWrite(CS))
                .texture(depth, Access::Sampled(CS))
                .record(move |ctx| {
                    let mut res = buffers(ctx, &[view]);
                    res.push(BindingResource::whole(ctx.buffer(fx_buffer)));
                    res.push(tex(ctx, map)?);
                    res.push(tex(ctx, source)?);
                    res.push(BindingResource::TextureView(read_view));
                    res.push(tex(ctx, resolved)?);
                    res.push(tex(ctx, depth)?);
                    ctx.push(Command::SetComputePipeline(p.taa.1));
                    binder.bind(ctx, p.taa.0, &res)?;
                    ctx.push(Command::Dispatch { x, y, z: 1 });
                    Ok(())
                });
            scene_hdr = resolved;
            resolved_size = taa.size;
        }

        // Bloom: a bright pass into mip 0 at half resolution, a downsample chain, then an
        // upsample chain the tonemap adds back. A view whose bloom intensity is 0 records none
        // of these passes.
        let bloom = match (state.bloom, plan.mips) {
            (Some(bloom), mips) if mips > 0 => {
                let down = bloom.import(g, "bloom_downsample", bloom.downsample);
                let up = bloom.import(g, "bloom_upsample", bloom.upsample);
                let mip = &state.bloom_views[2..];
                let mips = mips as usize;
                let (w, h) = (bloom.desc.width, bloom.desc.height);
                let bright = g
                    .add_pass("bloom_bright", PassKind::Compute)
                    .buffer(fx_buffer, Access::Uniform(CS))
                    .texture(scene_hdr, Access::Sampled(CS))
                    .subresource(down, TextureRange::mip(0), Access::StorageWrite(CS))
                    .buffer(exposure, Access::StorageRead(CS));
                let dst = mip[0];
                let pass_binder = binder.clone();
                bright.record(move |ctx| {
                    let res = [
                        BindingResource::whole(ctx.buffer(fx_buffer)),
                        tex(ctx, scene_hdr)?,
                        BindingResource::TextureView(dst),
                        BindingResource::whole(ctx.buffer(exposure)),
                    ];
                    ctx.push(Command::SetComputePipeline(p.bloom_bright.1));
                    pass_binder.bind(ctx, p.bloom_bright.0, &res)?;
                    ctx.push(Command::Dispatch {
                        x: w.div_ceil(8),
                        y: h.div_ceil(8),
                        z: 1,
                    });
                    Ok(())
                });
                for m in 1..mips {
                    let (mw, mh) = ((w >> m).max(1), (h >> m).max(1));
                    let binder = binder.clone();
                    let (src, dst) = (mip[m - 1], mip[m]);
                    let pass = g
                        .add_pass(Name::indexed("bloom_down_", m as u64), PassKind::Compute)
                        .buffer(fx_buffer, Access::Uniform(CS))
                        .subresource(down, TextureRange::mip(m as u32), Access::StorageWrite(CS));
                    pass.record(move |ctx| {
                        let res = [
                            BindingResource::whole(ctx.buffer(fx_buffer)),
                            BindingResource::TextureView(src),
                            BindingResource::TextureView(dst),
                        ];
                        ctx.push(Command::SetComputePipeline(p.bloom_down.1));
                        binder.bind(ctx, p.bloom_down.0, &res)?;
                        ctx.push(Command::Dispatch {
                            x: mw.div_ceil(8),
                            y: mh.div_ceil(8),
                            z: 1,
                        });
                        Ok(())
                    });
                }
                for m in (0..mips.saturating_sub(1)).rev() {
                    let (mw, mh) = ((w >> m).max(1), (h >> m).max(1));
                    let binder = binder.clone();
                    let (fine, dst) = (mip[m], mip[mips + m]);
                    let coarse = match m + 1 == mips - 1 {
                        // The coarsest mip has no upsampled chain above it yet.
                        true => mip[m + 1],
                        false => mip[mips + m + 1],
                    };
                    let pass = g
                        .add_pass(Name::indexed("bloom_up_", m as u64), PassKind::Compute)
                        .buffer(fx_buffer, Access::Uniform(CS))
                        .subresource(up, TextureRange::mip(m as u32), Access::StorageWrite(CS));
                    pass.record(move |ctx| {
                        let res = [
                            BindingResource::whole(ctx.buffer(fx_buffer)),
                            BindingResource::TextureView(fine),
                            BindingResource::TextureView(coarse),
                            BindingResource::TextureView(dst),
                        ];
                        ctx.push(Command::SetComputePipeline(p.bloom_up.1));
                        binder.bind(ctx, p.bloom_up.0, &res)?;
                        ctx.push(Command::Dispatch {
                            x: mw.div_ceil(8),
                            y: mh.div_ceil(8),
                            z: 1,
                        });
                        Ok(())
                    });
                }
                // A chain of one mip has nothing to upsample: the bright pass is the bloom.
                Some(state.bloom_views[(mips > 1) as usize])
            }
            _ => None,
        };

        // FXAA needs a second image: it reads what the tonemap wrote, so the tonemap writes a
        // transient and the pass that follows fills the output. A frame that reaches the tonemap
        // below the target's size needs that second image for the same reason -- it is where the
        // scale-up happens, since the pass after the tonemap reads by normalised coordinate while
        // the tonemap reads by pixel. A frame the temporal resolve scaled up is the target's size
        // already. The same pass sharpens, so a sharpened frame runs it at the target's own size
        // too.
        let upscaled =
            resolved_size != (out_desc.width, out_desc.height) || (plan.sharpens && plan.lit());
        // 1 is FXAA, after the tonemap; 2 is the temporal resolve before it, which needs no pass
        // here; every other value is off.
        let smoothing = match (plan.fx_settings.antialiasing.antialiasing, plan.lit()) {
            (1, true) => Some((p.fxaa, "fxaa")),
            _ => None,
        };
        // A frame with no motion vectors or reflections still binds maps of the right type; the
        // debug branches only read them when they asked for one.
        let no_velocity_texture = velocity.unwrap_or_else(|| {
            g.create_texture(
                "no_velocity",
                TextureDesc::d2(
                    TextureFormat::Rg32Float,
                    1,
                    1,
                    TextureUsage::STORAGE | TextureUsage::SAMPLED,
                ),
            )
        });
        let no_reflection_texture = reflection_buffer.unwrap_or_else(|| {
            g.create_texture(
                "no_reflection",
                TextureDesc::d2(
                    TextureFormat::Rgba16Float,
                    1,
                    1,
                    TextureUsage::STORAGE | TextureUsage::SAMPLED,
                ),
            )
        });
        // The tonemap reads its sources by pixel index, so it writes at the size they reach it
        // in; the pass after it is the seam where that size becomes the target's.
        let ldr_desc = TextureDesc::d2(
            OUTPUT_FORMAT,
            resolved_size.0,
            resolved_size.1,
            TextureUsage::RENDER_TARGET | TextureUsage::SAMPLED,
        );
        let intermediate = |g: &mut RenderGraph<'static>, name| g.create_texture(name, ldr_desc);
        let tonemap_target = match smoothing.is_some() || upscaled {
            true => intermediate(g, "ldr"),
            false => out,
        };
        // Uploaded and made ready to sample, like the material textures; a view that applies no
        // table binds the 1 x 1 placeholder, which the shader reads as none.
        let grading_lut = plan.grading_lut.map(|(texture, view, desc)| {
            let rest = ResourceState::ShaderRead(CS);
            (
                g.import_texture("grading_lut", texture, desc, rest, rest),
                view,
            )
        });
        let mut tonemap = g.add_pass("tonemap", PassKind::Render);
        if let Some((lut, _)) = grading_lut {
            tonemap = tonemap.texture(lut, Access::Sampled(FS));
        }
        tonemap
            .texture(sky_faces, Access::Sampled(FS))
            .buffer(view, Access::Uniform(FS))
            .buffer(fx_buffer, Access::Uniform(FS))
            .texture(scene_hdr, Access::Sampled(FS))
            .texture(albedo, Access::Sampled(FS))
            .texture(normal, Access::Sampled(FS))
            .texture(vis, Access::Sampled(FS))
            .buffer(visible, Access::StorageRead(FS))
            .buffer(clusters, Access::StorageRead(FS))
            .buffer(groups, Access::StorageRead(FS))
            .buffer(exposure, Access::StorageRead(FS))
            .texture(no_velocity_texture, Access::Sampled(FS))
            .texture(no_reflection_texture, Access::Sampled(FS))
            .color_attachment(tonemap_target, LoadOp::Clear([0.0; 4]), StoreOp::Store)
            .record({
                let binder = binder.clone();
                move |ctx| {
                    let mut res = vec![BindingResource::whole(ctx.buffer(view))];
                    for t in [scene_hdr, albedo, normal, vis] {
                        res.push(tex(ctx, t)?);
                    }
                    res.extend(buffers(ctx, &[visible, clusters, groups]));
                    res.push(BindingResource::whole(ctx.buffer(fx_buffer)));
                    // A view without bloom binds the HDR image in bloom's place: its intensity is
                    // 0 there, so the shader never reads it.
                    res.push(match bloom {
                        Some(view) => BindingResource::TextureView(view),
                        None => tex(ctx, scene_hdr)?,
                    });
                    // Last, matching the shader's bindings 10 and 11.
                    res.push(tex(ctx, velocity.unwrap_or(no_velocity_texture))?);
                    res.push(tex(ctx, reflection_buffer.unwrap_or(no_velocity_texture))?);
                    // An explicit array view: `tex` makes a `D2` one, and binding 12 is a D2Array.
                    res.push(BindingResource::TextureView(ctx.texture_view(
                        sky_faces,
                        ViewDimension::D2Array,
                        TextureRange::ALL,
                    )?));
                    res.push(BindingResource::whole(ctx.buffer(exposure)));
                    res.push(match grading_lut {
                        Some((_, view)) => BindingResource::TextureView(view),
                        None => tex(ctx, no_velocity_texture)?,
                    });
                    ctx.push(Command::SetRenderPipeline(p.tonemap.1));
                    binder.bind(ctx, p.tonemap.0, &res)?;
                    ctx.push(fullscreen());
                    Ok(())
                }
            });

        // FXAA runs at the frame's own size, where its pixel-index fetches line up with what it
        // reads; the scale-up is the last step and writes the target.
        let mut filtered = tonemap_target;
        if let Some(chosen) = smoothing {
            let next = match upscaled {
                true => intermediate(g, "ldr_aa"),
                false => out,
            };
            let binder = binder.clone();
            let source = filtered;
            g.add_pass(chosen.1, PassKind::Render)
                .texture(source, Access::Sampled(FS))
                .color_attachment(next, LoadOp::Clear([0.0; 4]), StoreOp::Store)
                .record(move |ctx| {
                    let res = [tex(ctx, source)?];
                    ctx.push(Command::SetRenderPipeline(chosen.0.1));
                    binder.bind(ctx, chosen.0.0, &res)?;
                    ctx.push(fullscreen());
                    Ok(())
                });
            filtered = next;
        }
        // The debug overlay and the overlay slot draw into the tonemapped image, before a
        // scale-up after it: at the frame's own size, where the depth they test against is, so
        // they land where the scene put them, or at the target's when the temporal resolve
        // scaled the frame up.
        targets[FrameTarget::Output as usize] = Some(match upscaled {
            true => (filtered, ldr_desc),
            false => (out, out_desc),
        });
        if let Some((debug, buffers)) = debug {
            // A pass's attachments are one size, and the scene's depth is the frame's: over an
            // image the resolve scaled up, the overlay tests against that depth brought to the
            // image's size.
            let depth = match resolved_size == (f.width, f.height) {
                true => depth,
                false => {
                    let scaled = g.create_texture(
                        "overlay_depth",
                        TextureDesc::d2(
                            TextureFormat::Depth32Float,
                            resolved_size.0,
                            resolved_size.1,
                            TextureUsage::RENDER_TARGET,
                        ),
                    );
                    let binder = binder.clone();
                    g.add_pass("overlay_depth", PassKind::Render)
                        .buffer(view, Access::Uniform(FS))
                        .texture(depth, Access::Sampled(FS))
                        .depth_attachment(scaled, LoadOp::Clear(0.0), StoreOp::Store, true)
                        .record(move |ctx| {
                            let res = [BindingResource::whole(ctx.buffer(view)), tex(ctx, depth)?];
                            ctx.push(Command::SetRenderPipeline(p.overlay_depth.1));
                            binder.bind(ctx, p.overlay_depth.0, &res)?;
                            ctx.push(fullscreen());
                            Ok(())
                        });
                    scaled
                }
            };
            debug.add_pass(g, binder, view, *buffers, filtered, depth);
        }
        let [.., overlaid] = slot(g, Slot::Overlay, &mut targets, imports);
        targets[FrameTarget::Output as usize] = Some((out, out_desc));
        if upscaled {
            let binder = binder.clone();
            let source = overlaid;
            g.add_pass("upscale", PassKind::Render)
                .buffer(view, Access::Uniform(FS))
                .texture(source, Access::Sampled(FS))
                .color_attachment(out, LoadOp::Clear([0.0; 4]), StoreOp::Store)
                .record(move |ctx| {
                    let mut res = vec![BindingResource::whole(ctx.buffer(view))];
                    res.push(tex(ctx, source)?);
                    ctx.push(Command::SetRenderPipeline(p.upscale.1));
                    binder.bind(ctx, p.upscale.0, &res)?;
                    ctx.push(fullscreen());
                    Ok(())
                });
        }

        if let Some((ui, imported)) = ui {
            ui.add_passes(g, binder, &imported, (out, out_desc));
        }
        slot(g, Slot::Ui, &mut targets, imports);

        if let (Some((frame, present)), Some(output_view)) = (surface, output_view) {
            let desc = TextureDesc::d2(
                OUTPUT_FORMAT,
                f.width,
                f.height,
                TextureUsage::RENDER_TARGET,
            );
            let swapchain = g.import_texture(
                "swapchain",
                frame.texture,
                desc,
                ResourceState::Undefined,
                ResourceState::Present,
            );
            g.add_pass("present", PassKind::Render)
                .texture(out, Access::Sampled(FS))
                .color_attachment(swapchain, LoadOp::Clear([0.0; 4]), StoreOp::Store)
                .record({
                    let binder = binder.clone();
                    move |ctx| {
                        let res = [BindingResource::TextureView(output_view)];
                        ctx.push(Command::SetRenderPipeline(present.1));
                        binder.bind(ctx, present.0, &res)?;
                        ctx.push(fullscreen());
                        Ok(())
                    }
                });
        }
    }
}

/// The scene buffers every view reads.
#[derive(Clone, Copy)]
struct Scene {
    clusters: BufferId,
    groups: BufferId,
    vertices: BufferId,
    triangles: BufferId,
    instances: BufferId,
    nodes: BufferId,
    node_bounds: BufferId,
    meshes: BufferId,
    lights: BufferId,
    decals: BufferId,
    probes: BufferId,
    materials: BufferId,
    /// The prefiltered sky every view's lighting reads.
    sky_faces: TextureId,
    /// The probes' captured faces, or a placeholder while there is no probe.
    probe_faces: TextureId,
    /// The shadow atlas, while a light holds a tile of it.
    atlas: Option<TextureId>,
}

/// What only the main view draws: presenting, the debug overlay, strands, dynamic meshes, UI.
type Extras<'c> = (
    Option<(SurfaceFrame, Render)>,
    &'c Casters,
    bool,
    Option<(UiFrame, UiImports)>,
);

/// What casts into the shadow maps besides the clusters: the frame's dynamic meshes, strands and
/// debug overlay casters, with their buffers in the frame's graph. Each is drawn depth-only after
/// the clusters into every cascade and atlas tile a frame draws, and by the main view alone into
/// its image.
#[derive(Clone, Default)]
struct Casters {
    dynamic: Option<(DynamicFrame, DynamicBuffers)>,
    strands: Option<(StrandFrame, StrandBuffers)>,
    debug: Option<(DebugFrame, [BufferId; 4])>,
}

impl Casters {
    /// What their shadow draws read, declared on a pass that draws into a shadow map.
    fn declare<'g>(&self, mut pass: PassBuilder<'g, 'static>) -> PassBuilder<'g, 'static> {
        if let Some((_, buffers)) = &self.dynamic {
            pass = DynamicFrame::declare_shadow(pass, *buffers);
        }
        if let Some((_, buffers)) = &self.strands {
            pass = StrandFrame::declare_shadow(pass, buffers);
        }
        if let Some((_, buffers)) = self.debug.as_ref().filter(|(d, _)| d.casts()) {
            pass = DebugFrame::declare_shadow(pass, *buffers);
        }
        pass
    }

    /// Draws them depth-only into shadow map `map` (a place of `shaders::CASTER_ENTRIES`), seen
    /// through the view block `view` the pass binds.
    fn record(
        &self,
        ctx: &mut PassContext,
        binder: &Binder,
        view: BufferId,
        map: usize,
    ) -> Result<()> {
        if let Some((d, buffers)) = &self.dynamic {
            d.record_shadow(ctx, binder, view, *buffers, map)?;
        }
        if let Some((s, buffers)) = &self.strands {
            s.record_shadow(ctx, binder, view, buffers, map)?;
        }
        if let Some((d, buffers)) = self.debug.as_ref().filter(|(d, _)| d.casts()) {
            d.record_shadow(ctx, binder, view, *buffers, map)?;
        }
        Ok(())
    }
}

/// Copies each render target `(layer, texture)` into every mip of its layer of the portable
/// material array `array`.
fn copy_layers(
    g: &mut RenderGraph<'static>,
    (layout, pipeline, sampler): LayerCopy,
    array: TextureId,
    desc: TextureDesc,
    layers: &[(u32, TextureId)],
) {
    let mut pass = g.add_pass("material_layers", PassKind::Compute);
    let range = |mip, layer| TextureRange {
        base_mip: mip,
        mip_count: 1,
        base_layer: layer,
        layer_count: 1,
    };
    for &(layer, target) in layers {
        pass = pass.texture(target, Access::Sampled(CS));
        for mip in 0..desc.mip_count {
            pass = pass.subresource(array, range(mip, layer), Access::StorageWrite(CS));
        }
    }
    let layers = layers.to_vec();
    pass.record(move |ctx| {
        ctx.push(Command::SetComputePipeline(pipeline));
        for (layer, target) in layers {
            let src = tex(ctx, target)?;
            for mip in 0..desc.mip_count {
                let dst = ctx.texture_view(array, ViewDimension::D2, range(mip, layer))?;
                let res = [
                    src.clone(),
                    BindingResource::Sampler(sampler),
                    BindingResource::TextureView(dst),
                ];
                Binder::Portable.bind(ctx, Layout::portable(layout), &res)?;
                let size = (desc.width >> mip).max(1).div_ceil(8);
                ctx.push(Command::Dispatch {
                    x: size,
                    y: size,
                    z: 1,
                });
            }
        }
        Ok(())
    });
}

/// A capture view's last passes: its lit image copied into its face's layer of the probe array,
/// and after the sixth face the rest of the probe's mips prefiltered from the six.
fn capture_passes(
    g: &mut RenderGraph<'static>,
    binder: &Binder,
    pipeline: Compute,
    faces: TextureId,
    hdr: TextureId,
    face: Face,
) {
    let size = shaders::PROBE_FACE_SIZE;
    let first = 6 * face.slot as u32;
    let layer = first + face.face;
    let range = |mip, base_layer, layer_count| TextureRange {
        base_mip: mip,
        mip_count: 1,
        base_layer,
        layer_count,
    };
    g.add_pass("probe_face", PassKind::Transfer)
        .texture(hdr, Access::CopySrc)
        .subresource(faces, range(0, layer, 1), Access::CopyDst)
        .record(move |ctx| {
            let src = TextureRegion {
                texture: ctx.texture(hdr),
                mip: 0,
                origin: [0; 3],
                size: [size, size, 1],
            };
            let dst = TextureRegion {
                texture: ctx.texture(faces),
                origin: [0, 0, layer],
                ..src
            };
            ctx.push(Command::CopyTextureToTexture { src, dst });
            Ok(())
        });
    if face.face < 5 {
        return;
    }
    // Every mip but the first, each declared as its own subresource, read from the first: no
    // barrier orders one mip against another.
    let mut pass = g
        .add_pass("probe_prefilter", PassKind::Compute)
        .subresource(faces, range(0, first, 6), Access::Sampled(CS));
    for mip in 1..shaders::PROBE_MIPS {
        pass = pass.subresource(faces, range(mip, first, 6), Access::StorageWrite(CS));
    }
    let binder = binder.clone();
    pass.record(move |ctx| {
        ctx.push(Command::SetComputePipeline(pipeline.1));
        let src = ctx.texture_view(faces, ViewDimension::D2Array, range(0, first, 6))?;
        for mip in 1..shaders::PROBE_MIPS {
            let dst = ctx.texture_view(faces, ViewDimension::D2Array, range(mip, first, 6))?;
            let res = [
                BindingResource::TextureView(src),
                BindingResource::TextureView(dst),
            ];
            binder.bind(ctx, pipeline.0, &res)?;
            let groups = (size >> mip).max(1).div_ceil(8);
            ctx.push(Command::Dispatch {
                x: groups,
                y: groups,
                z: 6,
            });
        }
        Ok(())
    });
}

fn fullscreen() -> Command {
    Command::Draw {
        vertex_count: 3,
        instance_count: 1,
        first_vertex: 0,
        first_instance: 0,
    }
}

fn buffers(ctx: &PassContext, ids: &[BufferId]) -> Vec<BindingResource> {
    ids.iter()
        .map(|&id| BindingResource::whole(ctx.buffer(id)))
        .collect()
}

/// Every face of every probe, every mip: the view the passes that light surfaces read.
fn faces_view(ctx: &mut PassContext, id: TextureId) -> Result<BindingResource> {
    let view = ctx.texture_view(id, ViewDimension::D2Array, TextureRange::ALL)?;
    Ok(BindingResource::TextureView(view))
}

fn tex(ctx: &mut PassContext, id: luna_render_graph::TextureId) -> Result<BindingResource> {
    let view = ctx.texture_view(id, ViewDimension::D2, TextureRange::ALL)?;
    Ok(BindingResource::TextureView(view))
}

/// A mesh-space sphere around every cluster's cull sphere.
/// The size and texels of texture entity `e`, if its texels fill exactly its size.
fn texels(registry: &Registry, e: Entity, blob: luna_ecs::BlobId) -> Option<(u32, u32, &[u8])> {
    let t = registry.get::<Texture>(e)?;
    let rgba = registry.blob(e, blob)?;
    let size = 4 * t.width as usize * t.height as usize;
    (size > 0 && rgba.len() == size).then_some((t.width, t.height, rgba))
}

/// Scales `rgba` into `layer` of the portable material array `texture` and writes its mips.
fn write_layer(
    d: &mut Device,
    texture: TextureHandle,
    layer: u32,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<()> {
    let image = if (width, height) == (LAYER_SIZE, LAYER_SIZE) {
        rgba.to_vec()
    } else {
        resize(width, height, rgba, LAYER_SIZE, LAYER_SIZE)
    };
    let levels = mip_chain(LAYER_SIZE, LAYER_SIZE, &image);
    write_levels(d, texture, layer, &levels)
}

/// The texture entities a `Material` names.
fn textures_of_material(m: &Material, out: &mut Vec<Entity>) {
    out.extend(
        [
            m.base_color_tex,
            m.normal_tex,
            m.metal_rough_tex,
            m.lightmap_tex,
            m.emissive_tex,
        ]
        .into_iter()
        .flatten(),
    );
}

/// The texture entities `e` names, whether it holds a `Material` or a `MaterialSlots`.
fn material_textures_of(registry: &Registry, e: Entity) -> Vec<Entity> {
    let mut out = Vec::new();
    if let Some(m) = registry.get::<Material>(e) {
        textures_of_material(m, &mut out);
    }
    if let Some(list) = registry.get::<MaterialSlots>(e) {
        for m in list.materials.iter().flatten() {
            if let Some(m) = registry.get::<Material>(*m) {
                textures_of_material(m, &mut out);
            }
        }
    }
    out
}

fn mesh_bounds(m: &VgMesh) -> Vec4 {
    enclosing(m.clusters.iter().map(|c| Vec4::from_array(c.cull_sphere)))
}

/// For each BVH node, a mesh-space sphere around the cull spheres of the clusters below it; and
/// the height of the tallest tree.
fn bvh_bounds(m: &VgMesh) -> (Vec<Vec4>, u32) {
    fn visit(m: &VgMesh, n: usize, out: &mut [Vec4]) -> u32 {
        let node = &m.nodes[n];
        if node.child_count == 0 {
            let g = &m.groups[node.group as usize];
            let members = &m.clusters[g.first_cluster as usize..][..g.cluster_count as usize];
            out[n] = enclosing(members.iter().map(|c| Vec4::from_array(c.cull_sphere)));
            return 1;
        }
        let children = node.child_offset as usize..(node.child_offset + node.child_count) as usize;
        let height = children
            .clone()
            .map(|c| visit(m, c, out))
            .max()
            .unwrap_or(0);
        let spheres: Vec<Vec4> = out[children].to_vec();
        out[n] = enclosing(spheres.into_iter());
        height + 1
    }
    let mut out = vec![Vec4::ZERO; m.nodes.len()];
    let roots = 0..m.level_count as usize;
    let height = roots.map(|r| visit(m, r, &mut out)).max().unwrap_or(0);
    (out, height)
}

/// A sphere (`center.xyz, radius`) around `spheres`, centered on their bounding box.
fn enclosing(spheres: impl Iterator<Item = Vec4> + Clone) -> Vec4 {
    let (lo, hi) = spheres
        .clone()
        .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), s| {
            (lo.min(s.truncate() - s.w), hi.max(s.truncate() + s.w))
        });
    let center = (lo + hi) * 0.5;
    let radius = spheres.fold(0.0f32, |r, s| r.max(center.distance(s.truncate()) + s.w));
    center.extend(radius)
}

#[cfg(test)]
mod light_grid_tests {
    use super::*;

    /// A camera at the origin looking down -Z through a square 90 degree view.
    fn clip() -> Mat4 {
        glam::camera::rh::proj::directx::perspective_infinite_reverse(
            std::f32::consts::FRAC_PI_2,
            1.0,
            0.1,
        )
    }

    /// A point light of one meter's range, ten meters straight ahead: its box spans a ninth of the
    /// view either side of the middle and nine to eleven meters of depth.
    fn lamp() -> LightGpu {
        LightGpu {
            position: [0.0, 0.0, -10.0, 1.0],
            color: [1.0, 1.0, 1.0, 1.0],
            cone: [0.0; 4],
            shadow: [0.0; 4],
        }
    }

    /// The four clusters that lamp reaches: the two middle tiles each way, in the slice that holds
    /// nine to eleven meters.
    fn reached() -> Vec<usize> {
        let slice = light_slice(10.0);
        assert_eq!((light_slice(9.0), light_slice(11.0)), (slice, slice));
        let mut clusters = vec![];
        for y in [7, 8] {
            for x in [7, 8] {
                clusters.push(((slice * LIGHT_TILES + y) * LIGHT_TILES + x) as usize);
            }
        }
        clusters
    }

    #[test]
    fn a_light_is_listed_in_the_clusters_its_range_covers_and_in_no_other() {
        let grid = LightGrid::assign(&[lamp()], clip());
        for cluster in 0..LIGHT_CLUSTERS as usize {
            let expected = u32::from(reached().contains(&cluster));
            assert_eq!(grid.runs[cluster][1], expected, "cluster {cluster}");
        }
        for cluster in reached() {
            assert_eq!(grid.indices[grid.runs[cluster][0] as usize], 0);
        }
        assert_eq!(grid.entries(1), (4, LIGHT_CLUSTERS, 4, 4));
    }

    #[test]
    fn a_sun_is_in_every_cluster_and_a_light_around_the_eye_in_the_slices_it_reaches() {
        let sun = LightGpu {
            position: [0.0, -1.0, 0.0, 0.0],
            color: [1.0; 4],
            cone: [0.0; 4],
            shadow: [0.0; 4],
        };
        // Half a meter behind the eye with a meter's range: it reaches half a meter ahead, which
        // is the first slice, across the whole screen.
        let around = LightGpu {
            position: [0.0, 0.0, 0.5, 1.0],
            ..lamp()
        };
        assert_eq!((light_slice(0.5), light_slice(3.0)), (0, 1));
        let grid = LightGrid::assign(&[sun, around], clip());
        let first = (LIGHT_TILES * LIGHT_TILES) as usize;
        assert!(
            grid.runs[..first].iter().all(|&[_, n]| n == 2),
            "the slice it reaches"
        );
        assert!(
            grid.runs[first..].iter().all(|&[_, n]| n == 1),
            "the slices past it"
        );
    }

    #[test]
    fn a_light_wholly_behind_the_eye_is_in_no_cluster() {
        let behind = LightGpu {
            position: [0.0, 0.0, 10.0, 1.0],
            ..lamp()
        };
        let grid = LightGrid::assign(&[behind], clip());
        let listed = grid.runs.iter().filter(|&&[_, n]| n != 0).count();
        assert_eq!(listed, 0, "clusters that list it");
        assert_eq!(grid.entries(1), (0, LIGHT_CLUSTERS, 0, 0));
    }

    #[test]
    fn twenty_lights_overlapping_in_one_cluster_are_each_listed_there_once() {
        let lights = vec![lamp(); 20];
        let grid = LightGrid::assign(&lights, clip());
        for cluster in reached() {
            let [first, count] = grid.runs[cluster];
            let listed = &grid.indices[first as usize..(first + count) as usize];
            assert_eq!(listed, (0..20).collect::<Vec<_>>(), "cluster {cluster}");
        }
        assert_eq!(grid.overflow, 0);
        assert_eq!(grid.entries(20), (4 * 20, 20 * LIGHT_CLUSTERS, 4 * 20, 4));
    }

    #[test]
    fn the_clusters_a_full_list_has_no_room_for_walk_every_light_and_are_counted() {
        // Suns reach every cluster: one more than the list holds in every cluster at once leaves
        // the last clusters without room, and each of those walks every light instead.
        let sun = LightGpu {
            position: [0.0, -1.0, 0.0, 0.0],
            ..lamp()
        };
        let n = LIGHT_LIST / LIGHT_CLUSTERS + 1;
        let grid = LightGrid::assign(&vec![sun; n as usize], clip());
        let fit = LIGHT_LIST / n;
        assert_eq!(grid.overflow, LIGHT_CLUSTERS - fit);
        for (cluster, &[first, count]) in grid.runs.iter().enumerate() {
            match (cluster as u32) < fit {
                true => assert_eq!((first, count), (cluster as u32 * n, n), "cluster {cluster}"),
                false => assert_eq!(count, LIGHT_SENTINEL, "cluster {cluster}"),
            }
        }
        assert_eq!(grid.indices.len() as u32, fit * n);
        // A cluster that walks every light costs every light.
        assert_eq!(grid.entries(n).0, n * LIGHT_CLUSTERS);
    }
}

#[cfg(test)]
mod fit_tests {
    use super::*;

    /// The side of the maps the fits are measured for, in texels.
    const MAP: u32 = 2048;

    #[test]
    fn the_first_cascade_is_eight_times_as_dense_as_one_map_over_the_whole_range() {
        let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(
            f32::to_radians(60.0),
            1.0,
            0.1,
        );
        let eye = Vec3::new(0.0, 0.0, 5.0);
        let clip = projection * glam::Mat4::from_translation(-eye);
        let sun = Vec3::new(0.3, -0.8, -0.5).normalize();
        let reach = 40.0;
        let splits = cascade_splits(reach, 4);
        let whole = scene_shadow_view(sun, eye, &clip, (0.0, reach), MAP);
        let mut from = 0.0;
        let mut texels = vec![];
        for to in splits {
            texels.push(scene_shadow_view(sun, eye, &clip, (from, to), MAP).texel);
            from = to;
        }
        // The first cascade covers an eighth of the range in the same map: a texel covers an eighth
        // as much ground, which is the whole reason for splitting.
        assert!(
            texels[0] * 7.5 < whole.texel,
            "the first cascade covers {:.4} m a texel against the single map's {:.4}",
            texels[0],
            whole.texel
        );
        // Each cascade is twice as long as the one before it, so each is twice as coarse.
        for i in 1..SHADOW_CASCADES {
            assert!(
                texels[i] > texels[i - 1] * 1.9,
                "cascade {i} covers {:.4} m a texel against {:.4}",
                texels[i],
                texels[i - 1]
            );
        }
        // Together they reach exactly as far as the single map did.
        assert!((splits[SHADOW_CASCADES - 1] - reach).abs() < 1e-3);
    }

    #[test]
    fn no_cascade_is_thinner_than_a_hand_however_short_the_range() {
        // A range of a centimeter would otherwise give a first cascade of about a millimeter.
        let mut from = 0.0;
        for to in cascade_splits(0.01, 4) {
            assert!(to - from >= 0.1, "a cascade from {from} to {to}");
            from = to;
        }
        // A range long enough to need no floor is split as it always was.
        assert_eq!(cascade_splits(40.0, 4), [5.0, 10.0, 20.0, 40.0]);
        // Fewer cascades keep the rule, and the places past the last one hold the whole range.
        assert_eq!(cascade_splits(40.0, 3), [10.0, 20.0, 40.0, 40.0]);
        assert_eq!(cascade_splits(40.0, 2), [20.0, 40.0, 40.0, 40.0]);
        assert_eq!(cascade_splits(40.0, 1), [40.0; 4]);
        // A count the view block has no room for is the nearest one it has.
        assert_eq!(cascade_splits(40.0, 0), cascade_splits(40.0, 1));
        assert_eq!(cascade_splits(40.0, 9), cascade_splits(40.0, 4));
    }

    #[test]
    fn the_scene_shadow_fit_is_finite_and_covers_the_view() {
        let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(
            f32::to_radians(60.0),
            1.0,
            0.1,
        );
        let eye = Vec3::new(0.0, 0.0, 5.0);
        let clip_from_world =
            projection * glam::camera::rh::view::look_to_mat4(eye, Vec3::NEG_Z, Vec3::Y);
        let fit = scene_shadow_view(
            Vec3::new(0.2, -0.1, -1.0).normalize(),
            eye,
            &clip_from_world,
            (0.0, 30.0),
            MAP,
        );
        assert!(
            fit.shadow_from_world
                .to_cols_array()
                .iter()
                .all(|v| v.is_finite()),
            "{:?}",
            fit.shadow_from_world
        );
        assert!(fit.texel.is_finite() && fit.texel > 0.0, "{}", fit.texel);
        // The origin, in front of the camera, lands inside the map and closer than the far end.
        let p = fit.shadow_from_world * glam::Vec4::new(0.0, 0.0, 0.0, 1.0);
        let (u, v) = (p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
        assert!(
            (0.0..1.0).contains(&u) && (0.0..1.0).contains(&v),
            "{u} {v}"
        );
    }

    #[test]
    fn every_point_a_cascade_is_chosen_for_lands_inside_its_own_map() {
        // A wide camera, because the corners of a wide view are where a slice measured along the
        // rays and a slice measured from the eye differ most.
        let projection =
            glam::camera::rh::proj::directx::perspective_infinite_reverse(1.6, 1.0, 0.05);
        let eye = Vec3::new(0.0, 1.0, 5.0);
        let clip = projection * glam::camera::rh::view::look_to_mat4(eye, Vec3::NEG_Z, Vec3::Y);
        let world_from_clip = clip.inverse();
        let splits = cascade_splits(40.0, 4);
        for sun in [
            Vec3::new(0.0, -1.0, 0.0),
            Vec3::new(0.3, -0.8, -0.5),
            Vec3::new(0.8, 0.0, -1.0),
            Vec3::new(0.0, -1.0, 1.0),
            Vec3::new(-1.0, -0.2, 0.1),
        ] {
            let mut from = 0.0;
            for (index, to) in splits.into_iter().enumerate() {
                let fit = scene_shadow_view(sun.normalize(), eye, &clip, (from, to), MAP);
                // Along the view axis and just inside each corner of the frame.
                for (x, y) in [
                    (0.0, 0.0),
                    (0.99, 0.99),
                    (-0.99, 0.99),
                    (0.99, -0.99),
                    (-0.99, -0.99),
                ] {
                    let near = world_from_clip * glam::Vec4::new(x, y, 1.0, 1.0);
                    let ray = (near.truncate() / near.w - eye).normalize();
                    // The shader picks a cascade by distance from the eye, so every distance in
                    // this cascade's range is one it has to answer for.
                    for distance in [from, 0.7 * to, 0.9 * to, to] {
                        let q = fit.shadow_from_world * (eye + ray * distance).extend(1.0);
                        let (u, v) = (q.x * 0.5 + 0.5, 0.5 - q.y * 0.5);
                        assert!(
                            (0.0..1.0).contains(&u)
                                && (0.0..1.0).contains(&v)
                                && (0.0..=1.0).contains(&q.z),
                            "sun {sun}, cascade {index}, {distance} m along ({x}, {y}): u {u} v \
                             {v} z {}",
                            q.z
                        );
                    }
                }
                from = to;
            }
        }
    }

    /// A camera at `eye` turned by `turn`, 60 degrees tall and square.
    fn camera(eye: Vec3, turn: glam::Quat) -> Mat4 {
        let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(
            f32::to_radians(60.0),
            1.0,
            0.1,
        );
        projection * Mat4::from_rotation_translation(turn, eye).inverse()
    }

    /// The four cascades of a 40 m range for that camera.
    fn cascades(sun: Vec3, eye: Vec3, turn: glam::Quat) -> Vec<crate::debug_draw::ShadowView> {
        let clip = camera(eye, turn);
        let mut from = 0.0;
        let fit = |to: f32| {
            let fit = scene_shadow_view(sun, eye, &clip, (from, to), MAP);
            from = to;
            fit
        };
        cascade_splits(40.0, 4).into_iter().map(fit).collect()
    }

    /// Where `p` falls in the map `fit` draws, in texels.
    fn texel_of(fit: &crate::debug_draw::ShadowView, p: Vec3) -> glam::Vec2 {
        let q = fit.shadow_from_world * p.extend(1.0);
        glam::Vec2::new(q.x * 0.5 + 0.5, 0.5 - q.y * 0.5) * MAP as f32
    }

    #[test]
    fn the_cascades_cover_the_shadow_distance_with_no_gap_and_no_overlap() {
        let reach = 40.0;
        let splits = cascade_splits(reach, 4);
        // Each cascade starts where the one before it ends, the first at the eye, and the last ends
        // where the shadows do: every distance in the range belongs to exactly one of them.
        assert!(splits[0] > 0.0 && splits.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(splits[SHADOW_CASCADES - 1], reach);
        let eye = Vec3::new(0.0, 1.0, 5.0);
        // A sun from the side, and one shining along the view's axis into a camera rolled an
        // eighth of a turn: the far corners of the view then lie straight along the map's own
        // axes, where a map has no room to spare.
        for (sun, turn) in [
            (Vec3::new(0.3, -0.8, -0.5).normalize(), glam::Quat::IDENTITY),
            (
                Vec3::NEG_Z,
                glam::Quat::from_rotation_z(std::f32::consts::FRAC_PI_4),
            ),
        ] {
            let world_from_clip = camera(eye, turn).inverse();
            let fits = cascades(sun, eye, turn);
            for (x, y) in [(0.0, 0.0), (0.99, 0.99), (-0.99, 0.99), (0.3, -0.99)] {
                let near = world_from_clip * glam::Vec4::new(x, y, 1.0, 1.0);
                let ray = (near.truncate() / near.w - eye).normalize();
                for step in 0..=400 {
                    let distance = reach * step as f32 / 400.0;
                    // The one the shader picks: the first whose split the distance does not pass.
                    let index = splits.iter().position(|&to| distance <= to).unwrap();
                    let q = fits[index].shadow_from_world * (eye + ray * distance).extend(1.0);
                    let (u, v) = (q.x * 0.5 + 0.5, 0.5 - q.y * 0.5);
                    assert!(
                        (0.0..1.0).contains(&u)
                            && (0.0..1.0).contains(&v)
                            && (0.0..=1.0).contains(&q.z),
                        "sun {sun}: {distance} m along ({x}, {y}) is outside cascade {index}: u \
                         {u} v {v} z {}",
                        q.z
                    );
                }
            }
        }
    }

    #[test]
    fn moving_the_camera_without_turning_it_leaves_every_cascade_its_split_and_its_size() {
        // The splits are fractions of the range and take no camera at all; what a camera could
        // still change is how much ground each cascade's map is stretched over.
        let sun = Vec3::new(0.3, -0.8, -0.5).normalize();
        let turn = glam::Quat::from_rotation_y(0.4);
        let before = cascades(sun, Vec3::new(0.0, 1.0, 5.0), turn);
        for eye in [
            Vec3::new(0.013, 1.0, 5.0),
            Vec3::new(3.7, -0.2, 13.9),
            Vec3::new(-250.0, 40.0, 1000.0),
        ] {
            let after = cascades(sun, eye, turn);
            for (index, (a, b)) in before.iter().zip(&after).enumerate() {
                assert!(
                    (a.texel - b.texel).abs() <= a.texel * 1e-4,
                    "cascade {index} at {eye}: a texel went from {} m to {}",
                    a.texel,
                    b.texel
                );
            }
        }
    }

    #[test]
    fn a_point_keeps_its_place_in_a_texel_while_the_camera_moves_and_turns() {
        // A shadow edge crawls when the texels slide under the casters: a caster is then drawn into
        // other texels every frame. Wherever the camera goes and whichever way it faces, a point of
        // the world has to stay at the same spot of a texel -- the map moves over it by whole
        // texels only -- and a texel has to stay the same size.
        let sun = Vec3::new(0.3, -0.8, -0.5).normalize();
        let eye = Vec3::new(0.0, 1.0, 5.0);
        let before = cascades(sun, eye, glam::Quat::IDENTITY);
        let points = [
            Vec3::ZERO,
            Vec3::new(1.37, 0.21, -2.9),
            Vec3::new(-6.3, 2.0, -11.1),
        ];
        // Steps of a fraction of the first cascade's texel, a walk, and three turns.
        let step = before[0].texel;
        let mut cameras = vec![];
        for i in 1..5 {
            cameras.push((
                eye + Vec3::new(0.3, 0.1, -0.2) * step * i as f32,
                glam::Quat::IDENTITY,
            ));
        }
        cameras.push((Vec3::new(3.7, -0.2, 13.9), glam::Quat::IDENTITY));
        cameras.push((eye, glam::Quat::from_rotation_y(0.01)));
        cameras.push((eye, glam::Quat::from_rotation_y(0.7)));
        cameras.push((eye, glam::Quat::from_rotation_x(-0.5)));
        for (eye, turn) in cameras {
            let after = cascades(sun, eye, turn);
            for (index, (a, b)) in before.iter().zip(&after).enumerate() {
                assert!(
                    (a.texel - b.texel).abs() <= a.texel * 1e-4,
                    "cascade {index}, camera at {eye} turned {turn}: a texel went from {} m to {}",
                    a.texel,
                    b.texel
                );
                for p in points {
                    let moved = texel_of(b, p) - texel_of(a, p);
                    let slid = (moved - moved.round()).abs().max_element();
                    assert!(
                        slid < 0.02,
                        "cascade {index}, camera at {eye} turned {turn}: {p} slid {slid} of a \
                         texel"
                    );
                }
            }
        }
    }

    #[test]
    fn a_camera_moving_less_than_a_texel_leaves_every_cascade_as_it_was() {
        // What the cascade cache compares: a camera that stays inside one texel of the finest
        // cascade, whichever way it moves -- along the sun too -- must give the same transforms.
        let sun = Vec3::new(0.3, -0.8, -0.5).normalize();
        let eye = Vec3::new(0.2, 1.0, 5.0);
        let before = cascades(sun, eye, glam::Quat::IDENTITY);
        let step = before[0].texel * 1e-3;
        for shift in [Vec3::X, Vec3::Y, Vec3::Z, sun, Vec3::ONE] {
            let after = cascades(sun, eye + shift * step, glam::Quat::IDENTITY);
            for (index, (a, b)) in before.iter().zip(&after).enumerate() {
                assert_eq!(
                    a.shadow_from_world, b.shadow_from_world,
                    "cascade {index} after a move along {shift}"
                );
            }
        }
    }

    #[test]
    fn the_suns_cull_box_holds_every_cascade_and_everything_between_them_and_the_sun() {
        let sun = Vec3::new(0.3, -0.8, -0.5).normalize();
        let eye = Vec3::new(0.0, 1.0, 5.0);
        let fits = cascades(sun, eye, glam::Quat::IDENTITY);
        let planes = sun_cull_planes(&fits);
        let inside = |p: Vec3| planes.iter().all(|q| q.truncate().dot(p) + q.w >= -1e-3);
        for (index, fit) in fits.iter().enumerate() {
            // The corners of each cascade's box: the map's four corners at both ends of its depth.
            let world_from_shadow = fit.shadow_from_world.inverse();
            for corner in 0..8 {
                let x = if corner & 1 == 0 { -1.0 } else { 1.0 };
                let y = if corner & 2 == 0 { -1.0 } else { 1.0 };
                let z = if corner & 4 == 0 { 0.0 } else { 1.0 };
                let p = world_from_shadow.project_point3(Vec3::new(x, y, z));
                assert!(inside(p), "corner {corner} of cascade {index} at {p}");
                // A kilometre further towards the sun, a caster still shadows that corner.
                assert!(inside(p - sun * 1000.0), "above corner {corner} of {index}");
            }
        }
        // Further from the sun than every cascade's far end, or beside them all, nothing shadows
        // what a cascade holds: the cascades of a 40 m range are far less than 100 m across.
        let last = fits[SHADOW_CASCADES - 1].shadow_from_world.inverse();
        let far = last.project_point3(Vec3::new(0.0, 0.0, 1.0));
        assert!(!inside(far + sun * 100.0), "past the far end");
        let side = last.project_point3(Vec3::new(1.0, 0.0, 0.5));
        let out = (side - last.project_point3(Vec3::new(0.0, 0.0, 0.5))).normalize();
        assert!(!inside(side + out * 100.0), "beside the box");
    }
}

#[cfg(test)]
mod shadow_depth_tests {
    use super::*;

    const SUN: Vec3 = Vec3::new(0.8, 0.0, -1.0);

    fn setup() -> (Mat4, Vec3) {
        let eye = Vec3::new(0.0, 0.0, 3.0);
        let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(
            f32::to_radians(60.0),
            1.0,
            0.1,
        );
        let clip_from_world =
            projection * glam::camera::rh::view::look_to_mat4(eye, Vec3::NEG_Z, Vec3::Y);
        (clip_from_world, eye)
    }

    #[test]
    fn both_balls_land_inside_the_fitted_shadow_map() {
        let (clip_from_world, eye) = setup();
        let fit = scene_shadow_view(SUN.normalize(), eye, &clip_from_world, (0.0, 30.0), 2048);
        for p in [Vec3::new(-1.1, 0.0, 0.6), Vec3::new(1.1, 0.0, -1.8)] {
            let q = fit.shadow_from_world * p.extend(1.0);
            let (u, v) = (q.x * 0.5 + 0.5, 0.5 - q.y * 0.5);
            assert!(
                (0.0..1.0).contains(&u) && (0.0..1.0).contains(&v) && (0.0..1.0).contains(&q.z),
                "{p}: u {u} v {v} z {}",
                q.z
            );
        }
    }

    #[test]
    fn the_far_ball_is_deeper_along_the_sun_and_inside_the_near_ones_shadow() {
        let (clip_from_world, eye) = setup();
        let fit = scene_shadow_view(SUN.normalize(), eye, &clip_from_world, (0.0, 30.0), 2048);
        let (near, far) = (Vec3::new(-1.1, 0.0, 0.6), Vec3::new(1.1, 0.0, -1.8));
        // The front of each ball, seen from the sun, is where the map stores its depth.
        let front = |p: Vec3| fit.shadow_from_world * (p - SUN.normalize() * 0.9).extend(1.0);
        let (a, b) = (front(near), front(far));
        assert!(a.z < b.z, "the far ball is deeper: {} {}", a.z, b.z);
        // The shadow lands within one ball radius of the far ball's centre, so the two really do
        // line up along the sun.
        let along = (near - far).dot(SUN.normalize());
        let across = ((near - far) - SUN.normalize() * along).length();
        assert!(across < 1.0, "{across}");
    }
}

#[cfg(test)]
mod spot_projection_tests {
    use super::*;

    fn spot() -> LightGpu {
        LightGpu {
            position: [2.0, 0.0, 2.0, 2.0],
            color: [1.0, 1.0, 1.0, 20.0],
            cone: [-2.0, 0.0, -1.0, 0.5f32.cos()],
            shadow: [1.0, 0.0, 1.0, 0.0],
        }
    }

    /// The projection the spot's one tile draws with.
    fn spot_shadow_matrix(light: &LightGpu) -> Mat4 {
        let (forward, tan_half) = shadow_face(light, 0);
        shadow_face_matrix(light, forward, tan_half)
    }

    fn ndc(m: &Mat4, p: Vec3) -> (f32, f32, f32) {
        let c = *m * p.extend(1.0);
        let n = c.truncate() / c.w;
        (n.x, n.y, c.w)
    }

    #[test]
    fn the_surface_the_camera_sees_lands_in_the_middle_of_the_map() {
        // The camera sees the sphere's front at (0, 0, 1). Aiming the light at that point rather
        // than at the sphere's centre is what makes a blocker in between shadow anything visible:
        // the centre is inside the geometry, and a metre further from the camera.
        let m = spot_shadow_matrix(&spot());
        let (x, y, w) = ndc(&m, Vec3::new(0.0, 0.0, 1.0));
        assert!(w > 0.0, "in front of the light, {w}");
        assert!(x.abs() < 0.01 && y.abs() < 0.01, "in the middle, {x} {y}");
    }

    #[test]
    fn the_spheres_centre_is_behind_the_surface_the_camera_sees() {
        // Why the light is aimed at (0, 0, 1) and not at the origin: the origin is further away
        // and inside the sphere, so a blocker on the way to it is never seen.
        let m = spot_shadow_matrix(&spot());
        let (.., centre) = ndc(&m, Vec3::ZERO);
        let (.., surface) = ndc(&m, Vec3::new(0.0, 0.0, 1.0));
        assert!(
            centre > surface,
            "the centre {centre} past the surface {surface}"
        );
    }

    #[test]
    fn the_map_and_the_lookup_agree_on_where_a_point_is() {
        // The render pass projects with this matrix and the lookup reads the map with
        // `x * 0.5 + 0.5` and `0.5 - y * 0.5`, so one choice of axes serves both.
        let m = spot_shadow_matrix(&spot());
        let p = Vec3::new(0.0, 0.0, 1.0);
        let (x, y, _) = ndc(&m, p);
        let u = x * 0.5 + 0.5;
        let v = 0.5 - y * 0.5;
        assert!(
            (0.0..1.0).contains(&u) && (0.0..1.0).contains(&v),
            "{u} {v}"
        );
    }

    #[test]
    fn the_blocker_is_nearer_to_the_light_than_the_surface_it_shadows() {
        let m = spot_shadow_matrix(&spot());
        let (.., near) = ndc(&m, Vec3::new(1.0, 0.0, 1.5));
        let (.., far) = ndc(&m, Vec3::new(0.0, 0.0, 1.0));
        assert!(
            near < far,
            "the blocker {near} is nearer than the ball {far}"
        );
    }
}

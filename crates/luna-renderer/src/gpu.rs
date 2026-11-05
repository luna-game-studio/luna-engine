//! GPU state of the renderer: pipelines, the global geometry pools, per-frame buffers, and the
//! render graph of one frame.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec3, Vec4};
use luna_ecs::Entity;
use luna_render_graph::{
    Access, BufferId, PassContext, PassKind, RenderGraph, TextureId, TransientPool,
};
use luna_rhi::*;
use luna_vgeo::{VgBvhNode, VgCluster, VgGroup, VgMesh};

use crate::instances::Instances;
use crate::lod::{LodProjection, frustum_planes};
use crate::{
    Camera, DirectionalLight, Material, PointLight, RenderAssets, RenderSettings, RendererConfig,
    Transform,
};

/// Linear HDR color of pixels no geometry covers.
const SKY: [f32; 3] = [0.30, 0.50, 0.85];
const MAX_GROUPS_PER_DIM: u32 = 65535;
const ALL_STAGES: ShaderStages = ShaderStages::all();
const CS: ShaderStages = ShaderStages::COMPUTE;
const VS: ShaderStages = ShaderStages::VERTEX;
const FS: ShaderStages = ShaderStages::FRAGMENT;
/// The state imported buffers rest in between frames.
const REST: ResourceState = ResourceState::ShaderRead(ALL_STAGES);
const OUTPUT_FORMAT: TextureFormat = TextureFormat::Rgba8UnormSrgb;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ViewGpu {
    clip_from_world: [f32; 16],
    world_from_clip: [f32; 16],
    prev_clip_from_world: [f32; 16],
    planes: [[f32; 4]; 5],
    eye: [f32; 4],
    viewport: [f32; 4],
    sky: [f32; 4],
    counts: [u32; 4],
    budgets: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MeshGpu {
    bounds: [f32; 4],
    node_offset: u32,
    level_count: u32,
    pad: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MaterialGpu {
    base_color: [f32; 4],
    emissive: [f32; 3],
    metallic: f32,
    roughness: f32,
    pad: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LightGpu {
    position: [f32; 4],
    color: [f32; 4],
}

/// What the cull pass counted, read back from the GPU.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuCounters {
    pub visible_clusters: u32,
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
}

/// Where a mesh sits in the global pools.
#[derive(Clone, Copy)]
struct MeshInfo {
    cluster_count: u32,
    node_count: u32,
}

/// A buffer the renderer keeps across frames.
#[derive(Clone, Copy)]
struct GpuBuffer {
    handle: BufferHandle,
    desc: BufferDesc,
}

impl GpuBuffer {
    fn new(device: &mut Device, size: u64, usage: BufferUsage) -> Result<Self> {
        let desc = BufferDesc {
            size: size.max(16),
            usage: usage | BufferUsage::COPY_DST,
        };
        Ok(GpuBuffer {
            handle: device.create_buffer(&desc)?,
            desc,
        })
    }

    /// Writes `data` from offset 0, replacing the buffer with a larger one when it does not fit.
    fn write(&mut self, device: &mut Device, data: &[u8]) -> Result<()> {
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

    fn import(&self, graph: &mut RenderGraph, name: &str) -> BufferId {
        graph.import_buffer(name, self.handle, self.desc, REST, REST)
    }
}

struct Buffers {
    view: GpuBuffer,
    clusters: GpuBuffer,
    groups: GpuBuffer,
    nodes: GpuBuffer,
    node_bounds: GpuBuffer,
    vertices: GpuBuffer,
    triangles: GpuBuffer,
    meshes: GpuBuffer,
    instances: GpuBuffer,
    lights: GpuBuffer,
    materials: GpuBuffer,
    counters: GpuBuffer,
    args: GpuBuffer,
}

type Compute = (BindGroupLayoutHandle, ComputePipelineHandle);
type Render = (BindGroupLayoutHandle, RenderPipelineHandle);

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
    hzb_from_depth: Compute,
    hzb_from_mip: Compute,
    raster: Render,
    resolve: Compute,
    lighting: Compute,
    tonemap: Render,
}

const UNIFORM: BindingKind = BindingKind::UniformBuffer {
    dynamic_offset: false,
};
const READ: BindingKind = BindingKind::StorageBuffer {
    read_only: true,
    dynamic_offset: false,
};
const WRITE: BindingKind = BindingKind::StorageBuffer {
    read_only: false,
    dynamic_offset: false,
};

const fn sampled(sample_type: SampleType) -> BindingKind {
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

fn compute(
    device: &mut Device,
    source: &str,
    entry: &str,
    kinds: &[BindingKind],
) -> Result<Compute> {
    let shader = device.create_shader(source)?;
    let bgl = layout(device, CS, kinds)?;
    let pipeline_layout = device.create_pipeline_layout(&[bgl])?;
    let pipeline = device.create_compute_pipeline(&ComputePipelineDesc {
        layout: pipeline_layout,
        compute: ShaderEntry::new(shader, entry),
    })?;
    Ok((bgl, pipeline))
}

struct RenderDesc<'s> {
    source: &'s str,
    vertex: &'s str,
    fragment: &'s str,
    stages: ShaderStages,
    kinds: &'s [BindingKind],
    target: TextureFormat,
    depth: Option<DepthState>,
}

fn render(device: &mut Device, d: RenderDesc) -> Result<Render> {
    let shader = device.create_shader(d.source)?;
    let bgl = layout(device, d.stages, d.kinds)?;
    let pipeline_layout = device.create_pipeline_layout(&[bgl])?;
    let pipeline = device.create_render_pipeline(&RenderPipelineDesc {
        layout: pipeline_layout,
        vertex: ShaderEntry::new(shader, d.vertex),
        vertex_buffers: vec![],
        fragment: Some(ShaderEntry::new(shader, d.fragment)),
        color_targets: vec![ColorTarget {
            format: d.target,
            blend: BlendMode::Replace,
        }],
        primitive: PrimitiveState::default(),
        depth: d.depth,
    })?;
    Ok((bgl, pipeline))
}

impl Pipelines {
    fn new(device: &mut Device) -> Result<Self> {
        use crate::shaders;
        let hzb = sampled(SampleType::UnfilterableFloat);
        let traverse = [UNIFORM, READ, READ, READ, READ, WRITE, WRITE, WRITE, hzb];
        let cull = [UNIFORM, READ, READ, READ, WRITE, WRITE, WRITE, hzb];
        let hzb_mip = storage_texture(TextureFormat::R32Float);
        let finalize = [UNIFORM, WRITE, WRITE];
        let instance_cull = [UNIFORM, READ, READ, WRITE, WRITE, WRITE, hzb];
        let instance = |device: &mut Device, entry| {
            compute(device, &shaders::instance_cull(), entry, &instance_cull)
        };
        Ok(Pipelines {
            instance_cull_first: instance(device, "instance_cull_first")?,
            instance_cull_second: instance(device, "instance_cull_second")?,
            instance_args: compute(device, &shaders::finalize(), "instance_args", &finalize)?,
            traverse_seeds: compute(device, &shaders::finalize(), "traverse_seeds", &finalize)?,
            traverse_candidates: compute(
                device,
                &shaders::finalize(),
                "traverse_candidates",
                &finalize,
            )?,
            traverse_next: compute(device, &shaders::finalize(), "traverse_next", &finalize)?,
            traverse_first: compute(device, &shaders::traverse(), "traverse_first", &traverse)?,
            traverse_second: compute(device, &shaders::traverse(), "traverse_second", &traverse)?,
            cull_first: compute(device, &shaders::cull(), "cull_first", &cull)?,
            cull_second: compute(device, &shaders::cull(), "cull_second", &cull)?,
            finalize_first: compute(device, &shaders::finalize(), "finalize_first", &finalize)?,
            finalize_second: compute(device, &shaders::finalize(), "finalize_second", &finalize)?,
            expand_first: compute(
                device,
                &shaders::expand(),
                "expand_first",
                &[UNIFORM, READ, READ, WRITE],
            )?,
            expand_second: compute(
                device,
                &shaders::expand(),
                "expand_second",
                &[UNIFORM, READ, READ, WRITE],
            )?,
            hzb_from_depth: compute(
                device,
                &shaders::hzb_from_depth(),
                "hzb",
                &[sampled(SampleType::Depth), hzb_mip],
            )?,
            hzb_from_mip: compute(device, &shaders::hzb_from_mip(), "hzb", &[hzb, hzb_mip])?,
            raster: render(
                device,
                RenderDesc {
                    source: &shaders::raster(),
                    vertex: "raster_vs",
                    fragment: "raster_fs",
                    stages: VS,
                    kinds: &[UNIFORM, READ, READ, READ, READ, READ, READ],
                    target: TextureFormat::R32Uint,
                    depth: Some(DepthState {
                        format: TextureFormat::Depth32Float,
                        write: true,
                        compare: CompareFn::Greater,
                    }),
                },
            )?,
            resolve: compute(
                device,
                &shaders::resolve(),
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
                ],
            )?,
            lighting: compute(
                device,
                &shaders::lighting(),
                "lighting",
                &[
                    UNIFORM,
                    sampled(SampleType::Depth),
                    sampled(SampleType::Float),
                    sampled(SampleType::Float),
                    sampled(SampleType::Float),
                    READ,
                    storage_texture(TextureFormat::Rgba16Float),
                ],
            )?,
            tonemap: render(
                device,
                RenderDesc {
                    source: &shaders::tonemap(),
                    vertex: "fullscreen",
                    fragment: "tonemap",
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
                    ],
                    target: OUTPUT_FORMAT,
                    depth: None,
                },
            )?,
        })
    }
}

/// The offscreen image every frame is tonemapped into; the window shows a copy of it.
#[derive(Clone, Copy)]
struct Output {
    texture: TextureHandle,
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

struct Surface {
    handle: SurfaceHandle,
    size: (u32, u32),
    present: Render,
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
    /// Commands the frame recorded; independent of the instance count.
    pub commands: u32,
    pub lights: u32,
}

/// Everything the renderer owns on the GPU. Dropping it releases the device and all objects.
pub(crate) struct Gpu {
    pub device: Device,
    pool: TransientPool,
    pipelines: Pipelines,
    buffers: Buffers,
    meshes: Vec<MeshInfo>,
    /// Height of the tallest BVH tree of any mesh.
    bvh_depth: u32,
    materials_uploaded: usize,
    output: Option<Output>,
    hzb: Option<Hzb>,
    surface: Option<Surface>,
    last_frame: Option<Frame>,
    instances: Instances,
    /// What the HZB was rendered with: the last frame's camera and view.
    prev_camera: Option<Entity>,
    prev_clip_from_world: Mat4,
    pub stats: FrameStats,
    max_clusters: u32,
    max_triangles: u32,
}

impl Gpu {
    pub fn new(mut device: Device, config: &RendererConfig) -> Result<Self> {
        let pipelines = Pipelines::new(&mut device)?;
        let storage = BufferUsage::STORAGE;
        let mut buffer = |size, usage| GpuBuffer::new(&mut device, size, usage);
        let buffers = Buffers {
            view: buffer(size_of::<ViewGpu>() as u64, BufferUsage::UNIFORM)?,
            clusters: buffer(0, storage)?,
            groups: buffer(0, storage)?,
            nodes: buffer(0, storage)?,
            node_bounds: buffer(0, storage)?,
            vertices: buffer(0, storage)?,
            triangles: buffer(0, storage)?,
            meshes: buffer(0, storage)?,
            instances: buffer(0, storage)?,
            lights: buffer(0, storage)?,
            materials: buffer(0, storage)?,
            counters: buffer(128, storage | BufferUsage::COPY_SRC)?,
            args: buffer(112, storage | BufferUsage::INDIRECT | BufferUsage::COPY_SRC)?,
        };
        Ok(Gpu {
            device,
            pool: TransientPool::default(),
            pipelines,
            buffers,
            meshes: vec![],
            bvh_depth: 0,
            materials_uploaded: usize::MAX,
            output: None,
            hzb: None,
            surface: None,
            last_frame: None,
            instances: Instances::default(),
            prev_camera: None,
            prev_clip_from_world: Mat4::IDENTITY,
            stats: FrameStats::default(),
            // A visible cluster index must fit in 25 bits of the visibility buffer.
            max_clusters: config.max_visible_clusters.clamp(1, 1 << 25),
            max_triangles: config.max_visible_triangles.max(1),
        })
    }

    /// Re-uploads the geometry pools when meshes were added, and the materials when they changed.
    fn sync_assets(&mut self, assets: &RenderAssets) -> Result<()> {
        if assets.meshes().len() != self.meshes.len() {
            self.upload_meshes(assets.meshes())?;
        }
        if assets.materials().len() != self.materials_uploaded {
            let default = [Material::default()];
            let materials = if assets.materials().is_empty() {
                &default[..]
            } else {
                assets.materials()
            };
            let gpu: Vec<MaterialGpu> = materials
                .iter()
                .map(|m| MaterialGpu {
                    base_color: m.base_color,
                    emissive: m.emissive,
                    metallic: m.metallic,
                    roughness: m.roughness,
                    pad: [0.0; 3],
                })
                .collect();
            let b = &mut self.buffers.materials;
            b.write(&mut self.device, bytemuck::cast_slice(&gpu))?;
            self.materials_uploaded = assets.materials().len();
            // Instances clamp their material index to the materials that exist.
            self.instances.invalidate();
        }
        Ok(())
    }

    // shortcut: every mesh is uploaded again when one is added; append to the pools instead once
    // scenes add meshes while running.
    fn upload_meshes(&mut self, meshes: &[VgMesh]) -> Result<()> {
        let (mut clusters, mut groups) = (Vec::<VgCluster>::new(), Vec::<VgGroup>::new());
        let (mut nodes, mut node_bounds) = (Vec::<VgBvhNode>::new(), Vec::<Vec4>::new());
        let (mut vertices, mut triangles) = (Vec::new(), Vec::<u8>::new());
        let mut gpu_meshes = vec![];
        self.meshes.clear();
        self.bvh_depth = 0;
        for m in meshes {
            let cluster_offset = clusters.len() as u32;
            let (group_base, vertex_base) = (groups.len() as u32, vertices.len() as u32);
            let triangle_base = triangles.len() as u32;
            clusters.extend(m.clusters.iter().map(|c| VgCluster {
                vertex_offset: c.vertex_offset + vertex_base,
                triangle_offset: c.triangle_offset + triangle_base,
                group: c.group + group_base,
                ..*c
            }));
            groups.extend(m.groups.iter().map(|g| VgGroup {
                first_cluster: g.first_cluster + cluster_offset,
                ..*g
            }));
            let node_offset = nodes.len() as u32;
            nodes.extend(m.nodes.iter().map(|n| VgBvhNode {
                child_offset: n.child_offset + node_offset,
                group: if n.child_count == 0 {
                    n.group + group_base
                } else {
                    n.group
                },
                ..*n
            }));
            let (bounds, depth) = bvh_bounds(m);
            node_bounds.extend(bounds);
            self.bvh_depth = self.bvh_depth.max(depth);
            vertices.extend_from_slice(&m.vertices);
            triangles.extend_from_slice(&m.triangles);
            triangles.resize(triangles.len().next_multiple_of(4), 0);
            self.meshes.push(MeshInfo {
                cluster_count: m.clusters.len() as u32,
                node_count: m.nodes.len() as u32,
            });
            gpu_meshes.push(MeshGpu {
                bounds: mesh_bounds(m).to_array(),
                node_offset,
                level_count: m.level_count,
                pad: [0; 2],
            });
        }
        let (d, b) = (&mut self.device, &mut self.buffers);
        b.clusters.write(d, bytemuck::cast_slice(&clusters))?;
        b.groups.write(d, bytemuck::cast_slice(&groups))?;
        b.nodes.write(d, bytemuck::cast_slice(&nodes))?;
        let node_bounds: Vec<[f32; 4]> = node_bounds.iter().map(|b| b.to_array()).collect();
        b.node_bounds.write(d, bytemuck::cast_slice(&node_bounds))?;
        b.meshes.write(d, bytemuck::cast_slice(&gpu_meshes))?;
        b.vertices.write(d, bytemuck::cast_slice(&vertices))?;
        b.triangles.write(d, &triangles)
    }

    fn ensure_output(&mut self, width: u32, height: u32) -> Result<Output> {
        if let Some(o) = self.output
            && (o.desc.width, o.desc.height) == (width, height)
        {
            return Ok(o);
        }
        if let Some(o) = self.output.take() {
            self.device.destroy(o.texture)?;
        }
        let desc = TextureDesc::d2(
            OUTPUT_FORMAT,
            width,
            height,
            TextureUsage::RENDER_TARGET | TextureUsage::SAMPLED | TextureUsage::COPY_SRC,
        );
        let output = Output {
            texture: self.device.create_texture(&desc)?,
            desc,
            written: false,
        };
        self.output = Some(output);
        Ok(output)
    }

    /// The HZB for a `width` x `height` depth buffer; a new one (holding no depth yet) on resize.
    fn ensure_hzb(&mut self, width: u32, height: u32) -> Result<Hzb> {
        let (w, h) = (width.div_ceil(2), height.div_ceil(2));
        if let Some(hzb) = self.hzb
            && (hzb.desc.width, hzb.desc.height) == (w, h)
        {
            return Ok(hzb);
        }
        if let Some(hzb) = self.hzb.take() {
            self.device.destroy(hzb.texture)?;
        }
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
            texture: self.device.create_texture(&desc)?,
            desc,
            written: false,
            valid: false,
        };
        self.hzb = Some(hzb);
        Ok(hzb)
    }

    /// The window's surface, created on first use and reconfigured when the size changes.
    fn ensure_surface(&mut self, window: &crate::RenderWindow, size: (u32, u32)) -> Result<()> {
        if self.surface.is_none() {
            let handle = self.device.create_surface(Box::new(window.0.clone()))?;
            self.surface = Some(Surface {
                handle,
                size: (0, 0),
                present: (BindGroupLayoutHandle(0), RenderPipelineHandle(0)),
            });
        }
        let surface = self.surface.as_mut().unwrap();
        if surface.size != size {
            let format = self.device.configure_surface(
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
            surface.present = render(
                &mut self.device,
                RenderDesc {
                    source: &crate::shaders::present(),
                    vertex: "fullscreen",
                    fragment: if srgb {
                        "present_srgb"
                    } else {
                        "present_linear"
                    },
                    stages: FS,
                    kinds: &[sampled(SampleType::Float)],
                    target: format,
                    depth: None,
                },
            )?;
            surface.size = size;
        }
        Ok(())
    }

    /// Gathers the scene from the World, uploads it and renders one frame.
    pub fn render(&mut self, world: &mut luna_ecs::World, config: &RendererConfig) -> Result<()> {
        let start = luna_platform::Instant::now();
        let window = match config.target {
            crate::Target::Offscreen { width, height } => Some((width.max(1), height.max(1), None)),
            crate::Target::Window => world.resource::<crate::RenderWindow>().and_then(|w| {
                let size = w.0.inner_size();
                (size.width > 0 && size.height > 0).then(|| {
                    (
                        size.width,
                        size.height,
                        Some(crate::RenderWindow(w.0.clone())),
                    )
                })
            }),
        };
        let Some((width, height, window)) = window else {
            return Ok(());
        };
        if let Some(window) = &window {
            self.ensure_surface(window, (width, height))?;
        }
        if let Some(assets) = world.resource::<RenderAssets>() {
            self.sync_assets(assets)?;
        }
        let settings = world
            .resource::<RenderSettings>()
            .copied()
            .unwrap_or_default();

        // Camera.
        let mut camera = (None, Transform::IDENTITY, Camera::default());
        let mut cameras = world.query::<(Entity, &Transform, &Camera)>();
        cameras.for_each(world, |(e, t, c)| {
            if camera.0.is_none() && c.active != 0 {
                camera = (Some(e), *t, *c);
            }
        });
        let (cam_entity, cam_t, cam) = camera;
        let eye = Vec3::from_array(cam_t.translation);
        let world_from_view =
            Mat4::from_rotation_translation(Quat::from_array(cam_t.rotation), eye);
        let near = cam.near.max(1e-4);
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(
            cam.fov_y,
            width as f32 / height as f32,
            near,
        );
        let clip_from_world = proj * world_from_view.inverse();
        let planes = frustum_planes(&clip_from_world);
        let lod = LodProjection::new(eye, cam.fov_y, height, near, settings.lod_threshold_px);
        let mut hzb = self.ensure_hzb(width, height)?;
        // A camera cut leaves nothing for the previous depth to predict.
        hzb.valid &= settings.occlusion && cam_entity == self.prev_camera;

        // Instance slots: only those that changed are written.
        let material_count = self.materials_uploaded.max(1) as u32;
        let dirty = self.instances.sync(world, material_count);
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
        let (mut node_capacity, mut cluster_capacity) = (0, 0);
        for (mesh, &n) in self.meshes.iter().zip(self.instances.per_mesh()) {
            node_capacity += n * mesh.node_count;
            cluster_capacity += n * mesh.cluster_count;
        }

        // Lights.
        let mut lights = vec![];
        world.query::<&DirectionalLight>().for_each(world, |l| {
            let d = Vec3::from_array(l.direction).normalize_or(Vec3::NEG_Z);
            lights.push(LightGpu {
                position: d.extend(0.0).to_array(),
                color: (Vec3::from_array(l.color) * l.illuminance)
                    .extend(0.0)
                    .to_array(),
            });
        });
        world
            .query::<(&Transform, &PointLight)>()
            .for_each(world, |(t, l)| {
                lights.push(LightGpu {
                    position: Vec3::from_array(t.translation).extend(1.0).to_array(),
                    color: (Vec3::from_array(l.color) * l.intensity)
                        .extend(l.range.max(1e-3))
                        .to_array(),
                });
            });

        let view = ViewGpu {
            clip_from_world: clip_from_world.to_cols_array(),
            world_from_clip: clip_from_world.inverse().to_cols_array(),
            prev_clip_from_world: if hzb.valid {
                self.prev_clip_from_world
            } else {
                clip_from_world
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
            sky: Vec3::from_array(SKY).extend(1.0).to_array(),
            counts: [
                self.instances.slot_count(),
                lights.len() as u32,
                settings.debug_view as u32,
                self.max_clusters,
            ],
            budgets: [
                self.max_triangles,
                hzb.valid as u32,
                node_capacity,
                self.meshes.len() as u32,
            ],
        };
        let (d, b) = (&mut self.device, &mut self.buffers);
        b.view.write(d, bytemuck::bytes_of(&view))?;
        b.lights.write(d, bytemuck::cast_slice(&lights))?;

        let output = self.ensure_output(width, height)?;
        let frame = Frame {
            width,
            height,
            instance_slots: self.instances.slot_count(),
            nodes: node_capacity,
            clusters: cluster_capacity,
            bvh_depth: self.bvh_depth,
            occlusion: settings.occlusion,
        };
        let target = match &self.surface {
            Some(s) if window.is_some() => {
                Some((self.device.acquire_frame(s.handle)?, s.present, s.handle))
            }
            _ => None,
        };
        let graph = self.graph(frame, output, hzb, target.map(|(f, p, _)| (f, p)));
        let result = graph
            .compile()
            .and_then(|g| g.execute(&mut self.device, &mut self.pool));
        if let Some((_, _, surface)) = target {
            self.device.present(surface)?;
        }
        let commands = result?.commands.len() as u32;
        if let Some(o) = &mut self.output {
            o.written = true;
        }
        self.hzb = Some(Hzb {
            written: true,
            valid: settings.occlusion,
            ..hzb
        });
        self.prev_camera = cam_entity;
        self.prev_clip_from_world = clip_from_world;
        self.last_frame = Some(frame);
        self.stats = FrameStats {
            frames: self.stats.frames + 1,
            frame_ms: start.elapsed().as_secs_f32() * 1000.0,
            width,
            height,
            instances: self.instances.len(),
            uploaded_instances: uploaded,
            commands,
            lights: lights.len() as u32,
        };
        Ok(())
    }

    /// The last frame's graph, compiled but not run, as `describe()` JSON.
    pub fn describe_frame(&self) -> Result<serde_json::Value> {
        let (frame, (output, hzb)) =
            self.last_frame
                .zip(self.output.zip(self.hzb))
                .ok_or(RhiError::Validation(
                    "no frame has been rendered yet".into(),
                ))?;
        Ok(self.graph(frame, output, hzb, None).compile()?.describe())
    }

    /// Reads the cull pass's counters of the last frame. Native only (blocking readback).
    pub fn counters(&mut self) -> Result<GpuCounters> {
        let bytes = self
            .device
            .read_buffer(self.buffers.counters.handle, 0, 128)?;
        let c: [u32; 32] = bytemuck::pod_read_unaligned(&bytes);
        Ok(GpuCounters {
            visible_clusters: c[0].min(self.max_clusters),
            visible_triangles: c[2],
            dropped_clusters: c[3],
            dropped_triangles: c[4],
            occluded_clusters: c[5],
            occluded_nodes: c[17],
            occluded_instances: c[20],
            tested_clusters: c[16],
            visible_instances: c[18],
        })
    }

    /// The last frame as tightly packed sRGB RGBA8 rows. Native only (blocking readback).
    pub fn read_output(&mut self) -> Result<(u32, u32, Vec<u8>)> {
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
        let pixels = bytes
            .chunks(row as usize)
            .flat_map(|r| &r[..width as usize * 4])
            .copied()
            .collect();
        Ok((width, height, pixels))
    }

    fn graph(
        &self,
        f: Frame,
        output: Output,
        hzb_state: Hzb,
        surface: Option<(SurfaceFrame, Render)>,
    ) -> RenderGraph<'static> {
        let p = self.pipelines;
        let b = &self.buffers;
        let mut g = RenderGraph::new();
        let view = b.view.import(&mut g, "view");
        let clusters = b.clusters.import(&mut g, "clusters");
        let groups = b.groups.import(&mut g, "groups");
        let vertices = b.vertices.import(&mut g, "vertices");
        let triangles = b.triangles.import(&mut g, "triangles");
        let instances = b.instances.import(&mut g, "instances");
        let nodes = b.nodes.import(&mut g, "nodes");
        let node_bounds = b.node_bounds.import(&mut g, "node_bounds");
        let meshes = b.meshes.import(&mut g, "meshes");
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
        let lights = b.lights.import(&mut g, "lights");
        let materials = b.materials.import(&mut g, "materials");
        let counters = b.counters.import(&mut g, "counters");
        let args = b.args.import(&mut g, "args");
        let visible = g.create_buffer(
            "visible_clusters",
            BufferDesc {
                size: 16 * u64::from(self.max_clusters),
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
        let mut texture = |name: &str, format, usage| {
            g.create_texture(
                name,
                TextureDesc::d2(format, f.width, f.height, usage | TextureUsage::SAMPLED),
            )
        };
        let target = TextureUsage::RENDER_TARGET;
        let storage = TextureUsage::STORAGE;
        let vis = texture("vis", TextureFormat::R32Uint, target);
        let depth = texture("depth", TextureFormat::Depth32Float, target);
        let albedo = texture("albedo_metal", TextureFormat::Rgba8Unorm, storage);
        let normal = texture("normal_rough", TextureFormat::Rgba16Float, storage);
        let emissive = texture("emissive", TextureFormat::Rgba16Float, storage);
        let hdr = texture("hdr", TextureFormat::Rgba16Float, storage);
        let out = output.import(&mut g);
        let hzb = hzb_state.import(&mut g);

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

        // Tests the clusters the traversal queued (pass 2: and those pass 1 left), dispatched
        // indirectly by the last traversal setup.
        let cull = |g: &mut RenderGraph<'static>, name: &str, pipeline: Compute| {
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
                .record(move |ctx| {
                    let ids = [view, clusters, groups, instances, work, visible, counters];
                    let mut res = buffers(ctx, &ids);
                    res.push(tex(ctx, hzb)?);
                    let group = bind(ctx, pipeline.0, &res)?;
                    let buffer = ctx.buffer(args);
                    ctx.push(Command::SetComputePipeline(pipeline.1));
                    set_group(ctx, group);
                    ctx.push(Command::DispatchIndirect { buffer, offset: 32 });
                    Ok(())
                });
        };

        let finalize = |g: &mut RenderGraph<'static>, name: &str, pipeline: Compute| {
            g.add_pass(name, PassKind::Compute)
                .buffer(view, Access::Uniform(CS))
                .buffer(counters, Access::StorageWrite(CS))
                .buffer(args, Access::StorageWrite(CS))
                .record(move |ctx| {
                    let group = bind(ctx, pipeline.0, &buffers(ctx, &[view, counters, args]))?;
                    ctx.push(Command::SetComputePipeline(pipeline.1));
                    set_group(ctx, group);
                    ctx.push(Command::Dispatch { x: 1, y: 1, z: 1 });
                    Ok(())
                });
        };

        // One indirect pass per BVH level, each after a setup pass that turns the queue counters
        // into its node range; the last setup also sizes the cluster cull.
        let traverse = |g: &mut RenderGraph<'static>, prefix: &str, start: Compute, pipeline| {
            for level in 0..=f.bvh_depth {
                let setup = if level == 0 { start } else { p.traverse_next };
                finalize(g, &format!("{prefix}_args_{level}"), setup);
                if level == f.bvh_depth {
                    break;
                }
                let pipeline: Compute = pipeline;
                g.add_pass(&format!("{prefix}_{level}"), PassKind::Compute)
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
                    .record(move |ctx| {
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
                        res.push(tex(ctx, hzb)?);
                        let group = bind(ctx, pipeline.0, &res)?;
                        let buffer = ctx.buffer(args);
                        ctx.push(Command::SetComputePipeline(pipeline.1));
                        set_group(ctx, group);
                        ctx.push(Command::DispatchIndirect { buffer, offset: 80 });
                        Ok(())
                    });
            }
        };

        // Pass 1 covers every instance slot; pass 2 the instances pass 1 left, dispatched
        // indirectly.
        let instance_cull =
            |g: &mut RenderGraph<'static>, name: &str, pipeline: Compute, second| {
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
                    .record(move |ctx| {
                        let ids = [
                            view,
                            meshes,
                            instances,
                            node_queue,
                            instance_candidates,
                            counters,
                        ];
                        let mut res = buffers(ctx, &ids);
                        res.push(tex(ctx, hzb)?);
                        let group = bind(ctx, pipeline.0, &res)?;
                        let buffer = ctx.buffer(args);
                        ctx.push(Command::SetComputePipeline(pipeline.1));
                        set_group(ctx, group);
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
                    });
            };

        let expand = |g: &mut RenderGraph<'static>, name: &str, pipeline: Compute, offset| {
            g.add_pass(name, PassKind::Compute)
                .buffer(args, Access::IndirectArgs)
                .buffer(view, Access::Uniform(CS))
                .buffer(counters, Access::StorageRead(CS))
                .buffer(visible, Access::StorageRead(CS))
                .buffer(visible_triangles, Access::StorageWrite(CS))
                .record(move |ctx| {
                    let ids = [view, counters, visible, visible_triangles];
                    let group = bind(ctx, pipeline.0, &buffers(ctx, &ids))?;
                    let buffer = ctx.buffer(args);
                    ctx.push(Command::SetComputePipeline(pipeline.1));
                    set_group(ctx, group);
                    ctx.push(Command::DispatchIndirect { buffer, offset });
                    Ok(())
                });
        };

        // Pass 2 draws on top of pass 1.
        let raster = |g: &mut RenderGraph<'static>, name: &str, offset, second: bool| {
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
                .buffer(instances, Access::StorageRead(VS))
                .color_attachment(vis, vis_load, StoreOp::Store)
                .depth_attachment(depth, depth_load, StoreOp::Store, true)
                .record(move |ctx| {
                    let ids = [
                        view,
                        visible_triangles,
                        visible,
                        clusters,
                        vertices,
                        triangles,
                        instances,
                    ];
                    let group = bind(ctx, p.raster.0, &buffers(ctx, &ids))?;
                    let buffer = ctx.buffer(args);
                    ctx.push(Command::SetRenderPipeline(p.raster.1));
                    set_group(ctx, group);
                    ctx.push(Command::DrawIndirect {
                        buffer,
                        offset,
                        count: 1,
                    });
                    Ok(())
                });
        };

        // One pass per mip: mip 0 from the depth buffer, each further mip from the one before.
        let build_hzb = |g: &mut RenderGraph<'static>, prefix: &str| {
            for mip in 0..hzb_state.desc.mip_count {
                let (w, h) = hzb_state.mip_size(mip);
                let pass = g
                    .add_pass(&format!("{prefix}_{mip}"), PassKind::Compute)
                    .subresource(hzb, TextureRange::mip(mip), Access::StorageWrite(CS));
                let pass = if mip == 0 {
                    pass.texture(depth, Access::Sampled(CS))
                } else {
                    pass.subresource(hzb, TextureRange::mip(mip - 1), Access::Sampled(CS))
                };
                pass.record(move |ctx| {
                    let (src, pipeline) = if mip == 0 {
                        (tex(ctx, depth)?, p.hzb_from_depth)
                    } else {
                        (mip_view(ctx, hzb, mip - 1)?, p.hzb_from_mip)
                    };
                    let dst = mip_view(ctx, hzb, mip)?;
                    let group = bind(ctx, pipeline.0, &[src, dst])?;
                    ctx.push(Command::SetComputePipeline(pipeline.1));
                    set_group(ctx, group);
                    ctx.push(Command::Dispatch {
                        x: w.div_ceil(8),
                        y: h.div_ceil(8),
                        z: 1,
                    });
                    Ok(())
                });
            }
        };

        instance_cull(&mut g, "instance_cull", p.instance_cull_first, false);
        traverse(&mut g, "bvh", p.traverse_seeds, p.traverse_first);
        cull(&mut g, "cluster_cull", p.cull_first);
        finalize(&mut g, "finalize_args", p.finalize_first);
        expand(&mut g, "expand", p.expand_first, 16);
        raster(&mut g, "raster", 0, false);
        if f.occlusion {
            build_hzb(&mut g, "hzb");
            finalize(&mut g, "instance_args_2", p.instance_args);
            instance_cull(&mut g, "instance_cull_2", p.instance_cull_second, true);
            traverse(&mut g, "bvh_2", p.traverse_candidates, p.traverse_second);
            cull(&mut g, "cluster_cull_2", p.cull_second);
            finalize(&mut g, "finalize_args_2", p.finalize_second);
            expand(&mut g, "expand_2", p.expand_second, 48);
            raster(&mut g, "raster_2", 64, true);
            // What the next frame's pass 1 tests against.
            build_hzb(&mut g, "next_hzb");
        }

        let (gx, gy) = (f.width.div_ceil(8), f.height.div_ceil(8));
        g.add_pass("material_resolve", PassKind::Compute)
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
            .record(move |ctx| {
                let ids = [visible, clusters, vertices, triangles, instances, materials];
                let mut res = vec![BindingResource::whole(ctx.buffer(view)), tex(ctx, vis)?];
                res.extend(buffers(ctx, &ids));
                for t in [albedo, normal, emissive] {
                    res.push(tex(ctx, t)?);
                }
                let group = bind(ctx, p.resolve.0, &res)?;
                ctx.push(Command::SetComputePipeline(p.resolve.1));
                set_group(ctx, group);
                ctx.push(Command::Dispatch { x: gx, y: gy, z: 1 });
                Ok(())
            });

        g.add_pass("lighting", PassKind::Compute)
            .buffer(view, Access::Uniform(CS))
            .texture(depth, Access::Sampled(CS))
            .texture(albedo, Access::Sampled(CS))
            .texture(normal, Access::Sampled(CS))
            .texture(emissive, Access::Sampled(CS))
            .buffer(lights, Access::StorageRead(CS))
            .texture(hdr, Access::StorageWrite(CS))
            .record(move |ctx| {
                let mut res = vec![BindingResource::whole(ctx.buffer(view))];
                for t in [depth, albedo, normal, emissive] {
                    res.push(tex(ctx, t)?);
                }
                res.push(BindingResource::whole(ctx.buffer(lights)));
                res.push(tex(ctx, hdr)?);
                let group = bind(ctx, p.lighting.0, &res)?;
                ctx.push(Command::SetComputePipeline(p.lighting.1));
                set_group(ctx, group);
                ctx.push(Command::Dispatch { x: gx, y: gy, z: 1 });
                Ok(())
            });

        g.add_pass("tonemap", PassKind::Render)
            .buffer(view, Access::Uniform(FS))
            .texture(hdr, Access::Sampled(FS))
            .texture(albedo, Access::Sampled(FS))
            .texture(normal, Access::Sampled(FS))
            .texture(vis, Access::Sampled(FS))
            .buffer(visible, Access::StorageRead(FS))
            .buffer(clusters, Access::StorageRead(FS))
            .buffer(groups, Access::StorageRead(FS))
            .color_attachment(out, LoadOp::Clear([0.0; 4]), StoreOp::Store)
            .record(move |ctx| {
                let mut res = vec![BindingResource::whole(ctx.buffer(view))];
                for t in [hdr, albedo, normal, vis] {
                    res.push(tex(ctx, t)?);
                }
                res.extend(buffers(ctx, &[visible, clusters, groups]));
                let group = bind(ctx, p.tonemap.0, &res)?;
                ctx.push(Command::SetRenderPipeline(p.tonemap.1));
                set_group(ctx, group);
                ctx.push(fullscreen());
                Ok(())
            });

        if let Some((frame, present)) = surface {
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
                .record(move |ctx| {
                    let res = [tex(ctx, out)?];
                    let group = bind(ctx, present.0, &res)?;
                    ctx.push(Command::SetRenderPipeline(present.1));
                    set_group(ctx, group);
                    ctx.push(fullscreen());
                    Ok(())
                });
        }
        g
    }
}

fn mip_view(ctx: &mut PassContext, id: TextureId, mip: u32) -> Result<BindingResource> {
    let view = ctx.texture_view(id, ViewDimension::D2, TextureRange::mip(mip))?;
    Ok(BindingResource::TextureView(view))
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

fn tex(ctx: &mut PassContext, id: luna_render_graph::TextureId) -> Result<BindingResource> {
    let view = ctx.texture_view(id, ViewDimension::D2, TextureRange::ALL)?;
    Ok(BindingResource::TextureView(view))
}

fn bind(
    ctx: &mut PassContext,
    layout: BindGroupLayoutHandle,
    resources: &[BindingResource],
) -> Result<BindGroupHandle> {
    let entries = resources
        .iter()
        .enumerate()
        .map(|(i, resource)| BindGroupEntry {
            binding: i as u32,
            resource: resource.clone(),
        })
        .collect();
    ctx.bind_group(&BindGroupDesc { layout, entries })
}

fn set_group(ctx: &mut PassContext, group: BindGroupHandle) {
    ctx.push(Command::SetBindGroup {
        index: 0,
        group,
        dynamic_offsets: vec![],
    });
}

/// A mesh-space sphere around every cluster's cull sphere.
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

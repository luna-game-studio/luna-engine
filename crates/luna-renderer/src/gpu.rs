//! GPU state of the renderer: pipelines, the global geometry pools, per-frame buffers, and the
//! render graph of one frame.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec3, Vec4};
use luna_ecs::Entity;
use luna_render_graph::{
    Access, BufferId, PassContext, PassKind, RenderGraph, TextureId, TransientPool,
};
use luna_rhi::*;
use luna_vgeo::{VgCluster, VgGroup, VgMesh};

use crate::lod::{LodProjection, frustum_planes, sphere_outside};
use crate::{
    Camera, DirectionalLight, Material, MeshInstance, PointLight, RenderAssets, RenderSettings,
    RendererConfig, Transform,
};

/// Linear HDR color of pixels no geometry covers.
const SKY: [f32; 3] = [0.30, 0.50, 0.85];
const CHUNK: u32 = 64;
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
struct InstanceGpu {
    world_from_local: [f32; 16],
    normal_from_local: [f32; 16],
    prev_world_from_local: [f32; 16],
    material: u32,
    max_scale: f32,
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
}

/// Where a mesh sits in the global pools.
#[derive(Clone, Copy)]
struct MeshInfo {
    cluster_offset: u32,
    cluster_count: u32,
    /// Mesh-space sphere enclosing every cluster of every LOD level.
    bounds: Vec4,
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
    vertices: GpuBuffer,
    triangles: GpuBuffer,
    instances: GpuBuffer,
    chunks: GpuBuffer,
    lights: GpuBuffer,
    materials: GpuBuffer,
    counters: GpuBuffer,
    args: GpuBuffer,
}

type Compute = (BindGroupLayoutHandle, ComputePipelineHandle);
type Render = (BindGroupLayoutHandle, RenderPipelineHandle);

#[derive(Clone, Copy)]
struct Pipelines {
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
        let cull = [UNIFORM, READ, READ, READ, READ, WRITE, WRITE, WRITE, hzb];
        let hzb_mip = storage_texture(TextureFormat::R32Float);
        Ok(Pipelines {
            cull_first: compute(device, &shaders::cull(), "cull_first", &cull)?,
            cull_second: compute(device, &shaders::cull(), "cull_second", &cull)?,
            finalize_first: compute(
                device,
                &shaders::finalize(),
                "finalize_first",
                &[UNIFORM, WRITE, WRITE],
            )?,
            finalize_second: compute(
                device,
                &shaders::finalize(),
                "finalize_second",
                &[UNIFORM, WRITE, WRITE],
            )?,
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
    chunks: u32,
    /// Clusters the cull pass tests: the most pass 1 can leave for pass 2.
    clusters: u32,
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
    pub visible_instances: u32,
    pub candidate_clusters: u32,
    pub lights: u32,
}

/// Everything the renderer owns on the GPU. Dropping it releases the device and all objects.
pub(crate) struct Gpu {
    pub device: Device,
    pool: TransientPool,
    pipelines: Pipelines,
    buffers: Buffers,
    meshes: Vec<MeshInfo>,
    materials_uploaded: usize,
    output: Option<Output>,
    hzb: Option<Hzb>,
    surface: Option<Surface>,
    last_frame: Option<Frame>,
    /// What the HZB was rendered with: the last frame's camera, view and instance transforms.
    prev_camera: Option<Entity>,
    prev_clip_from_world: Mat4,
    prev_world_from_local: HashMap<Entity, Mat4>,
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
            vertices: buffer(0, storage)?,
            triangles: buffer(0, storage)?,
            instances: buffer(0, storage)?,
            chunks: buffer(0, storage)?,
            lights: buffer(0, storage)?,
            materials: buffer(0, storage)?,
            counters: buffer(64, storage | BufferUsage::COPY_SRC)?,
            args: buffer(80, storage | BufferUsage::INDIRECT | BufferUsage::COPY_SRC)?,
        };
        Ok(Gpu {
            device,
            pool: TransientPool::default(),
            pipelines,
            buffers,
            meshes: vec![],
            materials_uploaded: usize::MAX,
            output: None,
            hzb: None,
            surface: None,
            last_frame: None,
            prev_camera: None,
            prev_clip_from_world: Mat4::IDENTITY,
            prev_world_from_local: HashMap::new(),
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
        }
        Ok(())
    }

    // shortcut: every mesh is uploaded again when one is added; append to the pools instead once
    // scenes add meshes while running.
    fn upload_meshes(&mut self, meshes: &[VgMesh]) -> Result<()> {
        let (mut clusters, mut groups) = (Vec::<VgCluster>::new(), Vec::<VgGroup>::new());
        let (mut vertices, mut triangles) = (Vec::new(), Vec::<u8>::new());
        self.meshes.clear();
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
            vertices.extend_from_slice(&m.vertices);
            triangles.extend_from_slice(&m.triangles);
            triangles.resize(triangles.len().next_multiple_of(4), 0);
            self.meshes.push(MeshInfo {
                cluster_offset,
                cluster_count: m.clusters.len() as u32,
                bounds: mesh_bounds(m),
            });
        }
        let (d, b) = (&mut self.device, &mut self.buffers);
        b.clusters.write(d, bytemuck::cast_slice(&clusters))?;
        b.groups.write(d, bytemuck::cast_slice(&groups))?;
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

        // Instances and their cull chunks.
        let mut entries = vec![];
        world
            .query::<(Entity, &Transform, &MeshInstance)>()
            .for_each(world, |(e, t, m)| entries.push((e, *t, *m)));
        let material_count = self.materials_uploaded.max(1) as u32;
        let (mut instances, mut chunks) = (vec![], vec![]);
        let mut candidates = 0;
        let mut world_from_locals = HashMap::with_capacity(entries.len());
        for (e, t, m) in &entries {
            let world_from_local = t.world_from_local();
            world_from_locals.insert(*e, world_from_local);
            let Some(mesh) = self.meshes.get(m.mesh as usize) else {
                continue;
            };
            let max_scale = t.max_scale();
            let center = world_from_local.transform_point3(mesh.bounds.truncate());
            if mesh.cluster_count == 0 || sphere_outside(&planes, center, mesh.bounds.w * max_scale)
            {
                continue;
            }
            let index = instances.len() as u32;
            instances.push(InstanceGpu {
                world_from_local: world_from_local.to_cols_array(),
                normal_from_local: world_from_local.inverse().transpose().to_cols_array(),
                prev_world_from_local: self
                    .prev_world_from_local
                    .get(e)
                    .unwrap_or(&world_from_local)
                    .to_cols_array(),
                material: if m.material < material_count {
                    m.material
                } else {
                    0
                },
                max_scale,
                pad: [0; 2],
            });
            for first in (0..mesh.cluster_count).step_by(CHUNK as usize) {
                let count = CHUNK.min(mesh.cluster_count - first);
                chunks.push([index, mesh.cluster_offset + first, count, 0]);
            }
            candidates += mesh.cluster_count;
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
                chunks.len() as u32,
                lights.len() as u32,
                settings.debug_view as u32,
                self.max_clusters,
            ],
            budgets: [self.max_triangles, hzb.valid as u32, 0, 0],
        };
        let (d, b) = (&mut self.device, &mut self.buffers);
        b.view.write(d, bytemuck::bytes_of(&view))?;
        b.instances.write(d, bytemuck::cast_slice(&instances))?;
        b.chunks.write(d, bytemuck::cast_slice(&chunks))?;
        b.lights.write(d, bytemuck::cast_slice(&lights))?;

        let output = self.ensure_output(width, height)?;
        let frame = Frame {
            width,
            height,
            chunks: chunks.len() as u32,
            clusters: candidates,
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
        result?;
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
        self.prev_world_from_local = world_from_locals;
        self.last_frame = Some(frame);
        self.stats = FrameStats {
            frames: self.stats.frames + 1,
            frame_ms: start.elapsed().as_secs_f32() * 1000.0,
            width,
            height,
            instances: entries.len() as u32,
            visible_instances: instances.len() as u32,
            candidate_clusters: candidates,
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
            .read_buffer(self.buffers.counters.handle, 0, 64)?;
        let c: [u32; 16] = bytemuck::pod_read_unaligned(&bytes);
        Ok(GpuCounters {
            visible_clusters: c[0].min(self.max_clusters),
            visible_triangles: c[2],
            dropped_clusters: c[3],
            dropped_triangles: c[4],
            occluded_clusters: c[6],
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
        let chunks = b.chunks.import(&mut g, "chunks");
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
        let candidates = g.create_buffer(
            "occlusion_candidates",
            BufferDesc {
                size: 8 * u64::from(f.clusters.max(1).next_power_of_two()),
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
                    size: 64,
                });
                Ok(())
            });

        // Pass 1 tests the chunks' clusters; pass 2 the candidates pass 1 found hidden in the
        // previous frame's HZB, dispatched indirectly.
        let cull = |g: &mut RenderGraph<'static>, name: &str, pipeline: Compute, second: bool| {
            let pass = g.add_pass(name, PassKind::Compute);
            let pass = if second {
                pass.buffer(args, Access::IndirectArgs)
            } else {
                pass
            };
            pass.buffer(view, Access::Uniform(CS))
                .buffer(clusters, Access::StorageRead(CS))
                .buffer(groups, Access::StorageRead(CS))
                .buffer(instances, Access::StorageRead(CS))
                .buffer(chunks, Access::StorageRead(CS))
                .buffer(visible, Access::StorageWrite(CS))
                .buffer(counters, Access::StorageWrite(CS))
                .buffer(candidates, Access::StorageWrite(CS))
                .texture(hzb, Access::Sampled(CS))
                .record(move |ctx| {
                    let ids = [
                        view, clusters, groups, instances, chunks, visible, counters, candidates,
                    ];
                    let mut res = buffers(ctx, &ids);
                    res.push(tex(ctx, hzb)?);
                    let group = bind(ctx, pipeline.0, &res)?;
                    ctx.push(Command::SetComputePipeline(pipeline.1));
                    set_group(ctx, group);
                    if second {
                        let buffer = ctx.buffer(args);
                        ctx.push(Command::DispatchIndirect { buffer, offset: 32 });
                    } else if f.chunks > 0 {
                        ctx.push(Command::Dispatch {
                            x: f.chunks.min(MAX_GROUPS_PER_DIM),
                            y: f.chunks.div_ceil(MAX_GROUPS_PER_DIM),
                            z: 1,
                        });
                    }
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

        cull(&mut g, "cluster_cull", p.cull_first, false);
        finalize(&mut g, "finalize_args", p.finalize_first);
        expand(&mut g, "expand", p.expand_first, 16);
        raster(&mut g, "raster", 0, false);
        if f.occlusion {
            build_hzb(&mut g, "hzb");
            cull(&mut g, "cluster_cull_2", p.cull_second, true);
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
        .map(|(i, &resource)| BindGroupEntry {
            binding: i as u32,
            resource,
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
    let spheres = m.clusters.iter().map(|c| Vec4::from_array(c.cull_sphere));
    let (lo, hi) = spheres
        .clone()
        .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), s| {
            (lo.min(s.truncate() - s.w), hi.max(s.truncate() + s.w))
        });
    let center = (lo + hi) * 0.5;
    let radius = spheres.fold(0.0f32, |r, s| r.max(center.distance(s.truncate()) + s.w));
    center.extend(radius)
}

//! GPU-driven deferred renderer (`luna.renderer`).
//!
//! All opaque geometry is drawn as clusters of `luna-vgeo` meshes, selected on the GPU: compute
//! passes cull instances, traverse each visible instance's BVH down to the LOD cut and cull its
//! clusters; an expand pass lists their triangles and indirect draws write a visibility buffer
//! (two passes with HZB occlusion culling in between). A compute material resolve rebuilds the
//! G-buffer from it, a compute pass lights it and a fullscreen pass tonemaps it (or shows a debug
//! view). Each frame is a render graph.
//!
//! On devices with binding arrays (`Capabilities::bindless`) every pass reads its resources by
//! slot from global binding arrays; elsewhere each pass gets its own bind group.

mod bindless;
mod caps;
mod debug_draw;
mod dynamic_meshes;
mod gpu;
mod instances;
mod lod;
mod shaders;
mod strands;
mod textures;
mod ui;

use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{Stage, World, component};
use luna_platform::log;
use luna_rhi::{BackendKind, Device};
use luna_vgeo::VgMesh;
use serde_json::{Value, json};

pub use debug_draw::{DebugBatchId, DebugCull, DebugDraw, DebugDrawVertex};
pub use dynamic_meshes::{DynamicMesh, DynamicVertex, RenderDynamicMeshes};
pub use gpu::GpuCounters;
pub use lod::LodProjection;
pub use strands::{RenderStrands, StrandDraw};
pub use textures::checker;
pub use ui::{
    PrimKind, RenderUi, UI_BATCH_TEXTURES, UI_NO_TEXTURE, UiBatch, UiBlend, UiChanges, UiClip,
    UiImage, UiPrim, UiUploadStats, UiXform, half, pack_color, prim_flags, unhalf, unpack_color,
    xform_flags,
};

/// Name of the renderer module.
pub const RENDERER: &str = "luna.renderer";

component! {
    /// Position, orientation (quaternion xyzw) and scale of an entity.
    pub struct Transform {
        pub translation: [f32; 3],
        pub rotation: [f32; 4],
        pub scale: [f32; 3],
    }
}

impl Transform {
    pub const IDENTITY: Transform = Transform {
        translation: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [1.0; 3],
    };

    pub fn from_translation(translation: [f32; 3]) -> Self {
        Transform {
            translation,
            ..Self::IDENTITY
        }
    }

    pub fn world_from_local(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(
            Vec3::from_array(self.scale),
            Quat::from_array(self.rotation),
            Vec3::from_array(self.translation),
        )
    }

    /// Largest absolute axis scale: what errors and bounding radii are scaled by.
    pub fn max_scale(&self) -> f32 {
        Vec3::from_array(self.scale).abs().max_element()
    }
}

component! {
    /// A perspective camera looking down its local -Z with vertical field of view `fov_y`
    /// (radians); views wider than 16:9 keep the horizontal field of view of 16:9 instead.
    /// Nonzero `active` marks the main camera.
    pub struct Camera {
        pub fov_y: f32,
        pub near: f32,
        pub active: u32,
    }
}

impl Default for Camera {
    fn default() -> Self {
        Camera {
            fov_y: 1.0,
            near: 0.1,
            active: 1,
        }
    }
}

component! {
    /// Draws mesh `mesh` of [`RenderAssets`] with material `material` at the entity's `Transform`.
    pub struct MeshInstance {
        pub mesh: u32,
        pub material: u32,
    }
}

component! {
    /// Light arriving from infinitely far along `direction` (the way it travels).
    pub struct DirectionalLight {
        pub direction: [f32; 3],
        pub color: [f32; 3],
        pub illuminance: f32,
    }
}

component! {
    /// Light emitted from the entity's `Transform` position, fading out at `range`.
    pub struct PointLight {
        pub color: [f32; 3],
        pub intensity: f32,
        pub range: f32,
    }
}

/// A material texture slot that holds no texture.
pub const NO_TEXTURE: u32 = u32::MAX;

/// Parameters of an opaque surface. Texture fields hold [`RenderAssets`] texture indices, sampled
/// with the mesh's texture coordinates; an index that names no texture counts as none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    pub emissive: [f32; 3],
    /// sRGB-encoded color multiplied into `base_color`.
    pub base_color_tex: u32,
    /// Tangent-space normal map.
    pub normal_tex: u32,
    /// Roughness in green and metalness in blue, multiplied into `roughness` and `metallic`.
    pub metal_rough_tex: u32,
}

impl Default for Material {
    fn default() -> Self {
        Material {
            base_color: [0.8, 0.8, 0.8, 1.0],
            metallic: 0.0,
            roughness: 0.5,
            emissive: [0.0; 3],
            base_color_tex: NO_TEXTURE,
            normal_tex: NO_TEXTURE,
            metal_rough_tex: NO_TEXTURE,
        }
    }
}

/// An RGBA8 image, rows top to bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextureData {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Meshes, materials and textures that `MeshInstance`s refer to by index. World data: it
/// survives the renderer being disabled, and the renderer uploads it again when re-enabled.
#[derive(Default)]
pub struct RenderAssets {
    meshes: Vec<VgMesh>,
    materials: Vec<Material>,
    textures: Vec<TextureData>,
}

impl RenderAssets {
    pub fn add_mesh(&mut self, mesh: VgMesh) -> u32 {
        self.meshes.push(mesh);
        self.meshes.len() as u32 - 1
    }

    pub fn add_material(&mut self, material: Material) -> u32 {
        self.materials.push(material);
        self.materials.len() as u32 - 1
    }

    /// Adds a `width` x `height` RGBA8 texture for materials; the renderer builds its mips.
    /// Panics unless `rgba` holds exactly `width * height` texels and neither size is 0.
    pub fn add_texture(&mut self, width: u32, height: u32, rgba: Vec<u8>) -> u32 {
        assert!(
            width > 0 && height > 0 && rgba.len() == 4 * width as usize * height as usize,
            "a {width} x {height} RGBA8 texture needs {} bytes, got {}",
            4 * width as usize * height as usize,
            rgba.len()
        );
        self.textures.push(TextureData {
            width,
            height,
            rgba,
        });
        self.textures.len() as u32 - 1
    }

    pub fn meshes(&self) -> &[VgMesh] {
        &self.meshes
    }

    pub fn materials(&self) -> &[Material] {
        &self.materials
    }

    pub fn material_mut(&mut self, index: u32) -> Option<&mut Material> {
        self.materials.get_mut(index as usize)
    }

    pub fn textures(&self) -> &[TextureData] {
        &self.textures
    }
}

/// What the final pass shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum DebugView {
    #[default]
    Lit = 0,
    Albedo = 1,
    Normal = 2,
    /// One color per cluster.
    Clusters = 3,
    /// One color per LOD DAG depth.
    Lod = 4,
}

impl DebugView {
    pub const ALL: [DebugView; 5] = [
        DebugView::Lit,
        DebugView::Albedo,
        DebugView::Normal,
        DebugView::Clusters,
        DebugView::Lod,
    ];

    pub fn name(self) -> &'static str {
        match self {
            DebugView::Lit => "lit",
            DebugView::Albedo => "albedo",
            DebugView::Normal => "normal",
            DebugView::Clusters => "clusters",
            DebugView::Lod => "lod",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.name() == name)
    }
}

/// Renderer settings agents and games may change while running. World data.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderSettings {
    pub debug_view: DebugView,
    /// Largest screen-space error, in pixels, a drawn cluster may have.
    pub lod_threshold_px: f32,
    /// Two-pass occlusion culling against a depth pyramid (HZB). Never changes the image.
    pub occlusion: bool,
    /// Culls clusters whose normal cone faces away from the eye and back-facing triangles.
    /// Does not change the image of closed meshes.
    pub backface_culling: bool,
}

impl Default for RenderSettings {
    fn default() -> Self {
        RenderSettings {
            debug_view: DebugView::Lit,
            lod_threshold_px: 1.0,
            occlusion: true,
            backface_culling: true,
        }
    }
}

/// Where frames go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// An offscreen image only (headless runs, tests, screenshots).
    Offscreen { width: u32, height: u32 },
    /// The window in the [`RenderWindow`] resource; frames are skipped while it is missing.
    Window,
}

/// Which graphics backend the renderer's device uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// Native: Vulkan when built with the `vulkan` feature and a device exists, else wgpu; web:
    /// WebGPU. Without any GPU the null backend, which records and validates but draws nothing.
    Auto,
    /// wgpu: the browser's WebGPU on wasm32, wgpu on Vulkan natively.
    WebGpu,
    /// As `WebGpu`, plus binding arrays where the native adapter has them (the bindless path).
    WebGpuExtended,
    /// The native Vulkan backend; wgpu when built without the `vulkan` feature.
    Vulkan,
    /// No GPU: frames are recorded and validated, nothing is drawn.
    Null,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RendererConfig {
    pub target: Target,
    pub backend: Backend,
    /// Visible clusters per frame; more are dropped and counted in `render.stats`.
    pub max_visible_clusters: u32,
    /// Visible triangles per frame; more are dropped and counted in `render.stats`.
    pub max_visible_triangles: u32,
    /// Use the bindless path when the device has binding arrays; false keeps per-pass bind
    /// groups everywhere.
    pub bindless: bool,
}

impl Default for RendererConfig {
    fn default() -> Self {
        RendererConfig {
            target: Target::Window,
            backend: Backend::Auto,
            max_visible_clusters: 1 << 20,
            max_visible_triangles: 1 << 24,
            bindless: true,
        }
    }
}

/// The window the renderer presents to with `Target::Window`. The platform runner inserts it.
pub struct RenderWindow(pub Arc<luna_platform::Window>);

/// One rendered frame as sRGB RGBA8, rows top to bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        self.rgba[i..i + 4].try_into().unwrap()
    }

    /// The part of the image inside x, y, width, height (clamped to the image).
    pub fn crop(&self, x: u32, y: u32, width: u32, height: u32) -> Image {
        let (x, y) = (x.min(self.width), y.min(self.height));
        let (width, height) = (width.min(self.width - x), height.min(self.height - y));
        let rgba = (y..y + height)
            .flat_map(|row| {
                let start = ((row * self.width + x) * 4) as usize;
                &self.rgba[start..start + (width * 4) as usize]
            })
            .copied()
            .collect();
        Image {
            width,
            height,
            rgba,
        }
    }

    /// Writes the image as an sRGB PNG file.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn write_png(&self, path: &std::path::Path) -> Result<(), String> {
        let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer
            .write_image_data(&self.rgba)
            .map_err(|e| e.to_string())
    }

    #[cfg(target_arch = "wasm32")]
    pub fn write_png(&self, _: &std::path::Path) -> Result<(), String> {
        Err("PNG files are written natively only".into())
    }
}

fn vulkan_device() -> Result<Device, String> {
    #[cfg(all(feature = "vulkan", not(target_arch = "wasm32")))]
    return Device::vulkan().map_err(|e| e.to_string());
    #[allow(unreachable_code)]
    Err("built without the `vulkan` feature".into())
}

async fn create_device(backend: Backend) -> Result<Device, String> {
    let webgpu = async || Device::webgpu().await.map_err(|e| e.to_string());
    match backend {
        Backend::Null => Ok(Device::null()),
        Backend::WebGpu => webgpu().await,
        Backend::WebGpuExtended => Device::webgpu_native_extended()
            .await
            .map_err(|e| e.to_string()),
        Backend::Vulkan if cfg!(feature = "vulkan") => vulkan_device(),
        Backend::Vulkan => webgpu().await,
        Backend::Auto => {
            if let Ok(device) = vulkan_device() {
                return Ok(device);
            }
            match webgpu().await {
                Ok(device) => Ok(device),
                Err(e) => {
                    log::warn!("renderer falls back to the null backend: {e}");
                    Ok(Device::null())
                }
            }
        }
    }
}

/// How long the renderer waits for an asynchronously created device (the browser's WebGPU
/// adapter request can stay pending forever) before it reports an error.
#[cfg(any(test, target_arch = "wasm32"))]
const DEVICE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// A device being created asynchronously; the browser cannot block on it.
#[cfg(any(test, target_arch = "wasm32"))]
struct PendingDevice {
    slot: Arc<std::sync::Mutex<Option<Result<Device, String>>>>,
    started: luna_platform::Instant,
}

#[cfg(any(test, target_arch = "wasm32"))]
impl PendingDevice {
    fn new(started: luna_platform::Instant) -> Self {
        PendingDevice {
            slot: Arc::default(),
            started,
        }
    }

    /// The device or the error creating it once there is one; an error once `DEVICE_TIMEOUT`
    /// passed without either. A device arriving after that is still taken.
    fn poll(&self, now: luna_platform::Instant) -> Option<Result<Device, String>> {
        if let Some(ready) = self.slot.lock().unwrap().take() {
            return Some(ready);
        }
        (now.duration_since(self.started) >= DEVICE_TIMEOUT).then(|| {
            Err(format!(
                "no GPU device after {} s: the adapter request never finished (WebGPU missing, \
                 blocked or without a usable adapter); frames are skipped",
                DEVICE_TIMEOUT.as_secs()
            ))
        })
    }
}

/// The renderer's GPU state, a World resource while `luna.renderer` is enabled. It owns the
/// `luna_rhi::Device`; disabling the module drops it and every GPU object with it.
pub struct Renderer {
    config: RendererConfig,
    gpu: Option<gpu::Gpu>,
    /// The last frame's error, kept so it is logged once and reported by `render.stats`.
    error: Option<String>,
    /// The device being created asynchronously (the browser cannot block on it).
    #[cfg(target_arch = "wasm32")]
    pending: PendingDevice,
}

impl Renderer {
    #[cfg(not(target_arch = "wasm32"))]
    fn new(config: RendererConfig) -> Result<Self, String> {
        let device = pollster::block_on(create_device(config.backend))?;
        let gpu = gpu::Gpu::new(device, &config).map_err(|e| e.to_string())?;
        Ok(Renderer {
            config,
            gpu: Some(gpu),
            error: None,
        })
    }

    #[cfg(target_arch = "wasm32")]
    fn new(config: RendererConfig) -> Result<Self, String> {
        let pending = PendingDevice::new(luna_platform::Instant::now());
        let slot = pending.slot.clone();
        wasm_bindgen_futures::spawn_local(async move {
            *slot.lock().unwrap() = Some(create_device(config.backend).await);
        });
        Ok(Renderer {
            config,
            gpu: None,
            error: None,
            pending,
        })
    }

    pub fn config(&self) -> &RendererConfig {
        &self.config
    }

    /// The device, once it exists (on the web it is created asynchronously).
    pub fn device(&mut self) -> Option<&mut Device> {
        self.gpu.as_mut().map(|g| &mut g.device)
    }

    pub fn backend(&self) -> Option<BackendKind> {
        self.gpu.as_ref().map(|g| g.device.capabilities().backend)
    }

    fn frame(&mut self, world: &mut World) {
        #[cfg(target_arch = "wasm32")]
        if self.gpu.is_none() {
            match self.pending.poll(luna_platform::Instant::now()) {
                Some(Ok(device)) => match gpu::Gpu::new(device, &self.config) {
                    Ok(gpu) => self.gpu = Some(gpu),
                    Err(e) => self.report(Err(e.to_string())),
                },
                Some(Err(e)) => self.report(Err(e)),
                None => {}
            }
        }
        let Some(gpu) = &mut self.gpu else { return };
        let result = gpu.render(world, &self.config).map_err(|e| e.to_string());
        self.report(result);
    }

    fn report(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => self.error = None,
            Err(e) => {
                if self.error.as_ref() != Some(&e) {
                    log::error!("renderer: {e}");
                }
                self.error = Some(e);
            }
        }
    }

    /// The cull pass's counts of the last frame. Native only (blocking readback).
    pub fn counters(&mut self) -> Result<GpuCounters, String> {
        let gpu = self.gpu.as_mut().ok_or("the device is not ready yet")?;
        gpu.counters().map_err(|e| e.to_string())
    }

    /// Reads the last frame back. Native only (blocking readback).
    pub fn read_frame(&mut self) -> Result<Image, String> {
        let gpu = self.gpu.as_mut().ok_or("the device is not ready yet")?;
        let (width, height, rgba) = gpu.read_output().map_err(|e| e.to_string())?;
        Ok(Image {
            width,
            height,
            rgba,
        })
    }

    /// The commands the last frame recorded.
    pub fn last_commands(&self) -> &[luna_rhi::Command] {
        self.gpu.as_ref().map_or(&[], |g| &g.last_commands[..])
    }

    /// The last frame's render graph as `describe()` JSON: passes, resources, barriers.
    pub fn describe_frame(&self) -> Result<Value, String> {
        let gpu = self.gpu.as_ref().ok_or("the device is not ready yet")?;
        gpu.describe_frame().map_err(|e| e.to_string())
    }

    /// Backend, frame time and the last frame's instance, cluster and triangle counts.
    pub fn stats(&mut self) -> Value {
        let error = self.error.clone();
        let Some(gpu) = &mut self.gpu else {
            return json!({ "backend": null, "frames": 0, "error": error });
        };
        let caps = gpu.device.capabilities();
        let (backend, adapter) = (format!("{:?}", caps.backend), caps.adapter_name.clone());
        let s = gpu.stats;
        // The null backend runs no shaders, so its counters say nothing about visibility.
        let counters = (caps.backend != luna_rhi::BackendKind::Null)
            .then(|| gpu.counters().ok())
            .flatten();
        let count = |f: fn(&GpuCounters) -> u32| counters.as_ref().map(f);
        json!({
            "backend": backend,
            "adapter": adapter,
            "bindless": gpu.bindless(),
            "frames": s.frames,
            "frame_ms": s.frame_ms,
            "width": s.width,
            "height": s.height,
            "instances": s.instances,
            "uploaded_instances": s.uploaded_instances,
            "scanned_instances": s.scanned_instances,
            "commands": s.commands,
            "visible_instances": count(|c| c.visible_instances),
            "visible_clusters": count(|c| c.visible_clusters),
            "visible_triangles": count(|c| c.visible_triangles),
            "dropped_clusters": count(|c| c.dropped_clusters),
            "dropped_triangles": count(|c| c.dropped_triangles),
            "tested_clusters": count(|c| c.tested_clusters),
            "occluded_clusters": count(|c| c.occluded_clusters),
            "occluded_nodes": count(|c| c.occluded_nodes),
            "occluded_instances": count(|c| c.occluded_instances),
            "backfacing_clusters": count(|c| c.backfacing_clusters),
            "lights": s.lights,
            "debug_lines": s.debug_lines,
            "debug_triangles": s.debug_triangles,
            "debug_texts": s.debug_texts,
            "debug_batches": s.debug_batches,
            "debug_batch_draws": s.debug_batch_draws,
            "strand_draws": s.strand_draws,
            "strand_segments": s.strand_segments,
            "dynamic_meshes": s.dynamic_meshes,
            "dynamic_triangles": s.dynamic_triangles,
            "debug_uploaded_batch_bytes": s.debug_uploaded_batch_bytes,
            "error": error,
        })
    }
}

fn render_system(world: &mut World) {
    let Some(mut renderer) = world.remove_resource::<Renderer>() else {
        return;
    };
    renderer.frame(world);
    world.insert_resource(renderer);
    // Immediate debug geometry lasts one frame, drawn or not.
    if let Some(debug) = world.resource_mut::<DebugDraw>() {
        debug.clear();
    }
}

/// The `luna.renderer` static module.
pub struct RendererModule {
    config: RendererConfig,
}

impl RendererModule {
    pub fn new(config: RendererConfig) -> Self {
        RendererModule { config }
    }
}

impl Module for RendererModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(RENDERER, env!("CARGO_PKG_VERSION"), &[])
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let world = ctx.world();
        world.register::<Transform>();
        world.register::<Camera>();
        world.register::<MeshInstance>();
        world.register::<DirectionalLight>();
        world.register::<PointLight>();
        if world.resource::<RenderAssets>().is_none() {
            world.insert_resource(RenderAssets::default());
        }
        if world.resource::<RenderSettings>().is_none() {
            world.insert_resource(RenderSettings::default());
        }
        if world.resource::<DebugDraw>().is_none() {
            world.insert_resource(DebugDraw::default());
        }
        if world.resource::<RenderStrands>().is_none() {
            world.insert_resource(RenderStrands::default());
        }
        if world.resource::<RenderDynamicMeshes>().is_none() {
            world.insert_resource(RenderDynamicMeshes::default());
        }
        let renderer = Renderer::new(self.config).map_err(ModuleError::Failed)?;
        world.insert_resource(renderer);
        ctx.add_system(Stage::Render, "luna.renderer.render", render_system);
        caps::register(ctx)
    }

    fn unload(&mut self, world: &mut World) {
        world.remove_resource::<Renderer>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_device_that_never_arrives_is_an_error_after_the_timeout_and_still_taken_later() {
        let start = luna_platform::Instant::now();
        let pending = PendingDevice::new(start);
        assert!(pending.poll(start + Duration::from_secs(9)).is_none());
        let error = pending.poll(start + DEVICE_TIMEOUT).unwrap().err().unwrap();
        assert!(error.contains("no GPU device after 10 s"), "{error}");
        *pending.slot.lock().unwrap() = Some(Ok(Device::null()));
        let late = pending.poll(start + Duration::from_secs(30));
        assert!(matches!(late, Some(Ok(_))));
    }
}

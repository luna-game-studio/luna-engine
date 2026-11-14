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

// Without `module`, code only the module runs is unused.
#![cfg_attr(not(feature = "module"), allow(dead_code, unused_imports))]
// `render.stats` builds one large `json!` object.
#![recursion_limit = "512"]

mod assets;
mod bindless;
mod caps;
mod debug_draw;
mod decals;
mod dynamic_meshes;
mod gpu;
mod import;
mod instances;
mod lod;
mod post_fx;
mod probes;
mod procedural;
mod shaders;
mod slots;
mod strands;
mod textures;
mod ui;
mod views;

use std::sync::{Arc, Mutex};

use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{Entity, Registry, Stage, component};
use luna_platform::log;
use luna_rhi::{BackendKind, Device};
use luna_vgeo::VgMesh;
use serde_json::{Value, json};

pub use debug_draw::{
    BATCH_DRAWS_BLOB, BATCH_INDICES_BLOB, BATCH_VERTICES_BLOB, DebugBatch, DebugCull, DebugDraw,
    DebugDrawVertex, LINES_BLOB, LineSet, TEXT_BLOB, TRIANGLES_BLOB, spawn_debug_batch,
};
pub use dynamic_meshes::{
    DYNAMIC_INDICES_BLOB, DYNAMIC_VERTICES_BLOB, DynamicMesh, DynamicVertex, set_dynamic_mesh,
};
pub use gpu::GpuCounters;
pub use import::{
    IMAGE_IMPORTER, IMAGE_IMPORTER_VERSION, ImageImport, LVGM_IMPORTER, LVGM_IMPORTER_VERSION,
    MESH_IMPORTER, MESH_IMPORTER_VERSION, MeshImport, RENDER_IMPORT, RenderImportModule,
};
pub use lod::{LodProjection, camera_ray};
pub use post_fx::{
    AmbientOcclusionSettings, AntialiasingSettings, BloomSettings, CameraArtifactsSettings,
    ColorGradingSettings, DepthOfFieldSettings, ExposureSettings, MotionBlurSettings, PostFx,
    PostFxVolume, ReflectionSettings, ToneMappingSettings, adapt_exposure, post_fx_at,
    post_fx_defaults, target_exposure,
};
pub use procedural::{
    CheckerTexture, MadeMesh, MadeTexture, PROCEDURAL, SphereMesh, procedural_api,
};
pub use slots::{
    BINDINGS_BLOB, Binding, DATA_BLOB, ERROR_BLOB, FRAME_TARGET, FrameTarget, GpuBuffer,
    GpuReadback, GpuTexture, READBACK_BLOB, RenderPass, Slot, WGSL_BLOB, set_pass_bindings,
    spawn_shader,
};
pub use strands::StrandSet;
pub use textures::checker;
pub use ui::{
    PrimKind, UI_BATCH_TEXTURES, UI_BATCHES_BLOB, UI_CHANGES_BLOB, UI_CLIPS_BLOB, UI_LAYER_TEXTURE,
    UI_LIST_BLOBS, UI_LIST_LINEAR, UI_NO_TEXTURE, UI_ORDER_BLOB, UI_PRIMS_BLOB, UI_WGSL_BLOB,
    UI_WRITTEN_BLOB, UI_XFORMS_BLOB, UiBatch, UiBlend, UiClip, UiDrawData, UiDrawList,
    UiDrawTarget, UiDrawTexture, UiPrim, UiRange, UiXform, half, pack_color, prim_flags, ui_buffer,
    unhalf, unpack_color, xform_flags,
};

/// Name of the renderer module.
pub const RENDERER: &str = "luna.renderer";

component! {
    /// A perspective camera looking down its local -Z with vertical field of view `fov_y`
    /// (radians); views wider than 16:9 keep the horizontal field of view of 16:9 instead.
    /// Nonzero `active` marks a camera that renders: without `target` it is the main camera
    /// (the first such one), drawn to the frame output; with `target`, a `GpuTexture` entity of
    /// format `RGBA8` and usage `RENDER_TARGET`, it renders a view of its own into that texture
    /// every frame, sized to it.
    pub struct Camera {
        #[unit(rad)]
        pub fov_y: f32,
        #[unit(m)]
        pub near: f32,
        pub active: u32,
        pub target: Option<Entity>,
    }
}

impl Default for Camera {
    fn default() -> Self {
        Camera {
            fov_y: 1.0,
            near: 0.1,
            active: 1,
            target: None,
        }
    }
}

component! {
    /// Draws mesh entity `mesh` with material entity `material` (none: the default material) at
    /// the entity's `luna-scene` pose (`RenderTransform`, else `GlobalTransform`) while it is
    /// visible. Cluster slot `s` of the mesh draws slot `s` of the material (see [`Material`]).
    pub struct MeshInstance {
        pub mesh: Option<Entity>,
        pub material: Option<Entity>,
    }
}

component! {
    /// Light arriving from infinitely far, travelling down the entity's own -Z: the entity's
    /// rotation aims it, and an entity with no pose shines down the world's -Z. `color` times
    /// `illuminance` is what the light delivers to a surface facing it, per unit of area: a white
    /// diffuse surface facing it reflects `illuminance` over pi. A glTF light's lux are taken as
    /// `illuminance` unchanged.
    ///
    /// The shadow it casts is its own: `cast_shadows` turns it on, `shadow_strength` is how dark
    /// it is (1 takes all of this light away, 0 casts none) and `shadow_bias` is depth added, in
    /// meters, to the offset that keeps a surface out of its own shadow, which already follows
    /// the map's texel and the surface's slope. The shadow reaches `shadow_distance` meters from
    /// the eye, fades out over the last `shadow_fade` of that distance, and each cascade fades
    /// into the next over the last `shadow_blend` of its own range.
    pub struct DirectionalLight {
        #[color(linear)]
        pub color: [f32; 3],
        pub illuminance: f32,
        pub cast_shadows: bool,
        pub shadow_strength: f32,
        #[unit(m)]
        pub shadow_bias: f32,
        #[unit(m)]
        pub shadow_distance: f32,
        pub shadow_fade: f32,
        pub shadow_blend: f32,
    }
}

impl Default for DirectionalLight {
    fn default() -> Self {
        DirectionalLight {
            color: [1.0; 3],
            illuminance: 1.0,
            cast_shadows: true,
            shadow_strength: 1.0,
            // The offsets that keep a surface out of its own shadow come from the map's texel, so
            // nothing is added to them: a constant here hides the shadow of anything thinner than it.
            shadow_bias: 0.0,
            shadow_distance: 40.0,
            shadow_fade: 0.1,
            shadow_blend: 0.1,
        }
    }
}

component! {
    /// Light emitted from the entity's `GlobalTransform` position, fading out at `range`.
    /// `color` times `intensity` is what the lamp delivers to a surface facing it one meter away;
    /// at distance `d` it is `intensity` over `d` squared, inside a window
    /// `(1 - (d / range)^4)^2` that takes it to exactly zero at `range`. A glTF light's candela
    /// are taken as `intensity` unchanged.
    ///
    /// `cast_shadows`, `shadow_strength` and `shadow_bias` are a [`DirectionalLight`]'s, for the
    /// shadow this light casts every way around it.
    pub struct PointLight {
        #[color(linear)]
        pub color: [f32; 3],
        pub intensity: f32,
        #[unit(m)]
        pub range: f32,
        pub cast_shadows: bool,
        pub shadow_strength: f32,
        #[unit(m)]
        pub shadow_bias: f32,
    }
}

impl Default for PointLight {
    fn default() -> Self {
        PointLight {
            color: [1.0; 3],
            intensity: 1.0,
            range: 10.0,
            cast_shadows: true,
            shadow_strength: 1.0,
            shadow_bias: 0.0,
        }
    }
}

component! {
    /// The same lamp as a [`PointLight`], but shining only inside a cone down the entity's own
    /// -Z, so the entity's rotation turns the cone. `outer_angle` is the half-angle of the cone in
    /// radians, at most a quarter turn, and `inner_angle` the half-angle inside which the light is
    /// whole: between the two it falls off, so an `inner_angle` of 0 falls off across the whole
    /// cone. `intensity` and `range` are a [`PointLight`]'s, inside the cone.
    ///
    /// `cast_shadows`, `shadow_strength` and `shadow_bias` are a [`DirectionalLight`]'s, for the
    /// shadow this light casts.
    pub struct SpotLight {
        #[color(linear)]
        pub color: [f32; 3],
        pub intensity: f32,
        #[unit(m)]
        pub range: f32,
        pub inner_angle: f32,
        pub outer_angle: f32,
        pub cast_shadows: bool,
        pub shadow_strength: f32,
        #[unit(m)]
        pub shadow_bias: f32,
    }
}

impl Default for SpotLight {
    fn default() -> Self {
        SpotLight {
            color: [1.0; 3],
            intensity: 1.0,
            range: 10.0,
            inner_angle: 0.0,
            outer_angle: std::f32::consts::FRAC_PI_4,
            cast_shadows: true,
            shadow_strength: 1.0,
            shadow_bias: 0.0,
        }
    }
}

/// Blob of a [`Mesh`] entity: the mesh as LVGM bytes (`luna_vgeo::VgMesh::to_bytes`).
pub const MESH_BLOB: &str = "luna-renderer::mesh";
/// Blob of a [`Texture`] entity: its RGBA8 texels, rows top to bottom.
pub const PIXELS_BLOB: &str = "luna-renderer::pixels";

/// Every blob name the renderer owns.
const BLOBS: [&str; 22] = [
    LINES_BLOB,
    TRIANGLES_BLOB,
    TEXT_BLOB,
    BATCH_DRAWS_BLOB,
    BATCH_VERTICES_BLOB,
    BATCH_INDICES_BLOB,
    DYNAMIC_VERTICES_BLOB,
    DYNAMIC_INDICES_BLOB,
    MESH_BLOB,
    PIXELS_BLOB,
    DATA_BLOB,
    WGSL_BLOB,
    BINDINGS_BLOB,
    READBACK_BLOB,
    ERROR_BLOB,
    UI_PRIMS_BLOB,
    UI_ORDER_BLOB,
    UI_XFORMS_BLOB,
    UI_CLIPS_BLOB,
    UI_BATCHES_BLOB,
    UI_CHANGES_BLOB,
    UI_WRITTEN_BLOB,
];

component! {
    /// A mesh asset; its geometry is the entity's [`MESH_BLOB`]. Despawning the entity frees the
    /// mesh on the GPU; instances of it are then not drawn.
    pub struct Mesh {}
}

component! {
    /// Parameters of a surface. `blend` says how it covers what is behind it and `shading` how
    /// light reaches it; neither is inferred from an alpha. A blended or additive surface casts
    /// no shadow; a cutout casts the shadow of what is drawn of it, its cut-out parts letting the
    /// light through. Texture fields name [`Texture`]
    /// entities, or [`GpuTexture`] render targets with `SAMPLED` usage (what offscreen UI roots
    /// draw into, sampled as drawn this frame), sampled with the mesh's texture coordinates;
    /// none, or an entity that is no texture, counts as none.
    /// Every cluster slot of a mesh drawn with it draws this material; [`MaterialSlots`] gives
    /// each slot its own. A [`DynamicMesh`] takes `blend` and `shading` as a cluster mesh does,
    /// without the images, so a cutout one is kept or dropped whole; a [`StrandSet`] has no
    /// material and blends nothing.
    /// `base_color_tex` holds sRGB-encoded color multiplied into `base_color`, `normal_tex` a
    /// tangent-space normal map, `metal_rough_tex` roughness in green and metalness in blue,
    /// multiplied into `roughness` and `metallic`.
    pub struct Material {
        #[color(linear)]
        pub base_color: [f32; 4],
        pub metallic: f32,
        pub roughness: f32,
        #[color(linear)]
        pub emissive: [f32; 3],
        pub base_color_tex: Option<Entity>,
        pub normal_tex: Option<Entity>,
        pub metal_rough_tex: Option<Entity>,
        // Light baked into an image at the surface's own texture coordinates, added to what the
        // surface gives off: the bake already accounts for what reached it, so occlusion must not
        // take it away again.
        pub lightmap_tex: Option<Entity>,
        // An image multiplied into `emissive`, so what a surface gives off can vary across it.
        pub emissive_tex: Option<Entity>,
        // How the surface covers what is behind it, its alpha being `base_color`'s times its
        // image's: opaque ignores the alpha; a cutout draws a fragment whole or not at all, by
        // `alpha_cutoff`; blend lays the surface over what is behind by the alpha; add adds its
        // light, times the alpha, to what is behind and never darkens it.
        #[values(opaque = 0, cutout = 1, blend = 2, add = 3)]
        pub blend: u32,
        // A cutout's threshold: a fragment whose alpha is below it is not drawn, so 0 draws every
        // fragment. Read for a cutout only.
        pub alpha_cutoff: f32,
        // How light reaches the surface: lit by every light and the sky; unlit, showing its base
        // colour and emission whatever lights it; or lit and transmitting, where every light also
        // reaches the eye from the far side, as through a leaf or a lampshade.
        #[values(lit = 0, unlit = 1, transmitting = 2)]
        pub shading: u32,
        // How far a see-through surface bends the opaque scene behind it: its index of refraction
        // minus one. The scene is read shifted by the surface's facing as the eye sees it times
        // this, in fractions of the frame's size. 0 shows the scene straight through. Read for a
        // blended surface only.
        pub distortion: f32,
    }
}

impl Default for Material {
    fn default() -> Self {
        Material {
            base_color: [0.8, 0.8, 0.8, 1.0],
            metallic: 0.0,
            roughness: 0.5,
            emissive: [0.0; 3],
            base_color_tex: None,
            normal_tex: None,
            metal_rough_tex: None,
            lightmap_tex: None,
            emissive_tex: None,
            blend: Material::OPAQUE,
            alpha_cutoff: 0.0,
            shading: Material::LIT,
            distortion: 0.0,
        }
    }
}

impl Material {
    /// `blend`: drawn whole, its alpha ignored.
    pub const OPAQUE: u32 = 0;
    /// `blend`: a fragment is drawn whole or not at all, by `alpha_cutoff`.
    pub const CUTOUT: u32 = 1;
    /// `blend`: laid over what is behind by its alpha.
    pub const BLEND: u32 = 2;
    /// `blend`: its light, times its alpha, added to what is behind.
    pub const ADD: u32 = 3;
    /// `shading`: lit by every light and the sky.
    pub const LIT: u32 = 0;
    /// `shading`: its base colour and emission, whatever lights it.
    pub const UNLIT: u32 = 1;
    /// `shading`: lit, and every light also reaches the eye from its far side.
    pub const TRANSMITTING: u32 = 2;
}

/// How many cluster slots a [`MaterialSlots`] list names.
pub const MAX_MATERIAL_SLOTS: usize = 16;

component! {
    /// A box in the world that paints a material onto the opaque surfaces inside it, like a poster
    /// stamped onto what it covers. Its [`Transform`] places it: the translation is the box's
    /// centre and the scale its half extents, and it projects along its own +Z, the material's
    /// images laid over the box's XY (u along +X, v along -Y).
    ///
    /// `material` is a [`Material`] entity (none: the default material), sampled as a surface
    /// samples it: its base colour's alpha times its image's is how much of the surface becomes
    /// the decal. `channels` names what the decal writes: the albedo, the normal (the material's
    /// normal image around the box's +Z), the roughness and metalness, and the emission, which is
    /// added to what the surface gives off. Overlapping decals land in `order`, lower first, and
    /// by entity at the same order. `fade` is the share of the box's depth over which it fades out
    /// towards each end (0 cuts at the ends). `normal_threshold` is how far a surface may face away
    /// from the box's axis and still take the decal (0 keeps it to surfaces that face it, and past
    /// 1 it is paint through anything inside the box). An unlit surface, a dynamic mesh and an
    /// instance with [`NoDecals`] take none.
    pub struct Decal {
        pub material: Option<Entity>,
        #[flags(albedo = 1, normal = 2, roughness_metalness = 4, emission = 8)]
        pub channels: u32,
        pub order: i32,
        pub fade: f32,
        pub normal_threshold: f32,
    }
}

impl Default for Decal {
    fn default() -> Self {
        Decal {
            material: None,
            channels: Decal::ALBEDO | Decal::ROUGHNESS_METALNESS | Decal::EMISSION,
            order: 0,
            fade: 0.0,
            normal_threshold: 0.0,
        }
    }
}

impl Decal {
    /// `channels`: the base colour becomes the surface's albedo.
    pub const ALBEDO: u32 = 1;
    /// `channels`: the material's normal image, around the box's +Z, becomes the surface's normal.
    pub const NORMAL: u32 = 2;
    /// `channels`: the material's roughness and metalness become the surface's.
    pub const ROUGHNESS_METALNESS: u32 = 4;
    /// `channels`: the material's emission is added to what the surface gives off.
    pub const EMISSION: u32 = 8;
}

component! {
    /// Marks a [`MeshInstance`] that no [`Decal`] paints.
    pub struct NoDecals {}
}

component! {
    /// A volume in the world that captures what its surroundings look like from its centre, so
    /// the surfaces inside it take their ambient light and reflections from it instead of from the
    /// sky. Its [`Transform`] places it: with `shape` [`Probe::SPHERE`] the translation is the
    /// centre and the largest scale component the radius; with [`Probe::BOX`] the scale is the
    /// box's half extents, turned with the entity.
    ///
    /// The renderer draws the scene into the probe's six faces from its centre, one face a frame,
    /// when `update` asks: [`Probe::WHEN_MOVED`] when it is placed and whenever its centre moves,
    /// [`Probe::ONCE`] when it is placed, [`Probe::EVERY_FRAME`] over and over. `intensity` scales
    /// what it captured. Until its first capture lands, and while every capture slot is taken by
    /// other probes, it shows `color` instead: rgb a radiance the same in every direction, a how
    /// much of it covers the sky (0, the default, leaves the sky). `blend` is how much of the
    /// volume fades into a neighbour -- at 0 the probe holds its value up to its edge, and past 0
    /// the outer `blend` mixes it with whatever else reaches the point, so a chain of probes has no
    /// seam between them.
    pub struct Probe {
        pub color: [f32; 4],
        pub blend: f32,
        pub intensity: f32,
        pub shape: u32,
        pub update: u32,
    }
}

impl Default for Probe {
    fn default() -> Self {
        Probe {
            color: [0.0; 4],
            blend: 0.2,
            intensity: 1.0,
            shape: Probe::SPHERE,
            update: Probe::WHEN_MOVED,
        }
    }
}

impl Probe {
    /// `shape`: a sphere around the centre.
    pub const SPHERE: u32 = 0;
    /// `shape`: a box, its half extents the scale.
    pub const BOX: u32 = 1;
    /// `update`: captured when placed and again whenever its centre moves.
    pub const WHEN_MOVED: u32 = 0;
    /// `update`: captured once, when placed.
    pub const ONCE: u32 = 1;
    /// `update`: captured over and over, so it follows a scene that changes.
    pub const EVERY_FRAME: u32 = 2;
}

component! {
    /// The sky: what is drawn where no surface is, and the light it sends every surface, at the
    /// radiance it is drawn with. One per scene: with several, the one on the lowest entity is
    /// drawn and lights; with none the renderer draws `Sky::default()`. The sun is the brightest
    /// directional light, not part of the sky.
    ///
    /// The sky runs from `horizon` (at and below the horizon) to `zenith` (straight up).
    /// `atmosphere` (0 to 1) mixes that towards light scattered through air from the sun, which
    /// reddens as the sun sinks and fades once it has set. `sun_disc` is the angular radius of the
    /// sun's disc in radians, 0 for none. `cloud_coverage` (0 none, 1 overcast) lays a cloud layer
    /// over the sky, `cloud_scale` sizes its clouds (1 the default size, 2 twice as large) and
    /// `cloud_speed` is how far it drifts along +X each second, in clouds of the default size.
    pub struct Sky {
        #[color(linear)]
        pub zenith: [f32; 3],
        #[color(linear)]
        pub horizon: [f32; 3],
        pub atmosphere: f32,
        #[unit(rad)]
        pub sun_disc: f32,
        pub cloud_coverage: f32,
        pub cloud_scale: f32,
        pub cloud_speed: f32,
    }
}

impl Default for Sky {
    fn default() -> Self {
        // One light blue, no atmosphere, no disc and no cloud.
        Sky {
            zenith: [0.30, 0.50, 0.85],
            horizon: [0.30, 0.50, 0.85],
            atmosphere: 0.0,
            sun_disc: 0.0,
            cloud_coverage: 0.0,
            cloud_scale: 1.0,
            cloud_speed: 0.05,
        }
    }
}

component! {
    /// Fog in the air of the whole scene, which every view looks through: the sky, opaque and
    /// see-through surfaces and strands alike. A scene has one; with several, the one on the
    /// entity with the lowest id is used.
    ///
    /// `density` is how much of the light it takes per meter at `height` (world meters), and it
    /// thins by `exp(-height_falloff * (y - height))` above it (0 is as thick at every height).
    /// It fills the ray from `start_distance` meters out to `cutoff_distance` meters out (0 for
    /// no end), and never hides more than `max_opacity` (0 to 1) of what is behind it. Its own
    /// light is `color`, plus the sun and the point and spot lights it is lit by; with `shadows`
    /// that glow is shadowed by what the sun cannot reach through, so a beam through a gap is
    /// bright and the air behind a wall is not.
    pub struct Fog {
        pub density: f32,
        #[color(linear)]
        pub color: [f32; 3],
        #[unit(m)]
        pub height: f32,
        pub height_falloff: f32,
        #[unit(m)]
        pub start_distance: f32,
        pub max_opacity: f32,
        #[unit(m)]
        pub cutoff_distance: f32,
        pub shadows: bool,
    }
}

impl Default for Fog {
    fn default() -> Self {
        Fog {
            density: 0.02,
            color: [0.6, 0.7, 0.8],
            height: 0.0,
            height_falloff: 0.0,
            start_distance: 0.0,
            max_opacity: 1.0,
            cutoff_distance: 0.0,
            shadows: true,
        }
    }
}

component! {
    /// A list of materials for meshes whose clusters use several material slots: an instance
    /// whose `MeshInstance.material` is this entity draws cluster slot `s` with `materials[s]`
    /// (none: the default material). An entity holding it is a list even when it also holds a
    /// [`Material`]; a slot past the last material draws whichever material the renderer placed
    /// after it.
    #[derive(Default)]
    pub struct MaterialSlots {
        pub materials: [Option<Entity>; MAX_MATERIAL_SLOTS],
    }
}

component! {
    /// A `width` x `height` RGBA8 material texture; its texels are the entity's [`PIXELS_BLOB`]
    /// (exactly `4 * width * height` bytes, else it is not uploaded). The renderer uploads it
    /// and builds its mips in the first frame that draws an instance whose `Material` names it
    /// and keeps the GPU texture while frames draw it (or the UI shows it from this copy, on the
    /// bindless path); after the idle time of
    /// `luna-resource::ResourceSettings` with no frame drawing it (or sooner over the VRAM
    /// budget), it is freed, its material alive or not, and uploaded again from the blob when a
    /// frame draws it again. A surface whose texture is away shows its material's own factors.
    pub struct Texture {
        pub width: u32,
        pub height: u32,
    }
}

/// Spawns a [`Mesh`] entity holding `mesh`.
pub fn spawn_mesh(registry: &mut Registry, mesh: &VgMesh) -> Entity {
    let blob = registry.register_blob(MESH_BLOB);
    let e = registry.spawn((Mesh {},));
    registry.set_blob(e, blob, mesh.to_bytes());
    e
}

/// Spawns a [`Texture`] entity holding `rgba`. Panics unless `rgba` holds exactly
/// `width * height` texels and neither size is 0.
pub fn spawn_texture(registry: &mut Registry, width: u32, height: u32, rgba: Vec<u8>) -> Entity {
    assert!(
        width > 0 && height > 0 && rgba.len() == 4 * width as usize * height as usize,
        "a {width} x {height} RGBA8 texture needs {} bytes, got {}",
        4 * width as usize * height as usize,
        rgba.len()
    );
    let blob = registry.register_blob(PIXELS_BLOB);
    let e = registry.spawn((Texture { width, height },));
    registry.set_blob(e, blob, rgba);
    e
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
    /// Where each pixel's surface was in the previous frame: grey means it did not move.
    Velocity = 5,
    /// What each pixel reflects, on its own: the environment, with what screen-space reflections
    /// put in its place where they found something. Black means it reflects nothing, as the sky.
    Reflections = 6,
    /// Which of the four directional-shadow cascades shades each pixel: red rises with the cascade
    /// index, a quarter for the nearest and full for the fourth, and green is how far the pixel is
    /// into its cascade's fade into the next one.
    Cascades = 7,
    /// The scene's depth as the fourth root of the near plane over the distance: brightest nearest
    /// the eye, still grey a hundred meters away, and black where nothing was drawn.
    Depth = 8,
    /// The prefiltered sky: the left half of the frame is its finest mip, the sky itself, and the
    /// right half the irradiance over pi the lighting reads from its coarsest, around each
    /// direction as a normal.
    Sky = 9,
    /// The fog's own radiance where each surface is, before it is mixed into the colour, so a region
    /// the sun cannot reach reads dimmer than one it can.
    Fog = 10,
    /// Two counts a pixel, each out of 32: red is how many lights its loop walks, which is what
    /// the pixel pays for, and green how many of them reach it. Red without green is a light walked
    /// for nothing.
    LightComplexity = 11,
}

impl DebugView {
    pub const ALL: [DebugView; 12] = [
        DebugView::Lit,
        DebugView::Albedo,
        DebugView::Normal,
        DebugView::Clusters,
        DebugView::Lod,
        DebugView::Velocity,
        DebugView::Reflections,
        DebugView::Cascades,
        DebugView::Depth,
        DebugView::Sky,
        DebugView::Fog,
        DebugView::LightComplexity,
    ];

    pub fn name(self) -> &'static str {
        match self {
            DebugView::Lit => "lit",
            DebugView::Albedo => "albedo",
            DebugView::Normal => "normal",
            DebugView::Clusters => "clusters",
            DebugView::Lod => "lod",
            DebugView::Velocity => "velocity",
            DebugView::Reflections => "reflections",
            DebugView::Cascades => "cascades",
            DebugView::Depth => "depth",
            DebugView::Sky => "sky",
            DebugView::Fog => "fog",
            DebugView::LightComplexity => "light complexity",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.name() == name)
    }
}

component! {
    /// Renderer settings on the `luna.renderer` singleton, read every frame. Games write them;
    /// agents set them with `luna.registry.set` in `script.eval`. `debug_view` is a
    /// [`DebugView`] as its number; `lod_threshold_px` the largest screen-space error, in pixels,
    /// a drawn cluster may have; `occlusion` turns two-pass occlusion culling against a depth
    /// pyramid (HZB) on, which never changes the image; `backface_culling` culls clusters whose
    /// normal cone faces away from the eye and back-facing triangles, which does not change the
    /// image of closed opaque meshes; a closed see-through mesh is one layer with it and two
    /// without.
    ///
    /// These are the renderer's own switches, the same for every view, and no volume changes
    /// them. A view's look is in the setting groups of [`PostFx`], which volumes blend.
    pub struct RenderSettings {
        pub debug_view: u32,
        pub lod_threshold_px: f32,
        pub occlusion: bool,
        pub backface_culling: bool,
        // Fraction of the target's size the frame is rendered at. Below 1 the temporal resolve
        // brings it back to the target's size where that is the antialiasing, and otherwise a
        // scale-up pass after the tonemap, antialiasing and the debug overlay does.
        pub render_scale: f32,
        // The side of each cascade map of the sun's shadow, in texels, and how many cascades its
        // range is split into, from one to four. A view drawn into a texture holds smaller maps
        // when the texture is small.
        pub shadow_map_size: u32,
        pub shadow_cascades: u32,
    }
}

impl Default for RenderSettings {
    fn default() -> Self {
        RenderSettings {
            debug_view: DebugView::Lit as u32,
            lod_threshold_px: 1.0,
            occlusion: true,
            backface_culling: true,
            render_scale: 1.0,
            shadow_map_size: 2048,
            shadow_cascades: 4,
        }
    }
}

/// Where frames go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// An offscreen image only (headless runs, tests, screenshots).
    Offscreen { width: u32, height: u32 },
    /// The platform's main window (`luna_platform_module::main_window`); frames are skipped while
    /// there is none.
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
    /// As `Null`, reporting binding arrays, so the bindless path is recorded and validated.
    NullExtended,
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
        Backend::NullExtended => {
            let mut caps = luna_rhi::Capabilities::baseline(BackendKind::Null, "null");
            caps.bindless = true;
            caps.limits.max_binding_array_elements = shaders::MATERIAL_SLOTS;
            caps.limits.max_binding_array_sampler_elements = 1;
            let null = luna_rhi::NullBackend::with_capabilities(caps);
            Ok(Device::new(Box::new(null)))
        }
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

/// The renderer's cache: the `luna_rhi::Device`, every GPU object and what it uploaded from the
/// Registry. `luna.renderer` owns it while enabled; disabling the module drops it.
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

    fn frame(&mut self, registry: &mut Registry) {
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
        let result = gpu
            .render(registry, &self.config)
            .and_then(|()| gpu.device.device_error().map_or(Ok(()), Err))
            .map_err(|e| e.to_string());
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

    /// Every light loop walks every light at every pixel from the next frame on, instead of only
    /// the lights its cluster lists: the reference frame the light grid is tested against.
    #[doc(hidden)]
    pub fn walk_every_light(&mut self) {
        if let Some(gpu) = &mut self.gpu {
            gpu.light_grid = false;
        }
    }

    /// The cull pass's counts of the last frame. Native only (blocking readback).
    pub fn counters(&mut self) -> Result<GpuCounters, String> {
        let gpu = self.gpu.as_mut().ok_or("the device is not ready yet")?;
        gpu.counters().map_err(|e| e.to_string())
    }

    /// The counts of the main view's sun cull chain, of the last frame that ran it. Native only
    /// (blocking readback).
    pub fn shadow_counters(&mut self) -> Result<GpuCounters, String> {
        let gpu = self.gpu.as_mut().ok_or("the device is not ready yet")?;
        gpu.shadow_counters().map_err(|e| e.to_string())
    }

    /// The exposure shift in EV that eye adaptation holds for the main view (`camera` `None`) or
    /// for the view of camera `camera`, which has a target; `None` while that view has measured
    /// no frame. Native only (blocking readback).
    pub fn adapted_exposure(&mut self, camera: Option<Entity>) -> Result<Option<f32>, String> {
        let gpu = self.gpu.as_mut().ok_or("the device is not ready yet")?;
        gpu.adapted_exposure(camera).map_err(|e| e.to_string())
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

    /// What `GpuBuffer` entity `e` holds on the GPU now, after the frames rendered so far.
    /// Native only (blocking readback).
    pub fn read_buffer(&mut self, e: Entity) -> Result<Vec<u8>, String> {
        let gpu = self.gpu.as_mut().ok_or("the device is not ready yet")?;
        gpu.read_buffer(e)
            .ok_or_else(|| format!("entity {} is no storage GpuBuffer", e.to_bits()))?
            .map_err(|e| e.to_string())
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

    /// Backend, frame time and the last frame's instance counts, with the GPU cull counts of a
    /// recent frame. Never waits for the GPU.
    pub fn stats(&self) -> Value {
        let error = self.error.clone();
        let Some(gpu) = &self.gpu else {
            return json!({ "backend": null, "frames": 0, "error": error });
        };
        let caps = gpu.device.capabilities();
        let (backend, adapter) = (format!("{:?}", caps.backend), caps.adapter_name.clone());
        let s = gpu.stats;
        let count = |f: fn(&GpuCounters) -> u32| gpu.recent_counters.as_ref().map(f);
        let sun = |f: fn(&GpuCounters) -> u32| gpu.recent_shadow_counters.as_ref().map(f);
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
            "shadow_passes": s.shadow_passes,
            "shadow_maps": s.shadow_maps,
            "shadow_tiles": s.shadow_tiles,
            "shadow_tile_passes": s.shadow_tile_passes,
            "shadow_casters_left_out": s.shadow_casters_left_out,
            "history_images": s.history_images,
            "light_entries": s.light_entries,
            "light_entries_flat": s.light_entries_flat,
            "light_entries_tiles": s.light_entries_tiles,
            "light_occupied": s.light_occupied,
            "light_overflow": s.light_overflow,
            "light_grid_writes": s.light_grid_writes,
            "probes": s.probes,
            "probes_captured": s.probes_captured,
            "probes_left_out": s.probes_left_out,
            "probe_overflow": s.probe_overflow,
            "probe_faces_drawn": s.probe_faces_drawn,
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
            "dropped_transparent_triangles": count(|c| c.dropped_transparent_triangles),
            "blended_clusters": count(|c| c.blended_clusters),
            "shadow_visible_clusters": sun(|c| c.visible_clusters),
            "shadow_visible_triangles": sun(|c| c.visible_triangles),
            "shadow_dropped_clusters": sun(|c| c.dropped_clusters),
            "shadow_dropped_triangles": sun(|c| c.dropped_triangles),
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
            "decals": s.decals,
            "debug_uploaded_batch_bytes": s.debug_uploaded_batch_bytes,
            "meshes": s.meshes,
            "uploaded_meshes": s.uploaded_meshes,
            "uploaded_mesh_bytes": s.uploaded_mesh_bytes,
            "mesh_pool_bytes": s.mesh_pool_bytes,
            "materials": s.materials,
            "textures": s.textures,
            "texture_bytes": s.texture_bytes,
            "texture_budget_bytes": s.texture_budget_bytes,
            "texture_pinned": s.texture_pinned,
            "texture_uploads": s.texture_uploads,
            "texture_reloads": s.texture_reloads,
            "texture_uploads_deferred": s.texture_uploads_deferred,
            "texture_evicted": s.texture_evicted,
            "texture_evicted_idle": s.texture_evicted_idle,
            "texture_evicted_budget": s.texture_evicted_budget,
            "texture_over_budget": s.texture_over_budget,
            "texture_array_layers": s.texture_array_layers,
            "texture_array_bytes": s.texture_array_bytes,
            "slot_passes": s.slot_passes,
            "compiled_slot_passes": s.compiled_slot_passes,
            "ui_uploaded_bytes": s.ui_uploaded_bytes,
            "ui_draws": s.ui_draws,
            "uploaded_bytes": s.uploaded_bytes,
            "bind_groups": s.bind_groups,
            "graph_build_us": s.graph_build_us,
            "views": s.views,
            "post_fx_volumes": s.post_fx_volumes,
            "post_fx": s.post_fx.to_json(),
            "bloom_passes": s.bloom_passes,
            "motion_vector_passes": s.motion_vector_passes,
            "error": error,
        })
    }
}

/// The backend of the running renderer's device; `None` while `luna.renderer` is disabled or its
/// device is not there yet.
pub fn gpu_backend(registry: &Registry) -> Option<BackendKind> {
    renderer_handle(registry)?.with(|r| r.backend())?
}

/// What `GpuBuffer` entity `e` (with `STORAGE` usage) holds on the GPU after the frames
/// rendered so far. Native only (blocking readback).
pub fn read_gpu_buffer(registry: &Registry, e: Entity) -> Result<Vec<u8>, String> {
    let handle = renderer_handle(registry).ok_or("luna.renderer is not running")?;
    handle
        .with(|r| r.read_buffer(e))
        .unwrap_or_else(|| Err("luna.renderer is not running".into()))
}

/// Shared access to the renderer's cache. The module's system and capabilities hold one; while
/// the module is enabled [`renderer_handle`] finds it from the Registry for Rust code that reads
/// frames or buffers back (tests, UI screenshots, [`read_gpu_buffer`]).
#[derive(Clone, Default)]
pub struct RendererHandle(Arc<Mutex<Option<Renderer>>>);

static HANDLES: luna_app::ModuleCache<Mutex<Option<Renderer>>> = luna_app::ModuleCache::new();

/// The renderer serving `registry`, while `luna.renderer` is enabled there.
pub fn renderer_handle(registry: &Registry) -> Option<RendererHandle> {
    HANDLES.get(registry).map(RendererHandle)
}

impl RendererHandle {
    /// Runs `f` on the renderer; `None` while the module is disabled.
    pub fn with<R>(&self, f: impl FnOnce(&mut Renderer) -> R) -> Option<R> {
        // A frame that panicked faults the module; the cache must still unload.
        let mut renderer = self.0.lock().unwrap_or_else(|e| e.into_inner());
        renderer.as_mut().map(f)
    }

    fn set(&self, renderer: Option<Renderer>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = renderer;
    }
}

/// The `luna.renderer` static module.
pub struct RendererModule {
    config: RendererConfig,
    handle: RendererHandle,
}

impl RendererModule {
    pub fn new(config: RendererConfig) -> Self {
        RendererModule {
            config,
            handle: RendererHandle::default(),
        }
    }

    /// This module's renderer, reachable while the module is enabled.
    pub fn handle(&self) -> RendererHandle {
        self.handle.clone()
    }
}

#[cfg(feature = "module")]
impl Module for RendererModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(RENDERER, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-renderer/docs")
            .contract_components(&[
                "Camera",
                "MeshInstance",
                "DirectionalLight",
                "PointLight",
                "SpotLight",
                "Mesh",
                "Material",
                "MaterialSlots",
                "Decal",
                "NoDecals",
                "Probe",
                "Sky",
                "Fog",
                "Texture",
                "RenderSettings",
                "BloomSettings",
                "ExposureSettings",
                "ToneMappingSettings",
                "ColorGradingSettings",
                "CameraArtifactsSettings",
                "DepthOfFieldSettings",
                "MotionBlurSettings",
                "AntialiasingSettings",
                "AmbientOcclusionSettings",
                "ReflectionSettings",
                "PostFxVolume",
                "GpuBuffer",
                "GpuTexture",
                "GpuReadback",
                "RenderPass",
                "LineSet",
                "DebugBatch",
                "DynamicMesh",
                "StrandSet",
                "UiDrawList",
                "UiDrawTexture",
                "UiDrawTarget",
            ])
            .contract_blobs(&BLOBS)
            .contract_gpu(&["GpuBuffer", "GpuTexture", "GpuReadback", "RenderPass"])
            .provides_api(PROCEDURAL, 0)
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        let mut files = luna_app::doc_files!(
            "crates/luna-renderer/docs/deferred.md",
            "crates/luna-renderer/docs/deferred.zh-Hans.md",
            "crates/luna-renderer/docs/scene.md",
        );
        files.push((
            "crates/luna-renderer/docs/renderer.luna",
            include_str!("../docs/renderer.luna"),
        ));
        files
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let singleton = ctx.singleton();
        let registry = ctx.registry();
        luna_scene::register_kind(
            registry,
            "material",
            <Material as luna_ecs::Component>::NAME,
        )
        .map_err(|_| ModuleError::Failed("registering the `material` kind".into()))?;
        registry.register::<Camera>();
        registry.register::<MeshInstance>();
        registry.register::<DirectionalLight>();
        registry.register::<PointLight>();
        registry.register::<SpotLight>();
        registry.register::<Mesh>();
        registry.register::<Material>();
        registry.register::<MaterialSlots>();
        registry.register::<Decal>();
        registry.register::<NoDecals>();
        registry.register::<Probe>();
        registry.register::<Sky>();
        registry.register::<Fog>();
        registry.register::<Texture>();
        registry.register::<RenderSettings>();
        PostFx::register(registry);
        registry.register::<PostFxVolume>();
        registry.register::<GpuBuffer>();
        registry.register::<GpuTexture>();
        registry.register::<GpuReadback>();
        registry.register::<RenderPass>();
        registry.register::<LineSet>();
        registry.register::<DebugBatch>();
        registry.register::<DynamicMesh>();
        registry.register::<StrandSet>();
        registry.register::<UiDrawList>();
        registry.register::<UiDrawTexture>();
        registry.register::<UiDrawTarget>();
        for blob in BLOBS {
            registry.register_blob(blob);
        }
        // Interned up front so every client finds the slot symbols.
        for slot in Slot::ALL {
            slot.symbol(registry);
        }
        if registry.get::<RenderSettings>(singleton).is_none() {
            registry.insert(singleton, (RenderSettings::default(),));
        }
        PostFx::complete(registry, singleton);
        let renderer = Renderer::new(self.config).map_err(ModuleError::Failed)?;
        self.handle.set(Some(renderer));
        HANDLES.set(registry, &self.handle.0);
        let handle = self.handle.clone();
        ctx.add_system(Stage::Render, "luna.renderer.render", move |registry| {
            handle.with(|r| r.frame(registry));
        });
        ctx.provide_api(
            include_str!("../api/luna.renderer.procedural.v1.luna"),
            procedural::serve,
        )?;
        caps::register(ctx, &self.handle)
    }

    fn unload(&mut self, registry: &mut Registry) {
        HANDLES.clear(registry);
        self.handle.set(None);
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

    /// The renderer on wgpu without error scopes, as on the web: errors reach it only through
    /// the device's uncaptured-error handler.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_error_the_device_reports_on_its_own_is_the_render_stats_error_and_stays() {
        let Ok(backend) = pollster::block_on(luna_rhi::WgpuBackend::new()) else {
            println!("skipping: no GPU adapter");
            return;
        };
        let device = Device::new(Box::new(backend.without_error_scopes()));
        let mut app = luna_app::App::new();
        let config = RendererConfig {
            target: Target::Offscreen {
                width: 16,
                height: 16,
            },
            backend: Backend::Null,
            ..RendererConfig::default()
        };
        app.add_module(RendererModule::new(config)).unwrap();
        let handle = renderer_handle(&app.registry).unwrap();
        handle.with(|r| r.gpu = Some(gpu::Gpu::new(device, &config).unwrap()));
        let error = |app: &mut luna_app::App| {
            app.update();
            app.invoke("render.stats", json!({})).unwrap()["error"].clone()
        };
        assert_eq!(
            error(&mut app),
            Value::Null,
            "the renderer's own frames raise none"
        );

        handle.with(|r| r.device().unwrap().create_shader("fn broken( {").unwrap());
        let first = error(&mut app);
        assert!(
            first.as_str().unwrap().contains("create_shader_module"),
            "{first}"
        );
        handle.with(|r| r.device().unwrap().create_shader("fn other( {").unwrap());
        assert_eq!(error(&mut app), first, "the first error stays");
    }
}

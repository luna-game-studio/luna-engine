//! The UI's textures in the engine's VRAM cache, beside the renderer's material textures: one
//! budget, pins by what the frame's batches sample, eviction of whichever was used longest ago,
//! and the renderer's copy of an image that is also a material texture. Runs on the null
//! backends, so it needs no GPU and never sleeps (it moves the Registry's clock).
#![cfg(not(target_arch = "wasm32"))]

use luna_app::App;
use luna_ecs::Entity;
use luna_renderer::{
    Backend, Material, MeshInstance, RendererConfig, RendererModule, Target, spawn_mesh,
};
use luna_resource::{RESOURCE, ResourceModule, ResourceSettings, advance_clock};
use luna_scene::{SceneModule, Transform};
use luna_ui::draw::*;
use luna_ui::*;
use luna_vgeo::builder;
use serde_json::{Value, json};

fn app(backend: Backend) -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(ResourceModule::default()).unwrap();
    app.add_module(RendererModule::new(RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 64,
        },
        backend,
        ..RendererConfig::default()
    }))
    .unwrap();
    app.add_module(UiModule::default()).unwrap();
    set_screen_size(&mut app.registry, [64.0; 2], 1.0);
    app
}

/// Sets the VRAM budget and the idle time.
fn policy(app: &mut App, vram_budget_mb: u32, idle_ms: u32) {
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    let settings = app.registry.get_mut::<ResourceSettings>(singleton).unwrap();
    settings.vram_budget_mb = vram_budget_mb;
    settings.idle_ms = idle_ms;
}

/// A texture rect on the screen showing `texture`.
fn shown(app: &mut App, texture: Entity) -> Entity {
    let root = screen_root(&mut app.registry).unwrap();
    let e = spawn(&mut app.registry, "texture_rect", Some(root)).unwrap();
    app.registry.get_mut::<UiTextureRect>(e).unwrap().texture = Some(texture);
    e
}

fn visible(app: &mut App, node: Entity, visible: bool) {
    app.registry.get_mut::<UiCanvas>(node).unwrap().visible = visible;
}

/// A material naming `texture`, drawn by a unit sphere in front of the camera.
fn material(app: &mut App, texture: Entity) -> Entity {
    let material = app.registry.spawn((Material {
        base_color_tex: Some(texture),
        ..Material::default()
    },));
    let mesh = spawn_mesh(&mut app.registry, &builder::build(&builder::cube_sphere(2)));
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, -5.0]),
        MeshInstance {
            mesh: Some(mesh),
            material: Some(material),
        },
    ));
    material
}

/// Moves the instances drawn with `material` behind the camera.
fn behind(app: &mut App, material: Entity) {
    let mut instances = vec![];
    app.registry
        .query::<(Entity, &MeshInstance)>()
        .for_each(&mut app.registry, |(e, i)| {
            if i.material == Some(material) {
                instances.push(e);
            }
        });
    for e in instances {
        app.registry.get_mut::<Transform>(e).unwrap().translation = [0.0, 0.0, 5.0];
    }
}

fn resources(app: &mut App) -> Value {
    app.invoke("resource.stats", json!({})).unwrap()
}

/// The entries and bytes `consumer` holds in the VRAM cache.
fn held(app: &mut App, consumer: &str) -> (u64, u64) {
    let s = resources(app);
    let c = &s["vram"]["consumers"][consumer];
    (
        c["entries"].as_u64().unwrap_or(0),
        c["bytes"].as_u64().unwrap_or(0),
    )
}

fn render(app: &mut App) -> Value {
    app.invoke("render.stats", json!({})).unwrap()
}

/// One frame 10 ms after the last, so each frame's uses are ordered on the caches' clock.
fn frame(app: &mut App) {
    advance_clock(&app.registry, 10);
    app.update();
}

/// A 512 x 512 image of the UI's own: a texture of its own on the GPU, 1 MiB.
fn ui_image(app: &mut App) -> Entity {
    spawn_texture(&mut app.registry, 512, 512, vec![7; 512 * 512 * 4])
}

const UI_BYTES: u64 = 512 * 512 * 4;
/// A 512 x 512 material texture with its mips.
const MATERIAL_BYTES: u64 = 1_398_100;

#[test]
fn ui_and_material_textures_count_against_one_budget_and_pressure_evicts_the_least_recently_used_of_either()
 {
    let mut app = app(Backend::NullExtended);
    // 3 MiB, no idle eviction: only the budget evicts.
    policy(&mut app, 3, 0);
    let a = ui_image(&mut app);
    let a_node = shown(&mut app, a);
    let m = luna_renderer::spawn_texture(&mut app.registry, 512, 512, vec![9; 512 * 512 * 4]);
    let mat = material(&mut app, m);
    frame(&mut app);
    assert_eq!(held(&mut app, "luna-ui.textures"), (1, UI_BYTES));
    assert_eq!(
        held(&mut app, "luna-renderer.textures"),
        (1, MATERIAL_BYTES)
    );
    assert_eq!(
        resources(&mut app)["vram"]["bytes"],
        UI_BYTES + MATERIAL_BYTES
    );

    // The UI stops showing its image, then the camera stops drawing the material: both are
    // let go, the UI's first.
    visible(&mut app, a_node, false);
    frame(&mut app);
    behind(&mut app, mat);
    frame(&mut app);
    assert_eq!(resources(&mut app)["vram"]["pinned"], 0);

    // A second UI image crosses the budget: the UI's first image, used longest ago, goes.
    let b = ui_image(&mut app);
    shown(&mut app, b);
    frame(&mut app);
    assert_eq!(held(&mut app, "luna-ui.textures"), (1, UI_BYTES));
    assert_eq!(
        held(&mut app, "luna-renderer.textures"),
        (1, MATERIAL_BYTES)
    );

    // The first image shown again comes back from its blob and crosses the budget again: now
    // the material texture is the one used longest ago, and it goes for the UI.
    visible(&mut app, a_node, true);
    frame(&mut app);
    frame(&mut app);
    assert_eq!(held(&mut app, "luna-ui.textures"), (2, 2 * UI_BYTES));
    assert_eq!(held(&mut app, "luna-renderer.textures"), (0, 0));
    let s = render(&mut app);
    assert_eq!(s["texture_evicted_budget"], 1, "{s}");
    assert_eq!(s["textures"], 0, "{s}");
    assert!(resources(&mut app)["vram"]["bytes"].as_u64().unwrap() <= 3 << 20);
}

#[test]
fn a_ui_texture_no_batch_samples_goes_after_the_idle_time_and_returns_when_shown() {
    let mut app = app(Backend::NullExtended);
    policy(&mut app, 0, 1_000);
    let a = ui_image(&mut app);
    let node = shown(&mut app, a);
    frame(&mut app);
    assert_eq!(held(&mut app, "luna-ui.textures"), (1, UI_BYTES));
    visible(&mut app, node, false);
    frame(&mut app);
    advance_clock(&app.registry, 1_000);
    frame(&mut app);
    assert_eq!(held(&mut app, "luna-ui.textures"), (0, 0));
    visible(&mut app, node, true);
    frame(&mut app);
    assert_eq!(held(&mut app, "luna-ui.textures"), (1, UI_BYTES));
}

/// A 4 x 4 image that is a material texture and a UI texture at once, its texels held once.
fn shared_image(app: &mut App) -> Entity {
    let t = luna_renderer::spawn_texture(&mut app.registry, 4, 4, vec![9; 64]);
    app.registry.insert(
        t,
        (UiTexture {
            width: 4,
            height: 4,
        },),
    );
    t
}

#[test]
fn an_image_that_is_also_a_material_texture_is_shown_from_the_renderers_copy() {
    let mut app = app(Backend::NullExtended);
    policy(&mut app, 0, 0);
    let t = shared_image(&mut app);
    material(&mut app, t);
    shown(&mut app, t);
    frame(&mut app);
    // One copy, the renderer's 4 x 4 chain of 84 bytes; the UI uploads nothing of its own.
    assert_eq!(held(&mut app, "luna-renderer.textures"), (1, 84));
    assert_eq!(held(&mut app, "luna-ui.textures"), (0, 0));
    assert_eq!(render(&mut app)["texture_uploads"], 1);
}

#[test]
fn an_image_only_the_ui_shows_from_the_renderers_copy_is_kept_while_it_is_shown() {
    let mut app = app(Backend::NullExtended);
    policy(&mut app, 0, 1_000);
    let t = shared_image(&mut app);
    let node = shown(&mut app, t);
    frame(&mut app);
    advance_clock(&app.registry, 1_000);
    frame(&mut app);
    assert_eq!(held(&mut app, "luna-renderer.textures"), (1, 84));
    assert_eq!(resources(&mut app)["vram"]["pinned"], 1);
    visible(&mut app, node, false);
    frame(&mut app);
    advance_clock(&app.registry, 1_000);
    frame(&mut app);
    assert_eq!(held(&mut app, "luna-renderer.textures"), (0, 0));
}

#[test]
fn without_binding_arrays_the_ui_shows_its_own_copy_of_a_material_textures_texels() {
    let mut app = app(Backend::Null);
    policy(&mut app, 0, 0);
    let t = shared_image(&mut app);
    shown(&mut app, t);
    frame(&mut app);
    // The material array's layer is no image the UI can sample: it copies the 4 x 4 texels.
    assert_eq!(held(&mut app, "luna-ui.textures"), (1, 64));
    assert_eq!(held(&mut app, "luna-renderer.textures"), (0, 0));
    // New texels reach the copy.
    let blob = app.registry.register_blob(luna_renderer::PIXELS_BLOB);
    app.registry.set_blob(t, blob, vec![3; 64]);
    frame(&mut app);
    let s = render(&mut app);
    assert!(s["ui_uploaded_bytes"].as_u64().unwrap() >= 64, "{s}");
}

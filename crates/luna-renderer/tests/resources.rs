//! The VRAM and RAM resource caches: pinning by what a frame draws, idle eviction, reload.
//! Runs on the null backend, so it is deterministic and needs no GPU: with binding arrays (the
//! bindless path, where each texture is a GPU texture of its own that an eviction destroys)
//! unless a test names the portable path.

use luna_app::App;
use luna_ecs::Entity;
use luna_renderer::{
    Backend, Camera, GpuTexture, MAX_MATERIAL_SLOTS, Material, MaterialSlots, Mesh, MeshInstance,
    RENDERER, RendererConfig, RendererModule, Target, spawn_mesh, spawn_texture,
};
use luna_resource::{RESOURCE, ResourceModule, ResourceSettings, advance_clock};
use luna_scene::{SceneModule, Transform};
use luna_vgeo::builder;
use serde_json::{Value, json};

fn app() -> App {
    app_on(Backend::NullExtended)
}

fn app_on(backend: Backend) -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(ResourceModule::default()).unwrap();
    app.add_module(RendererModule::new(RendererConfig {
        target: Target::Offscreen {
            width: 8,
            height: 8,
        },
        backend,
        ..RendererConfig::default()
    }))
    .unwrap();
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    app.registry
        .get_mut::<ResourceSettings>(singleton)
        .unwrap()
        .idle_ms = 1;
    app
}

/// Turns idle eviction off, for a test that reads the RAM cache: a mip chain is not pinned
/// there, so it would go a millisecond after its upload.
fn no_idle_eviction(app: &mut App) {
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    app.registry
        .get_mut::<ResourceSettings>(singleton)
        .unwrap()
        .idle_ms = 0;
}

fn texture(app: &mut App, width: u32, height: u32) -> Entity {
    let rgba = vec![0u8; 4 * width as usize * height as usize];
    spawn_texture(&mut app.registry, width, height, rgba)
}

/// In front of the camera a scene without one is drawn from, which looks down -Z from the
/// origin; and behind it.
const AHEAD: [f32; 3] = [0.0, 0.0, -5.0];
const BEHIND: [f32; 3] = [0.0, 0.0, 5.0];

/// A material naming `texture`, drawn by an instance in front of the camera.
fn material(app: &mut App, texture: Option<Entity>) -> Entity {
    material_at(app, texture, AHEAD)
}

/// A material naming `texture` and a unit sphere at `at` drawn with it.
fn material_at(app: &mut App, texture: Option<Entity>, at: [f32; 3]) -> Entity {
    let material = app.registry.spawn((Material {
        base_color_tex: texture,
        ..Material::default()
    },));
    instance(app, material, at);
    material
}

/// A unit sphere at `at` drawn with `material`, a `Material` or a `MaterialSlots`.
fn instance(app: &mut App, material: Entity, at: [f32; 3]) -> Entity {
    let mut mesh = None;
    app.registry
        .query::<(Entity, &Mesh)>()
        .for_each(&mut app.registry, |(e, _)| mesh = Some(e));
    let mesh = mesh.unwrap_or_else(|| {
        spawn_mesh(&mut app.registry, &builder::build(&builder::cube_sphere(2)))
    });
    app.registry.spawn((
        Transform::from_translation(at),
        MeshInstance {
            mesh: Some(mesh),
            material: Some(material),
        },
    ))
}

/// Moves the instances drawn with `material` to `at`.
fn place(app: &mut App, material: Entity, at: [f32; 3]) {
    let mut instances = Vec::new();
    app.registry
        .query::<(Entity, &MeshInstance)>()
        .for_each(&mut app.registry, |(e, i)| {
            if i.material == Some(material) {
                instances.push(e);
            }
        });
    for e in instances {
        app.registry.get_mut::<Transform>(e).unwrap().translation = at;
    }
}

/// A camera at the origin looking down -Z.
fn camera(app: &mut App) -> Entity {
    app.registry.spawn((Transform::IDENTITY, Camera::default()))
}

/// Turns `camera` by `turns` quarter turns to its right: 1 looks down +X, 2 down +Z.
fn look(app: &mut App, camera: Entity, turns: i32) {
    let half = -0.5 * turns as f32 * std::f32::consts::FRAC_PI_2;
    app.registry.get_mut::<Transform>(camera).unwrap().rotation =
        [0.0, half.sin(), 0.0, half.cos()];
}

/// Sets the VRAM budget and the idle time.
fn policy(app: &mut App, vram_budget_mb: u32, idle_ms: u32) {
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    let settings = app.registry.get_mut::<ResourceSettings>(singleton).unwrap();
    settings.vram_budget_mb = vram_budget_mb;
    settings.idle_ms = idle_ms;
}

fn stats(app: &mut App) -> Value {
    app.invoke("render.stats", json!({})).unwrap()
}

/// Moves the caches' clock past the sweep interval (100 ms) and renders one frame.
fn settle(app: &mut App) {
    advance_clock(&app.registry, 150);
    app.update();
}

#[test]
fn a_material_texture_is_uploaded_and_stays_while_a_drawn_material_names_it() {
    let mut app = app();
    let tex = texture(&mut app, 4, 4);
    let mat = material(&mut app, Some(tex));
    app.update();

    let s = stats(&mut app);
    assert_eq!(s["textures"], 1);
    assert_eq!(s["texture_uploads"], 1);
    assert!(s["texture_bytes"].as_u64().unwrap() > 0, "{s}");
    assert_eq!(s["texture_evicted"], 0);
    assert_eq!(s["texture_pinned"], 1, "{s}");

    // Idle time passes, but every frame draws it: it is pinned.
    settle(&mut app);
    let s = stats(&mut app);
    assert_eq!(s["texture_evicted"], 0, "{s}");
    assert!(s["texture_bytes"].as_u64().unwrap() > 0);

    // Nothing names it any more: the next frame lets it go, and its idle time runs from
    // then, so the sweep after that evicts it.
    app.registry
        .get_mut::<Material>(mat)
        .unwrap()
        .base_color_tex = None;
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["texture_evicted"], 0, "{s}");
    assert_eq!(s["texture_pinned"], 0, "{s}");
    settle(&mut app);
    let s = stats(&mut app);
    assert_eq!(s["texture_evicted"], 1, "{s}");
    assert_eq!(s["texture_evicted_idle"], 1, "{s}");
    assert_eq!(s["texture_evicted_budget"], 0, "{s}");
    assert_eq!(s["texture_bytes"], 0);

    // Naming it again uploads it again from its blob.
    app.registry
        .get_mut::<Material>(mat)
        .unwrap()
        .base_color_tex = Some(tex);
    app.update();
    let s = stats(&mut app);
    assert!(s["texture_uploads"].as_u64().unwrap() >= 2, "{s}");
    assert!(s["texture_bytes"].as_u64().unwrap() > 0, "{s}");
    assert_eq!(s["textures"], 1);
}

#[test]
fn a_texture_no_frame_drew_for_the_idle_time_is_evicted_while_its_material_lives_and_returns_when_drawn()
 {
    for backend in [Backend::NullExtended, Backend::Null] {
        let mut app = app_on(backend);
        let tex = texture(&mut app, 4, 4);
        let mat = material(&mut app, Some(tex));
        app.update();
        let s = stats(&mut app);
        assert_eq!(s["textures"], 1, "{backend:?}: {s}");
        assert_eq!(s["texture_pinned"], 1, "{backend:?}: {s}");

        // Its instance leaves the view: that frame lets the texture go, resident still.
        place(&mut app, mat, BEHIND);
        app.update();
        let s = stats(&mut app);
        assert_eq!(s["texture_pinned"], 0, "{backend:?}: {s}");
        assert_eq!(s["textures"], 1, "{backend:?}: {s}");

        // The idle time later it is evicted, named as it is.
        settle(&mut app);
        let s = stats(&mut app);
        assert_eq!(s["texture_evicted_idle"], 1, "{backend:?}: {s}");
        assert_eq!(s["textures"], 0, "{backend:?}: {s}");
        assert_eq!(s["texture_bytes"], 0, "{backend:?}: {s}");
        let named = app.registry.get::<Material>(mat).unwrap().base_color_tex;
        assert_eq!(named, Some(tex), "{backend:?}");

        // It stays away for as long as nothing draws it.
        settle(&mut app);
        let s = stats(&mut app);
        assert_eq!(s["texture_uploads"], 1, "{backend:?}: {s}");
        assert_eq!(s["texture_reloads"], 0, "{backend:?}: {s}");

        // The frame that draws its instance again uploads it again.
        place(&mut app, mat, AHEAD);
        app.update();
        let s = stats(&mut app);
        assert_eq!(s["texture_uploads"], 2, "{backend:?}: {s}");
        assert_eq!(s["texture_reloads"], 1, "{backend:?}: {s}");
        assert_eq!(s["texture_uploads_deferred"], 0, "{backend:?}: {s}");
        assert_eq!(s["textures"], 1, "{backend:?}: {s}");
        assert_eq!(s["texture_pinned"], 1, "{backend:?}: {s}");
    }
}

#[test]
fn a_texture_is_uploaded_by_the_first_frame_that_draws_it() {
    let mut app = app();
    no_idle_eviction(&mut app);
    let tex = texture(&mut app, 4, 4);
    let mat = material_at(&mut app, Some(tex), BEHIND);
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["texture_uploads"], 0, "named, behind the camera: {s}");
    assert_eq!(s["textures"], 0, "{s}");

    place(&mut app, mat, AHEAD);
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["texture_uploads"], 1, "{s}");
    assert_eq!(s["texture_reloads"], 0, "{s}");
    assert_eq!(s["textures"], 1, "{s}");
}

#[test]
fn a_texture_named_through_a_material_list_is_drawn_with_the_instances_of_the_list() {
    let mut app = app();
    let tex = texture(&mut app, 4, 4);
    let mat = app.registry.spawn((Material {
        base_color_tex: Some(tex),
        ..Material::default()
    },));
    let mut materials = [None; MAX_MATERIAL_SLOTS];
    materials[1] = Some(mat);
    let list = app.registry.spawn((MaterialSlots { materials },));
    app.update();
    assert_eq!(stats(&mut app)["texture_uploads"], 0, "nothing draws it");

    let drawn = instance(&mut app, list, AHEAD);
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["texture_uploads"], 1, "{s}");
    assert_eq!(s["texture_pinned"], 1, "{s}");

    app.registry.despawn(drawn);
    app.update();
    assert_eq!(stats(&mut app)["texture_pinned"], 0);
}

#[test]
fn a_texture_only_a_camera_with_a_target_sees_is_drawn() {
    let mut app = app();
    let tex = texture(&mut app, 4, 4);
    material_at(&mut app, Some(tex), BEHIND);
    app.update();
    assert_eq!(stats(&mut app)["texture_uploads"], 0);

    // A second camera looks the other way, into a texture.
    let target = app.registry.spawn((GpuTexture {
        width: 8,
        height: 8,
        format: GpuTexture::RGBA8,
        usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
    },));
    let back = app.registry.spawn((
        Transform::IDENTITY,
        Camera {
            target: Some(target),
            ..Camera::default()
        },
    ));
    look(&mut app, back, 2);
    app.update();
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["views"], 2, "{s}");
    assert_eq!(s["texture_uploads"], 1, "{s}");
    assert_eq!(s["texture_pinned"], 1, "{s}");
}

#[test]
fn under_a_budget_the_resident_textures_are_the_ones_the_camera_looks_at() {
    // Three textures fill the budget: 256 x 256 chains of 349,524 bytes in 1 MiB, or layers
    // of 5,592,404 bytes in 16 MiB.
    for (backend, size, budget_mb) in [(Backend::NullExtended, 256, 1), (Backend::Null, 4, 16)] {
        let mut app = app_on(backend);
        policy(&mut app, budget_mb, 0);
        let budget = u64::from(budget_mb) << 20;
        let eye = camera(&mut app);
        // Twice the budget is loaded: half in front of the camera, half behind it.
        for at in [AHEAD, AHEAD, AHEAD, BEHIND, BEHIND, BEHIND] {
            let tex = texture(&mut app, size, size);
            material_at(&mut app, Some(tex), at);
        }
        // Every frame holds the budget, and what is resident is what the frame draws.
        let frame = |app: &mut App, what: &str| {
            advance_clock(&app.registry, 20);
            app.update();
            let s = stats(app);
            assert!(
                s["texture_bytes"].as_u64().unwrap() <= budget,
                "{backend:?}, {what}: {s}"
            );
            assert_eq!(s["texture_over_budget"], false, "{backend:?}, {what}: {s}");
            assert_eq!(s["textures"], 3, "{backend:?}, {what}: {s}");
            assert_eq!(s["texture_pinned"], 3, "{backend:?}, {what}: {s}");
            // An upload takes the layer of the texture evicted for it: the array holds no
            // more than the budget either.
            if backend == Backend::Null {
                assert_eq!(s["texture_array_layers"], 3, "{what}: {s}");
            }
            s
        };
        let s = frame(&mut app, "ahead");
        assert_eq!(s["texture_uploads"], 3, "{backend:?}: {s}");
        assert_eq!(s["texture_evicted"], 0, "{backend:?}: {s}");

        look(&mut app, eye, 2);
        let s = frame(&mut app, "turned back");
        assert_eq!(s["texture_uploads"], 6, "{backend:?}: {s}");
        assert_eq!(s["texture_evicted_budget"], 3, "{backend:?}: {s}");
        for _ in 0..3 {
            let s = frame(&mut app, "looking back");
            assert_eq!(s["texture_uploads"], 6, "{backend:?}: {s}");
            assert_eq!(s["texture_evicted"], 3, "{backend:?}: {s}");
        }

        look(&mut app, eye, 0);
        let s = frame(&mut app, "ahead again");
        assert_eq!(s["texture_reloads"], 3, "{backend:?}: {s}");
        assert_eq!(s["texture_evicted_budget"], 6, "{backend:?}: {s}");
    }
}

#[test]
fn the_budget_takes_the_texture_drawn_longest_ago() {
    // Two of the three textures fit: 512 x 512 chains of 1,398,100 bytes in 3 MiB, or layers
    // of 5,592,404 bytes in 11 MiB.
    for (backend, size, budget_mb) in [(Backend::NullExtended, 512, 3), (Backend::Null, 4, 11)] {
        let mut app = app_on(backend);
        policy(&mut app, budget_mb, 0);
        let eye = camera(&mut app);
        // One in front of the camera, one to its right, one behind it.
        for at in [AHEAD, [5.0, 0.0, 0.0], BEHIND] {
            let tex = texture(&mut app, size, size);
            material_at(&mut app, Some(tex), at);
        }
        let mut frame = |turns: i32| {
            look(&mut app, eye, turns);
            advance_clock(&app.registry, 20);
            app.update();
            stats(&mut app)
        };
        frame(0);
        let s = frame(1);
        assert_eq!(s["texture_uploads"], 2, "{backend:?}: {s}");
        assert_eq!(s["texture_evicted"], 0, "{backend:?}: {s}");

        // The third does not fit beside both: the one drawn longest ago goes.
        let s = frame(2);
        assert_eq!(s["texture_uploads"], 3, "{backend:?}: {s}");
        assert_eq!(s["texture_evicted_budget"], 1, "{backend:?}: {s}");
        assert_eq!(s["textures"], 2, "{backend:?}: {s}");

        // It was the first: the second is still there.
        let s = frame(1);
        assert_eq!(s["texture_uploads"], 3, "{backend:?}: {s}");
        assert_eq!(s["texture_evicted"], 1, "{backend:?}: {s}");

        // The first comes back, and the third, drawn before the second, goes for it.
        let s = frame(0);
        assert_eq!(s["texture_reloads"], 1, "{backend:?}: {s}");
        assert_eq!(s["texture_evicted_budget"], 2, "{backend:?}: {s}");
        let s = frame(1);
        assert_eq!(
            s["texture_uploads"], 4,
            "the second stayed: {backend:?}: {s}"
        );
    }
}

#[test]
fn evicted_textures_drawn_again_are_uploaded_sixteen_mebibytes_a_frame() {
    // Five textures of 5,592,404 bytes each: 1024 x 1024 chains, or layers. Three fit in
    // what a frame uploads again.
    for (backend, size) in [(Backend::NullExtended, 1024), (Backend::Null, 4)] {
        let mut app = app_on(backend);
        let eye = camera(&mut app);
        for _ in 0..5 {
            let tex = texture(&mut app, size, size);
            material(&mut app, Some(tex));
        }
        app.update();
        let s = stats(&mut app);
        assert_eq!(
            s["texture_uploads"], 5,
            "the first time, all at once: {backend:?}: {s}"
        );
        assert_eq!(s["texture_uploads_deferred"], 0, "{backend:?}: {s}");

        look(&mut app, eye, 2);
        app.update();
        settle(&mut app);
        let s = stats(&mut app);
        assert_eq!(s["texture_evicted"], 5, "{backend:?}: {s}");
        assert_eq!(
            s["texture_uploads_deferred"], 0,
            "nothing draws them: {backend:?}: {s}"
        );

        // All five are drawn again in one frame: three return, two wait.
        look(&mut app, eye, 0);
        app.update();
        let s = stats(&mut app);
        assert_eq!(s["texture_reloads"], 3, "{backend:?}: {s}");
        assert_eq!(s["texture_uploads_deferred"], 2, "{backend:?}: {s}");
        assert_eq!(s["textures"], 3, "{backend:?}: {s}");

        app.update();
        let s = stats(&mut app);
        assert_eq!(s["texture_reloads"], 5, "{backend:?}: {s}");
        assert_eq!(s["texture_uploads_deferred"], 0, "{backend:?}: {s}");
        assert_eq!(s["textures"], 5, "{backend:?}: {s}");
        assert_eq!(s["texture_pinned"], 5, "{backend:?}: {s}");
    }
}

#[test]
fn an_evicted_texture_larger_than_a_frame_uploads_again_still_returns() {
    let mut app = app();
    let eye = camera(&mut app);
    // A 2048 x 2048 chain is 22,369,620 bytes.
    for _ in 0..2 {
        let tex = texture(&mut app, 2048, 2048);
        material(&mut app, Some(tex));
    }
    app.update();
    look(&mut app, eye, 2);
    app.update();
    settle(&mut app);
    assert_eq!(stats(&mut app)["texture_evicted"], 2);

    // One a frame.
    look(&mut app, eye, 0);
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["texture_reloads"], 1, "{s}");
    assert_eq!(s["texture_uploads_deferred"], 1, "{s}");
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["texture_reloads"], 2, "{s}");
    assert_eq!(s["texture_uploads_deferred"], 0, "{s}");
}

#[test]
fn a_texture_whose_upload_fails_holds_no_texture_index() {
    let mut app = app();
    // Wider than the device allows, so its GPU texture cannot be made.
    let wide = texture(&mut app, 8193, 1);
    let mat = material(&mut app, Some(wide));
    app.update();
    let s = stats(&mut app);
    assert!(s["error"].as_str().unwrap().contains("exceeds"), "{s}");

    // The frames after it draw, and count no texture.
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["error"], Value::Null, "{s}");
    assert_eq!(s["textures"], 0, "{s}");
    assert_eq!(s["texture_bytes"], 0, "{s}");

    // A texture named afterwards is uploaded as usual.
    let tex = texture(&mut app, 4, 4);
    app.registry
        .get_mut::<Material>(mat)
        .unwrap()
        .base_color_tex = Some(tex);
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["error"], Value::Null, "{s}");
    assert_eq!(s["textures"], 1, "{s}");
}

#[test]
fn the_ram_chain_is_a_resource_too() {
    let mut app = app();
    no_idle_eviction(&mut app);
    let tex = texture(&mut app, 4, 4);
    material(&mut app, Some(tex));
    app.update();
    let s = app.invoke("resource.stats", json!({})).unwrap();
    // A 4 x 4 RGBA8 chain is 4*4*4 + 2*2*4 + 1*1*4 bytes.
    assert_eq!(s["ram"]["bytes"], 84, "{s}");
    assert_eq!(s["ram"]["entries"], 1);
    // Kept for the next upload, not held: the RAM policy decides how long.
    assert_eq!(s["ram"]["pinned"], 0);
}

#[test]
fn resident_textures_do_not_keep_the_ram_cache_over_its_budget() {
    let mut app = app();
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    {
        let settings = app.registry.get_mut::<ResourceSettings>(singleton).unwrap();
        settings.idle_ms = 0;
        settings.ram_budget_mb = 1;
    }
    // Four 256 x 256 chains are 1,398,096 bytes.
    for _ in 0..4 {
        let tex = texture(&mut app, 256, 256);
        material(&mut app, Some(tex));
    }
    app.update();
    advance_clock(&app.registry, 1_050);
    app.update();
    let s = app.invoke("resource.stats", json!({})).unwrap();
    assert!(s["ram"]["bytes"].as_u64().unwrap() <= 1 << 20, "{s}");
    assert_eq!(stats(&mut app)["textures"], 4, "all still on the GPU");
}

#[test]
fn unloading_the_renderer_leaves_nothing_pinned_in_the_ram_cache() {
    let mut app = app();
    let tex = texture(&mut app, 4, 4);
    material(&mut app, Some(tex));
    app.update();
    app.disable_module(RENDERER).unwrap();
    let s = app.invoke("resource.stats", json!({})).unwrap();
    assert_eq!(s["ram"]["pinned"], 0, "{s}");
}

#[test]
fn a_chain_uploaded_long_after_the_resource_module_loaded_is_not_idle_at_once() {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(ResourceModule::default()).unwrap();
    advance_clock(&app.registry, 300);
    app.add_module(RendererModule::new(RendererConfig {
        target: Target::Offscreen {
            width: 8,
            height: 8,
        },
        backend: Backend::NullExtended,
        ..RendererConfig::default()
    }))
    .unwrap();
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    app.registry
        .get_mut::<ResourceSettings>(singleton)
        .unwrap()
        .idle_ms = 250;
    let tex = texture(&mut app, 4, 4);
    material(&mut app, Some(tex));
    app.update();
    app.update();
    let s = app.invoke("resource.stats", json!({})).unwrap();
    assert_eq!(s["ram"]["entries"], 1, "{s}");
    assert_eq!(s["ram"]["evicted"], 0, "{s}");
}

#[test]
fn a_shortened_idle_time_shortens_the_wait_for_the_next_sweep() {
    let mut app = app();
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    app.registry
        .get_mut::<ResourceSettings>(singleton)
        .unwrap()
        .idle_ms = 0;
    let tex = texture(&mut app, 4, 4);
    let mat = material(&mut app, Some(tex));
    // Swept with idle eviction off: the next sweep would be a second away.
    app.update();
    app.registry
        .get_mut::<ResourceSettings>(singleton)
        .unwrap()
        .idle_ms = 1;
    app.registry
        .get_mut::<Material>(mat)
        .unwrap()
        .base_color_tex = None;
    settle(&mut app);
    settle(&mut app);
    assert_eq!(stats(&mut app)["texture_evicted"], 1);
}

#[test]
fn a_texture_is_uploaded_when_a_material_first_names_it() {
    let mut app = app();
    no_idle_eviction(&mut app);
    // An image only the UI shows, or one waiting for its material, holds nothing here.
    let tex = texture(&mut app, 4, 4);
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["texture_uploads"], 0, "{s}");
    assert_eq!(s["texture_bytes"], 0, "{s}");
    assert_eq!(
        app.invoke("resource.stats", json!({})).unwrap()["ram"]["entries"],
        0
    );

    let mat = material(&mut app, None);
    app.update();
    assert_eq!(stats(&mut app)["texture_uploads"], 0);
    app.registry
        .get_mut::<Material>(mat)
        .unwrap()
        .base_color_tex = Some(tex);
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["texture_uploads"], 1, "{s}");
    assert!(s["texture_bytes"].as_u64().unwrap() > 0, "{s}");
}

#[test]
fn texels_that_arrive_after_a_material_named_their_texture_are_uploaded() {
    let mut app = app();
    let tex = app.registry.spawn((luna_renderer::Texture {
        width: 2,
        height: 2,
    },));
    material(&mut app, Some(tex));
    app.update();
    assert_eq!(stats(&mut app)["texture_uploads"], 0);
    let blob = app.registry.register_blob(luna_renderer::PIXELS_BLOB);
    app.registry.set_blob(tex, blob, vec![9; 16]);
    app.update();
    assert_eq!(stats(&mut app)["texture_uploads"], 1);
}

#[test]
fn the_budget_evicts_the_least_recently_used_unpinned_textures() {
    let mut app = app();
    // 1 MiB of VRAM, no idle eviction: only the budget can evict.
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    {
        let settings = app.registry.get_mut::<ResourceSettings>(singleton).unwrap();
        settings.idle_ms = 0;
        settings.vram_budget_mb = 1;
    }
    let mut materials = Vec::new();
    for _ in 0..4 {
        let tex = texture(&mut app, 256, 256);
        materials.push(material(&mut app, Some(tex)));
    }
    advance_clock(&app.registry, 1_050);
    app.update();
    // Everything a material names is pinned: over budget, but nothing can go.
    let s = stats(&mut app);
    assert!(s["texture_bytes"].as_u64().unwrap() > 1 << 20, "{s}");
    assert_eq!(s["texture_over_budget"], true, "{s}");
    assert_eq!(s["texture_evicted"], 0, "{s}");

    // Two materials go: their textures are the oldest unpinned entries.
    app.registry.despawn(materials[0]);
    app.registry.despawn(materials[1]);
    advance_clock(&app.registry, 1_050);
    app.update();
    let s = stats(&mut app);
    // Four 256 x 256 chains are 1,398,096 bytes; one eviction brings them under 1 MiB.
    assert_eq!(s["texture_evicted"], 1, "{s}");
    assert_eq!(s["texture_evicted_budget"], 1, "{s}");
    assert_eq!(s["texture_pinned"], 2, "{s}");
    assert!(s["texture_bytes"].as_u64().unwrap() <= 1 << 20, "{s}");
    assert_eq!(s["texture_over_budget"], false, "{s}");
    assert_eq!(s["textures"], 3, "{s}");
}

#[test]
fn an_upload_over_the_budget_evicts_an_unused_texture_in_the_same_frame() {
    let mut app = app();
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    {
        let settings = app.registry.get_mut::<ResourceSettings>(singleton).unwrap();
        settings.idle_ms = 0;
        settings.vram_budget_mb = 1;
    }
    // Three 256 x 256 chains are 1,048,572 bytes: four bytes under 1 MiB.
    let mut materials = Vec::new();
    for _ in 0..3 {
        let tex = texture(&mut app, 256, 256);
        materials.push(material(&mut app, Some(tex)));
    }
    app.update();
    app.registry.despawn(materials[0]);
    app.update();
    assert_eq!(stats(&mut app)["texture_evicted"], 0, "under budget");

    // A fourth takes the cache over its budget: the one nothing names goes now, not a sweep
    // interval later.
    let tex = texture(&mut app, 256, 256);
    material(&mut app, Some(tex));
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["texture_evicted"], 1, "{s}");
    assert_eq!(s["texture_over_budget"], false, "{s}");
    assert_eq!(s["textures"], 3, "{s}");
}

#[test]
fn the_budget_evicts_the_texture_let_go_longest_ago() {
    let mut app = app();
    // No idle eviction and no budget yet: nothing is evicted while the materials go.
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    {
        let settings = app.registry.get_mut::<ResourceSettings>(singleton).unwrap();
        settings.idle_ms = 0;
        settings.vram_budget_mb = 0;
    }
    let mut textures = Vec::new();
    let mut materials = Vec::new();
    for _ in 0..4 {
        let tex = texture(&mut app, 256, 256);
        textures.push(tex);
        materials.push(material(&mut app, Some(tex)));
    }
    let sweep = |app: &mut App| {
        advance_clock(&app.registry, 1_050);
        app.update();
    };
    app.update();
    sweep(&mut app);
    // The second texture is let go first, the first one a sweep later.
    app.registry.despawn(materials[1]);
    sweep(&mut app);
    app.registry.despawn(materials[0]);
    sweep(&mut app);
    assert_eq!(stats(&mut app)["texture_evicted"], 0);

    // 1 MiB holds three of the four chains: one of the two unpinned textures has to go.
    app.registry
        .get_mut::<ResourceSettings>(singleton)
        .unwrap()
        .vram_budget_mb = 1;
    sweep(&mut app);
    let s = stats(&mut app);
    assert_eq!(s["texture_evicted"], 1, "{s}");
    assert_eq!(s["textures"], 3, "{s}");

    // It was the second: naming the first again uploads nothing.
    material(&mut app, Some(textures[0]));
    app.update();
    assert_eq!(stats(&mut app)["texture_uploads"], 4);
}

#[test]
fn changed_texels_drop_the_cached_mip_chain() {
    let mut app = app();
    no_idle_eviction(&mut app);
    let tex = texture(&mut app, 4, 4);
    let _mat = material(&mut app, Some(tex));
    app.update();
    assert_eq!(
        app.invoke("resource.stats", json!({})).unwrap()["ram"]["bytes"],
        84
    );

    // Give the entity a 2 x 2 image: the old chain must not come back.
    let blob = app.registry.register_blob(luna_renderer::PIXELS_BLOB);
    app.registry.insert(
        tex,
        (luna_renderer::Texture {
            width: 2,
            height: 2,
        },),
    );
    app.registry.set_blob(tex, blob, vec![9; 16]);
    app.update();

    let s = app.invoke("resource.stats", json!({})).unwrap();
    assert_eq!(s["ram"]["entries"], 1, "{s}");
    assert_eq!(s["ram"]["bytes"], 20, "{s}"); // 2*2*4 + 1*1*4
    let s = stats(&mut app);
    assert_eq!(s["texture_bytes"], 20);
    assert_eq!(s["texture_uploads"], 2);
}

#[test]
fn texels_changed_while_the_texture_is_evicted_drop_the_cached_mip_chain() {
    let mut app = app();
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    {
        let settings = app.registry.get_mut::<ResourceSettings>(singleton).unwrap();
        settings.idle_ms = 0;
        settings.vram_budget_mb = 1;
    }
    // Four pinned 256 x 256 textures keep the cache over 1 MiB, so the small one goes as soon
    // as nothing names it.
    const BIG: u64 = 349_524;
    for _ in 0..4 {
        let big = texture(&mut app, 256, 256);
        material(&mut app, Some(big));
    }
    let tex = texture(&mut app, 4, 4);
    let mat = material(&mut app, Some(tex));
    app.update();
    advance_clock(&app.registry, 1_050);
    app.update();
    app.registry.despawn(mat);
    advance_clock(&app.registry, 1_050);
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["texture_evicted"], 1, "{s}");
    assert_eq!(s["texture_bytes"], 4 * BIG, "{s}");

    // Its chain is still in RAM when the entity gets a 2 x 2 image and a material names it
    // again.
    let blob = app.registry.register_blob(luna_renderer::PIXELS_BLOB);
    app.registry.insert(
        tex,
        (luna_renderer::Texture {
            width: 2,
            height: 2,
        },),
    );
    app.registry.set_blob(tex, blob, vec![9; 16]);
    material(&mut app, Some(tex));
    app.update();

    let s = stats(&mut app);
    assert_eq!(s["error"], Value::Null, "{s}");
    assert_eq!(s["texture_bytes"], 4 * BIG + 20, "{s}");
    let s = app.invoke("resource.stats", json!({})).unwrap();
    assert_eq!(s["ram"]["bytes"], 4 * BIG + 20, "{s}");
}

#[test]
fn a_chain_still_in_ram_saves_building_it_for_the_next_upload() {
    let mut app = app();
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    {
        let settings = app.registry.get_mut::<ResourceSettings>(singleton).unwrap();
        settings.idle_ms = 0;
        settings.vram_budget_mb = 1;
    }
    // Four pinned 256 x 256 textures keep the VRAM cache over 1 MiB, so the small one goes as
    // soon as nothing names it; the RAM cache is far under its budget and keeps the chain.
    for _ in 0..4 {
        let big = texture(&mut app, 256, 256);
        material(&mut app, Some(big));
    }
    let tex = texture(&mut app, 4, 4);
    let mat = material(&mut app, Some(tex));
    app.update();
    app.registry
        .get_mut::<Material>(mat)
        .unwrap()
        .base_color_tex = None;
    advance_clock(&app.registry, 1_050);
    app.update();
    assert_eq!(stats(&mut app)["texture_evicted"], 1);
    let ram = |app: &mut App| app.invoke("resource.stats", json!({})).unwrap()["ram"].clone();
    let before = ram(&mut app);
    assert_eq!(before["hits"], 0, "{before}");

    app.registry
        .get_mut::<Material>(mat)
        .unwrap()
        .base_color_tex = Some(tex);
    app.update();
    assert_eq!(stats(&mut app)["texture_uploads"], 6);
    let after = ram(&mut app);
    assert_eq!(after["hits"], 1, "{after}");
    assert_eq!(after["inserted"], before["inserted"], "{after}");
}

#[test]
fn the_portable_path_keeps_no_mip_chain_and_counts_the_array_layer_a_texture_fills() {
    let mut app = app_on(Backend::Null);
    no_idle_eviction(&mut app);
    let tex = texture(&mut app, 4, 4);
    material(&mut app, Some(tex));
    app.update();
    // The texels are scaled into a 1024 x 1024 layer with its mips, whatever their size, and
    // nothing ever reads a chain of the source image.
    assert_eq!(stats(&mut app)["texture_bytes"], 5_592_404);
    let s = app.invoke("resource.stats", json!({})).unwrap();
    assert_eq!(s["ram"]["entries"], 0, "{s}");
}

#[test]
fn the_portable_array_is_written_only_when_a_texture_gets_an_index() {
    let mut app = app_on(Backend::Null);
    let kept = texture(&mut app, 4, 4);
    material(&mut app, Some(kept));
    let gone = texture(&mut app, 4, 4);
    let mat = material(&mut app, Some(gone));
    let unnamed = texture(&mut app, 4, 4);
    app.update();
    assert!(stats(&mut app)["uploaded_bytes"].as_u64().unwrap() >= 2 * 5_592_404);
    app.update();
    app.update();
    assert_eq!(stats(&mut app)["uploaded_bytes"], 0, "a settled frame");

    // New texels for an image no material names.
    let blob = app.registry.register_blob(luna_renderer::PIXELS_BLOB);
    app.registry.set_blob(unnamed, blob, vec![9; 64]);
    app.update();
    assert_eq!(stats(&mut app)["uploaded_bytes"], 0);

    // An eviction: the layer stays as it is, and so do the others.
    app.registry
        .get_mut::<Material>(mat)
        .unwrap()
        .base_color_tex = None;
    app.update();
    settle(&mut app);
    settle(&mut app);
    let s = stats(&mut app);
    assert_eq!(s["texture_evicted"], 1, "{s}");
    assert_eq!(s["uploaded_bytes"], 0, "{s}");
}

/// One layer of the portable array: 1024 x 1024 with its mips.
const LAYER: u64 = 5_592_404;
/// An idle time long enough that the real time a test takes never counts.
const IDLE: u32 = 100_000;

/// A portable app with `count` textures, each named by a material of its own.
fn portable_with_textures(count: usize) -> (App, Vec<Entity>) {
    let mut app = app_on(Backend::Null);
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    app.registry
        .get_mut::<ResourceSettings>(singleton)
        .unwrap()
        .idle_ms = IDLE;
    let materials = (0..count)
        .map(|_| {
            let tex = texture(&mut app, 4, 4);
            material(&mut app, Some(tex))
        })
        .collect();
    app.update();
    (app, materials)
}

/// Stops `materials` naming their textures and lets the idle time evict them: one sweep lets
/// them go, the next evicts.
fn evict_textures_of(app: &mut App, materials: &[Entity]) {
    for &m in materials {
        app.registry.get_mut::<Material>(m).unwrap().base_color_tex = None;
    }
    for _ in 0..2 {
        advance_clock(&app.registry, u64::from(IDLE));
        app.update();
    }
}

#[test]
fn the_portable_array_is_built_smaller_once_half_its_layers_stayed_free_for_the_idle_time() {
    let (mut app, materials) = portable_with_textures(8);
    let s = stats(&mut app);
    assert_eq!(s["texture_array_layers"], 8, "{s}");
    assert_eq!(s["texture_array_bytes"], 8 * LAYER, "{s}");

    // Five of eight go, from the start, the middle and the end of the array.
    let gone = [0, 1, 2, 4, 7].map(|i| materials[i]);
    evict_textures_of(&mut app, &gone);
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["texture_evicted"], 5, "{s}");
    assert_eq!(s["textures"], 3, "{s}");
    assert_eq!(s["texture_array_bytes"], 8 * LAYER, "not at once: {s}");

    advance_clock(&app.registry, u64::from(IDLE) / 2);
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["texture_array_layers"], 8, "half the idle time: {s}");
    assert_eq!(s["uploaded_bytes"], 0, "{s}");

    // The idle time has passed: the array is built again with the three layers in use, and
    // the rows of the materials whose layers moved are written with it.
    advance_clock(&app.registry, u64::from(IDLE));
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["texture_array_layers"], 3, "{s}");
    assert_eq!(s["texture_array_bytes"], 3 * LAYER, "{s}");
    assert_eq!(s["textures"], 3, "{s}");
    let uploaded = s["uploaded_bytes"].as_u64().unwrap();
    assert!((3 * LAYER..4 * LAYER).contains(&uploaded), "{s}");

    advance_clock(&app.registry, 10 * u64::from(IDLE));
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["texture_array_layers"], 3, "{s}");
    assert_eq!(s["uploaded_bytes"], 0, "a settled frame: {s}");

    // The last ones go too: the array holds its one white texel again.
    let rest = [3, 5, 6].map(|i| materials[i]);
    evict_textures_of(&mut app, &rest);
    app.update();
    advance_clock(&app.registry, u64::from(IDLE));
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["textures"], 0, "{s}");
    assert_eq!(s["texture_array_layers"], 0, "{s}");
    assert_eq!(s["texture_array_bytes"], 4, "{s}");
}

#[test]
fn the_portable_array_is_built_smaller_without_the_evicted_textures_live_materials_name() {
    let (mut app, materials) = portable_with_textures(8);
    // Five of eight leave the view; their materials go on naming them.
    for &m in &materials[..5] {
        place(&mut app, m, BEHIND);
    }
    for _ in 0..2 {
        advance_clock(&app.registry, u64::from(IDLE));
        app.update();
    }
    let s = stats(&mut app);
    assert_eq!(s["texture_evicted"], 5, "{s}");
    assert_eq!(s["texture_array_layers"], 8, "{s}");

    // The idle time after a frame found three of the eight layers in use, the array is
    // built with those three: no row brings an evicted texture back.
    app.update();
    advance_clock(&app.registry, u64::from(IDLE));
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["texture_array_layers"], 3, "{s}");
    assert_eq!(s["textures"], 3, "{s}");
    assert_eq!(s["texture_uploads"], 8, "{s}");
    assert_eq!(s["texture_reloads"], 0, "{s}");
    let uploaded = s["uploaded_bytes"].as_u64().unwrap();
    assert!((3 * LAYER..4 * LAYER).contains(&uploaded), "{s}");
}

#[test]
fn a_texture_uploaded_after_an_eviction_takes_the_freed_layer_of_the_portable_array() {
    let (mut app, materials) = portable_with_textures(3);
    evict_textures_of(&mut app, &materials[1..2]);
    let s = stats(&mut app);
    assert_eq!(s["textures"], 2, "{s}");
    assert_eq!(s["texture_array_layers"], 3, "{s}");

    let tex = texture(&mut app, 4, 4);
    material(&mut app, Some(tex));
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["textures"], 3, "{s}");
    assert_eq!(s["texture_array_layers"], 3, "{s}");
    assert_eq!(s["texture_array_bytes"], 3 * LAYER, "{s}");
    // Its own layer is written, the two beside it are not.
    let uploaded = s["uploaded_bytes"].as_u64().unwrap();
    assert!((LAYER..2 * LAYER).contains(&uploaded), "{s}");

    // A fourth texture finds no free layer: the array grows by one.
    let tex = texture(&mut app, 4, 4);
    material(&mut app, Some(tex));
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["texture_array_layers"], 4, "{s}");
}

#[test]
fn the_portable_array_is_not_rebuilt_while_its_textures_come_and_go_around_half_its_layers() {
    let (mut app, materials) = portable_with_textures(8);
    // Four of eight in use: half, so the idle time starts to run.
    evict_textures_of(&mut app, &materials[..4]);
    app.update();
    advance_clock(&app.registry, u64::from(IDLE) / 2);
    app.update();

    // A fifth comes before the idle time is over, into a free layer, and goes again.
    let tex = texture(&mut app, 4, 4);
    let fifth = material(&mut app, Some(tex));
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["textures"], 5, "{s}");
    assert!(s["uploaded_bytes"].as_u64().unwrap() < 2 * LAYER, "{s}");
    evict_textures_of(&mut app, &[fifth]);
    app.update();
    // Half in use again, for the second time: the idle time runs from now, not from the
    // first time.
    advance_clock(&app.registry, u64::from(IDLE) / 2);
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["textures"], 4, "{s}");
    assert_eq!(s["texture_array_layers"], 8, "{s}");
    assert_eq!(s["uploaded_bytes"], 0, "{s}");

    advance_clock(&app.registry, u64::from(IDLE));
    app.update();
    assert_eq!(stats(&mut app)["texture_array_layers"], 4);

    // From here one texture comes and goes: the array grows once, to five, and stays there
    // however long four of its five layers are in use.
    for round in 0..3 {
        let tex = texture(&mut app, 4, 4);
        let extra = material(&mut app, Some(tex));
        app.update();
        let s = stats(&mut app);
        assert_eq!(s["texture_array_layers"], 5, "round {round}: {s}");
        if round > 0 {
            let uploaded = s["uploaded_bytes"].as_u64().unwrap();
            assert!(uploaded < 2 * LAYER, "round {round}: {s}");
        }
        evict_textures_of(&mut app, &[extra]);
        advance_clock(&app.registry, 10 * u64::from(IDLE));
        app.update();
        let s = stats(&mut app);
        assert_eq!(s["textures"], 4, "round {round}: {s}");
        assert_eq!(s["texture_array_layers"], 5, "round {round}: {s}");
        assert_eq!(s["uploaded_bytes"], 0, "round {round}: {s}");
    }
}

#[test]
fn without_the_resource_module_the_renderer_still_draws_and_accounts() {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(RendererModule::new(RendererConfig {
        target: Target::Offscreen {
            width: 8,
            height: 8,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    }))
    .unwrap();
    let tex = texture(&mut app, 4, 4);
    material(&mut app, Some(tex));
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["textures"], 1);
    assert_eq!(s["texture_uploads"], 1);
    assert!(s["texture_bytes"].as_u64().unwrap() > 0);
    assert!(app.invoke("resource.stats", json!({})).is_err());
}

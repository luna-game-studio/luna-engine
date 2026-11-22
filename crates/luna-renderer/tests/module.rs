//! The renderer module on the null backend: capabilities and lifecycle, no GPU needed.

use luna_app::testing::check_capabilities;
use luna_app::{App, ProjectFileChanged};
use luna_ecs::{Component, Symbol};
use luna_renderer::*;
use luna_scene::{SceneModule, Transform, Visibility};
use serde_json::{Value, json};

fn config() -> RendererConfig {
    sized_config(32, 24)
}

fn sized_config(width: u32, height: u32) -> RendererConfig {
    RendererConfig {
        target: Target::Offscreen { width, height },
        backend: Backend::Null,
        max_visible_clusters: 1024,
        max_visible_triangles: 1 << 16,
        bindless: true,
    }
}

/// A scene with a camera, a light and one sphere instance, rendered twice: the first frame makes
/// what the frames after it keep (the prefiltered sky), so the second is what a frame records.
fn scene() -> App {
    scene_sized(32, 24)
}

/// `scene` drawing into a `width` x `height` frame.
fn scene_sized(width: u32, height: u32) -> App {
    let mut app = first_frame(width, height);
    app.update();
    app
}

/// `scene_sized` after its first frame alone: the one that uploads the scene.
fn first_frame(width: u32, height: u32) -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(RendererModule::new(sized_config(width, height)))
        .unwrap();
    let mesh = sphere(&mut app);
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera::default(),
    ));
    app.registry.spawn((
        Transform::IDENTITY,
        MeshInstance {
            mesh: Some(mesh),
            material: None,
        },
    ));
    // A sun that casts no shadow: the frames these tests describe are the ones without the cascade
    // passes, and the tests of the shadow turn it on.
    app.registry.spawn((
        Transform::looking_along([0.0, 0.0, -1.0]),
        DirectionalLight {
            color: [1.0; 3],
            illuminance: 3.0,
            cast_shadows: false,
            ..DirectionalLight::default()
        },
    ));
    app.update();
    app
}

/// A mesh entity from `luna.renderer.procedural.v1` `sphere` (4 subdivisions).
fn sphere(app: &mut App) -> luna_ecs::Entity {
    let api = app.api(PROCEDURAL).unwrap();
    let made = procedural_api::sphere(&api, &mut app.registry, &SphereMesh { subdivisions: 4 });
    made.unwrap().mesh.unwrap()
}

/// The scene's one directional light, with the entity that aims it.
fn sun(app: &mut App) -> luna_ecs::Entity {
    let mut suns = vec![];
    app.registry
        .query::<(luna_ecs::Entity, &DirectionalLight)>()
        .for_each(&mut app.registry, |(e, _)| suns.push(e));
    suns[0]
}

/// Whether that light casts a shadow.
fn cast_shadows(app: &mut App, cast: bool) {
    let sun = sun(app);
    app.registry
        .get_mut::<DirectionalLight>(sun)
        .unwrap()
        .cast_shadows = cast;
}

fn mesh_of(app: &mut App) -> luna_ecs::Entity {
    let mut mesh = None;
    app.registry
        .query::<&MeshInstance>()
        .for_each(&mut app.registry, |m| mesh = m.mesh);
    mesh.unwrap()
}

#[test]
fn screenshot_can_capture_a_region_of_the_rendered_frame() {
    let mut app = scene();
    let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("screenshot-region.png");
    let shot = app
        .invoke(
            "render.screenshot",
            json!({
                "path": file,
                "region": { "x": 4, "y": 6, "width": 10, "height": 8 },
            }),
        )
        .unwrap();
    assert_eq!((&shot["width"], &shot["height"]), (&json!(10), &json!(8)));
    let png = std::fs::read(file).unwrap();
    assert_eq!(&png[16..24], &[0, 0, 0, 10, 0, 0, 0, 8]);
}

#[test]
fn a_project_screenshot_announces_the_png_it_writes() {
    let mut app = scene();
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("screenshot-project");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    app.add_module(luna_scene::AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    let channel = app.registry.channel_id(ProjectFileChanged::NAME).unwrap();
    let mut cursor = app.registry.channel_cursor(channel);
    let project_path = "captures/frame.png";
    let direct_path = root.join("direct.png");
    assert!(
        app.invoke(
            "render.screenshot",
            json!({ "path": direct_path, "project_path": project_path }),
        )
        .is_err()
    );
    assert!(!direct_path.exists());
    app.invoke("render.screenshot", json!({ "path": direct_path }))
        .unwrap();
    assert_eq!(app.registry.read_events(&mut cursor).unwrap().len(), 0);

    let args = json!({ "project_path": project_path, "no_replace": true });
    let shot = app.invoke("render.screenshot", args.clone()).unwrap();
    assert_eq!(shot["path"], project_path);
    assert_eq!(
        &std::fs::read(root.join(project_path)).unwrap()[..8],
        b"\x89PNG\r\n\x1a\n",
    );
    {
        let mut changes = app.registry.read_events(&mut cursor).unwrap();
        assert_eq!(changes.len(), 1);
        let change = changes.next().unwrap();
        let author = Symbol(u32::from_ne_bytes(change.record.try_into().unwrap()));
        assert_eq!(app.registry.symbol_name(author), Some("engine"));
        assert_eq!(
            serde_json::from_slice::<Value>(change.payload).unwrap(),
            json!({ "path": project_path, "reloaded": null }),
        );
    }

    assert!(matches!(
        app.invoke("render.screenshot", args),
        Err(luna_app::CapError::Conflict(_))
    ));
    assert_eq!(app.registry.read_events(&mut cursor).unwrap().len(), 0);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn two_apps_can_capture_without_replacing_an_existing_project_png() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("screenshot-no-replace");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut first = scene();
    let mut second = scene();
    for app in [&mut first, &mut second] {
        app.add_module(luna_scene::AssetsModule::new(root.to_str().unwrap()))
            .unwrap();
    }
    let path = "notes/note-1.png";
    first
        .invoke(
            "render.screenshot",
            json!({ "project_path": path, "no_replace": true }),
        )
        .unwrap();
    let bytes = std::fs::read(root.join(path)).unwrap();
    let crop = json!({ "x": 2, "y": 2, "width": 8, "height": 8 });
    assert!(matches!(
        second.invoke(
            "render.screenshot",
            json!({ "project_path": path, "no_replace": true, "region": crop })
        ),
        Err(luna_app::CapError::Conflict(_))
    ));
    assert_eq!(std::fs::read(root.join(path)).unwrap(), bytes);
    second
        .invoke(
            "render.screenshot",
            json!({ "project_path": path, "region": crop }),
        )
        .unwrap();
    assert_ne!(std::fs::read(root.join(path)).unwrap(), bytes);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_chunk_api_ray_uses_the_camera_and_the_rendered_target() {
    let app = scene();
    let api = app.api("luna.renderer.view.v1").unwrap();
    let cast = |point: [f32; 2]| {
        let mut input = [0; 16];
        input[8..12].copy_from_slice(&point[0].to_ne_bytes());
        input[12..16].copy_from_slice(&point[1].to_ne_bytes());
        let mut output = [0; 24];
        let status = api.call_raw(
            0,
            luna_app::ApiRegistry::Chunk(&app.registry),
            &input,
            &mut output,
        );
        assert_eq!(status, 0);
        std::array::from_fn::<_, 6, _>(|i| {
            f32::from_ne_bytes(output[i * 4..i * 4 + 4].try_into().unwrap())
        })
    };
    let center = cast([16.0, 12.0]);
    assert_eq!(&center[..3], &[0.0, 0.0, 3.0]);
    assert!(center[5] < -0.999, "{center:?}");
    let corner = cast([1.0, 1.0]);
    assert!(
        corner[3] < -0.1 && corner[4] > 0.1 && corner[5] < 0.0,
        "{corner:?}"
    );
}

#[test]
fn a_world_point_projects_to_the_rendered_view_in_pixels() {
    let app = scene();
    let api = app.api(VIEW).unwrap();
    let project = |position: [f32; 3]| {
        let mut input = [0; 24];
        for (i, value) in position.into_iter().enumerate() {
            input[8 + i * 4..12 + i * 4].copy_from_slice(&value.to_ne_bytes());
        }
        let mut output = [0; 8];
        let status = api.call_raw(
            1,
            luna_app::ApiRegistry::Chunk(&app.registry),
            &input,
            &mut output,
        );
        let point = std::array::from_fn::<_, 2, _>(|i| {
            f32::from_ne_bytes(output[i * 4..i * 4 + 4].try_into().unwrap())
        });
        (status, point)
    };
    assert_eq!(project([0.0; 3]), (0, [16.0, 12.0]));
    let (status, point) = project([0.0, 1.0, 0.0]);
    assert_eq!(status, 0);
    assert_eq!(point[0], 16.0);
    assert!(point[1] < 6.0, "{point:?}");
    assert_eq!(project([0.0, 0.0, 4.0]).0, luna_abi::status::NOT_FOUND);
}

#[test]
fn adding_a_mesh_uploads_only_that_mesh() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let mut app = first_frame(32, 24);
    let first = stats(&mut app);
    assert_eq!(
        (&first["meshes"], &first["uploaded_meshes"]),
        (&json!(1), &json!(1))
    );
    let bytes = first["uploaded_mesh_bytes"].as_u64().unwrap();
    assert!(bytes > 0);
    app.update();
    assert_eq!(stats(&mut app)["uploaded_mesh_bytes"], 0, "nothing changed");
    // A second sphere of the same size: only its bytes go to the GPU.
    sphere(&mut app);
    app.update();
    let s = stats(&mut app);
    assert_eq!(
        (&s["meshes"], &s["uploaded_meshes"]),
        (&json!(2), &json!(1))
    );
    assert_eq!(s["uploaded_mesh_bytes"], bytes);
    assert_eq!(s["mesh_pool_bytes"], 2 * bytes);
}

#[test]
fn despawning_a_mesh_frees_its_gpu_slot_for_the_next_mesh() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let mut app = scene();
    let second = sphere(&mut app);
    app.update();
    let pool = stats(&mut app)["mesh_pool_bytes"].clone();
    // The instance of the despawned mesh is no longer drawn.
    let first = mesh_of(&mut app);
    app.registry.despawn(first);
    app.update();
    let s = stats(&mut app);
    assert_eq!((&s["meshes"], &s["instances"]), (&json!(1), &json!(0)));
    // A mesh of the same size takes the freed space; the pools do not grow.
    sphere(&mut app);
    app.update();
    let s = stats(&mut app);
    assert_eq!((&s["meshes"], &s["mesh_pool_bytes"]), (&json!(2), &pool));
    assert!(app.registry.contains(second));
}

#[test]
fn an_instance_draws_once_its_mesh_arrives() {
    let mut app = scene();
    let mesh = app.registry.spawn((Mesh {},));
    app.registry.spawn((
        Transform::IDENTITY,
        MeshInstance {
            mesh: Some(mesh),
            material: None,
        },
    ));
    app.update();
    let instances =
        |app: &mut App| app.invoke("render.stats", json!({})).unwrap()["instances"].clone();
    assert_eq!(
        instances(&mut app),
        1,
        "a mesh without geometry draws nothing"
    );
    let bytes = luna_vgeo::builder::build(&luna_vgeo::builder::cube_sphere(2)).to_bytes();
    let blob = app.registry.register_blob(MESH_BLOB);
    app.registry.set_blob(mesh, blob, bytes);
    app.update();
    assert_eq!(instances(&mut app), 2);
}

#[test]
fn a_scene_without_mesh_instances_renders_frames_without_error() {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(RendererModule::new(config())).unwrap();
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera::default(),
    ));
    app.update();
    app.update();
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(
        (stats["frames"].clone(), stats["error"].clone()),
        (json!(2), json!(null))
    );
}

#[test]
fn renderer_capabilities_pass_the_capability_check() {
    check_capabilities(scene, RENDERER).unwrap();
}

#[test]
fn stats_report_the_backend_and_the_instances_of_the_last_frame() {
    let mut app = first_frame(32, 24);
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["backend"], "Null");
    assert_eq!(stats["frames"], 1);
    assert_eq!(stats["instances"], 1);
    assert_eq!(stats["lights"], 1);
    assert_eq!(stats["error"], json!(null));
}

#[test]
fn a_hidden_instance_is_not_drawn_until_it_is_shown_again() {
    let mut app = scene();
    let mut instance = None;
    app.registry
        .query::<(luna_ecs::Entity, &MeshInstance)>()
        .for_each(&mut app.registry, |(e, _)| instance = Some(e));
    let e = instance.unwrap();
    let instances =
        |app: &mut App| app.invoke("render.stats", json!({})).unwrap()["instances"].clone();
    app.registry.insert(e, (Visibility { visible: false },));
    app.update();
    assert_eq!(instances(&mut app), 0);
    app.registry.get_mut::<Visibility>(e).unwrap().visible = true;
    app.update();
    assert_eq!(instances(&mut app), 1);
}

#[test]
fn prefab_and_disabled_instances_are_not_drawn_until_the_tag_goes() {
    let mut app = scene();
    let mut instance = None;
    app.registry
        .query::<(luna_ecs::Entity, &MeshInstance)>()
        .for_each(&mut app.registry, |(e, _)| instance = Some(e));
    let e = instance.unwrap();
    let instances =
        |app: &mut App| app.invoke("render.stats", json!({})).unwrap()["instances"].clone();
    app.registry.insert(e, (luna_ecs::Disabled {},));
    app.update();
    assert_eq!(instances(&mut app), 0);
    app.registry.remove::<luna_ecs::Disabled>(e);
    app.registry.insert(e, (luna_ecs::Prefab {},));
    app.update();
    assert_eq!(instances(&mut app), 0);
    app.registry.remove::<luna_ecs::Prefab>(e);
    app.update();
    assert_eq!(instances(&mut app), 1);
}

/// `scene()` with `n - 1` more instances of its sphere, behind and beside the camera too.
#[test]
fn gpu_counts_are_unknown_on_the_null_backend_which_runs_no_shaders() {
    let mut app = scene();
    app.update();
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["backend"], json!("Null"));
    for key in [
        "visible_instances",
        "visible_clusters",
        "visible_triangles",
        "tested_clusters",
    ] {
        assert_eq!(stats[key], json!(null), "{key}");
    }
}

fn scene_with_instances(n: u32) -> App {
    let mut app = scene();
    let mesh = mesh_of(&mut app);
    for i in 1..n {
        let (x, z) = ((i % 40) as f32 - 20.0, (i / 40) as f32 * 2.0 - 20.0);
        app.registry.spawn((
            Transform::from_translation([x, 0.0, z]),
            MeshInstance {
                mesh: Some(mesh),
                material: None,
            },
        ));
    }
    app.update();
    app
}

#[test]
fn the_cpu_records_the_same_frame_for_one_and_for_a_thousand_instances() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let mut one = scene_with_instances(1);
    let mut many = scene_with_instances(1000);
    assert_eq!(stats(&mut many)["instances"], 1000);
    // The instance buffer grew, so every slot was written.
    assert_eq!(stats(&mut many)["uploaded_instances"], 1000);
    one.update();
    many.update();
    let (one, many) = (stats(&mut one), stats(&mut many));
    assert_eq!(many["uploaded_instances"], 0, "nothing changed");
    assert!(one["commands"].as_u64().unwrap() > 0);
    assert_eq!(one["commands"], many["commands"]);
}

#[test]
fn the_cpu_looks_only_at_changed_instances_however_many_are_unchanged() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    for n in [10, 2000] {
        let mut app = scene_with_instances(n);
        app.update();
        assert_eq!(
            stats(&mut app)["scanned_instances"],
            0,
            "{n}: nothing changed"
        );
        let mut instances = vec![];
        app.registry
            .query::<(luna_ecs::Entity, &MeshInstance)>()
            .for_each(&mut app.registry, |(e, _)| instances.push(e));
        app.registry
            .get_mut::<Transform>(instances[0])
            .unwrap()
            .translation[1] += 1.0;
        app.registry.despawn(instances[1]);
        app.update();
        let s = stats(&mut app);
        assert_eq!(s["scanned_instances"], 2, "{n}: one moved, one despawned");
        assert_eq!(s["instances"], n - 1);
    }
}

#[test]
fn only_changed_instances_are_uploaded() {
    let mut app = scene_with_instances(100);
    let mut moved = vec![];
    app.registry
        .query::<(luna_ecs::Entity, &MeshInstance)>()
        .for_each(&mut app.registry, |(e, _)| moved.push(e));
    for &e in &moved[..3] {
        app.registry.get_mut::<Transform>(e).unwrap().translation[1] += 1.0;
    }
    app.registry.despawn(moved[3]);
    app.update();
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["instances"], 99);
    assert_eq!(stats["uploaded_instances"], 4, "3 moved, 1 removed");
    // The moved ones once more, now that their previous transform is their current one.
    app.update();
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["uploaded_instances"], 3);
    app.update();
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["uploaded_instances"], 0);
}

fn live_passes(app: &mut App) -> Vec<String> {
    let frame = app.invoke("render.frame.describe", json!({})).unwrap();
    frame["passes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["culled"] == false)
        .map(|p| p["name"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn describe_frame_lists_the_deferred_passes_in_order() {
    let mut app = scene();
    // A 32 x 24 frame has a 16 x 12 HZB: 5 mips. The 4-subdivision sphere's BVH trees are
    // single leaves: one traversal level.
    let hzb = |prefix: &'static str| (0..5).map(move |i| format!("{prefix}_{i}"));
    let names = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let expected: Vec<String> = names(&[
        "clear",
        "instance_cull",
        "bvh_args_0",
        "bvh_0",
        "bvh_args_1",
        "cluster_cull",
        "finalize_args",
        "expand",
        "raster",
    ])
    .into_iter()
    .chain(hzb("hzb"))
    .chain(names(&[
        "instance_args_2",
        "instance_cull_2",
        "bvh_2_args_0",
        "bvh_2_0",
        "bvh_2_args_1",
        "cluster_cull_2",
        "finalize_args_2",
        "expand_2",
        "raster_2",
    ]))
    .chain(hzb("next_hzb"))
    .chain(names(&["material_resolve", "lighting", "tonemap"]))
    .collect();
    assert_eq!(live_passes(&mut app), expected);
}

#[test]
fn without_occlusion_culling_the_frame_has_one_cull_and_raster_pass() {
    let mut app = scene();
    set(&mut app, |s| s.occlusion = false);
    app.update();
    assert_eq!(
        live_passes(&mut app),
        [
            "clear",
            "instance_cull",
            "bvh_args_0",
            "bvh_0",
            "bvh_args_1",
            "cluster_cull",
            "finalize_args",
            "expand",
            "raster",
            "material_resolve",
            "lighting",
            "tonemap"
        ]
    );
}

fn settings(app: &mut App) -> RenderSettings {
    let singleton = app.registry.singleton(RENDERER);
    *app.registry.get::<RenderSettings>(singleton).unwrap()
}

fn set(app: &mut App, f: impl FnOnce(&mut RenderSettings)) {
    let singleton = app.registry.singleton(RENDERER);
    f(app.registry.get_mut::<RenderSettings>(singleton).unwrap());
}

#[test]
fn render_settings_are_a_component_on_the_renderer_singleton() {
    let mut app = scene();
    assert_eq!(settings(&mut app), RenderSettings::default());
    assert_eq!(settings(&mut app).lod_threshold_px, 1.0);
    // A plain data edit changes what the next frame does.
    set(&mut app, |s| s.occlusion = false);
    app.update();
    assert!(!live_passes(&mut app).contains(&"raster_2".to_owned()));
}

#[test]
fn disabling_releases_the_gpu_state_and_enabling_rebuilds_it_from_the_registry() {
    let mut app = scene();
    let entities = app.registry.entity_count();
    set(&mut app, |s| s.lod_threshold_px = 3.0);

    app.disable_module(RENDERER).unwrap();
    assert!(luna_renderer::renderer_handle(&app.registry).is_none());
    assert!(app.invoke("render.stats", json!({})).is_err());
    app.update();
    assert_eq!(app.registry.entity_count(), entities);

    app.enable_module(RENDERER).unwrap();
    app.update();
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["backend"], "Null");
    assert_eq!(stats["frames"], 1, "a fresh renderer starts counting again");
    assert_eq!(
        (&stats["uploaded_meshes"], &stats["uploaded_instances"]),
        (&json!(1), &json!(1)),
        "meshes and instances are uploaded again"
    );
    assert_eq!(settings(&mut app).lod_threshold_px, 3.0);
}

#[test]
fn the_renderer_module_declares_what_it_registers() {
    luna_app::testing::check_module(scene, RENDERER).unwrap();
}

#[test]
fn a_material_draws_with_a_checker_texture_from_the_procedural_table() {
    let mut app = scene();
    let api = app.api(PROCEDURAL).unwrap();
    let input = CheckerTexture {
        size: 32,
        cells: 4,
        color_a: [1.0, 0.0, 0.0, 1.0],
        color_b: [0.0, 0.0, 1.0, 1.0],
    };
    let made = procedural_api::checker(&api, &mut app.registry, &input).unwrap();
    let texture = made.texture.unwrap();
    let pixels = app.registry.blob_id(PIXELS_BLOB).unwrap();
    let rgba = app.registry.blob(texture, pixels).unwrap();
    assert_eq!(&rgba[8 * 4..][..4], &[0, 0, 255, 255], "the next cell");
    let material = Material {
        base_color_tex: Some(texture),
        roughness: 0.3,
        ..Material::default()
    };
    let material = app.registry.spawn((material,));
    let mesh = mesh_of(&mut app);
    app.registry.spawn((
        Transform::IDENTITY,
        MeshInstance {
            mesh: Some(mesh),
            material: Some(material),
        },
    ));
    app.update();
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["error"], json!(null));
    assert_eq!(stats["textures"], 1);
    assert_eq!(
        stats["bindless"],
        json!(false),
        "the null backend has no binding arrays"
    );
}

#[test]
fn a_checker_texture_out_of_range_is_refused_and_spawns_nothing() {
    let mut app = scene();
    let api = app.api(PROCEDURAL).unwrap();
    for input in [
        CheckerTexture {
            size: 5000,
            ..CheckerTexture::default()
        },
        CheckerTexture {
            size: 4,
            cells: 5,
            ..CheckerTexture::default()
        },
    ] {
        let refused = procedural_api::checker(&api, &mut app.registry, &input);
        assert_eq!(refused.unwrap_err(), luna_abi::status::INVALID);
    }
    let mut textures = 0;
    app.registry
        .query::<&Texture>()
        .for_each(&mut app.registry, |_| textures += 1);
    assert_eq!(textures, 0);
}

/// Writes `d` into new line sets.
fn draw(app: &mut App, d: &DebugDraw) -> Vec<luna_ecs::Entity> {
    let mut sets = vec![];
    d.write(&mut app.registry, &mut sets);
    sets
}

#[test]
fn a_line_set_is_drawn_until_it_is_despawned() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let mut app = scene();
    let plain = stats(&mut app)["commands"].clone();
    // One white line from the origin to x = 1: per vertex f32 x, y, z and RGBA8.
    let vertex = |x: f32| -> Vec<u8> {
        [x, 0.0, 0.0]
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .chain([255; 4])
            .collect()
    };
    let lines: Vec<u8> = [vertex(0.0), vertex(1.0)].concat();
    let set = app.registry.spawn((LineSet {
        depth_test: true,
        cast_shadow: false,
    },));
    let blob = app.registry.blob_id(LINES_BLOB).unwrap();
    app.registry.set_blob(set, blob, lines);
    app.update();
    assert!(live_passes(&mut app).contains(&"debug_draw".to_owned()));
    assert_eq!(stats(&mut app)["debug_lines"], 1);
    // The set stays drawn until it is despawned.
    app.update();
    assert_eq!(stats(&mut app)["debug_lines"], 1);
    app.registry.despawn(set);
    app.update();
    assert!(!live_passes(&mut app).contains(&"debug_draw".to_owned()));
    assert_eq!(stats(&mut app)["commands"], plain);
}

#[test]
fn an_empty_line_set_adds_no_pass_and_no_commands() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let mut plain = scene();
    let mut empty = scene();
    empty.registry.spawn((LineSet {
        depth_test: true,
        cast_shadow: false,
    },));
    plain.update();
    empty.update();
    assert!(!live_passes(&mut empty).contains(&"debug_draw".to_owned()));
    assert_eq!(stats(&mut plain)["commands"], stats(&mut empty)["commands"]);
    assert_eq!(stats(&mut empty)["debug_lines"], 0);
}

#[test]
fn debug_geometry_draws_in_a_pass_after_tonemap_until_its_sets_are_despawned() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let mut app = scene();
    let before = stats(&mut app)["commands"].as_u64().unwrap();
    let v = [DebugDrawVertex::default(); 3];
    let batch = spawn_debug_batch(&mut app.registry, &v, &[0, 1, 2]);
    let mut d = DebugDraw::default();
    let m = glam::Mat4::IDENTITY;
    d.draw_batch(batch, m, [255; 4], DebugCull::Back, false, true);
    d.line(glam::Vec3::ZERO, glam::Vec3::X, [255; 4], false);
    d.text(glam::Vec3::ZERO, "luna", [255; 4], 0.2);
    let sets = draw(&mut app, &d);
    app.update();
    let passes = live_passes(&mut app);
    assert_eq!(&passes[passes.len() - 2..], ["tonemap", "debug_draw"]);
    let s = stats(&mut app);
    assert_eq!(
        [
            &s["debug_lines"],
            &s["debug_texts"],
            &s["debug_batch_draws"]
        ],
        [&json!(1), &json!(1), &json!(1)]
    );
    // Lines, text and the batch: one pipeline and draw each.
    assert!(s["commands"].as_u64().unwrap() > before);
    // Drawn again the next frame, until the sets go; the batch is kept.
    app.update();
    assert_eq!(stats(&mut app)["commands"], s["commands"]);
    for e in sets {
        app.registry.despawn(e);
    }
    app.update();
    assert!(!live_passes(&mut app).contains(&"debug_draw".to_owned()));
    assert_eq!(stats(&mut app)["commands"].as_u64().unwrap(), before);
    assert!(app.registry.contains(batch));
}

/// Spawns a `GpuBuffer` entity of `size` bytes for strands.
fn storage(app: &mut App, size: u32) -> luna_ecs::Entity {
    app.registry.spawn((GpuBuffer {
        size,
        usage: GpuBuffer::STORAGE,
    },))
}

/// Spawns a strand set of `segments` segments from `GpuBuffer` entities.
fn add_strands(app: &mut App, segments: u32) -> luna_ecs::Entity {
    let positions = storage(app, 12 * (segments + 1));
    let segments = storage(app, 4 * segments);
    app.registry.spawn((StrandSet {
        positions: Some(positions),
        segments: Some(segments),
        color: [0.3, 0.2, 0.1],
        width: 0.01,
        ..StrandSet::default()
    },))
}

#[test]
fn strands_draw_after_lighting_with_commands_independent_of_their_count() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let commands = |app: &mut App| stats(app)["commands"].as_u64().unwrap();
    let mut plain = scene();
    plain.update();
    assert!(!live_passes(&mut plain).contains(&"strands".to_owned()));
    let mut few = scene();
    let mut many = scene();
    add_strands(&mut few, 10);
    let set = add_strands(&mut many, 100_000);
    few.update();
    many.update();
    let passes = live_passes(&mut few);
    let at = |name: &str| passes.iter().position(|p| p == name).unwrap();
    assert_eq!(at("strands"), at("lighting") + 1);
    assert_eq!(commands(&mut few), commands(&mut many));
    assert!(commands(&mut few) > commands(&mut plain));
    let s = stats(&mut many);
    assert_eq!(
        (&s["strand_draws"], &s["strand_segments"]),
        (&json!(1), &json!(100_000))
    );
    // Sets stay until their owner despawns them.
    many.update();
    assert_eq!(stats(&mut many)["strand_segments"], 100_000);
    many.registry.despawn(set);
    many.update();
    assert_eq!(commands(&mut many), commands(&mut plain));
}

#[test]
fn strands_write_their_own_motion_right_after_they_are_drawn() {
    let mut app = scene();
    add_strands(&mut app, 8);
    app.update();
    let passes = live_passes(&mut app);
    assert!(!passes.contains(&"strand_motion".to_owned()), "{passes:?}");
    set(&mut app, |s| s.debug_view = DebugView::Velocity as u32);
    app.update();
    let passes = live_passes(&mut app);
    let at = |name: &str| passes.iter().position(|p| p == name).unwrap();
    assert_eq!(at("strand_motion"), at("strands") + 1, "{passes:?}");
}

#[test]
fn a_strand_set_skips_buffers_that_are_not_there_and_draws_once_they_are() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let mut app = scene();
    let positions = app.registry.spawn_empty();
    let segments = storage(&mut app, 4 * 8);
    app.registry.spawn((StrandSet {
        positions: Some(positions),
        segments: Some(segments),
        ..StrandSet::default()
    },));
    app.update();
    assert_eq!(stats(&mut app)["strand_draws"], 0, "no positions yet");
    let buffer = GpuBuffer {
        size: 12 * 9,
        usage: GpuBuffer::STORAGE,
    };
    app.registry.insert(positions, (buffer,));
    app.update();
    let s = stats(&mut app);
    assert_eq!(
        (&s["strand_draws"], &s["strand_segments"]),
        (&json!(1), &json!(8))
    );
    app.registry.remove::<GpuBuffer>(positions);
    app.update();
    assert_eq!(stats(&mut app)["strand_draws"], 0);
}

/// Cascade passes and atlas tile passes the last frame drew.
fn maps_drawn(app: &mut App) -> (u64, u64) {
    let stats = app.invoke("render.stats", json!({})).unwrap();
    let n = |name: &str| stats[name].as_u64().unwrap();
    (n("shadow_passes"), n("shadow_tile_passes"))
}

#[test]
fn strands_redraw_the_shadow_maps_when_they_or_their_data_change_and_none_while_still() {
    let mut app = scene();
    cast_shadows(&mut app, true);
    spot(&mut app, [0.0, 1.0, 1.0]);
    let set = add_strands(&mut app, 8);
    app.update();
    let passes = live_passes(&mut app);
    assert!(!passes.contains(&"debug_shadow".to_owned()), "{passes:?}");
    app.update();
    assert_eq!(maps_drawn(&mut app), (0, 0), "still");
    // The positions written from the CPU.
    let positions = app
        .registry
        .get::<StrandSet>(set)
        .unwrap()
        .positions
        .unwrap();
    let data = app.registry.register_blob(DATA_BLOB);
    app.registry.set_blob(positions, data, vec![0; 12 * 9]);
    app.update();
    assert_eq!(maps_drawn(&mut app), (4, 1), "positions written");
    app.update();
    assert_eq!(maps_drawn(&mut app), (0, 0), "still again");
    app.registry.get_mut::<StrandSet>(set).unwrap().width = 0.02;
    app.update();
    assert_eq!(maps_drawn(&mut app), (4, 1), "the set changed");
    app.registry.despawn(set);
    app.update();
    assert_eq!(maps_drawn(&mut app), (4, 1), "the set went");
    app.update();
    assert_eq!(maps_drawn(&mut app), (0, 0));
}

#[test]
fn a_gpu_buffer_reads_back_what_it_holds_and_other_entities_do_not() {
    let mut app = scene();
    let buffer = storage(&mut app, 8);
    let data = app.registry.register_blob(DATA_BLOB);
    app.registry
        .set_blob(buffer, data, vec![1, 2, 3, 4, 5, 6, 7, 8]);
    app.update();
    assert_eq!(
        read_gpu_buffer(&app.registry, buffer).unwrap(),
        [1, 2, 3, 4, 5, 6, 7, 8]
    );
    let other = app.registry.spawn_empty();
    assert!(read_gpu_buffer(&app.registry, other).is_err());
    assert_eq!(
        gpu_backend(&app.registry),
        Some(luna_rhi::BackendKind::Null)
    );
}

/// A dynamic mesh of `n` triangles in a row, each with its own three vertices.
fn dynamic_mesh(app: &mut App, n: u32) -> luna_ecs::Entity {
    let vertex = |x: f32, y: f32| DynamicVertex {
        position: [x, y, 0.0],
        normal: [0.0, 0.0, 1.0],
    };
    let vertices: Vec<DynamicVertex> = (0..n)
        .flat_map(|i| {
            let x = i as f32 * 1e-4;
            [vertex(x, 0.0), vertex(x + 1e-4, 0.0), vertex(x, 1e-4)]
        })
        .collect();
    let indices: Vec<u32> = (0..3 * n).collect();
    let e = app.registry.spawn((DynamicMesh { material: None },));
    set_dynamic_mesh(&mut app.registry, e, &vertices, &indices);
    e
}

#[test]
fn dynamic_meshes_draw_into_the_g_buffer_with_commands_independent_of_their_size() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let commands = |app: &mut App| stats(app)["commands"].as_u64().unwrap();
    let mut plain = scene();
    plain.update();
    assert!(!live_passes(&mut plain).contains(&"dynamic_meshes".to_owned()));
    let mut few = scene();
    let mut many = scene();
    dynamic_mesh(&mut few, 1);
    let first = dynamic_mesh(&mut many, 100_000);
    few.update();
    many.update();
    let passes = live_passes(&mut few);
    let at = |name: &str| passes.iter().position(|p| p == name).unwrap();
    assert_eq!(at("dynamic_meshes"), at("material_resolve") + 1);
    assert_eq!(at("lighting"), at("dynamic_meshes") + 1);
    assert_eq!(commands(&mut few), commands(&mut many));
    assert!(commands(&mut few) > commands(&mut plain));
    let s = stats(&mut many);
    assert_eq!(
        (&s["dynamic_meshes"], &s["dynamic_triangles"]),
        (&json!(1), &json!(100_000))
    );
    // A second mesh adds one draw's worth of commands, whatever its size.
    dynamic_mesh(&mut few, 1);
    let second = dynamic_mesh(&mut many, 50_000);
    few.update();
    many.update();
    assert_eq!(commands(&mut few), commands(&mut many));
    // Meshes stay until their owner despawns them; without any the frame is the plain one.
    many.registry.despawn(first);
    many.registry.despawn(second);
    many.update();
    assert_eq!(commands(&mut many), commands(&mut plain));
    assert!(!live_passes(&mut many).contains(&"dynamic_meshes".to_owned()));
}

#[test]
fn a_dynamic_mesh_redraws_the_shadow_maps_where_it_was_or_is_when_written_and_none_while_still() {
    let mut app = scene();
    cast_shadows(&mut app, true);
    spot(&mut app, [0.0, 1.0, 1.0]);
    let near = dynamic_mesh(&mut app, 1);
    app.update();
    app.update();
    assert_eq!(maps_drawn(&mut app), (0, 0), "still");
    // Written again by its owner: the cascades and the spot's tile both reach it.
    let vertices = |x: f32| {
        [[0.0, 0.0], [1e-4, 0.0], [0.0, 1e-4]].map(|[dx, dy]| DynamicVertex {
            position: [x + dx, dy, 0.0],
            normal: [0.0, 0.0, 1.0],
        })
    };
    set_dynamic_mesh(&mut app.registry, near, &vertices(0.0), &[0, 1, 2]);
    app.update();
    assert_eq!(maps_drawn(&mut app), (4, 1), "written where the maps reach");
    // A mesh a kilometre to the side is in no map: written, it redraws none.
    let far = app.registry.spawn((DynamicMesh { material: None },));
    set_dynamic_mesh(&mut app.registry, far, &vertices(1000.0), &[0, 1, 2]);
    app.update();
    assert_eq!(maps_drawn(&mut app), (0, 0), "came where no map reaches");
    // Moved from there into the maps, and back out: both redraw what it left or entered.
    set_dynamic_mesh(&mut app.registry, far, &vertices(0.5), &[0, 1, 2]);
    app.update();
    assert_eq!(maps_drawn(&mut app), (4, 1), "moved in");
    set_dynamic_mesh(&mut app.registry, far, &vertices(1000.0), &[0, 1, 2]);
    app.update();
    assert_eq!(maps_drawn(&mut app), (4, 1), "moved out");
    app.registry.despawn(far);
    app.update();
    assert_eq!(
        maps_drawn(&mut app),
        (0, 0),
        "went from where no map reaches"
    );
    app.registry.despawn(near);
    app.update();
    assert_eq!(maps_drawn(&mut app), (4, 1), "went from inside the maps");
}

#[test]
fn dynamic_meshes_write_their_own_motion_right_after_the_motion_pass() {
    let mut app = scene();
    set(&mut app, |s| s.debug_view = DebugView::Velocity as u32);
    app.update();
    let passes = live_passes(&mut app);
    assert!(passes.contains(&"velocity".to_owned()), "{passes:?}");
    assert!(!passes.contains(&"dynamic_motion".to_owned()), "{passes:?}");
    dynamic_mesh(&mut app, 1);
    app.update();
    let passes = live_passes(&mut app);
    let at = |name: &str| passes.iter().position(|p| p == name).unwrap();
    assert_eq!(at("dynamic_motion"), at("velocity") + 1, "{passes:?}");
}

/// A decal of the default material over the scene's sphere.
fn decal(app: &mut App) -> luna_ecs::Entity {
    app.registry.spawn((Transform::IDENTITY, Decal::default()))
}

#[test]
fn decals_paint_the_g_buffer_in_a_pass_of_their_own_with_commands_that_follow_their_count() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let commands = |app: &mut App| stats(app)["commands"].as_u64().unwrap();
    let mut plain = scene();
    plain.update();
    assert!(!live_passes(&mut plain).contains(&"decals".to_owned()));
    let mut app = scene();
    let mut all = vec![decal(&mut app)];
    app.update();
    let passes = live_passes(&mut app);
    let at = |name: &str| passes.iter().position(|p| p == name).unwrap();
    assert_eq!(at("decals"), at("material_resolve") + 1, "{passes:?}");
    assert!(at("decals") < at("lighting"), "{passes:?}");
    let one = commands(&mut app);
    all.push(decal(&mut app));
    app.update();
    let each = commands(&mut app) - one;
    all.extend((2..100).map(|_| decal(&mut app)));
    app.update();
    assert_eq!(commands(&mut app), one + 99 * each);
    assert_eq!(stats(&mut app)["decals"], 100);
    for e in all {
        app.registry.despawn(e);
    }
    app.update();
    assert_eq!(commands(&mut app), commands(&mut plain));
    assert!(!live_passes(&mut app).contains(&"decals".to_owned()));
}

#[test]
fn a_dynamic_mesh_with_an_index_past_its_vertices_is_not_drawn() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let mut app = scene();
    let e = dynamic_mesh(&mut app, 2);
    let blob = app.registry.register_blob(DYNAMIC_INDICES_BLOB);
    let bad: Vec<u8> = [0u32, 1, 6].iter().flat_map(|i| i.to_le_bytes()).collect();
    app.registry.set_blob(e, blob, bad);
    app.update();
    assert_eq!(stats(&mut app)["dynamic_meshes"], 0);
    assert!(!live_passes(&mut app).contains(&"dynamic_meshes".to_owned()));
}

#[test]
fn a_dynamic_mesh_takes_the_path_its_materials_blend_names() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let commands = |app: &mut App| stats(app)["commands"].as_u64().unwrap();
    let path = |blend: u32, alpha: f32, triangles: u32| {
        let mut app = scene();
        let e = dynamic_mesh(&mut app, triangles);
        let material = app.registry.spawn((Material {
            base_color: [1.0, 1.0, 1.0, alpha],
            blend,
            alpha_cutoff: 0.5,
            ..Material::default()
        },));
        app.registry.get_mut::<DynamicMesh>(e).unwrap().material = Some(material);
        app.update();
        app.update();
        let passes = live_passes(&mut app);
        let has = |name: &str| passes.iter().any(|p| p == name);
        let drawn = stats(&mut app)["dynamic_meshes"].as_u64().unwrap();
        let path = (has("dynamic_meshes"), has("forward"), drawn);
        (path, commands(&mut app))
    };
    let deferred = (true, false, 1);
    let forward = (false, true, 1);
    assert_eq!(path(Material::OPAQUE, 0.4, 1).0, deferred, "opaque");
    assert_eq!(path(Material::CUTOUT, 0.6, 1).0, deferred, "a cutout kept");
    assert_eq!(
        path(Material::CUTOUT, 0.4, 1).0,
        (false, false, 0),
        "a cutout under its cutoff is not drawn"
    );
    assert_eq!(path(Material::BLEND, 0.4, 1).0, forward, "blended");
    assert_eq!(path(Material::ADD, 0.4, 1).0, forward, "additive");
    // In the forward pass too a mesh is one draw, whatever its size.
    assert_eq!(
        path(Material::BLEND, 0.4, 1).1,
        path(Material::BLEND, 0.4, 100_000).1
    );
}

#[test]
fn creating_or_destroying_a_debug_batch_uploads_only_what_changed() {
    let uploaded = |app: &mut App| {
        app.invoke("render.stats", json!({})).unwrap()["debug_uploaded_batch_bytes"]
            .as_u64()
            .unwrap()
    };
    let mut app = scene();
    let v = [DebugDrawVertex::default(); 3];
    // 3 vertices of 16 bytes, 3 triangle and 6 edge indices of 4 bytes.
    const BATCH: u64 = 3 * 16 + 9 * 4;
    let mut sets = vec![];
    let mut ids = vec![];
    for n in 0..4 {
        ids.push(spawn_debug_batch(&mut app.registry, &v, &[0, 1, 2]));
        let mut d = DebugDraw::default();
        d.draw_batch(
            ids[0],
            glam::Mat4::IDENTITY,
            [255; 4],
            DebugCull::None,
            false,
            true,
        );
        d.write(&mut app.registry, &mut sets);
        app.update();
        assert_eq!(uploaded(&mut app), BATCH, "batch {n}");
    }
    // Unchanged batches upload nothing; a despawned one uploads nothing either.
    app.update();
    assert_eq!(uploaded(&mut app), 0);
    app.registry.despawn(ids[1]);
    app.update();
    assert_eq!(uploaded(&mut app), 0);
    let s = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(s["debug_batches"], 3);
}

#[test]
fn overlay_casters_redraw_the_shadow_maps_when_they_change_and_add_no_pass_of_their_own() {
    let mut app = scene();
    cast_shadows(&mut app, true);
    app.update();
    app.update();
    assert_eq!(maps_drawn(&mut app).0, 0, "still");
    let (a, b, c) = (glam::Vec3::ZERO, glam::Vec3::X, glam::Vec3::Y);
    let mut sets = vec![];
    let mut write = |app: &mut App, d: DebugDraw| {
        d.write(&mut app.registry, &mut sets);
        app.update();
        let passes = live_passes(app);
        assert!(!passes.contains(&"debug_shadow".to_owned()), "{passes:?}");
        maps_drawn(app).0
    };
    // A triangle that casts nothing redraws nothing.
    let mut d = DebugDraw::default();
    d.triangle(a, b, c, [255; 4], true);
    assert_eq!(write(&mut app, d), 0);
    let caster = |x: f32| {
        let mut d = DebugDraw::default();
        let at = glam::Vec3::new(x, 0.0, 0.0);
        d.triangle_casting_shadow(a + at, b + at, c + at, [255; 4], true);
        d
    };
    assert_eq!(write(&mut app, caster(0.0)), 4, "a caster came");
    assert_eq!(
        write(&mut app, caster(0.0)),
        0,
        "the same caster written again"
    );
    assert_eq!(write(&mut app, caster(0.5)), 4, "the caster moved");
    // A batch draw casts too, and its transform is what moves it.
    let batch = spawn_debug_batch(
        &mut app.registry,
        &[DebugDrawVertex::default(); 3],
        &[0, 1, 2],
    );
    let drawn = |x: f32| {
        let mut d = DebugDraw::default();
        let m = glam::Mat4::from_translation(glam::Vec3::new(x, 0.0, 0.0));
        d.draw_batch_casting_shadow(batch, m, [255; 4], DebugCull::None, false, true);
        d
    };
    assert_eq!(
        write(&mut app, drawn(0.0)),
        4,
        "a batch draw took the triangle's place"
    );
    assert_eq!(write(&mut app, drawn(0.0)), 0);
    assert_eq!(write(&mut app, drawn(0.5)), 4);
    // Without sets the casters are gone, once.
    assert_eq!(write(&mut app, DebugDraw::default()), 4, "the casters went");
    assert_eq!(write(&mut app, DebugDraw::default()), 0);
}

#[test]
fn the_renderer_module_documents_everything_it_registers() {
    luna_app::testing::check_docs(scene, RENDERER).unwrap();
}

#[test]
fn the_procedural_table_makes_a_sphere_mesh_and_a_checker_texture() {
    let mut app = scene();
    let api = app.api(PROCEDURAL).unwrap();
    let made = procedural_api::sphere(&api, &mut app.registry, &SphereMesh { subdivisions: 2 });
    let made = made.unwrap();
    assert_eq!((made.triangles, made.levels > 0), (48, true));
    assert!(app.registry.get::<Mesh>(made.mesh.unwrap()).is_some());
    let too_fine = SphereMesh { subdivisions: 129 };
    let refused = procedural_api::sphere(&api, &mut app.registry, &too_fine);
    assert_eq!(refused.unwrap_err(), luna_abi::status::INVALID);

    let red = [1.0, 0.0, 0.0, 1.0];
    let input = CheckerTexture {
        size: 4,
        cells: 2,
        color_a: red,
        color_b: [1.0; 4],
    };
    let t = procedural_api::checker(&api, &mut app.registry, &input).unwrap();
    let t = t.texture.unwrap();
    assert_eq!(
        app.registry.get::<Texture>(t),
        Some(&Texture {
            width: 4,
            height: 4
        })
    );
    let pixels = app.registry.blob_id(PIXELS_BLOB).unwrap();
    assert_eq!(
        &app.registry.blob(t, pixels).unwrap()[..4],
        [255, 0, 0, 255]
    );
    let grey = procedural_api::checker(&api, &mut app.registry, &CheckerTexture::default());
    let grey = grey.unwrap().texture.unwrap();
    assert_eq!(app.registry.get::<Texture>(grey).unwrap().width, 256);
}

/// The renderer's default setting group `G` on its singleton.
fn post_fx<G: luna_ecs::Component>(app: &mut App) -> &mut G {
    let singleton = app.registry.singleton(RENDERER);
    app.registry.get_mut::<G>(singleton).unwrap()
}

#[test]
fn reflections_resolve_over_frames_only_when_asked_to() {
    let mut app = scene();
    app.update();
    assert!(
        !live_passes(&mut app).iter().any(|p| p.starts_with("ssr")),
        "nothing reflects with reflections off"
    );
    post_fx::<ReflectionSettings>(&mut app).reflections = 1.0;
    app.update();
    let passes = live_passes(&mut app);
    assert!(
        passes.iter().any(|p| p == "ssr"),
        "the march runs: {passes:?}"
    );
    assert!(
        !passes.iter().any(|p| p == "ssr_resolve"),
        "one sample per frame needs no resolve: {passes:?}"
    );
    post_fx::<ReflectionSettings>(&mut app).reflection_temporal = 0.9;
    app.update();
    app.update();
    let passes = live_passes(&mut app);
    assert!(
        passes.iter().any(|p| p == "ssr_resolve"),
        "frames are averaged when asked: {passes:?}"
    );
    // The resolve sits between the march and the composite.
    let at = |name: &str| passes.iter().position(|p| p == name).unwrap();
    assert!(at("ssr_resolve") > at("ssr"));
    assert!(at("ssr_resolve") < at("ssr_add"));
}

#[test]
fn a_frame_of_opaque_materials_records_no_forward_pass() {
    let mut app = scene();
    assert!(
        !live_passes(&mut app).iter().any(|p| p == "forward"),
        "nothing to blend"
    );
}

#[test]
fn a_material_names_how_it_blends_and_how_it_is_shaded() {
    let mut registry = luna_ecs::Registry::new();
    let id = registry.register::<Material>();
    let desc = registry.component_desc(id).unwrap();
    let names = |field: &str| match &desc.fields.iter().find(|f| f.name == field).unwrap().hint {
        luna_ecs::FieldHint::Values(v) => v.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>(),
        other => panic!("{field} names no values: {other:?}"),
    };
    assert_eq!(names("blend"), ["opaque", "cutout", "blend", "add"]);
    assert_eq!(names("shading"), ["lit", "unlit", "transmitting"]);
}

#[test]
fn a_transparent_material_adds_one_forward_pass() {
    let mut app = scene();
    let mesh = mesh_of(&mut app);
    let material = app.registry.spawn((Material {
        base_color: [1.0, 1.0, 1.0, 0.5],
        blend: Material::BLEND,
        ..Material::default()
    },));
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, -1.0]),
        MeshInstance {
            mesh: Some(mesh),
            material: Some(material),
        },
    ));
    app.update();
    app.update();
    let passes = live_passes(&mut app);
    assert_eq!(
        passes.iter().filter(|p| p.as_str() == "forward").count(),
        1,
        "one forward pass for the whole frame: {passes:?}"
    );
    // It comes after the lighting pass.
    let at = |name: &str| passes.iter().position(|p| p == name).unwrap();
    assert!(at("forward") > at("lighting"));
}

/// The passes of the last frame that only see-through surfaces need.
fn transparent_passes(app: &mut App) -> Vec<String> {
    const NAMES: [&str; 9] = [
        "transparent_clear",
        "transparent_gather",
        "transparent_count",
        "transparent_sum",
        "transparent_place",
        "transparent_scatter",
        "transparent_sort",
        "behind_copy",
        "forward",
    ];
    let mut passes = live_passes(app);
    passes.retain(|p| NAMES.contains(&p.as_str()));
    passes
}

#[test]
fn the_transparent_passes_are_recorded_only_while_an_instance_is_blended() {
    let mut app = scene();
    let mesh = mesh_of(&mut app);
    // A see-through material nothing is drawn with.
    let glass = app.registry.spawn((Material {
        base_color: [1.0, 1.0, 1.0, 0.5],
        blend: Material::BLEND,
        ..Material::default()
    },));
    // A cutout whose own alpha is below 1: kept or dropped per fragment, never blended.
    let cutout = app.registry.spawn((Material {
        base_color: [1.0, 1.0, 1.0, 0.5],
        blend: Material::CUTOUT,
        alpha_cutoff: 0.3,
        ..Material::default()
    },));
    let leaf = app.registry.spawn((
        Transform::from_translation([0.0, 0.0, -1.0]),
        MeshInstance {
            mesh: Some(mesh),
            material: Some(cutout),
        },
    ));
    app.update();
    app.update();
    assert_eq!(
        transparent_passes(&mut app),
        [""; 0],
        "an unused see-through material and a cutout in use blend nothing"
    );
    // The same instance drawn with the see-through material.
    app.registry.get_mut::<MeshInstance>(leaf).unwrap().material = Some(glass);
    app.update();
    app.update();
    assert_eq!(
        transparent_passes(&mut app),
        [
            "transparent_clear",
            "transparent_gather",
            "transparent_count",
            "transparent_sum",
            "transparent_place",
            "transparent_scatter",
            "transparent_sort",
            "behind_copy",
            "forward"
        ],
        "an instance drawn with it does"
    );
    app.registry.despawn(leaf);
    app.update();
    app.update();
    assert_eq!(
        transparent_passes(&mut app),
        [""; 0],
        "and no longer once that instance is gone"
    );
}

#[test]
fn reflections_are_added_before_the_see_through_surfaces_and_the_strands_are_drawn() {
    let mut app = scene();
    let mesh = mesh_of(&mut app);
    let glass = app.registry.spawn((Material {
        base_color: [1.0, 1.0, 1.0, 0.5],
        blend: Material::BLEND,
        ..Material::default()
    },));
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, -1.0]),
        MeshInstance {
            mesh: Some(mesh),
            material: Some(glass),
        },
    ));
    add_strands(&mut app, 10);
    post_fx::<ReflectionSettings>(&mut app).reflections = 1.0;
    app.update();
    app.update();
    let passes = live_passes(&mut app);
    let at = |name: &str| passes.iter().position(|p| p == name).unwrap();
    assert!(
        at("lighting") < at("ssr") && at("ssr_add") < at("behind_copy"),
        "what the glass bends and covers already holds the reflections: {passes:?}"
    );
    assert!(
        at("ssr_add") < at("forward") && at("ssr_add") < at("strands"),
        "glass and strands are drawn over the reflections: {passes:?}"
    );
}

#[test]
fn a_frame_without_post_fx_records_no_bloom_pass() {
    let mut app = scene();
    let before = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(before["bloom_passes"], 0);
    assert!(
        !live_passes(&mut app)
            .iter()
            .any(|p| p.starts_with("bloom_")),
        "no bloom pass without bloom"
    );
}

#[test]
fn bloom_adds_its_chain_between_the_post_process_slot_and_the_tonemap() {
    // A 256 x 256 frame has a 128 x 128 bloom chain halved down to 16: 4 mips.
    let mut app = scene_sized(256, 256);
    post_fx::<BloomSettings>(&mut app).bloom_intensity = 1.0;
    app.update();
    let passes = live_passes(&mut app);
    let bloom: Vec<&String> = passes.iter().filter(|p| p.starts_with("bloom_")).collect();
    assert_eq!(
        bloom
            .iter()
            .map(|p| p.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        "bloom_bright bloom_down_1 bloom_down_2 bloom_down_3 bloom_up_2 bloom_up_1 bloom_up_0"
    );
    // The chain sits right before the tonemap and after everything the slot passes drew.
    let tonemap = passes.iter().position(|p| p == "tonemap").unwrap();
    assert_eq!(
        &passes[tonemap - bloom.len()..tonemap],
        &bloom.iter().map(|p| (*p).clone()).collect::<Vec<_>>()[..]
    );
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["bloom_passes"], 7, "bright, 3 down, 3 up");
}

#[test]
fn the_bloom_chain_of_a_large_frame_halves_all_the_way_down_to_sixteen_pixels() {
    // A 4096 x 2048 frame has a 2048 x 1024 bloom chain, whose smaller side halves from 1024 to
    // 16 in six steps: 7 mips.
    let mut app = scene_sized(4096, 2048);
    post_fx::<BloomSettings>(&mut app).bloom_intensity = 1.0;
    app.update();
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["bloom_passes"], 13, "bright, 6 down, 6 up");
}

#[test]
fn render_stats_reports_the_block_the_main_view_rendered_with() {
    let mut app = scene();
    post_fx::<ColorGradingSettings>(&mut app).saturation = 0.5;
    post_fx::<ExposureSettings>(&mut app).exposure = 1.5;
    app.update();
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["post_fx"]["saturation"], 0.5);
    assert_eq!(stats["post_fx"]["exposure"], 1.5);
    assert_eq!(stats["post_fx_volumes"], 0);
}

#[test]
fn a_volume_blends_into_the_frame_only_while_the_camera_stands_in_it() {
    let mut app = scene();
    // The scene's camera sits at z = 3.
    let settings = BloomSettings {
        bloom_intensity: 2.0,
        override_bloom_intensity: true,
        ..BloomSettings::NEUTRAL
    };
    let volume = app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        PostFxVolume {
            half_extents: [1.0; 3],
            ..PostFxVolume::default()
        },
        settings,
    ));
    app.update();
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["post_fx_volumes"], 1);
    assert_eq!(stats["post_fx"]["bloom_intensity"], 2.0);
    assert!(stats["bloom_passes"].as_u64().unwrap() > 0);
    // Moving the volume away takes the bloom chain out of the frame again.
    app.registry
        .insert(volume, (Transform::from_translation([100.0, 0.0, 0.0]),));
    app.update();
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["post_fx_volumes"], 0);
    assert_eq!(stats["post_fx"]["bloom_intensity"], 0.0);
    assert_eq!(stats["bloom_passes"], 0);
}

#[test]
fn eye_adaptation_measures_the_frame_only_while_it_is_on() {
    let mut app = scene();
    let without = live_passes(&mut app);
    assert!(!without.iter().any(|p| p == "exposure_measure"));
    post_fx::<ExposureSettings>(&mut app).auto_exposure = 1.0;
    app.update();
    let with = live_passes(&mut app);

    // The measurement and the step follow the post-process passes, and come before the tonemap
    // that reads what they adapted to.
    let at = |name: &str| with.iter().position(|p| p == name);
    let measure = at("exposure_measure").expect("a measure pass with adaptation on");
    assert_eq!(with[measure + 1], "exposure_adapt");
    assert!(at("tonemap").unwrap() > measure + 1, "{with:?}");
    post_fx::<ExposureSettings>(&mut app).auto_exposure = 0.0;
    app.update();
    assert_eq!(live_passes(&mut app), without, "off again: no extra pass");
}

#[test]
fn every_view_measures_its_own_frame_for_eye_adaptation() {
    let mut app = scene();
    let target = app.registry.spawn((GpuTexture {
        width: 32,
        height: 24,
        format: GpuTexture::RGBA8,
        usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
    },));
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera {
            target: Some(target),
            ..Camera::default()
        },
    ));
    post_fx::<ExposureSettings>(&mut app).auto_exposure = 1.0;
    app.update();
    let passes = live_passes(&mut app);
    let count = |name: &str| passes.iter().filter(|p| *p == name).count();
    assert_eq!(count("tonemap"), 2, "two views: {passes:?}");
    // Each view adapts to what it sees: a mirror in a dark room is not exposed for the bright one
    // the main camera looks at.
    assert_eq!(count("exposure_measure"), 2, "{passes:?}");
    assert_eq!(count("exposure_adapt"), 2, "{passes:?}");
}

#[test]
fn a_render_target_is_copied_for_materials_only_once_one_names_it() {
    let mut app = scene();
    let target = app.registry.spawn((GpuTexture {
        width: 32,
        height: 24,
        format: GpuTexture::RGBA8,
        usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
    },));
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera {
            target: Some(target),
            ..Camera::default()
        },
    ));
    app.update();
    let copied = |app: &mut App| live_passes(app).iter().any(|p| p == "material_layers");
    assert!(!copied(&mut app), "no material samples it");
    app.registry.spawn((Material {
        base_color_tex: Some(target),
        ..Material::default()
    },));
    app.update();
    assert!(copied(&mut app), "a material samples it");
}

#[test]
fn a_debug_view_records_none_of_the_passes_that_only_make_a_look() {
    let mut app = scene();
    post_fx::<ExposureSettings>(&mut app).auto_exposure = 1.0;
    post_fx::<AntialiasingSettings>(&mut app).antialiasing = 1;
    post_fx::<DepthOfFieldSettings>(&mut app).dof_blur = 0.05;
    post_fx::<MotionBlurSettings>(&mut app).motion_blur = 1.0 / 60.0;
    app.update();
    let look = ["dof", "motion_blur", "exposure_measure", "fxaa", "taa"];
    let lit = live_passes(&mut app);
    for pass in &look[..4] {
        assert!(lit.iter().any(|p| p == pass), "{pass} in {lit:?}");
    }
    // A debug view shows data: blurring it, smoothing it or adapting to it would show something
    // else.
    set(&mut app, |s| s.debug_view = DebugView::Normal as u32);
    app.update();
    let debug = live_passes(&mut app);
    post_fx::<AntialiasingSettings>(&mut app).antialiasing = 2;
    app.update();
    let temporal = live_passes(&mut app);
    for pass in look {
        assert!(!debug.iter().any(|p| p == pass), "{pass} in {debug:?}");
        assert!(
            !temporal.iter().any(|p| p == pass),
            "{pass} in {temporal:?}"
        );
    }
}

#[test]
fn anti_aliasing_adds_one_pass_after_the_tonemap() {
    let mut app = scene();
    let without = live_passes(&mut app);
    post_fx::<AntialiasingSettings>(&mut app).antialiasing = 1;
    app.update();
    let with = live_passes(&mut app);
    let tonemap = with.iter().position(|p| p == "tonemap").unwrap();
    assert_eq!(with[tonemap + 1], "fxaa", "right after the tonemap");
    post_fx::<AntialiasingSettings>(&mut app).antialiasing = 0;
    app.update();
    assert_eq!(live_passes(&mut app), without, "off again: no extra pass");
}

#[test]
fn depth_of_field_blurs_before_bloom_and_only_when_it_is_on() {
    let mut app = scene_sized(96, 96);
    post_fx::<BloomSettings>(&mut app).bloom_intensity = 1.0;
    app.update();
    let without = live_passes(&mut app);
    post_fx::<DepthOfFieldSettings>(&mut app).dof_blur = 0.05;
    app.update();
    let with = live_passes(&mut app);
    let dof = with.iter().position(|p| p == "dof").expect("a dof pass");
    assert_eq!(with[dof + 1], "bloom_bright", "before bloom: {with:?}");
    post_fx::<DepthOfFieldSettings>(&mut app).dof_blur = 0.0;
    app.update();
    assert_eq!(live_passes(&mut app), without, "off again: no extra pass");
}

#[test]
fn a_sun_that_sets_no_shadow_field_draws_its_cascades() {
    let mut app = scene();
    let sun = sun(&mut app);
    // Nothing but what it shines with: every shadow field is the component's default.
    *app.registry.get_mut::<DirectionalLight>(sun).unwrap() = DirectionalLight {
        color: [1.0; 3],
        illuminance: 3.0,
        ..DirectionalLight::default()
    };
    app.update();
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(
        (&stats["shadow_maps"], &stats["shadow_passes"]),
        (&json!(4), &json!(4))
    );
    let passes = live_passes(&mut app);
    assert!(passes.iter().any(|p| p == "scene_shadow"), "{passes:?}");
}

#[test]
fn shadows_add_four_depth_passes_only_while_the_sun_casts_them() {
    let mut app = scene();
    cast_shadows(&mut app, false);
    app.update();
    let without = live_passes(&mut app);
    assert!(!without.iter().any(|p| p.starts_with("scene_shadow")));
    cast_shadows(&mut app, true);
    app.update();
    let with = live_passes(&mut app);
    let first = with
        .iter()
        .position(|p| p == "scene_shadow")
        .expect("a shadow pass");
    // Four cascades, each drawn once from the sun's own list.
    assert_eq!(
        &with[first..first + 4],
        [
            "scene_shadow",
            "scene_shadow_far",
            "scene_shadow_c2",
            "scene_shadow_c3",
        ],
        "each cascade is one pass"
    );
    // The list they draw is the one the sun's cull chain just built: one pass of it, with no
    // second pass against a depth pyramid.
    let culled = with
        .iter()
        .position(|p| p == "shadow_cluster_cull")
        .expect("the sun's cluster cull");
    let expand = with.iter().position(|p| p == "shadow_expand").unwrap();
    assert!(culled < expand && expand < first, "{with:?}");
    assert!(
        !with.iter().any(|p| p == "shadow_cluster_cull_2"),
        "{with:?}"
    );
    assert!(
        with.iter().position(|p| p == "lighting").unwrap() > first + 1,
        "before the lighting that reads the map"
    );
    cast_shadows(&mut app, false);
    app.update();
    assert_eq!(live_passes(&mut app), without, "off again: no extra passes");
}

/// The passes of the sun's cull chain the last frame ran.
fn shadow_cull_passes(app: &mut App) -> Vec<String> {
    let chain = [
        "shadow_clear",
        "shadow_instance_cull",
        "shadow_cluster_cull",
    ];
    (live_passes(app).into_iter())
        .filter(|p| chain.contains(&p.as_str()) || p.starts_with("shadow_bvh"))
        .collect()
}

#[test]
fn a_frame_that_changes_nothing_runs_no_shadow_cull_and_draws_no_cascade() {
    let mut app = scene();
    cast_shadows(&mut app, true);
    app.update();
    let passes = |app: &mut App| {
        let stats = app.invoke("render.stats", json!({})).unwrap();
        (
            shadow_cull_passes(app).len(),
            stats["shadow_passes"].clone(),
        )
    };
    let (culls, drawn) = passes(&mut app);
    assert!(culls >= 3, "{:?}", live_passes(&mut app));
    assert_eq!(drawn, 4);
    app.update();
    assert_eq!(passes(&mut app), (0, json!(0)), "nothing changed");
    // A caster that moves culls and draws them again.
    let mut ball = None;
    app.registry
        .query::<(luna_ecs::Entity, &MeshInstance)>()
        .for_each(&mut app.registry, |(e, _)| ball = Some(e));
    app.registry
        .get_mut::<Transform>(ball.unwrap())
        .unwrap()
        .translation[0] = 0.5;
    app.update();
    assert_eq!(passes(&mut app), (culls, json!(4)), "a caster moved");
}

#[test]
fn a_camera_moving_within_a_shadow_texel_redraws_no_cascade() {
    let mut app = scene();
    cast_shadows(&mut app, true);
    app.update();
    app.update();
    let mut camera = None;
    app.registry
        .query::<(luna_ecs::Entity, &Camera)>()
        .for_each(&mut app.registry, |(e, _)| camera = Some(e));
    let camera = camera.unwrap();
    let drawn = |app: &mut App, to: [f32; 3]| {
        app.registry
            .get_mut::<Transform>(camera)
            .unwrap()
            .translation = to;
        app.update();
        let stats = app.invoke("render.stats", json!({})).unwrap();
        (
            stats["shadow_passes"].clone(),
            shadow_cull_passes(app).len(),
        )
    };
    // A few micrometres every way, the sun's own axis among them: far less than a texel of the
    // finest cascade, so every cascade's transform is the one the maps were drawn with.
    assert_eq!(drawn(&mut app, [2e-6, 3e-6, 3.0 - 2e-6]), (json!(0), 0));
    // A metre to the side moves every cascade.
    let (moved, culls) = drawn(&mut app, [1.0, 0.0, 3.0]);
    assert_eq!(moved, 4);
    assert!(culls >= 3);
}

/// A spot at `at` that casts as it comes, aimed at the scene's sphere.
fn spot(app: &mut App, at: [f32; 3]) -> luna_ecs::Entity {
    app.registry.spawn((
        Transform {
            translation: at,
            ..Transform::looking_along([-at[0], -at[1], -at[2]])
        },
        SpotLight {
            color: [1.0; 3],
            intensity: 10.0,
            range: 10.0,
            outer_angle: 0.5,
            ..SpotLight::default()
        },
    ))
}

/// The atlas tiles the last frame held, drew, and the casters it left without one.
fn tiles(app: &mut App) -> (u64, u64, u64) {
    let stats = app.invoke("render.stats", json!({})).unwrap();
    let n = |name: &str| {
        stats[name]
            .as_u64()
            .unwrap_or_else(|| panic!("{name}: {stats}"))
    };
    (
        n("shadow_tiles"),
        n("shadow_tile_passes"),
        n("shadow_casters_left_out"),
    )
}

/// The passes of the last frame whose names start with `prefix`.
fn passes_named(app: &mut App, prefix: &str) -> usize {
    (live_passes(app).iter())
        .filter(|p| p.starts_with(prefix))
        .count()
}

#[test]
fn each_spot_that_casts_draws_its_own_tile_and_a_still_frame_draws_none() {
    let mut app = scene();
    let atlas = |app: &mut App| {
        let frame = app.invoke("render.frame.describe", json!({})).unwrap();
        (frame["resources"].as_array().unwrap().iter())
            .any(|r| r["name"].as_str().unwrap() == "shadow_atlas")
    };
    assert_eq!(tiles(&mut app), (0, 0, 0));
    assert!(!atlas(&mut app), "no light casts: no atlas");
    let spots: Vec<_> = [-1.0, 0.0, 1.0]
        .map(|x| spot(&mut app, [x, 1.0, 1.0]))
        .into();
    app.update();
    assert_eq!(tiles(&mut app), (3, 3, 0), "a tile each, drawn");
    assert!(atlas(&mut app));
    let passes = live_passes(&mut app);
    let drawn: Vec<_> = (passes.iter().enumerate())
        .filter(|(_, p)| p.starts_with("shadow_tile"))
        .map(|(i, _)| i)
        .collect();
    let culled: Vec<_> = (passes.iter().enumerate())
        .filter(|(_, p)| *p == "tile_cluster_cull")
        .map(|(i, _)| i)
        .collect();
    let lighting = passes.iter().position(|p| p == "lighting").unwrap();
    assert_eq!((drawn.len(), culled.len()), (3, 3), "{passes:?}");
    // Each tile's casters are culled from the light's own view before the tile is drawn, and every
    // tile is drawn before the lighting reads it.
    for (cull, draw) in culled.iter().zip(&drawn) {
        assert!(cull < draw && *draw < lighting, "{passes:?}");
    }
    app.update();
    assert_eq!(tiles(&mut app), (3, 0, 0), "nothing changed");
    assert_eq!(passes_named(&mut app, "tile_"), 0);
    // A spot that turns redraws its own tile.
    app.registry.insert(
        spots[1],
        (Transform {
            translation: [0.0, 1.0, 1.0],
            ..Transform::looking_along([0.1, -1.0, -1.0])
        },),
    );
    app.update();
    assert_eq!(tiles(&mut app), (3, 1, 0), "the one light that changed");
    // A caster that moves redraws them all, as it redraws the cascades.
    let mut ball = None;
    app.registry
        .query::<(luna_ecs::Entity, &MeshInstance)>()
        .for_each(&mut app.registry, |(e, _)| ball = Some(e));
    app.registry
        .get_mut::<Transform>(ball.unwrap())
        .unwrap()
        .translation[0] = 0.25;
    app.update();
    assert_eq!(tiles(&mut app), (3, 3, 0), "a caster moved");
    // A spot that stops casting gives its tile back.
    app.registry
        .get_mut::<SpotLight>(spots[0])
        .unwrap()
        .cast_shadows = false;
    app.update();
    assert_eq!(tiles(&mut app).0, 2);
    for spot in &spots[1..] {
        app.registry
            .get_mut::<SpotLight>(*spot)
            .unwrap()
            .cast_shadows = false;
    }
    app.update();
    assert_eq!(tiles(&mut app), (0, 0, 0));
    assert!(
        !atlas(&mut app),
        "the atlas is given back with its last tile"
    );
}

#[test]
fn more_casters_than_tiles_keep_their_tiles_and_the_rest_are_counted() {
    let mut app = scene();
    for i in 0..10 {
        spot(&mut app, [i as f32 * 0.4 - 2.0, 1.0, 1.0 + i as f32 * 0.1]);
    }
    // Behind the camera and out of its reach: no view sees it, so it does not compete.
    spot(&mut app, [0.0, 0.0, 20.0]);
    app.update();
    assert_eq!(tiles(&mut app), (8, 8, 2));
    app.update();
    assert_eq!(
        tiles(&mut app),
        (8, 0, 2),
        "the same holders, nothing redrawn"
    );
    // A light that holds no tile comes and goes, moving other records in the list: no tile
    // changes hands.
    let lamp = app.registry.spawn((
        Transform::from_translation([0.0, 2.0, 0.0]),
        PointLight {
            color: [1.0; 3],
            intensity: 1.0,
            range: 5.0,
            cast_shadows: false,
            ..PointLight::default()
        },
    ));
    app.update();
    assert_eq!(tiles(&mut app), (8, 0, 2));
    app.registry.despawn(lamp);
    app.update();
    assert_eq!(tiles(&mut app), (8, 0, 2));
}

#[test]
fn a_point_light_draws_a_block_of_six_tiles_and_two_spots_fit_beside_it() {
    let mut app = scene();
    let lamp = app.registry.spawn((
        Transform::from_translation([0.0, 1.5, 1.0]),
        PointLight {
            intensity: 10.0,
            ..PointLight::default()
        },
    ));
    app.update();
    assert_eq!(tiles(&mut app), (6, 6, 0), "a face a tile, drawn");
    assert_eq!(passes_named(&mut app, "tile_cluster_cull"), 6);
    spot(&mut app, [-1.0, 1.0, 1.0]);
    spot(&mut app, [1.0, 1.0, 1.0]);
    app.update();
    assert_eq!(tiles(&mut app), (8, 2, 0), "the point keeps its six");
    // Further from the camera than the rest, so it ranks last: no tile is left for it.
    spot(&mut app, [0.0, 1.0, -4.0]);
    app.update();
    assert_eq!(tiles(&mut app), (8, 0, 1));
    // The point light moves: its six faces are drawn again, and nothing else.
    app.registry.get_mut::<Transform>(lamp).unwrap().translation[1] = 1.6;
    app.update();
    assert_eq!(tiles(&mut app), (8, 6, 1));
}

#[test]
fn the_views_of_a_frame_share_the_tiles() {
    let mut app = scene();
    spot(&mut app, [-1.0, 1.0, 1.0]);
    spot(&mut app, [1.0, 1.0, 1.0]);
    let target = app.registry.spawn((GpuTexture {
        width: 48,
        height: 24,
        format: GpuTexture::RGBA8,
        usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
    },));
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera {
            target: Some(target),
            ..Camera::default()
        },
    ));
    app.update();
    assert_eq!(tiles(&mut app), (2, 2, 0), "drawn once for both views");
    assert_eq!(passes_named(&mut app, "shadow_tile"), 2);
    assert_eq!(passes_named(&mut app, "lighting"), 2);
}

/// The pipelines each depth-only pass of the last frame set and the draws it recorded, which are
/// the shadow passes: one pair per pass, in the order they ran.
fn shadow_draws(app: &App) -> Vec<(u32, u32)> {
    use luna_rhi::Command;
    let handle = luna_renderer::renderer_handle(&app.registry).unwrap();
    let commands = handle.with(|r| r.last_commands().to_vec()).unwrap();
    let mut passes = vec![];
    let mut open = None;
    for c in &commands {
        match (c, &mut open) {
            (Command::BeginRenderPass(desc), _) => open = desc.color.is_empty().then_some((0, 0)),
            (Command::SetRenderPipeline(_), Some((pipelines, _))) => *pipelines += 1,
            (
                Command::Draw { .. }
                | Command::DrawIndexed { .. }
                | Command::DrawIndirect { .. }
                | Command::DrawIndexedIndirect { .. }
                | Command::DrawIndirectCount { .. },
                Some((_, draws)),
            ) => *draws += 1,
            (Command::EndRenderPass, _) => passes.extend(open.take()),
            _ => {}
        }
    }
    passes
}

#[test]
fn a_shadow_pass_draws_the_cutout_range_only_while_an_instance_is_cut_out() {
    let mut app = scene();
    cast_shadows(&mut app, true);
    app.update();
    // Four cascades, each drawn once.
    assert_eq!(
        shadow_draws(&app),
        [(1, 1); 4],
        "no cutout: one draw, with the depth-only pipeline"
    );
    let cutout = app.registry.spawn((Material {
        blend: Material::CUTOUT,
        alpha_cutoff: 0.5,
        ..Material::default()
    },));
    let mut instance = None;
    app.registry
        .query::<(luna_ecs::Entity, &MeshInstance)>()
        .for_each(&mut app.registry, |(e, _)| instance = Some(e));
    let instance = instance.unwrap();
    app.registry
        .get_mut::<MeshInstance>(instance)
        .unwrap()
        .material = Some(cutout);
    app.update();
    assert_eq!(
        shadow_draws(&app),
        [(2, 2); 4],
        "a cutout in use: a second draw, with the pipeline that samples its image"
    );
    app.registry.get_mut::<Material>(cutout).unwrap().blend = Material::OPAQUE;
    app.update();
    assert_eq!(shadow_draws(&app), [(1, 1); 4], "no cutout again");
}

#[test]
fn the_cascade_maps_are_held_only_while_the_sun_casts_shadows_and_start_from_nothing() {
    let mut app = scene();
    cast_shadows(&mut app, false);
    app.update();
    let held =
        |app: &mut App| app.invoke("render.stats", json!({})).unwrap()["shadow_maps"].clone();
    // The state the first cascade map enters the frame in.
    let enters = |app: &mut App| {
        let frame = app.invoke("render.frame.describe", json!({})).unwrap();
        let resources = frame["resources"].as_array().unwrap();
        let map = resources.iter().find(|r| r["name"] == "scene_shadow_map");
        map.expect("the first cascade map")["initial"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(held(&mut app), 0, "shadows off: no map is held");
    cast_shadows(&mut app, true);
    app.update();
    assert_eq!(held(&mut app), 4, "shadows on: the four cascades");
    // Nothing has been drawn into a new map, however many frames ran with the shadows off.
    assert_eq!(enters(&mut app), "Undefined");
    app.update();
    assert!(
        enters(&mut app).starts_with("ShaderRead"),
        "then it is read"
    );
    cast_shadows(&mut app, false);
    app.update();
    assert_eq!(held(&mut app), 0, "off again: the maps are given back");
    cast_shadows(&mut app, true);
    app.update();
    assert_eq!(enters(&mut app), "Undefined", "and the new ones start over");
}

/// The side of every cascade map the last frame imported, a view at a time.
fn cascade_map_sizes(app: &mut App) -> Vec<u64> {
    let frame = app.invoke("render.frame.describe", json!({})).unwrap();
    let resources = frame["resources"].as_array().unwrap();
    (resources.iter())
        .filter(|r| r["name"] == "scene_shadow_map")
        .map(|r| {
            assert_eq!(r["size"][0], r["size"][1], "a cascade map is square");
            r["size"][0].as_u64().unwrap()
        })
        .collect()
}

#[test]
fn a_view_into_a_small_texture_holds_smaller_cascade_maps_than_the_main_view() {
    let mut app = scene();
    cast_shadows(&mut app, true);
    app.update();
    let held =
        |app: &mut App| app.invoke("render.stats", json!({})).unwrap()["shadow_maps"].clone();
    assert_eq!(cascade_map_sizes(&mut app), [2048], "the main view alone");
    // A second view: a camera drawing into a texture 48 texels across.
    let target = app.registry.spawn((GpuTexture {
        width: 48,
        height: 24,
        format: GpuTexture::RGBA8,
        usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
    },));
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera {
            target: Some(target),
            ..Camera::default()
        },
    ));
    app.update();
    // Twice its longer side, rounded up to a power of two; the views of a frame are recorded with
    // the textures' first.
    assert_eq!(cascade_map_sizes(&mut app), [128, 2048]);
    assert_eq!(held(&mut app), 8, "four cascades for each view");
    // The setting is the most either holds.
    set(&mut app, |s| s.shadow_map_size = 512);
    app.update();
    assert_eq!(cascade_map_sizes(&mut app), [128, 512]);
    set(&mut app, |s| s.shadow_map_size = 64);
    app.update();
    assert_eq!(cascade_map_sizes(&mut app), [64, 64]);
    assert_eq!(held(&mut app), 8, "the old maps were given back");
}

#[test]
fn the_cascade_count_is_how_many_maps_a_view_holds_and_how_many_it_draws() {
    let mut app = scene();
    cast_shadows(&mut app, true);
    app.update();
    let held =
        |app: &mut App| app.invoke("render.stats", json!({})).unwrap()["shadow_maps"].clone();
    let drawn = |app: &mut App| -> Vec<String> {
        let passes = live_passes(app);
        (passes.into_iter())
            .filter(|p| p.starts_with("scene_shadow"))
            .collect()
    };
    for (count, passes) in [
        (2, vec!["scene_shadow", "scene_shadow_far"]),
        (1, vec!["scene_shadow"]),
        (
            3,
            vec!["scene_shadow", "scene_shadow_far", "scene_shadow_c2"],
        ),
    ] {
        set(&mut app, |s| s.shadow_cascades = count);
        app.update();
        assert_eq!(held(&mut app), count, "{count} cascades");
        // Maps of another number hold nothing yet, so the frame that makes them draws them.
        assert_eq!(drawn(&mut app), passes, "{count} cascades");
        // And only those maps are in the frame: no place past the last cascade brings its own.
        let frame = app.invoke("render.frame.describe", json!({})).unwrap();
        let maps = (frame["resources"].as_array().unwrap().iter())
            .filter(|r| r["name"].as_str().unwrap().starts_with("scene_shadow_map"))
            .count();
        assert_eq!(maps, count as usize, "{count} cascades");
    }
    // A count there is no room for is the nearest there is.
    set(&mut app, |s| s.shadow_cascades = 9);
    app.update();
    assert_eq!(held(&mut app), 4);
    set(&mut app, |s| s.shadow_cascades = 0);
    app.update();
    assert_eq!(held(&mut app), 1);
}

#[test]
fn the_sky_is_prefiltered_once_for_every_view_of_a_frame_and_only_when_it_changed() {
    let mut app = scene();
    let prefilters = |app: &mut App| {
        let passes = live_passes(app);
        passes.iter().filter(|p| *p == "sky_prefilter").count()
    };
    assert_eq!(prefilters(&mut app), 0, "the frame before made the sky");
    // A second view: a camera drawing into a texture.
    let target = app.registry.spawn((GpuTexture {
        width: 32,
        height: 24,
        format: GpuTexture::RGBA8,
        usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
    },));
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera {
            target: Some(target),
            ..Camera::default()
        },
    ));
    app.update();
    let views = live_passes(&mut app);
    assert_eq!(views.iter().filter(|p| *p == "lighting").count(), 2);
    assert_eq!(
        prefilters(&mut app),
        0,
        "nothing the sky is made of changed"
    );
    // The sun moves: the sky is made again, once for both views.
    let first = sun(&mut app);
    *app.registry.get_mut::<Transform>(first).unwrap() =
        Transform::looking_along([0.0, -1.0, -1.0]);
    app.update();
    assert_eq!(
        prefilters(&mut app),
        1,
        "the sun moved: once for both views"
    );
    // In the first view, right before the lighting that reads it.
    let passes = live_passes(&mut app);
    let at = |name: &str| passes.iter().position(|p| p == name).unwrap();
    assert_eq!(at("sky_prefilter") + 1, at("lighting"), "{passes:?}");
    app.update();
    assert_eq!(prefilters(&mut app), 0, "a still frame makes none");
    // Each of the sky's own settings makes it again.
    let sky = app.registry.spawn((Sky::default(),));
    app.update();
    assert_eq!(prefilters(&mut app), 0, "the default sky, on an entity");
    app.registry.get_mut::<Sky>(sky).unwrap().atmosphere = 1.0;
    app.update();
    assert_eq!(prefilters(&mut app), 1, "the atmosphere came on");
    app.registry.get_mut::<Sky>(sky).unwrap().cloud_coverage = 0.4;
    app.update();
    assert_eq!(prefilters(&mut app), 1, "the clouds came on");
    app.registry.get_mut::<Sky>(sky).unwrap().horizon = [0.8, 0.6, 0.4];
    app.update();
    assert_eq!(prefilters(&mut app), 1, "the horizon's colour changed");
    app.update();
    assert_eq!(prefilters(&mut app), 0);
    // The sun's disc is drawn where the sky is, not part of what is prefiltered.
    app.registry.get_mut::<Sky>(sky).unwrap().sun_disc = 0.05;
    app.update();
    assert_eq!(prefilters(&mut app), 0, "the sun's disc changed");
    // One sky a scene: a second on a later entity is not drawn while the first is there.
    let later = app.registry.spawn((Sky {
        zenith: [0.0; 3],
        ..Sky::default()
    },));
    app.update();
    assert_eq!(prefilters(&mut app), 0, "a second sky");
    app.registry.despawn(sky);
    app.update();
    assert_eq!(prefilters(&mut app), 1, "the first sky went");
    app.registry.despawn(later);
    app.update();
    assert_eq!(
        prefilters(&mut app),
        1,
        "the last sky went: the default one"
    );
    app.update();
    assert_eq!(prefilters(&mut app), 0);
    // Whether the sun casts a shadow is nothing the sky is made of.
    cast_shadows(&mut app, true);
    app.update();
    assert_eq!(prefilters(&mut app), 0, "the sun casts a shadow");
    // Another light becomes the sun: a dimmer one from elsewhere changes nothing the sky is made
    // of, and once it is the brighter of the two the sky is the one around it.
    let second = app.registry.spawn((
        Transform::looking_along([1.0, -1.0, 0.0]),
        DirectionalLight {
            illuminance: 1.0,
            ..DirectionalLight::default()
        },
    ));
    app.update();
    assert_eq!(prefilters(&mut app), 0, "a dimmer light is not the sun");
    app.registry
        .get_mut::<DirectionalLight>(second)
        .unwrap()
        .illuminance = 9.0;
    app.update();
    assert_eq!(prefilters(&mut app), 1, "another light became the sun");
    app.update();
    assert_eq!(prefilters(&mut app), 0);
    // Whether the sun casts a shadow chooses nothing: it stays the sun when it stops.
    app.registry
        .get_mut::<DirectionalLight>(second)
        .unwrap()
        .cast_shadows = false;
    app.update();
    assert_eq!(
        prefilters(&mut app),
        0,
        "the brighter light is still the sun"
    );
}

#[test]
fn a_drifting_cloud_layer_is_prefiltered_once_a_frame_while_the_clock_runs() {
    let mut app = scene();
    let prefilters = |app: &mut App| {
        let passes = live_passes(app);
        passes.iter().filter(|p| *p == "sky_prefilter").count()
    };
    // A second view, so a frame that made the sky for each of its views would show it.
    let target = app.registry.spawn((GpuTexture {
        width: 32,
        height: 24,
        format: GpuTexture::RGBA8,
        usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
    },));
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera {
            target: Some(target),
            ..Camera::default()
        },
    ));
    app.registry.spawn((Sky {
        cloud_coverage: 0.5,
        cloud_speed: 0.2,
        ..Sky::default()
    },));
    let core = app.registry.singleton(luna_ecs::CORE);
    let clock = |app: &mut App, elapsed: f64| {
        app.registry.insert(
            core,
            (luna_ecs::Time {
                delta: 0.0,
                elapsed,
                frame: 0,
            },),
        );
        app.update();
        prefilters(app)
    };
    clock(&mut app, 0.0);
    assert_eq!(clock(&mut app, 0.0), 0, "the clock stands still");
    for second in 1..4 {
        assert_eq!(
            clock(&mut app, second as f64),
            1,
            "the clouds drifted: once for both views"
        );
    }
    assert_eq!(clock(&mut app, 3.0), 0, "the clock stopped");
}

#[test]
fn a_bright_sun_that_casts_none_stays_the_sun_and_no_dimmer_light_casts_in_its_place() {
    let mut app = scene();
    let bright = sun(&mut app);
    *app.registry.get_mut::<DirectionalLight>(bright).unwrap() = DirectionalLight {
        illuminance: 9.0,
        cast_shadows: false,
        ..DirectionalLight::default()
    };
    *app.registry.get_mut::<Transform>(bright).unwrap() =
        Transform::looking_along([0.0, -1.0, -1.0]);
    app.update();
    app.update();
    // A dimmer light from elsewhere that casts. The sky is made around the sun's direction, so
    // a frame that does not make it again kept the bright one as its sun.
    app.registry.spawn((
        Transform::looking_along([1.0, -1.0, 0.0]),
        DirectionalLight {
            illuminance: 1.0,
            ..DirectionalLight::default()
        },
    ));
    app.update();
    let passes = live_passes(&mut app);
    assert!(
        !passes.iter().any(|p| p == "sky_prefilter"),
        "the sky's sun is still the bright one: {passes:?}"
    );
    assert!(
        !passes.iter().any(|p| p.starts_with("scene_shadow")),
        "no cascade is drawn: {passes:?}"
    );
    assert_eq!(
        cascade_map_sizes(&mut app),
        [0u64; 0],
        "no cascade map is held"
    );
    // Made dimmer than the other, the sun is the other one, which casts.
    app.registry
        .get_mut::<DirectionalLight>(bright)
        .unwrap()
        .illuminance = 0.5;
    app.update();
    let passes = live_passes(&mut app);
    assert!(passes.iter().any(|p| p == "sky_prefilter"), "{passes:?}");
    assert!(passes.iter().any(|p| p == "scene_shadow"), "{passes:?}");
}

#[test]
fn the_temporal_histories_are_held_only_while_their_effect_is_on() {
    let mut app = scene();
    app.update();
    let held =
        |app: &mut App| app.invoke("render.stats", json!({})).unwrap()["history_images"].clone();
    assert_eq!(held(&mut app), 0, "no temporal effect: no history is held");
    post_fx::<AntialiasingSettings>(&mut app).antialiasing = 2;
    app.update();
    assert_eq!(
        held(&mut app),
        2,
        "the two images the resolve takes turns on"
    );
    post_fx::<ReflectionSettings>(&mut app).reflections = 1.0;
    post_fx::<ReflectionSettings>(&mut app).reflection_temporal = 0.9;
    app.update();
    assert_eq!(held(&mut app), 4, "and the reflection resolve's two");
    post_fx::<AntialiasingSettings>(&mut app).antialiasing = 0;
    app.update();
    assert_eq!(
        held(&mut app),
        2,
        "antialiasing off: its history is given back"
    );
    post_fx::<ReflectionSettings>(&mut app).reflection_temporal = 0.0;
    app.update();
    assert_eq!(held(&mut app), 0, "nothing averaged: the reflections' too");
}

/// The width and height of the texture `name` of the last frame's graph; `None` when the frame
/// has no such texture.
fn texture_size(app: &mut App, name: &str) -> Option<(u64, u64)> {
    let frame = app.invoke("render.frame.describe", json!({})).unwrap();
    let resources = frame["resources"].as_array().unwrap();
    let found = resources.iter().find(|r| r["name"] == name)?;
    Some((found["size"][0].as_u64()?, found["size"][1].as_u64()?))
}

#[test]
fn a_frame_below_the_targets_size_is_scaled_up_by_the_temporal_resolve_and_by_no_pass_after_it() {
    let mut app = scene_sized(64, 48);
    set(&mut app, |s| s.render_scale = 0.5);
    post_fx::<AntialiasingSettings>(&mut app).antialiasing = 2;
    post_fx::<BloomSettings>(&mut app).bloom_intensity = 0.5;
    app.update();
    let passes = live_passes(&mut app);
    assert!(passes.iter().any(|p| p == "taa"), "{passes:?}");
    assert!(
        !passes.iter().any(|p| p == "upscale"),
        "the resolve scaled the frame up, so no pass after the tonemap does: {passes:?}"
    );
    // The frame keeps its size up to the resolve; the history and everything after it have the
    // target's.
    assert_eq!(texture_size(&mut app, "depth"), Some((32, 24)));
    assert_eq!(texture_size(&mut app, "hdr"), Some((32, 24)));
    assert_eq!(texture_size(&mut app, "taa_history"), Some((64, 48)));
    assert_eq!(texture_size(&mut app, "hdr_taa"), Some((64, 48)));
    assert_eq!(
        texture_size(&mut app, "bloom_downsample"),
        Some((32, 24)),
        "the bloom chain starts at half the target"
    );
    assert_eq!(
        texture_size(&mut app, "ldr"),
        None,
        "the tonemap writes the output itself"
    );
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats(&mut app)["history_images"], 2);

    // Sharpening is the pass after the tonemap, as it is for a frame drawn at the target's size.
    post_fx::<AntialiasingSettings>(&mut app).sharpen = 1.0;
    app.update();
    assert!(live_passes(&mut app).iter().any(|p| p == "upscale"));
    assert_eq!(texture_size(&mut app, "ldr"), Some((64, 48)));
    post_fx::<AntialiasingSettings>(&mut app).sharpen = 0.0;

    // The debug overlay tests against the scene's depth, which is as large as the frame: it gets
    // that depth at the target's size, in a frame that draws the overlay and in no other.
    assert!(!live_passes(&mut app).iter().any(|p| p == "overlay_depth"));
    let mut d = DebugDraw::default();
    d.line(glam::Vec3::ZERO, glam::Vec3::X, [255; 4], true);
    let sets = draw(&mut app, &d);
    app.update();
    let passes = live_passes(&mut app);
    assert_eq!(
        &passes[passes.len() - 3..],
        ["tonemap", "overlay_depth", "debug_draw"]
    );
    assert_eq!(texture_size(&mut app, "overlay_depth"), Some((64, 48)));
    for e in sets {
        app.registry.despawn(e);
    }

    // Every other antialiasing, and a debug view, keep the filter after the tonemap.
    for mode in [0, 1] {
        post_fx::<AntialiasingSettings>(&mut app).antialiasing = mode;
        app.update();
        let passes = live_passes(&mut app);
        assert!(passes.iter().any(|p| p == "upscale"), "mode {mode}");
        assert!(!passes.iter().any(|p| p == "taa"), "mode {mode}");
        assert_eq!(texture_size(&mut app, "ldr"), Some((32, 24)), "mode {mode}");
        assert_eq!(
            texture_size(&mut app, "bloom_downsample"),
            Some((16, 12)),
            "mode {mode}"
        );
    }
    post_fx::<AntialiasingSettings>(&mut app).antialiasing = 2;
    set(&mut app, |s| s.debug_view = DebugView::Albedo as u32);
    app.update();
    let passes = live_passes(&mut app);
    assert!(passes.iter().any(|p| p == "upscale"), "{passes:?}");
    assert!(!passes.iter().any(|p| p == "taa"), "{passes:?}");
    assert_eq!(stats(&mut app)["history_images"], 0);

    // A frame drawn at the target's size resolves as it did: nothing is scaled.
    set(&mut app, |s| {
        s.debug_view = DebugView::Lit as u32;
        s.render_scale = 1.0;
    });
    app.update();
    let passes = live_passes(&mut app);
    assert!(passes.iter().any(|p| p == "taa"), "{passes:?}");
    assert!(!passes.iter().any(|p| p == "upscale"), "{passes:?}");
    assert_eq!(texture_size(&mut app, "hdr"), Some((64, 48)));
    assert_eq!(texture_size(&mut app, "hdr_taa"), Some((64, 48)));
}

#[test]
fn the_velocity_pass_runs_only_when_something_reads_it() {
    let mut app = scene();
    let without = live_passes(&mut app);
    assert!(!without.iter().any(|p| p == "velocity"));
    // The motion view shows it.
    set(&mut app, |s| s.debug_view = DebugView::Velocity as u32);
    app.update();
    let with = live_passes(&mut app);
    assert!(with.iter().any(|p| p == "velocity"), "{with:?}");
    assert_eq!(with.iter().filter(|p| *p == "velocity").count(), 1);
    let recorded = |app: &mut App| {
        app.invoke("render.stats", json!({})).unwrap()["motion_vector_passes"].clone()
    };
    assert_eq!(recorded(&mut app), 1, "the stats count the pass");
    set(&mut app, |s| s.debug_view = DebugView::Lit as u32);
    app.update();
    assert_eq!(recorded(&mut app), 0);
    // Reflections averaged over frames reproject with it too.
    post_fx::<ReflectionSettings>(&mut app).reflections = 1.0;
    post_fx::<ReflectionSettings>(&mut app).reflection_temporal = 0.9;
    app.update();
    assert_eq!(recorded(&mut app), 1, "the resolve asked for one");
    post_fx::<ReflectionSettings>(&mut app).reflections = 0.0;
    post_fx::<ReflectionSettings>(&mut app).reflection_temporal = 0.0;
    app.update();
    assert_eq!(
        live_passes(&mut app),
        without,
        "off again: the frame it was"
    );
}

#[test]
fn motion_blur_records_its_pass_and_the_velocity_it_reads() {
    let mut app = scene();
    let without = live_passes(&mut app);
    assert!(!without.iter().any(|p| p == "motion_blur"));
    post_fx::<MotionBlurSettings>(&mut app).motion_blur = 1.0 / 60.0;
    app.update();
    let with = live_passes(&mut app);
    let blur = with
        .iter()
        .position(|p| p == "motion_blur")
        .expect("a motion blur pass");
    // It reads the velocity map, so that pass comes first.
    assert!(
        with.iter().position(|p| p == "velocity").unwrap() < blur,
        "{with:?}"
    );
    // And it runs before the tonemap reads what it wrote.
    assert!(
        with.iter().position(|p| p == "tonemap").unwrap() > blur,
        "{with:?}"
    );
    post_fx::<MotionBlurSettings>(&mut app).motion_blur = 0.0;
    app.update();
    assert_eq!(
        live_passes(&mut app),
        without,
        "off again: the frame it was"
    );
}

#[test]
fn temporal_anti_aliasing_records_its_resolve_between_bloom_and_tonemap() {
    let mut app = scene();
    let without = live_passes(&mut app);
    assert!(!without.iter().any(|p| p == "taa"));
    // Mode 2 is the temporal one; FXAA (1) is a pass after the tonemap and records no resolve.
    post_fx::<AntialiasingSettings>(&mut app).antialiasing = 2;
    app.update();
    let with = live_passes(&mut app);
    let taa = with.iter().position(|p| p == "taa").expect("a resolve");
    assert!(
        with.iter().position(|p| p == "velocity").unwrap() < taa,
        "it reprojects with the motion vectors: {with:?}"
    );
    assert!(
        with.iter().position(|p| p == "tonemap").unwrap() > taa,
        "the tonemap draws the resolved image: {with:?}"
    );
    assert!(
        !with.iter().any(|p| p == "fxaa"),
        "the temporal mode is not also the FXAA one: {with:?}"
    );
    post_fx::<AntialiasingSettings>(&mut app).antialiasing = 1;
    app.update();
    let fxaa = live_passes(&mut app);
    assert!(!fxaa.iter().any(|p| p == "taa"), "{fxaa:?}");
    assert!(fxaa.iter().any(|p| p == "fxaa"), "{fxaa:?}");
    post_fx::<AntialiasingSettings>(&mut app).antialiasing = 0;
    app.update();
    assert_eq!(
        live_passes(&mut app),
        without,
        "off again: the frame it was"
    );
}

#[test]
fn reflections_record_one_pass_between_lighting_and_the_tonemap() {
    let mut app = scene();
    let without = live_passes(&mut app);
    assert!(!without.iter().any(|p| p == "ssr"));
    post_fx::<ReflectionSettings>(&mut app).reflections = 1.0;
    app.update();
    let with = live_passes(&mut app);
    let ssr = with
        .iter()
        .position(|p| p == "ssr")
        .expect("a reflection pass");
    assert!(
        with.iter().position(|p| p == "lighting").unwrap() < ssr,
        "it reflects the lit image: {with:?}"
    );
    assert!(
        with.iter().position(|p| p == "tonemap").unwrap() > ssr,
        "{with:?}"
    );
    assert_eq!(with.iter().filter(|p| *p == "ssr").count(), 1);
    post_fx::<ReflectionSettings>(&mut app).reflections = 0.0;
    app.update();
    assert_eq!(
        live_passes(&mut app),
        without,
        "off again: the frame it was"
    );
}

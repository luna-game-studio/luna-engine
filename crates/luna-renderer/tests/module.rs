//! The renderer module on the null backend: capabilities and lifecycle, no GPU needed.

use luna_app::App;
use luna_app::testing::check_capabilities;
use luna_renderer::*;
use luna_rhi::BackendKind;
use serde_json::json;

fn config() -> RendererConfig {
    RendererConfig {
        target: Target::Offscreen {
            width: 32,
            height: 24,
        },
        backend: Backend::Null,
        max_visible_clusters: 1024,
        max_visible_triangles: 1 << 16,
    }
}

/// A scene with a camera, a light and one sphere instance, rendered once.
fn scene() -> App {
    let mut app = App::new();
    app.add_module(RendererModule::new(config())).unwrap();
    let mesh = app
        .invoke("render.add_mesh_sphere", json!({ "subdivisions": 4 }))
        .unwrap()["mesh"]
        .as_u64()
        .unwrap() as u32;
    app.world.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera::default(),
    ));
    app.world
        .spawn((Transform::IDENTITY, MeshInstance { mesh, material: 0 }));
    app.world.spawn((DirectionalLight {
        direction: [0.0, 0.0, -1.0],
        color: [1.0; 3],
        illuminance: 3.0,
    },));
    app.update();
    app
}

#[test]
fn renderer_capabilities_pass_the_capability_check() {
    check_capabilities(scene, RENDERER).unwrap();
}

#[test]
fn stats_report_the_backend_and_the_instances_of_the_last_frame() {
    let mut app = scene();
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["backend"], "Null");
    assert_eq!(stats["frames"], 1);
    assert_eq!(stats["instances"], 1);
    assert_eq!(stats["visible_instances"], 1);
    assert_eq!(stats["lights"], 1);
    assert_eq!(stats["error"], json!(null));
}

#[test]
fn an_instance_behind_the_camera_is_culled_on_the_cpu() {
    let mut app = scene();
    app.world.spawn((
        Transform::from_translation([0.0, 0.0, 10.0]),
        MeshInstance {
            mesh: 0,
            material: 0,
        },
    ));
    app.update();
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["instances"], 2);
    assert_eq!(stats["visible_instances"], 1);
}

fn live_passes(app: &mut App) -> Vec<String> {
    let frame = app.invoke("render.describe_frame", json!({})).unwrap();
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
    // A 32 x 24 frame has a 16 x 12 HZB: 5 mips.
    let hzb = |prefix: &'static str| (0..5).map(move |i| format!("{prefix}_{i}"));
    let expected: Vec<String> = ["clear", "cluster_cull", "finalize_args", "expand", "raster"]
        .map(String::from)
        .into_iter()
        .chain(hzb("hzb"))
        .chain(["cluster_cull_2", "finalize_args_2", "expand_2", "raster_2"].map(String::from))
        .chain(hzb("next_hzb"))
        .chain(["material_resolve", "lighting", "tonemap"].map(String::from))
        .collect();
    assert_eq!(live_passes(&mut app), expected);
}

#[test]
fn without_occlusion_culling_the_frame_has_one_cull_and_raster_pass() {
    let mut app = scene();
    app.invoke("render.set_occlusion", json!({ "enabled": false }))
        .unwrap();
    app.update();
    assert_eq!(
        live_passes(&mut app),
        [
            "clear",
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

#[test]
fn invalid_debug_views_and_thresholds_are_rejected() {
    let mut app = scene();
    assert!(
        app.invoke("render.set_debug_view", json!({ "view": "wireframe" }))
            .is_err()
    );
    assert!(
        app.invoke("render.set_lod_threshold", json!({ "pixels": 0 }))
            .is_err()
    );
    app.invoke("render.set_debug_view", json!({ "view": "lod" }))
        .unwrap();
    assert_eq!(
        app.world.resource::<RenderSettings>().unwrap().debug_view,
        DebugView::Lod
    );
}

#[test]
fn disabling_releases_the_gpu_state_and_enabling_recreates_it_keeping_world_data() {
    let mut app = scene();
    let entities = app.world.entity_count();
    app.invoke("render.set_lod_threshold", json!({ "pixels": 3.0 }))
        .unwrap();

    app.disable_module(RENDERER).unwrap();
    assert!(app.world.resource::<Renderer>().is_none());
    assert!(app.invoke("render.stats", json!({})).is_err());
    app.update();
    assert_eq!(app.world.entity_count(), entities);
    assert_eq!(
        app.world.resource::<RenderAssets>().unwrap().meshes().len(),
        1
    );

    app.enable_module(RENDERER).unwrap();
    let renderer = app.world.resource::<Renderer>().unwrap();
    assert_eq!(renderer.backend(), Some(BackendKind::Null));
    app.update();
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["frames"], 1, "a fresh renderer starts counting again");
    assert_eq!(stats["visible_instances"], 1, "meshes are uploaded again");
    assert_eq!(
        app.world
            .resource::<RenderSettings>()
            .unwrap()
            .lod_threshold_px,
        3.0
    );
}

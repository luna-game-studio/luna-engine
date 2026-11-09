//! The renderer module on the null backend: capabilities and lifecycle, no GPU needed.

use luna_app::App;
use luna_app::testing::check_capabilities;
use luna_renderer::*;
use luna_scene::{SceneModule, Transform, Visibility};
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
        bindless: true,
    }
}

/// A scene with a camera, a light and one sphere instance, rendered once.
fn scene() -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(RendererModule::new(config())).unwrap();
    let mesh = sphere(&mut app);
    app.world.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera::default(),
    ));
    app.world.spawn((
        Transform::IDENTITY,
        MeshInstance {
            mesh: Some(mesh),
            material: None,
        },
    ));
    app.world.spawn((DirectionalLight {
        direction: [0.0, 0.0, -1.0],
        color: [1.0; 3],
        illuminance: 3.0,
    },));
    app.update();
    app
}

/// A mesh entity from `render.mesh_sphere.create` (4 subdivisions).
fn sphere(app: &mut App) -> luna_ecs::Entity {
    let added = app.invoke("render.mesh_sphere.create", json!({ "subdivisions": 4 }));
    luna_ecs::Entity::from_bits(added.unwrap()["mesh"].as_u64().unwrap()).unwrap()
}

fn mesh_of(app: &mut App) -> luna_ecs::Entity {
    let mut mesh = None;
    app.world
        .query::<&MeshInstance>()
        .for_each(&mut app.world, |m| mesh = m.mesh);
    mesh.unwrap()
}

#[test]
fn adding_a_mesh_uploads_only_that_mesh() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let mut app = scene();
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
    app.world.despawn(first);
    app.update();
    let s = stats(&mut app);
    assert_eq!((&s["meshes"], &s["instances"]), (&json!(1), &json!(0)));
    // A mesh of the same size takes the freed space; the pools do not grow.
    sphere(&mut app);
    app.update();
    let s = stats(&mut app);
    assert_eq!((&s["meshes"], &s["mesh_pool_bytes"]), (&json!(2), &pool));
    assert!(app.world.contains(second));
}

#[test]
fn an_instance_draws_once_its_mesh_arrives() {
    let mut app = scene();
    let mesh = app.world.spawn((Mesh {},));
    app.world.spawn((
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
    let blob = app.world.register_blob(MESH_BLOB);
    app.world.set_blob(mesh, blob, bytes);
    app.update();
    assert_eq!(instances(&mut app), 2);
}

#[test]
fn a_scene_without_mesh_instances_renders_frames_without_error() {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(RendererModule::new(config())).unwrap();
    app.world.spawn((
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
    let mut app = scene();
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
    app.world
        .query::<(luna_ecs::Entity, &MeshInstance)>()
        .for_each(&mut app.world, |(e, _)| instance = Some(e));
    let e = instance.unwrap();
    let instances =
        |app: &mut App| app.invoke("render.stats", json!({})).unwrap()["instances"].clone();
    app.world.insert(e, (Visibility { visible: false },));
    app.update();
    assert_eq!(instances(&mut app), 0);
    app.world.get_mut::<Visibility>(e).unwrap().visible = true;
    app.update();
    assert_eq!(instances(&mut app), 1);
}

#[test]
fn prefab_and_disabled_instances_are_not_drawn_until_the_tag_goes() {
    let mut app = scene();
    let mut instance = None;
    app.world
        .query::<(luna_ecs::Entity, &MeshInstance)>()
        .for_each(&mut app.world, |(e, _)| instance = Some(e));
    let e = instance.unwrap();
    let instances =
        |app: &mut App| app.invoke("render.stats", json!({})).unwrap()["instances"].clone();
    app.world.insert(e, (luna_ecs::Disabled {},));
    app.update();
    assert_eq!(instances(&mut app), 0);
    app.world.remove::<luna_ecs::Disabled>(e);
    app.world.insert(e, (luna_ecs::Prefab {},));
    app.update();
    assert_eq!(instances(&mut app), 0);
    app.world.remove::<luna_ecs::Prefab>(e);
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
        app.world.spawn((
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
        app.world
            .query::<(luna_ecs::Entity, &MeshInstance)>()
            .for_each(&mut app.world, |(e, _)| instances.push(e));
        app.world
            .get_mut::<Transform>(instances[0])
            .unwrap()
            .translation[1] += 1.0;
        app.world.despawn(instances[1]);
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
    app.world
        .query::<(luna_ecs::Entity, &MeshInstance)>()
        .for_each(&mut app.world, |(e, _)| moved.push(e));
    for &e in &moved[..3] {
        app.world.get_mut::<Transform>(e).unwrap().translation[1] += 1.0;
    }
    app.world.despawn(moved[3]);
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
    app.invoke("render.occlusion.set", json!({ "enabled": false }))
        .unwrap();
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
    let singleton = app.world.singleton(RENDERER);
    *app.world.get::<RenderSettings>(singleton).unwrap()
}

#[test]
fn render_settings_are_a_component_on_the_renderer_singleton() {
    let mut app = scene();
    assert_eq!(settings(&mut app), RenderSettings::default());
    let singleton = app.world.singleton(RENDERER).to_bits();
    let got = app
        .invoke("ecs.get", json!({ "entity": singleton }))
        .unwrap();
    assert_eq!(
        got["components"]["luna-renderer::RenderSettings"]["lod_threshold_px"],
        1.0
    );
    // A plain data edit changes what the next frame does.
    let singleton = app.world.singleton(RENDERER);
    app.world
        .get_mut::<RenderSettings>(singleton)
        .unwrap()
        .occlusion = false;
    app.update();
    assert!(!live_passes(&mut app).contains(&"raster_2".to_owned()));
}

#[test]
fn invalid_debug_views_and_thresholds_are_rejected() {
    let mut app = scene();
    assert!(
        app.invoke("render.debug_view.set", json!({ "view": "wireframe" }))
            .is_err()
    );
    assert!(
        app.invoke("render.lod_threshold.set", json!({ "pixels": 0 }))
            .is_err()
    );
    app.invoke("render.debug_view.set", json!({ "view": "lod" }))
        .unwrap();
    assert_eq!(settings(&mut app).debug_view, DebugView::Lod as u32);
}

#[test]
fn disabling_releases_the_gpu_state_and_enabling_rebuilds_it_from_the_world() {
    let mut app = scene();
    let entities = app.world.entity_count();
    app.invoke("render.lod_threshold.set", json!({ "pixels": 3.0 }))
        .unwrap();

    app.disable_module(RENDERER).unwrap();
    assert!(luna_renderer::renderer_handle(&app.world).is_none());
    assert!(app.invoke("render.stats", json!({})).is_err());
    app.update();
    assert_eq!(app.world.entity_count(), entities);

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

fn entity(v: &serde_json::Value) -> luna_ecs::Entity {
    luna_ecs::Entity::from_bits(v.as_u64().unwrap()).unwrap()
}

#[test]
fn agents_build_a_textured_material_from_a_checker_texture() {
    let mut app = scene();
    let added = app
        .invoke(
            "render.checker_texture.create",
            json!({ "size": 32, "cells": 4, "colors": [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 1.0]] }),
        )
        .unwrap();
    let texture = entity(&added["texture"]);
    // Without `material` a material is spawned; with one it is changed.
    let set = app
        .invoke(
            "render.material.set",
            json!({ "base_color_tex": texture.to_bits(), "roughness": 0.3 }),
        )
        .unwrap();
    let material = entity(&set["material"]);
    app.invoke(
        "render.material.set",
        json!({ "material": material.to_bits(), "metallic": 1.0, "emissive": [0.5, 0.5, 0.5] }),
    )
    .unwrap();
    assert_eq!(
        app.world.get::<Texture>(texture),
        Some(&Texture {
            width: 32,
            height: 32
        })
    );
    let pixels = app.world.blob_id(PIXELS_BLOB).unwrap();
    let rgba = app.world.blob(texture, pixels).unwrap();
    assert_eq!(&rgba[..4], &[255, 0, 0, 255]);
    assert_eq!(&rgba[8 * 4..][..4], &[0, 0, 255, 255], "the next cell");
    assert_eq!(
        app.world.get::<Material>(material),
        Some(&Material {
            base_color_tex: Some(texture),
            roughness: 0.3,
            metallic: 1.0,
            emissive: [0.5; 3],
            ..Material::default()
        })
    );
    app.invoke(
        "render.material.set",
        json!({ "material": material.to_bits(), "base_color_tex": null }),
    )
    .unwrap();
    assert_eq!(
        app.world.get::<Material>(material).unwrap().base_color_tex,
        None
    );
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
fn invalid_textures_and_materials_are_rejected() {
    let mut app = scene();
    for args in [
        json!({ "size": 0 }),
        json!({ "size": 5000 }),
        json!({ "colors": [[1.0, 0.0, 0.0]] }),
        json!({ "colors": [[1.0, 0.0], [0.0, 0.0, 1.0]] }),
    ] {
        let result = app.invoke("render.checker_texture.create", args.clone());
        assert!(result.is_err(), "{args}");
    }
    let mesh = mesh_of(&mut app).to_bits();
    for args in [
        json!({ "material": 12345 }),
        json!({ "base_color_tex": mesh }),
        json!({ "roughness": "rough" }),
        json!({ "base_color": [1.0] }),
    ] {
        assert!(
            app.invoke("render.material.set", args.clone()).is_err(),
            "{args}"
        );
    }
    let (mut materials, mut textures) = (0, 0);
    app.world
        .query::<&Material>()
        .for_each(&mut app.world, |_| materials += 1);
    app.world
        .query::<&Texture>()
        .for_each(&mut app.world, |_| textures += 1);
    assert_eq!((materials, textures), (0, 0));
}

/// Writes `d` into new line sets.
fn draw(app: &mut App, d: &DebugDraw) -> Vec<luna_ecs::Entity> {
    let mut sets = vec![];
    d.write(&mut app.world, &mut sets);
    sets
}

#[test]
fn an_agent_draws_a_line_set_spawned_with_ecs_spawn_until_it_despawns_it() {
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
    let spawned = app.invoke(
        "ecs.spawn",
        json!({
            "components": {"luna-renderer::LineSet": {"depth_test": true}},
            "blobs": {LINES_BLOB: lines},
        }),
    );
    let set = spawned.unwrap()["entity"].clone();
    app.update();
    assert!(live_passes(&mut app).contains(&"debug_draw".to_owned()));
    assert_eq!(stats(&mut app)["debug_lines"], 1);
    // The set stays drawn until it is despawned.
    app.update();
    assert_eq!(stats(&mut app)["debug_lines"], 1);
    app.invoke("ecs.despawn", json!({"entity": set})).unwrap();
    app.update();
    assert!(!live_passes(&mut app).contains(&"debug_draw".to_owned()));
    assert_eq!(stats(&mut app)["commands"], plain);
}

#[test]
fn an_empty_line_set_adds_no_pass_and_no_commands() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let mut plain = scene();
    let mut empty = scene();
    empty.world.spawn((LineSet {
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
    let batch = spawn_debug_batch(&mut app.world, &v, &[0, 1, 2]);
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
        app.world.despawn(e);
    }
    app.update();
    assert!(!live_passes(&mut app).contains(&"debug_draw".to_owned()));
    assert_eq!(stats(&mut app)["commands"].as_u64().unwrap(), before);
    assert!(app.world.contains(batch));
}

/// Spawns a `GpuBuffer` entity of `size` bytes for strands.
fn storage(app: &mut App, size: u32) -> luna_ecs::Entity {
    app.world.spawn((GpuBuffer {
        size,
        usage: GpuBuffer::STORAGE,
    },))
}

/// Spawns a strand set of `segments` segments from `GpuBuffer` entities.
fn add_strands(app: &mut App, segments: u32) -> luna_ecs::Entity {
    let positions = storage(app, 12 * (segments + 1));
    let segments = storage(app, 4 * segments);
    app.world.spawn((StrandSet {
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
    assert_eq!(at("tonemap"), at("strands") + 1);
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
    many.world.despawn(set);
    many.update();
    assert_eq!(commands(&mut many), commands(&mut plain));
}

#[test]
fn a_strand_set_skips_buffers_that_are_not_there_and_draws_once_they_are() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let mut app = scene();
    let positions = app.world.spawn_empty();
    let segments = storage(&mut app, 4 * 8);
    app.world.spawn((StrandSet {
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
    app.world.insert(positions, (buffer,));
    app.update();
    let s = stats(&mut app);
    assert_eq!(
        (&s["strand_draws"], &s["strand_segments"]),
        (&json!(1), &json!(8))
    );
    app.world.remove::<GpuBuffer>(positions);
    app.update();
    assert_eq!(stats(&mut app)["strand_draws"], 0);
}

#[test]
fn a_gpu_buffer_reads_back_what_it_holds_and_other_entities_do_not() {
    let mut app = scene();
    let buffer = storage(&mut app, 8);
    let data = app.world.register_blob(DATA_BLOB);
    app.world
        .set_blob(buffer, data, vec![1, 2, 3, 4, 5, 6, 7, 8]);
    app.update();
    assert_eq!(
        read_gpu_buffer(&app.world, buffer).unwrap(),
        [1, 2, 3, 4, 5, 6, 7, 8]
    );
    let other = app.world.spawn_empty();
    assert!(read_gpu_buffer(&app.world, other).is_err());
    assert_eq!(gpu_backend(&app.world), Some(luna_rhi::BackendKind::Null));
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
    let e = app.world.spawn((DynamicMesh { material: None },));
    set_dynamic_mesh(&mut app.world, e, &vertices, &indices);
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
    many.world.despawn(first);
    many.world.despawn(second);
    many.update();
    assert_eq!(commands(&mut many), commands(&mut plain));
    assert!(!live_passes(&mut many).contains(&"dynamic_meshes".to_owned()));
}

#[test]
fn a_dynamic_mesh_with_an_index_past_its_vertices_is_not_drawn() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let mut app = scene();
    let e = dynamic_mesh(&mut app, 2);
    let blob = app.world.register_blob(DYNAMIC_INDICES_BLOB);
    let bad: Vec<u8> = [0u32, 1, 6].iter().flat_map(|i| i.to_le_bytes()).collect();
    app.world.set_blob(e, blob, bad);
    app.update();
    assert_eq!(stats(&mut app)["dynamic_meshes"], 0);
    assert!(!live_passes(&mut app).contains(&"dynamic_meshes".to_owned()));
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
        ids.push(spawn_debug_batch(&mut app.world, &v, &[0, 1, 2]));
        let mut d = DebugDraw::default();
        d.draw_batch(
            ids[0],
            glam::Mat4::IDENTITY,
            [255; 4],
            DebugCull::None,
            false,
            true,
        );
        d.write(&mut app.world, &mut sets);
        app.update();
        assert_eq!(uploaded(&mut app), BATCH, "batch {n}");
    }
    // Unchanged batches upload nothing; a despawned one uploads nothing either.
    app.update();
    assert_eq!(uploaded(&mut app), 0);
    app.world.despawn(ids[1]);
    app.update();
    assert_eq!(uploaded(&mut app), 0);
    let s = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(s["debug_batches"], 3);
}

#[test]
fn debug_triangles_casting_shadows_add_a_shadow_pass_before_lighting() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let mut app = scene();
    let plain = stats(&mut app)["commands"].as_u64().unwrap();
    let (a, b, c) = (glam::Vec3::ZERO, glam::Vec3::X, glam::Vec3::Y);
    let mut sets = vec![];
    // Without shadow casters there is no shadow pass.
    let mut d = DebugDraw::default();
    d.triangle(a, b, c, [255; 4], true);
    d.write(&mut app.world, &mut sets);
    app.update();
    let passes = live_passes(&mut app);
    assert!(!passes.contains(&"debug_shadow".to_owned()), "{passes:?}");
    let mut d = DebugDraw::default();
    d.triangle_casting_shadow(a, b, c, [255; 4], true);
    d.write(&mut app.world, &mut sets);
    app.update();
    let passes = live_passes(&mut app);
    let at = |name: &str| passes.iter().position(|p| p == name).unwrap();
    assert_eq!(at("debug_shadow") + 1, at("lighting"), "{passes:?}");
    // A batch draw casts too; without sets the frame is the plain frame again.
    let batch = spawn_debug_batch(&mut app.world, &[DebugDrawVertex::default(); 3], &[0, 1, 2]);
    let mut d = DebugDraw::default();
    let m = glam::Mat4::IDENTITY;
    d.draw_batch_casting_shadow(batch, m, [255; 4], DebugCull::None, true, true);
    d.write(&mut app.world, &mut sets);
    app.update();
    assert!(live_passes(&mut app).contains(&"debug_shadow".to_owned()));
    DebugDraw::default().write(&mut app.world, &mut sets);
    app.update();
    assert!(!live_passes(&mut app).contains(&"debug_shadow".to_owned()));
    assert_eq!(stats(&mut app)["commands"].as_u64().unwrap(), plain);
}

#[test]
fn shadow_casting_debug_triangles_without_a_directional_light_add_no_shadow_pass() {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(RendererModule::new(config())).unwrap();
    app.world.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera::default(),
    ));
    let (a, b, c) = (glam::Vec3::ZERO, glam::Vec3::X, glam::Vec3::Y);
    let mut d = DebugDraw::default();
    d.triangle_casting_shadow(a, b, c, [255; 4], true);
    draw(&mut app, &d);
    app.update();
    let passes = live_passes(&mut app);
    assert!(passes.contains(&"debug_draw".to_owned()), "{passes:?}");
    assert!(!passes.contains(&"debug_shadow".to_owned()), "{passes:?}");
}

#[test]
fn the_renderer_module_documents_everything_it_registers() {
    luna_app::testing::check_docs(scene, RENDERER).unwrap();
}

#[test]
fn the_procedural_table_makes_a_sphere_mesh_and_a_checker_texture() {
    let mut app = scene();
    let api = app.api(PROCEDURAL).unwrap();
    let made = procedural_api::sphere(&api, &mut app.world, &SphereMesh { subdivisions: 2 });
    let made = made.unwrap();
    assert_eq!((made.triangles, made.levels > 0), (48, true));
    assert!(app.world.get::<Mesh>(made.mesh.unwrap()).is_some());
    let too_fine = SphereMesh { subdivisions: 129 };
    let refused = procedural_api::sphere(&api, &mut app.world, &too_fine);
    assert_eq!(refused.unwrap_err(), luna_abi::status::INVALID);

    let red = [1.0, 0.0, 0.0, 1.0];
    let input = CheckerTexture {
        size: 4,
        cells: 2,
        color_a: red,
        color_b: [1.0; 4],
    };
    let t = procedural_api::checker(&api, &mut app.world, &input).unwrap();
    let t = t.texture.unwrap();
    assert_eq!(
        app.world.get::<Texture>(t),
        Some(&Texture {
            width: 4,
            height: 4
        })
    );
    let pixels = app.world.blob_id(PIXELS_BLOB).unwrap();
    assert_eq!(&app.world.blob(t, pixels).unwrap()[..4], [255, 0, 0, 255]);
    let grey = procedural_api::checker(&api, &mut app.world, &CheckerTexture::default());
    let grey = grey.unwrap().texture.unwrap();
    assert_eq!(app.world.get::<Texture>(grey).unwrap().width, 256);
}

#[test]
fn the_procedural_table_describes_the_entries_rust_calls() {
    use luna_app::reflect::describe;
    use luna_ecs::Component;
    fn layout<T: Component>() -> serde_json::Value {
        let mut v = describe(&T::descriptor());
        let o = v.as_object_mut().unwrap();
        o.remove("default");
        o.remove("flags");
        v
    }
    let text = include_str!("../api/luna.renderer.procedural.v1.json");
    let table: serde_json::Value = serde_json::from_str(text).unwrap();
    let f = &table["functions"];
    assert_eq!(f[0]["input"], layout::<SphereMesh>());
    assert_eq!(f[0]["output"], layout::<MadeMesh>());
    assert_eq!(f[1]["input"], layout::<CheckerTexture>());
    assert_eq!(f[1]["output"], layout::<MadeTexture>());
}

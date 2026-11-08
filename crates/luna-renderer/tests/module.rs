//! The renderer module on the null backend: capabilities and lifecycle, no GPU needed.

use luna_app::App;
use luna_app::testing::check_capabilities;
use luna_renderer::*;
use luna_rhi::BackendKind;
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
    for i in 1..n {
        let (x, z) = ((i % 40) as f32 - 20.0, (i / 40) as f32 * 2.0 - 20.0);
        app.world.spawn((
            Transform::from_translation([x, 0.0, z]),
            MeshInstance {
                mesh: 0,
                material: 0,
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
    app.invoke("render.set_occlusion", json!({ "enabled": false }))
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
    assert_eq!(
        stats["uploaded_instances"], 1,
        "instances are uploaded again"
    );
    assert_eq!(
        app.world
            .resource::<RenderSettings>()
            .unwrap()
            .lod_threshold_px,
        3.0
    );
}

#[test]
fn agents_build_a_textured_material_from_a_checker_texture() {
    let mut app = scene();
    let added = app
        .invoke(
            "render.add_checker_texture",
            json!({ "size": 32, "cells": 4, "colors": [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 1.0]] }),
        )
        .unwrap();
    assert_eq!(added["texture"], 0);
    // The next material index adds a material; an existing one is changed.
    let set = app
        .invoke(
            "render.set_material",
            json!({ "material": 0, "base_color_tex": 0, "roughness": 0.3 }),
        )
        .unwrap();
    assert_eq!(set["material"], 0);
    app.invoke(
        "render.set_material",
        json!({ "material": 0, "metallic": 1.0, "emissive": [0.5, 0.5, 0.5] }),
    )
    .unwrap();
    let assets = app.world.resource::<RenderAssets>().unwrap();
    let texture = &assets.textures()[0];
    assert_eq!((texture.width, texture.height), (32, 32));
    assert_eq!(&texture.rgba[..4], &[255, 0, 0, 255]);
    assert_eq!(
        &texture.rgba[8 * 4..][..4],
        &[0, 0, 255, 255],
        "the next cell"
    );
    assert_eq!(
        assets.materials(),
        &[Material {
            base_color_tex: 0,
            roughness: 0.3,
            metallic: 1.0,
            emissive: [0.5; 3],
            ..Material::default()
        }]
    );
    app.invoke(
        "render.set_material",
        json!({ "material": 0, "base_color_tex": null }),
    )
    .unwrap();
    let assets = app.world.resource::<RenderAssets>().unwrap();
    assert_eq!(assets.materials()[0].base_color_tex, NO_TEXTURE);
    app.update();
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["error"], json!(null));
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
        let result = app.invoke("render.add_checker_texture", args.clone());
        assert!(result.is_err(), "{args}");
    }
    for args in [
        json!({ "material": 1 }),
        json!({ "material": 0, "base_color_tex": 0 }),
        json!({ "material": 0, "roughness": "rough" }),
        json!({ "material": 0, "base_color": [1.0] }),
    ] {
        assert!(
            app.invoke("render.set_material", args.clone()).is_err(),
            "{args}"
        );
    }
    let assets = app.world.resource::<RenderAssets>().unwrap();
    assert!(assets.materials().is_empty() && assets.textures().is_empty());
}

fn debug(app: &mut App) -> &mut DebugDraw {
    app.world.resource_mut::<DebugDraw>().unwrap()
}

#[test]
fn an_empty_debug_overlay_adds_no_pass_and_no_commands() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let mut plain = scene();
    let mut cleared = scene();
    // Drawn into and cleared before the frame: nothing to draw.
    let d = debug(&mut cleared);
    d.line(glam::Vec3::ZERO, glam::Vec3::X, [255; 4], true);
    d.clear();
    plain.update();
    cleared.update();
    assert!(!live_passes(&mut cleared).contains(&"debug_draw".to_owned()));
    assert_eq!(
        stats(&mut plain)["commands"],
        stats(&mut cleared)["commands"]
    );
    assert_eq!(stats(&mut cleared)["debug_lines"], 0);
}

#[test]
fn debug_geometry_draws_in_a_pass_after_tonemap_for_one_frame_while_batches_stay() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let mut app = scene();
    let before = stats(&mut app)["commands"].as_u64().unwrap();
    let d = debug(&mut app);
    let v = [DebugDrawVertex::default(); 3];
    let batch = d.create_batch(&v, &[0, 1, 2]);
    d.draw_batch(
        batch,
        glam::Mat4::IDENTITY,
        [255; 4],
        DebugCull::Back,
        false,
        true,
    );
    d.line(glam::Vec3::ZERO, glam::Vec3::X, [255; 4], false);
    d.text(glam::Vec3::ZERO, "luna", [255; 4], 0.2);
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
    // The render system cleared the immediate items; the batch is kept.
    assert!(debug(&mut app).is_empty());
    assert_eq!(debug(&mut app).batch_count(), 1);
    app.update();
    assert!(!live_passes(&mut app).contains(&"debug_draw".to_owned()));
    assert_eq!(stats(&mut app)["commands"].as_u64().unwrap(), before);
    assert_eq!(stats(&mut app)["debug_batches"], 1);
}

/// Draws `segments` strand segments from buffers on the renderer's device.
fn add_strands(app: &mut App, segments: u32) {
    let device = app
        .world
        .resource_mut::<Renderer>()
        .unwrap()
        .device()
        .unwrap();
    let mut buffer = |size| {
        let usage = luna_rhi::BufferUsage::STORAGE | luna_rhi::BufferUsage::COPY_DST;
        device
            .create_buffer(&luna_rhi::BufferDesc { size, usage })
            .unwrap()
    };
    let draw = StrandDraw {
        positions: buffer(12 * u64::from(segments + 1)),
        vertices: segments + 1,
        segments: buffer(4 * u64::from(segments)),
        segment_count: segments,
        world_from_local: glam::Mat4::IDENTITY,
        color: [0.3, 0.2, 0.1],
        width: 0.01,
    };
    let strands = app.world.resource_mut::<RenderStrands>().unwrap();
    strands.0.insert(7, draw);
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
    add_strands(&mut many, 100_000);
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
    // Draws stay until their owner removes them.
    many.update();
    assert_eq!(stats(&mut many)["strand_segments"], 100_000);
    many.world
        .resource_mut::<RenderStrands>()
        .unwrap()
        .0
        .clear();
    many.update();
    assert_eq!(commands(&mut many), commands(&mut plain));
}

/// A dynamic mesh of `n` triangles in a row, each with its own three vertices.
fn dynamic_mesh(n: u32) -> DynamicMesh {
    let vertex = |x: f32, y: f32| DynamicVertex {
        position: [x, y, 0.0],
        normal: [0.0, 0.0, 1.0],
    };
    let vertices = (0..n)
        .flat_map(|i| {
            let x = i as f32 * 1e-4;
            [vertex(x, 0.0), vertex(x + 1e-4, 0.0), vertex(x, 1e-4)]
        })
        .collect();
    DynamicMesh {
        vertices,
        indices: (0..3 * n).collect(),
        material: 0,
    }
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
    let insert = |app: &mut App, id: u64, n: u32| {
        let meshes = app.world.resource_mut::<RenderDynamicMeshes>().unwrap();
        meshes.0.insert(id, dynamic_mesh(n));
    };
    insert(&mut few, 1, 1);
    insert(&mut many, 1, 100_000);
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
    insert(&mut few, 2, 1);
    insert(&mut many, 2, 50_000);
    few.update();
    many.update();
    assert_eq!(commands(&mut few), commands(&mut many));
    // Meshes stay until their owner removes them; without any the frame is the plain one.
    many.world
        .resource_mut::<RenderDynamicMeshes>()
        .unwrap()
        .0
        .clear();
    many.update();
    assert_eq!(commands(&mut many), commands(&mut plain));
    assert!(!live_passes(&mut many).contains(&"dynamic_meshes".to_owned()));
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
    let draw = |d: &mut DebugDraw, id| {
        d.draw_batch(
            id,
            glam::Mat4::IDENTITY,
            [255; 4],
            DebugCull::None,
            false,
            true,
        )
    };
    let mut ids = vec![];
    for n in 0..4 {
        let d = debug(&mut app);
        ids.push(d.create_batch(&v, &[0, 1, 2]));
        draw(d, ids[0]);
        app.update();
        assert_eq!(uploaded(&mut app), BATCH, "batch {n}");
    }
    // Unchanged batches upload nothing; a destroyed one uploads nothing either.
    draw(debug(&mut app), ids[0]);
    app.update();
    assert_eq!(uploaded(&mut app), 0);
    debug(&mut app).destroy_batch(ids[1]);
    draw(debug(&mut app), ids[0]);
    app.update();
    assert_eq!(uploaded(&mut app), 0);
}

#[test]
fn debug_triangles_casting_shadows_add_a_shadow_pass_before_lighting() {
    let stats = |app: &mut App| app.invoke("render.stats", json!({})).unwrap();
    let mut app = scene();
    let plain = stats(&mut app)["commands"].as_u64().unwrap();
    let (a, b, c) = (glam::Vec3::ZERO, glam::Vec3::X, glam::Vec3::Y);
    // Without shadow casters there is no shadow pass.
    debug(&mut app).triangle(a, b, c, [255; 4], true);
    app.update();
    let passes = live_passes(&mut app);
    assert!(!passes.contains(&"debug_shadow".to_owned()), "{passes:?}");
    debug(&mut app).triangle_casting_shadow(a, b, c, [255; 4], true);
    app.update();
    let passes = live_passes(&mut app);
    let at = |name: &str| passes.iter().position(|p| p == name).unwrap();
    assert_eq!(at("debug_shadow") + 1, at("lighting"), "{passes:?}");
    // A batch draw casts too; the frame after is the plain frame again.
    let d = debug(&mut app);
    let batch = d.create_batch(&[DebugDrawVertex::default(); 3], &[0, 1, 2]);
    d.draw_batch_casting_shadow(
        batch,
        glam::Mat4::IDENTITY,
        [255; 4],
        DebugCull::None,
        true,
        true,
    );
    app.update();
    assert!(live_passes(&mut app).contains(&"debug_shadow".to_owned()));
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
    debug(&mut app).triangle_casting_shadow(a, b, c, [255; 4], true);
    app.update();
    let passes = live_passes(&mut app);
    assert!(passes.contains(&"debug_draw".to_owned()), "{passes:?}");
    assert!(!passes.contains(&"debug_shadow".to_owned()), "{passes:?}");
}

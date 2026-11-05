//! Offscreen frames on real GPUs, read back and checked. Each test runs on wgpu and, when built
//! with the `vulkan` feature, on the Vulkan backend; without an adapter it prints a skip message.
#![cfg(not(target_arch = "wasm32"))]

use glam::Vec3;
use luna_app::{App, ModuleError};
use luna_renderer::*;
use luna_vgeo::{VgMesh, builder, select_cut};
use serde_json::json;

const SIZE: u32 = 96;
const FOV: f32 = 1.6;
const NEAR: f32 = 0.05;

/// Serializes the tests: devices created and dropped on parallel threads crash inside the
/// Vulkan loader when wgpu names objects.
fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());
    GPU.lock().unwrap_or_else(|e| e.into_inner())
}

fn backends() -> Vec<Backend> {
    let mut b = vec![Backend::WebGpu];
    if cfg!(feature = "vulkan") {
        b.push(Backend::Vulkan);
    }
    b
}

fn sphere_mesh() -> VgMesh {
    builder::build(&builder::cube_sphere(32))
}

/// A unit sphere at the origin, a camera on +Z at `distance` looking at it, and a directional
/// light travelling along `light`. `None` when the backend has no device here.
fn scene(backend: Backend, distance: f32, light: [f32; 3]) -> Option<App> {
    scene_with(
        backend,
        SIZE,
        sphere_mesh(),
        Transform::IDENTITY,
        distance,
        light,
    )
}

/// An empty App with the renderer drawing `size`² offscreen; `None` without a device.
fn new_app(backend: Backend, size: u32) -> Option<App> {
    let mut app = App::new();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: size,
            height: size,
        },
        backend,
        ..RendererConfig::default()
    };
    match app.add_module(RendererModule::new(config)) {
        Ok(()) => Some(app),
        Err(ModuleError::Failed(e)) if e.contains("adapter") => {
            println!("skipping {backend:?}: {e}");
            None
        }
        Err(e) => panic!("{backend:?}: {e}"),
    }
}

fn scene_with(
    backend: Backend,
    size: u32,
    mesh: VgMesh,
    instance: Transform,
    distance: f32,
    light: [f32; 3],
) -> Option<App> {
    let mut app = new_app(backend, size)?;
    let assets = app.world.resource_mut::<RenderAssets>().unwrap();
    let mesh = assets.add_mesh(mesh);
    let material = assets.add_material(Material {
        base_color: [0.9, 0.2, 0.2, 1.0],
        roughness: 0.6,
        ..Material::default()
    });
    app.world.spawn((
        Transform::from_translation([0.0, 0.0, distance]),
        Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
        },
    ));
    app.world.spawn((instance, MeshInstance { mesh, material }));
    app.world.spawn((DirectionalLight {
        direction: light,
        color: [1.0; 3],
        illuminance: 3.0,
    },));
    app.update();
    Some(app)
}

fn frame(app: &mut App) -> Image {
    app.world
        .resource_mut::<Renderer>()
        .unwrap()
        .read_frame()
        .unwrap()
}

fn center(image: &Image) -> [u8; 4] {
    image.pixel(SIZE / 2, SIZE / 2)
}

fn luminance(p: [u8; 4]) -> u32 {
    p[0] as u32 + p[1] as u32 + p[2] as u32
}

fn stats(app: &mut App) -> serde_json::Value {
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["error"], json!(null), "{stats}");
    stats
}

#[test]
fn a_lit_sphere_is_bright_in_the_center_and_the_corner_shows_the_sky() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut front) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let Some(mut back) = scene(backend, 3.0, [0.0, 0.0, 1.0]) else {
            continue;
        };
        let (lit, unlit) = (frame(&mut front), frame(&mut back));
        let (c_lit, c_unlit) = (center(&lit), center(&unlit));
        println!("{backend:?}: center lit {c_lit:?}, lit from behind {c_unlit:?}");
        assert!(
            c_lit[0] > c_lit[1] + 40,
            "{backend:?}: red material {c_lit:?}"
        );
        assert!(
            luminance(c_lit) > luminance(c_unlit) + 100,
            "{backend:?}: {c_lit:?} vs {c_unlit:?}"
        );

        // Move the sphere out of view: every pixel is sky.
        let mut instance = vec![];
        let mut query = front.world.query::<(luna_ecs::Entity, &MeshInstance)>();
        query.for_each(&mut front.world, |(e, _)| instance.push(e));
        front
            .world
            .get_mut::<Transform>(instance[0])
            .unwrap()
            .translation = [100.0, 0.0, 0.0];
        front.update();
        let sky = frame(&mut front);
        let corner = lit.pixel(0, 0);
        assert_eq!(corner, sky.pixel(0, 0), "{backend:?}");
        assert_eq!(center(&sky), corner, "{backend:?}");
        assert!(
            corner[2] > corner[0] && corner[3] == 255,
            "{backend:?}: {corner:?}"
        );
        assert_eq!(stats(&mut front)["visible_instances"], 0);
    }
}

#[test]
fn gpu_cluster_cut_matches_the_cpu_select_cut_oracle() {
    let _gpu = one_at_a_time();
    const ORACLE_SIZE: u32 = 512;
    let mesh = builder::build(&builder::cube_sphere(64));
    let instance = Transform {
        translation: [0.2, -0.1, 0.0],
        rotation: glam::Quat::from_rotation_y(0.7).to_array(),
        scale: [0.8, 0.8, 0.8],
    };
    for backend in backends() {
        for threshold in [1.0, 0.25] {
            for distance in [1.4, 2.5, 5.0, 12.0, 40.0] {
                let Some(mut app) = scene_with(
                    backend,
                    ORACLE_SIZE,
                    mesh.clone(),
                    instance,
                    distance,
                    [0.0, 0.0, -1.0],
                ) else {
                    return;
                };
                app.invoke("render.set_lod_threshold", json!({ "pixels": threshold }))
                    .unwrap();
                // The oracle knows nothing of occlusion; the sphere hides its own back.
                app.invoke("render.set_occlusion", json!({ "enabled": false }))
                    .unwrap();
                app.update();
                let gpu = stats(&mut app)["visible_clusters"].as_u64().unwrap() as usize;
                let eye = Vec3::new(0.0, 0.0, distance);
                let lod = LodProjection::new(eye, FOV, ORACLE_SIZE, NEAR, threshold);
                let cpu = select_cut(&mesh, |sphere, error| {
                    lod.imperceptible(
                        &instance.world_from_local(),
                        instance.max_scale(),
                        sphere,
                        error,
                    )
                });
                println!(
                    "{backend:?} threshold {threshold} px, distance {distance}: GPU {gpu} clusters, CPU {}",
                    cpu.len()
                );
                assert_eq!(
                    gpu,
                    cpu.len(),
                    "{backend:?}, {threshold} px, distance {distance}"
                );
            }
        }
    }
}

#[test]
fn a_far_camera_draws_fewer_triangles_than_a_near_one() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut near) = scene(backend, 1.6, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let Some(mut far) = scene(backend, 40.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let near = stats(&mut near)["visible_triangles"].as_u64().unwrap();
        let far = stats(&mut far)["visible_triangles"].as_u64().unwrap();
        println!("{backend:?}: near {near} triangles, far {far} triangles");
        assert!(far > 0 && far < near, "{backend:?}: near {near}, far {far}");
    }
}

#[test]
fn switching_the_debug_view_changes_the_image() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let lit = center(&frame(&mut app));
        let mut seen = vec![lit];
        for view in ["normal", "clusters", "albedo"] {
            app.invoke("render.set_debug_view", json!({ "view": view }))
                .unwrap();
            app.update();
            let pixel = center(&frame(&mut app));
            assert!(
                !seen.contains(&pixel),
                "{backend:?} {view}: {pixel:?} in {seen:?}"
            );
            seen.push(pixel);
        }
        // The normal at the center faces the camera: +Z maps to blue.
        assert!(
            seen[1][2] > 200 && seen[1][0] < 220,
            "{backend:?}: {:?}",
            seen[1]
        );
    }
}

#[test]
fn a_coarser_lod_threshold_draws_fewer_triangles() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 6.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let fine = stats(&mut app)["visible_triangles"].as_u64().unwrap();
        app.invoke("render.set_lod_threshold", json!({ "pixels": 8.0 }))
            .unwrap();
        app.update();
        let coarse = stats(&mut app)["visible_triangles"].as_u64().unwrap();
        assert!(coarse < fine, "{backend:?}: 1 px {fine}, 8 px {coarse}");
    }
}

const WALL_SIZE: u32 = 256;

/// A low-poly wall (a flattened sphere, `wall_radius` wide) at z = 0, a 10 x 10 grid of balls behind it
/// and a camera on +Z. Returns the app and the entities of the camera and of one ball.
fn walled_scene(
    backend: Backend,
    wall_radius: f32,
    occlusion: bool,
) -> Option<(App, luna_ecs::Entity, luna_ecs::Entity)> {
    let mut app = new_app(backend, WALL_SIZE)?;
    app.invoke("render.set_occlusion", json!({ "enabled": occlusion }))
        .unwrap();
    let assets = app.world.resource_mut::<RenderAssets>().unwrap();
    let mesh = assets.add_mesh(sphere_mesh());
    let wall_mesh = assets.add_mesh(builder::build(&builder::cube_sphere(2)));
    let wall_material = assets.add_material(Material::default());
    let ball_material = assets.add_material(Material {
        base_color: [0.2, 0.7, 0.3, 1.0],
        ..Material::default()
    });
    let camera = app.world.spawn((
        Transform::from_translation([0.0, 0.0, 6.0]),
        Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
        },
    ));
    app.world.spawn((
        Transform {
            scale: [wall_radius, wall_radius, 0.3],
            ..Transform::IDENTITY
        },
        MeshInstance {
            mesh: wall_mesh,
            material: wall_material,
        },
    ));
    let mut ball = None;
    for i in 0..100 {
        let (x, y) = ((i % 10) as f32 * 1.5 - 6.75, (i / 10) as f32 * 1.5 - 6.75);
        let e = app.world.spawn((
            Transform {
                translation: [x, y, -3.0],
                scale: [0.6; 3],
                ..Transform::IDENTITY
            },
            MeshInstance {
                mesh,
                material: ball_material,
            },
        ));
        ball.get_or_insert(e);
    }
    app.world.spawn((DirectionalLight {
        direction: [0.3, -0.5, -1.0],
        color: [1.0; 3],
        illuminance: 3.0,
    },));
    Some((app, camera, ball.unwrap()))
}

/// Instances, BVH nodes and clusters occlusion culling dropped.
fn occluded(stats: &serde_json::Value) -> u64 {
    ["occluded_instances", "occluded_nodes", "occluded_clusters"]
        .map(|k| count(stats, k))
        .iter()
        .sum()
}

fn count(stats: &serde_json::Value, key: &str) -> u64 {
    stats[key]
        .as_u64()
        .unwrap_or_else(|| panic!("{key} in {stats}"))
}

#[test]
fn occlusion_culling_skips_the_clusters_hidden_behind_a_wall() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some((mut app, _, _)) = walled_scene(backend, 12.0, false) else {
            continue;
        };
        app.update();
        app.update();
        let off = stats(&mut app);
        assert_eq!(occluded(&off), 0, "{backend:?}: {off}");

        app.invoke("render.set_occlusion", json!({ "enabled": true }))
            .unwrap();
        // The first frame has no previous depth to test against; the second one has.
        app.update();
        app.update();
        let on = stats(&mut app);
        println!(
            "{backend:?}: occlusion off {} clusters / {} triangles, on {} clusters / {} triangles, {} instances / {} nodes / {} clusters occluded",
            count(&off, "visible_clusters"),
            count(&off, "visible_triangles"),
            count(&on, "visible_clusters"),
            count(&on, "visible_triangles"),
            count(&on, "occluded_instances"),
            count(&on, "occluded_nodes"),
            count(&on, "occluded_clusters"),
        );
        assert!(
            count(&on, "visible_clusters") * 4 < count(&off, "visible_clusters"),
            "{backend:?}: off {off}, on {on}"
        );
        assert!(
            count(&on, "visible_triangles") * 4 < count(&off, "visible_triangles"),
            "{backend:?}: off {off}, on {on}"
        );
        assert!(occluded(&on) > 0, "{backend:?}: {on}");
    }
}

#[test]
fn occlusion_culling_never_changes_the_image_while_the_camera_and_a_ball_move() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some((mut on, camera_on, ball_on)) = walled_scene(backend, 3.0, true) else {
            continue;
        };
        let Some((mut off, camera_off, ball_off)) = walled_scene(backend, 3.0, false) else {
            continue;
        };
        let mut hidden = 0;
        for step in 0..10 {
            let t = step as f32 / 9.0;
            for (app, camera, ball) in [
                (&mut on, camera_on, ball_on),
                (&mut off, camera_off, ball_off),
            ] {
                app.world.get_mut::<Transform>(camera).unwrap().translation =
                    [-4.0 + 8.0 * t, 1.0 - 2.0 * t, 6.0];
                app.world.get_mut::<Transform>(ball).unwrap().translation =
                    [-6.75 + 9.0 * t, -6.75 + 6.0 * t, -3.0];
                app.update();
            }
            hidden += occluded(&stats(&mut on));
            let (a, b) = (frame(&mut on), frame(&mut off));
            let differing = a
                .rgba
                .chunks(4)
                .zip(b.rgba.chunks(4))
                .filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 2))
                .count();
            assert_eq!(differing, 0, "{backend:?}: step {step}");
        }
        println!("{backend:?}: {hidden} instances, nodes and clusters occluded over 10 frames");
        assert!(hidden > 0, "{backend:?}: the wall hides some balls");
    }
}

#[test]
fn bvh_traversal_tests_far_fewer_clusters_than_a_distant_dense_mesh_has() {
    let _gpu = one_at_a_time();
    let mesh = builder::build(&builder::cube_sphere(64));
    let total = mesh.clusters.len() as u64;
    for backend in backends() {
        let mut tested = vec![];
        for distance in [1.4, 40.0] {
            let Some(mut app) = scene_with(
                backend,
                512,
                mesh.clone(),
                Transform::IDENTITY,
                distance,
                [0.0, 0.0, -1.0],
            ) else {
                return;
            };
            let s = stats(&mut app);
            let (t, visible) = (count(&s, "tested_clusters"), count(&s, "visible_clusters"));
            println!(
                "{backend:?} distance {distance}: {t} of {total} clusters tested, {visible} visible"
            );
            assert!(visible > 0 && t >= visible, "{backend:?}: {s}");
            tested.push(t);
        }
        assert!(
            tested[1] * 10 < total,
            "{backend:?}: {} of {total} clusters tested from far away",
            tested[1]
        );
        assert!(tested[1] < tested[0], "{backend:?}: {tested:?}");
    }
}

#[test]
fn a_despawned_instance_is_no_longer_drawn() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let sky = frame(&mut app).pixel(0, 0);
        let mut instance = vec![];
        app.world
            .query::<(luna_ecs::Entity, &MeshInstance)>()
            .for_each(&mut app.world, |(e, _)| instance.push(e));
        app.world.despawn(instance[0]);
        app.update();
        assert_eq!(center(&frame(&mut app)), sky, "{backend:?}");
        let s = stats(&mut app);
        assert_eq!(
            (s["instances"].clone(), s["visible_instances"].clone()),
            (json!(0), json!(0))
        );
    }
}

#[test]
fn occlusion_culling_skips_the_back_of_a_sphere_without_changing_the_image() {
    let _gpu = one_at_a_time();
    let mesh = builder::build(&builder::cube_sphere(64));
    for backend in backends() {
        let run = |occlusion: bool| {
            let mut app = scene_with(
                backend,
                512,
                mesh.clone(),
                Transform::IDENTITY,
                1.6,
                [0.0, 0.0, -1.0],
            )?;
            app.invoke("render.set_occlusion", json!({ "enabled": occlusion }))
                .unwrap();
            app.update();
            app.update();
            Some((stats(&mut app), frame(&mut app)))
        };
        let (Some((on, image_on)), Some((off, image_off))) = (run(true), run(false)) else {
            continue;
        };
        println!(
            "{backend:?}: {} clusters with occlusion, {} without; {} nodes and {} clusters occluded",
            count(&on, "visible_clusters"),
            count(&off, "visible_clusters"),
            count(&on, "occluded_nodes"),
            count(&on, "occluded_clusters"),
        );
        assert_eq!(count(&on, "occluded_instances"), 0, "{backend:?}");
        assert!(
            count(&on, "occluded_nodes") + count(&on, "occluded_clusters") > 0,
            "{backend:?}: {on}"
        );
        assert!(
            count(&on, "visible_clusters") < count(&off, "visible_clusters"),
            "{backend:?}"
        );
        assert!(image_on == image_off, "{backend:?}");
    }
}

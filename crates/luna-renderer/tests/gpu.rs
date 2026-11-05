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

fn scene_with(
    backend: Backend,
    size: u32,
    mesh: VgMesh,
    instance: Transform,
    distance: f32,
    light: [f32; 3],
) -> Option<App> {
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
        Ok(()) => {}
        Err(ModuleError::Failed(e)) if e.contains("adapter") => {
            println!("skipping {backend:?}: {e}");
            return None;
        }
        Err(e) => panic!("{backend:?}: {e}"),
    }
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

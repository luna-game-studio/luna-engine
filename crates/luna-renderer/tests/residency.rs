//! Imported meshes and textures across an unload and a reload: an unloaded mesh frees its pool
//! ranges and an unloaded texture its GPU copy, and each is drawn again once code names the stub
//! and it reloads. Null backends; the tests move the clock of `luna.resource` and never sleep.

use std::path::PathBuf;

use luna_app::App;
use luna_ecs::Entity;
use luna_renderer::*;
use luna_resource::{RESOURCE, ResourceModule, ResourceSettings, advance_clock};
use luna_scene::{ASSETS, Asset, AssetSettings, AssetsModule, SceneModule, Transform};
use serde_json::{Value, json};

/// Two triangles making a unit quad facing +z.
const QUAD: &str = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\n\
                    f 1/1 2/2 3/3 4/4\n";

/// An App rendering offscreen on `backend` that imports from a fresh directory named after
/// `test`, with a camera at z = 3 looking at the origin. The watch system is off, and so is the
/// VRAM cache's idle eviction: only an unload takes a texture off the GPU.
fn app(test: &str, backend: Backend) -> (App, PathBuf) {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("render-residency-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut app = App::new();
    app.add_module(ResourceModule::default()).unwrap();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    app.add_module(RendererModule::new(RendererConfig {
        target: Target::Offscreen {
            width: 32,
            height: 24,
        },
        backend,
        ..RendererConfig::default()
    }))
    .unwrap();
    app.add_module(RenderImportModule).unwrap();
    let s = app.registry.find_singleton(ASSETS).unwrap();
    app.registry.get_mut::<AssetSettings>(s).unwrap().watch_ms = 0;
    let s = app.registry.find_singleton(RESOURCE).unwrap();
    app.registry.get_mut::<ResourceSettings>(s).unwrap().idle_ms = 0;
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera::default(),
    ));
    (app, root)
}

/// Writes `bytes` as the project file `path` and imports it; returns the asset.
fn import(app: &mut App, root: &std::path::Path, path: &str, bytes: &[u8]) -> Entity {
    std::fs::write(root.join(path), bytes).unwrap();
    let out = app.invoke("asset.import", json!({ "path": path })).unwrap();
    Entity::from_bits(out["asset"].as_u64().unwrap()).unwrap()
}

/// Moves the clock `ms` ahead and runs a frame, which sweeps once a second passed since the
/// last sweep; an import nothing used for 10 s goes then.
fn after(app: &mut App, ms: u64) {
    advance_clock(&app.registry, ms);
    app.update();
}

fn state(app: &App, asset: Entity) -> u32 {
    app.registry.get::<Asset>(asset).unwrap().state
}

fn stats(app: &mut App) -> Value {
    app.invoke("render.stats", json!({})).unwrap()
}

#[test]
fn an_unloaded_mesh_frees_its_pool_ranges_and_draws_again_after_a_reload() {
    let (mut app, root) = app("mesh", Backend::Null);
    let mesh = import(&mut app, &root, "quad.obj", QUAD.as_bytes());
    app.update();
    let s = stats(&mut app);
    assert_eq!(s["meshes"], 1);
    let pool = s["mesh_pool_bytes"].as_u64().unwrap();
    assert!(pool > 0);

    after(&mut app, 11_000);
    after(&mut app, 11_000);
    assert_eq!(state(&app, mesh), Asset::UNLOADED);
    let s = stats(&mut app);
    assert_eq!(
        (&s["meshes"], &s["mesh_pool_bytes"]),
        (&json!(0), &json!(0))
    );

    // Code points an instance at the stub without loading it: nothing to draw yet.
    let instance = MeshInstance {
        mesh: Some(mesh),
        material: None,
    };
    app.registry.spawn((Transform::IDENTITY, instance));
    app.update();
    assert_eq!(stats(&mut app)["instances"], 0);

    after(&mut app, 1_000);
    assert_eq!(state(&app, mesh), Asset::READY, "the instance holds it");
    app.update();
    let s = stats(&mut app);
    assert_eq!((&s["meshes"], &s["instances"]), (&json!(1), &json!(1)));
    assert_eq!(s["mesh_pool_bytes"], pool, "in the ranges it freed");
}

/// A 4 x 4 PNG: a red row above three blue ones.
fn red_over_blue() -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, 4, 4);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    let rows: Vec<u8> = (0..16)
        .flat_map(|i| if i < 4 { [255, 0, 0] } else { [0, 0, 255] })
        .collect();
    writer.write_image_data(&rows).unwrap();
    writer.finish().unwrap();
    file
}

#[test]
fn an_unloaded_texture_frees_its_gpu_copy_and_returns_with_its_texels() {
    for backend in [Backend::NullExtended, Backend::Null] {
        let what = format!("{backend:?}");
        let (mut app, root) = app(&format!("texture-{backend:?}"), backend);
        let texture = import(&mut app, &root, "red_blue.png", &red_over_blue());
        let pixels = app.registry.blob_id(PIXELS_BLOB).unwrap();
        let texels = app.registry.blob(texture, pixels).unwrap().to_vec();
        // A sphere in front of the camera drawn with a material naming the texture.
        let sphere = luna_vgeo::builder::build(&luna_vgeo::builder::cube_sphere(2));
        let sphere = spawn_mesh(&mut app.registry, &sphere);
        let material = app.registry.spawn((Material {
            base_color_tex: Some(texture),
            ..Material::default()
        },));
        let instance = MeshInstance {
            mesh: Some(sphere),
            material: Some(material),
        };
        app.registry.spawn((Transform::IDENTITY, instance));
        app.update();
        let s = stats(&mut app);
        assert_eq!(s["textures"], 1, "{what}: {s}");
        let bytes = s["texture_bytes"].as_u64().unwrap();
        assert!(bytes > 0, "{what}: {s}");

        // The material lets it go; the idle time later it is unloaded.
        let named = |app: &mut App, t| {
            app.registry
                .get_mut::<Material>(material)
                .unwrap()
                .base_color_tex = t;
        };
        named(&mut app, None);
        after(&mut app, 11_000);
        after(&mut app, 11_000);
        assert_eq!(state(&app, texture), Asset::UNLOADED, "{what}");
        let s = stats(&mut app);
        assert_eq!(
            (&s["textures"], &s["texture_bytes"]),
            (&json!(0), &json!(0)),
            "{what}: {s}"
        );

        // Code names the stub again: drawn with the material's factors until it reloads.
        named(&mut app, Some(texture));
        app.update();
        assert_eq!(stats(&mut app)["textures"], 0, "{what}");
        after(&mut app, 1_000);
        assert_eq!(
            state(&app, texture),
            Asset::READY,
            "{what}: the material holds it"
        );
        app.update();
        let s = stats(&mut app);
        assert_eq!(s["textures"], 1, "{what}: {s}");
        assert_eq!(s["texture_bytes"], bytes, "{what}: {s}");
        assert_eq!(
            app.registry.blob(texture, pixels),
            Some(&texels[..]),
            "{what}"
        );
    }
}

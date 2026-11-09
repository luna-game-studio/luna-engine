//! Meshes and textures imported as assets through `luna.render_import`, on the null backend.

use std::path::PathBuf;

use luna_app::{App, CapError};
use luna_ecs::Entity;
use luna_renderer::*;
use luna_scene::{Asset, AssetsModule, SceneModule, Transform};
use luna_vgeo::VgMesh;
use serde_json::{Value, json};

/// Two triangles making a unit quad facing +z.
const QUAD: &str = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\n\
                    f 1/1 2/2 3/3 4/4\n";

/// An App rendering offscreen that imports from a fresh directory named after `test`.
fn app(test: &str) -> (App, PathBuf) {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("render-import-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    app.add_module(RendererModule::new(RendererConfig {
        target: Target::Offscreen {
            width: 32,
            height: 24,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    }))
    .unwrap();
    app.add_module(RenderImportModule).unwrap();
    (app, root)
}

fn import(app: &mut App, path: &str) -> Value {
    app.invoke("asset.import", json!({ "path": path })).unwrap()
}

fn entity(v: &Value) -> Entity {
    Entity::from_bits(v.as_u64().unwrap()).unwrap()
}

#[test]
fn the_import_module_keeps_the_module_contract() {
    luna_app::testing::check_module(|| app("contract").0, RENDER_IMPORT).unwrap();
}

#[test]
fn an_obj_file_imports_as_a_virtual_geometry_mesh_once() {
    let (mut app, root) = app("obj");
    std::fs::write(root.join("quad.obj"), QUAD).unwrap();
    let out = import(&mut app, "quad.obj");
    let mesh = entity(&out["asset"]);
    assert!(app.world.get::<Mesh>(mesh).is_some());
    let blob = app.world.blob_id(MESH_BLOB).unwrap();
    let built = VgMesh::from_bytes(app.world.blob(mesh, blob).unwrap()).unwrap();
    let triangles: u32 = built.clusters.iter().map(|c| c.triangle_count as u32).sum();
    assert!(triangles >= 2, "{triangles}");
    assert_eq!(
        app.world.get::<Asset>(mesh).unwrap().version,
        MESH_IMPORTER_VERSION
    );
    assert_eq!(import(&mut app, "quad.obj")["cached"], true);
}

#[test]
fn a_cooked_lvgm_file_imports_as_the_mesh_it_holds() {
    let (mut app, root) = app("lvgm");
    let cooked = luna_vgeo::builder::build(&luna_vgeo::obj::parse(QUAD).unwrap()).to_bytes();
    std::fs::write(root.join("quad.LVGM"), &cooked).unwrap();
    let mesh = entity(&import(&mut app, "quad.LVGM")["asset"]);
    assert!(app.world.get::<Mesh>(mesh).is_some());
    let blob = app.world.blob_id(MESH_BLOB).unwrap();
    assert_eq!(app.world.blob(mesh, blob).unwrap(), cooked.as_slice());

    std::fs::write(root.join("bad.lvgm"), "not cooked").unwrap();
    let err = app
        .invoke("asset.import", json!({ "path": "bad.lvgm" }))
        .unwrap_err();
    assert!(matches!(err, CapError::InvalidArgs(_)), "{err}");
}

#[test]
fn a_png_file_imports_as_an_rgba_texture() {
    let (mut app, root) = app("png");
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, 2, 1);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&[255, 0, 0, 0, 0, 255]).unwrap();
    writer.finish().unwrap();
    std::fs::write(root.join("red_blue.PNG"), file).unwrap();

    let texture = entity(&import(&mut app, "red_blue.PNG")["asset"]);
    assert_eq!(
        app.world.get::<Texture>(texture),
        Some(&Texture {
            width: 2,
            height: 1
        })
    );
    let blob = app.world.blob_id(PIXELS_BLOB).unwrap();
    assert_eq!(
        app.world.blob(texture, blob),
        Some(&[255, 0, 0, 255, 0, 0, 255, 255][..])
    );
}

#[test]
fn a_broken_source_fails_its_import() {
    let (mut app, root) = app("broken");
    std::fs::write(root.join("bad.obj"), "f 1 2 3\n").unwrap();
    std::fs::write(root.join("bad.png"), "not a png").unwrap();
    for path in ["bad.obj", "bad.png"] {
        let err = app
            .invoke("asset.import", json!({ "path": path }))
            .unwrap_err();
        assert!(matches!(err, CapError::InvalidArgs(_)), "{path}: {err}");
    }
}

#[test]
fn a_scene_references_an_imported_mesh_by_guid() {
    let (mut app, root) = app("scene");
    std::fs::write(root.join("quad.obj"), QUAD).unwrap();
    let imported = import(&mut app, "quad.obj");
    let mesh = entity(&imported["asset"]);
    let scene = json!({ "entities": [
        { "id": 1, "components": {
            "luna-scene::Transform": {},
            "luna-renderer::MeshInstance": { "mesh": imported["guid"], "material": null }
        } }
    ] });

    let root = app.invoke("scene.load", json!({ "scene": scene })).unwrap();
    let instance = entity(&root["root"]);
    assert_eq!(
        app.world.get::<MeshInstance>(instance).unwrap().mesh,
        Some(mesh)
    );
    app.world.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera::default(),
    ));
    app.update();
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(
        (&stats["meshes"], &stats["instances"]),
        (&json!(1), &json!(1))
    );

    let saved = app
        .invoke("scene.save", json!({ "root": instance.to_bits() }))
        .unwrap();
    let field = &saved["entities"][0]["components"]["luna-renderer::MeshInstance"]["mesh"];
    assert_eq!(field, &imported["guid"]);
}

#[test]
fn the_import_module_documents_everything_it_registers() {
    luna_app::testing::check_docs(|| app("contract").0, RENDER_IMPORT).unwrap();
}

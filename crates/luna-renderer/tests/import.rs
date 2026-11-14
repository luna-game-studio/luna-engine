//! Meshes and textures imported as assets through `luna.render_import`, on the null backend.

use std::path::{Path, PathBuf};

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
    assert!(app.registry.get::<Mesh>(mesh).is_some());
    let blob = app.registry.blob_id(MESH_BLOB).unwrap();
    let built = VgMesh::from_bytes(app.registry.blob(mesh, blob).unwrap()).unwrap();
    let triangles: u32 = built.clusters.iter().map(|c| c.triangle_count as u32).sum();
    assert!(triangles >= 2, "{triangles}");
    assert_eq!(
        app.registry.get::<Asset>(mesh).unwrap().version,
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
    assert!(app.registry.get::<Mesh>(mesh).is_some());
    let blob = app.registry.blob_id(MESH_BLOB).unwrap();
    assert_eq!(app.registry.blob(mesh, blob).unwrap(), cooked.as_slice());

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
        app.registry.get::<Texture>(texture),
        Some(&Texture {
            width: 2,
            height: 1
        })
    );
    let blob = app.registry.blob_id(PIXELS_BLOB).unwrap();
    assert_eq!(
        app.registry.blob(texture, blob),
        Some(&[255, 0, 0, 255, 0, 0, 255, 255][..])
    );
}

/// The import description of asset `id` through `luna.render_import.<importer>` with the
/// settings line `settings`.
fn description(id: &str, importer: &str, settings: &str) -> String {
    format!("[import]\nid = \"{id}\"\nimporter = \"luna.render_import.{importer}\"\n{settings}\n")
}

/// A 2 x 2 PNG: a red row above a blue one.
fn red_over_blue() -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, 2, 2);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    let rows = [255, 0, 0, 255, 0, 0, 0, 0, 255, 0, 0, 255];
    writer.write_image_data(&rows).unwrap();
    writer.finish().unwrap();
    file
}

#[test]
fn image_settings_flip_and_shrink_the_texture() {
    let (mut app, root) = app("png-settings");
    std::fs::write(root.join("flip.png"), red_over_blue()).unwrap();
    let flip = description("2jcsb9g1a3", "image", "ImageImport = { flip_y = true }");
    std::fs::write(root.join("flip.png.import.toml"), flip).unwrap();
    std::fs::write(root.join("small.png"), red_over_blue()).unwrap();
    let small = description("7n6g68cgg2", "image", "ImageImport = { max_size = 1 }");
    std::fs::write(root.join("small.png.import.toml"), small).unwrap();
    let blob = app.registry.blob_id(PIXELS_BLOB).unwrap();

    let flipped = entity(&import(&mut app, "flip.png")["asset"]);
    let blue_over_red = [
        0, 0, 255, 255, 0, 0, 255, 255, 255, 0, 0, 255, 255, 0, 0, 255,
    ];
    assert_eq!(app.registry.blob(flipped, blob), Some(&blue_over_red[..]));
    let shrunk = entity(&import(&mut app, "small.png")["asset"]);
    let one = Texture {
        width: 1,
        height: 1,
    };
    assert_eq!(app.registry.get::<Texture>(shrunk), Some(&one));
    assert_eq!(
        app.registry.blob(shrunk, blob),
        Some(&[128, 0, 128, 255][..])
    );
}

/// A `width` x `height` RGB PNG whose texel at (x, y) is `texel(x, y)`.
fn png_of(width: u32, height: u32, texel: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    let texel = &texel;
    let rows: Vec<u8> = (0..height)
        .flat_map(|y| (0..width).flat_map(move |x| texel(x, y)))
        .collect();
    writer.write_image_data(&rows).unwrap();
    writer.finish().unwrap();
    file
}

#[test]
fn max_size_scales_the_image_to_fit_the_limit() {
    let (mut app, root) = app("png-fit");
    let rgb = [[255, 0, 0], [0, 255, 0], [0, 0, 255]];
    std::fs::write(root.join("rgb.png"), png_of(3, 1, |x, _| rgb[x as usize])).unwrap();
    let two = description("2jcsb9g1a3", "image", "ImageImport = { max_size = 2 }");
    std::fs::write(root.join("rgb.png.import.toml"), two).unwrap();
    std::fs::write(root.join("wide.png"), png_of(300, 150, |_, _| [9, 9, 9])).unwrap();
    let wide = description("7n6g68cgg2", "image", "ImageImport = { max_size = 256 }");
    std::fs::write(root.join("wide.png.import.toml"), wide).unwrap();
    let blob = app.registry.blob_id(PIXELS_BLOB).unwrap();

    let fit = entity(&import(&mut app, "rgb.png")["asset"]);
    let size = |width, height| Some(Texture { width, height });
    assert_eq!(app.registry.get::<Texture>(fit).copied(), size(2, 1));
    // Each texel covers one and a half: red and half of green, then half of green and blue.
    assert_eq!(
        app.registry.blob(fit, blob),
        Some(&[170, 85, 0, 255, 0, 85, 170, 255][..])
    );
    let wide = entity(&import(&mut app, "wide.png")["asset"]);
    assert_eq!(app.registry.get::<Texture>(wide).copied(), size(256, 128));
    let texels = app.registry.blob(wide, blob).unwrap();
    assert!(texels.chunks(4).all(|t| t == [9, 9, 9, 255]));
}

/// The test asset `name`.
fn asset(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/assets")
            .join(name),
    )
    .unwrap()
}

/// Whether `texel` is within 8 of `rgba` in every channel (JPEG is lossy).
fn near(texel: &[u8], rgba: [u8; 4]) -> bool {
    texel.iter().zip(rgba).all(|(&a, b)| a.abs_diff(b) <= 8)
}

#[test]
fn a_jpeg_imports_as_a_texture() {
    let (mut app, root) = app("jpeg");
    // 16 x 8: a red left half and a blue right half.
    std::fs::write(root.join("halves.jpg"), asset("halves.jpg")).unwrap();
    std::fs::write(root.join("small.JPEG"), asset("halves.jpg")).unwrap();
    let small = description("7n6g68cgg2", "image", "ImageImport = { max_size = 4 }");
    std::fs::write(root.join("small.JPEG.import.toml"), small).unwrap();
    let blob = app.registry.blob_id(PIXELS_BLOB).unwrap();

    let texture = entity(&import(&mut app, "halves.jpg")["asset"]);
    let size = |width, height| Some(Texture { width, height });
    assert_eq!(app.registry.get::<Texture>(texture).copied(), size(16, 8));
    let texels = app.registry.blob(texture, blob).unwrap();
    let at = |x: usize, y: usize| &texels[(y * 16 + x) * 4..][..4];
    assert!(near(at(2, 4), [255, 0, 0, 255]), "{:?}", at(2, 4));
    assert!(near(at(13, 4), [0, 0, 255, 255]), "{:?}", at(13, 4));
    let small = entity(&import(&mut app, "small.JPEG")["asset"]);
    assert_eq!(app.registry.get::<Texture>(small).copied(), size(4, 2));
}

#[test]
fn an_svg_rasterizes_at_the_set_size() {
    let (mut app, root) = app("svg");
    // 20 x 10: a red left half and a blue right half.
    std::fs::write(root.join("halves.svg"), asset("halves.svg")).unwrap();
    std::fs::write(root.join("wide.svg"), asset("halves.svg")).unwrap();
    let wide = description("7n6g68cgg2", "svg", "SvgImport = { width = 40 }");
    std::fs::write(root.join("wide.svg.import.toml"), wide).unwrap();
    std::fs::write(root.join("square.svg"), asset("halves.svg")).unwrap();
    let square = description("2jcsb9g1a3", "svg", "SvgImport = { width = 8, height = 8 }");
    std::fs::write(root.join("square.svg.import.toml"), square).unwrap();
    let blob = app.registry.blob_id(PIXELS_BLOB).unwrap();
    let size = |width, height| Some(Texture { width, height });

    let natural = entity(&import(&mut app, "halves.svg")["asset"]);
    assert_eq!(app.registry.get::<Texture>(natural).copied(), size(20, 10));
    let wide = entity(&import(&mut app, "wide.svg")["asset"]);
    assert_eq!(app.registry.get::<Texture>(wide).copied(), size(40, 20));
    let square = entity(&import(&mut app, "square.svg")["asset"]);
    assert_eq!(app.registry.get::<Texture>(square).copied(), size(8, 8));
    let texels = app.registry.blob(square, blob).unwrap();
    assert_eq!(&texels[(4 * 8 + 1) * 4..][..4], [255, 0, 0, 255]);
    assert_eq!(&texels[(4 * 8 + 6) * 4..][..4], [0, 0, 255, 255]);

    std::fs::write(root.join("bad.svg"), "<svg").unwrap();
    let err = app
        .invoke("asset.import", json!({ "path": "bad.svg" }))
        .unwrap_err();
    assert!(matches!(err, CapError::InvalidArgs(_)), "{err}");
}

#[test]
fn mesh_settings_scale_the_mesh() {
    let (mut app, root) = app("obj-settings");
    std::fs::write(root.join("big.obj"), QUAD).unwrap();
    let scaled = description("14xjzccnr6", "mesh", "MeshImport = { scale = 2 }");
    std::fs::write(root.join("big.obj.import.toml"), scaled).unwrap();
    let mesh = entity(&import(&mut app, "big.obj")["asset"]);
    let blob = app.registry.blob_id(MESH_BLOB).unwrap();
    let built = VgMesh::from_bytes(app.registry.blob(mesh, blob).unwrap()).unwrap();
    assert_eq!(built.quantization.position_extent, [2.0, 2.0, 0.0]);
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
fn a_scene_references_an_imported_mesh_by_id() {
    let (mut app, root) = app("scene");
    std::fs::write(root.join("quad.obj"), QUAD).unwrap();
    let imported = import(&mut app, "quad.obj");
    let mesh = entity(&imported["asset"]);
    let id = imported["id"].as_str().unwrap();
    let scene = json!({ "scene": { "MeshInstance": { "mesh": format!("@quad.obj#{id}") },
                                   "Transform": {} } });

    let root = app.invoke("scene.load", json!({ "scene": scene })).unwrap();
    let instance = entity(&root["root"]);
    assert_eq!(
        app.registry.get::<MeshInstance>(instance).unwrap().mesh,
        Some(mesh)
    );
    app.registry.spawn((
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
    assert_eq!(saved, scene, "the reference keeps the mesh's path and id");
}

#[test]
fn the_import_module_documents_everything_it_registers() {
    luna_app::testing::check_docs(|| app("contract").0, RENDER_IMPORT).unwrap();
}

#[test]
fn a_spot_light_survives_a_scene_round_trip() {
    let (mut app, _root) = app("spot");
    let scene = json!({ "scene": { "Transform": {}, "SpotLight": {
        "color": [0.25, 1.0, 0.5], "intensity": 30.0, "range": 7.0, "inner_angle": 0.2,
        "outer_angle": 0.6, "shadow_strength": 0.5 } } });
    let root = app.invoke("scene.load", json!({ "scene": scene })).unwrap();
    let e = entity(&root["root"]);
    let loaded = app
        .registry
        .get::<SpotLight>(e)
        .unwrap_or_else(|| panic!("the scene format does not know `SpotLight`"));
    let written = SpotLight {
        color: [0.25, 1.0, 0.5],
        intensity: 30.0,
        range: 7.0,
        inner_angle: 0.2,
        outer_angle: 0.6,
        // A field the file leaves out is the light's default: it casts a shadow, with no bias.
        cast_shadows: true,
        shadow_strength: 0.5,
        shadow_bias: 0.0,
    };
    assert_eq!(*loaded, written);
    let saved = app
        .invoke("scene.save", json!({ "root": e.to_bits() }))
        .unwrap();
    // Every field comes back out of the saved file, not only the component's name.
    let again = app.invoke("scene.load", json!({ "scene": saved })).unwrap();
    let again = app.registry.get::<SpotLight>(entity(&again["root"]));
    assert_eq!(
        again,
        Some(&written),
        "the saved scene changed the light: {saved}"
    );
}

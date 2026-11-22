//! glTF and GLB files imported through `luna.render_import.gltf`, on the null backend: meshes,
//! materials, textures and the node tree as parts of the asset. The test model is a stand-in for
//! the design examples' ship (`tests/assets/gen.py` writes it).

use std::path::{Path, PathBuf};

use luna_app::App;
use luna_ecs::{Entity, Prefab, Symbol};
use luna_renderer::*;
use luna_scene::{Asset, AssetsModule, Name, SceneModule, Transform};
use luna_vgeo::VgMesh;
use serde_json::{Value, json};

/// An App over a fresh project named after `test` holding the ship below `models/`.
fn app(test: &str) -> (App, PathBuf) {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("gltf-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("models")).unwrap();
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/assets");
    for file in ["ship.gltf", "ship.bin", "ship.glb", "flag.png"] {
        std::fs::copy(assets.join(file), root.join("models").join(file)).unwrap();
    }
    (open(&root), root)
}

/// An App rendering offscreen over the project at `root`.
fn open(root: &Path) -> App {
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
    app
}

fn import(app: &mut App, path: &str) -> Value {
    app.invoke("asset.import", json!({ "path": path }))
        .unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn entity(v: &Value) -> Entity {
    Entity::from_bits(v.as_u64().unwrap()).unwrap()
}

fn name(app: &App, e: Entity) -> String {
    let name = app.registry.get::<Name>(e).expect("a name").name;
    app.registry.symbol_name(Symbol(name)).unwrap().to_string()
}

/// The names of `e`'s children, in order.
fn children(app: &App, e: Entity) -> Vec<String> {
    app.registry.children(e).map(|c| name(app, c)).collect()
}

/// The entity below `e` at name path `path`.
fn part(app: &App, e: Entity, path: &str) -> Entity {
    path.split('/').fold(e, |at, n| {
        let found = app.registry.children(at).find(|&c| name(app, c) == n);
        found.unwrap_or_else(|| panic!("no `{n}` of `{path}`"))
    })
}

fn texels(app: &App, e: Entity) -> &[u8] {
    app.registry
        .blob(e, app.registry.blob_id(PIXELS_BLOB).unwrap())
        .unwrap()
}

fn mesh(app: &App, e: Entity) -> VgMesh {
    let blob = app.registry.blob_id(MESH_BLOB).unwrap();
    VgMesh::from_bytes(app.registry.blob(e, blob).unwrap()).unwrap()
}

/// The slots of a mesh's clusters.
fn slots(mesh: &VgMesh) -> Vec<u8> {
    let mut slots: Vec<u8> = mesh.clusters.iter().map(|c| c.material).collect();
    slots.sort();
    slots.dedup();
    slots
}

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
}

#[test]
fn a_gltf_imports_its_meshes_materials_textures_and_node_tree_as_parts() {
    let (mut app, _) = app("parts");
    let ship = entity(&import(&mut app, "models/ship.gltf")["asset"]);
    assert_eq!(app.registry.get::<Asset>(ship).unwrap().state, Asset::READY);
    assert_eq!(
        children(&app, ship),
        ["textures", "materials", "meshes", "scene"]
    );

    let textures = part(&app, ship, "textures");
    assert_eq!(children(&app, textures), ["hull_albedo", "hull_normal"]);
    let albedo = part(&app, textures, "hull_albedo");
    let four = Texture {
        width: 4,
        height: 4,
    };
    assert_eq!(app.registry.get::<Texture>(albedo), Some(&four));
    assert_eq!(&texels(&app, albedo)[..4], [200, 100, 50, 255]);

    let flag_png = luna_scene::find_path(&app.registry, "models/flag.png").expect("its own asset");
    let paint = part(&app, ship, "materials/hull_paint");
    let flag = part(&app, ship, "materials/flag");
    assert_eq!(
        children(&app, part(&app, ship, "materials")),
        ["hull_paint", "flag"]
    );
    let m = *app.registry.get::<Material>(paint).unwrap();
    assert_eq!(m.base_color, [0.25, 0.5, 0.75, 1.0]);
    assert_eq!((m.metallic, m.roughness), (0.1, 0.35));
    assert_eq!(m.base_color_tex, Some(albedo));
    assert_eq!(m.normal_tex, Some(part(&app, textures, "hull_normal")));
    let f = *app.registry.get::<Material>(flag).unwrap();
    assert_eq!(
        (f.emissive, f.base_color_tex),
        ([0.5, 0.0, 0.0], Some(flag_png))
    );
    // glTF names its emission image separately from the base colour one; ignoring it would make a
    // glowing panel import as a plain surface with no sign that anything was dropped.
    assert_eq!(f.emissive_tex, Some(flag_png));

    let hull = part(&app, ship, "meshes/hull");
    assert_eq!(
        slots(&mesh(&app, hull)),
        [0, 1],
        "a cluster slot per material"
    );
    let mut both = [None; MAX_MATERIAL_SLOTS];
    (both[0], both[1]) = (Some(paint), Some(flag));
    assert_eq!(
        app.registry.get::<MaterialSlots>(hull),
        Some(&MaterialSlots { materials: both })
    );
    let mast = part(&app, ship, "meshes/mast");
    assert_eq!(slots(&mesh(&app, mast)), [0]);
    assert!(app.registry.get::<MaterialSlots>(mast).is_none());

    let scene = part(&app, ship, "scene");
    assert!(app.registry.get::<Prefab>(scene).is_some());
    assert_eq!(
        children(&app, scene),
        ["hull", "rigging_helpers", "camera", "sun", "lamp", "torch"]
    );
    let node = |path: &str| part(&app, scene, path);
    assert_eq!(children(&app, node("hull")), ["mast", "mast_1"]);
    assert_eq!(children(&app, node("rigging_helpers")), ["node_4"]);
    assert!(app.registry.get::<Prefab>(node("hull/mast_1")).is_some());
    let t = app.registry.get::<Transform>(node("hull/mast_1")).unwrap();
    assert_eq!(t.translation, [1.0, 2.0, 0.0]);
    assert_eq!(
        app.registry.get::<MeshInstance>(node("hull")),
        Some(&MeshInstance {
            mesh: Some(hull),
            material: Some(hull)
        })
    );
    assert_eq!(
        app.registry.get::<MeshInstance>(node("hull/mast")),
        Some(&MeshInstance {
            mesh: Some(mast),
            material: Some(paint)
        })
    );
    let camera = app.registry.get::<Camera>(node("camera")).unwrap();
    assert_eq!((camera.fov_y, camera.near, camera.active), (0.8, 0.05, 0));
    let sun = app.registry.get::<DirectionalLight>(node("sun")).unwrap();
    assert_eq!((sun.color, sun.illuminance), ([1.0, 0.9, 0.8], 3.0));
    // A light shines down its entity's own -Z, as a glTF light does down its node's: the node's
    // rotation is the whole of where it points, here straight down.
    let aim = |path: &str| {
        let pose = app.registry.get::<Transform>(node(path)).unwrap();
        pose.world_from_local()
            .transform_vector3(glam::Vec3::NEG_Z)
            .to_array()
    };
    assert!(close(aim("sun"), [0.0, -1.0, 0.0]), "{:?}", aim("sun"));
    // An imported light casts a shadow as any other does.
    assert!(sun.cast_shadows && sun.shadow_strength == 1.0);
    let lamp = app.registry.get::<PointLight>(node("lamp")).unwrap();
    assert_eq!(
        (lamp.color, lamp.intensity, lamp.range),
        ([1.0, 0.5, 0.25], 20.0, 5.0)
    );
    // A spot keeps its cone: importing it as a point light would throw the angle away, and nothing
    // in the scene would say the light had changed shape.
    let torch = app.registry.get::<SpotLight>(node("torch")).unwrap();
    assert_eq!(
        (torch.color, torch.intensity, torch.range),
        ([0.25, 1.0, 0.5], 30.0, 7.0)
    );
    assert!(
        (torch.outer_angle - 0.6).abs() < 1e-5,
        "{}",
        torch.outer_angle
    );
    // Both angles of the cone: the inner one is where the falloff starts.
    assert!(
        (torch.inner_angle - 0.2).abs() < 1e-5,
        "{}",
        torch.inner_angle
    );
    assert!(close(aim("torch"), [0.0, 0.0, -1.0]), "{:?}", aim("torch"));
    assert!(
        app.registry.get::<PointLight>(node("torch")).is_none(),
        "a spot is not also a point light"
    );
}

#[test]
fn a_spot_on_a_turned_node_points_down_the_nodes_own_axis() {
    let (mut app, root) = app("turned-spot");
    // A spot under a parent turned a quarter round Y, itself turned a quarter round X. glTF aims
    // a light down its node's -Z; the node's rotation is what turns it, so the light keeps -Z and
    // the entity keeps the rotation, and neither is applied twice.
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let gltf = json!({
        "asset": { "version": "2.0" },
        "extensionsUsed": ["KHR_lights_punctual"],
        "extensions": { "KHR_lights_punctual": { "lights": [{
            "type": "spot",
            "color": [1.0, 1.0, 1.0],
            "intensity": 10.0,
            "range": 5.0,
            "spot": { "outerConeAngle": 0.6 }
        }] } },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [
            { "name": "arm", "rotation": [0.0, half, 0.0, half], "children": [1] },
            {
                "name": "torch",
                "rotation": [half, 0.0, 0.0, half],
                "extensions": { "KHR_lights_punctual": { "light": 0 } }
            }
        ]
    });
    std::fs::write(root.join("models/torch.gltf"), gltf.to_string()).unwrap();
    let asset = entity(&import(&mut app, "models/torch.gltf")["asset"]);
    let torch = part(&app, asset, "scene/arm/torch");
    let light = app.registry.get::<SpotLight>(torch).unwrap();
    // A cone with no inner angle named has none, which is glTF's own default: the light falls
    // off from the axis to the edge.
    assert_eq!((light.inner_angle, light.outer_angle), (0.0, 0.6));
    let pose = app.registry.get::<Transform>(torch).unwrap();
    assert_eq!(pose.rotation, [half, 0.0, 0.0, half]);
}

#[test]
fn a_gltf_material_treats_alpha_as_its_alpha_mode_says() {
    let (mut app, root) = app("alpha-modes");
    // The same half-transparent factor under each mode: only the mode says what the alpha means.
    let factor = r#""pbrMetallicRoughness":{"baseColorFactor":[1.0,1.0,1.0,0.5]}"#;
    let gltf = format!(
        r#"{{"asset":{{"version":"2.0"}},"materials":[
            {{"name":"solid",{factor}}},
            {{"name":"leaf","alphaMode":"MASK","alphaCutoff":0.25,{factor}}},
            {{"name":"fence","alphaMode":"MASK",{factor}}},
            {{"name":"glass","alphaMode":"BLEND",{factor}}}]}}"#
    );
    std::fs::write(root.join("models/modes.gltf"), gltf).unwrap();
    let asset = entity(&import(&mut app, "models/modes.gltf")["asset"]);
    let material = |name: &str| {
        let e = part(&app, asset, &format!("materials/{name}"));
        *app.registry.get::<Material>(e).unwrap()
    };
    // Each mode is the material's blend, and only MASK carries a cutoff.
    let modes = |name: &str| {
        let m = material(name);
        (m.blend, m.base_color[3], m.alpha_cutoff)
    };
    assert_eq!(modes("solid"), (Material::OPAQUE, 0.5, 0.0));
    assert_eq!(modes("leaf"), (Material::CUTOUT, 0.5, 0.25));
    assert_eq!(
        modes("fence"),
        (Material::CUTOUT, 0.5, 0.5),
        "the cutoff glTF defaults to"
    );
    assert_eq!(modes("glass"), (Material::BLEND, 0.5, 0.0));
}

#[test]
fn a_gltf_emissive_strength_scales_its_emissive_factor() {
    let (mut app, root) = app("emissive-strength");
    let gltf = r#"{"asset":{"version":"2.0"},"extensionsUsed":["KHR_materials_emissive_strength"],
        "materials":[
            {"name":"lamp","emissiveFactor":[1.0,0.5,0.25],
             "extensions":{"KHR_materials_emissive_strength":{"emissiveStrength":4.0}}},
            {"name":"plain","emissiveFactor":[1.0,0.5,0.25]}]}"#;
    std::fs::write(root.join("models/lamps.gltf"), gltf).unwrap();
    let asset = entity(&import(&mut app, "models/lamps.gltf")["asset"]);
    let emissive = |name: &str| {
        let e = part(&app, asset, &format!("materials/{name}"));
        app.registry.get::<Material>(e).unwrap().emissive
    };
    assert_eq!(emissive("lamp"), [4.0, 2.0, 1.0]);
    assert_eq!(emissive("plain"), [1.0, 0.5, 0.25]);
}

#[test]
fn a_glb_with_embedded_buffers_imports_like_the_gltf() {
    let (mut app, _) = app("glb");
    let gltf = entity(&import(&mut app, "models/ship.gltf")["asset"]);
    let glb = entity(&import(&mut app, "models/ship.glb")["asset"]);
    for path in [
        "textures/hull_albedo",
        "materials/flag",
        "meshes/hull",
        "scene/hull/mast_1",
        "scene/rigging_helpers/node_4",
        "scene/sun",
    ] {
        let (a, b) = (part(&app, gltf, path), part(&app, glb, path));
        assert_eq!(children(&app, a), children(&app, b), "{path}");
        let t = |e| app.registry.get::<Transform>(e).copied();
        assert_eq!(t(a), t(b), "{path}");
    }
    let p = "textures/hull_albedo";
    assert_eq!(
        texels(&app, part(&app, gltf, p)),
        texels(&app, part(&app, glb, p))
    );
    let blob = app.registry.blob_id(MESH_BLOB).unwrap();
    let hull = |e| app.registry.blob(part(&app, e, "meshes/hull"), blob);
    assert_eq!(hull(gltf), hull(glb));
    let flag = |e| {
        *app.registry
            .get::<Material>(part(&app, e, "materials/flag"))
            .unwrap()
    };
    assert_eq!(flag(gltf), flag(glb), "both reach the one flag image");
}

#[test]
fn an_external_image_of_a_gltf_is_a_shared_asset() {
    let (mut app, root) = app("external");
    let ship = entity(&import(&mut app, "models/ship.gltf")["asset"]);
    let flag_png = luna_scene::find_path(&app.registry, "models/flag.png").unwrap();
    let red = [255, 0, 0, 255].repeat(4);
    assert_eq!(texels(&app, flag_png), red);
    assert!(
        root.join("models/flag.png.import").exists(),
        "a description"
    );
    let textures = part(&app, ship, "textures");
    assert!(!children(&app, textures).contains(&"flag".to_string()));

    let forced = json!({ "path": "models/ship.gltf", "force": true });
    app.invoke("asset.import", forced).unwrap();
    let flag = part(&app, ship, "materials/flag");
    let material = app.registry.get::<Material>(flag).unwrap();
    assert_eq!(material.base_color_tex, Some(flag_png), "the same entity");
    let glb = entity(&import(&mut app, "models/ship.glb")["asset"]);
    let flag = part(&app, glb, "materials/flag");
    let material = app.registry.get::<Material>(flag).unwrap();
    assert_eq!(material.base_color_tex, Some(flag_png), "shared by both");
}

#[test]
fn the_gltf_scene_part_is_a_prefab_that_scenes_instance() {
    let (mut app, _) = app("instance");
    let out = import(&mut app, "models/ship.gltf");
    let (ship, id) = (
        entity(&out["asset"]),
        out["id"].as_str().unwrap().to_string(),
    );
    let scene = json!({ "scene": {}, "entity": [{
        "name": "ship",
        "from": format!("@models/ship.gltf#{id}:scene"),
        "Transform": { "translation": [0, 0, -20] },
    }] });
    let loaded = app.invoke("scene.load", json!({ "scene": scene })).unwrap();
    let instance = part(&app, entity(&loaded["root"]), "ship");
    assert!(app.registry.get::<Prefab>(instance).is_none());
    let hull = part(&app, instance, "hull");
    assert!(app.registry.get::<Prefab>(hull).is_none());
    let drawn = app.registry.get::<MeshInstance>(hull).unwrap().mesh;
    assert_eq!(
        drawn,
        Some(part(&app, ship, "meshes/hull")),
        "the shared mesh"
    );

    app.registry.spawn((
        Transform::from_translation([0.0, 2.0, 10.0]),
        Camera::default(),
    ));
    app.update();
    let stats = app.invoke("render.stats", json!({})).unwrap();
    // The hull and two masts of the instance; the asset's own tree is a prefab.
    assert_eq!(
        (&stats["meshes"], &stats["instances"]),
        (&json!(2), &json!(3))
    );
}

#[test]
fn extracting_a_gltf_material_keeps_it_across_reimports() {
    let (mut app, root) = app("extract");
    let ship = entity(&import(&mut app, "models/ship.gltf")["asset"]);
    let flag = part(&app, ship, "materials/flag");
    let args = json!({ "entity": flag.to_bits(), "path": "models/ship_flag.material" });
    let made = app.invoke("asset.create", args).unwrap();
    let (extracted, id) = (entity(&made["asset"]), made["id"].as_str().unwrap());
    let description = std::fs::read_to_string(root.join("models/ship.gltf.import")).unwrap();
    let entry = format!(
        "\n[[entity]]\nname = \"root/materials/flag\"\nuse = \"@models/ship_flag.material#{id}\"\n"
    );
    assert!(description.ends_with(&entry), "{description}");
    let hull = part(&app, ship, "meshes/hull");
    let slot = |app: &App| app.registry.get::<MaterialSlots>(hull).unwrap().materials[1];
    assert_eq!(slot(&app), Some(extracted));

    // Tuned by hand, then imported again here and in a new session.
    let file = root.join("models/ship_flag.material");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("roughness = 0.8", "roughness = 0.2")).unwrap();
    let tuned = std::fs::read_to_string(&file).unwrap();
    let forced = json!({ "path": "models/ship.gltf", "force": true });
    app.invoke("asset.import", forced).unwrap();
    assert_eq!(slot(&app), Some(extracted));
    assert_eq!(
        children(&app, part(&app, ship, "materials")),
        ["hull_paint"]
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), tuned);

    let mut again = open(&root);
    let ship = entity(&import(&mut again, "models/ship.gltf")["asset"]);
    let hull = part(&again, ship, "meshes/hull");
    let used = again.registry.get::<MaterialSlots>(hull).unwrap().materials[1].unwrap();
    let material = again.registry.get::<Material>(used).unwrap();
    assert_eq!(material.roughness, 0.2);
    let flag_png = luna_scene::find_path(&again.registry, "models/flag.png");
    assert_eq!(material.base_color_tex, flag_png);
}

#[test]
fn a_gltf_part_named_with_a_space_is_imported_as_a_word_and_extracts() {
    let (mut app, root) = app("extract-spaced");
    let gltf = r#"{"asset":{"version":"2.0"},"materials":[{"name":"Left Door"}]}"#;
    std::fs::write(root.join("models/door.gltf"), gltf).unwrap();
    let asset = entity(&import(&mut app, "models/door.gltf")["asset"]);
    assert_eq!(
        children(&app, part(&app, asset, "materials")),
        ["Left_Door"]
    );
    let door = part(&app, asset, "materials/Left_Door");
    let args = json!({ "entity": door.to_bits(), "path": "models/door.material" });
    let made = app.invoke("asset.create", args).unwrap();
    let id = made["id"].as_str().unwrap();
    let description = std::fs::read_to_string(root.join("models/door.gltf.import")).unwrap();
    let entry = format!(
        "\n[[entity]]\nname = \"root/materials/Left_Door\"\nuse = \"@models/door.material#{id}\"\n"
    );
    assert!(description.ends_with(&entry), "{description}");
    // The description still reads: a new session imports the file again.
    import(&mut open(&root), "models/door.gltf");
}

#[test]
fn extracting_a_part_whose_name_is_no_name_is_refused_before_anything_is_written() {
    let (mut app, root) = app("extract-unnameable");
    let ship = entity(&import(&mut app, "models/ship.gltf")["asset"]);
    let flag = part(&app, ship, "materials/flag");
    // Nothing keeps a module from renaming a part, and a `Name` is any text, but a name in a
    // file holds no `/`, `:` or `#`.
    let name = app.registry.intern("Left:Door").0;
    app.registry.insert(flag, (Name { name },));
    let description = root.join("models/ship.gltf.import");
    let before = std::fs::read(&description).unwrap();

    let args = json!({ "entity": flag.to_bits(), "path": "models/door.material" });
    let err = app.invoke("asset.create", args).unwrap_err();
    assert!(matches!(err, luna_app::CapError::InvalidArgs(_)), "{err}");
    assert!(err.to_string().contains("Left:Door"), "{err}");
    assert_eq!(
        std::fs::read(&description).unwrap(),
        before,
        "the description"
    );
    assert!(
        !root.join("models/door.material").exists(),
        "no file is made"
    );
    assert!(app.registry.contains(flag), "the part stays");
    // The project still imports in a new session.
    import(&mut open(&root), "models/ship.gltf");
}

#[test]
fn scale_and_max_texture_size_settings_change_the_output() {
    let (mut app, root) = app("settings");
    let settings = "[import]\nid = \"w84e430t70\"\nimporter = \"luna.render_import.gltf\"\n\
                    GltfImport = { scale = 2, max_texture_size = 2, cameras = false, lights = false }\n";
    std::fs::write(root.join("models/ship.gltf.import"), settings).unwrap();
    let ship = entity(&import(&mut app, "models/ship.gltf")["asset"]);
    let hull = mesh(&app, part(&app, ship, "meshes/hull"));
    assert_eq!(hull.quantization.position_extent, [4.0, 2.0, 0.0]);
    let node = part(&app, ship, "scene/hull");
    let t = app.registry.get::<Transform>(node).unwrap();
    assert_eq!((t.translation, t.scale), ([0.0, 2.0, 0.0], [1.0; 3]));
    let albedo = part(&app, ship, "textures/hull_albedo");
    let two = Texture {
        width: 2,
        height: 2,
    };
    assert_eq!(app.registry.get::<Texture>(albedo), Some(&two));
    let scene = part(&app, ship, "scene");
    let (camera, sun) = (part(&app, scene, "camera"), part(&app, scene, "sun"));
    assert!(app.registry.get::<Camera>(camera).is_none());
    assert!(app.registry.get::<DirectionalLight>(sun).is_none());
}

#[test]
fn a_broken_gltf_fails_its_import() {
    let (mut app, root) = app("broken");
    std::fs::write(root.join("models/bad.gltf"), "{ not json").unwrap();
    let err = app
        .invoke("asset.import", json!({ "path": "models/bad.gltf" }))
        .unwrap_err();
    assert!(matches!(err, luna_app::CapError::InvalidArgs(_)), "{err}");
    std::fs::remove_file(root.join("models/ship.bin")).unwrap();
    let err = app
        .invoke("asset.import", json!({ "path": "models/ship.gltf" }))
        .unwrap_err();
    assert!(err.to_string().contains("ship.bin"), "{err}");
}

/// What the GPU draws of a frame; written as `<LUNA_SHOTS>/<name>.png` when that is set.
fn shot(app: &mut App, name: &str) -> Image {
    app.update();
    let handle = luna_renderer::renderer_handle(&app.registry).unwrap();
    let image = handle.with(|r| r.read_frame()).unwrap().unwrap();
    if let Some(dir) = std::env::var_os("LUNA_SHOTS") {
        std::fs::create_dir_all(&dir).unwrap();
        image
            .write_png(&Path::new(&dir).join(format!("{name}.png")))
            .unwrap();
    }
    image
}

#[test]
fn the_imported_ship_and_svg_render_on_the_gpu() {
    let (_, root) = app("gpu");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/assets/halves.svg"),
        root.join("halves.svg"),
    )
    .unwrap();
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 320,
            height: 240,
        },
        backend: Backend::WebGpu,
        ..RendererConfig::default()
    };
    if let Err(e) = app.add_module(RendererModule::new(config)) {
        println!("skipping: {e}");
        return;
    }
    app.add_module(RenderImportModule).unwrap();
    let out = import(&mut app, "models/ship.gltf");
    let (ship, id) = (
        entity(&out["asset"]),
        out["id"].as_str().unwrap().to_string(),
    );
    let from = format!("@models/ship.gltf#{id}:scene");
    let scene = json!({ "scene": {}, "entity": [{ "name": "ship", "from": from }] });
    app.invoke("scene.load", json!({ "scene": scene })).unwrap();
    // Lit from the front, where the model's quads face.
    app.registry.spawn((
        Transform::looking_along([0.3, -0.3, -1.0]),
        DirectionalLight {
            color: [1.0; 3],
            illuminance: 3.0,
            ..DirectionalLight::default()
        },
    ));
    let camera = app.registry.spawn((
        Transform::from_translation([1.0, 2.5, 6.0]),
        Camera::default(),
    ));
    let image = shot(&mut app, "ship");
    let sky = image.pixel(0, 0);
    let drawn = (0..image.width * image.height)
        .filter(|i| image.pixel(i % image.width, i / image.width) != sky)
        .count();
    assert!(drawn > 1000, "the ship covers {drawn} pixels");

    // The SVG on the model's unit quad, filling the view.
    let svg = entity(&import(&mut app, "halves.svg")["asset"]);
    let material = app.registry.spawn((Material {
        base_color: [1.0; 4],
        base_color_tex: Some(svg),
        ..Material::default()
    },));
    let quad = Some(part(&app, ship, "meshes/mast"));
    app.registry.spawn((
        Transform::from_translation([20.0, 0.0, 0.0]),
        MeshInstance {
            mesh: quad,
            material: Some(material),
        },
    ));
    *app.registry.get_mut::<Transform>(camera).unwrap() =
        Transform::from_translation([20.5, 0.5, 0.9]);
    let image = shot(&mut app, "svg");
    let (left, right) = (image.pixel(100, 120), image.pixel(220, 120));
    assert!(left[0] > 2 * left[2].max(10), "red on the left: {left:?}");
    assert!(
        right[2] > 2 * right[0].max(10),
        "blue on the right: {right:?}"
    );
}

//! The demo App on the null backend: scene contents and fly-camera controls, no window or GPU.

use std::time::Duration;

use glam::{Quat, Vec3};
use luna::luna_platform::Instant;
use luna::luna_renderer::{Backend, Camera, RendererConfig, Target};
use luna::luna_scene::Transform;
use luna::{App, InputEvent, KeyCode, MouseButton, PlatformFrame, Time};
use serde_json::{Value, json};

fn demo() -> App {
    luna_demo::app(RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 48,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    })
}

/// Runs one frame with `events`, as the platform loop hands them over.
fn step(app: &mut App, events: Vec<InputEvent>, time: &Time) -> bool {
    luna::step(
        app,
        PlatformFrame {
            events,
            time: *time,
        },
    )
}

fn key(code: KeyCode, pressed: bool) -> InputEvent {
    InputEvent::Key(luna::luna_platform::KeyInput {
        code: Some(code),
        key: luna::luna_platform::parse_key("a").unwrap(),
        text: None,
        pressed,
        repeat: false,
        modifiers: Default::default(),
    })
}

fn button(button: MouseButton) -> InputEvent {
    InputEvent::MouseButton {
        button,
        pressed: true,
    }
}

fn moved(x: f32, y: f32) -> InputEvent {
    InputEvent::PointerMoved { x, y }
}

/// A frame clock whose last frame took `secs`.
fn time(secs: f32) -> Time {
    let start = Instant::now();
    let mut time = Time::new(start);
    time.tick(start + Duration::from_secs_f32(secs));
    time
}

fn camera(app: &mut App) -> Transform {
    let mut found = None;
    app.registry
        .query::<(&Transform, &Camera)>()
        .for_each(&mut app.registry, |(t, c)| {
            if c.active != 0 {
                found = Some(*t);
            }
        });
    found.expect("the demo has an active camera")
}

fn forward(t: &Transform) -> Vec3 {
    Quat::from_array(t.rotation) * Vec3::NEG_Z
}

fn up(t: &Transform) -> Vec3 {
    Quat::from_array(t.rotation) * Vec3::Y
}

fn translation(t: &Transform) -> Vec3 {
    Vec3::from_array(t.translation)
}

#[test]
fn the_scene_has_spheres_a_ground_and_lights_in_view() {
    let mut app = demo();
    step(&mut app, vec![], &time(0.016));
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["error"], json!(null));
    assert_eq!(
        stats["instances"], 56,
        "25 spheres, the ground, a pyramid of 28 boxes and 2 thrown balls"
    );
    assert_eq!(stats["lights"], 5, "the sun and 4 point lights");
    // Visibility is counted on the GPU; the headless null backend reports no count.
    if let Some(visible) = stats["visible_instances"].as_u64() {
        assert!(
            visible >= 20,
            "most spheres face the camera ({visible} visible)"
        );
    }
    use luna::luna_renderer::{MESH_BLOB, Material, Mesh};
    let blob = app.registry.blob_id(MESH_BLOB).unwrap();
    let mut meshes = vec![];
    app.registry
        .query::<(luna::Entity, &Mesh)>()
        .for_each(&mut app.registry, |(e, _)| meshes.push(e));
    let clusters: Vec<usize> = meshes
        .into_iter()
        .map(|e| {
            let bytes = app.registry.blob(e, blob).unwrap();
            luna_vgeo::VgMesh::from_bytes(bytes).unwrap().clusters.len()
        })
        .collect();
    assert_eq!(clusters.len(), 2, "a sphere and a cube");
    let sphere_clusters = clusters.into_iter().max().unwrap();
    assert!(
        sphere_clusters > 1000,
        "the sphere is high-poly ({sphere_clusters} clusters)"
    );
    let mut textured = 0;
    app.registry
        .query::<&Material>()
        .for_each(&mut app.registry, |m| {
            textured += m.base_color_tex.is_some() as u32
        });
    assert_eq!(textured, 5, "the diagonal spheres wear the checker texture");
}

fn translation_of(app: &App, entity: u64) -> Vec3 {
    let e = luna::Entity::from_bits(entity).unwrap();
    translation(app.registry.get::<Transform>(e).unwrap())
}

#[test]
fn every_scene_object_is_a_physics_body_and_the_thrown_balls_move() {
    let mut app = demo();
    // Long enough for one fixed step, whose sync-in creates the bodies.
    step(&mut app, vec![], &time(0.02));
    let stats = app.invoke("physics.stats", json!({})).unwrap();
    assert_eq!(stats["bodies"], 56);
    let before = stats["steps"].as_u64().unwrap();
    for _ in 0..30 {
        step(&mut app, vec![], &time(1.0 / 60.0));
    }
    let after = app.invoke("physics.stats", json!({})).unwrap();
    assert!(after["steps"].as_u64().unwrap() >= before + 29, "{after}");
    assert!(
        after["active_bodies"].as_u64().unwrap() >= 2,
        "the balls fall"
    );
}

#[test]
fn a_box_spawned_as_a_rigid_body_is_drawn_and_lands() {
    use luna_physics_module::{MotionType, RigidBody, ShapeDesc, Velocity};
    let mut app = demo();
    step(&mut app, vec![], &time(0.016));
    let at = Transform {
        translation: [10.0, 3.0, 8.0],
        ..Transform::IDENTITY
    };
    let shape = ShapeDesc::Box {
        half_extents: [0.4; 3],
    };
    let body = RigidBody::new(None, MotionType::Dynamic);
    let spawned =
        luna_physics_module::spawn_body(&mut app.registry, shape, body, at, Velocity::default());
    let e = spawned.unwrap().to_bits();
    for _ in 0..120 {
        step(&mut app, vec![], &time(1.0 / 60.0));
    }
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["instances"], 57, "the new box is drawn");
    let body = luna::Entity::from_bits(e).unwrap();
    let looks = drawn_children(&app, body);
    assert_eq!(looks.len(), 1, "one child draws it");
    let t = app.registry.get::<Transform>(looks[0]).unwrap();
    assert_eq!(t.scale, [0.4; 3], "drawn at its size");
    assert!(
        (translation_of(&app, e).y - 0.4).abs() < 0.03,
        "resting on the ground"
    );
}

/// The children of `e` holding a `MeshInstance`.
fn drawn_children(app: &App, e: luna::Entity) -> Vec<luna::Entity> {
    use luna::luna_renderer::MeshInstance;
    let children = app.registry.children(e);
    children
        .filter(|&c| app.registry.get::<MeshInstance>(c).is_some())
        .collect()
}

#[test]
fn the_demo_modules_keep_the_module_contract_and_reloading_them_spawns_nothing() {
    use luna::luna_app::testing::check_module;
    check_module(demo, "demo.camera").unwrap();
    check_module(demo, "demo.bodies").unwrap();
    check_module(demo, "demo.ui").unwrap();
    let mut app = demo();
    assert_eq!(
        app.module("demo.camera").unwrap().systems,
        ["demo.camera.fly"]
    );
    assert_eq!(
        app.module("demo.bodies").unwrap().systems,
        ["demo.bodies.draw"]
    );
    let instances = |app: &mut App| {
        step(app, vec![], &time(0.016));
        app.invoke("render.stats", json!({})).unwrap()["instances"].clone()
    };
    let before = instances(&mut app);
    app.reload_module("demo.camera").unwrap();
    app.reload_module("demo.bodies").unwrap();
    assert_eq!(
        instances(&mut app),
        before,
        "a reload spawns no second scene"
    );
}

#[test]
fn every_system_lives_in_a_module() {
    let mut app = demo();
    let list = app.invoke("schedule.list", json!({})).unwrap();
    let systems: Vec<&serde_json::Value> = list["stages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| s["systems"].as_array().unwrap())
        .collect();
    assert!(systems.len() > 10, "{list}");
    for s in systems {
        assert!(s["module"].is_string(), "{s}");
    }
}

#[test]
fn the_scene_is_a_file_whose_meshes_and_texture_are_imported_assets() {
    use luna::luna_renderer::{Mesh, Texture};
    use luna::luna_scene::{Asset, AssetId};
    let mut app = demo();
    let mut assets = vec![];
    app.registry
        .query::<(luna::Entity, &Asset, &AssetId)>()
        .for_each(&mut app.registry, |(e, a, _)| assets.push((e, a.state)));
    assert_eq!(
        assets.len(),
        6,
        "two meshes, a texture, two fonts and a video"
    );
    for (e, state) in assets {
        assert_eq!(state, Asset::READY);
        let w = &app.registry;
        assert!(
            w.get::<Mesh>(e).is_some()
                || w.get::<Texture>(e).is_some()
                || w.get::<luna::luna_ui::text::UiFont>(e).is_some()
                || w.get::<luna::luna_video::VideoStream>(e).is_some()
        );
    }
    // Everything the scene file holds is under its root, which carries the looks of bodies
    // without a mesh; the bodies under it are still simulated.
    let mut roots = vec![];
    app.registry
        .query::<(luna::Entity, &luna_demo::Looks)>()
        .for_each(&mut app.registry, |(e, _)| roots.push(e));
    assert_eq!(roots.len(), 1);
    assert_eq!(
        app.registry.children(roots[0]).count(),
        99,
        "the scene file's entities"
    );
    step(&mut app, vec![], &time(0.02));
    let stats = app.invoke("physics.stats", json!({})).unwrap();
    assert_eq!(stats["bodies"], 56);
}

#[test]
fn the_move_actions_fly_the_camera_whatever_key_they_are_bound_to() {
    let mut app = demo();
    let rebind = json!({ "actions": { "move_forward": { "bindings": ["code:KeyI"] } } });
    luna::luna_platform_module::set_actions(&mut app.registry, &rebind).unwrap();
    let before = camera(&mut app);
    step(&mut app, vec![key(KeyCode::KeyW, true)], &time(0.5));
    assert_eq!(
        camera(&mut app).translation,
        before.translation,
        "W is unbound"
    );
    let swap = vec![key(KeyCode::KeyW, false), key(KeyCode::KeyI, true)];
    step(&mut app, swap, &time(0.5));
    let moved = translation(&camera(&mut app)) - translation(&before);
    assert!(
        moved.normalize().dot(forward(&before)) > 0.999,
        "moved {moved}"
    );
}

#[test]
fn the_platform_capabilities_are_available() {
    let mut app = demo();
    step(&mut app, vec![], &time(0.016));
    let info = app.invoke("platform.get", json!({})).unwrap();
    assert_eq!(info["frame"], 1);
}

#[test]
fn holding_w_flies_forward_and_d_strafes_right() {
    let mut app = demo();
    let before = camera(&mut app);
    step(&mut app, vec![key(KeyCode::KeyW, true)], &time(0.5));
    let after = camera(&mut app);
    let moved = translation(&after) - translation(&before);
    assert!(moved.length() > 1.0, "moved {moved}");
    assert!(moved.normalize().dot(forward(&before)) > 0.999);

    let swap = vec![key(KeyCode::KeyW, false), key(KeyCode::KeyD, true)];
    step(&mut app, swap, &time(0.5));
    let strafed = translation(&camera(&mut app)) - translation(&after);
    let right = forward(&after).cross(up(&after)).normalize();
    assert!(strafed.normalize().dot(right) > 0.999);
}

#[test]
fn dragging_the_mouse_right_turns_the_view_right() {
    let mut app = demo();
    let before = camera(&mut app);
    let press = vec![button(MouseButton::Left), moved(100.0, 100.0)];
    step(&mut app, press, &time(0.016));
    step(&mut app, vec![moved(140.0, 100.0)], &time(0.016));
    let after = camera(&mut app);
    assert_eq!(after.translation, before.translation);
    let right = forward(&before).cross(Vec3::Y).normalize();
    assert!(forward(&after).dot(right) > 0.05, "the view turned right");
}

#[test]
fn moving_the_cursor_without_a_button_held_does_not_turn() {
    let mut app = demo();
    let before = camera(&mut app);
    step(&mut app, vec![moved(100.0, 100.0)], &time(0.016));
    step(&mut app, vec![moved(300.0, 250.0)], &time(0.016));
    assert_eq!(camera(&mut app).rotation, before.rotation);
}

#[test]
fn dragging_far_up_stops_short_of_looking_straight_up() {
    let mut app = demo();
    let press = vec![button(MouseButton::Right), moved(100.0, 5000.0)];
    step(&mut app, press, &time(0.016));
    step(&mut app, vec![moved(100.0, 0.0)], &time(0.016));
    let after = camera(&mut app);
    assert!(forward(&after).y > 0.9, "looking up");
    assert!(up(&after).y > 0.0, "the view did not flip over");
}

#[test]
fn scrolling_the_wheel_moves_along_the_view() {
    let mut app = demo();
    let before = camera(&mut app);
    step(
        &mut app,
        vec![InputEvent::Wheel { x: 0.0, y: 2.0 }],
        &time(0.016),
    );
    let moved = translation(&camera(&mut app)) - translation(&before);
    assert!(moved.length() > 0.5);
    assert!(moved.normalize().dot(forward(&before)) > 0.999);
}

/// Builds `scripts/advanced_scene.ts` with one `script.eval`; returns the named entities.
fn build_advanced_scene(app: &mut App) -> std::collections::BTreeMap<String, u64> {
    let host = app
        .registry
        .find_singleton(luna::luna_script::MODULE)
        .unwrap();
    let settings = app
        .registry
        .get_mut::<luna::luna_script::ScriptSettings>(host);
    settings.unwrap().eval = 1;
    let code = include_str!("../scripts/advanced_scene.ts");
    let grants = json!({ "registry_write": ["*"], "invoke": ["physics"] });
    let out = app
        .invoke("script.eval", json!({ "code": code, "grants": grants }))
        .unwrap();
    serde_json::from_value(out["value"].clone()).unwrap()
}

#[test]
fn the_advanced_scene_draws_chain_character_soft_bodies_car_ragdoll_and_hair() {
    let mut app = demo();
    step(&mut app, vec![], &time(0.016));
    let named = build_advanced_scene(&mut app);
    for _ in 0..60 {
        step(&mut app, vec![], &time(1.0 / 60.0));
    }
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["error"], json!(null));
    // 56 scene bodies, 5 links, the walker, the car body and its 4 wheels, 12 ragdoll parts and
    // the head (hair is not simulated on the null backend).
    let instances = stats["instances"].as_u64().unwrap();
    assert_eq!(instances, 56 + 5 + 1 + 1 + 4 + 12 + 1, "{stats}");
    // The cloth, the rope, the soft sphere and the soft cube are dynamic meshes: the 16 x 16
    // cloth's 450 triangles, 20 rope segments of 8 quads, the sphere's 320 and the cube's 6
    // faces of 4 x 4 quads.
    assert_eq!(stats["dynamic_meshes"], 4, "{stats}");
    assert_eq!(
        stats["dynamic_triangles"],
        450 + 20 * 16 + 320 + 6 * 32,
        "{stats}"
    );
    // The chain swung down from its pivot.
    assert!(translation_of(&app, named["link4"]).y < 3.5);
    // The car's wheels are its children, each drawn by a child of its own; the chassis keeps
    // scale 1, so the wheels do not inherit the size of its box.
    let car = luna::Entity::from_bits(named["car"]).unwrap();
    assert_eq!(app.registry.get::<Transform>(car).unwrap().scale, [1.0; 3]);
    let wheels: Vec<luna::Entity> = app
        .registry
        .children(car)
        .filter(|&c| {
            app.registry
                .get::<luna_physics_module::vehicle::VehicleWheel>(c)
                .is_some()
        })
        .collect();
    assert_eq!(wheels.len(), 4);
    for w in wheels {
        assert_eq!(drawn_children(&app, w).len(), 1, "wheel {w:?} is drawn");
    }
    let hair = app
        .invoke("physics_hair.get", json!({"entity": named["head"]}))
        .unwrap();
    assert_eq!(hair["strands"], 128);
}

#[test]
fn the_demo_modules_document_everything_they_register() {
    for module in ["demo.camera", "demo.bodies", "demo.ui"] {
        let report = luna::luna_app::testing::check_docs(demo, module).unwrap();
        assert_eq!(
            report.translations,
            [],
            "{module}: every entry translated and fresh"
        );
    }
}

/// The ids `docs.search` ranks for `query`, best first.
fn search(app: &mut App, query: &str, kind: Option<&str>) -> Vec<String> {
    let mut args = json!({ "query": query, "limit": 5 });
    if let Some(k) = kind {
        args["kind"] = json!(k);
    }
    let found = app.invoke("docs.search", args).unwrap();
    let hits = found["hits"].as_array().unwrap();
    hits.iter()
        .map(|h| h["id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn the_golden_doc_queries_find_their_entries_in_the_engine_s_store() {
    let mut app = demo();
    let spawn = search(&mut app, "spawn entity", None);
    assert!(
        spawn[..3].contains(&"op.ecs.edit_entities".into()),
        "{spawn:?}"
    );
    let debug = search(&mut app, "debug view", None);
    assert_eq!(debug[0], "luna-renderer::RenderSettings", "{debug:?}");
    let hot = search(&mut app, "hot reload module", None);
    assert!(hot.contains(&"op.module.hot_reload".into()), "{hot:?}");
    let deferred = search(&mut app, "延迟渲染", None);
    assert_eq!(deferred[0], "op.render.deferred", "{deferred:?}");
    let english = app
        .invoke("docs.get", json!({ "id": "op.render.deferred" }))
        .unwrap();
    assert!(
        !english["entry"]["keywords"].to_string().contains("延迟"),
        "the Chinese query reaches it through its translation: {}",
        english["entry"]
    );
    let drop = search(&mut app, "drop a rigid body", None);
    assert_eq!(drop[0], "op.physics.drop_body", "{drop:?}");
}

#[test]
fn a_chinese_keyword_reaches_script_eval_through_its_translation_with_lang_left_at_en() {
    let mut app = demo();
    let found = search(&mut app, "执行脚本", None);
    assert_eq!(found[0], "script.eval", "{found:?}");
    let english = app
        .invoke("docs.get", json!({ "id": "script.eval" }))
        .unwrap();
    assert_eq!(english["entry"]["lang"], "en");
    assert!(
        !english["entry"]["keywords"].to_string().contains("执行"),
        "its descriptor's keywords are English: {}",
        english["entry"]
    );
}

#[test]
fn every_declaration_of_every_module_has_a_doc() {
    let mut app = demo();
    app.add_module(luna::luna_logic::LogicModule).unwrap();
    let mut wanted: Vec<(&str, String)> = Vec::new();
    for m in app.modules() {
        let Some(exports) = app.exports(&m.manifest.name) else {
            continue;
        };
        let owned = exports.owned;
        wanted.extend(owned.components.into_iter().map(|c| ("component", c)));
        wanted.extend(owned.channels.into_iter().map(|c| ("channel", c)));
        for d in &exports.apis {
            let table = d["api"]["name"].as_str().unwrap();
            for f in d["functions"].as_array().unwrap() {
                wanted.push(("api", format!("{table}.{}", f["name"].as_str().unwrap())));
            }
        }
    }
    let caps = app.capabilities().iter().map(|(_, d)| d.id.clone());
    wanted.extend(
        caps.collect::<Vec<_>>()
            .into_iter()
            .map(|c| ("capability", c)),
    );
    let singletons = app.registry.singletons().map(|(n, _)| n.to_string());
    wanted.extend(
        singletons
            .collect::<Vec<_>>()
            .into_iter()
            .map(|s| ("singleton", s)),
    );
    let abi: serde_json::Value =
        serde_json::from_str(include_str!("../../../crates/luna-abi/abi.json")).unwrap();
    for f in abi["functions"].as_array().unwrap() {
        let kind = match f["surfaces"][0].as_str().unwrap() {
            "host" => "host_function",
            _ => "c_function",
        };
        wanted.push((kind, f["name"].as_str().unwrap().to_string()));
    }
    let mut missing = Vec::new();
    for (kind, id) in &wanted {
        let Ok(got) = app.invoke("docs.get", json!({ "id": id })) else {
            missing.push(format!("{kind} {id}"));
            continue;
        };
        let e = &got["entry"];
        if e["kind"] != *kind || e["summary"].as_str().is_none_or(str::is_empty) {
            missing.push(format!("{kind} {id}"));
        }
        if *kind != "capability" {
            continue;
        }
        // A capability's params are its input schema's properties, each with its description.
        let schema = &got["capability"]["input_schema"]["properties"];
        let described = schema.as_object().into_iter().flatten();
        let mut want: Vec<(String, Value)> = described
            .map(|(n, p)| (n.clone(), p["description"].clone()))
            .collect();
        let params = e["params"].as_array().into_iter().flatten();
        let mut got: Vec<(String, Value)> = params
            .map(|p| {
                (
                    p["name"].as_str().unwrap().to_string(),
                    p["summary"].clone(),
                )
            })
            .collect();
        want.sort_by(|a, b| a.0.cmp(&b.0));
        got.sort_by(|a, b| a.0.cmp(&b.0));
        if got != want {
            missing.push(format!("{kind} {id}: params {got:?}, its schema {want:?}"));
        }
    }
    assert!(wanted.len() > 500, "{} declarations", wanted.len());
    assert!(
        missing.is_empty(),
        "declarations without a doc: {missing:?}"
    );
}

#[test]
fn a_chinese_query_reaches_the_text_edit_component_through_its_translation() {
    let mut app = demo();
    let found = search(&mut app, "文本框", None);
    assert!(
        found.iter().take(3).any(|id| id == "luna-ui::UiTextEdit"),
        "{found:?}"
    );
    let english = app
        .invoke("docs.get", json!({ "id": "luna-ui::UiTextEdit" }))
        .unwrap();
    assert!(
        !english["entry"]["keywords"].to_string().contains("文本框"),
        "the English file holds no Chinese keyword: {}",
        english["entry"]
    );
}

/// Chinese queries a reader would type, each with the entry it must find through its
/// translation: in the top three with `lang` left at `en`, and served in Chinese with `zh-CN`.
const CHINESE_GOLDEN_QUERIES: &[(&str, &str)] = &[
    ("生成实体", "op.ecs.edit_entities"),
    ("剪贴板", "platform.clipboard.get"),
    ("随机数", "luna-logic::Rng"),
    ("释放缓冲区", "luna_buf_free"),
    ("标记变更", "mark_changed"),
    ("碰撞组", "luna_physics_add_group_filter"),
    ("刚体组件", "luna-physics-module::RigidBody"),
    ("射线检测", "luna.physics.query.v1.raycast"),
    ("加载场景", "scene.load"),
    ("泛光", "luna-renderer::BloomSettings"),
    ("贴花", "luna-renderer::Decal"),
    ("截图", "render.screenshot"),
    ("取色器", "luna-ui::UiColorPicker"),
    ("文件对话框", "luna-ui::UiFileDialog"),
    ("模拟点击", "ui.input.click"),
    ("代码补全", "luna.ui.code_edit.v1.completion"),
    ("创建树项", "luna.ui.tree.v1.create_item"),
    ("导入字体", "luna.ui_import.font.v2.import"),
    ("生成计数器", "counter_js.spawn"),
    ("设置增益", "counter_js.gain.set"),
];

#[test]
fn chinese_golden_queries_find_their_entries() {
    let mut app = demo();
    app.add_module(luna::luna_logic::LogicModule).unwrap();
    for (query, id) in CHINESE_GOLDEN_QUERIES {
        let found = search(&mut app, query, None);
        assert!(found.iter().take(3).any(|h| h == id), "{query}: {found:?}");
        let args = json!({ "query": query, "lang": "zh-CN", "limit": 3 });
        let found = app.invoke("docs.search", args).unwrap();
        let hits = found["hits"].as_array().unwrap();
        let hit = hits.iter().find(|h| h["id"] == *id);
        let hit = hit.unwrap_or_else(|| panic!("{query} with zh-CN: {found}"));
        assert_eq!(hit["lang"], "zh-CN", "{query}: {hit}");
    }
}

#[test]
fn the_assets_singleton_is_served_in_chinese_in_an_app_built_from_a_project() {
    let mut app = demo();
    let got = app
        .invoke("docs.get", json!({ "id": "luna.assets", "lang": "zh-CN" }))
        .unwrap();
    let e = &got["entry"];
    assert_eq!(e["lang"], "zh-CN", "{e}");
    assert!(e.get("stale").is_none(), "{e}");
}

#[test]
fn search_with_lang_zh_cn_serves_the_deferred_operation_s_chinese_summary() {
    let mut app = demo();
    let args = json!({ "query": "延迟渲染", "lang": "zh-CN", "limit": 5 });
    let found = app.invoke("docs.search", args).unwrap();
    let hit = &found["hits"][0];
    assert_eq!(
        (&hit["id"], &hit["lang"]),
        (&json!("op.render.deferred"), &json!("zh-CN")),
        "{hit}"
    );
    assert!(
        hit["summary"].as_str().unwrap().contains("延迟渲染"),
        "{hit}"
    );
    assert!(hit.get("stale").is_none(), "{hit}");
}

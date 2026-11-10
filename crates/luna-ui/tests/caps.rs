//! The `ui.*` capabilities, invoked as an agent would, and UI props written by name.

use luna_app::App;
use luna_app::testing::check_capabilities;
use luna_ui::*;
use serde_json::{Value, json};

fn app() -> App {
    let mut app = App::new();
    app.add_module(UiModule::default()).unwrap();
    app
}

/// With a null-backend renderer that drew one 64 x 64 frame, and `luna.platform` for input.
fn drawing_app() -> App {
    use luna_renderer::{Backend, RendererConfig, RendererModule, Target};
    let mut app = App::new();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 64,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    // The UI first: capability examples name its screen root as entity 0.
    app.add_module(UiModule::default()).unwrap();
    app.add_module(RendererModule::new(config)).unwrap();
    app.add_module(luna_platform_module::PlatformModule)
        .unwrap();
    set_screen_size(&mut app.registry, [64.0; 2], 1.0);
    app.update();
    app
}

fn invoke(app: &mut App, id: &str, args: Value) -> Value {
    app.invoke(id, args)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

#[test]
fn every_capability_is_described_with_a_working_example() {
    check_capabilities(drawing_app, UI).unwrap();
}

#[test]
fn an_agent_reads_draw_counters_and_screenshots_a_node() {
    let mut app = drawing_app();
    let root = screen_root(&mut app.registry).unwrap();
    let e = spawn(&mut app.registry, "control", Some(root)).unwrap();
    app.registry.get_mut::<UiPlace>(e).unwrap().offsets = [10.0, 20.0, 30.0, 25.0];
    let mut list = draw::DrawList::new();
    list.rect([0.0, 0.0, 20.0, 5.0], [1.0; 4], true, -1.0, false);
    draw::set_draw(&mut app.registry, e, &list);
    app.update();
    let stats = invoke(&mut app, "ui.stats", json!({}));
    assert_eq!(stats["draw"]["painted_nodes"], 1);
    assert_eq!(stats["draw"]["draws"], 1);
    app.update();
    let stats = invoke(&mut app, "ui.stats", json!({}));
    assert_eq!(
        (
            stats["draw"]["painted_nodes"].clone(),
            stats["draw"]["uploaded_bytes"].clone()
        ),
        (json!(0), json!(0))
    );
    let path = std::env::temp_dir().join("luna-ui-screenshot-test.png");
    let shot = invoke(
        &mut app,
        "ui.screenshot",
        json!({"entity": e.to_bits(), "path": path.display().to_string()}),
    );
    assert_eq!(
        (shot["x"].clone(), shot["y"].clone()),
        (json!(10), json!(20))
    );
    assert_eq!(
        (shot["width"].clone(), shot["height"].clone()),
        (json!(20), json!(5))
    );
    assert!(path.exists());
    let mut bare = self::app();
    let none = bare
        .invoke("ui.screenshot", json!({}))
        .unwrap_err()
        .to_string();
    assert!(none.contains("renderer is not running"), "{none}");
}

/// A node of `kind` under `parent` (the screen root when `None`), its placement changed by
/// `place`.
fn node(
    app: &mut App,
    kind: &str,
    parent: Option<luna_ecs::Entity>,
    place: impl FnOnce(&mut UiPlace),
) -> luna_ecs::Entity {
    let parent = parent.or_else(|| screen_root(&mut app.registry));
    let e = spawn(&mut app.registry, kind, parent).unwrap();
    place(app.registry.get_mut::<UiPlace>(e).unwrap());
    e
}

#[test]
fn an_agent_asks_why_a_node_has_its_rect() {
    let mut app = app();
    set_screen_size(&mut app.registry, [800.0, 600.0], 1.0);
    let b = node(&mut app, "hbox", None, |p| {
        p.offsets = [10.0, 0.0, 110.0, 50.0]
    });
    let c = node(&mut app, "control", Some(b), |p| {
        p.min_size = [30.0, 0.0];
        p.size_flags = [1, 4];
    });
    let (b, c) = (json!(b.to_bits()), json!(c.to_bits()));
    app.update();

    let why = invoke(&mut app, "ui.layout.explain", json!({"entity": c}));
    assert_eq!(why["placed_by"], "box");
    assert_eq!(
        why["slot"],
        json!({"position": [0.0, 0.0], "size": [30.0, 50.0]})
    );
    assert_eq!(
        why["rect"],
        json!({"position": [0.0, 25.0], "size": [30.0, 0.0]})
    );
    assert_eq!(why["measure"]["min"], json!([30.0, 0.0]));
    assert!(why["rounding"].as_str().unwrap().contains("ceil"));

    let why = invoke(&mut app, "ui.layout.explain", json!({"entity": b}));
    assert_eq!(why["placed_by"], "anchors");
    assert_eq!(why["arranger"]["box"]["vertical"], false);
    assert_eq!(why["measure"]["content_min"], json!([30.0, 0.0]));
    assert_eq!(why["place"]["offsets"], json!([10.0, 0.0, 110.0, 50.0]));
}

#[test]
fn ui_stats_counts_the_nodes_the_last_layout_visited() {
    let mut app = app();
    node(&mut app, "vbox", None, |_| {});
    app.update();
    let s = invoke(&mut app, "ui.stats", json!({}));
    assert_eq!(s["layout"]["nodes"], 2);
    assert_eq!(s["layout"]["arranged"], 2);
    app.update();
    let s = invoke(&mut app, "ui.stats", json!({}));
    assert_eq!(s["layout"]["measured"], 0);
    assert_eq!(s["layout"]["arranged"], 0);
}

#[test]
fn props_refuse_outputs_and_tree_links_but_take_node_flags() {
    let mut app = app();
    let root = screen_root(&mut app.registry);
    let e = spawn(&mut app.registry, "control", root).unwrap();
    let flags = json!({"UiNode": {"flags": NODE_TOP_LEVEL}});
    set_props(&mut app.registry, e, &flags).unwrap();
    assert_eq!(app.registry.get::<UiNode>(e).unwrap().flags, NODE_TOP_LEVEL);
    let rotated = json!({"UiTransform": {"rotation": 0.5}});
    set_props(&mut app.registry, e, &rotated).unwrap();
    assert_eq!(app.registry.get::<UiTransform>(e).unwrap().rotation, 0.5);
    for comp in ["UiRect", "Hierarchy"] {
        let err = set_props(&mut app.registry, e, &json!({comp: {}})).unwrap_err();
        assert!(err.contains(comp), "{err}");
    }
    assert!(spawn(&mut app.registry, "no_such_kind", root).is_err());
}

#[test]
fn the_ui_module_documents_everything_it_registers() {
    luna_app::testing::check_docs(drawing_app, UI).unwrap();
}

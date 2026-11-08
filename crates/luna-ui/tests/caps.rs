//! The `ui.*` capabilities, invoked as an agent would.

use luna_app::App;
use luna_app::testing::check_capabilities;
use luna_ui::*;
use serde_json::{Value, json};

fn app() -> App {
    let mut app = App::new();
    app.add_module(UiModule).unwrap();
    app
}

/// With a null-backend renderer that drew one 64 x 64 frame.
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
    app.add_module(RendererModule::new(config)).unwrap();
    app.add_module(UiModule).unwrap();
    set_screen_size(&mut app.world, [64.0; 2], 1.0);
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
    let root = screen_root(&mut app.world).unwrap();
    let e = spawn(&mut app.world, "control", Some(root)).unwrap();
    app.world.get_mut::<UiPlace>(e).unwrap().offsets = [10.0, 20.0, 30.0, 25.0];
    let mut list = draw::DrawList::new();
    list.rect([0.0, 0.0, 20.0, 5.0], [1.0; 4], true, -1.0, false);
    draw::set_draw(&mut app.world, e, &list);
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

#[test]
fn an_agent_builds_a_tree_reads_its_rects_and_edits_placement() {
    let mut app = app();
    let root = screen_root(&mut app.world).unwrap();
    set_screen_size(&mut app.world, [800.0, 600.0], 1.0);
    let panel = invoke(
        &mut app,
        "ui.spawn",
        json!({"kind": "control", "props": {"UiPlace": {"anchors": [0.0, 0.0, 1.0, 1.0], "offsets": [10.0, 10.0, -10.0, -10.0]}}}),
    )["entity"]
        .clone();
    let child = invoke(
        &mut app,
        "ui.spawn",
        json!({"kind": "control", "parent": panel}),
    )["entity"]
        .clone();
    let other = invoke(&mut app, "ui.spawn", json!({"kind": "control"}))["entity"].clone();
    invoke(
        &mut app,
        "ui.set",
        json!({"entity": child, "components": {"UiPlace": {"offsets": [0.0, 0.0, 30.0, 20.0]}, "UiTransform": {"rotation": 0.5}}}),
    );
    app.update();

    let tree = invoke(&mut app, "ui.tree", json!({}));
    let nodes = tree["nodes"].as_array().unwrap();
    let ids: Vec<&Value> = nodes.iter().map(|n| &n["entity"]).collect();
    assert_eq!(ids, [&json!(root.to_bits()), &panel, &child, &other]);
    assert_eq!(nodes[1]["kind"], "control");
    assert_eq!(nodes[1]["children"], 1);
    assert_eq!(
        nodes[1]["rect"],
        json!({"position": [10.0, 10.0], "size": [780.0, 580.0]})
    );
    assert_eq!(nodes[2]["depth"], 2);

    let got = invoke(&mut app, "ui.get", json!({"entity": child}));
    assert_eq!(got["components"]["UiRect"]["size"], json!([30.0, 20.0]));
    assert_eq!(got["components"]["UiTransform"]["rotation"], json!(0.5));
    assert_eq!(got["components"]["UiNode"]["parent"], panel);

    invoke(
        &mut app,
        "ui.reparent",
        json!({"entity": other, "parent": panel, "before": child}),
    );
    let page = invoke(
        &mut app,
        "ui.tree",
        json!({"entity": panel, "offset": 1, "limit": 1}),
    );
    assert_eq!(page["total"], 3);
    assert_eq!(page["nodes"][0]["entity"], other);
}

#[test]
fn ui_set_refuses_outputs_and_tree_links() {
    let mut app = app();
    let e = invoke(&mut app, "ui.spawn", json!({"kind": "control"}))["entity"].clone();
    for comp in ["UiRect", "UiNode"] {
        let err = app
            .invoke("ui.set", json!({"entity": e, "components": {comp: {}}}))
            .unwrap_err();
        assert!(err.to_string().contains(comp), "{err}");
    }
    assert!(app.invoke("ui.spawn", json!({"kind": "button"})).is_err());
}

//! The `ui.*` capabilities, invoked as an agent would.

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

    let tree = invoke(&mut app, "ui.tree.get", json!({}));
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
    assert_eq!(got["parent"], panel);

    invoke(
        &mut app,
        "ui.parent.set",
        json!({"entity": other, "parent": panel, "before": child}),
    );
    let page = invoke(
        &mut app,
        "ui.tree.get",
        json!({"entity": panel, "offset": 1, "limit": 1}),
    );
    assert_eq!(page["total"], 3);
    assert_eq!(page["nodes"][0]["entity"], other);
}

#[test]
fn an_agent_reads_the_event_log_and_pages_through_it() {
    let mut app = app();
    let b = invoke(
        &mut app,
        "ui.spawn",
        json!({"kind": "vbox", "props": {"UiPlace": {"offsets": [0.0, 0.0, 100.0, 100.0]}}}),
    )["entity"]
        .clone();
    let c = invoke(
        &mut app,
        "ui.spawn",
        json!({"kind": "control", "parent": b, "props": {"UiPlace": {"min_size": [10.0, 20.0]}}}),
    )["entity"]
        .clone();
    app.update();

    let got = invoke(
        &mut app,
        "ui.event.read",
        json!({"kinds": ["minimum_size_changed"]}),
    );
    let evs = got["events"].as_array().unwrap();
    let sources: Vec<&Value> = evs.iter().map(|e| &e["source"]).collect();
    assert_eq!(sources, [&b, &c]);
    assert_eq!(evs[0]["kind"], "minimum_size_changed");
    assert_eq!(evs[0]["cause"], "api");
    assert_eq!(got["missed"], 0);

    let resized = invoke(
        &mut app,
        "ui.event.read",
        json!({"kinds": ["resized"], "source": c}),
    );
    assert_eq!(resized["events"][0]["f"], json!([100.0, 20.0, 0.0, 0.0]));

    let first = invoke(&mut app, "ui.event.read", json!({"limit": 1}));
    assert_eq!(first["events"].as_array().unwrap().len(), 1);
    let rest = invoke(&mut app, "ui.event.read", json!({"since": first["next"]}));
    let all = invoke(&mut app, "ui.event.read", json!({}));
    assert_eq!(
        rest["events"].as_array().unwrap().len() + 1,
        all["events"].as_array().unwrap().len()
    );
    let after = invoke(&mut app, "ui.event.read", json!({"since": all["next"]}));
    assert_eq!(after["events"], json!([]));
    assert_eq!(after["next"], all["next"]);
}

#[test]
fn an_agent_asks_why_a_node_has_its_rect() {
    let mut app = app();
    set_screen_size(&mut app.world, [800.0, 600.0], 1.0);
    let b = invoke(
        &mut app,
        "ui.spawn",
        json!({"kind": "hbox", "props": {"UiPlace": {"offsets": [10.0, 0.0, 110.0, 50.0]}}}),
    )["entity"]
        .clone();
    let c = invoke(
        &mut app,
        "ui.spawn",
        json!({"kind": "control", "parent": b, "props": {"UiPlace": {"min_size": [30.0, 0.0], "size_flags": [1, 4]}}}),
    )["entity"]
        .clone();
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
    invoke(&mut app, "ui.spawn", json!({"kind": "vbox"}));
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
fn ui_set_refuses_outputs_and_tree_links_but_takes_node_flags() {
    let mut app = app();
    let e = invoke(&mut app, "ui.spawn", json!({"kind": "control"}))["entity"].clone();
    let flags = json!({"UiNode": {"flags": NODE_TOP_LEVEL}});
    let got = invoke(
        &mut app,
        "ui.set",
        json!({"entity": e, "components": flags}),
    );
    assert_eq!(got["components"]["UiNode"]["flags"], NODE_TOP_LEVEL);
    for comp in ["UiRect", "Hierarchy"] {
        let err = app
            .invoke("ui.set", json!({"entity": e, "components": {comp: {}}}))
            .unwrap_err();
        assert!(err.to_string().contains(comp), "{err}");
    }
    assert!(
        app.invoke("ui.spawn", json!({"kind": "no_such_kind"}))
            .is_err()
    );
}

#[test]
fn the_ui_module_documents_everything_it_registers() {
    luna_app::testing::check_docs(drawing_app, UI).unwrap();
}

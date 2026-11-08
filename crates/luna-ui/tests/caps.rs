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

fn invoke(app: &mut App, id: &str, args: Value) -> Value {
    app.invoke(id, args)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

#[test]
fn every_capability_is_described_with_a_working_example() {
    check_capabilities(app, UI).unwrap();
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

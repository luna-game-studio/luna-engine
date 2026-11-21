//! A script defines and registers layout functions through its module contract.

mod common;

use common::script;
use luna_ui::testing::UiTestApp;
use luna_ui::{UiMeasure, set_size};
use serde_json::json;

#[test]
fn a_script_registers_measure_and_arranger_providers_for_existing_nodes() {
    let mut ui = UiTestApp::new();
    ui.app.add_module(luna_script::ScriptHost).unwrap();
    let panel = ui.spawn("control", ui.root);
    set_size(ui.registry(), panel, [120.0, 36.0], false).unwrap();
    let a = ui.spawn("control", panel);
    let b = ui.spawn("control", panel);
    ui.place(b).min_size = [12.0, 0.0];
    ui.step();
    assert_eq!(ui.position(b), [0.0, 0.0]);

    script(
        &mut ui.app,
        "game.layout_test",
        r#"
uses.apis = { "luna.ui.layout.v1" = 0 }
grants.registry_write = ["luna.ui"]
provides.apis = { "layout_test.callbacks.v1" = 0 }
[requires]
"luna.ui" = "*"
"#,
        r#"
import { api, array, bool, capability, entity, f32, record, symbol, u32 } from "luna";
import { UiArranger, UiArrangerDef, UiKind, UiMeasureDef } from "luna.ui";

const V2 = array(f32, 2);
const MeasureInput = record("MeasureInput", { node: entity, width: f32 });
const MeasureOutput = record("MeasureOutput", { min: V2 });
const ArrangeInput = record("ArrangeInput", {
    node: entity, size: V2, max: V2, count: u32, index: u32, rtl: bool, propagate_max: bool,
});
const ArrangeMeasure = record("ArrangeMeasure", { min: V2, desired: V2 });
const Rect = record("UiRect", { position: V2, size: V2 });
const callbacks = api("layout_test.callbacks.v1", { minor: 0 }, {
    measure: { since: 0, thread: "chunk", input: MeasureInput, output: MeasureOutput },
    arrangeMeasure: { since: 0, thread: "chunk", input: ArrangeInput, output: ArrangeMeasure },
    slot: { since: 0, thread: "chunk", input: ArrangeInput, output: Rect },
});

export function load() {
    const layout = api.use("luna.ui.layout.v1");
    api.provide(callbacks, {
        measure() { return { min: [28, 7] }; },
        arrangeMeasure(_cx, { node, count }) {
            let w = 0;
            for (let index = 0; index < count; index++) w += layout.child({ node, index }).min[0];
            return { min: [w, 7], desired: [w, 7] };
        },
        slot(_cx, { node, index, size }) {
            let x = 0;
            for (let i = 0; i < index; i++) x += layout.child({ node, index: i }).min[0];
            const child = layout.child({ node, index });
            return { position: [x, 0], size: [child.min[0], size[1]] };
        },
    });
    capability({
        id: "layout_test.bind", effects: "mutating", summary: "Assigns the script's layout.",
        args: { parent: "entity", child: "entity" },
    }, (cx, { parent, child }) => {
        const kind = symbol("layout_test.measured");
        const arranger = symbol("layout_test.row");
        const table = symbol(callbacks.name);
        cx.commands.spawn([[UiMeasureDef, { kind, api: table, entry: 0, height_for_width: false }]]);
        cx.commands.spawn([[UiArrangerDef, { arranger, api: table, measure: 1, slot: 2 }]]);
        cx.commands.insert(parent, UiArranger, { arranger });
        cx.commands.insert(child, UiKind, { kind });
    });
}
"#,
    )
    .unwrap();
    ui.app
        .invoke(
            "layout_test.bind",
            json!({"parent": panel.to_bits(), "child": a.to_bits()}),
        )
        .unwrap();
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(panel).min, [40.0, 7.0]);
    assert_eq!(ui.size(a), [28.0, 36.0]);
    assert_eq!(ui.position(b), [28.0, 0.0]);

    ui.app.disable_module("game.layout_test").unwrap();
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(panel).min, [0.0, 0.0]);
    assert_eq!(ui.position(b), [0.0, 0.0]);
}

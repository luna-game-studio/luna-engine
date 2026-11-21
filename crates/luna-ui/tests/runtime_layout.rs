//! Module tables supply layout functions while their provider is enabled.

use luna_app::{ApiCall, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ui::layout::{MeasureInput, MeasureOutput, UiMeasureDef};
use luna_ui::testing::UiTestApp;
use luna_ui::{UiKind, UiMeasure, layout, layout_stats};

luna_app::api! {
    mod measure_api = "ui_test.measure.v1", minor 0 {
        0 => #[since(0)] #[thread(chunk)] fn measure(MeasureInput) -> MeasureOutput;
        1 => #[since(0)] #[thread(chunk)] fn larger(MeasureInput) -> MeasureOutput;
    }
}

struct MeasureModule;

impl Module for MeasureModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("ui_test.measure", "1.0.0").provides_api(measure_api::NAME, 0)
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.provide(measure_api::table(), |call: &mut ApiCall| {
            let input = call.input::<MeasureInput>().unwrap();
            assert!(input.node.is_some());
            let min = if call.entry == 0 {
                [24.0, 12.0]
            } else {
                [37.0, 28.0]
            };
            call.output(&MeasureOutput { min })
        })
    }
}

#[test]
fn disabling_and_enabling_a_measure_provider_remeasures_existing_nodes() {
    let mut ui = UiTestApp::new();
    let node = ui.spawn("control", ui.root);
    let w = ui.registry();
    let kind = w.intern("foreign_measure").0;
    let api = w.intern(measure_api::NAME).0;
    w.get_mut::<UiKind>(node).unwrap().kind = kind;
    let def = w.spawn((UiMeasureDef {
        kind,
        api,
        entry: 0,
        height_for_width: false,
    },));
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(node).min, [0.0, 0.0]);

    ui.app.add_module(MeasureModule).unwrap();
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(node).min, [24.0, 12.0]);
    assert_eq!(layout::content_min(ui.registry(), node), [24.0, 12.0]);
    ui.step();
    let stats = layout_stats(ui.registry()).unwrap();
    assert_eq!((stats.measured, stats.arranged), (0, 0));

    ui.get_mut::<UiMeasureDef>(def).entry = 1;
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(node).min, [37.0, 28.0]);

    ui.app.disable_module("ui_test.measure").unwrap();
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(node).min, [0.0, 0.0]);
    ui.app.enable_module("ui_test.measure").unwrap();
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(node).min, [37.0, 28.0]);

    ui.registry().despawn(def);
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(node).min, [0.0, 0.0]);
}

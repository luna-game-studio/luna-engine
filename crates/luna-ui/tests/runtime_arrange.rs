//! A module table can read a parent's child measures and return slots over the public ABI.

use luna_app::{ApiCall, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ui::layout::{ArrangeInput, ArrangeMeasure, LayoutChild, UiArrangerDef, ui_layout_api};
use luna_ui::testing::UiTestApp;
use luna_ui::{UI, UiArranger, UiMeasure, UiRect, set_size};

luna_app::api! {
    mod row_api = "ui_test.row.v1", minor 0 {
        0 => #[since(0)] #[thread(chunk)] fn measure(ArrangeInput) -> ArrangeMeasure;
        1 => #[since(0)] #[thread(chunk)] fn slot(ArrangeInput) -> UiRect;
    }
}

struct RowModule;

impl Module for RowModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("ui_test.row", "1.0.0")
            .requires(UI, "*")
            .uses_api(ui_layout_api::NAME, 0)
            .provides_api(row_api::NAME, 0)
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let layout = ctx.api(ui_layout_api::NAME)?;
        ctx.provide(row_api::table(), move |call: &mut ApiCall| {
            let input = call.input::<ArrangeInput>().unwrap();
            let width_before = |end| {
                (0..end)
                    .map(|index| {
                        ui_layout_api::child(
                            &layout,
                            call.registry.read(),
                            &LayoutChild {
                                node: input.node,
                                index,
                            },
                        )
                        .unwrap()
                        .min[0]
                    })
                    .sum::<f32>()
            };
            if call.entry == 0 {
                let min = [width_before(input.count), 10.0];
                call.output(&ArrangeMeasure { min, desired: min })
            } else {
                let x = width_before(input.index);
                let w = width_before(input.index + 1) - x;
                call.output(&UiRect {
                    position: [x, 0.0],
                    size: [w, input.size[1]],
                })
            }
        })
    }
}

#[test]
fn an_abi_arranger_uses_child_measure_snapshots_for_minimums_and_slots() {
    let mut ui = UiTestApp::new();
    ui.app.add_module(RowModule).unwrap();
    let panel = ui.spawn("control", ui.root);
    set_size(ui.registry(), panel, [100.0, 40.0], false).unwrap();
    let a = ui.spawn("control", panel);
    let b = ui.spawn("control", panel);
    ui.place(a).min_size = [15.0, 0.0];
    ui.place(b).min_size = [22.0, 0.0];
    let w = ui.registry();
    let arranger = w.intern("test_row").0;
    let api = w.intern(row_api::NAME).0;
    w.spawn((UiArrangerDef {
        arranger,
        api,
        measure: 0,
        slot: 1,
    },));
    w.insert(panel, (UiArranger { arranger },));
    ui.step();

    assert_eq!(ui.get::<UiMeasure>(panel).min, [37.0, 10.0]);
    assert_eq!(ui.position(b), [15.0, 0.0]);
    assert_eq!(ui.size(b), [22.0, 40.0]);

    let api = ui.app.api(ui_layout_api::NAME).unwrap();
    assert_eq!(
        ui_layout_api::child(
            &api,
            ui.registry(),
            &LayoutChild {
                node: Some(panel),
                index: 0
            }
        )
        .unwrap_err(),
        luna_abi::status::NOT_FOUND,
    );

    ui.app.disable_module("ui_test.row").unwrap();
    ui.step();
    assert_eq!(ui.position(b), [0.0, 0.0]);
    assert_eq!(ui.get::<UiMeasure>(panel).min, [0.0, 0.0]);
}

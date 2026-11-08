//! Text in the UI: label measurement, the shaped-paragraph cache, font entities, translation
//! and locale.

use luna_ui::testing::UiTestApp;
use luna_ui::text::*;
use luna_ui::*;

fn label(ui: &mut UiTestApp, text: &str) -> luna_ecs::Entity {
    let root = ui.root;
    let e = ui.spawn("label", root);
    assert!(set_text(ui.world(), e, text));
    e
}

#[test]
fn a_label_grows_past_its_custom_minimum_only_when_nothing_cuts_or_wraps_its_text() {
    let mut ui = UiTestApp::new();
    let e = label(
        &mut ui,
        "This is a long text that should be wrapped and exceeds minimum size.",
    );
    ui.place(e).min_size = [50.0, 0.0];
    ui.step();
    assert!(ui.size(e)[0] > 50.0, "autowrap off: {:?}", ui.size(e));

    for mode in [AUTOWRAP_ARBITRARY, AUTOWRAP_WORD, AUTOWRAP_WORD_SMART] {
        ui.get_mut::<UiLabel>(e).autowrap = mode;
        ui.step();
        assert_eq!(ui.size(e)[0], 50.0, "autowrap {mode}");
    }

    ui.get_mut::<UiLabel>(e).autowrap = AUTOWRAP_OFF;
    ui.get_mut::<UiLabel>(e).clip_text = true;
    ui.step();
    assert_eq!(ui.size(e)[0], 50.0, "clip text");

    ui.get_mut::<UiLabel>(e).clip_text = false;
    for overrun in [
        OVERRUN_TRIM_CHAR,
        OVERRUN_TRIM_WORD,
        OVERRUN_TRIM_ELLIPSIS,
        OVERRUN_TRIM_WORD_ELLIPSIS,
        OVERRUN_TRIM_ELLIPSIS_FORCE,
        OVERRUN_TRIM_WORD_ELLIPSIS_FORCE,
    ] {
        ui.get_mut::<UiLabel>(e).overrun = overrun;
        ui.step();
        assert_eq!(ui.size(e)[0], 50.0, "overrun {overrun}");
    }
}

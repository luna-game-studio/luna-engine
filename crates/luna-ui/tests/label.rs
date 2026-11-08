//! Labels: sizing, wrapping, trimming, visible lines and characters, alignment, tab stops and
//! the layered drawing of outlines and shadows.

use luna_ui::testing::UiTestApp;
use luna_ui::text::*;
use luna_ui::*;

const LONG: &str = "This is a long text that should be wrapped and exceeds minimum size.";

fn label(ui: &mut UiTestApp, text: &str) -> luna_ecs::Entity {
    let root = ui.root;
    let e = ui.spawn("label", root);
    assert!(set_text(ui.world(), e, text));
    e
}

const OVERRUNS: [u8; 6] = [
    OVERRUN_TRIM_CHAR,
    OVERRUN_TRIM_WORD,
    OVERRUN_TRIM_ELLIPSIS,
    OVERRUN_TRIM_WORD_ELLIPSIS,
    OVERRUN_TRIM_ELLIPSIS_FORCE,
    OVERRUN_TRIM_WORD_ELLIPSIS_FORCE,
];

#[test]
fn a_label_grows_to_its_custom_maximum_width_whether_it_wraps_clips_or_trims() {
    let mut ui = UiTestApp::new();
    let e = label(&mut ui, LONG);
    ui.place(e).max_size = [50.0, -1.0];
    ui.place(e).min_size = [25.0, 0.0];
    let check = |ui: &mut UiTestApp, what: &str| {
        ui.step();
        let w = ui.size(e)[0];
        assert!(w > 25.0 && w <= 50.0, "{what}: {w}");
    };
    check(&mut ui, "autowrap off");
    for mode in [AUTOWRAP_ARBITRARY, AUTOWRAP_WORD, AUTOWRAP_WORD_SMART] {
        ui.get_mut::<UiLabel>(e).autowrap = mode;
        check(&mut ui, &format!("autowrap {mode}"));
    }
    ui.get_mut::<UiLabel>(e).autowrap = AUTOWRAP_OFF;
    ui.get_mut::<UiLabel>(e).clip_text = true;
    check(&mut ui, "clip text");
    ui.get_mut::<UiLabel>(e).clip_text = false;
    for overrun in OVERRUNS {
        ui.get_mut::<UiLabel>(e).overrun = overrun;
        check(&mut ui, &format!("overrun {overrun}"));
    }
}

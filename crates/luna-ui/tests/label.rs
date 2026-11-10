//! Labels: sizing, wrapping, trimming, visible lines and characters, alignment, tab stops and
//! the layered drawing of outlines and shadows.

use luna_ui::testing::UiTestApp;
use luna_ui::text::*;
use luna_ui::*;

const LONG: &str = "This is a long text that should be wrapped and exceeds minimum size.";

fn label(ui: &mut UiTestApp, text: &str) -> luna_ecs::Entity {
    let root = ui.root;
    let e = ui.spawn("label", root);
    assert!(set_text(ui.registry(), e, text));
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

/// The height of one line of the default font with the default theme.
fn line_height(ui: &mut UiTestApp) -> f32 {
    let one = label(ui, "x");
    ui.step();
    let h = ui.size(one)[1];
    ui.registry().despawn(one);
    h
}

#[test]
fn only_the_lines_after_the_skipped_ones_and_up_to_the_maximum_count_in_the_height() {
    let mut ui = UiTestApp::new();
    let h = line_height(&mut ui);
    let gap = DEFAULT_LINE_SPACING;
    let e = label(&mut ui, "one\ntwo\nthree\nfour");
    ui.step();
    assert_eq!(ui.size(e)[1], 4.0 * h + 3.0 * gap);

    ui.get_mut::<UiLabel>(e).max_lines_visible = 2;
    ui.step();
    assert_eq!(ui.size(e)[1], 2.0 * h + gap);

    ui.get_mut::<UiLabel>(e).max_lines_visible = -1;
    ui.get_mut::<UiLabel>(e).lines_skipped = 1;
    ui.step();
    assert_eq!(ui.size(e)[1], 3.0 * h + 2.0 * gap);

    ui.get_mut::<UiLabel>(e).lines_skipped = 4;
    ui.step();
    assert_eq!(ui.size(e)[1], h, "never below one line");
}

#[test]
fn a_wrapping_trimmed_label_is_at_most_as_tall_as_its_maximum_lines() {
    let mut ui = UiTestApp::new();
    let h = line_height(&mut ui);
    let e = label(&mut ui, LONG);
    ui.place(e).min_size = [60.0, 0.0];
    ui.get_mut::<UiLabel>(e).autowrap = AUTOWRAP_WORD;
    ui.step();
    let wrapped = ui.size(e)[1];
    assert!(wrapped > 4.0 * h, "{wrapped}");

    ui.get_mut::<UiLabel>(e).max_lines_visible = 2;
    ui.get_mut::<UiLabel>(e).overrun = OVERRUN_TRIM_ELLIPSIS;
    ui.step();
    assert_eq!(ui.size(e)[1], 2.0 * h + DEFAULT_LINE_SPACING);

    // Clipping wins: the label can shrink to nothing.
    ui.get_mut::<UiLabel>(e).clip_text = true;
    ui.step();
    assert_eq!(ui.size(e)[1], 1.0);
}

#[test]
fn the_normal_style_box_adds_its_margins_around_the_text() {
    let mut ui = UiTestApp::new();
    let plain = label(&mut ui, "Hello");
    let boxed = label(&mut ui, "Hello");
    let b = ui.registry().spawn((style::UiStyleBoxEmpty {
        content_margins: [5.0, 6.0, 7.0, 8.0],
    },));
    style::set_override(
        ui.registry(),
        boxed,
        "normal",
        style::ThemeValue::StyleBox(Some(b)),
    )
    .unwrap();
    ui.step();
    let (p, b) = (ui.size(plain), ui.size(boxed));
    assert_eq!(b, [p[0] + 12.0, p[1] + 14.0]);
}

#[test]
fn an_empty_label_is_one_line_tall() {
    let mut ui = UiTestApp::new();
    let h = line_height(&mut ui);
    let e = label(&mut ui, "");
    ui.step();
    assert_eq!(ui.size(e), [1.0, h]);
}

#[test]
fn uppercase_widens_the_text() {
    let mut ui = UiTestApp::new();
    let e = label(&mut ui, "straße");
    ui.step();
    let lower = ui.size(e)[0];
    ui.get_mut::<UiLabel>(e).uppercase = true;
    ui.step();
    let upper = ui.size(e)[0];
    let caps = label(&mut ui, "STRASSE");
    ui.step();
    assert!(upper > lower);
    assert_eq!(upper, ui.size(caps)[0], "ß uppercases to SS");
}

#[test]
fn tabs_reach_the_next_stop() {
    let mut ui = UiTestApp::new();
    let e = label(&mut ui, "a\tb");
    let b = label(&mut ui, "b");
    ui.step();
    let plain = ui.size(e)[0];
    set_tab_stops(ui.registry(), e, &[100.0]);
    ui.step();
    let w = ui.size(e)[0];
    assert!(w > plain && w <= 100.0 + ui.size(b)[0], "{plain} {w}");
    assert!(w >= 100.0, "{w}");

    set_tab_stops(ui.registry(), e, &[40.0]);
    ui.step();
    assert!(ui.size(e)[0] < 100.0, "the stop moved");
}

#[test]
fn visible_characters_cut_the_text_before_shaping_or_keep_its_layout_after() {
    let mut ui = UiTestApp::new();
    let e = label(&mut ui, "Hello world");
    let hello = label(&mut ui, "Hello");
    ui.step();
    let full = ui.size(e);
    ui.get_mut::<UiLabel>(e).visible_characters = 5;
    ui.step();
    assert_eq!(ui.size(e), ui.size(hello), "before shaping");

    ui.get_mut::<UiLabel>(e).visible_behavior = VC_CHARS_AFTER_SHAPING;
    ui.step();
    assert_eq!(ui.size(e), full, "after shaping");

    ui.get_mut::<UiLabel>(e).visible_characters = -1;
    ui.get_mut::<UiLabel>(e).visible_ratio = 0.5;
    ui.get_mut::<UiLabel>(e).visible_behavior = VC_CHARS_BEFORE_SHAPING;
    ui.step();
    assert_eq!(ui.size(e), ui.size(hello), "int(11 * 0.5) = 5 characters");
}

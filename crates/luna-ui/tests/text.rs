//! Text in the UI: label measurement, the shaped-paragraph cache, font entities, translation
//! and locale.

use luna_ui::testing::UiTestApp;
use luna_ui::text::*;

fn label(ui: &mut UiTestApp, text: &str) -> luna_ecs::Entity {
    let root = ui.root;
    let e = ui.spawn("label", root);
    assert!(set_text(ui.registry(), e, text));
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

fn shaped(ui: &UiTestApp) -> u32 {
    luna_ui::layout_stats(&ui.app.registry)
        .unwrap()
        .shaped_paragraphs
}

#[test]
fn changing_one_paragraph_of_a_label_reshapes_only_that_paragraph() {
    let mut ui = UiTestApp::new();
    let a = label(&mut ui, "first\nsecond\nthird");
    let b = label(&mut ui, "another label");
    ui.step();
    assert_eq!(shaped(&ui), 4);
    let height = ui.size(a)[1];

    assert!(set_text(ui.registry(), a, "first\nchanged\nthird"));
    ui.step();
    assert_eq!(shaped(&ui), 1, "only the changed paragraph");
    assert_eq!(ui.size(a)[1], height);

    ui.step();
    assert_eq!(shaped(&ui), 0, "an unchanged frame shapes nothing");

    assert!(set_text(ui.registry(), b, "another label, longer"));
    ui.step();
    assert_eq!(shaped(&ui), 1, "other labels keep theirs");
}

#[test]
fn a_label_is_as_tall_as_its_lines_with_line_spacing_between_them() {
    let mut ui = UiTestApp::new();
    let one = label(&mut ui, "one");
    let three = label(&mut ui, "one\ntwo\nthree");
    ui.step();
    let h = ui.size(one)[1];
    assert!(h > 16.0 && h < 30.0, "{h}");
    assert_eq!(ui.size(three)[1], 3.0 * h + 2.0 * DEFAULT_LINE_SPACING);
}

#[test]
fn a_label_shows_the_translation_for_the_locale_or_its_language() {
    let mut ui = UiTestApp::new();
    spawn_translation(ui.registry(), "fr", &[("Hi", "Bonjour tout le monde")]);
    let shown = label(&mut ui, "Hi");
    let kept = label(&mut ui, "Hi");
    ui.get_mut::<UiLabel>(kept).auto_translate = false;
    ui.step();
    let narrow = ui.size(shown)[0];
    assert_eq!(ui.size(kept)[0], narrow, "no catalog for en");

    set_locale(ui.registry(), "fr_CA");
    ui.step();
    assert!(ui.size(shown)[0] > 2.0 * narrow, "fr_CA falls back to fr");
    assert_eq!(ui.size(kept)[0], narrow, "auto-translate off");

    spawn_translation(ui.registry(), "fr_CA", &[("Hi", "Allo")]);
    ui.step();
    let allo = ui.size(shown)[0];
    assert!(
        allo > narrow && allo < 2.0 * narrow,
        "the exact locale wins: {allo}"
    );
}

#[test]
fn a_label_uses_its_settings_font_and_size() {
    let mut ui = UiTestApp::new();
    let plain = label(&mut ui, "Hello");
    let big = label(&mut ui, "Hello");
    let font = spawn_font(
        ui.registry(),
        include_bytes!("../../luna-text/tests/fonts/Inter_Regular.woff2").to_vec(),
    );
    let settings = ui.registry().spawn((UiLabelSettings {
        font: Some(font),
        font_size: 32.0,
        ..UiLabelSettings::default()
    },));
    ui.get_mut::<UiLabel>(big).settings = Some(settings);
    ui.step();
    let (p, b) = (ui.size(plain), ui.size(big));
    assert!(b[0] > 1.5 * p[0] && b[1] > 1.5 * p[1], "{p:?} {b:?}");

    // A font that fails to load leaves the label on the default font.
    let broken = spawn_font(ui.registry(), b"not a font".to_vec());
    ui.registry()
        .get_mut::<UiLabelSettings>(settings)
        .unwrap()
        .font = Some(broken);
    ui.registry()
        .get_mut::<UiLabelSettings>(settings)
        .unwrap()
        .font_size = 16.0;
    ui.step();
    assert_eq!(ui.size(big), p);
}

#[test]
fn a_font_variation_shares_its_base_and_relayouts_its_labels_when_changed() {
    let mut ui = UiTestApp::new();
    let base = spawn_font(
        ui.registry(),
        include_bytes!("../../luna-text/tests/fonts/Inter_Regular.woff2").to_vec(),
    );
    let bold = ui.registry().spawn((UiFont {
        base: Some(base),
        ..UiFont::default()
    },));
    let [plain, emboldened] = [base, bold].map(|font| {
        let e = label(&mut ui, "Hello world");
        let settings = ui.registry().spawn((UiLabelSettings {
            font: Some(font),
            ..UiLabelSettings::default()
        },));
        ui.get_mut::<UiLabel>(e).settings = Some(settings);
        e
    });
    ui.step();
    assert_eq!(ui.size(plain), ui.size(emboldened));

    ui.registry().get_mut::<UiFont>(bold).unwrap().embolden = 1.0;
    ui.step();
    assert!(ui.size(emboldened)[0] > ui.size(plain)[0]);
    assert_eq!(shaped(&ui), 1, "only the variation's paragraph");
}

#[test]
fn a_font_pack_serves_its_script_until_it_is_despawned() {
    let mut ui = UiTestApp::new();
    let e = label(&mut ui, "สวัสดี");
    ui.step();
    let boxes = ui.size(e)[0];

    let pack = spawn_font(
        ui.registry(),
        include_bytes!("../../luna-text/tests/fonts/NotoSansThai_Regular.woff2").to_vec(),
    );
    set_scripts(ui.registry(), pack, &[*b"Thai"]);
    ui.step();
    let thai = ui.size(e)[0];
    assert!(thai < boxes, "glyphs instead of hex boxes: {thai} {boxes}");

    ui.registry().despawn(pack);
    ui.step();
    assert_eq!(ui.size(e)[0], boxes);
}

#[test]
fn labels_showing_the_same_text_shape_it_once() {
    let mut ui = UiTestApp::new();
    for _ in 0..3 {
        label(&mut ui, "the same words");
    }
    label(&mut ui, "other words");
    ui.step();
    assert_eq!(shaped(&ui), 2);
}

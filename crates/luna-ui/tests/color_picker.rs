//! The colour editor: colour maths (Godot's `Color`), the colour picker (Godot's
//! `test_color_picker.cpp`), its modes, shapes, text field, swatches, eyedropper and the colour
//! picker button.

use luna_ecs::Entity;
use luna_platform::MouseButton::{Left, Right};
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::button;
use luna_ui::widgets::color::*;
use luna_ui::widgets::color_picker::*;
use luna_ui::widgets::range::{self, UiRange};
use luna_ui::*;

/// A colour picker with Godot's defaults at the screen's top left, laid out.
fn picker(ui: &mut UiTestApp) -> Entity {
    let root = ui.root;
    let p = ui.spawn("color_picker", root);
    ui.step();
    ui.step();
    p
}

fn parts(ui: &UiTestApp, p: Entity) -> UiColorPickerParts {
    ui.get::<UiColorPickerParts>(p)
}

fn color(ui: &UiTestApp, p: Entity) -> [f32; 4] {
    ui.get::<UiColorPicker>(p).color
}

/// The screen position of `at` (0..1 of the node's size) inside node `e`.
fn point(ui: &UiTestApp, e: Entity, at: [f32; 2]) -> [f32; 2] {
    let g = ui.get::<UiGlobal>(e).xform;
    let s = ui.size(e);
    [g[4] + s[0] * at[0], g[5] + s[1] * at[1]]
}

/// The colours of the unread `color_changed` events from `e`.
fn changes(ui: &mut UiTestApp, e: Entity) -> Vec<[f32; 4]> {
    let evs = ui.events();
    evs.into_iter()
        .filter(|(ev, _)| ui.kind_name(ev.kind) == "color_changed" && ev.source == Some(e))
        .map(|(ev, _)| ev.f.map(|x| x as f32))
        .collect()
}

fn submit_hex(ui: &mut UiTestApp, p: Entity, text: &str) {
    let hex = parts(ui, p).hex.unwrap();
    let at = point(ui, hex, [0.5, 0.5]);
    ui.click(at);
    ui.key("ctrl+a", true);
    ui.text(text);
    ui.key("Enter", true);
    ui.key("Enter", false);
}

#[test]
fn mouse_movement_after_slider_release_does_not_drag_the_slider() {
    // test_color_picker.cpp: "Mouse movement after Slider release".
    let mut ui = UiTestApp::new();
    let p = picker(&mut ui);
    let (left, right) = ([50.0, 340.0], [200.0, 340.0]);
    ui.mouse_motion(left);
    ui.mouse_button(left, Left, true);
    assert!(color(&ui, p)[0] < 0.5, "{:?}", color(&ui, p));
    ui.mouse_motion(right);
    assert!(color(&ui, p)[0] > 0.5);
    ui.mouse_button(right, Left, false);
    ui.mouse_motion(left);
    assert!(color(&ui, p)[0] > 0.5);
}

#[test]
fn the_red_slider_row_lies_where_godot_s_test_presses() {
    let mut ui = UiTestApp::new();
    let p = picker(&mut ui);
    let s = parts(&ui, p).slider[0].unwrap();
    let [x0, y0] = point(&ui, s, [0.0, 0.0]);
    let [x1, y1] = point(&ui, s, [1.0, 1.0]);
    assert!(
        x0 < 50.0 && x1 > 200.0 && y0 < 340.0 && y1 > 340.0,
        "{x0} {y0} {x1} {y1}"
    );
}

#[test]
fn a_picker_starts_white_in_rgb_with_the_hsv_rectangle() {
    let mut ui = UiTestApp::new();
    let p = picker(&mut ui);
    let cp = ui.get::<UiColorPicker>(p);
    assert_eq!(cp.color, [1.0; 4]);
    assert_eq!((cp.mode, cp.shape), (MODE_RGB, SHAPE_HSV_RECTANGLE));
    let x = parts(&ui, p);
    for i in 0..3 {
        let r = ui.get::<UiRange>(x.slider[i].unwrap());
        assert_eq!((r.value, r.max, r.step), (255.0, 255.0, 1.0));
    }
    assert_eq!(ui.get::<UiRange>(x.slider[4].unwrap()).value, 255.0);
    assert_eq!(text::text(ui.registry(), x.hex.unwrap()), "ffffff");
    assert!(x.main.is_some() && x.bar.is_some());
}

#[test]
fn writing_the_colour_moves_the_controls_and_emits_nothing() {
    let mut ui = UiTestApp::new();
    let p = picker(&mut ui);
    ui.events();
    ui.get_mut::<UiColorPicker>(p).color = [0.2, 0.4, 0.6, 0.5];
    ui.step();
    let x = parts(&ui, p);
    let v = |i: usize| ui.get::<UiRange>(x.slider[i].unwrap()).value;
    assert!((v(0) - 51.0).abs() < 1e-3 && (v(1) - 102.0).abs() < 1e-3);
    assert_eq!(v(4), 128.0);
    assert_eq!(text::text(ui.registry(), x.hex.unwrap()), "33669980");
    assert!(changes(&mut ui, p).is_empty());
}

#[test]
fn the_hsv_mode_shows_hue_saturation_and_value_and_keeps_the_hue_of_grey() {
    let mut ui = UiTestApp::new();
    let p = picker(&mut ui);
    let x = parts(&ui, p);
    let at = point(&ui, x.modes[1].unwrap(), [0.5, 0.5]);
    ui.click(at);
    ui.step();
    assert_eq!(ui.get::<UiColorPicker>(p).mode, MODE_HSV);
    let r = |ui: &UiTestApp, i: usize| ui.get::<UiRange>(x.slider[i].unwrap());
    assert_eq!(
        (r(&ui, 0).max, r(&ui, 1).max, r(&ui, 2).max),
        (359.0, 100.0, 100.0)
    );
    assert_eq!(text::shown(ui.registry(), x.labels[0].unwrap()), "H");
    // Hue 120 and saturation 0 on the sliders: grey, and the hue stays where it was put.
    range::set_value(ui.registry(), x.slider[0].unwrap(), 120.0).unwrap();
    ui.step();
    range::set_value(ui.registry(), x.slider[1].unwrap(), 0.0).unwrap();
    ui.step();
    let c = color(&ui, p);
    assert!(c[0] == c[1] && c[1] == c[2], "{c:?}");
    assert_eq!(r(&ui, 0).value, 120.0);
    // A colour written from outside is read afresh.
    ui.get_mut::<UiColorPicker>(p).color = [0.0, 1.0, 0.0, 1.0];
    ui.step();
    assert!((r(&ui, 0).value - 120.0).abs() < 1e-3);
}

#[test]
fn overbright_colours_split_into_a_normalised_colour_and_stops_of_intensity() {
    let (n, i) = decompose([0.5, 0.25, 0.0, 1.0]);
    near(n, [0.5, 0.25, 0.0, 1.0], 1e-6);
    assert_eq!(i, 0.0);
    let c = [2.0, 1.0, 0.5, 0.8];
    let (n, i) = decompose(c);
    assert!(n[0] <= 1.0 + 1e-5 && i > 0.0);
    near(apply_intensity(n, i), c, 1e-4);
    let cp = UiColorPicker {
        color: [2.0, 0.0, 0.0, 1.0],
        ..UiColorPicker::default()
    };
    assert_eq!(text_value(&cp), "Color(2, 0, 0)");
}

#[test]
fn the_hex_field_takes_codes_names_and_short_codes() {
    let cp = UiColorPicker::default();
    assert_eq!(submitted_color(&cp, "#f00"), Some([1.0, 0.0, 0.0, 1.0]));
    assert_eq!(submitted_color(&cp, " blue "), Some([0.0, 0.0, 1.0, 1.0]));
    let g = 0x12 as f32 / 255.0;
    near(submitted_color(&cp, "12").unwrap(), [g, g, g, 1.0], 1e-6);
    assert_eq!(submitted_color(&cp, "ffffff"), None);
    assert_eq!(submitted_color(&cp, "nonsense"), None);
    let no_alpha = UiColorPicker {
        edit_alpha: false,
        ..UiColorPicker::default()
    };
    assert_eq!(submitted_color(&no_alpha, "ff000080").unwrap()[3], 1.0);
    let over = UiColorPicker {
        color: [2.0, 0.0, 0.0, 1.0],
        ..UiColorPicker::default()
    };
    assert_eq!(
        submitted_color(&over, "Color(0.5, 1, 2 * 0.25)"),
        Some([0.5, 1.0, 0.5, 1.0])
    );
}

#[test]
fn submitting_the_hex_field_sets_the_colour_and_emits_color_changed() {
    let mut ui = UiTestApp::new();
    let p = picker(&mut ui);
    ui.events();
    submit_hex(&mut ui, p, "#00ff00");
    assert_eq!(color(&ui, p), [0.0, 1.0, 0.0, 1.0]);
    assert_eq!(changes(&mut ui, p), vec![[0.0, 1.0, 0.0, 1.0]]);
    let g = ui.get::<UiRange>(parts(&ui, p).slider[1].unwrap()).value;
    assert_eq!(g, 255.0);
}

#[test]
fn dragging_a_slider_emits_each_change_and_records_a_recent_colour_on_release() {
    let mut ui = UiTestApp::new();
    let p = picker(&mut ui);
    ui.events();
    let s = parts(&ui, p).slider[1].unwrap();
    let a = point(&ui, s, [0.0, 0.5]);
    ui.mouse_button(a, Left, true);
    ui.mouse_button(a, Left, false);
    assert_eq!(color(&ui, p)[1], 0.0);
    assert_eq!(changes(&mut ui, p).len(), 1);
    assert_eq!(recent_presets(ui.registry(), p), vec![[1.0, 0.0, 1.0, 1.0]]);
}

#[test]
fn deferred_mode_emits_once_when_the_slider_drag_ends() {
    let mut ui = UiTestApp::new();
    let p = picker(&mut ui);
    ui.get_mut::<UiColorPicker>(p).deferred_mode = true;
    ui.step();
    ui.events();
    let s = parts(&ui, p).slider[0].unwrap();
    ui.mouse_button(point(&ui, s, [0.1, 0.5]), Left, true);
    ui.mouse_motion(point(&ui, s, [0.5, 0.5]));
    assert!(changes(&mut ui, p).is_empty());
    ui.mouse_button(point(&ui, s, [0.5, 0.5]), Left, false);
    assert_eq!(changes(&mut ui, p).len(), 1);
}

#[test]
fn pressing_the_hsv_square_picks_saturation_and_value_and_emits_on_press_and_release() {
    let mut ui = UiTestApp::new();
    let p = picker(&mut ui);
    ui.events();
    let main = parts(&ui, p).main.unwrap();
    // Top right: full saturation and value of hue 0.
    let at = point(&ui, main, [0.999, 0.0]);
    ui.mouse_button(at, Left, true);
    near(color(&ui, p), [1.0, 0.0, 0.0, 1.0], 1e-2);
    ui.mouse_button(at, Left, false);
    assert_eq!(changes(&mut ui, p).len(), 2);
    // The hue bar: a third of the way down is green.
    let bar = parts(&ui, p).bar.unwrap();
    ui.click(point(&ui, bar, [0.5, 1.0 / 3.0]));
    near(color(&ui, p), [0.0, 1.0, 0.0, 1.0], 1e-2);
}

#[test]
fn the_wheel_s_ring_picks_the_hue_and_its_square_the_saturation_and_value() {
    let mut ui = UiTestApp::new();
    let p = picker(&mut ui);
    ui.get_mut::<UiColorPicker>(p).shape = SHAPE_HSV_WHEEL;
    ui.get_mut::<UiColorPicker>(p).color = [1.0, 0.0, 0.0, 1.0];
    ui.step();
    ui.step();
    let main = parts(&ui, p).main.unwrap();
    assert!(parts(&ui, p).bar.is_none());
    // The ring below the centre: a quarter turn, hue 90.
    ui.click(point(&ui, main, [0.5, 0.96]));
    let [h, s, v] = hsv(color(&ui, p));
    assert!(
        (h - 0.25).abs() < 0.01 && s > 0.99 && v > 0.99,
        "{h} {s} {v}"
    );
    // The centre of the square: half saturation and value.
    ui.click(point(&ui, main, [0.5, 0.5]));
    let [h, s, v] = hsv(color(&ui, p));
    assert!((h - 0.25).abs() < 0.01 && (s - 0.5).abs() < 0.01 && (v - 0.5).abs() < 0.01);
}

#[test]
fn the_circles_pick_hue_by_angle_and_saturation_by_distance() {
    let mut ui = UiTestApp::new();
    let p = picker(&mut ui);
    ui.get_mut::<UiColorPicker>(p).shape = SHAPE_VHS_CIRCLE;
    ui.step();
    ui.step();
    let main = parts(&ui, p).main.unwrap();
    ui.click(point(&ui, main, [0.999, 0.5]));
    near(color(&ui, p), [1.0, 0.0, 0.0, 1.0], 1e-2);
    let bar = parts(&ui, p).bar.unwrap();
    ui.click(point(&ui, bar, [0.5, 0.5]));
    let [_, _, v] = hsv(color(&ui, p));
    assert!((v - 0.5).abs() < 0.01);
    // A press outside the circle picks nothing.
    let before = color(&ui, p);
    ui.click(point(&ui, main, [0.98, 0.02]));
    assert_eq!(color(&ui, p), before);
}

#[test]
fn ok_rectangles_pick_okhsl_hue_and_saturation_or_lightness() {
    let mut ui = UiTestApp::new();
    let p = picker(&mut ui);
    ui.get_mut::<UiColorPicker>(p).shape = SHAPE_OK_HL_RECTANGLE;
    ui.get_mut::<UiColorPicker>(p).color = [1.0, 0.0, 0.0, 1.0];
    ui.step();
    ui.step();
    let main = parts(&ui, p).main.unwrap();
    ui.click(point(&ui, main, [0.25, 0.5]));
    let [h, _, l] = ok_hsl(color(&ui, p));
    assert!((h - 0.25).abs() < 0.01 && (l - 0.5).abs() < 0.01, "{h} {l}");
}

#[test]
fn keys_move_the_cursor_while_cursor_editing() {
    let mut ui = UiTestApp::new();
    let p = picker(&mut ui);
    ui.get_mut::<UiColorPicker>(p).color = [0.5, 0.5, 0.5, 1.0];
    ui.step();
    let main = parts(&ui, p).main.unwrap();
    grab_focus(ui.registry(), main).unwrap();
    ui.step();
    assert!(ui.get::<UiColorPickerState>(p).cursor_editing);
    ui.key("ArrowRight", true);
    ui.key("ArrowRight", false);
    let [_, s, _] = hsv(color(&ui, p));
    assert!((s - 0.01).abs() < 1e-4, "{s}");
    // `ui_accept` leaves cursor editing: the arrows navigate again.
    ui.key("Enter", true);
    ui.key("Enter", false);
    assert!(!ui.get::<UiColorPickerState>(p).cursor_editing);
}

#[test]
fn the_add_button_saves_a_swatch_and_swatches_pick_and_remove() {
    let mut ui = UiTestApp::new();
    let p = picker(&mut ui);
    let x = parts(&ui, p);
    ui.click(point(&ui, x.presets_toggle.unwrap(), [0.5, 0.5]));
    ui.step();
    ui.get_mut::<UiColorPicker>(p).color = [1.0, 0.0, 0.0, 1.0];
    ui.step();
    ui.events();
    ui.click(point(&ui, x.add_preset.unwrap(), [0.5, 0.5]));
    assert_events!(ui, "preset_added", [p]);
    assert_eq!(presets(ui.registry(), p), vec![[1.0, 0.0, 0.0, 1.0]]);
    ui.get_mut::<UiColorPicker>(p).color = [0.0, 0.0, 1.0, 1.0];
    ui.step();
    ui.step();
    let swatch = tree::children(ui.registry(), x.presets.unwrap())
        .into_iter()
        .find(|&k| ui.registry().get::<UiColorSwatch>(k).is_some())
        .unwrap();
    ui.events();
    ui.click(point(&ui, swatch, [0.5, 0.5]));
    assert_eq!(color(&ui, p), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(changes(&mut ui, p), vec![[1.0, 0.0, 0.0, 1.0]]);
    let at = point(&ui, swatch, [0.5, 0.5]);
    ui.mouse_button(at, Right, true);
    ui.mouse_button(at, Right, false);
    assert_events!(ui, "preset_removed", [p]);
    assert!(presets(ui.registry(), p).is_empty());
}

#[test]
fn recent_colours_keep_the_nine_newest_and_swatches_move_to_the_end() {
    let mut ui = UiTestApp::new();
    let p = picker(&mut ui);
    let w = ui.registry();
    for i in 0..10 {
        add_recent_preset(w, p, [i as f32 / 10.0, 0.0, 0.0, 1.0]).unwrap();
    }
    let r = recent_presets(w, p);
    assert_eq!(r.len(), 9);
    assert_eq!(r[0][0], 0.1);
    add_preset(w, p, [1.0, 0.0, 0.0, 1.0]).unwrap();
    add_preset(w, p, [0.0, 1.0, 0.0, 1.0]).unwrap();
    add_preset(w, p, [1.0, 0.0, 0.0, 1.0]).unwrap();
    assert_eq!(
        presets(w, p),
        vec![[0.0, 1.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]]
    );
    erase_preset(w, p, [0.0, 1.0, 0.0, 1.0]).unwrap();
    assert_eq!(presets(w, p), vec![[1.0, 0.0, 0.0, 1.0]]);
}

#[test]
fn the_api_table_edits_swatches_and_makes_the_button_s_picker() {
    use luna_abi::status::NOT_FOUND;
    let mut ui = UiTestApp::new();
    let p = picker(&mut ui);
    let root = ui.root;
    let b = ui.spawn("color_picker_button", root);
    let api = ui.app.api(color_picker_api::NAME).unwrap();
    let w = &mut ui.app.registry;
    let c = |color| ColorPickerColor {
        picker: Some(p),
        color,
    };
    color_picker_api::add_preset(&api, &mut *w, &c([1.0, 0.0, 0.0, 1.0])).unwrap();
    assert_eq!(presets(w, p).len(), 1);
    color_picker_api::erase_preset(&api, &mut *w, &c([1.0, 0.0, 0.0, 1.0])).unwrap();
    assert!(presets(w, p).is_empty());
    color_picker_api::add_recent_preset(&api, &mut *w, &c([0.0; 4])).unwrap();
    color_picker_api::erase_recent_preset(&api, &mut *w, &c([0.0; 4])).unwrap();
    assert!(recent_presets(w, p).is_empty());
    let of = color_picker_api::button_picker(&api, &mut *w, &ColorPickerNode { node: Some(b) });
    let of = of.unwrap();
    assert_eq!(w.get::<UiColorPickerButton>(b).unwrap().picker, of.picker);
    let missing = ColorPickerNode { node: Some(p) };
    let err = color_picker_api::button_picker(&api, &mut *w, &missing).err();
    assert_eq!(err, Some(NOT_FOUND));
}

#[test]
fn the_eyedropper_samples_the_frame_live_and_a_left_press_keeps_the_colour() {
    let mut ui = UiTestApp::new();
    let p = picker(&mut ui);
    ui.click(point(&ui, parts(&ui, p).pick.unwrap(), [0.5, 0.5]));
    ui.step();
    let popup = parts(&ui, p).eyedropper.unwrap();
    assert!(overlay::is_shown(ui.registry(), popup));
    // Headless there is no frame: give the eyedropper a 2 × 1 one, red then blue.
    let d = tree::children(ui.registry(), popup)[0];
    ui.get_mut::<UiColorEyedropper>(d).size = [2, 1];
    let w = ui.registry();
    let id = w.register_blob(CAPTURE_BLOB);
    w.set_blob(d, id, vec![255, 0, 0, 255, 0, 0, 255, 255]);
    ui.events();
    ui.mouse_motion([1.5, 0.5]);
    assert_eq!(color(&ui, p), [0.0, 0.0, 1.0, 1.0]);
    assert!(changes(&mut ui, p).is_empty());
    ui.mouse_button([0.5, 0.5], Left, true);
    assert_eq!(color(&ui, p), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(changes(&mut ui, p), vec![[1.0, 0.0, 0.0, 1.0]]);
    ui.mouse_button([0.5, 0.5], Left, false);
    assert!(!ui.registry().contains(popup));
    assert_eq!(parts(&ui, p).eyedropper, None);
}

#[test]
fn a_right_press_or_escape_puts_the_colour_back_from_the_eyedropper() {
    let mut ui = UiTestApp::new();
    let p = picker(&mut ui);
    for cancel in [true, false] {
        ui.click(point(&ui, parts(&ui, p).pick.unwrap(), [0.5, 0.5]));
        ui.step();
        let popup = parts(&ui, p).eyedropper.unwrap();
        let d = tree::children(ui.registry(), popup)[0];
        ui.get_mut::<UiColorEyedropper>(d).size = [1, 1];
        let w = ui.registry();
        let id = w.register_blob(CAPTURE_BLOB);
        w.set_blob(d, id, vec![0, 255, 0, 255]);
        ui.mouse_motion([0.5, 0.5]);
        assert_eq!(color(&ui, p), [0.0, 1.0, 0.0, 1.0]);
        if cancel {
            ui.key("Escape", true);
            ui.key("Escape", false);
        } else {
            ui.mouse_button([0.5, 0.5], Right, true);
        }
        ui.step();
        assert_eq!(color(&ui, p), [1.0; 4], "cancel by escape: {cancel}");
        assert!(!ui.registry().contains(popup));
    }
}

#[test]
fn the_button_opens_its_picker_below_it_and_follows_the_picker_s_colour() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let b = ui.spawn("color_picker_button", root);
    ui.place(b).offsets = [400.0, 100.0, 440.0, 130.0];
    ui.get_mut::<UiColorPickerButton>(b).color = [0.0, 0.0, 1.0, 1.0];
    ui.step();
    ui.events();
    ui.click([420.0, 115.0]);
    ui.step();
    let bt = ui.get::<UiColorPickerButton>(b);
    let (p, w) = (bt.picker.unwrap(), bt.popup.unwrap());
    assert_events!(ui, "picker_created", [b]);
    assert!(overlay::is_shown(ui.registry(), w));
    let cp = ui.get::<UiColorPicker>(p);
    assert_eq!(
        (cp.color, cp.old_color),
        ([0.0, 0.0, 1.0, 1.0], [0.0, 0.0, 1.0, 1.0])
    );
    assert!(cp.display_old_color);
    assert!(button::is_pressed(ui.registry(), b));
    let win = ui.get::<UiWindow>(w);
    assert_eq!(win.position[1], 130.0);
    assert!((win.position[0] + win.size[0] * 0.5 - 420.0).abs() <= 1.0);
    // An edit in the picker reaches the button.
    submit_hex(&mut ui, p, "ff0000");
    assert_eq!(ui.get::<UiColorPickerButton>(b).color, [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(changes(&mut ui, b), vec![[1.0, 0.0, 0.0, 1.0]]);
}

#[test]
fn escape_closes_the_button_s_popup_and_puts_the_old_colour_back() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let b = ui.spawn("color_picker_button", root);
    ui.place(b).offsets = [100.0, 100.0, 140.0, 130.0];
    ui.step();
    ui.click([120.0, 115.0]);
    ui.step();
    let p = ui.get::<UiColorPickerButton>(b).picker.unwrap();
    ui.get_mut::<UiColorPicker>(p).color = [0.0, 1.0, 0.0, 1.0];
    ui.step();
    ui.events();
    ui.key("Escape", true);
    ui.key("Escape", false);
    ui.step();
    assert_events!(ui, [("color_changed", b), ("popup_closed", b)]);
    assert_eq!(ui.get::<UiColorPickerButton>(b).color, [0.0, 0.0, 0.0, 1.0]);
    assert!(!button::is_pressed(ui.registry(), b));
    // A press outside closes it keeping the colour.
    ui.click([120.0, 115.0]);
    ui.step();
    ui.get_mut::<UiColorPicker>(p).color = [0.0, 1.0, 0.0, 1.0];
    ui.step();
    ui.events();
    ui.click([1500.0, 900.0]);
    ui.step();
    assert_events!(ui, "color_changed", []);
    assert_events!(ui, "popup_closed", [b]);
}

#[track_caller]
fn near(got: [f32; 4], want: [f32; 4], eps: f32) {
    for i in 0..4 {
        assert!(
            (got[i] - want[i]).abs() <= eps,
            "channel {i}: got {got:?}, want {want:?}"
        );
    }
}

#[test]
fn hsv_converts_both_ways_through_the_six_hue_sectors() {
    near(from_hsv(0.0, 1.0, 1.0, 1.0), [1.0, 0.0, 0.0, 1.0], 1e-6);
    near(
        from_hsv(1.0 / 3.0, 1.0, 1.0, 0.5),
        [0.0, 1.0, 0.0, 0.5],
        1e-6,
    );
    near(from_hsv(0.5, 0.5, 1.0, 1.0), [0.5, 1.0, 1.0, 1.0], 1e-6);
    near(
        from_hsv(0.75, 0.0, 0.25, 1.0),
        [0.25, 0.25, 0.25, 1.0],
        1e-6,
    );
    let [h, s, v] = hsv([1.0, 0.5, 0.0, 1.0]);
    assert!((h - 30.0 / 360.0).abs() < 1e-6 && s == 1.0 && v == 1.0);
    assert_eq!(hsv([0.5, 0.5, 0.5, 1.0]), [0.0, 0.0, 0.5]);
    assert_eq!(hsv([0.0; 4]), [0.0, 0.0, 0.0]);
}

#[test]
fn the_srgb_transfer_functions_invert_each_other_and_keep_alpha() {
    let l = srgb_to_linear([0.5, 0.0, 1.0, 0.5]);
    near(l, [0.214_041, 0.0, 1.0, 0.5], 1e-5);
    near(linear_to_srgb(l), [0.5, 0.0, 1.0, 0.5], 1e-5);
}

#[test]
fn okhsl_matches_the_reference_for_red_and_round_trips() {
    let [h, s, l] = ok_hsl([1.0, 0.0, 0.0, 1.0]);
    assert!((h * 360.0 - 29.23).abs() < 0.1, "hue {}", h * 360.0);
    assert!((s - 1.0).abs() < 1e-2, "saturation {s}");
    assert!((l - 0.568).abs() < 1e-2, "lightness {l}");
    let c = [0.2, 0.6, 0.4, 0.7];
    let [h, s, l] = ok_hsl(c);
    near(from_ok_hsl(h, s, l, 0.7), c, 1e-3);
    assert_eq!(from_ok_hsl(0.3, 0.5, 1.0, 1.0), [1.0, 1.0, 1.0, 1.0]);
    assert_eq!(from_ok_hsl(0.3, 0.5, 0.0, 1.0), [0.0, 0.0, 0.0, 1.0]);
}

#[test]
fn html_codes_print_lower_case_and_parse_three_four_six_or_eight_digits() {
    assert_eq!(to_html([1.0, 0.0, 0.0, 1.0], false), "ff0000");
    assert_eq!(to_html([1.0, 0.0, 0.0, 0.5], true), "ff000080");
    assert_eq!(to_html([1.5, -1.0, 0.2, 1.0], false), "ff0033");
    assert_eq!(html("#f00"), Some([1.0, 0.0, 0.0, 1.0]));
    near(html("f008").unwrap(), [1.0, 0.0, 0.0, 8.0 / 15.0], 1e-6);
    near(html("#3366CC").unwrap(), [0.2, 0.4, 0.8, 1.0], 1e-6);
    near(
        html("ff000080").unwrap(),
        [1.0, 0.0, 0.0, 128.0 / 255.0],
        1e-6,
    );
    assert!(html_is_valid("#abc"));
    assert!(!html_is_valid("#12345"));
    assert!(!html_is_valid("#ggg"));
    assert_eq!(html("xyz"), None);
}

#[test]
fn named_colours_ignore_case_spaces_and_underscores() {
    near(
        named("Dark Blue").unwrap(),
        [0.0, 0.0, 139.0 / 255.0, 1.0],
        1e-6,
    );
    near(
        named("forest_green").unwrap(),
        [34.0 / 255.0, 139.0 / 255.0, 34.0 / 255.0, 1.0],
        1e-6,
    );
    assert_eq!(named("transparent").unwrap()[3], 0.0);
    assert_eq!(named("nope"), None);
    let d = [0.1, 0.2, 0.3, 0.4];
    assert_eq!(from_string("red", d), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(from_string("#0f0", d), [0.0, 1.0, 0.0, 1.0]);
    assert_eq!(from_string("zz", d), d);
}

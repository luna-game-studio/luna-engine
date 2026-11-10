//! Accept and confirmation dialogs: their parts, button order, layout, and the order of the
//! events OK, Cancel, Enter, Escape, the close button and custom buttons emit.

use luna_ecs::{Entity, EventCursor};
use luna_platform_module::{INPUT_KEY, InputEvent};
use luna_ui::testing::UiTestApp;
use luna_ui::*;

fn text_of(ui: &mut UiTestApp, e: Entity) -> String {
    let w = ui.registry();
    let blob = w.register_blob(text::TEXT_BLOB);
    String::from_utf8(w.blob(e, blob).unwrap_or_default().to_vec()).unwrap()
}

fn set_text(ui: &mut UiTestApp, e: Entity, s: &str) {
    let w = ui.registry();
    let blob = w.register_blob(text::TEXT_BLOB);
    w.set_blob(e, blob, s.as_bytes().to_vec());
}

/// A dialog of `kind`, unshown.
fn spawned(kind: &str) -> (UiTestApp, Entity) {
    let mut ui = UiTestApp::new();
    ui.step();
    let d = spawn(ui.registry(), kind, None).unwrap();
    (ui, d)
}

/// Shows dialog `d` centred and lays it out; the events so far are dropped.
fn show(ui: &mut UiTestApp, d: Entity) {
    popup_centered(ui.registry(), d, [0.0; 2]).unwrap();
    ui.step();
    ui.events();
}

fn shown(kind: &str) -> (UiTestApp, Entity) {
    let (mut ui, d) = spawned(kind);
    show(&mut ui, d);
    (ui, d)
}

fn texts(ui: &mut UiTestApp, d: Entity) -> Vec<String> {
    let buttons = dialog_buttons(ui.registry(), d);
    buttons.into_iter().map(|b| text_of(ui, b)).collect()
}

/// The centre of node `e` in the screen's logical units.
fn centre(ui: &UiTestApp, e: Entity) -> [f32; 2] {
    let x = ui.get::<UiGlobal>(e).xform;
    let s = ui.size(e);
    [x[4] + s[0] / 2.0, x[5] + s[1] / 2.0]
}

fn visible(ui: &UiTestApp, d: Entity) -> bool {
    ui.get::<UiCanvas>(d).visible
}

fn ok(ui: &mut UiTestApp, d: Entity) -> Entity {
    dialog_ok_button(ui.registry(), d).unwrap()
}

fn cancel(ui: &mut UiTestApp, d: Entity) -> Entity {
    dialog_cancel_button(ui.registry(), d).unwrap()
}

/// The kinds of the records the game was left, read from the start.
fn unhandled(ui: &mut UiTestApp) -> Vec<u32> {
    let channel = unhandled_channel(ui.registry());
    let mut cursor = EventCursor { channel, next: 0 };
    let read = ui.registry().read_events(&mut cursor).unwrap();
    read.map(|e| InputEvent::from_bytes(e.record).kind)
        .collect()
}

#[test]
fn a_dialog_starts_hidden_exclusive_and_sized_to_its_content() {
    let (mut ui, d) = spawned("accept_dialog");
    ui.step();
    assert!(!visible(&ui, d));
    let w = ui.get::<UiWindow>(d);
    assert!(w.exclusive && w.wrap_controls && w.clamp_to_embedder);
    assert_eq!(w.flags & WINDOW_BORDERLESS, 0, "a dialog has a title bar");
    assert_eq!(ui.get::<UiDialog>(d), UiDialog::default());
    assert!(UiDialog::default().hide_on_ok && UiDialog::default().close_on_escape);
    let (ui, c) = spawned("confirmation_dialog");
    let w = ui.get::<UiWindow>(c);
    assert_eq!((w.min_size, w.size), ([200.0, 70.0], [200.0, 100.0]));
    assert!(ui.get::<UiWindow>(c).exclusive);
}

#[test]
fn an_accept_dialog_has_one_ok_button_and_shows_its_text_in_its_label() {
    let (mut ui, d) = spawned("accept_dialog");
    set_text(&mut ui, d, "Saved.");
    show(&mut ui, d);
    assert_eq!(texts(&mut ui, d), ["OK"]);
    assert_eq!(dialog_cancel_button(ui.registry(), d), None);
    let label = dialog_label(ui.registry(), d).unwrap();
    assert_eq!(text_of(&mut ui, label), "Saved.");
    set_text(&mut ui, d, "Saved again.");
    ui.step();
    assert_eq!(text_of(&mut ui, label), "Saved again.");
}

#[test]
fn a_confirmation_dialog_puts_cancel_before_ok() {
    let (mut ui, d) = shown("confirmation_dialog");
    assert_eq!(texts(&mut ui, d), ["Cancel", "OK"]);
    let (c, o) = (cancel(&mut ui, d), ok(&mut ui, d));
    assert!(centre(&ui, c)[0] < centre(&ui, o)[0]);
}

#[test]
fn ok_first_puts_ok_before_cancel() {
    let mut ui = UiTestApp::new();
    let s = settings_entity(ui.registry()).unwrap();
    ui.get_mut::<UiSettings>(s).swap_cancel_ok = SWAP_CANCEL_OK_OK_FIRST;
    ui.step();
    let d = spawn(ui.registry(), "confirmation_dialog", None).unwrap();
    show(&mut ui, d);
    assert_eq!(texts(&mut ui, d), ["OK", "Cancel"]);
}

#[test]
fn the_buttons_are_spread_by_equal_spacers() {
    let (mut ui, d) = shown("confirmation_dialog");
    let (c, o) = (cancel(&mut ui, d), ok(&mut ui, d));
    let row = ui.app.registry.parent(o).unwrap();
    let kids = tree::children(&ui.app.registry, row);
    assert_eq!(kids.len(), 5, "spacer, Cancel, spacer, OK, spacer");
    assert_eq!((kids[1], kids[3]), (c, o));
    let w: Vec<f32> = [0, 2, 4].iter().map(|&i| ui.size(kids[i])[0]).collect();
    assert!(w[0] > 0.0);
    assert!(
        (w[0] - w[1]).abs() <= 1.0 && (w[1] - w[2]).abs() <= 1.0,
        "{w:?}"
    );
}

#[test]
fn added_buttons_go_first_or_last_and_cancel_buttons_left_of_ok() {
    let (mut ui, d) = spawned("accept_dialog");
    let w = ui.registry();
    let a = add_dialog_button(w, d, "A", false, "").unwrap();
    let b = add_dialog_button(w, d, "B", true, "").unwrap();
    let c = add_dialog_button(w, d, "C", false, "").unwrap();
    let x = add_dialog_cancel_button(w, d, "").unwrap();
    show(&mut ui, d);
    assert_eq!(texts(&mut ui, d), ["Cancel", "C", "A", "OK", "B"]);
    assert_eq!(
        dialog_buttons(ui.registry(), d),
        [x, c, a, ok(&mut ui, d), b]
    );
    assert_eq!(dialog_cancel_button(ui.registry(), d), Some(x));
}

#[test]
fn removing_a_button_takes_its_spacer_and_the_ok_button_stays() {
    let (mut ui, d) = spawned("accept_dialog");
    let b = add_dialog_button(ui.registry(), d, "B", true, "").unwrap();
    show(&mut ui, d);
    let o = ok(&mut ui, d);
    let row = ui.app.registry.parent(o).unwrap();
    assert_eq!(tree::children(&ui.app.registry, row).len(), 5);
    assert!(remove_dialog_button(ui.registry(), d, o).is_err());
    remove_dialog_button(ui.registry(), d, b).unwrap();
    assert_eq!(tree::children(&ui.app.registry, row).len(), 3);
    assert_eq!(
        ui.app.registry.parent(b),
        None,
        "the button is left without a parent"
    );
    assert!(ui.app.registry.get::<UiDialogButton>(b).is_none());
    assert!(remove_dialog_button(ui.registry(), d, b).is_err());
}

#[test]
fn hiding_a_button_hides_its_spacer() {
    let (mut ui, d) = shown("confirmation_dialog");
    let c = cancel(&mut ui, d);
    let row = ui.app.registry.parent(c).unwrap();
    let spacer = tree::children(&ui.app.registry, row)[0];
    ui.get_mut::<UiCanvas>(c).visible = false;
    ui.step();
    assert!(!ui.get::<UiCanvas>(spacer).visible);
    ui.get_mut::<UiCanvas>(c).visible = true;
    ui.step();
    assert!(ui.get::<UiCanvas>(spacer).visible);
}

#[test]
fn the_label_fills_the_panel_above_the_button_row() {
    let (mut ui, d) = spawned("accept_dialog");
    set_text(&mut ui, d, "A message that is wider than a hundred units");
    let content = ui.spawn("control", d);
    ui.place(content).min_size = [10.0, 120.0];
    show(&mut ui, d);
    let label = dialog_label(ui.registry(), d).unwrap();
    let o = ok(&mut ui, d);
    let row = ui.app.registry.parent(o).unwrap();
    let (lm, rm) = (ui.get::<UiMeasure>(label).min, ui.get::<UiMeasure>(row).min);
    // Default theme: AcceptDialog's panel has 8 px margins, buttons_separation is 10.
    let min = [lm[0].max(rm[0]) + 16.0, 120.0 + rm[1] + 10.0 + 16.0];
    assert_eq!(window_min_size(&ui.app.registry, d), min);
    let size = ui.get::<UiWindow>(d).size;
    assert_eq!(size, [min[0].max(100.0), min[1].max(100.0)]);
    assert_eq!(ui.position(label), [8.0, 8.0]);
    let inner = [size[0] - 16.0, size[1] - 16.0 - rm[1] - 10.0];
    assert_eq!(ui.size(label), inner);
    assert_eq!(ui.get::<UiRect>(content).position, [8.0, 8.0]);
    assert_eq!(ui.size(content), inner);
    assert_eq!(ui.position(row), [8.0, size[1] - 8.0 - rm[1]]);
    assert_eq!(ui.size(row), [size[0] - 16.0, rm[1]]);
    let bg = dialog_background(ui.registry(), d).unwrap();
    assert_eq!(
        ui.get::<UiRect>(bg),
        UiRect {
            position: [0.0; 2],
            size
        }
    );
}

#[test]
fn buttons_take_the_minimum_size_of_the_theme() {
    let (mut ui, d) = spawned("accept_dialog");
    style::set_override(
        ui.registry(),
        d,
        "buttons_min_width",
        style::ThemeValue::Constant(150),
    )
    .unwrap();
    style::set_override(
        ui.registry(),
        d,
        "buttons_min_height",
        style::ThemeValue::Constant(40),
    )
    .unwrap();
    show(&mut ui, d);
    let o = ok(&mut ui, d);
    assert_eq!(ui.get::<UiPlace>(o).min_size, [150.0, 40.0]);
    assert_eq!(ui.size(o), [150.0, 40.0]);
}

#[test]
fn autowrap_wraps_the_label_by_words() {
    let (mut ui, d) = spawned("accept_dialog");
    ui.get_mut::<UiDialog>(d).autowrap = true;
    show(&mut ui, d);
    let label = dialog_label(ui.registry(), d).unwrap();
    assert_eq!(ui.get::<text::UiLabel>(label).autowrap, text::AUTOWRAP_WORD);
}

#[test]
fn showing_a_dialog_focuses_its_ok_button() {
    let (mut ui, d) = spawned("confirmation_dialog");
    popup_centered(ui.registry(), d, [0.0; 2]).unwrap();
    let o = ok(&mut ui, d);
    assert_events!(ui, [("focus_entered", o), ("visibility_changed", d)]);
    assert_eq!(focus_owner(&ui.app.registry, d), Some(o));
}

#[test]
fn clicking_ok_hides_the_dialog_then_confirms() {
    let (mut ui, d) = shown("confirmation_dialog");
    let o = ok(&mut ui, d);
    let at = centre(&ui, o);
    ui.click(at);
    assert!(!visible(&ui, d));
    assert_events!(
        ui,
        [
            ("button_down", o),
            ("pressed", o),
            ("visibility_changed", d),
            ("confirmed", d),
            ("button_up", o)
        ]
    );
    assert_events!(ui, "canceled", []);
}

#[test]
fn without_hide_on_ok_the_dialog_stays_after_confirming() {
    let (mut ui, d) = shown("accept_dialog");
    ui.get_mut::<UiDialog>(d).hide_on_ok = false;
    let o = ok(&mut ui, d);
    let at = centre(&ui, o);
    ui.click(at);
    assert!(visible(&ui, d));
    assert_events!(ui, "confirmed", [d]);
}

#[test]
fn clicking_cancel_cancels_then_hides_at_the_end_of_the_frame() {
    let (mut ui, d) = shown("confirmation_dialog");
    let c = cancel(&mut ui, d);
    let at = centre(&ui, c);
    ui.click(at);
    assert!(!visible(&ui, d));
    assert_events!(
        ui,
        [
            ("pressed", c),
            ("canceled", d),
            ("button_up", c),
            ("visibility_changed", d)
        ]
    );
    assert_events!(ui, "confirmed", []);
}

#[test]
fn enter_on_the_focused_ok_button_confirms() {
    let (mut ui, d) = shown("confirmation_dialog");
    let o = ok(&mut ui, d);
    ui.key("Enter", true);
    assert!(visible(&ui, d));
    assert_events!(ui, "button_down", [o]);
    ui.key("Enter", false);
    assert!(!visible(&ui, d));
    assert_events!(
        ui,
        [
            ("pressed", o),
            ("visibility_changed", d),
            ("confirmed", d),
            ("button_up", o)
        ]
    );
    assert_eq!(
        unhandled(&mut ui)
            .iter()
            .filter(|&&k| k == INPUT_KEY)
            .count(),
        1,
        "the release that confirmed is handled; the press is not"
    );
}

#[test]
fn escape_cancels_and_is_handled() {
    let (mut ui, d) = shown("confirmation_dialog");
    ui.key("Escape", true);
    assert!(!visible(&ui, d));
    assert_events!(ui, [("canceled", d), ("visibility_changed", d)]);
    assert!(!unhandled(&mut ui).contains(&INPUT_KEY));
}

#[test]
fn without_close_on_escape_escape_does_nothing() {
    let (mut ui, d) = shown("confirmation_dialog");
    ui.get_mut::<UiDialog>(d).close_on_escape = false;
    ui.key("Escape", true);
    assert!(visible(&ui, d));
    assert_events!(ui, "canceled", []);
}

#[test]
fn the_close_button_cancels_before_the_close_request() {
    let (mut ui, d) = shown("accept_dialog");
    request_close(ui.registry(), d, events::CAUSE_API);
    assert!(visible(&ui, d), "the hide waits for the end of the frame");
    ui.step();
    assert!(!visible(&ui, d));
    assert_events!(
        ui,
        [
            ("canceled", d),
            ("close_requested", d),
            ("visibility_changed", d)
        ]
    );
}

#[test]
fn a_custom_button_reports_its_action_and_keeps_the_dialog() {
    let (mut ui, d) = spawned("accept_dialog");
    let b = add_dialog_button(ui.registry(), d, "Retry", false, "retry").unwrap();
    show(&mut ui, d);
    let at = centre(&ui, b);
    ui.click(at);
    assert!(visible(&ui, d));
    let evs = ui.events();
    let custom: Vec<_> = evs
        .iter()
        .filter(|(ev, _)| ui.kind_name(ev.kind) == "custom_action")
        .collect();
    assert_eq!(custom.len(), 1);
    let (ev, payload) = custom[0];
    assert_eq!((ev.source, ev.item), (Some(d), Some(b)));
    assert_eq!(&payload[..], b"retry");
    let names: Vec<String> = evs.iter().map(|(ev, _)| ui.kind_name(ev.kind)).collect();
    let at = |k: &str| names.iter().position(|n| n == k).unwrap();
    assert!(at("pressed") < at("custom_action") && at("custom_action") < at("button_up"));
}

#[test]
fn a_non_exclusive_popup_dialog_cancels_when_its_parent_takes_the_focus() {
    let (mut ui, d) = spawned("accept_dialog");
    let w = ui.get_mut::<UiWindow>(d);
    w.exclusive = false;
    w.flags |= WINDOW_POPUP;
    show(&mut ui, d);
    ui.click([5.0, 5.0]);
    assert!(!visible(&ui, d));
    assert_events!(ui, "canceled", [d]);
}

#[test]
fn an_exclusive_dialog_keeps_the_screen_from_input() {
    let (mut ui, d) = shown("accept_dialog");
    ui.click([5.0, 5.0]);
    assert!(visible(&ui, d));
    assert_events!(ui, "canceled", []);
}

#[test]
fn the_dialog_api_adds_and_removes_buttons() {
    let (mut ui, d) = spawned("accept_dialog");
    let api = ui.app.api(dialog_api::NAME).unwrap();
    let action = ui.registry().intern("retry").0;
    let w = &mut ui.app.registry;
    let add = DialogAddButton {
        dialog: Some(d),
        action,
        right: 1,
    };
    let b = dialog_api::add_button(&api, &mut *w, &add)
        .unwrap()
        .button
        .unwrap();
    let node = DialogNode { dialog: Some(d) };
    let c = dialog_api::add_cancel_button(&api, &mut *w, &node)
        .unwrap()
        .button
        .unwrap();
    assert_eq!(dialog_cancel_button(w, d), Some(c));
    let remove = DialogButtonOf {
        dialog: Some(d),
        button: Some(b),
    };
    dialog_api::remove_button(&api, &mut *w, &remove).unwrap();
    assert_eq!(w.parent(b), None);
    let ok = dialog_ok_button(w, d);
    let refuse = DialogButtonOf {
        dialog: Some(d),
        button: ok,
    };
    assert!(dialog_api::remove_button(&api, &mut *w, &refuse).is_err());
    let none = DialogNode { dialog: Some(c) };
    assert!(dialog_api::add_cancel_button(&api, &mut *w, &none).is_err());
}

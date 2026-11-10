//! Godot's `test_option_button.cpp` and an option button's dropdown: picking, keyboard
//! opening, selection rules and its size.

use luna_ecs::Entity;
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::menu::{self, METADATA_BLOB, UiMenuItem};
use luna_ui::widgets::menu_button::*;
use luna_ui::*;

fn option(ui: &mut UiTestApp) -> Entity {
    ui.spawn("option_button", ui.root)
}

/// The `i0` of each unread event of `kind`, oldest first.
fn values(ui: &mut UiTestApp, kind: &str) -> Vec<i64> {
    let mut out = vec![];
    for ev in ui.events() {
        if ui.kind_name(ev.0.kind) == kind {
            out.push(ev.0.i[0]);
        }
    }
    out
}

#[test]
fn a_new_option_button_has_no_items() {
    let mut ui = UiTestApp::new();
    let b = option(&mut ui);
    assert!(!option_has_selectable_items(ui.registry(), b));
    assert_eq!(option_item_count(ui.registry(), b), 0);
    assert_eq!(ui.get::<UiOptionButton>(b).selected, -1);
    assert_eq!(option_selected_id(ui.registry(), b), -1);
}

#[test]
fn a_single_item_is_found_by_its_id_and_removed() {
    let mut ui = UiTestApp::new();
    let b = option(&mut ui);
    option_add_item(ui.registry(), b, "single", None, 1013).unwrap();
    assert!(option_has_selectable_items(ui.registry(), b));
    assert_eq!(option_item_count(ui.registry(), b), 1);
    assert_eq!(option_item_index(ui.registry(), b, 1013), Some(0));
    assert_eq!(option_item_id(ui.registry(), b, 0), 1013);
    option_remove_item(ui.registry(), b, 0).unwrap();
    assert!(!option_has_selectable_items(ui.registry(), b));
    assert_eq!(option_item_count(ui.registry(), b), 0);

    let icon = ui.registry().spawn((draw::UiTexture {
        width: 16,
        height: 16,
    },));
    option_add_item(ui.registry(), b, "icon", Some(icon), 345).unwrap();
    assert!(option_has_selectable_items(ui.registry(), b));
    assert_eq!(option_item_count(ui.registry(), b), 1);
    assert_eq!(option_item_index(ui.registry(), b, 345), Some(0));
    assert_eq!(option_item_id(ui.registry(), b, 0), 345);
    option_remove_item(ui.registry(), b, 0).unwrap();
    assert!(!option_has_selectable_items(ui.registry(), b));
    assert_eq!(option_item_count(ui.registry(), b), 0);
}

#[test]
fn many_items_keep_their_ids_through_removals_and_disabled_items_are_not_selectable() {
    let mut ui = UiTestApp::new();
    let b = option(&mut ui);
    let icon = ui.registry().spawn((draw::UiTexture {
        width: 16,
        height: 16,
    },));
    let w = ui.registry();
    option_add_item(w, b, "first", None, 100).unwrap();
    option_add_item(w, b, "second_icon", Some(icon), 101).unwrap();
    option_add_item(w, b, "third_icon", Some(icon), 102).unwrap();
    option_add_item(w, b, "fourth", None, 104).unwrap();
    let fifth = option_add_item(w, b, "fifth_icon", Some(icon), 104).unwrap();
    w.get_mut::<UiMenuItem>(fifth).unwrap().disabled = true;
    assert!(option_has_selectable_items(w, b));
    assert_eq!(option_item_count(w, b), 5);
    assert_eq!(option_item_index(w, b, 102), Some(2));
    assert_eq!(option_item_id(w, b, 2), 102);

    option_remove_item(w, b, 3).unwrap();
    option_remove_item(w, b, 0).unwrap();
    assert!(option_has_selectable_items(w, b));
    assert_eq!(option_item_count(w, b), 3);
    assert_eq!(option_item_index(w, b, 104), Some(2));
    assert_eq!(option_item_id(w, b, 2), 104);

    option_remove_item(w, b, 1).unwrap();
    option_remove_item(w, b, 0).unwrap();
    assert!(!option_has_selectable_items(w, b));
    assert_eq!(option_item_count(w, b), 1);
}

#[test]
fn item_text_metadata_and_tooltip_round_trip() {
    let mut ui = UiTestApp::new();
    let b = option(&mut ui);
    let w = ui.registry();
    let regular = option_add_item(w, b, "regular", None, 2019).unwrap();
    let icon = option_add_item(w, b, "icon", None, 3092).unwrap();
    text::set_text(w, regular, "example text");
    assert_eq!(text::text(w, regular), "example text");
    let meta = w.register_blob(METADATA_BLOB);
    w.set_blob(
        icon,
        meta,
        b"{\"bool\": true, \"String\": \"yes\"}".to_vec(),
    );
    assert_eq!(
        w.blob(icon, meta).unwrap(),
        b"{\"bool\": true, \"String\": \"yes\"}"
    );
    let tip = w.register_blob(TOOLTIP_BLOB);
    w.set_blob(regular, tip, b"tooltip guide".to_vec());
    assert_eq!(w.blob(regular, tip).unwrap(), b"tooltip guide");
    option_remove_item(w, b, 1).unwrap();
    option_remove_item(w, b, 0).unwrap();
    assert_eq!(option_item_count(w, b), 0);
}

#[test]
fn the_first_selectable_item_is_selected_silently_and_shown_on_the_button() {
    let mut ui = UiTestApp::new();
    let b = option(&mut ui);
    ui.step();
    ui.events();
    let w = ui.registry();
    let sep = option_add_separator(w, b, "").unwrap();
    let a = option_add_item(w, b, "Alpha", None, -1).unwrap();
    option_add_item(w, b, "Beta", None, -1).unwrap();
    assert_eq!(ui.get::<UiOptionButton>(b).selected, 1);
    assert!(ui.get::<UiMenuItem>(a).checked);
    assert!(!ui.get::<UiMenuItem>(sep).checked);
    assert_eq!(text::text(ui.registry(), b), "Alpha");
    assert_eq!(
        option_item_id(ui.registry(), b, 2),
        2,
        "an id below 0 is the index"
    );
    option_select(ui.registry(), b, 2).unwrap();
    assert_eq!(text::text(ui.registry(), b), "Beta");
    assert_eq!(option_selected_id(ui.registry(), b), 2);
    option_select(ui.registry(), b, -1).unwrap();
    assert_eq!(text::text(ui.registry(), b), "");
    assert!(option_select(ui.registry(), b, 3).is_err());
    assert_eq!(values(&mut ui, "item_selected"), Vec::<i64>::new());
}

#[test]
fn picking_an_item_selects_it_emits_item_selected_and_closes_the_dropdown() {
    let mut ui = UiTestApp::new();
    let b = option(&mut ui);
    set_position(ui.registry(), b, [100.0, 100.0], false).unwrap();
    for t in ["Alpha", "Beta", "Gamma"] {
        option_add_item(ui.registry(), b, t, None, -1).unwrap();
    }
    ui.step();
    ui.events();
    let size = ui.size(b);
    ui.click([110.0, 110.0]);
    let p = button_popup(ui.registry(), b).unwrap();
    assert!(is_shown(ui.registry(), p));
    let win = ui.get::<UiWindow>(p);
    assert_eq!(win.position, [100.0, 100.0 + size[1]]);
    assert!(win.size[0] >= size[0], "as wide as the button");
    let beta = menu::menu_items(ui.registry(), p)[1];
    let at = centre(&ui, beta);
    ui.click(at);
    assert!(!is_shown(ui.registry(), p));
    assert_eq!(values(&mut ui, "item_selected"), vec![1]);
    assert_eq!(text::text(ui.registry(), b), "Beta");
    assert!(!ui.get::<widgets::button::UiPressable>(b).pressed);
}

#[test]
fn opening_by_keyboard_highlights_the_selected_item_and_arrows_emit_item_focused() {
    let mut ui = UiTestApp::new();
    let b = option(&mut ui);
    for t in ["Alpha", "Beta", "Gamma"] {
        option_add_item(ui.registry(), b, t, None, -1).unwrap();
    }
    option_select(ui.registry(), b, 1).unwrap();
    ui.step();
    grab_focus(ui.registry(), b).unwrap();
    ui.step();
    ui.action("ui_accept");
    let p = button_popup(ui.registry(), b).unwrap();
    assert!(is_shown(ui.registry(), p));
    assert_eq!(menu::focused_item(ui.registry(), p), Some(1));
    ui.events();
    ui.action("ui_down");
    assert_eq!(values(&mut ui, "item_focused"), vec![2]);
    ui.action("ui_accept");
    assert_eq!(ui.get::<UiOptionButton>(b).selected, 2);
    assert!(!is_shown(ui.registry(), p));
}

#[test]
fn fitting_the_longest_item_makes_the_button_as_wide_as_its_widest_item() {
    let mut ui = UiTestApp::new();
    let b = option(&mut ui);
    option_add_item(ui.registry(), b, "A", None, -1).unwrap();
    ui.step();
    ui.step();
    let narrow = ui.get::<UiMeasure>(b).min[0];
    option_add_item(ui.registry(), b, "A much longer option text", None, -1).unwrap();
    ui.step();
    ui.step();
    let wide = ui.get::<UiMeasure>(b).min[0];
    assert!(wide > narrow + 100.0, "{narrow} -> {wide}");
    assert_eq!(text::text(ui.registry(), b), "A", "the selection stays");
    ui.get_mut::<UiOptionButton>(b).fit_to_longest_item = false;
    ui.step();
    ui.step();
    assert!(ui.get::<UiMeasure>(b).min[0] < wide);
}

/// The centre of node `e` in screen units.
fn centre(ui: &UiTestApp, e: Entity) -> [f32; 2] {
    let g = ui.get::<UiGlobal>(e);
    let s = ui.size(e);
    [g.xform[4] + s[0] / 2.0, g.xform[5] + s[1] / 2.0]
}

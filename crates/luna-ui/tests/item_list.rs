//! Item lists: Godot has no ItemList test, so these follow the rules of `scene/gui/item_list.cpp`
//! — the best-fit layout, auto size and icon modes, the selection functions, one test per row of
//! the mouse-press table, the keyboard (arrows, Shift ranges, `ui_select`, `ui_accept`,
//! type-ahead), scrolling, the API table and drawing.

use luna_app::App;
use luna_ecs::Entity;
use luna_platform::{InputEvent, Modifiers, MouseButton};
use luna_renderer::{
    Backend, PrimKind, RendererConfig, RendererModule, Target, UiDrawData, unpack_color,
};
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::range::UiRange;
use luna_ui::*;

fn list(ui: &mut UiTestApp, size: [f32; 2]) -> Entity {
    let l = ui.spawn("item_list", ui.root);
    set_size(ui.registry(), l, size, false).unwrap();
    l
}

fn add(ui: &mut UiTestApp, l: Entity, text: &str) -> Entity {
    let it = ui.spawn("list_item", l);
    text::set_text(ui.registry(), it, text);
    it
}

/// A list of `size` holding items named by `texts`, laid out.
fn filled(ui: &mut UiTestApp, size: [f32; 2], texts: &[&str]) -> (Entity, Vec<Entity>) {
    let l = list(ui, size);
    let items = texts.iter().map(|t| add(ui, l, t)).collect();
    ui.step();
    (l, items)
}

/// The height of one line of an item's text, from an item measured in a list of its own.
fn line_height(ui: &mut UiTestApp) -> f32 {
    let l = list(ui, [100.0, 100.0]);
    let it = add(ui, l, "Ag");
    ui.step();
    let h = ui.get::<UiMeasure>(it).min[1] - 4.0;
    ui.registry().despawn(l);
    ui.step();
    h
}

/// The unread item-list events: kind, item, `i0`, `i1`.
fn sent(ui: &mut UiTestApp) -> Vec<(String, Option<Entity>, i64, i64)> {
    let kinds = [
        "item_selected",
        "multi_selected",
        "item_activated",
        "item_clicked",
        "empty_clicked",
    ];
    ui.events()
        .into_iter()
        .map(|(e, _)| (ui.kind_name(e.kind), e.item, e.i[0], e.i[1]))
        .filter(|e| kinds.contains(&e.0.as_str()))
        .collect()
}

fn ev(kind: &str, item: Entity, i0: i64, i1: i64) -> (String, Option<Entity>, i64, i64) {
    (kind.to_string(), Some(item), i0, i1)
}

/// The middle of item `it` in physical pixels (scale 1, the list at the root's origin).
fn at(ui: &UiTestApp, it: Entity) -> [f32; 2] {
    let r = ui.get::<UiRect>(it);
    let l = ui.get::<UiRect>(ui.app.registry.parent(it).unwrap());
    [
        l.position[0] + r.position[0] + r.size[0] / 2.0,
        l.position[1] + r.position[1] + r.size[1] / 2.0,
    ]
}

fn selected(ui: &UiTestApp, it: Entity) -> bool {
    ui.get::<UiListItem>(it).selected
}

fn hold(ui: &mut UiTestApp, m: Modifiers) {
    ui.input(vec![InputEvent::Modifiers(m)]);
}

const CTRL: Modifiers = Modifiers {
    shift: false,
    ctrl: true,
    alt: false,
    meta: false,
};
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ctrl: false,
    alt: false,
    meta: false,
};

#[test]
fn an_item_list_starts_with_godots_defaults() {
    let mut ui = UiTestApp::new();
    let (l, items) = filled(&mut ui, [100.0, 100.0], &["a"]);
    assert_eq!(ui.get::<UiItemList>(l), UiItemList::default());
    let d = UiItemList::default();
    assert_eq!(
        (d.select_mode, d.icon_mode, d.max_columns, d.max_text_lines),
        (LIST_SELECT_SINGLE, ICON_MODE_LEFT, 1, 1)
    );
    assert_eq!(d.text_overrun, text::OVERRUN_TRIM_ELLIPSIS);
    assert!(d.allow_search && d.wraparound_items && !d.auto_height && !d.allow_reselect);
    assert_eq!(d.icon_scale, 1.0);
    assert!(ui.get::<UiCanvas>(l).clip_contents);
    assert_eq!(ui.get::<UiFocus>(l).mode, FOCUS_ALL);
    let it = ui.get::<UiListItem>(items[0]);
    assert!(it.selectable && !it.selected && !it.disabled);
    assert_eq!(ui.get::<UiMouse>(items[0]).filter, MOUSE_IGNORE);
    assert_eq!(list_items(ui.registry(), l), items);
    // The scroll bars are parts, not items.
    let [v, h] = item_list_scroll_bars(ui.registry(), l).unwrap();
    assert!(!ui.get::<UiCanvas>(v).visible && !ui.get::<UiCanvas>(h).visible);
}

#[test]
fn items_stack_in_one_column_inside_the_panel_and_reach_its_end() {
    let mut ui = UiTestApp::new();
    let fh = line_height(&mut ui);
    let (_, items) = filled(&mut ui, [200.0, 300.0], &["a", "bb", "ccc"]);
    let h = (fh + 4.0).trunc();
    for (i, &it) in items.iter().enumerate() {
        assert_eq!(ui.position(it), [4.0, 4.0 + h * i as f32], "item {i}");
        assert_eq!(ui.size(it), [192.0, h], "item {i}");
    }
}

#[test]
fn unlimited_columns_fit_the_width_and_wrap_into_rows() {
    let mut ui = UiTestApp::new();
    let fh = line_height(&mut ui);
    let l = list(&mut ui, [100.0, 300.0]);
    let [v, _] = item_list_scroll_bars(ui.registry(), l).unwrap();
    for i in 0..7 {
        add(&mut ui, l, &format!("item {i}"));
    }
    ui.step();
    let vbar = ui.get::<UiMeasure>(v).min[0];
    // Three 54-unit columns fit with room to spare for the vertical bar Godot sets aside.
    set_size(ui.registry(), l, [8.0 + 162.0 + vbar + 10.0, 300.0], false).unwrap();
    let s = ui.get_mut::<UiItemList>(l);
    s.max_columns = 0;
    s.fixed_column_width = 50;
    ui.step();
    let items = list_items(ui.registry(), l);
    let h = (fh + 4.0).trunc();
    let pos: Vec<[f32; 2]> = items.iter().map(|&i| ui.position(i)).collect();
    assert_eq!(
        pos,
        vec![
            [4.0, 4.0],
            [58.0, 4.0],
            [112.0, 4.0],
            [4.0, 4.0 + h],
            [58.0, 4.0 + h],
            [112.0, 4.0 + h],
            [4.0, 4.0 + 2.0 * h],
        ]
    );
    assert!(items.iter().all(|&i| ui.size(i) == [54.0, h]));
    // Two columns at most.
    ui.get_mut::<UiItemList>(l).max_columns = 2;
    ui.step();
    assert_eq!(ui.position(items[2]), [4.0, 4.0 + h]);
}

#[test]
fn auto_height_and_auto_width_make_the_content_the_minimum() {
    let mut ui = UiTestApp::new();
    let fh = line_height(&mut ui);
    let (l, items) = filled(&mut ui, [100.0, 20.0], &["a", "b", "c"]);
    assert_eq!(ui.get::<UiMeasure>(l).min, [0.0, 0.0]);
    let s = ui.get_mut::<UiItemList>(l);
    s.auto_height = true;
    s.auto_width = true;
    ui.step();
    let h = (fh + 4.0).trunc();
    let widest = items
        .iter()
        .map(|&i| ui.get::<UiMeasure>(i).min[0])
        .fold(0.0f32, f32::max);
    assert_eq!(
        ui.get::<UiMeasure>(l).min,
        [widest.trunc() + 8.0, 3.0 * h + 8.0]
    );
    // The list grew to it, so nothing scrolls.
    assert_eq!(ui.size(l)[1], 3.0 * h + 8.0);
    let [v, _] = item_list_scroll_bars(ui.registry(), l).unwrap();
    assert!(!ui.get::<UiCanvas>(v).visible);
}

#[test]
fn a_left_icon_sits_beside_the_text_and_a_top_icon_above_it() {
    let mut ui = UiTestApp::new();
    let fh = line_height(&mut ui);
    let tex = draw::spawn_texture(ui.registry(), 16, 16, vec![255; 16 * 16 * 4]);
    let l = list(&mut ui, [300.0, 300.0]);
    let it = add(&mut ui, l, "abc");
    let bare = add(&mut ui, l, "abc");
    ui.get_mut::<UiListItem>(it).icon = Some(tex);
    ui.step();
    let text_w = ui.get::<UiMeasure>(bare).min[0] - 4.0;
    let m = ui.get::<UiMeasure>(it).min;
    assert_eq!(m, [16.0 + 4.0 + text_w + 4.0, fh.max(16.0) + 4.0]);

    ui.get_mut::<UiItemList>(l).icon_mode = ICON_MODE_TOP;
    ui.step();
    let m = ui.get::<UiMeasure>(it).min;
    // Icon, icon margin, one line, the line separation for it, the separation.
    assert_eq!(m, [text_w.max(16.0) + 4.0, 16.0 + 4.0 + fh + 2.0 + 4.0]);

    // A fixed icon size and the scale replace the texture's size.
    let s = ui.get_mut::<UiItemList>(l);
    s.fixed_icon_size = [10, 20];
    s.icon_scale = 2.0;
    ui.step();
    assert_eq!(
        ui.get::<UiMeasure>(it).min,
        [text_w.max(20.0) + 4.0, 40.0 + 4.0 + fh + 2.0 + 4.0]
    );
}

#[test]
fn select_and_deselect_follow_the_select_mode_and_emit_nothing() {
    let mut ui = UiTestApp::new();
    let (l, items) = filled(&mut ui, [100.0, 200.0], &["a", "b", "c"]);
    ui.events();
    let w = ui.registry();
    select_item(w, l, items[0], true).unwrap();
    select_item(w, l, items[1], false).unwrap();
    // Single mode keeps one.
    assert_eq!(selected_items(w, l), vec![items[1]]);
    assert_eq!(w.get::<UiItemListState>(l).unwrap().current, Some(items[1]));
    deselect_item(w, l, items[1]).unwrap();
    assert_eq!(w.get::<UiItemListState>(l).unwrap().current, None);

    w.get_mut::<UiItemList>(l).unwrap().select_mode = LIST_SELECT_MULTI;
    select_item(w, l, items[0], true).unwrap();
    select_item(w, l, items[2], false).unwrap();
    assert_eq!(selected_items(w, l), vec![items[0], items[2]]);
    // Adding to the selection leaves the current item.
    assert_eq!(w.get::<UiItemListState>(l).unwrap().current, Some(items[0]));
    deselect_item(w, l, items[0]).unwrap();
    assert_eq!(w.get::<UiItemListState>(l).unwrap().current, Some(items[0]));
    w.get_mut::<UiListItem>(items[1]).unwrap().disabled = true;
    select_item(w, l, items[1], false).unwrap();
    assert_eq!(selected_items(w, l), vec![items[2]]);
    deselect_all_items(w, l).unwrap();
    assert!(selected_items(w, l).is_empty());
    assert_eq!(w.get::<UiItemListState>(l).unwrap().current, None);
    let other = spawn(w, "control", None).unwrap();
    assert!(select_item(w, l, other, true).is_err());
    assert!(sent(&mut ui).is_empty());
}

#[test]
fn a_left_click_selects_then_clicks_and_a_double_click_activates() {
    let mut ui = UiTestApp::new();
    let (l, items) = filled(&mut ui, [100.0, 200.0], &["a", "b"]);
    ui.events();
    let p = at(&ui, items[1]);
    ui.click(p);
    assert_eq!(
        sent(&mut ui),
        vec![
            ev("item_selected", items[1], 1, 0),
            ev("item_clicked", items[1], 1, 1)
        ]
    );
    assert!(selected(&ui, items[1]));
    // The second press is a double click: no reselect, then activation.
    ui.click(p);
    assert_eq!(
        sent(&mut ui),
        vec![
            ev("item_clicked", items[1], 1, 1),
            ev("item_activated", items[1], 1, 0)
        ]
    );
    ui.get_mut::<UiItemList>(l).allow_reselect = true;
    ui.click(p);
    assert_eq!(
        sent(&mut ui),
        vec![
            ev("item_selected", items[1], 1, 0),
            ev("item_clicked", items[1], 1, 1)
        ]
    );
}

#[test]
fn the_click_position_is_the_lists_local_pointer() {
    let mut ui = UiTestApp::new();
    let (_, items) = filled(&mut ui, [100.0, 200.0], &["a"]);
    ui.events();
    ui.click([30.0, 7.0]);
    let evs = ui.events();
    let clicked = evs
        .iter()
        .find(|(e, _)| ui.kind_name(e.kind) == "item_clicked")
        .unwrap();
    assert_eq!(clicked.0.item, Some(items[0]));
    assert_eq!([clicked.0.f[0], clicked.0.f[1]], [30.0, 7.0]);
}

#[test]
fn a_press_below_the_items_is_an_empty_click() {
    let mut ui = UiTestApp::new();
    let (l, _) = filled(&mut ui, [100.0, 200.0], &["a"]);
    ui.events();
    ui.mouse_button([50.0, 150.0], MouseButton::Right, true);
    let evs = ui.events();
    let empty: Vec<_> = evs
        .iter()
        .filter(|(e, _)| ui.kind_name(e.kind) == "empty_clicked")
        .map(|(e, _)| (e.source, e.i[1], [e.f[0], e.f[1]]))
        .collect();
    assert_eq!(empty, vec![(Some(l), 2, [50.0, 150.0])]);
}

#[test]
fn other_buttons_click_without_selecting_unless_the_right_button_may_select() {
    let mut ui = UiTestApp::new();
    let (l, items) = filled(&mut ui, [100.0, 200.0], &["a", "b"]);
    ui.events();
    let p = at(&ui, items[0]);
    ui.mouse_button(p, MouseButton::Right, true);
    ui.mouse_button(p, MouseButton::Right, false);
    assert_eq!(sent(&mut ui), vec![ev("item_clicked", items[0], 0, 2)]);
    assert!(!selected(&ui, items[0]));
    ui.mouse_button(p, MouseButton::Middle, true);
    assert_eq!(sent(&mut ui), vec![ev("item_clicked", items[0], 0, 3)]);

    ui.get_mut::<UiItemList>(l).allow_rmb_select = true;
    ui.mouse_button(p, MouseButton::Right, true);
    assert_eq!(
        sent(&mut ui),
        vec![
            ev("item_selected", items[0], 0, 0),
            ev("item_clicked", items[0], 0, 2)
        ]
    );
}

#[test]
fn a_disabled_item_ignores_every_press() {
    let mut ui = UiTestApp::new();
    let (_, items) = filled(&mut ui, [100.0, 200.0], &["a"]);
    ui.get_mut::<UiListItem>(items[0]).disabled = true;
    ui.step();
    ui.events();
    let p = at(&ui, items[0]);
    ui.click(p);
    ui.mouse_button(p, MouseButton::Right, true);
    assert!(sent(&mut ui).is_empty());
    assert!(!selected(&ui, items[0]));
}

#[test]
fn multi_mode_adds_with_ctrl_removes_with_ctrl_and_ranges_with_shift() {
    let mut ui = UiTestApp::new();
    let (l, items) = filled(&mut ui, [100.0, 300.0], &["a", "b", "c", "d"]);
    ui.get_mut::<UiItemList>(l).select_mode = LIST_SELECT_MULTI;
    ui.step();
    ui.events();
    ui.click(at(&ui, items[0]));
    assert_eq!(
        sent(&mut ui),
        vec![
            ev("multi_selected", items[0], 0, 1),
            ev("item_clicked", items[0], 0, 1)
        ]
    );
    hold(&mut ui, CTRL);
    let p = at(&ui, items[2]);
    ui.mouse_button(p, MouseButton::Left, true);
    ui.mouse_button(p, MouseButton::Left, false);
    assert_eq!(
        sent(&mut ui),
        vec![
            ev("multi_selected", items[2], 2, 1),
            ev("item_clicked", items[2], 2, 1)
        ]
    );
    assert!(selected(&ui, items[0]) && selected(&ui, items[2]));
    // Ctrl on a selected item takes it out.
    let p = at(&ui, items[0]);
    ui.mouse_button(p, MouseButton::Left, true);
    assert_eq!(
        sent(&mut ui),
        vec![
            ev("multi_selected", items[0], 0, 0),
            ev("item_clicked", items[0], 0, 1)
        ]
    );
    // Shift from the current item (0) to 3: only newly selected items report, in index order.
    hold(&mut ui, SHIFT);
    ui.mouse_button(at(&ui, items[3]), MouseButton::Left, true);
    assert_eq!(
        sent(&mut ui),
        vec![
            ev("multi_selected", items[0], 0, 1),
            ev("multi_selected", items[1], 1, 1),
            ev("multi_selected", items[3], 3, 1),
            ev("item_clicked", items[3], 3, 1)
        ]
    );
    assert!(items.iter().all(|&i| selected(&ui, i)));
    assert_eq!(ui.get::<UiItemListState>(l).current, Some(items[0]));
}

#[test]
fn pressing_a_selected_item_selects_it_alone_on_release_unless_the_pointer_moves() {
    let mut ui = UiTestApp::new();
    let (l, items) = filled(&mut ui, [100.0, 300.0], &["a", "b", "c"]);
    ui.get_mut::<UiItemList>(l).select_mode = LIST_SELECT_MULTI;
    let w = ui.registry();
    select_item(w, l, items[0], false).unwrap();
    select_item(w, l, items[1], false).unwrap();
    ui.step();
    ui.events();
    let p = at(&ui, items[1]);
    ui.mouse_button(p, MouseButton::Left, true);
    assert!(sent(&mut ui).is_empty(), "the press waits for its release");
    ui.mouse_button(p, MouseButton::Left, false);
    assert_eq!(sent(&mut ui), vec![ev("multi_selected", items[1], 1, 1)]);
    assert_eq!(selected_items(ui.registry(), l), vec![items[1]]);

    // Moving between press and release keeps the selection (a drag may start from it).
    select_item(ui.registry(), l, items[2], false).unwrap();
    ui.step();
    // Far enough from the last press not to be a double click.
    let p = at(&ui, items[2]);
    ui.mouse_button(p, MouseButton::Left, true);
    ui.mouse_motion([p[0] + 1.0, p[1]]);
    ui.mouse_button([p[0] + 1.0, p[1]], MouseButton::Left, false);
    assert!(sent(&mut ui).is_empty());
    assert_eq!(selected_items(ui.registry(), l), vec![items[1], items[2]]);
}

#[test]
fn toggle_mode_flips_the_pressed_item_and_makes_it_current() {
    let mut ui = UiTestApp::new();
    let (l, items) = filled(&mut ui, [100.0, 300.0], &["a", "b"]);
    ui.get_mut::<UiItemList>(l).select_mode = LIST_SELECT_TOGGLE;
    ui.step();
    ui.events();
    ui.click(at(&ui, items[1]));
    ui.mouse_button(at(&ui, items[0]), MouseButton::Left, true);
    assert_eq!(
        sent(&mut ui),
        vec![
            ev("multi_selected", items[1], 1, 1),
            ev("item_clicked", items[1], 1, 1),
            ev("multi_selected", items[0], 0, 1),
            ev("item_clicked", items[0], 0, 1)
        ]
    );
    ui.mouse_button(at(&ui, items[0]), MouseButton::Left, false);
    ui.mouse_button(at(&ui, items[0]), MouseButton::Left, true);
    let evs = sent(&mut ui);
    assert_eq!(evs[0], ev("multi_selected", items[0], 0, 0));
    assert_eq!(ui.get::<UiItemListState>(l).current, Some(items[0]));
    assert_eq!(selected_items(ui.registry(), l), vec![items[1]]);
}

#[test]
fn arrows_move_and_select_in_single_mode_and_the_first_row_lets_focus_move_on() {
    let mut ui = UiTestApp::new();
    // Focus moves between controls under one root control.
    let top = ui.spawn("control", ui.root);
    set_size(ui.registry(), top, [300.0, 300.0], false).unwrap();
    let above = ui.spawn("button", top);
    set_size(ui.registry(), above, [50.0, 20.0], false).unwrap();
    let l = ui.spawn("item_list", top);
    let rect = UiRect {
        position: [0.0, 40.0],
        size: [100.0, 200.0],
    };
    set_rect(ui.registry(), l, rect).unwrap();
    let items: Vec<Entity> = ["a", "b", "c"].iter().map(|t| add(&mut ui, l, t)).collect();
    ui.step();
    grab_focus(ui.registry(), l).unwrap();
    ui.step();
    ui.events();
    ui.key("ArrowDown", true);
    assert_eq!(sent(&mut ui), vec![ev("item_selected", items[0], 0, 0)]);
    ui.key("ArrowDown", true);
    ui.key("ArrowDown", true);
    assert_eq!(selected_items(ui.registry(), l), vec![items[2]]);
    // The end of the list holds the focus.
    ui.key("ArrowDown", true);
    assert_eq!(selected_items(ui.registry(), l), vec![items[2]]);
    assert!(ui.state(l) & STATE_FOCUSED != 0);
    ui.events();
    ui.key("ArrowUp", true);
    ui.key("ArrowUp", true);
    assert_eq!(
        sent(&mut ui),
        vec![
            ev("item_selected", items[1], 1, 0),
            ev("item_selected", items[0], 0, 0)
        ]
    );
    // From the first row the arrow is the focus's.
    ui.key("ArrowUp", true);
    assert!(ui.state(above) & STATE_FOCUSED != 0);
}

#[test]
fn shift_arrows_select_a_range_from_the_anchor_and_ui_select_toggles() {
    let mut ui = UiTestApp::new();
    let (l, items) = filled(&mut ui, [100.0, 300.0], &["a", "b", "c", "d"]);
    ui.get_mut::<UiItemList>(l).select_mode = LIST_SELECT_MULTI;
    grab_focus(ui.registry(), l).unwrap();
    ui.step();
    ui.click(at(&ui, items[1]));
    ui.events();
    ui.key("shift+ArrowDown", true);
    ui.key("shift+ArrowDown", true);
    assert_eq!(
        sent(&mut ui),
        vec![
            ev("multi_selected", items[2], 2, 1),
            ev("multi_selected", items[3], 3, 1)
        ]
    );
    // Back up past the anchor: the far end leaves, the other side joins.
    ui.key("shift+ArrowUp", true);
    ui.key("shift+ArrowUp", true);
    ui.key("shift+ArrowUp", true);
    assert_eq!(
        sent(&mut ui),
        vec![
            ev("multi_selected", items[3], 3, 0),
            ev("multi_selected", items[2], 2, 0),
            ev("multi_selected", items[0], 0, 1)
        ]
    );
    assert_eq!(selected_items(ui.registry(), l), vec![items[0], items[1]]);
    // Releasing Shift forgets the anchor.
    ui.key("Shift", false);
    ui.key("ArrowDown", true);
    assert!(sent(&mut ui).is_empty(), "multi mode only moves the cursor");
    ui.key("Space", true);
    assert_eq!(sent(&mut ui), vec![ev("multi_selected", items[1], 1, 0)]);
    ui.key("Space", true);
    assert_eq!(sent(&mut ui), vec![ev("multi_selected", items[1], 1, 1)]);
}

#[test]
fn ui_accept_activates_the_current_item_unless_it_is_disabled() {
    let mut ui = UiTestApp::new();
    let (l, items) = filled(&mut ui, [100.0, 300.0], &["a", "b"]);
    grab_focus(ui.registry(), l).unwrap();
    select_item(ui.registry(), l, items[1], true).unwrap();
    ui.step();
    ui.events();
    ui.key("Enter", true);
    assert_eq!(sent(&mut ui), vec![ev("item_activated", items[1], 1, 0)]);
    ui.get_mut::<UiListItem>(items[1]).disabled = true;
    ui.key("Enter", true);
    assert!(sent(&mut ui).is_empty());
}

#[test]
fn typing_jumps_to_the_next_item_starting_with_the_text_and_a_repeated_letter_cycles() {
    let mut ui = UiTestApp::new();
    let (l, items) = filled(
        &mut ui,
        [100.0, 300.0],
        &["Apple", "avocado", "Banana", "apricot"],
    );
    grab_focus(ui.registry(), l).unwrap();
    ui.step();
    ui.events();
    ui.key("b", true);
    assert_eq!(sent(&mut ui), vec![ev("item_selected", items[2], 2, 0)]);
    // Typed soon after, "a" would make "ba"; after a pause it starts again: from Banana on,
    // wrapping round, ignoring case.
    ui.get_mut::<UiItemListState>(l).search_time -= 10.0;
    ui.key("a", true);
    assert_eq!(sent(&mut ui), vec![ev("item_selected", items[3], 3, 0)]);
    // "a" again does not make "aa": it cycles.
    ui.key("a", true);
    assert_eq!(sent(&mut ui), vec![ev("item_selected", items[0], 0, 0)]);
    // "av" narrows.
    ui.key("v", true);
    assert_eq!(sent(&mut ui), vec![ev("item_selected", items[1], 1, 0)]);
    // Any press clears the text.
    ui.click([50.0, 280.0]);
    ui.events();
    ui.key("b", true);
    assert_eq!(sent(&mut ui), vec![ev("item_selected", items[2], 2, 0)]);
}

#[test]
fn a_long_list_shows_its_bar_scrolls_by_the_wheel_and_follows_the_keyboard() {
    let mut ui = UiTestApp::new();
    let fh = line_height(&mut ui);
    let texts: Vec<String> = (0..30).map(|i| format!("item {i}")).collect();
    let refs: Vec<&str> = texts.iter().map(|s| s.as_str()).collect();
    let (l, items) = filled(&mut ui, [100.0, 108.0], &refs);
    let [v, h] = item_list_scroll_bars(ui.registry(), l).unwrap();
    ui.step();
    let row = (fh + 4.0).trunc();
    assert!(ui.get::<UiCanvas>(v).visible);
    assert!(!ui.get::<UiCanvas>(h).visible);
    let r = ui.get::<UiRange>(v);
    assert_eq!((r.page, r.max), (100.0, 30.0 * row as f64));
    // Items in one column end before the bar.
    let bar_w = ui.size(v)[0];
    assert_eq!(ui.size(items[0])[0], 92.0 - bar_w);
    assert_eq!(ui.position(v), [96.0 - bar_w, 4.0]);

    ui.wheel([50.0, 50.0], [0.0, -1.0]);
    assert_eq!(ui.get::<UiRange>(v).value, 12.5);
    assert_eq!(ui.get::<UiItemList>(l).scroll, [0, 12]);
    assert_eq!(ui.position(items[0])[1], 4.0 - 12.0);

    // Selecting the last item by keyboard scrolls it into view.
    grab_focus(ui.registry(), l).unwrap();
    select_item(ui.registry(), l, items[28], true).unwrap();
    ui.step();
    ui.key("ArrowDown", true);
    ui.step();
    let value = ui.get::<UiRange>(v).value;
    assert_eq!(value, 30.0 * row as f64 - 100.0);
    let y = ui.position(items[29])[1];
    assert_eq!(
        y + row,
        104.0,
        "the last item ends at the bottom of the view"
    );
}

#[test]
fn each_item_knows_whether_it_is_hovered_current_focused_or_below_a_guide() {
    let mut ui = UiTestApp::new();
    let (l, items) = filled(&mut ui, [100.0, 200.0], &["a", "b", "c"]);
    let look = |ui: &UiTestApp| -> Vec<u8> {
        items
            .iter()
            .map(|&i| ui.get::<UiListItem>(i).look)
            .collect()
    };
    // Guide lines run between rows in left icon mode.
    assert_eq!(look(&ui), vec![0, LOOK_GUIDE, LOOK_GUIDE]);
    ui.mouse_motion(at(&ui, items[0]));
    assert_eq!(look(&ui)[0], LOOK_HOVERED);
    ui.pointer_left();
    assert_eq!(look(&ui)[0], 0);

    let s = ui.get_mut::<UiItemList>(l);
    s.select_mode = LIST_SELECT_MULTI;
    s.icon_mode = ICON_MODE_TOP;
    grab_focus(ui.registry(), l).unwrap();
    ui.step();
    ui.key("ArrowDown", true);
    assert_eq!(
        look(&ui),
        vec![LOOK_CURSOR | LOOK_FOCUS, LOOK_FOCUS, LOOK_FOCUS]
    );
}

/// The renderer on the null backend and the UI module, 200² logical pixels.
fn drawing_app() -> App {
    let mut app = App::new();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 200,
            height: 200,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    app.add_module(RendererModule::new(config)).unwrap();
    app.add_module(UiModule::default()).unwrap();
    set_screen_size(&mut app.registry, [200.0; 2], 1.0);
    app
}

/// The rects of the drawn style boxes, back to front.
fn boxes(app: &mut App) -> Vec<[f32; 4]> {
    let root = screen_root(&mut app.registry).unwrap();
    let ui = UiDrawData::read(&app.registry, root);
    let prims = ui.order.iter().map(|&i| ui.prims[i as usize]);
    let boxes = prims.filter(|p| p.kind_flags & 0xff == PrimKind::StyleBox as u32);
    boxes.map(|p| p.rect).collect()
}

#[test]
fn the_panel_and_the_selected_items_box_are_drawn() {
    let mut app = drawing_app();
    let root = screen_root(&mut app.registry).unwrap();
    let w = &mut app.registry;
    let l = spawn(w, "item_list", Some(root)).unwrap();
    set_size(w, l, [100.0, 100.0], false).unwrap();
    let a = spawn(w, "list_item", Some(l)).unwrap();
    text::set_text(w, a, "a");
    let b = spawn(w, "list_item", Some(l)).unwrap();
    text::set_text(w, b, "b");
    app.update();
    assert_eq!(boxes(&mut app), vec![[0.0, 0.0, 100.0, 100.0]]);
    select_item(&mut app.registry, l, b, true).unwrap();
    app.update();
    let r = *app.registry.get::<UiRect>(b).unwrap();
    let [x, y] = r.position;
    let [bw, bh] = r.size;
    assert!(x > 0.0 && y > 0.0, "the item sits inside the panel");
    assert_eq!(
        boxes(&mut app),
        vec![[0.0, 0.0, 100.0, 100.0], [0.0, 0.0, bw, bh]]
    );
}

#[test]
fn the_api_table_selects_and_deselects() {
    use luna_abi::status::NOT_FOUND;
    use luna_ui::widgets::item_list::*;
    let mut ui = UiTestApp::new();
    let (l, items) = filled(&mut ui, [100.0, 300.0], &["a", "b"]);
    let api = ui.app.api(item_list_api::NAME).unwrap();
    let w = &mut ui.app.registry;
    let sel = |item, single| ItemListSelect {
        node: Some(l),
        item: Some(item),
        single,
    };
    item_list_api::select(&api, &mut *w, &sel(items[1], 1)).unwrap();
    assert_eq!(selected_items(w, l), vec![items[1]]);
    let all = ItemListDeselect {
        node: Some(l),
        item: None,
    };
    item_list_api::deselect(&api, &mut *w, &all).unwrap();
    assert!(selected_items(w, l).is_empty());
    let missing = item_list_api::select(&api, &mut *w, &sel(l, 1));
    assert_eq!(missing.err(), Some(NOT_FOUND));
}

/// The colours of the drawn glyphs, rounded to hundredths, runs of one colour once.
fn glyph_colors(app: &mut App) -> Vec<[f32; 4]> {
    let root = screen_root(&mut app.registry).unwrap();
    let ui = UiDrawData::read(&app.registry, root);
    let prims = ui.order.iter().map(|&i| ui.prims[i as usize]);
    let glyphs = prims.filter(|p| p.kind_flags & 0xff == PrimKind::GlyphGray as u32);
    let mut out: Vec<[f32; 4]> = glyphs
        .map(|p| unpack_color(p.c0).map(|c| (c * 100.0).round() / 100.0))
        .collect();
    out.dedup();
    out
}

#[test]
fn item_text_takes_the_lists_colour_for_its_state() {
    let mut app = drawing_app();
    let root = screen_root(&mut app.registry).unwrap();
    let w = &mut app.registry;
    let l = spawn(w, "item_list", Some(root)).unwrap();
    set_size(w, l, [100.0, 100.0], false).unwrap();
    let a = spawn(w, "list_item", Some(l)).unwrap();
    text::set_text(w, a, "a");
    app.update();
    assert_eq!(glyph_colors(&mut app), vec![[0.65, 0.65, 0.65, 1.0]]);
    select_item(&mut app.registry, l, a, true).unwrap();
    app.update();
    assert_eq!(glyph_colors(&mut app), vec![[1.0, 1.0, 1.0, 1.0]]);
    let it = app.registry.get_mut::<UiListItem>(a).unwrap();
    it.custom_fg = [1.0, 0.0, 0.0, 1.0];
    it.disabled = true;
    app.update();
    assert_eq!(glyph_colors(&mut app), vec![[1.0, 0.0, 0.0, 0.5]]);
}

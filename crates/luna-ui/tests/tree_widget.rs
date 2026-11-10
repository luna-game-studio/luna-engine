//! Trees: Godot's `test_tree.cpp` (the item model and its traversal), then the rules of
//! `scene/gui/tree.cpp` that test leaves out — rows and columns, collapse, visibility, check
//! propagation, cells and buttons, the selection modes and their events, scrolling, the mouse,
//! the keyboard, type-ahead, the labels and boxes drawn, and the API table.

use luna_app::App;
use luna_ecs::Entity;
use luna_platform::{InputEvent, Modifiers, MouseButton};
use luna_renderer::{
    Backend, PrimKind, RendererConfig, RendererModule, Target, UiDrawData, unpack_color,
};
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::range::UiRange;
use luna_ui::*;

fn tree(ui: &mut UiTestApp, size: [f32; 2]) -> Entity {
    let t = ui.spawn("tree", ui.root);
    set_size(ui.registry(), t, size, false).unwrap();
    t
}

/// A new item of `t` under `parent` (the root, or a child of it, without one) showing `text`.
fn add(ui: &mut UiTestApp, t: Entity, parent: Option<Entity>, text: &str) -> Entity {
    let e = create_tree_item(ui.registry(), t, parent, -1).unwrap();
    set_item_text(ui.registry(), e, 0, text).unwrap();
    e
}

fn item(ui: &mut UiTestApp, t: Entity) -> Entity {
    create_tree_item(ui.registry(), t, None, -1).unwrap()
}

fn kids(ui: &mut UiTestApp, e: Entity) -> Vec<Entity> {
    item_children(ui.registry(), e)
}

/// The height of one line of text in the default font, measured by an item list's item.
fn font_height(ui: &mut UiTestApp) -> f32 {
    let l = ui.spawn("item_list", ui.root);
    set_size(ui.registry(), l, [100.0, 100.0], false).unwrap();
    let it = ui.spawn("list_item", l);
    text::set_text(ui.registry(), it, "Ag");
    ui.step();
    let h = ui.get::<UiMeasure>(it).min[1] - 4.0;
    ui.registry().despawn(l);
    ui.step();
    h
}

/// A row's height in the default theme: the font's whole height and two vertical separations.
fn row_height(ui: &mut UiTestApp) -> f32 {
    font_height(ui).trunc() + 8.0
}

type Sent = (String, Option<Entity>, i64, i64);

/// The unread tree events: kind, item, `i0`, `i1`.
fn sent(ui: &mut UiTestApp) -> Vec<Sent> {
    let kinds = [
        "item_selected",
        "cell_selected",
        "multi_selected",
        "item_mouse_selected",
        "item_activated",
        "item_edited",
        "item_collapsed",
        "button_clicked",
        "column_title_clicked",
        "custom_item_clicked",
        "item_icon_double_clicked",
        "check_propagated_to_item",
        "empty_clicked",
        "nothing_selected",
    ];
    ui.events()
        .into_iter()
        .map(|(e, _)| (ui.kind_name(e.kind), e.item, e.i[0], e.i[1]))
        .filter(|e| kinds.contains(&e.0.as_str()))
        .collect()
}

fn ev(kind: &str, item: Option<Entity>, i0: i64, i1: i64) -> Sent {
    (kind.to_string(), item, i0, i1)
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

/// The middle of item `e`'s row in its tree (the tree at the screen's origin).
fn at(ui: &mut UiTestApp, e: Entity) -> [f32; 2] {
    let r = tree_item_rect(ui.registry(), e, 0, -1).unwrap();
    [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0]
}

// ---- Godot's test_tree.cpp ----

#[test]
fn create_and_remove_items() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 200.0]);
    let root = item(&mut ui, t);
    let child1 = item(&mut ui, t);
    assert_eq!(kids(&mut ui, root).len(), 1);
    let child2 = create_tree_item(ui.registry(), t, Some(root), -1).unwrap();
    assert_eq!(kids(&mut ui, root).len(), 2);
    let child3 = create_tree_item(ui.registry(), t, Some(root), 0).unwrap();
    assert_eq!(kids(&mut ui, root), vec![child3, child1, child2]);
    remove_item_child(ui.registry(), root, child3).unwrap();
    assert_eq!(kids(&mut ui, root).len(), 2);
    add_item_child(ui.registry(), root, child3).unwrap();
    assert_eq!(kids(&mut ui, root).len(), 3);
    let child4 = create_item_child(ui.registry(), root, -1).unwrap();
    assert_eq!(kids(&mut ui, root), vec![child1, child2, child3, child4]);
    assert_eq!(item_child(ui.registry(), root, -1), Some(child4));
    assert_eq!(item_tree(ui.registry(), child4), Some(t));
    assert_eq!(tree_root(ui.registry(), t), Some(root));
}

#[test]
fn clear_items() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 200.0]);
    let root = item(&mut ui, t);
    for _ in 0..10 {
        item(&mut ui, t);
    }
    assert_eq!(kids(&mut ui, root).len(), 10);
    clear_item_children(ui.registry(), root);
    assert_eq!(kids(&mut ui, root).len(), 0);
}

#[test]
fn get_last_item() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 200.0]);
    let root = item(&mut ui, t);
    let mut last = root;
    for _ in 0..10 {
        last = item(&mut ui, t);
    }
    assert_eq!(kids(&mut ui, root).len(), 10);
    assert_eq!(last_tree_item(ui.registry(), t), Some(last));
    // Nested.
    let old_last = last;
    for _ in 0..10 {
        last = create_tree_item(ui.registry(), t, Some(old_last), -1).unwrap();
    }
    assert_eq!(last_tree_item(ui.registry(), t), Some(last));
}

#[test]
fn get_last_item_after_removal() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 200.0]);
    let root = item(&mut ui, t);
    let child1 = create_tree_item(ui.registry(), t, Some(root), -1).unwrap();
    let child2 = create_tree_item(ui.registry(), t, Some(root), -1).unwrap();
    assert_eq!(kids(&mut ui, root).len(), 2);
    assert_eq!(last_tree_item(ui.registry(), t), Some(child2));
    remove_item_child(ui.registry(), root, child2).unwrap();
    assert_eq!(kids(&mut ui, root).len(), 1);
    assert_eq!(last_tree_item(ui.registry(), t), Some(child1));
    add_item_child(ui.registry(), root, child2).unwrap();
    assert_eq!(kids(&mut ui, root).len(), 2);
    assert_eq!(last_tree_item(ui.registry(), t), Some(child2));
}

/// The neighbours of `e`: next sibling, next shown, next in tree, then the previous ones.
fn around(ui: &mut UiTestApp, e: Entity, wrap: bool) -> [Option<Entity>; 6] {
    let w = ui.registry();
    [
        next_item(w, e),
        next_visible_item(w, e, wrap),
        next_in_tree(w, e, wrap),
        prev_item(w, e),
        prev_visible_item(w, e, wrap),
        prev_in_tree(w, e, wrap),
    ]
}

#[test]
fn previous_and_next_items() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 200.0]);
    let root = item(&mut ui, t);
    let child1 = item(&mut ui, t);
    let child2 = item(&mut ui, t);
    let child3 = item(&mut ui, t);
    let (r, c1, c2, c3) = (Some(root), Some(child1), Some(child2), Some(child3));
    assert_eq!(
        around(&mut ui, root, false),
        [None, c1, c1, None, None, None]
    );
    assert_eq!(around(&mut ui, child1, false), [c2, c2, c2, None, r, r]);
    assert_eq!(around(&mut ui, child2, false), [c3, c3, c3, c1, c1, c1]);
    assert_eq!(
        around(&mut ui, child3, false),
        [None, None, None, c2, c2, c2]
    );

    let nested1 = create_tree_item(ui.registry(), t, Some(child2), -1).unwrap();
    let nested2 = create_tree_item(ui.registry(), t, Some(child2), -1).unwrap();
    let nested3 = create_tree_item(ui.registry(), t, Some(child2), -1).unwrap();
    let (n1, n2, n3) = (Some(nested1), Some(nested2), Some(nested3));
    let w = ui.registry();
    assert_eq!(next_item(w, child1), c2);
    assert_eq!(next_visible_item(w, child1, false), c2);
    assert_eq!(next_in_tree(w, child1, false), c2);
    assert_eq!(next_item(w, child2), c3);
    assert_eq!(next_visible_item(w, child2, false), n1);
    assert_eq!(next_in_tree(w, child2, false), n1);
    assert_eq!(prev_item(w, child3), c2);
    assert_eq!(prev_visible_item(w, child3, false), n3);
    assert_eq!(prev_in_tree(w, child3, false), n3);
    assert_eq!(prev_in_tree(w, nested1, false), c2);
    assert_eq!(next_in_tree(w, nested1, false), n2);
    assert_eq!(next_in_tree(w, nested3, false), c3);
}

#[test]
fn previous_and_next_items_with_hide_root() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 200.0]);
    ui.get_mut::<UiTree>(t).hide_root = true;
    let root = item(&mut ui, t);
    let child1 = item(&mut ui, t);
    let child2 = item(&mut ui, t);
    let child3 = item(&mut ui, t);
    let (c1, c2, c3) = (Some(child1), Some(child2), Some(child3));
    assert_eq!(
        around(&mut ui, root, false),
        [None, c1, c1, None, None, None]
    );
    assert_eq!(
        around(&mut ui, child1, false),
        [c2, c2, c2, None, None, None]
    );
    assert_eq!(around(&mut ui, child2, false), [c3, c3, c3, c1, c1, c1]);
    assert_eq!(
        around(&mut ui, child3, false),
        [None, None, None, c2, c2, c2]
    );
}

#[test]
fn previous_and_next_items_wrapping() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 200.0]);
    let root = item(&mut ui, t);
    let child1 = item(&mut ui, t);
    let child2 = item(&mut ui, t);
    let child3 = item(&mut ui, t);
    let (r, c1, c2, c3) = (Some(root), Some(child1), Some(child2), Some(child3));
    let w = ui.registry();
    assert_eq!(next_visible_item(w, root, true), c1);
    assert_eq!(next_in_tree(w, root, true), c1);
    assert_eq!(next_visible_item(w, child1, true), c2);
    assert_eq!(next_in_tree(w, child1, true), c2);
    assert_eq!(next_visible_item(w, child2, true), c3);
    assert_eq!(next_in_tree(w, child2, true), c3);
    assert_eq!(next_visible_item(w, child3, true), r);
    assert_eq!(next_in_tree(w, child3, true), r);
    assert_eq!(prev_visible_item(w, root, true), c3);
    assert_eq!(prev_in_tree(w, root, true), c3);
    assert_eq!(prev_visible_item(w, child1, true), r);
    assert_eq!(prev_in_tree(w, child1, true), r);
    assert_eq!(prev_visible_item(w, child2, true), c1);
    assert_eq!(prev_in_tree(w, child2, true), c1);
    assert_eq!(prev_visible_item(w, child3, true), c2);
    assert_eq!(prev_in_tree(w, child3, true), c2);

    let nested1 = create_tree_item(w, t, Some(child2), -1).unwrap();
    let nested2 = create_tree_item(w, t, Some(child2), -1).unwrap();
    let nested3 = create_tree_item(w, t, Some(child2), -1).unwrap();
    let (n1, n2, n3) = (Some(nested1), Some(nested2), Some(nested3));
    assert_eq!(next_visible_item(w, child1, true), c2);
    assert_eq!(next_in_tree(w, child1, true), c2);
    assert_eq!(next_visible_item(w, child2, true), n1);
    assert_eq!(next_in_tree(w, child2, true), n1);
    assert_eq!(next_visible_item(w, nested3, true), c3);
    assert_eq!(next_in_tree(w, nested3, true), c3);
    assert_eq!(prev_visible_item(w, child3, true), n3);
    assert_eq!(prev_in_tree(w, child3, true), n3);
    assert_eq!(prev_in_tree(w, nested1, true), c2);
    assert_eq!(next_in_tree(w, nested1, true), n2);
    assert_eq!(next_in_tree(w, nested3, true), c3);
}

#[test]
fn previous_and_next_items_wrapping_with_hide_root() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 200.0]);
    ui.get_mut::<UiTree>(t).hide_root = true;
    let root = item(&mut ui, t);
    let child1 = item(&mut ui, t);
    let child2 = item(&mut ui, t);
    let child3 = item(&mut ui, t);
    let (r, c1, c2, c3) = (Some(root), Some(child1), Some(child2), Some(child3));
    let w = ui.registry();
    assert_eq!(next_visible_item(w, root, true), c1);
    assert_eq!(next_in_tree(w, root, true), c1);
    assert_eq!(next_visible_item(w, child1, true), c2);
    assert_eq!(next_in_tree(w, child1, true), c2);
    assert_eq!(next_visible_item(w, child2, true), c3);
    assert_eq!(next_in_tree(w, child2, true), c3);
    assert_eq!(next_visible_item(w, child3, true), r);
    assert_eq!(next_in_tree(w, child3, true), r);
    assert_eq!(prev_visible_item(w, root, true), c3);
    assert_eq!(prev_in_tree(w, root, true), c3);
    assert_eq!(prev_visible_item(w, child1, true), c3);
    assert_eq!(prev_in_tree(w, child1, true), c3);
    assert_eq!(prev_visible_item(w, child2, true), c1);
    assert_eq!(prev_in_tree(w, child2, true), c1);
    assert_eq!(prev_visible_item(w, child3, true), c2);
    assert_eq!(prev_in_tree(w, child3, true), c2);
}

// ---- the item model ----

#[test]
fn a_tree_starts_with_godots_defaults() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 200.0]);
    let root = item(&mut ui, t);
    ui.step();
    let c = ui.get::<UiTree>(t);
    assert_eq!(
        (c.columns, c.select_mode, c.scroll_hint_mode),
        (1, TREE_SELECT_SINGLE, TREE_HINT_DISABLED)
    );
    assert!(c.allow_search && c.enable_recursive_folding);
    assert!(c.scroll_horizontal_enabled && c.scroll_vertical_enabled);
    assert!(!c.hide_root && !c.hide_folding && !c.column_titles_visible);
    assert!(!c.allow_reselect && !c.allow_rmb_select);
    assert!(ui.get::<UiCanvas>(t).clip_contents);
    assert_eq!(ui.get::<UiFocus>(t).mode, FOCUS_ALL);
    assert_eq!(ui.get::<UiMouse>(t).filter, MOUSE_STOP);
    let r = ui.get::<UiTreeItem>(root);
    assert!(r.visible && !r.collapsed && !r.disable_folding);
    let cell = item_cell(ui.registry(), root, 0).unwrap();
    assert_eq!(cell, UiTreeCell::default());
    assert_eq!(
        (cell.min, cell.max, cell.step, cell.value),
        (0.0, 100.0, 1.0, 0.0)
    );
    assert!(cell.selectable && !cell.editable && !cell.selected);
    assert_eq!(cell.overrun, text::OVERRUN_TRIM_ELLIPSIS);
    let col = tree_columns(ui.registry(), t)[0];
    assert!(col.expand && !col.clip_content);
    assert_eq!(
        (col.expand_ratio, col.title_alignment),
        (1, text::ALIGN_H_CENTER)
    );
    assert!(item_cell(ui.registry(), root, 1).is_err(), "one column");
    // The bars are parts and hidden while everything fits.
    let [v, h] = tree_scroll_bars(ui.registry(), t).unwrap();
    assert!(!ui.get::<UiCanvas>(v).visible && !ui.get::<UiCanvas>(h).visible);
}

#[test]
fn moving_items_keeps_godots_rules() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 200.0]);
    let root = item(&mut ui, t);
    let a = item(&mut ui, t);
    let b = item(&mut ui, t);
    let a1 = create_tree_item(ui.registry(), t, Some(a), -1).unwrap();
    move_item_before(ui.registry(), b, a).unwrap();
    assert_eq!(kids(&mut ui, root), vec![b, a]);
    move_item_after(ui.registry(), b, a).unwrap();
    assert_eq!(kids(&mut ui, root), vec![a, b]);
    // Into another parent, with its subtree.
    move_item_before(ui.registry(), b, a1).unwrap();
    assert_eq!(kids(&mut ui, a), vec![b, a1]);
    assert!(
        move_item_before(ui.registry(), a, a1).is_err(),
        "into its own subtree"
    );
    assert!(
        move_item_before(ui.registry(), root, a).is_err(),
        "the root"
    );
    assert!(create_tree_item(ui.registry(), t, Some(t), -1).is_err());
}

#[test]
fn propagate_check_settles_children_then_ancestors_with_events_in_godots_order() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 200.0]);
    let root = item(&mut ui, t);
    let a = item(&mut ui, t);
    let b = item(&mut ui, t);
    let a1 = create_tree_item(ui.registry(), t, Some(a), -1).unwrap();
    let a2 = create_tree_item(ui.registry(), t, Some(a), -1).unwrap();
    ui.step();
    ui.events();
    let checked = |ui: &mut UiTestApp, e| {
        let c = item_cell(ui.registry(), e, 0).unwrap();
        (c.checked, c.indeterminate)
    };
    set_item_checked(ui.registry(), a1, 0, true).unwrap();
    propagate_check(ui.registry(), a1, 0, true).unwrap();
    let p = |e| ev("check_propagated_to_item", Some(e), 0, 0);
    assert_eq!(sent(&mut ui), vec![p(a1), p(a), p(root)]);
    assert_eq!(checked(&mut ui, a), (false, true));
    assert_eq!(checked(&mut ui, root), (false, true));
    // Checking the parent checks its children; the root stays mixed.
    set_item_checked(ui.registry(), a, 0, true).unwrap();
    propagate_check(ui.registry(), a, 0, true).unwrap();
    assert_eq!(sent(&mut ui), vec![p(a), p(a1), p(a2), p(root)]);
    assert_eq!(checked(&mut ui, a2), (true, false));
    assert_eq!(checked(&mut ui, root), (false, true));
    set_item_checked(ui.registry(), b, 0, true).unwrap();
    propagate_check(ui.registry(), b, 0, false).unwrap();
    assert!(sent(&mut ui).is_empty(), "no report asked");
    assert_eq!(checked(&mut ui, root), (true, false));
    // Unchecking everything leaves the root plain.
    set_item_checked(ui.registry(), root, 0, false).unwrap();
    propagate_check(ui.registry(), root, 0, false).unwrap();
    for e in [a, a1, a2, b, root] {
        assert_eq!(checked(&mut ui, e), (false, false));
    }
}

#[test]
fn cells_follow_godots_setters() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 200.0]);
    let e = add(&mut ui, t, None, "text");
    let w = ui.registry();
    set_item_checked(w, e, 0, true).unwrap();
    set_item_indeterminate(w, e, 0, true).unwrap();
    let c = item_cell(w, e, 0).unwrap();
    assert!(c.indeterminate && !c.checked);
    set_item_checked(w, e, 0, true).unwrap();
    let c = item_cell(w, e, 0).unwrap();
    assert!(c.checked && !c.indeterminate);
    // A new mode resets the range, the check and the text.
    set_cell_mode(w, e, 0, CELL_MODE_RANGE).unwrap();
    let c = item_cell(w, e, 0).unwrap();
    assert!(!c.checked && c.mode == CELL_MODE_RANGE);
    assert_eq!(item_text(w, e, 0).unwrap(), "");
    set_item_range(w, e, 0, 57.4).unwrap();
    assert_eq!(item_cell(w, e, 0).unwrap().value, 57.0);
    set_item_range(w, e, 0, 250.0).unwrap();
    assert_eq!(item_cell(w, e, 0).unwrap().value, 100.0);
    // Options set the range to their ids.
    set_item_text(w, e, 0, "A,B:5,C").unwrap();
    let c = item_cell(w, e, 0).unwrap();
    assert_eq!((c.min, c.max, c.step), (0.0, 5.0, 0.0));
    assert!(set_item_text(w, e, 1, "x").is_err(), "one column");
}

#[test]
fn buttons_take_ids_and_are_found_by_them() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 200.0]);
    let e = add(&mut ui, t, None, "a");
    let w = ui.registry();
    let tex = draw::spawn_texture(w, 8, 8, vec![255; 8 * 8 * 4]);
    assert_eq!(add_item_button(w, e, 0, tex, -1, false).unwrap(), 0);
    assert_eq!(add_item_button(w, e, 0, tex, 7, true).unwrap(), 1);
    let b = item_buttons(w, e, 0).unwrap();
    assert_eq!((b[0].id, b[1].id, b[1].disabled), (0, 7, true));
    assert_eq!(item_button_by_id(w, e, 0, 7), Some(1));
    erase_item_button(w, e, 0, 0).unwrap();
    assert_eq!(item_button_by_id(w, e, 0, 7), Some(0));
    assert!(erase_item_button(w, e, 0, 3).is_err());
}

// ---- rows, columns and scrolling ----

#[test]
fn rows_stack_inside_the_panel_indented_by_depth() {
    let mut ui = UiTestApp::new();
    let h = row_height(&mut ui);
    let t = tree(&mut ui, [200.0, 300.0]);
    let root = add(&mut ui, t, None, "root");
    let a = add(&mut ui, t, None, "a");
    let b = add(&mut ui, t, None, "b");
    let g = add(&mut ui, t, Some(a), "g");
    ui.step();
    for (i, e) in [root, a, g, b].into_iter().enumerate() {
        let y = 4.0 + h * i as f32;
        assert_eq!(
            tree_item_rect(ui.registry(), e, -1, -1).unwrap(),
            [0.0, y, 200.0, h]
        );
        assert_eq!(
            tree_item_rect(ui.registry(), e, 0, -1).unwrap(),
            [4.0, y, 192.0, h]
        );
    }
    // The deepest row is the widest content: its indentation of three item margins.
    assert_eq!(ui.get::<UiTree>(t).content, [48.0, 4.0 * h]);
    assert_eq!(
        tree_item_at_position(ui.registry(), t, [50.0, 5.0 + h]),
        Some(a)
    );
    assert_eq!(
        tree_item_at_position(ui.registry(), t, [50.0, 5.0 + 4.0 * h]),
        None
    );
    assert_eq!(
        tree_column_at_position(ui.registry(), t, [50.0, 5.0 + h]),
        0
    );
    // A hidden root takes no row; its children start a level up.
    ui.get_mut::<UiTree>(t).hide_root = true;
    ui.step();
    assert_eq!(tree_item_rect(ui.registry(), a, -1, -1).unwrap()[1], 4.0);
    assert!(tree_item_rect(ui.registry(), root, -1, -1).is_err());
    assert_eq!(ui.get::<UiTree>(t).content, [32.0, 3.0 * h + 4.0]);
}

#[test]
fn columns_share_the_room_left_by_their_expand_ratios() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [300.0, 200.0]);
    set_tree_columns(ui.registry(), t, 3).unwrap();
    let wide = UiTreeColumn {
        expand_ratio: 2,
        ..UiTreeColumn::default()
    };
    set_tree_column(ui.registry(), t, 1, wide).unwrap();
    let fixed = UiTreeColumn {
        expand: false,
        custom_min_width: 30,
        ..UiTreeColumn::default()
    };
    set_tree_column(ui.registry(), t, 2, fixed).unwrap();
    let root = item(&mut ui, t);
    ui.step();
    // Minimums 16 (the fold margin), 4 and 30 leave 242 of 292: a third and two thirds.
    let rect = |ui: &mut UiTestApp, c| tree_item_rect(ui.registry(), root, c, -1).unwrap();
    let (r0, r1, r2) = (rect(&mut ui, 0), rect(&mut ui, 1), rect(&mut ui, 2));
    assert_eq!([r0[0], r0[2]], [4.0, 96.0]);
    assert_eq!([r1[0], r1[2]], [100.0, 165.0]);
    assert_eq!([r2[0], r2[2]], [265.0, 30.0]);
    assert_eq!(tree_column_at_position(ui.registry(), t, [270.0, 10.0]), 2);
    let fill = UiTreeColumn {
        title_alignment: text::ALIGN_FILL,
        ..UiTreeColumn::default()
    };
    assert!(set_tree_column(ui.registry(), t, 0, fill).is_err());
}

#[test]
fn the_minimum_holds_the_bars_or_the_content_of_an_axis_that_does_not_scroll() {
    let mut ui = UiTestApp::new();
    let h = row_height(&mut ui);
    let t = tree(&mut ui, [200.0, 200.0]);
    add(&mut ui, t, None, "root");
    add(&mut ui, t, None, "a");
    ui.step();
    let [v, hb] = tree_scroll_bars(ui.registry(), t).unwrap();
    let vw = ui.get::<UiMeasure>(v).min[0];
    let hh = ui.get::<UiMeasure>(hb).min[1];
    assert_eq!(ui.get::<UiMeasure>(t).min, [8.0 + vw, 9.0 + hh]);
    ui.get_mut::<UiTree>(t).scroll_vertical_enabled = false;
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(t).min, [8.0, 9.0 + hh + 2.0 * h]);
}

#[test]
fn a_long_tree_shows_its_vertical_bar_and_scrolls_rows_into_view() {
    let mut ui = UiTestApp::new();
    let h = row_height(&mut ui);
    let t = tree(&mut ui, [200.0, 100.0]);
    ui.get_mut::<UiTree>(t).hide_root = true;
    add(&mut ui, t, None, "root");
    let items: Vec<Entity> = (0..10)
        .map(|i| add(&mut ui, t, None, &format!("{i}")))
        .collect();
    ui.step();
    let [v, hb] = tree_scroll_bars(ui.registry(), t).unwrap();
    assert!(ui.get::<UiCanvas>(v).visible && !ui.get::<UiCanvas>(hb).visible);
    let r = ui.get::<UiRange>(v);
    assert_eq!((r.max, r.page), ((10.0 * h + 4.0) as f64, 91.0));
    let vw = ui.get::<UiMeasure>(v).min[0];
    assert_eq!(ui.position(v), [196.0 - vw, 4.0]);
    // The least scroll that shows the last row, then the one that centres a row.
    scroll_to_item(ui.registry(), items[9], false).unwrap();
    ui.step();
    assert_eq!(tree_scroll(ui.registry(), t)[1], 10.0 * h - 91.0);
    scroll_to_item(ui.registry(), items[5], true).unwrap();
    ui.step();
    assert_eq!(tree_scroll(ui.registry(), t)[1], 5.0 * h - (91.0 - h) / 2.0);
    // The wheel scrolls an eighth of a page.
    set_scroll_value(&mut ui, v, 0.0);
    ui.wheel([100.0, 50.0], [0.0, -1.0]);
    assert_eq!(ui.get::<UiRange>(v).value, 91.0 / 8.0);
    assert_eq!(ui.get::<UiTree>(t).scroll[1], (91.0f32 / 8.0) as i32);
}

fn set_scroll_value(ui: &mut UiTestApp, bar: Entity, v: f64) {
    widgets::range::set_value(ui.registry(), bar, v).unwrap();
    ui.step();
}

// ---- collapse and visibility ----

#[test]
fn collapsing_hides_children_and_moves_a_cursor_inside_to_the_item() {
    let mut ui = UiTestApp::new();
    let h = row_height(&mut ui);
    let t = tree(&mut ui, [200.0, 300.0]);
    let root = add(&mut ui, t, None, "root");
    let a = add(&mut ui, t, None, "a");
    let b = add(&mut ui, t, None, "b");
    let g = add(&mut ui, t, Some(a), "g");
    select_cell(ui.registry(), g, 0).unwrap();
    ui.step();
    ui.events();
    set_item_collapsed(ui.registry(), a, true).unwrap();
    assert_eq!(
        sent(&mut ui),
        vec![
            ev("cell_selected", Some(a), 0, 0),
            ev("item_selected", Some(a), 0, 0),
            ev("item_collapsed", Some(a), 1, 0),
        ]
    );
    assert_eq!(tree_cursor(ui.registry(), t), Some((a, 0)));
    assert!(!is_cell_selected(ui.registry(), g, 0));
    ui.step();
    assert_eq!(
        tree_item_rect(ui.registry(), b, -1, -1).unwrap()[1],
        4.0 + 2.0 * h
    );
    assert!(is_any_collapsed(ui.registry(), root, false));
    // Unchanged: nothing happens.
    set_item_collapsed(ui.registry(), a, true).unwrap();
    assert!(sent(&mut ui).is_empty());
    uncollapse_item_tree(ui.registry(), g).unwrap();
    assert_eq!(sent(&mut ui), vec![ev("item_collapsed", Some(a), 0, 0)]);
    set_item_collapsed_recursive(ui.registry(), root, true).unwrap();
    let folded: Vec<Sent> = sent(&mut ui)
        .into_iter()
        .filter(|e| e.0 == "item_collapsed")
        .collect();
    let all = [root, a, g, b].map(|e| ev("item_collapsed", Some(e), 1, 0));
    assert_eq!(folded, all.to_vec());
}

#[test]
fn hiding_an_item_hides_its_subtree_and_deselects_it() {
    let mut ui = UiTestApp::new();
    let h = row_height(&mut ui);
    let t = tree(&mut ui, [200.0, 300.0]);
    add(&mut ui, t, None, "root");
    let a = add(&mut ui, t, None, "a");
    let b = add(&mut ui, t, None, "b");
    let g = add(&mut ui, t, Some(a), "g");
    select_cell(ui.registry(), a, 0).unwrap();
    ui.step();
    ui.events();
    set_item_visible(ui.registry(), a, false).unwrap();
    assert!(sent(&mut ui).is_empty());
    assert!(!is_cell_selected(ui.registry(), a, 0));
    assert_eq!(tree_cursor(ui.registry(), t), None);
    assert!(!item_visible_in_tree(ui.registry(), g));
    ui.step();
    assert_eq!(
        tree_item_rect(ui.registry(), b, -1, -1).unwrap()[1],
        4.0 + h
    );
    assert_eq!(
        next_visible_item(ui.registry(), b, true),
        tree_root(ui.registry(), t)
    );
}

// ---- selection ----

#[test]
fn single_mode_selects_one_cell_with_cell_selected_then_item_selected() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    let root = add(&mut ui, t, None, "root");
    let a = add(&mut ui, t, None, "a");
    ui.step();
    ui.events();
    select_cell(ui.registry(), a, 0).unwrap();
    assert_eq!(
        sent(&mut ui),
        vec![
            ev("cell_selected", Some(a), 0, 0),
            ev("item_selected", Some(a), 0, 0)
        ]
    );
    select_cell(ui.registry(), root, 0).unwrap();
    assert!(!is_cell_selected(ui.registry(), a, 0) && is_cell_selected(ui.registry(), root, 0));
    assert_eq!(tree_cursor(ui.registry(), t), Some((root, 0)));
    ui.events();
    // Selecting it again says nothing, unless reselecting is allowed.
    select_cell(ui.registry(), root, 0).unwrap();
    assert!(sent(&mut ui).is_empty());
    ui.get_mut::<UiTree>(t).allow_reselect = true;
    select_cell(ui.registry(), root, 0).unwrap();
    assert_eq!(sent(&mut ui).len(), 2);
    // A cell that cannot be selected is not.
    let mut c = item_cell(ui.registry(), a, 0).unwrap();
    c.selectable = false;
    set_item_cell(ui.registry(), a, 0, c).unwrap();
    select_cell(ui.registry(), a, 0).unwrap();
    assert!(!is_cell_selected(ui.registry(), a, 0));
    deselect_cell(ui.registry(), root, 0).unwrap();
    assert_eq!(tree_cursor(ui.registry(), t), None);
}

#[test]
fn row_mode_selects_every_cell_of_the_row_with_one_item_selected() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    set_tree_columns(ui.registry(), t, 2).unwrap();
    ui.get_mut::<UiTree>(t).select_mode = TREE_SELECT_ROW;
    let root = add(&mut ui, t, None, "root");
    let a = add(&mut ui, t, None, "a");
    ui.step();
    ui.events();
    select_cell(ui.registry(), a, 1).unwrap();
    assert_eq!(sent(&mut ui), vec![ev("item_selected", Some(a), 1, 0)]);
    assert!(is_cell_selected(ui.registry(), a, 0) && is_cell_selected(ui.registry(), a, 1));
    assert_eq!(tree_cursor(ui.registry(), t), Some((a, 1)));
    select_cell(ui.registry(), root, 0).unwrap();
    assert!(!is_cell_selected(ui.registry(), a, 0) && !is_cell_selected(ui.registry(), a, 1));
    deselect_cell(ui.registry(), root, 0).unwrap();
    assert!(!is_cell_selected(ui.registry(), root, 1));
    assert_eq!(tree_cursor(ui.registry(), t), None);
}

#[test]
fn multi_mode_adds_silently_and_set_selected_reports_what_it_deselects() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    ui.get_mut::<UiTree>(t).select_mode = TREE_SELECT_MULTI;
    add(&mut ui, t, None, "root");
    let a = add(&mut ui, t, None, "a");
    let b = add(&mut ui, t, None, "b");
    ui.step();
    ui.events();
    select_cell(ui.registry(), a, 0).unwrap();
    select_cell(ui.registry(), b, 0).unwrap();
    assert!(sent(&mut ui).is_empty());
    assert_eq!(tree_cursor(ui.registry(), t), Some((b, 0)));
    assert_eq!(next_selected(ui.registry(), t, None), Some(a));
    assert_eq!(next_selected(ui.registry(), t, Some(a)), Some(b));
    set_selected_cell(ui.registry(), a, 0).unwrap();
    assert_eq!(
        sent(&mut ui),
        vec![
            ev("cell_selected", Some(a), 0, 0),
            ev("multi_selected", Some(b), 0, 0)
        ]
    );
    // Deselecting moves the cursor there.
    deselect_cell(ui.registry(), b, 0).unwrap();
    assert_eq!(tree_cursor(ui.registry(), t), Some((b, 0)));
    deselect_all_cells(ui.registry(), t).unwrap();
    assert_eq!(next_selected(ui.registry(), t, None), None);
    assert_eq!(tree_cursor(ui.registry(), t), None);
}

// ---- the mouse ----

#[test]
fn a_click_selects_the_cell_and_reports_the_mouse_selection() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    add(&mut ui, t, None, "root");
    let a = add(&mut ui, t, None, "a");
    ui.step();
    ui.events();
    let p = at(&mut ui, a);
    ui.click(p);
    assert_eq!(
        sent(&mut ui),
        vec![
            ev("cell_selected", Some(a), 0, 0),
            ev("item_selected", Some(a), 0, 0),
            ev("item_mouse_selected", Some(a), 0, 1)
        ]
    );
    assert_eq!(tree_cursor(ui.registry(), t), Some((a, 0)));
    // A right click reports without selecting unless allowed.
    let root = tree_root(ui.registry(), t).unwrap();
    let pr = at(&mut ui, root);
    ui.mouse_button(pr, MouseButton::Right, true);
    ui.mouse_button(pr, MouseButton::Right, false);
    assert!(sent(&mut ui).is_empty());
    ui.get_mut::<UiTree>(t).allow_rmb_select = true;
    ui.mouse_button(pr, MouseButton::Right, true);
    ui.mouse_button(pr, MouseButton::Right, false);
    let kinds: Vec<String> = sent(&mut ui).into_iter().map(|e| e.0).collect();
    assert_eq!(
        kinds,
        ["cell_selected", "item_selected", "item_mouse_selected"]
    );
}

#[test]
fn a_click_left_of_the_content_folds_and_shift_folds_the_branch() {
    let mut ui = UiTestApp::new();
    let h = row_height(&mut ui);
    let t = tree(&mut ui, [200.0, 300.0]);
    let root = add(&mut ui, t, None, "root");
    let a = add(&mut ui, t, None, "a");
    let g = add(&mut ui, t, Some(a), "g");
    ui.step();
    ui.events();
    ui.click([10.0, 4.0 + h / 2.0]);
    assert_eq!(sent(&mut ui), vec![ev("item_collapsed", Some(root), 1, 0)]);
    // A click elsewhere between two on the arrow keeps them from making a double click.
    let away = [100.0, 250.0];
    ui.click(away);
    ui.events();
    ui.click([10.0, 4.0 + h / 2.0]);
    assert_eq!(sent(&mut ui), vec![ev("item_collapsed", Some(root), 0, 0)]);
    ui.click(away);
    ui.events();
    hold(&mut ui, SHIFT);
    ui.click([10.0, 4.0 + h / 2.0]);
    let folded = [root, a, g].map(|e| ev("item_collapsed", Some(e), 1, 0));
    assert_eq!(sent(&mut ui), folded.to_vec());
}

#[test]
fn a_click_below_the_rows_is_empty_and_selects_nothing() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    add(&mut ui, t, None, "root");
    ui.step();
    ui.events();
    ui.click([100.0, 250.0]);
    assert_eq!(
        sent(&mut ui),
        vec![
            ev("empty_clicked", None, 0, 1),
            ev("nothing_selected", None, 0, 0)
        ]
    );
    // With Shift held nothing is deselected.
    hold(&mut ui, SHIFT);
    ui.click([100.0, 250.0]);
    assert_eq!(sent(&mut ui), vec![ev("empty_clicked", None, 0, 1)]);
}

#[test]
fn a_double_click_activates_a_cell_that_does_not_edit() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    add(&mut ui, t, None, "root");
    let a = add(&mut ui, t, None, "a");
    ui.step();
    let p = at(&mut ui, a);
    ui.click(p);
    ui.events();
    ui.click(p);
    assert_eq!(
        sent(&mut ui),
        vec![
            ev("item_icon_double_clicked", Some(a), 0, 0),
            ev("item_activated", Some(a), 0, 0)
        ]
    );
}

#[test]
fn ctrl_and_shift_clicks_build_a_multiple_selection() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    ui.get_mut::<UiTree>(t).select_mode = TREE_SELECT_MULTI;
    ui.get_mut::<UiTree>(t).hide_root = true;
    add(&mut ui, t, None, "root");
    let items: Vec<Entity> = ["a", "b", "c", "d"]
        .iter()
        .map(|s| add(&mut ui, t, None, s))
        .collect();
    ui.step();
    ui.events();
    let p: Vec<[f32; 2]> = items.iter().map(|&e| at(&mut ui, e)).collect();
    ui.click(p[0]);
    let s = |e: Entity, on| ev("multi_selected", Some(e), 0, on);
    let mouse = |e: Entity| ev("item_mouse_selected", Some(e), 0, 1);
    assert_eq!(
        sent(&mut ui),
        vec![
            ev("cell_selected", Some(items[0]), 0, 0),
            s(items[0], 1),
            mouse(items[0])
        ]
    );
    hold(&mut ui, CTRL);
    ui.click(p[2]);
    assert_eq!(sent(&mut ui), vec![s(items[2], 1), mouse(items[2])]);
    ui.click(p[0]);
    assert_eq!(sent(&mut ui), vec![s(items[0], 0)]);
    hold(&mut ui, SHIFT);
    // From the cursor (moved to `a` by its deselection) to `d`.
    ui.click(p[3]);
    assert_eq!(
        sent(&mut ui),
        vec![
            s(items[0], 1),
            s(items[1], 1),
            s(items[3], 1),
            mouse(items[3])
        ]
    );
    hold(&mut ui, Modifiers::default());
    // With several selected, a press waits for its release to select one alone.
    ui.mouse_button(p[1], MouseButton::Left, true);
    assert!(is_cell_selected(ui.registry(), items[3], 0));
    ui.mouse_button(p[1], MouseButton::Left, false);
    let left: Vec<bool> = items
        .iter()
        .map(|&e| is_cell_selected(ui.registry(), e, 0))
        .collect();
    assert_eq!(left, [false, true, false, false]);
}

#[test]
fn a_cell_button_reports_its_id_when_released_over_it() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    let root = add(&mut ui, t, None, "root");
    let tex = draw::spawn_texture(ui.registry(), 8, 8, vec![255; 8 * 8 * 4]);
    add_item_button(ui.registry(), root, 0, tex, 5, false).unwrap();
    add_item_button(ui.registry(), root, 0, tex, 6, true).unwrap();
    ui.step();
    ui.events();
    let r = tree_item_rect(ui.registry(), root, 0, 0).unwrap();
    let p = [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
    assert_eq!(tree_button_id_at_position(ui.registry(), t, p), 5);
    ui.mouse_motion(p);
    assert_eq!(ui.get::<UiTreeState>(t).hovered_button, 0);
    ui.click(p);
    assert_eq!(sent(&mut ui), vec![ev("button_clicked", Some(root), 0, 5)]);
    // Released elsewhere: no click; a disabled button takes no press.
    ui.mouse_button(p, MouseButton::Left, true);
    ui.mouse_button([10.0, 250.0], MouseButton::Left, false);
    assert!(sent(&mut ui).iter().all(|e| e.0 != "button_clicked"));
    let r = tree_item_rect(ui.registry(), root, 0, 1).unwrap();
    ui.click([r[0] + r[2] / 2.0, r[1] + r[3] / 2.0]);
    assert!(sent(&mut ui).iter().all(|e| e.0 != "button_clicked"));
}

#[test]
fn a_release_over_a_column_title_reports_the_column() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    set_tree_columns(ui.registry(), t, 2).unwrap();
    ui.get_mut::<UiTree>(t).column_titles_visible = true;
    set_column_title(ui.registry(), t, 0, "Name").unwrap();
    set_column_title(ui.registry(), t, 1, "Size").unwrap();
    let root = add(&mut ui, t, None, "root");
    ui.step();
    ui.events();
    let th = ui.get::<UiTree>(t).title_height;
    assert!(th > 0.0);
    let x1 = tree_item_rect(ui.registry(), root, 1, -1).unwrap()[0];
    ui.click([x1 + 5.0, 4.0 + th / 2.0]);
    assert_eq!(sent(&mut ui), vec![ev("column_title_clicked", None, 1, 1)]);
    // The rows start below the titles.
    assert_eq!(
        tree_item_rect(ui.registry(), root, -1, -1).unwrap()[1],
        4.0 + th
    );
}

#[test]
fn a_click_on_an_editable_check_cell_toggles_it() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    let root = add(&mut ui, t, None, "root");
    set_cell_mode(ui.registry(), root, 0, CELL_MODE_CHECK).unwrap();
    let mut c = item_cell(ui.registry(), root, 0).unwrap();
    c.editable = true;
    set_item_cell(ui.registry(), root, 0, c).unwrap();
    ui.step();
    ui.events();
    let p = at(&mut ui, root);
    ui.click(p);
    assert!(item_cell(ui.registry(), root, 0).unwrap().checked);
    let kinds: Vec<String> = sent(&mut ui).into_iter().map(|e| e.0).collect();
    assert_eq!(
        kinds,
        [
            "cell_selected",
            "item_selected",
            "item_mouse_selected",
            "item_edited",
            "custom_item_clicked"
        ]
    );
}

// ---- the keyboard ----

#[test]
fn arrows_move_the_cursor_and_fold_and_ui_accept_activates() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    let root = add(&mut ui, t, None, "root");
    let a = add(&mut ui, t, None, "a");
    let b = add(&mut ui, t, None, "b");
    let a1 = add(&mut ui, t, Some(a), "a1");
    set_item_collapsed(ui.registry(), a, true).unwrap();
    ui.step();
    grab_focus(ui.registry(), t).unwrap();
    ui.step();
    ui.events();
    let sel = |e: Entity| {
        vec![
            ev("cell_selected", Some(e), 0, 0),
            ev("item_selected", Some(e), 0, 0),
        ]
    };
    ui.key("ArrowDown", true);
    assert_eq!(sent(&mut ui), sel(root));
    ui.key("ArrowDown", true);
    assert_eq!(sent(&mut ui), sel(a));
    // Right unfolds, then steps into the children.
    ui.key("ArrowRight", true);
    assert_eq!(sent(&mut ui), vec![ev("item_collapsed", Some(a), 0, 0)]);
    ui.key("ArrowRight", true);
    assert_eq!(sent(&mut ui), sel(a1));
    // Left goes to the parent, then folds it.
    ui.key("ArrowLeft", true);
    assert_eq!(sent(&mut ui), sel(a));
    ui.key("ArrowLeft", true);
    assert_eq!(sent(&mut ui), vec![ev("item_collapsed", Some(a), 1, 0)]);
    ui.key("ArrowDown", true);
    assert_eq!(sent(&mut ui), sel(b));
    ui.key("Enter", true);
    assert_eq!(sent(&mut ui), vec![ev("item_activated", Some(b), 0, 0)]);
    ui.key("PageUp", true);
    assert_eq!(sent(&mut ui), sel(root));
}

#[test]
fn ui_accept_toggles_an_editable_check_cell() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    let root = add(&mut ui, t, None, "root");
    let mut c = item_cell(ui.registry(), root, 0).unwrap();
    c.mode = CELL_MODE_CHECK;
    c.editable = true;
    set_item_cell(ui.registry(), root, 0, c).unwrap();
    select_cell(ui.registry(), root, 0).unwrap();
    grab_focus(ui.registry(), t).unwrap();
    ui.step();
    ui.events();
    ui.key("Enter", true);
    assert_eq!(sent(&mut ui), vec![ev("item_edited", Some(root), 0, 0)]);
    assert!(item_cell(ui.registry(), root, 0).unwrap().checked);
}

#[test]
fn shift_arrows_select_a_range_from_the_anchor_and_ui_select_toggles() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    ui.get_mut::<UiTree>(t).select_mode = TREE_SELECT_MULTI;
    ui.get_mut::<UiTree>(t).hide_root = true;
    add(&mut ui, t, None, "root");
    let items: Vec<Entity> = ["a", "b", "c", "d"]
        .iter()
        .map(|s| add(&mut ui, t, None, s))
        .collect();
    ui.step();
    grab_focus(ui.registry(), t).unwrap();
    let p = at(&mut ui, items[1]);
    ui.click(p);
    ui.events();
    let s = |e: Entity, on| ev("multi_selected", Some(e), 0, on);
    ui.key("shift+ArrowDown", true);
    ui.key("shift+ArrowDown", true);
    assert_eq!(sent(&mut ui), vec![s(items[2], 1), s(items[3], 1)]);
    ui.key("shift+ArrowUp", true);
    ui.key("shift+ArrowUp", true);
    ui.key("shift+ArrowUp", true);
    assert_eq!(
        sent(&mut ui),
        vec![s(items[3], 0), s(items[2], 0), s(items[0], 1)]
    );
    ui.key("Shift", false);
    // Without Shift the arrows only move the cursor.
    ui.key("ArrowDown", true);
    assert_eq!(
        sent(&mut ui),
        vec![ev("cell_selected", Some(items[1]), 0, 0)]
    );
    ui.key("Space", true);
    assert_eq!(sent(&mut ui), vec![s(items[1], 0)]);
    ui.key("Space", true);
    assert_eq!(sent(&mut ui), vec![s(items[1], 1)]);
}

#[test]
fn typing_moves_to_the_next_item_starting_with_the_text() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    ui.get_mut::<UiTree>(t).hide_root = true;
    add(&mut ui, t, None, "root");
    let items: Vec<Entity> = ["Apple", "avocado", "Banana", "apricot"]
        .iter()
        .map(|s| add(&mut ui, t, None, s))
        .collect();
    ui.step();
    grab_focus(ui.registry(), t).unwrap();
    ui.step();
    ui.events();
    let sel = |e: Entity| {
        vec![
            ev("cell_selected", Some(e), 0, 0),
            ev("item_selected", Some(e), 0, 0),
        ]
    };
    ui.key("b", true);
    assert_eq!(sent(&mut ui), sel(items[2]));
    ui.get_mut::<UiTreeState>(t).search_time -= 10.0;
    ui.key("a", true);
    assert_eq!(sent(&mut ui), sel(items[3]));
    // A repeated letter cycles, wrapping round and ignoring case.
    ui.key("a", true);
    assert_eq!(sent(&mut ui), sel(items[0]));
    ui.key("v", true);
    assert_eq!(sent(&mut ui), sel(items[1]));
}

// ---- labels and drawing ----

/// The shown cell labels of tree `t`: text and position in the content part.
fn cell_labels(ui: &mut UiTestApp, t: Entity) -> Vec<(String, [f32; 2])> {
    let c = tree_content_part(ui.registry(), t).unwrap();
    let kids = ui.app.registry.children(c).collect::<Vec<_>>();
    let shown: Vec<Entity> = kids
        .into_iter()
        .filter(|&k| ui.get::<UiCanvas>(k).visible)
        .collect();
    shown
        .into_iter()
        .map(|k| (text::text(ui.registry(), k), ui.position(k)))
        .collect()
}

#[test]
fn each_shown_cell_text_is_a_label_part_placed_after_the_indentation() {
    let mut ui = UiTestApp::new();
    let h = row_height(&mut ui);
    let fh = font_height(&mut ui);
    let t = tree(&mut ui, [200.0, 300.0]);
    add(&mut ui, t, None, "root");
    let a = add(&mut ui, t, None, "a");
    let r = add(&mut ui, t, None, "");
    set_cell_mode(ui.registry(), r, 0, CELL_MODE_RANGE).unwrap();
    set_item_text(ui.registry(), r, 0, "A,B:5,C").unwrap();
    set_item_range(ui.registry(), r, 0, 5.0).unwrap();
    ui.step();
    let ty = ((h - fh) * 0.5).floor();
    let labels = cell_labels(&mut ui, t);
    assert_eq!(labels[0], ("root".to_string(), [20.0, 4.0 + ty]));
    assert_eq!(labels[1], ("a".to_string(), [36.0, 4.0 + h + ty]));
    assert_eq!(
        labels.len(),
        2,
        "a range cell shows its options only while editable"
    );
    let mut c = item_cell(ui.registry(), r, 0).unwrap();
    c.editable = true;
    set_item_cell(ui.registry(), r, 0, c).unwrap();
    ui.step();
    assert_eq!(cell_labels(&mut ui, t)[2].0, "B");
    // A numeric range shows its value with the step's decimals.
    set_item_text(ui.registry(), r, 0, "").unwrap();
    let c = UiTreeCell {
        mode: CELL_MODE_RANGE,
        step: 0.1,
        value: 2.5,
        ..UiTreeCell::default()
    };
    set_item_cell(ui.registry(), r, 0, c).unwrap();
    ui.step();
    assert_eq!(cell_labels(&mut ui, t)[2].0, "2.5");
    // Selecting `a` gives its label the selected colour.
    select_cell(ui.registry(), a, 0).unwrap();
    ui.step();
    let part = tree_content_part(ui.registry(), t).unwrap();
    let kids: Vec<Entity> = ui.app.registry.children(part).collect();
    assert_eq!(ui.get::<UiTreeText>(kids[1]).color, [1.0; 4]);
    assert_eq!(ui.get::<UiTreeText>(kids[0]).color, [0.7, 0.7, 0.7, 1.0]);
}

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
fn the_panel_then_the_selected_cell_box_draw_under_the_text_in_the_cells_colour() {
    let mut app = drawing_app();
    let root = screen_root(&mut app.registry).unwrap();
    let w = &mut app.registry;
    let t = spawn(w, "tree", Some(root)).unwrap();
    set_size(w, t, [200.0, 200.0], false).unwrap();
    let r = create_tree_item(w, t, None, -1).unwrap();
    set_item_text(w, r, 0, "r").unwrap();
    let a = create_tree_item(w, t, None, -1).unwrap();
    set_item_text(w, a, 0, "a").unwrap();
    app.update();
    assert_eq!(boxes(&mut app), vec![[0.0, 0.0, 200.0, 200.0]]);
    assert_eq!(glyph_colors(&mut app), vec![[0.7, 0.7, 0.7, 1.0]]);
    select_cell(&mut app.registry, a, 0).unwrap();
    app.update();
    let h = tree_item_rect(&app.registry, a, -1, -1).unwrap();
    // The cell's box starts after the fold margin of its depth: two item margins.
    assert_eq!(
        boxes(&mut app),
        vec![[0.0, 0.0, 200.0, 200.0], [36.0, h[1], 160.0, h[3]]]
    );
    assert_eq!(
        glyph_colors(&mut app),
        vec![[0.7, 0.7, 0.7, 1.0], [1.0, 1.0, 1.0, 1.0]]
    );
}

// ---- the API table ----

#[test]
fn the_api_table_creates_selects_folds_and_checks_items() {
    use luna_abi::status::NOT_FOUND;
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    ui.step();
    let api = ui.app.api(tree_api::NAME).unwrap();
    let w = &mut ui.app.registry;
    let create = |parent| TreeCreateItem {
        node: Some(t),
        parent,
        index: -1,
    };
    let root = tree_api::create_item(&api, &mut *w, &create(None))
        .unwrap()
        .item
        .unwrap();
    let a = tree_api::create_item(&api, &mut *w, &create(Some(root)))
        .unwrap()
        .item
        .unwrap();
    assert_eq!(item_children(w, root), vec![a]);
    let sel = TreeSelect {
        node: Some(t),
        item: Some(a),
        column: 0,
        add: 0,
    };
    tree_api::select(&api, &mut *w, &sel).unwrap();
    assert_eq!(tree_cursor(w, t), Some((a, 0)));
    let fold = TreeCollapse {
        item: Some(root),
        collapsed: 1,
        recursive: 0,
    };
    tree_api::set_collapsed(&api, &mut *w, &fold).unwrap();
    assert!(w.get::<UiTreeItem>(root).unwrap().collapsed);
    set_item_checked(w, a, 0, true).unwrap();
    let check = TreeCheck {
        item: Some(a),
        column: 0,
        report: 0,
    };
    tree_api::propagate_check(&api, &mut *w, &check).unwrap();
    assert!(item_cell(w, root, 0).unwrap().checked);
    let none = TreeSelect {
        node: Some(t),
        item: None,
        column: 0,
        add: 0,
    };
    tree_api::select(&api, &mut *w, &none).unwrap();
    assert_eq!(tree_cursor(w, t), None);
    let to = TreeScrollTo {
        item: Some(t),
        center: 0,
    };
    assert_eq!(
        tree_api::scroll_to_item(&api, &mut *w, &to).err(),
        Some(NOT_FOUND)
    );
    let bad = TreeSelect { column: 3, ..sel };
    assert_eq!(tree_api::select(&api, &mut *w, &bad).err(), Some(NOT_FOUND));
}

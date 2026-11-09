//! Tree editing (Godot's `tree.cpp` editing rules; its tests have none): inline editors over a
//! cell (a line edit, a text edit, a line edit with a slider, an option menu), their commit and
//! cancel, the spinner of numeric ranges, custom cells, and drag and drop onto rows: drop
//! sections, the drop indicator, unfolding while a drag rests and scrolling at the edges.

use luna_ecs::Entity;
use luna_platform::{InputEvent, MouseButton};
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::range::UiRange;
use luna_ui::*;

fn tree(ui: &mut UiTestApp, size: [f32; 2]) -> Entity {
    let t = ui.spawn("tree", ui.root);
    set_size(ui.world(), t, size, false).unwrap();
    t
}

fn add(ui: &mut UiTestApp, t: Entity, parent: Option<Entity>, text: &str) -> Entity {
    let e = create_tree_item(ui.world(), t, parent, -1).unwrap();
    set_item_text(ui.world(), e, 0, text).unwrap();
    e
}

/// Makes cell `col` of `e` editable in `mode`.
fn editable(ui: &mut UiTestApp, e: Entity, col: i32, mode: u8) {
    set_cell_mode(ui.world(), e, col, mode).unwrap();
    let mut c = item_cell(ui.world(), e, col).unwrap();
    c.editable = true;
    set_item_cell(ui.world(), e, col, c).unwrap();
}

type Sent = (String, Option<Entity>, i64, i64);

/// The unread tree events: kind, item, `i0`, `i1`.
fn sent(ui: &mut UiTestApp) -> Vec<Sent> {
    let kinds = [
        "item_selected",
        "cell_selected",
        "item_edited",
        "custom_item_clicked",
        "custom_popup_edited",
        "item_activated",
        "item_collapsed",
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

fn center(r: [f32; 4]) -> [f32; 2] {
    [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0]
}

fn shown(ui: &mut UiTestApp, w: Entity) -> bool {
    ui.get::<UiCanvas>(w).visible
}

// ---- editors ----

#[test]
fn edit_selected_opens_a_line_editor_over_the_cell_and_enter_commits() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    let root = add(&mut ui, t, None, "root");
    editable(&mut ui, root, 0, CELL_MODE_STRING);
    set_item_text(ui.world(), root, 0, "root").unwrap();
    select_cell(ui.world(), root, 0).unwrap();
    ui.step();
    ui.events();
    assert!(edit_selected(ui.world(), t).unwrap());
    ui.step();
    let w = tree_editor(ui.world(), t).expect("the editor shows");
    assert!(shown(&mut ui, w));
    let ed = ui.get::<UiTreeEditor>(w);
    assert_eq!((ed.item, ed.column), (Some(root), 0));
    let line = ed.line.unwrap();
    assert_eq!(text::text(ui.world(), line), "root");
    assert!(ui.get::<UiCanvas>(line).visible);
    // Over the cell: from its start after the indentation, as wide, centred on the row.
    let cell = tree_item_rect(ui.world(), root, 0, -1).unwrap();
    let win = ui.get::<UiWindow>(w);
    assert_eq!(win.position[0], cell[0] + 16.0);
    assert_eq!(win.size[0], cell[2] - 16.0);
    let mid = win.position[1] + win.size[1] / 2.0;
    assert!(
        (mid - (cell[1] + cell[3] / 2.0)).abs() <= 1.0,
        "{mid} {cell:?}"
    );
    // The text is selected: typing replaces it; Enter commits.
    ui.text("new");
    assert_eq!(text::text(ui.world(), line), "new");
    ui.key("Enter", true);
    ui.step();
    assert_eq!(item_text(ui.world(), root, 0).unwrap(), "new");
    assert_eq!(sent(&mut ui), vec![ev("item_edited", Some(root), 0, 0)]);
    assert!(!shown(&mut ui, w));
    assert_eq!(focus_owner(&ui.app.world, ui.root), Some(t));
}

#[test]
fn escape_cancels_an_edit_and_a_click_elsewhere_commits_it() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    let root = add(&mut ui, t, None, "root");
    let a = add(&mut ui, t, None, "a");
    editable(&mut ui, root, 0, CELL_MODE_STRING);
    set_item_text(ui.world(), root, 0, "root").unwrap();
    select_cell(ui.world(), root, 0).unwrap();
    ui.step();
    edit_selected(ui.world(), t).unwrap();
    ui.step();
    ui.text("gone");
    ui.key("Escape", true);
    ui.step();
    let w = tree_editor(ui.world(), t).unwrap();
    assert!(!shown(&mut ui, w));
    assert_eq!(item_text(ui.world(), root, 0).unwrap(), "root");
    assert!(sent(&mut ui).iter().all(|e| e.0 != "item_edited"));
    // Clicking another row closes the editor and keeps what was typed.
    edit_selected(ui.world(), t).unwrap();
    ui.step();
    ui.text("kept");
    ui.events();
    let p = center(tree_item_rect(ui.world(), a, 0, -1).unwrap());
    ui.click(p);
    ui.step();
    assert!(!shown(&mut ui, w));
    assert_eq!(item_text(ui.world(), root, 0).unwrap(), "kept");
    let kinds: Vec<String> = sent(&mut ui).into_iter().map(|e| e.0).collect();
    assert!(kinds.contains(&"item_edited".to_string()), "{kinds:?}");
    assert_eq!(tree_cursor(ui.world(), t), Some((a, 0)));
}

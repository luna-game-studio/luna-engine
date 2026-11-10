//! Tree editing (Godot's `tree.cpp` editing rules; its tests have none): inline editors over a
//! cell (a line edit, a text edit, a line edit with a slider, an option menu), their commit and
//! cancel, the spinner of numeric ranges, custom cells, and drag and drop onto rows: drop
//! sections, the drop indicator, unfolding while a drag rests and scrolling at the edges.

use luna_ecs::Entity;
use luna_platform::MouseButton;
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::range::UiRange;
use luna_ui::*;

fn tree(ui: &mut UiTestApp, size: [f32; 2]) -> Entity {
    let t = ui.spawn("tree", ui.root);
    set_size(ui.registry(), t, size, false).unwrap();
    t
}

fn add(ui: &mut UiTestApp, t: Entity, parent: Option<Entity>, text: &str) -> Entity {
    let e = create_tree_item(ui.registry(), t, parent, -1).unwrap();
    set_item_text(ui.registry(), e, 0, text).unwrap();
    e
}

/// Makes cell `col` of `e` editable in `mode`.
fn editable(ui: &mut UiTestApp, e: Entity, col: i32, mode: u8) {
    set_cell_mode(ui.registry(), e, col, mode).unwrap();
    let mut c = item_cell(ui.registry(), e, col).unwrap();
    c.editable = true;
    set_item_cell(ui.registry(), e, col, c).unwrap();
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
    set_item_text(ui.registry(), root, 0, "root").unwrap();
    select_cell(ui.registry(), root, 0).unwrap();
    ui.step();
    ui.events();
    assert!(edit_selected(ui.registry(), t).unwrap());
    ui.step();
    let w = tree_editor(ui.registry(), t).expect("the editor shows");
    assert!(shown(&mut ui, w));
    let ed = ui.get::<UiTreeEditor>(w);
    assert_eq!((ed.item, ed.column), (Some(root), 0));
    let line = ed.line.unwrap();
    assert_eq!(text::text(ui.registry(), line), "root");
    assert!(ui.get::<UiCanvas>(line).visible);
    // Over the cell: from its start after the indentation, as wide, centred on the row.
    let cell = tree_item_rect(ui.registry(), root, 0, -1).unwrap();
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
    assert_eq!(text::text(ui.registry(), line), "new");
    ui.key("Enter", true);
    ui.step();
    assert_eq!(item_text(ui.registry(), root, 0).unwrap(), "new");
    assert_eq!(sent(&mut ui), vec![ev("item_edited", Some(root), 0, 0)]);
    assert!(!shown(&mut ui, w));
    assert_eq!(focus_owner(&ui.app.registry, ui.root), Some(t));
}

#[test]
fn escape_cancels_an_edit_and_a_click_elsewhere_commits_it() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    let root = add(&mut ui, t, None, "root");
    let a = add(&mut ui, t, None, "a");
    editable(&mut ui, root, 0, CELL_MODE_STRING);
    set_item_text(ui.registry(), root, 0, "root").unwrap();
    select_cell(ui.registry(), root, 0).unwrap();
    ui.step();
    edit_selected(ui.registry(), t).unwrap();
    ui.step();
    ui.text("gone");
    ui.key("Escape", true);
    ui.step();
    let w = tree_editor(ui.registry(), t).unwrap();
    assert!(!shown(&mut ui, w));
    assert_eq!(item_text(ui.registry(), root, 0).unwrap(), "root");
    assert!(sent(&mut ui).iter().all(|e| e.0 != "item_edited"));
    // Clicking another row closes the editor and keeps what was typed.
    edit_selected(ui.registry(), t).unwrap();
    ui.step();
    ui.text("kept");
    ui.events();
    let p = center(tree_item_rect(ui.registry(), a, 0, -1).unwrap());
    ui.click(p);
    ui.step();
    assert!(!shown(&mut ui, w));
    assert_eq!(item_text(ui.registry(), root, 0).unwrap(), "kept");
    let kinds: Vec<String> = sent(&mut ui).into_iter().map(|e| e.0).collect();
    assert!(kinds.contains(&"item_edited".to_string()), "{kinds:?}");
    assert_eq!(tree_cursor(ui.registry(), t), Some((a, 0)));
}

#[test]
fn a_click_on_an_editable_string_cell_opens_its_editor_on_release() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    let root = add(&mut ui, t, None, "root");
    let a = add(&mut ui, t, None, "a");
    editable(&mut ui, a, 0, CELL_MODE_STRING);
    set_item_text(ui.registry(), a, 0, "a").unwrap();
    ui.step();
    let p = center(tree_item_rect(ui.registry(), a, 0, -1).unwrap());
    ui.mouse_button(p, MouseButton::Left, true);
    assert!(
        tree_editor(ui.registry(), t).is_none(),
        "the press only selects"
    );
    ui.mouse_button(p, MouseButton::Left, false);
    let w = tree_editor(ui.registry(), t).expect("the release opens the editor");
    assert!(shown(&mut ui, w));
    assert_eq!(ui.get::<UiTreeEditor>(w).item, Some(a));
    // A cell that does not edit opens nothing.
    ui.key("Escape", true);
    ui.step();
    let p = center(tree_item_rect(ui.registry(), root, 0, -1).unwrap());
    ui.click(p);
    ui.step();
    assert!(!shown(&mut ui, w));
}

/// A numeric range cell in `t`'s first row: 0 to 10 by 0.5 at 2.
fn range_cell(ui: &mut UiTestApp, t: Entity) -> Entity {
    let root = add(ui, t, None, "");
    editable(ui, root, 0, CELL_MODE_RANGE);
    let c = item_cell(ui.registry(), root, 0).unwrap();
    let c = UiTreeCell {
        min: 0.0,
        max: 10.0,
        step: 0.5,
        value: 2.0,
        ..c
    };
    set_item_cell(ui.registry(), root, 0, c).unwrap();
    ui.step();
    root
}

fn value(ui: &mut UiTestApp, e: Entity) -> f64 {
    item_cell(ui.registry(), e, 0).unwrap().value
}

#[test]
fn a_numeric_range_cell_edits_in_a_line_over_a_slider() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    let root = range_cell(&mut ui, t);
    ui.events();
    let r = tree_item_rect(ui.registry(), root, 0, -1).unwrap();
    ui.click([r[0] + 40.0, r[1] + r[3] / 2.0]);
    let w = tree_editor(ui.registry(), t).expect("the text part opens the editor");
    let ed = ui.get::<UiTreeEditor>(w);
    let (line, slider) = (ed.line.unwrap(), ed.slider.unwrap());
    assert_eq!(text::text(ui.registry(), line), "2.0");
    assert!(ui.get::<UiCanvas>(slider).visible);
    let s = ui.get::<UiRange>(slider);
    assert_eq!((s.min, s.max, s.step, s.value), (0.0, 10.0, 0.5, 2.0));
    // The popup holds the slider below the line.
    ui.step();
    let win = ui.get::<UiWindow>(w);
    assert!(win.size[1] >= r[3] + ui.get::<UiMeasure>(slider).min[1] - 1.0);
    // Moving the slider writes the line.
    widgets::range::set_value(ui.registry(), slider, 7.5).unwrap();
    ui.step();
    assert_eq!(text::text(ui.registry(), line), "7.5");
    // The committed text is snapped to the step and clamped.
    ui.events();
    widgets::line_edit::select_all(ui.registry(), line);
    ui.text("3.3");
    ui.key("Enter", true);
    ui.step();
    assert_eq!(value(&mut ui, root), 3.5);
    assert_eq!(sent(&mut ui), vec![ev("item_edited", Some(root), 0, 0)]);
    edit_selected(ui.registry(), t).unwrap();
    ui.step();
    ui.text("99");
    ui.key("Enter", true);
    ui.step();
    assert_eq!(value(&mut ui, root), 10.0);
}

#[test]
fn the_spinner_of_a_numeric_range_steps_repeats_and_jumps_to_its_ends() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    let root = range_cell(&mut ui, t);
    ui.events();
    let r = tree_item_rect(ui.registry(), root, 0, -1).unwrap();
    // The spinner is the last half row height of the cell: its upper half steps up.
    let up = [r[0] + r[2] - 2.0, r[1] + 2.0];
    let down = [r[0] + r[2] - 2.0, r[1] + r[3] - 2.0];
    ui.mouse_button(up, MouseButton::Left, true);
    assert_eq!(value(&mut ui, root), 2.5);
    let edits: Vec<Sent> = sent(&mut ui)
        .into_iter()
        .filter(|e| e.0 == "item_edited" || e.0 == "custom_item_clicked")
        .collect();
    assert_eq!(
        edits,
        vec![
            ev("item_edited", Some(root), 0, 0),
            ev("custom_item_clicked", Some(root), 0, 1)
        ]
    );
    // Held, it repeats after 0.6 s, then every 0.05 s.
    ui.advance(0.5);
    assert_eq!(value(&mut ui, root), 2.5);
    ui.advance(0.15);
    assert_eq!(value(&mut ui, root), 3.0);
    ui.advance(0.05);
    assert_eq!(value(&mut ui, root), 3.5);
    ui.mouse_button(up, MouseButton::Left, false);
    ui.advance(0.2);
    assert_eq!(value(&mut ui, root), 3.5);
    assert!(
        tree_editor(ui.registry(), t).is_none(),
        "the spinner opens no editor"
    );
    ui.advance(1.0);
    ui.mouse_button(down, MouseButton::Left, true);
    ui.mouse_button(down, MouseButton::Left, false);
    assert_eq!(value(&mut ui, root), 3.0);
    // The right button jumps to the ends.
    ui.mouse_button(up, MouseButton::Right, true);
    ui.mouse_button(up, MouseButton::Right, false);
    assert_eq!(value(&mut ui, root), 10.0);
    ui.mouse_button(down, MouseButton::Right, true);
    ui.mouse_button(down, MouseButton::Right, false);
    assert_eq!(value(&mut ui, root), 0.0);
}

#[test]
fn dragging_a_numeric_range_cell_up_raises_its_value() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    let root = range_cell(&mut ui, t);
    let r = tree_item_rect(ui.registry(), root, 0, -1).unwrap();
    let p = [r[0] + 40.0, r[1] + r[3] / 2.0];
    ui.mouse_button(p, MouseButton::Left, true);
    ui.mouse_motion([p[0], p[1] - 3.0]);
    assert_eq!(
        value(&mut ui, root),
        2.0,
        "the first motion starts the drag"
    );
    ui.mouse_motion([p[0], p[1] - 13.0]);
    // 10 units up: step · 10^1.8 · 0.1, then the cell's step.
    let moved = 0.5 * 10f64.powf(1.8) * 0.1;
    let want = ((2.0 + moved) / 0.5).round() * 0.5;
    assert_eq!(value(&mut ui, root), want);
    ui.mouse_button([p[0], p[1] - 13.0], MouseButton::Left, false);
    assert!(
        tree_editor(ui.registry(), t).is_none(),
        "a drag opens no editor"
    );
}

#[test]
fn an_option_range_cell_picks_its_value_from_a_menu_below_it() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    let root = add(&mut ui, t, None, "");
    editable(&mut ui, root, 0, CELL_MODE_RANGE);
    set_item_text(ui.registry(), root, 0, "Low,Mid:5,High").unwrap();
    ui.step();
    ui.events();
    let r = tree_item_rect(ui.registry(), root, 0, -1).unwrap();
    ui.mouse_button(center(r), MouseButton::Left, true);
    let m = tree_option_menu(ui.registry(), t).expect("the press opens the menu");
    assert!(shown(&mut ui, m));
    let items = widgets::menu::menu_items(ui.registry(), m);
    let labels: Vec<String> = items
        .iter()
        .map(|&i| text::text(ui.registry(), i))
        .collect();
    assert_eq!(labels, ["Low", "Mid", "High"]);
    let ids: Vec<i64> = items
        .iter()
        .map(|&i| ui.get::<widgets::menu::UiMenuItem>(i).id)
        .collect();
    assert_eq!(ids, [0, 5, 2]);
    ui.step();
    let win = ui.get::<UiWindow>(m);
    assert_eq!(win.position, [r[0] + 16.0, r[1] + r[3]]);
    widgets::menu::activate_item(ui.registry(), m, 1, events::CAUSE_API).unwrap();
    ui.step();
    assert_eq!(value(&mut ui, root), 5.0);
    assert!(sent(&mut ui).contains(&ev("item_edited", Some(root), 0, 0)));
}

#[test]
fn a_custom_cell_reports_its_popup_and_the_edit() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    let root = add(&mut ui, t, None, "pick");
    editable(&mut ui, root, 0, CELL_MODE_CUSTOM);
    set_item_text(ui.registry(), root, 0, "pick").unwrap();
    ui.step();
    ui.events();
    let r = tree_item_rect(ui.registry(), root, 0, -1).unwrap();
    ui.click([r[0] + 40.0, r[1] + r[3] / 2.0]);
    let got: Vec<(Sent, [f64; 4])> = ui
        .events()
        .into_iter()
        .map(|(e, _)| ((ui.kind_name(e.kind), e.item, e.i[0], e.i[1]), e.f))
        .filter(|e| {
            ["custom_popup_edited", "item_edited", "custom_item_clicked"].contains(&e.0.0.as_str())
        })
        .collect();
    let kinds: Vec<&str> = got.iter().map(|e| e.0.0.as_str()).collect();
    assert_eq!(
        kinds,
        ["custom_popup_edited", "item_edited", "custom_item_clicked"]
    );
    // The popup event names the cell and its rect in the screen's units.
    let (p, f) = &got[0];
    assert_eq!((p.1, p.2, p.3), (Some(root), 0, 0));
    assert_eq!(f[0] as f32, r[0] + 16.0);
    assert_eq!(f[3] as f32, r[3]);
    // As a button, only its arrow pops up, and the rest only edits.
    let mut c = item_cell(ui.registry(), root, 0).unwrap();
    c.custom_button = true;
    set_item_cell(ui.registry(), root, 0, c).unwrap();
    ui.step();
    ui.advance(1.0);
    ui.events();
    ui.click([r[0] + 40.0, r[1] + r[3] / 2.0]);
    let kinds: Vec<String> = sent(&mut ui).into_iter().map(|e| e.0).collect();
    assert_eq!(kinds, ["item_edited", "custom_item_clicked"]);
    ui.advance(1.0);
    ui.click([r[0] + r[2] - 2.0, r[1] + r[3] / 2.0]);
    let kinds: Vec<String> = sent(&mut ui).into_iter().map(|e| e.0).collect();
    assert_eq!(kinds, ["custom_popup_edited"]);
    // `edit_selected` reports the popup without an arrow, then the edit.
    ui.events();
    assert!(edit_selected(ui.registry(), t).unwrap());
    let kinds: Vec<(String, i64)> = sent(&mut ui).into_iter().map(|e| (e.0, e.3)).collect();
    assert_eq!(
        kinds,
        [("custom_popup_edited".into(), 0), ("item_edited".into(), 0)]
    );
}

#[test]
fn a_multi_line_cell_edits_in_a_text_edit_and_enter_commits() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 300.0]);
    let root = add(&mut ui, t, None, "");
    editable(&mut ui, root, 0, CELL_MODE_STRING);
    set_item_text(ui.registry(), root, 0, "one").unwrap();
    let mut c = item_cell(ui.registry(), root, 0).unwrap();
    c.edit_multiline = true;
    set_item_cell(ui.registry(), root, 0, c).unwrap();
    select_cell(ui.registry(), root, 0).unwrap();
    ui.step();
    edit_selected(ui.registry(), t).unwrap();
    ui.step();
    let w = tree_editor(ui.registry(), t).unwrap();
    let ed = ui.get::<UiTreeEditor>(w);
    let area = ed.text.unwrap();
    assert!(ui.get::<UiCanvas>(area).visible);
    assert!(!ui.get::<UiCanvas>(ed.line.unwrap()).visible);
    assert_eq!(text::text(ui.registry(), area), "one");
    let cell = tree_item_rect(ui.registry(), root, 0, -1).unwrap();
    let win = ui.get::<UiWindow>(w);
    assert_eq!(win.position, [cell[0] + 16.0, cell[1]]);
    text::set_text(ui.registry(), area, "one\ntwo");
    ui.events();
    // Ctrl+Enter is swallowed; Enter commits.
    ui.key("Ctrl+Enter", true);
    assert!(shown(&mut ui, w));
    ui.key("Enter", true);
    ui.step();
    assert!(!shown(&mut ui, w));
    assert_eq!(item_text(ui.registry(), root, 0).unwrap(), "one\ntwo");
    assert_eq!(sent(&mut ui), vec![ev("item_edited", Some(root), 0, 0)]);
}

#[test]
fn scrolling_or_hiding_the_tree_closes_the_editor_without_a_commit() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 120.0]);
    let root = add(&mut ui, t, None, "root");
    for i in 0..20 {
        add(&mut ui, t, None, &format!("row {i}"));
    }
    editable(&mut ui, root, 0, CELL_MODE_STRING);
    set_item_text(ui.registry(), root, 0, "root").unwrap();
    select_cell(ui.registry(), root, 0).unwrap();
    ui.step();
    edit_selected(ui.registry(), t).unwrap();
    ui.step();
    let w = tree_editor(ui.registry(), t).unwrap();
    assert!(shown(&mut ui, w));
    ui.text("lost");
    let [v, _] = tree_scroll_bars(ui.registry(), t).unwrap();
    widgets::range::set_value(ui.registry(), v, 30.0).unwrap();
    ui.step();
    assert!(tree_scroll(ui.registry(), t)[1] > 0.0);
    assert!(!shown(&mut ui, w));
    assert_eq!(item_text(ui.registry(), root, 0).unwrap(), "root");
    // Hiding the tree closes it too.
    edit_selected(ui.registry(), t).unwrap();
    ui.step();
    assert!(shown(&mut ui, w));
    ui.get_mut::<UiCanvas>(t).visible = false;
    ui.step();
    ui.step();
    assert!(!shown(&mut ui, w));
    assert_eq!(item_text(ui.registry(), root, 0).unwrap(), "root");
}

// ---- custom cells drawn ----

fn drawing_app() -> luna_app::App {
    use luna_renderer::{Backend, RendererConfig, RendererModule, Target};
    let mut app = luna_app::App::new();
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

/// The drawn primitives of `kind`: their rects moved to the screen (no rotation or scale),
/// back to front.
fn prims(app: &mut luna_app::App, kind: luna_renderer::PrimKind) -> Vec<[f32; 4]> {
    let root = screen_root(&mut app.registry).unwrap();
    let ui = luna_renderer::UiDrawData::read(&app.registry, root);
    let all = ui.order.iter().map(|&i| ui.prims[i as usize]);
    all.filter(|p| p.kind_flags & 0xff == kind as u32)
        .map(|p| {
            let o = ui
                .xforms
                .get(p.xform as usize)
                .map_or([0.0; 2], |x| x.origin);
            [p.rect[0] + o[0], p.rect[1] + o[1], p.rect[2], p.rect[3]]
        })
        .collect()
}

#[test]
fn a_custom_cell_draws_its_list_in_the_cell_and_as_a_button_a_box_and_an_arrow() {
    use luna_renderer::PrimKind;
    let mut app = drawing_app();
    let root = screen_root(&mut app.registry).unwrap();
    let w = &mut app.registry;
    let t = spawn(w, "tree", Some(root)).unwrap();
    set_size(w, t, [200.0, 200.0], false).unwrap();
    let e = create_tree_item(w, t, None, -1).unwrap();
    set_cell_mode(w, e, 0, CELL_MODE_CUSTOM).unwrap();
    set_item_text(w, e, 0, "pick").unwrap();
    // The game's drawing, in the cell's space.
    let art = w.spawn_empty();
    let mut list = draw::DrawList::new();
    list.rect(
        [2.0, 3.0, 5.0, 5.0],
        [1.0, 0.0, 0.0, 1.0],
        true,
        -1.0,
        false,
    );
    draw::set_draw(w, art, &list);
    let mut c = item_cell(w, e, 0).unwrap();
    c.custom_draw = Some(art);
    set_item_cell(w, e, 0, c).unwrap();
    app.update();
    let cell = tree_item_rect(&app.registry, e, 0, -1).unwrap();
    let (x, y) = (cell[0] + 16.0, cell[1]);
    let boxes = prims(&mut app, PrimKind::Box);
    assert!(
        boxes.contains(&[x + 2.0, y + 3.0, 5.0, 5.0]),
        "{boxes:?} at {x}, {y}"
    );
    // Editable as a button: the `custom_button` box over the cell less the arrow.
    let mut c = item_cell(&app.registry, e, 0).unwrap();
    c.editable = true;
    c.custom_button = true;
    c.custom_draw = None;
    set_item_cell(&mut app.registry, e, 0, c).unwrap();
    app.update();
    let images_before = prims(&mut app, PrimKind::Image).len();
    let styles = prims(&mut app, PrimKind::StyleBox);
    let last = *styles.last().unwrap();
    assert_eq!((last[0], last[1], last[3]), (x, y, cell[3]));
    assert!(last[2] < cell[2] - 16.0, "the arrow keeps its room");
    assert!(images_before >= 1, "the arrow is drawn");
}

// ---- drag and drop ----

/// root > a > a1, root > b, laid out in a 200 × 300 tree.
fn drop_tree(ui: &mut UiTestApp) -> (Entity, [Entity; 4]) {
    let t = tree(ui, [200.0, 300.0]);
    let root = add(ui, t, None, "root");
    let a = add(ui, t, None, "a");
    let a1 = add(ui, t, Some(a), "a1");
    let b = add(ui, t, None, "b");
    ui.step();
    (t, [root, a, a1, b])
}

/// The point at `fx`, `fy` (fractions) of item `e`'s cell 0.
fn at(ui: &mut UiTestApp, e: Entity, fx: f32, fy: f32) -> [f32; 2] {
    let r = tree_item_rect(ui.registry(), e, 0, -1).unwrap();
    [r[0] + r[2] * fx, r[1] + r[3] * fy]
}

#[test]
fn drop_sections_follow_the_drop_mode_and_the_pointer_in_the_row() {
    let mut ui = UiTestApp::new();
    let (t, [root, a, a1, b]) = drop_tree(&mut ui);
    let section =
        |ui: &mut UiTestApp, p: [f32; 2]| tree_drop_section_at_position(ui.registry(), t, p);
    let mid = at(&mut ui, a, 0.5, 0.5);
    assert_eq!(section(&mut ui, mid), -100, "no drop mode, no section");
    ui.get_mut::<UiTree>(t).drop_mode_flags = TREE_DROP_ON_ITEM;
    assert_eq!(section(&mut ui, mid), 0);
    let p = at(&mut ui, root, 0.5, 0.1);
    assert_eq!(section(&mut ui, p), 0);
    ui.get_mut::<UiTree>(t).drop_mode_flags = TREE_DROP_INBETWEEN;
    let p = at(&mut ui, a, 0.5, 0.3);
    assert_eq!(section(&mut ui, p), -1);
    let p = at(&mut ui, a, 0.5, 0.7);
    assert_eq!(section(&mut ui, p), 1);
    let p = at(&mut ui, root, 0.5, 0.5);
    assert_eq!(section(&mut ui, p), -100, "the root has no siblings");
    ui.get_mut::<UiTree>(t).drop_mode_flags = TREE_DROP_ON_ITEM | TREE_DROP_INBETWEEN;
    let cases = [
        (a, 0.1, -1),
        (a, 0.5, 0),
        (a, 0.9, 2),
        (b, 0.9, 1),
        (root, 0.1, 0),
    ];
    for (e, fy, want) in cases {
        let p = at(&mut ui, e, 0.5, fy);
        assert_eq!(section(&mut ui, p), want, "{fy} of {e:?}");
        assert_eq!(
            tree_drop_target_at_position(ui.registry(), t, p),
            Some((e, want))
        );
    }
    // Left of a nested row, in its parent's indentation: below the parent.
    let r = tree_item_rect(ui.registry(), a1, -1, -1).unwrap();
    let p = [4.0 + 8.0, r[1] + r[3] / 2.0];
    assert_eq!(
        tree_drop_target_at_position(ui.registry(), t, p),
        Some((a, 1))
    );
    // Dragging the tree's own selection: no target inside a selected item.
    select_cell(ui.registry(), a, 0).unwrap();
    let kind = ui.registry().intern("tree_items").0;
    force_drag(ui.registry(), t, kind, None).unwrap();
    let p = at(&mut ui, a1, 0.5, 0.5);
    assert_eq!(section(&mut ui, p), -100);
    let p = at(&mut ui, b, 0.5, 0.5);
    assert_eq!(section(&mut ui, p), 0);
    cancel_drag(ui.registry());
}

/// The drawn lines of colour `c`: from x, y to x, y.
fn lines(app: &mut luna_app::App, c: [f32; 4]) -> Vec<[f32; 4]> {
    let root = screen_root(&mut app.registry).unwrap();
    let ui = luna_renderer::UiDrawData::read(&app.registry, root);
    let all = ui.order.iter().map(|&i| ui.prims[i as usize]);
    all.filter(|p| p.kind_flags & 0xff == luna_renderer::PrimKind::Line as u32)
        .filter(|p| luna_renderer::unpack_color(p.c0) == c)
        .map(|p| {
            let o = ui
                .xforms
                .get(p.xform as usize)
                .map_or([0.0; 2], |x| x.origin);
            [
                p.rect[0] + o[0],
                p.rect[1] + o[1],
                p.rect[2] + o[0],
                p.rect[3] + o[1],
            ]
        })
        .collect()
}

#[test]
fn a_drag_over_a_row_draws_where_it_would_drop() {
    use luna_renderer::{Backend, RendererConfig, RendererModule, Target};
    let mut ui = UiTestApp::new();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 200,
            height: 200,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    ui.app.add_module(RendererModule::new(config)).unwrap();
    let t = tree(&mut ui, [200.0, 200.0]);
    add(&mut ui, t, None, "r");
    let a = add(&mut ui, t, None, "a");
    let src = ui.spawn("button", ui.root);
    ui.step();
    let white = [1.0; 4];
    let flags = TREE_DROP_ON_ITEM | TREE_DROP_INBETWEEN;
    ui.get_mut::<UiTree>(t).drop_mode_flags = flags;
    let row = tree_item_rect(ui.registry(), a, -1, -1).unwrap();
    let kind = ui.registry().intern("tree_items").0;
    force_drag(ui.registry(), src, kind, None).unwrap();
    // The upper quarter of `a`: a line along its top.
    ui.mouse_motion([100.0, row[1] + 2.0]);
    ui.step();
    assert_eq!(ui.get::<UiTreeState>(t).drop_item, Some(a));
    assert_eq!(ui.get::<UiTreeState>(t).drop_section, -1);
    let l = lines(&mut ui.app, white);
    assert_eq!(l.len(), 1, "{l:?}");
    assert_eq!((l[0][1], l[0][3]), (row[1], row[1]));
    // Only on items: the row's first cell is outlined.
    ui.get_mut::<UiTree>(t).drop_mode_flags = TREE_DROP_ON_ITEM;
    ui.mouse_motion([100.0, row[1] + row[3] / 2.0]);
    ui.step();
    assert_eq!(lines(&mut ui.app, white).len(), 4);
    // No drag, no indicator.
    cancel_drag(ui.registry());
    ui.step();
    assert!(lines(&mut ui.app, white).is_empty());
    assert_eq!(ui.get::<UiTreeState>(t).drop_item, None);
}

#[test]
fn a_drag_resting_on_a_folded_row_unfolds_it() {
    let mut ui = UiTestApp::new();
    let (t, [_, a, _, _]) = drop_tree(&mut ui);
    set_item_collapsed(ui.registry(), a, true).unwrap();
    ui.get_mut::<UiTree>(t).drop_mode_flags = TREE_DROP_ON_ITEM | TREE_DROP_INBETWEEN;
    let src = ui.spawn("button", ui.root);
    ui.step();
    let kind = ui.registry().intern("tree_items").0;
    force_drag(ui.registry(), src, kind, None).unwrap();
    let p = at(&mut ui, a, 0.5, 0.5);
    ui.mouse_motion(p);
    ui.advance(0.3);
    assert!(ui.get::<UiTreeItem>(a).collapsed);
    ui.advance(0.25);
    assert!(
        !ui.get::<UiTreeItem>(a).collapsed,
        "after 500 ms it unfolds"
    );
    // Without drag unfolding it stays folded.
    set_item_collapsed(ui.registry(), a, true).unwrap();
    ui.get_mut::<UiTree>(t).enable_drag_unfolding = false;
    ui.mouse_motion([p[0], p[1] + 1.0]);
    ui.advance(1.0);
    assert!(ui.get::<UiTreeItem>(a).collapsed);
    cancel_drag(ui.registry());
}

#[test]
fn a_drag_near_an_edge_scrolls_the_tree() {
    let mut ui = UiTestApp::new();
    let t = tree(&mut ui, [200.0, 100.0]);
    add(&mut ui, t, None, "root");
    for i in 0..30 {
        add(&mut ui, t, None, &format!("row {i}"));
    }
    let src = ui.spawn("button", ui.root);
    ui.step();
    let kind = ui.registry().intern("tree_items").0;
    force_drag(ui.registry(), src, kind, None).unwrap();
    // 2 units from the bottom edge, 2 inside the scroll border: 2 · 12 units a second.
    ui.mouse_motion([100.0, 98.0]);
    ui.advance(0.5);
    let y = tree_scroll(ui.registry(), t)[1];
    assert!((11.0..=13.0).contains(&y), "{y}");
    // Off the edges nothing scrolls.
    ui.mouse_motion([100.0, 50.0]);
    ui.advance(0.5);
    assert_eq!(tree_scroll(ui.registry(), t)[1], y);
    cancel_drag(ui.registry());
    ui.mouse_motion([100.0, 98.0]);
    ui.advance(0.5);
    assert_eq!(tree_scroll(ui.registry(), t)[1], y, "only while dragging");
}

// ---- the API table ----

#[test]
fn the_api_table_edits_the_cursor_cell_and_finds_drop_targets() {
    use luna_abi::status::NOT_FOUND;
    let mut ui = UiTestApp::new();
    let (t, [_, a, _, b]) = drop_tree(&mut ui);
    let api = ui.app.api(tree_api::NAME).unwrap();
    let node = TreeNode { node: Some(t) };
    // Nothing selected: nothing edits.
    assert_eq!(
        tree_api::edit_selected(&api, &mut ui.app.registry, &node).err(),
        Some(NOT_FOUND)
    );
    editable(&mut ui, a, 0, CELL_MODE_STRING);
    select_cell(ui.registry(), a, 0).unwrap();
    let out = tree_api::edit_selected(&api, &mut ui.app.registry, &node).unwrap();
    assert_eq!(out.edited, 1);
    ui.step();
    let w = tree_editor(ui.registry(), t).unwrap();
    assert!(shown(&mut ui, w));
    select_cell(ui.registry(), b, 0).unwrap();
    let out = tree_api::edit_selected(&api, &mut ui.app.registry, &node).unwrap();
    assert_eq!(out.edited, 0, "b does not edit");
    ui.get_mut::<UiTree>(t).drop_mode_flags = TREE_DROP_ON_ITEM;
    let p = at(&mut ui, b, 0.5, 0.5);
    let q = TreeDropAt {
        node: Some(t),
        x: p[0],
        y: p[1],
    };
    let out = tree_api::drop_target(&api, &mut ui.app.registry, &q).unwrap();
    assert_eq!((out.item, out.section), (Some(b), 0));
    let off = TreeDropAt { y: 290.0, ..q };
    let out = tree_api::drop_target(&api, &mut ui.app.registry, &off).unwrap();
    assert_eq!((out.item, out.section), (None, TREE_DROP_NONE));
}

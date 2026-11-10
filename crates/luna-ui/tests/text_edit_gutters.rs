//! Text edit gutters: adding, removing and sizing them, what each line shows in them, the
//! pointer over them and the line background colours (Godot's TextEdit gutters oracles).

use luna_ecs::Entity;
use luna_platform::MouseButton;
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::button::CURSOR_POINTING_HAND;
use luna_ui::widgets::text_edit::*;
use luna_ui::*;

fn text_edit_node(ui: &mut UiTestApp) -> Entity {
    let e = ui.spawn("text_edit", ui.root);
    ui.step();
    ui.events();
    e
}

/// The kinds and `i` payloads of the unread events from `e` named in `kinds`.
fn events(ui: &mut UiTestApp, e: Entity, kinds: &[&str]) -> Vec<(String, [i64; 2])> {
    let evs = ui.events();
    (evs.into_iter())
        .filter(|(ev, _)| ev.source == Some(e))
        .map(|(ev, _)| (ui.kind_name(ev.kind), ev.i))
        .filter(|(k, _)| kinds.contains(&k.as_str()))
        .collect()
}

fn name(ui: &mut UiTestApp, e: Entity, g: usize) -> String {
    let w = ui.registry();
    let n = gutters(w, e).get(g).map_or(0, |g| g.name);
    w.symbol_name(luna_ecs::Symbol(n)).unwrap_or("").to_string()
}

fn set_name(ui: &mut UiTestApp, e: Entity, g: usize, name: &str) {
    let w = ui.registry();
    let n = w.intern(name).0;
    assert!(text_edit_set_gutter(w, e, g, |g| g.name = n));
}

fn set_width(ui: &mut UiTestApp, e: Entity, g: usize, width: i32) {
    assert!(text_edit_set_gutter(ui.registry(), e, g, |g| g.width = width));
}

fn width(ui: &mut UiTestApp, e: Entity, g: usize) -> i32 {
    gutters(ui.registry(), e)[g].width
}

fn total(ui: &mut UiTestApp, e: Entity) -> f32 {
    text_edit_total_gutter_width(ui.registry(), e)
}

#[test]
fn gutters_are_added_anywhere_removed_and_sized() {
    let mut ui = UiTestApp::new();
    let e = text_edit_node(&mut ui);
    text_edit(ui.registry(), e, |t| {
        t.set_text("test1\ntest2\ntest3\ntest4")
    });
    let added = |ui: &mut UiTestApp| events(ui, e, &["gutter_added"]).len();
    let removed = |ui: &mut UiTestApp| events(ui, e, &["gutter_removed"]).len();
    ui.events();

    text_edit_add_gutter(ui.registry(), e, -1);
    assert_eq!(gutters(ui.registry(), e).len(), 1);
    assert_eq!(width(&mut ui, e, 0), 24);
    assert_eq!(total(&mut ui, e), 24.0 + 2.0);
    assert_eq!(added(&mut ui), 1);

    set_name(&mut ui, e, 0, "test_gutter");
    assert_eq!(name(&mut ui, e, 0), "test_gutter");
    set_width(&mut ui, e, 0, 10);
    assert_eq!(width(&mut ui, e, 0), 10);
    assert_eq!(total(&mut ui, e), 10.0 + 2.0);

    text_edit_add_gutter(ui.registry(), e, -100);
    set_width(&mut ui, e, 1, 10);
    assert_eq!(width(&mut ui, e, 1), 10);
    assert_eq!(total(&mut ui, e), 20.0 + 2.0);
    assert_eq!(gutters(ui.registry(), e).len(), 2);
    assert_eq!(name(&mut ui, e, 0), "test_gutter");
    assert_eq!(added(&mut ui), 1);

    text_edit_set_gutter(ui.registry(), e, 1, |g| g.flags &= !GUTTER_DRAW);
    assert_eq!(total(&mut ui, e), 10.0 + 2.0);

    text_edit_add_gutter(ui.registry(), e, 100);
    assert_eq!(gutters(ui.registry(), e).len(), 3);
    assert_eq!(width(&mut ui, e, 2), 24);
    assert_eq!(total(&mut ui, e), 34.0 + 2.0);
    assert_eq!(name(&mut ui, e, 0), "test_gutter");
    assert_eq!(added(&mut ui), 1);

    text_edit_add_gutter(ui.registry(), e, 0);
    assert_eq!(gutters(ui.registry(), e).len(), 4);
    assert_eq!(width(&mut ui, e, 0), 24);
    assert_eq!(total(&mut ui, e), 58.0 + 2.0);
    assert_eq!(name(&mut ui, e, 1), "test_gutter");
    assert_eq!(added(&mut ui), 1);

    assert!(text_edit_remove_gutter(ui.registry(), e, 2));
    assert_eq!(name(&mut ui, e, 1), "test_gutter");
    assert_eq!(gutters(ui.registry(), e).len(), 3);
    assert_eq!(total(&mut ui, e), 58.0 + 2.0);
    assert_eq!(removed(&mut ui), 1);

    assert!(text_edit_remove_gutter(ui.registry(), e, 0));
    assert_eq!(name(&mut ui, e, 0), "test_gutter");
    assert_eq!(gutters(ui.registry(), e).len(), 2);
    assert_eq!(total(&mut ui, e), 34.0 + 2.0);
    assert_eq!(removed(&mut ui), 1);

    assert!(!text_edit_remove_gutter(ui.registry(), e, 100));
    assert_eq!(removed(&mut ui), 0);
    assert_eq!(name(&mut ui, e, 100), "");
}

#[test]
fn each_line_keeps_its_own_gutter_cells_in_range_only() {
    let mut ui = UiTestApp::new();
    let e = text_edit_node(&mut ui);
    text_edit_add_gutter(ui.registry(), e, -1);
    assert!(text_edit_set_gutter(ui.registry(), e, 0, |g| {
        g.width = 10;
        g.flags |= GUTTER_CLICKABLE | GUTTER_OVERWRITABLE;
        g.kind = GUTTER_TYPE_CUSTOM;
    }));
    let g = gutters(ui.registry(), e)[0];
    assert_eq!((g.width, g.kind), (10, GUTTER_TYPE_CUSTOM));
    assert_ne!(g.flags & GUTTER_CLICKABLE, 0);
    assert_ne!(g.flags & GUTTER_OVERWRITABLE, 0);
    text_edit(ui.registry(), e, |t| t.set_text("test\ntext"));

    let red = [1.0, 0.0, 0.0, 1.0];
    let w = ui.registry();
    // In range: line 1, gutter 0; out of range: gutter 2, line 2.
    assert!(set_text_edit_line_gutter(w, e, 1, 0, |c| {
        c.metadata = 7;
        c.text = "test".into();
        c.color = red;
        c.clickable = true;
    }));
    assert!(!set_text_edit_line_gutter(w, e, 0, 2, |c| c.metadata = 7));
    assert!(!set_text_edit_line_gutter(w, e, 2, 0, |c| c.metadata = 7));

    let cell = text_edit_line_gutter(w, e, 1, 0);
    assert_eq!((cell.metadata, cell.text.as_str()), (7, "test"));
    assert_eq!((cell.color, cell.clickable), (red, true));
    for (line, gutter) in [(0, 2), (2, 0), (0, 0)] {
        assert_eq!(
            text_edit_line_gutter(w, e, line, gutter),
            GutterCell::default()
        );
    }
}

#[test]
fn line_background_colours_stay_on_their_lines() {
    let mut ui = UiTestApp::new();
    let e = text_edit_node(&mut ui);
    text_edit(ui.registry(), e, |t| {
        t.set_text("test\nline 2\nline 3\nline 4")
    });
    let red = [1.0, 0.0, 0.0, 1.0];
    let w = ui.registry();
    assert!(set_text_edit_line_background(w, e, 1, red));
    assert_eq!(text_edit_line_background(w, e, 1), red);
    assert_eq!(text_edit_line_background(w, e, 0), [0.0; 4]);
    assert!(!set_text_edit_line_background(w, e, 4, red));
    assert_eq!(text_edit_line_background(w, e, 4), [0.0; 4]);
    // A line inserted above moves the colour down with its line.
    text_edit(w, e, |t| t.insert_line_at(0, "new"))
        .unwrap()
        .unwrap();
    assert_eq!(text_edit_line_background(w, e, 2), red);
    assert_eq!(text_edit_line_background(w, e, 1), [0.0; 4]);

    // The colours are the node's blob: what it holds is what shows.
    let id = w.register_blob(LINE_BACKGROUNDS_BLOB);
    let floats = |b: &[u8]| -> Vec<f32> {
        (b.as_chunks::<4>().0.iter())
            .map(|c| f32::from_le_bytes(*c))
            .collect()
    };
    let mut expected = vec![0.0; 8];
    expected.extend(red);
    assert_eq!(floats(w.blob(e, id).unwrap()), expected);
    let green = [0.0f32, 1.0, 0.0, 1.0];
    w.set_blob(
        e,
        id,
        green
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<u8>>(),
    );
    assert_eq!(text_edit_line_background(w, e, 0), green);
    assert_eq!(text_edit_line_background(w, e, 2), [0.0; 4]);
}

#[test]
fn gutter_cells_are_the_nodes_blob_and_follow_their_gutters() {
    let mut ui = UiTestApp::new();
    let e = text_edit_node(&mut ui);
    let w = ui.registry();
    text_edit(w, e, |t| t.set_text("a\nb\nc"));
    text_edit_add_gutter(w, e, -1);
    text_edit_add_gutter(w, e, -1);
    set_text_edit_line_gutter(w, e, 2, 1, |c| {
        c.text = "!".into();
        c.metadata = -5;
    });
    let id = w.register_blob(LINE_GUTTERS_BLOB);
    let bytes = w.blob(e, id).unwrap().to_vec();
    // One record: line 2, gutter 1, no icon, white, metadata -5, not clickable, "!" padded.
    assert_eq!(bytes.len(), 52);
    assert_eq!(&bytes[..8], &[2, 0, 0, 0, 1, 0, 0, 0]);
    assert_eq!(&bytes[44..49], &[1, 0, 0, 0, b'!']);

    // A gutter added before it moves the cell right; removing it moves it back.
    text_edit_add_gutter(w, e, 0);
    assert_eq!(text_edit_line_gutter(w, e, 2, 2).text, "!");
    text_edit_remove_gutter(w, e, 0);
    assert_eq!(text_edit_line_gutter(w, e, 2, 1).metadata, -5);
    // Removing the line above moves it up.
    text_edit(w, e, |t| t.remove_text((0, 0), (1, 0)))
        .unwrap()
        .unwrap();
    assert_eq!(text_edit_line_gutter(w, e, 1, 1).text, "!");

    // Written from outside, the blob is what the lines show.
    w.set_blob(e, id, bytes);
    assert_eq!(text_edit_line_gutter(w, e, 2, 1).text, "!");
    assert_eq!(text_edit_line_gutter(w, e, 1, 1), GutterCell::default());
}

#[test]
fn the_pointer_hovers_and_clicks_gutters() {
    let mut ui = UiTestApp::new();
    let e = text_edit_node(&mut ui);
    ui.place(e).offsets = [0.0, 0.0, 200.0, 200.0];
    text_edit(ui.registry(), e, |t| {
        t.set_text("test1\ntest2\ntest3\ntest4")
    });
    input::grab_focus(ui.registry(), e).unwrap();
    for (n, clickable) in [
        ("test_gutter", true),
        ("test_gutter_not_clickable", false),
        ("test_gutter_3", true),
    ] {
        let g = text_edit_add_gutter(ui.registry(), e, -1).unwrap();
        set_name(&mut ui, e, g, n);
        set_width(&mut ui, e, g, 10);
        let flag = if clickable { GUTTER_CLICKABLE } else { 0 };
        text_edit_set_gutter(ui.registry(), e, g, |g| g.flags |= flag);
    }
    assert_eq!(gutters(ui.registry(), e).len(), 3);
    ui.step();
    ui.events();
    let lh = text_edit_line_height(ui.registry(), e);
    let hovered = |ui: &mut UiTestApp| text_edit_hovered_gutter(ui.registry(), e);
    let clicked = |ui: &mut UiTestApp| events(ui, e, &["gutter_clicked"]);
    let press = |ui: &mut UiTestApp, at: [f32; 2]| {
        ui.mouse_button(at, MouseButton::Left, true);
        ui.mouse_button(at, MouseButton::Left, false);
    };

    // Defaults to none.
    assert_eq!(hovered(&mut ui), None);

    // Hover over a clickable gutter.
    ui.mouse_motion([5.0, lh + lh / 2.0]);
    assert_eq!(hovered(&mut ui), Some((1, 0)));
    assert_eq!(clicked(&mut ui), vec![]);
    assert_eq!(ui.get::<UiMouse>(e).cursor, CURSOR_POINTING_HAND);

    // Click on it, then on another line.
    press(&mut ui, [5.0, lh / 2.0]);
    assert_eq!(hovered(&mut ui), Some((0, 0)));
    assert_eq!(clicked(&mut ui), vec![("gutter_clicked".into(), [0, 0])]);
    press(&mut ui, [5.0, lh * 3.0 + lh / 2.0]);
    assert_eq!(hovered(&mut ui), Some((3, 0)));
    assert_eq!(clicked(&mut ui), vec![("gutter_clicked".into(), [3, 0])]);

    // An unclickable gutter is hovered with the arrow and still clicked.
    ui.mouse_motion([15.0, lh + lh / 2.0]);
    assert_eq!(hovered(&mut ui), Some((1, 1)));
    assert_eq!(clicked(&mut ui), vec![]);
    assert_eq!(ui.get::<UiMouse>(e).cursor, 0);
    press(&mut ui, [15.0, lh * 2.0 + lh / 2.0]);
    assert_eq!(hovered(&mut ui), Some((2, 1)));
    assert_eq!(clicked(&mut ui), vec![("gutter_clicked".into(), [2, 1])]);
    assert_eq!(ui.get::<UiMouse>(e).cursor, 0);

    // Past the last line nothing is hovered or clicked.
    ui.mouse_motion([5.0, lh * 5.0]);
    assert_eq!(hovered(&mut ui), None);
    assert_eq!(ui.get::<UiMouse>(e).cursor, 0);
    press(&mut ui, [5.0, lh * 5.0]);
    assert_eq!(hovered(&mut ui), None);
    assert_eq!(clicked(&mut ui), vec![]);

    // Leaving the node forgets the hover.
    ui.mouse_motion([5.0, lh + lh / 2.0]);
    assert_eq!(hovered(&mut ui), Some((1, 0)));
    ui.mouse_motion([-1.0, -1.0]);
    assert_eq!(hovered(&mut ui), None);

    // Removing a gutter and resizing one change what is hovered.
    ui.mouse_motion([25.0, lh + lh / 2.0]);
    assert_eq!(hovered(&mut ui), Some((1, 2)));
    text_edit_remove_gutter(ui.registry(), e, 2);
    assert_eq!(hovered(&mut ui), None);
    set_width(&mut ui, e, 1, 20);
    assert_eq!(hovered(&mut ui), Some((1, 1)));
}

#[test]
fn the_api_table_adds_removes_and_merges_gutters_and_runs_the_clipboard() {
    use luna_abi::status::{INVALID, NOT_FOUND};
    let mut ui = UiTestApp::new();
    let e = text_edit_node(&mut ui);
    text_edit(ui.registry(), e, |t| t.set_text("one\ntwo")).unwrap();
    ui.events();
    let api = ui.app.api(text_edit_api::NAME).unwrap();
    let w = &mut ui.app.registry;
    let at = |at| TextEditGutterAt { node: Some(e), at };
    assert_eq!(
        text_edit_api::add_gutter(&api, &mut *w, &at(-1))
            .unwrap()
            .index,
        0
    );
    assert_eq!(
        text_edit_api::add_gutter(&api, &mut *w, &at(0))
            .unwrap()
            .index,
        0
    );
    assert_eq!(gutters(w, e).len(), 2);
    let missing = TextEditGutterAt { node: None, at: 0 };
    assert_eq!(
        text_edit_api::add_gutter(&api, &mut *w, &missing).err(),
        Some(NOT_FOUND)
    );

    // Merging copies the overwritable gutters' cells.
    text_edit_set_gutter(w, e, 1, |g| g.flags |= GUTTER_OVERWRITABLE);
    set_text_edit_line_gutter(w, e, 1, 1, |c| c.text = "x".into());
    let lines = TextEditLines {
        node: Some(e),
        from_line: 1,
        to_line: 0,
    };
    text_edit_api::merge_gutters(&api, &mut *w, &lines).unwrap();
    assert_eq!(text_edit_line_gutter(w, e, 0, 1).text, "x");

    let gutter = |gutter| TextEditGutter {
        node: Some(e),
        gutter,
    };
    text_edit_api::remove_gutter(&api, &mut *w, &gutter(0)).unwrap();
    assert_eq!(gutters(w, e).len(), 1);
    assert_eq!(
        text_edit_api::remove_gutter(&api, &mut *w, &gutter(5)).err(),
        Some(INVALID)
    );

    // Copy, then paste over the selection.
    text_edit(w, e, |t| t.select((0, 0), (0, 3), 0)).unwrap();
    let op = |op| TextEditClipboard { node: Some(e), op };
    text_edit_api::clipboard(&api, &mut *w, &op(CLIPBOARD_COPY)).unwrap();
    text_edit(w, e, |t| t.select((1, 0), (1, 3), 0)).unwrap();
    text_edit_api::clipboard(&api, &mut *w, &op(CLIPBOARD_PASTE)).unwrap();
    assert_eq!(text::text(w, e), "one\none");
    assert_eq!(
        text_edit_api::clipboard(&api, &mut *w, &op(9)).err(),
        Some(INVALID)
    );
    let kinds: Vec<String> = (ui.events().into_iter())
        .filter(|(ev, _)| ev.source == Some(e))
        .map(|(ev, _)| ui.kind_name(ev.kind))
        .filter(|k| k.starts_with("gutter"))
        .collect();
    assert_eq!(kinds, ["gutter_added", "gutter_added", "gutter_removed"]);
}

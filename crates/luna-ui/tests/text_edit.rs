//! Text edits: the editing model behind the node (the model's own Godot oracles are in
//! luna-text), its events on the UI channel, the text and carets blobs, focus loss and the API
//! table.

use luna_ecs::Entity;
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::line_edit::UiTextEdit;
use luna_ui::widgets::range::UiRange;
use luna_ui::widgets::text_edit::*;
use luna_ui::*;

fn text_edit_node(ui: &mut UiTestApp) -> Entity {
    let e = ui.spawn("text_edit", ui.root);
    ui.step();
    ui.events();
    e
}

/// The kinds and `i` payloads of the unread events from `e`, in order.
fn events(ui: &mut UiTestApp, e: Entity) -> Vec<(String, [i64; 2])> {
    let evs = ui.events();
    (evs.into_iter())
        .filter(|(ev, _)| ev.source == Some(e))
        .map(|(ev, _)| (ui.kind_name(ev.kind), ev.i))
        .collect()
}

fn ev(kind: &str, i: [i64; 2]) -> (String, [i64; 2]) {
    (kind.to_string(), i)
}

fn carets(ui: &mut UiTestApp, e: Entity) -> Vec<u32> {
    let w = ui.registry();
    let id = w.register_blob(CARETS_BLOB);
    let bytes = w.blob(e, id).unwrap_or_default();
    let words = bytes.as_chunks::<4>().0.iter();
    words.map(|w| u32::from_le_bytes(*w)).collect()
}

fn blob_text(ui: &mut UiTestApp, e: Entity) -> String {
    text::text(ui.registry(), e)
}

#[test]
fn a_text_edit_is_an_ibeam_focusable_node() {
    let mut ui = UiTestApp::new();
    let e = text_edit_node(&mut ui);
    assert_eq!(ui.get::<UiMouse>(e).cursor, 1);
    assert_eq!(ui.get::<UiFocus>(e).mode, FOCUS_ALL);
    let ta = ui.get::<UiTextArea>(e);
    assert_eq!((ta.tab_size, ta.caret_multiple), (4, true));
    assert!(ui.get::<UiTextEdit>(e).editable);
}

#[test]
fn edits_report_lines_at_once_and_changes_at_the_end_of_the_frame() {
    let mut ui = UiTestApp::new();
    let e = text_edit_node(&mut ui);
    text_edit(ui.registry(), e, |t| t.set_text("test text")).unwrap();
    // Immediate: two edited ranges, then `text_set`; never `text_changed` for `set_text`.
    let set = [
        ev("lines_edited_from", [0, 0]),
        ev("lines_edited_from", [0, 0]),
        ev("text_set", [0, 0]),
    ];
    assert_eq!(events(&mut ui, e), set);
    ui.step();
    assert_eq!(events(&mut ui, e), [ev("caret_changed", [0, 0])]);
    assert_eq!(blob_text(&mut ui, e), "test text");

    // Several edits in a frame: one `text_changed` and one `caret_changed`, in queue order.
    text_edit(ui.registry(), e, |t| {
        t.insert_text("a\nb", 0, 9, true, false).unwrap();
    })
    .unwrap();
    // `set_text` left the caret at the start; this moves it.
    text_edit(ui.registry(), e, |t| t.set_caret_column(3, 0)).unwrap();
    text_edit(ui.registry(), e, |t| t.remove_text((0, 0), (0, 4)).unwrap()).unwrap();
    let now = [
        ev("lines_edited_from", [0, 1]),
        ev("lines_edited_from", [0, 0]),
    ];
    assert_eq!(events(&mut ui, e), now);
    ui.step();
    let later = [ev("text_changed", [0, 0]), ev("caret_changed", [0, 0])];
    assert_eq!(events(&mut ui, e), later);
    assert_eq!(blob_text(&mut ui, e), " texta\nb");
    ui.step();
    assert_eq!(events(&mut ui, e), [], "nothing more without an edit");
}

#[test]
fn the_model_reads_the_nodes_carets_and_versions() {
    let mut ui = UiTestApp::new();
    let e = text_edit_node(&mut ui);
    text_edit(ui.registry(), e, |t| {
        t.set_text("one\ntwo");
        t.select((0, 1), (1, 2), 0);
        t.add_caret(1, 3);
    })
    .unwrap();
    assert_eq!(carets(&mut ui, e), [1, 2, 0, 1, 1, 1, 3, 0, 0, 0]);
    let b = text_edit_buffer(ui.registry(), e).unwrap();
    assert_eq!(b.selected_text(None), "ne\ntw");
    assert_eq!(b.caret_count(), 2);
    let ta = ui.get::<UiTextArea>(e);
    assert_eq!((ta.version, ta.has_undo, ta.has_redo), (2, true, false));
    text_edit(ui.registry(), e, |t| t.undo()).unwrap();
    let ta = ui.get::<UiTextArea>(e);
    assert_eq!((ta.version, ta.has_redo), (0, true));
    assert_eq!(blob_text(&mut ui, e), "");
    let root = ui.root;
    assert!(text_edit(ui.registry(), root, |_| ()).is_none());
}

#[test]
fn text_written_from_outside_is_set_silently_and_undoable() {
    let mut ui = UiTestApp::new();
    let e = text_edit_node(&mut ui);
    text::set_text(ui.registry(), e, "from\noutside");
    ui.step();
    assert_eq!(events(&mut ui, e), [], "raw writes emit nothing");
    let b = text_edit_buffer(ui.registry(), e).unwrap();
    assert_eq!(b.line_count(), 2);
    assert_eq!(b.line(1), "outside");
    text_edit(ui.registry(), e, |t| t.undo()).unwrap();
    assert_eq!(blob_text(&mut ui, e), "");
}

#[test]
fn carets_written_from_outside_are_clamped_and_applied() {
    let mut ui = UiTestApp::new();
    let e = text_edit_node(&mut ui);
    text_edit(ui.registry(), e, |t| t.set_text("hello\nworld")).unwrap();
    // A selection from (0, 1) to (1, 3), and a caret past the end of line 0.
    let words: [u32; 10] = [1, 3, 0, 1, 1, 0, 99, 0, 0, 0];
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    let w = ui.registry();
    let id = w.register_blob(CARETS_BLOB);
    w.set_blob(e, id, bytes);
    ui.step();
    let b = text_edit_buffer(ui.registry(), e).unwrap();
    assert_eq!(b.selected_text(None), "ello\nwor");
    // The second caret was inside the selection and merged into it.
    assert_eq!(b.caret_count(), 1);
    assert_eq!(carets(&mut ui, e), [1, 3, 0, 1, 1]);
}

#[test]
fn carets_keep_their_x_in_the_theme_font() {
    // Godot's `set_line` oracle: in the default font, x of column 2 of "test text" is column 1
    // of "\tset line" and column 6 is column 4.
    let mut ui = UiTestApp::new();
    let e = text_edit_node(&mut ui);
    text_edit(ui.registry(), e, |t| {
        t.set_text("test text");
        t.set_caret_column(2, 0);
        t.add_caret(0, 6);
        t.set_line(0, "\tset line");
    })
    .unwrap();
    let b = text_edit_buffer(ui.registry(), e).unwrap();
    assert_eq!((b.caret_column(0), b.caret_column(1)), (1, 4));
}

#[test]
fn losing_the_focus_deselects_unless_turned_off() {
    let mut ui = UiTestApp::new();
    let e = text_edit_node(&mut ui);
    text_edit(ui.registry(), e, |t| t.set_text("test")).unwrap();
    let selected = |ui: &mut UiTestApp| {
        text_edit_buffer(ui.registry(), e)
            .unwrap()
            .has_selection(None)
    };

    grab_focus(ui.registry(), e).unwrap();
    text_edit(ui.registry(), e, |t| t.select_all()).unwrap();
    assert!(selected(&mut ui));
    release_focus(ui.registry(), e);
    assert!(!selected(&mut ui));

    ui.get_mut::<UiTextEdit>(e).deselect_on_focus_loss = false;
    grab_focus(ui.registry(), e).unwrap();
    text_edit(ui.registry(), e, |t| t.select_all()).unwrap();
    release_focus(ui.registry(), e);
    assert!(selected(&mut ui));
    // Turning it on while unfocused deselects.
    ui.get_mut::<UiTextEdit>(e).deselect_on_focus_loss = true;
    ui.step();
    assert!(!selected(&mut ui));
}

#[test]
fn a_despawned_text_edit_leaves_no_model_behind() {
    let mut ui = UiTestApp::new();
    let e = text_edit_node(&mut ui);
    text_edit(ui.registry(), e, |t| t.set_text("x")).unwrap();
    ui.registry().despawn(e);
    ui.step();
    assert!(text_edit(ui.registry(), e, |_| ()).is_none());
}

#[test]
fn the_api_table_selects_adds_carets_removes_text_and_acts() {
    use luna_abi::status::{INVALID, NOT_FOUND};
    let mut ui = UiTestApp::new();
    let e = text_edit_node(&mut ui);
    text_edit(ui.registry(), e, |t| t.set_text("hello world\nsecond")).unwrap();
    let api = ui.app.api(text_edit_api::NAME).unwrap();
    let w = &mut ui.app.registry;
    let select = |caret| TextEditSelect {
        node: Some(e),
        origin_line: 0,
        origin_column: 0,
        caret_line: 0,
        caret_column: 5,
        caret,
    };
    text_edit_api::select(&api, &mut *w, &select(0)).unwrap();
    assert_eq!(text_edit_buffer(w, e).unwrap().selected_text(None), "hello");
    assert_eq!(
        text_edit_api::select(&api, &mut *w, &select(3)).err(),
        Some(INVALID)
    );

    let add = TextEditAddCaret {
        node: Some(e),
        line: 1,
        column: 2,
    };
    let added = text_edit_api::add_caret(&api, &mut *w, &add).unwrap();
    assert_eq!(added.index, 1);
    let again = text_edit_api::add_caret(&api, &mut *w, &add).unwrap();
    assert_eq!(again.index, -1, "a caret is already there");

    let range = |to_column| TextEditRange {
        node: Some(e),
        from_line: 0,
        from_column: 5,
        to_line: 0,
        to_column,
    };
    text_edit_api::remove_text(&api, &mut *w, &range(11)).unwrap();
    assert_eq!(text::text(w, e), "hello\nsecond");
    assert_eq!(
        text_edit_api::remove_text(&api, &mut *w, &range(99)).err(),
        Some(INVALID)
    );

    let act = |action| TextEditAction {
        node: Some(e),
        action,
    };
    text_edit_api::action(&api, &mut *w, &act(ACTION_UNDO)).unwrap();
    assert_eq!(text::text(w, e), "hello world\nsecond");
    text_edit_api::action(&api, &mut *w, &act(ACTION_SELECT_ALL)).unwrap();
    text_edit_api::action(&api, &mut *w, &act(ACTION_DELETE_SELECTION)).unwrap();
    assert_eq!(text::text(w, e), "");
    assert_eq!(
        text_edit_api::action(&api, &mut *w, &act(99)).err(),
        Some(INVALID)
    );
    let root = ui.root;
    let missing = TextEditAction {
        node: Some(root),
        action: ACTION_UNDO,
    };
    let w = &mut ui.app.registry;
    assert_eq!(
        text_edit_api::action(&api, &mut *w, &missing).err(),
        Some(NOT_FOUND)
    );
}

#[test]
fn positions_map_to_lines_and_columns_and_back() {
    let mut ui = UiTestApp::new();
    let e = text_edit_node(&mut ui);
    ui.place(e).offsets = [0.0, 0.0, 200.0, 200.0];
    text_edit(ui.registry(), e, |t| t.set_text("this is\nsome text")).unwrap();
    ui.step();
    let w = ui.registry();
    let h = text_edit_line_height(w, e);
    assert!(h > 20.0, "the font's height and the line spacing: {h}");
    for (line, col) in [(0, 0), (0, 3), (1, 5), (1, 9)] {
        // Godot's tests click 2 units right of the centre of the grapheme before the column.
        let r = text_edit_rect_at(w, e, line, col);
        assert!(r[0] >= 0.0 && r[3] == h, "{r:?}");
        let past = if col > 0 { 2.0 } else { 0.0 };
        let centre = [
            r[0] + (r[2] / 2.0).floor() + past,
            r[1] + (r[3] / 2.0).floor(),
        ];
        let at = text_edit_line_column_at(w, e, centre, false, false);
        assert_eq!(at, Some((line, col)), "{line}:{col} at {centre:?}");
    }
    // Below the text: nothing, or the end with clamping.
    assert_eq!(
        text_edit_line_column_at(w, e, [10.0, 190.0], false, false),
        None
    );
    assert_eq!(
        text_edit_line_column_at(w, e, [10.0, 190.0], true, true),
        Some((1, 9))
    );
    // Right of a line: nothing, or its end with clamping.
    let y = text_edit_rect_at(w, e, 0, 0)[1] + 2.0;
    assert_eq!(
        text_edit_line_column_at(w, e, [190.0, y], false, false),
        None
    );
    assert_eq!(
        text_edit_line_column_at(w, e, [190.0, y], false, true),
        Some((0, 7))
    );
    // Nothing scrolls while the text fits.
    let [hb, vb] = text_edit_scroll_bars(w, e).unwrap();
    assert!(!w.get::<UiCanvas>(hb).unwrap().visible);
    assert!(!w.get::<UiCanvas>(vb).unwrap().visible);
}

#[test]
fn long_text_shows_the_bars_and_scrolls_by_rows() {
    let mut ui = UiTestApp::new();
    let e = text_edit_node(&mut ui);
    ui.place(e).offsets = [0.0, 0.0, 200.0, 200.0];
    let lines: Vec<String> = (0..40).map(|i| format!("line {i} with words")).collect();
    let text = lines.join("\n") + "\nand one line much wider than two hundred units of space";
    text_edit(ui.registry(), e, |t| t.set_text(&text)).unwrap();
    ui.step();
    let w = ui.registry();
    let [hb, vb] = text_edit_scroll_bars(w, e).unwrap();
    assert!(w.get::<UiCanvas>(hb).unwrap().visible);
    assert!(w.get::<UiCanvas>(vb).unwrap().visible);
    assert_eq!(w.get::<UiRange>(vb).unwrap().max, 41.0);
    let visible = text_edit_visible_line_count(w, e);
    assert!(visible > 3 && visible < 10, "{visible}");
    set_text_edit_v_scroll(w, e, 5.0);
    ui.step();
    let w = ui.registry();
    assert_eq!(text_edit_first_visible_line(w, e), (5, 0));
    assert_eq!(text_edit_rect_at(w, e, 2, 0), [-1.0, -1.0, 0.0, 0.0]);
    let r = text_edit_rect_at(w, e, 5, 0);
    let at = text_edit_line_column_at(w, e, [r[0] + 1.0, r[1] + 1.0], false, false);
    assert_eq!(at, Some((5, 0)));
}

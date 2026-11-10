//! Code edits: breakpoints, bookmarks and executing lines that move with their lines, the
//! line number and fold gutters, the code editing keys, folding in the view, the option blobs,
//! the pointer on the gutters and the API table (Godot's CodeEdit oracles,
//! `tests/scene/test_code_edit.cpp` line gutters).

use luna_ecs::Entity;
use luna_platform::{InputEvent, Modifiers, MouseButton};
use luna_text::{DelimiterKind, MultilineBuffer, MultilineEdit};
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::code_edit::*;
use luna_ui::widgets::text_edit::*;
use luna_ui::*;

/// A focused 300 × 300 code edit with no unread events.
struct Ce {
    ui: UiTestApp,
    e: Entity,
}

impl Ce {
    fn new() -> Self {
        let mut ui = UiTestApp::new();
        let e = ui.spawn("code_edit", ui.root);
        ui.place(e).offsets = [0.0, 0.0, 300.0, 300.0];
        ui.step();
        input::grab_focus(ui.registry(), e).unwrap();
        ui.step();
        ui.events();
        Ce { ui, e }
    }

    fn ed<R>(&mut self, f: impl FnOnce(&mut MultilineEdit) -> R) -> R {
        text_edit(self.ui.registry(), self.e, f).unwrap()
    }

    fn b(&mut self) -> MultilineBuffer {
        text_edit_buffer(self.ui.registry(), self.e).unwrap()
    }

    fn set_text(&mut self, text: &str) {
        self.ed(|t| t.set_text(text));
    }

    fn set_caret(&mut self, line: i64, column: i64) {
        self.ed(|t| {
            t.set_caret_line(line, 0, 0);
            t.set_caret_column(column, 0);
        });
    }

    fn code(&mut self) -> &mut UiCodeEdit {
        self.ui.get_mut::<UiCodeEdit>(self.e)
    }

    fn mark(&mut self, line: usize, marker: i64, on: bool) -> bool {
        code_edit_set_line_marker(self.ui.registry(), self.e, line, marker, on)
    }

    fn has(&mut self, line: usize, marker: i64) -> bool {
        code_edit_line_markers(self.ui.registry(), self.e, line) & marker != 0
    }

    /// The lines of the `breakpoint_toggled` events since the last check, after a frame
    /// (Godot's `SIGNAL_CHECK` after a message queue flush).
    fn toggled(&mut self) -> Vec<i64> {
        self.ui.step();
        let e = self.e;
        (self.ui.events().into_iter())
            .filter(|(ev, _)| ev.source == Some(e))
            .filter(|(ev, _)| self.ui.kind_name(ev.kind) == "breakpoint_toggled")
            .map(|(ev, _)| ev.i[0])
            .collect()
    }

    fn gutter(&mut self, name: &str) -> (usize, Gutter) {
        let w = self.ui.registry();
        let all = gutters(w, self.e);
        let i = (all.iter())
            .position(|g| w.symbol_name(luna_ecs::Symbol(g.name)) == Some(name))
            .unwrap();
        (i, all[i])
    }

    fn blob(&mut self, name: &str, bytes: &[u8]) {
        let w = self.ui.registry();
        let id = w.register_blob(name);
        w.set_blob(self.e, id, bytes.to_vec());
    }
}

const BP: i64 = MARKER_BREAKPOINT;

#[test]
fn breakpoints_are_set_cleared_and_kept_or_dropped_with_set_text_and_clear() {
    let mut c = Ce::new();
    // Out of bounds.
    assert!(!c.mark(1, BP, true));
    assert!(!c.has(1, BP));
    assert_eq!(c.toggled(), Vec::<i64>::new());

    assert!(c.mark(0, BP, true));
    assert!(c.has(0, BP));
    assert_eq!(code_edit_marked_lines(c.ui.registry(), c.e, BP), [0]);
    assert_eq!(c.toggled(), [0]);
    c.mark(0, BP, false);
    assert!(!c.has(0, BP));
    assert_eq!(c.toggled(), [0]);

    code_edit_clear_markers(c.ui.registry(), c.e, BP);
    assert_eq!(c.toggled(), Vec::<i64>::new());
    c.mark(0, BP, true);
    c.toggled();
    code_edit_clear_markers(c.ui.registry(), c.e, BP);
    assert!(!c.has(0, BP));
    assert_eq!(c.toggled(), [0]);

    // Breakpoints on lines that are still there stay through set_text.
    c.set_text("test\nline");
    c.mark(0, BP, true);
    c.toggled();
    c.set_text("");
    assert!(c.has(0, BP));
    assert_eq!(c.toggled(), Vec::<i64>::new());
    // Those on lines that go, go.
    code_edit_clear_markers(c.ui.registry(), c.e, BP);
    c.set_text("test\nline");
    c.mark(1, BP, true);
    c.toggled();
    c.set_text("");
    assert!(!c.has(0, BP) && !c.has(1, BP));
    assert_eq!(c.toggled(), [1]);

    // Clearing the text drops every breakpoint.
    c.set_text("test\nline");
    c.mark(0, BP, true);
    c.toggled();
    c.ed(|t| t.clear());
    assert!(!c.has(0, BP));
    assert_eq!(c.toggled(), [0]);
    c.set_text("test\nline");
    c.mark(1, BP, true);
    c.toggled();
    c.ed(|t| t.clear());
    assert!(!c.has(0, BP) && !c.has(1, BP));
    assert_eq!(c.toggled(), [1]);
}

#[test]
fn breakpoints_move_down_with_new_lines_typed_at_their_start() {
    let mut c = Ce::new();
    c.mark(0, BP, true);
    c.toggled();
    c.ui.action("ui_text_newline");
    assert_eq!(c.b().line_count(), 2);
    assert!(!c.has(0, BP) && c.has(1, BP));
    assert_eq!(c.toggled(), [0, 1]);
    c.ui.action("ui_text_newline_blank");
    assert_eq!(c.b().line_count(), 3);
    assert!(!c.has(1, BP) && c.has(2, BP));
    assert_eq!(c.toggled(), [1, 2]);
    c.ui.action("ui_text_newline_above");
    assert_eq!(c.b().line_count(), 4);
    assert!(!c.has(2, BP) && c.has(3, BP));
    assert_eq!(c.toggled(), [2, 3]);

    // With text after the caret's line start, only a line above moves them.
    let mut c = Ce::new();
    c.ed(|t| t.insert_text_at_caret("text", None));
    c.mark(0, BP, true);
    c.toggled();
    c.ui.action("ui_text_newline");
    assert!(c.has(0, BP) && !c.has(1, BP));
    assert_eq!(c.toggled(), Vec::<i64>::new());
    c.set_caret(0, 4);
    c.ui.action("ui_text_newline_blank");
    assert!(c.has(0, BP) && !c.has(1, BP));
    assert_eq!(c.toggled(), Vec::<i64>::new());
    c.set_caret(0, 4);
    c.ui.action("ui_text_newline_above");
    assert_eq!(c.b().line_count(), 4);
    assert!(!c.has(0, BP) && c.has(1, BP));
    assert_eq!(c.toggled(), [0, 1]);
}

#[test]
fn breakpoints_go_with_their_lines_and_move_up_with_lines_above() {
    // Backspace onto a breakpointed line keeps it; on it, it goes.
    let mut c = Ce::new();
    c.set_text("\n\n");
    c.mark(1, BP, true);
    c.toggled();
    c.set_caret(2, 0);
    c.ui.action("ui_text_backspace");
    assert!(c.has(1, BP));
    assert_eq!(c.toggled(), Vec::<i64>::new());
    c.ui.action("ui_text_backspace");
    assert!(!c.has(0, BP) && !c.has(1, BP));
    assert_eq!(c.toggled(), [1]);
    // Backspace above moves it up.
    c.set_text("\n\n");
    c.mark(2, BP, true);
    c.toggled();
    c.set_caret(1, 0);
    c.ui.action("ui_text_backspace");
    assert!(!c.has(2, BP) && c.has(1, BP));
    assert_eq!(c.toggled(), [2, 1]);

    // Delete onto a breakpointed line keeps it; joining it up drops it.
    let mut c = Ce::new();
    c.set_text("\n\n");
    c.mark(1, BP, true);
    c.toggled();
    c.set_caret(1, 0);
    c.ui.action("ui_text_delete");
    assert_eq!(c.b().line_count(), 2);
    assert!(c.has(1, BP));
    assert_eq!(c.toggled(), Vec::<i64>::new());
    c.set_caret(0, 0);
    c.ui.action("ui_text_delete");
    assert_eq!(c.b().line_count(), 1);
    assert!(!c.has(1, BP));
    assert_eq!(c.toggled(), [1]);
    c.set_text("\n\n");
    c.mark(2, BP, true);
    c.toggled();
    c.set_caret(0, 0);
    c.ui.action("ui_text_delete");
    assert!(!c.has(2, BP) && c.has(1, BP));
    assert_eq!(c.toggled(), [2, 1]);
}

#[test]
fn breakpoints_follow_selections_replaced_and_undo_does_not_bring_them_back() {
    let mut c = Ce::new();
    c.set_text("\n\n");
    c.mark(1, BP, true);
    c.toggled();
    c.ed(|t| {
        t.select((0, 0), (2, 0), 0);
        t.delete_selection(None);
    });
    assert!(!c.has(0, BP));
    assert_eq!(c.toggled(), [1]);
    c.ed(|t| t.undo());
    assert!(!c.has(1, BP));
    assert_eq!(c.toggled(), Vec::<i64>::new());

    // Fewer lines typed than selected move it up.
    c.set_text("\n\n\n\n\n\n\n\n\n");
    c.mark(9, BP, true);
    c.toggled();
    c.ed(|t| t.select((0, 0), (6, 0), 0));
    c.ui.action("ui_text_newline");
    assert!(!c.has(9, BP) && c.has(4, BP));
    assert_eq!(c.toggled(), [9, 4]);
    // More move it down.
    c.ed(|t| t.insert_text_at_caret("\n\n\n\n\n", None));
    c.toggled();
    assert!(c.has(9, BP));
    c.ed(|t| {
        t.select((0, 0), (6, 0), 0);
        t.insert_text_at_caret("\n\n\n\n\n\n\n\n\n\n\n", None);
    });
    assert!(c.has(14, BP));
    assert_eq!(c.toggled(), [9, 14]);
}

#[test]
fn bookmarks_and_executing_lines_move_with_lines_without_events() {
    for marker in [MARKER_BOOKMARK, MARKER_EXECUTING] {
        let mut c = Ce::new();
        assert!(!c.mark(1, marker, true));
        c.mark(0, marker, true);
        assert_eq!(code_edit_marked_lines(c.ui.registry(), c.e, marker), [0]);
        c.mark(0, marker, false);
        assert!(!c.has(0, marker));
        c.mark(0, marker, true);
        code_edit_clear_markers(c.ui.registry(), c.e, marker);
        assert!(!c.has(0, marker));

        c.set_text("test\nline");
        c.mark(0, marker, true);
        c.set_text("");
        assert!(c.has(0, marker));
        c.ed(|t| t.clear());
        assert!(!c.has(0, marker));

        c.mark(0, marker, true);
        c.ui.action("ui_text_newline");
        assert!(!c.has(0, marker) && c.has(1, marker));
        c.set_caret(1, 0);
        c.ui.action("ui_text_backspace");
        assert!(!c.has(0, marker) && !c.has(1, marker));
        assert_eq!(c.toggled(), Vec::<i64>::new());
    }
}

#[test]
fn the_gutters_draw_and_size_as_the_options_say() {
    let mut c = Ce::new();
    let lh = text_edit_line_height(c.ui.registry(), c.e);
    let names: Vec<usize> = [MAIN_GUTTER, LINE_NUMBERS_GUTTER, FOLD_GUTTER]
        .iter()
        .map(|n| c.gutter(n).0)
        .collect();
    assert_eq!(names, [0, 1, 2]);
    let (_, main) = c.gutter(MAIN_GUTTER);
    assert_eq!(main.kind, GUTTER_TYPE_CUSTOM);
    assert_eq!(main.flags, GUTTER_OVERWRITABLE);
    assert_eq!(main.width, lh as i32);
    assert_eq!(c.gutter(FOLD_GUTTER).1.width, (lh / 1.2) as i32);
    assert_eq!(text_edit_total_gutter_width(c.ui.registry(), c.e), 2.0);

    c.code().draw_breakpoints = true;
    c.ui.step();
    assert_eq!(
        c.gutter(MAIN_GUTTER).1.flags & (GUTTER_DRAW | GUTTER_CLICKABLE),
        3
    );
    c.code().draw_breakpoints = false;
    c.code().draw_bookmarks = true;
    c.ui.step();
    assert_eq!(
        c.gutter(MAIN_GUTTER).1.flags & (GUTTER_DRAW | GUTTER_CLICKABLE),
        GUTTER_DRAW
    );
    c.code().draw_bookmarks = false;
    c.code().draw_executing_lines = true;
    c.code().draw_line_numbers = true;
    c.code().draw_fold_gutter = true;
    c.ui.step();
    for name in [MAIN_GUTTER, LINE_NUMBERS_GUTTER, FOLD_GUTTER] {
        assert_ne!(c.gutter(name).1.flags & GUTTER_DRAW, 0, "{name}");
    }

    // Line numbers are as wide as one more digit than they have, at least the minimum.
    let zero = c.gutter(LINE_NUMBERS_GUTTER).1.width as f32 / 4.0;
    assert!(zero > 0.0);
    c.code().line_numbers_min_digits = 1;
    c.ui.step();
    let two = c.gutter(LINE_NUMBERS_GUTTER).1.width;
    assert!((two - (2.0 * zero) as i32).abs() <= 1, "{two} for {zero}");
    c.set_text(&"\n".repeat(99));
    c.ui.step();
    let four = c.gutter(LINE_NUMBERS_GUTTER).1.width;
    assert!((four - (4.0 * zero) as i32).abs() <= 1, "{four} for {zero}");
}

#[test]
fn indent_and_dedent_keys_indent_lines_and_new_lines_auto_indent() {
    let mut c = Ce::new();
    c.code().auto_indent = true;
    c.set_text("test");
    c.ed(|t| t.select((0, 0), (0, 4), 0));
    c.ui.action("ui_text_indent");
    assert_eq!(c.b().line(0), "\ttest");
    c.ui.action("ui_text_dedent");
    assert_eq!(c.b().line(0), "test");

    // Spaces up to the next stop, without a selection.
    c.code().indent_use_spaces = true;
    c.code().indent_size = 2;
    c.set_text("x");
    c.set_caret(0, 1);
    c.ui.action("ui_text_indent");
    assert_eq!(c.b().line(0), "x ");

    // A new line after `:` is indented once more.
    c.set_text("if x:");
    c.set_caret(0, 5);
    c.ui.action("ui_text_newline");
    assert_eq!(c.b().text(), "if x:\n  ");

    // A plain text edit types a tab instead.
    let mut ui = UiTestApp::new();
    let e = ui.spawn("text_edit", ui.root);
    ui.step();
    input::grab_focus(ui.registry(), e).unwrap();
    text_edit(ui.registry(), e, |t| t.set_text("test")).unwrap();
    ui.action("ui_text_indent");
    assert_eq!(text::text(ui.registry(), e), "\ttest");
}

#[test]
fn typed_braces_complete_while_auto_brace_completion_is_on() {
    let mut c = Ce::new();
    c.ui.text("(");
    assert_eq!(c.b().text(), "(");
    c.set_text("");
    c.code().auto_brace_completion = true;
    c.ui.text("(");
    assert_eq!(c.b().text(), "()");
    c.ui.text(")");
    assert_eq!(c.b().text(), "()");
    assert_eq!(c.b().caret_column(0), 2);
}

#[test]
fn option_blobs_set_delimiters_braces_prefixes_and_region_tags() {
    let keys = |b: &MultilineBuffer, kind| {
        let mut k = b.delimiter_keys(kind);
        k.sort();
        k
    };
    let mut c = Ce::new();
    let b = c.b();
    assert_eq!(keys(&b, DelimiterKind::String), ["\" \"", "' '"]);
    assert!(keys(&b, DelimiterKind::Comment).is_empty());
    assert_eq!(b.brace_pairs().len(), 5);
    assert_eq!(b.code_region_tags(), ("region", "endregion"));

    c.blob(COMMENT_DELIMITERS_BLOB, b"#\n/* */");
    c.blob(STRING_DELIMITERS_BLOB, b"\" \"");
    c.blob(BRACE_PAIRS_BLOB, b"< >");
    c.blob(AUTO_INDENT_PREFIXES_BLOB, b"{");
    c.blob(CODE_REGION_TAGS_BLOB, b"begin end");
    c.set_text("a # b\n/* c\nd */ 'e'");
    let b = c.b();
    assert_eq!(keys(&b, DelimiterKind::Comment), ["#", "/* */"]);
    assert_eq!(b.is_in_comment(0, Some(4)), Some(1));
    assert_eq!(b.is_in_comment(1, None), Some(0));
    assert_eq!(b.is_in_string(2, Some(6)), None);
    assert_eq!(b.brace_pairs(), [("<".to_string(), ">".to_string())]);
    assert_eq!(b.auto_indent_prefixes(), ['{']);
    assert_eq!(b.code_region_tags(), ("begin", "end"));

    // Without a blob the default is back.
    let id = c.ui.registry().register_blob(STRING_DELIMITERS_BLOB);
    c.ui.registry().remove_blob(c.e, id);
    assert_eq!(keys(&c.b(), DelimiterKind::String), ["\" \"", "' '"]);
}

#[test]
fn folded_lines_are_hidden_from_the_view_and_kept_in_a_blob() {
    let mut c = Ce::new();
    c.code().line_folding = true;
    c.set_text("a\n\tb\n\tc\nd\ne");
    c.ui.step();
    let api = c.ui.app.api(code_edit_api::NAME).unwrap();
    let fold = CodeEditFold {
        node: Some(c.e),
        line: 0,
        op: FOLD_LINE,
    };
    code_edit_api::fold(&api, c.ui.registry(), &fold).unwrap();
    c.ui.step();
    assert_eq!(c.b().hidden_lines(), [1, 2]);
    let id = c.ui.registry().register_blob(HIDDEN_LINES_BLOB);
    let bytes = c.ui.registry().blob(c.e, id).unwrap().to_vec();
    assert_eq!(bytes, [1u32, 2].map(u32::to_le_bytes).concat());
    assert_eq!(text_edit_total_rows(c.ui.registry(), c.e), 3);
    // Below line 0 comes line 3.
    let lh = text_edit_line_height(c.ui.registry(), c.e);
    let x = text_edit_total_gutter_width(c.ui.registry(), c.e) + 10.0;
    let at = text_edit_line_column_at(c.ui.registry(), c.e, [x, lh * 1.5], false, true);
    assert_eq!(at.map(|a| a.0), Some(3));
    assert_eq!(
        text_edit_next_visible_line_offset_from(c.ui.registry(), c.e, 0, 2),
        4
    );

    // Written from outside, the blob folds.
    c.blob(HIDDEN_LINES_BLOB, &[4u32].map(u32::to_le_bytes).concat());
    c.ui.step();
    assert!(c.b().is_line_folded(3));
    assert_eq!(c.b().hidden_lines(), [4]);
    // Folding off shows every line.
    c.code().line_folding = false;
    c.ui.step();
    assert!(c.b().hidden_lines().is_empty());
}

/// `m` held while the left button is pressed and released at `at`.
fn click(ui: &mut UiTestApp, at: [f32; 2], shift: bool) {
    let m = Modifiers {
        shift,
        ctrl: false,
        alt: false,
        meta: false,
    };
    ui.advance(1.0);
    ui.input(vec![InputEvent::Modifiers(m)]);
    ui.mouse_button(at, MouseButton::Left, true);
    ui.mouse_button(at, MouseButton::Left, false);
    ui.input(vec![InputEvent::Modifiers(Modifiers { shift: false, ..m })]);
}

#[test]
fn clicking_the_gutters_toggles_markers_selects_lines_and_folds() {
    let mut c = Ce::new();
    *c.code() = UiCodeEdit {
        draw_breakpoints: true,
        draw_bookmarks: true,
        draw_line_numbers: true,
        draw_fold_gutter: true,
        line_folding: true,
        ..UiCodeEdit::default()
    };
    c.set_text("a\n\tb\nc");
    c.ui.step();
    c.ui.events();
    let lh = text_edit_line_height(c.ui.registry(), c.e);
    let w = c.ui.registry();
    let left = text_edit_rect_at(w, c.e, 0, 0)[0] - text_edit_total_gutter_width(w, c.e);
    let main = c.gutter(MAIN_GUTTER).1.width as f32;
    let numbers = c.gutter(LINE_NUMBERS_GUTTER).1.width as f32;
    let row = |l: usize| lh * l as f32 + lh / 2.0;

    click(&mut c.ui, [left + main / 2.0, row(1)], false);
    assert!(c.has(1, BP));
    assert_eq!(c.toggled(), [1]);
    click(&mut c.ui, [left + main / 2.0, row(1)], true);
    assert!(c.has(1, MARKER_BOOKMARK));
    click(&mut c.ui, [left + main / 2.0, row(1)], false);
    assert!(!c.has(1, BP) && c.has(1, MARKER_BOOKMARK));

    click(&mut c.ui, [left + main + numbers / 2.0, row(1)], false);
    let b = c.b();
    assert_eq!(b.selected_text(None), "\tb\n");
    click(&mut c.ui, [left + main + numbers / 2.0, row(2)], false);
    assert_eq!(c.b().selected_text(None), "c");

    let fold = left + main + numbers + 2.0;
    click(&mut c.ui, [fold, row(0)], false);
    assert!(c.b().is_line_folded(0));
    click(&mut c.ui, [fold, row(0)], false);
    assert!(!c.b().is_line_folded(0));
}

#[test]
fn the_api_table_marks_folds_edits_and_reads_code() {
    use luna_abi::status::{INVALID, NOT_FOUND};
    let mut c = Ce::new();
    c.code().line_folding = true;
    c.blob(COMMENT_DELIMITERS_BLOB, b"#");
    c.set_text("x = 'a' # b\n\ty\nz");
    c.ui.step();
    c.ui.events();
    let api = c.ui.app.api(code_edit_api::NAME).unwrap();
    let w = c.ui.registry();
    let e = c.e;
    let marker = |line, marker, on| CodeEditMarker {
        node: Some(e),
        line,
        marker,
        on,
    };
    code_edit_api::set_marker(&api, &mut *w, &marker(1, 1, 1)).unwrap();
    code_edit_api::set_marker(&api, &mut *w, &marker(2, 6, 1)).unwrap();
    assert_eq!(code_edit_line_markers(w, e, 1), 1);
    assert_eq!(code_edit_line_markers(w, e, 2), 6);
    for bad in [marker(9, 1, 1), marker(0, 0, 1), marker(0, 8, 1)] {
        assert_eq!(
            code_edit_api::set_marker(&api, &mut *w, &bad).err(),
            Some(INVALID)
        );
    }
    let clear = CodeEditMarkers {
        node: Some(e),
        marker: 3,
    };
    code_edit_api::clear_markers(&api, &mut *w, &clear).unwrap();
    assert_eq!(code_edit_line_markers(w, e, 1), 0);
    assert_eq!(code_edit_line_markers(w, e, 2), 4);

    let at = |line, column| CodeEditAt {
        node: Some(e),
        line,
        column,
    };
    let info = code_edit_api::query(&api, &mut *w, &at(0, 5)).unwrap();
    assert_eq!((info.string, info.comment), (1, -1));
    assert_eq!((info.start_line, info.start_column), (0, 5));
    assert_eq!((info.end_line, info.end_column), (0, 7));
    assert_eq!(info.flags, LINE_CAN_FOLD);
    let info = code_edit_api::query(&api, &mut *w, &at(0, 10)).unwrap();
    assert_eq!((info.string, info.comment), (-1, 0));
    assert_eq!(
        code_edit_api::query(&api, &mut *w, &at(0, 99)).err(),
        Some(INVALID)
    );

    let fold = |line, op| CodeEditFold {
        node: Some(e),
        line,
        op,
    };
    code_edit_api::fold(&api, &mut *w, &fold(0, TOGGLE_LINE)).unwrap();
    assert_eq!(
        code_edit_api::query(&api, &mut *w, &at(1, 0))
            .unwrap()
            .flags,
        LINE_HIDDEN
    );
    code_edit_api::fold(&api, &mut *w, &fold(0, UNFOLD_ALL)).unwrap();
    assert_eq!(
        code_edit_api::fold(&api, &mut *w, &fold(7, FOLD_LINE)).err(),
        Some(INVALID)
    );
    assert_eq!(
        code_edit_api::fold(&api, &mut *w, &fold(0, 9)).err(),
        Some(INVALID)
    );

    text_edit(w, e, |t| t.select((0, 0), (1, 2), 0)).unwrap();
    let op = |op| CodeEditOp { node: Some(e), op };
    code_edit_api::edit(&api, &mut *w, &op(EDIT_INDENT_LINES)).unwrap();
    assert_eq!(text::text(w, e), "\tx = 'a' # b\n\t\ty\nz");
    code_edit_api::edit(&api, &mut *w, &op(EDIT_CREATE_CODE_REGION)).unwrap();
    assert_eq!(
        text_edit_buffer(w, e).unwrap().line(0),
        "#region New Code Region"
    );
    assert_eq!(
        code_edit_api::edit(&api, &mut *w, &op(99)).err(),
        Some(INVALID)
    );

    let text_edit_only = spawn(w, "text_edit", None).unwrap();
    let missing = CodeEditOp {
        node: Some(text_edit_only),
        op: 0,
    };
    assert_eq!(
        code_edit_api::edit(&api, &mut *w, &missing).err(),
        Some(NOT_FOUND)
    );
}

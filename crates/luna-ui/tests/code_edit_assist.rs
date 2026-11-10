//! What a code edit offers while code is typed: completion requested as an event and answered
//! with a blob, its popup driven by keys, the wheel and clicks, the code hint, symbol lookup,
//! line length guidelines and the line commands (Godot's CodeEdit oracles,
//! `tests/scene/test_code_edit.cpp` autocomplete, symbol lookup, line length guidelines).

use luna_ecs::Entity;
use luna_platform::MouseButton;
use luna_text::MultilineBuffer;
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::code_edit::*;
use luna_ui::widgets::code_edit_assist::*;
use luna_ui::widgets::text_edit::*;
use luna_ui::*;

/// A focused 100 × 100 code edit (Godot's size for mouse input) with no unread events.
struct Ce {
    ui: UiTestApp,
    e: Entity,
}

impl Ce {
    fn new() -> Self {
        let mut ui = UiTestApp::new();
        let e = ui.spawn("code_edit", ui.root);
        ui.place(e).offsets = [0.0, 0.0, 100.0, 100.0];
        ui.step();
        input::grab_focus(ui.registry(), e).unwrap();
        ui.step();
        ui.events();
        Ce { ui, e }
    }

    fn ed<R>(&mut self, f: impl FnOnce(&mut luna_text::MultilineEdit) -> R) -> R {
        text_edit(self.ui.registry(), self.e, f).unwrap()
    }

    fn b(&mut self) -> MultilineBuffer {
        text_edit_buffer(self.ui.registry(), self.e).unwrap()
    }

    fn code(&mut self) -> &mut UiCodeEdit {
        self.ui.get_mut::<UiCodeEdit>(self.e)
    }

    fn blob(&mut self, name: &str, bytes: &[u8]) {
        let w = self.ui.registry();
        let id = w.register_blob(name);
        w.set_blob(self.e, id, bytes.to_vec());
    }

    fn read_blob(&mut self, name: &str) -> Option<String> {
        let w = self.ui.registry();
        let id = w.register_blob(name);
        w.blob(self.e, id)
            .map(|b| String::from_utf8_lossy(b).into_owned())
    }

    /// Offers candidates (kind, shown, inserted) as a module answering a request does, and
    /// runs the frame that takes them (Godot's `add_code_completion_option` and
    /// `update_code_completion_options`).
    fn offer(&mut self, options: &[(u32, &str, &str)]) {
        let text: String = (options.iter())
            .map(|(k, d, i)| format!("{k}\t1024\t{d}\t{i}\n"))
            .collect();
        self.blob(COMPLETION_OPTIONS_BLOB, text.as_bytes());
        self.ui.step();
    }

    fn items(&mut self) {
        self.offer(&[
            (0, "item_0.", "item_0"),
            (3, "item_1.", "item_1"),
            (3, "item_2.", "item_2"),
        ]);
    }

    fn selected(&mut self) -> i32 {
        self.ui.get::<UiCodeEdit>(self.e).completion_selected
    }

    /// The options shown, by their text.
    fn shown(&mut self) -> Vec<String> {
        let shown = self.read_blob(COMPLETION_SHOWN_BLOB).unwrap_or_default();
        shown
            .lines()
            .map(|l| l.split('\t').nth(2).unwrap().to_string())
            .collect()
    }

    fn line(&mut self) -> String {
        self.b().line(0).to_string()
    }

    fn column(&mut self) -> usize {
        self.b().caret_column(0)
    }

    fn set_caret_column(&mut self, column: i64) {
        self.ed(|t| t.set_caret_column(column, 0));
    }

    /// The events of `kind` since the last check: their `i` and payload.
    fn got(&mut self, kind: &str) -> Vec<([i64; 2], String)> {
        let e = self.e;
        let all = self.ui.events();
        (all.into_iter())
            .filter(|(ev, _)| ev.source == Some(e) && self.ui.kind_name(ev.kind) == kind)
            .map(|(ev, p)| (ev.i, String::from_utf8_lossy(&p).into_owned()))
            .collect()
    }

    /// Calls `luna.ui.code_edit.v1` `completion`; the status.
    fn api(&mut self, op: u32, index: i32) -> i32 {
        let api = self.ui.app.api(code_edit_api::NAME).unwrap();
        let input = CodeEditCompletion {
            node: Some(self.e),
            op,
            index,
        };
        let r = code_edit_api::completion(&api, self.ui.registry(), &input);
        r.err().unwrap_or(0)
    }
}

const REQUESTED: &str = "code_completion_requested";

#[test]
fn completion_requests_are_events_forced_or_after_a_prefix() {
    let mut c = Ce::new();
    c.code().code_completion = true;
    c.ui.step();
    c.ui.events();
    assert_eq!(c.api(COMPLETION_REQUEST, 0), 0);
    assert!(c.got(REQUESTED).is_empty());
    c.api(COMPLETION_REQUEST_FORCED, 0);
    assert_eq!(c.got(REQUESTED).len(), 1);

    // Asking by hand forces it.
    c.ui.action("ui_text_completion_query");
    assert_eq!(c.got(REQUESTED).len(), 1);

    // After a prefix, also with a space after it.
    c.blob(COMPLETION_PREFIXES_BLOB, b".");
    c.ed(|t| t.insert_text_at_caret(".", None));
    c.api(COMPLETION_REQUEST, 0);
    assert_eq!(c.got(REQUESTED).len(), 1);
    c.ed(|t| t.insert_text_at_caret(" ", None));
    c.api(COMPLETION_REQUEST, 0);
    assert_eq!(c.got(REQUESTED).len(), 1);

    // A completion ending with a prefix asks again.
    c.ed(|t| {
        t.clear();
        t.insert_text_at_caret("t", None);
    });
    c.offer(&[(0, "test.", "test.")]);
    c.got(REQUESTED);
    c.api(COMPLETION_CONFIRM, 0);
    assert_eq!(c.line(), "test.");
    assert_eq!(c.got(REQUESTED).len(), 1);
}

#[test]
fn the_popup_is_driven_by_keys_wheel_and_clicks() {
    let mut c = Ce::new();
    assert_eq!(c.selected(), -1);
    c.code().code_completion = true;
    c.ui.step();
    // Nothing at column 0.
    c.offer(&[]);
    assert_eq!(c.api(COMPLETION_SELECT, 1), 0);
    assert_eq!(c.selected(), -1);
    c.ed(|t| t.insert_text_at_caret("i", None));
    c.offer(&[(3, "item_0.", "item_0")]);
    assert_eq!(c.selected(), 0);
    assert_eq!(c.api(COMPLETION_SELECT, 1), luna_abi::status::INVALID);
    assert_eq!(c.shown(), ["item_0."]);
    // Escape closes it.
    c.ui.action("ui_cancel");
    assert_eq!(c.selected(), -1);
    assert_eq!(c.read_blob(COMPLETION_SHOWN_BLOB), None);

    c.items();
    assert_eq!(c.selected(), 0);
    assert_eq!(c.api(COMPLETION_SELECT, 1), 0);
    assert_eq!(c.selected(), 1);
    assert_eq!(c.shown(), ["item_0.", "item_1.", "item_2."]);
    let first = c.read_blob(COMPLETION_SHOWN_BLOB).unwrap();
    assert!(first.starts_with("0\t1024\titem_0.\titem_0\t1 1 1 1\t\t\n"));

    // Home and End close it and move the caret.
    c.set_caret_column(1);
    c.items();
    c.ui.action("ui_text_caret_line_start");
    c.offer(&[]);
    assert_eq!((c.selected(), c.column()), (-1, 0));
    c.set_caret_column(1);
    c.items();
    c.ui.action("ui_text_caret_line_end");
    c.offer(&[]);
    assert_eq!((c.selected(), c.column()), (-1, 1));

    // Keys move through the options, wrapping up and down.
    c.set_caret_column(1);
    c.items();
    c.ui.action("ui_page_down");
    assert_eq!(c.selected(), 2);
    c.ui.action("ui_page_up");
    assert_eq!(c.selected(), 0);
    c.ui.action("ui_up");
    assert_eq!(c.selected(), 2);
    c.ui.action("ui_down");
    assert_eq!(c.selected(), 0);
    // Typing, the caret moving sideways and backspace filter again.
    c.ui.text("t");
    assert_eq!(c.selected(), 0);
    c.ui.action("ui_left");
    assert_eq!(c.selected(), 0);
    c.ui.action("ui_right");
    assert_eq!(c.selected(), 0);
    c.ui.action("ui_text_backspace");
    assert_eq!(c.selected(), 0);
    assert_eq!(c.line(), "i");

    // The wheel over the popup moves the selection; a click selects; a double click inserts.
    let [x, y, _, lh] = text_edit_rect_at(c.ui.registry(), c.e, 0, 1);
    let row = |k: f32| [x + 1.0, y + lh + lh * (k + 0.5)];
    c.ui.wheel(row(0.0), [0.0, -1.0]);
    assert_eq!(c.selected(), 1);
    c.ui.wheel(row(0.0), [0.0, 1.0]);
    assert_eq!(c.selected(), 0);
    c.ui.click(row(1.0));
    assert_eq!(c.selected(), 1);
    c.ui.mouse_button(row(1.0), MouseButton::Left, true);
    c.ui.mouse_button(row(1.0), MouseButton::Left, false);
    assert_eq!(c.selected(), -1);
    assert_eq!(c.line(), "item_1");

    // Not editable: nothing.
    c.ed(|t| t.undo());
    c.offer(&[(0, "item_0.", "item_0")]);
    c.ui.get_mut::<luna_ui::widgets::line_edit::UiTextEdit>(c.e)
        .editable = false;
    c.api(COMPLETION_CONFIRM, 0);
    c.ui.get_mut::<luna_ui::widgets::line_edit::UiTextEdit>(c.e)
        .editable = true;
    assert_eq!(c.line(), "i");

    // Replacing and accepting by key.
    for (text, action, line) in [
        ("item_1 test", "ui_text_completion_replace", "item_0 test"),
        (
            "\"item_1 test\"",
            "ui_text_completion_replace",
            "\"item_0\"",
        ),
        ("item_1 test", "ui_text_completion_accept", "item_01 test"),
    ] {
        c.ed(|t| {
            t.clear();
            t.insert_text_at_caret(text, None);
            t.set_caret_column(2, 0);
        });
        c.offer(&[(0, "item_0.", "item_0")]);
        c.ui.action(action);
        assert_eq!(c.line(), line);
    }
}

#[test]
fn a_click_outside_the_popup_closes_it_and_the_code_hint() {
    let mut c = Ce::new();
    c.code().code_completion = true;
    c.ed(|t| t.insert_text_at_caret("i", None));
    c.blob(CODE_HINT_BLOB, "func(\u{ffff}a\u{ffff}, b)".as_bytes());
    c.items();
    assert_eq!(c.selected(), 0);
    c.ui.click([95.0, 5.0]);
    assert_eq!(c.selected(), -1);
    assert_eq!(c.read_blob(CODE_HINT_BLOB), None);

    // Escape, `)` and moving up or down drop the hint.
    for drop in ["ui_cancel", ")", "ui_text_caret_up"] {
        c.blob(CODE_HINT_BLOB, b"func(a)");
        c.ui.step();
        if drop.starts_with("ui_") {
            c.ui.action(drop);
        } else {
            c.ui.text(drop);
        }
        assert_eq!(c.read_blob(CODE_HINT_BLOB), None, "{drop}");
    }
}

#[test]
fn ctrl_over_a_symbol_asks_to_validate_it_and_a_ctrl_click_looks_it_up() {
    let mut c = Ce::new();
    c.code().symbol_lookup_on_click = true;
    c.ed(|t| t.set_text("this is some text"));
    c.ui.step();
    let [x, y, _, lh] = text_edit_rect_at(c.ui.registry(), c.e, 0, 0);
    let at = [x + 60.0, y + lh / 2.0];
    c.ui.mouse_motion(at);
    assert!(c.got("symbol_validate").is_empty());
    let (l, col) = text_edit_line_column_at(c.ui.registry(), c.e, at, false, false).unwrap();
    assert_eq!(
        c.b().text_with_cursor_char(l, col),
        "this is s\u{ffff}ome text"
    );
    c.ui.key("Control", true);
    assert_eq!(c.got("symbol_validate"), [([0, 9], "some".to_string())]);

    // Confirmed, it underlines and a Ctrl-click looks it up.
    c.blob(LOOKUP_WORD_BLOB, b"some");
    c.ui.key("ctrl+Control", true);
    c.ui.click(at);
    assert_eq!(c.got("symbol_lookup"), [([0, 9], "some".to_string())]);
    // Releasing Ctrl ends it.
    c.ui.key("Control", false);
    assert_eq!(c.read_blob(LOOKUP_WORD_BLOB), None);
}

#[test]
fn resting_on_a_symbol_reports_it() {
    let mut c = Ce::new();
    c.code().symbol_tooltip_on_hover = true;
    c.ed(|t| t.set_text("this is some text"));
    c.ui.step();
    let [x, y, _, lh] = text_edit_rect_at(c.ui.registry(), c.e, 0, 0);
    c.ui.mouse_motion([x + 60.0, y + lh / 2.0]);
    c.ui.advance(0.2);
    assert!(c.got("symbol_hovered").is_empty());
    c.ui.advance(0.4);
    assert_eq!(c.got("symbol_hovered"), [([0, 9], "some".to_string())]);
    c.ui.advance(1.0);
    assert!(c.got("symbol_hovered").is_empty());
}

#[test]
fn line_length_guidelines_keep_their_order() {
    let mut c = Ce::new();
    c.blob(GUIDELINES_BLOB, &[]);
    assert_eq!(c.read_blob(GUIDELINES_BLOB).unwrap().len(), 0);
    let bytes: Vec<u8> = [80u32, 120].iter().flat_map(|v| v.to_le_bytes()).collect();
    c.blob(GUIDELINES_BLOB, &bytes);
    c.ui.step();
    let w = c.ui.registry();
    let id = w.blob_id(GUIDELINES_BLOB).unwrap();
    let got: Vec<u32> = (w.blob(c.e, id).unwrap().as_chunks::<4>().0.iter())
        .map(|b| u32::from_le_bytes(*b))
        .collect();
    assert_eq!(got, [80, 120]);
}

#[test]
fn line_commands_run_through_the_api_table() {
    let mut c = Ce::new();
    c.ed(|t| {
        t.set_text("a\nb\nc");
        t.set_caret_line(1, 0, 0);
    });
    let run = |c: &mut Ce, op: u32| {
        let api = c.ui.app.api(code_edit_api::NAME).unwrap();
        let input = CodeEditOp {
            node: Some(c.e),
            op,
        };
        code_edit_api::lines(&api, c.ui.registry(), &input)
            .err()
            .unwrap_or(0)
    };
    assert_eq!(run(&mut c, LINES_MOVE_UP), 0);
    assert_eq!(c.b().text(), "b\na\nc");
    run(&mut c, LINES_MOVE_DOWN);
    assert_eq!(c.b().text(), "a\nb\nc");
    run(&mut c, LINES_DUPLICATE);
    assert_eq!(c.b().text(), "a\nb\nb\nc");
    run(&mut c, LINES_DELETE);
    assert_eq!(c.b().text(), "a\nb\nc");
    assert_eq!(run(&mut c, 9), luna_abi::status::INVALID);
}

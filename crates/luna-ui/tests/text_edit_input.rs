//! Text edits from the keyboard: the editing and caret actions, typing, the clipboard and the
//! overridable actions (Godot's TextEdit input behaviour, `tests/scene/test_text_edit.cpp`).

use luna_ecs::{Entity, EventCursor};
use luna_platform::Services;
use luna_text::{EditAction, MultilineBuffer, MultilineEdit};
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::line_edit::UiTextEdit;
use luna_ui::widgets::text_edit::*;
use luna_ui::*;

/// A focused text edit with no unread events.
struct T {
    ui: UiTestApp,
    e: Entity,
    unhandled: EventCursor,
}

/// A caret as (line, column, selection origin while it has a selection).
type C = (usize, usize, Option<(usize, usize)>);

/// What happened since the last check, after a frame (Godot's `SIGNAL_CHECK` after a message
/// queue flush): the `lines_edited_from` ranges in order, then whether `text_changed` and
/// `caret_changed` came.
type Signals = (Vec<[i64; 2]>, bool, bool);

impl T {
    fn new() -> Self {
        let mut ui = UiTestApp::new();
        let e = ui.spawn("text_edit", ui.root);
        ui.step();
        grab_focus(ui.registry(), e).unwrap();
        ui.step();
        ui.events();
        let channel = unhandled_channel(ui.registry());
        let mut unhandled = EventCursor { channel, next: 0 };
        let _ = ui.registry().read_events(&mut unhandled).unwrap().count();
        T { ui, e, unhandled }
    }

    fn ed<R>(&mut self, f: impl FnOnce(&mut MultilineEdit) -> R) -> R {
        text_edit(self.ui.registry(), self.e, f).unwrap()
    }

    fn b(&mut self) -> MultilineBuffer {
        text_edit_buffer(self.ui.registry(), self.e).unwrap()
    }

    fn text(&mut self) -> String {
        self.b().text()
    }

    fn carets(&mut self) -> Vec<C> {
        let b = self.b();
        (b.carets().iter())
            .map(|c| {
                let origin = c.selected.then_some((c.origin_line, c.origin_column));
                (c.line, c.column, origin)
            })
            .collect()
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

    fn editable(&mut self, on: bool) {
        self.ui.get_mut::<UiTextEdit>(self.e).editable = on;
    }

    fn area(&mut self) -> &mut UiTextArea {
        self.ui.get_mut::<UiTextArea>(self.e)
    }

    /// Whether no input record reached the game's unhandled input since the last check.
    fn handled(&mut self) -> bool {
        let w = self.ui.registry();
        w.read_events(&mut self.unhandled).unwrap().count() == 0
    }

    /// Presses the first binding of action `name`; returns whether the text edit took it.
    fn act(&mut self, name: &str) -> bool {
        self.ui.action(name);
        self.handled()
    }

    /// Presses `binding`; returns whether the text edit took it.
    fn key(&mut self, binding: &str) -> bool {
        self.ui.key(binding, true);
        self.handled()
    }

    fn signals(&mut self) -> Signals {
        self.ui.step();
        let e = self.e;
        let evs = self.ui.events();
        let mine: Vec<_> = (evs.into_iter())
            .filter(|(ev, _)| ev.source == Some(e))
            .map(|(ev, _)| (self.ui.kind_name(ev.kind), ev.i))
            .collect();
        let lines = (mine.iter())
            .filter(|(k, _)| k == "lines_edited_from")
            .map(|(_, i)| *i)
            .collect();
        let has = |k: &str| mine.iter().any(|(n, _)| n == k);
        (lines, has("text_changed"), has("caret_changed"))
    }

    fn discard(&mut self) {
        self.signals();
    }

    fn services(&mut self) -> Services {
        luna_platform_module::services(self.ui.registry()).unwrap()
    }

    fn clipboard(&mut self) -> String {
        self.services().clipboard()
    }

    fn set_clipboard(&mut self, text: &str) {
        self.services().set_clipboard(text);
    }

    fn cut(&mut self) {
        text_edit_cut(self.ui.registry(), self.e);
    }

    fn copy(&mut self) {
        text_edit_copy(self.ui.registry(), self.e);
    }

    fn paste(&mut self) {
        text_edit_paste(self.ui.registry(), self.e);
    }
}

/// Edited ranges, `text_changed` and `caret_changed`, as [`T::signals`] reports them.
fn changed(lines: &[[i64; 2]]) -> Signals {
    (lines.to_vec(), true, true)
}

/// The ranges of `lines` reversed, each reversed (an undo reports a redo's ranges so).
fn reversed(lines: &[[i64; 2]]) -> Vec<[i64; 2]> {
    lines.iter().rev().map(|&[a, b]| [b, a]).collect()
}

const NOTHING: Signals = (vec![], false, false);

// Key select.

#[test]
fn shift_with_the_arrows_selects_by_chars_and_words() {
    let mut t = T::new();
    t.set_text("test");
    let sel = |t: &mut T| t.b().selected_text(None);
    let after = |t: &mut T| t.b().is_caret_after_selection_origin(0);

    assert!(t.key("shift+ArrowRight"));
    assert_eq!(sel(&mut t), "t");
    assert!(after(&mut t));
    t.key("shift+cmd+ArrowRight");
    assert_eq!(sel(&mut t), "test");
    assert!(after(&mut t));
    t.key("shift+ArrowLeft");
    assert_eq!(sel(&mut t), "tes");
    assert!(after(&mut t));
    t.key("shift+cmd+ArrowLeft");
    assert!(!t.b().has_selection(None));
    assert_eq!(sel(&mut t), "");

    t.key("shift+ArrowRight");
    assert_eq!(sel(&mut t), "t");
    t.key("ArrowRight");
    assert!(!t.b().has_selection(None));
    t.key("shift+ArrowLeft");
    assert_eq!(sel(&mut t), "t");
    assert!(!after(&mut t));
    t.key("ArrowLeft");
    assert!(!t.b().has_selection(None));

    // Nothing is selected while selecting is off.
    t.ui.get_mut::<UiTextEdit>(t.e).selecting = false;
    t.key("shift+ArrowRight");
    assert!(!t.b().has_selection(None));
    assert_eq!(sel(&mut t), "");
}

// Overridable actions.

#[test]
fn backspace_removes_the_char_or_selection_before_the_caret() {
    let mut t = T::new();
    t.set_text("this is\nsome\n");
    t.set_caret(0, 0);
    t.discard();

    // Nothing before the text's start.
    t.ed(|t| t.backspace(None));
    assert_eq!(t.signals(), NOTHING);

    // At a line's start it joins the line above.
    t.set_caret(2, 0);
    t.discard();
    t.ed(|t| t.backspace(None));
    assert_eq!(t.signals(), changed(&[[2, 1]]));
    assert_eq!(t.text(), "this is\nsome");
    assert_eq!(t.carets(), [(1, 4, None)]);

    t.ed(|t| t.backspace(None));
    assert_eq!(t.signals(), changed(&[[1, 1]]));
    assert_eq!(t.text(), "this is\nsom");
    assert_eq!(t.carets(), [(1, 3, None)]);

    // A selection goes.
    t.ed(|t| {
        t.end_complex_operation();
        t.select((1, 0), (1, 3), 0);
        t.backspace(None);
    });
    assert_eq!(t.signals(), changed(&[[1, 1]]));
    assert_eq!(t.text(), "this is\n");
    assert_eq!(t.carets(), [(1, 0, None)]);

    // Nothing while not editable.
    t.editable(false);
    t.ed(|t| t.backspace(None));
    t.editable(true);
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.text(), "this is\n");
    assert_eq!(t.carets(), [(1, 0, None)]);

    // Undo goes back to the end of the last group.
    t.ed(|t| t.undo());
    assert_eq!(t.signals(), changed(&[[1, 1]]));
    assert_eq!(t.text(), "this is\nsom");
    assert_eq!(t.carets(), [(1, 3, Some((1, 0)))]);

    t.ed(|t| t.redo());
    assert_eq!(t.signals(), changed(&[[1, 1]]));
    assert_eq!(t.text(), "this is\n");
    assert_eq!(t.carets(), [(1, 0, None)]);
}

#[test]
fn cut_takes_the_selection_or_whole_lines() {
    let mut t = T::new();
    // Without a selection the caret's whole line goes.
    t.set_text("this is\nsome\n");
    t.set_caret(0, 6);
    t.discard();
    t.cut();
    assert_eq!(t.signals(), changed(&[[1, 0]]));
    assert_eq!(t.clipboard(), "this is\n");
    assert_eq!(t.text(), "some\n");
    // In the default font this keeps the caret's x.
    assert_eq!(t.carets(), [(0, 3, None)]);

    t.ed(|t| t.undo());
    assert_eq!(t.signals(), changed(&reversed(&[[1, 0]])));
    assert_eq!(t.clipboard(), "this is\n");
    assert_eq!(t.text(), "this is\nsome\n");
    assert_eq!(t.carets(), [(0, 6, None)]);

    t.ed(|t| t.redo());
    assert_eq!(t.signals(), changed(&[[1, 0]]));
    assert_eq!(t.clipboard(), "this is\n");
    assert_eq!(t.text(), "some\n");
    assert_eq!(t.carets(), [(0, 3, None)]);

    // With a selection only the selection goes.
    t.set_text("this is\nsome\n");
    t.ed(|t| t.select((0, 5), (0, 7), 0));
    t.discard();
    assert!(t.act("ui_cut"));
    assert_eq!(t.signals(), changed(&[[0, 0]]));
    assert_eq!(t.clipboard(), "is");
    assert_eq!(t.text(), "this \nsome\n");
    assert_eq!(t.carets(), [(0, 5, None)]);

    // Not editable: the text stays, the clipboard still gets it.
    t.set_text("this is\nsome\n");
    t.set_caret(0, 5);
    t.discard();
    t.editable(false);
    t.cut();
    t.editable(true);
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.clipboard(), "this is\n");
    assert_eq!(t.text(), "this is\nsome\n");
    assert_eq!(t.carets(), [(0, 5, None)]);

    // Several carets on a line cut it once.
    t.set_text("this is\nsome\n");
    t.set_caret(0, 3);
    t.ed(|t| {
        t.add_caret(0, 2);
        t.add_caret(0, 4);
        t.add_caret(2, 0);
    });
    t.discard();
    t.cut();
    assert_eq!(t.signals(), changed(&[[1, 0], [1, 0]]));
    assert_eq!(t.clipboard(), "this is\n\n");
    assert_eq!(t.text(), "some");
    // The caret that was second merged; x is kept in the default font.
    assert_eq!(t.carets(), [(0, 2, None), (0, 3, None), (0, 4, None)]);
    t.ed(|t| t.remove_secondary_carets());

    // The only line is emptied.
    t.set_caret(0, 2);
    t.discard();
    t.cut();
    assert_eq!(t.signals(), changed(&[[0, 0]]));
    assert_eq!(t.clipboard(), "some\n");
    assert_eq!(t.text(), "");
    assert_eq!(t.b().line_count(), 1);
    assert_eq!(t.carets(), [(0, 0, None)]);

    // An empty line: the text and lines report a change that changed nothing.
    t.cut();
    assert_eq!(t.signals(), (vec![[0, 0]], true, false));
    assert_eq!(t.clipboard(), "\n");
    assert_eq!(t.text(), "");
    assert_eq!(t.carets(), [(0, 0, None)]);

    // Several lines, in order.
    t.set_text("this is\nsome\ntext to\nbe\n\ncut");
    t.set_caret(2, 7);
    t.ed(|t| {
        t.add_caret(3, 0);
        t.add_caret(0, 2);
    });
    t.discard();
    t.cut();
    assert_eq!(t.signals(), changed(&[[1, 0], [3, 2], [2, 1]]));
    assert_eq!(t.clipboard(), "this is\ntext to\nbe\n");
    assert_eq!(t.text(), "some\n\ncut");
    assert_eq!(t.carets(), [(1, 0, None), (0, 2, None)]);
    t.ed(|t| t.remove_secondary_carets());

    // Several selections, in order; carets without one are left out.
    t.set_text("this is\nsome\ntext to\nbe\n\ncut");
    t.ed(|t| {
        t.add_caret(3, 0);
        t.add_caret(0, 2);
        t.add_caret(2, 0);
        t.select((1, 0), (1, 2), 0);
        t.select((3, 0), (4, 0), 1);
        t.select((0, 5), (0, 3), 2);
    });
    t.discard();
    t.cut();
    assert_eq!(t.signals(), changed(&[[1, 1], [4, 3], [0, 0]]));
    assert_eq!(t.clipboard(), "s \nso\nbe\n");
    assert_eq!(t.text(), "thiis\nme\ntext to\n\ncut");
    let want = [(1, 0, None), (3, 0, None), (0, 3, None), (2, 0, None)];
    assert_eq!(t.carets(), want);
}

#[test]
fn copy_takes_the_selections_or_whole_lines_and_changes_nothing() {
    let mut t = T::new();
    t.set_text("this is\nsome\ntest\n\ntext");
    t.discard();

    t.ed(|t| t.select((0, 0), (1, 2), 0));
    t.discard();
    t.services().set_primary("");
    t.copy();
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.clipboard(), "this is\nso");
    assert_eq!(t.services().primary(), "");
    assert_eq!(t.text(), "this is\nsome\ntest\n\ntext");
    assert_eq!(t.carets(), [(1, 2, Some((0, 0)))]);

    t.ed(|t| t.select((0, 0), (0, 2), 0));
    t.discard();
    assert!(t.act("ui_copy"));
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.clipboard(), "th");

    // Also while not editable.
    t.ed(|t| t.select((2, 4), (1, 2), 0));
    t.discard();
    t.editable(false);
    t.copy();
    t.editable(true);
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.clipboard(), "me\ntest");
    t.ed(|t| t.deselect(None));

    // Without a selection, the caret's whole line.
    t.set_caret(0, 2);
    t.discard();
    t.copy();
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.clipboard(), "this is\n");

    t.set_caret(3, 0);
    t.discard();
    t.copy();
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.clipboard(), "\n");
    t.ed(|t| t.deselect(None));

    // Several carets on a line copy it once.
    t.set_caret(1, 2);
    t.ed(|t| {
        t.add_caret(1, 0);
        t.add_caret(1, 4);
    });
    t.discard();
    t.copy();
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.clipboard(), "some\n");
    t.ed(|t| t.remove_secondary_carets());

    // Every selection, in order, a line each; carets without one are left out.
    t.set_caret(2, 4);
    t.ed(|t| {
        t.add_caret(4, 0);
        t.add_caret(0, 4);
        t.add_caret(1, 0);
        t.select((1, 3), (2, 4), 0);
        t.select((4, 4), (4, 0), 1);
        t.select((0, 5), (0, 4), 2);
    });
    t.discard();
    t.copy();
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.clipboard(), " \ne\ntest\ntext");
    t.ed(|t| {
        t.remove_secondary_carets();
        t.deselect(None);
    });

    // Several carets' whole lines, in order.
    t.set_caret(3, 0);
    t.ed(|t| {
        t.add_caret(4, 2);
        t.add_caret(0, 4);
    });
    t.discard();
    t.copy();
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.clipboard(), "this is\n\ntext\n");
}

#[test]
fn paste_inserts_the_clipboard_at_each_caret() {
    let mut t = T::new();
    t.set_text("this is\nsome\n\ntext");
    t.set_caret(1, 2);
    t.discard();
    t.set_clipboard("paste");
    t.paste();
    assert_eq!(t.signals(), changed(&[[1, 1]]));
    assert_eq!(t.clipboard(), "paste");
    assert_eq!(t.text(), "this is\nsopasteme\n\ntext");
    assert_eq!(t.carets(), [(1, 7, None)]);

    t.ed(|t| t.undo());
    assert_eq!(t.signals(), changed(&[[1, 1]]));
    assert_eq!(t.text(), "this is\nsome\n\ntext");
    assert_eq!(t.carets(), [(1, 2, None)]);

    t.ed(|t| t.redo());
    assert_eq!(t.signals(), changed(&[[1, 1]]));
    assert_eq!(t.text(), "this is\nsopasteme\n\ntext");
    assert_eq!(t.carets(), [(1, 7, None)]);

    // On an empty line, by the key.
    t.set_text("this is\nsome\n\ntext");
    t.set_caret(2, 0);
    t.discard();
    t.set_clipboard("paste2");
    assert!(t.act("ui_paste"));
    assert_eq!(t.signals(), changed(&[[2, 2]]));
    assert_eq!(t.clipboard(), "paste2");
    assert_eq!(t.text(), "this is\nsome\npaste2\ntext");
    assert_eq!(t.carets(), [(2, 6, None)]);

    // The selection goes first.
    t.set_text("this is\nsome\n\ntext");
    t.ed(|t| t.select((0, 5), (1, 3), 0));
    t.discard();
    t.set_clipboard("paste");
    t.paste();
    assert_eq!(t.signals(), changed(&[[1, 0], [0, 0]]));
    assert_eq!(t.text(), "this pastee\n\ntext");
    assert_eq!(t.carets(), [(0, 10, None)]);

    // Several lines.
    t.set_text("this is\nsome\n\ntext");
    t.set_caret(0, 1);
    t.discard();
    t.set_clipboard("multi\n\nline\npaste");
    t.paste();
    assert_eq!(t.signals(), changed(&[[0, 3]]));
    assert_eq!(t.text(), "tmulti\n\nline\npastehis is\nsome\n\ntext");
    assert_eq!(t.carets(), [(3, 5, None)]);

    // A whole line just copied goes above the caret's line.
    t.set_text("this is\nsome\n\ntext");
    t.set_caret(1, 2);
    t.discard();
    t.set_clipboard("");
    t.copy();
    t.ed(|t| t.set_caret_column(3, 0));
    assert_eq!(t.clipboard(), "some\n");
    t.discard();
    t.paste();
    assert_eq!(t.signals(), changed(&[[1, 2]]));
    assert_eq!(t.clipboard(), "some\n");
    assert_eq!(t.text(), "this is\nsome\nsome\n\ntext");
    assert_eq!(t.carets(), [(2, 3, None)]);

    // A line that was not copied here pastes at the caret.
    t.set_text("this is\nsome\n\ntext");
    t.set_caret(0, 4);
    t.discard();
    t.set_clipboard("paste\n");
    t.paste();
    assert_eq!(t.signals(), changed(&[[0, 1]]));
    assert_eq!(t.text(), "thispaste\n is\nsome\n\ntext");
    assert_eq!(t.carets(), [(1, 0, None)]);

    // At each caret.
    t.set_text("this is\nsome\n\ntext");
    t.set_caret(1, 2);
    t.ed(|t| {
        t.add_caret(3, 4);
        t.add_caret(0, 4);
    });
    t.discard();
    t.set_clipboard("paste\ntest");
    t.paste();
    assert_eq!(t.signals(), changed(&[[0, 1], [2, 3], [5, 6]]));
    let want = "thispaste\ntest is\nsopaste\ntestme\n\ntextpaste\ntest";
    assert_eq!(t.text(), want);
    assert_eq!(t.carets(), [(3, 4, None), (6, 4, None), (1, 4, None)]);
    t.ed(|t| t.remove_secondary_carets());

    // A line per caret when the clipboard has a line for each.
    t.set_text("this is\nsome\n\ntext");
    t.set_caret(1, 2);
    t.ed(|t| {
        t.add_caret(3, 4);
        t.add_caret(0, 4);
    });
    t.discard();
    t.set_clipboard("paste\ntest\n1");
    t.paste();
    assert_eq!(t.signals(), changed(&[[0, 0], [1, 1], [3, 3]]));
    assert_eq!(t.text(), "thispaste is\nsotestme\n\ntext1");
    assert_eq!(t.carets(), [(1, 6, None), (3, 5, None), (0, 9, None)]);
    t.ed(|t| t.remove_secondary_carets());

    // Nothing while not editable.
    t.set_text("this is\nsome\n\ntext");
    t.set_caret(0, 4);
    t.discard();
    t.set_clipboard("no paste");
    t.editable(false);
    t.paste();
    t.editable(true);
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.clipboard(), "no paste");
    assert_eq!(t.text(), "this is\nsome\n\ntext");
    assert_eq!(t.carets(), [(0, 4, None)]);
}

#[test]
fn without_empty_selection_clipboard_cut_takes_nothing_without_a_selection() {
    let mut t = T::new();
    t.area().empty_selection_clipboard = false;
    t.set_clipboard("");
    t.set_text("this is\nsome\n");
    t.set_caret(0, 6);
    t.discard();
    t.cut();
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.clipboard(), "");
    assert_eq!(t.text(), "this is\nsome\n");
    assert_eq!(t.carets(), [(0, 6, None)]);
}

#[test]
fn without_empty_selection_clipboard_copy_takes_nothing_without_a_selection() {
    let mut t = T::new();
    t.area().empty_selection_clipboard = false;
    t.set_clipboard("");
    t.set_text("this is\nsome\n");
    t.set_caret(0, 6);
    t.discard();
    t.copy();
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.clipboard(), "");
    assert_eq!(t.text(), "this is\nsome\n");
    assert_eq!(t.carets(), [(0, 6, None)]);
}

// Typing, modes and the IME.

#[test]
fn typing_undoes_as_one_step_until_the_text_rests() {
    let mut t = T::new();
    t.ui.text("ab");
    t.ui.text("c");
    assert_eq!(t.text(), "abc");
    t.ed(|t| t.undo());
    assert_eq!(t.text(), "");

    t.ui.text("ab");
    t.ui.advance(3.5);
    t.ui.text("c");
    t.ed(|t| t.undo());
    assert_eq!(t.text(), "ab", "the idle time closed the first step");
}

#[test]
fn a_printable_key_is_taken_only_while_editable() {
    let mut t = T::new();
    assert!(t.key("a"));
    t.editable(false);
    t.ui.step();
    assert!(!t.key("a"));
    t.ui.text("x");
    assert_eq!(t.text(), "", "nothing types while not editable");
}

#[test]
fn insert_toggles_overtype_which_types_over_the_next_char() {
    let mut t = T::new();
    t.set_text("abc");
    assert!(t.act("ui_text_toggle_insert_mode"));
    assert!(t.area().overtype);
    t.ui.text("xy");
    assert_eq!(t.text(), "xyc");
    t.ui.text("zw");
    assert_eq!(t.text(), "xyzw", "past the end it inserts");
    t.act("ui_text_toggle_insert_mode");
    assert!(!t.area().overtype);
}

#[test]
fn tab_types_a_tab_while_tab_input_mode_is_on() {
    let mut t = T::new();
    assert!(t.act("ui_text_indent"));
    assert_eq!(t.text(), "\t");
    t.editable(false);
    t.ui.step();
    assert!(t.act("ui_text_indent"), "taken even while not editable");
    assert_eq!(t.text(), "\t");
    t.editable(true);
    assert!(t.act("ui_focus_mode"));
    assert!(!t.area().tab_input_mode);
    t.act("ui_text_indent");
    assert_eq!(t.text(), "\t", "Tab is left to focus navigation");
}

#[test]
fn escape_is_taken_only_when_it_clears_carets_or_the_selection() {
    let mut t = T::new();
    t.set_text("one two");
    t.ed(|t| {
        t.add_caret(0, 5);
        t.select((0, 0), (0, 2), 0);
    });
    assert!(t.act("ui_text_clear_carets_and_selection"));
    assert_eq!(t.carets(), [(0, 2, Some((0, 0)))]);
    assert!(t.act("ui_text_clear_carets_and_selection"));
    assert_eq!(t.carets(), [(0, 2, None)]);
    assert!(!t.act("ui_text_clear_carets_and_selection"));
}

#[test]
fn a_composition_replaces_the_selection_and_commits_as_typing() {
    use luna_platform::{Ime, InputEvent};
    let mut t = T::new();
    t.set_text("one\ntwo");
    t.ed(|t| t.select((1, 0), (1, 3), 0));
    t.discard();
    let preedit = Ime::Preedit {
        text: "ni".into(),
        cursor: Some((2, 2)),
    };
    t.ui.input(vec![InputEvent::Ime(Ime::Start), InputEvent::Ime(preedit)]);
    // The selection goes, then the composition shows on the caret's line.
    assert_eq!(t.signals(), changed(&[[1, 1], [1, 1]]));
    assert_eq!(t.text(), "one\n");

    let commit = Ime::Commit { text: "你".into() };
    t.ui.input(vec![InputEvent::Ime(Ime::End), InputEvent::Ime(commit)]);
    assert_eq!(t.text(), "one\n你");
    assert_eq!(t.carets(), [(1, 1, None)]);
}

#[test]
fn losing_the_focus_applies_the_composition() {
    use luna_platform::{Ime, InputEvent};
    let mut t = T::new();
    let preedit = Ime::Preedit {
        text: "ka".into(),
        cursor: None,
    };
    t.ui.input(vec![InputEvent::Ime(Ime::Start), InputEvent::Ime(preedit)]);
    assert_eq!(t.text(), "", "a composition is not text yet");
    let other = t.ui.spawn("button", t.ui.root);
    t.ui.step();
    grab_focus(t.ui.registry(), other).unwrap();
    t.ui.step();
    assert_eq!(t.text(), "ka");
}

// Input: the editing actions.

impl T {
    /// Moves caret `caret` to `column` of its line.
    fn col(&mut self, column: i64, caret: usize) {
        self.ed(|t| t.set_caret_column(column, caret));
    }

    fn add(&mut self, line: i64, column: i64) {
        self.ed(|t| t.add_caret(line, column));
    }

    /// Selects from (`ol`, `oc`) to (`cl`, `cc`) with caret `caret`.
    fn sel(&mut self, ol: i64, oc: i64, cl: i64, cc: i64, caret: usize) {
        self.ed(|t| t.select((ol, oc), (cl, cc), caret));
    }

    fn undo(&mut self) {
        self.ed(|t| t.undo());
    }

    fn redo(&mut self) {
        self.ed(|t| t.redo());
    }

    fn mid_grapheme(&mut self) {
        self.ui.get_mut::<UiTextEdit>(self.e).caret_mid_grapheme = true;
    }

    /// Makes `binding` the first input bound to action `name`.
    fn bind(&mut self, name: &str, binding: &str) {
        let w = self.ui.registry();
        let a = luna_platform_module::action(w, name).unwrap();
        let blob = w.register_blob(luna_platform_module::BINDINGS);
        let old = String::from_utf8_lossy(w.blob(a, blob).unwrap_or_default()).into_owned();
        w.set_blob(a, blob, format!("{binding}\n{old}").into_bytes());
    }
}

/// Edited ranges with `text_changed` but no `caret_changed`.
fn text_only(lines: &[[i64; 2]]) -> Signals {
    (lines.to_vec(), true, false)
}

const TWO: &str = "this is some test text.\nthis is some test text.";

// Newlines.

#[test]
fn newline_above_inserts_a_line_above_each_caret() {
    let mut t = T::new();
    t.set_text(TWO);
    t.discard();

    t.sel(0, 0, 0, 4, 0);
    t.add(1, 4);
    assert_eq!(t.b().caret_count(), 2);
    t.discard();
    let lines = [[0, 1], [2, 3]];
    assert!(t.act("ui_text_newline_above"));
    assert_eq!(
        t.text(),
        "\nthis is some test text.\n\nthis is some test text."
    );
    assert_eq!(t.carets(), [(0, 0, None), (2, 0, None)]);
    assert_eq!(t.signals(), changed(&lines));

    t.undo();
    assert_eq!(t.signals(), changed(&reversed(&lines)));
    assert_eq!(t.text(), TWO);
    assert_eq!(t.carets(), [(0, 4, Some((0, 0))), (1, 4, None)]);

    t.redo();
    assert_eq!(t.signals(), changed(&lines));
    assert_eq!(
        t.text(),
        "\nthis is some test text.\n\nthis is some test text."
    );
    assert_eq!(t.carets(), [(0, 0, None), (2, 0, None)]);

    // Nothing while not editable.
    t.ed(|t| {
        t.set_caret_line(1, 0, 0);
        t.set_caret_column(4, 0);
        t.set_caret_line(3, -1, 1);
        t.set_caret_column(4, 1);
    });
    t.discard();
    t.editable(false);
    assert!(t.act("ui_text_newline_above"));
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(
        t.text(),
        "\nthis is some test text.\n\nthis is some test text."
    );
    assert_eq!(t.carets(), [(1, 4, None), (3, 4, None)]);
    t.editable(true);

    // On the first line, on empty lines, and at the caret's line for a selection.
    t.sel(1, 10, 0, 0, 0);
    t.discard();
    assert!(t.act("ui_text_newline_above"));
    assert_eq!(
        t.text(),
        "\n\nthis is some test text.\n\n\nthis is some test text."
    );
    assert_eq!(t.carets(), [(0, 0, None), (4, 0, None)]);
    assert_eq!(t.signals(), changed(&[[0, 1], [4, 5]]));

    // Two carets on one line add two lines.
    t.set_text("test");
    t.set_caret(0, 1);
    t.add(0, 3);
    t.discard();
    assert!(t.act("ui_text_newline_above"));
    assert_eq!(t.text(), "\n\ntest");
    assert_eq!(t.carets(), [(0, 0, None), (1, 0, None)]);
    assert_eq!(t.signals(), changed(&[[0, 1], [1, 2]]));
}

#[test]
fn newline_blank_inserts_a_line_below_each_caret() {
    let mut t = T::new();
    t.set_text(TWO);
    t.discard();

    t.sel(0, 0, 0, 4, 0);
    t.add(1, 4);
    assert_eq!(t.b().caret_count(), 2);
    t.discard();
    let lines = [[0, 1], [2, 3]];
    let below = "this is some test text.\n\nthis is some test text.\n";
    assert!(t.act("ui_text_newline_blank"));
    assert_eq!(t.text(), below);
    assert_eq!(t.carets(), [(1, 0, None), (3, 0, None)]);
    assert_eq!(t.signals(), changed(&lines));

    t.undo();
    assert_eq!(t.signals(), changed(&reversed(&lines)));
    assert_eq!(t.text(), TWO);
    assert_eq!(t.carets(), [(0, 4, Some((0, 0))), (1, 4, None)]);

    t.redo();
    assert_eq!(t.signals(), changed(&lines));
    assert_eq!(t.text(), below);
    assert_eq!(t.carets(), [(1, 0, None), (3, 0, None)]);

    // Nothing while not editable.
    t.editable(false);
    assert!(t.act("ui_text_newline_blank"));
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.text(), below);
    assert_eq!(t.carets(), [(1, 0, None), (3, 0, None)]);
    t.editable(true);

    // Two carets on one line add two lines.
    t.set_text("test");
    t.set_caret(0, 1);
    t.add(0, 3);
    t.discard();
    assert!(t.act("ui_text_newline_blank"));
    assert_eq!(t.text(), "test\n\n");
    assert_eq!(t.carets(), [(2, 0, None), (1, 0, None)]);
    assert_eq!(t.signals(), changed(&[[0, 1], [0, 1]]));
}

#[test]
fn newline_splits_the_line_at_each_caret() {
    let mut t = T::new();
    t.set_text(TWO);
    t.discard();

    t.sel(0, 0, 0, 4, 0);
    t.add(1, 4);
    assert_eq!(t.b().caret_count(), 2);
    t.discard();
    // The selection's removal, then the two new lines.
    let lines = [[0, 0], [0, 1], [2, 3]];
    let split = "\n is some test text.\nthis\n is some test text.";
    assert!(t.act("ui_text_newline"));
    assert_eq!(t.text(), split);
    assert_eq!(t.carets(), [(1, 0, None), (3, 0, None)]);
    assert_eq!(t.signals(), changed(&lines));

    t.undo();
    assert_eq!(t.signals(), changed(&reversed(&lines)));
    assert_eq!(t.text(), TWO);
    assert_eq!(t.carets(), [(0, 4, Some((0, 0))), (1, 4, None)]);

    t.redo();
    assert_eq!(t.signals(), changed(&lines));
    assert_eq!(t.text(), split);
    assert_eq!(t.carets(), [(1, 0, None), (3, 0, None)]);

    // Nothing while not editable.
    t.editable(false);
    assert!(t.act("ui_text_newline"));
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.text(), split);
    assert_eq!(t.carets(), [(1, 0, None), (3, 0, None)]);
}

// Backspace.

const GAPPED: &str = "\nthis is some test text.\n\nthis is some test text.";

#[test]
fn backspace_all_to_left_removes_to_the_line_start() {
    let mut t = T::new();
    t.bind("ui_text_backspace_all_to_left", "alt+cmd+Backspace");
    t.set_text(GAPPED);
    t.discard();

    t.set_caret(1, 5);
    t.add(1, 2);
    t.add(1, 8);
    t.discard();
    assert!(t.act("ui_text_backspace_all_to_left"));
    assert_eq!(t.text(), "\nsome test text.\n\nthis is some test text.");
    assert_eq!(t.carets(), [(1, 0, None)]);
    assert_eq!(t.signals(), changed(&[[1, 1]]));

    t.undo();
    assert_eq!(t.signals(), changed(&[[1, 1]]));
    assert_eq!(t.text(), GAPPED);
    assert_eq!(t.carets(), [(1, 5, None), (1, 2, None), (1, 8, None)]);

    t.redo();
    assert_eq!(t.signals(), changed(&[[1, 1]]));
    assert_eq!(t.text(), "\nsome test text.\n\nthis is some test text.");
    assert_eq!(t.carets(), [(1, 0, None)]);

    // A plain backspace with selections.
    t.sel(1, 5, 1, 9, 0);
    t.add(3, 4);
    t.sel(3, 7, 3, 4, 1);
    t.discard();
    assert!(t.act("ui_text_backspace_all_to_left"));
    assert_eq!(t.text(), "\nsome  text.\n\nthis some test text.");
    assert_eq!(t.carets(), [(1, 5, None), (3, 4, None)]);
    assert_eq!(t.signals(), changed(&[[3, 3], [1, 1]]));

    // A plain backspace at a line start.
    t.col(0, 0);
    t.col(0, 1);
    t.discard();
    assert!(t.act("ui_text_backspace_all_to_left"));
    assert_eq!(t.text(), "some  text.\nthis some test text.");
    assert_eq!(t.carets(), [(0, 0, None), (1, 0, None)]);
    assert_eq!(t.signals(), changed(&[[3, 2], [1, 0]]));

    // Nothing while not editable.
    t.col(11, 0);
    t.col(20, 1);
    t.discard();
    t.editable(false);
    assert!(t.act("ui_text_backspace_all_to_left"));
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.text(), "some  text.\nthis some test text.");
    assert_eq!(t.carets(), [(0, 11, None), (1, 20, None)]);
    t.editable(true);

    // At a line's end the whole line's content goes.
    assert!(t.act("ui_text_backspace_all_to_left"));
    assert_eq!(t.text(), "\n");
    assert_eq!(t.carets(), [(0, 0, None), (1, 0, None)]);
    // The carets moved to column 0, so `caret_changed` comes too.
    assert_eq!(t.signals(), changed(&[[1, 1], [0, 0]]));
    t.ed(|t| t.remove_secondary_carets());

    // The line break goes after the text before it, whatever the carets' order.
    for (a, b) in [(0, 4), (4, 0)] {
        t.set_text("test\nlines");
        t.set_caret(1, a);
        t.add(1, b);
        assert!(t.act("ui_text_backspace_all_to_left"));
        assert_eq!(t.text(), "tests");
        assert_eq!(t.carets(), [(0, 4, None)]);
        t.ed(|t| t.remove_secondary_carets());
    }
}

#[test]
fn backspace_word_removes_to_the_word_start_left_of_the_caret() {
    let mut t = T::new();
    t.set_text(GAPPED);
    t.discard();

    // A plain backspace with selections.
    t.sel(1, 8, 1, 15, 0);
    t.add(3, 6);
    t.sel(3, 10, 3, 6, 1);
    t.discard();
    assert!(t.act("ui_text_backspace_word"));
    assert_eq!(t.text(), "\nthis is st text.\n\nthis ime test text.");
    assert_eq!(t.carets(), [(1, 8, None), (3, 6, None)]);
    assert_eq!(t.signals(), changed(&[[3, 3], [1, 1]]));
    t.ed(|t| t.end_complex_operation());

    // A plain backspace at a line start.
    t.col(0, 0);
    t.col(0, 1);
    t.discard();
    assert!(t.act("ui_text_backspace_word"));
    assert_eq!(t.text(), "this is st text.\nthis ime test text.");
    assert_eq!(t.carets(), [(0, 0, None), (1, 0, None)]);
    assert_eq!(t.signals(), changed(&[[3, 2], [1, 0]]));

    // Nothing while not editable.
    t.editable(false);
    assert!(t.act("ui_text_backspace_word"));
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.text(), "this is st text.\nthis ime test text.");
    assert_eq!(t.carets(), [(0, 0, None), (1, 0, None)]);
    t.editable(true);
    t.ed(|t| t.start_action(EditAction::None));

    // To the start of the word left of the caret.
    t.col(16, 0);
    t.col(12, 1);
    t.discard();
    let lines = [[1, 1], [0, 0]];
    assert!(t.act("ui_text_backspace_word"));
    assert_eq!(t.text(), "this is st \nthis ime t text.");
    assert_eq!(t.carets(), [(0, 11, None), (1, 9, None)]);
    assert_eq!(t.signals(), changed(&lines));

    t.undo();
    assert_eq!(t.signals(), changed(&reversed(&lines)));
    assert_eq!(t.text(), "this is st text.\nthis ime test text.");
    assert_eq!(t.carets(), [(0, 16, None), (1, 12, None)]);

    t.redo();
    assert_eq!(t.signals(), changed(&lines));
    assert_eq!(t.text(), "this is st \nthis ime t text.");
    assert_eq!(t.carets(), [(0, 11, None), (1, 9, None)]);

    // The line break goes after the text before it, whatever the carets' order.
    for (a, b) in [(0, 4), (4, 0)] {
        t.set_text("test\nlines");
        t.set_caret(1, a);
        t.add(1, b);
        assert!(t.act("ui_text_backspace_word"));
        assert_eq!(t.text(), "tests");
        assert_eq!(t.carets(), [(0, 4, None)]);
        t.ed(|t| t.remove_secondary_carets());
    }

    // Symbols only, no words: everything goes.
    t.set_text("#{}");
    t.set_caret(0, 3);
    assert!(t.act("ui_text_backspace_word"));
    assert_eq!(t.text(), "");
    assert_eq!(t.carets(), [(0, 0, None)]);
}

#[test]
fn backspace_word_with_several_carets_on_one_line() {
    let mut t = T::new();
    t.set_text("test longwordtest test");
    t.discard();
    t.set_caret(0, 4);
    t.add(0, 11);
    t.add(0, 15);
    t.add(0, 9);
    t.discard();
    let lines = [[0, 0], [0, 0]];

    assert!(t.act("ui_text_backspace_word"));
    assert_eq!(t.text(), " st test");
    assert_eq!(t.carets(), [(0, 0, None), (0, 1, None)]);
    assert_eq!(t.signals(), changed(&lines));

    t.undo();
    assert_eq!(t.signals(), changed(&reversed(&lines)));
    assert_eq!(t.text(), "test longwordtest test");
    let four = [(0, 4, None), (0, 11, None), (0, 15, None), (0, 9, None)];
    assert_eq!(t.carets(), four);

    t.redo();
    assert_eq!(t.signals(), changed(&lines));
    assert_eq!(t.text(), " st test");
    assert_eq!(t.carets(), [(0, 0, None), (0, 1, None)]);
}

#[test]
fn backspace_removes_the_char_before_each_caret_and_groups_its_undo() {
    let mut t = T::new();
    t.set_text(GAPPED);
    t.discard();

    // Selections go.
    t.sel(1, 0, 1, 4, 0);
    t.add(3, 4);
    t.sel(3, 5, 3, 2, 1);
    t.discard();
    let lines = [[3, 3], [1, 1]];
    let unselected = "\n is some test text.\n\nthis some test text.";
    assert!(t.act("ui_text_backspace"));
    assert_eq!(t.text(), unselected);
    assert_eq!(t.carets(), [(1, 0, None), (3, 2, None)]);
    assert_eq!(t.signals(), changed(&lines));

    t.undo();
    assert_eq!(t.signals(), changed(&reversed(&lines)));
    assert_eq!(t.text(), GAPPED);
    assert_eq!(t.carets(), [(1, 4, Some((1, 0))), (3, 2, Some((3, 5)))]);

    t.redo();
    assert_eq!(t.signals(), changed(&lines));
    assert_eq!(t.text(), unselected);
    assert_eq!(t.carets(), [(1, 0, None), (3, 2, None)]);

    // At a line start the line break goes.
    t.col(0, 1);
    t.discard();
    let lines = [[3, 2], [1, 0]];
    let joined = " is some test text.\nthis some test text.";
    assert!(t.act("ui_text_backspace"));
    assert_eq!(t.text(), joined);
    assert_eq!(t.carets(), [(0, 0, None), (1, 0, None)]);
    assert_eq!(t.signals(), changed(&lines));

    t.undo();
    assert_eq!(t.signals(), changed(&reversed(&lines)));
    assert_eq!(t.text(), unselected);
    assert_eq!(t.carets(), [(1, 0, None), (3, 0, None)]);

    t.redo();
    assert_eq!(t.signals(), changed(&lines));
    assert_eq!(t.text(), joined);
    assert_eq!(t.carets(), [(0, 0, None), (1, 0, None)]);

    // Nothing while not editable.
    t.col(19, 0);
    t.col(15, 1);
    t.discard();
    t.editable(false);
    assert!(t.act("ui_text_backspace"));
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.text(), joined);
    assert_eq!(t.carets(), [(0, 19, None), (1, 15, None)]);
    t.editable(true);
    t.ed(|t| t.start_action(EditAction::None));

    // The char left of each caret goes, twice.
    let lines = [[1, 1], [0, 0]];
    assert!(t.act("ui_text_backspace"));
    assert_eq!(t.text(), " is some test text\nthis some testtext.");
    assert_eq!(t.carets(), [(0, 18, None), (1, 14, None)]);
    assert_eq!(t.signals(), changed(&lines));
    assert!(t.act("ui_text_backspace"));
    assert_eq!(t.text(), " is some test tex\nthis some testext.");
    assert_eq!(t.carets(), [(0, 17, None), (1, 13, None)]);
    assert_eq!(t.signals(), changed(&lines));

    // Both undo as one step.
    let lines = [[1, 1], [0, 0], [1, 1], [0, 0]];
    t.undo();
    assert_eq!(t.signals(), changed(&reversed(&lines)));
    assert_eq!(t.text(), joined);
    assert_eq!(t.carets(), [(0, 19, None), (1, 15, None)]);

    t.redo();
    assert_eq!(t.signals(), changed(&lines));
    assert_eq!(t.text(), " is some test tex\nthis some testext.");
    assert_eq!(t.carets(), [(0, 17, None), (1, 13, None)]);

    // Carets that meet merge.
    t.ed(|t| t.remove_secondary_carets());
    t.set_caret(0, 8);
    t.add(0, 7);
    t.add(0, 9);
    t.discard();
    assert!(t.act("ui_text_backspace"));
    assert_eq!(t.text(), " is sotest tex\nthis some testext.");
    assert_eq!(t.carets(), [(0, 6, None)]);
    assert_eq!(t.signals(), changed(&[[0, 0], [0, 0], [0, 0]]));

    // Each line selected right to left goes, to column 0.
    t.sel(0, 14, 0, 0, 0);
    t.add(1, 0);
    t.sel(1, 18, 1, 0, 1);
    t.discard();
    t.act("ui_text_backspace");
    assert_eq!(t.text(), "\n");
    assert_eq!(t.carets(), [(0, 0, None), (1, 0, None)]);
    assert_eq!(t.signals(), text_only(&[[1, 1], [0, 0]]));

    // Nothing before the text's start.
    t.ed(|t| {
        t.remove_secondary_carets();
        t.deselect(None);
    });
    t.set_caret(0, 0);
    t.discard();
    assert!(t.act("ui_text_backspace"));
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.text(), "\n");
    assert_eq!(t.carets(), [(0, 0, None)]);
}

// Delete.

#[test]
fn delete_all_to_right_removes_to_the_line_end() {
    let mut t = T::new();
    t.bind("ui_text_delete_all_to_right", "alt+cmd+Backspace");
    let text = "this is some test text.\nthis is some test text.\n";
    t.set_text(text);
    t.discard();

    t.set_caret(0, 18);
    t.add(0, 16);
    t.add(0, 20);
    t.discard();
    let cut = "this is some tes\nthis is some test text.\n";
    assert!(t.act("ui_text_delete_all_to_right"));
    assert_eq!(t.text(), cut);
    assert_eq!(t.carets(), [(0, 16, None)]);
    assert_eq!(t.signals(), changed(&[[0, 0]]));

    t.undo();
    assert_eq!(t.signals(), changed(&[[0, 0]]));
    assert_eq!(t.text(), text);
    assert_eq!(t.carets(), [(0, 18, None), (0, 16, None), (0, 20, None)]);

    t.redo();
    assert_eq!(t.signals(), changed(&[[0, 0]]));
    assert_eq!(t.text(), cut);
    assert_eq!(t.carets(), [(0, 16, None)]);

    // A plain delete with selections.
    t.sel(0, 0, 0, 4, 0);
    t.add(1, 4);
    t.sel(1, 8, 1, 4, 1);
    t.discard();
    let lines = [[0, 0], [1, 1]];
    let unselected = " is some tes\nthissome test text.\n";
    assert!(t.act("ui_text_delete_all_to_right"));
    assert_eq!(t.text(), unselected);
    assert_eq!(t.carets(), [(0, 0, None), (1, 4, None)]);
    assert_eq!(t.signals(), changed(&lines));

    // Nothing at a line's end.
    t.col(12, 0);
    t.col(19, 1);
    t.discard();
    assert!(t.act("ui_text_delete_all_to_right"));
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.text(), unselected);
    assert_eq!(t.carets(), [(0, 12, None), (1, 19, None)]);

    // Nothing while not editable.
    t.col(0, 0);
    t.col(0, 1);
    t.discard();
    t.editable(false);
    assert!(t.act("ui_text_delete_all_to_right"));
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.text(), unselected);
    assert_eq!(t.carets(), [(0, 0, None), (1, 0, None)]);
    t.editable(true);

    // The whole lines' content.
    assert!(t.act("ui_text_delete_all_to_right"));
    assert_eq!(t.text(), "\n\n");
    assert_eq!(t.carets(), [(0, 0, None), (1, 0, None)]);
    assert_eq!(t.signals(), text_only(&lines));
}

#[test]
fn delete_word_removes_to_the_word_end_right_of_the_caret() {
    let mut t = T::new();
    t.mid_grapheme();
    t.set_text("this is some test text.\n\nthis is some test text.\n");
    t.discard();

    // A plain delete with selections.
    t.sel(0, 8, 0, 15, 0);
    t.add(2, 6);
    t.sel(2, 10, 2, 6, 1);
    t.discard();
    assert!(t.act("ui_text_delete_word"));
    assert_eq!(t.text(), "this is st text.\n\nthis ime test text.\n");
    assert_eq!(t.carets(), [(0, 8, None), (2, 6, None)]);
    assert_eq!(t.signals(), changed(&[[0, 0], [2, 2]]));

    // At a line's end the line break goes.
    t.col(16, 0);
    t.col(19, 1);
    t.discard();
    assert!(t.act("ui_text_delete_word"));
    assert_eq!(t.text(), "this is st text.\nthis ime test text.");
    assert_eq!(t.carets(), [(0, 16, None), (1, 19, None)]);
    assert_eq!(t.signals(), changed(&[[1, 0], [2, 1]]));

    // Nothing while not editable.
    t.col(0, 0);
    t.col(10, 1);
    t.discard();
    t.editable(false);
    assert!(t.act("ui_text_delete_word"));
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.text(), "this is st text.\nthis ime test text.");
    assert_eq!(t.carets(), [(0, 0, None), (1, 10, None)]);
    t.editable(true);
    t.ed(|t| t.start_action(EditAction::None));

    // To the end of the word right of the caret.
    let lines = [[0, 0], [1, 1]];
    assert!(t.act("ui_text_delete_word"));
    assert_eq!(t.text(), " is st text.\nthis ime t text.");
    assert_eq!(t.carets(), [(0, 0, None), (1, 10, None)]);
    assert_eq!(t.signals(), text_only(&lines));

    t.undo();
    assert_eq!(t.signals(), text_only(&reversed(&lines)));
    assert_eq!(t.text(), "this is st text.\nthis ime test text.");
    assert_eq!(t.carets(), [(0, 0, None), (1, 10, None)]);

    t.redo();
    assert_eq!(t.signals(), text_only(&lines));
    assert_eq!(t.text(), " is st text.\nthis ime t text.");
    assert_eq!(t.carets(), [(0, 0, None), (1, 10, None)]);

    // One word under several carets goes once.
    t.ed(|t| t.remove_secondary_carets());
    t.set_text("onelongword test");
    t.set_caret(0, 6);
    t.add(0, 9);
    t.add(0, 3);
    t.discard();
    assert!(t.act("ui_text_delete_word"));
    assert_eq!(t.text(), "one test");
    assert_eq!(t.carets(), [(0, 3, None)]);
    assert_eq!(t.signals(), changed(&[[0, 0]]));

    // The line break goes after the text before it, whatever the carets' order.
    for (a, b) in [(2, 4), (4, 2)] {
        t.set_text("test\nlines");
        t.set_caret(0, a);
        t.add(0, b);
        assert!(t.act("ui_text_delete_word"));
        assert_eq!(t.text(), "telines");
        assert_eq!(t.carets(), [(0, 2, None)]);
        t.ed(|t| t.remove_secondary_carets());
    }

    // Symbols only, no words: everything goes.
    t.set_text("#{}");
    t.set_caret(0, 0);
    assert!(t.act("ui_text_delete_word"));
    assert_eq!(t.text(), "");
    assert_eq!(t.carets(), [(0, 0, None)]);
}

#[test]
fn delete_word_with_several_carets_on_one_line() {
    let mut t = T::new();
    t.set_text("test longwordtest test");
    t.discard();
    t.set_caret(0, 0);
    t.add(0, 11);
    t.add(0, 15);
    t.add(0, 9);
    t.discard();
    let lines = [[0, 0], [0, 0]];

    assert!(t.act("ui_text_delete_word"));
    assert_eq!(t.text(), " long test");
    assert_eq!(t.carets(), [(0, 0, None), (0, 5, None)]);
    assert_eq!(t.signals(), changed(&lines));

    t.undo();
    assert_eq!(t.signals(), changed(&reversed(&lines)));
    assert_eq!(t.text(), "test longwordtest test");
    let four = [(0, 0, None), (0, 11, None), (0, 15, None), (0, 9, None)];
    assert_eq!(t.carets(), four);

    t.redo();
    assert_eq!(t.signals(), changed(&lines));
    assert_eq!(t.text(), " long test");
    assert_eq!(t.carets(), [(0, 0, None), (0, 5, None)]);
}

#[test]
fn delete_removes_the_char_after_each_caret_and_groups_its_undo() {
    let mut t = T::new();
    t.mid_grapheme();
    let text = "this is some test text.\n\nthis is some test text.\n";
    t.set_text(text);
    t.discard();

    // Selections go.
    t.sel(0, 0, 0, 4, 0);
    t.add(2, 2);
    t.sel(2, 5, 2, 2, 1);
    t.discard();
    let lines = [[0, 0], [2, 2]];
    let unselected = " is some test text.\n\nthis some test text.\n";
    assert!(t.act("ui_text_delete"));
    assert_eq!(t.text(), unselected);
    assert_eq!(t.carets(), [(0, 0, None), (2, 2, None)]);
    assert_eq!(t.signals(), changed(&lines));

    t.undo();
    assert_eq!(t.signals(), changed(&reversed(&lines)));
    assert_eq!(t.text(), text);
    assert_eq!(t.carets(), [(0, 4, Some((0, 0))), (2, 2, Some((2, 5)))]);

    t.redo();
    assert_eq!(t.signals(), changed(&lines));
    assert_eq!(t.text(), unselected);
    assert_eq!(t.carets(), [(0, 0, None), (2, 2, None)]);

    // At a line's end the line break goes.
    t.col(19, 0);
    t.col(20, 1);
    t.discard();
    let lines = [[1, 0], [2, 1]];
    let joined = " is some test text.\nthis some test text.";
    assert!(t.act("ui_text_delete"));
    assert_eq!(t.text(), joined);
    assert_eq!(t.carets(), [(0, 19, None), (1, 20, None)]);
    assert_eq!(t.signals(), changed(&lines));

    t.undo();
    assert_eq!(t.signals(), changed(&reversed(&lines)));
    assert_eq!(t.text(), unselected);
    assert_eq!(t.carets(), [(0, 19, None), (2, 20, None)]);

    t.redo();
    assert_eq!(t.signals(), changed(&lines));
    assert_eq!(t.text(), joined);
    assert_eq!(t.carets(), [(0, 19, None), (1, 20, None)]);

    // Nothing while not editable.
    t.col(0, 0);
    t.col(15, 1);
    t.discard();
    t.editable(false);
    assert!(t.act("ui_text_delete"));
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.text(), joined);
    assert_eq!(t.carets(), [(0, 0, None), (1, 15, None)]);
    t.editable(true);
    t.ed(|t| t.start_action(EditAction::None));

    // The char right of each caret goes, twice; the carets stay.
    let lines = [[0, 0], [1, 1]];
    assert!(t.act("ui_text_delete"));
    assert_eq!(t.text(), "is some test text.\nthis some test ext.");
    assert_eq!(t.carets(), [(0, 0, None), (1, 15, None)]);
    assert_eq!(t.signals(), text_only(&lines));
    assert!(t.act("ui_text_delete"));
    assert_eq!(t.text(), "s some test text.\nthis some test xt.");
    assert_eq!(t.carets(), [(0, 0, None), (1, 15, None)]);
    assert_eq!(t.signals(), text_only(&lines));

    // Both undo as one step.
    let lines = [[0, 0], [1, 1], [0, 0], [1, 1]];
    t.undo();
    assert_eq!(t.signals(), text_only(&reversed(&lines)));
    assert_eq!(t.text(), joined);
    assert_eq!(t.carets(), [(0, 0, None), (1, 15, None)]);

    t.redo();
    assert_eq!(t.signals(), text_only(&lines));
    assert_eq!(t.text(), "s some test text.\nthis some test xt.");
    assert_eq!(t.carets(), [(0, 0, None), (1, 15, None)]);

    // Nothing after the text's end.
    t.ed(|t| t.remove_secondary_carets());
    t.set_caret(1, 18);
    t.discard();
    assert!(t.act("ui_text_delete"));
    assert_eq!(t.signals(), NOTHING);
    assert_eq!(t.text(), "s some test text.\nthis some test xt.");
    assert_eq!(t.carets(), [(1, 18, None)]);
}

// Input: the caret actions and typing.

/// Only a caret moved.
const MOVED: Signals = (vec![], false, true);

impl T {
    /// The selected text of each caret.
    fn sels(&mut self) -> Vec<String> {
        let b = self.b();
        (0..b.caret_count())
            .map(|i| b.selected_text(Some(i)))
            .collect()
    }

    fn add_caret(&mut self, line: i64, column: i64) {
        self.ed(|t| t.add_caret(line, column));
    }

    fn select(&mut self, origin: (i64, i64), caret: (i64, i64), index: usize) {
        self.ed(|t| t.select(origin, caret, index));
    }

    /// Sizes the node to `w` × `h` with lines wrapped at its width.
    fn wrapped(&mut self, w: f32, h: f32) {
        self.area().wrap_mode = WRAP_BOUNDARY;
        self.ui.place(self.e).offsets = [0.0, 0.0, w, h];
        self.ui.step();
    }

    /// Presses printable key `c` with the text it types, then the text record, as a keyboard
    /// does; returns whether the text edit took both.
    fn type_key(&mut self, c: &str) -> bool {
        let key = luna_platform::InputEvent::Key(luna_platform::KeyInput {
            code: None,
            key: luna_platform::parse_key(c).unwrap(),
            text: Some(c.to_string()),
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        });
        let text = luna_platform::InputEvent::Text {
            text: c.to_string(),
        };
        self.ui.input(vec![key, text]);
        self.handled()
    }
}

#[test]
fn word_left_moves_and_selects_to_word_starts() {
    let mut t = T::new();
    t.set_text("\nthis is some test text.\nthis is some test text.");
    t.set_caret(1, 15);
    t.add_caret(2, 10);
    t.select((1, 10), (1, 15), 0);
    t.select((2, 15), (2, 10), 1);
    t.discard();

    // A left-to-right selection shrinks to the previous word start; a right-to-left one grows.
    assert!(t.key("shift+cmd+ArrowLeft"));
    assert_eq!(t.sels(), ["me ", "some te"]);
    assert_eq!(t.carets(), [(1, 13, Some((1, 10))), (2, 8, Some((2, 15)))]);
    assert_eq!(t.signals(), MOVED);

    // Shift selects to the word start.
    t.ed(|t| {
        t.deselect(None);
        t.set_caret_column(7, 0);
        t.set_caret_column(16, 1);
    });
    t.discard();
    assert!(t.key("shift+cmd+ArrowLeft"));
    assert_eq!(t.sels(), ["is", "tes"]);
    assert_eq!(t.carets(), [(1, 5, Some((1, 7))), (2, 13, Some((2, 16)))]);
    assert_eq!(t.signals(), MOVED);

    // Without Shift the selection goes and the caret moves to the previous word start.
    assert!(t.act("ui_text_caret_word_left"));
    assert_eq!(t.carets(), [(1, 0, None), (2, 8, None)]);
    assert_eq!(t.signals(), MOVED);

    // From a line start to the previous line's end; nothing at the text's start.
    t.ed(|t| {
        t.set_caret_line(0, 0, 0);
        t.set_caret_column(0, 0);
        t.set_caret_column(0, 1);
    });
    t.discard();
    assert!(t.act("ui_text_caret_word_left"));
    assert_eq!(t.carets(), [(0, 0, None), (1, 23, None)]);
    assert_eq!(t.signals(), MOVED);

    // Symbols only: to the line's start.
    t.set_text("#{}");
    t.set_caret(0, 3);
    assert!(t.act("ui_text_caret_word_left"));
    assert_eq!(t.carets(), [(0, 0, None)]);
}

#[test]
fn left_moves_and_selects_by_chars_and_across_lines() {
    let mut t = T::new();
    t.set_text("\nthis is some test text.\nthis is some test text.");
    t.set_caret(1, 7);
    t.select((1, 3), (1, 7), 0);
    t.add_caret(2, 3);
    t.select((2, 7), (2, 3), 1);
    t.discard();

    // A left-to-right selection loses a char; a right-to-left one gains one.
    assert!(t.key("shift+ArrowLeft"));
    assert_eq!(t.sels(), ["s i", "is is"]);
    assert_eq!(t.carets(), [(1, 6, Some((1, 3))), (2, 2, Some((2, 7)))]);
    assert_eq!(t.signals(), MOVED);

    // Without Shift the caret goes to the selection's start.
    assert!(t.act("ui_text_caret_left"));
    assert_eq!(t.carets(), [(1, 3, None), (2, 2, None)]);
    assert_eq!(t.signals(), MOVED);

    assert!(t.act("ui_text_caret_left"));
    assert_eq!(t.carets(), [(1, 2, None), (2, 1, None)]);
    assert_eq!(t.signals(), MOVED);

    // Shift without a selection selects a char.
    assert!(t.key("shift+ArrowLeft"));
    assert_eq!(t.sels(), ["h", "t"]);
    assert_eq!(t.carets(), [(1, 1, Some((1, 2))), (2, 0, Some((2, 1)))]);
    assert_eq!(t.signals(), MOVED);

    // From a line start to the previous line's end; nothing at the text's start.
    t.ed(|t| {
        t.deselect(None);
        t.set_caret_line(0, 0, 0);
        t.set_caret_column(0, 0);
        t.set_caret_column(0, 1);
    });
    t.discard();
    assert!(t.act("ui_text_caret_left"));
    assert_eq!(t.carets(), [(0, 0, None), (1, 23, None)]);
    assert_eq!(t.signals(), MOVED);

    // Shift at a line start selects to the previous line's end.
    t.ed(|t| t.remove_secondary_carets());
    t.set_caret(1, 0);
    t.select((1, 1), (1, 0), 0);
    t.discard();
    assert!(t.key("shift+ArrowLeft"));
    assert_eq!(t.sels(), ["\nt"]);
    assert_eq!(t.carets(), [(0, 0, Some((1, 1)))]);
    assert_eq!(t.signals(), MOVED);

    // Selections that come to overlap merge.
    t.set_caret(1, 4);
    t.select((1, 6), (1, 4), 0);
    t.add_caret(1, 8);
    t.select((1, 8), (1, 6), 1);
    t.discard();
    assert_eq!(t.b().caret_count(), 2);
    assert!(t.key("shift+ArrowLeft"));
    assert_eq!(t.sels(), ["s is "]);
    assert_eq!(t.carets(), [(1, 3, Some((1, 8)))]);
    assert_eq!(t.signals(), MOVED);
}

#[test]
fn word_right_moves_and_selects_to_word_ends() {
    let mut t = T::new();
    t.set_text("this is some test text\n\nthis is some test text");
    t.set_caret(0, 15);
    t.add_caret(2, 10);
    t.select((0, 10), (0, 15), 0);
    t.select((2, 15), (2, 10), 1);
    t.discard();

    // A right-to-left selection shrinks to the next word end; a left-to-right one grows.
    assert!(t.key("shift+cmd+ArrowRight"));
    assert_eq!(t.sels(), ["me test", " te"]);
    assert_eq!(t.carets(), [(0, 17, Some((0, 10))), (2, 12, Some((2, 15)))]);
    assert_eq!(t.signals(), MOVED);

    // Shift selects to the word end.
    t.ed(|t| {
        t.deselect(None);
        t.set_caret_column(13, 0);
        t.set_caret_column(15, 1);
    });
    t.discard();
    assert!(t.key("shift+cmd+ArrowRight"));
    assert_eq!(t.sels(), ["test", "st"]);
    assert_eq!(t.carets(), [(0, 17, Some((0, 13))), (2, 17, Some((2, 15)))]);
    assert_eq!(t.signals(), MOVED);

    // Without Shift the selection goes and the caret moves to the next word end.
    assert!(t.act("ui_text_caret_word_right"));
    assert_eq!(t.carets(), [(0, 22, None), (2, 22, None)]);
    assert_eq!(t.signals(), MOVED);

    // From a line end to the next line's start; nothing at the text's end.
    assert!(t.act("ui_text_caret_word_right"));
    assert_eq!(t.carets(), [(1, 0, None), (2, 22, None)]);
    assert_eq!(t.signals(), MOVED);

    // Symbols only: to the line's end.
    t.set_text("#{}");
    t.set_caret(0, 0);
    assert!(t.act("ui_text_caret_word_right"));
    assert_eq!(t.carets(), [(0, 3, None)]);
}

#[test]
fn right_moves_and_selects_by_chars_and_across_lines() {
    let mut t = T::new();
    t.set_text("this is some test text\n\nthis is some test text");
    t.set_caret(0, 19);
    t.select((0, 15), (0, 19), 0);
    t.add_caret(2, 15);
    t.select((2, 19), (2, 15), 1);
    t.discard();

    // A right-to-left selection loses a char; a left-to-right one gains one.
    assert!(t.key("shift+ArrowRight"));
    assert_eq!(t.sels(), ["st te", "t t"]);
    assert_eq!(t.carets(), [(0, 20, Some((0, 15))), (2, 16, Some((2, 19)))]);
    assert_eq!(t.signals(), MOVED);

    // Without Shift the caret goes to the selection's end.
    assert!(t.act("ui_text_caret_right"));
    assert_eq!(t.carets(), [(0, 20, None), (2, 19, None)]);
    assert_eq!(t.signals(), MOVED);

    assert!(t.act("ui_text_caret_right"));
    assert_eq!(t.carets(), [(0, 21, None), (2, 20, None)]);
    assert_eq!(t.signals(), MOVED);

    // Shift without a selection selects a char.
    assert!(t.key("shift+ArrowRight"));
    assert_eq!(t.sels(), ["t", "x"]);
    assert_eq!(t.carets(), [(0, 22, Some((0, 21))), (2, 21, Some((2, 20)))]);
    assert_eq!(t.signals(), MOVED);

    // From a line end to the next line's start; nothing at the text's end.
    t.ed(|t| {
        t.deselect(None);
        t.set_caret_line(0, 0, 0);
        t.set_caret_column(22, 0);
        t.set_caret_column(22, 1);
    });
    t.discard();
    assert!(t.act("ui_text_caret_right"));
    assert_eq!(t.carets(), [(1, 0, None), (2, 22, None)]);
    assert_eq!(t.signals(), MOVED);

    // Shift at a line end selects to the next line's start.
    t.ed(|t| t.remove_secondary_carets());
    t.set_caret(0, 22);
    t.select((0, 21), (0, 22), 0);
    t.discard();
    assert!(t.key("shift+ArrowRight"));
    assert_eq!(t.sels(), ["t\n"]);
    assert_eq!(t.carets(), [(1, 0, Some((0, 21)))]);
    assert_eq!(t.signals(), MOVED);

    // Selections that come to overlap merge.
    t.set_caret(0, 4);
    t.select((0, 4), (0, 6), 0);
    t.add_caret(0, 8);
    t.select((0, 6), (0, 8), 1);
    t.discard();
    assert_eq!(t.b().caret_count(), 2);
    assert!(t.key("shift+ArrowRight"));
    assert_eq!(t.sels(), [" is s"]);
    assert_eq!(t.carets(), [(0, 9, Some((0, 4)))]);
    assert_eq!(t.signals(), MOVED);
}

#[test]
fn up_moves_by_wrap_rows_keeping_the_carets_x() {
    let mut t = T::new();
    t.wrapped(110.0, 100.0);
    t.set_text(
        "this is some\nother test\nlines\ngo here\nthis is some\nother test\nlines\ngo here",
    );
    t.set_caret(3, 7);
    t.add_caret(7, 7);
    assert_eq!(t.b().caret_count(), 2);
    // Lines 0 and 4 wrap into "this is " and "some".
    // The vertical bar shows after a layout, which narrows the rows.
    t.ui.step();
    t.discard();
    assert!(t.ed(|t| t.is_line_wrapped(0)));

    // Shift selects to the left on the line above.
    assert!(t.key("shift+ArrowUp"));
    assert_eq!(t.sels(), ["\ngo here", "\ngo here"]);
    assert_eq!(t.carets(), [(2, 5, Some((3, 7))), (6, 5, Some((7, 7)))]);
    assert_eq!(t.signals(), MOVED);

    // Without Shift the selection goes and the carets move up.
    assert!(t.act("ui_text_caret_up"));
    assert_eq!(t.carets(), [(1, 8, None), (5, 8, None)]);
    assert_eq!(t.signals(), MOVED);

    // Up to a wrapped line's last row.
    assert!(t.act("ui_text_caret_up"));
    assert_eq!(t.carets(), [(0, 12, None), (4, 12, None)]);
    assert_eq!(t.signals(), MOVED);

    // Up to its first row.
    t.ed(|t| t.set_caret_column(12, 0));
    assert!(t.act("ui_text_caret_up"));
    assert_eq!(t.carets(), [(0, 7, None), (4, 7, None)]);
    assert_eq!(t.signals(), MOVED);

    // From column 0 to a wrapped line's last row.
    t.ed(|t| t.remove_secondary_carets());
    t.set_caret(5, 0);
    assert!(t.act("ui_text_caret_up"));
    assert_eq!(t.carets(), [(4, 8, None)]);

    // To column 0 of its first row.
    assert!(t.act("ui_text_caret_up"));
    assert_eq!(t.carets(), [(4, 0, None)]);
}

#[test]
fn down_moves_by_wrap_rows_keeping_the_carets_x() {
    let mut t = T::new();
    t.wrapped(110.0, 100.0);
    t.set_text(
        "go here\nlines\nother test\nthis is some\ngo here\nlines\nother test\nthis is some",
    );
    t.set_caret(0, 7);
    t.add_caret(4, 7);
    assert_eq!(t.b().caret_count(), 2);
    // Lines 3 and 7 wrap into "this is " and "some".
    // The vertical bar shows after a layout, which narrows the rows.
    t.ui.step();
    t.discard();
    assert!(t.ed(|t| t.is_line_wrapped(3)));

    // Shift selects to the right on the line below.
    assert!(t.key("shift+ArrowDown"));
    assert_eq!(t.sels(), ["\nlines", "\nlines"]);
    assert_eq!(t.carets(), [(1, 5, Some((0, 7))), (5, 5, Some((4, 7)))]);
    assert_eq!(t.signals(), MOVED);

    // Without Shift the selection goes and the carets move down.
    assert!(t.act("ui_text_caret_down"));
    assert_eq!(t.carets(), [(2, 8, None), (6, 8, None)]);
    assert_eq!(t.signals(), MOVED);

    // Down to a wrapped line's first row.
    assert!(t.act("ui_text_caret_down"));
    assert_eq!(t.carets(), [(3, 7, None), (7, 7, None)]);
    assert_eq!(t.signals(), MOVED);

    // Down to its last row.
    t.ed(|t| t.set_caret_column(7, 0));
    assert!(t.act("ui_text_caret_down"));
    assert_eq!(t.carets(), [(3, 12, None), (7, 12, None)]);
    assert_eq!(t.signals(), MOVED);

    // From column 0 of a wrapped line to its last row.
    t.ed(|t| t.remove_secondary_carets());
    t.set_caret(3, 0);
    assert!(t.act("ui_text_caret_down"));
    assert_eq!(t.carets(), [(3, 8, None)]);

    // From there to the next line's start.
    assert!(t.act("ui_text_caret_down"));
    assert_eq!(t.carets(), [(4, 0, None)]);
}

#[test]
fn document_start_leaves_one_caret_at_the_text_start() {
    let mut t = T::new();
    t.wrapped(110.0, 100.0);
    t.set_text("this is some\nother test\nlines\ngo here");
    t.set_caret(4, 7);
    t.add_caret(3, 2);
    assert_eq!(t.b().caret_count(), 2);
    // The vertical bar shows after a layout, which narrows the rows.
    t.ui.step();
    t.discard();
    assert!(t.ed(|t| t.is_line_wrapped(0)));

    assert!(t.key("shift+cmd+Home"));
    assert_eq!(t.text(), "this is some\nother test\nlines\ngo here");
    assert_eq!(t.sels(), ["this is some\nother test\nlines\ngo here"]);
    assert_eq!(t.carets(), [(0, 0, Some((3, 7)))]);
    assert_eq!(t.signals(), MOVED);

    assert!(t.act("ui_text_caret_document_start"));
    assert_eq!(t.text(), "this is some\nother test\nlines\ngo here");
    assert_eq!(t.carets(), [(0, 0, None)]);
    assert_eq!(t.signals(), NOTHING);
}

#[test]
fn document_end_leaves_one_caret_at_the_text_end() {
    let mut t = T::new();
    t.wrapped(110.0, 100.0);
    t.set_text("go here\nlines\nother test\nthis is some");
    t.set_caret(0, 0);
    t.add_caret(1, 0);
    assert_eq!(t.b().caret_count(), 2);
    // The vertical bar shows after a layout, which narrows the rows.
    t.ui.step();
    t.discard();
    assert!(t.ed(|t| t.is_line_wrapped(3)));

    assert!(t.key("shift+cmd+End"));
    assert_eq!(t.text(), "go here\nlines\nother test\nthis is some");
    assert_eq!(t.sels(), ["go here\nlines\nother test\nthis is some"]);
    assert_eq!(t.carets(), [(3, 12, Some((0, 0)))]);
    assert_eq!(t.signals(), MOVED);

    assert!(t.act("ui_text_caret_document_end"));
    assert_eq!(t.text(), "go here\nlines\nother test\nthis is some");
    assert_eq!(t.carets(), [(3, 12, None)]);
    assert_eq!(t.signals(), NOTHING);
}

#[test]
fn line_start_goes_to_the_row_start_then_between_the_indent_and_the_line_start() {
    let mut t = T::new();
    t.wrapped(110.0, 100.0);
    t.set_text("  this is some\n  this is some");
    t.set_caret(0, 14);
    t.add_caret(1, 14);
    assert_eq!(t.b().caret_count(), 2);
    // The vertical bar shows after a layout, which narrows the rows.
    t.ui.step();
    t.discard();
    assert!(t.ed(|t| t.is_line_wrapped(0)));

    assert!(t.key("shift+Home"));
    assert_eq!(t.sels(), ["some", "some"]);
    assert_eq!(t.carets(), [(0, 10, Some((0, 14))), (1, 10, Some((1, 14)))]);
    assert_eq!(t.signals(), MOVED);

    assert!(t.act("ui_text_caret_line_start"));
    assert_eq!(t.carets(), [(0, 2, None), (1, 2, None)]);
    assert_eq!(t.signals(), MOVED);

    assert!(t.act("ui_text_caret_line_start"));
    assert_eq!(t.carets(), [(0, 0, None), (1, 0, None)]);
    assert_eq!(t.signals(), MOVED);

    assert!(t.act("ui_text_caret_line_start"));
    assert_eq!(t.carets(), [(0, 2, None), (1, 2, None)]);
    assert_eq!(t.signals(), MOVED);
}

#[test]
fn line_end_goes_to_the_row_end_then_to_the_line_end() {
    let mut t = T::new();
    t.wrapped(110.0, 100.0);
    t.set_text("  this is some\n  this is some");
    t.set_caret(0, 0);
    t.add_caret(1, 0);
    assert_eq!(t.b().caret_count(), 2);
    // The vertical bar shows after a layout, which narrows the rows.
    t.ui.step();
    t.discard();
    assert!(t.ed(|t| t.is_line_wrapped(0)));

    assert!(t.key("shift+End"));
    assert_eq!(t.sels(), ["  this is", "  this is"]);
    assert_eq!(t.carets(), [(0, 9, Some((0, 0))), (1, 9, Some((1, 0)))]);
    assert_eq!(t.signals(), MOVED);

    assert!(t.act("ui_text_caret_line_end"));
    assert_eq!(t.carets(), [(0, 14, None), (1, 14, None)]);
    assert_eq!(t.signals(), MOVED);
}

#[test]
fn typing_inserts_at_every_caret_replaces_selections_and_overtypes() {
    let mut t = T::new();
    t.set_text("\n");
    t.set_caret(0, 0);
    t.add_caret(1, 0);
    assert_eq!(t.b().caret_count(), 2);
    t.ed(|t| t.insert_text_at_caret("a", None));
    t.discard();
    let lines = [[0, 0], [1, 1]];

    assert!(t.type_key("A"));
    assert_eq!(t.text(), "aA\naA");
    assert_eq!(t.carets(), [(0, 2, None), (1, 2, None)]);
    assert_eq!(t.signals(), changed(&lines));

    // Undo reverts both carets' typing.
    t.ed(|t| t.undo());
    assert_eq!(t.text(), "a\na");
    assert_eq!(t.carets(), [(0, 1, None), (1, 1, None)]);
    assert_eq!(t.signals(), (reversed(&lines), true, true));

    t.ed(|t| t.redo());
    assert_eq!(t.text(), "aA\naA");
    assert_eq!(t.carets(), [(0, 2, None), (1, 2, None)]);
    assert_eq!(t.signals(), changed(&lines));

    // Nothing, and the key is not taken, while not editable.
    t.editable(false);
    assert!(!t.type_key("A"));
    assert_eq!(t.text(), "aA\naA");
    assert_eq!(t.carets(), [(0, 2, None), (1, 2, None)]);
    assert_eq!(t.signals(), NOTHING);
    t.editable(true);

    // Typing replaces the selections.
    let lines = [[0, 0], [0, 0], [1, 1], [1, 1]];
    t.select((0, 0), (0, 1), 0);
    t.select((1, 0), (1, 1), 1);
    assert!(t.type_key("B"));
    assert_eq!(t.text(), "BA\nBA");
    assert_eq!(t.carets(), [(0, 1, None), (1, 1, None)]);
    assert_eq!(t.signals(), changed(&lines));

    // Overtype replaces the char after each caret.
    assert!(t.act("ui_text_toggle_insert_mode"));
    assert!(t.area().overtype);
    assert!(t.type_key("B"));
    assert_eq!(t.text(), "BB\nBB");
    assert_eq!(t.carets(), [(0, 2, None), (1, 2, None)]);
    assert_eq!(t.signals(), changed(&lines));

    // Overtype replaces just the selections.
    t.select((0, 0), (0, 1), 0);
    t.select((1, 0), (1, 1), 1);
    assert!(t.type_key("A"));
    assert_eq!(t.text(), "AB\nAB");
    assert_eq!(t.carets(), [(0, 1, None), (1, 1, None)]);
    assert_eq!(t.signals(), changed(&lines));
    t.area().overtype = false;

    // Tab types a tab.
    let lines = [[0, 0], [1, 1]];
    assert!(t.key("Tab"));
    assert_eq!(t.text(), "A\tB\nA\tB");
    assert_eq!(t.carets(), [(0, 2, None), (1, 2, None)]);
    assert_eq!(t.signals(), changed(&lines));
}

//! Text edits from the keyboard: the editing and caret actions, typing, the clipboard and the
//! overridable actions (Godot's TextEdit input behaviour, `tests/scene/test_text_edit.cpp`).

use luna_ecs::{Entity, EventCursor};
use luna_platform::Services;
use luna_text::{MultilineBuffer, MultilineEdit};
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
        grab_focus(ui.world(), e).unwrap();
        ui.step();
        ui.events();
        let channel = unhandled_channel(ui.world());
        let mut unhandled = EventCursor { channel, next: 0 };
        let _ = ui.world().read_events(&mut unhandled).unwrap().count();
        T { ui, e, unhandled }
    }

    fn ed<R>(&mut self, f: impl FnOnce(&mut MultilineEdit) -> R) -> R {
        text_edit(self.ui.world(), self.e, f).unwrap()
    }

    fn b(&mut self) -> MultilineBuffer {
        text_edit_buffer(self.ui.world(), self.e).unwrap()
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
        let w = self.ui.world();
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
        self.ui.world().resource::<Services>().unwrap().clone()
    }

    fn clipboard(&mut self) -> String {
        self.services().clipboard()
    }

    fn set_clipboard(&mut self, text: &str) {
        self.services().set_clipboard(text);
    }

    fn cut(&mut self) {
        text_edit_cut(self.ui.world(), self.e);
    }

    fn copy(&mut self) {
        text_edit_copy(self.ui.world(), self.e);
    }

    fn paste(&mut self) {
        text_edit_paste(self.ui.world(), self.e);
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
    grab_focus(t.ui.world(), other).unwrap();
    t.ui.step();
    assert_eq!(t.text(), "ka");
}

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

    fn clipboard(&mut self) -> String {
        self.ui.world().resource::<Services>().unwrap().clipboard()
    }

    fn set_clipboard(&mut self, text: &str) {
        let s = self.ui.world().resource::<Services>().unwrap().clone();
        s.set_clipboard(text);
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

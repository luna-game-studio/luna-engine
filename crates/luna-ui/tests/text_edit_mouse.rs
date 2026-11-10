//! The pointer on a text edit: drag, word, line and Shift-click selection, Alt-click carets,
//! dragging text, the middle button and the context menu (Godot's TextEdit mouse oracles).

use luna_ecs::Entity;
use luna_platform::{InputEvent, Modifiers, MouseButton};
use luna_text::{MultilineBuffer, SelectionMode};
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::line_edit::UiTextEdit;
use luna_ui::widgets::text_edit::*;
use luna_ui::*;

const NONE: Modifiers = Modifiers {
    shift: false,
    ctrl: false,
    alt: false,
    meta: false,
};
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..NONE
};
const ALT: Modifiers = Modifiers { alt: true, ..NONE };

/// A focused 200 × 200 text edit and the pointer.
struct Pad {
    ui: UiTestApp,
    e: Entity,
    held: bool,
    last: [f32; 2],
}

impl Pad {
    fn new(text: &str) -> Pad {
        let mut ui = UiTestApp::new();
        let e = ui.spawn("text_edit", ui.root);
        ui.place(e).offsets = [0.0, 0.0, 200.0, 200.0];
        text_edit(ui.registry(), e, |t| t.set_text(text)).unwrap();
        input::grab_focus(ui.registry(), e).unwrap();
        ui.step();
        ui.events();
        Pad {
            ui,
            e,
            held: false,
            last: [0.0; 2],
        }
    }

    fn text(&mut self, text: &str) {
        text_edit(self.ui.registry(), self.e, |t| t.set_text(text)).unwrap();
        self.ui.step();
    }

    /// The centre of the grapheme at (`line`, `col`), like Godot's `get_center` of an integer
    /// rect.
    fn at(&mut self, line: usize, col: usize) -> [f32; 2] {
        let r = text_edit_rect_at(self.ui.registry(), self.e, line, col);
        [r[0] + (r[2] / 2.0).floor(), r[1] + (r[3] / 2.0).floor()]
    }

    /// 2 units right of the centre, past the middle of the grapheme.
    fn past(&mut self, line: usize, col: usize) -> [f32; 2] {
        let [x, y] = self.at(line, col);
        [x + 2.0, y]
    }

    /// A press long after the last one (never a double click).
    fn press(&mut self, p: [f32; 2], m: Modifiers) {
        if self.held {
            // Godot's tests press again without releasing; release where the pointer is.
            self.release(self.last);
        }
        self.ui.advance(1.0);
        self.press_now(p, m);
    }

    /// A press right after the last one.
    fn press_now(&mut self, p: [f32; 2], m: Modifiers) {
        self.ui.input(vec![InputEvent::Modifiers(m)]);
        self.ui.mouse_button(p, MouseButton::Left, true);
        self.ui.input(vec![InputEvent::Modifiers(NONE)]);
        (self.held, self.last) = (true, p);
    }

    fn release(&mut self, p: [f32; 2]) {
        self.ui.mouse_button(p, MouseButton::Left, false);
        self.last = p;
        self.held = false;
    }

    fn motion(&mut self, p: [f32; 2]) {
        self.ui.mouse_motion(p);
        self.last = p;
    }

    /// Godot's `SEND_GUI_DOUBLE_CLICK`: a click, then the second press.
    fn double(&mut self, p: [f32; 2], m: Modifiers) {
        self.press(p, m);
        self.release(p);
        self.press_now(p, m);
    }

    fn b(&mut self) -> MultilineBuffer {
        text_edit_buffer(self.ui.registry(), self.e).unwrap()
    }

    fn edit<R>(&mut self, f: impl FnOnce(&mut luna_text::MultilineEdit) -> R) -> R {
        text_edit(self.ui.registry(), self.e, f).unwrap()
    }

    /// `UiTextEdit::selecting`.
    fn selecting(&mut self, on: bool) {
        self.ui.get_mut::<UiTextEdit>(self.e).selecting = on;
        self.ui.step();
    }

    fn dragging(&mut self) -> bool {
        text_edit_is_dragging_cursor(self.ui.registry(), self.e)
    }
}

/// Selection of caret `c`: (origin line, origin column, caret line, caret column).
fn sel(b: &MultilineBuffer, c: usize) -> (usize, usize, usize, usize) {
    (
        b.selection_origin_line(c),
        b.selection_origin_column(c),
        b.caret_line(c),
        b.caret_column(c),
    )
}

fn caret(b: &MultilineBuffer, c: usize) -> (usize, usize) {
    (b.caret_line(c), b.caret_column(c))
}

#[test]
fn dragging_the_pointer_selects_from_the_press() {
    let mut p = Pad::new("this is some text\nfor selection");

    // Click and drag to make a selection.
    let a = p.at(1, 0);
    p.press(a, NONE);
    let z = p.past(1, 5);
    p.motion(z);
    let b = p.b();
    assert!(b.has_selection(None));
    assert_eq!(b.selected_text(None), "for s");
    assert_eq!(b.selection_mode, SelectionMode::Pointer);
    assert_eq!(sel(&b, 0), (1, 0, 1, 5));
    assert!(b.is_caret_after_selection_origin(0));
    assert!(p.dragging());

    // Releasing finishes.
    p.release(z);
    assert_eq!(p.b().selected_text(None), "for s");
    let m = p.past(1, 9);
    p.motion(m);
    let b = p.b();
    assert_eq!(b.selected_text(None), "for s");
    assert_eq!(sel(&b, 0), (1, 0, 1, 5));
    assert!(b.is_caret_after_selection_origin(0));

    // Clicking clears selection.
    let c = p.past(0, 7);
    p.press(c, NONE);
    let b = p.b();
    assert!(!b.has_selection(None));
    assert_eq!(caret(&b, 0), (0, 7));

    // Cannot select when disabled, but caret still moves.
    p.selecting(false);
    let c = p.at(1, 0);
    p.press(c, NONE);
    assert_eq!(caret(&p.b(), 0), (1, 0));
    let m = p.past(1, 5);
    p.motion(m);
    let b = p.b();
    assert!(!b.has_selection(None));
    assert_eq!(caret(&b, 0), (1, 5));
    p.selecting(true);

    // Only the last caret moves when adding a selection.
    p.edit(|t| {
        t.set_caret_line(0, -1, 0);
        t.set_caret_column(4, 0);
        t.add_caret(0, 15);
        t.select((0, 11), (0, 15), 1);
    });
    let c = p.past(1, 5);
    p.press(c, ALT);
    let m = p.at(1, 0);
    p.motion(m);
    let b = p.b();
    assert_eq!(b.caret_count(), 3);
    assert_eq!(b.selection_mode, SelectionMode::Pointer);
    assert!(!b.has_selection(Some(0)));
    assert_eq!(caret(&b, 0), (0, 4));
    assert!(b.has_selection(Some(1)));
    assert_eq!(sel(&b, 1), (0, 11, 0, 15));
    assert!(b.has_selection(Some(2)));
    assert_eq!(b.selected_text(Some(2)), "for s");
    assert_eq!(sel(&b, 2), (1, 5, 1, 0));
    assert!(!b.is_caret_after_selection_origin(2));

    // Overlapping carets and selections merge.
    let m = p.past(0, 3);
    p.motion(m);
    let b = p.b();
    assert_eq!(b.caret_count(), 1);
    assert_eq!(b.selected_text(None), "s is some text\nfor s");
    assert_eq!(b.selection_mode, SelectionMode::Pointer);
    assert_eq!(sel(&b, 0), (1, 5, 0, 3));
    assert!(!b.is_caret_after_selection_origin(0));

    // Entering text stops selecting.
    p.edit(|t| t.insert_text_at_caret("a", None));
    let b = p.b();
    assert!(!b.has_selection(None));
    assert_eq!(b.text(), "thiaelection");
    assert_eq!(caret(&b, 0), (0, 4));
    p.release(m);
    let m = p.past(0, 10);
    p.motion(m);
    let b = p.b();
    assert!(!b.has_selection(None));
    assert_eq!(caret(&b, 0), (0, 4));

    // Wrapped lines: line 0 wraps 'this is ', 'some text'; line 1 'for ', 'selection'.
    p.ui.get_mut::<UiTextArea>(p.e).wrap_mode = WRAP_BOUNDARY;
    p.text("this is some text\nfor selection");
    p.ui.place(p.e).offsets = [0.0, 0.0, 110.0, 100.0];
    p.ui.step();
    assert!(p.edit(|t| t.is_line_wrapped(0)));

    // Select to the first character of a wrapped row.
    let a = p.at(0, 11);
    p.press(a, NONE);
    let m = p.at(0, 8);
    p.motion(m);
    let b = p.b();
    assert_eq!(b.selected_text(None), "so");
    assert_eq!(b.selection_mode, SelectionMode::Pointer);
    assert_eq!(sel(&b, 0), (0, 10, 0, 8));
    assert!(p.dragging());
}

#[test]
fn a_double_click_selects_words_and_dragging_grows_by_words() {
    let mut p = Pad::new("this is some text\nfor selection\n");

    // Double click to select a word.
    let c = p.past(1, 2);
    p.double(c, NONE);
    let b = p.b();
    assert_eq!(b.selected_text(None), "for");
    assert_eq!(b.selection_mode, SelectionMode::Word);
    assert_eq!(sel(&b, 0), (1, 0, 1, 3));
    assert!(b.is_caret_after_selection_origin(0));

    // Moving the pointer selects whole words.
    let m = p.past(1, 6);
    p.motion(m);
    let b = p.b();
    assert_eq!(b.selected_text(None), "for selection");
    assert_eq!(b.selection_mode, SelectionMode::Word);
    assert_eq!(sel(&b, 0), (1, 0, 1, 13));
    assert!(p.dragging());

    // A word before the first one reverses the direction and keeps the first word.
    let m = p.at(0, 10);
    p.motion(m);
    let b = p.b();
    assert_eq!(b.selected_text(None), "some text\nfor");
    assert_eq!(sel(&b, 0), (1, 3, 0, 8));
    assert!(!b.is_caret_after_selection_origin(0));

    // Releasing finishes.
    p.release(m);
    assert_eq!(p.b().selected_text(None), "some text\nfor");
    let m = p.at(1, 2);
    p.motion(m);
    assert_eq!(p.b().selected_text(None), "some text\nfor");
    p.edit(|t| t.deselect(None));

    // Word mode starts on an empty line too.
    let c = p.past(2, 0);
    p.double(c, NONE);
    let b = p.b();
    assert!(!b.has_selection(None));
    assert_eq!(b.selection_mode, SelectionMode::Word);
    assert_eq!(caret(&b, 0), (2, 0));
    let m = p.at(1, 9);
    p.motion(m);
    let b = p.b();
    assert_eq!(b.selected_text(None), "selection\n");
    assert_eq!(sel(&b, 0), (2, 0, 1, 4));

    // Clicking clears selection.
    let c = p.at(0, 0);
    p.press(c, NONE);
    let b = p.b();
    assert!(!b.has_selection(None));
    assert_eq!(caret(&b, 0), (0, 0));
    p.release(c);

    // A word is selected from its left and its right end.
    let c = p.past(0, 8);
    p.double(c, NONE);
    let b = p.b();
    assert_eq!(b.selected_text(None), "some");
    assert_eq!(sel(&b, 0), (0, 8, 0, 12));
    let c = p.past(0, 12);
    p.double(c, NONE);
    let b = p.b();
    assert_eq!(b.selected_text(None), "some");
    assert_eq!(b.selection_mode, SelectionMode::Word);
    assert_eq!(sel(&b, 0), (0, 8, 0, 12));

    let m = p.at(1, 9);
    p.motion(m);
    let b = p.b();
    assert_eq!(b.selected_text(None), "some text\nfor selection");
    assert_eq!(sel(&b, 0), (0, 8, 1, 13));
    let m = p.at(0, 10);
    p.motion(m);
    let b = p.b();
    assert_eq!(b.selected_text(None), "some");
    assert_eq!(sel(&b, 0), (0, 8, 0, 12));
    // Godot releases at (0, 15) without moving the pointer there.
    p.release(m);

    // Alt adds a selection without touching the old one.
    let c = p.past(1, 5);
    p.press(c, ALT);
    let m = p.past(1, 8);
    p.motion(m);
    let b = p.b();
    assert_eq!(b.selection_mode, SelectionMode::Pointer);
    assert_eq!(b.caret_count(), 2);
    assert_eq!(b.selected_text(Some(0)), "some");
    assert_eq!(sel(&b, 0), (0, 8, 0, 12));
    assert_eq!(b.selected_text(Some(1)), "ele");
    assert_eq!(sel(&b, 1), (1, 5, 1, 8));

    // Shift and a double click extend the selection in word mode.
    let r = p.at(1, 8);
    p.release(r);
    p.edit(|t| t.remove_secondary_carets());
    let c = p.past(1, 7);
    p.double(c, SHIFT);
    let b = p.b();
    assert_eq!(b.selection_mode, SelectionMode::Word);
    assert_eq!(b.selected_text(None), "some text\nfor selection");
    assert_eq!(sel(&b, 0), (0, 8, 1, 13));

    // Cannot select when disabled, but the caret still moves to the end of the word.
    p.selecting(false);
    let c = p.past(1, 1);
    p.double(c, NONE);
    let b = p.b();
    assert!(!b.has_selection(None));
    assert_eq!(caret(&b, 0), (1, 3));
    p.selecting(true);

    // Word mode starts off a word too.
    p.text("this is  some text\nwith an extra space\n");
    let c = p.past(0, 8);
    p.double(c, NONE);
    let b = p.b();
    assert_eq!(b.selection_mode, SelectionMode::Word);
    assert!(!b.has_selection(None));
    assert_eq!(caret(&b, 0), (0, 8));
    let m = p.at(1, 13);
    p.motion(m);
    let b = p.b();
    assert_eq!(b.selected_text(None), " some text\nwith an extra");
    assert_eq!(sel(&b, 0), (0, 8, 1, 13));

    // The direction reverses without keeping the earlier selection.
    let m = p.at(0, 0);
    p.motion(m);
    let b = p.b();
    assert_eq!(b.selected_text(None), "this is ");
    assert_eq!(sel(&b, 0), (0, 8, 0, 0));

    // Back at the first point, nothing is selected.
    let m = p.past(0, 8);
    p.motion(m);
    let b = p.b();
    assert_eq!(b.selection_mode, SelectionMode::Word);
    assert!(!b.has_selection(None));
    assert_eq!(caret(&b, 0), (0, 8));
}

#[test]
fn a_triple_click_selects_lines_and_dragging_grows_by_lines() {
    let mut p = Pad::new("this is some text\nfor selection\nwith 3 lines");
    let triple = |p: &mut Pad, line: usize, col: usize, past: bool, m: Modifiers| {
        let c = if past {
            p.past(line, col)
        } else {
            p.at(line, col)
        };
        p.double(c, m);
        let c = p.at(line, col);
        p.release(c);
        p.press_now(c, m);
    };

    triple(&mut p, 1, 2, false, NONE);
    let b = p.b();
    assert_eq!(b.selected_text(None), "for selection\n");
    assert_eq!(b.selection_mode, SelectionMode::Line);
    assert_eq!(sel(&b, 0), (1, 0, 2, 0));
    assert!(b.is_caret_after_selection_origin(0));

    // Moving selects whole lines; above reverses the direction.
    let m = p.at(0, 10);
    p.motion(m);
    let b = p.b();
    assert_eq!(b.selected_text(None), "this is some text\nfor selection");
    assert_eq!(b.selection_mode, SelectionMode::Line);
    assert_eq!(sel(&b, 0), (1, 13, 0, 0));
    assert!(!b.is_caret_after_selection_origin(0));
    assert!(p.dragging());

    // Down to the last line the caret goes to its end.
    let m = p.at(2, 10);
    p.motion(m);
    let b = p.b();
    assert_eq!(b.selected_text(None), "for selection\nwith 3 lines");
    assert_eq!(sel(&b, 0), (1, 0, 2, 12));

    // Releasing finishes.
    p.release(m);
    let m = p.at(1, 2);
    p.motion(m);
    assert_eq!(p.b().selected_text(None), "for selection\nwith 3 lines");

    // Clicking clears selection.
    let c = p.at(0, 0);
    p.press(c, NONE);
    let b = p.b();
    assert!(!b.has_selection(None));
    assert_eq!(caret(&b, 0), (0, 0));
    p.release(c);

    // Line mode starts on an empty line.
    p.text("this is some text\n\nfor selection\nwith 4 lines");
    triple(&mut p, 1, 0, true, NONE);
    let b = p.b();
    assert_eq!(b.selected_text(None), "\n");
    assert_eq!(b.selection_mode, SelectionMode::Line);
    assert_eq!(sel(&b, 0), (1, 0, 2, 0));
    let m = p.at(2, 9);
    p.motion(m);
    let b = p.b();
    assert_eq!(b.selected_text(None), "\nfor selection\n");
    assert_eq!(sel(&b, 0), (1, 0, 3, 0));

    // Alt adds a selection without touching the old one.
    let c = p.at(0, 3);
    p.press(c, ALT);
    let m = p.past(0, 4);
    p.motion(m);
    let b = p.b();
    assert_eq!(b.selection_mode, SelectionMode::Pointer);
    assert_eq!(b.caret_count(), 2);
    assert_eq!(b.selected_text(Some(0)), "\nfor selection\n");
    assert_eq!(sel(&b, 0), (1, 0, 3, 0));
    assert_eq!(b.selected_text(Some(1)), "is");
    assert_eq!(sel(&b, 1), (0, 2, 0, 4));
    p.release(m);
    p.edit(|t| {
        t.remove_secondary_carets();
        t.deselect(None);
    });

    // The last line selected puts the caret at its end.
    triple(&mut p, 3, 3, false, NONE);
    let b = p.b();
    assert_eq!(b.selection_mode, SelectionMode::Line);
    assert_eq!(b.selected_text(None), "with 4 lines");
    assert_eq!(sel(&b, 0), (3, 0, 3, 12));

    // Above reverses the direction.
    let m = p.at(2, 10);
    p.motion(m);
    let b = p.b();
    assert_eq!(b.selected_text(None), "for selection\nwith 4 lines");
    assert_eq!(sel(&b, 0), (3, 12, 2, 0));
    p.release(m);

    // Shift and a triple click extend the selection and restart line mode.
    triple(&mut p, 0, 9, true, SHIFT);
    let b = p.b();
    assert_eq!(b.selection_mode, SelectionMode::Line);
    assert_eq!(
        b.selected_text(None),
        "this is some text\n\nfor selection\nwith 4 lines"
    );
    assert_eq!(sel(&b, 0), (3, 12, 0, 0));

    // Cannot select when disabled, but the caret moves to the start of the next line.
    p.selecting(false);
    triple(&mut p, 0, 2, false, NONE);
    let b = p.b();
    assert!(!b.has_selection(None));
    assert_eq!(caret(&b, 0), (1, 0));
}

#[test]
fn shift_click_selects_from_the_caret() {
    let mut p = Pad::new("this is some text\nfor selection");
    let click = |p: &mut Pad, at: [f32; 2], m: Modifiers| {
        p.ui.advance(1.0);
        p.press(at, m);
    };

    // Shift click selects from the previous caret position.
    let c = p.past(1, 1);
    click(&mut p, c, NONE);
    p.release(c);
    let c = p.past(1, 5);
    click(&mut p, c, SHIFT);
    let b = p.b();
    assert_eq!(b.selected_text(None), "or s");
    assert_eq!(b.selection_mode, SelectionMode::Pointer);
    assert_eq!(sel(&b, 0), (1, 1, 1, 5));
    assert!(b.is_caret_after_selection_origin(0));
    p.release(c);

    // Above switches the direction from the first position.
    let c = p.past(0, 6);
    click(&mut p, c, SHIFT);
    let b = p.b();
    assert_eq!(b.selected_text(None), "s some text\nf");
    assert_eq!(sel(&b, 0), (1, 1, 0, 6));
    assert!(!b.is_caret_after_selection_origin(0));
    p.release(c);

    // Clicking clears selection.
    let c = p.past(1, 7);
    click(&mut p, c, NONE);
    p.release(c);
    let b = p.b();
    assert!(!b.has_selection(None));
    assert_eq!(caret(&b, 0), (1, 7));

    // Cannot select when disabled, but the caret moves.
    p.selecting(false);
    let c = p.at(1, 0);
    click(&mut p, c, NONE);
    p.release(c);
    assert_eq!(caret(&p.b(), 0), (1, 0));
    let c = p.past(1, 5);
    click(&mut p, c, SHIFT);
    let b = p.b();
    assert!(!b.has_selection(None));
    assert_eq!(caret(&b, 0), (1, 5));
    p.release(c);
    p.selecting(true);

    // Shift click selects from a caret moved by code.
    let c = p.past(0, 1);
    click(&mut p, c, NONE);
    p.release(c);
    p.edit(|t| t.set_caret_column(5, 0));
    let c = p.past(0, 13);
    click(&mut p, c, SHIFT);
    let b = p.b();
    assert_eq!(b.selected_text(None), "is some ");
    assert_eq!(sel(&b, 0), (0, 5, 0, 13));
    p.release(c);
    p.edit(|t| t.deselect(None));

    // Shift click with a selection moves its caret end.
    p.edit(|t| t.select((1, 2), (1, 5), 0));
    let c = p.past(1, 8);
    click(&mut p, c, SHIFT);
    let b = p.b();
    assert_eq!(b.selected_text(None), "r sele");
    assert_eq!(sel(&b, 0), (1, 2, 1, 8));
    p.release(c);
    p.edit(|t| t.deselect(None));

    // Shift selecting after word mode keeps the word selected.
    let c = p.past(0, 6);
    p.double(c, NONE);
    p.release(c);
    let b = p.b();
    assert_eq!(b.selected_text(None), "is");
    assert_eq!(sel(&b, 0), (0, 5, 0, 7));
    let c = p.past(0, 10);
    click(&mut p, c, SHIFT);
    let b = p.b();
    assert_eq!(b.selection_mode, SelectionMode::Pointer);
    assert_eq!(b.selected_text(None), "is so");
    assert_eq!(sel(&b, 0), (0, 5, 0, 10));
    let m = p.at(0, 3);
    p.motion(m);
    let b = p.b();
    assert_eq!(b.selection_mode, SelectionMode::Pointer);
    assert_eq!(b.selected_text(None), "is is");
    assert_eq!(sel(&b, 0), (0, 7, 0, 2));
}

const CTRL: Modifiers = Modifiers { ctrl: true, ..NONE };

impl Pad {
    fn hold(&mut self, m: Modifiers) {
        self.ui.input(vec![InputEvent::Modifiers(m)]);
    }

    fn dnd(&mut self) -> bool {
        input::dragging(self.ui.registry())
    }

    /// The payload of the drag in progress.
    fn drag_data(&mut self) -> String {
        let w = self.ui.registry();
        let ui = w.find_singleton(UI).unwrap();
        let blob = w.register_blob(input::DRAG_DATA);
        String::from_utf8_lossy(w.blob(ui, blob).unwrap_or_default()).into_owned()
    }

    fn over_selection(&mut self) -> bool {
        let p = self.last;
        let at = text_edit_line_column_at(self.ui.registry(), self.e, p, true, true).unwrap();
        self.b()
            .selection_at_line_column(at.0, at.1, true, true)
            .is_some()
    }

    /// A second 200 × 200 text edit 400 units right.
    fn other(&mut self) -> Entity {
        let t = self.ui.spawn("text_edit", self.ui.root);
        self.ui.place(t).offsets = [400.0, 0.0, 600.0, 200.0];
        self.ui.step();
        t
    }

    /// 2 units right of the centre of (`line`, `col`) on the text edit 400 units right.
    fn past_on(&mut self, t: Entity, line: usize, col: usize) -> [f32; 2] {
        let r = text_edit_rect_at(self.ui.registry(), t, line, col);
        [
            400.0 + r[0] + (r[2] / 2.0).floor() + 2.0,
            r[1] + (r[3] / 2.0).floor(),
        ]
    }
}

fn buffer(p: &mut Pad, e: Entity) -> MultilineBuffer {
    text_edit_buffer(p.ui.registry(), e).unwrap()
}

#[test]
fn the_selection_drags_and_drops_inside_the_text() {
    let mut p = Pad::new("drag test\ndrop here ''");

    // Drag and drop the selected text at the pointer.
    p.edit(|t| t.select((0, 0), (0, 4), 0));
    let c = p.past(0, 2);
    p.press(c, NONE);
    assert!(p.over_selection());
    let m = p.past(0, 7);
    p.motion(m);
    assert!(p.dnd());
    assert_eq!(p.drag_data(), "drag");
    assert_eq!(sel(&p.b(), 0), (0, 0, 0, 4));
    let m = p.past(1, 11);
    p.motion(m);
    p.release(m);
    assert!(!p.dnd());
    let b = p.b();
    assert_eq!(b.text(), " test\ndrop here 'drag'");
    assert_eq!(sel(&b, 0), (1, 11, 1, 15));

    // Undo and redo.
    p.edit(|t| t.undo());
    let b = p.b();
    assert_eq!(b.text(), "drag test\ndrop here ''");
    assert!(b.has_selection(None));
    assert_eq!(sel(&b, 0), (0, 0, 0, 4));
    p.edit(|t| t.redo());
    let b = p.b();
    assert_eq!(b.text(), " test\ndrop here 'drag'");
    assert_eq!(sel(&b, 0), (1, 11, 1, 15));

    // Ctrl held when dropping keeps the dragged text.
    p.edit(|t| t.select((1, 10), (1, 16), 0));
    let c = p.past(1, 12);
    p.press(c, NONE);
    assert!(p.over_selection());
    let m = p.past(1, 7);
    p.motion(m);
    assert!(p.dnd());
    assert_eq!(p.drag_data(), "'drag'");
    let m = p.at(0, 0);
    p.motion(m);
    p.hold(CTRL);
    p.release(m);
    p.hold(NONE);
    assert!(!p.dnd());
    let b = p.b();
    assert_eq!(b.text(), "'drag' test\ndrop here 'drag'");
    assert_eq!(sel(&b, 0), (0, 0, 0, 6));

    // With several carets every selection is dragged.
    p.edit(|t| {
        t.select((0, 11), (0, 7), 0);
        t.add_caret(1, 2);
        t.select((1, 2), (1, 4), 1);
        t.add_caret(1, 12);
    });
    let c = p.past(1, 3);
    p.press(c, NONE);
    let m = p.past(1, 12);
    p.motion(m);
    assert!(p.dnd());
    assert_eq!(p.drag_data(), "test\nop");
    // Carets go when dropping, not when dragging.
    let b = p.b();
    assert_eq!(b.caret_count(), 3);
    assert_eq!(sel(&b, 0), (0, 11, 0, 7));
    assert_eq!(sel(&b, 1), (1, 2, 1, 4));
    assert!(!b.has_selection(Some(2)));
    assert_eq!(caret(&b, 2), (1, 12));
    let m = p.past(1, 9);
    p.motion(m);
    p.release(m);
    assert!(!p.dnd());
    let b = p.b();
    assert_eq!(b.text(), "'drag' \ndr heretest\nop 'drag'");
    assert_eq!(b.caret_count(), 1);
    assert_eq!(sel(&b, 0), (1, 7, 2, 2));

    // A drop onto the dragged selection does nothing.
    p.edit(|t| t.select((1, 3), (1, 7), 0));
    let c = p.past(1, 6);
    p.press(c, NONE);
    let m = p.past(0, 1);
    p.motion(m);
    assert!(p.dnd());
    assert_eq!(p.drag_data(), "here");
    let m = p.past(1, 7);
    p.motion(m);
    p.release(m);
    assert!(!p.dnd());
    let b = p.b();
    assert_eq!(b.text(), "'drag' \ndr heretest\nop 'drag'");
    assert_eq!(b.caret_count(), 1);
    assert_eq!(sel(&b, 0), (1, 3, 1, 7));

    // Without drag and drop selection a drag selects.
    p.ui.get_mut::<UiTextEdit>(p.e).drag_and_drop = false;
    p.edit(|t| t.select((0, 1), (0, 5), 0));
    let c = p.past(0, 2);
    p.press(c, NONE);
    assert!(!p.over_selection());
    let m = p.past(1, 7);
    p.motion(m);
    assert!(!p.dnd());
    p.release(m);
    let b = p.b();
    assert_eq!(b.text(), "'drag' \ndr heretest\nop 'drag'");
    assert_eq!(sel(&b, 0), (0, 2, 1, 7));
    p.ui.get_mut::<UiTextEdit>(p.e).drag_and_drop = true;

    // Escape cancels the drag.
    p.edit(|t| t.select((0, 1), (0, 5), 0));
    let c = p.past(0, 3);
    p.press(c, NONE);
    let m = p.past(0, 1);
    p.motion(m);
    assert!(p.dnd());
    assert_eq!(p.drag_data(), "drag");
    p.ui.key("Escape", true);
    assert!(!p.dnd());
    let b = p.b();
    assert_eq!(b.text(), "'drag' \ndr heretest\nop 'drag'");
    assert_eq!(sel(&b, 0), (0, 1, 0, 5));
}

#[test]
fn keys_cancel_a_drag_of_the_selection() {
    let mut p = Pad::new("'drag' \ndr heretest\nop 'drag'");

    // A caret move cancels the drag.
    p.edit(|t| t.select((0, 1), (0, 5), 0));
    let c = p.past(0, 3);
    p.press(c, NONE);
    let m = p.past(0, 1);
    p.motion(m);
    assert!(p.dnd());
    p.ui.action("ui_text_caret_right");
    assert!(!p.dnd());
    let b = p.b();
    assert_eq!(b.text(), "'drag' \ndr heretest\nop 'drag'");
    assert!(!b.has_selection(None));
    assert_eq!(caret(&b, 0), (0, 5));

    // So does typing.
    p.edit(|t| t.select((0, 1), (0, 5), 0));
    let c = p.past(0, 3);
    p.press(c, NONE);
    let m = p.past(0, 1);
    p.motion(m);
    assert!(p.dnd());
    p.ui.text("A");
    assert!(!p.dnd());
    let b = p.b();
    assert_eq!(b.text(), "'A' \ndr heretest\nop 'drag'");
    assert!(!b.has_selection(None));
    assert_eq!(caret(&b, 0), (0, 2));
}

#[test]
fn the_selection_drags_to_another_text_edit() {
    let mut p = Pad::new("drag me");
    let t = p.other();
    p.edit(|t| t.select_all());
    assert_eq!(sel(&p.b(), 0), (0, 0, 0, 7));

    // Drag text between text edits.
    let c = p.at(0, 0);
    p.press(c, NONE);
    assert!(p.over_selection());
    let m = p.at(0, 7);
    p.motion(m);
    assert!(p.dnd());
    assert_eq!(p.drag_data(), "drag me");
    assert_eq!(sel(&p.b(), 0), (0, 0, 0, 7));
    let lh = text_edit_line_height(p.ui.registry(), t);
    let line0 = [401.0, (lh / 2.0).floor()];
    p.motion(line0);
    assert!(p.dnd());
    p.release(line0);
    assert!(!p.dnd());
    let b = p.b();
    assert_eq!(b.text(), "");
    assert!(!b.has_selection(None));
    assert_eq!(caret(&b, 0), (0, 0));
    let bt = buffer(&mut p, t);
    assert_eq!(bt.text(), "drag me");
    assert_eq!(sel(&bt, 0), (0, 0, 0, 7));

    // Each text edit undoes and redoes on its own.
    p.edit(|t| t.undo());
    assert_eq!(p.b().text(), "drag me");
    assert_eq!(sel(&p.b(), 0), (0, 0, 0, 7));
    assert_eq!(buffer(&mut p, t).text(), "drag me");
    text_edit(p.ui.registry(), t, |t| t.undo());
    assert_eq!(buffer(&mut p, t).text(), "");
    assert!(!buffer(&mut p, t).has_selection(None));
    p.edit(|t| t.redo());
    assert_eq!(p.b().text(), "");
    assert_eq!(buffer(&mut p, t).text(), "");
    text_edit(p.ui.registry(), t, |t| t.redo());
    let bt = buffer(&mut p, t);
    assert_eq!(bt.text(), "drag me");
    assert_eq!(sel(&bt, 0), (0, 0, 0, 7));

    // Ctrl held keeps the dragged text.
    p.text("drag test\ndrop test");
    text_edit(p.ui.registry(), t, |t| {
        t.select((0, 0), (0, 3), 0);
        t.add_caret(0, 5);
    });
    p.edit(|t| {
        t.select((0, 5), (0, 7), 0);
        t.add_caret(0, 1);
        t.select((0, 1), (0, 0), 1);
    });
    let c = p.past(0, 5);
    p.press(c, NONE);
    let m = p.at(1, 6);
    p.motion(m);
    assert!(p.dnd());
    assert_eq!(p.drag_data(), "d\nte");
    p.hold(CTRL);
    let to = p.past_on(t, 0, 6);
    p.motion(to);
    p.release(to);
    p.hold(NONE);
    assert!(!p.dnd());
    let b = p.b();
    assert_eq!(b.text(), "drag test\ndrop test");
    assert_eq!(b.caret_count(), 2);
    assert!(!b.has_selection(None));
    assert_eq!((caret(&b, 0), caret(&b, 1)), ((0, 7), (0, 0)));
    let bt = buffer(&mut p, t);
    assert_eq!(bt.text(), "drag md\ntee");
    assert_eq!(bt.caret_count(), 1);
    assert_eq!(sel(&bt, 0), (0, 6, 1, 2));

    // A drop onto a selection deletes it first.
    p.ui.get_mut::<UiTextEdit>(p.e).deselect_on_focus_loss = false;
    p.ui.get_mut::<UiTextEdit>(t).deselect_on_focus_loss = false;
    p.ui.step();
    p.edit(|t| {
        t.remove_secondary_carets();
        t.select((0, 5), (0, 9), 0);
    });
    text_edit(p.ui.registry(), t, |t| t.select((0, 6), (0, 8), 0));
    let c = p.past(0, 6);
    p.press(c, NONE);
    let m = p.at(1, 7);
    p.motion(m);
    assert!(p.dnd());
    assert_eq!(p.drag_data(), "test");
    let to = p.past_on(t, 0, 7);
    p.motion(to);
    p.release(to);
    assert!(!p.dnd());
    let b = p.b();
    assert_eq!(b.text(), "drag \ndrop test");
    assert!(!b.has_selection(None));
    assert_eq!(caret(&b, 0), (0, 5));
    let bt = buffer(&mut p, t);
    assert_eq!(bt.text(), "drag mdtest\ntee");
    assert_eq!(bt.caret_count(), 1);
    assert_eq!(sel(&bt, 0), (0, 7, 0, 11));
    p.ui.get_mut::<UiTextEdit>(p.e).deselect_on_focus_loss = true;
    p.ui.get_mut::<UiTextEdit>(t).deselect_on_focus_loss = true;

    // A target without drag and drop selection still takes drops.
    p.ui.get_mut::<UiTextEdit>(t).drag_and_drop = false;
    p.ui.step();
    p.edit(|t| t.select((0, 4), (0, 5), 0));
    text_edit(p.ui.registry(), t, |t| t.deselect(None));
    let c = p.past(0, 4);
    p.press(c, NONE);
    let m = p.past(1, 7);
    p.motion(m);
    assert!(p.dnd());
    assert_eq!(p.drag_data(), " ");
    let to = p.past_on(t, 0, 7);
    p.motion(to);
    p.release(to);
    assert!(!p.dnd());
    assert_eq!(p.b().text(), "drag\ndrop test");
    assert_eq!(caret(&p.b(), 0), (0, 4));
    let bt = buffer(&mut p, t);
    assert_eq!(bt.text(), "drag md test\ntee");
    assert_eq!(sel(&bt, 0), (0, 7, 0, 8));
    p.ui.get_mut::<UiTextEdit>(t).drag_and_drop = true;

    // A read-only target takes nothing.
    p.ui.get_mut::<UiTextEdit>(t).editable = false;
    p.ui.step();
    p.edit(|t| t.select((0, 1), (0, 4), 0));
    text_edit(p.ui.registry(), t, |t| t.deselect(None));
    let c = p.past(0, 2);
    p.press(c, NONE);
    let m = p.past(1, 7);
    p.motion(m);
    assert!(p.dnd());
    assert_eq!(p.drag_data(), "rag");
    let to = p.past_on(t, 0, 2);
    p.motion(to);
    p.release(to);
    assert!(!p.dnd());
    assert_eq!(p.b().text(), "drag\ndrop test");
    assert_eq!(buffer(&mut p, t).text(), "drag md test\ntee");
    assert!(p.b().has_selection(None));
    assert!(!buffer(&mut p, t).has_selection(None));
    p.ui.get_mut::<UiTextEdit>(t).editable = true;

    // A read-only source drags without losing its text.
    p.ui.get_mut::<UiTextEdit>(p.e).editable = false;
    p.ui.step();
    p.edit(|t| t.select((0, 0), (0, 4), 0));
    let c = p.past(0, 2);
    p.press(c, NONE);
    let m = p.past(1, 7);
    p.motion(m);
    assert!(p.dnd());
    assert_eq!(p.drag_data(), "drag");
    let to = p.past_on(t, 0, 4);
    p.motion(to);
    p.release(to);
    assert!(!p.dnd());
    let b = p.b();
    assert_eq!(b.text(), "drag\ndrop test");
    assert!(!b.has_selection(None));
    assert_eq!(caret(&b, 0), (0, 4));
    let bt = buffer(&mut p, t);
    assert_eq!(bt.text(), "dragdrag md test\ntee");
    assert_eq!(sel(&bt, 0), (0, 4, 0, 8));
}

impl Pad {
    fn services(&mut self) -> luna_platform::Services {
        luna_platform_module::services(self.ui.registry()).unwrap()
    }

    /// The kinds and `i` payloads of this text edit's unread events named in `kinds`.
    fn signals(&mut self, kinds: &[&str]) -> Vec<(String, [i64; 2])> {
        let e = self.e;
        let evs = self.ui.events();
        (evs.into_iter())
            .filter(|(ev, _)| ev.source == Some(e))
            .map(|(ev, _)| (self.ui.kind_name(ev.kind), ev.i))
            .filter(|(k, _)| kinds.contains(&k.as_str()))
            .collect()
    }

    fn middle(&mut self, p: [f32; 2]) {
        self.ui.mouse_button(p, MouseButton::Middle, true);
        self.ui.mouse_button(p, MouseButton::Middle, false);
        self.last = p;
    }

    fn right(&mut self, p: [f32; 2]) {
        self.ui.mouse_button(p, MouseButton::Right, true);
        self.ui.mouse_button(p, MouseButton::Right, false);
        self.last = p;
    }
}

fn sig(kind: &str, i: [i64; 2]) -> (String, [i64; 2]) {
    (kind.to_string(), i)
}

const EDITS: &[&str] = &[
    "text_set",
    "text_changed",
    "lines_edited_from",
    "caret_changed",
];

#[test]
fn the_middle_button_pastes_the_primary_selection() {
    let mut p = Pad::new("");
    let s = p.services();
    s.set_clipboard("");
    s.set_primary("");

    // Selecting with the pointer fills the primary selection.
    p.text("this is\nsome\n\ntext");
    p.signals(EDITS);
    let c = p.past(0, 2);
    p.press(c, NONE);
    let m = p.past(1, 3);
    p.motion(m);
    p.release(m);
    assert_eq!(s.clipboard(), "");
    assert_eq!(s.primary(), "is is\nsom");
    let b = p.b();
    assert_eq!(b.text(), "this is\nsome\n\ntext");
    assert_eq!(b.selected_text(None), "is is\nsom");
    assert_eq!(sel(&b, 0), (0, 2, 1, 3));
    let edits = p.signals(&["text_set", "text_changed", "lines_edited_from"]);
    assert_eq!(edits, vec![]);

    // A middle click pastes at the pointer.
    let c = p.past(3, 2);
    p.middle(c);
    assert_eq!(s.primary(), "is is\nsom");
    let b = p.b();
    assert_eq!(b.text(), "this is\nsome\n\nteis is\nsomxt");
    assert!(!b.has_selection(None));
    assert_eq!(caret(&b, 0), (4, 3));
    let edits = p.signals(EDITS);
    assert!(
        edits.contains(&sig("lines_edited_from", [3, 4])),
        "{edits:?}"
    );
    assert!(edits.contains(&sig("text_changed", [0, 0])));
    assert!(edits.contains(&sig("caret_changed", [0, 0])));

    // One caret: at the pointer.
    p.text("this is\nsome\n\ntext");
    let m = p.past(0, 1);
    p.motion(m);
    p.signals(EDITS);
    s.set_primary("paste");
    text_edit_paste_primary(p.ui.registry(), p.e);
    p.ui.step();
    assert_eq!(s.primary(), "paste");
    let b = p.b();
    assert_eq!(b.text(), "tpastehis is\nsome\n\ntext");
    assert!(!b.has_selection(None));
    assert_eq!(caret(&b, 0), (0, 6));
    let edits = p.signals(&["lines_edited_from"]);
    assert_eq!(edits, vec![sig("lines_edited_from", [0, 0])]);

    // Several carets: at each.
    p.text("this is\nsome\n\ntext");
    p.edit(|t| {
        t.set_caret_line(1, -1, 0);
        t.set_caret_column(0, 0);
        t.add_caret(2, 0);
    });
    let m = p.past(0, 1);
    p.motion(m);
    p.signals(EDITS);
    text_edit_paste_primary(p.ui.registry(), p.e);
    p.ui.step();
    let b = p.b();
    assert_eq!(b.text(), "this is\npastesome\npaste\ntext");
    assert_eq!(b.caret_count(), 2);
    assert_eq!((caret(&b, 0), caret(&b, 1)), ((1, 5), (2, 5)));
    let edits = p.signals(&["lines_edited_from"]);
    let expected = vec![
        sig("lines_edited_from", [1, 1]),
        sig("lines_edited_from", [2, 2]),
    ];
    assert_eq!(edits, expected);

    // Nothing while read-only.
    p.text("this is\nsome\n\ntext");
    p.edit(|t| {
        t.set_caret_line(0, -1, 0);
        t.set_caret_column(4, 0);
    });
    let m = p.past(1, 3);
    p.motion(m);
    p.signals(EDITS);
    s.set_clipboard("no paste");
    p.ui.get_mut::<UiTextEdit>(p.e).editable = false;
    p.ui.step();
    text_edit_paste_primary(p.ui.registry(), p.e);
    p.ui.get_mut::<UiTextEdit>(p.e).editable = true;
    p.ui.step();
    assert_eq!(s.clipboard(), "no paste");
    let b = p.b();
    assert_eq!(b.text(), "this is\nsome\n\ntext");
    assert_eq!(caret(&b, 0), (0, 4));
    assert_eq!(
        p.signals(&["text_changed", "lines_edited_from", "caret_changed"]),
        vec![]
    );
}

const LOREM: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit. Donec vasius \
                     mattis leo, sed porta ex lacinia bibendum. Nunc bibendum pellentesque.";

#[test]
fn a_right_click_opens_the_context_menu_while_it_is_on() {
    let mut p = Pad::new(LOREM);
    p.ui.place(p.e).offsets = [0.0, 0.0, 800.0, 200.0];
    p.ui.get_mut::<UiTextEdit>(p.e).context_menu = false;
    p.ui.step();
    assert!(!widgets::line_edit::is_menu_visible(p.ui.registry(), p.e));
    p.right([600.0, 10.0]);
    assert!(!widgets::line_edit::is_menu_visible(p.ui.registry(), p.e));

    p.ui.get_mut::<UiTextEdit>(p.e).context_menu = true;
    p.ui.step();
    p.right([700.0, 10.0]);
    assert!(widgets::line_edit::is_menu_visible(p.ui.registry(), p.e));
}

#[test]
fn the_context_menu_runs_its_options_on_the_text() {
    let mut p = Pad::new("hello world");
    p.edit(|t| t.select((0, 0), (0, 5), 0));
    p.ui.step();
    let c = p.past(0, 2);
    p.right(c);
    assert!(widgets::line_edit::is_menu_visible(p.ui.registry(), p.e));
    // The right click on the selection keeps it.
    assert_eq!(p.b().selected_text(None), "hello");
    let s = p.services();
    text_edit_menu_option(p.ui.registry(), p.e, widgets::line_edit::MENU_CUT);
    assert_eq!(s.clipboard(), "hello");
    assert_eq!(p.b().text(), " world");
    text_edit_menu_option(p.ui.registry(), p.e, widgets::line_edit::MENU_UNDO);
    assert_eq!(p.b().text(), "hello world");
    text_edit_menu_option(p.ui.registry(), p.e, widgets::line_edit::MENU_SELECT_ALL);
    assert_eq!(p.b().selected_text(None), "hello world");
    text_edit_menu_option(p.ui.registry(), p.e, widgets::line_edit::MENU_CLEAR);
    assert_eq!(p.b().text(), "");
    text_edit_menu_option(p.ui.registry(), p.e, widgets::line_edit::MENU_PASTE);
    assert_eq!(p.b().text(), "hello");
}

#[test]
fn carets_move_by_graphemes_and_a_right_click_moves_the_caret_while_on() {
    let mut p = Pad::new("ffi");
    p.ui.place(p.e).offsets = [0.0, 0.0, 800.0, 200.0];
    p.ui.get_mut::<UiTextEdit>(p.e).context_menu = false;
    p.ui.get_mut::<UiTextEdit>(p.e).caret_mid_grapheme = true;
    p.ui.step();
    for col in [1, 2, 3] {
        p.ui.action("ui_text_caret_right");
        assert_eq!(p.b().caret_column(0), col);
    }
    p.ui.action("ui_text_caret_left");
    assert_eq!(p.b().caret_column(0), 2);

    let lorem = "Lorem  ipsum dolor sit amet, consectetur adipiscing elit. Donec vasius \
                 mattis leo, sed porta ex lacinia bibendum. Nunc bibendum pellentesque.";
    p.edit(|t| {
        t.set_line(0, lorem);
        for _ in 0..3 {
            t.insert_line_at(0, lorem).unwrap();
        }
    });
    p.ui.step();

    // Without caret moves on right click the caret stays.
    let col = p.b().caret_column(0);
    p.ui.get_mut::<UiTextArea>(p.e).caret_move_on_right_click = false;
    p.ui.step();
    p.right([100.0, 1.0]);
    assert_eq!(p.b().caret_column(0), col);
    p.ui.get_mut::<UiTextArea>(p.e).caret_move_on_right_click = true;
    p.ui.step();
    p.right([100.0, 1.0]);
    assert_ne!(p.b().caret_column(0), col);
    p.ui.get_mut::<UiTextArea>(p.e).caret_move_on_right_click = false;

    // The word under each caret.
    let word = |p: &mut Pad, col: i64| {
        p.edit(|t| t.set_caret_column(col, 0));
        p.b().word_under_caret(None)
    };
    assert_eq!(word(&mut p, 0), "Lorem");
    assert_eq!(word(&mut p, 4), "Lorem");
    p.edit(|t| {
        t.set_caret_column(1, 0);
        t.add_caret(0, 15);
    });
    assert_eq!(p.b().word_under_caret(None), "Lorem\ndolor");
    p.edit(|t| t.remove_secondary_carets());
    assert_eq!(word(&mut p, 5), "Lorem");
    assert_eq!(word(&mut p, 6), "");

    // Lines and columns clamp.
    p.edit(|t| t.set_caret_line(1, -1, 0));
    assert_eq!(p.b().caret_line(0), 1);
    p.edit(|t| t.set_caret_line(-1, -1, 0));
    assert_eq!(p.b().caret_line(0), 0);
    p.edit(|t| t.set_caret_line(100, -1, 0));
    assert_eq!(p.b().caret_line(0), 3);
    assert_eq!(word(&mut p, -1), "Lorem");
    assert_eq!(p.b().caret_column(0), 0);
    p.edit(|t| t.set_caret_column(10_000_000, 0));
    assert_eq!(p.b().caret_column(0), 141);
}

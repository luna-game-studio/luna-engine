//! The multi-line editing model: Godot's TextEdit text, selection, undo, search, caret and
//! multicaret behaviour (`tests/scene/test_text_edit.cpp`), measured in Godot's default font.

use luna_text::{
    FontDb, FontId, LineCache, MultilineBuffer, MultilineEdit, SEARCH_BACKWARDS, SEARCH_MATCH_CASE,
    SEARCH_WHOLE_WORDS, ShapedMetrics, TextEvent, TextStyle,
};

const OPEN_SANS: &[u8] = include_bytes!("../../luna-ui/assets/fonts/OpenSans_SemiBold.woff2");

/// A text edit in Open Sans SemiBold 16, Godot's default font and size.
struct Te {
    b: MultilineBuffer,
    db: FontDb,
    font: FontId,
    cache: LineCache,
}

/// What a step reported: the edited line ranges, then whether the text changed, a caret
/// moved and the text was set.
type Signals = (Vec<(usize, usize)>, bool, bool, bool);

impl Te {
    fn new() -> Self {
        let mut db = FontDb::new();
        let font = db.load(OPEN_SANS.to_vec()).unwrap()[0];
        Te {
            b: MultilineBuffer::new(),
            db,
            font,
            cache: LineCache::default(),
        }
    }

    fn run<R>(&mut self, f: impl FnOnce(&mut MultilineEdit) -> R) -> R {
        let style = TextStyle::new(self.font, 16.0);
        let tab = self.b.tab_size();
        let mut m = ShapedMetrics::new(&self.db, style, tab, &mut self.cache);
        f(&mut self.b.edit(&mut m))
    }

    /// The signals since the last call (Godot's `SIGNAL_CHECK` after a message queue flush).
    fn signals(&mut self) -> Signals {
        let ev = self.b.take_events();
        let lines = (ev.iter())
            .filter_map(|e| match e {
                TextEvent::LinesEdited(a, b) => Some((*a, *b)),
                _ => None,
            })
            .collect();
        let has = |k| ev.contains(&k);
        (
            lines,
            has(TextEvent::TextChanged),
            has(TextEvent::CaretChanged),
            has(TextEvent::TextSet),
        )
    }

    fn caret(&self, i: usize) -> (usize, usize) {
        (self.b.caret_line(i), self.b.caret_column(i))
    }

    fn origin(&self, i: usize) -> (usize, usize) {
        (
            self.b.selection_origin_line(i),
            self.b.selection_origin_column(i),
        )
    }
}

fn text_edit() -> Te {
    let mut te = Te::new();
    te.signals();
    te
}

const NONE: Signals = (vec![], false, false, false);

#[test]
fn clear_and_set_text_report_text_set_and_never_text_changed() {
    let mut te = text_edit();
    let set = vec![(0, 0), (0, 0)];
    te.run(|e| e.clear());
    assert_eq!(te.b.text(), "");
    assert_eq!(te.caret(0), (0, 0));
    assert_eq!(te.b.line_count(), 1);
    assert_eq!(te.signals(), (set.clone(), false, false, true));

    te.run(|e| e.set_text("test text"));
    assert_eq!(te.b.text(), "test text");
    assert_eq!(te.caret(0), (0, 0));
    assert_eq!(te.signals(), (set.clone(), false, true, true));

    te.run(|e| e.clear());
    assert_eq!(te.b.text(), "");
    assert_eq!(te.signals(), (set.clone(), false, false, true));

    // Undo and redo while editable.
    te.run(|e| e.undo());
    assert_eq!(te.b.text(), "test text");
    assert_eq!(te.caret(0), (0, 0));
    assert_eq!(te.signals(), (set.clone(), true, false, false));
    te.run(|e| e.redo());
    assert_eq!(te.b.text(), "");
    assert_eq!(te.signals(), (set.clone(), true, false, false));
    te.run(|e| e.undo());
    assert_eq!(te.b.text(), "test text");
    assert_eq!(te.signals(), (set.clone(), true, false, false));

    // Clearing while not editable is not undoable.
    te.b.editable = false;
    te.run(|e| e.clear());
    assert_eq!(te.b.text(), "");
    assert_eq!(te.signals(), (vec![(1, 0)], false, false, true));
    te.b.editable = true;
    te.run(|e| e.undo());
    assert_eq!(te.b.text(), "");
    assert_eq!(te.signals(), NONE);

    // `set_text` is undoable even while not editable.
    te.b.editable = false;
    te.run(|e| e.set_text("test text"));
    assert_eq!(te.signals(), (set.clone(), false, true, true));
    te.b.editable = true;
    te.run(|e| e.undo());
    assert_eq!(te.b.text(), "");
    assert_eq!(te.caret(0), (0, 0));
    assert_eq!(te.signals(), (set.clone(), true, false, false));

    // Selections are removed.
    te.run(|e| e.set_text("test text"));
    te.run(|e| e.select_all());
    assert_eq!(te.caret(0), (0, 9));
    assert!(te.b.has_selection(None));
    assert_eq!(te.signals(), (set.clone(), false, true, true));
    te.run(|e| e.set_text("test"));
    assert_eq!(te.caret(0), (0, 0));
    assert!(!te.b.has_selection(None));
    assert_eq!(te.signals(), (set.clone(), false, true, true));
    te.run(|e| e.select_all());
    assert_eq!(te.signals(), (vec![], false, true, false));
    te.run(|e| e.clear());
    assert!(!te.b.has_selection(None));
    assert_eq!(te.signals(), (set, false, true, true));
}

#[test]
fn insert_text_moves_carets_after_it_and_selection_ends_as_asked() {
    let mut te = text_edit();
    assert!(
        te.run(|e| e.insert_text("test", 1, 0, true, false))
            .is_err()
    );
    assert_eq!(te.signals(), NONE);

    te.run(|e| e.insert_text("tes", 0, 0, true, false)).unwrap();
    assert_eq!(te.b.text(), "tes");
    assert_eq!(te.caret(0), (0, 3));
    assert_eq!(te.signals(), (vec![(0, 0)], true, true, false));

    te.run(|e| e.insert_text("t\ninserting text", 0, 3, true, false))
        .unwrap();
    assert_eq!(te.b.text(), "test\ninserting text");
    assert_eq!(te.caret(0), (1, 14));
    assert_eq!(te.signals(), (vec![(0, 1)], true, true, false));

    // Works while not editable.
    te.b.editable = false;
    te.run(|e| e.insert_text("mid", 1, 2, true, false)).unwrap();
    assert_eq!(te.b.text(), "test\ninmidserting text");
    assert_eq!(te.caret(0), (1, 17));
    assert_eq!(te.signals(), (vec![(1, 1)], true, true, false));
    te.b.editable = true;

    te.run(|e| e.undo());
    assert_eq!(te.b.text(), "test\ninserting text");
    assert_eq!(te.caret(0), (1, 14));
    assert_eq!(te.signals(), (vec![(1, 1)], true, true, false));
    te.run(|e| e.redo());
    assert_eq!(te.b.text(), "test\ninmidserting text");
    assert_eq!(te.caret(0), (1, 17));
    assert_eq!(te.signals(), (vec![(1, 1)], true, true, false));

    // Carets after the point move along.
    te.run(|e| {
        e.add_caret(1, 1);
        e.add_caret(1, 4);
        e.select((1, 4), (1, 6), 2);
    });
    te.signals();
    te.run(|e| e.insert_text("\n ", 1, 2, true, false)).unwrap();
    assert_eq!(te.b.text(), "test\nin\n midserting text");
    assert_eq!(te.b.caret_count(), 3);
    assert!(!te.b.has_selection(Some(0)));
    assert_eq!(te.caret(0), (2, 16));
    assert_eq!(te.caret(1), (1, 1));
    assert!(te.b.has_selection(Some(2)));
    assert_eq!(te.caret(2), (2, 5));
    assert_eq!(te.origin(2), (2, 3));
    assert_eq!(te.signals(), (vec![(1, 2)], true, true, false));

    // The four ways a selection edge exactly at the point can go.
    let cases = [
        ((true, false), 2, [(0, 4), (0, 1), (0, 9), (0, 5)]),
        ((false, false), 2, [(0, 4), (0, 1), (0, 9), (0, 4)]),
        ((true, true), 2, [(0, 5), (0, 1), (0, 9), (0, 5)]),
    ];
    for ((begin, end), count, [c0, o0, c1, o1]) in cases {
        te.run(|e| {
            e.remove_secondary_carets();
            e.deselect(None);
            e.set_text("test text");
            e.add_caret(0, 8);
            e.select((0, 1), (0, 4), 0);
            e.select((0, 4), (0, 8), 1);
            e.insert_text("a", 0, 4, begin, end).unwrap();
        });
        assert_eq!(te.b.text(), "testa text");
        assert_eq!(te.b.caret_count(), count, "{begin} {end}");
        assert_eq!([te.caret(0), te.origin(0)], [c0, o0], "{begin} {end}");
        assert_eq!([te.caret(1), te.origin(1)], [c1, o1], "{begin} {end}");
    }
    // Inside both selections: they merge.
    te.run(|e| {
        e.remove_secondary_carets();
        e.set_text("test text");
        e.add_caret(0, 8);
        e.select((0, 1), (0, 4), 0);
        e.select((0, 4), (0, 8), 1);
        e.insert_text("a", 0, 4, false, true).unwrap();
    });
    assert_eq!(te.b.caret_count(), 1);
    assert!(te.b.has_selection(Some(0)));
    assert_eq!([te.caret(0), te.origin(0)], [(0, 9), (0, 1)]);
}

#[test]
fn remove_text_collapses_carets_inside_and_moves_carets_after() {
    let mut te = text_edit();
    te.run(|e| e.set_text("test\nremoveing text\nthird line"));
    assert_eq!(te.signals(), (vec![(0, 0), (0, 2)], false, true, true));
    assert!(te.run(|e| e.remove_text((3, 0), (3, 4))).is_err());
    assert_eq!(te.signals(), NONE);

    te.run(|e| {
        e.set_caret_line(2, 0, 0);
        e.set_caret_column(10, 0);
    });
    te.signals();
    te.run(|e| e.remove_text((1, 9), (2, 2))).unwrap();
    assert_eq!(te.b.text(), "test\nremoveingird line");
    assert_eq!(te.caret(0), (1, 17));
    assert_eq!(te.signals(), (vec![(2, 1)], true, true, false));

    te.b.editable = false;
    te.run(|e| e.remove_text((1, 5), (1, 6))).unwrap();
    assert_eq!(te.b.text(), "test\nremovingird line");
    assert_eq!(te.caret(0), (1, 16));
    assert_eq!(te.signals(), (vec![(1, 1)], true, true, false));
    te.b.editable = true;

    te.run(|e| e.undo());
    assert_eq!(te.b.text(), "test\nremoveingird line");
    assert_eq!(te.caret(0), (1, 17));
    assert_eq!(te.signals(), (vec![(1, 1)], true, true, false));
    te.run(|e| e.redo());
    assert_eq!(te.b.text(), "test\nremovingird line");
    assert_eq!(te.caret(0), (1, 16));
    assert_eq!(te.signals(), (vec![(1, 1)], true, true, false));

    te.run(|e| {
        e.set_caret_line(1, 0, 0);
        e.set_caret_column(9, 0);
        e.add_caret(1, 10);
        e.select((1, 10), (1, 13), 1);
        e.add_caret(1, 14);
        e.add_caret(1, 2);
    });
    te.signals();
    te.run(|e| e.remove_text((1, 8), (1, 11))).unwrap();
    assert_eq!(te.b.text(), "test\nremoving line");
    // Caret 0 was merged into the selection.
    assert_eq!(te.b.caret_count(), 3);
    assert!(te.b.has_selection(Some(0)));
    assert_eq!([te.caret(0), te.origin(0)], [(1, 10), (1, 8)]);
    assert_eq!(te.caret(1), (1, 11));
    assert_eq!(te.caret(2), (1, 2));
    assert_eq!(te.signals(), (vec![(1, 1)], true, true, false));
}

#[test]
fn set_line_keeps_carets_at_their_visual_position() {
    let mut te = text_edit();
    te.run(|e| e.set_line(1, "test"));
    assert_eq!(te.b.text(), "");
    assert_eq!(te.signals(), NONE);

    te.run(|e| e.set_line(0, "test"));
    assert_eq!(te.b.text(), "test");
    assert_eq!(te.b.line(1), "");
    assert_eq!(te.b.line_count(), 1);
    assert_eq!(te.signals(), (vec![(0, 0), (0, 0)], true, false, false));

    // A longer line keeps the caret and selection.
    te.run(|e| e.select_all());
    te.signals();
    te.run(|e| e.set_line(0, "test text"));
    assert_eq!(te.b.line(0), "test text");
    assert_eq!(te.b.selected_text(None), "test");
    assert_eq!(te.b.selection_origin_column(0), 0);
    assert_eq!(te.caret(0), (0, 4));
    assert_eq!(te.signals(), (vec![(0, 0), (0, 0)], true, false, false));

    // A shorter one clamps them, also while not editable.
    te.b.editable = false;
    te.run(|e| e.set_line(0, "te"));
    assert_eq!(te.b.selected_text(None), "te");
    assert_eq!(te.caret(0), (0, 2));
    assert_eq!(te.signals(), (vec![(0, 0), (0, 0)], true, true, false));
    te.b.editable = true;

    te.run(|e| e.undo());
    assert_eq!(te.b.line(0), "test text");
    assert_eq!(te.b.selected_text(None), "test");
    assert_eq!(te.caret(0), (0, 4));
    assert_eq!(te.signals(), (vec![(0, 0), (0, 0)], true, true, false));
    te.run(|e| e.redo());
    assert_eq!(te.b.line(0), "te");
    assert!(te.b.has_selection(None));
    assert_eq!(te.caret(0), (0, 2));
    assert_eq!(te.signals(), (vec![(0, 0), (0, 0)], true, true, false));

    // Both ends of the selection are clamped and it goes.
    te.run(|e| {
        e.set_text("test text");
        e.select((0, 8), (0, 6), 0);
    });
    te.signals();
    te.run(|e| e.set_line(0, "test"));
    assert!(!te.b.has_selection(None));
    assert_eq!(te.caret(0), (0, 4));
    assert_eq!(te.signals(), (vec![(0, 0), (0, 0)], true, true, false));

    // Carets keep their x; in the default font these are the same positions.
    te.run(|e| {
        e.set_text("test text");
        e.set_caret_column(2, 0);
        e.add_caret(0, 0);
        e.add_caret(0, 1);
        e.add_caret(0, 6);
    });
    te.signals();
    te.run(|e| e.set_line(0, "\tset line"));
    assert_eq!(te.b.line(0), "\tset line");
    assert_eq!(te.b.caret_count(), 3);
    assert!(!te.b.has_selection(None));
    assert_eq!(te.b.caret_column(0), 1);
    assert_eq!(te.b.caret_column(1), 0);
    // The caret that was at index 2 merged.
    assert_eq!(te.b.caret_column(2), 4);
    assert_eq!(te.signals(), (vec![(0, 0), (0, 0)], true, true, false));

    // Several lines.
    te.run(|e| {
        e.remove_secondary_carets();
        e.set_text("test text\nsecond line");
        e.set_caret_column(5, 0);
        e.add_caret(1, 6);
    });
    te.signals();
    te.run(|e| e.set_line(0, "multiple\nlines"));
    assert_eq!(te.b.text(), "multiple\nlines\nsecond line");
    assert_eq!(te.b.caret_count(), 2);
    assert_eq!(te.caret(0), (0, 3));
    assert_eq!(te.caret(1), (2, 6));
    assert_eq!(te.signals(), (vec![(0, 0), (0, 1)], true, true, false));
}

#[test]
fn swap_lines_takes_the_carets_along() {
    let mut te = text_edit();
    te.run(|e| e.set_text("testing\nswap"));
    te.run(|e| e.set_caret_column(7, 0));
    te.signals();
    let swapped = vec![(0, 0), (0, 0), (1, 1), (1, 1)];
    te.b.editable = false;
    te.run(|e| e.swap_lines(1, 0)).unwrap();
    assert_eq!(te.b.text(), "swap\ntesting");
    assert_eq!(te.signals(), (swapped.clone(), true, true, false));
    te.b.editable = true;

    te.run(|e| e.undo());
    assert_eq!(te.b.text(), "testing\nswap");
    let reversed: Vec<_> = swapped.iter().rev().map(|&(a, b)| (b, a)).collect();
    assert_eq!(te.signals(), (reversed, true, true, false));
    te.run(|e| e.redo());
    assert_eq!(te.b.text(), "swap\ntesting");
    assert_eq!(te.signals(), (swapped, true, true, false));

    assert!(te.run(|e| e.swap_lines(2, 0)).is_err());
    assert!(te.run(|e| e.swap_lines(0, 2)).is_err());
    assert_eq!(te.b.text(), "swap\ntesting");
    assert_eq!(te.signals(), NONE);

    te.run(|e| {
        e.set_caret_line(0, 0, 0);
        e.set_caret_column(2, 0);
        e.select((0, 0), (0, 2), 0);
        e.add_caret(1, 6);
    });
    te.signals();
    te.run(|e| e.swap_lines(0, 1)).unwrap();
    assert_eq!(te.b.text(), "testing\nswap");
    assert_eq!(te.b.caret_count(), 2);
    assert!(te.b.has_selection(Some(0)));
    assert_eq!([te.caret(0), te.origin(0)], [(1, 2), (1, 0)]);
    assert!(!te.b.has_selection(Some(1)));
    assert_eq!(te.caret(1), (0, 6));
    let expect = vec![(1, 1), (1, 1), (0, 0), (0, 0)];
    assert_eq!(te.signals(), (expect, true, true, false));

    // Lines that are not adjacent; a caret on neither stays.
    te.run(|e| {
        e.remove_secondary_carets();
        e.insert_line_at(1, "new line").unwrap();
        e.set_caret_line(1, 0, 0);
        e.set_caret_column(5, 0);
    });
    assert_eq!(te.b.text(), "testing\nnew line\nswap");
    te.signals();
    te.run(|e| e.swap_lines(0, 2)).unwrap();
    assert_eq!(te.b.text(), "swap\nnew line\ntesting");
    assert_eq!(te.caret(0), (1, 5));
    let expect = vec![(2, 2), (2, 2), (0, 0), (0, 0)];
    assert_eq!(te.signals(), (expect, true, false, false));
}

#[test]
fn insert_line_at_moves_carets_and_selections_down() {
    let mut te = text_edit();
    te.run(|e| e.set_text("testing\nswap"));
    te.run(|e| e.select_all());
    te.signals();
    te.b.editable = false;
    te.run(|e| e.insert_line_at(0, "new")).unwrap();
    assert_eq!(te.b.text(), "new\ntesting\nswap");
    assert_eq!(te.caret(0), (2, 4));
    assert_eq!(te.b.selection_from(0), (1, 0));
    assert_eq!(te.b.selection_to(0), (2, 4));
    assert_eq!(te.signals(), (vec![(0, 1)], true, true, false));
    te.b.editable = true;

    te.run(|e| e.undo());
    assert_eq!(te.b.text(), "testing\nswap");
    assert!(te.b.has_selection(None));
    assert_eq!(te.signals(), (vec![(1, 0)], true, true, false));
    te.run(|e| e.redo());
    assert_eq!(te.b.text(), "new\ntesting\nswap");
    assert!(te.b.has_selection(None));
    assert_eq!(te.signals(), (vec![(0, 1)], true, true, false));

    // Inside a selection it grows.
    te.run(|e| e.select_all());
    assert_eq!(te.signals(), NONE);
    te.run(|e| e.insert_line_at(2, "after")).unwrap();
    assert_eq!(te.b.text(), "new\ntesting\nafter\nswap");
    assert_eq!(te.caret(0), (3, 4));
    assert_eq!((te.b.selection_from(0).0, te.b.selection_to(0).0), (0, 3));
    assert_eq!(te.signals(), (vec![(2, 3)], true, true, false));

    assert!(te.run(|e| e.insert_line_at(4, "after")).is_err());
    assert_eq!(te.signals(), NONE);

    te.run(|e| e.select((0, 1), (2, 2), 0));
    te.signals();
    te.run(|e| e.insert_line_at(2, "multiple\nlines")).unwrap();
    assert_eq!(te.b.text(), "new\ntesting\nmultiple\nlines\nafter\nswap");
    assert_eq!([te.caret(0), te.origin(0)], [(4, 2), (0, 1)]);
    assert_eq!(te.signals(), (vec![(2, 4)], true, true, false));
}

#[test]
fn remove_line_at_moves_its_carets_to_the_next_line() {
    let mut te = text_edit();
    te.run(|e| e.set_text("testing\nremove line at\n\tremove\nlines\n\ntest"));
    te.run(|e| {
        e.set_caret_line(2, 0, 0);
        e.set_caret_column(0, 0);
        e.add_caret(2, 7);
        e.select((2, 1), (2, 7), 1);
        e.add_caret(3, 1);
        e.add_caret(4, 5);
        e.add_caret(1, 5);
    });
    te.signals();
    te.run(|e| e.remove_line_at(2, true)).unwrap();
    assert_eq!(te.b.text(), "testing\nremove line at\nlines\n\ntest");
    assert_eq!(te.b.caret_count(), 5);
    assert!(!te.b.has_selection(Some(0)));
    assert_eq!(te.caret(0), (2, 0));
    assert!(te.b.has_selection(Some(1)));
    assert_eq!(te.caret(1), (2, 5));
    // In the default font this is the same position.
    assert_eq!(te.origin(1), (2, 3));
    assert_eq!(te.caret(2), (2, 1));
    assert_eq!(te.caret(3), (3, 0));
    assert_eq!(te.caret(4), (1, 5));
    assert_eq!(te.signals(), (vec![(3, 2)], true, true, false));

    // The first line.
    te.run(|e| {
        e.remove_secondary_carets();
        e.set_caret_line(0, 0, 0);
        e.set_caret_column(5, 0);
        e.add_caret(4, 4);
    });
    te.signals();
    te.run(|e| e.remove_line_at(0, false)).unwrap();
    assert_eq!(te.b.text(), "remove line at\nlines\n\ntest");
    assert_eq!(te.b.caret_count(), 2);
    assert_eq!(te.caret(0), (0, 0));
    assert_eq!(te.caret(1), (3, 4));
    assert_eq!(te.signals(), (vec![(1, 0)], true, true, false));

    // An empty line.
    te.run(|e| {
        e.remove_secondary_carets();
        e.set_caret_line(2, 0, 0);
        e.set_caret_column(0, 0);
    });
    te.signals();
    te.run(|e| e.remove_line_at(2, false)).unwrap();
    assert_eq!(te.b.text(), "remove line at\nlines\ntest");
    assert_eq!(te.caret(0), (1, 0));
    assert_eq!(te.signals(), (vec![(3, 2)], true, true, false));

    // The last line.
    te.run(|e| {
        e.set_caret_line(2, 0, 0);
        e.set_caret_column(2, 0);
    });
    te.signals();
    te.run(|e| e.remove_line_at(2, true)).unwrap();
    assert_eq!(te.b.text(), "remove line at\nlines");
    assert_eq!(te.caret(0), (1, 5));
    assert_eq!(te.signals(), (vec![(2, 1)], true, true, false));

    te.run(|e| {
        e.set_caret_line(0, 0, 0);
        e.set_caret_column(2, 0);
    });
    te.signals();
    assert!(te.run(|e| e.remove_line_at(2, true)).is_err());
    assert_eq!(te.caret(0), (0, 2));
    assert_eq!(te.signals(), NONE);

    // Moving the carets up, not editable.
    te.b.editable = false;
    te.run(|e| {
        e.set_caret_line(1, 0, 0);
        e.set_caret_column(2, 0);
    });
    te.signals();
    te.run(|e| e.remove_line_at(1, false)).unwrap();
    assert_eq!(te.b.text(), "remove line at");
    // In the default font this is the same position.
    assert_eq!(te.caret(0), (0, 1));
    assert_eq!(te.signals(), (vec![(1, 0)], true, true, false));
    te.b.editable = true;

    te.run(|e| e.undo());
    assert_eq!(te.b.text(), "remove line at\nlines");
    assert_eq!(te.caret(0), (1, 2));
    assert_eq!(te.signals(), (vec![(0, 1)], true, true, false));
    te.run(|e| e.redo());
    assert_eq!(te.b.text(), "remove line at");
    assert_eq!(te.caret(0), (0, 1));
    assert_eq!(te.signals(), (vec![(1, 0)], true, true, false));

    // The only line is emptied.
    te.run(|e| {
        e.set_caret_line(0, 0, 0);
        e.set_caret_column(10, 0);
    });
    te.signals();
    te.run(|e| e.remove_line_at(0, true)).unwrap();
    assert_eq!(te.b.text(), "");
    assert_eq!(te.b.line_count(), 1);
    assert_eq!(te.caret(0), (0, 0));
    assert_eq!(te.signals(), (vec![(0, 0)], true, true, false));
}

#[test]
fn insert_text_at_caret_replaces_the_selection_and_undoes_as_one() {
    let mut te = text_edit();
    te.run(|e| e.insert_text_at_caret("testing\nswap", None));
    assert_eq!(te.b.text(), "testing\nswap");
    assert_eq!(te.caret(0), (1, 4));
    assert_eq!(te.signals(), (vec![(0, 1)], true, true, false));

    te.run(|e| {
        e.set_caret_line(0, 0, 0);
        e.set_caret_column(2, 0);
    });
    te.signals();
    te.run(|e| e.insert_text_at_caret("mid", None));
    assert_eq!(te.b.text(), "temidsting\nswap");
    assert_eq!(te.caret(0), (0, 5));
    assert_eq!(te.signals(), (vec![(0, 0)], true, true, false));

    te.run(|e| e.select((0, 0), (0, 10), 0));
    te.signals();
    te.b.editable = false;
    te.run(|e| e.insert_text_at_caret("new line", None));
    assert_eq!(te.b.text(), "new line\nswap");
    assert_eq!(te.caret(0), (0, 8));
    assert!(!te.b.has_selection(None));
    assert_eq!(te.signals(), (vec![(0, 0), (0, 0)], true, true, false));
    te.b.editable = true;

    te.run(|e| e.undo());
    assert_eq!(te.b.text(), "temidsting\nswap");
    assert_eq!([te.caret(0), te.origin(0)], [(0, 10), (0, 0)]);
    assert!(te.b.has_selection(None));
    assert_eq!(te.signals(), (vec![(0, 0), (0, 0)], true, true, false));
    te.run(|e| e.redo());
    assert_eq!(te.b.text(), "new line\nswap");
    assert_eq!(te.caret(0), (0, 8));
    assert!(!te.b.has_selection(None));
    assert_eq!(te.signals(), (vec![(0, 0), (0, 0)], true, true, false));
}

#[test]
fn indent_level_counts_tabs_as_tab_size_columns() {
    let mut te = text_edit();
    assert_eq!(te.b.indent_level(0), 0);
    assert_eq!(te.b.first_non_whitespace_column(0), 0);
    te.run(|e| e.set_line(0, "a"));
    assert_eq!(te.b.indent_level(0), 0);
    te.run(|e| e.set_line(0, "\t"));
    assert_eq!(te.b.indent_level(0), 4);
    assert_eq!(te.b.first_non_whitespace_column(0), 1);
    te.b.set_tab_size(8).unwrap();
    assert_eq!(te.b.indent_level(0), 8);
    te.run(|e| e.set_line(0, "\t a"));
    assert_eq!(te.b.first_non_whitespace_column(0), 2);
    assert_eq!(te.b.indent_level(0), 9);
    assert!(te.b.set_tab_size(0).is_err());
}

#[test]
fn zz_debug_widths_unused() {
    use luna_text::LineMetrics;
    let mut te = Te::new();
    let style = TextStyle::new(te.font, 16.0);
    let mut m = ShapedMetrics::new(&te.db, style, 4, &mut te.cache);
    for (s, n) in [
        ("test text", 9),
        ("multiple", 8),
        ("\tset line", 9),
        ("lines", 5),
        ("\tremove", 7),
    ] {
        let xs: Vec<f32> = (0..=n).map(|c| m.caret_x(s, c)).collect();
        eprintln!("{s:?} {xs:?}");
    }
}

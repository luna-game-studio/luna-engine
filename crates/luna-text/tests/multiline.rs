//! The multi-line editing model: Godot's TextEdit text, selection, undo, search, caret and
//! multicaret behaviour (`tests/scene/test_text_edit.cpp`), measured in Godot's default font.

use luna_text::{
    BreakFlags, FontDb, FontId, LineCache, MultilineBuffer, MultilineEdit, SEARCH_BACKWARDS,
    SEARCH_MATCH_CASE, SEARCH_WHOLE_WORDS, ShapedMetrics, TextEvent, TextStyle, Wrap,
};

const OPEN_SANS: &[u8] = include_bytes!("../../luna-ui/assets/fonts/OpenSans_SemiBold.woff2");

/// A text edit in Open Sans SemiBold 16, Godot's default font and size.
struct Te {
    b: MultilineBuffer,
    db: FontDb,
    font: FontId,
    cache: LineCache,
    wrap: Option<Wrap>,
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
            wrap: None,
        }
    }

    fn run<R>(&mut self, f: impl FnOnce(&mut MultilineEdit) -> R) -> R {
        let style = TextStyle::new(self.font, 16.0);
        let tab = self.b.tab_size();
        let mut m = ShapedMetrics::new(&self.db, style, tab, &mut self.cache).wrapped(self.wrap);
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
fn select_all_selects_everything_unless_empty_or_disabled() {
    let mut te = text_edit();
    te.run(|e| e.select_all());
    assert!(!te.b.has_selection(None));
    assert_eq!(
        (te.b.selection_from(0), te.b.selection_to(0)),
        ((0, 0), (0, 0))
    );
    assert_eq!(te.b.selected_text(None), "");

    te.run(|e| e.set_text("test\nselection"));
    te.signals();
    te.run(|e| e.select_all());
    assert_eq!(te.b.selected_text(None), "test\nselection");
    assert_eq!(
        (te.b.selection_from(0), te.b.selection_to(0)),
        ((0, 0), (1, 9))
    );
    assert!(te.b.is_caret_after_selection_origin(0));
    assert_eq!(te.caret(0), (1, 9));
    assert_eq!(te.signals(), (vec![], false, true, false));

    te.run(|e| {
        e.set_caret_line(0, 0, 0);
        e.set_caret_column(0, 0);
        e.set_selecting_enabled(false);
    });
    assert!(!te.b.has_selection(None));
    te.run(|e| e.select_all());
    assert!(!te.b.has_selection(None));
    assert_eq!(te.caret(0), (0, 0));
}

#[test]
fn select_word_under_caret_selects_each_carets_word_or_deselects() {
    let mut te = text_edit();
    te.run(|e| {
        e.set_text("\ntest   test\ntest   test");
        e.set_caret_column(0, 0);
        e.set_caret_line(1, 0, 0);
        e.add_caret(2, 0);
        e.add_caret(2, 2);
    });
    assert_eq!(te.b.caret_count(), 3);
    te.signals();
    let check = |te: &Te| {
        assert_eq!(te.b.caret_count(), 2);
        assert_eq!(sel(te, 0), test_at((1, 0), (1, 4)));
        assert_eq!(te.caret(0), (1, 4));
        assert_eq!(sel(te, 1), test_at((2, 0), (2, 4)));
        assert_eq!(te.caret(1), (2, 4));
    };
    te.run(|e| e.select_word_under_caret(None));
    check(&te);
    // Again deselects.
    te.run(|e| e.select_word_under_caret(None));
    assert!(!te.b.has_selection(None));
    te.run(|e| e.select_word_under_caret(None));
    check(&te);
    assert_eq!(te.b.selected_text(None), "test\ntest");
    assert_eq!(te.signals(), (vec![], false, true, false));

    te.run(|e| {
        e.set_selecting_enabled(false);
        e.select_word_under_caret(None);
    });
    assert!(!te.b.has_selection(None));
    assert_eq!((te.caret(0), te.caret(1)), ((1, 4), (2, 4)));
    assert_eq!(te.signals(), NONE);

    // No word under the caret: nothing is selected.
    te.run(|e| {
        e.set_selecting_enabled(true);
        e.set_caret_line(1, -1, 0);
        e.set_caret_column(5, 0);
        e.set_caret_line(2, -1, 1);
        e.set_caret_column(5, 1);
    });
    te.signals();
    te.run(|e| e.select_word_under_caret(None));
    assert!(!te.b.has_selection(None));
    te.run(|e| e.select_word_under_caret(None));
    assert!(!te.b.has_selection(None));
    assert_eq!((te.caret(0), te.caret(1)), ((1, 5), (2, 5)));
    assert_eq!(te.signals(), NONE);
}

const OCCURRENCES: &str = "\ntest   other_test\nrandom   test\nword test word nonrandom";

type Sel = (String, (usize, usize), (usize, usize));

/// The selected text, selection start and end of caret `i`.
fn sel(te: &Te, i: usize) -> Sel {
    (
        te.b.selected_text(Some(i)),
        te.b.selection_from(i),
        te.b.selection_to(i),
    )
}

fn test_at(from: (usize, usize), to: (usize, usize)) -> Sel {
    ("test".to_string(), from, to)
}

#[test]
fn add_selection_for_next_occurrence_adds_a_caret_per_match() {
    let mut te = text_edit();
    te.run(|e| {
        e.set_text(OCCURRENCES);
        e.set_caret_column(0, 0);
        e.set_caret_line(1, 0, 0);
        e.add_selection_for_next_occurrence();
    });
    // The first call selects the word under the caret.
    assert_eq!(te.b.caret_count(), 1);
    assert_eq!(sel(&te, 0), test_at((1, 0), (1, 4)));
    assert_eq!(te.caret(0), (1, 4));
    let next = [((1, 13), (1, 17)), ((2, 9), (2, 13)), ((3, 5), (3, 9))];
    for (i, (from, to)) in next.into_iter().enumerate() {
        te.run(|e| e.add_selection_for_next_occurrence());
        assert_eq!(te.b.caret_count(), i + 2);
        assert_eq!(sel(&te, i + 1), test_at(from, to));
        assert_eq!(te.caret(i + 1), to);
    }
    // A different word with a caret added by hand.
    te.run(|e| {
        e.add_caret(2, 1);
        e.select((2, 0), (2, 4), 4);
    });
    assert_eq!(te.b.selected_text(Some(4)), "rand");
    te.run(|e| e.add_selection_for_next_occurrence());
    assert_eq!(te.b.caret_count(), 6);
    assert_eq!(sel(&te, 5), ("rand".to_string(), (3, 18), (3, 22)));
    assert_eq!(te.caret(5), (3, 22));
    for i in 0..4 {
        assert_eq!(te.b.selected_text(Some(i)), "test");
    }
}

#[test]
fn skip_selection_for_next_occurrence_moves_the_last_caret_on() {
    let mut te = text_edit();
    te.run(|e| {
        e.set_text(OCCURRENCES);
        e.set_caret_column(0, 0);
        e.set_caret_line(1, 0, 0);
    });
    // Without a selection the caret jumps to the next occurrence of its word.
    te.run(|e| e.skip_selection_for_next_occurrence());
    assert_eq!(te.b.caret_count(), 1);
    assert!(!te.b.has_selection(Some(0)));
    assert_eq!(te.caret(0), (1, 13));
    // In `other_test` the word is `other_test`, found only where it is: the caret goes to its
    // start, then stays.
    te.run(|e| e.skip_selection_for_next_occurrence());
    assert_eq!(te.caret(0), (1, 7));
    te.run(|e| e.skip_selection_for_next_occurrence());
    assert_eq!(te.b.caret_count(), 1);
    assert_eq!(te.caret(0), (1, 7));

    te.run(|e| {
        e.set_caret_column(0, 0);
        e.set_caret_line(1, 0, 0);
        e.add_selection_for_next_occurrence();
    });
    assert_eq!(sel(&te, 0), test_at((1, 0), (1, 4)));
    let next = [
        ((1, 13), (1, 17)),
        ((2, 9), (2, 13)),
        ((3, 5), (3, 9)),
        ((1, 0), (1, 4)),
    ];
    for (from, to) in next {
        te.run(|e| e.skip_selection_for_next_occurrence());
        assert_eq!(te.b.caret_count(), 1);
        assert_eq!(sel(&te, 0), test_at(from, to));
        assert_eq!(te.caret(0), to);
    }
    // Add the next one, then skip the ones not wanted.
    te.run(|e| e.add_selection_for_next_occurrence());
    assert_eq!(te.b.caret_count(), 2);
    assert_eq!(sel(&te, 1), test_at((1, 13), (1, 17)));
    for (from, to) in [((2, 9), (2, 13)), ((3, 5), (3, 9))] {
        te.run(|e| e.skip_selection_for_next_occurrence());
        assert_eq!(te.b.caret_count(), 2);
        assert_eq!(te.b.selected_text(Some(0)), "test");
        assert_eq!(sel(&te, 1), test_at(from, to));
        assert_eq!(te.caret(1), to);
    }
    // Back at the first occurrence: it merges with the main caret.
    te.run(|e| e.skip_selection_for_next_occurrence());
    assert_eq!(te.b.caret_count(), 1);
    assert_eq!(sel(&te, 0), test_at((1, 0), (1, 4)));
    assert_eq!(te.caret(0), (1, 4));
}

#[test]
fn select_clamps_both_ends_in_either_direction() {
    let mut te = text_edit();
    te.run(|e| e.set_text("this is some text\nfor selection"));
    te.signals();
    let all = "this is some text\nfor selection";
    let cases = [
        ((-1, -1), (500, 500), all, true, (0, 0), (1, 13)),
        ((500, 500), (-1, -1), all, false, (1, 13), (0, 0)),
        ((0, 4), (0, 8), " is ", true, (0, 4), (0, 8)),
        ((0, 8), (0, 4), " is ", false, (0, 8), (0, 4)),
    ];
    for (o, c, text, after, origin, caret) in cases {
        te.run(|e| e.select(o, c, 0));
        assert!(te.b.has_selection(None));
        assert_eq!(te.b.selected_text(None), text);
        assert_eq!(te.b.is_caret_after_selection_origin(0), after);
        assert_eq!((te.origin(0), te.caret(0)), (origin, caret));
        assert_eq!(te.b.selection_from(0), origin.min(caret));
        assert_eq!(te.b.selection_to(0), origin.max(caret));
        assert_eq!(te.signals(), (vec![], false, true, false));
        te.run(|e| e.deselect(None));
        assert!(!te.b.has_selection(None));
        assert_eq!(te.signals(), NONE);
    }
    te.run(|e| {
        e.select((0, 8), (0, 4), 0);
        e.set_selecting_enabled(false);
    });
    assert!(!te.b.has_selection(None));
    te.signals();
    te.run(|e| e.select((0, 8), (0, 4), 0));
    assert!(!te.b.has_selection(None));
    assert_eq!(te.signals(), NONE);
}

#[test]
fn delete_selection_removes_selections_and_undo_brings_them_back() {
    let mut te = text_edit();
    let text = "this is some text\nfor selection";
    let cut = "thissome text\nfor selection";
    te.run(|e| {
        e.set_text(text);
        e.set_caret_line(0, 0, 0);
        e.set_caret_column(8, 0);
        e.delete_selection(None);
    });
    assert_eq!(te.b.text(), text);
    assert_eq!(te.caret(0), (0, 8));

    // Backspace and delete_selection remove a selection alike.
    for backspace in [true, false] {
        te.run(|e| {
            e.select((0, 4), (0, 8), 0);
            if backspace {
                e.backspace(None)
            } else {
                e.delete_selection(None)
            }
        });
        assert!(!te.b.has_selection(None));
        assert_eq!(te.b.text(), cut);
        assert_eq!(te.caret(0), (0, 4));
        te.run(|e| e.undo());
        assert_eq!(te.b.text(), text);
        assert!(te.b.has_selection(None));
        assert_eq!((te.caret(0), te.origin(0)), ((0, 8), (0, 4)));
        te.run(|e| e.redo());
        assert_eq!(te.b.text(), cut);
        assert!(!te.b.has_selection(None));
        assert_eq!(te.caret(0), (0, 4));
        te.run(|e| e.undo());
        assert!(te.b.has_selection(None));
    }

    // Also while not editable, and then undo does nothing.
    te.b.editable = false;
    te.run(|e| e.delete_selection(None));
    assert!(!te.b.has_selection(None));
    assert_eq!(te.b.text(), cut);
    te.run(|e| e.undo());
    assert_eq!(te.b.text(), cut);
    te.b.editable = true;

    // Adjacent selections on one line.
    te.run(|e| {
        e.select((0, 0), (0, 5), 0);
        e.add_caret(0, 8);
        e.select((0, 5), (0, 8), 1);
    });
    assert_eq!(te.b.caret_count(), 2);
    te.run(|e| e.delete_selection(None));
    assert_eq!(te.b.text(), " text\nfor selection");
    assert_eq!(te.b.caret_count(), 1);
    assert_eq!(te.caret(0), (0, 0));

    // A selection over two lines; carets without one stay.
    te.run(|e| {
        e.remove_secondary_carets();
        e.select((1, 3), (0, 2), 0);
        e.add_caret(1, 7);
        e.delete_selection(None);
    });
    assert_eq!(te.b.text(), " t selection");
    assert_eq!(te.b.caret_count(), 2);
    assert!(!te.b.has_selection(None));
    assert_eq!((te.caret(0), te.caret(1)), ((0, 2), (0, 6)));
}

#[test]
fn complex_operations_nest_and_undo_as_one_with_versions() {
    let mut te = text_edit();
    assert!(!te.b.has_undo() && !te.b.has_redo());
    assert_eq!((te.b.version(), te.b.saved_version()), (0, 0));
    te.run(|e| {
        e.begin_complex_operation();
        e.begin_complex_operation();
        e.begin_complex_operation();
        e.insert_text_at_caret("test", None);
    });
    assert_eq!((te.b.version(), te.b.saved_version()), (1, 0));
    assert!(te.b.has_undo() && !te.b.has_redo());
    te.run(|e| {
        e.end_complex_operation();
        e.insert_text_at_caret(" nested", None);
    });
    assert_eq!(te.b.version(), 2);
    assert!(te.b.has_undo() && !te.b.has_redo());
    // Undo and redo in the middle of a group.
    te.run(|e| e.undo());
    assert!(te.b.has_redo());
    te.run(|e| {
        e.redo();
        e.end_complex_operation();
        e.insert_text_at_caret(" ops", None);
    });
    assert_eq!(te.b.version(), 3);
    assert!(te.b.has_undo() && !te.b.has_redo());
    te.run(|e| {
        e.end_complex_operation();
        e.tag_saved_version();
    });
    assert_eq!(te.b.saved_version(), 3);

    te.run(|e| e.undo());
    assert_eq!(te.b.line(0), "");
    assert_eq!((te.b.version(), te.b.saved_version()), (0, 3));
    assert!(!te.b.has_undo() && te.b.has_redo());
    te.run(|e| e.redo());
    assert_eq!(te.b.line(0), "test ops nested");
    assert_eq!((te.b.version(), te.b.saved_version()), (3, 3));
    assert!(te.b.has_undo() && !te.b.has_redo());

    te.run(|e| e.clear_undo_history());
    assert!(!te.b.has_undo() && !te.b.has_redo());
    assert_eq!((te.b.version(), te.b.saved_version()), (3, 0));
}

#[test]
fn undo_restores_the_carets_and_selections_a_group_started_with() {
    let mut te = text_edit();
    te.run(|e| {
        e.set_text("Godot Engine\nWaiting for Godot\nTest Text for multi carat\nLine 4 Text");
        e.set_multiple_carets_enabled(true);
        e.remove_secondary_carets();
        e.deselect(None);
        e.set_caret_line(0, 0, 0);
        e.set_caret_column(0, 0);
    });
    let mut index = vec![0];
    for i in 1..4 {
        index.push(te.run(|e| e.add_caret(i, 0)).unwrap());
    }
    for (i, &c) in index.iter().enumerate() {
        te.run(|e| e.select((i as i64, 0), (i as i64, 5), c));
    }
    let check = |te: &Te| {
        assert_eq!(te.b.caret_count(), 4);
        for (i, &c) in index.iter().enumerate() {
            assert!(te.b.has_selection(Some(c)));
            let range = (te.b.selection_from(c), te.b.selection_to(c));
            assert_eq!(range, ((i, 0), (i, 5)));
        }
    };
    check(&te);
    te.run(|e| {
        e.begin_complex_operation();
        e.deselect(None);
        e.set_text("New Line Text");
        e.select((0, 0), (0, 7), 0);
        e.end_complex_operation();
    });
    assert_eq!(te.b.caret_count(), 1);
    assert_eq!(te.b.selected_text(Some(0)), "New Lin");
    te.run(|e| e.undo());
    check(&te);
}

#[test]
fn search_wraps_around_the_text_by_case_and_whole_words() {
    let mut te = text_edit();
    te.run(|e| e.set_text("hay needle, hay\nHAY NEEDLE, HAY\nwordword.word.word"));
    let b = &te.b;
    let len = b.line_len(1);
    let (case, whole, back) = (SEARCH_MATCH_CASE, SEARCH_WHOLE_WORDS, SEARCH_BACKWARDS);
    for flags in [0, case, whole, back] {
        assert_eq!(b.search("test", flags, 0, 0), None);
        assert_eq!(b.search("test", flags, 1, len), None);
    }
    // (line, column); Godot's oracle gives (column, line).
    assert_eq!(b.search("needle", 0, 0, 0), Some((0, 4)));
    assert_eq!(b.search("needle", 0, 1, len), Some((0, 4)));
    assert_eq!(b.search("needle", 0, 0, 5), Some((1, 4)));
    assert_eq!(b.search("needle", back, 0, 0), Some((1, 4)));
    assert_eq!(b.search("needle", back, 1, 5), Some((1, 4)));
    assert_eq!(b.search("needle", back, 1, 3), Some((0, 4)));
    assert_eq!(b.search("needle", case, 0, 0), Some((0, 4)));
    assert_eq!(b.search("needle", case | back, 0, 0), Some((0, 4)));
    assert_eq!(b.search("needle", whole | case, 0, 0), Some((0, 4)));
    assert_eq!(b.search("needle", whole | case | back, 0, 0), Some((0, 4)));
    assert_eq!(b.search("need", case, 0, 0), Some((0, 4)));
    assert_eq!(b.search("need", case | back, 0, 0), Some((0, 4)));
    assert_eq!(b.search("need", whole | case, 0, 0), None);
    assert_eq!(b.search("need", whole | case | back, 0, 0), None);
    assert_eq!(b.search("word", whole, 2, 0), Some((2, 9)));
    assert_eq!(b.search("word", whole, 2, 10), Some((2, 14)));
    assert_eq!(b.search(".word", whole, 2, 0), Some((2, 8)));
    assert_eq!(b.search("word.", whole, 2, 0), Some((2, 9)));
    assert_eq!(b.search("", 0, 0, 0), None);
    assert_eq!(b.search("needle", 0, 100, 0), None);
    assert_eq!(b.search("needle", 0, 0, 100), None);
}

const LOREM: &str = "Lorem  ipsum dolor sit amet, consectetur adipiscing elit. Donec vasius mattis leo, sed porta ex lacinia bibendum. Nunc bibendum pellentesque.";

#[test]
fn caret_words_and_clamping() {
    let mut te = text_edit();
    te.run(|e| {
        e.set_line(0, LOREM);
        for _ in 0..3 {
            e.insert_line_at(0, LOREM).unwrap();
        }
        e.set_caret_column(0, 0);
    });
    assert_eq!(te.b.word_under_caret(None), "Lorem");
    te.run(|e| e.set_caret_column(4, 0));
    assert_eq!(te.b.word_under_caret(None), "Lorem");
    te.run(|e| {
        e.set_caret_column(1, 0);
        e.add_caret(0, 15);
    });
    assert_eq!(te.b.word_under_caret(None), "Lorem\ndolor");
    te.run(|e| {
        e.remove_secondary_carets();
        e.set_caret_column(5, 0);
    });
    assert_eq!(te.b.word_under_caret(None), "Lorem");
    te.run(|e| e.set_caret_column(6, 0));
    assert_eq!(te.b.word_under_caret(None), "");

    te.run(|e| e.set_caret_line(1, 0, 0));
    assert_eq!(te.b.caret_line(0), 1);
    te.run(|e| e.set_caret_line(-1, 0, 0));
    assert_eq!(te.b.caret_line(0), 0);
    te.run(|e| e.set_caret_line(100, 0, 0));
    assert_eq!(te.b.caret_line(0), 3);
    te.run(|e| e.set_caret_column(-1, 0));
    assert_eq!(te.b.caret_column(0), 0);
    te.run(|e| e.set_caret_column(10_000_000, 0));
    assert_eq!(te.b.caret_column(0), 141);
}

/// The multicaret tests' text with the caret at the start.
fn multicaret() -> Te {
    let mut te = text_edit();
    te.run(|e| {
        e.set_text("this is\nsome test\ntext");
        e.set_caret_line(0, 0, 0);
        e.set_caret_column(0, 0);
    });
    te.signals();
    te
}

#[test]
fn add_caret_refuses_overlaps_and_remove_caret_keeps_the_main_one() {
    let mut te = multicaret();
    assert_eq!(te.run(|e| e.add_caret(0, 0)), None);
    te.run(|e| e.select((2, 4), (0, 0), 0));
    te.signals();
    for (l, c) in [(0, 0), (2, 4), (1, 2)] {
        assert_eq!(te.run(|e| e.add_caret(l, c)), None, "in the selection");
    }
    // Clamped into the selection too.
    for (l, c) in [(-1, 0), (5, 0), (0, 100)] {
        assert_eq!(te.run(|e| e.add_caret(l, c)), None);
    }
    assert_eq!(te.signals(), NONE);
    assert_eq!(te.b.caret_count(), 1);
    te.run(|e| e.deselect(None));
    assert_eq!(te.signals(), NONE);

    assert_eq!(te.run(|e| e.add_caret(0, 1)), Some(1));
    assert_eq!(te.signals(), (vec![], false, true, false));
    assert_eq!((te.caret(0), te.caret(1)), ((0, 0), (0, 1)));
    te.run(|e| e.remove_caret(5));
    assert_eq!(te.b.caret_count(), 2);
    te.run(|e| e.remove_caret(0));
    assert_eq!(te.b.caret_count(), 1);
    assert_eq!(te.caret(0), (0, 1));
    te.run(|e| e.remove_caret(0));
    assert_eq!(te.b.caret_count(), 1);
}

#[test]
fn sorted_carets_go_by_selection_start() {
    let mut te = multicaret();
    let mut sorted = |f: &dyn Fn(&mut MultilineEdit)| {
        te.run(|e| {
            e.remove_secondary_carets();
            f(e);
        });
        te.b.sorted_carets(false)
    };
    let s = sorted(&|e| {
        e.add_caret(0, 1);
        e.add_caret(1, 0);
    });
    assert_eq!(s, [0, 1, 2]);
    let s = sorted(&|e| {
        e.set_caret_line(1, 0, 0);
        e.add_caret(0, 1);
        e.add_caret(0, 0);
    });
    assert_eq!(s, [2, 1, 0]);
    let s = sorted(&|e| {
        e.set_caret_line(0, 0, 0);
        e.add_caret(1, 0);
        e.add_caret(0, 1);
        e.add_caret(1, 1);
    });
    assert_eq!(s, [0, 2, 1, 3]);
    let s = sorted(&|e| {
        e.add_caret(0, 1);
        e.add_caret(1, 2);
        e.add_caret(0, 2);
        e.set_caret_column(1, 3);
    });
    assert_eq!(s, [0, 1, 3, 2]);
    let s = sorted(&|e| {
        e.select((1, 3), (1, 5), 0);
        e.add_caret(2, 0);
        e.select((1, 0), (2, 0), 1);
    });
    assert_eq!(s, [1, 0]);
}

fn reset(e: &mut MultilineEdit) {
    e.remove_secondary_carets();
    e.deselect(None);
}

#[test]
fn merging_joins_touching_carets_and_overlapping_selections() {
    let mut te = multicaret();
    te.run(|e| {
        e.set_text("this is some text\nfor selection");
        e.set_caret_line(0, 0, 0);
        e.set_caret_column(4, 0);
        e.add_caret(0, 6);
        e.add_caret(1, 6);
        e.merge_overlapping_carets();
    });
    assert_eq!(te.b.caret_count(), 3);
    let carets = [te.caret(0), te.caret(1), te.caret(2)];
    assert_eq!(carets, [(0, 4), (0, 6), (1, 6)]);

    // Not inside a multicaret edit; at its end.
    te.run(|e| {
        reset(e);
        e.begin_multicaret_edit();
        e.set_caret_line(0, 0, 0);
        e.set_caret_column(4, 0);
        e.add_caret(0, 4);
        e.merge_overlapping_carets();
    });
    assert!(te.b.is_in_multicaret_edit());
    assert_eq!(te.b.caret_count(), 2);
    te.run(|e| e.end_multicaret_edit());
    assert!(!te.b.is_in_multicaret_edit());
    assert_eq!(te.b.caret_count(), 1);
    assert_eq!(te.caret(0), (0, 4));

    // Selections apart, or only touching, stay.
    te.run(|e| {
        e.set_caret_column(4, 0);
        e.add_caret(0, 2);
        e.add_caret(1, 4);
        e.select((0, 4), (1, 2), 0);
        e.select((0, 2), (0, 3), 1);
        e.select((1, 4), (1, 8), 2);
        e.merge_overlapping_carets();
    });
    assert_eq!(te.b.caret_count(), 3);
    te.run(|e| {
        reset(e);
        e.set_caret_line(0, 0, 0);
        e.set_caret_column(4, 0);
        e.add_caret(1, 2);
        e.select((0, 4), (1, 2), 0);
        e.select((1, 2), (1, 5), 1);
        e.merge_overlapping_carets();
    });
    assert_eq!(te.b.caret_count(), 2);

    // Carets inside a selection join it.
    te.run(|e| {
        reset(e);
        e.set_caret_line(0, 0, 0);
        e.set_caret_column(3, 0);
        e.add_caret(0, 2);
        e.add_caret(1, 4);
        e.add_caret(1, 8);
        e.add_caret(1, 10);
        e.select((0, 2), (1, 8), 0);
        e.merge_overlapping_carets();
    });
    assert_eq!(te.b.caret_count(), 2);
    let range = (te.b.selection_from(0), te.b.selection_to(0));
    assert_eq!(range, ((0, 2), (1, 8)));
    assert!(te.b.is_caret_after_selection_origin(0));
    assert!(!te.b.has_selection(Some(1)));
    assert_eq!(te.caret(1), (1, 10));

    // Partly overlapping selections, and a smaller one inside a bigger one, become one.
    type Pos = (i64, i64);
    let cases: [[(Pos, Pos); 3]; 2] = [
        [((0, 2), (0, 6)), ((0, 4), (1, 3)), ((1, 0), (1, 5))],
        [((0, 2), (0, 6)), ((0, 8), (1, 3)), ((0, 2), (1, 5))],
    ];
    for sels in cases {
        te.run(|e| {
            reset(e);
            e.set_caret_line(0, 0, 0);
            e.set_caret_column(1, 0);
            e.add_caret(0, 2);
            e.add_caret(0, 3);
            for (i, (o, c)) in sels.into_iter().enumerate() {
                e.select(o, c, i);
            }
            e.merge_overlapping_carets();
        });
        assert_eq!(te.b.caret_count(), 1);
        let range = (te.b.selection_from(0), te.b.selection_to(0));
        assert_eq!(range, ((0, 2), (1, 5)));
        assert!(te.b.is_caret_after_selection_origin(0));
    }
    // Equal selections.
    te.run(|e| {
        reset(e);
        e.set_caret_line(0, 0, 0);
        e.set_caret_column(1, 0);
        e.add_caret(0, 2);
        e.select((0, 2), (1, 6), 0);
        e.select((0, 2), (1, 6), 1);
        e.merge_overlapping_carets();
    });
    assert!(te.b.has_selection(Some(0)));
    let range = (te.b.selection_from(0), te.b.selection_to(0));
    assert_eq!(range, ((0, 2), (1, 6)));
    assert!(te.b.is_caret_after_selection_origin(0));
}

#[test]
fn collapse_carets_moves_carets_in_a_range_to_its_start() {
    let mut te = multicaret();
    te.run(|e| {
        e.set_text("this is some text\nfor selection");
        e.add_caret(0, 9);
        e.add_caret(1, 0);
        e.add_caret(1, 2);
        e.add_caret(1, 6);
        e.begin_multicaret_edit();
        e.collapse_carets((0, 8), (1, 2), false);
    });
    assert_eq!(te.b.caret_count(), 5);
    assert!(!te.b.has_selection(None));
    let carets: Vec<_> = (0..5).map(|i| te.caret(i)).collect();
    assert_eq!(carets, [(0, 0), (0, 8), (0, 8), (1, 2), (1, 6)]);
    let ignored: Vec<_> = (0..5)
        .map(|i| te.b.multicaret_edit_ignore_caret(i))
        .collect();
    assert_eq!(ignored, [false, true, true, false, false]);
    // They merge at the end of the edit.
    te.run(|e| e.end_multicaret_edit());
    let carets: Vec<_> = (0..te.b.caret_count()).map(|i| te.caret(i)).collect();
    assert_eq!(carets, [(0, 0), (0, 8), (1, 2), (1, 6)]);

    te.run(|e| {
        e.remove_secondary_carets();
        e.set_caret_line(0, 0, 0);
        e.set_caret_column(3, 0);
        e.add_caret(1, 2);
        e.collapse_carets((0, 3), (1, 2), true);
    });
    assert_eq!(te.b.caret_count(), 1);
    assert_eq!(te.caret(0), (0, 3));

    // An enclosed selection goes.
    te.run(|e| {
        e.select((0, 5), (0, 7), 0);
        e.collapse_carets((0, 3), (1, 2), false);
    });
    assert!(!te.b.has_selection(None));
    assert_eq!(te.caret(0), (0, 3));
    // Only the caret end, or only the origin end, is inside.
    te.run(|e| {
        e.select((0, 1), (0, 7), 0);
        e.collapse_carets((0, 3), (1, 2), false);
    });
    assert!(te.b.has_selection(None));
    assert_eq!((te.caret(0), te.origin(0)), ((0, 3), (0, 1)));
    te.run(|e| {
        e.deselect(None);
        e.select((0, 7), (0, 1), 0);
        e.collapse_carets((0, 3), (1, 2), false);
    });
    assert!(te.b.has_selection(None));
    assert_eq!((te.caret(0), te.origin(0)), ((0, 1), (0, 3)));
}

#[test]
fn add_caret_at_carets_adds_a_caret_a_line_away_at_the_same_x() {
    let mut te = multicaret();
    te.run(|e| {
        e.set_caret_line(1, 0, 0);
        e.set_caret_column(9, 0);
        e.add_caret_at_carets(true);
    });
    // The column clamps.
    assert_eq!(te.b.caret_count(), 2);
    assert_eq!((te.caret(0), te.caret(1)), ((1, 9), (2, 4)));
    te.run(|e| e.add_caret_at_carets(true));
    assert_eq!(te.b.caret_count(), 2, "nothing below the last line");
    te.run(|e| e.add_caret_at_carets(false));
    assert_eq!(te.b.caret_count(), 3);
    assert!(!te.b.has_selection(None));
    let carets: Vec<_> = (0..3).map(|i| te.caret(i)).collect();
    assert_eq!(carets, [(1, 9), (2, 4), (0, 7)]);
    te.run(|e| e.add_caret_at_carets(false));
    assert_eq!(te.b.caret_count(), 3, "nothing above the first line");

    // A selection on the last or first line adds nothing.
    te.run(|e| {
        e.remove_secondary_carets();
        e.select((2, 1), (2, 4), 0);
        e.add_caret_at_carets(true);
    });
    assert_eq!(te.b.caret_count(), 1);
    assert_eq!((te.origin(0), te.caret(0)), ((2, 1), (2, 4)));
    te.run(|e| {
        e.select((0, 1), (0, 4), 0);
        e.add_caret_at_carets(false);
    });
    assert_eq!(te.b.caret_count(), 1);

    // Selections are copied; in the default font these are the same positions.
    te.run(|e| {
        e.select((0, 0), (0, 4), 0);
        e.add_caret_at_carets(true);
    });
    assert_eq!(te.b.caret_count(), 2);
    assert_eq!((te.origin(0), te.caret(0)), ((0, 0), (0, 4)));
    assert!(te.b.has_selection(Some(1)));
    assert_eq!((te.origin(1), te.caret(1)), ((1, 0), (1, 3)));
    te.run(|e| e.add_caret_at_carets(true));
    assert_eq!(te.b.caret_count(), 3);
    assert_eq!((te.origin(1), te.caret(1)), ((1, 0), (1, 3)));
    assert_eq!((te.origin(2), te.caret(2)), ((2, 0), (2, 4)));

    // The visual x stays across lines it does not fit.
    te.run(|e| e.set_text("\tthis is\nsome\n\ttest text"));
    let three = |te: &Te| (0..3).map(|i| te.caret(i)).collect::<Vec<_>>();
    te.run(|e| {
        reset(e);
        e.set_caret_line(0, 0, 0);
        e.set_caret_column(6, 0);
        e.add_caret_at_carets(true);
        e.add_caret_at_carets(true);
    });
    assert!(!te.b.has_selection(None));
    assert_eq!(three(&te), [(0, 6), (1, 4), (2, 6)]);
    te.run(|e| {
        reset(e);
        e.set_caret_line(2, 0, 0);
        e.set_caret_column(9, 0);
        e.add_caret_at_carets(false);
        e.add_caret_at_carets(false);
    });
    assert_eq!(three(&te), [(2, 9), (1, 4), (0, 8)]);
    te.run(|e| {
        reset(e);
        e.select((0, 8), (0, 5), 0);
        e.add_caret_at_carets(true);
        e.add_caret_at_carets(true);
    });
    assert_eq!(te.b.caret_count(), 3);
    assert_eq!((te.origin(0), te.caret(0)), ((0, 8), (0, 5)));
    assert!(!te.b.has_selection(Some(1)));
    assert_eq!(te.caret(1), (1, 4));
    assert_eq!((te.origin(2), te.caret(2)), ((2, 7), (2, 5)));
    te.run(|e| {
        reset(e);
        e.select((2, 9), (2, 5), 0);
        e.add_caret_at_carets(false);
        e.add_caret_at_carets(false);
    });
    assert_eq!(te.b.caret_count(), 3);
    assert_eq!((te.origin(0), te.caret(0)), ((2, 9), (2, 5)));
    assert!(!te.b.has_selection(Some(1)));
    assert_eq!(te.caret(1), (1, 4));
    assert_eq!((te.origin(2), te.caret(2)), ((0, 8), (0, 5)));

    // Overlapping selections merge.
    te.run(|e| {
        reset(e);
        e.select((0, 1), (0, 5), 0);
        e.add_caret(1, 0);
        e.select((1, 1), (1, 3), 1);
        e.add_caret_at_carets(true);
    });
    assert_eq!(te.b.caret_count(), 3);
    assert_eq!((te.origin(0), te.caret(0)), ((0, 1), (0, 5)));
    assert_eq!((te.origin(1), te.caret(1)), ((1, 1), (1, 4)));
    assert_eq!((te.origin(2), te.caret(2)), ((2, 0), (2, 3)));

    // A selection over two lines.
    te.run(|e| {
        reset(e);
        e.set_caret_line(0, 0, 0);
        e.set_caret_column(1, 0);
        e.select((0, 3), (1, 1), 0);
        e.add_caret_at_carets(true);
    });
    assert_eq!(te.b.caret_count(), 2);
    assert_eq!((te.origin(0), te.caret(0)), ((0, 3), (1, 1)));
    assert_eq!((te.origin(1), te.caret(1)), ((1, 3), (2, 0)));

    te.run(|e| {
        e.remove_secondary_carets();
        e.set_multiple_carets_enabled(false);
        e.add_caret_at_carets(true);
    });
    assert_eq!(te.b.caret_count(), 1);
}

#[test]
fn wrapped_lines_break_into_rows_at_words_and_carets_keep_their_row() {
    let mut te = Te::new();
    let text = "Lorem ipsum dolor sit amet, consectetur adipiscing elit.";
    te.run(|e| e.set_text(text));
    assert_eq!(
        te.run(|e| e.line_wrap_count(0)),
        0,
        "no wrap without a width"
    );
    te.wrap = Some(Wrap {
        width: 150.0,
        flags: BreakFlags::DEFAULT | BreakFlags::ADAPTIVE,
        indent: false,
    });
    let rows = te.run(|e| e.line_rows(0));
    assert!(rows.len() >= 3, "{rows:?}");
    let len = text.chars().count();
    assert_eq!((rows[0].start, rows.last().unwrap().end), (0, len));
    for w in rows.windows(2) {
        assert_eq!(w[0].end, w[1].start);
        assert_eq!(
            text.chars().nth(w[1].start - 1),
            Some(' '),
            "rows break after spaces"
        );
    }
    let (count, wrapped) = te.run(|e| (e.line_wrap_count(0), e.line_wrapped_text(0)));
    assert_eq!(
        (count, wrapped.concat()),
        (rows.len() - 1, text.to_string())
    );
    let index = |te: &mut Te, c| te.run(|e| e.line_wrap_index_at_column(0, c));
    assert_eq!(index(&mut te, rows[1].start - 1), 0);
    assert_eq!(index(&mut te, rows[1].start), 1);
    assert_eq!(index(&mut te, len), rows.len() - 1);

    // A caret two chars into row 0 moved to row 1 lands near two chars into it, inside it.
    te.run(|e| {
        e.set_caret_column(2, 0);
        e.set_caret_line(0, 1, 0);
    });
    let (_, column) = te.caret(0);
    assert!(
        column > rows[1].start && column < rows[1].end,
        "{column} in {rows:?}"
    );
    assert_eq!(te.run(|e| e.caret_wrap_index(0)), 1);

    // Out of range.
    let bad = te.run(|e| {
        (
            e.is_line_wrapped(1),
            e.line_wrap_count(1),
            e.line_wrap_index_at_column(1, 0),
            e.line_wrap_index_at_column(0, 10000),
            e.line_wrapped_text(1).len(),
        )
    });
    assert_eq!(bad, (false, 0, 0, 0, 0));
}

#[test]
fn edits_of_one_action_undo_together_until_the_action_changes_or_closes() {
    use luna_text::EditAction;
    let mut te = Te::new();
    let typing = |te: &mut Te, s: &str| {
        te.run(|e| {
            e.start_action(EditAction::Typing);
            e.insert_text_at_caret(s, None);
            e.end_action();
        })
    };
    typing(&mut te, "a");
    typing(&mut te, "b");
    typing(&mut te, "c");
    te.run(|e| e.undo());
    assert_eq!(te.b.text(), "", "three keystrokes undo as one");
    te.run(|e| e.redo());
    assert_eq!(te.b.text(), "abc");

    typing(&mut te, "d");
    // A caret move closes the group.
    te.run(|e| e.push_current_op());
    typing(&mut te, "e");
    te.run(|e| e.undo());
    assert_eq!(te.b.text(), "abcd");

    // A different action closes it too.
    typing(&mut te, "f");
    te.run(|e| {
        e.start_action(EditAction::Backspace);
        e.backspace(None);
        e.end_action();
    });
    te.run(|e| e.undo());
    assert_eq!(te.b.text(), "abcdf");
    assert_eq!(te.b.current_action(), EditAction::None);
}

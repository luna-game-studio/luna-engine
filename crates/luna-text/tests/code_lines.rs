//! Line commands on code (Godot's CodeEdit text manipulation, `tests/scene/test_code_edit.cpp`):
//! backspace, cut, new lines, moving, deleting and duplicating lines, measured in Godot's
//! default font.

use luna_text::{
    FontDb, FontId, LineCache, MultilineBuffer, MultilineEdit, ShapedMetrics, TextStyle,
};

const OPEN_SANS: &[u8] = include_bytes!("../../luna-ui/assets/fonts/OpenSans_SemiBold.woff2");

/// A code edit in Open Sans SemiBold 16, Godot's default font and size.
struct Ce {
    b: MultilineBuffer,
    db: FontDb,
    font: FontId,
    cache: LineCache,
}

/// A caret: its selection origin while it selects, and where it is.
type At = (Option<(usize, usize)>, (usize, usize));

impl Ce {
    fn new() -> Self {
        let mut db = FontDb::new();
        let font = db.load(OPEN_SANS.to_vec()).unwrap()[0];
        let mut ce = Ce {
            b: MultilineBuffer::new(),
            db,
            font,
            cache: LineCache::default(),
        };
        ce.run(|t| t.set_code_editing(true));
        ce
    }

    fn run<R>(&mut self, f: impl FnOnce(&mut MultilineEdit) -> R) -> R {
        let style = TextStyle::new(self.font, 16.0);
        let tab = self.b.tab_size();
        let mut m = ShapedMetrics::new(&self.db, style, tab, &mut self.cache);
        f(&mut self.b.edit(&mut m))
    }

    fn set_text(&mut self, text: &str) {
        self.run(|t| t.set_text(text));
    }

    fn select(&mut self, from: (i64, i64), to: (i64, i64), caret: usize) {
        self.run(|t| t.select(from, to, caret));
    }

    fn set_caret(&mut self, line: i64, column: i64) {
        self.run(|t| {
            t.set_caret_line(line, 0, 0);
            t.set_caret_column(column, 0);
        });
    }

    fn add_caret(&mut self, line: i64, column: i64) {
        self.run(|t| t.add_caret(line, column)).unwrap();
    }

    fn carets(&self) -> Vec<At> {
        (0..self.b.caret_count())
            .map(|i| {
                let c = &self.b.carets()[i];
                let origin = c.selected.then_some((c.origin_line, c.origin_column));
                (origin, (c.line, c.column))
            })
            .collect()
    }

    fn folding(&mut self, on: bool) {
        self.run(|t| t.set_line_folding(on));
    }

    fn fold(&mut self, l: usize) {
        self.run(|t| t.fold_line(l));
    }

    fn secondary_off(&mut self) {
        self.run(|t| t.remove_secondary_carets());
    }
}

fn at(l: usize, c: usize) -> At {
    (None, (l, c))
}

fn sel(origin: (usize, usize), caret: (usize, usize)) -> At {
    (Some(origin), caret)
}

const TEXT: &str = "test\nlines\nto\n\nmove\naround";

#[test]
fn moving_lines_up_carries_carets_and_selections() {
    let mut c = Ce::new();
    c.set_text(TEXT);
    c.set_caret(2, 1);
    c.run(|t| t.move_lines_up());
    assert_eq!(c.b.text(), "test\nto\nlines\n\nmove\naround");
    assert_eq!(c.carets(), [at(1, 1)]);
    c.run(|t| t.undo());
    assert_eq!(c.b.text(), TEXT);
    assert_eq!(c.carets(), [at(2, 1)]);
    c.run(|t| t.redo());
    assert_eq!(c.b.text(), "test\nto\nlines\n\nmove\naround");
    assert_eq!(c.carets(), [at(1, 1)]);

    // Nothing at the first line.
    c.set_text(TEXT);
    c.set_caret(0, 1);
    c.run(|t| t.move_lines_up());
    assert_eq!(c.b.text(), TEXT);
    assert_eq!(c.carets(), [at(0, 1)]);

    // Nothing at the first line when the selection ends at column 0.
    c.set_text(TEXT);
    c.select((0, 0), (1, 0), 0);
    c.run(|t| t.move_lines_up());
    assert_eq!(c.b.text(), TEXT);
    assert_eq!(c.carets(), [sel((0, 0), (1, 0))]);

    // An empty line.
    c.set_text(TEXT);
    c.set_caret(3, 0);
    c.run(|t| t.move_lines_up());
    assert_eq!(c.b.text(), "test\nlines\n\nto\nmove\naround");
    assert_eq!(c.carets(), [at(2, 0)]);

    // Several lines with a selection, either way.
    c.set_text(TEXT);
    c.select((4, 0), (5, 1), 0);
    c.run(|t| t.move_lines_up());
    assert_eq!(c.b.text(), "test\nlines\nto\nmove\naround\n");
    assert_eq!(c.carets(), [sel((3, 0), (4, 1))]);
    c.set_text(TEXT);
    c.select((5, 2), (4, 1), 0);
    c.run(|t| t.move_lines_up());
    assert_eq!(c.b.text(), "test\nlines\nto\nmove\naround\n");
    assert_eq!(c.carets(), [sel((4, 2), (3, 1))]);

    // A selection's last line stays when it ends at column 0.
    c.set_text(TEXT);
    c.select((4, 0), (5, 0), 0);
    c.run(|t| t.move_lines_up());
    assert_eq!(c.b.text(), "test\nlines\nto\nmove\n\naround");
    assert_eq!(c.carets(), [sel((3, 0), (4, 0))]);

    // A line with several carets moves once.
    c.set_text(TEXT);
    c.select((5, 2), (5, 4), 0);
    c.add_caret(4, 0);
    c.add_caret(4, 4);
    c.run(|t| t.move_lines_up());
    assert_eq!(c.b.text(), "test\nlines\nto\nmove\naround\n");
    assert_eq!(c.carets(), [sel((4, 2), (4, 4)), at(3, 0), at(3, 4)]);
    c.secondary_off();

    // Separate lines with several selections.
    c.set_text(TEXT);
    c.select((2, 2), (1, 4), 0);
    c.add_caret(5, 0);
    c.select((5, 0), (5, 1), 1);
    c.run(|t| t.move_lines_up());
    assert_eq!(c.b.text(), "lines\nto\ntest\n\naround\nmove");
    assert_eq!(c.carets(), [sel((1, 2), (0, 4)), sel((4, 0), (4, 1))]);
    c.secondary_off();

    // Adjacent selections ending at column 0.
    c.set_text(TEXT);
    c.select((1, 2), (2, 0), 0);
    c.add_caret(2, 2);
    c.select((2, 2), (3, 0), 1);
    c.run(|t| t.move_lines_up());
    assert_eq!(c.b.text(), "lines\nto\ntest\n\nmove\naround");
    assert_eq!(c.carets(), [sel((0, 2), (1, 0)), sel((1, 2), (2, 0))]);
    c.secondary_off();
    c.run(|t| t.deselect(None));

    // Moving into a fold unfolds it.
    c.folding(true);
    c.set_text("test\n\tline1 test\n\t\tline 2\ntest2");
    c.set_caret(3, 0);
    c.fold(0);
    assert!(c.b.is_line_folded(0));
    c.run(|t| t.move_lines_up());
    assert_eq!(c.carets(), [at(2, 0)]);
    assert_eq!(c.b.text(), "test\n\tline1 test\ntest2\n\t\tline 2");
    assert!(!c.b.is_line_folded(0));
}

#[test]
fn moving_lines_down_carries_carets_and_selections() {
    let mut c = Ce::new();
    c.set_text(TEXT);
    c.set_caret(1, 1);
    c.run(|t| t.move_lines_down());
    assert_eq!(c.b.text(), "test\nto\nlines\n\nmove\naround");
    assert_eq!(c.carets(), [at(2, 1)]);
    c.run(|t| t.undo());
    assert_eq!(c.b.text(), TEXT);
    assert_eq!(c.carets(), [at(1, 1)]);
    c.run(|t| t.redo());
    assert_eq!(c.b.text(), "test\nto\nlines\n\nmove\naround");
    assert_eq!(c.carets(), [at(2, 1)]);

    // Nothing at the last line.
    c.set_text(TEXT);
    c.set_caret(5, 1);
    c.run(|t| t.move_lines_down());
    assert_eq!(c.b.text(), TEXT);
    assert_eq!(c.carets(), [at(5, 1)]);

    // Nothing at the last line when the selection ends at column 0.
    c.set_text(TEXT);
    c.select((4, 0), (5, 0), 0);
    c.run(|t| t.move_lines_down());
    assert_eq!(c.b.text(), TEXT);
    assert_eq!(c.carets(), [sel((4, 0), (5, 0))]);

    // An empty line.
    c.set_text(TEXT);
    c.set_caret(3, 0);
    c.run(|t| t.move_lines_down());
    assert_eq!(c.b.text(), "test\nlines\nto\nmove\n\naround");
    assert_eq!(c.carets(), [at(4, 0)]);

    // Several lines with a selection, either way.
    c.set_text(TEXT);
    c.select((1, 0), (2, 1), 0);
    c.run(|t| t.move_lines_down());
    assert_eq!(c.b.text(), "test\n\nlines\nto\nmove\naround");
    assert_eq!(c.carets(), [sel((2, 0), (3, 1))]);
    c.set_text(TEXT);
    c.select((2, 2), (1, 1), 0);
    c.run(|t| t.move_lines_down());
    assert_eq!(c.b.text(), "test\n\nlines\nto\nmove\naround");
    assert_eq!(c.carets(), [sel((3, 2), (2, 1))]);

    // A selection's last line stays when it ends at column 0.
    c.set_text(TEXT);
    c.select((1, 0), (2, 0), 0);
    c.run(|t| t.move_lines_down());
    assert_eq!(c.b.text(), "test\nto\nlines\n\nmove\naround");
    assert_eq!(c.carets(), [sel((2, 0), (3, 0))]);

    // A line with several carets moves once.
    c.set_text(TEXT);
    c.select((1, 2), (1, 4), 0);
    c.add_caret(0, 0);
    c.add_caret(0, 1);
    c.run(|t| t.move_lines_down());
    assert_eq!(c.b.text(), "to\ntest\nlines\n\nmove\naround");
    assert_eq!(c.carets(), [sel((2, 2), (2, 4)), at(1, 0), at(1, 1)]);

    // Separate lines with several selections.
    c.secondary_off();
    c.set_text(TEXT);
    c.select((0, 2), (1, 4), 0);
    c.add_caret(4, 0);
    c.select((4, 0), (4, 2), 1);
    c.run(|t| t.move_lines_down());
    assert_eq!(c.b.text(), "to\ntest\nlines\n\naround\nmove");
    assert_eq!(c.carets(), [sel((1, 2), (2, 4)), sel((5, 0), (5, 2))]);

    // Adjacent selections ending at column 0.
    c.set_text(TEXT);
    c.select((1, 2), (2, 0), 0);
    c.add_caret(2, 2);
    c.select((2, 2), (3, 0), 1);
    c.run(|t| t.move_lines_down());
    assert_eq!(c.b.text(), "test\n\nlines\nto\nmove\naround");
    assert_eq!(c.carets(), [sel((2, 2), (3, 0)), sel((3, 2), (4, 0))]);
    c.secondary_off();

    // Disconnected adjacent selections ending at column 0.
    c.set_text(TEXT);
    c.select((0, 2), (1, 0), 0);
    c.add_caret(2, 2);
    c.select((2, 0), (3, 0), 1);
    c.run(|t| t.move_lines_down());
    assert_eq!(c.b.text(), "lines\ntest\n\nto\nmove\naround");
    assert_eq!(c.carets(), [sel((1, 2), (2, 0)), sel((3, 0), (4, 0))]);
    c.secondary_off();
    c.run(|t| t.deselect(None));

    // Moving into a fold unfolds it.
    c.folding(true);
    c.set_text("test\ntest2\n\tline1 test\n\t\tline 2\ntest2");
    c.set_caret(0, 0);
    c.fold(1);
    assert!(c.b.is_line_folded(1));
    c.run(|t| t.move_lines_down());
    assert_eq!(c.carets(), [at(1, 0)]);
    assert_eq!(c.b.text(), "test2\ntest\n\tline1 test\n\t\tline 2\ntest2");
    assert!(!c.b.is_line_folded(0));
    assert!(!c.b.is_line_folded(1));
}

#[test]
fn deleting_lines_removes_each_caret_line_once() {
    let mut c = Ce::new();
    c.set_text("test\nlines\nto\n\ndelete");
    c.set_caret(1, 1);
    c.run(|t| t.delete_lines());
    assert_eq!(c.b.text(), "test\nto\n\ndelete");
    assert_eq!(c.carets(), [at(1, 1)]);
    c.run(|t| t.undo());
    assert_eq!(c.b.text(), "test\nlines\nto\n\ndelete");
    assert_eq!(c.carets(), [at(1, 1)]);
    c.run(|t| t.redo());
    assert_eq!(c.b.text(), "test\nto\n\ndelete");
    assert_eq!(c.carets(), [at(1, 1)]);

    // An empty line.
    c.set_caret(2, 0);
    c.run(|t| t.delete_lines());
    assert_eq!(c.b.text(), "test\nto\ndelete");
    assert_eq!(c.carets(), [at(2, 0)]);

    // One line for several carets on it; they move down, their columns clamped.
    c.set_caret(0, 0);
    c.add_caret(0, 1);
    c.add_caret(0, 4);
    c.run(|t| t.delete_lines());
    assert_eq!(c.b.text(), "to\ndelete");
    assert_eq!(c.carets(), [at(0, 0), at(0, 1), at(0, 2)]);

    // A selection's lines.
    c.secondary_off();
    c.set_text("test\nlines\nto\n\ndelete");
    c.select((0, 1), (2, 1), 0);
    c.run(|t| t.delete_lines());
    assert_eq!(c.b.text(), "\ndelete");
    assert_eq!(c.carets(), [at(0, 0)]);

    // Not a selection's last line at column 0.
    c.set_text("test\nlines\nto\n\ndelete");
    c.select((0, 1), (1, 0), 0);
    c.run(|t| t.delete_lines());
    assert_eq!(c.b.text(), "lines\nto\n\ndelete");
    assert_eq!(c.carets(), [at(0, 0)]);

    // Several carets' lines.
    c.set_text("test\nlines\nto\n\ndelete");
    c.set_caret(0, 2);
    c.add_caret(1, 0);
    c.add_caret(4, 5);
    c.run(|t| t.delete_lines());
    assert_eq!(c.b.text(), "to\n");
    assert_eq!(c.carets(), [at(0, 0), at(1, 0)]);

    // Separate selections' lines.
    c.secondary_off();
    c.set_text("test\nlines\nto\n\ndelete");
    c.add_caret(4, 5);
    c.select((0, 1), (1, 1), 0);
    c.select((5, 5), (4, 0), 1);
    c.run(|t| t.delete_lines());
    assert_eq!(c.b.text(), "to\n");
    assert_eq!(c.carets(), [at(0, 1), at(1, 0)]);

    // The only line loses its text.
    c.secondary_off();
    c.set_text("test");
    c.set_caret(0, 4);
    c.run(|t| t.delete_lines());
    assert_eq!(c.b.text(), "");
    assert_eq!(c.carets(), [at(0, 0)]);
}

#[test]
fn duplicating_a_selection_or_a_line_puts_the_copy_before_it() {
    let mut c = Ce::new();
    c.set_text("test\nlines\nto\n\nduplicate");
    c.select((0, 1), (1, 2), 0);
    c.run(|t| t.duplicate_selection());
    assert_eq!(c.b.text(), "test\nliest\nlines\nto\n\nduplicate");
    assert_eq!(c.carets(), [sel((1, 2), (2, 2))]);
    c.run(|t| t.undo());
    assert_eq!(c.b.text(), "test\nlines\nto\n\nduplicate");
    assert_eq!(c.carets(), [sel((0, 1), (1, 2))]);
    c.run(|t| t.redo());
    assert_eq!(c.b.text(), "test\nliest\nlines\nto\n\nduplicate");
    assert_eq!(c.carets(), [sel((1, 2), (2, 2))]);

    // Right to left.
    c.set_text("test\nlines\nto\n\nduplicate");
    c.select((1, 1), (0, 2), 0);
    c.run(|t| t.duplicate_selection());
    assert_eq!(c.b.text(), "test\nlst\nlines\nto\n\nduplicate");
    assert_eq!(c.carets(), [sel((2, 1), (1, 1))]);

    // The line without a selection.
    c.run(|t| t.deselect(None));
    c.set_text("test\nlines\nto\n\nduplicate");
    c.set_caret(1, 2);
    c.run(|t| t.duplicate_selection());
    assert_eq!(c.b.text(), "test\nlines\nlines\nto\n\nduplicate");
    assert_eq!(c.carets(), [at(2, 2)]);

    // Several lines.
    c.set_text("test\nlines\nto\n\nduplicate");
    c.set_caret(1, 2);
    c.add_caret(5, 0);
    c.add_caret(0, 4);
    c.run(|t| t.duplicate_selection());
    assert_eq!(
        c.b.text(),
        "test\ntest\nlines\nlines\nto\n\nduplicate\nduplicate"
    );
    assert_eq!(c.carets(), [at(3, 2), at(7, 0), at(1, 4)]);

    // Separate selections.
    c.secondary_off();
    c.set_text("test\nlines\nto\n\nduplicate");
    c.add_caret(4, 4);
    c.add_caret(0, 1);
    c.add_caret(0, 4);
    c.select((2, 0), (2, 1), 0);
    c.select((3, 0), (4, 4), 1);
    c.select((0, 1), (0, 0), 2);
    c.select((0, 2), (0, 4), 3);
    c.run(|t| t.duplicate_selection());
    assert_eq!(c.b.text(), "ttestst\nlines\ntto\n\ndupl\nduplicate");
    assert_eq!(
        c.carets(),
        [
            sel((2, 1), (2, 2)),
            sel((4, 4), (5, 4)),
            sel((0, 2), (0, 1)),
            sel((0, 5), (0, 7)),
        ]
    );

    // Adjacent selections.
    c.secondary_off();
    c.set_text("test\nlines\nto\n\nduplicate");
    c.add_caret(1, 2);
    c.select((1, 0), (1, 1), 0);
    c.select((1, 1), (1, 4), 1);
    c.run(|t| t.duplicate_selection());
    assert_eq!(c.b.text(), "test\nllineines\nto\n\nduplicate");
    assert_eq!(c.carets(), [sel((1, 1), (1, 2)), sel((1, 5), (1, 8))]);

    // Lines first, then selections, when there are both.
    c.secondary_off();
    c.set_text("test duplicate");
    c.select((0, 14), (0, 13), 0);
    c.add_caret(0, 8);
    c.add_caret(0, 4);
    c.select((0, 2), (0, 4), 2);
    c.run(|t| t.duplicate_selection());
    assert_eq!(c.b.text(), "test duplicate\ntestst duplicatee");
    assert_eq!(
        c.carets(),
        [sel((1, 17), (1, 16)), at(1, 10), sel((1, 4), (1, 6))]
    );
}

const SCRIPT: &str = "extends Node

func _ready():
\tvar a := len(OS.get_cmdline_args())
\tvar b := get_child_count()
\tvar c := a + b
\tfor i in range(c):
\t\tprint(\"This is the solution: \", sin(i))
\tvar pos = get_index() - 1
\tprint(\"Make sure this exits: %b\" % pos)
";

/// `SCRIPT` with lines `from..=to` (0-based) repeated after themselves.
fn repeated(ranges: &[(usize, usize)]) -> String {
    let lines: Vec<&str> = SCRIPT.split('\n').collect();
    let mut out = Vec::new();
    for (l, line) in lines.iter().enumerate() {
        out.push(*line);
        if let Some(&(from, _)) = ranges.iter().find(|&&(_, to)| to == l) {
            out.extend(&lines[from..=l]);
        }
    }
    out.join("\n")
}

#[test]
fn duplicating_lines_copies_each_caret_line_range_below_itself() {
    let mut c = Ce::new();
    c.set_text(SCRIPT);
    c.set_caret(0, 0);
    c.run(|t| t.duplicate_lines());
    assert_eq!(c.b.line(0), "extends Node");
    assert_eq!(c.b.line(1), "extends Node");
    assert_eq!(c.b.line(2), "");
    assert_eq!(c.carets(), [at(1, 0)]);

    // A selection's lines, either way.
    c.set_text(SCRIPT);
    c.select((4, 8), (6, 15), 0);
    c.run(|t| t.duplicate_lines());
    assert_eq!(c.b.text(), repeated(&[(4, 6)]));
    assert_eq!(c.carets(), [sel((7, 8), (9, 15))]);
    c.set_text(SCRIPT);
    c.select((6, 15), (4, 8), 0);
    c.run(|t| t.duplicate_lines());
    assert_eq!(c.b.text(), repeated(&[(4, 6)]));
    assert_eq!(c.carets(), [sel((9, 15), (7, 8))]);

    // Single lines with several carets, each line once.
    c.secondary_off();
    c.run(|t| t.deselect(None));
    c.set_text(SCRIPT);
    c.set_caret(3, 1);
    c.add_caret(5, 1);
    c.add_caret(5, 5);
    c.add_caret(4, 2);
    c.run(|t| t.duplicate_lines());
    assert_eq!(c.b.text(), repeated(&[(3, 3), (4, 4), (5, 5)]));
    assert_eq!(c.carets(), [at(4, 1), at(8, 1), at(8, 5), at(6, 2)]);

    // Several selections.
    c.secondary_off();
    c.set_text(SCRIPT);
    c.add_caret(4, 2);
    c.add_caret(6, 0);
    c.add_caret(7, 8);
    c.select((0, 0), (2, 5), 0);
    c.select((3, 0), (4, 2), 1);
    c.select((7, 1), (6, 0), 2);
    c.select((7, 3), (7, 8), 3);
    c.run(|t| t.duplicate_lines());
    assert_eq!(c.b.text(), repeated(&[(0, 2), (3, 4), (6, 7)]));
    assert_eq!(
        c.carets(),
        [
            sel((3, 0), (5, 5)),
            sel((8, 0), (9, 2)),
            sel((14, 1), (13, 0)),
            sel((14, 3), (14, 8)),
        ]
    );
}

#[test]
fn backspace_on_code_joins_lines_and_unfolds_the_line_above() {
    let mut c = Ce::new();
    let bs = |c: &mut Ce| c.run(|t| t.backspace(None));
    c.set_text("test backspace");
    c.select((0, 0), (0, 5), 0);
    bs(&mut c);
    assert_eq!(c.b.line(0), "backspace");
    assert_eq!(c.carets(), [at(0, 0)]);
    c.set_text("test backspace");
    c.select((0, 5), (0, 0), 0);
    bs(&mut c);
    assert_eq!(c.b.line(0), "backspace");
    assert_eq!(c.carets(), [at(0, 0)]);

    // At a line start it joins the line above.
    c.set_text("line 1\nline 2");
    c.set_caret(1, 0);
    bs(&mut c);
    assert_eq!(c.b.line(0), "line 1line 2");
    assert_eq!(c.carets(), [at(0, 6)]);

    // Several carets, one at a line start.
    c.set_text("line 1\nline 2");
    c.set_caret(1, 2);
    c.add_caret(1, 0);
    c.add_caret(1, 5);
    bs(&mut c);
    assert_eq!(c.b.text(), "line 1lne2");
    assert_eq!(c.carets(), [at(0, 7), at(0, 6), at(0, 9)]);
    c.secondary_off();

    // Carets close together merge.
    c.set_text("line 1\nline 2");
    c.set_caret(1, 2);
    c.add_caret(1, 1);
    bs(&mut c);
    assert_eq!(c.b.text(), "line 1\nne 2");
    assert_eq!(c.carets(), [at(1, 0)]);

    // All the text selected.
    c.set_text("line 1\nline 2\nline 3");
    c.run(|t| t.select_all());
    bs(&mut c);
    assert_eq!(c.b.text(), "");
    assert_eq!(c.carets(), [at(0, 0)]);

    // Nothing at the very start.
    c.set_text("line 1\nline 2\nline 3");
    c.set_caret(0, 0);
    bs(&mut c);
    assert_eq!(c.b.text(), "line 1\nline 2\nline 3");
    assert_eq!(c.carets(), [at(0, 0)]);

    // At a line start it unfolds the fold above; elsewhere it does not.
    c.folding(true);
    c.set_text("line 1\n\tline 2\nline 3");
    c.set_caret(2, 0);
    c.fold(0);
    bs(&mut c);
    assert!(!c.b.is_line_folded(0));
    c.set_text("line 1\n\tline 2\nline 3");
    c.set_caret(2, 4);
    c.fold(0);
    bs(&mut c);
    assert!(c.b.is_line_folded(0));
}

#[test]
fn cutting_without_a_selection_takes_whole_lines_and_unfolds_them() {
    let mut c = Ce::new();
    c.folding(true);
    let cut = |c: &mut Ce| c.run(|t| t.cut(None, true)).map(|(text, _)| text);

    c.set_text("this is\nsome\n");
    c.set_caret(0, 6);
    assert_eq!(cut(&mut c).as_deref(), Some("this is\n"));
    assert_eq!(c.b.text(), "some\n");
    // In the default font, this is the same position.
    assert_eq!(c.carets(), [at(0, 3)]);
    c.run(|t| t.undo());
    assert_eq!(c.b.text(), "this is\nsome\n");
    assert_eq!(c.carets(), [at(0, 6)]);
    c.run(|t| t.redo());
    assert_eq!(c.b.text(), "some\n");
    assert_eq!(c.carets(), [at(0, 3)]);

    // A folded line unfolds.
    c.set_text("this is\n\tsome\n");
    c.fold(0);
    assert!(c.b.is_line_folded(0));
    assert_eq!(cut(&mut c).as_deref(), Some("this is\n"));
    assert!(!c.b.is_line_folded(0));
    assert_eq!(c.b.text(), "\tsome\n");
    assert_eq!(c.b.caret_line(0), 0);

    // A selection alone.
    c.set_text("this is\nsome\n");
    c.select((0, 5), (0, 7), 0);
    assert_eq!(cut(&mut c).as_deref(), Some("is"));
    assert_eq!(c.b.text(), "this \nsome\n");
    assert_eq!(c.carets(), [at(0, 5)]);

    // Not editable: copied, not removed.
    c.set_text("this is\nsome\n");
    c.set_caret(0, 5);
    c.b.editable = false;
    assert_eq!(cut(&mut c).as_deref(), Some("this is\n"));
    c.b.editable = true;
    assert_eq!(c.b.text(), "this is\nsome\n");
    assert_eq!(c.carets(), [at(0, 5)]);

    // Several carets; the caret on the removed line merges.
    c.set_text("this is\nsome\n");
    c.set_caret(0, 3);
    c.add_caret(0, 2);
    c.add_caret(0, 4);
    c.add_caret(2, 0);
    assert_eq!(cut(&mut c).as_deref(), Some("this is\n\n"));
    assert_eq!(c.b.text(), "some");
    assert_eq!(c.carets(), [at(0, 2), at(0, 3), at(0, 4)]);
    c.secondary_off();

    // The only line loses its text, and an empty line cuts as a line break.
    c.set_caret(0, 2);
    assert_eq!(cut(&mut c).as_deref(), Some("some\n"));
    assert_eq!(c.b.text(), "");
    assert_eq!(c.b.line_count(), 1);
    assert_eq!(c.carets(), [at(0, 0)]);
    assert_eq!(cut(&mut c).as_deref(), Some("\n"));
    assert_eq!(c.b.text(), "");
    assert_eq!(c.carets(), [at(0, 0)]);

    // Several lines, in order.
    c.set_text("this is\nsome\ntext to\nbe\n\ncut");
    c.set_caret(2, 7);
    c.add_caret(3, 0);
    c.add_caret(0, 2);
    assert_eq!(cut(&mut c).as_deref(), Some("this is\ntext to\nbe\n"));
    assert_eq!(c.b.text(), "some\n\ncut");
    assert_eq!(c.carets(), [at(1, 0), at(0, 2)]);
    c.secondary_off();

    // Several selections, in order; plain carets are ignored.
    c.set_text("this is\nsome\ntext to\nbe\n\ncut");
    c.add_caret(3, 0);
    c.add_caret(0, 2);
    c.add_caret(2, 0);
    c.select((1, 0), (1, 2), 0);
    c.select((3, 0), (4, 0), 1);
    c.select((0, 5), (0, 3), 2);
    assert_eq!(cut(&mut c).as_deref(), Some("s \nso\nbe\n"));
    assert_eq!(c.b.text(), "thiis\nme\ntext to\n\ncut");
    assert_eq!(c.carets(), [at(1, 0), at(3, 0), at(0, 3), at(2, 0)]);
}

#[test]
fn cutting_nothing_with_the_empty_selection_clipboard_off_changes_nothing() {
    let mut c = Ce::new();
    c.set_text("this is\nsome\n");
    c.set_caret(0, 6);
    c.b.take_events();
    assert_eq!(c.run(|t| t.cut(None, false)), None);
    assert_eq!(c.b.text(), "this is\nsome\n");
    assert_eq!(c.carets(), [at(0, 6)]);
    assert_eq!(c.b.take_events(), []);
}

#[test]
fn new_lines_split_or_add_lines_at_each_caret() {
    let mut c = Ce::new();
    let nl = |c: &mut Ce, split: bool, above: bool| c.run(|t| t.new_line(split, above));
    c.set_text("test new line");
    c.set_caret(0, 13);
    nl(&mut c, true, false);
    assert_eq!(c.b.text(), "test new line\n");
    assert_eq!(c.carets(), [at(1, 0)]);

    c.set_text("test new line");
    c.set_caret(0, 5);
    nl(&mut c, true, false);
    assert_eq!(c.b.text(), "test \nnew line");
    assert_eq!(c.carets(), [at(1, 0)]);

    // The selection goes first.
    c.set_text("test new line");
    c.select((0, 0), (0, 5), 0);
    nl(&mut c, true, false);
    assert_eq!(c.b.text(), "\nnew line");
    assert_eq!(c.carets(), [at(1, 0)]);

    // A blank line below or above leaves the selected line whole.
    c.set_text("test new line");
    c.select((0, 0), (0, 5), 0);
    nl(&mut c, false, false);
    assert_eq!(c.b.text(), "test new line\n");
    assert_eq!(c.carets(), [at(1, 0)]);
    c.set_text("test new line");
    c.select((0, 0), (0, 5), 0);
    nl(&mut c, false, true);
    assert_eq!(c.b.text(), "\ntest new line");
    assert_eq!(c.carets(), [at(0, 0)]);

    // Several carets.
    c.set_text("test new line");
    c.set_caret(0, 5);
    c.add_caret(0, 8);
    nl(&mut c, true, false);
    assert_eq!(c.b.text(), "test \nnew\n line");
    assert_eq!(c.carets(), [at(1, 0), at(2, 0)]);
    c.set_text("test new line");
    c.secondary_off();
    c.set_caret(0, 5);
    c.add_caret(0, 8);
    nl(&mut c, false, false);
    assert_eq!(c.b.text(), "test new line\n\n");
    assert_eq!(c.carets(), [at(2, 0), at(1, 0)]);
    c.set_text("test new line");
    c.secondary_off();
    c.set_caret(0, 5);
    c.add_caret(0, 8);
    nl(&mut c, false, true);
    assert_eq!(c.b.text(), "\n\ntest new line");
    assert_eq!(c.carets(), [at(0, 0), at(1, 0)]);
}

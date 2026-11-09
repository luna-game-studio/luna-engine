//! Code editing on the multi-line model: delimiters, indentation, folding, code regions and
//! auto brace completion (Godot's CodeEdit, `tests/scene/test_code_edit.cpp`), measured in
//! Godot's default font.

use luna_text::{
    CodeOptions, DelimiterKind, FontDb, FontId, LineCache, MultilineBuffer, MultilineEdit,
    ShapedMetrics, TextStyle,
};

const OPEN_SANS: &[u8] = include_bytes!("../../luna-ui/assets/fonts/OpenSans_SemiBold.woff2");
const S: DelimiterKind = DelimiterKind::String;
const C: DelimiterKind = DelimiterKind::Comment;

/// A code edit in Open Sans SemiBold 16, Godot's default font and size.
struct Ce {
    b: MultilineBuffer,
    db: FontDb,
    font: FontId,
    cache: LineCache,
}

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

    fn line(&self, l: usize) -> &str {
        self.b.line(l)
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

    fn select(&mut self, from: (i64, i64), to: (i64, i64), caret: usize) {
        self.run(|t| t.select(from, to, caret));
    }

    fn set_caret(&mut self, line: i64, column: i64) {
        self.run(|t| {
            t.set_caret_line(line, 0, 0);
            t.set_caret_column(column, 0);
        });
    }

    fn add_caret(&mut self, line: i64, column: i64) -> Option<usize> {
        self.run(|t| t.add_caret(line, column))
    }

    fn options(&mut self, f: impl FnOnce(&mut CodeOptions)) {
        let mut o = self.b.code_options();
        f(&mut o);
        self.run(|t| t.set_code_options(o)).unwrap();
    }

    fn add(&mut self, kind: DelimiterKind, start: &str, end: &str, line_only: bool) -> bool {
        self.run(|t| t.add_delimiter(kind, start, end, line_only))
            .is_ok()
    }

    fn count(&self, kind: DelimiterKind) -> usize {
        self.b.delimiter_keys(kind).len()
    }

    /// Godot's three checks at one place: whether (`l`, `col`) is in a region of `kind`, and
    /// where that region starts and ends as (line, column).
    fn probe(&self, kind: DelimiterKind, l: usize, col: usize) -> Probe {
        let inside = match kind {
            S => self.b.is_in_string(l, Some(col)),
            C => self.b.is_in_comment(l, Some(col)),
        };
        (
            inside.is_some(),
            self.b.delimiter_start_position(l, col),
            self.b.delimiter_end_position(l, col),
        )
    }

    fn whole(&self, kind: DelimiterKind, l: usize) -> bool {
        match kind {
            S => self.b.is_in_string(l, None).is_some(),
            C => self.b.is_in_comment(l, None).is_some(),
        }
    }

    fn fold(&mut self, l: usize) {
        self.run(|t| t.fold_line(l));
    }

    fn unfold(&mut self, l: usize) {
        self.run(|t| t.unfold_line(l));
    }

    fn type_char(&mut self, c: char) {
        self.run(|t| t.handle_unicode_input(c, None, false));
    }

    /// Godot's `get_visible_line_count_in_range` without wrapping: the lines shown.
    fn shown_in(&self, a: usize, z: usize) -> usize {
        (a..=z).filter(|&l| !self.b.is_line_hidden(l)).count()
    }
}

type Probe = (bool, Option<(usize, usize)>, Option<(usize, usize)>);

const OUTSIDE: Probe = (false, None, None);

fn inside(start: (usize, usize), end: Option<(usize, usize)>) -> Probe {
    (true, Some(start), end)
}

/// A code edit without delimiters.
fn bare() -> Ce {
    let mut c = Ce::new();
    c.run(|t| {
        t.clear_delimiters(S);
        t.clear_delimiters(C);
    });
    c
}

// Delimiters.

#[test]
fn delimiters_are_added_unique_symbols_and_removed_by_kind() {
    for kind in [S, C] {
        let mut c = bare();
        assert!(c.add(kind, "\"", "\"", false));
        assert!(c.b.has_delimiter(kind, "\""));
        assert_eq!(c.count(kind), 1);
        // A start key only once; an end key many times.
        assert!(!c.add(kind, "\"", "'", false));
        assert_eq!(c.count(kind), 1);
        assert!(c.add(kind, "'", "\"", false));
        assert!(c.b.has_delimiter(kind, "'"));
        assert_eq!(c.count(kind), 2);
        // Both keys are symbols; the start key is not empty.
        for (start, end) in [("f", "\""), ("@", "f"), ("f", "f"), ("", "#")] {
            assert!(!c.add(kind, start, end, false));
            assert!(!c.b.has_delimiter(kind, start));
            assert_eq!(c.count(kind), 2);
        }
        assert!(c.add(kind, "#", "", false));
        assert!(c.b.has_delimiter(kind, "#"));
        assert_eq!(c.count(kind), 3);
        c.run(|t| t.remove_delimiter(kind, "#"));
        assert!(!c.b.has_delimiter(kind, "#"));
        assert_eq!(c.count(kind), 2);
        // Setting replaces them, in the property form.
        c.run(|t| t.set_delimiters(kind, &["^^ ^^"]));
        assert!(!c.b.has_delimiter(kind, "\""));
        assert!(c.b.has_delimiter(kind, "^^"));
        assert_eq!(c.b.delimiter_keys(kind), ["^^ ^^"]);
        c.run(|t| t.clear_delimiters(kind));
        assert!(!c.b.has_delimiter(kind, "^^"));
        assert_eq!(c.count(kind), 0);
    }
}

#[test]
fn strings_and_comments_share_start_keys_but_not_removal() {
    let mut c = bare();
    assert!(c.add(C, "#", "", false));
    assert_eq!(c.count(C), 1);
    assert!(!c.add(S, "#", "", false));
    assert!(!c.b.has_delimiter(S, "#"));
    assert_eq!(c.count(S), 0);
    assert!(c.add(S, "\"", "\"", false));
    assert!(!c.add(C, "\"", "", false));
    assert!(!c.b.has_delimiter(C, "\""));
    assert_eq!(c.count(C), 1);
    c.run(|t| t.remove_delimiter(C, "\""));
    assert!(c.b.has_delimiter(S, "\""));
    c.run(|t| t.remove_delimiter(S, "#"));
    assert!(c.b.has_delimiter(C, "#"));
    c.run(|t| t.clear_delimiters(C));
    assert_eq!(c.count(S), 1);
    assert!(c.add(C, "#", "", false));
    c.run(|t| t.clear_delimiters(S));
    assert_eq!(c.count(C), 1);
}

#[test]
fn one_line_delimiters_run_to_the_line_end() {
    for kind in [S, C] {
        let mut c = bare();
        // A blank end key makes it line only.
        assert!(c.add(kind, "#", "", false));
        c.run(|t| t.insert_text_at_caret(" \n#\n ", None));
        assert_eq!(c.probe(kind, 0, 1), OUTSIDE);
        assert_eq!(c.probe(kind, 1, 0), OUTSIDE);
        assert_eq!(c.probe(kind, 1, 1), inside((1, 1), Some((1, 2))));
        assert_eq!(c.probe(kind, 2, 1), OUTSIDE);
        let idx =
            c.b.is_in_string(1, Some(1))
                .or(c.b.is_in_comment(1, Some(1)));
        let d = &c.b.delimiters()[idx.unwrap()];
        assert_eq!((d.start.as_str(), d.end.as_str()), ("#", ""));

        // A start key inside the region belongs to it.
        c.set_text(" \n#  # \n ");
        assert_eq!(c.probe(kind, 0, 1), OUTSIDE);
        assert_eq!(c.probe(kind, 1, 0), OUTSIDE);
        assert_eq!(c.probe(kind, 1, 1), inside((1, 1), Some((1, 6))));
        assert_eq!(c.probe(kind, 1, 5), inside((1, 1), Some((1, 6))));
        assert_eq!(c.probe(kind, 2, 1), OUTSIDE);

        // Without a column the whole line, but for whitespace, is the region.
        c.set_text(" \n  #  # \n ");
        assert!(c.whole(kind, 1));
        c.set_text(" \n  text #  # \n ");
        assert!(!c.whole(kind, 1));

        // Removing, adding and clearing apply at once.
        c.set_text(" \n  #  # \n ");
        c.run(|t| t.remove_delimiter(kind, "#"));
        assert_eq!(c.count(kind), 0);
        assert!(!c.whole(kind, 1));
        assert!(c.add(kind, "#", "", false));
        assert!(c.whole(kind, 1));
        c.run(|t| t.clear_delimiters(kind));
        assert!(!c.whole(kind, 1));
    }
}

#[test]
fn a_string_inside_a_comment_is_part_of_the_comment() {
    let mut c = bare();
    assert!(c.add(S, "&", "", false));
    assert!(c.add(C, "#", "", false));
    c.set_text(" \n#  & \n ");
    assert_eq!(c.probe(C, 0, 1), OUTSIDE);
    assert_eq!(c.probe(C, 1, 0), OUTSIDE);
    assert_eq!(c.probe(C, 1, 1), inside((1, 1), Some((1, 6))));
    assert_eq!(c.probe(C, 1, 5), inside((1, 1), Some((1, 6))));
    assert!(c.b.is_in_string(1, Some(5)).is_none());
    assert_eq!(c.probe(C, 2, 1), OUTSIDE);
    // Without the comment the string shows.
    c.run(|t| t.remove_delimiter(C, "#"));
    assert_eq!(c.probe(C, 1, 1), OUTSIDE);
    assert_eq!(c.probe(S, 1, 5), inside((1, 4), Some((1, 6))));
}

#[test]
fn multiline_delimiters_span_lines_until_their_end_key() {
    for kind in [S, C] {
        let mut c = bare();
        assert!(c.add(kind, "#", "#", false));
        // Over one line.
        c.set_text(" \n #  # \n ");
        assert_eq!(c.probe(kind, 0, 1), OUTSIDE);
        assert_eq!(c.probe(kind, 1, 0), OUTSIDE);
        assert_eq!(c.probe(kind, 1, 2), inside((1, 2), Some((1, 5))));
        assert_eq!(c.probe(kind, 1, 6), OUTSIDE);
        assert_eq!(c.probe(kind, 2, 1), OUTSIDE);
        let idx =
            c.b.is_in_string(1, Some(2))
                .or(c.b.is_in_comment(1, Some(2)));
        let d = &c.b.delimiters()[idx.unwrap()];
        assert_eq!((d.start.as_str(), d.end.as_str()), ("#", "#"));

        // Over blank lines, then over lines with text.
        for text in [" \n # \n\n # \n ", " \n # \n \n # \n "] {
            c.set_text(text);
            assert_eq!(c.probe(kind, 0, 1), OUTSIDE);
            assert_eq!(c.probe(kind, 1, 0), OUTSIDE);
            let region = inside((1, 2), Some((3, 2)));
            assert_eq!(c.probe(kind, 1, 2), region);
            assert_eq!(c.probe(kind, 2, 0), region);
            assert_eq!(c.probe(kind, 3, 0), region);
            assert_eq!(c.probe(kind, 3, 3), OUTSIDE);
            assert_eq!(c.probe(kind, 4, 1), OUTSIDE);
        }

        // Another region's keys inside one belong to it.
        assert!(c.add(kind, "^", "^", false));
        c.set_text(" \n # ^\n \n^ # \n ");
        let region = inside((1, 2), Some((3, 3)));
        assert_eq!(c.probe(kind, 1, 0), OUTSIDE);
        assert_eq!(c.probe(kind, 1, 2), region);
        assert_eq!(c.probe(kind, 2, 0), region);
        assert_eq!(c.probe(kind, 3, 0), region);
        assert_eq!(c.probe(kind, 3, 3), OUTSIDE);
        assert_eq!(c.probe(kind, 4, 1), OUTSIDE);
        let idx =
            c.b.is_in_string(1, Some(2))
                .or(c.b.is_in_comment(1, Some(2)));
        assert_eq!(c.b.delimiters()[idx.unwrap()].start, "#");

        // Without an end key there is no end.
        c.set_text(" \n # \n ");
        assert_eq!(c.probe(kind, 1, 2), inside((1, 2), None));

        // Whole lines.
        c.set_text(" \n # \n\n #\n ");
        assert!(c.whole(kind, 1) && c.whole(kind, 2) && c.whole(kind, 3));
        c.set_text(" \n test # \n\n # test \n ");
        assert!(!c.whole(kind, 1));
        assert!(c.whole(kind, 2));
        assert!(!c.whole(kind, 3));

        // The regions follow typing.
        c.set_text("\n\n");
        c.set_caret(0, 0);
        assert!(!c.whole(kind, 0) && !c.whole(kind, 1));
        c.run(|t| t.insert_text_at_caret("#", None));
        assert!(c.whole(kind, 0) && c.whole(kind, 1));
        c.run(|t| t.insert_text_at_caret("#", None));
        assert!(c.whole(kind, 0));
        assert!(!c.whole(kind, 1));
    }
}

#[test]
fn a_string_inside_a_multiline_comment_does_not_count() {
    let mut c = bare();
    assert!(c.add(C, "#", "#", false));
    assert!(c.add(S, "^", "^", false));
    c.set_text(" \n # ^\n \n^ # \n ");
    let region = inside((1, 2), Some((3, 3)));
    assert_eq!(c.probe(C, 0, 1), OUTSIDE);
    assert_eq!(c.probe(C, 1, 0), OUTSIDE);
    assert_eq!(c.probe(C, 1, 2), region);
    assert_eq!(c.probe(C, 2, 0), region);
    assert_eq!(c.probe(C, 3, 0), region);
    assert_eq!(c.probe(C, 3, 3), OUTSIDE);
    assert_eq!(c.probe(C, 4, 1), OUTSIDE);
    assert!(c.whole(C, 1) && c.whole(C, 2) && c.whole(C, 3));
}

// Indentation.

#[test]
fn indent_options_set_the_tab_size_and_keep_first_prefix_chars() {
    let mut c = Ce::new();
    c.options(|o| o.indent_size = 10);
    assert_eq!(c.b.code_options().indent_size, 10);
    assert_eq!(c.b.tab_size(), 10);
    let o = c.b.code_options();
    assert!(
        c.run(|t| t.set_code_options(CodeOptions {
            indent_size: 0,
            ..o
        }))
        .is_err()
    );
    c.options(|o| o.auto_indent = true);
    assert!(c.b.code_options().auto_indent);
    c.options(|o| o.indent_using_spaces = true);
    assert!(c.b.code_options().indent_using_spaces);
    c.run(|t| t.set_auto_indent_prefixes(&["::", "s", "1"]));
    assert_eq!(c.b.auto_indent_prefixes(), [':', 's', '1']);
}

fn indenting(spaces: bool) -> Ce {
    let mut c = Ce::new();
    c.options(|o| {
        o.indent_size = 4;
        o.auto_indent = true;
        o.indent_using_spaces = spaces;
    });
    c
}

#[test]
fn indenting_with_tabs_inserts_at_carets_or_indents_selected_lines() {
    let mut c = indenting(false);
    c.b.editable = false;
    c.run(|t| t.do_indent());
    c.run(|t| t.indent_lines());
    assert_eq!(c.line(0), "");
    c.b.editable = true;
    c.run(|t| t.do_indent());
    assert_eq!(c.line(0), "\t");

    c.set_text("");
    c.run(|t| t.insert_text_at_caret("test", None));
    c.run(|t| t.do_indent());
    assert_eq!(c.line(0), "test\t");

    c.set_text("test text");
    c.set_caret(0, 5);
    c.add_caret(0, 7);
    c.add_caret(0, 2);
    c.run(|t| t.do_indent());
    assert_eq!(c.line(0), "te\tst \tte\txt");
    assert_eq!(c.b.caret_count(), 3);
    assert_eq!([c.caret(0).1, c.caret(1).1, c.caret(2).1], [7, 10, 3]);
    c.run(|t| t.remove_secondary_carets());

    // Whole lines, without a selection too.
    c.set_text("");
    c.run(|t| t.insert_text_at_caret("test", None));
    c.run(|t| t.indent_lines());
    assert_eq!(c.line(0), "\ttest");
    assert_eq!(c.caret(0), (0, 5));

    indents_selected_lines(&mut c, "\t", 1);
}

#[test]
fn indenting_with_spaces_goes_to_the_next_stop() {
    let mut c = indenting(true);
    c.b.editable = false;
    c.run(|t| t.do_indent());
    c.run(|t| t.indent_lines());
    assert_eq!(c.line(0), "");
    c.b.editable = true;
    c.run(|t| t.do_indent());
    assert_eq!(c.line(0), "    ");

    c.set_text("");
    c.run(|t| t.insert_text_at_caret("test", None));
    c.run(|t| t.do_indent());
    assert_eq!(c.line(0), "test    ");

    c.set_text("test text");
    c.set_caret(0, 5);
    c.add_caret(0, 7);
    c.add_caret(0, 2);
    c.run(|t| t.do_indent());
    assert_eq!(c.line(0), "te  st    te  xt");
    assert_eq!([c.caret(0).1, c.caret(1).1, c.caret(2).1], [10, 14, 4]);
    c.run(|t| t.remove_secondary_carets());

    c.set_text("");
    c.run(|t| t.insert_text_at_caret("test", None));
    c.run(|t| t.indent_lines());
    assert_eq!(c.line(0), "    test");
    assert_eq!(c.caret(0), (0, 8));

    // One indent adds only the spaces up to the stop.
    c.set_text(" test");
    c.run(|t| t.select_all());
    c.run(|t| t.do_indent());
    assert_eq!(c.line(0), "    test");
    assert_eq!((c.origin(0), c.caret(0)), ((0, 0), (0, 8)));

    indents_selected_lines(&mut c, "    ", 4);
}

/// The selection cases shared by tabs and spaces: `indent` is one indent, `n` its chars.
fn indents_selected_lines(c: &mut Ce, indent: &str, n: usize) {
    let indented = |s: &str| format!("{indent}{s}");
    c.set_text("test");
    c.run(|t| t.select_all());
    c.run(|t| t.do_indent());
    assert_eq!(c.line(0), indented("test"));
    assert!(c.b.has_selection(Some(0)));
    assert_eq!((c.origin(0), c.caret(0)), ((0, 0), (0, 4 + n)));

    c.set_text("test");
    c.select((0, 4), (0, 0), 0);
    c.run(|t| t.do_indent());
    assert_eq!(c.line(0), indented("test"));
    assert_eq!((c.origin(0), c.caret(0)), ((0, 4 + n), (0, 0)));

    c.set_text("test\ntext");
    c.run(|t| t.select_all());
    c.run(|t| t.do_indent());
    assert_eq!(
        (c.line(0), c.line(1)),
        (&*indented("test"), &*indented("text"))
    );
    assert_eq!((c.origin(0), c.caret(0)), ((0, 0), (1, 4 + n)));

    // A selection ending at a line's start leaves that line.
    c.set_text("test\ntext");
    c.select((0, 0), (1, 0), 0);
    c.run(|t| t.do_indent());
    assert_eq!((c.line(0), c.line(1)), (&*indented("test"), "text"));
    assert_eq!((c.origin(0), c.caret(0)), ((0, 0), (1, 0)));

    c.set_text("test\ntext");
    c.select((0, 4), (1, 0), 0);
    c.run(|t| t.do_indent());
    assert_eq!((c.line(0), c.line(1)), (&*indented("test"), "text"));
    assert_eq!((c.origin(0), c.caret(0)), ((0, 4 + n), (1, 0)));

    c.set_text("test\ntext");
    c.select((1, 0), (0, 4), 0);
    c.run(|t| t.do_indent());
    assert_eq!((c.line(0), c.line(1)), (&*indented("test"), "text"));
    assert_eq!((c.origin(0), c.caret(0)), ((1, 0), (0, 4 + n)));

    c.set_text("test");
    c.select((0, 1), (0, 2), 0);
    c.run(|t| t.do_indent());
    assert_eq!(c.line(0), indented("test"));
    assert_eq!((c.origin(0), c.caret(0)), ((0, 1 + n), (0, 2 + n)));

    // Several selections on a line indent it once.
    c.set_text("test");
    c.select((0, 1), (0, 2), 0);
    c.add_caret(0, 4);
    c.select((0, 4), (0, 3), 1);
    c.run(|t| t.do_indent());
    assert_eq!(c.line(0), indented("test"));
    assert_eq!(c.b.caret_count(), 2);
    assert_eq!((c.origin(0), c.caret(0)), ((0, 1 + n), (0, 2 + n)));
    assert_eq!((c.origin(1), c.caret(1)), ((0, 4 + n), (0, 3 + n)));
}

#[test]
fn unindenting_with_tabs_removes_one_leading_tab() {
    let mut c = indenting(false);
    c.set_text("\t");
    c.b.editable = false;
    c.run(|t| t.unindent_lines());
    assert_eq!(c.line(0), "\t");
    c.b.editable = true;
    c.run(|t| t.unindent_lines());
    assert_eq!(c.line(0), "");

    // Backspace removes a tab.
    c.set_text("");
    c.run(|t| t.insert_text_at_caret("\t", None));
    c.run(|t| t.backspace(None));
    assert_eq!(c.line(0), "");

    c.set_text("");
    c.run(|t| t.insert_text_at_caret("\ttest", None));
    c.run(|t| t.unindent_lines());
    assert_eq!(c.line(0), "test");
    assert_eq!(c.caret(0).1, 4);

    c.set_text("\t\ttest");
    c.set_caret(0, 1);
    c.add_caret(0, 3);
    c.run(|t| t.unindent_lines());
    assert_eq!(c.line(0), "\ttest");
    assert!(!c.b.has_selection(None));
    assert_eq!((c.caret(0), c.caret(1)), ((0, 0), (0, 2)));
    c.run(|t| t.remove_secondary_carets());

    c.set_text("\t\ttest");
    c.set_caret(0, 0);
    c.run(|t| t.unindent_lines());
    assert_eq!(c.line(0), "\ttest");
    assert_eq!(c.caret(0).1, 0);

    c.set_text("\t\ttest");
    c.run(|t| t.select_all());
    c.run(|t| t.unindent_lines());
    assert_eq!(c.line(0), "\ttest");
    assert_eq!((c.origin(0), c.caret(0)), ((0, 0), (0, 5)));

    c.set_text("\t\ttest");
    c.select((0, 6), (0, 0), 0);
    c.run(|t| t.unindent_lines());
    assert_eq!((c.origin(0), c.caret(0)), ((0, 5), (0, 0)));

    c.set_text("\t\ttest\n\t\ttext");
    c.run(|t| t.select_all());
    c.run(|t| t.unindent_lines());
    assert_eq!((c.line(0), c.line(1)), ("\ttest", "\ttext"));
    assert_eq!((c.origin(0), c.caret(0)), ((0, 0), (1, 5)));

    c.set_text("\ttest\n\ttext");
    c.select((0, 0), (1, 0), 0);
    c.run(|t| t.unindent_lines());
    assert_eq!((c.line(0), c.line(1)), ("test", "\ttext"));
    assert_eq!((c.origin(0), c.caret(0)), ((0, 0), (1, 0)));

    c.set_text("\ttest\n\ttext");
    c.select((1, 0), (0, 0), 0);
    c.run(|t| t.unindent_lines());
    assert_eq!((c.line(0), c.line(1)), ("test", "\ttext"));
    assert_eq!((c.origin(0), c.caret(0)), ((1, 0), (0, 0)));

    c.set_text("\ttest\n\ttext");
    c.select((0, 5), (1, 1), 0);
    c.run(|t| t.unindent_lines());
    assert_eq!((c.line(0), c.line(1)), ("test", "text"));
    assert_eq!((c.origin(0), c.caret(0)), ((0, 4), (1, 0)));

    c.set_text("\ttest");
    c.select((0, 1), (0, 2), 0);
    c.run(|t| t.unindent_lines());
    assert_eq!((c.origin(0), c.caret(0)), ((0, 0), (0, 1)));

    // A selection of only the tab goes.
    c.set_text("\ttest");
    c.select((0, 0), (0, 1), 0);
    c.run(|t| t.unindent_lines());
    assert_eq!(c.line(0), "test");
    assert!(!c.b.has_selection(None));
    assert_eq!(c.caret(0), (0, 0));

    c.set_text("\t\ttest");
    c.select((0, 1), (0, 2), 0);
    c.add_caret(0, 4);
    c.select((0, 4), (0, 3), 1);
    c.run(|t| t.unindent_lines());
    assert_eq!(c.line(0), "\ttest");
    assert_eq!(c.b.caret_count(), 2);
    assert_eq!((c.origin(0), c.caret(0)), ((0, 0), (0, 1)));
    assert_eq!((c.origin(1), c.caret(1)), ((0, 3), (0, 2)));
}

#[test]
fn unindenting_with_spaces_goes_back_to_the_previous_stop() {
    let mut c = indenting(true);
    c.set_text("    ");
    c.b.editable = false;
    c.run(|t| t.unindent_lines());
    assert_eq!(c.line(0), "    ");
    c.b.editable = true;
    c.run(|t| t.unindent_lines());
    assert_eq!(c.line(0), "");

    // Backspace in the indentation removes back to the stop.
    c.set_text("");
    c.run(|t| t.insert_text_at_caret("    ", None));
    c.run(|t| t.backspace(None));
    assert_eq!(c.line(0), "");
    c.set_text("");
    c.run(|t| t.insert_text_at_caret("    a", None));
    c.run(|t| t.backspace(None));
    assert_eq!(c.line(0), "    ");

    c.set_text("");
    c.run(|t| t.insert_text_at_caret("    test", None));
    c.run(|t| t.unindent_lines());
    assert_eq!(c.line(0), "test");
    assert_eq!(c.caret(0).1, 4);

    c.set_text("        test");
    c.set_caret(0, 1);
    c.add_caret(0, 9);
    c.run(|t| t.unindent_lines());
    assert_eq!(c.line(0), "    test");
    assert_eq!((c.caret(0), c.caret(1)), ((0, 0), (0, 5)));
    c.run(|t| t.remove_secondary_carets());

    c.set_text("        test");
    c.set_caret(0, 0);
    c.run(|t| t.unindent_lines());
    assert_eq!(c.line(0), "    test");
    assert_eq!(c.caret(0).1, 0);

    // Only as far as the stop.
    c.set_text("       test");
    c.run(|t| t.unindent_lines());
    assert_eq!(c.line(0), "    test");

    c.set_text("        test");
    c.run(|t| t.select_all());
    c.run(|t| t.unindent_lines());
    assert_eq!((c.origin(0), c.caret(0)), ((0, 0), (0, 8)));

    c.set_text("        test");
    c.select((0, 12), (0, 0), 0);
    c.run(|t| t.unindent_lines());
    assert_eq!((c.origin(0), c.caret(0)), ((0, 8), (0, 0)));

    c.set_text("        test\n        text");
    c.run(|t| t.select_all());
    c.run(|t| t.unindent_lines());
    assert_eq!((c.line(0), c.line(1)), ("    test", "    text"));
    assert_eq!((c.origin(0), c.caret(0)), ((0, 0), (1, 8)));

    c.set_text("    test\n    text");
    c.select((0, 0), (1, 0), 0);
    c.run(|t| t.unindent_lines());
    assert_eq!((c.line(0), c.line(1)), ("test", "    text"));
    assert_eq!((c.origin(0), c.caret(0)), ((0, 0), (1, 0)));

    c.set_text("    test\n    text");
    c.select((1, 0), (0, 0), 0);
    c.run(|t| t.unindent_lines());
    assert_eq!((c.origin(0), c.caret(0)), ((1, 0), (0, 0)));

    c.set_text("    test\n    text");
    c.select((0, 5), (1, 1), 0);
    c.run(|t| t.unindent_lines());
    assert_eq!((c.line(0), c.line(1)), ("test", "text"));
    assert_eq!((c.origin(0), c.caret(0)), ((0, 1), (1, 0)));

    c.set_text("    test");
    c.select((0, 4), (0, 5), 0);
    c.run(|t| t.unindent_lines());
    assert_eq!((c.origin(0), c.caret(0)), ((0, 0), (0, 1)));

    c.set_text("    test");
    c.select((0, 0), (0, 4), 0);
    c.run(|t| t.unindent_lines());
    assert!(!c.b.has_selection(None));
    assert_eq!(c.caret(0), (0, 0));

    c.set_text("        test");
    c.select((0, 1), (0, 2), 0);
    c.add_caret(0, 4);
    c.select((0, 12), (0, 10), 1);
    c.run(|t| t.unindent_lines());
    assert_eq!(c.line(0), "    test");
    assert_eq!(c.b.caret_count(), 2);
    assert!(!c.b.has_selection(Some(0)));
    assert_eq!(c.caret(0), (0, 0));
    assert_eq!((c.origin(1), c.caret(1)), ((0, 8), (0, 6)));
}

/// `text` typed into an empty text, then a new line as `split` and `above` say: the two
/// lines around the caret's start and where the caret ends.
fn new_line(c: &mut Ce, text: &str, split: bool, above: bool) -> (String, String, (usize, usize)) {
    c.set_text("");
    c.run(|t| t.insert_text_at_caret(text, None));
    c.run(|t| t.new_line(split, above));
    (c.line(0).into(), c.line(1).into(), c.caret(0))
}

#[test]
fn new_lines_auto_indent_after_prefixes() {
    for (spaces, i) in [(false, "\t"), (true, "    ")] {
        let mut c = indenting(spaces);
        let n = i.len();
        let s = |s: &str| s.to_string();
        assert_eq!(
            new_line(&mut c, "test:", true, false),
            (s("test:"), s(i), (1, n))
        );
        assert_eq!(
            new_line(&mut c, "test:", false, false),
            (s("test:"), s(i), (1, n))
        );
        assert_eq!(
            new_line(&mut c, "test:", false, true),
            (s(""), s("test:"), (0, 0))
        );
        assert_eq!(
            new_line(&mut c, "test:  ", true, false),
            (s("test:  "), s(i), (1, n))
        );
        // A comment may follow the prefix, a string may not.
        assert!(c.add(C, "#", "", false));
        let r = new_line(&mut c, "test: # comment", true, false);
        assert_eq!(r, (s("test: # comment"), s(i), (1, n)));
        c.run(|t| t.remove_delimiter(C, "#"));
        assert!(c.add(S, "#", "", false));
        let r = new_line(&mut c, "test: # string", true, false);
        assert_eq!(r, (s("test: # string"), s(""), (1, 0)));
        c.run(|t| t.remove_delimiter(S, "#"));
        assert!(c.add(C, "#", "", false));
        let r = new_line(&mut c, "test := 0 # comment", true, false);
        assert_eq!(r, (s("test := 0 # comment"), s(""), (1, 0)));
        c.run(|t| t.remove_delimiter(C, "#"));
        let r = new_line(&mut c, "test := 0", true, false);
        assert_eq!(r, (s("test := 0"), s(""), (1, 0)));

        // The line's indentation stays.
        let (te, st) = (format!("{i}te"), format!("{i}st"));
        let test = format!("{i}test");
        c.set_text(&test);
        c.set_caret(0, n as i64 + 2);
        c.run(|t| t.new_line(true, false));
        assert_eq!((c.line(0), c.line(1), c.caret(0)), (&*te, &*st, (1, n)));
        c.set_text(&test);
        c.set_caret(0, n as i64 + 2);
        c.run(|t| t.new_line(false, false));
        assert_eq!((c.line(0), c.line(1), c.caret(0)), (&*test, i, (1, n)));
        c.set_text(&test);
        c.set_caret(0, n as i64 + 2);
        c.run(|t| t.new_line(false, true));
        assert_eq!((c.line(0), c.line(1), c.caret(0)), (i, &*test, (0, n)));

        // And grows after a prefix.
        let (prefixed, two) = (format!("{i}test:"), i.repeat(2));
        for split in [true, false] {
            c.set_text(&prefixed);
            c.set_caret(0, n as i64 + 5);
            c.run(|t| t.new_line(split, false));
            assert_eq!(
                (c.line(0), c.line(1), c.caret(0)),
                (&*prefixed, &*two, (1, 2 * n))
            );
        }

        // Between a brace pair the close key goes on its own line.
        c.set_text("");
        c.run(|t| t.insert_text_at_caret("test{}", None));
        c.set_caret(0, 5);
        c.run(|t| t.new_line(true, false));
        assert_eq!((c.line(0), c.line(1), c.line(2)), ("test{", i, "}"));
        assert_eq!(c.caret(0), (1, n));
        let r = new_line(&mut c, "test{}", false, true);
        assert_eq!(r, (s(""), s("test{}"), (0, 0)));
        c.set_text("");
        c.run(|t| t.insert_text_at_caret("test{}", None));
        c.set_caret(0, 5);
        c.run(|t| t.new_line(false, false));
        assert_eq!((c.line(0), c.line(1), c.caret(0)), ("test{}", "", (1, 0)));

        // A prefix in a comment after other text does not count.
        assert!(c.add(C, "#", "", false));
        let r = new_line(&mut c, "test:test#:", true, false);
        assert_eq!(r, (s("test:test#:"), s(""), (1, 0)));
    }
}

#[test]
fn converting_indentation_keeps_carets_in_place() {
    let mut c = indenting(false);
    c.set_text("        test");
    c.select((0, 9), (0, 8), 0);
    c.run(|t| t.convert_indent(None, None)).unwrap();
    assert_eq!(c.line(0), "\t\ttest");
    assert!(c.b.has_selection(None));
    assert_eq!((c.origin(0).1, c.caret(0).1), (3, 2));

    for (text, l) in [
        ("        test\n", 0),
        ("\n        test\n", 1),
        ("\n        test", 1),
    ] {
        c.set_text(text);
        c.select((l, 8), (l, 9), 0);
        c.run(|t| t.convert_indent(None, None)).unwrap();
        assert_eq!(c.line(l as usize), "\t\ttest");
        assert_eq!((c.origin(0).1, c.caret(0).1), (2, 3));
    }

    c.set_text("    test\n        test\n");
    c.select((1, 8), (1, 9), 0);
    c.run(|t| t.convert_indent(Some(1), Some(1))).unwrap();
    assert_eq!((c.line(0), c.line(1)), ("    test", "\t\ttest"));
    assert_eq!((c.origin(0).1, c.caret(0).1), (2, 3));

    // Strings keep their whitespace.
    c.set_text("'''\n    test\n        test\n'''");
    c.select((1, 0), (1, 8), 0);
    c.run(|t| t.convert_indent(None, None)).unwrap();
    assert_eq!((c.line(1), c.line(2)), ("    test", "        test"));
    assert_eq!((c.origin(0).1, c.caret(0).1), (0, 8));

    let mut c = indenting(true);
    c.set_text("\t\ttest");
    c.select((0, 3), (0, 2), 0);
    c.run(|t| t.convert_indent(None, None)).unwrap();
    assert_eq!(c.line(0), "        test");
    assert_eq!((c.origin(0).1, c.caret(0).1), (9, 8));
    for (text, l) in [("\t\ttest\n", 0), ("\n\t\ttest\n", 1), ("\n\t\ttest", 1)] {
        c.set_text(text);
        c.select((l, 2), (l, 3), 0);
        c.run(|t| t.convert_indent(None, None)).unwrap();
        assert_eq!(c.line(l as usize), "        test");
        assert_eq!((c.origin(0).1, c.caret(0).1), (8, 9));
    }
    c.set_text("\ttest\n\t\ttest\n");
    c.select((1, 2), (1, 3), 0);
    c.run(|t| t.convert_indent(Some(1), Some(1))).unwrap();
    assert_eq!((c.line(0), c.line(1)), ("\ttest", "        test"));
    assert_eq!((c.origin(0).1, c.caret(0).1), (8, 9));
    // Ranges outside the text are refused.
    assert!(c.run(|t| t.convert_indent(Some(0), Some(4))).is_err());
    assert!(c.run(|t| t.convert_indent(Some(4), Some(5))).is_err());
    assert!(c.run(|t| t.convert_indent(Some(4), Some(1))).is_err());
}

// Folding.

fn folding() -> Ce {
    let mut c = Ce::new();
    c.run(|t| t.set_line_folding(true));
    c
}

/// Checks Godot's folding case: the lines that can fold, folding each, and how many lines
/// the line after `line` takes to show `1` line from it.
fn folds(c: &mut Ce, text: &str, can: &[usize], offset_from: usize, offset: usize) {
    c.set_text(text);
    let n = c.b.line_count();
    for l in 0..n {
        assert_eq!(c.b.can_fold_line(l), can.contains(&l), "{text:?} line {l}");
    }
    for l in (0..n).rev() {
        c.fold(l);
        assert_eq!(c.b.is_line_folded(l), can.contains(&l), "{text:?} line {l}");
    }
    assert_eq!(
        c.b.next_visible_line_offset_from(offset_from, 1),
        offset,
        "{text:?}"
    );
}

#[test]
fn lines_fold_by_indentation() {
    let mut c = folding();
    assert!(c.b.is_line_folding_enabled());
    c.run(|t| t.set_line_folding(false));
    assert!(!c.b.is_line_folding_enabled());
    c.run(|t| t.set_line_folding(true));

    folds(&mut c, "line1\nline2\nline3", &[], 1, 1);
    folds(&mut c, "\tline1\n\tline2\n\tline3", &[], 1, 1);
    folds(&mut c, "line1\n\tline2\nline3", &[0], 1, 2);
    folds(&mut c, "line1\n\tline2\n\n\nline3", &[0], 1, 2);
    folds(&mut c, "line1\n\tline2\n\n\n\ttest\n\nline3", &[0], 1, 5);
    folds(&mut c, "line1\n\tline2", &[0], 1, 1);

    c.set_text("line1\n\tline2\n\t\tline3\nline4");
    assert!(c.b.can_fold_line(0) && c.b.can_fold_line(1));
    assert!(!c.b.can_fold_line(2));
    c.fold(1);
    assert_eq!(c.b.folded_lines(), [1]);
    assert_eq!(c.b.next_visible_line_offset_from(2, 1), 2);
    c.fold(0);
    assert_eq!(c.b.folded_lines(), [0]);
    assert_eq!(c.b.next_visible_line_offset_from(1, 1), 3);
    // A hidden line unfolds its whole fold.
    c.unfold(1);
    assert_eq!(c.b.folded_lines(), Vec::<usize>::new());
    assert_eq!(c.b.next_visible_line_offset_from(1, 1), 1);
    c.unfold(0);
    assert!(!c.b.is_line_folded(0));

    c.run(|t| t.fold_all_lines());
    assert_eq!(c.b.folded_lines(), [0]);
    assert_eq!(c.b.next_visible_line_offset_from(1, 1), 3);
    c.run(|t| t.unfold_all_lines());
    assert_eq!(c.b.folded_lines(), Vec::<usize>::new());
    assert_eq!(c.b.next_visible_line_offset_from(1, 1), 1);
    c.run(|t| t.toggle_foldable_line(0));
    assert_eq!(c.b.folded_lines(), [0]);
    assert_eq!(c.b.next_visible_line_offset_from(1, 1), 3);
    c.unfold(1);
    assert!(!c.b.is_line_folded(0));
    assert_eq!(c.b.next_visible_line_offset_from(1, 1), 1);
}

#[test]
fn whole_line_comments_and_strings_fold_as_blocks() {
    let mut c = folding();
    assert!(c.add(C, "#", "", true));
    folds(&mut c, "#line1\n#\tline2", &[0], 1, 1);
    folds(&mut c, "test #line1\n#\tline2", &[], 1, 1);
    folds(&mut c, "#line1\ntest #\tline2", &[], 1, 1);
    assert!(c.add(S, "^", "", true));
    folds(&mut c, "^line1\n^\tline2", &[0], 1, 1);
    folds(&mut c, "test ^line1\n^\tline2", &[], 1, 1);
    folds(&mut c, "^line1\ntest ^\tline2", &[], 1, 1);

    assert!(c.add(C, "&", "&", false));
    folds(&mut c, "&line1\n\tline2&\nline3", &[0], 1, 2);
    c.set_text("&line1\nline2&\ntest");
    assert!(c.b.can_fold_line(0));
    assert!(!c.b.can_fold_line(2));
    c.fold(1);
    assert!(!c.b.is_line_folded(1));
    c.fold(0);
    assert!(c.b.is_line_folded(0));
    assert_eq!(c.b.next_visible_line_offset_from(1, 1), 2);
    folds(&mut c, "test &line1\n\tline2&", &[], 1, 1);
    folds(&mut c, "&line1\n\tline2& test", &[], 1, 1);

    assert!(c.add(S, "$", "$", false));
    folds(&mut c, "$line1\n\tline2$", &[0], 1, 1);
    folds(&mut c, "test $line1\n\tline2$", &[], 1, 1);
    folds(&mut c, "$line1\n\tline2$ test", &[], 1, 1);

    // Comments and strings below an indented block do not end it.
    for text in [
        "test\n\tline1\n#line1\n#line2\n\ttest",
        "test\n\tline1\n^line1\n^line2\n\ttest",
        "test\n\tline1\n&line1\nline2&\n\ttest",
        "test\n\tline1\n$line1\nline2$\n\ttest",
    ] {
        c.set_text(text);
        assert!(c.b.can_fold_line(0));
        assert!(!c.b.can_fold_line(1));
        c.fold(1);
        assert!(!c.b.is_line_folded(1));
        c.fold(0);
        assert!(c.b.is_line_folded(0));
        assert_eq!(c.b.next_visible_line_offset_from(1, 1), 4);
    }
    for (text, offset) in [
        ("line1\n\tline2\n#test", 2),
        ("line1\n#test\n\tline2\nline3", 3),
        ("\tline1\n\t\tline2\n#test", 2),
        ("\tline1\n#test\n\t\tline2\nline3", 3),
    ] {
        c.set_text(text);
        assert!(c.b.can_fold_line(0));
        let inner = if offset == 2 { 1 } else { 2 };
        assert!(!c.b.can_fold_line(inner));
        c.fold(inner);
        assert!(!c.b.is_line_folded(inner));
        c.fold(0);
        assert!(c.b.is_line_folded(0));
        assert_eq!(c.b.next_visible_line_offset_from(1, 1), offset, "{text:?}");
    }
}

#[test]
fn region_tags_split_comment_blocks() {
    let mut c = folding();
    assert!(c.add(C, "#", "", false));
    // A comment right above a region tag is no block.
    c.set_text("#line0\n#region a\nnothing\n#line3\n#endregion");
    assert!(!c.b.can_fold_line(0));
    assert!(!c.b.can_fold_line(3));

    c.set_text("#line0\n#line1\n#region a\n#line3\n#line4\nnothing\n#endregion");
    assert!(c.b.can_fold_line(3));
    c.fold(0);
    assert!(c.b.is_line_folded(0));
    assert_eq!(c.shown_in(0, 1), 1);
    assert_eq!(c.shown_in(2, 2), 1);

    c.set_text("#region a\nnothing\n#line2\n#line3\n#endregion\n#line5\n#line6");
    assert!(c.b.can_fold_line(5));
    c.fold(2);
    assert!(c.b.is_line_folded(2));
    assert_eq!(c.shown_in(2, 3), 1);
    assert_eq!(c.shown_in(4, 4), 1);

    // A multiline comment folds the tags inside it.
    assert!(c.add(C, "/*", "*/", false));
    c.set_text("/*\nnothing\n#region a\n*/\n#endregion");
    assert!(c.b.can_fold_line(0));
    c.fold(0);
    assert!(c.b.is_line_folded(0));
    assert_eq!(c.shown_in(0, 3), 1);
    assert_eq!(c.shown_in(4, 4), 1);
}

#[test]
fn folding_moves_hidden_carets_and_undo_unfolds() {
    let mut c = folding();
    c.set_text("test\n\tline1\n\t\tline 2\n");
    c.set_caret(1, 0);
    c.add_caret(1, 3);
    c.add_caret(2, 8);
    c.add_caret(2, 1);
    c.select((2, 0), (2, 1), 3);
    c.fold(0);
    assert!(c.b.is_line_folded(0));
    assert!(!c.b.is_line_folded(1));
    assert_eq!(c.b.caret_count(), 1);
    assert!(!c.b.has_selection(None));
    assert_eq!(c.caret(0), (0, 4));

    c.set_text("test\n\tline1");
    c.select((1, 1), (1, 2), 0);
    c.run(|t| t.duplicate_selection());
    assert_eq!(c.b.text(), "test\n\tlline1");
    assert_eq!((c.origin(0), c.caret(0)), ((1, 2), (1, 3)));
    c.fold(0);
    assert!(c.b.is_line_folded(0));
    assert!(!c.b.has_selection(None));
    assert_eq!(c.caret(0), (0, 4));
    // Undoing to a caret on a hidden line unfolds it; redoing does not fold again.
    c.run(|t| t.undo());
    assert_eq!(c.b.text(), "test\n\tline1");
    assert_eq!((c.origin(0), c.caret(0)), ((1, 1), (1, 2)));
    assert!(!c.b.is_line_folded(0));
    c.run(|t| t.redo());
    assert_eq!((c.origin(0), c.caret(0)), ((1, 2), (1, 3)));
    assert!(!c.b.is_line_folded(0));
}

#[test]
fn selecting_the_next_occurrence_unfolds_it() {
    let mut c = folding();
    c.set_text("test\n\tline1 test\n\t\tline 2\ntest2");
    c.select((0, 0), (0, 4), 0);
    c.fold(0);
    assert!(c.b.is_line_folded(0));
    c.run(|t| t.add_selection_for_next_occurrence());
    assert_eq!(c.b.caret_count(), 2);
    assert_eq!((c.origin(0), c.caret(0)), ((0, 0), (0, 4)));
    assert_eq!((c.origin(1), c.caret(1)), ((1, 7), (1, 11)));
    assert!(!c.b.is_line_folded(0));
    c.run(|t| t.remove_secondary_carets());

    c.select((0, 0), (0, 4), 0);
    c.fold(0);
    c.run(|t| t.skip_selection_for_next_occurrence());
    assert_eq!(c.b.caret_count(), 1);
    assert_eq!((c.origin(0), c.caret(0)), ((1, 7), (1, 11)));
    assert!(!c.b.is_line_folded(0));
}

#[test]
fn toggling_at_carets_toggles_each_line_once() {
    let mut c = folding();
    c.set_text("test\n\tline1\ntest2\n\tline2");
    c.set_caret(0, 1);
    c.run(|t| t.toggle_foldable_lines_at_carets());
    assert_eq!(c.b.folded_lines(), [0]);
    c.add_caret(2, 0);
    c.run(|t| t.toggle_foldable_lines_at_carets());
    assert_eq!(c.b.folded_lines(), [2]);
    assert_eq!(c.b.caret_count(), 2);
    assert_eq!((c.caret(0), c.caret(1)), ((0, 1), (2, 0)));

    c.run(|t| {
        t.unfold_all_lines();
        t.remove_secondary_carets();
    });
    c.set_caret(0, 1);
    c.add_caret(0, 4);
    c.add_caret(1, 2);
    c.run(|t| t.toggle_foldable_lines_at_carets());
    assert_eq!(c.b.folded_lines(), [0]);
    assert_eq!(c.b.caret_count(), 2);
    assert_eq!((c.caret(0), c.caret(1)), ((0, 1), (0, 4)));
}

#[test]
fn moving_carets_skips_folded_lines() {
    let mut c = folding();
    c.set_text("a\n\tb\n\tc\nd");
    c.fold(0);
    c.set_caret(0, 1);
    c.run(|t| t.move_caret_down(false));
    assert_eq!(c.caret(0).0, 3);
    c.run(|t| t.move_caret_up(false));
    assert_eq!(c.caret(0).0, 0);
    c.run(|t| t.move_caret_right(false, false));
    assert_eq!(c.caret(0), (3, 0));
    c.run(|t| t.move_caret_left(false, false));
    assert_eq!(c.caret(0), (0, 1));
}

#[test]
fn a_line_break_at_a_line_start_moves_its_fold_down() {
    let mut c = folding();
    c.set_text("x\na\n\tb\nc");
    c.fold(1);
    c.set_caret(1, 0);
    c.run(|t| t.insert_text_at_caret("\n", None));
    assert_eq!(c.b.folded_lines(), [2]);
    // Clearing shows every line again.
    c.run(|t| t.clear());
    assert!(!c.b.is_line_hidden(0));
}

#[test]
fn hidden_lines_are_read_and_written_as_a_list() {
    let mut c = folding();
    c.set_text("a\n\tb\n\tc\nd");
    c.fold(0);
    assert_eq!(c.b.hidden_lines(), [1, 2]);
    c.run(|t| t.set_hidden_lines(&[2, 9]));
    assert_eq!(c.b.hidden_lines(), [2]);
    assert!(c.b.is_line_folded(1));
    // Without folding nothing hides.
    c.run(|t| t.set_line_folding(false));
    c.run(|t| t.set_hidden_lines(&[1]));
    assert!(c.b.hidden_lines().is_empty());
}

// Code regions.

#[test]
fn region_tags_follow_the_shortest_line_comment() {
    let mut c = folding();
    c.set_text("#region region_name\nline2\n#endregion");
    c.run(|t| t.set_delimiters(C, &["#"]));
    assert!(c.b.is_line_code_region_start(0));
    assert!(!c.b.is_line_code_region_start(1) && !c.b.is_line_code_region_start(2));
    assert!(!c.b.is_line_code_region_end(0) && !c.b.is_line_code_region_end(1));
    assert!(c.b.is_line_code_region_end(2));

    c.set_text("#region region_name\nline2\n#endregion\n#open region_name\nline2\n#close");
    assert!(c.b.is_line_code_region_start(0) && c.b.is_line_code_region_end(2));
    assert!(!c.b.is_line_code_region_start(3) && !c.b.is_line_code_region_end(5));
    c.run(|t| t.set_code_region_tags("open", "close")).unwrap();
    assert!(!c.b.is_line_code_region_start(0) && !c.b.is_line_code_region_end(2));
    assert!(c.b.is_line_code_region_start(3) && c.b.is_line_code_region_end(5));
    c.run(|t| t.set_code_region_tags("region", "endregion"))
        .unwrap();
    assert!(
        c.run(|t| t.set_code_region_tags("same_tag", "same_tag"))
            .is_err()
    );
    assert_eq!(c.b.code_region_tags(), ("region", "endregion"));

    c.set_text("//region region_name\nline2\n//endregion");
    c.run(|t| t.set_delimiters(C, &["/* */", "//"]));
    assert!(c.b.is_line_code_region_start(0) && c.b.is_line_code_region_end(2));

    c.set_text("#region region_name\nline2\n#endregion\n//region region_name\nline2\n//endregion");
    c.run(|t| t.set_delimiters(C, &["//", "#"]));
    assert!(c.b.is_line_code_region_start(0) && c.b.is_line_code_region_end(2));
    assert!(!c.b.is_line_code_region_start(3) && !c.b.is_line_code_region_end(5));
    c.run(|t| t.remove_delimiter(C, "#"));
    assert!(!c.b.is_line_code_region_start(0) && !c.b.is_line_code_region_end(2));
    assert!(c.b.is_line_code_region_start(3) && c.b.is_line_code_region_end(5));
    c.run(|t| t.clear_delimiters(C));
    assert!(!c.b.is_line_code_region_start(3) && !c.b.is_line_code_region_end(5));
}

#[test]
fn creating_a_region_wraps_selected_lines_and_folds_it() {
    let mut c = folding();
    let fresh = |c: &mut Ce, text: &str| {
        c.set_text(text);
        c.run(|t| t.set_delimiters(C, &["#"]));
    };
    fresh(&mut c, "line1\nline2\nline3");
    c.select((1, 0), (1, 4), 0);
    c.run(|t| t.create_code_region());
    let made = "line1\n#region New Code Region\nline2\n#endregion\nline3";
    assert!(c.b.is_line_code_region_start(1) && c.b.is_line_code_region_end(3));
    assert_eq!(c.b.text(), made);
    assert_eq!(c.b.caret_count(), 1);
    assert_eq!(c.b.selected_text(None), "New Code Region");
    assert_eq!((c.origin(0), c.caret(0)), ((1, 8), (1, 23)));
    assert!(c.b.is_line_folded(1));

    c.run(|t| t.undo());
    assert_eq!(c.b.text(), "line1\nline2\nline3");
    assert_eq!((c.origin(0), c.caret(0)), ((1, 0), (1, 4)));
    assert!(!c.b.is_line_folded(1));
    c.run(|t| t.redo());
    assert_eq!(c.b.text(), made);
    assert_eq!((c.origin(0), c.caret(0)), ((1, 8), (1, 23)));
    assert!(!c.b.is_line_folded(1));

    // Nothing without a selection.
    fresh(&mut c, "line1\nline2\nline3");
    c.run(|t| t.create_code_region());
    assert_eq!(c.b.text(), "line1\nline2\nline3");

    fresh(&mut c, "line1\nline2\nline3");
    c.select((0, 0), (0, 4), 0);
    c.add_caret(2, 5);
    c.select((2, 0), (2, 5), 1);
    c.run(|t| t.create_code_region());
    let two = "#region New Code Region\nline1\n#endregion\nline2\n#region New Code Region\nline3\n#endregion";
    assert_eq!(c.b.text(), two);
    assert_eq!(c.b.caret_count(), 1);
    assert_eq!(c.b.selected_text(None), "New Code Region");
    assert_eq!((c.origin(0), c.caret(0)), ((0, 8), (0, 23)));

    // Carets without a selection make no region.
    fresh(&mut c, "line1\nline2\nline3");
    c.select((0, 0), (0, 4), 0);
    c.add_caret(2, 5);
    c.run(|t| t.create_code_region());
    assert_eq!(
        c.b.text(),
        "#region New Code Region\nline1\n#endregion\nline2\nline3"
    );
    assert_eq!(c.b.caret_count(), 1);
    assert_eq!(c.b.selected_text(None), "New Code Region");

    // Selections on one line make one region.
    fresh(&mut c, "test line1\ntest line2\ntest line3");
    c.select((0, 0), (1, 2), 0);
    c.add_caret(1, 4);
    c.select((1, 4), (2, 5), 1);
    c.run(|t| t.create_code_region());
    let one = "#region New Code Region\ntest line1\ntest line2\ntest line3\n#endregion";
    assert_eq!(c.b.text(), one);

    c.set_text("//region region_name\nline2\n//endregion");
    c.run(|t| t.set_delimiters(C, &["//"]));
    assert!(c.b.is_line_code_region_start(0) && c.b.is_line_code_region_end(2));

    // Without a line comment delimiter nothing happens.
    c.set_text("line1\nline2\nline3");
    c.run(|t| t.clear_delimiters(C));
    c.run(|t| t.create_code_region());
    assert_eq!(c.b.text(), "line1\nline2\nline3");
    assert!(c.add(C, "/*", "*/", false));
    c.run(|t| t.create_code_region());
    assert_eq!(c.b.text(), "line1\nline2\nline3");
}

#[test]
fn regions_fold_to_their_matching_end() {
    let mut c = folding();
    let fresh = |c: &mut Ce, text: &str| {
        c.run(|t| t.set_delimiters(C, &["#"]));
        c.set_text(text);
    };
    fresh(
        &mut c,
        "#region region_name\nline2\nline3\n#endregion\nvisible line",
    );
    assert!(c.b.can_fold_line(0));
    assert!((1..5).all(|l| !c.b.can_fold_line(l)));
    assert!(c.b.folded_lines().is_empty());
    c.fold(0);
    assert!(c.b.is_line_folded(0));
    assert_eq!(c.b.next_visible_line_offset_from(1, 1), 4);

    fresh(
        &mut c,
        "#region region_name\nline2\nline3\n#bad_end_tag\nvisible line",
    );
    assert!(!c.b.can_fold_line(0));
    fresh(
        &mut c,
        "#region without end\n#region region2\nline3\n#endregion\n#no_end",
    );
    assert!(!c.b.can_fold_line(0));
    assert!(c.b.can_fold_line(1));

    fresh(
        &mut c,
        "#region region1\n#region region2\nline3\n#endregion\n#endregion",
    );
    assert!(c.b.can_fold_line(0) && c.b.can_fold_line(1));
    c.fold(1);
    assert_eq!(c.b.next_visible_line_offset_from(2, 1), 3);
    c.fold(0);
    assert_eq!(c.b.next_visible_line_offset_from(1, 1), 4);

    // Unfolding a line inside a region unfolds the region.
    fresh(&mut c, "#region region\ninside\nline3\n#endregion\nvisible");
    c.fold(0);
    assert!(c.b.is_line_folded(0));
    assert_eq!(c.b.next_visible_line_offset_from(1, 1), 4);
    c.unfold(1);
    assert!(!c.b.is_line_folded(0));

    // Tags in a string do not count.
    c.run(|t| t.set_delimiters(S, &["\" \""]));
    fresh(
        &mut c,
        "#region region_name1\nline2\n\"\n#region region_name2\n#endregion\n\"\n#endregion\nvisible",
    );
    assert!(c.b.is_line_code_region_start(0) && c.b.is_line_code_region_end(6));
    assert!(c.b.can_fold_line(0));
    assert!((1..7).filter(|&l| l != 2).all(|l| !c.b.can_fold_line(l)));
    assert!(c.b.folded_lines().is_empty());
    c.fold(0);
    assert!(c.b.is_line_folded(0));
    assert_eq!(c.b.next_visible_line_offset_from(1, 1), 7);
}

// Auto brace completion.

#[test]
fn brace_pairs_are_symbols_with_unique_open_keys() {
    let mut c = Ce::new();
    c.run(|t| t.set_brace_pairs(&[("[", "]"), ("'", "'"), (";", "'"), ("'''", "'''")]));
    assert_eq!(c.b.brace_pairs().len(), 4);
    for (open, close) in [
        ("[", "]"),
        ("[", ""),
        ("", "]"),
        ("", ""),
        ("a", "]"),
        ("[", "a"),
    ] {
        assert!(c.run(|t| t.add_brace_pair(open, close)).is_err());
    }
    assert_eq!(c.b.brace_pairs().len(), 4);
    for (open, close) in [("[", "]"), ("'", "'"), (";", "'"), ("'''", "'''")] {
        assert_eq!(c.b.brace_close_key(open), Some(close));
    }
    assert_eq!(c.b.brace_close_key("("), None);
    let closes = |k: &str| c.b.brace_pairs().iter().any(|(_, close)| close == k);
    assert!(closes("]") && closes("'") && closes("'''") && !closes(")"));
}

#[test]
fn typing_completes_skips_and_wraps_braces() {
    let mut c = Ce::new();
    c.options(|o| o.auto_brace_completion = true);
    let pairs = [("[", "]"), ("'", "'"), (";", "'"), ("'''", "'''")];
    c.run(|t| t.set_brace_pairs(&pairs));

    c.run(|t| t.clear());
    c.type_char('[');
    assert_eq!(c.line(0), "[]");
    // The shorter key first, the longer once it is typed whole.
    c.run(|t| t.clear());
    c.type_char('\'');
    assert_eq!((c.line(0), c.caret(0).1), ("''", 1));
    c.run(|t| t.move_caret_right(false, false));
    c.type_char('\'');
    assert_eq!((c.line(0), c.caret(0).1), ("''''''", 3));
    // Backspace takes the whole pair.
    c.run(|t| t.do_backspace(false, false));
    assert_eq!(c.line(0), "");
    // A close key is typed over.
    c.type_char('[');
    assert_eq!((c.line(0), c.caret(0).1), ("[]", 1));
    c.type_char(']');
    assert_eq!((c.line(0), c.caret(0).1), ("[]", 2));

    // No string pair right after a char, in a comment, or for a quote in a string.
    c.run(|t| t.clear());
    c.type_char('A');
    c.type_char('\'');
    assert_eq!(c.line(0), "A'");
    assert!(c.add(C, "#", "", false));
    c.run(|t| t.clear());
    c.type_char('#');
    c.type_char('\'');
    assert_eq!(c.line(0), "#'");
    c.run(|t| t.clear());
    c.type_char('\'');
    c.type_char('"');
    assert_eq!(c.line(0), "'\"'");

    // An open key wraps the selection.
    c.run(|t| t.clear());
    c.run(|t| t.insert_text_at_caret("abc", None));
    c.run(|t| t.select_all());
    c.type_char('[');
    assert_eq!((c.line(0), c.caret(0).1), ("[abc]", 4));
    c.run(|t| t.clear());
    c.run(|t| t.insert_text_at_caret("abc\nabc", None));
    c.run(|t| t.select_all());
    c.type_char('[');
    assert_eq!(c.b.text(), "[abc\nabc]");
    assert_eq!(c.caret(0), (1, 3));
    c.run(|t| t.clear());
    c.run(|t| t.insert_text_at_caret("abc", None));
    c.run(|t| t.select_all());
    c.type_char('1');
    assert_eq!(c.b.text(), "1");

    c.run(|t| t.clear());
    c.run(|t| t.insert_text_at_caret("''abc", None));
    c.select((0, 2), (0, 5), 0);
    c.type_char('\'');
    assert_eq!(c.b.text(), "'''abc'");
    // Only a longer key matching does not wrap.
    c.run(|t| t.set_brace_pairs(&[("[", "]"), (";", "'"), ("'''", "'''")]));
    assert_eq!(c.b.brace_close_key("'"), None);
    c.run(|t| t.clear());
    c.run(|t| t.insert_text_at_caret("''abc", None));
    c.select((0, 2), (0, 5), 0);
    c.type_char('\'');
    assert_eq!(c.b.text(), "'''");
}

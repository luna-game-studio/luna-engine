//! Code completion on the code editing model (Godot's CodeEdit autocomplete oracles,
//! `tests/scene/test_code_edit.cpp`): filtering and ordering candidates by the text before
//! the caret, keeping the selected one, and inserting or replacing with brace merging.

use luna_text::{
    COMPLETION_KIND_CLASS, COMPLETION_KIND_FUNCTION, COMPLETION_KIND_NODE_PATH,
    COMPLETION_KIND_VARIABLE, COMPLETION_LOCATION_LOCAL, COMPLETION_LOCATION_OTHER, CodeOptions,
    Completion, CompletionOption, MultilineBuffer, MultilineEdit, ShapedMetrics, TextStyle,
};
use luna_text::{FontDb, FontId, LineCache};

const OPEN_SANS: &[u8] = include_bytes!("../../luna-ui/assets/fonts/OpenSans_SemiBold.woff2");

/// A code edit in Godot's default font with its completion state and the options added since
/// the last update (Godot's `add_code_completion_option`).
struct Ce {
    b: MultilineBuffer,
    db: FontDb,
    font: FontId,
    cache: LineCache,
    c: Completion,
    added: Vec<CompletionOption>,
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
            c: Completion::default(),
            added: Vec::new(),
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

    fn clear_and_type(&mut self, text: &str, column: i64) {
        self.run(|t| {
            t.clear();
            t.insert_text_at_caret(text, None);
            t.set_caret_column(column, 0);
        });
    }

    fn add_at(&mut self, kind: u32, display: &str, insert: &str, location: i32) {
        self.added.push(CompletionOption {
            kind,
            display: display.into(),
            insert: insert.into(),
            location,
            ..CompletionOption::default()
        });
    }

    fn add(&mut self, kind: u32, display: &str, insert: &str) {
        self.add_at(kind, display, insert, COMPLETION_LOCATION_OTHER);
    }

    fn update(&mut self) {
        let added = std::mem::take(&mut self.added);
        self.c.update(&self.b, added, false);
    }

    fn confirm(&mut self, replace: bool) -> Option<char> {
        let mut c = std::mem::take(&mut self.c);
        let r = self.run(|t| t.confirm_completion(&mut c, replace));
        self.c = c;
        r
    }

    fn selected(&self) -> i64 {
        self.c.selected_index().map_or(-1, |i| i as i64)
    }

    fn brace_completion(&mut self, on: bool) {
        let o = CodeOptions {
            auto_brace_completion: on,
            ..self.b.code_options()
        };
        self.run(|t| t.set_code_options(o)).unwrap();
    }

    fn line(&self) -> &str {
        self.b.line(0)
    }

    fn column(&self) -> usize {
        self.b.caret_column(0)
    }
}

const F: u32 = COMPLETION_KIND_FUNCTION;
const V: u32 = COMPLETION_KIND_VARIABLE;
const K: u32 = COMPLETION_KIND_CLASS;

#[test]
fn completing_inside_braces_and_strings_merges_their_close_keys() {
    let mut c = Ce::new();
    c.brace_completion(true);
    c.run(|t| {
        t.insert_text_at_caret("(te)", None);
        t.set_caret_column(3, 0);
    });
    for (on, insert, line, column) in [
        (true, "test()", "(test())", 7),
        (true, "test(", "(test())", 6),
        (false, "test()", "(test())", 7),
        (false, "test(", "(test()", 6),
    ] {
        c.brace_completion(on);
        c.add(F, insert, insert);
        c.update();
        c.confirm(false);
        assert_eq!((c.line(), c.column()), (line, column), "{insert} {on}");
        if line != "(test()" {
            c.run(|t| t.undo());
        }
    }

    // Strings.
    c.brace_completion(true);
    c.run(|t| {
        t.clear();
        t.insert_text_at_caret("\"\"", None);
        t.set_caret_column(1, 0);
    });
    for on in [true, false] {
        c.brace_completion(on);
        let n = COMPLETION_KIND_NODE_PATH;
        c.add(n, "\"test\"", "\"test\"");
        c.update();
        c.confirm(false);
        assert_eq!((c.line(), c.column()), ("\"test\"", 6));
        c.run(|t| t.undo());
        c.add(n, "\"test", "\"test");
        c.update();
        c.confirm(false);
        assert_eq!((c.line(), c.column()), ("\"\"test\"", 7));
        c.run(|t| t.undo());
    }
}

#[test]
fn the_text_for_completion_marks_the_caret() {
    let mut c = Ce::new();
    c.run(|t| t.set_text("test\ntest"));
    let (l, col) = (c.b.caret_line(0), c.b.caret_column(0));
    assert_eq!(c.b.text_with_cursor_char(l, col), "\u{ffff}test\ntest");
}

#[test]
fn completion_requests_follow_words_strings_and_prefixes() {
    let mut c = Ce::new();
    c.c.prefixes = vec!['.'];
    let wants = |c: &Ce, force: bool| c.c.should_request(&c.b, force);
    assert!(!wants(&c, false));
    assert!(wants(&c, true));
    c.run(|t| t.insert_text_at_caret(".", None));
    assert!(wants(&c, false));
    // One space after a prefix still asks.
    c.run(|t| t.insert_text_at_caret(" ", None));
    assert!(wants(&c, false));
    c.run(|t| t.insert_text_at_caret(" ", None));
    assert!(!wants(&c, false));
    // After a word char, or inside a string.
    c.clear_and_type("a", 1);
    assert!(wants(&c, false));
    c.clear_and_type("\"(\"", 2);
    assert!(wants(&c, false));

    // A confirmed option ending with a prefix reports it, to ask again.
    c.clear_and_type("t", 1);
    c.add(K, "test.", "test.");
    c.update();
    assert_eq!(c.confirm(false), Some('.'));
    assert_eq!(c.line(), "test.");
    assert!(wants(&c, false));
    assert_eq!(c.selected(), -1);
}

#[test]
fn updating_filters_by_the_word_before_the_caret_and_keeps_the_selection() {
    let mut c = Ce::new();
    assert_eq!(c.selected(), -1);
    c.update();
    assert!(!c.c.select(1));
    assert_eq!(c.selected(), -1);

    // Nothing at column 0; pending options wait for the update.
    c.add(V, "item_0.", "item_0");
    assert_eq!(c.selected(), -1);
    c.run(|t| t.insert_text_at_caret("i", None));
    c.update();
    c.add(K, "item_0.", "item_0");
    c.add(V, "item_1.", "item_1");
    c.add(V, "item_2.", "item_2");
    assert!(!c.c.select(1));
    assert_eq!(c.selected(), 0);
    assert_eq!(c.c.options.len(), 1);

    c.c.cancel();
    assert_eq!(c.selected(), -1);
    c.update();
    assert_eq!(c.selected(), 0);
    assert!(c.c.select(1));
    assert_eq!(c.selected(), 1);
    assert_eq!(c.c.options.len(), 3);
    let o = &c.c.options[0];
    assert_eq!(
        (o.kind, o.display.as_str(), o.insert.as_str()),
        (K, "item_0.", "item_0")
    );
    assert_eq!(o.source, 0);

    // Not editable: nothing.
    c.add(K, "item_0.", "item_0");
    c.update();
    c.b.editable = false;
    assert_eq!(c.confirm(false), None);
    c.b.editable = true;
    assert_eq!(c.line(), "i");
}

/// Types `text`, puts the caret at column 2, offers `option` and confirms it (replacing with
/// `replace`); returns the line and the caret's column.
fn complete(c: &mut Ce, text: &str, option: &str, replace: bool) -> (String, usize) {
    c.clear_and_type(text, 2);
    c.add(K, option, option);
    c.update();
    c.confirm(replace);
    (c.line().to_string(), c.column())
}

#[test]
fn replacing_takes_the_rest_of_the_word_or_string_and_merges_closing_keys() {
    let mut c = Ce::new();
    let s = |l: &str, col: usize| (l.to_string(), col);
    c.clear_and_type("item_1 test", 2);
    c.add(K, "item_0.", "item_0");
    c.update();
    c.confirm(true);
    assert_eq!(c.line(), "item_0 test");
    c.clear_and_type("\"item_1 test\"", 2);
    c.add(K, "item_0.", "item_0");
    c.update();
    c.confirm(true);
    assert_eq!(c.line(), "\"item_0\"");
    // Without the string's end, as a word.
    c.clear_and_type("\"item_1 test", 2);
    c.add(K, "item_0.", "item_0");
    c.update();
    c.confirm(true);
    assert_eq!(c.line(), "\"item_0\" test");
    // Inserting keeps the rest.
    c.clear_and_type("item_1 test", 2);
    c.add(K, "item_0.", "item_0");
    c.update();
    c.confirm(false);
    assert_eq!(c.line(), "item_01 test");
    c.clear_and_type("\"item_1 test\"", 2);
    c.add(K, "item_0.", "item_0");
    c.update();
    c.confirm(false);
    assert_eq!(c.line(), "\"item_0\"1 test\"");

    for braces in [false, true] {
        c.brace_completion(braces);
        let open = if braces {
            s("item_0() test", 7)
        } else {
            s("item_0( test", 7)
        };
        assert_eq!(complete(&mut c, "item_1 test", "item_0(", true), open);
        assert_eq!(
            complete(&mut c, "item_1( test", "item_0", true),
            s("item_0( test", 6)
        );
        assert_eq!(
            complete(&mut c, "item_1( test", "item_0(", true),
            s("item_0( test", 7)
        );
        assert_eq!(
            complete(&mut c, "item_1 test", "item_0()", true),
            s("item_0() test", 8)
        );
        assert_eq!(
            complete(&mut c, "item_1() test", "item_0", true),
            s("item_0() test", 6)
        );
        assert_eq!(
            complete(&mut c, "item_1() test", "item_0()", true),
            s("item_0() test", 8)
        );
    }
}

/// Offers `options` (display, insert, local) after typing `te` and confirms the first one.
fn first(options: &[(&str, &str, bool)]) -> String {
    let mut c = Ce::new();
    c.clear_and_type("te", 2);
    for &(display, insert, local) in options {
        let at = if local {
            COMPLETION_LOCATION_LOCAL
        } else {
            COMPLETION_LOCATION_OTHER
        };
        c.add_at(V, display, insert, at);
    }
    c.update();
    c.confirm(false);
    c.line().to_string()
}

#[test]
fn candidates_sort_by_fragments_start_case_location_and_offset() {
    // Fewer fragments.
    assert_eq!(
        first(&[("test", "test", false), ("tset", "tset", false)]),
        "test"
    );
    // Matching the start.
    assert_eq!(
        first(&[("test", "test", false), ("stest", "stest", false)]),
        "test"
    );
    // Fewer fragments over matching the start.
    assert_eq!(
        first(&[("tset", "tset", false), ("stest", "stest", false)]),
        "stest"
    );
    // Good case.
    assert_eq!(
        first(&[("test", "test", false), ("Test", "Test", false)]),
        "test"
    );
    // Matching the start over good case.
    let opts = [("Test", "Test", false), ("stest_bis", "test_bis", false)];
    assert_eq!(first(&opts), "Test");
    // A closer location.
    let opts = [("test", "test", false), ("test_bis", "test_bis", true)];
    assert_eq!(first(&opts), "test_bis");
    // Good case over location.
    assert_eq!(
        first(&[("test", "test", false), ("Test", "Test", true)]),
        "test"
    );
    // Closer to the start.
    let opts = [("stest", "stest", false), ("sstest", "sstest", false)];
    assert_eq!(first(&opts), "stest");
    // Location over closer to the start.
    let opts = [("stest", "stest", false), ("sstest", "sstest", true)];
    assert_eq!(first(&opts), "sstest");
}

#[test]
fn the_selection_stays_unless_options_before_it_change() {
    let mut c = Ce::new();
    c.run(|t| {
        t.insert_text_at_caret("te", None);
        t.set_caret_column(2, 0);
    });
    let offer = |c: &mut Ce, names: &[&str]| {
        for n in names {
            c.add(V, n, n);
        }
        c.update();
        c.selected()
    };
    assert_eq!(offer(&mut c, &["te1", "te3"]), 0, "initially the first");
    assert_eq!(offer(&mut c, &["te1", "te3", "te4"]), 0, "added later");
    assert!(c.c.select(2));
    let all = ["te1", "te3", "te4", "te5", "te6"];
    assert_eq!(offer(&mut c, &all), 2, "added later");
    assert_eq!(offer(&mut c, &all[..4]), 2, "removed after");
    assert_eq!(
        offer(&mut c, &["te1", "te3", "te4", "te6"]),
        2,
        "changed after"
    );
    assert_eq!(
        offer(&mut c, &["te2", "te3", "te4", "te6"]),
        0,
        "changed before"
    );
    assert!(c.c.select(2));
    assert_eq!(offer(&mut c, &["te3", "te4", "te6"]), 0, "removed before");
}

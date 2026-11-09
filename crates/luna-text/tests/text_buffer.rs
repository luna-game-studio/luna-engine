//! The single-line editing model: Godot's LineEdit text operations, selection rules, snapshot
//! undo and IME composition.

use luna_text::TextBuffer;

fn buffer(text: &str) -> TextBuffer {
    let mut b = TextBuffer::new();
    b.set_text(text);
    b
}

#[test]
fn set_text_puts_the_caret_at_the_start_and_deselects() {
    let mut b = buffer("hello");
    b.set_caret(3);
    b.select(1, 4);
    b.set_text("world");
    assert_eq!(b.text(), "world");
    assert_eq!(b.caret(), 0);
    assert_eq!(b.selection(), None);
}

#[test]
fn set_text_keeps_the_text_it_replaced_as_the_only_undo_step() {
    let mut b = buffer("abc");
    b.set_text("hello");
    assert!(b.has_undo());
    assert!(b.undo());
    assert_eq!(b.text(), "abc");
    assert!(!b.has_undo());
    assert!(b.redo());
    assert_eq!(b.text(), "hello");
}

#[test]
fn inserting_past_max_length_keeps_what_fits_and_returns_the_rest() {
    let mut b = TextBuffer::new();
    b.max_length = 3;
    assert_eq!(b.insert_at_caret("abcde"), Some("de".to_string()));
    assert_eq!(b.text(), "abc");
    assert_eq!(b.caret(), 3);
    assert_eq!(b.insert_at_caret("x"), Some("x".to_string()));
    assert_eq!(b.insert_at_caret(""), None);
}

#[test]
fn select_clamps_its_ends_and_ignores_empty_ranges() {
    let mut b = buffer("hello");
    b.select(2, -1);
    assert_eq!(b.selection(), Some(2..5));
    assert_eq!(b.selected_text(), "llo");
    b.select(3, 3);
    assert_eq!(b.selection(), Some(2..5), "an empty range changes nothing");
    b.select(-4, 99);
    assert_eq!(b.selection(), Some(0..5));
    b.select(0, 0);
    assert_eq!(b.selection(), None);
    b.selecting = false;
    b.select(1, 2);
    assert_eq!(b.selection(), None);
}

#[test]
fn select_all_of_nothing_only_moves_the_caret_home() {
    let mut b = TextBuffer::new();
    b.select_all();
    assert_eq!(b.selection(), None);
    let mut b = buffer("ab");
    b.select_all();
    assert_eq!(b.selection(), Some(0..2));
}

#[test]
fn moving_without_shift_collapses_a_selection_to_its_side() {
    let mut b = buffer("hello world");
    b.select(2, 7);
    b.move_left(false, false);
    assert_eq!((b.caret(), b.selection()), (2, None));
    b.select(2, 7);
    b.move_right(false, false);
    assert_eq!((b.caret(), b.selection()), (7, None));
}

#[test]
fn shift_moves_extend_the_selection_from_where_the_caret_was() {
    let mut b = buffer("hello");
    b.set_caret(2);
    b.move_right(true, false);
    b.move_right(true, false);
    assert_eq!(b.selection(), Some(2..4));
    b.move_left(true, false);
    b.move_left(true, false);
    b.move_left(true, false);
    assert_eq!(b.selection(), Some(1..2));
    b.move_end(true);
    assert_eq!(b.selection(), Some(2..5));
    b.move_start(false);
    assert_eq!((b.caret(), b.selection()), (0, None));
}

#[test]
fn the_caret_steps_over_whole_graphemes_unless_mid_grapheme() {
    let mut b = buffer("ae\u{301}b");
    b.set_caret(1);
    b.move_right(false, false);
    assert_eq!(b.caret(), 3);
    b.move_left(false, false);
    assert_eq!(b.caret(), 1);
    b.mid_grapheme = true;
    b.move_right(false, false);
    assert_eq!(b.caret(), 2);
}

#[test]
fn word_moves_stop_at_word_starts_and_ends() {
    let mut b = buffer("one two three");
    b.move_end(false);
    b.move_left(false, true);
    assert_eq!(b.caret(), 8);
    b.move_left(false, true);
    assert_eq!(b.caret(), 4);
    b.move_right(false, true);
    assert_eq!(b.caret(), 7);
    b.move_right(false, true);
    assert_eq!(b.caret(), 13);
    b.move_start(false);
    b.move_left(false, true);
    assert_eq!(b.caret(), 0);
}

#[test]
fn backspace_deletes_one_char_or_the_selection() {
    let mut b = buffer("ae\u{301}");
    b.move_end(false);
    assert!(b.backspace(false, false));
    assert_eq!((b.text(), b.caret()), ("ae", 2));
    b.set_text("ae\u{301}");
    b.move_end(false);
    b.backspace_composite = true;
    assert!(b.backspace(false, false));
    assert_eq!((b.text(), b.caret()), ("a", 1));
    b.set_text("hello");
    b.set_caret(3);
    b.select(1, 3);
    assert!(b.backspace(false, false));
    assert_eq!((b.text(), b.caret(), b.selection()), ("hlo", 1, None));
    b.set_caret(0);
    assert!(!b.backspace(false, false), "nothing before the caret");
}

#[test]
fn word_and_line_deletes_reach_the_word_or_line_edge() {
    let mut b = buffer("one two three");
    b.set_caret(9);
    assert!(b.backspace(true, false));
    assert_eq!((b.text(), b.caret()), ("one two hree", 8));
    assert!(b.delete(true, false));
    assert_eq!((b.text(), b.caret()), ("one two ", 8));
    b.set_caret(4);
    assert!(b.backspace(false, true));
    assert_eq!((b.text(), b.caret()), ("two ", 0));
    b.set_caret(2);
    assert!(b.delete(false, true));
    assert_eq!(b.text(), "tw");
}

#[test]
fn delete_removes_the_next_grapheme() {
    let mut b = buffer("e\u{301}x");
    assert!(b.delete(false, false));
    assert_eq!((b.text(), b.caret()), ("x", 0));
    b.move_end(false);
    assert!(!b.delete(false, false));
}

#[test]
fn delete_text_moves_the_caret_back_by_what_was_before_it() {
    let mut b = buffer("abcdef");
    b.set_caret(4);
    b.delete_text(1, 3).unwrap();
    assert_eq!((b.text(), b.caret()), ("adef", 2));
    b.delete_text(1, 4).unwrap();
    assert_eq!((b.text(), b.caret()), ("a", 1));
    assert!(b.delete_text(1, 0).is_err());
    assert!(b.delete_text(0, 9).is_err());
}

#[test]
fn each_committed_edit_is_one_undo_step_and_a_new_edit_drops_the_redo() {
    let mut b = TextBuffer::new();
    assert!(!b.has_undo());
    for c in ["a", "b", "c"] {
        b.insert_at_caret(c);
        b.commit();
    }
    assert!(b.undo());
    assert_eq!((b.text(), b.caret()), ("ab", 2));
    assert!(b.undo());
    assert_eq!(b.text(), "a");
    assert!(b.has_redo());
    b.insert_at_caret("x");
    b.commit();
    assert_eq!(b.text(), "ax");
    assert!(!b.has_redo());
    assert!(b.undo());
    assert_eq!(b.text(), "a");
    assert!(b.undo());
    assert_eq!(b.text(), "");
    assert!(!b.undo());
}

#[test]
fn a_composition_shows_at_the_caret_until_it_is_applied_or_cancelled() {
    let mut b = buffer("ab");
    b.set_caret(1);
    b.set_ime("xy", [1, 1]);
    assert_eq!(b.display(), "axyb");
    assert_eq!(b.text(), "ab");
    assert_eq!(b.ime(), ("xy", [1, 1]));
    b.cancel_ime();
    assert_eq!(b.display(), "ab");
    b.set_ime("xy", [2, 0]);
    assert_eq!(b.apply_ime(), None);
    assert_eq!((b.text(), b.caret(), b.ime().0), ("axyb", 3, ""));
}

#[test]
fn starting_a_composition_replaces_the_selection() {
    let mut b = buffer("hello");
    b.set_caret(4);
    b.select(1, 4);
    b.set_ime("x", [1, 0]);
    assert_eq!(
        (b.text(), b.caret(), b.display().as_str()),
        ("ho", 1, "hxo")
    );
}

#[test]
fn surrounding_deletes_count_bytes_around_the_caret() {
    let mut b = buffer("aé€b");
    b.set_caret(2);
    b.delete_surrounding(2, 3);
    assert_eq!((b.text(), b.caret()), ("ab", 1));
}

#[test]
fn the_word_at_a_column_holds_it() {
    let b = buffer("one two");
    assert_eq!(b.word_at(5), Some(4..7));
    assert_eq!(b.word_at(3), Some(0..3));
}

#[test]
fn shrinking_max_length_cuts_the_text() {
    let mut b = buffer("abcdef");
    assert_eq!(b.set_max_length(4), Some("ef".to_string()));
    assert_eq!(b.text(), "abcd");
}

/// A small deterministic generator for the randomized checks.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

const PIECES: &[&str] = &[
    "a",
    "bc",
    " ",
    "e\u{301}",
    "😀",
    "ش",
    "中文",
    "-",
    "x y",
    "\u{200d}",
    "\u{1f1fa}\u{1f1f8}",
];

#[test]
fn random_edits_keep_the_buffer_consistent_and_undo_then_redo_is_identity() {
    for seed in 1..200u64 {
        let mut r = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut b = TextBuffer::new();
        b.max_length = [0, 0, 5, 12][r.below(4) as usize];
        for _ in 0..60 {
            let piece = PIECES[r.below(PIECES.len() as u64) as usize];
            let shift = r.below(2) == 0;
            let word = r.below(3) == 0;
            match r.below(14) {
                0 | 1 => {
                    b.insert_at_caret(piece);
                }
                2 => {
                    b.backspace(word, r.below(5) == 0);
                }
                3 => {
                    b.delete(word, r.below(5) == 0);
                }
                4 => b.move_left(shift, word),
                5 => b.move_right(shift, word),
                6 => b.move_start(shift),
                7 => b.move_end(shift),
                8 => b.select(r.below(9) as i64 - 2, r.below(9) as i64 - 2),
                9 => {
                    b.undo();
                }
                10 => {
                    b.redo();
                }
                11 => b.set_ime(piece, [r.below(3) as u32, r.below(3) as u32]),
                12 => {
                    b.apply_ime();
                }
                _ => b.set_caret(r.below(20) as u32),
            }
            if r.below(2) == 0 {
                b.commit();
            }
            let len = b.text().chars().count() as u32;
            assert!(b.caret() <= len, "seed {seed}: caret past the end");
            if let Some(s) = b.selection() {
                assert!(s.start < s.end && s.end <= len, "seed {seed}: {s:?}");
            }
            if b.max_length > 0 {
                assert!(len <= b.max_length, "seed {seed}: longer than max_length");
            }
            let (ime, [at, sel]) = b.ime();
            let ime_len = ime.chars().count() as u32;
            assert!(
                at <= ime_len && at + sel <= ime_len,
                "seed {seed}: ime selection"
            );
            let caret = b.text().char_indices().nth(b.caret() as usize);
            let split = caret.map_or(b.text().len(), |(i, _)| i);
            let shown = format!("{}{ime}{}", &b.text()[..split], &b.text()[split..]);
            assert_eq!(b.display(), shown, "seed {seed}");
        }
        // Undo then redo leaves the committed text it started from.
        b.commit();
        let before = b.text().to_string();
        if b.undo() {
            assert!(b.redo(), "seed {seed}");
            assert_eq!(b.text(), before, "seed {seed}");
        }
    }
}

#[test]
fn grapheme_moves_land_on_grapheme_boundaries() {
    for seed in 1..100u64 {
        let mut r = Rng(seed.wrapping_mul(0x2545_f491_4f6c_dd1d));
        let text: String = (0..8)
            .map(|_| PIECES[r.below(PIECES.len() as u64) as usize])
            .collect();
        let mut b = buffer(&text);
        let mut breaks = luna_text::character_breaks(&text);
        breaks.push(0);
        for _ in 0..20 {
            if r.below(2) == 0 {
                b.move_left(false, false);
            } else {
                b.move_right(false, false);
            }
            assert!(
                breaks.contains(&b.caret()),
                "seed {seed}: {text:?} at {}",
                b.caret()
            );
        }
    }
}

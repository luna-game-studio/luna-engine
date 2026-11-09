//! Random edit sequences on the multi-line model: no panic, carets always inside the text, the
//! events match the text, and undoing everything brings the first text back.

use luna_text::{ColumnMetrics, MultilineBuffer, MultilineEdit, SEARCH_BACKWARDS, TextEvent};

/// xorshift64*: a fixed sequence per seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn pos(&mut self, b: &MultilineBuffer) -> (i64, i64) {
        // Sometimes out of range, to exercise clamping.
        let l = self.below(b.line_count() + 2) as i64 - 1;
        let c = self.below(b.line_len(l.max(0) as usize) + 3) as i64 - 1;
        (l, c)
    }

    fn valid(&mut self, b: &MultilineBuffer) -> (usize, usize) {
        let l = self.below(b.line_count());
        (l, self.below(b.line_len(l) + 1))
    }

    fn text(&mut self) -> String {
        const PIECES: [&str; 8] = ["a", "bc", " ", "\n", "e\u{301}", "\t", "word.", "\r\n"];
        (0..self.below(4)).map(|_| PIECES[self.below(8)]).collect()
    }
}

/// One random edit.
fn step(r: &mut Rng, e: &mut MultilineEdit) {
    let op = r.below(22);
    if std::env::var("FUZZ_TRACE").is_ok() {
        eprintln!("op {op} on {:?} carets {:?}", e.text(), e.carets());
    }
    match op {
        0 => {
            let t = r.text();
            e.insert_text_at_caret(&t, None)
        }
        1 => {
            let (l, c) = r.valid(e);
            let t = r.text();
            let (a, b) = (r.below(2) == 0, r.below(2) == 0);
            e.insert_text(&t, l, c, a, b).unwrap();
        }
        2 => {
            let (a, b) = (r.valid(e), r.valid(e));
            e.remove_text(a.min(b), a.max(b)).unwrap();
        }
        3 => {
            let l = r.below(e.line_count());
            let t = r.text();
            e.set_line(l, &t);
        }
        4 => {
            let (a, b) = (r.below(e.line_count()), r.below(e.line_count()));
            e.swap_lines(a, b).unwrap();
        }
        5 => {
            let l = r.below(e.line_count());
            let t = r.text();
            e.insert_line_at(l, &t).unwrap();
        }
        6 => {
            let l = r.below(e.line_count());
            let down = r.below(2) == 0;
            e.remove_line_at(l, down).unwrap();
        }
        7 => e.backspace(None),
        8 => e.delete_selection(None),
        9 => {
            let (o, c) = (r.pos(e), r.pos(e));
            let i = r.below(e.caret_count());
            e.select(o, c, i);
        }
        10 => {
            let (l, c) = r.pos(e);
            e.add_caret(l, c);
        }
        11 => {
            let i = r.below(e.caret_count());
            e.remove_caret(i);
        }
        12 => {
            let below = r.below(2) == 0;
            e.add_caret_at_carets(below);
        }
        13 => e.select_word_under_caret(None),
        14 => e.add_selection_for_next_occurrence(),
        15 => e.skip_selection_for_next_occurrence(),
        16 => e.select_all(),
        17 => {
            let (l, c) = r.pos(e);
            let i = r.below(e.caret_count());
            e.set_caret_line(l, r.below(2) as i64 - 1, i);
            e.set_caret_column(c, i);
        }
        18 => {
            let (a, b) = (r.valid(e), r.valid(e));
            let inclusive = r.below(2) == 0;
            e.collapse_carets(a, b, inclusive);
        }
        19 => e.merge_overlapping_carets(),
        20 => {
            let t = r.text();
            e.begin_complex_operation();
            e.insert_text_at_caret(&t, None);
            e.backspace(None);
            e.end_complex_operation();
        }
        _ => {
            let t = r.text();
            let (l, c) = r.valid(e);
            let _ = e.search(&t, SEARCH_BACKWARDS, l, c);
            e.set_text(&t);
        }
    }
}

fn check(b: &MultilineBuffer) {
    assert!(b.line_count() >= 1);
    let joined: Vec<&str> = (0..b.line_count()).map(|l| b.line(l)).collect();
    assert_eq!(b.text(), joined.join("\n"));
    for (l, line) in joined.iter().enumerate() {
        assert!(
            !line.contains('\n') && !line.contains('\r'),
            "line {l}: {line:?}"
        );
        assert_eq!(b.line_len(l), line.chars().count());
    }
    for c in b.carets() {
        assert!(c.line < b.line_count(), "{c:?}");
        assert!(c.column <= b.line_len(c.line), "{c:?}");
        if c.selected {
            assert!(c.origin_line < b.line_count(), "{c:?}");
            assert!(c.origin_column <= b.line_len(c.origin_line), "{c:?}");
            assert_ne!(
                (c.line, c.column),
                (c.origin_line, c.origin_column),
                "{c:?}"
            );
        }
    }
}

#[test]
fn random_edits_keep_the_buffer_consistent_and_undo_everything() {
    for seed in 1..=1000u64 {
        let mut r = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let mut b = MultilineBuffer::new();
        let mut m = ColumnMetrics;
        let first = r.text();
        b.edit(&mut m).set_text(&first);
        b.edit(&mut m).clear_undo_history();
        b.take_events();
        let mut texts = vec![b.text()];
        for _ in 0..60 {
            let before = b.text();
            step(&mut r, &mut b.edit(&mut m));
            check(&b);
            let changed = b.take_events();
            let reported = changed.iter().any(|e| {
                matches!(
                    e,
                    TextEvent::TextChanged | TextEvent::TextSet | TextEvent::LinesEdited(..)
                )
            });
            if b.text() != before {
                assert!(reported, "seed {seed}: the text changed without an event");
            }
            texts.push(b.text());
        }
        let last = b.text();
        for _ in 0..10_000 {
            if !b.has_undo() {
                break;
            }
            b.edit(&mut m).undo();
            check(&b);
        }
        assert_eq!(b.text(), texts[0], "seed {seed}: undoing everything");
        while b.has_redo() {
            b.edit(&mut m).redo();
            check(&b);
        }
        assert_eq!(b.text(), last, "seed {seed}: redoing everything");
    }
}

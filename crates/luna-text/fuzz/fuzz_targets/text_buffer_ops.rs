//! Random edits, caret moves, selections and undo / redo on a `TextBuffer`: the caret and
//! selection stay inside the text, grapheme moves land on grapheme boundaries, `max_length`
//! holds, and undo then redo of committed text is identity.

#![no_main]

use libfuzzer_sys::fuzz_target;
use luna_text::{TextBuffer, character_breaks};

const PIECES: &[&str] = &[
    "a", "bc", " ", "\t", "e\u{301}", "😀", "ش", "中文", "-", "x y", "\u{200d}",
    "\u{1f1fa}\u{1f1f8}", "\n", "ก็", "\u{10ffff}",
];

fuzz_target!(|data: &[u8]| {
    let mut b = TextBuffer::new();
    let mut it = data.iter().copied();
    b.max_length = it.next().unwrap_or(0) as u32 % 16;
    while let (Some(op), Some(arg)) = (it.next(), it.next()) {
        let piece = PIECES[arg as usize % PIECES.len()];
        let (shift, word) = (arg & 0x40 != 0, arg & 0x80 != 0);
        let mut grapheme_move = false;
        match op % 16 {
            0 | 1 => {
                b.insert_at_caret(piece);
            }
            2 => {
                b.backspace(word, arg & 0x20 != 0);
            }
            3 => {
                b.delete(word, arg & 0x20 != 0);
            }
            4 => {
                b.move_left(shift, false);
                grapheme_move = !shift;
            }
            5 => {
                b.move_right(shift, false);
                grapheme_move = !shift;
            }
            6 => b.move_left(shift, true),
            7 => b.move_right(shift, true),
            8 => b.move_start(shift),
            9 => b.move_end(shift),
            10 => b.select(arg as i64 % 11 - 3, (arg >> 4) as i64 - 3),
            11 => {
                b.undo();
            }
            12 => {
                b.redo();
            }
            13 => {
                b.set_text(piece);
            }
            14 => {
                let _ = b.delete_text(arg as u32 % 5, (arg >> 3) as u32 % 9);
            }
            _ => b.set_caret(arg as u32 % 24),
        }
        if op & 0x80 != 0 {
            b.commit();
        }
        let len = b.text().chars().count() as u32;
        assert!(b.caret() <= len);
        if let Some(s) = b.selection() {
            assert!(s.start < s.end && s.end <= len);
        }
        if b.max_length > 0 {
            assert!(len <= b.max_length);
        }
        if grapheme_move {
            let breaks = character_breaks(b.text());
            assert!(b.caret() == 0 || breaks.contains(&b.caret()));
        }
    }
    b.commit();
    let before = b.text().to_string();
    if b.undo() {
        assert!(b.redo());
        assert_eq!(b.text(), before);
    }
});

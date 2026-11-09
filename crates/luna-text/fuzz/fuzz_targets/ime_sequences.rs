//! Random IME compositions (preedits with selections, commits, cancels, surrounding deletes)
//! interleaved with typing and caret moves: the shown text is always the text with the
//! composition at the caret, the composition's selection stays inside it, and applying it
//! inserts it at the caret.

#![no_main]

use libfuzzer_sys::fuzz_target;
use luna_text::TextBuffer;

const PIECES: &[&str] = &["", "a", "かな", "漢字", "e\u{301}", "😀x", "ㅎㅏㄴ", " ", "ش"];

fuzz_target!(|data: &[u8]| {
    let mut b = TextBuffer::new();
    let mut it = data.iter().copied();
    while let (Some(op), Some(arg)) = (it.next(), it.next()) {
        let piece = PIECES[arg as usize % PIECES.len()];
        match op % 8 {
            0 | 1 => b.set_ime(piece, [(arg >> 4) as u32 % 4, arg as u32 % 3]),
            2 => {
                let (text, caret) = (b.text().to_string(), b.caret());
                let ime = b.ime().0.to_string();
                b.apply_ime();
                let at = text.char_indices().nth(caret as usize).map_or(text.len(), |(i, _)| i);
                assert_eq!(b.text(), format!("{}{ime}{}", &text[..at], &text[at..]));
                assert_eq!(b.ime().0, "");
            }
            3 => b.cancel_ime(),
            4 => b.delete_surrounding(arg as usize % 7, (arg >> 3) as usize % 7),
            5 => {
                b.insert_at_caret(piece);
            }
            6 => b.move_left(arg & 1 != 0, arg & 2 != 0),
            _ => b.move_right(arg & 1 != 0, arg & 2 != 0),
        }
        let (ime, [at, sel]) = b.ime();
        let n = ime.chars().count() as u32;
        assert!(at <= n && at + sel <= n);
        let text = b.text();
        assert!(b.caret() <= text.chars().count() as u32);
        let split = text.char_indices().nth(b.caret() as usize).map_or(text.len(), |(i, _)| i);
        assert_eq!(b.display(), format!("{}{ime}{}", &text[..split], &text[split..]));
    }
});

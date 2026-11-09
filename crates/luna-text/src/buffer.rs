//! `TextBuffer`: the editing model of a single-line text field, as Godot's LineEdit keeps it:
//! the text, a caret, a selection, snapshot undo and an IME composition shown at the caret.
//! Columns count chars (Godot's UTF-32 columns); graphemes and words come from ICU4X.

use std::ops::Range;

use crate::unicode::{character_breaks, word_breaks};

/// The text and caret an undo step restores.
#[derive(Clone, Debug, PartialEq)]
struct Snapshot {
    text: String,
    caret: u32,
}

/// Text being edited, with its caret, selection, undo history and composition.
#[derive(Clone, Debug)]
pub struct TextBuffer {
    text: String,
    caret: u32,
    /// `begin < end`.
    selection: Option<Range<u32>>,
    /// Where a selection grown from the caret started (Godot's `start_column`).
    anchor: u32,
    undo: Vec<Snapshot>,
    /// The snapshot shown after undoing; `None` at the newest.
    pos: Option<usize>,
    ime: String,
    /// The composition's caret (chars into it) and selected length.
    ime_selection: [u32; 2],
    /// Most chars the text holds; 0 for no limit.
    pub max_length: u32,
    /// The caret and deletes step by chars instead of graphemes.
    pub mid_grapheme: bool,
    /// Backspace deletes the whole grapheme before the caret instead of one char.
    pub backspace_composite: bool,
    /// Selections can be made.
    pub selecting: bool,
}

impl Default for TextBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl TextBuffer {
    /// Empty text with one undo snapshot.
    pub fn new() -> Self {
        let mut b = TextBuffer {
            text: String::new(),
            caret: 0,
            selection: None,
            anchor: 0,
            undo: Vec::new(),
            pos: None,
            ime: String::new(),
            ime_selection: [0; 2],
            max_length: 0,
            mid_grapheme: false,
            backspace_composite: false,
            selecting: true,
        };
        b.snapshot();
        b
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The text's length in chars.
    pub fn len(&self) -> u32 {
        self.text.chars().count() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn caret(&self) -> u32 {
        self.caret
    }

    /// Moves the caret to `column`, at most the end.
    pub fn set_caret(&mut self, column: u32) {
        self.caret = column.min(self.len());
    }

    pub fn selection(&self) -> Option<Range<u32>> {
        self.selection.clone()
    }

    /// Where a selection grown from the caret started.
    pub fn anchor(&self) -> u32 {
        self.anchor
    }

    /// Sets the selection and its anchor as they are, clamped to the text; an empty range
    /// deselects. For restoring state kept elsewhere.
    pub fn restore_selection(&mut self, selection: Option<Range<u32>>, anchor: u32) {
        let len = self.len();
        self.selection = selection
            .map(|s| s.start.min(len)..s.end.min(len))
            .filter(|s| s.start < s.end);
        self.anchor = anchor.min(len);
    }

    fn byte(&self, column: u32) -> usize {
        self.text
            .char_indices()
            .nth(column as usize)
            .map_or(self.text.len(), |(b, _)| b)
    }

    fn slice(&self, r: Range<u32>) -> &str {
        &self.text[self.byte(r.start)..self.byte(r.end)]
    }

    pub fn selected_text(&self) -> &str {
        self.selection.clone().map_or("", |s| self.slice(s))
    }

    /// Clears the text, the selection and the undo history (keeping the old text as its only
    /// snapshot, as Godot's `clear_internal`), caret at the start.
    fn clear_internal(&mut self) {
        self.deselect();
        self.undo.clear();
        self.pos = None;
        self.snapshot();
        self.caret = 0;
        self.text.clear();
    }

    /// Replaces the text (Godot's `set_text`): the caret goes to the start, nothing is selected,
    /// and the old text is the one undo step. Returns what did not fit `max_length`.
    pub fn set_text(&mut self, text: &str) -> Option<String> {
        self.clear_internal();
        let rejected = self.insert_at_caret(text);
        if !self.text.is_empty() {
            self.snapshot();
        }
        self.caret = 0;
        rejected
    }

    /// Replaces the text keeping the selection (clamped), as Godot's `set_text_with_selection`;
    /// the caret goes to the end of the new text.
    pub fn set_text_with_selection(&mut self, text: &str) -> Option<String> {
        let (selection, anchor) = (self.selection.clone(), self.anchor);
        self.clear_internal();
        let rejected = self.insert_at_caret(text);
        if !self.text.is_empty() {
            self.snapshot();
        }
        self.restore_selection(selection, anchor);
        rejected
    }

    /// Sets `max_length` and cuts the text to it (setting it again, as Godot does); returns
    /// what was cut.
    pub fn set_max_length(&mut self, max: u32) -> Option<String> {
        self.max_length = max;
        let text = self.text.clone();
        self.set_text(&text)
    }

    /// Inserts `s` at the caret and moves the caret after it; what does not fit `max_length`
    /// is left out and returned (Godot's `insert_text_at_caret`).
    pub fn insert_at_caret(&mut self, s: &str) -> Option<String> {
        let mut s = s;
        let mut rejected = None;
        if self.max_length > 0 {
            let available = self.max_length.saturating_sub(self.len()) as usize;
            if s.chars().count() > available {
                let cut = s.char_indices().nth(available).map_or(s.len(), |(b, _)| b);
                rejected = Some(s[cut..].to_string());
                s = &s[..cut];
            }
        }
        let at = self.byte(self.caret);
        self.text.insert_str(at, s);
        self.caret += s.chars().count() as u32;
        rejected
    }

    /// Deletes columns `from..to`; the caret moves back by the part of it that was before the
    /// caret (Godot's `delete_text`).
    pub fn delete_text(&mut self, from: u32, to: u32) -> Result<(), String> {
        let len = self.len();
        if from > to || to > len {
            return Err(format!(
                "columns {from}..{to} are inverted or past the text's {len} chars"
            ));
        }
        let (a, b) = (self.byte(from), self.byte(to));
        self.text.replace_range(a..b, "");
        self.caret -= self.caret.saturating_sub(from).min(to - from);
        Ok(())
    }

    /// Deletes the selection, if any, and deselects; returns whether text was deleted.
    pub fn delete_selection(&mut self) -> bool {
        let deleted = match self.selection.clone() {
            Some(s) => self.delete_text(s.start, s.end).is_ok(),
            None => false,
        };
        self.deselect();
        deleted
    }

    pub fn deselect(&mut self) {
        self.selection = None;
        self.anchor = 0;
    }

    /// Godot's `select(from, to)`: (0, 0) deselects; `from` is clamped to the text, a negative
    /// or too large `to` is the end, an empty range changes nothing.
    pub fn select(&mut self, from: i64, to: i64) {
        if !self.selecting {
            return;
        }
        if from == 0 && to == 0 {
            self.deselect();
            return;
        }
        let len = self.len() as i64;
        let from = from.clamp(0, len);
        let to = if to < 0 || to > len { len } else { to };
        if from < to {
            self.selection = Some(from as u32..to as u32);
        }
    }

    /// Selects everything; with no text only moves the caret to the start.
    pub fn select_all(&mut self) {
        if !self.selecting {
            return;
        }
        if self.text.is_empty() {
            self.caret = 0;
            return;
        }
        self.selection = Some(0..self.len());
    }

    /// The selection from the anchor to the caret (Godot's `selection_fill_at_caret`).
    pub fn fill_selection_to_caret(&mut self) {
        if !self.selecting {
            return;
        }
        let (a, b) = (self.caret.min(self.anchor), self.caret.max(self.anchor));
        self.selection = (a < b).then_some(a..b);
    }

    /// Starts a selection at the caret unless one exists (with `shift`), else deselects.
    fn shift_pre(&mut self, shift: bool) {
        if self.selection.is_none() && shift {
            self.anchor = self.caret;
        }
        if !shift {
            self.deselect();
        }
    }

    fn shift_post(&mut self, shift: bool) {
        if shift {
            self.fill_selection_to_caret();
        }
    }

    /// Sets the anchor where a selection grown from the caret starts.
    pub fn set_anchor(&mut self, column: u32) {
        self.anchor = column.min(self.len());
    }

    /// The grapheme boundary after `column` (the end at the end).
    pub fn next_grapheme(&self, column: u32) -> u32 {
        character_breaks(&self.text)
            .into_iter()
            .find(|&e| e > column)
            .unwrap_or(column)
            .min(self.len())
    }

    /// The grapheme boundary before `column` (0 at the start).
    pub fn prev_grapheme(&self, column: u32) -> u32 {
        character_breaks(&self.text)
            .into_iter()
            .rev()
            .find(|&e| e < column)
            .unwrap_or(0)
    }

    /// The start of the last word before `column`, else 0.
    fn word_start_before(&self, column: u32) -> u32 {
        let words = word_breaks(&self.text);
        match words.first() {
            Some(w) if column > w.start => (words.iter().rev())
                .find(|w| w.start < column)
                .map_or(0, |w| w.start),
            _ => 0,
        }
    }

    /// The end of the first word after `column`, else the end.
    fn word_end_after(&self, column: u32) -> u32 {
        let words = word_breaks(&self.text);
        match words.last() {
            Some(w) if column < w.end => (words.iter())
                .find(|w| w.end > column)
                .map_or(self.len(), |w| w.end),
            _ => self.len(),
        }
    }

    /// The first word holding `column` (its ends included).
    pub fn word_at(&self, column: u32) -> Option<Range<u32>> {
        word_breaks(&self.text)
            .into_iter()
            .find(|w| w.start <= column && w.end >= column)
    }

    /// Godot's `_move_caret_left`: a selection collapses to its start unless `shift` extends
    /// it; else the caret moves a grapheme (a char when mid-grapheme) or to the previous word's
    /// start.
    pub fn move_left(&mut self, shift: bool, word: bool) {
        if let Some(s) = self.selection.clone().filter(|_| !shift) {
            self.caret = s.start;
            self.deselect();
            return;
        }
        self.shift_pre(shift);
        self.caret = if word {
            self.word_start_before(self.caret)
        } else if self.mid_grapheme {
            self.caret.saturating_sub(1)
        } else {
            self.prev_grapheme(self.caret)
        };
        self.shift_post(shift);
    }

    /// Godot's `_move_caret_right`, the mirror of [`Self::move_left`] to word ends.
    pub fn move_right(&mut self, shift: bool, word: bool) {
        if let Some(s) = self.selection.clone().filter(|_| !shift) {
            self.caret = s.end;
            self.deselect();
            return;
        }
        self.shift_pre(shift);
        self.caret = if word {
            self.word_end_after(self.caret)
        } else if self.mid_grapheme {
            (self.caret + 1).min(self.len())
        } else {
            self.next_grapheme(self.caret)
        };
        self.shift_post(shift);
    }

    pub fn move_start(&mut self, shift: bool) {
        self.shift_pre(shift);
        self.caret = 0;
        self.shift_post(shift);
    }

    pub fn move_end(&mut self, shift: bool) {
        self.shift_pre(shift);
        self.caret = self.len();
        self.shift_post(shift);
    }

    /// Godot's `_backspace`: deletes the selection, else everything before the caret
    /// (`all_to_left`), back to the previous word's start (`word`), or one char (a grapheme
    /// with `backspace_composite`). Returns whether the text changed.
    pub fn backspace(&mut self, word: bool, all_to_left: bool) -> bool {
        if self.selection.is_some() {
            return self.delete_selection();
        }
        if self.caret == 0 {
            return false;
        }
        let from = if all_to_left {
            0
        } else if word {
            self.word_start_before(self.caret)
        } else if !self.mid_grapheme && self.backspace_composite {
            self.prev_grapheme(self.caret)
        } else {
            self.caret - 1
        };
        self.delete_text(from, self.caret).is_ok()
    }

    /// Godot's `_delete`: deletes the selection, else everything after the caret
    /// (`all_to_right`), to the next word's end (`word`), or the next grapheme (a char when
    /// mid-grapheme). Returns whether the text changed.
    pub fn delete(&mut self, word: bool, all_to_right: bool) -> bool {
        if self.selection.is_some() {
            return self.delete_selection();
        }
        let len = self.len();
        if self.caret == len {
            return false;
        }
        let to = if all_to_right {
            len
        } else if word {
            self.word_end_after(self.caret)
        } else if self.mid_grapheme {
            self.caret + 1
        } else {
            self.next_grapheme(self.caret)
        };
        self.delete_text(self.caret, to).is_ok()
    }

    /// Deletes `before` bytes before and `after` bytes after the caret (an IME's surrounding
    /// delete), cut to whole chars within the text.
    pub fn delete_surrounding(&mut self, before: usize, after: usize) {
        let at = self.byte(self.caret);
        let floor = |mut b: usize| {
            while !self.text.is_char_boundary(b) {
                b -= 1;
            }
            b
        };
        let start = floor(at.saturating_sub(before));
        let end = floor((at + after).min(self.text.len()));
        let column = |b: usize| self.text[..b].chars().count() as u32;
        let (from, to) = (column(start), column(end));
        let _ = self.delete_text(from, to);
    }

    fn snapshot(&mut self) {
        self.undo.push(Snapshot {
            text: self.text.clone(),
            caret: self.caret,
        });
    }

    /// Records the text as an undo step and drops the steps that could be redone (Godot's
    /// `_clear_redo`, run after each change).
    pub fn commit(&mut self) {
        if let Some(p) = self.pos.take() {
            self.undo.truncate(p + 1);
        }
        self.snapshot();
    }

    /// Forgets the undo history; the current text is its only snapshot.
    pub fn clear_undo(&mut self) {
        self.undo.clear();
        self.pos = None;
        self.snapshot();
    }

    pub fn has_undo(&self) -> bool {
        match self.pos {
            None => self.undo.len() > 1,
            Some(p) => p != 0,
        }
    }

    pub fn has_redo(&self) -> bool {
        self.pos.is_some_and(|p| p + 1 != self.undo.len())
    }

    fn restore(&mut self, p: usize) {
        self.pos = Some(p);
        self.deselect();
        let s = self.undo[p].clone();
        self.text = s.text;
        self.set_caret(s.caret);
    }

    /// Goes back one undo step; returns whether there was one.
    pub fn undo(&mut self) -> bool {
        if !self.has_undo() {
            return false;
        }
        let p = self.pos.unwrap_or(self.undo.len() - 1);
        self.restore(p - 1);
        true
    }

    /// Goes forward one undone step; returns whether there was one.
    pub fn redo(&mut self) -> bool {
        if !self.has_redo() {
            return false;
        }
        self.restore(self.pos.unwrap() + 1);
        true
    }

    /// The composition and, in chars into it, its caret and selected length.
    pub fn ime(&self) -> (&str, [u32; 2]) {
        (&self.ime, self.ime_selection)
    }

    /// Shows `text` composed at the caret, `selection` its caret and selected length (cut to
    /// it); a non-empty composition replaces the selection.
    pub fn set_ime(&mut self, text: &str, selection: [u32; 2]) {
        let len = text.chars().count() as u32;
        let at = selection[0].min(len);
        self.ime = text.to_string();
        self.ime_selection = [at, selection[1].min(len - at)];
        if !self.ime.is_empty() {
            self.delete_selection();
        }
    }

    /// Drops the composition.
    pub fn cancel_ime(&mut self) {
        self.ime.clear();
        self.ime_selection = [0; 2];
    }

    /// Inserts the composition at the caret and ends it; returns what did not fit.
    pub fn apply_ime(&mut self) -> Option<String> {
        let ime = std::mem::take(&mut self.ime);
        self.ime_selection = [0; 2];
        if ime.is_empty() {
            return None;
        }
        self.insert_at_caret(&ime)
    }

    /// The text with the composition at the caret: what a field shows.
    pub fn display(&self) -> String {
        let at = self.byte(self.caret);
        [&self.text[..at], &self.ime, &self.text[at..]].concat()
    }
}

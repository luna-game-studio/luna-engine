//! The keyboard editing and caret moving actions of a multi-line editor (Godot's TextEdit
//! `gui_input` actions), and its clipboard operations.

use super::*;

/// What a copy puts on the clipboard, and the whole lines it copied (empty unless one caret
/// copied whole lines), which a paste of the same text puts above the caret's line.
type Copied = (String, String);

impl MultilineBuffer {
    /// What copying caret `caret`'s selection (every caret's with `None`) takes (Godot's
    /// `_copy_internal`): the selected text, else with `empty_selection_clipboard` the carets'
    /// whole lines, each once; `None` copies nothing.
    pub fn copy(&self, caret: Option<usize>, empty_selection_clipboard: bool) -> Option<Copied> {
        if caret.is_some_and(|c| c >= self.carets.len()) {
            return None;
        }
        if self.has_selection(caret) {
            return Some((self.selected_text(caret), String::new()));
        }
        if !empty_selection_clipboard {
            return None;
        }
        let ranges = match caret {
            // When there are several carets on a line, it is copied once.
            None => self.line_ranges_from_carets(false, true),
            Some(c) => vec![[self.carets[c].line as i64; 2]],
        };
        let mut text = String::new();
        for [from, to] in ranges {
            for l in from..=to {
                text.push_str(self.line(l as usize));
                text.push('\n');
            }
        }
        let line = if self.carets.len() == 1 {
            text.clone()
        } else {
            String::new()
        };
        Some((text, line))
    }
}

impl MultilineEdit<'_> {
    /// Sets how the selection is being made (Godot's `set_selection_mode`).
    pub fn set_selection_mode(&mut self, mode: SelectionMode) {
        self.b.selection_mode = mode;
    }

    pub(super) fn each_caret(&self, caret: Option<usize>, i: usize) -> bool {
        match caret {
            None => !self.b.ignored.contains(&i),
            Some(c) => c == i,
        }
    }

    /// A new line at each caret (Godot's `_new_line`): splitting the line at the caret, else
    /// an empty line below the caret's line (above it with `above`) the caret moves to.
    pub fn new_line(&mut self, split: bool, above: bool) {
        if !self.b.editable {
            return;
        }
        if self.b.code.is_some() {
            return self.code_new_line(split, above);
        }
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        let mut i = 0;
        while i < self.b.carets.len() {
            if self.b.ignored.contains(&i) {
                i += 1;
                continue;
            }
            if split {
                self.insert_text_at_caret("\n", Some(i));
            } else {
                let line = self.b.carets[i].line;
                let column = if above { 0 } else { self.b.line_len(line) };
                let _ = self.insert_text("\n", line, column, above, above);
                self.deselect(Some(i));
                let to = if above { line } else { line + 1 };
                self.set_caret_line(to as i64, -1, i);
                self.set_caret_column(0, i);
            }
            i += 1;
        }
        self.end_multicaret_edit();
        self.end_complex_operation();
    }

    /// Backspace at every caret (Godot's `_do_backspace`): a plain backspace with a selection
    /// or at a line start, else to the start of the word left of the caret (`word`) or of the
    /// line (`all_to_left`). Consecutive backspaces undo as one step.
    pub fn do_backspace(&mut self, word: bool, all_to_left: bool) {
        if !self.b.editable {
            return;
        }
        self.start_action(EditAction::Backspace);
        self.begin_multicaret_edit();
        let mut sorted = self.b.sorted_carets(false);
        sorted.reverse();
        for i in sorted {
            if self.b.ignored.contains(&i) {
                continue;
            }
            let (line, column) = (self.b.carets[i].line, self.b.carets[i].column);
            let selected = self.b.carets[i].selected;
            if (line, column) == (0, 0) && !selected {
                continue;
            }
            if selected || (!all_to_left && !word) || column == 0 {
                self.backspace(Some(i));
                continue;
            }
            let to = if all_to_left {
                0
            } else {
                // "<word><space><caret>" skips the space.
                let mut c = column;
                if self
                    .b
                    .line(line)
                    .chars()
                    .nth(column - 1)
                    .is_some_and(is_whitespace)
                {
                    c -= 1;
                }
                let words = self.b.word_breaks(line);
                match words.first() {
                    Some(first) if c > first.start => (words.iter().rev().map(|w| w.start))
                        .find(|&s| s < c)
                        .unwrap_or(c),
                    _ => 0,
                }
            };
            self.remove_internal((line, to), (line, column));
            self.collapse_carets((line, to), (line, column), false);
            self.set_caret_column(to as i64, i);
            self.offset_carets_after((line, column), (line, to), true, true);
        }
        self.end_multicaret_edit();
        self.end_action();
    }

    /// Delete at every caret (Godot's `_delete`): the selection, else the char after the caret
    /// (joining the next line at a line end), to the end of the word right of it (`word`) or
    /// to the line's end (`all_to_right`). Consecutive deletes undo as one step.
    pub fn do_delete(&mut self, word: bool, all_to_right: bool) {
        if !self.b.editable {
            return;
        }
        self.start_action(EditAction::Delete);
        self.begin_multicaret_edit();
        for i in self.b.sorted_carets(false) {
            if self.b.ignored.contains(&i) {
                continue;
            }
            if self.b.carets[i].selected {
                self.delete_selection(Some(i));
                continue;
            }
            let (line, column) = (self.b.carets[i].line, self.b.carets[i].column);
            let len = self.b.line_len(line);
            if line == self.b.lines.len() - 1 && column == len {
                continue;
            }
            let next = if all_to_right {
                if column == len {
                    continue;
                }
                (line, len)
            } else if word && column + 1 < len {
                let words = self.b.word_breaks(line);
                let end = match words.last() {
                    Some(last) if column < last.end => (words.iter().map(|w| w.end))
                        .find(|&e| e > column)
                        .unwrap_or(column),
                    _ => len,
                };
                (line, end)
            } else if column < len {
                let c = if self.b.mid_grapheme {
                    column + 1
                } else {
                    self.b.next_composite_character_column(line, column)
                };
                (line, c)
            } else {
                (line + 1, 0)
            };
            self.remove_internal((line, column), next);
            self.collapse_carets((line, column), next, false);
            self.offset_carets_after(next, (line, column), true, true);
        }
        self.end_multicaret_edit();
        self.end_action();
    }

    /// Types `c` at caret `caret` (every caret with `None`), replacing its selection, and with
    /// `overtype` the char after it (Godot's `_handle_unicode_input_internal`). Consecutive
    /// typing undoes as one step. Nothing while not editable.
    pub fn handle_unicode_input(&mut self, c: char, caret: Option<usize>, overtype: bool) {
        if caret.is_some_and(|c| c >= self.b.carets.len()) || !self.b.editable {
            return;
        }
        if self.b.code.is_some() {
            return self.code_unicode_input(c, caret, overtype);
        }
        self.start_action(EditAction::Typing);
        self.begin_multicaret_edit();
        let mut i = 0;
        while i < self.b.carets.len() {
            if !self.each_caret(caret, i) {
                i += 1;
                continue;
            }
            let (line, column) = (self.b.carets[i].line, self.b.carets[i].column);
            if overtype && !self.b.carets[i].selected && column < self.b.line_len(line) {
                self.remove_internal((line, column), (line, column + 1));
            }
            self.insert_text_at_caret(c.encode_utf8(&mut [0; 4]), Some(i));
            i += 1;
        }
        self.end_multicaret_edit();
        self.end_action();
    }

    /// Moves every caret a char left (Godot's `_move_caret_left`), or to the previous word
    /// start with `by_word`, to the previous line's end from a line start; extends the
    /// selections with `select`, else a caret with a selection goes to its start.
    pub fn move_caret_left(&mut self, select: bool, by_word: bool) {
        self.push_current_op();
        for i in 0..self.b.carets.len() {
            if select {
                self.pre_shift_selection(i);
            } else if self.b.carets[i].selected && !by_word {
                let from = self.b.selection_from(i);
                self.set_caret_line(from.0 as i64, -1, i);
                self.set_caret_column(from.1 as i64, i);
                self.deselect(Some(i));
                continue;
            } else {
                self.deselect(Some(i));
            }
            let (line, column) = (self.b.carets[i].line, self.b.carets[i].column);
            if column == 0 {
                if line == 0 {
                    continue;
                }
                let to = line - self.b.next_visible_line_offset_from(line - 1, -1);
                self.set_caret_line(to as i64, -1, i);
                self.set_caret_column(self.b.line_len(to) as i64, i);
            } else if by_word {
                let words = self.b.word_breaks(line);
                let to = match words.first() {
                    Some(first) if column > first.start => (words.iter().rev().map(|w| w.start))
                        .find(|&s| s < column)
                        .unwrap_or(column),
                    _ => 0,
                };
                self.set_caret_column(to as i64, i);
            } else if self.b.mid_grapheme {
                self.set_caret_column(column as i64 - 1, i);
            } else {
                let to = self.b.previous_composite_character_column(line, column);
                self.set_caret_column(to as i64, i);
            }
        }
        self.merge_overlapping_carets();
    }

    /// Moves every caret a char right (Godot's `_move_caret_right`), or to the next word end
    /// with `by_word`, to the next line's start from a line end; extends the selections with
    /// `select`, else a caret with a selection goes to its end.
    pub fn move_caret_right(&mut self, select: bool, by_word: bool) {
        self.push_current_op();
        for i in 0..self.b.carets.len() {
            if select {
                self.pre_shift_selection(i);
            } else if self.b.carets[i].selected && !by_word {
                let to = self.b.selection_to(i);
                self.set_caret_line(to.0 as i64, -1, i);
                self.set_caret_column(to.1 as i64, i);
                self.deselect(Some(i));
                continue;
            } else {
                self.deselect(Some(i));
            }
            let (line, column) = (self.b.carets[i].line, self.b.carets[i].column);
            let len = self.b.line_len(line);
            if column == len {
                if line + 1 >= self.b.lines.len() || line == self.b.last_unhidden_line() {
                    continue;
                }
                let to = line + self.b.next_visible_line_offset_from(line + 1, 1);
                self.set_caret_line(to as i64, -1, i);
                self.set_caret_column(0, i);
            } else if by_word {
                let words = self.b.word_breaks(line);
                let to = match words.last() {
                    Some(last) if column < last.end => (words.iter().map(|w| w.end))
                        .find(|&e| e > column)
                        .unwrap_or(column),
                    _ => len,
                };
                self.set_caret_column(to as i64, i);
            } else if self.b.mid_grapheme {
                self.set_caret_column(column as i64 + 1, i);
            } else {
                let to = self.b.next_composite_character_column(line, column);
                self.set_caret_column(to as i64, i);
            }
        }
        self.merge_overlapping_carets();
    }

    /// Moves every caret a wrap row up keeping its x (Godot's `_move_caret_up`); on the first
    /// row of the text to its start.
    pub fn move_caret_up(&mut self, select: bool) {
        self.push_current_op();
        for i in 0..self.b.carets.len() {
            if select {
                self.pre_shift_selection(i);
            } else {
                self.deselect(Some(i));
            }
            let wrap = self.caret_wrap_index(i);
            let line = self.b.carets[i].line;
            if wrap > 0 {
                self.set_caret_line(line as i64, wrap as i64 - 1, i);
            } else if line == 0 {
                self.set_caret_column(0, i);
            } else {
                let to = line - self.b.next_visible_line_offset_from(line - 1, -1);
                let last_row = self.line_wrap_count(to);
                self.set_caret_line(to as i64, last_row as i64, i);
            }
        }
        self.merge_overlapping_carets();
    }

    /// Moves every caret a wrap row down keeping its x (Godot's `_move_caret_down`); on the
    /// last row of the text to its end.
    pub fn move_caret_down(&mut self, select: bool) {
        self.push_current_op();
        for i in 0..self.b.carets.len() {
            if select {
                self.pre_shift_selection(i);
            } else {
                self.deselect(Some(i));
            }
            let wrap = self.caret_wrap_index(i);
            let line = self.b.carets[i].line;
            if wrap < self.line_wrap_count(line) {
                self.set_caret_line(line as i64, wrap as i64 + 1, i);
            } else if line == self.b.last_unhidden_line() {
                self.set_caret_column(self.b.line_len(line) as i64, i);
            } else {
                let next = (line + 1).min(self.b.lines.len() - 1);
                let to = line + self.b.next_visible_line_offset_from(next, 1);
                self.set_caret_line(to as i64, 0, i);
            }
        }
        self.merge_overlapping_carets();
    }

    /// Moves every caret to its wrap row's start, then between the line's first non-space
    /// char and its start (Godot's `_move_caret_to_line_start`).
    pub fn move_caret_to_line_start(&mut self, select: bool) {
        self.push_current_op();
        for i in 0..self.b.carets.len() {
            if select {
                self.pre_shift_selection(i);
            } else {
                self.deselect(Some(i));
            }
            let (line, column) = (self.b.carets[i].line, self.b.carets[i].column);
            let rows = self.line_wrapped_text(line);
            let wrap = self.caret_wrap_index(i);
            let row_start: usize = rows[..wrap].iter().map(|r| r.chars().count()).sum();
            if column == row_start || wrap == 0 {
                let indent = self.b.first_non_whitespace_column(line);
                let to = if column == indent { 0 } else { indent };
                self.set_caret_column(to as i64, i);
            } else {
                self.set_caret_column(row_start as i64, i);
            }
        }
        self.merge_overlapping_carets();
    }

    /// Moves every caret to its wrap row's end (before the next row's first char), then to
    /// the line's end (Godot's `_move_caret_to_line_end`).
    pub fn move_caret_to_line_end(&mut self, select: bool) {
        self.push_current_op();
        for i in 0..self.b.carets.len() {
            if select {
                self.pre_shift_selection(i);
            } else {
                self.deselect(Some(i));
            }
            let (line, column) = (self.b.carets[i].line, self.b.carets[i].column);
            let rows = self.line_wrapped_text(line);
            let wrap = self.caret_wrap_index(i);
            let row_end = rows[..=wrap]
                .iter()
                .map(|r| r.chars().count())
                .sum::<usize>() as i64
                - 1;
            if wrap + 1 == rows.len() || column as i64 == row_end {
                self.set_caret_column(self.b.line_len(line) as i64, i);
            } else {
                self.set_caret_column(row_end, i);
            }
        }
        self.merge_overlapping_carets();
    }

    /// One caret at the text's start (Godot's `_move_caret_document_start`).
    pub fn move_caret_document_start(&mut self, select: bool) {
        self.remove_secondary_carets();
        if select {
            self.pre_shift_selection(0);
        } else {
            self.deselect(None);
        }
        self.set_caret_line(0, -1, 0);
        self.set_caret_column(0, 0);
    }

    /// One caret at the text's end (Godot's `_move_caret_document_end`).
    pub fn move_caret_document_end(&mut self, select: bool) {
        self.remove_secondary_carets();
        if select {
            self.pre_shift_selection(0);
        } else {
            self.deselect(None);
        }
        let last = self.b.lines.len() - 1;
        self.set_caret_line(last as i64, -1, 0);
        self.set_caret_column(self.b.line_len(last) as i64, 0);
    }

    /// Removes the secondary carets, else the selection (Godot's
    /// `_clear_carets_and_selection`); returns whether it did either.
    pub fn clear_carets_and_selection(&mut self) -> bool {
        self.push_current_op();
        if self.b.carets.len() > 1 {
            self.remove_secondary_carets();
            return true;
        }
        if self.b.has_selection(None) {
            self.deselect(None);
            return true;
        }
        false
    }

    /// Copies as [`MultilineBuffer::copy`], then removes the selection, else (with
    /// `empty_selection_clipboard`) the carets' whole lines (Godot's `_cut_internal`). The text
    /// stays while not editable.
    pub fn cut(&mut self, caret: Option<usize>, empty_selection_clipboard: bool) -> Option<Copied> {
        if caret.is_some_and(|c| c >= self.b.carets.len()) {
            return None;
        }
        let copied = self.b.copy(caret, empty_selection_clipboard);
        if !self.b.editable {
            return copied;
        }
        if self.b.has_selection(caret) {
            self.delete_selection(caret);
            return copied;
        }
        if !empty_selection_clipboard {
            return copied;
        }
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        let ranges = match caret {
            None => self.b.line_ranges_from_carets(false, true),
            Some(c) => vec![[self.b.carets[c].line as i64; 2]],
        };
        let mut offset = 0;
        for [from, to] in ranges {
            // The carets on the last line stay.
            let _ = self.remove_line_at((to + offset) as usize, true);
            if from != to {
                let (a, b) = ((from + offset) as usize, (to + offset) as usize);
                let _ = self.remove_text((a, 0), (b, 0));
            }
            offset += from - to - 1;
        }
        self.end_multicaret_edit();
        self.end_complex_operation();
        copied
    }

    /// Pastes `clipboard` (Godot's `_paste_internal`): whole lines above the caret's line when
    /// it is what one caret last copied as `copied_lines`, one line per caret when it has a
    /// line for each, else at each caret (`caret` alone with `Some`), replacing selections.
    pub fn paste(&mut self, clipboard: &str, copied_lines: &str, caret: Option<usize>) {
        if caret.is_some_and(|c| c >= self.b.carets.len()) || !self.b.editable {
            return;
        }
        if clipboard.is_empty() {
            return;
        }
        // The OS may have added `\r`s.
        let n = self.b.carets.len();
        if n == 1
            && !self.b.carets[0].selected
            && !copied_lines.is_empty()
            && copied_lines == clipboard.replace('\r', "")
        {
            let line = self.b.carets[0].line;
            let _ = self.insert_text(clipboard, line, 0, true, false);
            return;
        }
        let lines: Vec<&str> = clipboard.split('\n').collect();
        let per_caret = caret.is_none() && n > 1 && lines.len() == n;
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        for (k, i) in self.b.sorted_carets(false).into_iter().enumerate() {
            if caret.is_some_and(|c| c != i) {
                continue;
            }
            if self.b.carets[i].selected {
                self.delete_selection(Some(i));
            }
            let text = if per_caret { lines[k] } else { clipboard };
            self.insert_text_at_caret(text, Some(i));
        }
        self.end_multicaret_edit();
        self.end_complex_operation();
    }
}

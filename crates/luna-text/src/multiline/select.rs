//! Pointer selection modes of a multi-line editor (Godot's TextEdit `SelectionMode`): the last
//! caret's selection follows the pointer by chars, whole words or whole lines.

use super::*;

impl MultilineEdit<'_> {
    /// Godot's `set_selection_mode`: how the pointer selects from now on.
    pub fn set_selection_mode(&mut self, mode: SelectionMode) {
        self.b.selection_mode = mode;
    }

    /// Godot's `_update_selection_mode_pointer` with the pointer at (`line`, `column`): the
    /// first call (`initial`) starts the selection there, later ones select from it. Returns
    /// whether the last caret has a selection.
    pub fn update_selection_mode_pointer(
        &mut self,
        line: usize,
        column: usize,
        initial: bool,
    ) -> bool {
        let i = self.b.carets.len() - 1;
        if initial && !self.b.carets[i].selected {
            self.set_selection_origin_line(line as i64, -1, i);
            self.set_selection_origin_column(column as i64, i);
            let c = &mut self.b.carets[i];
            (c.word_begin_column, c.word_end_column) = (column, column);
        } else {
            let c = self.b.carets[i].clone();
            let right =
                line > c.origin_line || (line == c.origin_line && column >= c.word_begin_column);
            let origin_col = if right {
                c.word_begin_column
            } else {
                c.word_end_column
            };
            let o = (c.origin_line as i64, origin_col as i64);
            self.select(o, (line as i64, column as i64), i);
        }
        let selected = self.b.carets[i].selected;
        self.merge_overlapping_carets();
        selected
    }

    /// Godot's `_update_selection_mode_word`: whole words from the word first clicked.
    pub fn update_selection_mode_word(&mut self, line: usize, column: usize, initial: bool) {
        let i = self.b.carets.len() - 1;
        let pos = column.min(self.b.line_len(line));
        let (mut beg, mut end) = (pos, pos);
        for w in self.b.word_breaks(line) {
            let hit = if initial {
                w.start <= pos && w.end >= pos
            } else {
                w.start < pos && w.end > pos
            };
            if hit {
                (beg, end) = (w.start, w.end);
                break;
            }
        }
        let l = line as i64;
        if initial && !self.b.carets[i].selected {
            self.select((l, beg as i64), (l, end as i64), i);
            let c = &mut self.b.carets[i];
            (c.word_begin_column, c.word_end_column) = (beg, end);
        } else {
            let c = self.b.carets[i].clone();
            let right =
                line > c.origin_line || (line == c.origin_line && column >= c.word_begin_column);
            let (origin_col, caret_col) = if right {
                (c.word_begin_column, end)
            } else {
                (c.word_end_column, beg)
            };
            // Only grows once the pointer left the word it started on.
            if column != c.word_begin_column
                || line != c.origin_line
                || c.word_begin_column == c.word_end_column
            {
                let o = (c.origin_line as i64, origin_col as i64);
                self.select(o, (l, caret_col as i64), i);
            }
        }
        self.merge_overlapping_carets();
    }

    /// Godot's `_update_selection_mode_line`: whole lines from the line first clicked, ending
    /// at the start of the line after the pointer's (or the end of the last line).
    pub fn update_selection_mode_line(&mut self, line: usize, initial: bool) {
        let i = self.b.carets.len() - 1;
        let origin_line = if initial && !self.b.carets[i].selected {
            line
        } else {
            self.b.carets[i].origin_line
        };
        let below = line >= origin_line;
        let origin_col = if below {
            0
        } else {
            self.b.line_len(origin_line)
        };
        let caret_line = if below { line + 1 } else { line };
        let n = self.b.lines.len();
        let caret_col = if caret_line < n {
            0
        } else {
            self.b.line_len(n - 1)
        };
        let o = (origin_line as i64, origin_col as i64);
        self.select(o, (caret_line as i64, caret_col as i64), i);
        if initial {
            let len = self.b.line_len(origin_line);
            let c = &mut self.b.carets[i];
            (c.word_begin_column, c.word_end_column) = (0, len);
        }
        self.merge_overlapping_carets();
    }

    /// Godot's `drop_data`: `text` dropped at (`line`, `column`) (`None`: inserted at the
    /// carets). With `own` (the caret whose selection was dragged from this text) a drop onto
    /// that selection does nothing and a move (not `copy`) deletes every selection first. The
    /// inserted text ends selected by the main caret, all one undo step. Returns whether text
    /// went in.
    pub fn drop_text(
        &mut self,
        text: &str,
        at: Option<(usize, usize)>,
        own: Option<usize>,
        copy: bool,
    ) -> bool {
        let Some((mut line, mut column)) = at else {
            self.insert_text_at_caret(text, None);
            return true;
        };
        if !self.b.editable {
            return false;
        }
        let under = self.b.selection_at_line_column(line, column, !copy, true);
        if own.is_some() && under.is_some() && under == own {
            return false;
        }
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        if own.is_some() && !copy {
            // A temporary caret follows the drop point while the selections go.
            if let Some(tmp) = self.add_caret(line as i64, column as i64) {
                self.delete_selection(None);
                (line, column) = (self.b.carets[tmp].line, self.b.carets[tmp].column);
            } else {
                self.delete_selection(None);
            }
        }
        self.remove_secondary_carets();
        self.deselect(None);
        self.set_caret_line(line as i64, -1, 0);
        self.set_caret_column(column as i64, 0);
        self.insert_text_at_caret(text, Some(0));
        let end = (self.b.carets[0].line as i64, self.b.carets[0].column as i64);
        self.select((line as i64, column as i64), end, 0);
        self.end_multicaret_edit();
        self.end_complex_operation();
        true
    }
}

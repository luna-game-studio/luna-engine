//! `MultilineBuffer`: the editing model of a multi-line text editor, as Godot's TextEdit keeps
//! it: lines, carets with selections, edit primitives, an operation-log undo with complex
//! operations and versions, and search.
//!
//! Columns count chars (Godot's UTF-32 columns). The buffer reports what Godot signals as
//! [`TextEvent`]s, taken with [`MultilineBuffer::take_events`]. Edits run through a
//! [`MultilineEdit`], which also holds the [`LineMetrics`] that turn columns into the visual x
//! carets keep when they change lines.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::ops::{Deref, Range};

use crate::fonts::FontDb;
use crate::shape::{Paragraph, ShapedText, TextStyle};
use crate::unicode::{character_breaks, is_whitespace};

mod code;
mod completion;
mod input;
mod select;

pub use code::{CodeOptions, Delimiter, DelimiterKind, NEW_CODE_REGION};
pub use completion::*;

/// [`MultilineBuffer::search`] flags (Godot's `SearchFlags`).
pub const SEARCH_MATCH_CASE: u32 = 1;
pub const SEARCH_WHOLE_WORDS: u32 = 2;
pub const SEARCH_BACKWARDS: u32 = 4;

/// What a change reports, in the order it happened (Godot's TextEdit signals).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TextEvent {
    /// Lines `from` to `to` were edited (`to` < `from` after a removal); immediate.
    LinesEdited(usize, usize),
    /// `set_text` or `clear` finished; immediate.
    TextSet,
    /// The text changed; deferred, at most once until taken.
    TextChanged,
    /// A caret moved, or carets were added or removed; deferred, at most once until taken.
    CaretChanged,
    /// A line break typed at the start of line `l` moved what the editor keeps for the line
    /// (gutters, background, hidden) to the new line `l + 1`; immediate, after its
    /// `LinesEdited`.
    LineMovedDown(usize),
    /// `clear` dropped what the editor kept for every line; immediate.
    LinesCleared,
}

/// What the user is doing; consecutive edits of one kind undo as one step (Godot's
/// `EditAction`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum EditAction {
    #[default]
    None,
    Typing,
    Backspace,
    Delete,
}

/// How a selection is being made (Godot's `SelectionMode`): with Shift and the keys, by
/// dragging the pointer, by whole words (double click) or whole lines (triple click).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum SelectionMode {
    #[default]
    None,
    Shift,
    Pointer,
    Word,
    Line,
}

/// A caret and its selection: from the origin to the caret while `selected`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Caret {
    pub line: usize,
    pub column: usize,
    pub origin_line: usize,
    pub origin_column: usize,
    pub selected: bool,
    /// The visual x the caret keeps when it moves to another line.
    pub last_fit_x: f32,
    pub origin_last_fit_x: f32,
    /// The word (or line) a word or line selection started on, kept while it grows.
    pub word_begin_column: usize,
    pub word_end_column: usize,
}

/// Turns columns of a line into caret x positions and back, and breaks lines into wrap rows.
pub trait LineMetrics {
    /// The x of the caret before char `column` of `line`, from the start of the wrap row
    /// holding it (the last row also holds the line's end).
    fn caret_x(&mut self, line: &str, column: usize) -> f32;
    /// The column of wrap row `row` of `line` whose caret is nearest `x` (from the row's start).
    fn column_at(&mut self, line: &str, row: usize, x: f32) -> usize;
    /// The char ranges of the rows `line` wraps into: the whole line while it does not wrap.
    fn rows(&mut self, line: &str) -> Vec<Range<usize>> {
        std::iter::once(0..line.chars().count()).collect()
    }
}

/// Every char one unit wide: x is the column; lines never wrap.
#[derive(Copy, Clone, Debug, Default)]
pub struct ColumnMetrics;

impl LineMetrics for ColumnMetrics {
    fn caret_x(&mut self, _: &str, column: usize) -> f32 {
        column as f32
    }

    fn column_at(&mut self, line: &str, _: usize, x: f32) -> usize {
        (x.max(0.0).round() as usize).min(line.chars().count())
    }
}

/// How [`ShapedMetrics`] wraps lines (Godot's TextEdit `wrap_at_column` and break flags).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wrap {
    /// Rows are at most this wide.
    pub width: f32,
    pub flags: crate::BreakFlags,
    /// Rows after the first are indented like the line (`indent_wrapped_lines`).
    pub indent: bool,
}

/// A line shaped whole and broken into rows, each tab aligned again.
struct ShapedLine {
    whole: ShapedText,
    rows: Vec<(Range<usize>, ShapedText)>,
    /// Rows up to this one are not indented.
    first_indent_row: usize,
    indent: f32,
}

type CacheKey = (crate::FontId, u32, usize, Option<(u32, u16, bool)>);

/// Shaped lines of one font, size and wrap, kept by text so unchanged lines are not shaped
/// again.
#[derive(Default)]
pub struct LineCache {
    key: Option<CacheKey>,
    lines: HashMap<String, ShapedLine>,
}

/// Lines shaped with a font, tabs on stops `tab_size` spaces apart (Godot's TextEdit),
/// wrapped as [`Self::wrapped`] says.
pub struct ShapedMetrics<'a> {
    db: &'a FontDb,
    style: TextStyle,
    stop: f32,
    tab_size: usize,
    wrap: Option<Wrap>,
    cache: &'a mut LineCache,
}

impl<'a> ShapedMetrics<'a> {
    pub fn new(
        db: &'a FontDb,
        style: TextStyle,
        tab_size: usize,
        cache: &'a mut LineCache,
    ) -> Self {
        let mut space = Paragraph::new();
        space.add_text(" ", style.clone());
        let stop = (space.shape(db).width * tab_size as f32).max(1.0);
        let mut m = ShapedMetrics {
            db,
            style,
            stop,
            tab_size,
            wrap: None,
            cache,
        };
        m.rekey();
        m
    }

    /// These metrics with lines wrapped as `wrap` says (`None`, or a width of 0 or less:
    /// never).
    pub fn wrapped(mut self, wrap: Option<Wrap>) -> Self {
        self.wrap = wrap.filter(|w| w.width > 0.0);
        self.rekey();
        self
    }

    fn rekey(&mut self) {
        let wrap = (self.wrap).map(|w| (w.width.to_bits(), w.flags.0, w.indent));
        let key = (
            self.style.font,
            self.style.size.to_bits(),
            self.tab_size,
            wrap,
        );
        if self.cache.key != Some(key) {
            self.cache.key = Some(key);
            self.cache.lines.clear();
        }
    }

    fn shaped(&mut self, line: &str) -> &ShapedLine {
        // shortcut: the cache is dropped whole when it grows past 4096 lines.
        if self.cache.lines.len() > 4096 {
            self.cache.lines.clear();
        }
        if !self.cache.lines.contains_key(line) {
            let shaped = self.shape(line);
            self.cache.lines.insert(line.to_string(), shaped);
        }
        &self.cache.lines[line]
    }

    fn shape(&self, line: &str) -> ShapedLine {
        let mut p = Paragraph::new();
        p.add_text(line, self.style.clone());
        let mut whole = p.shape(self.db).clone();
        whole.tab_align(&[self.stop]);
        let len = line.chars().count();
        let Some(w) = self.wrap else {
            return ShapedLine {
                rows: vec![(0..len, whole.clone())],
                whole,
                first_indent_row: 0,
                indent: 0.0,
            };
        };
        let mut flags = w.flags;
        if w.indent {
            flags = flags | crate::BreakFlags::TRIM_INDENT;
        }
        let mut ranges: Vec<Range<usize>> = (whole.line_breaks(self.db, &[w.width], flags))
            .into_iter()
            .map(|r| r.start as usize..r.end as usize)
            .collect();
        if ranges.is_empty() {
            ranges.push(0..len);
        }
        let rows: Vec<(Range<usize>, ShapedText)> = (ranges.into_iter())
            .map(|r| {
                let mut row = whole.substr(self.db, r.start as u32..r.end as u32);
                row.tab_align(&[self.stop]);
                (r, row)
            })
            .collect();
        // Godot's `_get_wrapped_indent_level`: rows of nothing but the leading whitespace keep
        // no indent.
        let lead = line.chars().take_while(|&c| c == '\t' || c == ' ').count();
        let first_indent_row = rows.iter().take_while(|(r, _)| r.end <= lead).count();
        let indent = if w.indent {
            let c = whole.carets(lead as u32);
            let x = (c.leading.or(c.trailing)).map_or(0.0, |c| c.x);
            x.min(w.width * 0.6)
        } else {
            0.0
        };
        ShapedLine {
            whole,
            rows,
            first_indent_row,
            indent,
        }
    }

    /// The shaped rows of `line` and the x each starts at, for drawing.
    pub fn shaped_rows(&mut self, line: &str) -> Vec<(Range<usize>, ShapedText, f32)> {
        let l = self.shaped(line);
        (l.rows.iter().enumerate())
            .map(|(i, (r, t))| (r.clone(), t.clone(), row_indent(l, i)))
            .collect()
    }

    /// `line` shaped whole, tabs aligned.
    pub fn shaped_line(&mut self, line: &str) -> ShapedText {
        self.shaped(line).whole.clone()
    }
}

/// The x row `row` of `l` starts at.
fn row_indent(l: &ShapedLine, row: usize) -> f32 {
    if row > l.first_indent_row {
        l.indent
    } else {
        0.0
    }
}

/// The row of `rows` holding `column`; the last row also holds the line's end.
pub fn row_of(rows: &[Range<usize>], column: usize) -> usize {
    let n = rows.len();
    (rows.iter().enumerate())
        .position(|(i, r)| column >= r.start && (column < r.end || (i + 1 == n && column == r.end)))
        .unwrap_or(0)
}

impl LineMetrics for ShapedMetrics<'_> {
    fn caret_x(&mut self, line: &str, column: usize) -> f32 {
        let l = self.shaped(line);
        let ranges: Vec<Range<usize>> = l.rows.iter().map(|(r, _)| r.clone()).collect();
        let row = row_of(&ranges, column);
        let c = l.rows[row].1.carets(column as u32);
        // Godot's `_get_column_x_offset_for_line` with a left-to-right input direction.
        let caret = (c.leading.filter(|l| !l.rtl)).or(c.trailing).or(c.leading);
        caret.map_or(0.0, |c| c.x) + row_indent(l, row)
    }

    fn column_at(&mut self, line: &str, row: usize, x: f32) -> usize {
        let l = self.shaped(line);
        let row = row.min(l.rows.len() - 1);
        let x = x - row_indent(l, row);
        l.rows[row].1.hit_test_position(x).unwrap_or(0) as usize
    }

    fn rows(&mut self, line: &str) -> Vec<Range<usize>> {
        self.shaped(line)
            .rows
            .iter()
            .map(|(r, _)| r.clone())
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum OpKind {
    None,
    Insert,
    Remove,
}

/// One undoable primitive edit (Godot's `TextOperation`).
#[derive(Clone, Debug)]
struct Op {
    kind: OpKind,
    from: (usize, usize),
    to: (usize, usize),
    text: String,
    start_carets: Vec<Caret>,
    end_carets: Vec<Caret>,
    version: u32,
    prev_version: u32,
    chain_forward: bool,
    chain_backward: bool,
}

impl Op {
    fn none() -> Self {
        Op {
            kind: OpKind::None,
            from: (0, 0),
            to: (0, 0),
            text: String::new(),
            start_carets: Vec::new(),
            end_carets: Vec::new(),
            version: 0,
            prev_version: 0,
            chain_forward: false,
            chain_backward: false,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Line {
    text: String,
    len: usize,
    /// Folded away (Godot's line hiding).
    hidden: bool,
}

impl Line {
    fn new(text: String) -> Self {
        let len = text.chars().count();
        Line {
            text,
            len,
            hidden: false,
        }
    }
}

/// The byte of char `column` in `s` (the end past it).
fn byte(s: &str, column: usize) -> usize {
    s.char_indices().nth(column).map_or(s.len(), |(b, _)| b)
}

fn chars(s: &str, r: Range<usize>) -> &str {
    let a = byte(s, r.start);
    &s[a..a + byte(&s[a..], r.end - r.start)]
}

/// Godot's `is_symbol`: ASCII punctuation but `_`, and tab or space.
fn is_symbol(c: char) -> bool {
    c != '_' && matches!(c, '!'..='/' | ':'..='@' | '['..='`' | '{'..='~' | '\t' | ' ')
}

/// Godot's TextEdit default word separators: ASCII punctuation, General Punctuation and CJK
/// Symbols and Punctuation.
fn is_default_separator(c: char) -> bool {
    (c.is_ascii_punctuation() && c != '_')
        || ('\u{2000}'..='\u{206f}').contains(&c)
        || ('\u{3000}'..='\u{303f}').contains(&c)
}

/// The text, carets, undo history and options of a multi-line editor.
#[derive(Clone, Debug)]
pub struct MultilineBuffer {
    lines: Vec<Line>,
    carets: Vec<Caret>,
    /// Edits change the text and undo works.
    pub editable: bool,
    selecting: bool,
    multiple_carets: bool,
    /// The caret steps by chars instead of graphemes.
    pub mid_grapheme: bool,
    /// Backspace deletes the whole grapheme before the caret instead of one char.
    pub backspace_composite: bool,
    tab_size: usize,
    default_separators: bool,
    custom_separators: Option<String>,
    /// Most undo steps kept (Godot's `text_edit_undo_stack_max_size`).
    pub undo_max: usize,
    undo: VecDeque<Op>,
    /// The step the next undo reverts is the one before this; `None` past the newest.
    undo_pos: Option<usize>,
    current: Op,
    next_is_complex: bool,
    complex_count: u32,
    counter: u32,
    saved_version: u32,
    multicaret_count: u32,
    ignored: BTreeSet<usize>,
    merge_queued: bool,
    setting_text: bool,
    setting_caret_line: bool,
    action: EditAction,
    pending_action_end: bool,
    /// How the selection is being made (Godot's `selecting_mode`).
    pub selection_mode: SelectionMode,
    events: Vec<TextEvent>,
    /// Lines may be hidden (Godot's `hiding_enabled`, a code edit's line folding).
    hiding: bool,
    /// The code editing state while this is a code edit (Godot's CodeEdit).
    code: Option<Box<code::Code>>,
}

impl Default for MultilineBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl MultilineBuffer {
    /// One empty line, one caret, Godot's TextEdit defaults.
    pub fn new() -> Self {
        MultilineBuffer {
            lines: vec![Line::default()],
            carets: vec![Caret::default()],
            editable: true,
            selecting: true,
            multiple_carets: true,
            mid_grapheme: false,
            backspace_composite: false,
            tab_size: 4,
            default_separators: true,
            custom_separators: None,
            undo_max: 1024,
            undo: VecDeque::new(),
            undo_pos: None,
            current: Op::none(),
            next_is_complex: false,
            complex_count: 0,
            counter: 0,
            saved_version: 0,
            multicaret_count: 0,
            ignored: BTreeSet::new(),
            merge_queued: false,
            setting_text: false,
            setting_caret_line: false,
            action: EditAction::None,
            pending_action_end: false,
            selection_mode: SelectionMode::None,
            events: Vec::new(),
            hiding: false,
            code: None,
        }
    }

    /// The editor that changes this buffer, measuring lines with `metrics`.
    pub fn edit<'a>(&'a mut self, metrics: &'a mut dyn LineMetrics) -> MultilineEdit<'a> {
        MultilineEdit {
            b: self,
            m: metrics,
        }
    }

    /// What happened since the last call, in order.
    pub fn take_events(&mut self) -> Vec<TextEvent> {
        std::mem::take(&mut self.events)
    }

    fn report(&mut self, e: TextEvent) {
        if let TextEvent::LinesEdited(a, b) = e {
            self.update_delimiter_cache(a as i64, b as i64);
        }
        let deferred = matches!(e, TextEvent::TextChanged | TextEvent::CaretChanged);
        if !(deferred && self.events.contains(&e)) {
            self.events.push(e);
        }
    }

    // Text.

    /// The lines joined by `\n`.
    pub fn text(&self) -> String {
        let lines: Vec<&str> = self.lines.iter().map(|l| l.text.as_str()).collect();
        lines.join("\n")
    }

    /// Lines; there is always at least one.
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Line `l`, or "" out of range.
    pub fn line(&self, l: usize) -> &str {
        self.lines.get(l).map_or("", |l| l.text.as_str())
    }

    /// Chars in line `l` (0 out of range).
    pub fn line_len(&self, l: usize) -> usize {
        self.lines.get(l).map_or(0, |l| l.len)
    }

    pub fn tab_size(&self) -> usize {
        self.tab_size
    }

    /// Sets the columns a tab counts as; 0 is refused.
    pub fn set_tab_size(&mut self, size: usize) -> Result<(), String> {
        if size == 0 {
            return Err("tab size must be greater than 0".into());
        }
        self.tab_size = size;
        Ok(())
    }

    /// Leading tabs (`tab_size` each) and spaces of line `l` (Godot's `get_indent_level`).
    pub fn indent_level(&self, l: usize) -> usize {
        let mut indent = 0;
        for c in self.line(l).chars() {
            match c {
                '\t' => indent += self.tab_size,
                ' ' => indent += 1,
                _ => break,
            }
        }
        indent
    }

    /// The first column of line `l` that is not whitespace.
    pub fn first_non_whitespace_column(&self, l: usize) -> usize {
        self.line(l)
            .chars()
            .take_while(|&c| is_whitespace(c))
            .count()
    }

    /// Which chars end words besides whitespace: Godot's default separators and/or `custom`.
    pub fn set_word_separators(&mut self, default: bool, custom: Option<&str>) {
        self.default_separators = default;
        self.custom_separators = custom.map(str::to_string);
    }

    fn is_separator(&self, c: char) -> bool {
        is_whitespace(c)
            || (self.default_separators && is_default_separator(c))
            || (self.custom_separators.as_ref()).is_some_and(|s| s.contains(c))
    }

    /// The words of line `l`: runs of chars between whitespace and word separators.
    pub fn word_breaks(&self, l: usize) -> Vec<Range<usize>> {
        let mut words = Vec::new();
        let mut start = None;
        let mut n = 0;
        for (i, c) in self.line(l).chars().enumerate() {
            n = i + 1;
            match (self.is_separator(c), start) {
                (true, Some(s)) => {
                    words.push(s..i);
                    start = None;
                }
                (false, None) => start = Some(i),
                _ => {}
            }
        }
        if let Some(s) = start {
            words.push(s..n);
        }
        words
    }

    /// The column after the grapheme at `column` of line `l`.
    pub fn next_composite_character_column(&self, l: usize, column: usize) -> usize {
        let breaks = character_breaks(self.line(l));
        (breaks.into_iter())
            .map(|b| b as usize)
            .find(|&b| b > column)
            .unwrap_or(column)
    }

    /// The column before the grapheme ending at `column` of line `l`.
    pub fn previous_composite_character_column(&self, l: usize, column: usize) -> usize {
        let breaks = character_breaks(self.line(l));
        (breaks.into_iter().rev())
            .map(|b| b as usize)
            .find(|&b| b < column)
            .unwrap_or(0)
    }

    /// The grapheme boundary of line `l` nearest `column`.
    fn closest_character_column(&self, l: usize, column: usize) -> usize {
        let mut prev = 0;
        for b in character_breaks(self.line(l)) {
            let b = b as usize;
            if b >= column {
                return if b - column < column - prev { b } else { prev };
            }
            prev = b;
        }
        prev
    }

    /// The chars from (`from_line`, `from_column`) to (`to_line`, `to_column`) joined by `\n`
    /// (Godot's `_base_get_text`); "" for an invalid range.
    pub fn text_range(&self, from: (usize, usize), to: (usize, usize)) -> String {
        if self.check_range(from, to).is_err() {
            return String::new();
        }
        let mut out = String::new();
        for l in from.0..=to.0 {
            let begin = if l == from.0 { from.1 } else { 0 };
            let end = if l == to.0 { to.1 } else { self.line_len(l) };
            if l > from.0 {
                out.push('\n');
            }
            out.push_str(chars(self.line(l), begin..end));
        }
        out
    }

    fn check_pos(&self, (l, c): (usize, usize)) -> Result<(), String> {
        if l >= self.lines.len() {
            return Err(format!("line {l} is past the {} lines", self.lines.len()));
        }
        if c > self.line_len(l) {
            return Err(format!(
                "column {c} is past line {l}'s {} chars",
                self.line_len(l)
            ));
        }
        Ok(())
    }

    fn check_range(&self, from: (usize, usize), to: (usize, usize)) -> Result<(), String> {
        self.check_pos(from)?;
        self.check_pos(to)?;
        if to < from {
            return Err(format!("{from:?} is after {to:?}"));
        }
        Ok(())
    }

    // Carets.

    /// Carets; index 0 is the main caret.
    pub fn carets(&self) -> &[Caret] {
        &self.carets
    }

    pub fn caret_count(&self) -> usize {
        self.carets.len()
    }

    pub fn caret_line(&self, caret: usize) -> usize {
        self.carets.get(caret).map_or(0, |c| c.line)
    }

    pub fn caret_column(&self, caret: usize) -> usize {
        self.carets.get(caret).map_or(0, |c| c.column)
    }

    pub fn is_selecting_enabled(&self) -> bool {
        self.selecting
    }

    pub fn is_multiple_carets_enabled(&self) -> bool {
        self.multiple_carets
    }

    /// Whether caret `caret` (any caret with `None`) has a selection.
    pub fn has_selection(&self, caret: Option<usize>) -> bool {
        match caret {
            Some(i) => self.carets.get(i).is_some_and(|c| c.selected),
            None => self.carets.iter().any(|c| c.selected),
        }
    }

    pub fn selection_origin_line(&self, caret: usize) -> usize {
        self.carets.get(caret).map_or(0, |c| c.origin_line)
    }

    pub fn selection_origin_column(&self, caret: usize) -> usize {
        self.carets.get(caret).map_or(0, |c| c.origin_column)
    }

    /// Where caret `caret`'s selection starts: (line, column); the caret without one.
    pub fn selection_from(&self, caret: usize) -> (usize, usize) {
        let c = &self.carets[caret];
        let (a, b) = ((c.origin_line, c.origin_column), (c.line, c.column));
        if c.selected { a.min(b) } else { b }
    }

    /// Where caret `caret`'s selection ends: (line, column); the caret without one.
    pub fn selection_to(&self, caret: usize) -> (usize, usize) {
        let c = &self.carets[caret];
        let (a, b) = ((c.origin_line, c.origin_column), (c.line, c.column));
        if c.selected { a.max(b) } else { b }
    }

    /// Whether the caret is at or after its selection origin (true without a selection).
    pub fn is_caret_after_selection_origin(&self, caret: usize) -> bool {
        let c = &self.carets[caret];
        !c.selected || (c.line, c.column) >= (c.origin_line, c.origin_column)
    }

    /// The selected text of caret `caret`, or with `None` of every caret by position, joined by
    /// `\n`.
    pub fn selected_text(&self, caret: Option<usize>) -> String {
        let one = |i: usize| self.text_range(self.selection_from(i), self.selection_to(i));
        match caret {
            Some(i) if self.has_selection(Some(i)) => one(i),
            Some(_) => String::new(),
            None => {
                let parts: Vec<String> = (self.sorted_carets(false).into_iter())
                    .filter(|&i| self.carets[i].selected)
                    .map(one)
                    .collect();
                parts.join("\n")
            }
        }
    }

    fn in_range(p: (usize, usize), from: (usize, usize), to: (usize, usize), edges: bool) -> bool {
        (p > from && p < to) || (edges && (p == from || p == to))
    }

    fn selection_contains(&self, i: usize, p: (usize, usize), edges: bool, only: bool) -> bool {
        if !self.carets[i].selected {
            return !only && p == (self.carets[i].line, self.carets[i].column);
        }
        Self::in_range(p, self.selection_from(i), self.selection_to(i), edges)
    }

    /// The first caret whose selection holds (`line`, `column`) (its ends with
    /// `include_edges`), or whose caret is there unless `only_selections`.
    pub fn selection_at_line_column(
        &self,
        line: usize,
        column: usize,
        include_edges: bool,
        only_selections: bool,
    ) -> Option<usize> {
        (0..self.carets.len())
            .find(|&i| self.selection_contains(i, (line, column), include_edges, only_selections))
    }

    /// Caret indices by where their selections start, top to bottom; carets added or moved
    /// during a multicaret edit only with `include_ignored`.
    pub fn sorted_carets(&self, include_ignored: bool) -> Vec<usize> {
        let mut v: Vec<usize> = (0..self.carets.len())
            .filter(|i| include_ignored || !self.ignored.contains(i))
            .collect();
        v.sort_by_key(|&i| self.selection_from(i));
        v
    }

    /// The line ranges holding a caret or selection, top to bottom (a selection ending at
    /// column 0 leaves its last line out), merged when on one line or with `merge_adjacent`
    /// when adjacent.
    pub fn line_ranges_from_carets(
        &self,
        only_selections: bool,
        merge_adjacent: bool,
    ) -> Vec<[i64; 2]> {
        let mut out: Vec<[i64; 2]> = Vec::new();
        let mut last = i64::MIN;
        for i in self.sorted_carets(false) {
            if only_selections && !self.carets[i].selected {
                continue;
            }
            let (from, to) = (self.selection_from(i), self.selection_to(i));
            let mut r = [from.0 as i64, to.0 as i64];
            if self.carets[i].selected && to.1 == 0 {
                r[1] -= 1;
            }
            if r[0] == last || (merge_adjacent && r[0] - 1 == last) {
                out.last_mut().unwrap()[1] = r[1];
            } else {
                out.push(r);
            }
            last = r[1];
        }
        out
    }

    /// The word holding caret `caret` (every caret's, joined by `\n`, with `None`).
    pub fn word_under_caret(&self, caret: Option<usize>) -> String {
        let mut out = String::new();
        for c in 0..self.carets.len() {
            if caret.is_some_and(|i| i != c) {
                continue;
            }
            let (l, col) = (self.carets[c].line, self.carets[c].column);
            for w in self.word_breaks(l) {
                if w.start <= col && w.end >= col {
                    out.push_str(chars(self.line(l), w));
                    if caret.is_none() && c != self.carets.len() - 1 {
                        out.push('\n');
                    }
                }
            }
        }
        out
    }

    pub fn is_in_multicaret_edit(&self) -> bool {
        self.multicaret_count > 0
    }

    /// Whether caret `caret` was added or moved by the running multicaret edit, so edits over
    /// every caret skip it.
    pub fn multicaret_edit_ignore_caret(&self, caret: usize) -> bool {
        self.ignored.contains(&caret)
    }

    // Undo.

    /// What the user is doing (Godot's `get_current_action`).
    pub fn current_action(&self) -> EditAction {
        self.action
    }

    pub fn has_undo(&self) -> bool {
        match self.undo_pos {
            None => !self.undo.is_empty() || self.current.kind != OpKind::None,
            Some(p) => p != 0,
        }
    }

    pub fn has_redo(&self) -> bool {
        self.undo_pos.is_some()
    }

    /// The version of the last edit applied; undo goes back to earlier versions.
    pub fn version(&self) -> u32 {
        self.current.version
    }

    /// The version last tagged as saved.
    pub fn saved_version(&self) -> u32 {
        self.saved_version
    }

    // Search.

    /// The first match of `key` from (`from_line`, `from_column`), wrapping around the text
    /// (Godot's `search`), as (line, column).
    pub fn search(
        &self,
        key: &str,
        flags: u32,
        from_line: usize,
        from_column: usize,
    ) -> Option<(usize, usize)> {
        let key: Vec<char> = key.chars().collect();
        let (Some(&first), Some(&last)) = (key.first(), key.last()) else {
            return None;
        };
        self.check_pos((from_line, from_column)).ok()?;
        let (start_symbol, end_symbol) = (is_symbol(first), is_symbol(last));
        let back = flags & SEARCH_BACKWARDS != 0;
        let case = flags & SEARCH_MATCH_CASE != 0;
        let eq = |a: char, b: char| a == b || (!case && a.to_lowercase().eq(b.to_lowercase()));
        let k = key.len() as i64;
        let mut line = from_line;
        // Below 0 a backwards search starts at the line's end.
        let mut column = Some(from_column as i64);
        for _ in 0..self.lines.len() + 1 {
            let text: Vec<char> = self.line(line).chars().collect();
            let n = text.len() as i64;
            let at = |c: i64| (key.iter().zip(&text[c as usize..])).all(|(&a, &b)| eq(a, b));
            while let Some(from) = column {
                // Godot's `find` / `rfind` from `from`.
                let found = if back {
                    let top = if from < 0 { n - k } else { from.min(n - k) };
                    (0..=top).rev().find(|&c| at(c))
                } else {
                    (from.max(0)..=n - k).find(|&c| at(c))
                };
                let Some(c) = found else { break };
                let cu = c as usize;
                let whole = flags & SEARCH_WHOLE_WORDS == 0
                    || !((!start_symbol && cu > 0 && !is_symbol(text[cu - 1]))
                        || (!end_symbol
                            && cu + key.len() < text.len()
                            && !is_symbol(text[cu + key.len()])));
                if whole {
                    return Some((line, cu));
                }
                // Past this occurrence; a backwards search ends at the line's start.
                column = if back {
                    (c > 0).then(|| c - 1)
                } else {
                    Some(c + 1)
                };
            }
            if back {
                column = Some(-1);
                line = line.checked_sub(1).unwrap_or(self.lines.len() - 1);
            } else {
                column = Some(0);
                line = (line + 1) % self.lines.len();
            }
        }
        None
    }
}

/// Edits a [`MultilineBuffer`] (Godot's TextEdit editing API); reads go to the buffer.
pub struct MultilineEdit<'a> {
    b: &'a mut MultilineBuffer,
    m: &'a mut dyn LineMetrics,
}

impl Deref for MultilineEdit<'_> {
    type Target = MultilineBuffer;
    fn deref(&self) -> &MultilineBuffer {
        self.b
    }
}

impl MultilineEdit<'_> {
    fn text_changed(&mut self) {
        if !self.b.setting_text {
            self.b.report(TextEvent::TextChanged);
        }
    }

    fn caret_changed(&mut self) {
        self.b.report(TextEvent::CaretChanged);
    }

    // The core primitives everything builds on.

    fn base_insert(&mut self, line: usize, column: usize, text: &str) -> (usize, usize) {
        let text = text.replace('\r', "");
        let mut parts: Vec<String> = text.split('\n').map(str::to_string).collect();
        let l = &mut self.b.lines[line];
        while column > l.len {
            l.text.push(' ');
            l.len += 1;
        }
        let at = byte(&l.text, column);
        let post = l.text.split_off(at);
        let post_len = l.len - column;
        parts[0] = std::mem::take(&mut l.text) + &parts[0];
        parts.last_mut().unwrap().push_str(&post);
        let n = parts.len();
        let hidden = l.hidden;
        let mut new: Vec<Line> = parts.into_iter().map(Line::new).collect();
        new[0].hidden = hidden;
        self.b.lines.splice(line..=line, new);
        // A line break typed at a line's start moves the line's state down with its text.
        let shift = column == 0 && text == "\n";
        if shift {
            self.b.lines[line + 1].hidden = hidden;
            self.b.lines[line].hidden = false;
        }
        let end_line = line + n - 1;
        let end_column = self.b.lines[end_line].len - post_len;
        self.text_changed();
        self.b.report(TextEvent::LinesEdited(line, end_line));
        if shift {
            self.b.report(TextEvent::LineMovedDown(line));
        }
        (end_line, end_column)
    }

    fn base_remove(&mut self, from: (usize, usize), to: (usize, usize)) {
        if self.b.check_range(from, to).is_err() {
            return;
        }
        let pre = chars(self.b.line(from.0), 0..from.1).to_string();
        let to_line = self.b.line(to.0);
        let post = to_line[byte(to_line, to.1)..].to_string();
        let mut joined = Line::new(pre + &post);
        joined.hidden = self.b.lines[from.0].hidden;
        self.b.lines.splice(from.0..=to.0, [joined]);
        self.text_changed();
        self.b.report(TextEvent::LinesEdited(to.0, from.0));
    }

    fn record(&mut self, kind: OpKind, from: (usize, usize), to: (usize, usize), text: String) {
        self.b.counter += 1;
        let start_carets = if self.b.next_is_complex {
            self.b.current.start_carets.clone()
        } else {
            self.b.carets.clone()
        };
        let op = Op {
            kind,
            from,
            to,
            text,
            start_carets,
            end_carets: self.b.carets.clone(),
            version: self.b.counter,
            prev_version: self.b.version(),
            chain_forward: false,
            chain_backward: false,
        };
        self.push_current_op();
        self.b.current = op;
    }

    fn insert_internal(&mut self, line: usize, column: usize, text: &str) -> (usize, usize) {
        self.clear_redo();
        let end = self.base_insert(line, column, text);
        self.record(OpKind::Insert, (line, column), end, text.to_string());
        end
    }

    fn remove_internal(&mut self, from: (usize, usize), to: (usize, usize)) {
        self.clear_redo();
        let text = self.b.text_range(from, to);
        self.base_remove(from, to);
        self.record(OpKind::Remove, from, to, text);
    }

    // Undo.

    /// Closes the pending undo step, and a finished typing action with it (Godot's
    /// `_push_current_op`: caret moves, clicks and the idle timer do this).
    pub fn push_current_op(&mut self) {
        if self.b.pending_action_end {
            self.start_action(EditAction::None);
            return;
        }
        let b = &mut *self.b;
        if b.current.kind == OpKind::None {
            return;
        }
        if b.next_is_complex {
            b.current.chain_forward = true;
            b.next_is_complex = false;
        }
        b.undo.push_back(b.current.clone());
        b.current.kind = OpKind::None;
        b.current.text.clear();
        b.current.chain_forward = false;
        if b.undo.len() > b.undo_max {
            b.undo.pop_front();
            b.undo_pos = b.undo_pos.map(|p| p.saturating_sub(1));
        }
    }

    fn clear_redo(&mut self) {
        let Some(p) = self.b.undo_pos else { return };
        self.push_current_op();
        self.b.undo.truncate(p);
        self.b.undo_pos = None;
    }

    /// Starts action `action`: edits until a different action (or a caret move, click, undo or
    /// the idle timer after [`Self::end_action`]) undo as one step.
    pub fn start_action(&mut self, action: EditAction) {
        if self.b.action != action {
            if self.b.action != EditAction::None {
                self.b.pending_action_end = false;
                // Ends the group before the action changes, so the inner push runs plainly.
                self.b.action = EditAction::None;
                self.end_complex_operation();
            }
            if action != EditAction::None {
                self.begin_complex_operation();
            }
        } else if action != EditAction::None {
            self.b.pending_action_end = false;
        }
        self.b.action = action;
    }

    /// The current action may end: the next undo step that is not of its kind closes it.
    pub fn end_action(&mut self) {
        if self.b.action != EditAction::None {
            self.b.pending_action_end = true;
        }
    }

    /// Starts a group of edits that undo and redo as one; groups nest.
    pub fn begin_complex_operation(&mut self) {
        self.push_current_op();
        if self.b.complex_count == 0 {
            self.b.next_is_complex = true;
            self.b.current.start_carets = self.b.carets.clone();
        }
        self.b.complex_count += 1;
    }

    /// Ends the group [`Self::begin_complex_operation`] started.
    pub fn end_complex_operation(&mut self) {
        self.push_current_op();
        self.b.complex_count = self.b.complex_count.saturating_sub(1);
        if self.b.complex_count > 0 {
            return;
        }
        let carets = self.b.carets.clone();
        let Some(last) = self.b.undo.back_mut() else {
            return;
        };
        last.end_carets = carets;
        if last.chain_forward {
            // A group of one edit is no chain.
            last.chain_forward = false;
            return;
        }
        last.chain_backward = true;
    }

    fn do_op(&mut self, op: &Op, reverse: bool) {
        if (op.kind == OpKind::Insert) != reverse {
            self.base_insert(op.from.0, op.from.1, &op.text);
        } else {
            self.base_remove(op.from, op.to);
        }
    }

    fn restore_carets(&mut self, carets: Vec<Caret>) {
        let moved = self.b.carets.len() != carets.len()
            || (self.b.carets.iter().zip(&carets))
                .any(|(a, b)| (a.line, a.column) != (b.line, b.column));
        self.b.carets = carets;
        if moved {
            self.caret_changed();
        }
    }

    /// Reverts the last edit, or the last group of edits, and restores the carets it started
    /// with; nothing while not editable.
    pub fn undo(&mut self) {
        if !self.b.editable {
            return;
        }
        self.end_action();
        self.push_current_op();
        let pos = match self.b.undo_pos {
            None if self.b.undo.is_empty() => return,
            None => self.b.undo.len() - 1,
            Some(0) => return,
            Some(p) => p - 1,
        };
        self.b.undo_pos = Some(pos);
        self.deselect(None);
        let mut pos = pos;
        let op = self.b.undo[pos].clone();
        self.do_op(&op, true);
        self.b.current.version = op.prev_version;
        if op.chain_backward {
            while pos > 0 {
                pos -= 1;
                let op = self.b.undo[pos].clone();
                self.do_op(&op, true);
                self.b.current.version = op.prev_version;
                if op.chain_forward {
                    break;
                }
            }
            self.b.undo_pos = Some(pos);
        }
        let carets = self.b.undo[pos].start_carets.clone();
        self.restore_carets(carets);
        self.unhide_carets();
    }

    /// Applies the last undone edit, or group, again and restores the carets it ended with.
    pub fn redo(&mut self) {
        if !self.b.editable {
            return;
        }
        self.end_action();
        self.push_current_op();
        let Some(mut pos) = self.b.undo_pos else {
            return;
        };
        self.deselect(None);
        let op = self.b.undo[pos].clone();
        self.do_op(&op, false);
        self.b.current.version = op.version;
        if op.chain_forward {
            while pos + 1 < self.b.undo.len() {
                pos += 1;
                let op = self.b.undo[pos].clone();
                self.do_op(&op, false);
                self.b.current.version = op.version;
                if op.chain_backward {
                    break;
                }
            }
        }
        let carets = self.b.undo[pos].end_carets.clone();
        self.restore_carets(carets);
        self.b.undo_pos = (pos + 1 < self.b.undo.len()).then_some(pos + 1);
        self.unhide_carets();
    }

    /// Forgets every undo step; the version stays and the saved version becomes 0.
    pub fn clear_undo_history(&mut self) {
        let b = &mut *self.b;
        b.saved_version = 0;
        b.current.kind = OpKind::None;
        b.undo_pos = None;
        b.undo.clear();
    }

    /// Remembers the current version as saved.
    pub fn tag_saved_version(&mut self) {
        self.b.saved_version = self.b.version();
    }

    // Options.

    pub fn set_selecting_enabled(&mut self, on: bool) {
        if self.b.selecting != on {
            self.b.selecting = on;
            if !on {
                self.deselect(None);
            }
        }
    }

    /// With multiple carets off only the main caret remains.
    pub fn set_multiple_carets_enabled(&mut self, on: bool) {
        self.b.multiple_carets = on;
        if !on {
            self.remove_secondary_carets();
            self.b.multicaret_count = 0;
            self.b.ignored.clear();
            self.b.merge_queued = false;
        }
    }

    // Text.

    /// Replaces the text as one undoable step: one caret at the start, nothing selected. Reports
    /// `TextSet` and no `TextChanged`.
    pub fn set_text(&mut self, text: &str) {
        self.b.setting_text = true;
        self.remove_secondary_carets();
        self.set_caret_line(0, 0, 0);
        self.set_caret_column(0, 0);
        self.begin_complex_operation();
        self.deselect(None);
        self.remove_all();
        self.insert_text_at_caret(text, None);
        self.end_complex_operation();
        self.set_caret_line(0, 0, 0);
        self.set_caret_column(0, 0);
        self.b.setting_text = false;
        self.b.report(TextEvent::TextSet);
    }

    fn remove_all(&mut self) {
        let last = self.b.lines.len() - 1;
        let end = self.b.line_len(last);
        self.remove_internal((0, 0), (last, end));
    }

    /// Empties the text. While editable this is an undoable step; else the undo history goes
    /// too. Reports `TextSet` and no `TextChanged`.
    pub fn clear(&mut self) {
        self.b.setting_text = true;
        if self.b.editable {
            self.remove_secondary_carets();
            self.deselect(None);
            self.set_caret_line(0, -1, 0);
            self.set_caret_column(0, 0);
            self.begin_complex_operation();
            self.remove_all();
            self.insert_text_at_caret("", None);
            self.end_complex_operation();
        } else {
            let old = self.b.lines.len();
            self.clear_undo_history();
            self.b.lines = vec![Line::default()];
            self.remove_secondary_carets();
            self.set_caret_line(0, -1, 0);
            self.set_caret_column(0, 0);
            self.b.carets[0].last_fit_x = 0.0;
            self.deselect(None);
            self.b.report(TextEvent::LinesEdited(old, 0));
        }
        // Godot's `Text::clear`: the one line left keeps nothing of the old lines.
        self.b.lines[0].hidden = false;
        self.b.report(TextEvent::LinesCleared);
        self.b.setting_text = false;
        self.b.report(TextEvent::TextSet);
    }

    /// Replaces line `l`; carets on it keep their visual x. Ignored out of range.
    pub fn set_line(&mut self, l: usize, text: &str) {
        if l >= self.b.lines.len() {
            return;
        }
        self.begin_complex_operation();
        let old = self.b.line_len(l);
        let on_line = |p: (usize, usize)| MultilineBuffer::in_range(p, (l, 0), (l, old), true);
        for i in 0..self.b.carets.len() {
            let c = self.b.carets[i].clone();
            if on_line((c.line, c.column)) {
                self.set_caret_column(c.column as i64, i);
            }
            if c.selected && on_line((c.origin_line, c.origin_column)) {
                self.set_selection_origin_column(c.origin_column as i64, i);
            }
        }
        self.remove_internal((l, 0), (l, old));
        let end = self.insert_internal(l, 0, text);
        self.offset_carets_after((l, old), end, false, false);
        for i in 0..self.b.carets.len() {
            let c = self.b.carets[i].clone();
            if on_line((c.line, c.column)) {
                self.set_caret_line(c.line as i64, 0, i);
            }
            if self.b.carets[i].selected && on_line((c.origin_line, c.origin_column)) {
                self.set_selection_origin_line(c.origin_line as i64, 0, i);
            }
        }
        self.merge_overlapping_carets();
        self.end_complex_operation();
    }

    /// Inserts `text` at (`line`, `column`); carets after it move along, carets and selection
    /// ends exactly there only as `before_selection_begin` / `before_selection_end` say.
    pub fn insert_text(
        &mut self,
        text: &str,
        line: usize,
        column: usize,
        before_selection_begin: bool,
        before_selection_end: bool,
    ) -> Result<(), String> {
        self.b.check_pos((line, column))?;
        self.begin_complex_operation();
        let end = self.insert_internal(line, column, text);
        self.offset_carets_after(
            (line, column),
            end,
            before_selection_begin,
            before_selection_end,
        );
        self.end_complex_operation();
        Ok(())
    }

    /// Removes the text between two positions; carets inside go to its start, carets after it
    /// move back.
    pub fn remove_text(&mut self, from: (usize, usize), to: (usize, usize)) -> Result<(), String> {
        self.b.check_range(from, to)?;
        self.begin_complex_operation();
        self.remove_internal(from, to);
        self.collapse_carets(from, to, false);
        self.offset_carets_after(to, from, true, true);
        self.end_complex_operation();
        Ok(())
    }

    /// Inserts `text` as a new line before line `l`.
    pub fn insert_line_at(&mut self, l: usize, text: &str) -> Result<(), String> {
        if l >= self.b.lines.len() {
            return Err(format!("line {l} is past the {} lines", self.b.lines.len()));
        }
        self.begin_complex_operation();
        let end = self.insert_internal(l, 0, &format!("{text}\n"));
        self.offset_carets_after((l, 0), end, true, true);
        self.end_complex_operation();
        Ok(())
    }

    /// Removes line `l` and its line break; its carets go to the next line (the previous one
    /// unless `move_carets_down`) keeping their visual x. The only line is emptied.
    pub fn remove_line_at(&mut self, l: usize, move_carets_down: bool) -> Result<(), String> {
        if l >= self.b.lines.len() {
            return Err(format!("line {l} is past the {} lines", self.b.lines.len()));
        }
        if self.b.lines.len() == 1 {
            self.begin_complex_operation();
            let len = self.b.line_len(l);
            self.remove_internal((l, 0), (l, len));
            self.collapse_carets((l, 0), (l, len), true);
            self.end_complex_operation();
            return Ok(());
        }
        self.begin_complex_operation();
        let last = l == self.b.lines.len() - 1;
        let from_line = if last { l - 1 } else { l };
        let next_line = if last { l } else { l + 1 };
        let from_column = if last { self.b.line_len(from_line) } else { 0 };
        let next_column = if last { self.b.line_len(next_line) } else { 0 };
        let (from, next) = ((from_line, from_column), (next_line, next_column));
        if (!last && move_carets_down) || (l != 0 && !move_carets_down) {
            for i in 0..self.b.carets.len() {
                let c = self.b.carets[i].clone();
                if c.line == l {
                    self.set_caret_column(c.column as i64, i);
                }
                if c.selected && c.origin_line == l {
                    self.set_selection_origin_column(c.origin_column as i64, i);
                }
            }
        }
        self.remove_internal(from, next);
        self.begin_multicaret_edit();
        if (last && move_carets_down) || (l == 0 && !move_carets_down) {
            self.collapse_carets(from, next, true);
        } else {
            let target = if move_carets_down { l } else { l - 1 } as i64;
            for i in 0..self.b.carets.len() {
                let selected = self.b.carets[i].selected;
                if self.b.carets[i].line == l {
                    self.set_caret_line(target, 0, i);
                }
                if selected && self.b.carets[i].origin_line == l {
                    self.set_selection_origin_line(target, 0, i);
                    let c = self.b.carets[i].clone();
                    self.select(
                        (c.origin_line as i64, c.origin_column as i64),
                        (c.line as i64, c.column as i64),
                        i,
                    );
                }
            }
            self.merge_overlapping_carets();
        }
        self.offset_carets_after(next, from, true, true);
        self.end_multicaret_edit();
        self.end_complex_operation();
        Ok(())
    }

    /// Swaps the contents of two lines; carets go with their text.
    pub fn swap_lines(&mut self, a: usize, b: usize) -> Result<(), String> {
        let n = self.b.lines.len();
        if a >= n || b >= n {
            return Err(format!(
                "lines {a} and {b} are not both within the {n} lines"
            ));
        }
        if a == b {
            return Ok(());
        }
        let (ta, tb) = (self.b.line(a).to_string(), self.b.line(b).to_string());
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        let len = self.b.line_len(b);
        self.remove_internal((b, 0), (b, len));
        self.insert_internal(b, 0, &ta);
        let len = self.b.line_len(a);
        self.remove_internal((a, 0), (a, len));
        self.insert_internal(a, 0, &tb);
        let other = |x: usize| if x == a { b } else { a };
        for i in 0..self.b.carets.len() {
            let selected = self.b.carets[i].selected;
            let c = self.b.carets[i].clone();
            if c.line == a || c.line == b {
                self.set_caret_line(other(c.line) as i64, -1, i);
                self.set_caret_column(c.column as i64, i);
            }
            let c = self.b.carets[i].clone();
            if selected && (c.origin_line == a || c.origin_line == b) {
                let o = (other(c.origin_line) as i64, c.origin_column as i64);
                self.select(o, (c.line as i64, c.column as i64), i);
            }
        }
        self.merge_overlapping_carets();
        self.end_multicaret_edit();
        self.end_complex_operation();
        Ok(())
    }

    /// Inserts `text` at caret `caret` (every caret with `None`), replacing its selection; the
    /// caret goes after the text.
    pub fn insert_text_at_caret(&mut self, text: &str, caret: Option<usize>) {
        if caret.is_some_and(|c| c >= self.b.carets.len()) {
            return;
        }
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        let mut i = 0;
        while i < self.b.carets.len() {
            if caret.is_some_and(|c| c != i) || (caret.is_none() && self.b.ignored.contains(&i)) {
                i += 1;
                continue;
            }
            self.delete_selection(Some(i));
            let from = (self.b.carets[i].line, self.b.carets[i].column);
            let end = self.insert_internal(from.0, from.1, text);
            self.offset_carets_after(from, end, true, true);
            self.set_caret_line(end.0 as i64, -1, i);
            self.set_caret_column(end.1 as i64, i);
            i += 1;
        }
        self.end_multicaret_edit();
        self.end_complex_operation();
    }

    /// Deletes the selection of caret `caret` (every caret with `None`), also while not
    /// editable.
    pub fn delete_selection(&mut self, caret: Option<usize>) {
        if caret.is_some_and(|c| c >= self.b.carets.len()) {
            return;
        }
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        let mut i = 0;
        while i < self.b.carets.len() {
            let skip = caret.is_some_and(|c| c != i)
                || (caret.is_none() && self.b.ignored.contains(&i))
                || !self.b.carets[i].selected;
            if !skip {
                let (from, to) = (self.b.selection_from(i), self.b.selection_to(i));
                self.remove_internal(from, to);
                // Godot leaves carets inside the removed text where they were, past the end.
                self.collapse_carets(from, to, false);
                self.offset_carets_after(to, from, true, true);
                self.merge_overlapping_carets();
                self.deselect(Some(i));
                self.set_caret_line(from.0 as i64, -1, i);
                self.set_caret_column(from.1 as i64, i);
            }
            i += 1;
        }
        self.end_multicaret_edit();
        self.end_complex_operation();
    }

    /// Deletes the selection, else the char before caret `caret` (every caret with `None`),
    /// joining lines at a line start. Nothing while not editable.
    pub fn backspace(&mut self, caret: Option<usize>) {
        if caret.is_some_and(|c| c >= self.b.carets.len()) || !self.b.editable {
            return;
        }
        if self.b.code.is_some() {
            return self.code_backspace(caret);
        }
        if self.b.has_selection(caret) {
            self.delete_selection(caret);
            return;
        }
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        let mut i = 0;
        while i < self.b.carets.len() {
            if caret.is_some_and(|c| c != i) || (caret.is_none() && self.b.ignored.contains(&i)) {
                i += 1;
                continue;
            }
            let to = (self.b.carets[i].line, self.b.carets[i].column);
            if to == (0, 0) {
                i += 1;
                continue;
            }
            let from = if to.1 == 0 {
                (to.0 - 1, self.b.line_len(to.0 - 1))
            } else if self.b.mid_grapheme || !self.b.backspace_composite {
                (to.0, to.1 - 1)
            } else {
                (to.0, self.b.previous_composite_character_column(to.0, to.1))
            };
            self.remove_internal(from, to);
            self.collapse_carets(from, to, false);
            self.offset_carets_after(to, from, true, true);
            self.set_caret_line(from.0 as i64, -1, i);
            self.set_caret_column(from.1 as i64, i);
            i += 1;
        }
        self.end_multicaret_edit();
        self.end_complex_operation();
    }

    // Carets.

    fn x_of(&mut self, line: usize, column: usize) -> f32 {
        let text = self.b.line(line).to_string();
        // Godot keeps whole pixels, cut toward zero.
        self.m.caret_x(&text, column).trunc()
    }

    /// Godot's `_get_char_pos_for_line` for wrap row `row`, kept off the next row's start (the
    /// offset by one of `set_caret_line`).
    fn column_for_x(&mut self, line: usize, row: usize, x: f32) -> usize {
        let text = self.b.line(line).to_string();
        let column = self.m.column_at(&text, row, x).min(self.b.line_len(line));
        let mut column = if self.b.mid_grapheme {
            column
        } else {
            self.b.closest_character_column(line, column)
        };
        let rows = self.m.rows(&text);
        if column != 0 && row + 1 < rows.len() && column >= rows[row].end {
            column -= 1;
        }
        column
    }

    // Wrapping.

    /// The char ranges of the rows line `l` wraps into (Godot's `get_line_wrap_ranges`); none
    /// out of range.
    pub fn line_rows(&mut self, l: usize) -> Vec<Range<usize>> {
        if l >= self.b.lines.len() {
            return vec![];
        }
        let text = self.b.line(l).to_string();
        self.m.rows(&text)
    }

    pub fn is_line_wrapped(&mut self, l: usize) -> bool {
        self.line_rows(l).len() > 1
    }

    /// The rows line `l` wraps into past its first (0 out of range).
    pub fn line_wrap_count(&mut self, l: usize) -> usize {
        self.line_rows(l).len().saturating_sub(1)
    }

    /// The row of line `l` holding `column` (0 for a position outside the text).
    pub fn line_wrap_index_at_column(&mut self, l: usize, column: usize) -> usize {
        if column > self.b.line_len(l) {
            return 0;
        }
        let rows = self.line_rows(l);
        (rows.iter().position(|r| r.end > column)).unwrap_or(rows.len().saturating_sub(1))
    }

    /// The text of each row of line `l` (none out of range).
    pub fn line_wrapped_text(&mut self, l: usize) -> Vec<String> {
        let rows = self.line_rows(l);
        let text = self.b.line(l);
        rows.into_iter()
            .map(|r| chars(text, r).to_string())
            .collect()
    }

    /// The row of its line caret `caret` is on.
    pub fn caret_wrap_index(&mut self, caret: usize) -> usize {
        let (l, c) = (self.b.caret_line(caret), self.b.caret_column(caret));
        self.line_wrap_index_at_column(l, c)
    }

    /// Moves caret `caret` to line `line` (clamped). With `wrap_index` 0 or more the column
    /// keeps the caret's visual x on that row of the line; below 0 it is only clamped.
    pub fn set_caret_line(&mut self, line: i64, wrap_index: i64, caret: usize) {
        if caret >= self.b.carets.len() || self.b.setting_caret_line {
            return;
        }
        self.b.setting_caret_line = true;
        let line = line.clamp(0, self.b.lines.len() as i64 - 1) as usize;
        let mut moved = self.b.carets[caret].line != line;
        self.b.carets[caret].line = line;
        let column = if wrap_index >= 0 {
            let x = self.b.carets[caret].last_fit_x;
            self.column_for_x(line, wrap_index as usize, x)
        } else {
            self.b.carets[caret].column.min(self.b.line_len(line))
        };
        moved |= self.b.carets[caret].column != column;
        self.b.carets[caret].column = column;
        let c = &self.b.carets[caret];
        if wrap_index >= 0 && c.selected && (c.line, c.column) == (c.origin_line, c.origin_column) {
            self.deselect(Some(caret));
        }
        self.b.setting_caret_line = false;
        if moved {
            self.caret_changed();
        }
    }

    /// Moves caret `caret` to column `column` (clamped to its line) and remembers its x.
    pub fn set_caret_column(&mut self, column: i64, caret: usize) {
        if caret >= self.b.carets.len() {
            return;
        }
        let line = self.b.carets[caret].line;
        let column = column.clamp(0, self.b.line_len(line) as i64) as usize;
        let moved = self.b.carets[caret].column != column;
        self.b.carets[caret].column = column;
        let x = self.x_of(line, column);
        let c = &mut self.b.carets[caret];
        c.last_fit_x = x;
        if !c.selected {
            c.origin_last_fit_x = x;
        }
        if c.selected && (c.line, c.column) == (c.origin_line, c.origin_column) {
            self.deselect(Some(caret));
        }
        if moved {
            self.caret_changed();
        }
    }

    /// Moves caret `caret`'s selection origin to line `line`, as [`Self::set_caret_line`].
    pub fn set_selection_origin_line(&mut self, line: i64, wrap_index: i64, caret: usize) {
        if !self.b.selecting || caret >= self.b.carets.len() {
            return;
        }
        let line = line.clamp(0, self.b.lines.len() as i64 - 1) as usize;
        self.b.carets[caret].origin_line = line;
        let column = if wrap_index >= 0 {
            let x = self.b.carets[caret].origin_last_fit_x;
            self.column_for_x(line, wrap_index as usize, x)
        } else {
            self.b.carets[caret]
                .origin_column
                .min(self.b.line_len(line))
        };
        self.b.carets[caret].origin_column = column;
        let c = &self.b.carets[caret];
        if wrap_index >= 0 && c.selected && (c.line, c.column) == (c.origin_line, c.origin_column) {
            self.deselect(Some(caret));
        }
    }

    /// Moves caret `caret`'s selection origin to column `column` (clamped) and remembers its x.
    pub fn set_selection_origin_column(&mut self, column: i64, caret: usize) {
        if !self.b.selecting || caret >= self.b.carets.len() {
            return;
        }
        let line = self.b.carets[caret].origin_line;
        let column = column.clamp(0, self.b.line_len(line) as i64) as usize;
        self.b.carets[caret].origin_column = column;
        let x = self.x_of(line, column);
        let c = &mut self.b.carets[caret];
        c.origin_last_fit_x = x;
        if matches!(
            self.b.selection_mode,
            SelectionMode::None | SelectionMode::Shift
        ) {
            (c.word_begin_column, c.word_end_column) = (column, column);
        }
        if c.selected && (c.line, c.column) == (c.origin_line, c.origin_column) {
            self.deselect(Some(caret));
        }
    }

    /// Adds a caret at (`line`, `column`) (clamped) and returns its index; `None` while
    /// multiple carets are off or where a caret or selection already is.
    pub fn add_caret(&mut self, line: i64, column: i64) -> Option<usize> {
        if !self.b.multiple_carets {
            return None;
        }
        let line = line.clamp(0, self.b.lines.len() as i64 - 1);
        let column = column.clamp(0, self.b.line_len(line as usize) as i64);
        if !self.b.is_in_multicaret_edit()
            && (self.b)
                .selection_at_line_column(line as usize, column as usize, true, false)
                .is_some()
        {
            return None;
        }
        self.b.carets.push(Caret::default());
        let i = self.b.carets.len() - 1;
        self.set_caret_line(line, -1, i);
        self.set_caret_column(column, i);
        self.caret_changed();
        if self.b.is_in_multicaret_edit() {
            self.b.ignored.insert(i);
            self.merge_overlapping_carets();
        }
        Some(i)
    }

    /// Removes caret `caret`; the main caret stays.
    pub fn remove_caret(&mut self, caret: usize) {
        if self.b.carets.len() <= 1 || caret >= self.b.carets.len() {
            return;
        }
        self.caret_changed();
        self.b.carets.remove(caret);
    }

    /// Removes every caret but the main one.
    pub fn remove_secondary_carets(&mut self) {
        if self.b.carets.len() > 1 {
            self.caret_changed();
            self.b.carets.truncate(1);
        }
    }

    /// Adds a caret a line below (or above) each caret at the same visual x, with its
    /// selection; carets that would merge with the main caret are put first.
    pub fn add_caret_at_carets(&mut self, below: bool) {
        if !self.b.multiple_carets {
            return;
        }
        self.begin_multicaret_edit();
        let mut num = self.b.carets.len();
        let last_line = self.b.lines.len() - 1;
        let mut i = 0;
        while i < num {
            let c = self.b.carets[i].clone();
            let selected = c.selected || c.last_fit_x != c.origin_last_fit_x;
            if (c.line == 0 && !below) || (c.line == last_line && below) {
                i += 1;
                continue;
            }
            let Some(n) = self.add_caret(c.line as i64, c.column as i64) else {
                break;
            };
            self.set_selection_origin_line(c.origin_line as i64, -1, n);
            self.set_selection_origin_column(c.origin_column as i64, n);
            self.b.carets[n].last_fit_x = c.last_fit_x;
            self.b.carets[n].origin_last_fit_x = c.origin_last_fit_x;
            let step = |l: usize| {
                if below {
                    (l + 1).min(last_line)
                } else {
                    l.saturating_sub(1)
                }
            };
            self.set_caret_line(step(c.line) as i64, 0, n);
            if selected {
                self.set_selection_origin_line(step(c.origin_line) as i64, 0, n);
                let d = self.b.carets[n].clone();
                self.select(
                    (d.origin_line as i64, d.origin_column as i64),
                    (d.line as i64, d.column as i64),
                    n,
                );
                self.b.carets[n].last_fit_x = c.last_fit_x;
                self.b.carets[n].origin_last_fit_x = c.origin_last_fit_x;
            }
            let edges = !self.b.carets[0].selected || !self.b.carets[n].selected;
            let pn = (self.b.carets[n].line, self.b.carets[n].column);
            let p0 = (self.b.carets[0].line, self.b.carets[0].column);
            if self.b.selection_contains(0, pn, edges, false)
                || self.b.selection_contains(n, p0, edges, false)
            {
                // Next to the main caret, so it stays the main caret after merging.
                let moved = self.b.carets.remove(n);
                self.b.carets.insert(0, moved);
                i += 1;
                num += 1;
            }
            i += 1;
        }
        self.merge_overlapping_carets();
        self.end_multicaret_edit();
    }

    /// Moves carets and selection ends inside `from`..`to` (its ends with `inclusive`) to
    /// `from`; selections inside it go.
    pub fn collapse_carets(&mut self, from: (usize, usize), to: (usize, usize), inclusive: bool) {
        let cl = from.0.min(self.b.lines.len() - 1);
        let cc = from.1.min(self.b.line_len(cl));
        let (from, to) = if from > to { (to, from) } else { (from, to) };
        let mut any = false;
        for i in 0..self.b.carets.len() {
            let c = self.b.carets[i].clone();
            let caret_in = MultilineBuffer::in_range((c.line, c.column), from, to, inclusive);
            let origin = (c.origin_line, c.origin_column);
            let origin_in = MultilineBuffer::in_range(origin, from, to, inclusive);
            let multi = self.b.is_in_multicaret_edit() && self.b.carets.len() > 1;
            if !c.selected {
                if caret_in {
                    self.set_caret_line(cl as i64, -1, i);
                    self.set_caret_column(cc as i64, i);
                    if multi {
                        self.b.ignored.insert(i);
                    }
                    any = true;
                }
            } else if caret_in && origin_in {
                self.deselect(Some(i));
                self.set_caret_line(cl as i64, -1, i);
                self.set_caret_column(cc as i64, i);
                if multi {
                    self.b.ignored.insert(i);
                }
                any = true;
            } else if caret_in {
                self.set_caret_line(cl as i64, -1, i);
                self.set_caret_column(cc as i64, i);
                any = true;
            } else if origin_in {
                self.set_selection_origin_line(cl as i64, -1, i);
                self.set_selection_origin_column(cc as i64, i);
                any = true;
            }
            let c = &self.b.carets[i];
            if !inclusive
                && !any
                && ((c.line, c.column) == (cl, cc) || (c.origin_line, c.origin_column) == (cl, cc))
            {
                // A merge is due even for a caret left where it was.
                any = true;
            }
        }
        if any {
            self.merge_overlapping_carets();
        }
    }

    /// Merges carets that touch (or selections that overlap); the newer caret stays. Inside a
    /// multicaret edit it waits for the edit's end.
    pub fn merge_overlapping_carets(&mut self) {
        if self.b.is_in_multicaret_edit() {
            self.b.merge_queued = true;
            return;
        }
        self.b.merge_queued = false;
        self.b.ignored.clear();
        if self.b.carets.len() == 1 {
            return;
        }
        let mut sorted = self.b.sorted_carets(true);
        let mut i = 0;
        while i + 1 < sorted.len() {
            let (first, second) = (sorted[i], sorted[i + 1]);
            let b = &*self.b;
            let (to1, from2) = (b.selection_to(first), b.selection_from(second));
            let merge = if !b.carets[first].selected || !b.carets[second].selected {
                from2 <= to1
            } else {
                from2 < to1
            };
            if !merge {
                i += 1;
                continue;
            }
            let (save, remove) = if first < second {
                (second, first)
            } else {
                (first, second)
            };
            let (fs, ts) = (b.selection_from(save), b.selection_to(save));
            let (fr, tr) = (b.selection_from(remove), b.selection_to(remove));
            if (fs, ts) != (fr, tr) {
                let (new_from, new_to) = (fs.min(fr), ts.max(tr));
                let (sel_r, sel_s) = (b.carets[remove].selected, b.carets[save].selected);
                let dir = if sel_r && sel_s {
                    if remove == b.carets.len() - 1 {
                        remove
                    } else {
                        save
                    }
                } else if !sel_r {
                    save
                } else {
                    remove
                };
                let p = |x: (usize, usize)| (x.0 as i64, x.1 as i64);
                if self.b.is_caret_after_selection_origin(dir) {
                    self.select(p(new_from), p(new_to), save);
                } else {
                    self.select(p(new_to), p(new_from), save);
                }
            }
            self.remove_caret(remove);
            for s in sorted.iter_mut().skip(i) {
                if *s > remove {
                    *s -= 1;
                }
            }
            sorted.remove(if remove == first { i } else { i + 1 });
            // The kept caret may overlap the next one too.
        }
    }

    /// Starts an edit over every caret: carets it adds or collapses are skipped by later
    /// per-caret loops and merging waits for the outermost end.
    pub fn begin_multicaret_edit(&mut self) {
        if self.b.multiple_carets {
            self.b.multicaret_count += 1;
        }
    }

    pub fn end_multicaret_edit(&mut self) {
        if !self.b.multiple_carets {
            return;
        }
        self.b.multicaret_count = self.b.multicaret_count.saturating_sub(1);
        if self.b.multicaret_count != 0 {
            return;
        }
        if self.b.merge_queued {
            self.merge_overlapping_carets();
        }
        self.b.ignored.clear();
    }

    /// Moves carets and selection ends at or after `old` as text from `old` now ends at `new`
    /// (Godot's `_offset_carets_after`); ends exactly at `old` move only as the flags say.
    fn offset_carets_after(
        &mut self,
        old: (usize, usize),
        new: (usize, usize),
        include_begin: bool,
        include_end: bool,
    ) {
        let height = new.0 as i64 - old.0 as i64;
        let size = new.1 as i64 - old.1 as i64;
        if height == 0 && size == 0 {
            return;
        }
        let shift = |(l, c): (usize, usize)| {
            let l = l as i64 + height;
            let c = if l == new.0 as i64 {
                c as i64 + size
            } else {
                c as i64
            };
            (l, c)
        };
        for i in 0..self.b.carets.len() {
            let c = self.b.carets[i].clone();
            let at_end = c.selected && self.b.is_caret_after_selection_origin(i);
            let include_at = if at_end { include_end } else { include_begin };
            let mut caret = (c.line as i64, c.column as i64);
            let pos = (c.line, c.column);
            if pos > old || (pos == old && include_at) {
                caret = shift(pos);
                if height != 0 {
                    self.set_caret_line(caret.0, -1, i);
                }
                self.set_caret_column(caret.1, i);
            }
            if !c.selected {
                continue;
            }
            let include_origin = if !at_end { include_end } else { include_begin };
            let origin = (c.origin_line, c.origin_column);
            if origin > old || (origin == old && include_origin) {
                self.select(shift(origin), caret, i);
            }
        }
        if !include_begin && include_end && self.b.has_selection(None) {
            self.merge_overlapping_carets();
        }
    }

    // Selection.

    /// Selects from `origin` to `caret` (lines and columns clamped) with caret `index`, which
    /// moves there; nothing is selected when they meet or selecting is off.
    pub fn select(&mut self, origin: (i64, i64), caret: (i64, i64), index: usize) {
        if index >= self.b.carets.len() {
            return;
        }
        let last = self.b.lines.len() as i64 - 1;
        let cl = caret.0.clamp(0, last);
        let cc = caret.1.clamp(0, self.b.line_len(cl as usize) as i64);
        self.set_caret_line(cl, -1, index);
        self.set_caret_column(cc, index);
        if !self.b.selecting {
            return;
        }
        let ol = origin.0.clamp(0, last);
        let oc = origin.1.clamp(0, self.b.line_len(ol as usize) as i64);
        self.set_selection_origin_line(ol, -1, index);
        self.set_selection_origin_column(oc, index);
        self.b.carets[index].selected = (ol, oc) != (cl, cc);
    }

    /// Selects the whole text with the main caret (secondary carets go); nothing on empty text.
    pub fn select_all(&mut self) {
        self.push_current_op();
        if !self.b.selecting || (self.b.lines.len() == 1 && self.b.lines[0].len == 0) {
            return;
        }
        self.remove_secondary_carets();
        let last = self.b.lines.len() - 1;
        let end = self.b.line_len(last) as i64;
        self.select((0, 0), (last as i64, end), 0);
    }

    /// Selects the word at caret `caret` (every caret with `None`); a caret with a selection
    /// is deselected instead.
    pub fn select_word_under_caret(&mut self, caret: Option<usize>) {
        if caret.is_some_and(|c| c >= self.b.carets.len()) {
            return;
        }
        self.push_current_op();
        if !self.b.selecting || (self.b.lines.len() == 1 && self.b.lines[0].len == 0) {
            return;
        }
        for c in 0..self.b.carets.len() {
            if caret.is_some_and(|i| i != c) {
                continue;
            }
            if self.b.carets[c].selected {
                self.deselect(Some(c));
                continue;
            }
            let (line, col) = (self.b.carets[c].line, self.b.carets[c].column);
            let words = self.b.word_breaks(line);
            let n = words.len();
            let found = (words.into_iter().enumerate())
                .find(|(i, w)| (w.start <= col && w.end >= col) || (*i + 1 == n && col == w.end))
                .map(|(_, w)| w);
            let Some(w) = found.filter(|w| w.start != 0 || w.end != 0) else {
                continue;
            };
            let l = line as i64;
            self.select((l, w.start as i64), (l, w.end as i64), c);
        }
        self.merge_overlapping_carets();
    }

    /// Adds a caret selecting the next occurrence of the last caret's selection (its word when
    /// it has none, which it selects instead).
    pub fn add_selection_for_next_occurrence(&mut self) {
        if !self.b.selecting || !self.b.multiple_carets {
            return;
        }
        if self.b.lines.len() == 1 && self.b.lines[0].len == 0 {
            return;
        }
        self.push_current_op();
        let caret = self.b.carets.len() - 1;
        if !self.b.carets[caret].selected {
            self.select_word_under_caret(Some(caret));
            return;
        }
        self.select_next(caret);
    }

    /// Selects the next occurrence of caret `caret`'s text with a new caret; false when there
    /// is none.
    fn select_next(&mut self, caret: usize) -> bool {
        let text = if self.b.carets[caret].selected {
            self.b.selected_text(Some(caret))
        } else {
            self.b.word_under_caret(Some(caret))
        };
        let (from, to) = (self.b.selection_from(caret), self.b.selection_to(caret));
        let column = from.1 + 1;
        let Some((nl, nc)) = self.b.search(&text, SEARCH_MATCH_CASE, from.0, column) else {
            return false;
        };
        let end = nc as i64 + (to.1 as i64 + 1 - column as i64);
        if let Some(n) = self.add_caret(nl as i64, end) {
            self.select((nl as i64, nc as i64), (nl as i64, end), n);
            self.unhide_carets();
            self.merge_overlapping_carets();
        }
        true
    }

    /// Moves the last caret's selection to the next occurrence of its text (or of its word).
    pub fn skip_selection_for_next_occurrence(&mut self) {
        if !self.b.selecting || (self.b.lines.len() == 1 && self.b.lines[0].len == 0) {
            return;
        }
        let caret = self.b.carets.len() - 1;
        if !self.select_next(caret) {
            return;
        }
        if self.b.carets[caret].selected {
            self.select_word_under_caret(Some(caret));
        }
        if self.b.carets.len() > 1 {
            self.remove_caret(caret);
        }
    }

    /// Before a Shift move of caret `caret` (Godot's `_pre_shift_selection`): Shift mode, and
    /// without a selection one starting where the caret is.
    pub fn pre_shift_selection(&mut self, caret: usize) {
        if !self.b.selecting || caret >= self.b.carets.len() {
            return;
        }
        self.b.selection_mode = SelectionMode::Shift;
        if self.b.carets[caret].selected {
            return;
        }
        let (l, c) = (self.b.carets[caret].line, self.b.carets[caret].column);
        self.set_selection_origin_line(l as i64, -1, caret);
        self.set_selection_origin_column(c as i64, caret);
        self.b.carets[caret].selected = true;
    }

    /// Drops the selection of caret `caret` (every caret with `None`).
    pub fn deselect(&mut self, caret: Option<usize>) {
        for (i, c) in self.b.carets.iter_mut().enumerate() {
            if caret.is_none_or(|x| x == i) {
                c.selected = false;
            }
        }
    }
}

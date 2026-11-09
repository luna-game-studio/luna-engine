//! Code editing on a multi-line buffer (Godot's CodeEdit without its view): string and
//! comment delimiters with their per-line cache, auto brace completion, indentation, line
//! folding (hidden lines) and code regions.
//!
//! A buffer edits code once [`MultilineEdit::set_code_editing`] turns it on; its typing,
//! backspace and new lines then behave as Godot's CodeEdit overrides.

use std::collections::BTreeMap;

use super::*;

/// The name a new code region gets (Godot's `New Code Region`).
pub const NEW_CODE_REGION: &str = "New Code Region";

/// What a delimiter delimits.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DelimiterKind {
    String,
    Comment,
}

/// A string or comment delimiter: from its start key to its end key, or to the line's end
/// when `line_only` (always without an end key).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delimiter {
    pub kind: DelimiterKind,
    pub start: String,
    pub end: String,
    pub line_only: bool,
}

/// A code edit's editing options (Godot's CodeEdit indent and brace properties).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct CodeOptions {
    /// Columns per indent; also the tab size (above 0).
    pub indent_size: usize,
    /// Indents are spaces instead of tabs.
    pub indent_using_spaces: bool,
    /// A new line after an auto indent prefix (`:` `{` `[` `(`) is indented once more.
    pub auto_indent: bool,
    /// Typing an open key inserts its close key (`auto_brace_completion_enabled`).
    pub auto_brace_completion: bool,
}

impl Default for CodeOptions {
    fn default() -> Self {
        CodeOptions {
            indent_size: 4,
            indent_using_spaces: false,
            auto_indent: false,
            auto_brace_completion: false,
        }
    }
}

/// The code editing state of a buffer.
#[derive(Clone, Debug)]
pub(crate) struct Code {
    options: CodeOptions,
    /// Longest start keys first.
    delimiters: Vec<Delimiter>,
    /// Per line: column + 1 where a region starts (its delimiter's index) or ends (-1).
    cache: Vec<BTreeMap<usize, i32>>,
    /// Longest open keys first.
    braces: Vec<(String, String)>,
    indent_prefixes: Vec<char>,
    region_tags: (String, String),
    /// The comment key plus each region tag; empty without a line comment delimiter.
    region_markers: (String, String),
}

impl Code {
    /// Godot's CodeEdit defaults.
    fn new() -> Self {
        let mut c = Code {
            options: CodeOptions::default(),
            delimiters: Vec::new(),
            cache: Vec::new(),
            braces: Vec::new(),
            indent_prefixes: vec![':', '{', '[', '('],
            region_tags: ("region".into(), "endregion".into()),
            region_markers: (String::new(), String::new()),
        };
        for (open, close) in [("(", ")"), ("{", "}"), ("[", "]"), ("\"", "\""), ("'", "'")] {
            let _ = c.add_brace_pair(open, close);
        }
        for key in ["\"", "'"] {
            let _ = c.add_delimiter(DelimiterKind::String, key, key, false);
        }
        c
    }

    fn add_brace_pair(&mut self, open: &str, close: &str) -> Result<(), String> {
        if open.is_empty() || close.is_empty() {
            return Err("brace keys cannot be empty".into());
        }
        if !open.chars().chain(close.chars()).all(is_symbol) {
            return Err("brace keys must be symbols".into());
        }
        if self.braces.iter().any(|(o, _)| o == open) {
            return Err(format!("open key '{open}' already exists"));
        }
        let n = open.chars().count();
        let at = (self.braces.iter())
            .filter(|(o, _)| n < o.chars().count())
            .count();
        self.braces.insert(at, (open.into(), close.into()));
        Ok(())
    }

    fn add_delimiter(
        &mut self,
        kind: DelimiterKind,
        start: &str,
        end: &str,
        line_only: bool,
    ) -> Result<(), String> {
        if start.is_empty() {
            return Err("delimiter start key cannot be empty".into());
        }
        if !start.chars().chain(end.chars()).all(is_symbol) {
            return Err("delimiter keys must be symbols".into());
        }
        if self.delimiters.iter().any(|d| d.start == start) {
            return Err(format!("delimiter with start key '{start}' already exists"));
        }
        let n = start.chars().count();
        let at = (self.delimiters.iter())
            .take_while(|d| n < d.start.chars().count())
            .count();
        let line_only = line_only || end.is_empty();
        let d = Delimiter {
            kind,
            start: start.into(),
            end: end.into(),
            line_only,
        };
        self.delimiters.insert(at, d);
        self.update_region_markers();
        Ok(())
    }

    /// Godot's `_update_code_region_tags`: the shortest line comment key makes the markers.
    fn update_region_markers(&mut self) {
        self.region_markers = (String::new(), String::new());
        let (start, end) = &self.region_tags;
        let found = (self.delimiters.iter().rev())
            .find(|d| d.kind == DelimiterKind::Comment && d.end.is_empty() && d.line_only);
        if let Some(d) = found {
            self.region_markers = (format!("{}{start}", d.start), format!("{}{end}", d.start));
        }
    }
}

fn chars_of(s: &str) -> Vec<char> {
    s.chars().collect()
}

/// Godot's `strip_edges`: without leading and trailing chars up to a space.
fn strip(s: &str) -> &str {
    s.trim_matches(|c: char| c <= ' ')
}

impl MultilineBuffer {
    fn code(&self) -> Option<&Code> {
        self.code.as_deref()
    }

    /// Whether this buffer edits code.
    pub fn is_code_editing(&self) -> bool {
        self.code.is_some()
    }

    /// The code editing options (defaults while not editing code).
    pub fn code_options(&self) -> CodeOptions {
        self.code().map(|c| c.options).unwrap_or_default()
    }

    // Delimiters.

    /// Every delimiter, longest start keys first; indices are those `is_in_string` and
    /// `is_in_comment` return.
    pub fn delimiters(&self) -> &[Delimiter] {
        self.code().map_or(&[], |c| &c.delimiters)
    }

    /// The delimiters of `kind` in Godot's property form: `start` or `start end`.
    pub fn delimiter_keys(&self, kind: DelimiterKind) -> Vec<String> {
        (self.delimiters().iter())
            .filter(|d| d.kind == kind)
            .map(|d| {
                if d.end.is_empty() {
                    d.start.clone()
                } else {
                    format!("{} {}", d.start, d.end)
                }
            })
            .collect()
    }

    /// Whether `start` starts a delimiter of `kind`.
    pub fn has_delimiter(&self, kind: DelimiterKind, start: &str) -> bool {
        (self.delimiters().iter())
            .find(|d| d.start == start)
            .is_some_and(|d| d.kind == kind)
    }

    /// Godot's `_update_delimiter_cache` after lines `from` to `to` changed (`to` before
    /// `from` after a removal; -1 for every line).
    pub(crate) fn update_delimiter_cache(&mut self, from: i64, to: i64) {
        let lines = &self.lines;
        let Some(code) = self.code.as_deref_mut() else {
            return;
        };
        if code.delimiters.is_empty() {
            return;
        }
        let line_count = lines.len() as i64;
        let to = if to == -1 { line_count } else { to };
        let (start, mut end) = (from.min(to), from.max(to));
        let cache = &mut code.cache;
        if start != end {
            if to < from {
                for i in (start + 1..=end).rev() {
                    if (i as usize) < cache.len() {
                        cache.remove(i as usize);
                    }
                }
            } else {
                for i in start..end {
                    let i = (i as usize).min(cache.len());
                    cache.insert(i, BTreeMap::new());
                }
            }
        }
        cache.resize_with(lines.len(), BTreeMap::new);
        let delims = &code.delimiters;
        let last = |m: &BTreeMap<usize, i32>| m.values().next_back().copied().unwrap_or(-1);
        let mut i = start;
        while i < (end + 1).min(line_count) {
            let iu = i as usize;
            let current_end = last(&cache[iu]);
            let mut in_region = if i == 0 { -1 } else { last(&cache[iu - 1]) };
            let s = chars_of(&lines[iu].text);
            let len = s.len() as i64;
            cache[iu].clear();
            if len == 0 {
                if in_region != -1 {
                    cache[iu].insert(0, in_region);
                }
                if i == end && current_end != in_region {
                    end = (end + 1).min(line_count);
                }
                i += 1;
                continue;
            }
            let at = |k: i64| s[k as usize];
            let mut end_region = -1;
            let mut j = 0i64;
            while j < len {
                let mut from = j;
                while from < len && at(from) == '\\' {
                    from += 2;
                }
                let mut same_line = false;
                if in_region == -1 {
                    for (d, delim) in delims.iter().enumerate() {
                        let key = chars_of(&delim.start);
                        let (start_len, end_len) = (key.len() as i64, delim.end.chars().count());
                        if len - from < start_len {
                            continue;
                        }
                        if (0..start_len).any(|k| key[k as usize] != at(from + k)) {
                            continue;
                        }
                        same_line = true;
                        in_region = d as i32;
                        cache[iu].insert((from + 1) as usize, d as i32);
                        from += start_len;
                        if end_len == 0 || delim.line_only || from + end_len as i64 > len {
                            j = len;
                            if delim.line_only {
                                cache[iu].insert((len + 1) as usize, -1);
                            } else {
                                end_region = in_region;
                            }
                        }
                        break;
                    }
                    if j == len || in_region == -1 {
                        j += 1;
                        continue;
                    }
                }
                let key = chars_of(&delims[in_region as usize].end);
                let end_len = key.len() as i64;
                let mut found = -1;
                while from < len {
                    if len - from < end_len {
                        break;
                    }
                    if !is_symbol(at(from)) {
                        from += 1;
                        continue;
                    }
                    if at(from) == '\\' {
                        from += 2;
                        continue;
                    }
                    if (0..end_len).all(|k| key[k as usize] == at(from + k)) {
                        found = from;
                        break;
                    }
                    from += 1;
                }
                j = from + (end_len - 1);
                end_region = if found == -1 { in_region } else { -1 };
                if !same_line || found != -1 {
                    cache[iu].insert((j + 1) as usize, end_region);
                }
                in_region = -1;
                j += 1;
            }
            if i == end && current_end != end_region {
                end = (end + 1).min(line_count);
            }
            i += 1;
        }
    }

    fn rebuild_delimiter_cache(&mut self) {
        if let Some(c) = self.code.as_deref_mut() {
            c.cache.clear();
        }
        self.update_delimiter_cache(0, -1);
    }

    /// The region carried into line `l` from the line above (-1 for none).
    fn carried(&self, l: usize) -> i32 {
        let cache = self.code().map_or(&[][..], |c| &c.cache);
        (l > 0)
            .then(|| cache.get(l - 1)?.values().next_back().copied())
            .flatten()
            .unwrap_or(-1)
    }

    fn line_cache(&self, l: usize) -> Vec<(usize, i32)> {
        (self.code())
            .and_then(|c| c.cache.get(l))
            .map(|m| m.iter().map(|(&k, &v)| (k, v)).collect())
            .unwrap_or_default()
    }

    /// Godot's `_is_in_delimiter`: the delimiter of `kind` whose region holds (`l`, `column`);
    /// without a column, the one that covers line `l` whole but for whitespace.
    fn in_delimiter(&self, l: usize, column: Option<usize>, kind: DelimiterKind) -> Option<usize> {
        let code = self.code()?;
        if code.delimiters.is_empty() || l >= code.cache.len() || l >= self.lines.len() {
            return None;
        }
        let is = |v: i32| v != -1 && code.delimiters[v as usize].kind == kind;
        let mut region = self.carried(l);
        let mut in_region = is(region);
        let entries = self.line_cache(l);
        let line = chars_of(self.line(l));
        for (n, &(key, value)) in entries.iter().enumerate() {
            if let Some(col) = column {
                if key > col {
                    break;
                }
                in_region = is(value);
                region = if in_region { value } else { -1 };
                continue;
            }
            if !in_region {
                if !is(value) {
                    break;
                }
                region = value;
                if (0..key.saturating_sub(1)).any(|i| !is_whitespace(line[i])) {
                    return None;
                }
            }
            if code.delimiters[region as usize].line_only {
                return Some(region as usize);
            }
            let mut end_col = key;
            if value != -1 {
                let Some(next) = entries.get(n + 1) else {
                    return Some(region as usize);
                };
                end_col = next.0;
            }
            if line.iter().skip(end_col).any(|&c| !is_whitespace(c)) {
                return None;
            }
            return Some(region as usize);
        }
        in_region.then_some(region as usize)
    }

    /// The string delimiter (an index into [`Self::delimiters`]) whose string holds
    /// (`l`, `column`); without a column, the one making up line `l` but for whitespace
    /// (Godot's `is_in_string`).
    pub fn is_in_string(&self, l: usize, column: Option<usize>) -> Option<usize> {
        self.in_delimiter(l, column, DelimiterKind::String)
    }

    /// Godot's `is_in_comment`, as [`Self::is_in_string`] for comments.
    pub fn is_in_comment(&self, l: usize, column: Option<usize>) -> Option<usize> {
        self.in_delimiter(l, column, DelimiterKind::Comment)
    }

    /// Godot's columns past a line's chars are refused when more than one past its end.
    fn delimiter_query_ok(&self, l: usize, column: usize) -> bool {
        let len = self.line_len(l);
        let size = if len == 0 { 0 } else { len + 1 };
        l < self.lines.len() && column as i64 - 1 <= size as i64
    }

    /// Where the region holding (`l`, `column`) starts: (line, column after its start key);
    /// `None` outside any (Godot's `get_delimiter_start_position`).
    pub fn delimiter_start_position(&self, l: usize, column: usize) -> Option<(usize, usize)> {
        if self.delimiters().is_empty() || !self.delimiter_query_ok(l, column) {
            return None;
        }
        let mut in_region = self.carried(l) != -1;
        let mut x = None;
        for (key, value) in self.line_cache(l) {
            if key > column {
                break;
            }
            in_region = value != -1;
            x = in_region.then_some(key);
        }
        let len = self.line_len(l);
        if let Some(x) = x
            && len > 0
            && x != len + 1
        {
            return Some((l, x));
        }
        if !in_region {
            return None;
        }
        let mut found = None;
        for i in (0..l).rev() {
            let Some(&(key, _)) = self.line_cache(i).last() else {
                continue;
            };
            found = Some((i, key));
            let len = self.line_len(i);
            if len > 0 && key != len + 1 {
                break;
            }
        }
        found
    }

    /// Where the region holding (`l`, `column`) ends: (line, column after its end key);
    /// `None` outside any or when it never ends (Godot's `get_delimiter_end_position`).
    pub fn delimiter_end_position(&self, l: usize, column: usize) -> Option<(usize, usize)> {
        if self.delimiters().is_empty() || !self.delimiter_query_ok(l, column) {
            return None;
        }
        let mut region = self.carried(l);
        let mut x = None;
        for (key, value) in self.line_cache(l) {
            x = (value == -1).then_some(key);
            if key > column {
                break;
            }
            region = value;
        }
        let len = self.line_len(l);
        if region != -1
            && let Some(x) = x
            && (self.delimiters()[region as usize].line_only || x != len + 1)
        {
            return Some((l, x));
        }
        if region == -1 {
            return None;
        }
        for i in l + 1..self.lines.len() {
            let Some(&(key, value)) = self.line_cache(i).first() else {
                continue;
            };
            if value != -1 {
                continue;
            }
            let len = self.line_len(i);
            if len > 0 && key != len + 1 {
                return Some((i, key));
            }
        }
        None
    }

    // Auto brace completion.

    /// The brace pairs (open, close), longest open keys first.
    pub fn brace_pairs(&self) -> &[(String, String)] {
        self.code().map_or(&[], |c| &c.braces)
    }

    /// The close key of open key `open` (Godot's `get_auto_brace_completion_close_key`).
    pub fn brace_close_key(&self, open: &str) -> Option<&str> {
        (self.brace_pairs().iter())
            .find(|(o, _)| o == open)
            .map(|(_, c)| c.as_str())
    }

    /// The first pair whose open key ends at `column` of line `l`.
    pub(super) fn brace_open_at(&self, l: usize, column: usize) -> Option<usize> {
        let line = chars_of(self.line(l));
        let col = column.min(line.len());
        (self.brace_pairs().iter()).position(|(open, _)| {
            let key = chars_of(open);
            col >= key.len() && line[col - key.len()..col] == key[..]
        })
    }

    /// The first pair whose close key starts at `column` of line `l`.
    pub(super) fn brace_close_at(&self, l: usize, column: usize) -> Option<usize> {
        let line = chars_of(self.line(l));
        (self.brace_pairs().iter()).position(|(_, close)| {
            let key = chars_of(close);
            column + key.len() <= line.len() && line[column..column + key.len()] == key[..]
        })
    }

    // Indentation.

    /// The chars after which a new line is indented once more.
    pub fn auto_indent_prefixes(&self) -> &[char] {
        self.code().map_or(&[], |c| &c.indent_prefixes)
    }

    fn indent_text(&self) -> String {
        let o = self.code_options();
        if o.indent_using_spaces {
            " ".repeat(o.indent_size)
        } else {
            "\t".into()
        }
    }

    fn spaces_to_next_right_indent(&self, column: usize) -> usize {
        let n = self.code_options().indent_size;
        n - column % n
    }

    fn spaces_to_next_left_indent(&self, column: usize) -> usize {
        let n = self.code_options().indent_size;
        match column % n {
            0 => n,
            k => k,
        }
    }

    // Hidden lines and folding.

    /// Whether lines may fold (Godot's `line_folding`).
    pub fn is_line_folding_enabled(&self) -> bool {
        self.hiding
    }

    /// Whether line `l` is folded away.
    pub fn is_line_hidden(&self, l: usize) -> bool {
        self.lines.get(l).is_some_and(|l| l.hidden)
    }

    /// The last line that is not hidden (Godot's `get_last_unhidden_line`).
    pub fn last_unhidden_line(&self) -> usize {
        (1..self.lines.len())
            .rev()
            .find(|&l| !self.lines[l].hidden)
            .unwrap_or(0)
    }

    /// How many lines from line `from` it takes to pass `amount` lines that are not hidden
    /// (back while negative), the last counted (Godot's `get_next_visible_line_offset_from`).
    pub fn next_visible_line_offset_from(&self, from: usize, amount: i64) -> usize {
        let want = amount.unsigned_abs() as usize;
        if from >= self.lines.len() || !self.hiding {
            return want;
        }
        let range: Box<dyn Iterator<Item = usize>> = if amount >= 0 {
            Box::new(from..self.lines.len())
        } else {
            Box::new((0..=from).rev())
        };
        let (mut visible, mut total) = (0, 0);
        for l in range {
            total += 1;
            if !self.lines[l].hidden {
                visible += 1;
            }
            if visible >= want {
                break;
            }
        }
        total
    }

    /// The hidden lines, top to bottom.
    pub fn hidden_lines(&self) -> Vec<usize> {
        (0..self.lines.len())
            .filter(|&l| self.lines[l].hidden)
            .collect()
    }

    /// Whether line `l` is folded: shown, with the line after it hidden.
    pub fn is_line_folded(&self, l: usize) -> bool {
        l + 1 < self.lines.len() && !self.lines[l].hidden && self.lines[l + 1].hidden
    }

    /// The folded lines, top to bottom.
    pub fn folded_lines(&self) -> Vec<usize> {
        (0..self.lines.len())
            .filter(|&l| self.is_line_folded(l))
            .collect()
    }

    /// The nearest line at or above `l` that is not hidden (Godot's
    /// `get_folded_line_header`).
    pub fn folded_line_header(&self, l: usize) -> usize {
        let mut l = l.min(self.lines.len() - 1);
        while l > 0 && self.lines[l].hidden {
            l -= 1;
        }
        l
    }

    /// Whether line `l` can fold (Godot's `can_fold_line`): a code region with its end, a
    /// block of whole-line comments or strings, or lines indented deeper below it.
    pub fn can_fold_line(&self, l: usize) -> bool {
        if l >= self.lines.len() || !self.hiding || l + 1 >= self.lines.len() {
            return false;
        }
        if strip(self.line(l)).is_empty() || self.lines[l].hidden || self.is_line_folded(l) {
            return false;
        }
        if self.is_line_code_region_end(l) {
            return false;
        }
        if self.is_line_code_region_start(l) {
            return self.region_end(l).is_some();
        }
        let comment = self.is_in_comment(l, None);
        let string = comment
            .is_none()
            .then(|| self.is_in_string(l, None))
            .flatten();
        let tagged =
            |b: &Self, i: usize| b.is_line_code_region_start(i) || b.is_line_code_region_end(i);
        let same = |b: &Self, i: usize| {
            (string.is_some() && b.is_in_string(i, None).is_some())
                || (comment.is_some() && b.is_in_comment(i, None).is_some() && !tagged(b, i))
        };
        if string.is_some() || comment.is_some() {
            let len = self.line_len(l);
            if self.delimiter_start_position(l, len).map(|p| p.0) != Some(l) {
                return false;
            }
            let Some((end_line, _)) = self.delimiter_end_position(l, len) else {
                // The region runs over the rest of the text.
                return true;
            };
            if end_line == l {
                // A block of one-line regions: from its first line, on at least one more.
                if l > 0 && same(self, l - 1) {
                    return false;
                }
                return same(self, l + 1);
            }
            return (string.is_some() && self.is_in_string(end_line, None).is_some())
                || (comment.is_some() && self.is_in_comment(end_line, None).is_some());
        }
        let indent = self.indent_level(l);
        for i in l + 1..self.lines.len() {
            if self.is_in_string(i, None).is_some()
                || self.is_in_comment(i, None).is_some()
                || strip(self.line(i)).is_empty()
            {
                continue;
            }
            return self.indent_level(i) > indent;
        }
        false
    }

    /// The line ending the code region starting at line `l`, nested regions skipped.
    fn region_end(&self, l: usize) -> Option<usize> {
        let mut level = 0;
        for i in l + 1..self.lines.len() {
            if self.is_line_code_region_end(i) {
                level -= 1;
                if level == -1 {
                    return Some(i);
                }
            }
            if self.is_line_code_region_start(i) {
                level += 1;
            }
        }
        None
    }

    // Code regions.

    /// The region start and end tags (Godot's `region` and `endregion`).
    pub fn code_region_tags(&self) -> (&str, &str) {
        self.code().map_or(("", ""), |c| {
            (c.region_tags.0.as_str(), c.region_tags.1.as_str())
        })
    }

    fn is_region_marker(&self, l: usize, end: bool) -> bool {
        let Some(c) = self.code() else { return false };
        let (start, stop) = &c.region_markers;
        if start.is_empty() || l >= self.lines.len() || self.is_in_string(l, None).is_some() {
            return false;
        }
        let marker = if end { stop } else { start };
        strip(self.line(l)).split_whitespace().next() == Some(marker.as_str())
    }

    /// Whether line `l` starts a code region: its first word is a line comment key and the
    /// start tag (`#region name`).
    pub fn is_line_code_region_start(&self, l: usize) -> bool {
        self.is_region_marker(l, false)
    }

    /// Whether line `l` ends a code region (`#endregion`).
    pub fn is_line_code_region_end(&self, l: usize) -> bool {
        self.is_region_marker(l, true)
    }
}

impl MultilineEdit<'_> {
    fn code_mut(&mut self) -> Option<&mut Code> {
        self.b.code.as_deref_mut()
    }

    /// Turns code editing on (with Godot's CodeEdit defaults) or off.
    pub fn set_code_editing(&mut self, on: bool) {
        if on == self.b.code.is_some() {
            return;
        }
        self.b.code = on.then(|| Box::new(Code::new()));
        self.b.rebuild_delimiter_cache();
    }

    /// Sets the code editing options; an indent size of 0 is refused. The tab size follows
    /// the indent size.
    pub fn set_code_options(&mut self, o: CodeOptions) -> Result<(), String> {
        if o.indent_size == 0 {
            return Err("indent size must be greater than 0".into());
        }
        let Some(c) = self.code_mut() else {
            return Err("the buffer does not edit code".into());
        };
        c.options = o;
        self.b.set_tab_size(o.indent_size)
    }

    // Delimiters.

    /// Adds a delimiter (Godot's `add_string_delimiter` / `add_comment_delimiter`); keys must
    /// be symbols and start keys unique, an empty end key makes it line only.
    pub fn add_delimiter(
        &mut self,
        kind: DelimiterKind,
        start: &str,
        end: &str,
        line_only: bool,
    ) -> Result<(), String> {
        let Some(c) = self.code_mut() else {
            return Err("the buffer does not edit code".into());
        };
        c.add_delimiter(kind, start, end, line_only)?;
        self.b.rebuild_delimiter_cache();
        Ok(())
    }

    /// Removes the delimiter of `kind` starting with `start`.
    pub fn remove_delimiter(&mut self, kind: DelimiterKind, start: &str) {
        let Some(c) = self.code_mut() else { return };
        let Some(i) = c.delimiters.iter().position(|d| d.start == start) else {
            return;
        };
        if c.delimiters[i].kind != kind {
            return;
        }
        c.delimiters.remove(i);
        c.update_region_markers();
        self.b.rebuild_delimiter_cache();
    }

    /// Removes every delimiter of `kind`.
    pub fn clear_delimiters(&mut self, kind: DelimiterKind) {
        let Some(c) = self.code_mut() else { return };
        c.delimiters.retain(|d| d.kind != kind);
        c.update_region_markers();
        self.b.rebuild_delimiter_cache();
    }

    /// Replaces the delimiters of `kind` with `keys` in Godot's property form (`start` or
    /// `start end`; one without an end is line only); invalid ones are skipped.
    pub fn set_delimiters(&mut self, kind: DelimiterKind, keys: &[&str]) {
        let Some(c) = self.code_mut() else { return };
        c.delimiters.retain(|d| d.kind != kind);
        for key in keys.iter().filter(|k| !k.is_empty()) {
            let mut parts = key.split(' ');
            let start = parts.next().unwrap_or("");
            let end = parts.next().unwrap_or("");
            let _ = c.add_delimiter(kind, start, end, end.is_empty());
        }
        c.update_region_markers();
        self.b.rebuild_delimiter_cache();
    }

    // Braces.

    /// Adds a brace pair (Godot's `add_auto_brace_completion_pair`): both keys symbols, open
    /// keys unique.
    pub fn add_brace_pair(&mut self, open: &str, close: &str) -> Result<(), String> {
        match self.code_mut() {
            Some(c) => c.add_brace_pair(open, close),
            None => Err("the buffer does not edit code".into()),
        }
    }

    /// Replaces the brace pairs; invalid ones are skipped.
    pub fn set_brace_pairs(&mut self, pairs: &[(&str, &str)]) {
        let Some(c) = self.code_mut() else { return };
        c.braces.clear();
        for (open, close) in pairs {
            let _ = c.add_brace_pair(open, close);
        }
    }

    // Indentation.

    /// Sets the auto indent prefixes: the first char of each string.
    pub fn set_auto_indent_prefixes(&mut self, prefixes: &[&str]) {
        let Some(c) = self.code_mut() else { return };
        c.indent_prefixes.clear();
        for ch in prefixes.iter().filter_map(|p| p.chars().next()) {
            if !c.indent_prefixes.contains(&ch) {
                c.indent_prefixes.push(ch);
            }
        }
    }

    /// Godot's `do_indent`: indents the selected lines, else inserts an indent at each caret
    /// (spaces up to the next stop).
    pub fn do_indent(&mut self) {
        if !self.b.editable {
            return;
        }
        if self.b.has_selection(None) {
            return self.indent_lines();
        }
        if !self.b.code_options().indent_using_spaces {
            return self.insert_text_at_caret("\t", None);
        }
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        for i in 0..self.b.carets.len() {
            if self.b.ignored.contains(&i) {
                continue;
            }
            let n = self.b.spaces_to_next_right_indent(self.b.carets[i].column);
            if n > 0 {
                self.insert_text_at_caret(&" ".repeat(n), Some(i));
            }
        }
        self.end_multicaret_edit();
        self.end_complex_operation();
    }

    /// Godot's `indent_lines`: one more indent at the start of every line with a caret or
    /// selection (empty lines stay).
    pub fn indent_lines(&mut self) {
        if !self.b.editable {
            return;
        }
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        for [from, to] in self.b.line_ranges_from_carets(false, true) {
            for l in from as usize..=to as usize {
                if self.b.line_len(l) == 0 {
                    continue;
                }
                let text = if self.b.code_options().indent_using_spaces {
                    let first = self.b.first_non_whitespace_column(l);
                    " ".repeat(self.b.spaces_to_next_right_indent(first))
                } else {
                    "\t".into()
                };
                let _ = self.insert_text(&text, l, 0, false, false);
            }
        }
        self.end_multicaret_edit();
        self.end_complex_operation();
    }

    /// Godot's `unindent_lines`: one indent less (a tab, or spaces back to the previous
    /// stop) on every line with a caret or selection.
    pub fn unindent_lines(&mut self) {
        if !self.b.editable {
            return;
        }
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        for [from, to] in self.b.line_ranges_from_carets(false, true) {
            for l in from as usize..=to as usize {
                let line = self.b.line(l);
                let n = if line.starts_with('\t') {
                    1
                } else if line.starts_with(' ') {
                    let first = self.b.first_non_whitespace_column(l);
                    self.b.spaces_to_next_left_indent(first)
                } else {
                    continue;
                };
                let _ = self.remove_text((l, 0), (l, n));
            }
        }
        self.end_multicaret_edit();
        self.end_complex_operation();
    }

    /// Godot's `convert_indent`: the leading whitespace of lines `from` to `to` (all lines
    /// with `None`) as tabs or spaces, as the indent option says; whole-line strings stay.
    /// Carets keep their place on screen. Refuses a range outside the text.
    pub fn convert_indent(&mut self, from: Option<usize>, to: Option<usize>) -> Result<(), String> {
        if !self.b.editable {
            return Ok(());
        }
        let n = self.b.lines.len();
        let (from, to) = (from.unwrap_or(0), to.unwrap_or(n - 1));
        if from >= n || to >= n || to < from {
            return Err(format!("lines {from} to {to} are not within the {n} lines"));
        }
        let o = self.b.code_options();
        let size = o.indent_size;
        let from_char = if o.indent_using_spaces { '\t' } else { ' ' };
        let indent = self.b.indent_text();
        let mut changed = false;
        for l in from..=to {
            if self.b.line_len(l) == 0 || self.b.is_in_string(l, None).is_some() {
                continue;
            }
            let mut line = chars_of(self.b.line(l));
            let (mut j, mut spaces, mut line_changed) = (0i64, 0, false);
            while (j as usize) < line.len() && matches!(line[j as usize], ' ' | '\t') {
                if line[j as usize] != from_char {
                    spaces = 0;
                    j += 1;
                    continue;
                }
                spaces += 1;
                if !o.indent_using_spaces && spaces != size {
                    j += 1;
                    continue;
                }
                line_changed = true;
                if !changed {
                    self.begin_complex_operation();
                    self.begin_multicaret_edit();
                    changed = true;
                }
                // Tabs become `size` spaces; `size` spaces ending at `j` become a tab.
                let keep = if o.indent_using_spaces {
                    j
                } else {
                    j - (size as i64 - 1)
                };
                let mut new: Vec<char> = line[..keep as usize].to_vec();
                new.extend(indent.chars());
                new.extend_from_slice(&line[j as usize + 1..]);
                line = new;
                spaces = 0;
                j += if o.indent_using_spaces {
                    size as i64
                } else {
                    -(size as i64 - 1) + 1
                };
            }
            if line_changed {
                let text: String = line.into_iter().collect();
                self.set_line(l, &text);
            }
        }
        if changed {
            self.merge_overlapping_carets();
            self.end_multicaret_edit();
            self.end_complex_operation();
        }
        Ok(())
    }

    // The editing CodeEdit overrides.

    /// Godot's CodeEdit `_handle_unicode_input_internal`: typing with auto brace completion
    /// (wrapping a selection in a pair, closing an open key, skipping over a close key).
    pub(crate) fn code_unicode_input(&mut self, ch: char, caret: Option<usize>, overtype: bool) {
        self.start_action(EditAction::Typing);
        self.begin_multicaret_edit();
        let s = ch.to_string();
        let mut i = 0;
        while i < self.b.carets.len() {
            if !self.each_caret(caret, i) {
                i += 1;
                continue;
            }
            let had = self.b.carets[i].selected;
            let selected = if had {
                self.b.selected_text(Some(i))
            } else {
                String::new()
            };
            if had {
                self.delete_selection(Some(i));
            }
            if overtype && !had {
                let (l, c) = (self.b.carets[i].line, self.b.carets[i].column);
                if c < self.b.line_len(l) {
                    let _ = self.remove_text((l, c), (l, c + 1));
                }
            }
            if !self.b.code_options().auto_brace_completion {
                self.insert_text_at_caret(&s, Some(i));
                i += 1;
                continue;
            }
            let (cl, cc) = (self.b.carets[i].line, self.b.carets[i].column);
            if had {
                self.insert_text_at_caret(&s, Some(i));
                if let Some(close) = self.b.brace_close_key(&s).map(str::to_string) {
                    self.insert_text_at_caret(&(selected + &close), Some(i));
                    let c = self.b.carets[i].column as i64;
                    self.set_caret_column(c - 1, i);
                }
                i += 1;
                continue;
            }
            let line = chars_of(self.b.line(cl));
            let post = if cc < line.len() {
                self.b.brace_close_at(cl, cc)
            } else {
                None
            };
            let is_string_key = self.b.has_delimiter(DelimiterKind::String, &s);
            let mut offset = 1;
            // After a word a string key opens nothing; before a word no brace closes.
            let after_word = is_string_key && cc > 0 && !is_symbol(line[cc - 1]) && post.is_none();
            if after_word || (cc < line.len() && !is_symbol(line[cc])) {
                self.insert_text_at_caret(&s, Some(i));
            } else if let Some(p) = post
                && self.b.brace_pairs()[p].1.starts_with(ch)
            {
                offset = self.b.brace_pairs()[p].1.chars().count();
            } else if self.b.is_in_comment(cl, Some(cc)).is_some()
                || (self.b.is_in_string(cl, Some(cc)).is_some() && is_string_key)
            {
                self.insert_text_at_caret(&s, Some(i));
            } else {
                self.insert_text_at_caret(&s, Some(i));
                if let Some(p) = self.b.brace_open_at(cl, cc + 1) {
                    let close = self.b.brace_pairs()[p].1.clone();
                    self.insert_text_at_caret(&close, Some(i));
                }
            }
            self.set_caret_column((cc + offset) as i64, i);
            i += 1;
        }
        self.end_multicaret_edit();
        self.end_action();
    }

    /// Godot's CodeEdit `_backspace_internal`: a whole open key (and its close key right
    /// after), spaces back to the previous indent stop, unfolding the line joined into.
    pub(crate) fn code_backspace(&mut self, caret: Option<usize>) {
        if self.b.has_selection(caret) {
            return self.delete_selection(caret);
        }
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        let mut i = 0;
        while i < self.b.carets.len() {
            if !self.each_caret(caret, i) {
                i += 1;
                continue;
            }
            let (to_line, mut to_column) = (self.b.carets[i].line, self.b.carets[i].column);
            if (to_line, to_column) == (0, 0) {
                i += 1;
                continue;
            }
            if to_line > 0 && to_column == 0 && self.b.is_line_hidden(to_line - 1) {
                self.unfold_line(to_line - 1);
            }
            let mut from_line = if to_column > 0 { to_line } else { to_line - 1 };
            let mut from_column = if to_column == 0 {
                self.b.line_len(to_line - 1)
            } else if self.b.mid_grapheme || !self.b.backspace_composite {
                to_column - 1
            } else {
                self.b
                    .previous_composite_character_column(to_line, to_column)
            };
            let o = self.b.code_options();
            if o.auto_brace_completion
                && to_column > 0
                && let Some(p) = self.b.brace_open_at(to_line, to_column)
            {
                let (open, close) = self.b.brace_pairs()[p].clone();
                from_column = to_column - open.chars().count();
                if self.b.brace_close_at(to_line, to_column) == Some(p) {
                    to_column += close.chars().count();
                }
            }
            if o.indent_using_spaces
                && to_column != 0
                && self.b.first_non_whitespace_column(to_line) >= to_column
            {
                from_column = to_column - self.b.spaces_to_next_left_indent(to_column);
                from_line = to_line;
            }
            let _ = self.remove_text((from_line, from_column), (to_line, to_column));
            self.set_caret_line(from_line as i64, -1, i);
            self.set_caret_column(from_column as i64, i);
            i += 1;
        }
        self.end_multicaret_edit();
        self.end_complex_operation();
    }

    /// Godot's CodeEdit `_new_line`: keeps the line's indentation, and with auto indent one
    /// more after a prefix, putting a close key right after the caret on its own line.
    pub(crate) fn code_new_line(&mut self, split: bool, above: bool) {
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        let indent = self.b.indent_text();
        let o = self.b.code_options();
        let mut i = 0;
        while i < self.b.carets.len() {
            if self.b.ignored.contains(&i) {
                i += 1;
                continue;
            }
            let cl = self.b.carets[i].line;
            let line = chars_of(self.b.line(cl));
            let cc = if split {
                self.b.carets[i].column
            } else {
                line.len()
            };
            let mut current = String::new();
            let (mut spaces, mut col) = (0, 0);
            while col < cc {
                match line[col] {
                    '\t' => {
                        current += &indent;
                        spaces = 0;
                    }
                    ' ' => {
                        spaces += 1;
                        if spaces == o.indent_size {
                            current += &indent;
                            spaces = 0;
                        }
                    }
                    _ => break,
                }
                col += 1;
            }
            let mut ins = if above {
                format!("{current}\n")
            } else {
                format!("\n{current}")
            };
            if self.b.is_line_folded(cl) {
                self.unfold_line(cl);
            }
            let mut brace_indent = false;
            if o.auto_indent && !above && cc > 0 && self.b.is_in_comment(cl, None).is_none() {
                let mut prefix = None;
                while col < cc {
                    let c = line[col];
                    if self.b.auto_indent_prefixes().contains(&c)
                        && self.b.is_in_comment(cl, Some(col)).is_none()
                    {
                        prefix = Some(c);
                    } else if prefix.is_some()
                        && !is_whitespace(c)
                        && self.b.is_in_comment(cl, Some(col + 1)).is_none()
                    {
                        // Only whitespace and comments may follow the prefix.
                        prefix = None;
                    }
                    col += 1;
                }
                if let Some(p) = prefix {
                    ins += &indent;
                    let closing = self.b.brace_close_key(&p.to_string()).map(chars_of);
                    let follows =
                        closing.is_some_and(|k| line[cc.min(line.len())..].starts_with(&k));
                    if follows {
                        brace_indent = split;
                        ins = if split {
                            format!("{ins}\n{current}")
                        } else {
                            format!("\n{current}")
                        };
                    }
                }
            }
            if split {
                self.insert_text_at_caret(&ins, Some(i));
            } else {
                let at = if above { 0 } else { self.b.line_len(cl) };
                let _ = self.insert_text(&ins, cl, at, above, above);
                self.deselect(Some(i));
                let to = if above { cl } else { cl + 1 };
                self.set_caret_line(to as i64, -1, i);
                let len = self.b.line_len(to);
                self.set_caret_column(len as i64, i);
            }
            if brace_indent {
                let l = self.b.carets[i].line - 1;
                self.set_caret_line(l as i64, 0, i);
                self.set_caret_column(self.b.line_len(l) as i64, i);
            }
            i += 1;
        }
        self.end_multicaret_edit();
        self.end_complex_operation();
    }

    /// Godot's `duplicate_selection`: a caret's line, or its selection, is inserted again
    /// before itself, so the caret ends on the copy below.
    pub fn duplicate_selection(&mut self) {
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        for i in 0..self.b.carets.len() {
            if self.b.ignored.contains(&i) {
                continue;
            }
            for l in self.b.selection_from(i).0..=self.b.selection_to(i).0 {
                self.unfold_line(l);
            }
            if self.b.carets[i].selected {
                continue;
            }
            let l = self.b.carets[i].line;
            let text = format!("{}\n", self.b.line(l));
            let _ = self.insert_text(&text, l, 0, true, false);
        }
        for i in 0..self.b.carets.len() {
            if self.b.ignored.contains(&i) || !self.b.carets[i].selected {
                continue;
            }
            let text = self.b.selected_text(Some(i));
            let (l, c) = self.b.selection_from(i);
            let _ = self.insert_text(&text, l, c, true, false);
        }
        self.end_multicaret_edit();
        self.end_complex_operation();
    }

    /// Godot's `move_lines_up`: the lines of each caret and selection swap with the line above
    /// them, unfolding what they pass; a selection's last line ending at column 0 stays.
    pub fn move_lines_up(&mut self) {
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        for [from, to] in self.b.line_ranges_from_carets(false, true) {
            let (from, to) = (from as usize, to as usize);
            if from == 0 {
                continue;
            }
            self.unfold_line(from - 1);
            for l in from..=to {
                self.unfold_line(l);
                let _ = self.swap_lines(l - 1, l);
            }
            self.fix_selection_end(to + 1, -1);
        }
        self.end_multicaret_edit();
        self.end_complex_operation();
    }

    /// Godot's `move_lines_down`, [`Self::move_lines_up`] the other way.
    pub fn move_lines_down(&mut self) {
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        // Bottom up, in case ranges are adjacent with the first ending at column 0.
        for [from, to] in self
            .b
            .line_ranges_from_carets(false, true)
            .into_iter()
            .rev()
        {
            let (from, to) = (from as usize, to as usize);
            let last = self.b.lines.len() - 1;
            if to == last || !self.fix_selection_end(to + 1, 1) {
                continue;
            }
            self.unfold_line(to + 1);
            for l in (from..=to).rev() {
                self.unfold_line(l);
                let _ = self.swap_lines(l + 1, l);
            }
        }
        self.end_multicaret_edit();
        self.end_complex_operation();
    }

    /// Moves the end of the first selection ending at column 0 of line `line` (left out of
    /// the moved lines) by `by` lines; false when that end is the last line, which stays.
    fn fix_selection_end(&mut self, line: usize, by: i64) -> bool {
        for i in 0..self.b.carets.len() {
            let to = self.b.selection_to(i);
            if !self.b.carets[i].selected || to != (line, 0) {
                continue;
            }
            if by > 0 && line == self.b.lines.len() - 1 {
                return false;
            }
            if self.b.is_caret_after_selection_origin(i) {
                let l = self.b.carets[i].line as i64 + by;
                self.set_caret_line(l, -1, i);
            } else {
                let l = self.b.carets[i].origin_line as i64 + by;
                self.set_selection_origin_line(l, -1, i);
            }
            break;
        }
        true
    }

    /// Godot's `delete_lines`: removes the lines of each caret and selection (unfolding them)
    /// and deselects; carets on a removed line move down.
    pub fn delete_lines(&mut self) {
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        let mut offset = 0;
        for [from, to] in self.b.line_ranges_from_carets(false, true) {
            // The last line goes alone, so the carets keep their columns.
            let (a, z) = ((from + offset) as usize, (to + offset) as usize);
            self.unfold_line(z);
            let _ = self.remove_line_at(z, true);
            if from != to {
                let _ = self.remove_text((a, 0), (z, 0));
            }
            offset += from - to - 1;
        }
        self.deselect(None);
        self.end_multicaret_edit();
        self.end_complex_operation();
    }

    /// Godot's `duplicate_lines`: each caret's or selection's lines again above themselves.
    pub fn duplicate_lines(&mut self) {
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        let mut offset = 0;
        for [from, to] in self.b.line_ranges_from_carets(false, false) {
            let (a, z) = ((from + offset) as usize, (to + offset) as usize);
            let mut text = String::new();
            for l in a..=z {
                text += self.b.line(l);
                text.push('\n');
                self.unfold_line(l);
            }
            let _ = self.insert_text(&text, a, 0, true, false);
            offset += to - from + 1;
        }
        self.end_multicaret_edit();
        self.end_complex_operation();
    }

    // Folding.

    /// Turns line folding on, or off unfolding every line (Godot's `set_line_folding_enabled`).
    pub fn set_line_folding(&mut self, on: bool) {
        if !on {
            self.unhide_all_lines();
        }
        self.b.hiding = on;
    }

    fn unhide_all_lines(&mut self) {
        for l in &mut self.b.lines {
            l.hidden = false;
        }
    }

    fn set_line_hidden(&mut self, l: usize, hidden: bool) {
        if self.b.hiding || !hidden {
            self.b.lines[l].hidden = hidden;
        }
    }

    /// Hides exactly lines `lines` (past the end ignored), while lines may fold.
    pub fn set_hidden_lines(&mut self, lines: &[usize]) {
        self.unhide_all_lines();
        let n = self.b.lines.len();
        for &l in lines.iter().filter(|&&l| l < n) {
            self.set_line_hidden(l, true);
        }
    }

    /// Godot's `_unhide_carets`: unfolds the lines carets and selection origins are on.
    pub(crate) fn unhide_carets(&mut self) {
        for i in 0..self.b.carets.len() {
            let c = self.b.carets[i].clone();
            if self.b.is_line_hidden(c.line) {
                self.unfold_line(c.line);
            }
            if c.selected && self.b.is_line_hidden(c.origin_line) {
                self.unfold_line(c.origin_line);
            }
        }
    }

    /// Folds line `l` (Godot's `fold_line`): hides what [`MultilineBuffer::can_fold_line`]
    /// says folds into it; carets in there go to its end. Returns whether it folded.
    pub fn fold_line(&mut self, l: usize) -> bool {
        if !self.b.can_fold_line(l) {
            return false;
        }
        let b = &*self.b;
        let last = b.lines.len() - 1;
        let mut end_line = last;
        if b.is_line_code_region_start(l) {
            end_line = b.region_end(l).unwrap_or(last);
        } else {
            let comment = b.is_in_comment(l, None);
            let string = comment.is_none().then(|| b.is_in_string(l, None)).flatten();
            if string.is_some() || comment.is_some() {
                end_line = b
                    .delimiter_end_position(l, b.line_len(l))
                    .map_or(last, |p| p.0);
                if end_line == l {
                    for i in l + 1..=last {
                        if (string.is_some() && b.is_in_string(i, None).is_none())
                            || (comment.is_some() && b.is_in_comment(i, None).is_none())
                        {
                            break;
                        }
                        // A region tag ends a block of comments.
                        if comment.is_some()
                            && (b.is_line_code_region_start(i) || b.is_line_code_region_end(i))
                        {
                            break;
                        }
                        end_line = i;
                    }
                }
            } else {
                let indent = b.indent_level(l);
                for i in l + 1..=last {
                    if strip(b.line(i)).is_empty() {
                        continue;
                    }
                    if b.indent_level(i) > indent {
                        end_line = i;
                        continue;
                    }
                    if b.is_in_string(i, None).is_none() && b.is_in_comment(i, None).is_none() {
                        break;
                    }
                }
            }
        }
        for i in l + 1..=end_line {
            self.set_line_hidden(i, true);
        }
        let (a, z) = (self.b.line_len(l), self.b.line_len(end_line));
        self.collapse_carets((l, a), (end_line, z), true);
        true
    }

    /// Unfolds the fold holding line `l`, a folded line or one of its hidden lines (Godot's
    /// `unfold_line`). Returns whether anything was folded there.
    pub fn unfold_line(&mut self, l: usize) -> bool {
        if l >= self.b.lines.len() || (!self.b.is_line_folded(l) && !self.b.is_line_hidden(l)) {
            return false;
        }
        let mut start = l;
        while start > 0 && !self.b.is_line_folded(start) {
            start -= 1;
        }
        if !self.b.is_line_folded(start) {
            start = l;
        }
        for i in start + 1..self.b.lines.len() {
            if !self.b.lines[i].hidden {
                break;
            }
            self.set_line_hidden(i, false);
        }
        true
    }

    /// Folds every line that can fold, top to bottom.
    pub fn fold_all_lines(&mut self) {
        for l in 0..self.b.lines.len() {
            self.fold_line(l);
        }
    }

    /// Unfolds every line.
    pub fn unfold_all_lines(&mut self) {
        for l in 0..self.b.lines.len() {
            self.unfold_line(l);
        }
    }

    /// Unfolds line `l` when folded, else folds it.
    pub fn toggle_foldable_line(&mut self, l: usize) {
        if self.b.is_line_folded(l) {
            self.unfold_line(l);
        } else {
            self.fold_line(l);
        }
    }

    /// Toggles the fold of each line holding a caret, once per line.
    pub fn toggle_foldable_lines_at_carets(&mut self) {
        self.begin_multicaret_edit();
        let mut previous = None;
        for i in self.b.sorted_carets(false) {
            if self.b.ignored.contains(&i) {
                continue;
            }
            let l = self.b.carets[i].line;
            if previous != Some(l) {
                self.toggle_foldable_line(l);
                previous = Some(l);
            }
        }
        self.end_multicaret_edit();
    }

    // Code regions.

    /// Sets the region start and end tags; equal or empty tags are refused.
    pub fn set_code_region_tags(&mut self, start: &str, end: &str) -> Result<(), String> {
        if start == end {
            return Err("start and end region tags cannot be the same".into());
        }
        if start.is_empty() || end.is_empty() {
            return Err("region tags cannot be empty".into());
        }
        let Some(c) = self.code_mut() else {
            return Err("the buffer does not edit code".into());
        };
        c.region_tags = (start.into(), end.into());
        c.update_region_markers();
        Ok(())
    }

    /// Godot's `create_code_region`: wraps the lines of each selection in a folded region
    /// named [`NEW_CODE_REGION`] and selects the first one's name. Nothing without a selection
    /// or a line comment delimiter.
    pub fn create_code_region(&mut self) {
        let Some(c) = self.b.code() else { return };
        let (start, end) = c.region_markers.clone();
        if !self.b.has_selection(None) || start.is_empty() {
            return;
        }
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        let ranges = self.b.line_ranges_from_carets(true, false);
        let mut offset = 0;
        for &[from, to] in &ranges {
            let (from, to) = (from as usize + offset, to as usize + offset);
            let len = self.b.line_len(to);
            let _ = self.insert_text(&format!("\n{end}"), to, len, true, false);
            let _ = self.insert_line_at(from, &format!("{start} {NEW_CODE_REGION}"));
            self.fold_line(from);
            offset += 2;
        }
        let first = ranges[0][0];
        self.remove_secondary_carets();
        let n = start.chars().count() as i64;
        let name_end = n + NEW_CODE_REGION.chars().count() as i64 + 1;
        self.select((first, n + 1), (first, name_end), 0);
        self.end_multicaret_edit();
        self.end_complex_operation();
    }
}

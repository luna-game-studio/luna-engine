//! Code completion (Godot's CodeEdit completion without its popup): candidates filtered and
//! ordered by the text before the caret, the selected one, and confirming it into the text.

use std::cmp::Ordering;

use super::code::DelimiterKind;
use super::*;

/// [`CompletionOption::kind`] values (Godot's `CodeCompletionKind`).
pub const COMPLETION_KIND_CLASS: u32 = 0;
pub const COMPLETION_KIND_FUNCTION: u32 = 1;
pub const COMPLETION_KIND_SIGNAL: u32 = 2;
pub const COMPLETION_KIND_VARIABLE: u32 = 3;
pub const COMPLETION_KIND_MEMBER: u32 = 4;
pub const COMPLETION_KIND_ENUM: u32 = 5;
pub const COMPLETION_KIND_CONSTANT: u32 = 6;
pub const COMPLETION_KIND_NODE_PATH: u32 = 7;
pub const COMPLETION_KIND_FILE_PATH: u32 = 8;
pub const COMPLETION_KIND_PLAIN_TEXT: u32 = 9;
pub const COMPLETION_KIND_KEYWORD: u32 = 10;

/// [`CompletionOption::location`] values (Godot's `CodeCompletionLocation`); lower is closer.
pub const COMPLETION_LOCATION_LOCAL: i32 = 0;
pub const COMPLETION_LOCATION_PARENT_MASK: i32 = 1 << 8;
pub const COMPLETION_LOCATION_OTHER_USER_CODE: i32 = 1 << 9;
pub const COMPLETION_LOCATION_OTHER: i32 = 1 << 10;

/// A completion candidate: what it shows and inserts, its `COMPLETION_KIND_*` and how close
/// it is defined (`COMPLETION_LOCATION_*`). Filtering sets `source` (its index among the
/// offered candidates) and `matches` (the char ranges of `display` matching the text typed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionOption {
    pub kind: u32,
    pub display: String,
    pub insert: String,
    pub location: i32,
    pub source: usize,
    pub matches: Vec<(usize, usize)>,
}

impl Default for CompletionOption {
    fn default() -> Self {
        CompletionOption {
            kind: COMPLETION_KIND_PLAIN_TEXT,
            display: String::new(),
            insert: String::new(),
            location: COMPLETION_LOCATION_OTHER,
            source: 0,
            matches: Vec::new(),
        }
    }
}

/// A code edit's completion: the chars after which it completes (`prefixes`), the
/// candidates offered last (`sources`), those shown for the text before the caret (`options`,
/// best first), the text they complete (`base`) and the selected one. Inactive once canceled.
#[derive(Clone, Debug, Default)]
pub struct Completion {
    pub prefixes: Vec<char>,
    pub active: bool,
    pub forced: bool,
    pub base: String,
    pub options: Vec<CompletionOption>,
    pub selected: usize,
    pub sources: Vec<CompletionOption>,
}

/// Godot's `String::is_quoted`.
fn is_quoted(s: &str) -> bool {
    ['"', '\'']
        .iter()
        .any(|&q| s.starts_with(q) && s.ends_with(q))
}

/// Godot's `String::unquote`.
fn unquote(s: &str) -> String {
    if !is_quoted(s) {
        return s.into();
    }
    let n = s.chars().count();
    s.chars().skip(1).take(n.saturating_sub(2)).collect()
}

/// Godot's `String::is_numeric`.
fn is_numeric(s: &str) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    !s.is_empty() && s.chars().all(|c| c == '.' || c.is_ascii_digit()) && s.matches('.').count() < 2
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Godot's `naturalnocasecmp_to`: case blind, digit runs by value.
fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let run = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.next_if(char::is_ascii_digit) {
                        s.push(c);
                    }
                    s.trim_start_matches('0').to_string()
                };
                let (x, y) = (run(&mut a), run(&mut b));
                let o = x.len().cmp(&y.len()).then(x.cmp(&y));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(x), Some(y)) => {
                let o = x.to_uppercase().cmp(y.to_uppercase());
                if o != Ordering::Equal {
                    return o;
                }
                a.next();
                b.next();
            }
        }
    }
}

/// Godot's `get_option_characteristics`: what ranks a match, lower first.
fn characteristics(o: &CompletionOption, base: &str) -> Vec<i64> {
    if base.is_empty() {
        return vec![o.location as i64];
    }
    let display: Vec<char> = o.display.chars().collect();
    let mut typed = base.chars();
    let mut bad_case = 0;
    for &(at, len) in &o.matches {
        for c in &display[at..at + len] {
            bad_case += (Some(*c) != typed.next()) as i64;
        }
    }
    let first = o.matches[0].0 as i64;
    vec![
        o.matches.len() as i64,
        (first != 0) as i64,
        bad_case,
        o.location as i64,
        first,
    ]
}

/// Godot's `CodeCompletionOptionCompare`.
fn compare(l: &CompletionOption, r: &CompletionOption, base: &str) -> Ordering {
    let o = characteristics(l, base).cmp(&characteristics(r, base));
    if o != Ordering::Equal {
        return o;
    }
    for (a, b) in l.matches.iter().zip(&r.matches) {
        let o = a.0.cmp(&b.0).then(b.1.cmp(&a.1));
        if o != Ordering::Equal {
            return o;
        }
    }
    natural(&l.display, &r.display)
}

/// The best way `base` matches `o.display` as a subsequence (case blind), as char ranges;
/// `None` when it does not.
fn best_match(o: &CompletionOption, base: &str) -> Option<Vec<(usize, usize)>> {
    let target: Vec<char> = o.display.chars().map(lower).collect();
    let typed: Vec<char> = base.chars().map(lower).collect();
    // Godot looks only at the first occurrences in long candidates.
    let long = target.len() >= 50;
    let mut all: Vec<Vec<(usize, usize)>> = (0..target.len())
        .filter(|&i| target[i] == typed[0])
        .map(|i| vec![(i, 1)])
        .collect();
    for (i, &c) in typed.iter().enumerate().skip(1) {
        if all.is_empty() {
            break;
        }
        let occurrences: Vec<usize> = if long {
            target.iter().position(|&t| t == c).into_iter().collect()
        } else {
            (i..target.len()).filter(|&j| target[j] == c).collect()
        };
        let mut next = Vec::new();
        for m in &all {
            let (at, len) = *m.last().unwrap();
            let after = at + len;
            if target.get(after) == Some(&c) {
                let mut grown = m.clone();
                grown.last_mut().unwrap().1 += 1;
                next.push(grown);
                if long {
                    continue;
                }
            }
            for &j in occurrences.iter().filter(|&&j| j > after) {
                let mut split = m.clone();
                split.push((j, 1));
                next.push(split);
            }
        }
        all = next;
    }
    let mut best: Option<CompletionOption> = None;
    for matches in all {
        let candidate = CompletionOption {
            matches,
            ..o.clone()
        };
        if best
            .as_ref()
            .is_none_or(|b| compare(&candidate, b, base) == Ordering::Less)
        {
            best = Some(candidate);
        }
    }
    best.map(|b| b.matches)
}

impl Completion {
    /// The selected option while active (Godot's `get_code_completion_selected_index`).
    pub fn selected_index(&self) -> Option<usize> {
        self.active.then_some(self.selected)
    }

    /// Selects option `i` while active; false (and nothing) past the last.
    pub fn select(&mut self, i: usize) -> bool {
        let ok = self.active && i < self.options.len();
        if ok {
            self.selected = i;
        }
        ok
    }

    /// Closes the completion (Godot's `cancel_code_completion`); the options stay for the
    /// next update to compare with.
    pub fn cancel(&mut self) {
        self.active = false;
        self.forced = false;
    }

    /// Takes `sources` as the candidates and filters them (Godot's
    /// `update_code_completion_options`); `forced` completes even right after `(`.
    pub fn update(&mut self, b: &MultilineBuffer, sources: Vec<CompletionOption>, forced: bool) {
        self.forced = forced;
        self.sources = sources;
        self.filter(b);
    }

    /// Godot's `request_code_completion`: whether to ask for candidates at the main caret.
    /// Always when `force` unless the shown options are all paths or all signals; else after
    /// a word char, inside a string, or after a prefix (maybe and one space).
    pub fn should_request(&self, b: &MultilineBuffer, force: bool) -> bool {
        let prefixes = &self.prefixes;
        if self.active && !self.options.is_empty() {
            let kind = self.options[0].kind;
            let quoted = [
                COMPLETION_KIND_FILE_PATH,
                COMPLETION_KIND_NODE_PATH,
                COMPLETION_KIND_SIGNAL,
            ];
            if quoted.contains(&kind) && self.options.iter().all(|o| o.kind == kind) {
                return false;
            }
        }
        if force {
            return true;
        }
        let l = b.caret_line(0);
        let line: Vec<char> = b.line(l).chars().collect();
        let ofs = b.caret_column(0).min(line.len());
        (ofs > 0
            && (b.is_in_string(l, Some(ofs)).is_some()
                || !is_symbol(line[ofs - 1])
                || prefixes.contains(&line[ofs - 1])))
            || (ofs > 1 && line[ofs - 1] == ' ' && prefixes.contains(&line[ofs - 2]))
    }

    /// Godot's `_filter_code_completion_candidates_impl`: the candidates matching the word or
    /// string before the main caret, best first, or canceled when there is nothing to complete.
    pub fn filter(&mut self, b: &MultilineBuffer) {
        let cl = b.caret_line(0);
        let col = b.caret_column(0);
        let line: Vec<char> = b.line(cl).chars().collect();
        if col > 0 && line[col - 1] == '(' && !self.forced {
            return self.cancel();
        }
        let in_string = b.is_in_string(cl, Some(col));
        let mut first_quote = None;
        if in_string.is_some() {
            first_quote = b
                .delimiter_start_position(cl, col)
                .filter(|p| p.0 == cl)
                .map(|p| p.1);
        } else if col > 0 && b.is_in_string(cl, Some(col - 1)).is_some() {
            first_quote = Some(col - 1);
        }
        let mut cofs = col;
        let mut base = String::new();
        let mut prev_is_word = false;
        if col > 0 && in_string.is_none() && first_quote == Some(cofs - 1) {
            // At the close of a string.
            return self.cancel();
        } else if let (Some(d), Some(q)) = (in_string, first_quote) {
            let key = b.delimiters()[d].start.chars().count();
            base = line[q.saturating_sub(key)..cofs].iter().collect();
        } else if cofs > 0 && line[cofs - 1] == ' ' {
            let mut ofs = cofs - 1;
            while ofs > 0 && line[ofs] == ' ' {
                ofs -= 1;
            }
            prev_is_word = !is_symbol(line[ofs]);
        } else {
            let start = cofs;
            while cofs > 0
                && line[cofs - 1] > ' '
                && (line[cofs - 1] == '/' || !is_symbol(line[cofs - 1]))
            {
                cofs -= 1;
            }
            base = line[cofs..start].iter().collect();
        }
        let p = &self.prefixes;
        let prev_is_prefix = (cofs > 0 && p.contains(&line[cofs - 1]))
            || (cofs > 1 && line[cofs - 1] == ' ' && p.contains(&line[cofs - 2]));
        if !prev_is_word && base.is_empty() && (cofs == 0 || !prev_is_prefix) {
            return self.cancel();
        }
        if is_numeric(&base) {
            return self.cancel();
        }
        let single_quote = in_string.is_some()
            && first_quote.is_some_and(|q| q > 0)
            && b.delimiters()[in_string.unwrap()].start == "'";
        let mut shown = Vec::new();
        for (i, o) in self.sources.iter_mut().enumerate() {
            o.source = i;
            o.matches.clear();
            if single_quote && is_quoted(&o.display) {
                o.display = format!("'{}'", unquote(&o.display));
            }
            if in_string.is_some() {
                // A literal before the quotes (`&"name"`) stays in front of them.
                let mut literal = String::new();
                let rest: String = o.insert.chars().skip(1).collect();
                if is_quoted(&rest) {
                    literal = o.display.chars().take(1).collect();
                    o.display = o.display.chars().skip(1).collect();
                    o.insert = rest;
                }
                let q = if single_quote { '\'' } else { '"' };
                o.display = format!("{literal}{q}{}{q}", unquote(&o.display));
                o.insert = format!("{literal}{q}{}{q}", unquote(&o.insert));
            }
            if o.display.is_empty() {
                continue;
            }
            if base.is_empty() {
                shown.push(o.clone());
                continue;
            }
            if let Some(matches) = best_match(o, &base) {
                o.matches = matches;
                shown.push(o.clone());
            }
        }
        if shown.is_empty() || (shown.len() == 1 && shown[0].display == base) {
            // Nothing to complete, or a perfect match.
            return self.cancel();
        }
        shown.sort_by(|l, r| compare(l, r, &base));
        if self.should_reset(&shown) {
            self.selected = 0;
        }
        self.options = shown;
        self.base = base;
        self.active = true;
    }

    /// Godot's `_should_reset_selected_option_for_new_options`: when an option up to the
    /// selected one changed.
    fn should_reset(&self, new: &[CompletionOption]) -> bool {
        if self.selected >= new.len() {
            return true;
        }
        for (i, (old, new)) in self.options.iter().zip(new).enumerate() {
            if i > self.selected {
                return false;
            }
            if old.display != new.display {
                return true;
            }
        }
        false
    }
}

impl MultilineBuffer {
    /// The text with U+FFFF at (`line`, `column`) (Godot's `get_text_with_cursor_char`; at the
    /// main caret, `get_text_for_code_completion`).
    pub fn text_with_cursor_char(&self, line: usize, column: usize) -> String {
        let mut out = String::new();
        for l in 0..self.lines.len() {
            let text = self.line(l);
            if l == line && column <= self.line_len(l) {
                let b = byte(text, column);
                out.push_str(&text[..b]);
                out.push('\u{ffff}');
                out.push_str(&text[b..]);
            } else {
                out.push_str(text);
            }
            if l + 1 < self.lines.len() {
                out.push('\n');
            }
        }
        out
    }

    /// The symbol at (`line`, `column`) to look up (Godot's `get_lookup_word`): a one-line
    /// string's contents (it may be a path), else the word there.
    pub fn lookup_word(&self, line: usize, column: usize) -> String {
        if line >= self.lines.len() {
            return String::new();
        }
        if self.is_in_string(line, Some(column)).is_some()
            && let (Some(s), Some(e)) = (
                self.delimiter_start_position(line, column),
                self.delimiter_end_position(line, column),
            )
            && s.0 == e.0
        {
            return chars(self.line(s.0), s.1..(e.1 - 1).max(s.1)).into();
        }
        (self.word_breaks(line).into_iter())
            .find(|r| r.start <= column && column <= r.end)
            .map_or(String::new(), |r| chars(self.line(line), r).into())
    }
}

impl MultilineEdit<'_> {
    /// Godot's `confirm_code_completion`: inserts the selected option at each caret over the
    /// text typed so far, replacing the rest of the word or string with `replace`, else
    /// merging with what follows; then merges close keys and brace pairs around it and
    /// cancels `c`. Returns the last char inserted at the main caret (a completion prefix there
    /// asks again); `None` and nothing while not editable or inactive.
    pub fn confirm_completion(&mut self, c: &mut Completion, replace: bool) -> Option<char> {
        if !self.b.editable || !c.active {
            return None;
        }
        let option = c.options.get(c.selected)?.clone();
        let insert: Vec<char> = option.insert.chars().collect();
        let base_len = c.base.chars().count();
        let mut last_main = None;
        self.begin_complex_operation();
        self.begin_multicaret_edit();
        for i in 0..self.b.carets.len() {
            if self.b.ignored.contains(&i) {
                continue;
            }
            let cl = self.b.carets[i].line;
            let col = self.b.carets[i].column;
            let line: Vec<char> = self.b.line(cl).chars().collect();
            let start = col.saturating_sub(base_len);
            if replace {
                let (mut end_line, mut end) = (cl, col);
                let mut merge = true;
                if self.b.is_in_string(cl, Some(col)).is_some()
                    && let Some((l, x)) = self.b.delimiter_end_position(cl, col)
                {
                    merge = false;
                    (end_line, end) = (l, x - 1);
                }
                if merge {
                    while end < line.len() && !is_symbol(line[end]) {
                        end += 1;
                    }
                }
                let _ = self.remove_text((cl, start), (end_line, end));
                self.insert_text_at_caret(&option.insert, Some(i));
            } else {
                let (mut at, mut matching) = (col, base_len);
                while matching <= insert.len()
                    && at < line.len()
                    && insert.get(matching) == Some(&line[at])
                {
                    at += 1;
                    matching += 1;
                }
                let _ = self.remove_text((cl, start), (cl, col));
                let head: String = insert.iter().take(base_len).collect();
                self.insert_text_at_caret(&head, Some(i));
                self.set_caret_column(at as i64, i);
                let tail: String = insert.iter().skip(matching).collect();
                self.insert_text_at_caret(&tail, Some(i));
            }
            // Merge symbols such as strings and brackets.
            let cl = self.b.carets[i].line;
            let col = self.b.carets[i].column;
            let len = self.b.line_len(cl);
            let next = self.b.line(cl).chars().nth(col);
            let last = insert.last().copied();
            if i == 0 {
                last_main = last;
            }
            let last_display = option.display.chars().last();
            let matches = next.is_some() && (last == next || last_display == next);
            let pre = (col > 0).then(|| self.b.brace_open_at(cl, col)).flatten();
            let post = (col < len)
                .then(|| self.b.brace_close_at(cl, col))
                .flatten();
            let string_key =
                last.is_some_and(|k| (self.b).has_delimiter(DelimiterKind::String, &k.to_string()));
            if string_key {
                // Strings do not nest like brackets: no second close key.
                if post.is_some() && matches {
                    let _ = self.remove_text((cl, col), (cl, col + 1));
                }
            } else if pre.is_some() && pre != post && matches {
                let _ = self.remove_text((cl, col), (cl, col + 1));
            } else if let Some(p) = pre
                && self.b.code_options().auto_brace_completion
            {
                let close = self.b.brace_pairs()[p].1.clone();
                self.insert_text_at_caret(&close, Some(i));
                let back = self.b.carets[i].column - close.chars().count();
                self.set_caret_column(back as i64, i);
            }
            let col = self.b.carets[i].column;
            if pre.is_none() && post.is_none() && col > 0 && col < self.b.line_len(cl) {
                let open = self.b.brace_open_at(cl, col + 1);
                if open.is_some() && open == self.b.brace_close_at(cl, col - 1) {
                    let _ = self.remove_text((cl, col - 2), (cl, col));
                    let col = self.b.carets[i].column;
                    let step = if self.b.brace_close_at(cl, col + 1) != open {
                        1
                    } else {
                        2
                    };
                    self.set_caret_column((col + step) as i64, i);
                }
            }
        }
        self.end_multicaret_edit();
        self.end_complex_operation();
        c.cancel();
        last_main
    }
}

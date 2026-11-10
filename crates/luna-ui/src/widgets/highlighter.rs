//! Highlighters (Godot's SyntaxHighlighter and CodeHighlighter): what colours a text edit's
//! text.
//!
//! A text edit is coloured as its `luna-ui::highlights` blob says, whoever writes it: that blob
//! is the highlighter framework, and any module may keep it up to date for its own language.
//! `luna.ui` keeps it for text edits with [`UiCodeHighlighter`], Godot's CodeHighlighter: its
//! colours plus the keywords, member keywords and colour regions of the node's
//! `luna-ui::highlight_rules` blob, coloured by [`CodeHighlighter::highlight`] whenever the
//! text, the rules or the colours change.

use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};

use luna_ecs::{Entity, Registry, component};

use super::text_edit::{self, HIGHLIGHTS_BLOB};
use crate::style::{DATA_COLOR, value};
use crate::text::TEXT_BLOB;

/// Blob of a code highlighter's rules (UTF-8), one per line: `keyword R G B A word...` and
/// `member R G B A word...` colour words (member keywords not right after a `.`),
/// `region R G B A start [end]` colours from a start key to its end key (to the line's end
/// without one), `line_region` the same but never past the line's end. Keys are symbols.
pub const HIGHLIGHT_RULES_BLOB: &str = "luna-ui::highlight_rules";

/// Godot's `Color()`: a keyword of this colour is no keyword.
const NONE: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

component! {
    /// On a text edit: its text is coloured as Godot's CodeHighlighter does, with these
    /// colours for numbers, symbols, function names (words before `(`) and member variables
    /// (words after `.`), numbers taking a `u` suffix while `uint_suffix`, and the rules of
    /// the `luna-ui::highlight_rules` blob; the rest in the text edit's `font_color`.
    pub struct UiCodeHighlighter {
        #[color(srgb)] pub number_color: [f32; 4],
        #[color(srgb)] pub symbol_color: [f32; 4],
        #[color(srgb)] pub function_color: [f32; 4],
        #[color(srgb)] pub member_variable_color: [f32; 4],
        pub uint_suffix: bool,
    }
}

impl Default for UiCodeHighlighter {
    fn default() -> Self {
        UiCodeHighlighter {
            number_color: NONE,
            symbol_color: NONE,
            function_color: NONE,
            member_variable_color: NONE,
            uint_suffix: false,
        }
    }
}

/// A colour region: from its start key to its end key, or to the line's end when `line_only`.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorRegion {
    pub start: String,
    pub end: String,
    pub color: [f32; 4],
    pub line_only: bool,
}

/// Godot's CodeHighlighter: how it colours text.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeHighlighter {
    pub font_color: [f32; 4],
    pub number_color: [f32; 4],
    pub symbol_color: [f32; 4],
    pub function_color: [f32; 4],
    pub member_color: [f32; 4],
    pub uint_suffix: bool,
    pub keywords: HashMap<String, [f32; 4]>,
    pub member_keywords: HashMap<String, [f32; 4]>,
    /// Longest start keys first.
    regions: Vec<ColorRegion>,
}

impl Default for CodeHighlighter {
    fn default() -> Self {
        CodeHighlighter {
            font_color: NONE,
            number_color: NONE,
            symbol_color: NONE,
            function_color: NONE,
            member_color: NONE,
            uint_suffix: false,
            keywords: HashMap::new(),
            member_keywords: HashMap::new(),
            regions: Vec::new(),
        }
    }
}

/// Godot's `is_symbol`: ASCII punctuation but `_`, and tab or space.
fn is_symbol(c: char) -> bool {
    c != '_' && matches!(c, '!'..='/' | ':'..='@' | '['..='`' | '{'..='~' | '\t' | ' ')
}

impl CodeHighlighter {
    /// The colour regions, longest start keys first.
    pub fn regions(&self) -> &[ColorRegion] {
        &self.regions
    }

    /// Godot's `add_color_region`: keys must be symbols and start keys unique; an empty end key
    /// makes it line only.
    pub fn add_color_region(
        &mut self,
        start: &str,
        end: &str,
        color: [f32; 4],
        line_only: bool,
    ) -> Result<(), String> {
        if !start.chars().all(is_symbol) {
            return Err("color regions must start with a symbol".into());
        }
        if !end.chars().all(is_symbol) {
            return Err("color regions must end with a symbol".into());
        }
        if self.regions.iter().any(|r| r.start == start) {
            return Err(format!(
                "color region with start key '{start}' already exists"
            ));
        }
        let n = start.chars().count();
        let at = (self.regions.iter())
            .filter(|r| n < r.start.chars().count())
            .count();
        let region = ColorRegion {
            start: start.into(),
            end: end.into(),
            color,
            line_only: line_only || end.is_empty(),
        };
        self.regions.insert(at, region);
        Ok(())
    }

    /// A highlighter with `h`'s colours, text in `font_color`, and the rules of a
    /// `luna-ui::highlight_rules` blob (lines that are no rule are skipped).
    pub fn from_rules(h: &UiCodeHighlighter, font_color: [f32; 4], rules: &str) -> Self {
        let mut out = CodeHighlighter {
            font_color,
            number_color: h.number_color,
            symbol_color: h.symbol_color,
            function_color: h.function_color,
            member_color: h.member_variable_color,
            uint_suffix: h.uint_suffix,
            ..CodeHighlighter::default()
        };
        for line in rules.lines() {
            let mut words = line.split_whitespace();
            let kind = words.next().unwrap_or("");
            let rgba: Vec<f32> = words
                .by_ref()
                .take(4)
                .filter_map(|w| w.parse().ok())
                .collect();
            let Ok(color) = <[f32; 4]>::try_from(rgba) else {
                continue;
            };
            let rest: Vec<&str> = words.collect();
            match kind {
                "keyword" | "member" => {
                    let map = if kind == "keyword" {
                        &mut out.keywords
                    } else {
                        &mut out.member_keywords
                    };
                    map.extend(rest.iter().map(|w| (w.to_string(), color)));
                }
                "region" | "line_region" => {
                    if let Some(start) = rest.first() {
                        let end = rest.get(1).copied().unwrap_or("");
                        let _ = out.add_color_region(start, end, color, kind == "line_region");
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// The colours of `text` (lines split at `\n`): (line, column, colour) where each colour
    /// starts, in order (Godot's `get_line_syntax_highlighting` for every line).
    pub fn highlight(&self, text: &str) -> Vec<(usize, usize, [f32; 4])> {
        let mut region = None;
        let mut out = Vec::new();
        for (l, line) in text.split('\n').enumerate() {
            let chars: Vec<char> = line.chars().collect();
            let (colors, carried) = self.line(&chars, region);
            region = carried;
            out.extend(colors.into_iter().map(|(c, color)| (l, c, color)));
        }
        out
    }

    /// Godot's `_get_line_syntax_highlighting_impl` on line `s`, inside colour region
    /// `in_region` from the line above: the colours by column and the region still open at
    /// the line's end.
    fn line(
        &self,
        s: &[char],
        mut in_region: Option<usize>,
    ) -> (BTreeMap<usize, [f32; 4]>, Option<usize>) {
        let mut map = BTreeMap::new();
        let n = s.len();
        let at = |k: usize| s.get(k).copied().unwrap_or('\0');
        let mut carried = if n == 0 { in_region } else { None };
        let (mut prev_is_char, mut prev_is_number) = (false, false);
        let (mut in_keyword, mut in_word, mut is_hex) = (false, false, false);
        let (mut in_function_name, mut in_member_variable) = (false, false);
        let (mut keyword_color, mut prev_color) = (NONE, NONE);
        let mut j = 0;
        while j < n {
            let c = s[j];
            let mut is_char = !is_symbol(c);
            let mut is_a_symbol = is_symbol(c);
            let mut is_number = c.is_ascii_digit();

            if is_a_symbol || in_region.is_some() {
                let mut from = j;
                if in_region.is_none() {
                    while from < n && s[from] == '\\' {
                        from += 2;
                    }
                }
                if from < n {
                    if in_region.is_none() {
                        for (i, r) in self.regions.iter().enumerate() {
                            let start: Vec<char> = r.start.chars().collect();
                            let end_len = r.end.chars().count();
                            if n - from < start.len() || s[from..from + start.len()] != start[..] {
                                continue;
                            }
                            in_region = Some(i);
                            from += start.len();
                            if end_len == 0 || r.line_only || from + end_len > n {
                                let quote = r.start == "\"" || r.start == "'";
                                // A string with a `\` left goes on, to colour the escapes.
                                if from + end_len > n && quote && s[from..].contains(&'\\') {
                                    break;
                                }
                                prev_color = r.color;
                                map.insert(j, r.color);
                                j = n;
                                if !r.line_only {
                                    carried = Some(i);
                                }
                            }
                            break;
                        }
                        if j == n {
                            continue;
                        }
                    }
                    if let Some(i) = in_region {
                        let r = &self.regions[i];
                        let is_string = r.start == "\"" || r.start == "'";
                        prev_color = r.color;
                        map.insert(j, r.color);
                        let end: Vec<char> = r.end.chars().collect();
                        let mut found = false;
                        while from < n {
                            if n - from < end.len() && (!is_string || !s[from..].contains(&'\\')) {
                                break;
                            }
                            if !is_symbol(s[from]) {
                                from += 1;
                                continue;
                            }
                            if s[from] == '\\' {
                                if is_string {
                                    map.insert(from, self.symbol_color);
                                }
                                from += 1;
                                if is_string {
                                    prev_color = r.color;
                                    map.insert(from + 1, r.color);
                                }
                                from += 1;
                                continue;
                            }
                            if (0..end.len()).all(|k| at(from + k) == end[k]) {
                                found = true;
                                break;
                            }
                            from += 1;
                        }
                        j = from + end.len();
                        if !found {
                            carried = in_region;
                        }
                        in_region = None;
                        prev_is_char = false;
                        prev_is_number = false;
                        continue;
                    }
                }
            }

            // Hex digits after `0x`.
            if is_hex && (c.is_ascii_hexdigit() || is_number) {
                is_number = true;
            } else {
                is_hex = false;
            }
            // A dot, `x`, `_`, `f` or exponent inside a number (and a `u` suffix).
            let in_number = matches!(c, '.' | 'x' | 'X' | '_' | 'f' | 'e' | 'E')
                || (self.uint_suffix && c == 'u');
            if in_number && !in_word && prev_is_number && !is_number {
                is_number = true;
                is_a_symbol = false;
                is_char = false;
                if (c == 'x' || c == 'X') && at(j.wrapping_sub(1)) == '0' {
                    is_hex = true;
                }
            }
            if !in_word && (c.is_ascii_alphabetic() || c == '_') && !is_number {
                in_word = true;
            }
            if (in_keyword || in_word) && !is_hex {
                is_number = false;
            }
            if is_a_symbol && c != '.' && in_word {
                in_word = false;
            }
            if !is_char {
                in_keyword = false;
            }
            if !in_keyword && is_char && !prev_is_char {
                let to = (j..n).find(|&k| is_symbol(s[k])).unwrap_or(n);
                let word: String = s[j..to].iter().collect();
                let mut col = NONE;
                if let Some(&k) = self.keywords.get(&word) {
                    col = k;
                } else if let Some(&k) = self.member_keywords.get(&word) {
                    col = k;
                    // Member keywords after a `.` are members, not keywords.
                    let before = (0..j).rev().map(|k| s[k]).find(|&c| c == '.' || c > ' ');
                    if before == Some('.') {
                        col = NONE;
                    }
                }
                if col != NONE {
                    in_keyword = true;
                    keyword_color = col;
                }
            }
            if !in_function_name && in_word && !in_keyword {
                let mut k = j;
                while k < n && !is_symbol(s[k]) {
                    k += 1;
                }
                while k < n && (s[k] == '\t' || s[k] == ' ') {
                    k += 1;
                }
                if at(k) == '(' {
                    in_function_name = true;
                }
            }
            if !in_function_name && !in_member_variable && !in_keyword && !is_number && in_word {
                let mut k = j;
                while k > 0 && !is_symbol(s[k]) {
                    k -= 1;
                }
                if s[k] == '.' {
                    in_member_variable = true;
                }
            }
            if is_a_symbol {
                in_function_name = false;
                in_member_variable = false;
            }
            let color = if in_keyword {
                keyword_color
            } else if in_member_variable {
                self.member_color
            } else if in_function_name {
                self.function_color
            } else if is_a_symbol {
                self.symbol_color
            } else if is_number {
                self.number_color
            } else {
                self.font_color
            };
            prev_is_char = is_char;
            prev_is_number = is_number;
            if color != prev_color {
                prev_color = color;
                map.insert(j, color);
            }
            j += 1;
        }
        (map, carried)
    }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiCodeHighlighter>();
    registry.register_blob(HIGHLIGHT_RULES_BLOB);
}

fn blob<'w>(registry: &'w Registry, e: Entity, name: &str) -> &'w [u8] {
    (registry.blob_id(name).and_then(|id| registry.blob(e, id))).unwrap_or_default()
}

/// Each frame: colours text edit `e` with its code highlighter when its text, rules or
/// colours changed.
pub(crate) fn tick(registry: &mut Registry, e: Entity) {
    let Some(&h) = registry.get::<UiCodeHighlighter>(e) else {
        return;
    };
    let font = value(registry, e, DATA_COLOR, "font_color").color();
    let (text, rules) = (
        blob(registry, e, TEXT_BLOB),
        blob(registry, e, HIGHLIGHT_RULES_BLOB),
    );
    let mut hash = std::hash::DefaultHasher::new();
    (text, rules, format!("{h:?}{font:?}")).hash(&mut hash);
    let key = hash.finish();
    if text_edit::state(registry, e, |s| s.code.highlight) == Some(key) {
        return;
    }
    let rules = String::from_utf8_lossy(rules).into_owned();
    let text = String::from_utf8_lossy(text).into_owned();
    let colors = CodeHighlighter::from_rules(&h, font, &rules).highlight(&text);
    let mut bytes = Vec::with_capacity(colors.len() * 24);
    for (l, c, rgba) in colors {
        let words = [l as u32, c as u32]
            .into_iter()
            .chain(rgba.map(f32::to_bits));
        bytes.extend(words.flat_map(u32::to_le_bytes));
    }
    let id = registry.register_blob(HIGHLIGHTS_BLOB);
    registry.set_blob(e, id, bytes);
    text_edit::area_mut(registry, e, |a| a.state.code.highlight = key);
}

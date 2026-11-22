//! Edits of a source's text by span: replacements and insertions applied in one pass, which
//! give the new text and the map from its positions back to the source's. Text outside every
//! edit is copied byte for byte, comments included.

/// Replacements and insertions in a source's text, by byte span.
#[derive(Default)]
pub(crate) struct Edits {
    /// `(start, end, text)`: `start == end` inserts. Insertions at one place keep their order
    /// and go before a replacement that starts there.
    list: Vec<(u32, u32, String)>,
}

impl Edits {
    /// Replaces the text from `start` to `end` with `text`.
    pub(crate) fn replace(&mut self, start: u32, end: u32, text: impl Into<String>) {
        self.list.push((start, end, text.into()));
    }

    /// Inserts `text` at `at`, after what an earlier edit inserted there.
    pub(crate) fn insert(&mut self, at: u32, text: impl Into<String>) {
        self.replace(at, at, text);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// `source` with the edits applied. An edit that starts inside an earlier one's span is
    /// dropped: edits of one rewrite never overlap.
    pub(crate) fn apply(mut self, source: &str) -> Edited {
        self.list.sort_by_key(|e| (e.0, e.0 != e.1));
        let extra: usize = self.list.iter().map(|e| e.2.len()).sum();
        let mut code = String::with_capacity(source.len() + extra);
        let mut pieces = Vec::with_capacity(self.list.len());
        let mut at = 0;
        for (start, end, text) in self.list {
            let (start, end) = (start as usize, end as usize);
            if start < at {
                debug_assert!(false, "an edit at {start} overlaps the one before it");
                continue;
            }
            code.push_str(&source[at..start]);
            let from = code.len();
            code.push_str(&text);
            pieces.push([start, end, from, code.len()]);
            at = end;
        }
        code.push_str(&source[at..]);
        Edited {
            map: EditMap {
                source: Lines::new(source),
                code: Lines::new(&code),
                pieces,
            },
            code,
        }
    }
}

/// A source after its edits.
#[derive(Clone)]
pub(crate) struct Edited {
    pub(crate) code: String,
    pub(crate) map: EditMap,
}

/// Positions in an edited text back to its source: each unchanged run to itself, each edit's
/// text to the start of what it replaced.
#[derive(Clone, Debug)]
pub(crate) struct EditMap {
    source: Lines,
    code: Lines,
    /// Per edit: its start and end in the source, then in the code.
    pieces: Vec<[usize; 4]>,
}

impl EditMap {
    /// The position in the source of `line`, `col` (both from 1, the column in characters)
    /// of the edited text.
    pub(crate) fn position(&self, line: u32, col: u32) -> Option<(u32, u32)> {
        let at = self.code.offset(line, col)?;
        let source = match self.pieces.iter().rev().find(|e| e[2] <= at) {
            None => at,
            Some(&[start, _, _, to]) if at < to => start,
            Some(&[_, end, _, to]) => end + (at - to),
        };
        Some(self.source.line_col(source))
    }
}

/// A text with where its lines start, to turn byte offsets into lines and columns.
#[derive(Clone, Debug)]
struct Lines {
    text: String,
    starts: Vec<usize>,
}

impl Lines {
    fn new(text: &str) -> Lines {
        let breaks = text.match_indices('\n').map(|(i, _)| i + 1);
        Lines {
            text: text.to_string(),
            starts: std::iter::once(0).chain(breaks).collect(),
        }
    }

    /// The byte offset of `line`, `col` (both from 1, the column in characters).
    fn offset(&self, line: u32, col: u32) -> Option<usize> {
        let start = *self.starts.get((line as usize).checked_sub(1)?)?;
        let rest = &self.text[start..];
        let at = rest.char_indices().nth(col.checked_sub(1)? as usize);
        Some(start + at.map_or(rest.len(), |(i, _)| i))
    }

    /// The line and column (both from 1, the column in characters) of byte `at`.
    fn line_col(&self, at: usize) -> (u32, u32) {
        let at = at.min(self.text.len());
        let line = self.starts.partition_point(|s| *s <= at);
        let start = self.starts[line - 1];
        let col = self.text[start..at].chars().count() + 1;
        (line as u32, col as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untouched_text_is_copied_and_maps_to_itself() {
        let mut edits = Edits::default();
        edits.replace(4, 5, "Math.pow(a, b)");
        edits.insert(0, "/* glue */ ");
        let out = edits.apply("x = a ** b; // c\ny");
        assert_eq!(out.code, "/* glue */ x = Math.pow(a, b) ** b; // c\ny");
        assert_eq!(out.map.position(1, 12), Some((1, 1)));
        assert_eq!(out.map.position(1, 1), Some((1, 1)));
        assert_eq!(out.map.position(1, 20), Some((1, 5)));
        assert_eq!(out.map.position(1, 31), Some((1, 7)));
        assert_eq!(out.map.position(2, 1), Some((2, 1)));
    }

    #[test]
    fn insertions_at_one_place_keep_their_order() {
        let mut edits = Edits::default();
        edits.insert(1, "b");
        edits.insert(1, "c");
        assert_eq!(edits.apply("ad").code, "abcd");
    }
}

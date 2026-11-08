//! Structured text: splitting URIs, paths, e-mail addresses and lists into bidi override ranges.

use std::ops::Range;

use crate::shape::Direction;

/// How [`structured_text`] splits a string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StructuredText {
    /// No overrides: ordinary bidi text.
    Default,
    /// Separators `\ / . : & = @ ? #` stay left-to-right between the parts.
    Uri,
    /// Separators `\ / :` stay left-to-right between the parts.
    File,
    /// The local part, then each dot-separated domain part.
    Email,
    /// Items between occurrences of the separator, each in the paragraph direction.
    List(String),
}

/// Override ranges (characters) for [`crate::Paragraph::set_bidi_override`].
pub fn structured_text(kind: &StructuredText, text: &str) -> Vec<(Range<u32>, Direction)> {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len() as u32;
    let mut out = Vec::new();
    let split = |is_sep: &dyn Fn(usize, char) -> bool, out: &mut Vec<_>| {
        let mut prev = 0;
        for (i, &c) in chars.iter().enumerate() {
            if is_sep(i, c) {
                let i = i as u32;
                if prev != i {
                    out.push((prev..i, Direction::Auto));
                }
                out.push((i..i + 1, Direction::Ltr));
                prev = i + 1;
            }
        }
        if prev != len {
            out.push((prev..len, Direction::Auto));
        }
    };
    match kind {
        StructuredText::Default => {}
        StructuredText::Uri => split(&|_, c| "\\/.:&=@?#".contains(c), &mut out),
        StructuredText::File => split(&|_, c| "\\/:".contains(c), &mut out),
        StructuredText::Email => {
            let at = chars.iter().position(|&c| c == '@');
            let is_sep =
                |i: usize, c: char| Some(i) == at || (at.is_some_and(|a| i > a) && c == '.');
            split(&is_sep, &mut out);
        }
        StructuredText::List(sep) => {
            let sep_len = sep.chars().count() as u32;
            let mut prev = 0;
            for item in text.split(sep.as_str()) {
                let end = prev + item.chars().count() as u32;
                if prev != end {
                    out.push((prev..end, Direction::Inherited));
                }
                let sep_end = (end + sep_len).min(len);
                if end < sep_end {
                    out.push((end..sep_end, Direction::Inherited));
                }
                prev = end + sep_len;
            }
        }
    }
    out
}

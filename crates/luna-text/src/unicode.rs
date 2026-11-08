//! Segmentation and Arabic joining: graphemes, words, kashida positions.

use std::ops::Range;

use icu_properties::CodePointMapData;
use icu_properties::props::{GeneralCategory, JoiningGroup, JoiningType};
use icu_segmenter::options::WordBreakInvariantOptions;
use icu_segmenter::{GraphemeClusterSegmenter, WordSegmenter, WordSegmenterBorrowed};

/// Char index of every byte offset boundary in `boundaries`, for `text`.
fn to_chars(text: &str, boundaries: impl Iterator<Item = usize>) -> impl Iterator<Item = u32> {
    let mut chars = 0u32;
    let mut bytes = 0usize;
    let mut it = text.char_indices().peekable();
    boundaries.map(move |b| {
        while bytes < b {
            let (_, c) = it.next().expect("boundary inside the text");
            bytes += c.len_utf8();
            chars += 1;
        }
        chars
    })
}

/// The end of every grapheme cluster (in chars) of `text`.
pub fn character_breaks(text: &str) -> Vec<u32> {
    let bytes = GraphemeClusterSegmenter::new().segment_str(text).skip(1);
    to_chars(text, bytes).collect()
}

fn word_segmenter() -> WordSegmenterBorrowed<'static> {
    #[cfg(feature = "icu-dictionary")]
    return WordSegmenter::new_dictionary(WordBreakInvariantOptions::default());
    #[cfg(not(feature = "icu-dictionary"))]
    WordSegmenter::new_for_non_complex_scripts(WordBreakInvariantOptions::default())
}

/// UAX #29 word boundaries (in bytes, without 0), by a loaded dictionary pack when there is
/// one, and whether the segment before each is a word.
pub(crate) fn word_segments(text: &str) -> Vec<(usize, bool)> {
    fn segments(segmenter: WordSegmenterBorrowed<'_>, text: &str) -> Vec<(usize, bool)> {
        let mut it = segmenter.segment_str(text);
        it.next(); // 0
        let mut bytes = Vec::new();
        while let Some(b) = it.next() {
            bytes.push((b, it.is_word_like()));
        }
        bytes
    }
    match crate::dictionary::pack() {
        Some(pack) => segments(pack.word.as_borrowed(), text),
        None => segments(word_segmenter(), text),
    }
}

/// Line break opportunities (in bytes) of a loaded dictionary pack, if there is one.
pub(crate) fn pack_line_breaks(text: &str) -> Option<Vec<usize>> {
    let pack = crate::dictionary::pack()?;
    Some(pack.line.as_borrowed().segment_str(text).collect())
}

/// UAX #29 word boundaries (in chars, without 0) and whether the segment before each is a word.
pub(crate) fn word_boundaries(text: &str) -> Vec<(u32, bool)> {
    let mut out = Vec::new();
    let bytes = word_segments(text);
    let chars = to_chars(text, bytes.iter().map(|(b, _)| *b));
    for (c, (_, word)) in chars.zip(&bytes) {
        out.push((c, *word));
    }
    out
}

/// Words of `text` (in chars): runs between whitespace, punctuation, line breaks and UAX #29
/// boundaries (dictionary-based for Thai, Lao, Khmer, Burmese and CJK).
pub fn word_breaks(text: &str) -> Vec<Range<u32>> {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len() as u32;
    let mut breaks = vec![false; chars.len() + 1];
    for (pos, _) in word_boundaries(text) {
        if pos + 1 != len {
            breaks[pos as usize] = true;
        }
    }
    let mut out = Vec::new();
    // Leading spaces are part of a word.
    let mut word_start = Some(0u32);
    let mut word_len = 0;
    for (i, &c) in chars.iter().enumerate() {
        let i = i as u32;
        let separator = is_whitespace(c) || is_word_punct(c);
        let Some(start) = word_start else {
            if !is_linebreak(c) && !separator {
                word_start = Some(i);
            }
            continue;
        };
        if is_linebreak(c) {
            if word_len > 0 {
                out.push(start..i);
            }
            word_start = None;
            word_len = 0;
        } else if breaks[i as usize] || separator {
            if word_len > 0 {
                out.push(start..i);
            }
            word_start = if separator { None } else { Some(i) };
            word_len = 0;
        }
        word_len += 1;
    }
    if let Some(start) = word_start
        && word_len > 0
    {
        out.push(start..len);
    }
    out
}

/// Punctuation, underscore, tab or object replacement: ends a word.
fn is_word_punct(c: char) -> bool {
    (is_punct(c) && c != '_') || c == '_' || c == '\t' || c == '\u{fffc}'
}

/// Unicode punctuation (general category P*).
pub(crate) fn is_punct(c: char) -> bool {
    use GeneralCategory as G;
    matches!(
        CodePointMapData::<GeneralCategory>::new().get(c),
        G::ConnectorPunctuation
            | G::DashPunctuation
            | G::OpenPunctuation
            | G::ClosePunctuation
            | G::InitialPunctuation
            | G::FinalPunctuation
            | G::OtherPunctuation
    )
}

pub(crate) fn is_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200b}' | '\u{202f}' | '\u{205f}'
        | '\u{3000}' | '\u{2028}' | '\u{2029}' | '\t'..='\r' | '\u{85}')
}

pub(crate) fn is_linebreak(c: char) -> bool {
    matches!(c, '\n'..='\r' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

// Arabic joining classes used to place kashidas.

fn group(c: char) -> JoiningGroup {
    CodePointMapData::<JoiningGroup>::new().get(c)
}

fn joining_type(c: char) -> JoiningType {
    CodePointMapData::<JoiningType>::new().get(c)
}

fn is_transparent(c: char) -> bool {
    joining_type(c) == JoiningType::Transparent
}

fn is_connected_to_prev(c: char, prev: char) -> bool {
    let jt = joining_type(prev);
    let lam_alef = group(prev) == JoiningGroup::Lam && group(c) == JoiningGroup::Alef;
    jt != JoiningType::RightJoining && jt != JoiningType::NonJoining && !lam_alef
}

/// Where a kashida goes in the word `text[start..end]` (the char before which a tatweel is
/// inserted, or an existing tatweel), by Arabic typographic priority.
pub(crate) fn kashida_position(text: &[char], start: usize, mut end: usize) -> Option<usize> {
    use JoiningGroup as J;
    let in_group = |c: char, groups: &[J]| groups.contains(&group(c));
    while end > start && is_transparent(text[end - 1]) {
        end -= 1;
    }
    let mut pos = None;
    let mut priority = 100;
    let mut pc = '\0';
    for i in start..end {
        let c = text[i];
        let last = i == end - 1;
        if c == '\u{640}' {
            pos = Some(i);
            priority = 0;
        }
        if priority >= 1 && !last && in_group(c, &[J::Sad, J::Seen]) && text[i + 1] != '\u{200c}' {
            pos = Some(i);
            priority = 1;
        }
        let mut connect = |p: i32, cond: bool| {
            if priority >= p && i > start && cond && is_connected_to_prev(c, pc) {
                pos = Some(i - 1);
                priority = p;
            }
        };
        connect(
            2,
            in_group(c, &[J::TehMarbuta, J::Dal]) || (group(c) == J::Heh && last),
        );
        connect(
            3,
            group(c) == J::Alef || (in_group(c, &[J::Lam, J::Tah, J::Kaf, J::Gaf]) && last),
        );
        let beh = [J::Beh, J::Noon, J::AfricanNoon, J::Nya, J::Yeh, J::FarsiYeh];
        let yeh = [
            J::Yeh,
            J::FarsiYeh,
            J::YehBarree,
            J::BurushaskiYehBarree,
            J::YehWithTail,
        ];
        connect(
            4,
            !last
                && in_group(c, &beh)
                && (group(text[i + 1]) == J::Reh || in_group(text[i + 1], &yeh)),
        );
        connect(
            5,
            group(c) == J::Waw
                || (in_group(c, &[J::Ain, J::Qaf, J::AfricanQaf, J::Feh, J::AfricanFeh]) && last),
        );
        connect(6, group(c) == J::Reh);
        if !is_transparent(c) {
            pc = c;
        }
    }
    pos
}

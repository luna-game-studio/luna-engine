//! Segmentation and character properties: graphemes, words, identifiers, letters, diacritics.

use std::ops::Range;

use icu_normalizer::{ComposingNormalizer, DecomposingNormalizer};
use icu_properties::props::{
    Alphabetic, CanonicalCombiningClass, GeneralCategory, IndicSyllabicCategory, JoiningGroup,
    JoiningType, NoncharacterCodePoint, PatternSyntax, PatternWhiteSpace, Script,
};
use icu_properties::{CodePointMapData, CodePointSetData};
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

pub(crate) fn word_segmenter() -> WordSegmenterBorrowed<'static> {
    #[cfg(feature = "icu-dictionary")]
    return WordSegmenter::new_dictionary(WordBreakInvariantOptions::default());
    #[cfg(not(feature = "icu-dictionary"))]
    WordSegmenter::new_for_non_complex_scripts(WordBreakInvariantOptions::default())
}

/// UAX #29 word boundaries (in chars, without 0) and whether the segment before each is a word.
pub(crate) fn word_boundaries(text: &str) -> Vec<(u32, bool)> {
    let mut it = word_segmenter().segment_str(text);
    let mut out = Vec::new();
    it.next(); // 0
    let mut bytes = Vec::new();
    while let Some(b) = it.next() {
        bytes.push((b, it.is_word_like()));
    }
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

/// A letter (Unicode `Alphabetic`).
pub fn is_valid_letter(c: char) -> bool {
    CodePointSetData::new::<Alphabetic>().contains(c)
}

/// `text` in NFKD with every combining mark removed.
pub fn strip_diacritics(text: &str) -> String {
    let ccc = CodePointMapData::<CanonicalCombiningClass>::new();
    DecomposingNormalizer::new_nfkd()
        .normalize(text)
        .chars()
        .filter(|&c| ccc.get(c) == CanonicalCombiningClass::NotReordered)
        .collect()
}

/// Scripts recommended for identifiers (UAX #31 table 7), with Common and Inherited.
fn recommended(script: Script) -> bool {
    use Script as S;
    [
        S::Common,
        S::Inherited,
        S::Arabic,
        S::Armenian,
        S::Bengali,
        S::Bopomofo,
        S::Cyrillic,
        S::Devanagari,
        S::Ethiopic,
        S::Georgian,
        S::Greek,
        S::Gujarati,
        S::Gurmukhi,
        S::Hangul,
        S::Han,
        S::Hebrew,
        S::Hiragana,
        S::Katakana,
        S::Kannada,
        S::Khmer,
        S::Lao,
        S::Latin,
        S::Malayalam,
        S::Myanmar,
        S::Oriya,
        S::Sinhala,
        S::Tamil,
        S::Telugu,
        S::Thaana,
        S::Thai,
        S::Tibetan,
    ]
    .contains(&script)
}

#[derive(Copy, Clone, PartialEq)]
enum Seq {
    NotStarted,
    Started,
    StartedVirama,
    NearEnd,
}

/// A UAX #31 identifier in NFC from recommended scripts, with ZWJ / ZWNJ only where allowed
/// (sections 2.3 A1, A2 and B).
pub fn is_valid_identifier(text: &str) -> bool {
    use GeneralCategory as G;
    if text.is_empty() || !ComposingNormalizer::new_nfc().is_normalized(text) {
        return false;
    }
    let script = CodePointMapData::<Script>::new();
    let category = CodePointMapData::<GeneralCategory>::new();
    let joining = CodePointMapData::<JoiningType>::new();
    let ccc = CodePointMapData::<CanonicalCombiningClass>::new();
    let indic = CodePointMapData::<IndicSyllabicCategory>::new();
    let syntax = CodePointSetData::new::<PatternSyntax>();
    let white = CodePointSetData::new::<PatternWhiteSpace>();
    let nonchar = CodePointSetData::new::<NoncharacterCodePoint>();
    let specific = |s: Script| s != Script::Common && s != Script::Inherited;
    let mixed = |a: Script, b: Script| specific(a) && specific(b) && a != b;
    let virama = |c: char| ccc.get(c) == CanonicalCombiningClass::Virama;

    let (mut a1, mut a2, mut b) = (Seq::NotStarted, Seq::NotStarted, Seq::NotStarted);
    let (mut a1_scr, mut a2_scr, mut b_scr) =
        (Script::Inherited, Script::Inherited, Script::Inherited);
    for (i, c) in text.chars().enumerate() {
        let scr = script.get(c);
        if !recommended(scr) {
            return false;
        }
        let cat = category.get(c);
        let letter = matches!(
            cat,
            G::UppercaseLetter
                | G::LowercaseLetter
                | G::TitlecaseLetter
                | G::ModifierLetter
                | G::OtherLetter
        );
        let jt = joining.get(c);

        // A1: ZWNJ between a left- or dual-joining and a right- or dual-joining letter.
        match a1 {
            Seq::NearEnd => {
                if mixed(a1_scr, scr) {
                    return false;
                }
                if jt == JoiningType::RightJoining || jt == JoiningType::DualJoining {
                    a1 = Seq::NotStarted;
                } else if jt != JoiningType::Transparent {
                    return false;
                }
            }
            Seq::Started => {
                if mixed(a1_scr, scr) {
                    a1 = Seq::NotStarted;
                } else if jt != JoiningType::Transparent {
                    if c == '\u{200c}' {
                        a1 = Seq::NearEnd;
                        continue;
                    }
                    a1 = Seq::NotStarted;
                }
            }
            _ => {}
        }
        if a1 == Seq::NotStarted
            && (jt == JoiningType::LeftJoining || jt == JoiningType::DualJoining)
        {
            a1 = Seq::Started;
            a1_scr = scr;
        }

        // A2: ZWNJ after a virama, followed by a letter.
        match a2 {
            Seq::NearEnd => {
                if mixed(a2_scr, scr) {
                    return false;
                }
                if letter {
                    a2 = Seq::NotStarted;
                } else if cat != G::ModifierLetter || ccc.get(c).0 == 0 {
                    return false;
                }
            }
            Seq::StartedVirama => {
                if mixed(a2_scr, scr) {
                    a2 = Seq::NotStarted;
                } else if c == '\u{200c}' {
                    a2 = Seq::NearEnd;
                    continue;
                } else if cat != G::ModifierLetter || ccc.get(c).0 == 0 {
                    a2 = Seq::NotStarted;
                }
            }
            Seq::Started => {
                if mixed(a2_scr, scr) {
                    a2 = Seq::NotStarted;
                } else if virama(c) {
                    a2 = Seq::StartedVirama;
                } else if cat != G::ModifierLetter {
                    a2 = Seq::NotStarted;
                }
            }
            Seq::NotStarted => {}
        }
        if a2 == Seq::NotStarted && letter {
            a2 = Seq::Started;
            a2_scr = scr;
        }

        // B: ZWJ after a virama, not followed by a dependent vowel.
        match b {
            Seq::NearEnd => {
                if mixed(b_scr, scr) {
                    return false;
                }
                if indic.get(c) != IndicSyllabicCategory::VowelDependent {
                    b = Seq::NotStarted;
                } else {
                    return false;
                }
            }
            Seq::StartedVirama => {
                if mixed(b_scr, scr) {
                    b = Seq::NotStarted;
                } else if c == '\u{200d}' {
                    b = Seq::NearEnd;
                    continue;
                } else if cat != G::ModifierLetter || ccc.get(c).0 == 0 {
                    b = Seq::NotStarted;
                }
            }
            Seq::Started => {
                if mixed(b_scr, scr) {
                    b = Seq::NotStarted;
                } else if virama(c) {
                    b = Seq::StartedVirama;
                } else if cat != G::ModifierLetter {
                    b = Seq::NotStarted;
                }
            }
            Seq::NotStarted => {}
        }
        if b == Seq::NotStarted && letter {
            b = Seq::Started;
            b_scr = scr;
        }

        if syntax.contains(c) || white.contains(c) || nonchar.contains(c) {
            return false;
        }
        let start_extra = matches!(c, '\u{2118}' | '\u{212e}' | '\u{309b}' | '\u{309c}');
        let start = letter || cat == G::LetterNumber || start_extra;
        let ok = if i == 0 {
            start || c == '_'
        } else {
            start
                || matches!(
                    cat,
                    G::NonspacingMark | G::SpacingMark | G::DecimalNumber | G::ConnectorPunctuation
                )
                || matches!(
                    c,
                    '\u{1369}'
                        | '\u{1371}'
                        | '\u{b7}'
                        | '\u{387}'
                        | '\u{19da}'
                        | '\u{e33}'
                        | '\u{eb3}'
                        | '\u{ff9e}'
                        | '\u{ff9f}'
                )
        };
        if !ok {
            return false;
        }
    }
    true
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

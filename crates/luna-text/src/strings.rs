//! String utilities of Godot's text server: identifiers (UAX #31), letters, diacritics, case.

use icu_casemap::options::TitlecaseOptions;
use icu_casemap::{CaseMapper, TitlecaseMapper};
use icu_locale_core::LanguageIdentifier;

use icu_normalizer::{ComposingNormalizerBorrowed, DecomposingNormalizerBorrowed};
use icu_properties::props::{
    Alphabetic, CanonicalCombiningClass, GeneralCategory, IndicSyllabicCategory, JoiningType,
    NoncharacterCodePoint, PatternSyntax, PatternWhiteSpace, Script,
};
use icu_properties::{CodePointMapData, CodePointSetData};

/// The language of a BCP-47 tag; the root language when absent or malformed.
fn language(tag: Option<&str>) -> LanguageIdentifier {
    tag.and_then(|t| t.parse().ok())
        .unwrap_or(LanguageIdentifier::UNKNOWN)
}

/// `text` in upper case with the rules of BCP-47 `language` (Turkish dotted i, Greek accents).
pub fn to_upper(text: &str, language: Option<&str>) -> String {
    CaseMapper::new()
        .uppercase_to_string(text, &self::language(language))
        .into_owned()
}

/// `text` in lower case with the rules of BCP-47 `language` (Turkish dotless i).
pub fn to_lower(text: &str, language: Option<&str>) -> String {
    CaseMapper::new()
        .lowercase_to_string(text, &self::language(language))
        .into_owned()
}

/// `text` with every word (UAX #29) in title case and the rest of it in lower case.
pub fn to_title(text: &str, language: Option<&str>) -> String {
    let language = self::language(language);
    let mapper = TitlecaseMapper::new();
    let mut out = String::with_capacity(text.len());
    let mut start = 0;
    for end in crate::unicode::word_segmenter().segment_str(text).skip(1) {
        let segment = &text[start..end];
        out.push_str(&mapper.titlecase_segment_to_string(
            segment,
            &language,
            TitlecaseOptions::default(),
        ));
        start = end;
    }
    out
}

/// Whether `c` is a letter (Unicode `Alphabetic`).
pub fn is_valid_letter(c: char) -> bool {
    CodePointSetData::new::<Alphabetic>().contains(c)
}

/// `text` in compatibility decomposition (NFKD) without its combining marks.
pub fn strip_diacritics(text: &str) -> String {
    let ccc = CodePointMapData::<CanonicalCombiningClass>::new();
    let decomposed = DecomposingNormalizerBorrowed::new_nfkd().normalize(text);
    (decomposed.chars())
        .filter(|&c| ccc.get(c) == CanonicalCombiningClass::NotReordered)
        .collect()
}

/// UAX #31 recommended scripts, plus Common and Inherited.
const RECOMMENDED: [Script; 31] = [
    Script::Common,
    Script::Inherited,
    Script::Arabic,
    Script::Armenian,
    Script::Bengali,
    Script::Bopomofo,
    Script::Cyrillic,
    Script::Devanagari,
    Script::Ethiopic,
    Script::Georgian,
    Script::Greek,
    Script::Gujarati,
    Script::Gurmukhi,
    Script::Han,
    Script::Hangul,
    Script::Hebrew,
    Script::Hiragana,
    Script::Kannada,
    Script::Katakana,
    Script::Khmer,
    Script::Lao,
    Script::Latin,
    Script::Malayalam,
    Script::Myanmar,
    Script::Oriya,
    Script::Sinhala,
    Script::Tamil,
    Script::Telugu,
    Script::Thaana,
    Script::Thai,
    Script::Tibetan,
];

#[derive(Copy, Clone, PartialEq)]
enum Seq {
    NotStarted,
    Started,
    StartedVirama,
    NearEnd,
}

/// A joiner sequence (UAX #31 §2.3 A1, A2, B) and the script it started in.
struct Joiner {
    seq: Seq,
    script: Script,
}

impl Joiner {
    fn new() -> Self {
        Self {
            seq: Seq::NotStarted,
            script: Script::Inherited,
        }
    }

    fn mixed(&self, script: Script) -> bool {
        specific(self.script) && specific(script) && script != self.script
    }

    fn start(&mut self, yes: bool, script: Script) {
        if self.seq == Seq::NotStarted && yes {
            (self.seq, self.script) = (Seq::Started, script);
        }
    }
}

fn specific(script: Script) -> bool {
    script != Script::Common && script != Script::Inherited
}

/// Whether `text` is an identifier: NFC, recommended scripts, XID start then XID continue,
/// with ZWNJ / ZWJ only in the contexts UAX #31 allows.
pub fn is_valid_identifier(text: &str) -> bool {
    use GeneralCategory as G;
    if text.is_empty() || !ComposingNormalizerBorrowed::new_nfc().is_normalized(text) {
        return false;
    }
    let scripts = CodePointMapData::<Script>::new();
    let categories = CodePointMapData::<GeneralCategory>::new();
    let joining = CodePointMapData::<JoiningType>::new();
    let ccc = CodePointMapData::<CanonicalCombiningClass>::new();
    let insc = CodePointMapData::<IndicSyllabicCategory>::new();
    let syntax = CodePointSetData::new::<PatternSyntax>();
    let white = CodePointSetData::new::<PatternWhiteSpace>();
    let nonchar = CodePointSetData::new::<NoncharacterCodePoint>();
    let virama = CanonicalCombiningClass::Virama;
    let (mut a1, mut a2, mut b) = (Joiner::new(), Joiner::new(), Joiner::new());

    for (i, c) in text.chars().enumerate() {
        let scr = scripts.get(c);
        if !RECOMMENDED.contains(&scr) {
            return false;
        }
        let cat = categories.get(c);
        let jt = joining.get(c);
        let letter = matches!(
            cat,
            G::UppercaseLetter
                | G::LowercaseLetter
                | G::TitlecaseLetter
                | G::ModifierLetter
                | G::OtherLetter
        );
        let not_mark =
            cat != G::ModifierLetter || ccc.get(c) == CanonicalCombiningClass::NotReordered;

        // A1: ZWNJ between a left- or dual-joining and a right- or dual-joining letter.
        match a1.seq {
            Seq::NearEnd => {
                if a1.mixed(scr) {
                    return false;
                }
                if jt == JoiningType::RightJoining || jt == JoiningType::DualJoining {
                    a1.seq = Seq::NotStarted;
                } else if jt != JoiningType::Transparent {
                    return false;
                }
            }
            Seq::Started => {
                if a1.mixed(scr) {
                    a1.seq = Seq::NotStarted;
                } else if jt != JoiningType::Transparent {
                    if c == '\u{200C}' {
                        a1.seq = Seq::NearEnd;
                        continue;
                    }
                    a1.seq = Seq::NotStarted;
                }
            }
            _ => {}
        }
        a1.start(
            jt == JoiningType::LeftJoining || jt == JoiningType::DualJoining,
            scr,
        );

        // A2: ZWNJ after a virama, followed by a letter.
        match a2.seq {
            Seq::NearEnd => {
                if a2.mixed(scr) {
                    return false;
                }
                if letter {
                    a2.seq = Seq::NotStarted;
                } else if not_mark {
                    return false;
                }
            }
            Seq::StartedVirama => {
                if a2.mixed(scr) {
                    a2.seq = Seq::NotStarted;
                } else if c == '\u{200C}' {
                    a2.seq = Seq::NearEnd;
                    continue;
                } else if not_mark {
                    a2.seq = Seq::NotStarted;
                }
            }
            Seq::Started => {
                if a2.mixed(scr) {
                    a2.seq = Seq::NotStarted;
                } else if ccc.get(c) == virama {
                    a2.seq = Seq::StartedVirama;
                } else if cat != G::ModifierLetter {
                    a2.seq = Seq::NotStarted;
                }
            }
            Seq::NotStarted => {}
        }
        a2.start(letter, scr);

        // B: ZWJ after a virama, not followed by a dependent vowel.
        match b.seq {
            Seq::NearEnd => {
                if b.mixed(scr) || insc.get(c) == IndicSyllabicCategory::VowelDependent {
                    return false;
                }
                b.seq = Seq::NotStarted;
            }
            Seq::StartedVirama => {
                if b.mixed(scr) {
                    b.seq = Seq::NotStarted;
                } else if c == '\u{200D}' {
                    b.seq = Seq::NearEnd;
                    continue;
                } else if not_mark {
                    b.seq = Seq::NotStarted;
                }
            }
            Seq::Started => {
                if b.mixed(scr) {
                    b.seq = Seq::NotStarted;
                } else if ccc.get(c) == virama {
                    b.seq = Seq::StartedVirama;
                } else if cat != G::ModifierLetter {
                    b.seq = Seq::NotStarted;
                }
            }
            Seq::NotStarted => {}
        }
        b.start(letter, scr);

        if syntax.contains(c) || white.contains(c) || nonchar.contains(c) {
            return false;
        }
        let start = letter
            || cat == G::LetterNumber
            || matches!(c, '\u{2118}' | '\u{212E}' | '\u{309B}' | '\u{309C}' | '_');
        let ok = if i == 0 {
            start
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
                        | '\u{00B7}'
                        | '\u{0387}'
                        | '\u{19DA}'
                        | '\u{0E33}'
                        | '\u{0EB3}'
                        | '\u{FF9E}'
                        | '\u{FF9F}'
                )
        };
        if !ok {
            return false;
        }
    }
    true
}

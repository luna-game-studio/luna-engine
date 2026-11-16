//! TransformCase (ECMA-402 clause 20.1) for the languages with case rules of their own:
//! Turkish and Azeri dotted i, Lithuanian dot above, Greek, Armenian and Dutch, mapped with
//! `icu_casemap`. Every other language takes Unicode's default conversion, luna-js's own.

use icu_casemap::CaseMapper;
use icu_locale_core::LanguageIdentifier;

use super::negotiate;
use crate::heap::Value;
use crate::runtime::{Exception, Runtime};
use crate::unicode::Passed;

/// The languages `icu_casemap` tailors.
const TAILORED: [&str; 6] = ["tr", "az", "lt", "el", "hy", "nl"];

/// The language of the first of `locales`, else of the default locale, when it has case
/// rules of its own.
pub(crate) fn tailored_language(
    rt: &mut Runtime,
    locales: &Value,
) -> Result<Option<LanguageIdentifier>, Exception> {
    let requested = negotiate::canonicalize_locale_list(rt, locales)?;
    let locale = match requested.into_iter().next() {
        Some(locale) => locale,
        None => rt.default_locale(),
    };
    let language = locale.id.language;
    Ok(TAILORED
        .contains(&language.as_str())
        .then(|| LanguageIdentifier::from(language)))
}

/// `units` in upper or lower case by the rules of `language`, unless the result would be
/// longer than `max_units` code units or it and the text it is mapped from would take more
/// than `room` bytes: two a code unit of the result, and the copy of the text as UTF-8. A
/// lone surrogate stays as it is.
pub(crate) fn map_within(
    units: &[u16],
    language: &LanguageIdentifier,
    upper: bool,
    max_units: usize,
    room: usize,
) -> Result<Vec<u16>, Passed> {
    let mut sink = Bounded {
        out: Vec::new(),
        max_units,
        room,
        held: 0,
        passed: None,
    };
    let mapper = CaseMapper::new();
    let mut run = String::new();
    let flush = |run: &mut String, sink: &mut Bounded| {
        use writeable::Writeable;
        let _ = match upper {
            true => mapper.uppercase(run, language).write_to(sink),
            false => mapper.lowercase(run, language).write_to(sink),
        };
        run.clear();
    };
    for decoded in char::decode_utf16(units.iter().copied()) {
        match decoded {
            Ok(c) => {
                run.push(c);
                sink.held = run.capacity();
                if sink.out.len() * 2 + sink.held > sink.room {
                    return Err(Passed::Room);
                }
                // A word's end ends every rule's context: the text is mapped a stretch at a
                // time, so the copy it is mapped from stays small where words are.
                if c.is_whitespace() && run.len() >= 4096 {
                    flush(&mut run, &mut sink);
                }
            }
            Err(lone) => {
                flush(&mut run, &mut sink);
                sink.push(lone.unpaired_surrogate());
            }
        }
        if let Some(passed) = sink.passed {
            return Err(passed);
        }
    }
    flush(&mut run, &mut sink);
    match sink.passed {
        Some(passed) => Err(passed),
        None => Ok(sink.out),
    }
}

/// The code units written, which stop at a bound.
struct Bounded {
    out: Vec<u16>,
    max_units: usize,
    /// The bytes the result and the text held for mapping may take.
    room: usize,
    held: usize,
    passed: Option<Passed>,
}

impl Bounded {
    fn push(&mut self, unit: u16) {
        if self.out.len() == self.max_units {
            self.passed.get_or_insert(Passed::Length);
        } else if (self.out.len() + 1) * 2 + self.held > self.room {
            self.passed.get_or_insert(Passed::Room);
        } else {
            self.out.push(unit);
        }
    }
}

impl core::fmt::Write for Bounded {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        for unit in text.encode_utf16() {
            self.push(unit);
            if self.passed.is_some() {
                return Err(core::fmt::Error);
            }
        }
        Ok(())
    }
}

//! TransformCase (ECMA-402 clause 20.1): `String.prototype.toLocaleUpperCase` and
//! `toLocaleLowerCase` over `icu_casemap`, with the tailoring of the requested locale's
//! language (Turkish and Azeri dotted i, Lithuanian dot above, Greek and Armenian).

use icu_casemap::CaseMapper;
use icu_locale_core::LanguageIdentifier;

use super::negotiate;
use crate::heap::Value;
use crate::limits::BYTES_PER_UNIT;
use crate::object::Completion;
use crate::runtime::Runtime;
use crate::string::JsString;

/// `text` in upper case, or in lower case, for the first of `locales`, else the default
/// locale. Reading is charged a unit per 64 code units, and the result is checked and
/// charged before it is made.
pub(crate) fn transform(
    rt: &mut Runtime,
    text: &JsString,
    locales: &Value,
    upper: bool,
) -> Completion {
    let requested = negotiate::canonicalize_locale_list(rt, locales)?;
    let locale = match requested.into_iter().next() {
        Some(locale) => locale,
        None => rt.default_locale(),
    };
    let language = LanguageIdentifier::from(locale.id.language);
    let length = text.len() as u64;
    rt.charge(length / BYTES_PER_UNIT)?;
    // The units, the text of a run and what it maps to.
    let _room = rt.room(length * 8)?;
    let units: Vec<u16> = text.units().collect();
    let mapper = CaseMapper::new();
    let mut out: Vec<u16> = Vec::with_capacity(units.len());
    // Well-formed runs are mapped as text; a lone surrogate stays as it is.
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut Vec<u16>| {
        let mapped = match upper {
            true => mapper.uppercase_to_string(run, &language),
            false => mapper.lowercase_to_string(run, &language),
        };
        out.extend(mapped.encode_utf16());
        run.clear();
    };
    for decoded in char::decode_utf16(units.iter().copied()) {
        match decoded {
            Ok(c) => run.push(c),
            Err(lone) => {
                flush(&mut run, &mut out);
                out.push(lone.unpaired_surrogate());
            }
        }
    }
    flush(&mut run, &mut out);
    let bytes = rt.string_room(out.len(), false)?;
    rt.charge(bytes / BYTES_PER_UNIT)?;
    Ok(JsString::from_utf16(&mut rt.heap, &out).into())
}

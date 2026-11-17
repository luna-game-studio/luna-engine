//! Language tags (ECMA-402 clause 6.2) parsed with `icu_locale_core`, canonicalized and
//! given their likely subtags with `icu_locale`, and `Intl.Locale` (clause 15).

use icu_locale::{LocaleCanonicalizer, LocaleExpander};
pub use icu_locale_core::Locale;
use icu_locale_core::extensions::unicode::{Key, Value as KeyValue};
use icu_locale_core::subtags::{Language, Region, Script};

use super::options::{self, Options};
use super::{Member, Slots};
use crate::builtins::arg;
use crate::heap::Value;
use crate::limits::BYTES_PER_UNIT;
use crate::object::{Call, Completion, JsObject, Object};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};

static CANONICALIZER: LocaleCanonicalizer = LocaleCanonicalizer::new_extended();
static EXPANDER: LocaleExpander = LocaleExpander::new_extended();

/// IsStructurallyValidLanguageTag: `text` read as a Unicode BCP 47 locale identifier, or
/// `None` when it is not one. Underscores, extlangs and the tags of BCP 47 that are not
/// Unicode locale identifiers are refused, as are duplicate variants and singletons.
pub fn parse(text: &str) -> Option<Locale> {
    if text.contains('_') || !text.is_ascii() {
        return None;
    }
    Locale::try_from_str(text).ok()
}

/// CanonicalizeUnicodeLocaleId: aliases replaced, case and order made canonical, and the
/// keyword values of the Unicode extension replaced by their canonical forms.
pub fn canonicalize(locale: &mut Locale) {
    CANONICALIZER.canonicalize(locale);
    let keywords = &mut locale.extensions.unicode.keywords;
    let pairs: Vec<(Key, KeyValue)> = keywords
        .iter()
        .map(|(key, value)| (*key, value.clone()))
        .collect();
    for (key, value) in pairs {
        if let Some(canonical) = canonical_keyword_value(key.as_str(), &value.to_string()) {
            let canonical = KeyValue::try_from_str(canonical).expect("a canonical value parses");
            keywords.set(key, canonical);
        }
    }
    // ICU4X's canonicalizer keeps the deprecated transformed-extension value `m0-names`.
    let fields = &mut locale.extensions.transform.fields;
    let m0 = icu_locale_core::extensions::transform::key!("m0");
    if fields
        .get(&m0)
        .is_some_and(|value| value.to_string() == "names")
    {
        let preferred = icu_locale_core::extensions::transform::Value::try_from_str("prprname");
        fields.set(m0, preferred.expect("a transformed value parses"));
    }
}

/// The canonical form of a deprecated value of a Unicode extension keyword (CLDR's bcp47
/// data and its subdivision aliases).
fn canonical_keyword_value(key: &str, value: &str) -> Option<&'static str> {
    Some(match (key, value) {
        ("ca", "ethiopic-amete-alem") => "ethioaa",
        ("ca", "islamicc") => "islamic-civil",
        ("co", "dictionary") => "dict",
        ("co", "gb2312han") => "gb2312",
        ("co", "phonebook") => "phonebk",
        ("co", "traditional") => "trad",
        ("ks", "primary") => "level1",
        ("ks", "tertiary") => "level3",
        ("ms", "imperial") => "uksystem",
        ("kb" | "kc" | "kh" | "kk" | "kn", "yes") => "true",
        ("tz", "aqams") => "nzakl",
        ("tz", "cnckg" | "cnhrb") => "cnsha",
        ("tz", "cnkhg") => "cnurc",
        ("tz", "eire") => "iedub",
        ("tz", "est") => "papty",
        ("tz", "gmt0") => "gmt",
        ("tz", "uct" | "zulu" | "utcz") => "utc",
        ("rg" | "sd", "no23") => "no50",
        ("rg" | "sd", "cn11") => "cnbj",
        ("rg" | "sd", "cz10a") => "cz110",
        ("rg" | "sd", "fra" | "frg") => "frges",
        ("rg" | "sd", "lud") => "lucl",
        _ => return None,
    })
}

/// The canonical locale `text` names, or `None` when it is not a structurally valid tag.
pub fn canonical(text: &str) -> Option<Locale> {
    let mut locale = parse(text)?;
    canonicalize(&mut locale);
    Some(locale)
}

/// `locale` with its likely subtags added (AddLikelySubtags), extensions kept.
pub fn maximized(locale: &Locale) -> Locale {
    let mut maximized = locale.clone();
    EXPANDER.maximize(&mut maximized.id);
    // CLDR's likely subtags take `und` alone to `en-Latn-US`.
    if maximized.id.language.is_unknown()
        && maximized.id.script.is_none()
        && maximized.id.region.is_none()
    {
        maximized.id.language = icu_locale_core::subtags::language!("en");
        EXPANDER.maximize(&mut maximized.id);
    }
    maximized
}

/// `locale` with the subtags its likely subtags would add removed (RemoveLikelySubtags).
pub fn minimized(locale: &Locale) -> Locale {
    let mut minimized = maximized(locale);
    EXPANDER.minimize(&mut minimized.id);
    minimized
}

/// The value of the Unicode extension keyword `key` of `locale`: `Some("")` for one
/// written without a value, which means "true".
pub fn keyword(locale: &Locale, key: &str) -> Option<String> {
    let key = Key::try_from_str(key).ok()?;
    let value = locale.extensions.unicode.keywords.get(&key)?;
    Some(value.to_string())
}

/// Sets the Unicode extension keyword `key` of `locale` to `value` ("" or "true" for
/// true), or removes it for `None`.
pub fn set_keyword(locale: &mut Locale, key: &str, value: Option<&str>) {
    let key = Key::try_from_str(key).expect("a keyword's key");
    let keywords = &mut locale.extensions.unicode.keywords;
    match value.and_then(|value| KeyValue::try_from_str(value).ok()) {
        Some(value) => {
            keywords.set(key, value);
        }
        None => {
            keywords.remove(key);
        }
    }
}

/// Whether `text` is a `type` of a Unicode extension: subtags of 3 to 8 letters and
/// digits, joined by hyphens.
pub fn is_type_sequence(text: &str) -> bool {
    !text.is_empty()
        && text.split('-').all(|subtag| {
            (3..=8).contains(&subtag.len()) && subtag.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

/// What an `Intl.Locale` holds: its locale, canonical.
pub struct LocaleSlots {
    pub(crate) locale: Locale,
}

/// The keywords of `Intl.Locale`'s relevant extension keys, with their options: the
/// option, and the values it takes when it lists them.
const KEYWORDS: [(&str, &str, &[&str]); 6] = [
    ("ca", "calendar", &[]),
    ("co", "collation", &[]),
    ("hc", "hourCycle", &["h11", "h12", "h23", "h24"]),
    ("kf", "caseFirst", &["upper", "lower", "false"]),
    ("kn", "numeric", &[]),
    ("nu", "numberingSystem", &[]),
];

pub(super) fn install(rt: &mut Runtime, intl: &Object) {
    let constructor = rt.intl_constructor(
        intl,
        "Locale",
        1,
        None,
        construct,
        Intrinsic::IntlLocalePrototype,
        &[],
        &[
            Member::Getter("language", language),
            Member::Getter("script", script),
            Member::Getter("region", region),
            Member::Getter("baseName", base_name),
            Member::Getter("calendar", calendar),
            Member::Getter("collation", collation),
            Member::Getter("hourCycle", hour_cycle),
            Member::Getter("numberingSystem", numbering_system),
            Member::Getter("caseFirst", case_first),
            Member::Getter("numeric", numeric),
            Member::Method("maximize", 0, maximize),
            Member::Method("minimize", 0, minimize),
            Member::Method("toString", 0, to_string),
        ],
    );
    rt.set_intrinsic(Intrinsic::IntlLocale, constructor.into());
}

/// Whether `value` is an `Intl.Locale`.
pub(crate) fn is_locale(rt: &Runtime, value: &Value) -> bool {
    matches!(rt.intl_slots(value), Some(Slots::Locale(_)))
}

/// The locale of an `Intl.Locale`, when `value` is one; the copy is charged by its size,
/// and the room for it checked first.
pub(crate) fn locale_of(rt: &mut Runtime, value: &Value) -> Result<Option<Locale>, Exception> {
    let size = match rt.intl_slots(value) {
        Some(Slots::Locale(slots)) => bytes(&slots.locale),
        _ => return Ok(None),
    };
    rt.charge(1 + size / BYTES_PER_UNIT)?;
    let _room = rt.room(size)?;
    match rt.intl_slots(value) {
        Some(Slots::Locale(slots)) => Ok(Some(slots.locale.clone())),
        _ => Ok(None),
    }
}

/// The characters of a requested tag a unit of fuel pays for.
const CHARACTERS_PER_UNIT: u64 = 8;

/// The bytes the host holds for a locale, at most, per character of its tag: a keyword of
/// three characters is a key and a list of values.
const BYTES_PER_CHARACTER: u64 = 12;

/// The bytes the host holds for `locale`, its own and what its subtags take, at most.
pub fn bytes(locale: &Locale) -> u64 {
    let length = writeable::Writeable::writeable_length_hint(locale).capacity();
    size_of::<Locale>() as u64 + BYTES_PER_CHARACTER * length as u64
}

/// The entries ICU4X moves while it parses a tag that a unit of fuel pays for.
const MOVES_PER_UNIT: u64 = 2048;

/// The fuel parsing `text` takes for the entries it moves. ICU4X keeps a tag's variants
/// and the attributes of its Unicode extension sorted, inserting each where it goes, so `n`
/// of them in descending order move `n²/2` entries: 40,000 variants took 136 ms where the
/// same in ascending order took 5 ms (Intel Core i5-14490F). Each subtag of three to eight
/// characters before a private-use part may be one, and is counted as if it moved every
/// one before it.
pub(crate) fn sorting_units(text: &str) -> u64 {
    let sorted = text
        .split('-')
        .take_while(|subtag| !subtag.eq_ignore_ascii_case("x"))
        .filter(|subtag| (3..=8).contains(&subtag.len()))
        .count() as u64;
    sorted * sorted / 2 / MOVES_PER_UNIT
}

/// The canonical locale `text` names, or `None` when it is not a structurally valid tag;
/// the room for it is checked and its reading charged first, a unit per 8 characters and
/// the entries its parse moves: a requested locale is parsed, canonicalized, hashed and
/// copied as it is negotiated.
pub(crate) fn read(rt: &mut Runtime, text: &str) -> Result<Option<Locale>, Exception> {
    rt.charge(1 + text.len() as u64 / CHARACTERS_PER_UNIT + sorting_units(text))?;
    let _room = rt.room(size_of::<Locale>() as u64 + BYTES_PER_CHARACTER * text.len() as u64)?;
    Ok(canonical(text))
}

/// `new Intl.Locale(tag, options)`.
fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let new_target = call.new_target.clone();
    let rt = &mut *call.rt;
    let tag = arg(args, 0);
    if tag.to_ref::<JsObject>().is_none() && crate::string::JsString::from_value(&tag).is_none() {
        return Err(rt.type_error("Intl.Locale takes a string or an object"));
    }
    let text = match locale_of(rt, &tag)? {
        Some(locale) => locale.to_string(),
        None => {
            let string = rt.to_string(&tag)?;
            rt.ascii(&string)?.unwrap_or_default()
        }
    };
    rt.charge(1 + text.len() as u64 / BYTES_PER_UNIT + sorting_units(&text))?;
    let _room = rt.room(size_of::<Locale>() as u64 + BYTES_PER_CHARACTER * text.len() as u64)?;
    let options = options::coerce_options_to_object(rt, &arg(args, 1))?;
    let mut locale = update_language_id(rt, &text, &options)?;
    for (key, option, values) in KEYWORDS {
        let value = match key {
            "kn" => options::get_boolean(rt, &options, option, None)?.map(|on| on.to_string()),
            _ => options::get_string(rt, &options, option, values, None)?,
        };
        let Some(value) = value else { continue };
        if values.is_empty() && key != "kn" && !is_type_sequence(&value) {
            return Err(rt.range_error(&format!("the option {option} is not a Unicode type")));
        }
        set_keyword(&mut locale, key, Some(&value.to_ascii_lowercase()));
    }
    canonicalize(&mut locale);
    rt.charge(super::DATA_UNITS)?;
    let slots = Slots::Locale(LocaleSlots { locale });
    Ok(rt
        .new_intl(&new_target, Intrinsic::IntlLocalePrototype, slots)?
        .into())
}

/// UpdateLanguageId: `tag` with the language, script and region the options give, then
/// canonical.
fn update_language_id(rt: &mut Runtime, tag: &str, options: &Options) -> Result<Locale, Exception> {
    let Some(mut locale) = parse(tag) else {
        return Err(rt.range_error("Intl.Locale's tag is not a valid language tag"));
    };
    canonicalize(&mut locale);
    let language = options::get_string(rt, options, "language", &[], None)?;
    let language = match language {
        Some(text) => match Language::try_from_str(&text) {
            Ok(language) if text.len() != 4 => Some(language),
            _ => return Err(rt.range_error("the option language is not a language subtag")),
        },
        None => None,
    };
    let script = options::get_string(rt, options, "script", &[], None)?;
    let script = match script {
        Some(text) => match Script::try_from_str(&text) {
            Ok(script) => Some(script),
            Err(_) => return Err(rt.range_error("the option script is not a script subtag")),
        },
        None => None,
    };
    let region = options::get_string(rt, options, "region", &[], None)?;
    let region = match region {
        Some(text) => match Region::try_from_str(&text) {
            Ok(region) => Some(region),
            Err(_) => return Err(rt.range_error("the option region is not a region subtag")),
        },
        None => None,
    };
    if let Some(language) = language {
        locale.id.language = language;
    }
    if script.is_some() {
        locale.id.script = script;
    }
    if region.is_some() {
        locale.id.region = region;
    }
    canonicalize(&mut locale);
    Ok(locale)
}

/// The locale of `this`, an `Intl.Locale`.
fn this_locale(rt: &mut Runtime, this: &Value, method: &str) -> Result<Locale, Exception> {
    match locale_of(rt, this)? {
        Some(locale) => Ok(locale),
        None => Err(rt.type_error(&format!(
            "Intl.Locale.prototype.{method} needs an Intl.Locale"
        ))),
    }
}

fn text(rt: &mut Runtime, text: Option<String>) -> Value {
    match text {
        Some(text) => rt.string(&text).into(),
        None => Value::UNDEFINED,
    }
}

/// A new `Intl.Locale` of `locale`, of the current realm.
fn new_locale(rt: &mut Runtime, locale: Locale) -> Completion {
    let constructor = rt.intrinsic(Intrinsic::IntlLocale);
    let slots = Slots::Locale(LocaleSlots { locale });
    Ok(rt
        .new_intl(&constructor, Intrinsic::IntlLocalePrototype, slots)?
        .into())
}

fn maximize(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let locale = this_locale(call.rt, &this, "maximize")?;
    new_locale(call.rt, maximized(&locale))
}

fn minimize(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let locale = this_locale(call.rt, &this, "minimize")?;
    new_locale(call.rt, minimized(&locale))
}

fn to_string(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let locale = this_locale(call.rt, &this, "toString")?;
    Ok(call.rt.string(&locale.to_string()).into())
}

fn base_name(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let locale = this_locale(call.rt, &this, "baseName")?;
    Ok(call.rt.string(&locale.id.to_string()).into())
}

/// A getter of the value of a Unicode extension keyword.
macro_rules! keyword_getters {
    ($($function:ident $name:literal $key:literal),* $(,)?) => {$(
        fn $function(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
            let locale = this_locale(call.rt, &this, $name)?;
            let value = keyword(&locale, $key);
            Ok(text(call.rt, value))
        }
    )*};
}

keyword_getters! {
    calendar "calendar" "ca",
    case_first "caseFirst" "kf",
    collation "collation" "co",
    hour_cycle "hourCycle" "hc",
    numbering_system "numberingSystem" "nu",
}

fn numeric(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let locale = this_locale(call.rt, &this, "numeric")?;
    Ok(Value::boolean(matches!(
        keyword(&locale, "kn").as_deref(),
        Some("" | "true")
    )))
}

fn language(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let locale = this_locale(call.rt, &this, "language")?;
    Ok(call.rt.string(locale.id.language.as_str()).into())
}

fn script(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let locale = this_locale(call.rt, &this, "script")?;
    let script = locale.id.script.map(|script| script.as_str().to_string());
    Ok(text(call.rt, script))
}

fn region(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let locale = this_locale(call.rt, &this, "region")?;
    let region = locale.id.region.map(|region| region.as_str().to_string());
    Ok(text(call.rt, region))
}

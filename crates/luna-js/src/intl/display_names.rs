//! `Intl.DisplayNames` (ECMA-402 clause 12) over `icu_experimental`'s display names, and its
//! currency names. ICU4X 2.4 has no names of calendars or of date fields: those fall back.

use icu_experimental::dimension::provider::currency::displayname::CurrencyDisplaynameV1;
use icu_experimental::displaynames::multi::{
    LocaleDisplayNamesFormatter, RegionDisplayNames, ScriptDisplayNames,
};
use icu_experimental::displaynames::{
    DisplayNamesOptions, DisplayNamesPreferences, LanguageDisplay, Style,
};
use icu_locale_core::subtags::{Region, Script};
use icu_provider::prelude::*;

use super::list::pick;
use super::negotiate;
use super::options;
use super::{Member, Slots, locale};
use crate::builtins::arg;
use crate::heap::Value;
use crate::limits::BYTES_PER_UNIT;
use crate::object::{Call, Completion, Object};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};

const STYLES: [&str; 3] = ["long", "short", "narrow"];
const TYPES: [&str; 6] = [
    "language",
    "region",
    "script",
    "currency",
    "calendar",
    "dateTimeField",
];
/// IsValidDateTimeFieldCode.
const FIELDS: [&str; 12] = [
    "era",
    "year",
    "quarter",
    "month",
    "weekOfYear",
    "weekday",
    "day",
    "dayPeriod",
    "hour",
    "minute",
    "second",
    "timeZoneName",
];

/// The names a `DisplayNames` looks codes up in, by its type.
enum Names {
    Language(Box<LocaleDisplayNamesFormatter>),
    Region(RegionDisplayNames),
    Script(ScriptDisplayNames),
    /// Currency names are loaded for each code.
    Currency,
    None,
}

/// What a `DisplayNames` holds.
pub struct DisplayNamesSlots {
    locale: String,
    data_locale: locale::Locale,
    style: &'static str,
    kind: &'static str,
    fallback_code: bool,
    dialect: bool,
    names: Names,
}

pub(super) fn install(rt: &mut Runtime, intl: &Object) {
    rt.intl_constructor(
        intl,
        "DisplayNames",
        2,
        None,
        construct,
        Intrinsic::IntlDisplayNamesPrototype,
        &[("supportedLocalesOf", 1, supported_locales_of)],
        &[
            Member::Method("of", 1, of),
            Member::Method("resolvedOptions", 0, resolved_options),
        ],
    );
}

fn supported_locales_of(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    negotiate::supported_locales_of(call.rt, args)
}

/// `new Intl.DisplayNames(locales, options)`.
fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let new_target = call.new_target.clone();
    let rt = &mut *call.rt;
    // The prototype first, as OrdinaryCreateFromConstructor comes before the options.
    let proto = rt.prototype_from_constructor(&new_target, Intrinsic::IntlDisplayNamesPrototype)?;
    let requested = negotiate::canonicalize_locale_list(rt, &arg(args, 0))?;
    if arg(args, 1).is_undefined() {
        return Err(rt.type_error("Intl.DisplayNames needs options with a type"));
    }
    let options = options::get_options_object(rt, &arg(args, 1))?;
    let matcher = negotiate::matcher(rt, &options)?;
    let default = rt.default_locale();
    let resolved = negotiate::resolve(
        &|locale: &super::locale::Locale| rt.intl_data.available(locale),
        &requested,
        &matcher,
        &[],
        &[],
        &|_, _| Vec::new(),
        &default,
    );
    let style = options::get_string(rt, &options, "style", &STYLES, Some("long"))?;
    let Some(kind) = options::get_string(rt, &options, "type", &TYPES, None)? else {
        return Err(rt.type_error("Intl.DisplayNames needs a type"));
    };
    let fallback = options::get_string(rt, &options, "fallback", &["code", "none"], Some("code"))?;
    let display = options::get_string(
        rt,
        &options,
        "languageDisplay",
        &["dialect", "standard"],
        Some("dialect"),
    )?;
    let (style, kind) = (pick(style, &STYLES), pick(Some(kind), &TYPES));
    let dialect = display.as_deref() == Some("dialect");
    let mut icu_options = DisplayNamesOptions::default();
    icu_options.style = Some(match style {
        "short" => Style::Short,
        "narrow" => Style::Narrow,
        _ => Style::Long,
    });
    if !dialect {
        icu_options.language_display = LanguageDisplay::Standard;
    }
    rt.charge(super::DATA_UNITS)?;
    let prefs: DisplayNamesPreferences = (&resolved.data_locale).into();
    let data = &*rt.intl_data;
    // A locale without names of its own has the root's: none.
    let names = match kind {
        "language" => LocaleDisplayNamesFormatter::try_new_unstable(data, prefs, icu_options)
            .map_or(Names::None, |names| Names::Language(Box::new(names))),
        "region" => RegionDisplayNames::try_new_unstable(data, prefs, icu_options)
            .map_or(Names::None, Names::Region),
        "script" => ScriptDisplayNames::try_new_unstable(data, prefs, icu_options)
            .map_or(Names::None, Names::Script),
        "currency" => Names::Currency,
        _ => Names::None,
    };
    let slots = DisplayNamesSlots {
        locale: resolved.locale.to_string(),
        data_locale: resolved.data_locale,
        style,
        kind,
        fallback_code: fallback.as_deref() == Some("code"),
        dialect,
        names,
    };
    let slots = Slots::DisplayNames(Box::new(slots));
    Ok(rt.intl_object(&proto, slots).into())
}

fn slots_of<'a>(
    rt: &'a mut Runtime,
    this: &'a Value,
    method: &str,
) -> Result<&'a DisplayNamesSlots, Exception> {
    if !matches!(rt.intl_slots(this), Some(Slots::DisplayNames(_))) {
        return Err(rt.type_error(&format!(
            "Intl.DisplayNames.prototype.{method} needs an Intl.DisplayNames"
        )));
    }
    match rt.intl_slots(this) {
        Some(Slots::DisplayNames(slots)) => Ok(slots),
        _ => unreachable!("checked above"),
    }
}

/// CanonicalCodeForDisplayNames: `code` in its canonical form for `kind`, or `None` when it
/// is not well-formed.
fn canonical_code(kind: &str, code: &str) -> Option<String> {
    let alpha = |text: &str| text.bytes().all(|b| b.is_ascii_alphabetic());
    match kind {
        "language" => {
            let (held, language) = held_language(code);
            let locale = locale::canonical(&held)?;
            let four_letters = code.split('-').next().is_some_and(|l| l.len() == 4);
            let canonical = locale.to_string();
            (locale.extensions.is_empty() && !four_letters).then(|| match language {
                Some(language) => canonical.replacen(HELD, &language, 1),
                None => canonical,
            })
        }
        "region" => {
            let digits = code.len() == 3 && code.bytes().all(|b| b.is_ascii_digit());
            (code.len() == 2 && alpha(code) || digits).then(|| code.to_ascii_uppercase())
        }
        "script" => (code.len() == 4 && alpha(code)).then(|| {
            let lower = code.to_ascii_lowercase();
            lower[..1].to_ascii_uppercase() + &lower[1..]
        }),
        "calendar" => locale::is_type_sequence(code).then(|| {
            let lower = code.to_ascii_lowercase();
            match lower.as_str() {
                "ethiopic-amete-alem" => "ethioaa".to_string(),
                "islamicc" => "islamic-civil".to_string(),
                _ => lower,
            }
        }),
        "dateTimeField" => FIELDS.contains(&code).then(|| code.to_string()),
        _ => (code.len() == 3 && alpha(code)).then(|| code.to_ascii_uppercase()),
    }
}

/// A language of private use, which CLDR names nothing, held in the place of a language
/// subtag of five to eight letters: ICU4X parses two or three.
const HELD: &str = "qaa";

/// `code` with a language subtag of five to eight letters replaced by [`HELD`], and that
/// subtag, lowercase.
fn held_language(code: &str) -> (String, Option<String>) {
    let (first, rest) = code.split_once('-').unwrap_or((code, ""));
    match (5..=8).contains(&first.len()) && first.bytes().all(|b| b.is_ascii_alphabetic()) {
        true => {
            let rest = if rest.is_empty() {
                String::new()
            } else {
                format!("-{rest}")
            };
            (format!("{HELD}{rest}"), Some(first.to_ascii_lowercase()))
        }
        false => (code.to_string(), None),
    }
}

/// Whether `data` names the currency `code` in English.
pub(crate) fn has_currency_name(data: &super::Data, code: &str) -> bool {
    let Ok(attributes) = DataMarkerAttributes::try_from_str(code) else {
        return false;
    };
    let english =
        icu_locale_core::LanguageIdentifier::from(icu_locale_core::subtags::language!("en"));
    let locale = DataLocale::from(&english);
    let mut metadata = DataRequestMetadata::default();
    metadata.silent = true;
    let request = DataRequest {
        id: DataIdentifierBorrowed::for_marker_attributes_and_locale(attributes, &locale),
        metadata,
    };
    let loaded: Result<DataResponse<CurrencyDisplaynameV1>, _> = data.load(request);
    loaded.is_ok()
}

/// The name of the canonical `code` in the data, when it has one: a language without a name
/// of its own has one only for the fallback "code", which writes its code in the place of
/// its name.
fn name_of(data: &super::Data, slots: &DisplayNamesSlots, code: &str) -> Option<String> {
    match &slots.names {
        Names::Language(names) => {
            let (held, language) = held_language(code);
            let locale = locale::Locale::try_from_str(&held).ok()?;
            let bare = locale::Locale::from(locale.id.language);
            let named = names.of(&bare) != locale.id.language.as_str();
            let name = names.of(&locale);
            let language = language.unwrap_or_else(|| locale.id.language.to_string());
            let name = name.replacen(HELD, &language, 1);
            // ICU4X writes the code of a language it has no name for.
            (name != code && name != language && (named || slots.fallback_code)).then_some(name)
        }
        Names::Region(names) => names
            .of(Region::try_from_str(code).ok()?)
            .map(str::to_string),
        Names::Script(names) => names
            .of(Script::try_from_str(code).ok()?)
            .map(str::to_string),
        // The currencies `supportedValuesOf` lists, though CLDR names former ones too.
        Names::Currency if !super::negotiate::CURRENCIES.contains(&code) => None,
        Names::Currency => {
            let attributes = DataMarkerAttributes::try_from_str(code).ok()?;
            let locale = DataLocale::from(&slots.data_locale);
            let request = DataRequest {
                id: DataIdentifierBorrowed::for_marker_attributes_and_locale(attributes, &locale),
                ..Default::default()
            };
            let loaded: DataResponse<CurrencyDisplaynameV1> = data.load(request).ok()?;
            Some(loaded.payload.get().to_string())
        }
        Names::None => None,
    }
}

/// `Intl.DisplayNames.prototype.of(code)`.
fn of(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    slots_of(rt, &this, "of")?;
    let code = rt.to_string(&arg(args, 0))?;
    let code = rt.ascii(&code)?.unwrap_or_default();
    let kind = slots_of(rt, &this, "of")?.kind;
    rt.charge(1 + code.len() as u64 / BYTES_PER_UNIT + locale::sorting_units(&code))?;
    let Some(code) = canonical_code(kind, &code) else {
        return Err(rt.range_error(&format!("the code is not a well-formed {kind} code")));
    };
    if kind == "currency" {
        rt.charge(super::DATA_UNITS)?;
    }
    let data = rt.intl_data.clone();
    let slots = slots_of(rt, &this, "of")?;
    let fallback_code = slots.fallback_code;
    match name_of(&data, slots, &code) {
        Some(name) => Ok(rt.string(&name).into()),
        None if fallback_code => Ok(rt.string(&code).into()),
        None => Ok(Value::UNDEFINED),
    }
}

fn resolved_options(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let slots = slots_of(rt, &this, "resolvedOptions")?;
    let mut texts = vec![
        ("locale", slots.locale.clone()),
        ("style", slots.style.to_string()),
        ("type", slots.kind.to_string()),
        (
            "fallback",
            if slots.fallback_code { "code" } else { "none" }.to_string(),
        ),
    ];
    if slots.kind == "language" {
        let display = if slots.dialect { "dialect" } else { "standard" };
        texts.push(("languageDisplay", display.to_string()));
    }
    let object = rt.new_object();
    for (name, text) in texts {
        let value = rt.string(&text).into();
        rt.put_named(&object, name, value)?;
    }
    Ok(object.into())
}

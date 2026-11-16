//! Locale negotiation (ECMA-402 clause 9.2): the list of requested locales, the lookup and
//! best-fit matchers, ResolveLocale with its relevant extension keys, and the filter of
//! `supportedLocalesOf`; with the default locale the host gives and the values
//! `Intl.supportedValuesOf` lists.

use std::collections::HashSet;

use icu_locale_core::LanguageIdentifier;
use icu_locale_core::extensions::unicode::Unicode;
use icu_provider::prelude::*;

use super::locale::{self, Locale};
use super::options::{self, Options};
use crate::heap::Value;
use crate::object::JsObject;
use crate::runtime::{Exception, Room, Runtime};
use crate::string::JsString;

/// Which locales a service has data for.
pub type Available<'a> = &'a dyn Fn(&Locale) -> bool;

/// Whether ICU4X's compiled data has locale data for `locale`: a locale without variants
/// or extensions, of a place where it has a region, whose data does not fall back to the
/// root locale. The patterns of lists
/// stand for every service: each ICU4X component has data for the languages CLDR covers,
/// and every language's word for "and" differs from the root locale's comma, so its data is
/// never folded into the root's as identical data is.
pub fn data_available(locale: &Locale) -> bool {
    if !locale.extensions.is_empty()
        || !locale.id.variants.is_empty()
        || locale.id.language.is_unknown()
        || locale
            .id
            .region
            .is_some_and(|region| !is_place(region.as_str()))
    {
        return false;
    }
    let requested = DataLocale::from(&locale.id);
    let request = DataRequest {
        id: DataIdentifierBorrowed::for_marker_attributes_and_locale(
            icu_list::provider::ListFormatterPatterns::WIDE,
            &requested,
        ),
        metadata: {
            let mut metadata = DataRequestMetadata::default();
            metadata.silent = true;
            metadata
        },
    };
    let loaded: Result<DataResponse<icu_list::provider::ListAndV1>, _> =
        icu_list::provider::Baked.load(request);
    match loaded {
        Ok(response) => response
            .metadata
            .locale
            .is_none_or(|found| !found.language.is_unknown()),
        Err(_) => false,
    }
}

/// Whether `region` names a place a locale can be of: not a code of private use (AA, QM to
/// QZ, XA to XZ, ZZ) nor a grouping of countries (EU, EZ, UN).
fn is_place(region: &str) -> bool {
    let private = match region.as_bytes() {
        [b'Q', second] => (b'M'..=b'Z').contains(second),
        [b'X', _] => true,
        _ => matches!(region, "AA" | "ZZ"),
    };
    !private && !matches!(region, "EU" | "EZ" | "UN")
}

/// CanonicalizeLocaleList: the canonical locales `locales` names, each once, in order.
/// Reading each element is charged a unit and its tag's length, and each locale kept counts
/// against the memory cap by its size.
pub fn canonicalize_locale_list(
    rt: &mut Runtime,
    locales: &Value,
) -> Result<Vec<Locale>, Exception> {
    if locales.is_undefined() {
        return Ok(Vec::new());
    }
    let single = JsString::from_value(locales).is_some() || locale::is_locale(rt, locales);
    let object = match single {
        true => rt.new_array(vec![locales.clone()]),
        false => rt.to_object(locales)?,
    };
    let length = rt.length_of(&object)?;
    let mut seen: HashSet<Locale> = HashSet::new();
    let mut list: Vec<Locale> = Vec::new();
    let mut rooms: Vec<crate::heap::Ref<Room>> = Vec::new();
    for index in 0..length {
        rt.charge(1)?;
        let key = rt.index_key(index);
        if !rt.has_property(&object, key.atom())? {
            continue;
        }
        let value = rt.get(&object, key.atom(), &object.clone().into())?;
        if value.to_ref::<JsObject>().is_none() && JsString::from_value(&value).is_none() {
            return Err(rt.type_error("a locale is to be a string or an object"));
        }
        let locale = match locale::locale_of(rt, &value)? {
            Some(locale) => locale,
            None => {
                let tag = rt.to_string(&value)?;
                let text = rt.ascii(&tag)?;
                match locale::read(rt, text.as_deref().unwrap_or("_"))? {
                    Some(locale) => locale,
                    None => return Err(rt.range_error("a locale is not a valid language tag")),
                }
            }
        };
        if !seen.contains(&locale) {
            // Kept twice: in the set and in the list.
            rooms.push(rt.room(Room::KEY + 2 * locale::bytes(&locale))?);
            seen.insert(locale.clone());
            list.push(locale);
        }
    }
    Ok(list)
}

/// What a matcher found: the available locale, and the Unicode extension of the requested
/// locale it was found for.
#[derive(Clone, Debug, PartialEq)]
pub struct Matched {
    pub locale: Locale,
    pub extension: Option<Unicode>,
}

/// `locale` without its Unicode extension.
fn without_unicode(locale: &Locale) -> Locale {
    let mut bare = locale.clone();
    bare.extensions.unicode.clear();
    bare
}

/// BestAvailableLocale: `locale`, or the longest of its prefixes that ends before a
/// subtag, without a singleton left at its end, that `available` has. `available` has no
/// locale with variants or extensions, so the prefixes walked are the locale's language,
/// script and region.
pub fn best_available(available: Available, locale: &Locale) -> Option<Locale> {
    if available(locale) {
        return Some(locale.clone());
    }
    let id = &locale.id;
    let prefixes = [(id.script, id.region), (id.script, None), (None, None)];
    prefixes.into_iter().find_map(|(script, region)| {
        let mut prefix = LanguageIdentifier::from(id.language);
        prefix.script = script;
        prefix.region = region;
        let prefix = Locale::from(prefix);
        available(&prefix).then_some(prefix)
    })
}

/// LookupMatcher: the first requested locale available or one of its prefixes, else the
/// default locale.
pub fn lookup(available: Available, requested: &[Locale], default: &Locale) -> Matched {
    for locale in requested {
        let bare = without_unicode(locale);
        if let Some(found) = best_available(available, &bare) {
            let unicode = &locale.extensions.unicode;
            let extension = (!unicode.is_empty()).then(|| unicode.clone());
            return Matched {
                locale: found,
                extension,
            };
        }
    }
    Matched {
        locale: default.clone(),
        extension: None,
    }
}

/// BestFitMatcher: the lookup matcher, which already finds an available locale for every
/// locale that has one in its fallback chain.
pub fn best_fit(available: Available, requested: &[Locale], default: &Locale) -> Matched {
    lookup(available, requested, default)
}

/// What ResolveLocale gives: the locale, with the extension keywords it kept, and the
/// value of each relevant key.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub locale: Locale,
    /// The data locale: `locale` without its Unicode extension.
    pub data_locale: Locale,
    pub values: Vec<(&'static str, String)>,
}

impl Resolved {
    /// The value resolved for `key`.
    pub fn value(&self, key: &str) -> &str {
        let found = self.values.iter().find(|(name, _)| *name == key);
        found.map_or("", |(_, value)| value.as_str())
    }
}

/// The values a key takes in a locale, the default first.
pub type KeyValues<'a> = &'a dyn Fn(&str, &Locale) -> Vec<String>;

/// ResolveLocale: matches `requested` with `available` by `matcher` ("lookup" or "best
/// fit"), and resolves each of `keys` from the requested locale's extension and from
/// `options` (the value an option gave each key, when it gave one).
pub fn resolve(
    available: Available,
    requested: &[Locale],
    matcher: &str,
    keys: &[&'static str],
    options: &[(&str, Option<String>)],
    values: KeyValues,
    default: &Locale,
) -> Resolved {
    let matched = match matcher {
        "lookup" => lookup(available, requested, default),
        _ => best_fit(available, requested, default),
    };
    let mut found = matched.locale;
    let mut supported: Vec<(&str, String)> = Vec::new();
    let mut resolved = Vec::new();
    for key in keys {
        let key_values = values(key, &found);
        let mut value = key_values.first().cloned().unwrap_or_default();
        let mut addition = None;
        if let Some(extension) = &matched.extension {
            let keyword = icu_locale_core::extensions::unicode::Key::try_from_str(key).ok();
            let requested = keyword
                .and_then(|keyword| extension.keywords.get(&keyword).map(ToString::to_string));
            match requested {
                Some(requested) if !requested.is_empty() => {
                    if key_values.contains(&requested) {
                        value = requested;
                        addition = Some(value.clone());
                    }
                }
                Some(_) if key_values.iter().any(|value| value == "true") => {
                    value = "true".to_string();
                    addition = Some(String::new());
                }
                _ => {}
            }
        }
        if let Some((_, Some(option))) = options.iter().find(|(name, _)| name == key) {
            let mut option = option.to_ascii_lowercase();
            if let Some(canonical) = canonical_value(key, &option) {
                option = canonical;
            }
            if option.is_empty() {
                option = "true".to_string();
            }
            if option != value && key_values.contains(&option) {
                value = option;
                addition = None;
            }
        }
        if let Some(addition) = addition {
            supported.push((key, addition));
        }
        resolved.push((*key, value));
    }
    let data_locale = found.clone();
    for (key, value) in supported {
        locale::set_keyword(
            &mut found,
            key,
            Some(if value.is_empty() { "true" } else { &value }),
        );
    }
    locale::canonicalize(&mut found);
    Resolved {
        locale: found,
        data_locale,
        values: resolved,
    }
}

/// The canonical form of the value `value` of the Unicode extension key `key`.
fn canonical_value(key: &str, value: &str) -> Option<String> {
    let tag = format!("und-u-{key}-{value}");
    let locale = locale::canonical(&tag)?;
    locale::keyword(&locale, key)
}

/// FilterLocales: the requested locales whose locale, or one of its prefixes, is
/// available, each with its extensions; `localeMatcher` is read and checked.
pub fn supported_locales(
    rt: &mut Runtime,
    available: Available,
    requested: &[Locale],
    options: &Value,
) -> Result<Vec<Locale>, Exception> {
    let options = options::coerce_options_to_object(rt, options)?;
    matcher(rt, &options)?;
    let mut supported = Vec::new();
    for locale in requested {
        rt.charge(1)?;
        if best_available(available, &without_unicode(locale)).is_some() {
            supported.push(locale.clone());
        }
    }
    Ok(supported)
}

/// The option `localeMatcher`: "lookup" or "best fit".
pub fn matcher(rt: &mut Runtime, options: &Options) -> Result<String, Exception> {
    let matcher = options::get_string(
        rt,
        options,
        "localeMatcher",
        &["lookup", "best fit"],
        Some("best fit"),
    )?;
    Ok(matcher.unwrap_or_default())
}

/// `supportedLocalesOf(locales, options)` of a constructor whose data `available` has.
pub(crate) fn supported_locales_of(
    rt: &mut Runtime,
    available: Available,
    args: &[Value],
) -> crate::object::Completion {
    let requested = canonicalize_locale_list(rt, &crate::builtins::arg(args, 0))?;
    let supported = supported_locales(rt, available, &requested, &crate::builtins::arg(args, 1))?;
    let texts: Vec<String> = supported.iter().map(ToString::to_string).collect();
    Ok(rt.string_array(&texts).into())
}

impl Runtime {
    /// DefaultLocale: the host's, canonical and without a Unicode extension, or the
    /// longest of its prefixes the data has; `en` when it has none.
    pub fn default_locale(&mut self) -> Locale {
        let tag = self.host.default_locale();
        let locale = locale::canonical(&tag).map(|locale| without_unicode(&locale));
        let found = locale.and_then(|locale| best_available(&data_available, &locale));
        found.unwrap_or_else(|| {
            Locale::from(LanguageIdentifier::from(
                icu_locale_core::subtags::language!("en"),
            ))
        })
    }
}

/// `Intl.supportedValuesOf(key)`'s list for `key`, sorted, or `None` for a key it does
/// not take.
pub fn supported_values(key: &str) -> Option<Vec<String>> {
    let values: Vec<&'static str> = match key {
        "calendar" => CALENDARS.to_vec(),
        "collation" => COLLATIONS.to_vec(),
        "currency" => CURRENCIES
            .into_iter()
            .filter(|code| super::display_names::has_currency_name(code))
            .collect(),
        "numberingSystem" => NUMBERING_SYSTEMS.to_vec(),
        "timeZone" => return Some(super::timezone::available()),
        "unit" => UNITS.to_vec(),
        _ => return None,
    };
    let mut values: Vec<String> = values.into_iter().map(str::to_string).collect();
    values.sort_unstable();
    values.dedup();
    Some(values)
}

/// The current codes of ISO 4217 as ICU 78 lists them: the funds, the precious metals and the
/// codes kept for testing left out.
pub const CURRENCIES: [&str; 162] = [
    "AED", "AFN", "ALL", "AMD", "ANG", "AOA", "ARS", "AUD", "AWG", "AZN", "BAM", "BBD", "BDT",
    "BGN", "BHD", "BIF", "BMD", "BND", "BOB", "BRL", "BSD", "BTN", "BWP", "BYN", "BZD", "CAD",
    "CDF", "CHF", "CLP", "CNY", "COP", "CRC", "CUC", "CUP", "CVE", "CZK", "DJF", "DKK", "DOP",
    "DZD", "EGP", "ERN", "ETB", "EUR", "FJD", "FKP", "GBP", "GEL", "GHS", "GIP", "GMD", "GNF",
    "GTQ", "GYD", "HKD", "HNL", "HRK", "HTG", "HUF", "IDR", "ILS", "INR", "IQD", "IRR", "ISK",
    "JMD", "JOD", "JPY", "KES", "KGS", "KHR", "KMF", "KPW", "KRW", "KWD", "KYD", "KZT", "LAK",
    "LBP", "LKR", "LRD", "LSL", "LYD", "MAD", "MDL", "MGA", "MKD", "MMK", "MNT", "MOP", "MRU",
    "MUR", "MVR", "MWK", "MXN", "MYR", "MZN", "NAD", "NGN", "NIO", "NOK", "NPR", "NZD", "OMR",
    "PAB", "PEN", "PGK", "PHP", "PKR", "PLN", "PYG", "QAR", "RON", "RSD", "RUB", "RWF", "SAR",
    "SBD", "SCR", "SDG", "SEK", "SGD", "SHP", "SLE", "SLL", "SOS", "SRD", "SSP", "STN", "SVC",
    "SYP", "SZL", "THB", "TJS", "TMT", "TND", "TOP", "TRY", "TTD", "TWD", "TZS", "UAH", "UGX",
    "USD", "UYU", "UZS", "VES", "VND", "VUV", "WST", "XAF", "XCD", "XCG", "XDR", "XOF", "XPF",
    "XSU", "YER", "ZAR", "ZMW", "ZWG", "ZWL",
];

/// The calendars, by their Unicode extension values, that `icu_calendar` computes.
pub const CALENDARS: [&str; 16] = [
    "buddhist",
    "chinese",
    "coptic",
    "dangi",
    "ethioaa",
    "ethiopic",
    "gregory",
    "hebrew",
    "indian",
    "islamic-civil",
    "islamic-tbla",
    "islamic-umalqura",
    "iso8601",
    "japanese",
    "persian",
    "roc",
];

/// The collations CLDR tailors that `icu_collator` has, but "standard" and "search", which
/// ECMA-402 keeps out of the list.
pub const COLLATIONS: [&str; 12] = [
    "compat", "dict", "emoji", "eor", "phonebk", "phonetic", "pinyin", "searchjl", "stroke",
    "trad", "unihan", "zhuyin",
];

/// The numbering systems with simple digits: ECMA-402's Table 1 as CLDR 47 has it.
pub const NUMBERING_SYSTEMS: [&str; 78] = [
    "adlm", "ahom", "arab", "arabext", "bali", "beng", "bhks", "brah", "cakm", "cham", "deva",
    "diak", "fullwide", "gara", "gong", "gonm", "gujr", "gukh", "guru", "hanidec", "hmng", "hmnp",
    "java", "kali", "kawi", "khmr", "knda", "krai", "lana", "lanatham", "laoo", "latn", "lepc",
    "limb", "mathbold", "mathdbl", "mathmono", "mathsanb", "mathsans", "mlym", "modi", "mong",
    "mroo", "mtei", "mymr", "mymrepka", "mymrpao", "mymrshan", "mymrtlng", "nagm", "newa", "nkoo",
    "olck", "onao", "orya", "osma", "outlined", "rohg", "saur", "segment", "shrd", "sind", "sinh",
    "sora", "sund", "sunu", "takr", "talu", "tamldec", "telu", "thai", "tibt", "tirh", "tnsa",
    "tols", "vaii", "wara", "wcho",
];

/// The units ECMA-402 sanctions for `NumberFormat` (Table 2).
pub const UNITS: [&str; 45] = [
    "acre",
    "bit",
    "byte",
    "celsius",
    "centimeter",
    "day",
    "degree",
    "fahrenheit",
    "fluid-ounce",
    "foot",
    "gallon",
    "gigabit",
    "gigabyte",
    "gram",
    "hectare",
    "hour",
    "inch",
    "kilobit",
    "kilobyte",
    "kilogram",
    "kilometer",
    "liter",
    "megabit",
    "megabyte",
    "meter",
    "microsecond",
    "mile",
    "mile-scandinavian",
    "milliliter",
    "millimeter",
    "millisecond",
    "minute",
    "month",
    "nanosecond",
    "ounce",
    "percent",
    "petabyte",
    "pound",
    "second",
    "stone",
    "terabit",
    "terabyte",
    "week",
    "yard",
    "year",
];

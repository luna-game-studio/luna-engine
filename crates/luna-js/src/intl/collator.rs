//! `Intl.Collator` (ECMA-402 clause 10) over `icu_collator`, and the comparison
//! `String.prototype.localeCompare` makes with one.

use std::cmp::Ordering;

use icu_collator::options::{AlternateHandling, CaseLevel, CollatorOptions, Strength};
use icu_collator::provider::CollationMetadataV1;
use icu_collator::{Collator, CollatorPreferences};
use icu_provider::prelude::*;

use super::locale::{self, Locale};
use super::negotiate;
use super::options;
use super::{Member, Slots};
use crate::builtins::arg;
use crate::heap::{Ref, Tracer, Value};
use crate::object::{Call, Class, Completion, JsObject};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Room, Runtime};
use crate::string::JsString;

/// What a `Collator` holds.
pub struct CollatorSlots {
    locale: String,
    search: bool,
    sensitivity: &'static str,
    ignore_punctuation: bool,
    collation: String,
    numeric: bool,
    case_first: &'static str,
    collator: Collator,
    /// The function `compare` gives, once made.
    bound_compare: Value,
}

impl CollatorSlots {
    pub(crate) fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.bound_compare);
    }
}

pub(super) fn install(rt: &mut Runtime, intl: &crate::object::Object) {
    let constructor = rt.intl_constructor(
        intl,
        "Collator",
        0,
        Some(call),
        construct,
        Intrinsic::IntlCollatorPrototype,
        &[("supportedLocalesOf", 1, supported_locales_of)],
        &[
            Member::Getter("compare", compare_getter),
            Member::Method("resolvedOptions", 0, resolved_options),
        ],
    );
    rt.set_intrinsic(Intrinsic::IntlCollator, constructor.into());
}

fn supported_locales_of(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    negotiate::supported_locales_of(call.rt, args)
}

/// `Intl.Collator(...)` without `new`: a new one all the same.
fn call(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let constructor = call.rt.intrinsic(Intrinsic::IntlCollator);
    let slots = create(call.rt, &arg(args, 0), &arg(args, 1))?;
    let slots = Slots::Collator(Box::new(slots));
    Ok(call
        .rt
        .new_intl(&constructor, Intrinsic::IntlCollatorPrototype, slots)?
        .into())
}

fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let new_target = call.new_target.clone();
    let slots = create(call.rt, &arg(args, 0), &arg(args, 1))?;
    let slots = Slots::Collator(Box::new(slots));
    Ok(call
        .rt
        .new_intl(&new_target, Intrinsic::IntlCollatorPrototype, slots)?
        .into())
}

/// Whether `data` has the collation `co` for `locale` or for a locale it falls back to.
pub(crate) fn has_collation(data: &super::Data, locale: &Locale, co: &str) -> bool {
    let Ok(attributes) = DataMarkerAttributes::try_from_str(co) else {
        return false;
    };
    let data_locale = DataLocale::from(&locale.id);
    let mut metadata = DataRequestMetadata::default();
    metadata.silent = true;
    let request = DataRequest {
        id: DataIdentifierBorrowed::for_marker_attributes_and_locale(attributes, &data_locale),
        metadata,
    };
    DataProvider::<CollationMetadataV1>::load(data, request).is_ok()
}

/// The values the relevant keys `co`, `kf` and `kn` take in `locale` with `data`: the default
/// first, the empty string for the default collation.
fn key_values(data: &super::Data, key: &str, locale: &Locale) -> Vec<String> {
    let values: Vec<&str> = match key {
        "co" => std::iter::once("")
            .chain(
                negotiate::COLLATIONS
                    .iter()
                    .copied()
                    .filter(|co| has_collation(data, locale, co)),
            )
            .collect(),
        "kf" => vec!["false", "lower", "upper"],
        "kn" => vec!["false", "true"],
        _ => Vec::new(),
    };
    values.into_iter().map(str::to_string).collect()
}

/// InitializeCollator, without the object: the resolved options and the ICU4X collator.
fn create(rt: &mut Runtime, locales: &Value, options: &Value) -> Result<CollatorSlots, Exception> {
    let requested = negotiate::canonicalize_locale_list(rt, locales)?;
    let options = options::coerce_options_to_object(rt, options)?;
    let usage = options::get_string(rt, &options, "usage", &["sort", "search"], Some("sort"))?;
    let search = usage.as_deref() == Some("search");
    let matcher = negotiate::matcher(rt, &options)?;
    let collation = options::get_string(rt, &options, "collation", &[], None)?;
    if collation
        .as_deref()
        .is_some_and(|co| !locale::is_type_sequence(co))
    {
        return Err(rt.range_error("collation is not a Unicode type"));
    }
    let numeric = options::get_boolean(rt, &options, "numeric", None)?;
    let numeric = numeric.map(|numeric| numeric.to_string());
    let case_first = options::get_string(
        rt,
        &options,
        "caseFirst",
        &["upper", "lower", "false"],
        None,
    )?;
    let explicit_case_first = case_first.is_some();
    let default = rt.default_locale();
    let resolved = negotiate::resolve(
        &|locale: &super::locale::Locale| rt.intl_data.available(locale),
        &requested,
        &matcher,
        &["co", "kf", "kn"],
        &[("co", collation), ("kf", case_first), ("kn", numeric)],
        &|key: &str, locale: &Locale| key_values(&rt.intl_data, key, locale),
        &default,
    );
    let sensitivity = options::get_string(
        rt,
        &options,
        "sensitivity",
        &["base", "accent", "case", "variant"],
        None,
    )?;
    let ignore_punctuation = options::get_boolean(rt, &options, "ignorePunctuation", None)?;
    let explicit_case_first =
        explicit_case_first || locale::keyword(&resolved.locale, "kf").is_some();
    // The collator loads its data for the data locale with the resolved keys.
    let mut data_locale = resolved.data_locale.clone();
    let co = resolved.value("co").to_string();
    let co_key = match (search, co.is_empty()) {
        (true, _) => Some("search"),
        (false, false) => Some(co.as_str()),
        (false, true) => None,
    };
    locale::set_keyword(&mut data_locale, "co", co_key);
    let case_first = match resolved.value("kf") {
        "upper" => "upper",
        "lower" => "lower",
        _ => "false",
    };
    if explicit_case_first {
        locale::set_keyword(&mut data_locale, "kf", Some(case_first));
    }
    let numeric = resolved.value("kn") == "true";
    locale::set_keyword(&mut data_locale, "kn", Some(&numeric.to_string()));
    let sensitivity = match sensitivity.as_deref() {
        Some("base") => "base",
        Some("accent") => "accent",
        Some("case") => "case",
        _ => "variant",
    };
    let mut collator_options = CollatorOptions::default();
    collator_options.strength = Some(match sensitivity {
        "base" | "case" => Strength::Primary,
        "accent" => Strength::Secondary,
        _ => Strength::Tertiary,
    });
    if sensitivity == "case" {
        collator_options.case_level = Some(CaseLevel::On);
    }
    collator_options.alternate_handling = ignore_punctuation.map(|ignore| match ignore {
        true => AlternateHandling::Shifted,
        false => AlternateHandling::NonIgnorable,
    });
    rt.charge(super::DATA_UNITS)?;
    let prefs = CollatorPreferences::from(&data_locale);
    let data = &*rt.intl_data;
    let collator = Collator::try_new_unstable(data, prefs, collator_options)
        .or_else(|_| Collator::try_new_unstable(data, Default::default(), collator_options));
    let collator = collator.map_err(|_| super::no_data(rt, "Collator"))?;
    let used = collator.as_borrowed().resolved_options();
    let case_first = match (explicit_case_first, used.case_first) {
        (true, _) => case_first,
        (false, icu_collator::preferences::CollationCaseFirst::Upper) => "upper",
        (false, icu_collator::preferences::CollationCaseFirst::Lower) => "lower",
        (false, _) => "false",
    };
    Ok(CollatorSlots {
        locale: resolved.locale.to_string(),
        search,
        sensitivity,
        ignore_punctuation: used.alternate_handling == AlternateHandling::Shifted,
        collation: if co.is_empty() { "default".into() } else { co },
        numeric,
        case_first,
        collator,
        bound_compare: Value::UNDEFINED,
    })
}

fn slots_of<'a>(rt: &'a Runtime, this: &'a Value) -> Option<&'a CollatorSlots> {
    match rt.intl_slots(this) {
        Some(Slots::Collator(slots)) => Some(slots),
        _ => None,
    }
}

fn this_slots<'a>(
    rt: &'a mut Runtime,
    this: &'a Value,
    method: &str,
) -> Result<&'a CollatorSlots, Exception> {
    if slots_of(rt, this).is_none() {
        return Err(rt.type_error(&format!(
            "Intl.Collator.prototype.{method} needs an Intl.Collator"
        )));
    }
    Ok(slots_of(rt, this).expect("a Collator"))
}

/// The getter of `compare`: a function bound to this `Collator`, made once.
fn compare_getter(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let bound = this_slots(call.rt, &this, "compare")?.bound_compare.clone();
    if !bound.is_undefined() {
        return Ok(bound);
    }
    let function = call.rt.native_function("", 2, bound_compare, this.clone());
    let object = this.to_ref::<JsObject>().expect("a Collator");
    if let Class::Intl(slots) = call.rt.heap.get_mut(&object).class_mut()
        && let Slots::Collator(slots) = slots.as_mut()
    {
        slots.bound_compare = function.clone().into();
    }
    Ok(function.into())
}

fn bound_compare(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let collator = call.data.clone();
    let x = call.rt.to_string(&arg(args, 0))?;
    let y = call.rt.to_string(&arg(args, 1))?;
    let (x, y, _room) = read_pair(call.rt, &x, &y)?;
    let slots = slots_of(call.rt, &collator).expect("bound to a Collator");
    Ok(order(slots.collator.as_borrowed().compare_utf16(&x, &y)))
}

/// Two strings' code units, and the room comparing them takes.
type Pair = (Vec<u16>, Vec<u16>, Ref<Room>);

/// The code units of the strings CompareStrings compares, stream-safe. Comparing them is
/// charged a unit per [`super::TEXT_UNITS`] code units and per [`NON_STARTERS_PER_UNIT`]
/// non-starters, and [`HELD_PER_UNIT`] bytes a code unit count against the memory cap while
/// they are compared.
fn read_pair(rt: &mut Runtime, x: &JsString, y: &JsString) -> Result<Pair, Exception> {
    let length = (x.len() + y.len()) as u64;
    rt.charge(1 + length / super::TEXT_UNITS)?;
    let room = rt.room(length * HELD_PER_UNIT)?;
    let ((x, x_marks), (y, y_marks)) = (stream_safe(x), stream_safe(y));
    rt.charge((x_marks + y_marks) as u64 / NON_STARTERS_PER_UNIT)?;
    Ok((x, y, room))
}

/// The bytes the host holds for each code unit of two strings it compares, at most: their
/// copies, and what ICU4X's collator keeps of the text it steps back over and looks ahead
/// at, 37 bytes a unit measured on a run of marks.
const HELD_PER_UNIT: u64 = 40;

/// The non-starters a unit of fuel pays for beside the code units: ICU4X reorders a run of
/// them and looks for contractions across it.
const NON_STARTERS_PER_UNIT: u64 = 1;

/// The most non-starters in a row a compared text keeps, as UAX #15's stream-safe text format
/// has it: ICU4X's collator reorders and matches contractions across a run whole, in time
/// that grows with the square of its length.
const MAX_NON_STARTERS: usize = 30;

/// `text`'s code units with U+034F COMBINING GRAPHEME JOINER, which collation ignores, before
/// each non-starter that would make a run longer than [`MAX_NON_STARTERS`]. A non-starter
/// is counted as its canonical decomposition has it: U+0344 and three Tibetan vowel signs
/// decompose to two. With the count of non-starters.
fn stream_safe(text: &JsString) -> (Vec<u16>, usize) {
    let units: Vec<u16> = text.units().collect();
    let mut out = Vec::with_capacity(units.len());
    let (mut at, mut run, mut marks) = (0, 0, 0);
    while at < units.len() {
        let (code, width) = match (units[at], units.get(at + 1)) {
            (high @ 0xD800..=0xDBFF, Some(&low @ 0xDC00..=0xDFFF)) => {
                let code = 0x10000 + ((u32::from(high) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
                (code, 2)
            }
            (unit, _) => (u32::from(unit), 1),
        };
        let non_starters = match code {
            0x0344 | 0x0F73 | 0x0F75 | 0x0F81 => 2,
            code if crate::unicode::combining_class(code) != 0 => 1,
            _ => 0,
        };
        if non_starters == 0 {
            run = 0;
        } else if run + non_starters > MAX_NON_STARTERS {
            out.push(0x034F);
            run = 0;
        }
        run += non_starters;
        marks += non_starters;
        out.extend_from_slice(&units[at..at + width]);
        at += width;
    }
    (out, marks)
}

/// -1, 0 or 1.
fn order(ordering: Ordering) -> Value {
    Value::number(match ordering {
        Ordering::Less => -1.0,
        Ordering::Equal => 0.0,
        Ordering::Greater => 1.0,
    })
}

/// `String.prototype.localeCompare`: `x` and `y` compared by a collator made for `locales`
/// and `options`.
pub(crate) fn locale_compare(
    rt: &mut Runtime,
    x: &JsString,
    y: &JsString,
    locales: &Value,
    options: &Value,
) -> Completion {
    let slots = create(rt, locales, options)?;
    let (x, y, _room) = read_pair(rt, x, y)?;
    Ok(order(slots.collator.as_borrowed().compare_utf16(&x, &y)))
}

fn resolved_options(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let slots = this_slots(rt, &this, "resolvedOptions")?;
    let texts = [
        ("locale", slots.locale.clone()),
        ("usage", if slots.search { "search" } else { "sort" }.into()),
        ("sensitivity", slots.sensitivity.into()),
    ];
    let (ignore, collation, numeric, case_first) = (
        slots.ignore_punctuation,
        slots.collation.clone(),
        slots.numeric,
        slots.case_first,
    );
    let object = rt.new_object();
    for (name, text) in texts {
        let value = rt.string(&text).into();
        rt.put_named(&object, name, value)?;
    }
    rt.put_named(&object, "ignorePunctuation", Value::boolean(ignore))?;
    let collation = rt.string(&collation).into();
    rt.put_named(&object, "collation", collation)?;
    rt.put_named(&object, "numeric", Value::boolean(numeric))?;
    let case_first = rt.string(case_first).into();
    rt.put_named(&object, "caseFirst", case_first)?;
    Ok(object.into())
}

//! `Intl.Collator` (ECMA-402 clause 10) over `icu_collator`, and the comparison
//! `String.prototype.localeCompare` makes with one.

use std::cmp::Ordering;

use icu_collator::options::{AlternateHandling, CaseLevel, CollatorOptions, Strength};
use icu_collator::provider::{Baked, CollationMetadataV1};
use icu_collator::{Collator, CollatorBorrowed, CollatorPreferences};
use icu_provider::prelude::*;

use super::locale::{self, Locale};
use super::negotiate::{self, data_available};
use super::options;
use super::{Member, Slots};
use crate::builtins::arg;
use crate::heap::{Ref, Tracer, Value};
use crate::limits::BYTES_PER_UNIT;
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
    collator: CollatorBorrowed<'static>,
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
    negotiate::supported_locales_of(call.rt, &data_available, args)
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

/// Whether the compiled data has the collation `co` for `locale` or for a locale it falls
/// back to.
fn has_collation(locale: &Locale, co: &str) -> bool {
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
    DataProvider::<CollationMetadataV1>::load(&Baked, request).is_ok()
}

/// The values the relevant keys `co`, `kf` and `kn` take in `locale`: the default first,
/// the empty string for the default collation.
fn key_values(key: &str, locale: &Locale) -> Vec<String> {
    let values: Vec<&str> = match key {
        "co" => std::iter::once("")
            .chain(
                negotiate::COLLATIONS
                    .iter()
                    .copied()
                    .filter(|co| has_collation(locale, co)),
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
        &data_available,
        &requested,
        &matcher,
        &["co", "kf", "kn"],
        &[("co", collation), ("kf", case_first), ("kn", numeric)],
        &key_values,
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
    let collator = Collator::try_new(prefs, collator_options)
        .or_else(|_| Collator::try_new(Default::default(), collator_options))
        .expect("compiled collation data has a root");
    let used = collator.resolved_options();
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
    Ok(order(slots.collator.compare_utf16(&x, &y)))
}

/// Two strings' code units, and the room their copies take.
type Pair = (Vec<u16>, Vec<u16>, Ref<Room>);

/// The code units of the strings CompareStrings compares. Reading them is charged a unit
/// per 64 code units, and the copies count against the memory cap while they are kept.
fn read_pair(rt: &mut Runtime, x: &JsString, y: &JsString) -> Result<Pair, Exception> {
    let length = (x.len() + y.len()) as u64;
    rt.charge(1 + length / BYTES_PER_UNIT)?;
    let room = rt.room(length * 2)?;
    Ok((x.units().collect(), y.units().collect(), room))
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
    Ok(order(slots.collator.compare_utf16(&x, &y)))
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

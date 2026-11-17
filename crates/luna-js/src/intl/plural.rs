//! `Intl.PluralRules` (ECMA-402 clause 17) over `icu_plurals`: cardinal and ordinal rules,
//! and the plural ranges of `selectRange`.

use fixed_decimal::Decimal;
use icu_plurals::{PluralCategory, PluralRules, PluralRulesWithRanges};

use super::negotiate;
use super::number::{self, Digits};
use super::options;
use super::{Member, Slots};
use crate::builtins::arg;
use crate::heap::Value;
use crate::object::{Call, Completion};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};

/// What a `PluralRules` holds.
pub struct PluralRulesSlots {
    locale: String,
    ordinal: bool,
    digits: Digits,
    rules: PluralRulesWithRanges<PluralRules>,
}

pub(super) fn install(rt: &mut Runtime, intl: &crate::object::Object) {
    rt.intl_constructor(
        intl,
        "PluralRules",
        0,
        None,
        construct,
        Intrinsic::IntlPluralRulesPrototype,
        &[("supportedLocalesOf", 1, supported_locales_of)],
        &[
            Member::Method("select", 1, select),
            Member::Method("selectRange", 2, select_range),
            Member::Method("resolvedOptions", 0, resolved_options),
        ],
    );
}

fn supported_locales_of(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    negotiate::supported_locales_of(call.rt, args)
}

/// InitializePluralRules.
fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let new_target = call.new_target.clone();
    let rt = &mut *call.rt;
    let requested = negotiate::canonicalize_locale_list(rt, &arg(args, 0))?;
    let options = options::coerce_options_to_object(rt, &arg(args, 1))?;
    let matcher = negotiate::matcher(rt, &options)?;
    let kind = options::get_string(
        rt,
        &options,
        "type",
        &["cardinal", "ordinal"],
        Some("cardinal"),
    )?;
    let ordinal = kind.as_deref() == Some("ordinal");
    let digits = number::digit_options(rt, &options, 0, 3, false)?;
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
    rt.charge(super::DATA_UNITS)?;
    let prefs = (&resolved.data_locale).into();
    let data = &*rt.intl_data;
    let rules = match ordinal {
        true => PluralRulesWithRanges::try_new_ordinal_unstable(data, prefs),
        false => PluralRulesWithRanges::try_new_cardinal_unstable(data, prefs),
    };
    let rules = rules
        .or_else(|_| PluralRulesWithRanges::try_new_cardinal_unstable(data, Default::default()));
    let rules = rules.map_err(|_| super::no_data(rt, "PluralRules"))?;
    let slots = PluralRulesSlots {
        locale: resolved.locale.to_string(),
        ordinal,
        digits,
        rules,
    };
    let slots = Slots::PluralRules(Box::new(slots));
    Ok(rt
        .new_intl(&new_target, Intrinsic::IntlPluralRulesPrototype, slots)?
        .into())
}

fn slots_of<'a>(
    rt: &'a mut Runtime,
    this: &'a Value,
    method: &str,
) -> Result<&'a PluralRulesSlots, Exception> {
    if !matches!(rt.intl_slots(this), Some(Slots::PluralRules(_))) {
        return Err(rt.type_error(&format!(
            "Intl.PluralRules.prototype.{method} needs an Intl.PluralRules"
        )));
    }
    match rt.intl_slots(this) {
        Some(Slots::PluralRules(slots)) => Ok(slots),
        _ => unreachable!("checked above"),
    }
}

/// The CLDR name of `category`.
fn name(category: PluralCategory) -> &'static str {
    match category {
        PluralCategory::Zero => "zero",
        PluralCategory::One => "one",
        PluralCategory::Two => "two",
        PluralCategory::Few => "few",
        PluralCategory::Many => "many",
        PluralCategory::Other => "other",
    }
}

/// ResolvePlural: `n` formatted as the digit options say, then its category; `None` for a
/// Number that is not finite, whose category is "other".
fn resolve(slots: &PluralRulesSlots, n: f64) -> Option<Decimal> {
    if !n.is_finite() {
        return None;
    }
    Some(slots.digits.format(&super::decimal::exact(n)))
}

fn select(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    slots_of(call.rt, &this, "select")?;
    let n = call.rt.to_number(&arg(args, 0))?;
    let slots = slots_of(call.rt, &this, "select")?;
    let category = match resolve(slots, n) {
        Some(formatted) => slots.rules.rules().category_for(&formatted),
        None => PluralCategory::Other,
    };
    call.rt.charge(1)?;
    Ok(call.rt.string(name(category)).into())
}

fn select_range(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    slots_of(call.rt, &this, "selectRange")?;
    let (start, end) = (arg(args, 0), arg(args, 1));
    if start.is_undefined() || end.is_undefined() {
        return Err(call.rt.type_error("selectRange needs a start and an end"));
    }
    let x = call.rt.to_number(&start)?;
    let y = call.rt.to_number(&end)?;
    if x.is_nan() || y.is_nan() {
        return Err(call.rt.range_error("selectRange's ends may not be NaN"));
    }
    let slots = slots_of(call.rt, &this, "selectRange")?;
    let category = match (resolve(slots, x), resolve(slots, y)) {
        (Some(start), Some(end)) if start == end => slots.rules.rules().category_for(&start),
        (Some(start), Some(end)) => slots.rules.category_for_range(&start, &end),
        _ => PluralCategory::Other,
    };
    call.rt.charge(1)?;
    Ok(call.rt.string(name(category)).into())
}

fn resolved_options(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let slots = slots_of(rt, &this, "resolvedOptions")?;
    let (locale, ordinal, digits) = (slots.locale.clone(), slots.ordinal, slots.digits.clone());
    let categories: Vec<String> = slots
        .rules
        .rules()
        .categories()
        .map(|c| name(c).to_string())
        .collect();
    let object = rt.new_object();
    let locale = rt.string(&locale).into();
    rt.put_named(&object, "locale", locale)?;
    let kind = rt
        .string(if ordinal { "ordinal" } else { "cardinal" })
        .into();
    rt.put_named(&object, "type", kind)?;
    digits.report(rt, &object)?;
    let categories = rt.string_array(&categories).into();
    rt.put_named(&object, "pluralCategories", categories)?;
    digits.report_rounding(rt, &object)?;
    Ok(object.into())
}

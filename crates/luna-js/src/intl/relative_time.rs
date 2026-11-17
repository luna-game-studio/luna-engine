//! `Intl.RelativeTimeFormat` (ECMA-402 clause 18) over `icu_experimental`'s relative time
//! formatter, whose number is written by a `NumberFormat` as the specification has it.

use fixed_decimal::{Sign, UnsignedRoundingMode};
use icu_experimental::relativetime::options::Numeric;
use icu_experimental::relativetime::{
    RelativeTimeFormatter, RelativeTimeFormatterOptions, RelativeTimeFormatterPreferences,
};
use writeable::{Part, PartsWrite, Writeable};

use super::decimal::{self, Mv};
use super::list::pick;
use super::negotiate;
use super::number;
use super::options;
use super::{Member, Slots, locale};
use crate::builtins::arg;
use crate::heap::{Tracer, Value};
use crate::object::{Call, Completion};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};

const STYLES: [&str; 3] = ["long", "short", "narrow"];
const UNITS: [&str; 8] = [
    "second", "minute", "hour", "day", "week", "month", "quarter", "year",
];

/// What a `RelativeTimeFormat` holds.
pub struct RelativeTimeFormatSlots {
    locale: String,
    data_locale: locale::Locale,
    style: &'static str,
    auto: bool,
    numbering_system: String,
    /// The `NumberFormat` its numbers are written with.
    number_format: Value,
}

impl RelativeTimeFormatSlots {
    pub(crate) fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.number_format);
    }
}

pub(super) fn install(rt: &mut Runtime, intl: &crate::object::Object) {
    rt.intl_constructor(
        intl,
        "RelativeTimeFormat",
        0,
        None,
        construct,
        Intrinsic::IntlRelativeTimeFormatPrototype,
        &[("supportedLocalesOf", 1, supported_locales_of)],
        &[
            Member::Method("format", 2, format),
            Member::Method("formatToParts", 2, format_to_parts),
            Member::Method("resolvedOptions", 0, resolved_options),
        ],
    );
}

fn supported_locales_of(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    negotiate::supported_locales_of(call.rt, args)
}

/// InitializeRelativeTimeFormat.
fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let new_target = call.new_target.clone();
    let rt = &mut *call.rt;
    let requested = negotiate::canonicalize_locale_list(rt, &arg(args, 0))?;
    let options = options::coerce_options_to_object(rt, &arg(args, 1))?;
    let matcher = negotiate::matcher(rt, &options)?;
    let nu = options::get_string(rt, &options, "numberingSystem", &[], None)?;
    if nu
        .as_deref()
        .is_some_and(|nu| !locale::is_type_sequence(nu))
    {
        return Err(rt.range_error("numberingSystem is not a Unicode type"));
    }
    let default = rt.default_locale();
    let resolved = negotiate::resolve(
        &|locale: &super::locale::Locale| rt.intl_data.available(locale),
        &requested,
        &matcher,
        &["nu"],
        &[("nu", nu)],
        &|key: &str, locale: &locale::Locale| number::numbering_systems(&rt.intl_data, key, locale),
        &default,
    );
    let style = options::get_string(rt, &options, "style", &STYLES, Some("long"))?;
    let numeric =
        options::get_string(rt, &options, "numeric", &["always", "auto"], Some("always"))?;
    let locale = resolved.locale.to_string();
    let numbering_system = resolved.value("nu").to_string();
    let number_options = rt.object_with_proto(&Value::NULL);
    let nu = rt.string(&numbering_system).into();
    rt.put_named(&number_options, "numberingSystem", nu)?;
    let constructor = rt.intrinsic(Intrinsic::IntlNumberFormat);
    let locales = rt.string(&locale).into();
    let number_format = number::create(rt, &constructor, &locales, &number_options.into())?;
    rt.charge(super::DATA_UNITS)?;
    let slots = RelativeTimeFormatSlots {
        locale,
        data_locale: resolved.data_locale,
        style: pick(style, &STYLES),
        auto: numeric.as_deref() == Some("auto"),
        numbering_system,
        number_format,
    };
    let slots = Slots::RelativeTimeFormat(Box::new(slots));
    Ok(rt
        .new_intl(
            &new_target,
            Intrinsic::IntlRelativeTimeFormatPrototype,
            slots,
        )?
        .into())
}

fn slots_of<'a>(
    rt: &'a mut Runtime,
    this: &'a Value,
    method: &str,
) -> Result<&'a RelativeTimeFormatSlots, Exception> {
    if !matches!(rt.intl_slots(this), Some(Slots::RelativeTimeFormat(_))) {
        return Err(rt.type_error(&format!(
            "Intl.RelativeTimeFormat.prototype.{method} needs an Intl.RelativeTimeFormat"
        )));
    }
    match rt.intl_slots(this) {
        Some(Slots::RelativeTimeFormat(slots)) => Ok(slots),
        _ => unreachable!("checked above"),
    }
}

/// ICU4X's formatter of `unit` in `style`, `auto` or not, from `data` for `locale` or the
/// root locale; `None` when the data has neither.
fn formatter(
    data: &super::Data,
    locale: &locale::Locale,
    style: &str,
    unit: &str,
    auto: bool,
) -> Option<RelativeTimeFormatter> {
    type New = fn(
        &super::Data,
        RelativeTimeFormatterPreferences,
        RelativeTimeFormatterOptions,
    ) -> Result<RelativeTimeFormatter, icu_provider::DataError>;
    let constructors: [[New; 8]; 3] = [
        [
            RelativeTimeFormatter::try_new_long_second_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_long_minute_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_long_hour_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_long_day_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_long_week_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_long_month_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_long_quarter_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_long_year_unstable::<super::Data>,
        ],
        [
            RelativeTimeFormatter::try_new_short_second_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_short_minute_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_short_hour_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_short_day_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_short_week_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_short_month_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_short_quarter_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_short_year_unstable::<super::Data>,
        ],
        [
            RelativeTimeFormatter::try_new_narrow_second_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_narrow_minute_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_narrow_hour_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_narrow_day_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_narrow_week_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_narrow_month_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_narrow_quarter_unstable::<super::Data>,
            RelativeTimeFormatter::try_new_narrow_year_unstable::<super::Data>,
        ],
    ];
    let row = STYLES.iter().position(|s| *s == style).unwrap_or(0);
    let column = UNITS.iter().position(|u| *u == unit).unwrap_or(0);
    let numeric = if auto { Numeric::Auto } else { Numeric::Always };
    let options = RelativeTimeFormatterOptions::default().with_numeric(numeric);
    let new = constructors[row][column];
    new(data, locale.into(), options)
        .or_else(|_| new(data, Default::default(), options))
        .ok()
}

/// A sink for a relative time's text: the number's runs and the pattern's.
#[derive(Default)]
struct Collect {
    depth: usize,
    out: Vec<(bool, String)>,
}

impl core::fmt::Write for Collect {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        let number = self.depth > 0;
        match self.out.last_mut() {
            Some((is_number, so_far)) if *is_number == number => so_far.push_str(text),
            _ if text.is_empty() => {}
            _ => self.out.push((number, text.to_string())),
        }
        Ok(())
    }
}

impl PartsWrite for Collect {
    type SubPartsWrite = Collect;

    fn with_part(
        &mut self,
        part: Part,
        mut f: impl FnMut(&mut Self::SubPartsWrite) -> core::fmt::Result,
    ) -> core::fmt::Result {
        let number = part.category != "relativetime";
        self.depth += usize::from(number);
        let result = f(self);
        self.depth -= usize::from(number);
        result
    }
}

/// PartitionRelativeTimePattern: the parts of `value` `unit`s from now, a number's parts
/// carrying the unit.
fn partition(
    rt: &mut Runtime,
    this: &Value,
    args: &[Value],
    method: &str,
) -> Result<Vec<number::Part3>, Exception> {
    slots_of(rt, this, method)?;
    let value = rt.to_number(&arg(args, 0))?;
    let unit = rt.to_string(&arg(args, 1))?;
    let unit = rt.ascii(&unit)?.unwrap_or_default();
    if !value.is_finite() {
        return Err(rt.range_error("a relative time is a finite number"));
    }
    // SingularRelativeTimeUnit.
    let singular = unit.strip_suffix('s').unwrap_or(&unit);
    let Some(unit) = UNITS.iter().copied().find(|u| *u == singular) else {
        return Err(rt.range_error("the unit is not a relative time unit"));
    };
    rt.charge(super::DATA_UNITS)?;
    let data = rt.intl_data.clone();
    let slots = slots_of(rt, this, method)?;
    // The locale's word for a day or year away, when ToString(value) names one: only an
    // integer from -9 to 9 can.
    let auto = slots.auto && value.fract() == 0.0 && value.abs() < 10.0;
    let icu = formatter(&data, &slots.data_locale, slots.style, unit, auto);
    let number_format = slots.number_format.clone();
    let icu = icu.ok_or_else(|| super::no_data(rt, "RelativeTimeFormat"))?;
    let past = value < 0.0 || (value == 0.0 && value.is_sign_negative() && !auto);
    // ResolvePlural's digits: at most three fraction digits, rounded half away from zero.
    let mut plural = decimal::exact(value.abs());
    plural
        .absolute
        .round_with_mode(-3, UnsignedRoundingMode::HalfExpand);
    plural.absolute.trim_end();
    let sign = if past { Sign::Negative } else { Sign::None };
    let mut sink = Collect::default();
    let _ = icu.format(plural.with_sign(sign)).write_to_parts(&mut sink);
    let x = Mv::Finite(decimal::exact(value.abs()));
    let mut parts = Vec::new();
    for (is_number, text) in sink.out {
        match is_number {
            false => parts.push(("literal", text, None)),
            true => {
                let number = number::partition(rt, &number_format, &x)?;
                parts.extend(
                    number
                        .into_iter()
                        .map(|(kind, text)| (kind, text, Some(unit))),
                );
            }
        }
    }
    Ok(parts)
}

fn format(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let parts = partition(call.rt, &this, args, "format")?;
    let parts: Vec<number::Part2> = parts
        .into_iter()
        .map(|(kind, text, _)| (kind, text))
        .collect();
    number::join(call.rt, &parts)
}

fn format_to_parts(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let parts = partition(call.rt, &this, args, "formatToParts")?;
    number::parts_array_with(call.rt, &parts, "unit")
}

fn resolved_options(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let slots = slots_of(rt, &this, "resolvedOptions")?;
    let texts = [
        ("locale", slots.locale.clone()),
        ("style", slots.style.to_string()),
        (
            "numeric",
            if slots.auto { "auto" } else { "always" }.to_string(),
        ),
        ("numberingSystem", slots.numbering_system.clone()),
    ];
    let object = rt.new_object();
    for (name, text) in texts {
        let value = rt.string(&text).into();
        rt.put_named(&object, name, value)?;
    }
    Ok(object.into())
}

//! `Intl.DurationFormat` (ECMA-402 clause 13) over `icu_experimental`'s duration formatter.
//! The options are read and resolved here as the specification has it, and handed to ICU4X
//! whole, so its own defaults never apply.

use icu_experimental::duration::options::{
    BaseStyle, DayStyle, DurationFormatterOptions, FieldDisplay, FractionalDigits, HourStyle,
    MicroSecondStyle, MilliSecondStyle, MinuteStyle, MonthStyle, NanoSecondStyle, SecondStyle,
    WeekStyle, YearStyle,
};
use icu_experimental::duration::{
    Duration, DurationFormatter, DurationFormatterPreferences, DurationSign,
    ValidatedDurationFormatterOptions,
};
use writeable::{Part, PartsWrite, Writeable};

use super::list::pick;
use super::negotiate;
use super::number::{self, Part2};
use super::options::{self, Options};
use super::{Member, Slots, locale};
use crate::builtins::arg;
use crate::heap::Value;
use crate::object::{Call, Completion, JsObject, Object};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};
use crate::string::JsString;

const STYLES: [&str; 4] = ["long", "short", "narrow", "digital"];
/// The units in the order of the specification's table, with the styles each takes.
const UNITS: [(&str, &[&str]); 10] = [
    ("years", &["long", "short", "narrow"]),
    ("months", &["long", "short", "narrow"]),
    ("weeks", &["long", "short", "narrow"]),
    ("days", &["long", "short", "narrow"]),
    ("hours", &["long", "short", "narrow", "numeric", "2-digit"]),
    (
        "minutes",
        &["long", "short", "narrow", "numeric", "2-digit"],
    ),
    (
        "seconds",
        &["long", "short", "narrow", "numeric", "2-digit"],
    ),
    ("milliseconds", &["long", "short", "narrow", "numeric"]),
    ("microseconds", &["long", "short", "narrow", "numeric"]),
    ("nanoseconds", &["long", "short", "narrow", "numeric"]),
];
/// Every style a unit can resolve to.
const UNIT_STYLES: [&str; 6] = [
    "long",
    "short",
    "narrow",
    "numeric",
    "2-digit",
    "fractional",
];
/// The singular names of the units, as a part's `unit` gives them.
const SINGULAR: [&str; 10] = [
    "year",
    "month",
    "week",
    "day",
    "hour",
    "minute",
    "second",
    "millisecond",
    "microsecond",
    "nanosecond",
];

/// What a `DurationFormat` holds.
pub struct DurationFormatSlots {
    locale: String,
    numbering_system: String,
    style: &'static str,
    /// Each unit's style, and whether it is always displayed.
    units: [(&'static str, bool); 10],
    fractional_digits: Option<u8>,
    formatter: DurationFormatter,
    /// The locale's minus sign, in its numbering system.
    minus: String,
}

pub(super) fn install(rt: &mut Runtime, intl: &Object) {
    rt.intl_constructor(
        intl,
        "DurationFormat",
        0,
        None,
        construct,
        Intrinsic::IntlDurationFormatPrototype,
        &[("supportedLocalesOf", 1, supported_locales_of)],
        &[
            Member::Method("format", 1, format),
            Member::Method("formatToParts", 1, format_to_parts),
            Member::Method("resolvedOptions", 0, resolved_options),
        ],
    );
}

fn supported_locales_of(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    negotiate::supported_locales_of(call.rt, args)
}

/// GetDurationUnitOptions, with ValidateDurationUnitStyle: the style and display of `unit`.
fn unit_options(
    rt: &mut Runtime,
    options: &Options,
    unit: usize,
    base: &str,
    previous: &str,
) -> Result<(&'static str, bool), Exception> {
    let (name, styles) = UNITS[unit];
    let style = options::get_string(rt, options, name, styles, None)?;
    let mut always = true;
    let numeric_before = matches!(previous, "fractional" | "numeric" | "2-digit");
    let mut style = match style {
        Some(style) => pick(Some(style), &UNIT_STYLES),
        None if base == "digital" => {
            always = matches!(name, "hours" | "minutes" | "seconds");
            if unit < 4 { "short" } else { "numeric" }
        }
        None if numeric_before => {
            always = matches!(name, "minutes" | "seconds");
            "numeric"
        }
        None => {
            always = false;
            pick(Some(base.to_string()), &UNIT_STYLES)
        }
    };
    if style == "numeric" && unit >= 7 {
        style = "fractional";
        always = false;
    }
    let display_name = format!("{name}Display");
    let default = if always { "always" } else { "auto" };
    let display = options::get_string(
        rt,
        options,
        &display_name,
        &["auto", "always"],
        Some(default),
    )?;
    let always = display.as_deref() == Some("always");
    if always && style == "fractional" {
        return Err(rt.range_error(&format!("{name} cannot always show as a fraction")));
    }
    if previous == "fractional" && style != "fractional" {
        return Err(rt.range_error(&format!("{name} follows a fraction, so is one too")));
    }
    if matches!(previous, "numeric" | "2-digit") {
        if !matches!(style, "fractional" | "numeric" | "2-digit") {
            return Err(rt.range_error(&format!("{name} follows a numeric unit, so is one too")));
        }
        if matches!(name, "minutes" | "seconds") {
            style = "2-digit";
        }
    }
    Ok((style, always))
}

/// ICU4X's options for the resolved styles and displays.
fn icu_options(
    base: &str,
    units: &[(&str, bool); 10],
    fractional_digits: Option<u8>,
) -> DurationFormatterOptions {
    macro_rules! style {
        ($enum:ident, $style:expr) => {
            Some(match $style {
                "long" => $enum::Long,
                "short" => $enum::Short,
                "narrow" => $enum::Narrow,
                _ => style!(@numeric $enum, $style),
            })
        };
        (@numeric YearStyle, $_style:expr) => { YearStyle::Short };
        (@numeric MonthStyle, $_style:expr) => { MonthStyle::Short };
        (@numeric WeekStyle, $_style:expr) => { WeekStyle::Short };
        (@numeric DayStyle, $_style:expr) => { DayStyle::Short };
        (@numeric MilliSecondStyle, $_style:expr) => { MilliSecondStyle::Numeric };
        (@numeric MicroSecondStyle, $_style:expr) => { MicroSecondStyle::Numeric };
        (@numeric NanoSecondStyle, $_style:expr) => { NanoSecondStyle::Numeric };
        (@numeric $enum:ident, $style:expr) => {
            if $style == "2-digit" { $enum::TwoDigit } else { $enum::Numeric }
        };
    }
    let display = |unit: usize| {
        Some(match units[unit].1 {
            true => FieldDisplay::Always,
            false => FieldDisplay::Auto,
        })
    };
    let mut options = DurationFormatterOptions::default();
    options.base = match base {
        "long" => BaseStyle::Long,
        "narrow" => BaseStyle::Narrow,
        "digital" => BaseStyle::Digital,
        _ => BaseStyle::Short,
    };
    options.year = style!(YearStyle, units[0].0);
    options.month = style!(MonthStyle, units[1].0);
    options.week = style!(WeekStyle, units[2].0);
    options.day = style!(DayStyle, units[3].0);
    options.hour = style!(HourStyle, units[4].0);
    options.minute = style!(MinuteStyle, units[5].0);
    options.second = style!(SecondStyle, units[6].0);
    options.millisecond = style!(MilliSecondStyle, units[7].0);
    options.microsecond = style!(MicroSecondStyle, units[8].0);
    options.nanosecond = style!(NanoSecondStyle, units[9].0);
    options.year_visibility = display(0);
    options.month_visibility = display(1);
    options.week_visibility = display(2);
    options.day_visibility = display(3);
    options.hour_visibility = display(4);
    options.minute_visibility = display(5);
    options.second_visibility = display(6);
    options.millisecond_visibility = display(7);
    options.microsecond_visibility = display(8);
    options.nanosecond_visibility = display(9);
    options.fractional_digits =
        fractional_digits.map_or(FractionalDigits::ShowAll, FractionalDigits::Fixed);
    options
}

/// InitializeDurationFormat.
fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let new_target = call.new_target.clone();
    let rt = &mut *call.rt;
    let requested = negotiate::canonicalize_locale_list(rt, &arg(args, 0))?;
    let options = options::get_options_object(rt, &arg(args, 1))?;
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
    let style = options::get_string(rt, &options, "style", &STYLES, Some("short"))?;
    let style = pick(style, &STYLES);
    let mut units = [("", false); 10];
    let mut previous = "";
    for (unit, slot) in units.iter_mut().enumerate() {
        *slot = unit_options(rt, &options, unit, style, previous)?;
        if (4..9).contains(&unit) {
            previous = slot.0;
        }
    }
    let fractional_digits = options::get_number(rt, &options, "fractionalDigits", 0, 9, None)?
        .map(|digits| digits as u8);
    let numbering_system = resolved.value("nu").to_string();
    let validated =
        ValidatedDurationFormatterOptions::validate(icu_options(style, &units, fractional_digits));
    let Ok(validated) = validated else {
        return Err(rt.range_error("the duration's options do not go together"));
    };
    rt.charge(super::DATA_UNITS)?;
    let mut data_locale = resolved.data_locale.clone();
    locale::set_keyword(&mut data_locale, "nu", Some(&numbering_system));
    let prefs: DurationFormatterPreferences = (&data_locale).into();
    let data = &*rt.intl_data;
    let formatter = DurationFormatter::try_new_unstable(data, prefs, validated)
        .or_else(|_| DurationFormatter::try_new_unstable(data, Default::default(), validated));
    let formatter = formatter.map_err(|_| super::no_data(rt, "DurationFormat"))?;
    let data = &*rt.intl_data;
    let minus = icu_decimal::DecimalFormatter::try_new_unstable(
        data,
        (&data_locale).into(),
        Default::default(),
    )
    .map(|decimal| {
        let text = decimal.format_to_string(&fixed_decimal::Decimal::from(-1));
        let one = text.chars().last().map_or(0, char::len_utf8);
        text[..text.len() - one].to_string()
    })
    .unwrap_or_else(|_| "-".to_string());
    let slots = DurationFormatSlots {
        locale: resolved.locale.to_string(),
        numbering_system,
        style,
        units,
        fractional_digits,
        formatter,
        minus,
    };
    let slots = Slots::DurationFormat(Box::new(slots));
    Ok(rt
        .new_intl(&new_target, Intrinsic::IntlDurationFormatPrototype, slots)?
        .into())
}

fn slots_of<'a>(
    rt: &'a mut Runtime,
    this: &'a Value,
    method: &str,
) -> Result<&'a DurationFormatSlots, Exception> {
    if !matches!(rt.intl_slots(this), Some(Slots::DurationFormat(_))) {
        return Err(rt.type_error(&format!(
            "Intl.DurationFormat.prototype.{method} needs an Intl.DurationFormat"
        )));
    }
    match rt.intl_slots(this) {
        Some(Slots::DurationFormat(slots)) => Ok(slots),
        _ => unreachable!("checked above"),
    }
}

/// A duration's fields, whole and positive, in the order of the specification's table, and
/// its sign.
struct Fields {
    values: [u128; 10],
    negative: bool,
}

/// ToDurationRecord with IsValidDuration: the fields of `input`, read in alphabetical order.
fn to_duration(rt: &mut Runtime, input: &Value) -> Result<Fields, Exception> {
    let Some(object) = input.to_ref::<JsObject>() else {
        return Err(match JsString::from_value(input).is_some() {
            true => rt.range_error("a duration is an object, not a string"),
            false => rt.type_error("a duration is an object"),
        });
    };
    // Alphabetical, with each one's place in the specification's table.
    const READ: [(&str, usize); 10] = [
        ("days", 3),
        ("hours", 4),
        ("microseconds", 8),
        ("milliseconds", 7),
        ("minutes", 5),
        ("months", 1),
        ("nanoseconds", 9),
        ("seconds", 6),
        ("weeks", 2),
        ("years", 0),
    ];
    let mut fields = [0f64; 10];
    let mut any = false;
    for (name, at) in READ {
        let value = rt.get_named(&object, name)?;
        if value.is_undefined() {
            continue;
        }
        any = true;
        let number = rt.to_number(&value)?;
        if !number.is_finite() || number.fract() != 0.0 {
            return Err(rt.range_error(&format!("the duration's {name} is not an integer")));
        }
        fields[at] = number + 0.0;
    }
    if !any {
        return Err(rt.type_error("a duration has at least one of its fields"));
    }
    // IsValidDuration: one sign, years, months and weeks below 2^32, and the rest below
    // 2^53 seconds.
    let negative = fields.iter().any(|field| *field < 0.0);
    if negative && fields.iter().any(|field| *field > 0.0) {
        return Err(rt.range_error("a duration's fields have one sign"));
    }
    let fields = fields.map(f64::abs);
    if fields[..3].iter().any(|field| *field >= 4_294_967_296.0) || too_long(fields) {
        return Err(rt.range_error("the duration is too long"));
    }
    // Below 2^53 seconds, nanoseconds take fewer than 84 bits.
    Ok(Fields {
        values: fields.map(|field| field as u128),
        negative,
    })
}

/// The digits of a field past ICU4X's u64 that it is given: the field's last 18, which decide
/// its plural form, after a 1.
const KEPT_DIGITS: u128 = 1_000_000_000_000_000_000;

/// ICU4X's duration of `fields`, and each field it holds in place of one past its u64.
fn icu_duration(fields: &Fields) -> (Duration, [Option<u128>; 10]) {
    let mut big = [None; 10];
    let mut field = |at: usize| {
        let value = fields.values[at];
        u64::try_from(value).unwrap_or_else(|_| {
            big[at] = Some(value);
            (KEPT_DIGITS + value % KEPT_DIGITS) as u64
        })
    };
    let mut duration = Duration::new();
    duration.sign = match fields.negative {
        true => DurationSign::Negative,
        false => DurationSign::Positive,
    };
    duration.years = field(0);
    duration.months = field(1);
    duration.weeks = field(2);
    duration.days = field(3);
    duration.hours = field(4);
    duration.minutes = field(5);
    duration.seconds = field(6);
    duration.milliseconds = field(7);
    duration.microseconds = field(8);
    duration.nanoseconds = field(9);
    (duration, big)
}

/// A piece of a formatted duration: its kind, its text and its unit.
type Piece = (&'static str, String, Option<&'static str>);

/// `pieces` with those of the unit `at` replaced by the parts a `NumberFormat` of the unit
/// makes of `value`, signed where ICU4X wrote the unit's sign.
fn write_whole(
    rt: &mut Runtime,
    mut pieces: Vec<Piece>,
    at: usize,
    value: u128,
    slots: (&str, &str, &str),
) -> Result<Vec<Piece>, Exception> {
    let (locale, numbering_system, style) = slots;
    let unit = SINGULAR[at];
    let Some(start) = pieces.iter().position(|piece| piece.2 == Some(unit)) else {
        return Ok(pieces);
    };
    let length = pieces[start..]
        .iter()
        .take_while(|piece| piece.2 == Some(unit))
        .count();
    let negative = pieces[start..start + length]
        .iter()
        .any(|piece| piece.0 == "minusSign");
    let options = rt.object_with_proto(&Value::NULL);
    for (name, text) in [
        ("style", "unit"),
        ("unit", unit),
        ("unitDisplay", style),
        ("numberingSystem", numbering_system),
    ] {
        let text = rt.string(text).into();
        rt.put_named(&options, name, text)?;
    }
    let constructor = rt.intrinsic(Intrinsic::IntlNumberFormat);
    let locales = rt.string(locale).into();
    let format = number::create(rt, &constructor, &locales, &options.into())?;
    let mut decimal = fixed_decimal::Decimal::from(value);
    if negative {
        decimal.sign = fixed_decimal::Sign::Negative;
    }
    let parts = number::partition(rt, &format, &super::decimal::Mv::Finite(decimal))?;
    let parts = parts
        .into_iter()
        .map(|(kind, text)| (kind, text, Some(unit)));
    pieces.splice(start..start + length, parts);
    Ok(pieces)
}

/// Whether the days to nanoseconds of `fields`, all positive integers, come to 2^53
/// seconds or more.
fn too_long(fields: [f64; 10]) -> bool {
    const NANOS: [i128; 7] = [
        86_400_000_000_000,
        3_600_000_000_000,
        60_000_000_000,
        1_000_000_000,
        1_000_000,
        1_000,
        1,
    ];
    let mut total: i128 = 0;
    for (field, nanos) in fields[3..].iter().zip(NANOS) {
        // Above 2^100 a field alone is too long, and i128 still holds it exactly.
        if *field >= 2f64.powi(100) {
            return true;
        }
        let Some(sum) = (*field as i128)
            .checked_mul(nanos)
            .and_then(|nanos| total.checked_add(nanos))
        else {
            return true;
        };
        total = sum;
    }
    total >= (1i128 << 53) * 1_000_000_000
}

/// Moves the whole units out of each fractional unit into the unit above it, which shows
/// them as its fraction's integer part: ICU4X drops what milliseconds carry into seconds.
fn carry_fractions(values: &mut [u128; 10], units: &[(&str, bool); 10]) {
    for unit in [9, 8, 7] {
        if units[unit].0 == "fractional" {
            values[unit - 1] += values[unit] / 1000;
            values[unit] %= 1000;
        }
    }
}

/// A sink for a formatted duration's parts: the unit each piece is of, and the kind of a
/// number's piece.
#[derive(Default)]
struct Collect {
    unit: Option<&'static str>,
    number: Option<&'static str>,
    out: Vec<Piece>,
}

impl core::fmt::Write for Collect {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        if text.is_empty() {
            return Ok(());
        }
        // A unit's text outside its number is the unit's name, for now.
        let kind = match (self.number, self.unit) {
            (Some(kind), _) => kind,
            (None, Some(_)) => "unit",
            (None, None) => "literal",
        };
        match self.out.last_mut() {
            Some((last, so_far, unit)) if *last == kind && *unit == self.unit => {
                so_far.push_str(text)
            }
            _ => self.out.push((kind, text.to_string(), self.unit)),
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
        let (unit, number) = (self.unit, self.number);
        match part.category {
            "unit" => self.unit = SINGULAR.iter().copied().find(|u| *u == part.value),
            "decimal" => self.number = Some(number::part_type(&part)),
            _ => {}
        }
        let result = f(self);
        (self.unit, self.number) = (unit, number);
        result
    }
}

/// PartitionDurationFormatPattern: the parts of `args[0]` as `this` formats it, each
/// number's and unit name's carrying its unit; a unit name's spaces are literals.
fn partition(
    rt: &mut Runtime,
    this: &Value,
    args: &[Value],
    method: &str,
) -> Result<Vec<number::Part3>, Exception> {
    slots_of(rt, this, method)?;
    let mut fields = to_duration(rt, &arg(args, 0))?;
    let slots = slots_of(rt, this, method)?;
    carry_fractions(&mut fields.values, &slots.units);
    let (duration, big) = icu_duration(&fields);
    let mut sink = Collect::default();
    let _ = slots.formatter.format(&duration).write_to_parts(&mut sink);
    let styles = slots.units;
    let (locale, numbering_system) = (slots.locale.clone(), slots.numbering_system.clone());
    // ICU4X leaves out the sign of a unit with a fraction in a style with names.
    let signed = sink.out.iter().any(|piece| piece.0 == "minusSign");
    let first = sink.out.iter().position(|piece| piece.0 == "integer");
    if fields.negative
        && !signed
        && let Some(first) = first
    {
        let unit = sink.out[first].2;
        sink.out
            .insert(first, ("minusSign", slots.minus.clone(), unit));
    }
    for (at, value) in big.iter().enumerate() {
        if let Some(value) = *value {
            let slots = (locale.as_str(), numbering_system.as_str(), styles[at].0);
            sink.out = write_whole(rt, sink.out, at, value, slots)?;
        }
    }
    let numeric = |unit: Option<&str>| {
        let at = SINGULAR.iter().position(|singular| Some(*singular) == unit);
        at.is_some_and(|at| matches!(styles[at].0, "numeric" | "2-digit" | "fractional"))
    };
    let mut parts: Vec<number::Part3> = Vec::new();
    for (kind, text, unit) in sink.out {
        // A numeric unit is written without grouping (useGrouping false).
        if kind == "group" && numeric(unit) {
            continue;
        }
        if kind != "unit" {
            match parts.last_mut() {
                Some((last, so_far, of)) if *last == kind && *of == unit => so_far.push_str(&text),
                _ => parts.push((kind, text, unit)),
            }
            continue;
        }
        let name = text.trim_matches(char::is_whitespace);
        let start = text.len() - text.trim_start_matches(char::is_whitespace).len();
        let end = start + name.len();
        if start > 0 {
            parts.push(("literal", text[..start].to_string(), unit));
        }
        if !name.is_empty() {
            parts.push(("unit", name.to_string(), unit));
        }
        if end < text.len() {
            parts.push(("literal", text[end..].to_string(), unit));
        }
    }
    let length: usize = parts.iter().map(|(_, text, _)| text.len()).sum();
    rt.charge(parts.len() as u64 + length as u64 / crate::limits::BYTES_PER_UNIT)?;
    Ok(parts)
}

fn format(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let parts = partition(call.rt, &this, args, "format")?;
    let parts: Vec<Part2> = parts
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
    let mut texts = vec![
        ("locale".to_string(), slots.locale.clone()),
        (
            "numberingSystem".to_string(),
            slots.numbering_system.clone(),
        ),
        ("style".to_string(), slots.style.to_string()),
    ];
    for ((name, _), (style, always)) in UNITS.iter().zip(slots.units) {
        let style = if style == "fractional" {
            "numeric"
        } else {
            style
        };
        texts.push((name.to_string(), style.to_string()));
        let display = if always { "always" } else { "auto" };
        texts.push((format!("{name}Display"), display.to_string()));
    }
    let digits = slots.fractional_digits;
    let object = rt.new_object();
    for (name, text) in texts {
        let value = rt.string(&text).into();
        rt.put_named(&object, &name, value)?;
    }
    if let Some(digits) = digits {
        rt.put_named(
            &object,
            "fractionalDigits",
            Value::number(f64::from(digits)),
        )?;
    }
    Ok(object.into())
}

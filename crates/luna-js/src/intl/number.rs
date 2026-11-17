//! `Intl.NumberFormat` (ECMA-402 clause 16) and what `PluralRules` shares with it: the digit
//! options and FormatNumericToString.
//!
//! The digits are rounded here, exactly, with every rounding mode, priority and increment;
//! `icu_decimal`'s formatter writes them in the locale's digits with its separators, and the
//! affixes of each style come from ICU4X's data: the locale's signs, the compact patterns of
//! `icu_decimal`'s compact formatter, and the currency, percent and unit patterns of
//! `icu_experimental`, located around the number those formatters write.

use fixed_decimal::{
    Decimal, RoundingIncrement, Sign, SignedRoundingMode, UnsignedDecimal, UnsignedRoundingMode,
};
use icu_decimal::options::{
    CompactDecimalFormatterOptions, DecimalFormatterOptions, GroupingStrategy,
};
use icu_decimal::{CompactDecimalFormatter, DecimalFormatter};
use icu_experimental::dimension::currency::formatter::CurrencyFormatter;
use icu_experimental::dimension::currency::options::{CurrencyFormatterOptions, CurrencyUsage};
use icu_experimental::dimension::percent::formatter::PercentFormatter;
use icu_locale_core::preferences::extensions::unicode::keywords::CurrencyType;
use icu_plurals::PluralRules;
use writeable::{Part, PartsWrite, Writeable};

use super::decimal::Mv;
use super::locale::{self, Locale};
use super::negotiate;
use super::options::{self, BooleanOrString, Options};
use super::{Member, Slots};
use crate::builtins::arg;
use crate::heap::{Tracer, Value};
use crate::limits::BYTES_PER_UNIT;
use crate::object::{Call, Completion, JsObject, Object};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};

/// How the digits are rounded: ECMA-402's [[RoundingType]].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoundingType {
    FractionDigits,
    SignificantDigits,
    MorePrecision,
    LessPrecision,
}

/// The digit options of `NumberFormat` and `PluralRules` (SetNumberFormatDigitOptions).
#[derive(Clone, Debug)]
pub struct Digits {
    pub minimum_integer: u8,
    pub minimum_fraction: u8,
    pub maximum_fraction: u8,
    pub minimum_significant: u8,
    pub maximum_significant: u8,
    pub rounding_type: RoundingType,
    pub computed_priority: &'static str,
    pub increment: u16,
    pub mode: &'static str,
    pub strip_if_integer: bool,
}

const ROUNDING_MODES: [&str; 9] = [
    "ceil",
    "floor",
    "expand",
    "trunc",
    "halfCeil",
    "halfFloor",
    "halfExpand",
    "halfTrunc",
    "halfEven",
];
const INCREMENTS: [u16; 15] = [
    1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000,
];

/// SetNumberFormatDigitOptions.
pub fn digit_options(
    rt: &mut Runtime,
    options: &Options,
    mnfd_default: u8,
    mxfd_default: u8,
    compact: bool,
) -> Result<Digits, Exception> {
    let minimum_integer =
        options::get_number(rt, options, "minimumIntegerDigits", 1, 21, Some(1))?.unwrap_or(1);
    let mnfd = options::read(rt, options, "minimumFractionDigits")?;
    let mxfd = options::read(rt, options, "maximumFractionDigits")?;
    let mnsd = options::read(rt, options, "minimumSignificantDigits")?;
    let mxsd = options::read(rt, options, "maximumSignificantDigits")?;
    let increment =
        options::get_number(rt, options, "roundingIncrement", 1, 5000, Some(1))?.unwrap_or(1);
    if !INCREMENTS.contains(&(increment as u16)) {
        return Err(rt.range_error("roundingIncrement is not one of the increments ECMA-402 lists"));
    }
    let mode = options::get_string(
        rt,
        options,
        "roundingMode",
        &ROUNDING_MODES,
        Some("halfExpand"),
    )?;
    let mode = static_str(&ROUNDING_MODES, mode.as_deref());
    let priority = ["auto", "morePrecision", "lessPrecision"];
    let priority = options::get_string(rt, options, "roundingPriority", &priority, Some("auto"))?;
    let trailing = options::get_string(
        rt,
        options,
        "trailingZeroDisplay",
        &["auto", "stripIfInteger"],
        Some("auto"),
    )?;
    let mxfd_default = if increment != 1 {
        mnfd_default
    } else {
        mxfd_default
    };
    let has_sd = !mnsd.is_undefined() || !mxsd.is_undefined();
    let has_fd = !mnfd.is_undefined() || !mxfd.is_undefined();
    let (mut need_sd, mut need_fd) = (true, true);
    let priority = priority.unwrap_or_default();
    if priority == "auto" {
        need_sd = has_sd;
        if need_sd || (!has_fd && compact) {
            need_fd = false;
        }
    }
    let mut digits = Digits {
        minimum_integer: minimum_integer as u8,
        minimum_fraction: 0,
        maximum_fraction: 0,
        minimum_significant: 1,
        maximum_significant: 21,
        rounding_type: RoundingType::FractionDigits,
        computed_priority: "auto",
        increment: increment as u16,
        mode,
        strip_if_integer: trailing.as_deref() == Some("stripIfInteger"),
    };
    if need_sd && has_sd {
        let minimum =
            options::default_number(rt, &mnsd, 1, 21, Some(1), "minimumSignificantDigits")?
                .unwrap_or(1);
        let maximum =
            options::default_number(rt, &mxsd, minimum, 21, Some(21), "maximumSignificantDigits")?
                .unwrap_or(21);
        (digits.minimum_significant, digits.maximum_significant) = (minimum as u8, maximum as u8);
    }
    if need_fd {
        if has_fd {
            let minimum =
                options::default_number(rt, &mnfd, 0, 100, None, "minimumFractionDigits")?;
            let maximum =
                options::default_number(rt, &mxfd, 0, 100, None, "maximumFractionDigits")?;
            let (minimum, maximum) = match (minimum, maximum) {
                (None, Some(maximum)) => (i32::from(mnfd_default).min(maximum), maximum),
                (Some(minimum), None) => (minimum, i32::from(mxfd_default).max(minimum)),
                (Some(minimum), Some(maximum)) if minimum > maximum => {
                    return Err(
                        rt.range_error("minimumFractionDigits is more than maximumFractionDigits")
                    );
                }
                (Some(minimum), Some(maximum)) => (minimum, maximum),
                (None, None) => unreachable!("has fraction digits"),
            };
            (digits.minimum_fraction, digits.maximum_fraction) = (minimum as u8, maximum as u8);
        } else {
            (digits.minimum_fraction, digits.maximum_fraction) = (mnfd_default, mxfd_default);
        }
    }
    if !need_sd && !need_fd {
        digits.maximum_significant = 2;
        digits.rounding_type = RoundingType::MorePrecision;
        digits.computed_priority = "morePrecision";
    } else if priority == "auto" {
        digits.rounding_type = match need_sd {
            true => RoundingType::SignificantDigits,
            false => RoundingType::FractionDigits,
        };
    } else {
        (digits.rounding_type, digits.computed_priority) = match priority.as_str() {
            "morePrecision" => (RoundingType::MorePrecision, "morePrecision"),
            _ => (RoundingType::LessPrecision, "lessPrecision"),
        };
    }
    if increment != 1 {
        if digits.rounding_type != RoundingType::FractionDigits {
            return Err(rt.type_error("roundingIncrement needs fraction digits to round to"));
        }
        if digits.maximum_fraction != digits.minimum_fraction {
            return Err(rt.range_error(
                "roundingIncrement needs minimumFractionDigits equal to maximumFractionDigits",
            ));
        }
    }
    Ok(digits)
}

/// The `&'static str` of `value` among `list`; the first one when it is not there.
fn static_str(list: &[&'static str], value: Option<&str>) -> &'static str {
    list.iter()
        .find(|item| Some(**item) == value)
        .copied()
        .unwrap_or(list[0])
}

/// What GetUnsignedRoundingMode gives for `mode` and a value whose sign is `negative`.
fn unsigned_mode(mode: &str, negative: bool) -> UnsignedRoundingMode {
    use UnsignedRoundingMode::*;
    match (mode, negative) {
        ("ceil", false) | ("floor", true) | ("expand", _) => Expand,
        ("ceil", true) | ("floor", false) | ("trunc", _) => Trunc,
        ("halfCeil", false) | ("halfFloor", true) | ("halfExpand", _) => HalfExpand,
        ("halfCeil", true) | ("halfFloor", false) | ("halfTrunc", _) => HalfTrunc,
        _ => HalfEven,
    }
}

/// The result of rounding: the digits, and the magnitude rounded at.
struct Rounded {
    value: UnsignedDecimal,
    magnitude: i16,
}

/// ToRawPrecision of `x`, not negative.
fn raw_precision(x: &UnsignedDecimal, min: u8, max: u8, mode: UnsignedRoundingMode) -> Rounded {
    let mut value = x.clone();
    let (min, max) = (i16::from(min), i16::from(max));
    if value.is_zero() {
        let mut zero = UnsignedDecimal::from(0u32);
        zero.pad_end(-(min - 1));
        return Rounded {
            value: zero,
            magnitude: -(max - 1),
        };
    }
    let e = value.nonzero_magnitude_start();
    let magnitude = e - max + 1;
    round(&mut value, magnitude, mode, RoundingIncrement::MultiplesOf1);
    let e = value.nonzero_magnitude_start();
    value.trim_end();
    value.pad_end((e - min + 1).min(0));
    Rounded {
        value,
        magnitude: e - max + 1,
    }
}

/// ToRawFixed of `x`, not negative.
fn raw_fixed(
    x: &UnsignedDecimal,
    min: u8,
    max: u8,
    increment: u16,
    mode: UnsignedRoundingMode,
) -> Rounded {
    let mut value = x.clone();
    let (mut position, mut step) = (-i16::from(max), increment);
    while step >= 10 && step % 10 == 0 {
        position += 1;
        step /= 10;
    }
    let increment = match step {
        2 => RoundingIncrement::MultiplesOf2,
        5 => RoundingIncrement::MultiplesOf5,
        25 => RoundingIncrement::MultiplesOf25,
        _ => RoundingIncrement::MultiplesOf1,
    };
    round(&mut value, position, mode, increment);
    value.trim_end();
    value.pad_end(-i16::from(min));
    Rounded {
        value,
        magnitude: -i16::from(max),
    }
}

fn round(
    value: &mut UnsignedDecimal,
    position: i16,
    mode: UnsignedRoundingMode,
    increment: RoundingIncrement,
) {
    let mut signed = Decimal::new(Sign::None, value.clone());
    signed.round_with_mode_and_increment(position, SignedRoundingMode::Unsigned(mode), increment);
    *value = signed.absolute;
}

impl Digits {
    /// FormatNumericToString of `x`, a decimal: rounded and padded as these options say,
    /// its sign kept (negative zero when a negative value rounds to zero).
    pub fn format(&self, x: &Decimal) -> Decimal {
        let negative = x.sign == Sign::Negative;
        let mode = unsigned_mode(self.mode, negative);
        let magnitude = &x.absolute;
        let fixed = || {
            raw_fixed(
                magnitude,
                self.minimum_fraction,
                self.maximum_fraction,
                self.increment,
                mode,
            )
        };
        let precision = || {
            raw_precision(
                magnitude,
                self.minimum_significant,
                self.maximum_significant,
                mode,
            )
        };
        let rounded = match self.rounding_type {
            RoundingType::SignificantDigits => precision(),
            RoundingType::FractionDigits => fixed(),
            more_or_less => {
                let (s, f) = (precision(), fixed());
                let fixed_is_more_precise = f.magnitude < s.magnitude;
                match (
                    more_or_less == RoundingType::MorePrecision,
                    fixed_is_more_precise,
                ) {
                    (true, true) | (false, false) => f,
                    _ => s,
                }
            }
        };
        let mut value = rounded.value;
        if self.strip_if_integer && value.nonzero_magnitude_end() >= 0 {
            value.trim_end();
        }
        value.pad_start(i16::from(self.minimum_integer));
        Decimal::new(if negative { Sign::Negative } else { Sign::None }, value)
    }

    /// The fields of these options `resolvedOptions` reports, in its order.
    pub fn report(&self, rt: &mut Runtime, object: &Object) -> Result<(), Exception> {
        rt.put_named(
            object,
            "minimumIntegerDigits",
            Value::int32(i32::from(self.minimum_integer)),
        )?;
        if self.rounding_type != RoundingType::SignificantDigits {
            rt.put_named(
                object,
                "minimumFractionDigits",
                Value::int32(i32::from(self.minimum_fraction)),
            )?;
            rt.put_named(
                object,
                "maximumFractionDigits",
                Value::int32(i32::from(self.maximum_fraction)),
            )?;
        }
        if self.rounding_type != RoundingType::FractionDigits {
            rt.put_named(
                object,
                "minimumSignificantDigits",
                Value::int32(i32::from(self.minimum_significant)),
            )?;
            rt.put_named(
                object,
                "maximumSignificantDigits",
                Value::int32(i32::from(self.maximum_significant)),
            )?;
        }
        Ok(())
    }

    /// The rounding fields `resolvedOptions` reports after the others.
    pub fn report_rounding(&self, rt: &mut Runtime, object: &Object) -> Result<(), Exception> {
        rt.put_named(
            object,
            "roundingIncrement",
            Value::int32(i32::from(self.increment)),
        )?;
        let mode = rt.string(self.mode).into();
        rt.put_named(object, "roundingMode", mode)?;
        let priority = rt.string(self.computed_priority).into();
        rt.put_named(object, "roundingPriority", priority)?;
        let trailing = rt
            .string(if self.strip_if_integer {
                "stripIfInteger"
            } else {
                "auto"
            })
            .into();
        rt.put_named(object, "trailingZeroDisplay", trailing)
    }
}

/// A part of a formatted number: its type and its text.
pub type Part2 = (&'static str, String);

/// A part with its source, in a range, or its unit.
pub type Part3 = (&'static str, String, Option<&'static str>);

/// The style of a `NumberFormat`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    Decimal,
    Percent,
    Currency,
    Unit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Notation {
    Standard,
    Scientific,
    Engineering,
    Compact,
}

/// What a `NumberFormat` holds.
pub struct NumberFormatSlots {
    locale: String,
    numbering_system: String,
    style: Style,
    currency: Option<String>,
    currency_display: &'static str,
    currency_sign: &'static str,
    unit: Option<String>,
    unit_display: &'static str,
    digits: Digits,
    notation: Notation,
    compact_long: bool,
    use_grouping: Option<&'static str>,
    sign_display: &'static str,
    bound_format: Value,
    icu: Box<Formatters>,
}

/// The ICU4X formatters a `NumberFormat` writes with.
struct Formatters {
    decimal: DecimalFormatter,
    /// The locale's digits and separators: the characters a number's text is made of.
    number_chars: Vec<char>,
    /// The zero of the numbering system's digits, where `icu_decimal` writes Latin digits
    /// for want of its data: ICU4X has the digits of locales' default systems alone.
    zero: Option<char>,
    /// For `useGrouping: "always"`, which `icu_decimal` writes as "auto" where the locale
    /// groups only from five digits: the separator and the primary and secondary sizes of
    /// the groups the integer is cut into here.
    always: Option<(String, usize, usize)>,
    minus: (String, String),
    plus: (String, String),
    compact: Option<CompactDecimalFormatter>,
    currency: Option<CurrencyFormatter<DecimalFormatter>>,
    percent: Option<PercentFormatter<DecimalFormatter>>,
    plurals: Option<PluralRules>,
    /// The locale's word for NaN.
    nan: &'static str,
    /// A unit's patterns: the numerator's and, for a compound unit, the denominator's name
    /// and the locale's pattern joining them.
    unit: Option<UnitPatterns>,
}

impl NumberFormatSlots {
    pub(crate) fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.bound_format);
    }
}

pub(super) fn install(rt: &mut Runtime, intl: &Object) {
    let constructor = rt.intl_constructor(
        intl,
        "NumberFormat",
        0,
        Some(call),
        construct,
        Intrinsic::IntlNumberFormatPrototype,
        &[("supportedLocalesOf", 1, supported_locales_of)],
        &[
            Member::Getter("format", format_getter),
            Member::Method("formatToParts", 1, format_to_parts),
            Member::Method("formatRange", 2, format_range),
            Member::Method("formatRangeToParts", 2, format_range_to_parts),
            Member::Method("resolvedOptions", 0, resolved_options),
        ],
    );
    rt.set_intrinsic(Intrinsic::IntlNumberFormat, constructor.into());
}

fn supported_locales_of(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    negotiate::supported_locales_of(call.rt, args)
}

/// `Intl.NumberFormat(...)` without `new`: a new one all the same, chained onto `this`
/// when it is an instance.
fn call(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let constructor = call.rt.intrinsic(Intrinsic::IntlNumberFormat);
    let made = create(call.rt, &constructor, &arg(args, 0), &arg(args, 1))?;
    super::chain(call.rt, made, Intrinsic::IntlNumberFormat, &this)
}

/// UnwrapNumberFormat.
fn unwrapped(rt: &mut Runtime, this: Value) -> Result<Value, Exception> {
    let has = |slots: &Slots| matches!(slots, Slots::NumberFormat(_));
    super::unwrap(rt, this, Intrinsic::IntlNumberFormat, has)
}

fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let new_target = call.new_target.clone();
    create(call.rt, &new_target, &arg(args, 0), &arg(args, 1))
}

/// The ISO 4217 minor units of `currency`, 2 for the currencies the list leaves out.
fn currency_digits(currency: &str) -> u8 {
    match currency {
        "BIF" | "CLP" | "DJF" | "GNF" | "ISK" | "JPY" | "KMF" | "KRW" | "PYG" | "RWF" | "UGX"
        | "UYI" | "VND" | "VUV" | "XAF" | "XOF" | "XPF" => 0,
        "BHD" | "IQD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
        "CLF" | "UYW" => 4,
        _ => 2,
    }
}

/// IsWellFormedUnitIdentifier.
fn is_well_formed_unit(unit: &str) -> bool {
    let sanctioned = |unit: &str| negotiate::UNITS.contains(&unit);
    match unit.split_once("-per-") {
        Some((numerator, denominator)) => sanctioned(numerator) && sanctioned(denominator),
        None => sanctioned(unit),
    }
}

/// The values the relevant key `nu` takes in a locale: its default numbering system first.
pub(crate) fn numbering_systems(data: &super::Data, key: &str, locale: &Locale) -> Vec<String> {
    if key != "nu" {
        return Vec::new();
    }
    let default = default_numbering_system(data, locale);
    let mut values = vec![default.clone()];
    values.extend(
        negotiate::NUMBERING_SYSTEMS
            .iter()
            .filter(|nu| **nu != default)
            .map(|nu| nu.to_string()),
    );
    values
}

/// The numbering system `icu_decimal` writes `locale`'s numbers in by default.
fn default_numbering_system(data: &super::Data, locale: &Locale) -> String {
    let formatter =
        DecimalFormatter::try_new_unstable(data, locale.into(), DecimalFormatterOptions::default());
    let Ok(formatter) = formatter else {
        return "latn".to_string();
    };
    let zero = formatter.format_to_string(&Decimal::from(0));
    let zero = zero.chars().next().unwrap_or('0');
    NUMBERING_ZEROS
        .iter()
        .find(|(_, digit)| *digit == zero)
        .map_or("latn", |(name, _)| *name)
        .to_string()
}

/// The zero digit of each numbering system of simple digits whose digits follow it in
/// Unicode: all but `hanidec`.
const NUMBERING_ZEROS: [(&str, char); 77] = [
    ("adlm", '\u{1e950}'),
    ("ahom", '\u{11730}'),
    ("arab", '\u{660}'),
    ("arabext", '\u{6f0}'),
    ("bali", '\u{1b50}'),
    ("beng", '\u{9e6}'),
    ("bhks", '\u{11c50}'),
    ("brah", '\u{11066}'),
    ("cakm", '\u{11136}'),
    ("cham", '\u{aa50}'),
    ("deva", '\u{966}'),
    ("diak", '\u{11950}'),
    ("fullwide", '\u{ff10}'),
    ("gara", '\u{10d40}'),
    ("gong", '\u{11da0}'),
    ("gonm", '\u{11d50}'),
    ("gujr", '\u{ae6}'),
    ("gukh", '\u{16130}'),
    ("guru", '\u{a66}'),
    ("hmng", '\u{16b50}'),
    ("hmnp", '\u{1e140}'),
    ("java", '\u{a9d0}'),
    ("kali", '\u{a900}'),
    ("kawi", '\u{11f50}'),
    ("khmr", '\u{17e0}'),
    ("knda", '\u{ce6}'),
    ("krai", '\u{16d70}'),
    ("lana", '\u{1a80}'),
    ("lanatham", '\u{1a90}'),
    ("laoo", '\u{ed0}'),
    ("latn", '\u{30}'),
    ("lepc", '\u{1c40}'),
    ("limb", '\u{1946}'),
    ("mathbold", '\u{1d7ce}'),
    ("mathdbl", '\u{1d7d8}'),
    ("mathmono", '\u{1d7f6}'),
    ("mathsanb", '\u{1d7ec}'),
    ("mathsans", '\u{1d7e2}'),
    ("mlym", '\u{d66}'),
    ("modi", '\u{11650}'),
    ("mong", '\u{1810}'),
    ("mroo", '\u{16a60}'),
    ("mtei", '\u{abf0}'),
    ("mymr", '\u{1040}'),
    ("mymrepka", '\u{116da}'),
    ("mymrpao", '\u{116d0}'),
    ("mymrshan", '\u{1090}'),
    ("mymrtlng", '\u{a9f0}'),
    ("nagm", '\u{1e4f0}'),
    ("newa", '\u{11450}'),
    ("nkoo", '\u{7c0}'),
    ("olck", '\u{1c50}'),
    ("onao", '\u{1e5f1}'),
    ("orya", '\u{b66}'),
    ("osma", '\u{104a0}'),
    ("outlined", '\u{1ccf0}'),
    ("rohg", '\u{10d30}'),
    ("saur", '\u{a8d0}'),
    ("segment", '\u{1fbf0}'),
    ("shrd", '\u{111d0}'),
    ("sind", '\u{112f0}'),
    ("sinh", '\u{de6}'),
    ("sora", '\u{110f0}'),
    ("sund", '\u{1bb0}'),
    ("sunu", '\u{11bf0}'),
    ("takr", '\u{116c0}'),
    ("talu", '\u{19d0}'),
    ("tamldec", '\u{be6}'),
    ("telu", '\u{c66}'),
    ("thai", '\u{e50}'),
    ("tibt", '\u{f20}'),
    ("tirh", '\u{114d0}'),
    ("tnsa", '\u{16ac0}'),
    ("tols", '\u{11de0}'),
    ("vaii", '\u{a620}'),
    ("wara", '\u{118e0}'),
    ("wcho", '\u{1e2f0}'),
];

/// InitializeNumberFormat: a new `NumberFormat` whose prototype is `new_target`'s.
pub(crate) fn create(
    rt: &mut Runtime,
    new_target: &Value,
    locales: &Value,
    options: &Value,
) -> Completion {
    let requested = negotiate::canonicalize_locale_list(rt, locales)?;
    let options = options::coerce_options_to_object(rt, options)?;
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
        &|key: &str, locale: &Locale| numbering_systems(&rt.intl_data, key, locale),
        &default,
    );
    let numbering_system = resolved.value("nu").to_string();
    // SetNumberFormatUnitOptions.
    let style = options::get_string(
        rt,
        &options,
        "style",
        &["decimal", "percent", "currency", "unit"],
        Some("decimal"),
    )?;
    let style = match style.as_deref() {
        Some("percent") => Style::Percent,
        Some("currency") => Style::Currency,
        Some("unit") => Style::Unit,
        _ => Style::Decimal,
    };
    let currency = options::get_string(rt, &options, "currency", &[], None)?;
    match &currency {
        None if style == Style::Currency => {
            return Err(rt.type_error("a currency style needs a currency"));
        }
        Some(code) if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_alphabetic()) => {
            return Err(rt.range_error("currency is not a well-formed currency code"));
        }
        _ => {}
    }
    let displays = ["code", "symbol", "narrowSymbol", "name"];
    let currency_display =
        options::get_string(rt, &options, "currencyDisplay", &displays, Some("symbol"))?;
    let currency_display = static_str(&displays, currency_display.as_deref());
    let signs = ["standard", "accounting"];
    let currency_sign =
        options::get_string(rt, &options, "currencySign", &signs, Some("standard"))?;
    let currency_sign = static_str(&signs, currency_sign.as_deref());
    let unit = options::get_string(rt, &options, "unit", &[], None)?;
    match &unit {
        None if style == Style::Unit => return Err(rt.type_error("a unit style needs a unit")),
        Some(unit) if !is_well_formed_unit(unit) => {
            return Err(rt.range_error("unit is not a unit ECMA-402 sanctions"));
        }
        _ => {}
    }
    let widths = ["short", "narrow", "long"];
    let unit_display = options::get_string(rt, &options, "unitDisplay", &widths, Some("short"))?;
    let unit_display = static_str(&widths, unit_display.as_deref());
    let currency = currency
        .filter(|_| style == Style::Currency)
        .map(|code| code.to_ascii_uppercase());
    let unit = unit.filter(|_| style == Style::Unit);
    let notations = ["standard", "scientific", "engineering", "compact"];
    let notation = options::get_string(rt, &options, "notation", &notations, Some("standard"))?;
    let notation = match notation.as_deref() {
        Some("scientific") => Notation::Scientific,
        Some("engineering") => Notation::Engineering,
        Some("compact") => Notation::Compact,
        _ => Notation::Standard,
    };
    // A currency's digits are the defaults in standard notation only.
    let (mnfd, mxfd) = match (&currency, style) {
        (Some(code), _) if notation == Notation::Standard => {
            (currency_digits(code), currency_digits(code))
        }
        (None, Style::Percent) => (0, 0),
        _ => (0, 3),
    };
    let digits = digit_options(rt, &options, mnfd, mxfd, notation == Notation::Compact)?;
    let compact_display = options::get_string(
        rt,
        &options,
        "compactDisplay",
        &["short", "long"],
        Some("short"),
    )?;
    let default_grouping = if notation == Notation::Compact {
        "min2"
    } else {
        "auto"
    };
    let grouping = ["min2", "auto", "always", "true", "false"];
    let fallback = BooleanOrString::String(default_grouping.to_string());
    let use_grouping =
        match options::get_boolean_or_string(rt, &options, "useGrouping", &grouping, fallback)? {
            BooleanOrString::Boolean(true) => Some("always"),
            BooleanOrString::Boolean(false) => None,
            BooleanOrString::String(text) => match text.as_str() {
                "true" | "false" => Some(default_grouping),
                text => Some(static_str(&grouping, Some(text))),
            },
        };
    let sign_displays = ["auto", "never", "always", "exceptZero", "negative"];
    let sign_display =
        options::get_string(rt, &options, "signDisplay", &sign_displays, Some("auto"))?;
    let sign_display = static_str(&sign_displays, sign_display.as_deref());
    rt.charge(super::DATA_UNITS)?;
    let mut data_locale = resolved.data_locale.clone();
    locale::set_keyword(&mut data_locale, "nu", Some(&numbering_system));
    let icu = formatters(
        &rt.intl_data,
        &data_locale,
        style,
        &currency,
        currency_display,
        currency_sign,
        &unit,
        unit_display,
        notation,
        compact_display.as_deref() == Some("long"),
        use_grouping,
    );
    let icu = icu.ok_or_else(|| super::no_data(rt, "NumberFormat"))?;
    let slots = NumberFormatSlots {
        locale: resolved.locale.to_string(),
        numbering_system,
        style,
        currency,
        currency_display,
        currency_sign,
        unit,
        unit_display,
        digits,
        notation,
        compact_long: compact_display.as_deref() == Some("long"),
        use_grouping,
        sign_display,
        bound_format: Value::UNDEFINED,
        icu: Box::new(icu),
    };
    let object = rt.new_intl(
        new_target,
        Intrinsic::IntlNumberFormatPrototype,
        Slots::NumberFormat(Box::new(slots)),
    )?;
    Ok(object.into())
}

/// The formatters of a `NumberFormat` of `locale`, whose `nu` keyword names its numbering
/// system.
#[allow(clippy::too_many_arguments)]
fn formatters(
    data: &super::Data,
    locale: &Locale,
    style: Style,
    currency: &Option<String>,
    currency_display: &str,
    currency_sign: &str,
    unit: &Option<String>,
    unit_display: &str,
    notation: Notation,
    compact_long: bool,
    use_grouping: Option<&str>,
) -> Option<Formatters> {
    let strategy = match use_grouping {
        None | Some("always") => GroupingStrategy::Never,
        Some("min2") => GroupingStrategy::Min2,
        Some(_) => GroupingStrategy::Auto,
    };
    let mut options = DecimalFormatterOptions::default();
    options.grouping_strategy = Some(strategy);
    let decimal = DecimalFormatter::try_new_unstable(data, locale.into(), options)
        .or_else(|_| DecimalFormatter::try_new_unstable(data, Default::default(), options))
        .ok()?;
    let sample = Decimal::try_from_str("1234567890.5").expect("a decimal");
    let mut always = DecimalFormatterOptions::default();
    always.grouping_strategy = Some(GroupingStrategy::Always);
    let grouped = DecimalFormatter::try_new_unstable(data, locale.into(), always).ok();
    let grouped_text = grouped.as_ref().map_or_else(
        || decimal.format_to_string(&sample),
        |grouped| grouped.format_to_string(&sample),
    );
    let number_chars: Vec<char> = grouped_text.chars().collect();
    let zero = locale::keyword(locale, "nu")
        .and_then(|nu| NUMBERING_ZEROS.iter().find(|(name, _)| *name == nu))
        .map(|(_, zero)| *zero)
        .filter(|zero| {
            !decimal
                .format_to_string(&Decimal::from(0))
                .starts_with(*zero)
        });
    let always = (use_grouping == Some("always"))
        .then(|| group_sizes(&grouped_text))
        .flatten();
    let affixes = |sign: Sign| {
        let mut one = Decimal::from(1);
        one.sign = sign;
        let text = decimal.format_to_string(&one);
        let at = text.find(|c: char| number_chars.contains(&c)).unwrap_or(0);
        let end = text
            .rfind(|c: char| number_chars.contains(&c))
            .map_or(text.len(), |at| {
                at + text[at..].chars().next().map_or(1, char::len_utf8)
            });
        (text[..at].to_string(), text[end..].to_string())
    };
    let (minus, plus) = (affixes(Sign::Negative), affixes(Sign::Positive));
    let compact = (notation == Notation::Compact)
        .then(|| {
            let options = CompactDecimalFormatterOptions::default();
            let made = match compact_long {
                true => {
                    CompactDecimalFormatter::try_new_long_unstable(data, locale.into(), options)
                }
                false => {
                    CompactDecimalFormatter::try_new_short_unstable(data, locale.into(), options)
                }
            };
            made.ok()
        })
        .flatten();
    let currency = currency.as_ref().and_then(|code| {
        let code = CurrencyType::try_from_str(code).ok()?;
        let usage = match currency_sign {
            "accounting" => CurrencyUsage::Accounting,
            _ => CurrencyUsage::Standard,
        };
        let options = CurrencyFormatterOptions::from(usage);
        let prefs = locale.into();
        match currency_display {
            "code" => CurrencyFormatter::try_new_code_unstable(data, prefs, code, options),
            "narrowSymbol" => {
                CurrencyFormatter::try_new_symbol_narrow_unstable(data, prefs, code, options)
            }
            "name" => CurrencyFormatter::try_new_name_unstable(data, prefs, code),
            _ => CurrencyFormatter::try_new_symbol_unstable(data, prefs, code, options),
        }
        .ok()
    });
    let percent = (style == Style::Percent)
        .then(|| PercentFormatter::try_new_unstable(data, locale.into(), Default::default()).ok())
        .flatten();
    let plurals = PluralRules::try_new_cardinal_unstable(data, locale.into()).ok();
    let unit = unit
        .as_ref()
        .map(|unit| unit_patterns(data, locale, unit, unit_display));
    Some(Formatters {
        decimal,
        number_chars,
        zero,
        always,
        minus,
        plus,
        compact,
        currency,
        percent,
        plurals,
        nan: nan_symbol(locale),
        unit,
    })
}

/// The locale's word for NaN: CLDR's, by the language and script of the locale with its likely
/// subtags, where it is not "NaN". ICU4X's decimal data does not carry it.
fn nan_symbol(locale: &Locale) -> &'static str {
    let maximized = locale::maximized(locale);
    let script = maximized.id.script.map(|script| script.to_string());
    let key = format!("{}-{}", maximized.id.language, script.unwrap_or_default());
    NAN_SYMBOLS
        .iter()
        .find(|(of, _)| *of == key)
        .map_or("NaN", |(_, nan)| nan)
}

/// CLDR's words for NaN that are not "NaN", by language and script.
const NAN_SYMBOLS: [(&str, &str); 31] = [
    ("am-Ethi", "በቁጥር ሊገለጽ የማይችል"),
    ("ar-Arab", "ليس رقمًا"),
    ("ars-Arab", "ليس رقمًا"),
    ("ast-Latn", "ND"),
    ("ce-Cyrl", "Терхьаш дац"),
    ("cv-Cyrl", "хисеп мар"),
    ("dz-Tibt", "ཨང་མད"),
    ("ee-Latn", "mnn"),
    ("fa-Arab", "ناعدد"),
    ("fi-Latn", "epäluku"),
    ("ga-Latn", "Nuimh"),
    ("hy-Armn", "ՈչԹ"),
    ("ka-Geor", "არ არის რიცხვი"),
    ("kk-Cyrl", "сан емес"),
    ("ky-Cyrl", "сан эмес"),
    ("lo-Laoo", "ບໍ່\u{200b}ແມ່ນ\u{200b}ໂຕ\u{200b}ເລກ"),
    ("lv-Latn", "NS"),
    ("my-Mymr", "ဂဏန်းမဟုတ်သော"),
    ("os-Cyrl", "НН"),
    ("ru-Cyrl", "не число"),
    ("sah-Cyrl", "чыыһыла буотах"),
    ("smn-Latn", "epiloho"),
    ("so-Latn", "MaL"),
    ("syr-Syrc", "ܠܝܬ ܡܢܝܢܐ"),
    ("tk-Latn", "san däl"),
    ("to-Latn", "TF"),
    ("uz-Cyrl", "ҳақиқий сон эмас"),
    ("uz-Latn", "son emas"),
    ("yue-Hans", "非数值"),
    ("yue-Hant", "非數值"),
    ("zh-Hant", "非數值"),
];

/// The separator and the sizes of the groups of `sample`, the integer 1234567890 with a
/// fraction written with every separator: `None` when the locale does not group.
fn group_sizes(sample: &str) -> Option<(String, usize, usize)> {
    let digits = sample.chars().filter(|c| c.is_numeric()).count();
    let integer: Vec<char> = sample.chars().collect();
    // The integer is the first ten digits and what separates them.
    let mut seen = 0;
    let mut end = 0;
    for (index, c) in integer.iter().enumerate() {
        if c.is_numeric() {
            seen += 1;
            if seen == 10 {
                end = index + 1;
                break;
            }
        }
    }
    if digits < 10 || end == 0 {
        return None;
    }
    let integer: String = integer[..end].iter().collect();
    let separator: String = integer
        .chars()
        .filter(|c| !c.is_numeric())
        .take(1)
        .collect();
    if separator.is_empty() {
        return None;
    }
    let groups: Vec<usize> = integer
        .split(separator.as_str())
        .map(|group| group.chars().count())
        .collect();
    let primary = *groups.last()?;
    let secondary = groups.len().checked_sub(2).map_or(primary, |at| groups[at]);
    Some((separator, primary, secondary))
}

/// The patterns of a unit: for each plural category, the text before and after the number.
struct UnitPatterns {
    numerator: Vec<(icu_plurals::PluralCategory, (String, String))>,
    /// A compound unit's text before its numerator, and after it: the locale's "per" and
    /// the denominator.
    per: Option<(String, String)>,
}

/// The patterns of `unit` in `locale` at `width` from ICU4X's unit data; a unit it has no
/// name for is written by its identifier.
fn unit_patterns(data: &super::Data, locale: &Locale, unit: &str, width: &str) -> UnitPatterns {
    let (numerator, denominator) = match unit.split_once("-per-") {
        Some((numerator, denominator)) => (numerator, Some(denominator)),
        None => (unit, None),
    };
    let numerator_patterns = unit_names(data, locale, numerator, width)
        .or_else(|| percent_affixes(data, locale, numerator, width))
        .unwrap_or_else(|| {
            vec![(
                icu_plurals::PluralCategory::Other,
                (String::new(), format!(" {numerator}")),
            )]
        });
    let per = denominator.map(|denominator| {
        let names = unit_names(data, locale, denominator, width);
        let name = names
            .as_ref()
            .and_then(|names| {
                let one = names
                    .iter()
                    .find(|(category, _)| *category == icu_plurals::PluralCategory::One);
                one.or(names.first())
                    .map(|(_, (before, after))| format!("{before}{after}").trim().to_string())
            })
            .unwrap_or_else(|| denominator.to_string());
        let pattern =
            units_per_pattern(data, locale, width).unwrap_or_else(|| "{0}/{1}".to_string());
        // The denominator's name may come before the number, as in Chinese's "每{1}{0}".
        let pattern = pattern.replace("{1}", &name);
        let (prefix, suffix) = pattern.split_once("{0}").unwrap_or(("", &pattern));
        (prefix.to_string(), suffix.to_string())
    });
    UnitPatterns {
        numerator: numerator_patterns,
        per,
    }
}

/// The short and narrow `percent`, which ICU4X 2.4's unit data lacks: the text around the
/// number in the locale's percent pattern.
fn percent_affixes(
    data: &super::Data,
    locale: &Locale,
    unit: &str,
    width: &str,
) -> Option<Vec<(icu_plurals::PluralCategory, (String, String))>> {
    if unit != "percent" || width == "long" {
        return None;
    }
    let seven = Decimal::from(7);
    let digit = DecimalFormatter::try_new_unstable(data, locale.into(), Default::default())
        .ok()?
        .format_to_string(&seven);
    let text = PercentFormatter::try_new_unstable(data, locale.into(), Default::default())
        .ok()?
        .format(&seven)
        .write_to_string()
        .into_owned();
    let (before, after) = text.split_once(digit.as_str())?;
    let other = icu_plurals::PluralCategory::Other;
    Some(vec![(other, (before.to_string(), after.to_string()))])
}

/// The names of the simple unit `unit` for each plural category, as the text before and
/// after its number; `None` when ICU4X's unit data has no name for it.
fn unit_names(
    data: &super::Data,
    locale: &Locale,
    unit: &str,
    width: &str,
) -> Option<Vec<(icu_plurals::PluralCategory, (String, String))>> {
    use icu_experimental::dimension::provider::units::categorized_display_names::*;
    use icu_provider::prelude::*;
    let attribute = format!("{width}-{unit}");
    let attribute = DataMarkerAttributes::try_from_str(&attribute).ok()?;
    let data_locale = DataLocale::from(&locale.id);
    let mut metadata = DataRequestMetadata::default();
    metadata.silent = true;
    let request = DataRequest {
        id: DataIdentifierBorrowed::for_marker_attributes_and_locale(attribute, &data_locale),
        metadata,
    };
    let provider = data;
    // The first of the categories' data that has the unit for the locale itself, else the
    // root locale's.
    let (mut found, mut root) = (None, None);
    macro_rules! look {
        ($($marker:ty),*) => {$(
            if found.is_none() {
                let loaded: Result<DataResponse<$marker>, _> = provider.load(request);
                if let Ok(response) = loaded {
                    let payload = response.payload.cast::<UnitsNamesLengthCoreV1>();
                    match response.metadata.locale.is_some_and(|locale| locale.language.is_unknown()) {
                        true => root = root.or(Some(payload)),
                        false => found = Some(payload),
                    }
                }
            }
        )*};
    }
    look!(
        UnitsNamesLengthCoreV1,
        UnitsNamesLengthExtendedV1,
        UnitsNamesLengthOutlierV1,
        UnitsNamesAreaCoreV1,
        UnitsNamesAreaExtendedV1,
        UnitsNamesAreaOutlierV1,
        UnitsNamesVolumeCoreV1,
        UnitsNamesVolumeExtendedV1,
        UnitsNamesVolumeOutlierV1,
        UnitsNamesMassCoreV1,
        UnitsNamesMassExtendedV1,
        UnitsNamesMassOutlierV1,
        UnitsNamesDurationCoreV1,
        UnitsNamesDurationExtendedV1,
        UnitsNamesDurationOutlierV1
    );
    let payload = found.or(root)?;
    let rules = PluralRules::try_new_cardinal_unstable(data, locale.into()).ok()?;
    let names = payload.get();
    let mut out = Vec::new();
    for category in rules.categories() {
        let operands = sample_operands(category, &rules);
        let pattern = names.get(operands, &rules);
        let text = pattern
            .interpolate(["\u{e000}"])
            .write_to_string()
            .into_owned();
        let (before, after) = text.split_once('\u{e000}').unwrap_or((&text, ""));
        out.push((category, (before.to_string(), after.to_string())));
    }
    Some(out)
}

/// Operands of a number that `rules` puts in `category`.
fn sample_operands(
    category: icu_plurals::PluralCategory,
    rules: &PluralRules,
) -> icu_plurals::PluralOperands {
    for sample in [
        "0", "1", "2", "3", "5", "11", "21", "100", "0.5", "1.5", "1000000",
    ] {
        let decimal = Decimal::try_from_str(sample).expect("a sample decimal");
        if rules.category_for(&decimal) == category {
            return (&decimal).into();
        }
    }
    (&Decimal::from(7)).into()
}

/// The locale's pattern for a compound unit, `{0}` the numerator's text and `{1}` the
/// denominator.
fn units_per_pattern(data: &super::Data, locale: &Locale, width: &str) -> Option<String> {
    use icu_experimental::dimension::provider::units::essentials::UnitsEssentialsV1;
    use icu_provider::prelude::*;
    let attribute = DataMarkerAttributes::try_from_str(width).ok()?;
    let data_locale = DataLocale::from(&locale.id);
    let mut metadata = DataRequestMetadata::default();
    metadata.silent = true;
    let request = DataRequest {
        id: DataIdentifierBorrowed::for_marker_attributes_and_locale(attribute, &data_locale),
        metadata,
    };
    let loaded: DataResponse<UnitsEssentialsV1> = data.load(request).ok()?;
    Some(loaded.payload.get().per.to_string())
}

/// The `NumberFormat` slots of `value`.
fn slots_of<'a>(rt: &'a Runtime, value: &'a Value) -> Option<&'a NumberFormatSlots> {
    match rt.intl_slots(value) {
        Some(Slots::NumberFormat(slots)) => Some(slots),
        _ => None,
    }
}

fn this_slots<'a>(
    rt: &'a mut Runtime,
    this: &'a Value,
    method: &str,
) -> Result<&'a NumberFormatSlots, Exception> {
    if slots_of(rt, this).is_none() {
        return Err(rt.type_error(&format!(
            "Intl.NumberFormat.prototype.{method} needs an Intl.NumberFormat"
        )));
    }
    Ok(slots_of(rt, this).expect("a NumberFormat"))
}

/// The getter of `format`: a function bound to this `NumberFormat`, made once.
fn format_getter(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let this = unwrapped(call.rt, this)?;
    let bound = this_slots(call.rt, &this, "format")?.bound_format.clone();
    if !bound.is_undefined() {
        return Ok(bound);
    }
    let function = call.rt.native_function("", 1, bound_format, this.clone());
    let object = this.to_ref::<JsObject>().expect("a NumberFormat");
    if let crate::object::Class::Intl(slots) = call.rt.heap.get_mut(&object).class_mut()
        && let Slots::NumberFormat(slots) = slots.as_mut()
    {
        slots.bound_format = function.clone().into();
    }
    Ok(function.into())
}

fn bound_format(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let format = call.data.clone();
    let x = call.rt.to_intl_mv(&arg(args, 0))?;
    let parts = partition(call.rt, &format, &x)?;
    join(call.rt, &parts)
}

fn format_to_parts(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    this_slots(call.rt, &this, "formatToParts")?;
    let x = call.rt.to_intl_mv(&arg(args, 0))?;
    let parts = partition(call.rt, &this, &x)?;
    let parts: Vec<(&str, String, Option<&str>)> = parts
        .into_iter()
        .map(|(kind, text)| (kind, text, None))
        .collect();
    parts_array(call.rt, &parts)
}

/// The text of `parts`, one string.
pub(crate) fn join(rt: &mut Runtime, parts: &[Part2]) -> Completion {
    let length: usize = parts
        .iter()
        .map(|(_, text)| text.encode_utf16().count())
        .sum();
    rt.string_room(length, false)?;
    rt.charge(parts.len() as u64 + length as u64 / BYTES_PER_UNIT)?;
    let text: String = parts.iter().map(|(_, text)| text.as_str()).collect();
    Ok(rt.string(&text).into())
}

/// An array of `{ type, value }` objects, with `source` where a range gives one.
pub(crate) fn parts_array(rt: &mut Runtime, parts: &[(&str, String, Option<&str>)]) -> Completion {
    parts_array_with(rt, parts, "source")
}

/// An array of `{ type, value }` objects, with the property `key` where a part has one.
pub(crate) fn parts_array_with(
    rt: &mut Runtime,
    parts: &[(&str, String, Option<&str>)],
    key: &str,
) -> Completion {
    rt.charge(parts.len() as u64)?;
    let mut objects = Vec::with_capacity(parts.len());
    for (kind, text, source) in parts {
        let object = rt.new_object();
        let kind = rt.string(kind).into();
        rt.put_named(&object, "type", kind)?;
        let text = rt.string(text).into();
        rt.put_named(&object, "value", text)?;
        if let Some(source) = source {
            let source = rt.string(source).into();
            rt.put_named(&object, key, source)?;
        }
        objects.push(object.into());
    }
    Ok(rt.new_array(objects).into())
}

/// The part types of `icu_decimal`'s parts.
pub(crate) fn part_type(part: &Part) -> &'static str {
    match part.value {
        "integer" => "integer",
        "fraction" => "fraction",
        "group" => "group",
        "decimal" => "decimal",
        "minusSign" => "minusSign",
        "plusSign" => "plusSign",
        _ => "literal",
    }
}

/// A sink for a writeable's parts that keeps the innermost part of each piece of text.
struct Collect {
    stack: Vec<&'static str>,
    out: Vec<Part2>,
}

impl core::fmt::Write for Collect {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        if text.is_empty() {
            return Ok(());
        }
        let kind = self.stack.last().copied().unwrap_or("literal");
        match self.out.last_mut() {
            Some((last, so_far)) if *last == kind => so_far.push_str(text),
            _ => self.out.push((kind, text.to_string())),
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
        self.stack.push(part_type(&part));
        let result = f(self);
        self.stack.pop();
        // A group inside an integer splits it.
        result
    }
}

/// The parts `icu_decimal` writes `value` in, not negative; the integer cut into groups of
/// `always`' sizes when it is given.
fn number_parts(
    formatter: &DecimalFormatter,
    value: &UnsignedDecimal,
    always: Option<&(String, usize, usize)>,
) -> Vec<Part2> {
    let mut sink = Collect {
        stack: Vec::new(),
        out: Vec::new(),
    };
    let decimal = Decimal::new(Sign::None, value.clone());
    let _ = formatter.format(&decimal).write_to_parts(&mut sink);
    let Some((separator, primary, secondary)) = always else {
        return sink.out;
    };
    let mut out = Vec::new();
    for (kind, text) in sink.out {
        if kind != "integer" {
            out.push((kind, text));
            continue;
        }
        let digits: Vec<char> = text.chars().collect();
        let mut cuts = Vec::new();
        let mut at = digits.len();
        let mut size = *primary;
        while at > size && size > 0 {
            at -= size;
            cuts.push(at);
            size = *secondary;
        }
        cuts.reverse();
        let mut start = 0;
        for cut in cuts {
            out.push(("integer", digits[start..cut].iter().collect()));
            out.push(("group", separator.clone()));
            start = cut;
        }
        out.push(("integer", digits[start..].iter().collect()));
    }
    out
}

/// The affixes around the number in `text`, which `chars` writes.
fn around(text: &str, chars: &[char]) -> (String, String) {
    let is_digit = |c: char| chars.contains(&c) && (c.is_numeric() || c.is_ascii_digit());
    let Some(start) = text.find(is_digit) else {
        return (text.to_string(), String::new());
    };
    let last = text.rfind(is_digit).unwrap_or(start);
    let end = last + text[last..].chars().next().map_or(1, char::len_utf8);
    (text[..start].to_string(), text[end..].to_string())
}

/// The parts of an affix: signs by their text, white space and parentheses as literals,
/// and the rest as `kind`.
fn affix_parts(affix: &str, minus: &str, plus: &str, kind: &'static str, out: &mut Vec<Part2>) {
    // A unit's name is one part, the spaces between its words in it.
    let space = |c: char| c.is_whitespace() || c == '\u{200f}' || c == '\u{200e}';
    let name = affix.trim_matches(space);
    if kind == "unit" && !name.is_empty() {
        let start = affix.len() - affix.trim_start_matches(space).len();
        affix_parts(&affix[..start], minus, plus, "literal", out);
        out.push(("unit", name.to_string()));
        affix_parts(&affix[start + name.len()..], minus, plus, "literal", out);
        return;
    }
    let mut rest = affix;
    while !rest.is_empty() {
        if !minus.is_empty() && rest.starts_with(minus) {
            out.push(("minusSign", minus.to_string()));
            rest = &rest[minus.len()..];
            continue;
        }
        if !plus.is_empty() && rest.starts_with(plus) {
            out.push(("plusSign", plus.to_string()));
            rest = &rest[plus.len()..];
            continue;
        }
        let c = rest.chars().next().expect("not empty");
        let piece_kind = match c {
            c if c.is_whitespace()
                || c == '('
                || c == ')'
                || c == '\u{200f}'
                || c == '\u{200e}' =>
            {
                "literal"
            }
            '%' | '٪' | '\u{2030}' if kind == "currency" || kind == "percentSign" => "percentSign",
            _ => kind,
        };
        let length = c.len_utf8();
        match out.last_mut() {
            Some((last, text)) if *last == piece_kind && piece_kind != "minusSign" => text.push(c),
            _ => out.push((piece_kind, rest[..length].to_string())),
        }
        rest = &rest[length..];
    }
}

/// Which sign a value takes (GetNumberFormatPattern's choice): `None`, minus or plus.
fn sign_of(display: &str, x: &Mv, rounded_zero: bool) -> Option<bool> {
    let negative = x.is_negative();
    let nan = *x == Mv::Nan;
    let zero = rounded_zero;
    match display {
        "never" => None,
        "auto" => negative.then_some(true),
        "always" => Some(negative),
        "exceptZero" if nan || zero => None,
        "exceptZero" => Some(negative),
        _ => (negative && !zero).then_some(true),
    }
}

/// PartitionNumberPattern of `x` for the `NumberFormat` `format`. Charged a unit for each
/// part and each 64 digits.
pub(crate) fn partition(rt: &mut Runtime, format: &Value, x: &Mv) -> Result<Vec<Part2>, Exception> {
    let slots = slots_of(rt, format).expect("a NumberFormat");
    let digits_count = match x {
        Mv::Finite(decimal) => {
            let (start, end) = (
                decimal.absolute.nonzero_magnitude_start(),
                decimal.absolute.nonzero_magnitude_end(),
            );
            (i32::from(start) - i32::from(end)).unsigned_abs() as u64
        }
        _ => 0,
    };
    let parts = partition_with(slots, x);
    rt.charge(parts.len() as u64 + digits_count / BYTES_PER_UNIT)?;
    Ok(parts)
}

fn partition_with(slots: &NumberFormatSlots, x: &Mv) -> Vec<Part2> {
    let icu = &slots.icu;
    let mut number: Vec<Part2> = Vec::new();
    let (mut rounded_zero, mut exponent, mut magnitude_value) = (false, 0i16, None);
    match x {
        Mv::Nan => number.push(("nan", icu.nan.to_string())),
        Mv::Infinity { .. } => number.push(("infinity", "∞".to_string())),
        Mv::Finite(decimal) => {
            let mut value = decimal.clone();
            if slots.style == Style::Percent {
                value.absolute.multiply_pow10(2);
            }
            exponent = compute_exponent(slots, &value);
            value.absolute.multiply_pow10(-exponent);
            let rounded = slots.digits.format(&value);
            rounded_zero = rounded.absolute.is_zero();
            number = number_parts(&icu.decimal, &rounded.absolute, icu.always.as_ref());
            magnitude_value = Some(rounded.absolute);
        }
    }
    let negative_sign = sign_of(slots.sign_display, x, rounded_zero);
    let mut out = Vec::new();
    // Scientific and engineering notation: the exponent after the number.
    let mut exponent_parts = Vec::new();
    if matches!(slots.notation, Notation::Scientific | Notation::Engineering)
        && magnitude_value.is_some()
    {
        exponent_parts.push(("exponentSeparator", "E".to_string()));
        if exponent < 0 {
            exponent_parts.push(("exponentMinusSign", icu.minus.0.trim().to_string()));
        }
        let digits = UnsignedDecimal::from(exponent.unsigned_abs() as u32);
        for (_, text) in number_parts(&icu.decimal, &digits, None) {
            exponent_parts.push(("exponentInteger", text));
        }
    }
    // The compact pattern around the number.
    let mut compact = (String::new(), String::new());
    if let (Some(formatter), Some(value)) = (&icu.compact, &magnitude_value)
        && exponent > 0
    {
        let significand = Decimal::new(Sign::None, value.clone());
        if let Ok(text) = formatter.format_with_exponent(&significand, exponent as u8) {
            compact = around(&text.write_to_string(), &icu.number_chars);
        }
    }
    // The number with its compact pattern and its exponent.
    let (mut core, mut tail) = (Vec::new(), Vec::new());
    affix_parts(&compact.0, "", "", "compact", &mut core);
    core.extend(number);
    core.extend(exponent_parts);
    affix_parts(&compact.1, "", "", "compact", &mut tail);
    core.extend(tail);
    let (minus, plus) = (
        icu.minus.0.trim().to_string(),
        icu.plus.0.trim().to_string(),
    );
    match slots.style {
        Style::Currency | Style::Percent => {
            // The style's own pattern, with the sign where the locale puts it.
            let probe_sign = match negative_sign {
                Some(true) => Sign::Negative,
                _ => Sign::None,
            };
            let probe = probe_style(icu, probe_sign, magnitude_value.as_ref());
            let (mut before, mut after) = around(&probe, &icu.number_chars);
            if negative_sign == Some(false) {
                let negative = probe_style(icu, Sign::Negative, magnitude_value.as_ref());
                let (b, a) = around(&negative, &icu.number_chars);
                (before, after) = match !minus.is_empty() && b.contains(minus.as_str()) {
                    true => (b.replacen(minus.as_str(), &plus, 1), a),
                    false => (format!("{plus}{before}"), after),
                };
            }
            let kind = if slots.style == Style::Currency {
                "currency"
            } else {
                "percentSign"
            };
            affix_parts(&before, &minus, &plus, kind, &mut out);
            out.extend(core);
            affix_parts(&after, &minus, &plus, kind, &mut out);
        }
        Style::Decimal | Style::Unit => {
            let (before, after) = match negative_sign {
                Some(true) => icu.minus.clone(),
                Some(false) => icu.plus.clone(),
                None => (String::new(), String::new()),
            };
            let (unit_before, unit_after) = match &icu.unit {
                Some(patterns) => unit_affixes(icu, patterns, magnitude_value.as_ref()),
                None => (String::new(), String::new()),
            };
            // A unit's pattern holds the signed number.
            affix_parts(&unit_before, &minus, &plus, "unit", &mut out);
            affix_parts(&before, &minus, &plus, "literal", &mut out);
            out.extend(core);
            affix_parts(&after, &minus, &plus, "literal", &mut out);
            affix_parts(&unit_after, &minus, &plus, "unit", &mut out);
        }
    }
    if let Some(zero) = icu.zero {
        for (kind, text) in &mut out {
            if matches!(*kind, "integer" | "fraction" | "exponentInteger") {
                *text = text
                    .chars()
                    .map(|c| match c.to_digit(10) {
                        Some(digit) if c.is_ascii_digit() => {
                            char::from_u32(zero as u32 + digit).unwrap_or(c)
                        }
                        _ => c,
                    })
                    .collect();
            }
        }
    }
    out
}

/// The text a currency or percent formatter writes for a value of `sign` and the magnitude
/// `value`: the pattern the number goes in.
fn probe_style(icu: &Formatters, sign: Sign, value: Option<&UnsignedDecimal>) -> String {
    let mut probe = Decimal::new(
        sign,
        value
            .cloned()
            .unwrap_or_else(|| UnsignedDecimal::from(1u32)),
    );
    if probe.absolute.is_zero() {
        probe.absolute = UnsignedDecimal::from(1u32);
    }
    if let Some(currency) = &icu.currency {
        return currency
            .format_fixed_decimal(&probe)
            .write_to_string()
            .into_owned();
    }
    if let Some(percent) = &icu.percent {
        return percent.format(&probe).write_to_string().into_owned();
    }
    let digits = icu.decimal.format_to_string(&probe);
    if sign == Sign::Negative {
        format!("{}{digits}", icu.minus.0)
    } else {
        digits
    }
}

/// The text before and after the number of a unit.
fn unit_affixes(
    icu: &Formatters,
    patterns: &UnitPatterns,
    value: Option<&UnsignedDecimal>,
) -> (String, String) {
    let decimal = Decimal::new(
        Sign::None,
        value
            .cloned()
            .unwrap_or_else(|| UnsignedDecimal::from(0u32)),
    );
    let category = icu
        .plurals
        .as_ref()
        .map_or(icu_plurals::PluralCategory::Other, |rules| {
            rules.category_for(&decimal)
        });
    let found = patterns
        .numerator
        .iter()
        .find(|(c, _)| *c == category)
        .or(patterns.numerator.last());
    let (mut before, mut after) = found
        .map(|(_, affixes)| affixes.clone())
        .unwrap_or_default();
    if let Some((per_before, per_after)) = &patterns.per {
        before = format!("{per_before}{before}");
        after = format!("{after}{per_after}");
    }
    (before, after)
}

/// ComputeExponent: the power of ten the notation moves the decimal point by.
fn compute_exponent(slots: &NumberFormatSlots, x: &Decimal) -> i16 {
    if slots.notation == Notation::Standard || x.absolute.is_zero() {
        return 0;
    }
    let magnitude = x.absolute.nonzero_magnitude_start();
    let exponent = exponent_for_magnitude(slots, magnitude);
    let mut scaled = x.clone();
    scaled.absolute.multiply_pow10(-exponent);
    let rounded = slots.digits.format(&scaled);
    if rounded.absolute.is_zero() {
        return exponent;
    }
    let new_magnitude = rounded.absolute.nonzero_magnitude_start();
    if new_magnitude == magnitude - exponent {
        return exponent;
    }
    exponent_for_magnitude(slots, magnitude + 1)
}

/// ComputeExponentForMagnitude.
fn exponent_for_magnitude(slots: &NumberFormatSlots, magnitude: i16) -> i16 {
    match slots.notation {
        Notation::Scientific => magnitude,
        Notation::Engineering => magnitude.div_euclid(3) * 3,
        Notation::Compact => match &slots.icu.compact {
            Some(compact) if magnitude >= 0 => {
                i16::from(compact.compact_exponent_for_magnitude(magnitude))
            }
            _ => 0,
        },
        Notation::Standard => 0,
    }
}

/// The two ends of a range, read as Intl mathematical values: both are needed, and neither
/// may be NaN.
fn range_ends(rt: &mut Runtime, args: &[Value]) -> Result<(Mv, Mv), Exception> {
    let (start, end) = (arg(args, 0), arg(args, 1));
    if start.is_undefined() || end.is_undefined() {
        return Err(rt.type_error("a range needs a start and an end"));
    }
    let (x, y) = (rt.to_intl_mv(&start)?, rt.to_intl_mv(&end)?);
    if x == Mv::Nan || y == Mv::Nan {
        return Err(rt.range_error("a range's ends may not be NaN"));
    }
    Ok((x, y))
}

/// PartitionNumberRangePattern: the parts with their sources.
fn range_parts(rt: &mut Runtime, format: &Value, x: &Mv, y: &Mv) -> Result<Vec<Part3>, Exception> {
    let start = partition(rt, format, x)?;
    let end = partition(rt, format, y)?;
    let text = |parts: &[Part2]| {
        parts
            .iter()
            .map(|(_, text)| text.as_str())
            .collect::<String>()
    };
    if text(&start) == text(&end) {
        let mut out = vec![("approximatelySign", "~".to_string(), Some("shared"))];
        out.extend(
            start
                .into_iter()
                .map(|(kind, text)| (kind, text, Some("shared"))),
        );
        return Ok(out);
    }
    let plain = |parts: &[Part2]| {
        parts.iter().all(|(kind, _)| {
            matches!(
                *kind,
                "integer" | "group" | "decimal" | "fraction" | "minusSign" | "plusSign"
            )
        })
    };
    let separator = if plain(&start) && plain(&end) {
        "–"
    } else {
        " – "
    };
    let mut out: Vec<(&'static str, String, Option<&'static str>)> = start
        .into_iter()
        .map(|(kind, text)| (kind, text, Some("startRange")))
        .collect();
    out.push(("literal", separator.to_string(), Some("shared")));
    out.extend(
        end.into_iter()
            .map(|(kind, text)| (kind, text, Some("endRange"))),
    );
    Ok(out)
}

fn format_range(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    this_slots(call.rt, &this, "formatRange")?;
    let (x, y) = range_ends(call.rt, args)?;
    let parts = range_parts(call.rt, &this, &x, &y)?;
    let parts: Vec<Part2> = parts
        .into_iter()
        .map(|(kind, text, _)| (kind, text))
        .collect();
    join(call.rt, &parts)
}

fn format_range_to_parts(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    this_slots(call.rt, &this, "formatRangeToParts")?;
    let (x, y) = range_ends(call.rt, args)?;
    let parts = range_parts(call.rt, &this, &x, &y)?;
    let parts: Vec<(&str, String, Option<&str>)> = parts
        .iter()
        .map(|(kind, text, source)| (*kind, text.clone(), *source))
        .collect();
    parts_array(call.rt, &parts)
}

fn resolved_options(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let this = unwrapped(rt, this)?;
    let slots = this_slots(rt, &this, "resolvedOptions")?;
    let fields: Vec<(&str, Option<String>)> = vec![
        ("locale", Some(slots.locale.clone())),
        ("numberingSystem", Some(slots.numbering_system.clone())),
        (
            "style",
            Some(
                match slots.style {
                    Style::Decimal => "decimal",
                    Style::Percent => "percent",
                    Style::Currency => "currency",
                    Style::Unit => "unit",
                }
                .to_string(),
            ),
        ),
        ("currency", slots.currency.clone()),
        (
            "currencyDisplay",
            slots
                .currency
                .as_ref()
                .map(|_| slots.currency_display.to_string()),
        ),
        (
            "currencySign",
            slots
                .currency
                .as_ref()
                .map(|_| slots.currency_sign.to_string()),
        ),
        ("unit", slots.unit.clone()),
        (
            "unitDisplay",
            slots.unit.as_ref().map(|_| slots.unit_display.to_string()),
        ),
    ];
    let digits = slots.digits.clone();
    let use_grouping = slots.use_grouping;
    let notation = match slots.notation {
        Notation::Standard => "standard",
        Notation::Scientific => "scientific",
        Notation::Engineering => "engineering",
        Notation::Compact => "compact",
    };
    let compact = (slots.notation == Notation::Compact).then_some(if slots.compact_long {
        "long"
    } else {
        "short"
    });
    let sign_display = slots.sign_display;
    let object = rt.new_object();
    for (name, value) in fields {
        if let Some(value) = value {
            let value = rt.string(&value).into();
            rt.put_named(&object, name, value)?;
        }
    }
    digits.report(rt, &object)?;
    let grouping = match use_grouping {
        Some(grouping) => rt.string(grouping).into(),
        None => Value::boolean(false),
    };
    rt.put_named(&object, "useGrouping", grouping)?;
    let notation = rt.string(notation).into();
    rt.put_named(&object, "notation", notation)?;
    if let Some(compact) = compact {
        let compact = rt.string(compact).into();
        rt.put_named(&object, "compactDisplay", compact)?;
    }
    let sign_display = rt.string(sign_display).into();
    rt.put_named(&object, "signDisplay", sign_display)?;
    digits.report_rounding(rt, &object)?;
    Ok(object.into())
}

/// `Number.prototype.toLocaleString` and `BigInt.prototype.toLocaleString`: `value`
/// formatted by a new `NumberFormat` of `locales` and `options`.
pub(crate) fn to_locale_string(
    rt: &mut Runtime,
    value: &Value,
    locales: &Value,
    options: &Value,
) -> Completion {
    let constructor = rt.intrinsic(Intrinsic::IntlNumberFormat);
    let format = create(rt, &constructor, locales, options)?;
    let x = rt.to_intl_mv(value)?;
    let parts = partition(rt, &format, &x)?;
    join(rt, &parts)
}

//! `Intl.DateTimeFormat` (ECMA-402 clause 11) over `icu_datetime`, and the locale methods of
//! `Date` (clause 20.4). ECMA-402's options become a field bag of `icu_datetime`, which picks
//! the nearest pattern the locale has, or a field set of the date and time styles; the
//! resolved components are read back from the pattern used. Calendars are `icu_calendar`'s
//! through the `ca` key, time zones those of [`super::timezone`].

use core::fmt::Write as _;

use icu_calendar::types::RataDie;
use icu_calendar::{Date, Iso};
use icu_datetime::fieldbag::DateTimeFieldBag;
use icu_datetime::fieldbag::field;
use icu_datetime::fieldsets::builder::{DateFields, FieldSetBuilder, ZoneStyle};
use icu_datetime::fieldsets::enums::{
    CompositeFieldSet, DateAndTimeFieldSet, DateFieldSet, TimeFieldSet,
};
use icu_datetime::options::{Length, TimePrecision};
use icu_datetime::range::DateRangeFormatter;
use icu_datetime::{DateTimeFormatter, DateTimeFormatterPreferences};
use icu_time::{DateTime, Time, ZonedDateTime};
use writeable::{Part, PartsWrite, Writeable};

use super::locale::{self, Locale};
use super::negotiate;
use super::timezone::{self, Zone};
use super::{Member, Slots, options};
use crate::builtins::arg;
use crate::heap::{Tracer, Value};
use crate::limits::BYTES_PER_UNIT;
use crate::object::{Call, Class, Completion, JsObject, Object};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};

/// The components a format must have: ToDateTimeOptions' `required`.
#[derive(Clone, Copy, PartialEq)]
pub enum Required {
    Date,
    Time,
    Any,
}

/// The components a format gets when it names none: ToDateTimeOptions' `defaults`.
#[derive(Clone, Copy, PartialEq)]
pub enum Defaults {
    Date,
    Time,
    All,
}

/// The component options of Table 16, in its order, with the values each takes.
const COMPONENTS: [(&str, &[&str]); 10] = [
    ("weekday", &["narrow", "short", "long"]),
    ("era", &["narrow", "short", "long"]),
    ("year", &["2-digit", "numeric"]),
    ("month", &["2-digit", "numeric", "narrow", "short", "long"]),
    ("day", &["2-digit", "numeric"]),
    ("dayPeriod", &["narrow", "short", "long"]),
    ("hour", &["2-digit", "numeric"]),
    ("minute", &["2-digit", "numeric"]),
    ("second", &["2-digit", "numeric"]),
    (
        "timeZoneName",
        &[
            "short",
            "long",
            "shortOffset",
            "longOffset",
            "shortGeneric",
            "longGeneric",
        ],
    ),
];

const STYLES: [&str; 4] = ["full", "long", "medium", "short"];

/// What a `DateTimeFormat` holds.
pub struct DateTimeFormatSlots {
    locale: String,
    calendar: String,
    numbering_system: String,
    time_zone: String,
    zone: Zone,
    /// The hour cycle, when the pattern has an hour.
    hour_cycle: Option<&'static str>,
    /// The components the pattern shows, in Table 16's order, when no style was given.
    components: Vec<(&'static str, String)>,
    date_style: Option<String>,
    time_style: Option<String>,
    formatter: DateTimeFormatter<CompositeFieldSet>,
    range: Option<Range>,
    /// The range formatter of the composite field set, which writes both dates whole.
    whole: Option<DateRangeFormatter<CompositeFieldSet>>,
    /// The function `format` gives, once made.
    bound_format: Value,
}

/// The range formatter of a field set: ICU4X collapses the fields a range shares for the
/// field sets of a date, a time, or both, and not for the composite one.
enum Range {
    Date(DateRangeFormatter<DateFieldSet>),
    Time(DateRangeFormatter<TimeFieldSet>),
    DateTime(DateRangeFormatter<DateAndTimeFieldSet>),
    Other(Box<DateRangeFormatter<CompositeFieldSet>>),
}

impl Range {
    fn new(
        data: &super::Data,
        prefs: DateTimeFormatterPreferences,
        field_set: CompositeFieldSet,
    ) -> Option<Range> {
        Some(match field_set {
            CompositeFieldSet::Date(set) => {
                Range::Date(DateRangeFormatter::try_new_unstable(data, prefs, set).ok()?)
            }
            CompositeFieldSet::Time(set) => {
                Range::Time(DateRangeFormatter::try_new_unstable(data, prefs, set).ok()?)
            }
            CompositeFieldSet::DateTime(set) => {
                Range::DateTime(DateRangeFormatter::try_new_unstable(data, prefs, set).ok()?)
            }
            set => Range::Other(Box::new(
                DateRangeFormatter::try_new_unstable(data, prefs, set).ok()?,
            )),
        })
    }

    fn write(&self, x: &Zoned, y: &Zoned, sink: &mut Collect) {
        let _ = match self {
            Range::Date(range) => range.format(x, y).write_to_parts(sink),
            Range::Time(range) => range.format(x, y).write_to_parts(sink),
            Range::DateTime(range) => range.format(x, y).write_to_parts(sink),
            Range::Other(range) => range.format(x, y).write_to_parts(sink),
        };
    }
}

/// What ICU4X formats: a local date and time with its zone.
type Zoned = ZonedDateTime<Iso, icu_time::TimeZoneInfo<icu_time::zone::models::AtTime>>;

impl DateTimeFormatSlots {
    pub(crate) fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.bound_format);
    }

    /// The parts of `input`, formatted.
    fn parts(&self, input: &Zoned) -> Vec<DatePart> {
        let mut sink = Collect::new(false);
        let _ = self.formatter.format(input).write_to_parts(&mut sink);
        let mut parts = sink.out;
        self.midnight_24(&mut parts, input, input);
        parts
    }

    /// In the cycle h24, which ICU4X writes as h23, the hour of midnight written 24: the hour
    /// of `x`, or of `y` on the end of a range.
    fn midnight_24(&self, parts: &mut [DatePart], x: &Zoned, y: &Zoned) {
        if self.hour_cycle != Some("h24") {
            return;
        }
        for (kind, text, source) in parts.iter_mut() {
            let at = if *source == Some("endRange") { y } else { x };
            if *kind == "hour"
                && at.time.hour.number() == 0
                && let Some(zero) = text.chars().last()
            {
                *text = twenty_four(zero);
            }
        }
    }
}

/// 24 in the digits whose zero is `zero`: the digits of a numbering system follow its zero,
/// but for `hanidec`'s.
fn twenty_four(zero: char) -> String {
    const HANIDEC: [char; 5] = ['\u{3007}', '\u{4e00}', '\u{4e8c}', '\u{4e09}', '\u{56db}'];
    if zero == HANIDEC[0] {
        return [HANIDEC[2], HANIDEC[4]].iter().collect();
    }
    [2, 4]
        .iter()
        .filter_map(|digit| char::from_u32(zero as u32 + digit))
        .collect()
}

pub(super) fn install(rt: &mut Runtime, intl: &Object) {
    let constructor = rt.intl_constructor(
        intl,
        "DateTimeFormat",
        0,
        Some(call),
        construct,
        Intrinsic::IntlDateTimeFormatPrototype,
        &[("supportedLocalesOf", 1, supported_locales_of)],
        &[
            Member::Getter("format", format_getter),
            Member::Method("formatToParts", 1, format_to_parts),
            Member::Method("formatRange", 2, format_range),
            Member::Method("formatRangeToParts", 2, format_range_to_parts),
            Member::Method("resolvedOptions", 0, resolved_options),
        ],
    );
    rt.set_intrinsic(Intrinsic::IntlDateTimeFormat, constructor.into());
}

fn supported_locales_of(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    negotiate::supported_locales_of(call.rt, args)
}

/// `Intl.DateTimeFormat(...)` without `new`: a new one all the same, chained onto `this`
/// when it is an instance.
fn call(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let constructor = call.rt.intrinsic(Intrinsic::IntlDateTimeFormat);
    let made = construct_with(call.rt, &constructor, args)?;
    super::chain(call.rt, made, Intrinsic::IntlDateTimeFormat, &this)
}

/// UnwrapDateTimeFormat.
fn unwrapped(rt: &mut Runtime, this: Value) -> Result<Value, Exception> {
    let has = |slots: &Slots| matches!(slots, Slots::DateTimeFormat(_));
    super::unwrap(rt, this, Intrinsic::IntlDateTimeFormat, has)
}

fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let new_target = call.new_target.clone();
    construct_with(call.rt, &new_target, args)
}

fn construct_with(rt: &mut Runtime, new_target: &Value, args: &[Value]) -> Completion {
    let slots = create(
        rt,
        &arg(args, 0),
        &arg(args, 1),
        Required::Any,
        Defaults::Date,
    )?;
    let slots = Slots::DateTimeFormat(Box::new(slots));
    Ok(rt
        .new_intl(new_target, Intrinsic::IntlDateTimeFormatPrototype, slots)?
        .into())
}

/// The ECMA-402 name of an ICU4X calendar.
fn calendar_name(kind: icu_calendar::AnyCalendarKind) -> &'static str {
    use icu_calendar::AnyCalendarKind as K;
    #[allow(deprecated)]
    match kind {
        K::Buddhist => "buddhist",
        K::Chinese => "chinese",
        K::Coptic => "coptic",
        K::Dangi => "dangi",
        K::Ethiopian => "ethiopic",
        K::EthiopianAmeteAlem => "ethioaa",
        K::Hebrew => "hebrew",
        K::Indian => "indian",
        K::HijriTabularTypeIIFriday => "islamic-civil",
        K::HijriTabularTypeIIThursday => "islamic-tbla",
        K::HijriUmmAlQura => "islamic-umalqura",
        K::Iso => "iso8601",
        K::Japanese | K::JapaneseExtended => "japanese",
        K::Persian => "persian",
        K::Roc => "roc",
        _ => "gregory",
    }
}

/// The values the relevant keys `ca`, `hc` and `nu` take in `locale`, the default first: the
/// empty string for `hc`, whose default is the locale's.
fn key_values(data: &super::Data, key: &str, locale: &Locale) -> Vec<String> {
    match key {
        "ca" => {
            let prefs = icu_calendar::preferences::CalendarPreferences::from(locale);
            let default = icu_calendar::AnyCalendarKind::try_new(prefs)
                .map(calendar_name)
                .unwrap_or("gregory");
            std::iter::once(default)
                .chain(negotiate::CALENDARS.iter().copied())
                .map(str::to_string)
                .collect()
        }
        "hc" => ["", "h11", "h12", "h23", "h24"]
            .iter()
            .map(|value| value.to_string())
            .collect(),
        _ => super::number::numbering_systems(data, key, locale),
    }
}

/// A Unicode type option (`calendar`, `numberingSystem`): `RangeError` when it is not one.
fn type_option(
    rt: &mut Runtime,
    options: &options::Options,
    name: &str,
) -> Result<Option<String>, Exception> {
    let value = options::get_string(rt, options, name, &[], None)?;
    if value
        .as_deref()
        .is_some_and(|value| !locale::is_type_sequence(value))
    {
        return Err(rt.range_error(&format!("{name} is not a Unicode type")));
    }
    Ok(value)
}

/// CreateDateTimeFormat, without the object.
pub(crate) fn create(
    rt: &mut Runtime,
    locales: &Value,
    options: &Value,
    required: Required,
    defaults: Defaults,
) -> Result<DateTimeFormatSlots, Exception> {
    let requested = negotiate::canonicalize_locale_list(rt, locales)?;
    let options = options::coerce_options_to_object(rt, options)?;
    let matcher = negotiate::matcher(rt, &options)?;
    let calendar = type_option(rt, &options, "calendar")?;
    let numbering_system = type_option(rt, &options, "numberingSystem")?;
    let hour12 = options::get_boolean(rt, &options, "hour12", None)?;
    let hour_cycle = options::get_string(
        rt,
        &options,
        "hourCycle",
        &["h11", "h12", "h23", "h24"],
        None,
    )?;
    let hour_cycle = if hour12.is_some() { None } else { hour_cycle };
    let default = rt.default_locale();
    let mut resolved = negotiate::resolve(
        &|locale: &super::locale::Locale| rt.intl_data.available(locale),
        &requested,
        &matcher,
        &["ca", "hc", "nu"],
        &[
            ("ca", calendar),
            ("hc", hour_cycle),
            ("nu", numbering_system),
        ],
        &|key: &str, locale: &Locale| key_values(&rt.intl_data, key, locale),
        &default,
    );
    // hour12 makes the option hc null, which takes the place of the extension's value.
    if hour12.is_some() && locale::keyword(&resolved.locale, "hc").is_some() {
        locale::set_keyword(&mut resolved.locale, "hc", None);
    }
    let calendar = resolved.value("ca").to_string();
    let numbering_system = resolved.value("nu").to_string();
    let hc = match hour12 {
        Some(_) => String::new(),
        None => resolved.value("hc").to_string(),
    };
    // The time zone.
    let time_zone = options::read(rt, &options, "timeZone")?;
    let zone = match time_zone.is_undefined() {
        true => default_time_zone(rt),
        false => {
            let text = rt.to_string(&time_zone)?;
            let text = rt.ascii(&text)?;
            match text.as_deref().and_then(timezone::resolve) {
                Some(zone) => zone,
                None => return Err(rt.range_error("the time zone is not one the data has")),
            }
        }
    };
    // The components, the matcher, the styles.
    let mut components: Vec<(&'static str, Option<String>)> = Vec::new();
    let mut fractional: Option<i32> = None;
    for (name, values) in COMPONENTS {
        if name == "timeZoneName" {
            fractional = options::get_number(rt, &options, "fractionalSecondDigits", 1, 3, None)?;
        }
        let value = options::get_string(rt, &options, name, values, None)?;
        components.push((name, value));
    }
    options::get_string(
        rt,
        &options,
        "formatMatcher",
        &["basic", "best fit"],
        Some("best fit"),
    )?;
    let date_style = options::get_string(rt, &options, "dateStyle", &STYLES, None)?;
    let time_style = options::get_string(rt, &options, "timeStyle", &STYLES, None)?;
    let has_components =
        components.iter().any(|(_, value)| value.is_some()) || fractional.is_some();
    let component = |name: &str, components: &[(&str, Option<String>)]| {
        components
            .iter()
            .find(|(n, _)| *n == name)
            .and_then(|(_, value)| value.clone())
    };
    if date_style.is_some() || time_style.is_some() {
        if has_components {
            return Err(rt.type_error("dateStyle and timeStyle take no component options"));
        }
        if required == Required::Date && time_style.is_some() {
            return Err(rt.type_error("a date format takes no timeStyle"));
        }
        if required == Required::Time && date_style.is_some() {
            return Err(rt.type_error("a time format takes no dateStyle"));
        }
    } else {
        let mut need_defaults = true;
        if matches!(required, Required::Date | Required::Any)
            && ["weekday", "year", "month", "day"]
                .iter()
                .any(|name| component(name, &components).is_some())
        {
            need_defaults = false;
        }
        if matches!(required, Required::Time | Required::Any)
            && (["dayPeriod", "hour", "minute", "second"]
                .iter()
                .any(|name| component(name, &components).is_some())
                || fractional.is_some())
        {
            need_defaults = false;
        }
        let mut set = |names: &[&str]| {
            for (name, value) in components.iter_mut() {
                if names.contains(name) {
                    *value = Some("numeric".into());
                }
            }
        };
        if need_defaults && matches!(defaults, Defaults::Date | Defaults::All) {
            set(&["year", "month", "day"]);
        }
        if need_defaults && matches!(defaults, Defaults::Time | Defaults::All) {
            set(&["hour", "minute", "second"]);
        }
    }
    // The formatter: the data locale with the resolved keys.
    let mut data_locale = resolved.data_locale.clone();
    locale::set_keyword(&mut data_locale, "ca", Some(&calendar));
    locale::set_keyword(&mut data_locale, "nu", Some(&numbering_system));
    // hour12 asks for the locale's 12-hour or 24-hour cycle: h12 and h23 in every locale
    // here. ICU4X has no h24, which formats as h23.
    let icu_hc = match (hour12, hc.as_str()) {
        (Some(true), _) => "h12",
        (Some(false), _) => "h23",
        (None, "h24") => "h23",
        (None, other) => other,
    };
    locale::set_keyword(
        &mut data_locale,
        "hc",
        (!icu_hc.is_empty()).then_some(icu_hc),
    );
    let prefs = DateTimeFormatterPreferences::from(&data_locale);
    let field_set = match (&date_style, &time_style) {
        (None, None) => {
            let bag = field_bag(&components, fractional);
            bag.to_field_set_builder().build_composite()
        }
        _ => style_builder(date_style.as_deref(), time_style.as_deref()).build_composite(),
    };
    let field_set =
        field_set.map_err(|_| rt.type_error("the options name no format the data has"))?;
    rt.charge(super::DATA_UNITS)?;
    let data = &*rt.intl_data.clone();
    let formatter = DateTimeFormatter::try_new_unstable(data, prefs, field_set)
        .map_err(|_| rt.range_error("the data has no format for these options"))?;
    let range = Range::new(data, prefs, field_set);
    let whole = DateRangeFormatter::try_new_unstable(data, prefs, field_set).ok();
    // What the pattern shows.
    let pattern = {
        let input = zoned(&zone.zone, 0.0);
        let mut text = String::new();
        let _ = formatter.format(&input).pattern().write_to(&mut text);
        text
    };
    let shown = pattern_fields(&pattern);
    let hour_cycle = shown.iter().find_map(|(name, value)| match *name {
        "hourCycle" => Some(match (value.as_str(), hc.as_str()) {
            ("h23", "h24") => "h24",
            ("h11", _) => "h11",
            ("h12", _) => "h12",
            ("h24", _) => "h24",
            _ => "h23",
        }),
        _ => None,
    });
    let asked = asked_day_period(&components);
    let asked_era = components
        .iter()
        .find_map(|(name, value)| (*name == "era").then(|| value.clone()).flatten());
    let components = match date_style.is_some() || time_style.is_some() {
        true => Vec::new(),
        false => COMPONENTS
            .iter()
            .flat_map(|(name, _)| match *name {
                "timeZoneName" => vec!["fractionalSecondDigits", "timeZoneName"],
                name => vec![name],
            })
            // A day period shows only where the options asked for one.
            .filter(|name| *name != "dayPeriod" || asked)
            .filter_map(|name| shown.iter().find(|(n, _)| *n == name).cloned())
            // An era shows at the pattern's width, and reports the width asked for.
            .map(|(name, shown)| match (name, &asked_era) {
                ("era", Some(asked)) => (name, asked.clone()),
                _ => (name, shown),
            })
            .collect(),
    };
    Ok(DateTimeFormatSlots {
        locale: resolved.locale.to_string(),
        calendar,
        numbering_system,
        time_zone: zone.id,
        zone: zone.zone,
        hour_cycle,
        components,
        date_style,
        time_style,
        formatter,
        range,
        whole,
        bound_format: Value::UNDEFINED,
    })
}

/// Whether the options asked for a day period.
fn asked_day_period(components: &[(&'static str, Option<String>)]) -> bool {
    components
        .iter()
        .any(|(name, value)| *name == "dayPeriod" && value.is_some())
}

/// DefaultTimeZone: the host's, UTC when the data lacks it.
fn default_time_zone(rt: &mut Runtime) -> timezone::Resolved {
    let id = rt.host.time_zone_id();
    timezone::resolve(&id).unwrap_or_else(|| timezone::resolve("UTC").expect("the data has UTC"))
}

/// The field bag of the component options.
fn field_bag(
    components: &[(&'static str, Option<String>)],
    fractional: Option<i32>,
) -> DateTimeFieldBag {
    let mut bag = DateTimeFieldBag::default();
    for (name, value) in components {
        let Some(value) = value.as_deref() else {
            continue;
        };
        match *name {
            "weekday" => {
                bag.weekday = Some(match value {
                    "narrow" => field::Weekday::Narrow,
                    "short" => field::Weekday::Short,
                    _ => field::Weekday::Long,
                })
            }
            "era" => {
                bag.era = Some(match value {
                    "narrow" => field::Era::Narrow,
                    "short" => field::Era::Short,
                    _ => field::Era::Long,
                })
            }
            "year" => {
                bag.year = Some(match value {
                    "2-digit" => field::Year::TwoDigit,
                    _ => field::Year::Numeric,
                })
            }
            "month" => {
                bag.month = Some(match value {
                    "2-digit" => field::Month::TwoDigit,
                    "numeric" => field::Month::Numeric,
                    "narrow" => field::Month::Narrow,
                    "short" => field::Month::Short,
                    _ => field::Month::Long,
                })
            }
            "day" => {
                bag.day = Some(match value {
                    "2-digit" => field::Day::TwoDigit,
                    _ => field::Day::Numeric,
                })
            }
            "dayPeriod" => {
                bag.day_period = Some(match value {
                    "narrow" => field::DayPeriod::FlexibleNarrow,
                    "short" => field::DayPeriod::FlexibleShort,
                    _ => field::DayPeriod::FlexibleLong,
                })
            }
            "hour" => {
                bag.hour = Some(match value {
                    "2-digit" => field::Hour::TwoDigit,
                    _ => field::Hour::Numeric,
                })
            }
            "minute" => {
                bag.minute = Some(match value {
                    "2-digit" => field::Minute::TwoDigit,
                    _ => field::Minute::Numeric,
                })
            }
            "second" => {
                bag.second = Some(match value {
                    "2-digit" => field::Second::TwoDigit,
                    _ => field::Second::Numeric,
                })
            }
            _ => {
                bag.time_zone_name = Some(match value {
                    "short" => field::TimeZoneName::ShortSpecific,
                    "long" => field::TimeZoneName::LongSpecific,
                    "shortOffset" => field::TimeZoneName::ShortOffset,
                    "longOffset" => field::TimeZoneName::LongOffset,
                    "shortGeneric" => field::TimeZoneName::ShortGeneric,
                    _ => field::TimeZoneName::LongGeneric,
                })
            }
        }
    }
    bag.fractional_second_digits = fractional.map(|digits| match digits {
        1 => field::FractionalSecondDigits::F1,
        2 => field::FractionalSecondDigits::F2,
        _ => field::FractionalSecondDigits::F3,
    });
    bag
}

/// The field set of the date and time styles.
fn style_builder(date_style: Option<&str>, time_style: Option<&str>) -> FieldSetBuilder {
    let length = |style: &str| match style {
        "full" | "long" => Length::Long,
        "medium" => Length::Medium,
        _ => Length::Short,
    };
    let mut builder = FieldSetBuilder::default();
    builder.length = date_style.or(time_style).map(length);
    builder.date_fields = date_style.map(|style| match style {
        "full" => DateFields::YMDE,
        _ => DateFields::YMD,
    });
    builder.time_precision = time_style.map(|style| match style {
        "short" => TimePrecision::Minute,
        _ => TimePrecision::Second,
    });
    builder.zone_style = time_style.and_then(|style| match style {
        "full" => Some(ZoneStyle::SpecificLong),
        "long" => Some(ZoneStyle::SpecificShort),
        _ => None,
    });
    builder
}

/// The components a pattern shows, as `resolvedOptions` names them, with the hour cycle of
/// its hour as `hourCycle`.
fn pattern_fields(pattern: &str) -> Vec<(&'static str, String)> {
    let mut fields: Vec<(&'static str, String)> = Vec::new();
    let mut chars = pattern.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        if c == '\'' {
            quoted = !quoted;
            continue;
        }
        if quoted || !c.is_ascii_alphabetic() {
            continue;
        }
        let mut count = 1;
        while chars.peek() == Some(&c) {
            chars.next();
            count += 1;
        }
        let width = |count: usize| match count {
            4 => "long",
            5 => "narrow",
            _ => "short",
        };
        let digits = |count: usize| if count == 2 { "2-digit" } else { "numeric" };
        let (name, value): (&'static str, &str) = match c {
            'G' => ("era", width(count)),
            'y' | 'Y' | 'u' | 'r' => ("year", digits(count)),
            'M' | 'L' => (
                "month",
                match count {
                    1 => "numeric",
                    2 => "2-digit",
                    3 => "short",
                    4 => "long",
                    _ => "narrow",
                },
            ),
            'd' => ("day", digits(count)),
            'E' | 'c' | 'e' => ("weekday", width(count.max(3))),
            'b' | 'B' => ("dayPeriod", width(count)),
            'h' | 'H' | 'K' | 'k' => {
                let cycle = match c {
                    'h' => "h12",
                    'H' => "h23",
                    'K' => "h11",
                    _ => "h24",
                };
                fields.push(("hourCycle", cycle.into()));
                ("hour", digits(count))
            }
            'm' => ("minute", digits(count)),
            's' => ("second", digits(count)),
            'S' => {
                fields.push(("fractionalSecondDigits", count.to_string()));
                continue;
            }
            'z' => ("timeZoneName", if count == 4 { "long" } else { "short" }),
            'O' => (
                "timeZoneName",
                if count == 4 {
                    "longOffset"
                } else {
                    "shortOffset"
                },
            ),
            'v' => (
                "timeZoneName",
                if count == 4 {
                    "longGeneric"
                } else {
                    "shortGeneric"
                },
            ),
            'V' => ("timeZoneName", "longGeneric"),
            _ => continue,
        };
        if !fields.iter().any(|(n, _)| *n == name) {
            fields.push((name, value.to_string()));
        }
    }
    fields
}

/// The input ICU4X formats for the time value `t` in `zone`: local date and time, and the
/// zone with its offset then.
fn zoned(
    zone: &Zone,
    t: f64,
) -> ZonedDateTime<Iso, icu_time::TimeZoneInfo<icu_time::zone::models::AtTime>> {
    let offset = zone.offset_at(t);
    let local = t as i64 + i64::from(offset) * 1000;
    let ms = local.rem_euclid(86_400_000);
    let days = (local - ms) / 86_400_000;
    // Day 719,163 of the Rata Die count is 1970-01-01.
    let date = Date::from_rata_die(RataDie::new(days + 719_163), Iso);
    let time = Time::try_new(
        (ms / 3_600_000) as u8,
        (ms / 60_000 % 60) as u8,
        (ms / 1000 % 60) as u8,
        (ms % 1000) as u32 * 1_000_000,
    )
    .expect("a time of day");
    let zone = zone.icu(offset).at_date_time(DateTime { date, time });
    ZonedDateTime { date, time, zone }
}

/// A part of a formatted date: its type, its text and, in a range, its source.
type DatePart = (&'static str, String, Option<&'static str>);

/// A sink for a formatted date's parts: each piece of text with the datetime field it is in,
/// and the side of a range it is on.
struct Collect {
    stack: Vec<Part>,
    out: Vec<DatePart>,
    /// The field each part of `out` was written in, so that two fields of one type stay two.
    field: Vec<usize>,
    fields: usize,
    range: bool,
}

impl Collect {
    fn new(range: bool) -> Collect {
        Collect {
            stack: Vec::new(),
            out: Vec::new(),
            field: Vec::new(),
            fields: 0,
            range,
        }
    }
}

impl core::fmt::Write for Collect {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        if text.is_empty() {
            return Ok(());
        }
        let datetime = self
            .stack
            .iter()
            .find(|part| part.category == "datetime" && !part.value.ends_with("Range"));
        let inner = self.stack.last().map(|part| part.value);
        let kind: &'static str = match datetime.map(|part| part.value) {
            None => "literal",
            Some("second") => match inner {
                Some("decimal") => "literal",
                Some("fraction") => "fractionalSecond",
                _ => "second",
            },
            Some(value) => value,
        };
        let source = self.range.then(|| {
            self.stack
                .iter()
                .find_map(|part| match part.value {
                    "startRange" => Some("startRange"),
                    "endRange" => Some("endRange"),
                    _ => None,
                })
                .unwrap_or("shared")
        });
        let field = if kind == "literal" { 0 } else { self.fields };
        match (self.out.last_mut(), self.field.last()) {
            (Some((last, so_far, last_source)), Some(&last_field))
                if *last == kind && *last_source == source && last_field == field =>
            {
                so_far.push_str(text)
            }
            _ => {
                self.out.push((kind, text.to_string(), source));
                self.field.push(field);
            }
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
        if part.category == "datetime"
            && self
                .stack
                .iter()
                .all(|p| p.category != "datetime" || p.value.ends_with("Range"))
        {
            self.fields += 1;
        }
        self.stack.push(part);
        let result = f(self);
        self.stack.pop();
        result
    }
}

fn slots_of<'a>(rt: &'a Runtime, this: &'a Value) -> Option<&'a DateTimeFormatSlots> {
    match rt.intl_slots(this) {
        Some(Slots::DateTimeFormat(slots)) => Some(slots),
        _ => None,
    }
}

fn this_slots<'a>(
    rt: &'a mut Runtime,
    this: &'a Value,
    method: &str,
) -> Result<&'a DateTimeFormatSlots, Exception> {
    if slots_of(rt, this).is_none() {
        return Err(rt.type_error(&format!(
            "Intl.DateTimeFormat.prototype.{method} needs an Intl.DateTimeFormat"
        )));
    }
    Ok(slots_of(rt, this).expect("a DateTimeFormat"))
}

/// The time value a format method takes: the host's clock for `undefined`, else ToNumber,
/// TimeClip'd; a `RangeError` for one that is not a time.
fn time_value(rt: &mut Runtime, date: &Value) -> Result<f64, Exception> {
    let t = match date.is_undefined() {
        true => rt.now()?,
        false => rt.to_number(date)?,
    };
    match t.is_finite() && t.abs() <= 8.64e15 {
        true => Ok(t.trunc() + 0.0),
        false => Err(rt.range_error("the date is not a valid time")),
    }
}

/// FormatDateTimePattern: the parts of `t` as `slots` formats it, charged a unit a part and
/// a unit per 64 bytes of text.
fn partition(
    rt: &mut Runtime,
    slots: &DateTimeFormatSlots,
    t: f64,
) -> Result<Vec<DatePart>, Exception> {
    let parts = slots.parts(&zoned(&slots.zone, t));
    charge(rt, &parts)?;
    Ok(parts)
}

fn charge(rt: &mut Runtime, parts: &[DatePart]) -> Result<(), Exception> {
    let length: usize = parts.iter().map(|(_, text, _)| text.len()).sum();
    rt.charge(parts.len() as u64 + length as u64 / BYTES_PER_UNIT)
}

fn join(rt: &mut Runtime, parts: &[DatePart]) -> Completion {
    let text: String = parts.iter().map(|(_, text, _)| text.as_str()).collect();
    rt.string_room(text.encode_utf16().count(), false)?;
    Ok(rt.string(&text).into())
}

/// The getter of `format`: a function bound to this `DateTimeFormat`, made once.
fn format_getter(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let this = unwrapped(call.rt, this)?;
    let bound = this_slots(call.rt, &this, "format")?.bound_format.clone();
    if !bound.is_undefined() {
        return Ok(bound);
    }
    let function = call.rt.native_function("", 1, bound_format, this.clone());
    let object = this.to_ref::<JsObject>().expect("a DateTimeFormat");
    if let Class::Intl(slots) = call.rt.heap.get_mut(&object).class_mut()
        && let Slots::DateTimeFormat(slots) = slots.as_mut()
    {
        slots.bound_format = function.clone().into();
    }
    Ok(function.into())
}

fn bound_format(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let format = call.data.clone();
    let t = time_value(call.rt, &arg(args, 0))?;
    let slots = slots_of(call.rt, &format).expect("bound to a DateTimeFormat");
    let parts = slots.parts(&zoned(&slots.zone, t));
    charge(call.rt, &parts)?;
    join(call.rt, &parts)
}

fn format_to_parts(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    this_slots(call.rt, &this, "formatToParts")?;
    let t = time_value(call.rt, &arg(args, 0))?;
    let slots = slots_of(call.rt, &this).expect("a DateTimeFormat");
    let parts = slots.parts(&zoned(&slots.zone, t));
    charge(call.rt, &parts)?;
    super::number::parts_array(call.rt, &parts)
}

/// The parts of the range from `x` to `y`, every part's source marked.
fn range_parts(
    call: &mut Call<'_>,
    this: &Value,
    args: &[Value],
    method: &str,
) -> Result<Vec<DatePart>, Exception> {
    this_slots(call.rt, this, method)?;
    let (start, end) = (arg(args, 0), arg(args, 1));
    if start.is_undefined() || end.is_undefined() {
        return Err(call
            .rt
            .type_error(&format!("{method} needs a start and an end")));
    }
    let x = time_value(call.rt, &start)?;
    let y = time_value(call.rt, &end)?;
    let slots = slots_of(call.rt, this).expect("a DateTimeFormat");
    let (x, y) = (zoned(&slots.zone, x), zoned(&slots.zone, y));
    let mut sink = Collect::new(true);
    // Dates whose fields are all alike are one date, its parts shared.
    let (mut one, mut other) = (Collect::new(false), Collect::new(false));
    let _ = slots.formatter.format(&x).write_to_parts(&mut one);
    let _ = slots.formatter.format(&y).write_to_parts(&mut other);
    if one.out == other.out {
        let _ = slots.formatter.format(&x).write_to_parts(&mut sink);
    } else if let Some(range) = &slots.range {
        range.write(&x, &y, &mut sink);
        // A range pattern whose names the data does not load writes a field the dates do
        // not show alone.
        let mut alone = Collect::new(false);
        let _ = slots.formatter.format(&x).write_to_parts(&mut alone);
        let _ = slots.formatter.format(&y).write_to_parts(&mut alone);
        let lost = sink.out.iter().any(|(kind, text, _)| {
            *kind != "literal"
                && !alone
                    .out
                    .iter()
                    .any(|(other, other_text, _)| other == kind && other_text == text)
        });
        if lost {
            sink = Collect::new(true);
            if let Some(whole) = &slots.whole {
                let _ = whole.format(&x, &y).write_to_parts(&mut sink);
            }
        }
    }
    match sink.out.is_empty() {
        false => {}
        true => {
            // Without range data: both dates, each on its side, around a dash.
            let _ = sink.with_part(icu_datetime::parts::RANGE_START, |sink| {
                slots.formatter.format(&x).write_to_parts(sink)
            });
            let _ = sink.write_str(" – ");
            let _ = sink.with_part(icu_datetime::parts::RANGE_END, |sink| {
                slots.formatter.format(&y).write_to_parts(sink)
            });
        }
    }
    let mut parts = mark_shared(sink.out);
    slots.midnight_24(&mut parts, &x, &y);
    charge(call.rt, &parts)?;
    Ok(parts)
}

/// The sources of a range's parts as ECMA-402 gives them: a field written once for both dates
/// is shared, one written for each keeps its side, and a literal is on a side when the fields
/// on both sides of it are.
fn mark_shared(mut parts: Vec<DatePart>) -> Vec<DatePart> {
    let on_side = |parts: &[DatePart], kind: &str, side: &str| {
        parts
            .iter()
            .any(|(other, _, source)| *other == kind && *source == Some(side))
    };
    let fields: Vec<Option<&'static str>> = parts
        .iter()
        .map(|(kind, _, source)| match (*kind, *source) {
            ("literal", _) => None,
            (kind, Some("startRange")) if on_side(&parts, kind, "endRange") => Some("startRange"),
            (kind, Some("endRange")) if on_side(&parts, kind, "startRange") => Some("endRange"),
            _ => Some("shared"),
        })
        .collect();
    for index in 0..parts.len() {
        let source = match fields[index] {
            Some(source) => source,
            None => {
                let before = fields[..index].iter().rev().find_map(|field| *field);
                let after = fields[index + 1..].iter().find_map(|field| *field);
                match (before, after) {
                    (Some(a), Some(b)) if a == b && a != "shared" => a,
                    (None, Some(b)) | (Some(b), None) if b != "shared" => b,
                    _ => "shared",
                }
            }
        };
        parts[index].2 = Some(source);
    }
    parts
}

fn format_range(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let parts = range_parts(call, &this, args, "formatRange")?;
    join(call.rt, &parts)
}

fn format_range_to_parts(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let parts = range_parts(call, &this, args, "formatRangeToParts")?;
    super::number::parts_array(call.rt, &parts)
}

fn resolved_options(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let this = unwrapped(rt, this)?;
    let slots = this_slots(rt, &this, "resolvedOptions")?;
    let mut texts: Vec<(&str, String)> = vec![
        ("locale", slots.locale.clone()),
        ("calendar", slots.calendar.clone()),
        ("numberingSystem", slots.numbering_system.clone()),
        ("timeZone", slots.time_zone.clone()),
    ];
    let hour_cycle = slots.hour_cycle;
    if let Some(cycle) = hour_cycle {
        texts.push(("hourCycle", cycle.to_string()));
    }
    let components = slots.components.clone();
    let styles = [
        ("dateStyle", slots.date_style.clone()),
        ("timeStyle", slots.time_style.clone()),
    ];
    let object = rt.new_object();
    for (name, text) in texts {
        let value = rt.string(&text).into();
        rt.put_named(&object, name, value)?;
    }
    if let Some(cycle) = hour_cycle {
        rt.put_named(
            &object,
            "hour12",
            Value::boolean(matches!(cycle, "h11" | "h12")),
        )?;
    }
    for (name, text) in components {
        let value = match name {
            "fractionalSecondDigits" => Value::number(text.parse().unwrap_or(0.0)),
            _ => rt.string(&text).into(),
        };
        rt.put_named(&object, name, value)?;
    }
    for (name, style) in styles {
        if let Some(style) = style {
            let value = rt.string(&style).into();
            rt.put_named(&object, name, value)?;
        }
    }
    Ok(object.into())
}

/// `Date.prototype.toLocaleString`, `toLocaleDateString` and `toLocaleTimeString`: "Invalid
/// Date" for a time that is not one, else the time as a `DateTimeFormat` made for `locales`
/// and `options` with `required` and `defaults` formats it.
pub(crate) fn to_locale_string(
    rt: &mut Runtime,
    t: f64,
    locales: &Value,
    options: &Value,
    required: Required,
    defaults: Defaults,
) -> Completion {
    if t.is_nan() {
        return Ok(rt.string("Invalid Date").into());
    }
    let slots = create(rt, locales, options, required, defaults)?;
    let parts = partition(rt, &slots, t)?;
    join(rt, &parts)
}

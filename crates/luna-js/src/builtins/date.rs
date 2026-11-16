//! `Date`: time values in milliseconds, local time through the embedder's time zone, the
//! current time through its clock; the constructor, `now`, `parse` and `UTC`; the
//! prototype's getters, setters and formats, with Annex B's `getYear`, `setYear` and
//! `toGMTString`. The formats are official QuickJS's; `toLocaleString` and its kin format
//! through `Intl.DateTimeFormat` with the feature `intl`, and as QuickJS does without Intl
//! otherwise.

use super::{arg, date_parse, number};
use crate::atom::Atom;
use crate::embed::TimeZone;
use crate::heap::Value;
use crate::interp::Hint;
use crate::object::{Call, Class, Completion, Flags, JsObject};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};
use crate::string::JsString;

pub(crate) const MS_PER_DAY: f64 = 86_400_000.0;
const MONTH_DAYS: [i64; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
const DAY_NAMES: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTH_NAMES: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The days from 1970-01-01 to January 1 of `year`.
pub(crate) fn days_from_year(year: i64) -> i64 {
    365 * (year - 1970) + (year - 1969).div_euclid(4) - (year - 1901).div_euclid(100)
        + (year - 1601).div_euclid(400)
}

fn days_in_year(year: i64) -> i64 {
    365 + i64::from(year % 4 == 0) - i64::from(year % 100 == 0) + i64::from(year % 400 == 0)
}

/// The days of `month` (from 0) of `year`.
fn month_days(year: i64, month: usize) -> i64 {
    MONTH_DAYS[month]
        + if month == 1 {
            days_in_year(year) - 365
        } else {
            0
        }
}

/// The year the day `days` after 1970-01-01 is in, and the day of that year from 0.
fn year_and_day(days: i64) -> (i64, i64) {
    let mut year = (days * 10_000).div_euclid(3_652_425) + 1970;
    loop {
        let day = days - days_from_year(year);
        if day < 0 {
            year -= 1;
        } else if day >= days_in_year(year) {
            year += 1;
        } else {
            return (year, day);
        }
    }
}

/// The fields of a time value.
pub(crate) struct Fields {
    pub year: i64,
    /// From 0.
    pub month: i64,
    /// From 1.
    pub date: i64,
    pub hours: i64,
    pub minutes: i64,
    pub seconds: i64,
    pub ms: i64,
    /// From 0, Sunday.
    pub weekday: i64,
}

/// The fields of the finite time value `t`.
pub(crate) fn fields(t: f64) -> Fields {
    let t = t as i64;
    let time = t.rem_euclid(86_400_000);
    let days = (t - time) / 86_400_000;
    let (year, mut day) = year_and_day(days);
    let mut month = 0;
    while month < 11 && day >= month_days(year, month) {
        day -= month_days(year, month);
        month += 1;
    }
    Fields {
        year,
        month: month as i64,
        date: day + 1,
        hours: time / 3_600_000,
        minutes: time / 60_000 % 60,
        seconds: time / 1000 % 60,
        ms: time % 1000,
        weekday: (days + 4).rem_euclid(7),
    }
}

/// ECMA-262's MakeDay, a year outside -271,821 to 275,760 giving NaN as in official QuickJS.
pub(crate) fn make_day(year: f64, month: f64, date: f64) -> f64 {
    if !(year.is_finite() && month.is_finite() && date.is_finite()) {
        return f64::NAN;
    }
    let (year, month, date) = (year.trunc(), month.trunc(), date.trunc());
    let year = year + (month / 12.0).floor();
    if !(-271_821.0..=275_760.0).contains(&year) {
        return f64::NAN;
    }
    let (year, month) = (year as i64, month.rem_euclid(12.0) as usize);
    let days = days_from_year(year) + (0..month).map(|month| month_days(year, month)).sum::<i64>();
    days as f64 + date - 1.0
}

/// ECMA-262's MakeTime: in the order and with the rounding of its operators.
pub(crate) fn make_time(hours: f64, minutes: f64, seconds: f64, ms: f64) -> f64 {
    if ![hours, minutes, seconds, ms]
        .iter()
        .all(|field| field.is_finite())
    {
        return f64::NAN;
    }
    hours.trunc() * 3_600_000.0 + minutes.trunc() * 60_000.0 + seconds.trunc() * 1000.0 + ms.trunc()
}

/// ECMA-262's MakeDate.
pub(crate) fn make_date(day: f64, time: f64) -> f64 {
    let date = day * MS_PER_DAY + time;
    if date.is_finite() { date } else { f64::NAN }
}

/// ECMA-262's TimeClip: NaN past 8.64e15 milliseconds either side of the epoch.
pub(crate) fn time_clip(t: f64) -> f64 {
    match t.abs() <= 8.64e15 {
        true => t.trunc() + 0.0,
        false => f64::NAN,
    }
}

/// ECMA-262's MakeFullYear: 0 to 99 are 1900 to 1999.
fn make_full_year(year: f64) -> f64 {
    let year = year.trunc();
    if (0.0..=99.0).contains(&year) {
        1900.0 + year
    } else {
        year
    }
}

impl Runtime {
    /// The offset of local time from UTC at the UTC time `t`, in milliseconds.
    fn offset_at(&mut self, t: f64) -> f64 {
        self.host.time_zone().offset_at(t)
    }

    /// ECMA-262's LocalTime.
    pub(crate) fn local_time(&mut self, t: f64) -> f64 {
        t + self.offset_at(t)
    }

    /// ECMA-262's UTC(t): the UTC time of the local time `t`. A local time the zone repeats
    /// is its earlier instant, one it skips is read with the offset before the change.
    pub(crate) fn utc(&mut self, t: f64) -> f64 {
        if !t.is_finite() {
            return f64::NAN;
        }
        let offset = match self.host.time_zone() {
            TimeZone::Fixed(offset) => offset,
            zone @ TimeZone::Varying(_) => {
                // The offsets in effect a day either side: an instant whose offset is one of
                // them and whose local time is `t`.
                let around = [
                    zone.offset_at(t - MS_PER_DAY),
                    zone.offset_at(t + MS_PER_DAY),
                ];
                let instants = around.iter().map(|offset| t - offset);
                let earliest = instants
                    .filter(|u| zone.offset_at(*u) == t - u)
                    .reduce(f64::min);
                earliest.map_or(around[0], |instant| t - instant)
            }
        };
        t - offset
    }

    /// The current time, from the embedder's clock.
    pub(crate) fn now(&mut self) -> Result<f64, Exception> {
        match self.host.now_ms() {
            Some(now) => Ok(now),
            None => Err(self.type_error("the host gives no clock")),
        }
    }

    /// A new Date of the time value `t`, whose prototype is `new_target`'s or
    /// `%Date.prototype%`.
    fn new_date(&mut self, new_target: &Value, t: f64) -> Completion {
        let proto = self.prototype_from_constructor(new_target, Intrinsic::DatePrototype)?;
        Ok(self
            .alloc_object(&proto, Vec::new(), Vec::new(), Class::Date(t))
            .into())
    }
}

/// thisTimeValue.
fn this_time(rt: &mut Runtime, this: &Value, method: &str) -> Result<f64, Exception> {
    match rt.heap.payload::<JsObject>(this).map(JsObject::class) {
        Some(Class::Date(t)) => Ok(*t),
        _ => Err(rt.type_error(&format!("Date.prototype.{method} needs a Date as its this"))),
    }
}

/// Sets the time value of the Date `this`, and gives it back.
fn set_time(rt: &mut Runtime, this: &Value, t: f64) -> Completion {
    let object = this.to_ref::<JsObject>().expect("a Date");
    *rt.heap.get_mut(&object).class_mut() = Class::Date(t);
    Ok(number(t))
}

pub(super) fn install(rt: &mut Runtime) {
    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    let prototype = rt.object_with_proto(&object_prototype);
    rt.set_intrinsic(Intrinsic::DatePrototype, prototype.clone().into());
    let date = rt.native_constructor("Date", 7, call, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::Date, date.clone().into());
    rt.methods(
        &date,
        &[("now", 0, now), ("parse", 1, parse), ("UTC", 7, utc)],
    );
    rt.methods(
        &prototype,
        &[("valueOf", 0, get_time), ("toString", 0, to_string)],
    );
    let to_utc_string = rt.method(&prototype, "toUTCString", 0, to_utc_string);
    let key = rt.name("toGMTString");
    rt.define(&prototype, &key, to_utc_string.into(), super::HIDDEN);
    rt.methods(
        &prototype,
        &[
            ("toISOString", 0, to_iso_string),
            ("toDateString", 0, to_date_string),
            ("toTimeString", 0, to_time_string),
            ("toLocaleString", 0, to_locale_string),
            ("toLocaleDateString", 0, to_locale_date_string),
            ("toLocaleTimeString", 0, to_locale_time_string),
            ("getTimezoneOffset", 0, get_timezone_offset),
            ("getTime", 0, get_time),
            ("getYear", 0, get_year),
            ("getFullYear", 0, get_full_year),
            ("getUTCFullYear", 0, get_utc_full_year),
            ("getMonth", 0, get_month),
            ("getUTCMonth", 0, get_utc_month),
            ("getDate", 0, get_date),
            ("getUTCDate", 0, get_utc_date),
            ("getHours", 0, get_hours),
            ("getUTCHours", 0, get_utc_hours),
            ("getMinutes", 0, get_minutes),
            ("getUTCMinutes", 0, get_utc_minutes),
            ("getSeconds", 0, get_seconds),
            ("getUTCSeconds", 0, get_utc_seconds),
            ("getMilliseconds", 0, get_milliseconds),
            ("getUTCMilliseconds", 0, get_utc_milliseconds),
            ("getDay", 0, get_day),
            ("getUTCDay", 0, get_utc_day),
            ("setTime", 1, set_time_method),
            ("setMilliseconds", 1, set_milliseconds),
            ("setUTCMilliseconds", 1, set_utc_milliseconds),
            ("setSeconds", 2, set_seconds),
            ("setUTCSeconds", 2, set_utc_seconds),
            ("setMinutes", 3, set_minutes),
            ("setUTCMinutes", 3, set_utc_minutes),
            ("setHours", 4, set_hours),
            ("setUTCHours", 4, set_utc_hours),
            ("setDate", 1, set_date),
            ("setUTCDate", 1, set_utc_date),
            ("setMonth", 2, set_month),
            ("setUTCMonth", 2, set_utc_month),
            ("setYear", 1, set_year),
            ("setFullYear", 3, set_full_year),
            ("setUTCFullYear", 3, set_utc_full_year),
            ("toJSON", 1, to_json),
        ],
    );
    rt.link(&date, &prototype);
    let key = Atom::SYMBOL_TO_PRIMITIVE;
    let name = "[Symbol.toPrimitive]";
    rt.symbol_method(&prototype, key, name, to_primitive, Flags::CONFIGURABLE);
}

/// `Date()`: the current time as `toString` writes it.
fn call(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let now = time_clip(rt.now()?);
    let text = text_of(rt, now, Format::Full);
    Ok(rt.string(&text).into())
}

fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let t = match args {
        [] => time_clip(rt.now()?),
        [value] => {
            let t = match rt.heap.payload::<JsObject>(value).map(JsObject::class) {
                Some(Class::Date(t)) => *t,
                _ => {
                    let primitive = rt.to_primitive(value, Hint::Default)?;
                    match JsString::from_value(&primitive) {
                        Some(text) => parse_date(rt, &text),
                        None => rt.to_number(&primitive)?,
                    }
                }
            };
            time_clip(t)
        }
        _ => {
            let date = from_components(rt, args)?;
            time_clip(rt.utc(date))
        }
    };
    let new_target = call.new_target.clone();
    rt.new_date(&new_target, t)
}

/// The time `Date` and `Date.UTC` make from a year, a month, and the date, hours, minutes,
/// seconds and milliseconds when they are given.
fn from_components(rt: &mut Runtime, args: &[Value]) -> Result<f64, Exception> {
    let mut fields = [f64::NAN, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    fields[0] = rt.to_number(&arg(args, 0))?;
    for (field, value) in fields.iter_mut().zip(args).skip(1) {
        *field = rt.to_number(value)?;
    }
    let [year, month, date, hours, minutes, seconds, ms] = fields;
    let day = make_day(make_full_year(year), month, date);
    Ok(make_date(day, make_time(hours, minutes, seconds, ms)))
}

fn now(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Ok(number(time_clip(call.rt.now()?)))
}

/// The time value `text` writes, or NaN.
fn parse_date(rt: &mut Runtime, text: &JsString) -> f64 {
    let Some(parsed) = date_parse::parse(text.units()) else {
        return f64::NAN;
    };
    let [year, month, date, hours, minutes, seconds, ms] = parsed.fields.map(f64::from);
    let date = make_date(
        make_day(year, month, date),
        make_time(hours, minutes, seconds, ms),
    );
    let t = match parsed.local {
        true => rt.utc(date),
        false => date - f64::from(parsed.offset) * 60_000.0,
    };
    time_clip(t)
}

fn parse(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let text = call.rt.to_string(&arg(args, 0))?;
    Ok(number(parse_date(call.rt, &text)))
}

fn utc(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    Ok(number(time_clip(from_components(call.rt, args)?)))
}

fn get_time(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    Ok(number(this_time(call.rt, &this, "getTime")?))
}

fn get_timezone_offset(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let t = this_time(rt, &this, "getTimezoneOffset")?;
    if t.is_nan() {
        return Ok(Value::number(f64::NAN));
    }
    Ok(number((t - rt.local_time(t)) / 60_000.0))
}

/// The getters: each a field of the local or the UTC time.
macro_rules! getters {
    ($($function:ident $name:literal $local:literal $field:ident)*) => {$(
        fn $function(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
            let rt = &mut *call.rt;
            let t = this_time(rt, &this, $name)?;
            if t.is_nan() {
                return Ok(Value::number(f64::NAN));
            }
            let t = if $local { rt.local_time(t) } else { t };
            Ok(number(fields(t).$field as f64))
        }
    )*};
}

getters! {
    get_full_year "getFullYear" true year
    get_utc_full_year "getUTCFullYear" false year
    get_month "getMonth" true month
    get_utc_month "getUTCMonth" false month
    get_date "getDate" true date
    get_utc_date "getUTCDate" false date
    get_hours "getHours" true hours
    get_utc_hours "getUTCHours" false hours
    get_minutes "getMinutes" true minutes
    get_utc_minutes "getUTCMinutes" false minutes
    get_seconds "getSeconds" true seconds
    get_utc_seconds "getUTCSeconds" false seconds
    get_milliseconds "getMilliseconds" true ms
    get_utc_milliseconds "getUTCMilliseconds" false ms
    get_day "getDay" true weekday
    get_utc_day "getUTCDay" false weekday
}

/// Annex B's `getYear`: the local year less 1900.
fn get_year(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let t = this_time(rt, &this, "getYear")?;
    if t.is_nan() {
        return Ok(Value::number(f64::NAN));
    }
    let t = rt.local_time(t);
    Ok(number((fields(t).year - 1900) as f64))
}

fn set_time_method(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    this_time(rt, &this, "setTime")?;
    let t = time_clip(rt.to_number(&arg(args, 0))?);
    set_time(rt, &this, t)
}

/// A setter of the fields from `first` (0 the year, 6 the milliseconds), `count` of them at
/// most, of the local or the UTC time. Every argument given is converted before the time is
/// looked at; the setters but those of the year leave a NaN time NaN.
fn set_fields(
    rt: &mut Runtime,
    this: &Value,
    args: &[Value],
    (method, first, count, local): (&str, usize, usize, bool),
) -> Completion {
    let t = this_time(rt, this, method)?;
    let mut values = vec![rt.to_number(&arg(args, 0))?];
    for value in args.iter().take(count).skip(1) {
        values.push(rt.to_number(value)?);
    }
    if t.is_nan() && first != 0 {
        return Ok(Value::number(f64::NAN));
    }
    let base = match (t.is_nan(), local) {
        (true, _) => 0.0,
        (false, true) => rt.local_time(t),
        (false, false) => t,
    };
    let now = fields(base);
    let mut all = [
        now.year,
        now.month,
        now.date,
        now.hours,
        now.minutes,
        now.seconds,
        now.ms,
    ]
    .map(|field| field as f64);
    all[first..first + values.len()].copy_from_slice(&values);
    let [year, month, date, hours, minutes, seconds, ms] = all;
    let date = make_date(
        make_day(year, month, date),
        make_time(hours, minutes, seconds, ms),
    );
    let t = time_clip(if local { rt.utc(date) } else { date });
    set_time(rt, this, t)
}

macro_rules! setters {
    ($($function:ident $name:literal $first:literal $count:literal $local:literal)*) => {$(
        fn $function(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
            set_fields(call.rt, &this, args, ($name, $first, $count, $local))
        }
    )*};
}

setters! {
    set_milliseconds "setMilliseconds" 6 1 true
    set_utc_milliseconds "setUTCMilliseconds" 6 1 false
    set_seconds "setSeconds" 5 2 true
    set_utc_seconds "setUTCSeconds" 5 2 false
    set_minutes "setMinutes" 4 3 true
    set_utc_minutes "setUTCMinutes" 4 3 false
    set_hours "setHours" 3 4 true
    set_utc_hours "setUTCHours" 3 4 false
    set_date "setDate" 2 1 true
    set_utc_date "setUTCDate" 2 1 false
    set_month "setMonth" 1 2 true
    set_utc_month "setUTCMonth" 1 2 false
    set_full_year "setFullYear" 0 3 true
    set_utc_full_year "setUTCFullYear" 0 3 false
}

/// Annex B's `setYear`: 0 to 99 are 1900 to 1999.
fn set_year(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let t = this_time(rt, &this, "setYear")?;
    let year = rt.to_number(&arg(args, 0))?;
    let t = if t.is_nan() { 0.0 } else { rt.local_time(t) };
    let year = if year.is_nan() {
        year
    } else {
        make_full_year(year)
    };
    let now = fields(t);
    let day = make_day(year, now.month as f64, now.date as f64);
    let date = make_date(day, t.rem_euclid(MS_PER_DAY));
    let t = time_clip(rt.utc(date));
    set_time(rt, &this, t)
}

/// What a format writes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    /// `toString`'s, in local time.
    Full,
    Date,
    Time,
    Utc,
    Iso,
    /// Official QuickJS's without Intl, in local time.
    #[cfg(not(feature = "intl"))]
    Locale,
    #[cfg(not(feature = "intl"))]
    LocaleDate,
    #[cfg(not(feature = "intl"))]
    LocaleTime,
}

/// A year as the formats write it: four digits at least, a `-` before a negative one.
fn year_text(year: i64) -> String {
    match year < 0 {
        true => format!("-{:04}", -year),
        false => format!("{year:04}"),
    }
}

/// The text of the time value `t` in `format`; `Invalid Date` for NaN.
fn text_of(rt: &mut Runtime, t: f64, format: Format) -> String {
    if t.is_nan() {
        return "Invalid Date".to_string();
    }
    let local = !matches!(format, Format::Utc | Format::Iso);
    let offset = if local { rt.local_time(t) - t } else { 0.0 };
    let f = fields(t + offset);
    let (day, month) = (DAY_NAMES[f.weekday as usize], MONTH_NAMES[f.month as usize]);
    let date = format!("{day} {month} {:02} {}", f.date, year_text(f.year));
    let minutes = (offset.abs() / 60_000.0) as i64;
    let sign = if offset < 0.0 { '-' } else { '+' };
    let time = format!(
        "{:02}:{:02}:{:02} GMT{sign}{:02}{:02}",
        f.hours,
        f.minutes,
        f.seconds,
        minutes / 60,
        minutes % 60
    );
    match format {
        Format::Full => format!("{date} {time}"),
        Format::Date => date,
        Format::Time => time,
        Format::Utc => format!(
            "{day}, {:02} {month} {} {:02}:{:02}:{:02} GMT",
            f.date,
            year_text(f.year),
            f.hours,
            f.minutes,
            f.seconds
        ),
        Format::Iso => {
            let year = match (0..=9999).contains(&f.year) {
                true => format!("{:04}", f.year),
                false => format!("{}{:06}", if f.year < 0 { '-' } else { '+' }, f.year.abs()),
            };
            format!(
                "{year}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
                f.month + 1,
                f.date,
                f.hours,
                f.minutes,
                f.seconds,
                f.ms
            )
        }
        #[cfg(not(feature = "intl"))]
        Format::Locale | Format::LocaleDate | Format::LocaleTime => {
            let locale_date = format!("{:02}/{:02}/{}", f.month + 1, f.date, year_text(f.year));
            let hour12 = (f.hours + 11) % 12 + 1;
            let half = if f.hours < 12 { 'A' } else { 'P' };
            let locale_time = format!("{hour12:02}:{:02}:{:02} {half}M", f.minutes, f.seconds);
            match format {
                Format::LocaleDate => locale_date,
                Format::LocaleTime => locale_time,
                _ => format!("{locale_date}, {locale_time}"),
            }
        }
    }
}

macro_rules! formats {
    ($($function:ident $name:literal $format:ident)*) => {$(
        fn $function(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
            let rt = &mut *call.rt;
            let t = this_time(rt, &this, $name)?;
            if Format::$format == Format::Iso && t.is_nan() {
                return Err(rt.range_error("toISOString of an invalid Date"));
            }
            let text = text_of(rt, t, Format::$format);
            Ok(rt.string(&text).into())
        }
    )*};
}

formats! {
    to_string "toString" Full
    to_date_string "toDateString" Date
    to_time_string "toTimeString" Time
    to_utc_string "toUTCString" Utc
    to_iso_string "toISOString" Iso
}

#[cfg(not(feature = "intl"))]
formats! {
    to_locale_string "toLocaleString" Locale
    to_locale_date_string "toLocaleDateString" LocaleDate
    to_locale_time_string "toLocaleTimeString" LocaleTime
}

/// The locale methods with the feature `intl`: the time as a `DateTimeFormat` made for the
/// arguments formats it, with the components each method requires and defaults to.
#[cfg(feature = "intl")]
macro_rules! locale_formats {
    ($($function:ident $name:literal $required:ident $defaults:ident)*) => {$(
        fn $function(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
            use crate::intl::datetime::{Defaults, Required, to_locale_string};
            let rt = &mut *call.rt;
            let t = this_time(rt, &this, $name)?;
            let (locales, options) = (super::arg(args, 0), super::arg(args, 1));
            to_locale_string(rt, t, &locales, &options, Required::$required, Defaults::$defaults)
        }
    )*};
}

#[cfg(feature = "intl")]
locale_formats! {
    to_locale_string "toLocaleString" Any All
    to_locale_date_string "toLocaleDateString" Date Date
    to_locale_time_string "toLocaleTimeString" Time Time
}

/// `toJSON(key)`: `toISOString()`, or `null` for a time that is not finite.
fn to_json(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = rt.to_object(&this)?;
    let value: Value = object.clone().into();
    let primitive = rt.to_primitive(&value, Hint::Number)?;
    if primitive.as_number().is_some_and(|t| !t.is_finite()) {
        return Ok(Value::NULL);
    }
    let key = rt.name("toISOString");
    let method = rt.get(&object, key.atom(), &value)?;
    if !rt.is_callable(&method) {
        return Err(rt.type_error("toJSON needs a toISOString method"));
    }
    rt.call(&method, &value, &[])
}

/// `[Symbol.toPrimitive](hint)`: `"string"` and `"default"` ask for the string first,
/// `"number"` for the number.
fn to_primitive(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let Some(object) = this.to_ref::<JsObject>() else {
        return Err(rt.type_error("Date.prototype[Symbol.toPrimitive] needs an object as its this"));
    };
    let named = |text: &str| {
        let hint = JsString::from_value(&arg(args, 0));
        hint.is_some_and(|hint| hint.units().eq(text.encode_utf16()))
    };
    let hint = match () {
        _ if named("string") || named("default") => Hint::String,
        _ if named("number") => Hint::Number,
        _ => return Err(rt.type_error("the hint is not \"string\", \"number\" or \"default\"")),
    };
    rt.ordinary_to_primitive(&object, hint)
}

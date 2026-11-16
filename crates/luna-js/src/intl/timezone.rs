//! Time zones for Intl: IANA names through `icu_time`'s parser, their offsets at an instant
//! from the IANA database `jiff` bundles, and offset zones such as `+05:30`.

use icu_time::TimeZoneInfo;
use icu_time::zone::UtcOffset;
use icu_time::zone::iana::IanaParserExtended;
use icu_time::zone::models::Base;

/// A time zone Intl formats in.
#[derive(Clone)]
pub enum Zone {
    /// A fixed offset, in minutes.
    Offset(i32),
    /// An IANA zone: ICU4X's identifier, for its names, and the database's rules.
    Named {
        icu: icu_time::TimeZone,
        rules: jiff::tz::TimeZone,
    },
}

/// A time zone as a script named it: its identifier as `resolvedOptions` reports it, and the
/// zone.
pub struct Resolved {
    pub id: String,
    pub zone: Zone,
}

/// The time zone `text` names: an offset (IsTimeZoneOffsetString, without seconds), or an
/// IANA name in any case, reported by its primary identifier. `None` when it names none.
pub fn resolve(text: &str) -> Option<Resolved> {
    if let Some(minutes) = parse_offset(text) {
        return Some(Resolved {
            id: offset_id(minutes),
            zone: Zone::Offset(minutes),
        });
    }
    let found = IanaParserExtended::new().parse(text);
    if found.time_zone == icu_time::TimeZone::UNKNOWN {
        return None;
    }
    let rules = jiff::tz::db()
        .get(found.normalized)
        .or_else(|_| jiff::tz::db().get(found.canonical))
        .ok()?;
    // ECMA-262's AvailableNamedTimeZoneIdentifiers make UTC the primary identifier of
    // Etc/UTC, Etc/GMT and GMT, and of the links to them.
    let id = match found.canonical {
        "Etc/UTC" | "Etc/GMT" | "GMT" | "UTC" => "UTC",
        canonical => canonical,
    };
    Some(Resolved {
        id: id.to_string(),
        zone: Zone::Named {
            icu: found.time_zone,
            rules,
        },
    })
}

/// The minutes of a UTCOffset without seconds: `±HH`, `±HHMM` or `±HH:MM`.
fn parse_offset(text: &str) -> Option<i32> {
    let bytes = text.as_bytes();
    let sign = match bytes.first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let digits = |pair: &[u8]| -> Option<i32> {
        match pair {
            [a, b] if a.is_ascii_digit() && b.is_ascii_digit() => {
                Some(i32::from(a - b'0') * 10 + i32::from(b - b'0'))
            }
            _ => None,
        }
    };
    let (hours, minutes) = match &bytes[1..] {
        [h1, h2] => (digits(&[*h1, *h2])?, 0),
        [h1, h2, m1, m2] => (digits(&[*h1, *h2])?, digits(&[*m1, *m2])?),
        [h1, h2, b':', m1, m2] => (digits(&[*h1, *h2])?, digits(&[*m1, *m2])?),
        _ => return None,
    };
    (hours <= 23 && minutes <= 59).then_some(sign * (hours * 60 + minutes))
}

/// FormatOffsetTimeZoneIdentifier: `±HH:MM`.
fn offset_id(minutes: i32) -> String {
    let sign = if minutes < 0 { '-' } else { '+' };
    let minutes = minutes.abs();
    format!("{sign}{:02}:{:02}", minutes / 60, minutes % 60)
}

impl Zone {
    /// The offset from UTC in seconds at the time value `t`; beyond the database's years, at
    /// its first or last instant.
    pub fn offset_at(&self, t: f64) -> i32 {
        match self {
            Zone::Offset(minutes) => minutes * 60,
            Zone::Named { rules, .. } => {
                let (min, max) = (
                    jiff::Timestamp::MIN.as_millisecond(),
                    jiff::Timestamp::MAX.as_millisecond(),
                );
                let ms = (t as i64).clamp(min, max);
                let instant =
                    jiff::Timestamp::from_millisecond(ms).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
                rules.to_offset(instant).seconds()
            }
        }
    }

    /// ICU4X's time zone with the offset `seconds`.
    pub fn icu(&self, seconds: i32) -> TimeZoneInfo<Base> {
        let id = match self {
            Zone::Offset(_) => icu_time::TimeZone::UNKNOWN,
            Zone::Named { icu, .. } => *icu,
        };
        id.with_offset(UtcOffset::try_from_seconds(seconds).ok())
    }
}

/// The primary identifiers of the IANA zones, sorted: `Intl.supportedValuesOf("timeZone")`.
pub fn available() -> Vec<String> {
    let mut ids: Vec<String> = IanaParserExtended::new()
        .iter()
        .filter(|zone| zone.time_zone != icu_time::TimeZone::UNKNOWN)
        .filter_map(|zone| resolve(zone.canonical).map(|resolved| resolved.id))
        .filter(|id| !id.starts_with('+') && !id.starts_with('-'))
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

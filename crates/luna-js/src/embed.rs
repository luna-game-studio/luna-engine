//! What the embedder answers the engine: the current time, the local time zone and the
//! default locale. A runtime without an embedder's answers has no clock, runs in UTC, as
//! `luna.script`'s, and speaks `en-US`.

#![forbid(unsafe_code)]

use std::sync::Arc;

/// The questions a runtime asks its embedder. Each has the answer of a runtime that was
/// given none.
pub trait Host: Send {
    /// The current time in milliseconds since 1970-01-01 UTC, or `None` when the host
    /// gives no clock: then what reads it (`Date.now`, `new Date()`, `Date()`) throws a
    /// `TypeError`.
    fn now_ms(&mut self) -> Option<f64> {
        None
    }

    /// The local time zone.
    fn time_zone(&mut self) -> TimeZone {
        TimeZone::Fixed(0.0)
    }

    /// The default locale, a BCP 47 language tag: what Intl uses where a script names
    /// none. A tag the engine's locale data lacks falls back along its prefixes to one it
    /// has, else to `en`.
    fn default_locale(&mut self) -> String {
        "en-US".to_string()
    }
}

/// The local time zone: how far local time is ahead of UTC, in milliseconds.
#[derive(Clone)]
pub enum TimeZone {
    /// The same offset at every time.
    Fixed(f64),
    /// An offset that changes: the one in effect at a UTC time. A local time the zone skips
    /// or repeats is resolved as ECMA-262's UTC(t) says.
    Varying(Arc<dyn Fn(f64) -> f64 + Send + Sync>),
}

impl TimeZone {
    /// The offset in effect at the UTC time `t`.
    pub fn offset_at(&self, t: f64) -> f64 {
        match self {
            TimeZone::Fixed(offset) => *offset,
            TimeZone::Varying(offset) => offset(t),
        }
    }
}

/// The answers of a runtime that was given none.
pub(crate) struct NoHost;

impl Host for NoHost {}

//! What the embedder answers the engine: the current time, the local time zone with its
//! identifier, and the default locale. A runtime without an embedder's answers has no clock, runs in UTC, as
//! `luna.script`'s, and speaks `en-US`. The modules a script imports, which a runtime without
//! an embedder's answers has none of. Also what it keeps for the engine: the timers of
//! `Atomics.waitAsync`, and a shared buffer's bytes passed to a runtime on another thread.

#![forbid(unsafe_code)]

use std::sync::Arc;

pub use crate::builtins::atomics::{SharedBytes, Timer};

/// The text of a module the embedder gives the engine.
pub struct ModuleSource {
    /// The module's name: what the embedder resolved the specifier to. A second request
    /// that resolves to the same name, with the same `type` attribute, is the same module.
    pub name: String,
    /// Its text: JavaScript, or JSON when the import asked for `type: "json"`.
    pub text: String,
}

/// The questions a runtime asks its embedder. Each has the answer of a runtime that was
/// given none.
pub trait Host: Send {
    /// The module that `specifier`, imported by the module or script called `referrer`
    /// with `attributes` (the `type` attribute alone, when it has one), names: its
    /// resolved name and its text. What the error says is the message of the `TypeError`
    /// the import fails with. The default loads no module.
    fn load_module(
        &mut self,
        referrer: &str,
        specifier: &str,
        attributes: &[(String, String)],
    ) -> Result<ModuleSource, String> {
        let _ = (referrer, attributes);
        let shown: String = specifier.chars().take(64).collect();
        let cut = if shown.len() < specifier.len() {
            "..."
        } else {
            ""
        };
        Err(format!(
            "cannot load the module '{shown}{cut}': the host loads none"
        ))
    }

    /// The properties of the `import.meta` object of the module called `module`, each a
    /// string, asked once when the module first reads it. The default gives none.
    fn import_meta(&mut self, module: &str) -> Vec<(String, String)> {
        let _ = module;
        Vec::new()
    }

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

    /// The local time zone's identifier, what Intl formats in where a script names no zone:
    /// an IANA name or an offset such as `+05:30`. One the engine's time-zone data lacks is
    /// UTC. The default names a fixed `time_zone` by its offset, and a varying one as UTC: an
    /// embedder with a varying zone names it here.
    fn time_zone_id(&mut self) -> String {
        match self.time_zone() {
            TimeZone::Fixed(offset) if offset != 0.0 => {
                let minutes = (offset / 60_000.0).round() as i64;
                let sign = if minutes < 0 { '-' } else { '+' };
                format!("{sign}{:02}:{:02}", minutes.abs() / 60, minutes.abs() % 60)
            }
            _ => "UTC".to_string(),
        }
    }

    /// The default locale, a BCP 47 language tag: what Intl uses where a script names
    /// none. A tag the engine's locale data lacks falls back along its prefixes to one it
    /// has, else to `en`.
    fn default_locale(&mut self) -> String {
        "en-US".to_string()
    }

    /// Keeps `timer`, the end of an `Atomics.waitAsync` timeout of `after_ms` milliseconds,
    /// to fire it then with [`Timer::fire`] or [`Runtime::run_timer`](crate::Runtime::run_timer).
    /// The default drops it: a wait with a finite timeout then settles only when notified.
    fn timer(&mut self, after_ms: f64, timer: Timer) {
        let _ = (after_ms, timer);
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

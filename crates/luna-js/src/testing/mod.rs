//! What tests run scripts with: a host whose `print` collects what a script writes, the
//! test262 runner, the comparison with an oracle, and the pinned TypeScript compiler.

#![forbid(unsafe_code)]

mod agent;
pub mod oracle;
pub mod test262;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::atom::Atom;
use crate::embed::{self, TimeZone};
use crate::heap::Value;
use crate::limits::Limits;
use crate::object::{Call, Completion, Descriptor, Flags, JsObject, NativeFn};
use crate::realm::Realm;
use crate::runtime::{Exception, Runtime};
use crate::string::JsString;

pub use crate::ic::{Counts, IcStats, PropertyCounts, without_caches, without_fast_paths};

#[cfg(feature = "profile-pairs")]
thread_local! {
    /// The instruction run last, and how often each pair ran on this thread.
    static PAIRS: std::cell::RefCell<(Option<crate::bytecode::Op>, std::collections::HashMap<(crate::bytecode::Op, crate::bytecode::Op), u64>)> =
        Default::default();
}

/// Counts the pair the instruction `op` ends.
#[cfg(feature = "profile-pairs")]
pub(crate) fn note_pair(op: crate::bytecode::Op) {
    PAIRS.with_borrow_mut(|(last, counts)| {
        if let Some(last) = last.replace(op) {
            *counts.entry((last, op)).or_default() += 1;
        }
    });
}

/// The pairs of instructions run one after the other on this thread since the last call,
/// the most frequent first, by their names.
#[cfg(feature = "profile-pairs")]
pub fn pairs() -> Vec<((&'static str, &'static str), u64)> {
    PAIRS.with_borrow_mut(|(last, counts)| {
        *last = None;
        let mut pairs: Vec<_> = counts
            .drain()
            .map(|((a, b), n)| ((a.name(), b.name()), n))
            .collect();
        pairs.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
        pairs
    })
}

/// What the inline caches of `rt` did so far: the hits and misses of each kind of site.
pub fn ic_stats(rt: &Runtime) -> IcStats {
    rt.ic.stats.get()
}

/// Lets go of the bytes `rt` holds for its megamorphic table, as if it had never counted
/// them: what the accounted size then loses is what the table was counted as.
pub fn release_ic_table(rt: &mut Runtime) {
    rt.ic.room = None;
}

/// The pinned TypeScript compiler, which only tests run: `tsc/<version>/tsc` in the directory
/// `LUNA_JS_SOURCES` names or in `~/.cache/luna`, at the version `[tsc]` of `sources.toml`
/// pins. Fails, naming the script that fetches it, when it is not there.
pub fn tsc() -> Result<PathBuf, String> {
    let pins = test262::tables(include_str!("../../sources.toml"))?;
    let version = pins.get("tsc").and_then(|pin| pin.get("version"));
    let version = version.ok_or("sources.toml pins no version of tsc")?;
    let named = std::env::var_os("LUNA_JS_SOURCES").map(PathBuf::from);
    let tsc = test262::cache(named)?.join("tsc").join(version).join("tsc");
    match tsc.is_file() {
        true => Ok(tsc),
        false => Err(format!(
            "tsc {version} is not at {}: run {}",
            tsc.display(),
            test262::FETCH
        )),
    }
}

/// What `print` wrote: the host data of a test host's realm.
#[derive(Default)]
struct Printed(Mutex<String>);

/// The output `print` of `call`'s realm writes to.
fn output(call: &Call<'_>) -> Arc<Printed> {
    call.host::<Printed>()
        .expect("print's realm has its output")
}

/// `print(...values)`: a line of the values as strings, a space between them.
fn print(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let mut line = Vec::new();
    for value in args {
        line.push(text(&call.rt.to_string(value)?));
    }
    let printed = output(call);
    let mut printed = printed.0.lock().expect("no print panicked");
    printed.push_str(&line.join(" "));
    printed.push('\n');
    Ok(Value::UNDEFINED)
}

/// The text of `string`, with U+FFFD for a surrogate without its other half.
pub fn text(string: &JsString) -> String {
    String::from_utf16_lossy(&string.units().collect::<Vec<_>>())
}

/// What the tests' embedder answers: a clock that stands still at a time, or none, and a
/// time zone.
pub struct Embedder {
    pub now: Option<f64>,
    pub zone: TimeZone,
}

impl embed::Host for Embedder {
    fn now_ms(&mut self) -> Option<f64> {
        self.now
    }

    fn time_zone(&mut self) -> TimeZone {
        self.zone.clone()
    }
}

/// test262's embedder: the system clock, UTC, and the files of a checkout of test262 as
/// modules, each named by its path in the checkout.
#[derive(Default)]
pub(crate) struct SystemClock {
    /// The checkout's directory, when modules are loaded from it.
    pub(crate) root: Option<std::path::PathBuf>,
}

/// The path `specifier` names relative to the file `referrer`, both relative to a checkout,
/// with `.` and `..` resolved.
fn resolve(referrer: &str, specifier: &str) -> String {
    let mut parts: Vec<&str> = referrer.split('/').collect();
    parts.pop();
    for part in specifier.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

impl embed::Host for SystemClock {
    fn load_module(
        &mut self,
        referrer: &str,
        specifier: &str,
        _: &[(String, String)],
    ) -> Result<embed::ModuleSource, String> {
        let Some(root) = &self.root else {
            return Err(format!("cannot load the module '{specifier}'"));
        };
        let name = resolve(referrer, specifier);
        match std::fs::read_to_string(root.join(&name)) {
            Ok(text) => Ok(embed::ModuleSource { name, text }),
            Err(error) => Err(format!("cannot load the module '{name}': {error}")),
        }
    }

    fn now_ms(&mut self) -> Option<f64> {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        since.ok().map(|since| since.as_millis() as f64)
    }

    /// Fires the timer on a thread of its own after `after_ms`; never past a test's time.
    fn timer(&mut self, after_ms: f64, timer: embed::Timer) {
        let after = std::time::Duration::try_from_secs_f64(after_ms / 1000.0);
        if let Ok(after) = after
            && after <= test262::TIME_LIMIT
        {
            std::thread::spawn(move || {
                std::thread::sleep(after);
                timer.fire();
            });
        }
    }
}

/// A zone with summer time, the European Union's since 1996: an hour ahead of UTC, and two
/// from 01:00 UTC on the last Sunday of March to 01:00 UTC on the last Sunday of October.
pub fn summer_time() -> TimeZone {
    use crate::builtins::date::{MS_PER_DAY, fields, make_day};
    let hour = 3_600_000.0;
    // 01:00 UTC on the last Sunday of the month (from 0) of the year.
    let change = move |year: i64, month: i64| {
        let first_of_next = make_day(year as f64, (month + 1) as f64, 1.0);
        let last = first_of_next - 1.0;
        let weekday = (last as i64 + 4).rem_euclid(7);
        (last - weekday as f64) * MS_PER_DAY + hour
    };
    TimeZone::Varying(std::sync::Arc::new(move |t: f64| {
        let year = fields(t).year;
        let summer = change(year, 2) <= t && t < change(year, 9);
        if summer { 2.0 * hour } else { hour }
    }))
}

/// A runtime with one realm whose global object has `print`.
pub struct Host {
    /// The runtime.
    pub rt: Runtime,
    printed: Arc<Printed>,
}

impl Host {
    /// A new runtime and realm.
    pub fn new() -> Host {
        Host::with_limits(Limits::default())
    }

    /// A new runtime that runs within `limits`, and its realm.
    pub fn with_limits(limits: Limits) -> Host {
        Host::printing(print, limits)
    }

    /// A new runtime and realm whose `print` is `print`, which writes what it is given to
    /// its data.
    fn printing(print: NativeFn, limits: Limits) -> Host {
        let mut rt = Runtime::with_limits(limits);
        let realm = rt.new_realm();
        let printed = Host::print_to(&mut rt, &realm);
        let function = rt.native_function("print", 0, print, Value::UNDEFINED);
        let hidden = Flags::WRITABLE.with(Flags::CONFIGURABLE);
        let (global, name) = (rt.global(), rt.name("print"));
        let property = Descriptor::data(function.into(), hidden);
        rt.define_own_property(&global, &name, &property)
            .expect("the global object takes a property");
        // Making `print` is the host's work, not a script's to pay for.
        rt.forgive();
        Host { rt, printed }
    }

    /// Gives `realm` a new output for its `print`.
    fn print_to(rt: &mut Runtime, realm: &crate::heap::Ref<Realm>) -> Arc<Printed> {
        let printed = Arc::new(Printed::default());
        rt.heap.get_mut(realm).host_data = Some(printed.clone());
        printed
    }

    /// A runtime whose first realm is a copy of `template`'s, which has `print`.
    pub(crate) fn from_template(template: &Arc<embed::Template>) -> Host {
        let mut rt = Runtime::new();
        rt.set_template(template.clone());
        let realm = rt.context().realm();
        let printed = Host::print_to(&mut rt, &realm);
        Host { rt, printed }
    }

    /// Runs `text`, the source called `name`, as a script, then the jobs it queued, unless
    /// it ended at a limit.
    pub fn run(&mut self, name: &str, text: &str) -> Completion {
        let completion = self.rt.eval(name, text);
        if matches!(&completion, Err(thrown) if thrown.terminated.is_some()) {
            return completion;
        }
        let drained = self.rt.run_jobs();
        completion.and_then(|value| drained.map(|()| value))
    }

    /// Runs `text`, the module called `name`, with the modules it imports, then the jobs:
    /// fails with what its evaluation was rejected with, or when it never settled.
    pub fn run_module(&mut self, name: &str, text: &str) -> Completion {
        let promise = self.rt.run_module(name, text)?;
        self.rt.run_jobs()?;
        match self.rt.promise_state(&promise) {
            Some((crate::PromiseState::Rejected, reason)) => Err(Exception::new(reason)),
            Some((crate::PromiseState::Pending, _)) => {
                Err(self.rt.type_error("the module's evaluation did not settle"))
            }
            _ => Ok(Value::UNDEFINED),
        }
    }

    /// Everything `print` wrote so far, and nothing of it the next time.
    pub fn take_output(&mut self) -> String {
        std::mem::take(&mut self.printed.0.lock().expect("no print panicked"))
    }

    /// What an exception reads as: `Name: message` for an error object, else the thrown
    /// value as a string.
    pub fn describe(&mut self, exception: &Exception) -> String {
        let value = &exception.value;
        let field = |rt: &mut Runtime, key: Atom| {
            let object = value.to_ref::<JsObject>()?;
            let field = rt.get(&object, key, value).ok()?;
            JsString::from_value(&field).map(|string| text(&string))
        };
        let (name, message) = (
            field(&mut self.rt, Atom::NAME),
            field(&mut self.rt, Atom::MESSAGE),
        );
        match (name, message) {
            (Some(name), Some(message)) if message.is_empty() => name,
            (Some(name), Some(message)) => format!("{name}: {message}"),
            _ => match self.rt.to_string(value) {
                Ok(string) => text(&string),
                Err(_) => "a value that does not convert to a string".to_string(),
            },
        }
    }
}

impl Default for Host {
    fn default() -> Host {
        Host::new()
    }
}

/// The languages of the locales Intl's data `data` holds of its own, sorted, or `None` for
/// the compiled data of every locale.
#[cfg(feature = "intl")]
pub fn intl_languages(data: &crate::intl::Data) -> Option<Vec<String>> {
    data.languages()
}

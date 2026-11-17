//! The embedding API: what an embedder such as `luna.script` runs scripts with.
//!
//! A [`Runtime`] is one heap with its limits, and the realms in it; a [`Context`] is a realm
//! of a runtime, borrowed from it, with the embedder's data that its native functions read
//! ([`Context::function`], [`Call::host`](crate::object::Call::host)), buffers over memory
//! the host owns ([`Context::external_buffer`]), and what ends a call as a value
//! ([`Error`]): an exception with its name, message, stack and position, or a termination
//! with its cause. A runtime moves to another thread as a [`Sendable`]. A [`Template`] keeps
//! a context with a prelude evaluated, which later contexts start as copies of.
//!
//! What the embedder answers the engine ([`Host`]): the current time, the local time zone
//! with its identifier, and the default locale. A runtime without an embedder's answers has
//! no clock, runs in UTC, as `luna.script`'s, and speaks `en-US`. The modules a script
//! imports, which a runtime without an embedder's answers has none of; the rejections no
//! handler took. Also what it keeps for the engine: the timers of `Atomics.waitAsync`, and a
//! shared buffer's bytes passed to a runtime on another thread.
//!
//! A host that loads modules from a map of their texts:
//!
//! ```
//! use std::collections::HashMap;
//! use luna_js::Runtime;
//! use luna_js::embed::{Host, ModuleSource};
//!
//! struct Modules(HashMap<String, String>);
//!
//! impl Host for Modules {
//!     fn load_module(
//!         &mut self,
//!         _referrer: &str,
//!         specifier: &str,
//!         _attributes: &[(String, String)],
//!     ) -> Result<ModuleSource, String> {
//!         let text = self.0.get(specifier).ok_or_else(|| format!("no module '{specifier}'"))?;
//!         Ok(ModuleSource { name: specifier.to_string(), text: text.clone() })
//!     }
//! }
//!
//! let modules = [("lib".to_string(), "export const answer = 42;".to_string())];
//! let mut rt = Runtime::new();
//! rt.set_host(Box::new(Modules(modules.into_iter().collect())));
//! let mut cx = rt.context();
//! let main = "import { answer } from 'lib'; globalThis.seen = answer;";
//! cx.run_module("main", main).unwrap();
//! let seen = cx.eval("read.js", "seen").unwrap();
//! assert_eq!(cx.text(&seen), "42");
//! ```

#![forbid(unsafe_code)]

mod template;

use std::ops::{Deref, DerefMut};
use std::sync::Arc;

pub use crate::builtins::atomics::{SharedBytes, Timer};
pub use crate::heap::Sendable;
pub use crate::realm::HostData;
pub use template::Template;

use crate::atom::Atom;
use crate::heap::{External, Ref, Value};
use crate::limits::Terminated;
use crate::object::{Completion, Descriptor, Flags, JsObject, NativeFn};
use crate::realm::Realm;
use crate::runtime::{Exception, Position, Runtime};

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

    /// How many bytes of the native stack are left to the thread the runtime runs on, below
    /// the caller, or `None` when the host does not know. A compile that would take more
    /// (by how deep its source nests) throws the `RangeError` of a stack overflow instead of
    /// overflowing the thread's stack. The default does not know.
    fn stack_left(&mut self) -> Option<usize> {
        None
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

    /// Told, when a drain of the jobs ends, of each promise rejected with no handler that
    /// none was added to since, once: `rt` is the runtime it was rejected in, `reason` what
    /// it was rejected with. The default does nothing.
    fn unhandled_rejection(&mut self, rt: &mut Runtime, promise: &Value, reason: &Value) {
        let _ = (rt, promise, reason);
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

/// What ended a call besides its value.
#[derive(Debug)]
pub enum Error {
    /// A value was thrown and nothing caught it.
    Thrown(Thrown),
    /// The call ran out of fuel or memory, or was stopped: nothing could catch it.
    Terminated(Terminated),
}

/// A value thrown and not caught, with what an error says of itself.
#[derive(Debug)]
pub struct Thrown {
    /// What was thrown.
    pub value: Value,
    /// Its `name` when it is an object that has one, else empty.
    pub name: String,
    /// Its `message` when it is an object, else the value as a string.
    pub message: String,
    /// Its `stack` when it is an object that has one, else empty: one line a frame,
    /// `    at name (file:line:column)`, the innermost first.
    pub stack: String,
    /// Where it was thrown, when a script threw it.
    pub position: Option<Position>,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Thrown(thrown) if thrown.name.is_empty() => {
                write!(f, "uncaught {}", thrown.message)
            }
            Error::Thrown(thrown) => write!(f, "{}: {}", thrown.name, thrown.message),
            Error::Terminated(why) => write!(f, "terminated: {why:?}"),
        }
    }
}

impl Runtime {
    /// A context: a new realm of this runtime, entered. On a runtime without a realm whose
    /// template is set, a copy of the template's context, with its prelude's globals and
    /// modules and without the embedder's data; else a realm with only its intrinsics.
    pub fn context(&mut self) -> Context<'_> {
        let realm = match self.template.take() {
            Some(template) if self.realm.is_none() => template.copy_into(self),
            _ => self.new_realm(),
        };
        self.enter(&realm);
        Context { rt: self, realm }
    }

    /// The context of `realm`, a realm of this runtime, entered.
    pub fn context_of(&mut self, realm: &Ref<Realm>) -> Context<'_> {
        self.enter(realm);
        let realm = realm.clone();
        Context { rt: self, realm }
    }

    /// Makes this runtime's first context, which [`Runtime::context`] makes, a copy of
    /// `template`'s.
    pub fn set_template(&mut self, template: Arc<Template>) {
        assert!(
            self.realm.is_none(),
            "a template is set on a runtime before its first context"
        );
        self.template = Some(template);
    }

    /// Holds `value` with the runtime, after those held before: what a template's prelude
    /// holds, each of its copies has the copy of, in [`Runtime::held`].
    pub fn hold(&mut self, value: Value) {
        self.held.push(value);
    }

    /// The values [`Runtime::hold`] holds, in order.
    pub fn held(&self) -> &[Value] {
        &self.held
    }

    /// What ended a call with `exception`, read from it: for an error object its `name`,
    /// `message` and `stack`, each read as a string, or empty when reading it fails.
    pub fn uncaught(&mut self, exception: Exception) -> Error {
        if let Some(why) = exception.terminated {
            return Error::Terminated(why);
        }
        let value = exception.value;
        let position = exception.at.map(|at| *at);
        // A getter or `toString` that throws leaves its field empty; one that runs out of fuel
        // or memory, or is stopped, ends the reading: the call ends terminated.
        let mut ended = None;
        let mut read = |read: Completion| match read {
            Ok(field) => Some(field),
            Err(e) => {
                ended = ended.or(e.terminated);
                None
            }
        };
        let mut field = |rt: &mut Runtime, object: &crate::object::Object, key: Atom| {
            let got = rt.get(object, key, &value);
            let field = read(got)?;
            if field.is_undefined() {
                return None;
            }
            let text = rt.to_string(&field).map(Value::from);
            let text = read(text)?;
            crate::string::JsString::from_value(&text).map(|s| crate::testing::text(&s))
        };
        let (name, message, stack) = match value.to_ref::<JsObject>() {
            Some(object) => (
                field(self, &object, Atom::NAME).unwrap_or_default(),
                field(self, &object, Atom::MESSAGE).unwrap_or_default(),
                field(self, &object, Atom::STACK).unwrap_or_default(),
            ),
            None => {
                let text = self.to_string(&value).map(Value::from);
                let text = read(text).and_then(|t| crate::string::JsString::from_value(&t));
                let text = text.map(|s| crate::testing::text(&s));
                let text = text.unwrap_or_else(|| "a value that is not a string".into());
                (String::new(), text, String::new())
            }
        };
        // Reading them may have stopped on a limit: that is over with the call, which ends
        // with it.
        let read = ended.map_or(Ok(Value::UNDEFINED), |why| Err(Exception::terminated(why)));
        if let Err(Exception {
            terminated: Some(why),
            ..
        }) = self.settle(read)
        {
            return Error::Terminated(why);
        }
        Error::Thrown(Thrown {
            value,
            name,
            message,
            stack,
            position,
        })
    }
}

/// A realm of a runtime, entered, with the runtime borrowed: what scripts run in. It reads as
/// its runtime ([`Deref`]) for everything else.
pub struct Context<'rt> {
    rt: &'rt mut Runtime,
    realm: Ref<Realm>,
}

impl Deref for Context<'_> {
    type Target = Runtime;

    fn deref(&self) -> &Runtime {
        self.rt
    }
}

impl DerefMut for Context<'_> {
    fn deref_mut(&mut self) -> &mut Runtime {
        self.rt
    }
}

impl Context<'_> {
    /// The context's realm.
    pub fn realm(&self) -> Ref<Realm> {
        self.realm.clone()
    }

    /// Gives the context `data`, which its native functions read with
    /// [`Call::host`](crate::object::Call::host), in place of what it had.
    pub fn set_host_data(&mut self, data: HostData) {
        self.rt.heap.get_mut(&self.realm).host_data = Some(data);
    }

    /// A function of the context called `name`, whose `length` is `length`, that runs `f`.
    /// What it reads of the embedder is the context's host data, so a template's copy runs
    /// it over its own.
    pub fn function(&mut self, name: &str, length: u32, f: NativeFn) -> Value {
        self.rt
            .native_function(name, length, f, Value::UNDEFINED)
            .into()
    }

    /// Makes `value` the global `name`: writable and configurable, not enumerable.
    pub fn set_global(&mut self, name: &str, value: Value) {
        let (global, key) = (self.rt.global(), self.rt.name(name));
        let hidden = Flags::WRITABLE.with(Flags::CONFIGURABLE);
        let property = Descriptor::data(value, hidden);
        self.rt
            .define_own_property(&global, &key, &property)
            .expect("the global object takes a property");
    }

    /// An `ArrayBuffer` over memory the host owns, read and written in place, until
    /// [`Runtime::detach`] ends it.
    pub fn external_buffer(&mut self, external: External) -> Value {
        self.rt.external_buffer(external).into()
    }

    /// Runs `text`, the script called `name`; gives its completion value.
    pub fn eval(&mut self, name: &str, text: &str) -> Result<Value, Error> {
        let completion = self.rt.eval(name, text);
        completion.map_err(|e| self.rt.uncaught(e))
    }

    /// Runs `text`, the module called `name`, with the modules it imports, then the jobs
    /// until its evaluation settles; gives its namespace object.
    pub fn run_module(&mut self, name: &str, text: &str) -> Result<Value, Error> {
        let promise = self.rt.run_module(name, text);
        let promise = promise.map_err(|e| self.rt.uncaught(e))?;
        self.run_jobs()?;
        match self.rt.promise_state(&promise) {
            Some((crate::PromiseState::Rejected, reason)) => {
                Err(self.rt.uncaught(Exception::new(reason)))
            }
            Some((crate::PromiseState::Pending, _)) => {
                let e = self.rt.type_error("the module's evaluation did not settle");
                Err(self.rt.uncaught(e))
            }
            _ => Ok(self.rt.namespace_of(name).expect("a module that ran")),
        }
    }

    /// Calls `function` with `this` as its receiver.
    pub fn call(&mut self, function: &Value, this: &Value, args: &[Value]) -> Result<Value, Error> {
        let completion = self.rt.call(function, this, args);
        let completion = self.rt.settle(completion);
        completion.map_err(|e| self.rt.uncaught(e))
    }

    /// Runs the queued jobs: [`Runtime::run_jobs`].
    pub fn run_jobs(&mut self) -> Result<(), Error> {
        let drained = self.rt.run_jobs();
        drained.map_err(|e| self.rt.uncaught(e))
    }

    /// `value` as a string, or empty when converting it throws.
    pub fn text(&mut self, value: &Value) -> String {
        let text = self.rt.to_string(value);
        let text = self.rt.settle(text.map(Value::from));
        text.ok()
            .and_then(|v| crate::string::JsString::from_value(&v))
            .map(|s| crate::testing::text(&s))
            .unwrap_or_default()
    }

    /// The property `key` of `object`: a `TypeError` when `object` is no object.
    pub fn property(&mut self, object: &Value, key: &str) -> Result<Value, Error> {
        let key = self.rt.name(key);
        let read = self.rt.get_v(object, key.atom());
        let read = self.rt.settle(read);
        read.map_err(|e| self.rt.uncaught(e))
    }
}

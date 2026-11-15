//! What tests run scripts with: a host whose `print` collects what a script writes, the
//! test262 runner, and the comparison with an oracle.

#![forbid(unsafe_code)]

pub mod oracle;
pub mod test262;

use std::cell::RefCell;

use crate::atom::Atom;
use crate::heap::{Accounted, Kind, Nothing, Ref, Trace, Tracer, Value};
use crate::limits::Limits;
use crate::object::{Call, Completion, Descriptor, Flags, JsObject, NativeFn};
use crate::runtime::{Exception, Runtime};
use crate::string::JsString;

/// What `print` wrote.
struct Printed(RefCell<String>);

impl Accounted for Printed {
    const SIZE: u64 = 64;
}

impl Trace for Printed {
    type Holds = Nothing;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, _: &mut Tracer<'_>) {}
}

/// `print(...values)`: a line of the values as strings, a space between them.
fn print(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let mut line = Vec::new();
    for value in args {
        line.push(text(&call.rt.to_string(value)?));
    }
    let printed: Ref<Printed> = call.data.to_ref().expect("print's data is its output");
    let mut printed = printed.0.borrow_mut();
    printed.push_str(&line.join(" "));
    printed.push('\n');
    Ok(Value::UNDEFINED)
}

/// The text of `string`, with U+FFFD for a surrogate without its other half.
pub fn text(string: &JsString) -> String {
    String::from_utf16_lossy(&string.units().collect::<Vec<_>>())
}

/// A runtime with one realm whose global object has `print`.
pub struct Host {
    /// The runtime.
    pub rt: Runtime,
    printed: Ref<Printed>,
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
        rt.new_realm();
        let printed = rt.heap.alloc(Printed(RefCell::default()));
        let function = rt.native_function("print", 0, print, printed.clone().into());
        let hidden = Flags::WRITABLE.with(Flags::CONFIGURABLE);
        let (global, name) = (rt.global(), rt.name("print"));
        let property = Descriptor::data(function.into(), hidden);
        rt.define_own_property(&global, &name, &property)
            .expect("the global object takes a property");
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

    /// Everything `print` wrote so far, and nothing of it the next time.
    pub fn take_output(&mut self) -> String {
        std::mem::take(&mut self.printed.0.borrow_mut())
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

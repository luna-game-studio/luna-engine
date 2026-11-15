//! `Error`, the native errors and `AggregateError`.

use super::{HIDDEN, arg};
use crate::atom::{Atom, Name};
use crate::heap::Value;
use crate::object::{Call, Class, Completion, JsObject, Object};
use crate::realm::Intrinsic;
use crate::runtime::Runtime;

/// The constructor and the prototype of each kind of error, with its name; `Error` first.
const KINDS: [(Intrinsic, Intrinsic, &str); 8] = [
    (Intrinsic::Error, Intrinsic::ErrorPrototype, "Error"),
    (
        Intrinsic::EvalError,
        Intrinsic::EvalErrorPrototype,
        "EvalError",
    ),
    (
        Intrinsic::RangeError,
        Intrinsic::RangeErrorPrototype,
        "RangeError",
    ),
    (
        Intrinsic::ReferenceError,
        Intrinsic::ReferenceErrorPrototype,
        "ReferenceError",
    ),
    (
        Intrinsic::SyntaxError,
        Intrinsic::SyntaxErrorPrototype,
        "SyntaxError",
    ),
    (
        Intrinsic::TypeError,
        Intrinsic::TypeErrorPrototype,
        "TypeError",
    ),
    (
        Intrinsic::UriError,
        Intrinsic::UriErrorPrototype,
        "URIError",
    ),
    (
        Intrinsic::AggregateError,
        Intrinsic::AggregateErrorPrototype,
        "AggregateError",
    ),
];
/// Which of [`KINDS`] `AggregateError` is.
const AGGREGATE: usize = 7;

pub(super) fn install(rt: &mut Runtime) {
    // `%AggregateError.prototype%` is made here; the others the realm starts with.
    let error_prototype = rt.intrinsic(Intrinsic::ErrorPrototype);
    let prototype = rt.object_with_proto(&error_prototype);
    rt.set_intrinsic(Intrinsic::AggregateErrorPrototype, prototype.into());

    let mut error = None;
    for (index, (constructor, prototype, name)) in KINDS.into_iter().enumerate() {
        let prototype = rt.intrinsic_object(prototype);
        let (length, kind) = (
            if index == AGGREGATE { 2 } else { 1 },
            Value::int32(index as i32),
        );
        let function = rt.native_constructor(name, length, construct, construct, kind);
        match &error {
            // The native errors inherit from `Error`, as their prototypes do from its.
            Some(error) => {
                rt.set_prototype_of(&function, error)
                    .expect("an ordinary object's prototype is set without running code");
            }
            None => {
                error = Some(function.clone().into());
                rt.method(&prototype, "toString", 0, to_string);
            }
        }
        let (name, message) = (rt.string(name), rt.string(""));
        rt.define(&prototype, &Name::fixed(Atom::NAME), name.into(), HIDDEN);
        let key = Name::fixed(Atom::MESSAGE);
        rt.define(&prototype, &key, message.into(), HIDDEN);
        rt.link(&function, &prototype);
        rt.set_intrinsic(constructor, function.into());
    }
}

impl Runtime {
    /// Gives a new error its `stack`: the call stack where it was made.
    pub(crate) fn capture_stack(&mut self, error: &Object) {
        if let Some(stack) = self.stack_trace() {
            self.define(error, &Name::fixed(Atom::STACK), stack.into(), HIDDEN);
        }
    }
}

/// `Error(message, options)` and its kin, called or constructed; `AggregateError` takes
/// its errors first.
fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let kind = call
        .data
        .as_int32()
        .expect("which error the function makes") as usize;
    let (constructor, prototype, _) = KINDS[kind];
    let new_target = match call.new_target.is_undefined() {
        true => rt.heap.get(&call.realm).intrinsic(constructor),
        false => call.new_target.clone(),
    };
    let proto = rt.prototype_from_constructor(&new_target, prototype)?;
    let error = rt.alloc_object(&proto, Vec::new(), Vec::new(), Class::Error);
    let first = usize::from(kind == AGGREGATE);
    let (message, options) = (arg(args, first), arg(args, first + 1));
    if !message.is_undefined() {
        let message = rt.to_string(&message)?;
        rt.define(&error, &Name::fixed(Atom::MESSAGE), message.into(), HIDDEN);
    }
    // InstallErrorCause.
    if let Some(options) = options.to_ref::<JsObject>()
        && rt.has_property(&options, Atom::CAUSE)?
    {
        let cause = rt.get(&options, Atom::CAUSE, &options.clone().into())?;
        rt.define(&error, &Name::fixed(Atom::CAUSE), cause, HIDDEN);
    }
    if kind == AGGREGATE {
        // shortcut: the errors are read as an array-like's elements; the iteration protocol
        // replaces this when `for…of` exists.
        let (errors, _room) = rt.list_from_array_like(&arg(args, 0), usize::MAX)?;
        let errors = rt.new_array(errors);
        rt.define(&error, &Name::fixed(Atom::ERRORS), errors.into(), HIDDEN);
    }
    rt.capture_stack(&error);
    // Its frames are charged now.
    rt.charge(0)?;
    Ok(error.into())
}

fn to_string(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let Some(object) = this.to_ref::<JsObject>() else {
        return Err(rt.type_error("Error.prototype.toString needs an object as its this"));
    };
    let field = |rt: &mut Runtime, key: Atom, default: &str| {
        let value = rt.get(&object, key, &this)?;
        match value.is_undefined() {
            true => Ok(rt.string(default)),
            false => rt.to_string(&value),
        }
    };
    let (name, message) = (
        field(rt, Atom::NAME, "Error")?,
        field(rt, Atom::MESSAGE, "")?,
    );
    if name.is_empty() || message.is_empty() {
        return Ok(rt.concat(&name, &message)?.into());
    }
    let separator = rt.string(": ");
    let start = rt.concat(&name, &separator)?;
    Ok(rt.concat(&start, &message)?.into())
}

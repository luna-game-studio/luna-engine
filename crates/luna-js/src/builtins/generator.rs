//! `%GeneratorFunction.prototype%` and `%GeneratorPrototype%`, with `next`, `return` and
//! `throw`. The `GeneratorFunction` constructor makes functions from text, which waits for
//! `eval`.

use super::iterator::to_string_tag;
use crate::atom::{Atom, Name};
use crate::heap::Value;
use crate::interp::generator::{Brand, GeneratorState, Resume, Resumed};
use crate::object::{Call, Completion, Flags};
use crate::realm::Intrinsic;

pub(super) fn install(rt: &mut crate::runtime::Runtime) {
    let function_prototype = rt.intrinsic(Intrinsic::FunctionPrototype);
    let generator_function = rt.object_with_proto(&function_prototype);
    rt.set_intrinsic(
        Intrinsic::GeneratorFunctionPrototype,
        generator_function.clone().into(),
    );
    let iterator_prototype = rt.intrinsic(Intrinsic::IteratorPrototype);
    let generator = rt.object_with_proto(&iterator_prototype);
    rt.set_intrinsic(Intrinsic::GeneratorPrototype, generator.clone().into());

    let key = Name::fixed(Atom::PROTOTYPE);
    rt.define(
        &generator_function,
        &key,
        generator.clone().into(),
        Flags::CONFIGURABLE,
    );
    to_string_tag(rt, &generator_function, "GeneratorFunction");
    rt.methods(
        &generator,
        &[
            ("next", 1, generator_next),
            ("return", 1, generator_return),
            ("throw", 1, generator_throw),
        ],
    );
    let key = Name::fixed(Atom::CONSTRUCTOR);
    let value = generator_function.into();
    rt.define(&generator, &key, value, Flags::CONFIGURABLE);
    to_string_tag(rt, &generator, "Generator");
}

fn generator_next(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    resume(call, this, Resume::Next, args)
}

fn generator_return(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    resume(call, this, Resume::Return, args)
}

fn generator_throw(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    resume(call, this, Resume::Throw, args)
}

/// ECMA-262's GeneratorResume and GeneratorResumeAbrupt: `this` validated, then resumed
/// with the first argument, or settled at once when it never started or has completed.
fn resume(call: &mut Call<'_>, this: Value, how: Resume, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let sent = args.first().cloned().unwrap_or(Value::UNDEFINED);
    let state = match rt.generator_state(&this, Brand::Generator) {
        Some(GeneratorState::Executing) => {
            return Err(rt.type_error("the generator is running already"));
        }
        Some(state) => state,
        None => return Err(rt.type_error("the value is not a generator object")),
    };
    let settled = match state {
        GeneratorState::SuspendedStart if how != Resume::Next => {
            rt.complete_generator(&this);
            true
        }
        GeneratorState::Completed => true,
        _ => false,
    };
    if settled {
        return match how {
            Resume::Next => Ok(rt.iterator_result(Value::UNDEFINED, true)),
            Resume::Return => Ok(rt.iterator_result(sent, true)),
            Resume::Throw => Err(crate::runtime::Exception::new(sent)),
        };
    }
    match rt.resume(&this, how, sent)? {
        Resumed::Yielded(result) => Ok(result),
        Resumed::Returned(value) => Ok(rt.iterator_result(value, true)),
    }
}

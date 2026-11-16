//! `%GeneratorFunction.prototype%` and `%GeneratorPrototype%`, with `next`, `return` and
//! `throw`. The `GeneratorFunction` constructor makes functions from text, which waits for
//! `eval`.

use super::iterator::to_string_tag;
use crate::atom::{Atom, Name};
use crate::heap::Value;
use crate::interp::generator::{Brand, GeneratorState, Resume, Resumed};
use crate::object::{Call, Callee, Completion, Flags, NativeFn};
use crate::realm::Intrinsic;
use crate::runtime::Runtime;

pub(super) fn install(rt: &mut crate::runtime::Runtime) {
    let function_prototype = rt.intrinsic(Intrinsic::FunctionPrototype);
    let generator_function = rt.object_with_proto(&function_prototype);
    rt.set_intrinsic(
        Intrinsic::GeneratorFunctionPrototype,
        generator_function.clone().into(),
    );
    super::function::from_text(
        rt,
        "GeneratorFunction",
        &generator_function,
        Intrinsic::GeneratorFunction,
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

fn resume(call: &mut Call<'_>, this: Value, how: Resume, args: &[Value]) -> Completion {
    let sent = args.first().cloned().unwrap_or(Value::UNDEFINED);
    call.rt.generator_resume(this, how, sent)
}

impl Runtime {
    /// What calling `method` of `iterator` with `sent` gives, when `method` is
    /// `%GeneratorPrototype%`'s `next`, `return` or `throw` and `iterator` a generator: the
    /// generator resumed without the call, so `yield*` takes one re-entry a level.
    pub(crate) fn delegated(
        &mut self,
        method: &Value,
        iterator: &Value,
        sent: Value,
    ) -> Option<Completion> {
        let (Callee::Native(call, _), _) = self.callee(method)? else {
            return None;
        };
        let how = [
            (generator_next as NativeFn, Resume::Next),
            (generator_return, Resume::Return),
            (generator_throw, Resume::Throw),
        ];
        let (_, how) = how
            .into_iter()
            .find(|(native, _)| std::ptr::fn_addr_eq(*native, call))?;
        self.generator_state(iterator, Brand::Generator)?;
        Some(self.generator_resume(iterator.clone(), how, sent))
    }

    /// ECMA-262's GeneratorResume and GeneratorResumeAbrupt: `this` validated, then resumed
    /// with `sent`, or settled at once when it never started or has completed.
    pub(crate) fn generator_resume(&mut self, this: Value, how: Resume, sent: Value) -> Completion {
        let rt = self;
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
}

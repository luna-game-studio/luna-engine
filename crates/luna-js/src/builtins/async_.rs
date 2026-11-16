//! What async functions and async iteration build on: `%AsyncFunction.prototype%`,
//! `%AsyncGeneratorFunction.prototype%`, `%AsyncIteratorPrototype%`,
//! `%AsyncGeneratorPrototype%` with `next`, `return` and `throw`, and
//! `%AsyncFromSyncIteratorPrototype%`, which makes a sync iterator async. The constructors
//! of the functions make them from text, which waits for `eval`.

use super::arg;
use super::iterator::{symbol_function, to_string_tag};
use crate::atom::{Atom, Name};
use crate::builtins::promise::{Capability, Handler};
use crate::heap::Value;
use crate::interp::generator::{Brand, GeneratorState, Resume};
use crate::object::{Call, Class, Completion, Flags, JsObject};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};

pub(super) fn install(rt: &mut Runtime) {
    let function_prototype = rt.intrinsic(Intrinsic::FunctionPrototype);
    let async_function = rt.object_with_proto(&function_prototype);
    rt.set_intrinsic(
        Intrinsic::AsyncFunctionPrototype,
        async_function.clone().into(),
    );
    super::function::from_text(
        rt,
        "AsyncFunction",
        &async_function,
        Intrinsic::AsyncFunction,
    );
    to_string_tag(rt, &async_function, "AsyncFunction");

    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    let async_iterator = rt.object_with_proto(&object_prototype);
    rt.set_intrinsic(
        Intrinsic::AsyncIteratorPrototype,
        async_iterator.clone().into(),
    );
    symbol_function(
        rt,
        &async_iterator,
        Atom::SYMBOL_ASYNC_ITERATOR,
        "[Symbol.asyncIterator]",
        0,
        return_this,
    );

    let async_generator_function = rt.object_with_proto(&function_prototype);
    rt.set_intrinsic(
        Intrinsic::AsyncGeneratorFunctionPrototype,
        async_generator_function.clone().into(),
    );
    super::function::from_text(
        rt,
        "AsyncGeneratorFunction",
        &async_generator_function,
        Intrinsic::AsyncGeneratorFunction,
    );
    let async_generator = rt.object_with_proto(&async_iterator.clone().into());
    rt.set_intrinsic(
        Intrinsic::AsyncGeneratorPrototype,
        async_generator.clone().into(),
    );
    let key = Name::fixed(Atom::PROTOTYPE);
    let value = async_generator.clone().into();
    rt.define(&async_generator_function, &key, value, Flags::CONFIGURABLE);
    to_string_tag(rt, &async_generator_function, "AsyncGeneratorFunction");
    rt.methods(
        &async_generator,
        &[
            ("next", 1, async_generator_next),
            ("return", 1, async_generator_return),
            ("throw", 1, async_generator_throw),
        ],
    );
    let key = Name::fixed(Atom::CONSTRUCTOR);
    let value = async_generator_function.into();
    rt.define(&async_generator, &key, value, Flags::CONFIGURABLE);
    to_string_tag(rt, &async_generator, "AsyncGenerator");

    let from_sync = rt.object_with_proto(&async_iterator.into());
    rt.set_intrinsic(
        Intrinsic::AsyncFromSyncIteratorPrototype,
        from_sync.clone().into(),
    );
    rt.methods(
        &from_sync,
        &[
            ("next", 1, from_sync_next),
            ("return", 1, from_sync_return),
            ("throw", 1, from_sync_throw),
        ],
    );
}

fn return_this(_: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    Ok(this)
}

fn async_generator_next(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    request(call.rt, this, Resume::Next, arg(args, 0))
}

fn async_generator_return(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    request(call.rt, this, Resume::Return, arg(args, 0))
}

fn async_generator_throw(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    request(call.rt, this, Resume::Throw, arg(args, 0))
}

/// `%AsyncGeneratorPrototype%`'s `next`, `return` and `throw`: a promise of what the
/// generator does for the request, queued behind those before it.
fn request(rt: &mut Runtime, generator: Value, how: Resume, value: Value) -> Completion {
    let capability = rt.internal_capability();
    let promise = capability.promise.clone();
    let Some(mut state) = rt.generator_state(&generator, Brand::AsyncGenerator) else {
        let error = rt.type_error("the value is not an async generator object");
        rt.reject_promise(&promise, error.value);
        return Ok(promise);
    };
    match how {
        Resume::Next if state == GeneratorState::Completed => {
            let result = rt.iterator_result(Value::UNDEFINED, true);
            rt.capability_resolve(&capability, result)?;
            return Ok(promise);
        }
        Resume::Throw => {
            if state == GeneratorState::SuspendedStart {
                rt.set_generator_state(&generator, GeneratorState::Completed);
                state = GeneratorState::Completed;
            }
            if state == GeneratorState::Completed {
                rt.reject_promise(&promise, value);
                return Ok(promise);
            }
        }
        _ => {}
    }
    rt.enqueue_request(&generator, how, value.clone(), capability);
    match (how, state) {
        (Resume::Return, GeneratorState::SuspendedStart | GeneratorState::Completed) => {
            rt.set_generator_state(&generator, GeneratorState::Draining);
            rt.await_return(&generator)?;
        }
        (Resume::Next, GeneratorState::SuspendedStart) | (_, GeneratorState::SuspendedYield) => {
            match rt.resume(&generator, how, value) {
                Err(exception) if exception.terminated.is_none() => {
                    // Not resumed (the stack or the re-entries are at their limit): the
                    // request, the only one, leaves the queue rejected.
                    rt.complete_step(&generator, Err(exception.value), false)?;
                }
                resumed => drop(resumed?),
            }
        }
        _ => {}
    }
    Ok(promise)
}

impl Runtime {
    /// ECMA-262's GetIterator for an async iterator: from `[Symbol.asyncIterator]`, or
    /// `[Symbol.iterator]` made async (CreateAsyncFromSyncIterator).
    pub(crate) fn get_async_iterator(
        &mut self,
        value: &Value,
    ) -> Result<(Value, Value), Exception> {
        if let Some(method) = self.get_method(value, Atom::SYMBOL_ASYNC_ITERATOR)? {
            return self.iterator_from_method(value, &method);
        }
        let (iterator, next) = self.get_iterator(value)?;
        let proto = self.intrinsic(Intrinsic::AsyncFromSyncIteratorPrototype);
        let class = Class::Record(Box::new(vec![iterator, next]));
        let wrapper: Value = self
            .alloc_object(&proto, Vec::new(), Vec::new(), class)
            .into();
        let name = self.word("next");
        let next = self.get_v(&wrapper, name.atom())?;
        Ok((wrapper, next))
    }
}

/// The sync iterator and its `next` an async-from-sync iterator holds.
fn sync_record(rt: &Runtime, this: &Value) -> (Value, Value) {
    (rt.record_get(this, 0), rt.record_get(this, 1))
}

/// Settles the capability's promise with what `step` gives, or rejects it with what it
/// throws: ECMA-262's IfAbruptRejectPromise around the steps of a method.
fn rejecting(
    rt: &mut Runtime,
    capability: &Capability,
    step: impl FnOnce(&mut Runtime) -> Result<(), Exception>,
) -> Completion {
    match step(rt) {
        Ok(()) => Ok(capability.promise.clone()),
        Err(exception) if exception.terminated.is_none() => {
            rt.reject_promise(&capability.promise, exception.value);
            Ok(capability.promise.clone())
        }
        Err(exception) => Err(exception),
    }
}

/// `%AsyncFromSyncIteratorPrototype%.next(value)`.
fn from_sync_next(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let capability = rt.internal_capability();
    let (iterator, next) = sync_record(rt, &this);
    let sent = args.first().cloned();
    rejecting(rt, &capability.clone(), |rt| {
        let result = rt.iterator_next(&iterator, &next, sent)?;
        continuation(rt, &result, &capability, &iterator, true)
    })
}

/// `%AsyncFromSyncIteratorPrototype%.return(value)`.
fn from_sync_return(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let capability = rt.internal_capability();
    let (iterator, _) = sync_record(rt, &this);
    rejecting(rt, &capability.clone(), |rt| {
        let name = rt.word("return");
        let Some(method) = rt.get_method(&iterator, name.atom())? else {
            let result = rt.iterator_result(arg(args, 0), true);
            return rt.capability_resolve(&capability, result);
        };
        let result = rt.call(&method, &iterator, args.get(..1).unwrap_or_default())?;
        if !result.is::<JsObject>() {
            return Err(rt.type_error("the iterator's return gave no object"));
        }
        continuation(rt, &result, &capability, &iterator, false)
    })
}

/// `%AsyncFromSyncIteratorPrototype%.throw(value)`.
fn from_sync_throw(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let capability = rt.internal_capability();
    let (iterator, _) = sync_record(rt, &this);
    rejecting(rt, &capability.clone(), |rt| {
        let name = rt.word("throw");
        let Some(method) = rt.get_method(&iterator, name.atom())? else {
            // The protocol is broken: the sync iterator is closed first.
            rt.iterator_close(&iterator)?;
            return Err(rt.type_error("the iterator has no throw method"));
        };
        let result = rt.call(&method, &iterator, args.get(..1).unwrap_or_default())?;
        if !result.is::<JsObject>() {
            return Err(rt.type_error("the iterator's throw gave no object"));
        }
        continuation(rt, &result, &capability, &iterator, true)
    })
}

/// ECMA-262's AsyncFromSyncIteratorContinuation: the result's value awaited, then the
/// capability's promise settled with it as an iterator result. A rejected value closes
/// the sync iterator when `close` says and it is not done.
fn continuation(
    rt: &mut Runtime,
    result: &Value,
    capability: &Capability,
    iterator: &Value,
    close: bool,
) -> Result<(), Exception> {
    let done = rt.iterator_complete(result)?;
    let value = rt.get_v(result, Atom::VALUE)?;
    let constructor = rt.intrinsic(Intrinsic::Promise);
    let wrapper = match rt.promise_resolve(&constructor, value) {
        Ok(wrapper) => wrapper,
        Err(exception) if !done && close && exception.terminated.is_none() => {
            rt.iterator_close_quietly(iterator)?;
            return Err(exception);
        }
        Err(exception) => return Err(exception),
    };
    let on_rejected = match done || !close {
        true => Handler::Function(Value::UNDEFINED),
        false => Handler::CloseSync(iterator.clone()),
    };
    rt.perform_then(
        &wrapper,
        Handler::Unwrap(done),
        on_rejected,
        Some(capability.clone()),
    );
    Ok(())
}

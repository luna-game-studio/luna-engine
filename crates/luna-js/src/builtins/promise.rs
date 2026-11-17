//! `Promise`, as ECMA-262 clause 27.2 has it: the constructor, `then`, `catch` and
//! `finally`, the statics, and the operations async functions and iteration build on
//! (`NewPromiseCapability`, `PerformPromiseThen`, `PromiseResolve`, the resolving
//! functions). Reactions run as jobs of the runtime's queue.

use super::iterator::to_string_tag;
use super::{HIDDEN, arg};
use crate::atom::{Atom, Name};
use crate::heap::{Copier, Tracer, Value};
use crate::interp::generator::Resume;
use crate::job::{Job, Rejection};
use crate::object::{Call, Class, Completion, Descriptor, Flags, JsObject, same_value};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};

/// Where a promise is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PromiseState {
    Pending,
    Fulfilled,
    Rejected,
}

/// A promise object's state.
pub struct PromiseData {
    pub(crate) state: PromiseState,
    /// The value or the reason, once settled.
    pub(crate) result: Value,
    /// While pending: what to run once it settles, a pair for each `then`, fulfilled first.
    reactions: Vec<(Reaction, Reaction)>,
    /// Whether a reaction was ever added: a rejection without one is reported.
    pub(crate) handled: bool,
}

impl PromiseData {
    fn pending() -> PromiseData {
        PromiseData {
            state: PromiseState::Pending,
            result: Value::UNDEFINED,
            reactions: Vec::new(),
            handled: false,
        }
    }

    pub(crate) fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.result);
        for (fulfilled, rejected) in &self.reactions {
            fulfilled.trace(tracer);
            rejected.trace(tracer);
        }
    }

    /// Whether a reaction waits for it to settle.
    pub(crate) fn has_reactions(&self) -> bool {
        !self.reactions.is_empty()
    }

    /// Its copy for the heap `copier` copies into; never one with reactions.
    pub(crate) fn copy(&self, copier: &mut Copier<'_>) -> PromiseData {
        assert!(
            self.reactions.is_empty(),
            "a promise with reactions was copied"
        );
        PromiseData {
            state: self.state,
            result: copier.value(&self.result),
            reactions: Vec::new(),
            handled: self.handled,
        }
    }

    pub(crate) fn accounted(&self) -> u64 {
        40 + 112 * self.reactions.len() as u64
    }
}

/// ECMA-262's PromiseCapability Record. Without functions, the promise is one the engine
/// made and resolves itself, whose resolving functions nothing else sees.
#[derive(Clone)]
pub(crate) struct Capability {
    pub(crate) promise: Value,
    pub(crate) resolve: Value,
    pub(crate) reject: Value,
}

/// What a reaction runs on the promise's result.
#[derive(Clone)]
pub(crate) enum Handler {
    /// A function; `undefined` passes a value on and throws a reason on.
    Function(Value),
    /// Resumes the async function or generator whose state this is at its `await`.
    Await(Value),
    /// Ends the `return` this async generator awaits.
    AwaitReturn(Value),
    /// An async-from-sync iterator's: the value as an iterator result, done or not.
    Unwrap(bool),
    /// An async-from-sync iterator's for a rejected value: closes this sync iterator, then
    /// throws the reason on.
    CloseSync(Value),
    /// The modules waiting for this module, whose top-level `await`s are done, go on.
    ModuleFulfilled(Value),
    /// This module, whose evaluation threw, fails, and the modules waiting for it.
    ModuleRejected(Value),
    /// What an `import()` of this module, evaluated, gives: its namespace.
    ImportNamespace(Value),
}

/// ECMA-262's PromiseReaction Record.
#[derive(Clone)]
pub(crate) struct Reaction {
    pub(crate) capability: Option<Capability>,
    pub(crate) handler: Handler,
}

impl Reaction {
    fn trace(&self, tracer: &mut Tracer<'_>) {
        if let Some(capability) = &self.capability {
            tracer.value(&capability.promise);
            tracer.value(&capability.resolve);
            tracer.value(&capability.reject);
        }
        match &self.handler {
            Handler::Function(value)
            | Handler::Await(value)
            | Handler::AwaitReturn(value)
            | Handler::CloseSync(value)
            | Handler::ModuleFulfilled(value)
            | Handler::ModuleRejected(value)
            | Handler::ImportNamespace(value) => tracer.value(value),
            Handler::Unwrap(_) => {}
        }
    }
}

/// Which combinator a `Promise` static is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Combinator {
    All,
    AllSettled,
    Any,
    Race,
}

pub(super) fn install(rt: &mut Runtime) {
    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    let prototype = rt.object_with_proto(&object_prototype);
    rt.set_intrinsic(Intrinsic::PromisePrototype, prototype.clone().into());
    let promise = rt.native_constructor("Promise", 1, call_promise, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::Promise, promise.clone().into());
    rt.methods(
        &promise,
        &[
            ("resolve", 1, resolve),
            ("reject", 1, reject),
            ("all", 1, all),
            ("allSettled", 1, all_settled),
            ("any", 1, any),
            ("try", 1, promise_try),
            ("race", 1, race),
            ("withResolvers", 0, with_resolvers),
        ],
    );
    let species = rt.native_function("get [Symbol.species]", 0, species, Value::UNDEFINED);
    let accessor = Descriptor::accessor(species.into(), Value::UNDEFINED, Flags::CONFIGURABLE);
    let defined = rt.define_own_property(&promise, &Name::fixed(Atom::SYMBOL_SPECIES), &accessor);
    debug_assert!(matches!(defined, Ok(true)));
    rt.methods(
        &prototype,
        &[
            ("then", 2, then),
            ("catch", 1, catch),
            ("finally", 1, finally),
        ],
    );
    to_string_tag(rt, &prototype, "Promise");
    rt.link(&promise, &prototype);
}

impl Runtime {
    /// An object only the engine reads, holding `values`: what a native function made for
    /// one promise or call keeps.
    pub(crate) fn record(&mut self, values: Vec<Value>) -> Value {
        let class = Class::Record(Box::new(values));
        self.alloc_object(&Value::NULL, Vec::new(), Vec::new(), class)
            .into()
    }

    pub(crate) fn record_get(&self, record: &Value, index: usize) -> Value {
        match self.heap.payload::<JsObject>(record).map(JsObject::class) {
            Some(Class::Record(values)) => values[index].clone(),
            _ => unreachable!("a record"),
        }
    }

    pub(crate) fn record_set(&mut self, record: &Value, index: usize, value: Value) {
        match self
            .heap
            .payload_mut::<JsObject>(record)
            .map(JsObject::class_mut)
        {
            Some(Class::Record(values)) => values[index] = value,
            _ => unreachable!("a record"),
        }
    }

    /// Appends `value` to a record, which then counts its new size.
    fn record_push(&mut self, record: &Value, value: Value) {
        match self
            .heap
            .payload_mut::<JsObject>(record)
            .map(JsObject::class_mut)
        {
            Some(Class::Record(values)) => values.push(value),
            _ => unreachable!("a record"),
        }
        let object = record.to_ref::<JsObject>().expect("a record");
        self.heap.reaccount(&object);
    }

    fn record_values(&self, record: &Value) -> Vec<Value> {
        match self.heap.payload::<JsObject>(record).map(JsObject::class) {
            Some(Class::Record(values)) => values.to_vec(),
            _ => unreachable!("a record"),
        }
    }

    fn promise_data<'a>(&'a mut self, promise: &'a Value) -> Option<&'a mut PromiseData> {
        match self.heap.payload_mut::<JsObject>(promise)?.class_mut() {
            Class::Promise(data) => Some(data),
            _ => None,
        }
    }

    /// ECMA-262's IsPromise.
    pub(crate) fn is_promise(&self, value: &Value) -> bool {
        matches!(
            self.heap.payload::<JsObject>(value).map(JsObject::class),
            Some(Class::Promise(_))
        )
    }

    /// A new pending promise of the current realm.
    pub(crate) fn new_promise(&mut self) -> Value {
        let proto = self.intrinsic(Intrinsic::PromisePrototype);
        let class = Class::Promise(Box::new(PromiseData::pending()));
        self.alloc_object(&proto, Vec::new(), Vec::new(), class)
            .into()
    }

    /// A capability of a promise the engine resolves itself.
    pub(crate) fn internal_capability(&mut self) -> Capability {
        Capability {
            promise: self.new_promise(),
            resolve: Value::UNDEFINED,
            reject: Value::UNDEFINED,
        }
    }

    /// Whether `constructor` is the current realm's `%Promise%`, whose capabilities need no
    /// resolving functions nothing sees.
    fn is_intrinsic_promise(&self, constructor: &Value) -> bool {
        constructor.bits() == self.intrinsic(Intrinsic::Promise).bits()
    }

    /// ECMA-262's NewPromiseCapability.
    pub(crate) fn new_promise_capability(
        &mut self,
        constructor: &Value,
    ) -> Result<Capability, Exception> {
        if !self.is_constructor(constructor) {
            return Err(self.type_error("the promise constructor is not a constructor"));
        }
        let record = self.record(vec![Value::UNDEFINED, Value::UNDEFINED]);
        let executor = self.native_function("", 2, capability_executor, record.clone());
        let promise = self.construct(constructor, &[executor.into()], constructor)?;
        let (resolve, reject) = (self.record_get(&record, 0), self.record_get(&record, 1));
        if !self.is_callable(&resolve) || !self.is_callable(&reject) {
            return Err(self.type_error("the promise's resolving functions are not functions"));
        }
        Ok(Capability {
            promise,
            resolve,
            reject,
        })
    }

    /// A capability of `constructor`: one of the engine's own for `%Promise%`.
    fn capability_of(&mut self, constructor: &Value) -> Result<Capability, Exception> {
        match self.is_intrinsic_promise(constructor) {
            true => Ok(self.internal_capability()),
            false => self.new_promise_capability(constructor),
        }
    }

    pub(crate) fn capability_resolve(
        &mut self,
        capability: &Capability,
        value: Value,
    ) -> Result<(), Exception> {
        match capability.resolve.is_undefined() {
            true => self.resolve_promise(&capability.promise, value),
            false => self
                .call(&capability.resolve, &Value::UNDEFINED, &[value])
                .map(drop),
        }
    }

    pub(crate) fn capability_reject(
        &mut self,
        capability: &Capability,
        reason: Value,
    ) -> Result<(), Exception> {
        match capability.reject.is_undefined() {
            true => {
                self.reject_promise(&capability.promise, reason);
                Ok(())
            }
            false => self
                .call(&capability.reject, &Value::UNDEFINED, &[reason])
                .map(drop),
        }
    }

    /// Rejects the capability's promise with what `completion` threw, unless that was a
    /// limit: ECMA-262's IfAbruptRejectPromise.
    fn reject_abrupt(&mut self, capability: &Capability, exception: Exception) -> Completion {
        if exception.terminated.is_some() {
            return Err(exception);
        }
        self.capability_reject(capability, exception.value)?;
        Ok(capability.promise.clone())
    }

    /// ECMA-262's resolve function, past its check that it ran already: `promise` takes
    /// `resolution`, or follows it when it is a thenable.
    pub(crate) fn resolve_promise(
        &mut self,
        promise: &Value,
        resolution: Value,
    ) -> Result<(), Exception> {
        if resolution.bits() == promise.bits() {
            let error = self.type_error("a promise cannot be resolved with itself");
            self.reject_promise(promise, error.value);
            return Ok(());
        }
        if !resolution.is::<JsObject>() {
            self.fulfill_promise(promise, resolution);
            return Ok(());
        }
        let name = self.word("then");
        let then = match self.get_v(&resolution, name.atom()) {
            Ok(then) => then,
            Err(exception) if exception.terminated.is_none() => {
                self.reject_promise(promise, exception.value);
                return Ok(());
            }
            Err(exception) => return Err(exception),
        };
        if !self.is_callable(&then) {
            self.fulfill_promise(promise, resolution);
            return Ok(());
        }
        self.enqueue(Job::Thenable {
            promise: promise.clone(),
            thenable: resolution,
            then,
        });
        Ok(())
    }

    /// The job NewPromiseResolveThenableJob makes: `then` called on the thenable with new
    /// resolving functions of `promise`.
    pub(crate) fn resolve_thenable(
        &mut self,
        promise: &Value,
        thenable: &Value,
        then: &Value,
    ) -> Result<(), Exception> {
        let (resolve, reject) = self.resolving_functions(promise);
        match self.call(then, thenable, &[resolve, reject.clone()]) {
            Err(exception) if exception.terminated.is_none() => self
                .call(&reject, &Value::UNDEFINED, &[exception.value])
                .map(drop),
            other => other.map(drop),
        }
    }

    /// ECMA-262's CreateResolvingFunctions.
    fn resolving_functions(&mut self, promise: &Value) -> (Value, Value) {
        let record = self.record(vec![promise.clone(), Value::boolean(false)]);
        let resolve = self.native_function("", 1, resolve_function, record.clone());
        let reject = self.native_function("", 1, reject_function, record);
        (resolve.into(), reject.into())
    }

    fn settle_promise(&mut self, promise: &Value, value: Value, state: PromiseState) {
        let Some(data) = self.promise_data(promise) else {
            unreachable!("a promise");
        };
        if data.state != PromiseState::Pending {
            return;
        }
        let reactions = std::mem::take(&mut data.reactions);
        data.state = state;
        data.result = value.clone();
        let handled = data.handled;
        let object = promise.to_ref::<JsObject>().expect("a promise");
        self.heap.reaccount(&object);
        let rejected = state == PromiseState::Rejected;
        if rejected && !handled {
            self.track_rejection(promise, Rejection::Unhandled);
        }
        for (fulfilled, on_rejected) in reactions {
            let reaction = if rejected { on_rejected } else { fulfilled };
            self.enqueue(Job::Reaction(reaction, rejected, value.clone()));
        }
    }

    /// ECMA-262's FulfillPromise.
    pub(crate) fn fulfill_promise(&mut self, promise: &Value, value: Value) {
        self.settle_promise(promise, value, PromiseState::Fulfilled);
    }

    /// ECMA-262's RejectPromise.
    pub(crate) fn reject_promise(&mut self, promise: &Value, reason: Value) {
        self.settle_promise(promise, reason, PromiseState::Rejected);
    }

    /// ECMA-262's PerformPromiseThen.
    pub(crate) fn perform_then(
        &mut self,
        promise: &Value,
        on_fulfilled: Handler,
        on_rejected: Handler,
        capability: Option<Capability>,
    ) {
        let fulfilled = Reaction {
            capability: capability.clone(),
            handler: on_fulfilled,
        };
        let rejected = Reaction {
            capability,
            handler: on_rejected,
        };
        let Some(data) = self.promise_data(promise) else {
            unreachable!("a promise");
        };
        let (state, result, handled) = (data.state, data.result.clone(), data.handled);
        data.handled = true;
        match state {
            PromiseState::Pending => {
                data.reactions.push((fulfilled, rejected));
                let object = promise.to_ref::<JsObject>().expect("a promise");
                self.heap.reaccount(&object);
            }
            PromiseState::Fulfilled => self.enqueue(Job::Reaction(fulfilled, false, result)),
            PromiseState::Rejected => {
                if !handled {
                    self.track_rejection(promise, Rejection::Handled);
                }
                self.enqueue(Job::Reaction(rejected, true, result));
            }
        }
    }

    /// ECMA-262's NewPromiseReactionJob, run.
    pub(crate) fn run_reaction(
        &mut self,
        reaction: Reaction,
        rejected: bool,
        argument: Value,
    ) -> Result<(), Exception> {
        let outcome = match reaction.handler {
            Handler::Function(function) if function.is_undefined() => match rejected {
                true => Err(Exception::new(argument)),
                false => Ok(argument),
            },
            Handler::Function(function) => self.call(&function, &Value::UNDEFINED, &[argument]),
            Handler::Await(state) => {
                let how = if rejected {
                    Resume::Throw
                } else {
                    Resume::Next
                };
                return match self.resume(&state, how, argument.clone()) {
                    // A limit came before the frame was resumed: the job waits first in
                    // the queue, so the call goes on once the queue is drained again.
                    Err(exception) if exception.terminated.is_some() && self.saved(&state) => {
                        let handler = Handler::Await(state);
                        let reaction = Reaction {
                            capability: None,
                            handler,
                        };
                        self.requeue(Job::Reaction(reaction, rejected, argument));
                        Err(exception)
                    }
                    resumed => resumed.map(drop),
                };
            }
            Handler::AwaitReturn(generator) => {
                return self.async_generator_return_settled(&generator, rejected, argument);
            }
            Handler::Unwrap(done) => Ok(self.iterator_result(argument, done)),
            Handler::CloseSync(iterator) => {
                self.iterator_close_quietly(&iterator)?;
                Err(Exception::new(argument))
            }
            Handler::ModuleFulfilled(module) => return self.module_fulfilled(&module),
            Handler::ModuleRejected(module) => return self.module_rejected(&module, argument),
            Handler::ImportNamespace(module) => self.module_namespace(&module),
        };
        let Some(capability) = reaction.capability else {
            return outcome.map(drop);
        };
        match outcome {
            Ok(value) => self.capability_resolve(&capability, value),
            Err(exception) if exception.terminated.is_none() => {
                self.capability_reject(&capability, exception.value)
            }
            Err(exception) => Err(exception),
        }
    }

    /// ECMA-262's PromiseResolve.
    pub(crate) fn promise_resolve(&mut self, constructor: &Value, value: Value) -> Completion {
        if self.is_promise(&value) {
            let own = self.get_v(&value, Atom::CONSTRUCTOR)?;
            if same_value(&own, constructor) {
                return Ok(value);
            }
        }
        let capability = self.capability_of(constructor)?;
        self.capability_resolve(&capability, value)?;
        Ok(capability.promise)
    }

    /// What an `await` of `value` does before the frame suspends: the frame whose state is
    /// `state` is resumed with the value once it settles.
    pub(crate) fn await_value(&mut self, state: &Value, value: Value) -> Result<(), Exception> {
        let constructor = self.intrinsic(Intrinsic::Promise);
        let promise = self.promise_resolve(&constructor, value)?;
        let handler = Handler::Await(state.clone());
        self.perform_then(&promise, handler.clone(), handler, None);
        Ok(())
    }

    /// ECMA-262's Invoke.
    fn invoke(&mut self, value: &Value, name: &'static str, args: &[Value]) -> Completion {
        let key = self.word(name);
        let function = self.get_v(value, key.atom())?;
        self.call(&function, value, args)
    }
}

fn call_promise(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Err(call.rt.type_error("Promise must be called with new"))
}

/// `new Promise(executor)`.
fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let executor = arg(args, 0);
    if !rt.is_callable(&executor) {
        return Err(rt.type_error("the promise's executor is not a function"));
    }
    let proto = rt.prototype_from_constructor(&call.new_target, Intrinsic::PromisePrototype)?;
    let class = Class::Promise(Box::new(PromiseData::pending()));
    let promise: Value = rt
        .alloc_object(&proto, Vec::new(), Vec::new(), class)
        .into();
    let (resolve, reject) = rt.resolving_functions(&promise);
    match rt.call(&executor, &Value::UNDEFINED, &[resolve, reject.clone()]) {
        Err(exception) if exception.terminated.is_none() => {
            rt.call(&reject, &Value::UNDEFINED, &[exception.value])?;
        }
        other => _ = other?,
    }
    Ok(promise)
}

/// A promise's resolve function: its data is the record of the promise and whether either
/// of its resolving functions ran.
fn resolve_function(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let record = call.data.clone();
    if rt.record_get(&record, 1).as_boolean() == Some(true) {
        return Ok(Value::UNDEFINED);
    }
    rt.record_set(&record, 1, Value::boolean(true));
    let promise = rt.record_get(&record, 0);
    rt.resolve_promise(&promise, arg(args, 0))?;
    Ok(Value::UNDEFINED)
}

fn reject_function(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let record = call.data.clone();
    if rt.record_get(&record, 1).as_boolean() == Some(true) {
        return Ok(Value::UNDEFINED);
    }
    rt.record_set(&record, 1, Value::boolean(true));
    let promise = rt.record_get(&record, 0);
    rt.reject_promise(&promise, arg(args, 0));
    Ok(Value::UNDEFINED)
}

/// GetCapabilitiesExecutor's function: keeps the resolving functions it is given, once.
fn capability_executor(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let record = call.data.clone();
    if !rt.record_get(&record, 0).is_undefined() || !rt.record_get(&record, 1).is_undefined() {
        return Err(rt.type_error("the promise capability has its functions already"));
    }
    rt.record_set(&record, 0, arg(args, 0));
    rt.record_set(&record, 1, arg(args, 1));
    Ok(Value::UNDEFINED)
}

fn species(_: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    Ok(this)
}

/// `this`, a promise, or a `TypeError`.
fn this_promise(rt: &mut Runtime, this: &Value, method: &str) -> Result<(), Exception> {
    match rt.is_promise(this) {
        true => Ok(()),
        false => Err(rt.type_error(&format!(
            "Promise.prototype.{method} needs a promise as its this"
        ))),
    }
}

/// The handler of a reaction: the function given, or none for what is not callable.
fn handler(rt: &Runtime, value: Value) -> Handler {
    match rt.is_callable(&value) {
        true => Handler::Function(value),
        false => Handler::Function(Value::UNDEFINED),
    }
}

/// `Promise.prototype.then(onFulfilled, onRejected)`.
fn then(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    this_promise(rt, &this, "then")?;
    let object = this.to_ref::<JsObject>().expect("a promise");
    let constructor = rt.species_constructor(&object, Intrinsic::Promise)?;
    let capability = rt.capability_of(&constructor)?;
    let (fulfilled, rejected) = (handler(rt, arg(args, 0)), handler(rt, arg(args, 1)));
    let promise = capability.promise.clone();
    rt.perform_then(&this, fulfilled, rejected, Some(capability));
    Ok(promise)
}

/// `Promise.prototype.catch(onRejected)`.
fn catch(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    call.rt
        .invoke(&this, "then", &[Value::UNDEFINED, arg(args, 0)])
}

/// `Promise.prototype.finally(onFinally)`.
fn finally(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let Some(object) = this.to_ref::<JsObject>() else {
        return Err(rt.type_error("Promise.prototype.finally needs an object as its this"));
    };
    let constructor = rt.species_constructor(&object, Intrinsic::Promise)?;
    let on_finally = arg(args, 0);
    let (then_finally, catch_finally) = match rt.is_callable(&on_finally) {
        false => (on_finally.clone(), on_finally),
        true => {
            let record = rt.record(vec![on_finally, constructor]);
            let then_finally = rt.native_function("", 1, then_finally, record.clone());
            let catch_finally = rt.native_function("", 1, catch_finally, record);
            (then_finally.into(), catch_finally.into())
        }
    };
    rt.invoke(&this, "then", &[then_finally, catch_finally])
}

/// What `finally`'s callback becomes on fulfillment or rejection: it runs, the promise it
/// gives settles, and then `continuation` with `value` passes the value or throws the
/// reason on.
fn after_finally(
    call: &mut Call<'_>,
    value: Value,
    continuation: crate::object::NativeFn,
) -> Completion {
    let rt = &mut *call.rt;
    let record = call.data.clone();
    let (on_finally, constructor) = (rt.record_get(&record, 0), rt.record_get(&record, 1));
    let result = rt.call(&on_finally, &Value::UNDEFINED, &[])?;
    let promise = rt.promise_resolve(&constructor, result)?;
    let kept = rt.record(vec![value]);
    let continuation = rt.native_function("", 0, continuation, kept);
    rt.invoke(&promise, "then", &[continuation.into()])
}

fn then_finally(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    after_finally(call, arg(args, 0), return_kept)
}

fn catch_finally(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    after_finally(call, arg(args, 0), throw_kept)
}

fn return_kept(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Ok(call.rt.record_get(&call.data, 0))
}

fn throw_kept(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Err(Exception::new(call.rt.record_get(&call.data, 0)))
}

/// `this` when it is an object, the constructor a static uses.
fn this_constructor(rt: &mut Runtime, this: &Value, method: &str) -> Result<(), Exception> {
    match this.is::<JsObject>() {
        true => Ok(()),
        false => Err(rt.type_error(&format!("Promise.{method} needs an object as its this"))),
    }
}

/// `Promise.resolve(value)`.
fn resolve(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    this_constructor(call.rt, &this, "resolve")?;
    call.rt.promise_resolve(&this, arg(args, 0))
}

/// `Promise.reject(reason)`.
fn reject(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let capability = rt.capability_of(&this)?;
    rt.capability_reject(&capability, arg(args, 0))?;
    Ok(capability.promise)
}

/// `Promise.try(callback, ...args)`: what the callback returns as `Promise.resolve` gives
/// it, so that a promise of this constructor comes back as it is; what it throws rejected.
fn promise_try(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    this_constructor(rt, &this, "try")?;
    let rest = args.get(1..).unwrap_or_default();
    match rt.call(&arg(args, 0), &Value::UNDEFINED, rest) {
        Ok(value) => rt.promise_resolve(&this, value),
        Err(exception) if exception.terminated.is_some() => Err(exception),
        Err(exception) => {
            let capability = rt.capability_of(&this)?;
            rt.reject_abrupt(&capability, exception)
        }
    }
}

/// `Promise.withResolvers()`.
fn with_resolvers(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let capability = rt.new_promise_capability(&this)?;
    let object = rt.new_object();
    let fields = [
        ("promise", capability.promise),
        ("resolve", capability.resolve),
        ("reject", capability.reject),
    ];
    for (name, value) in fields {
        let key = rt.word(name);
        rt.create_data_property(&object, &key, value)?;
    }
    Ok(object.into())
}

fn all(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    combinator(call, this, args, Combinator::All)
}

fn all_settled(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    combinator(call, this, args, Combinator::AllSettled)
}

fn any(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    combinator(call, this, args, Combinator::Any)
}

fn race(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    combinator(call, this, args, Combinator::Race)
}

/// `Promise.all`, `allSettled`, `any` and `race`: a capability of `this`, its `resolve`,
/// and each value the iterable gives resolved and followed. What throws rejects the
/// promise, after closing the iterator unless the iterator itself threw. A unit of fuel
/// per value, as each step of an iterator is.
fn combinator(call: &mut Call<'_>, this: Value, args: &[Value], kind: Combinator) -> Completion {
    let rt = &mut *call.rt;
    let capability = rt.new_promise_capability(&this)?;
    let name = rt.word("resolve");
    let resolve = match rt.get_v(&this, name.atom()) {
        Ok(resolve) if rt.is_callable(&resolve) => resolve,
        Ok(_) => {
            let error = rt.type_error("the promise constructor's resolve is not a function");
            return rt.reject_abrupt(&capability, error);
        }
        Err(exception) => return rt.reject_abrupt(&capability, exception),
    };
    let (iterator, next) = match rt.get_iterator(&arg(args, 0)) {
        Ok(record) => record,
        Err(exception) => return rt.reject_abrupt(&capability, exception),
    };
    let mut done = false;
    let result = perform(
        rt,
        kind,
        &iterator,
        &next,
        &mut done,
        &this,
        &capability,
        &resolve,
    );
    match result {
        Ok(()) => Ok(capability.promise),
        Err(exception) => {
            if !done && exception.terminated.is_none() {
                rt.iterator_close_quietly(&iterator)?;
            }
            rt.reject_abrupt(&capability, exception)
        }
    }
}

/// The loop of PerformPromiseAll and its kin. `done` is set once the iterator threw or
/// is done: it is not closed then.
#[allow(clippy::too_many_arguments)]
fn perform(
    rt: &mut Runtime,
    kind: Combinator,
    iterator: &Value,
    next: &Value,
    done: &mut bool,
    constructor: &Value,
    capability: &Capability,
    resolve: &Value,
) -> Result<(), Exception> {
    let values = rt.record(Vec::new());
    let remaining = rt.record(vec![Value::int32(1)]);
    let mut index = 0;
    loop {
        *done = true;
        let Some(value) = rt.iterator_step(iterator, next)? else {
            break;
        };
        *done = false;
        if kind != Combinator::Race {
            rt.record_push(&values, Value::UNDEFINED);
        }
        let promise = rt.call(resolve, constructor, &[value])?;
        let (on_fulfilled, on_rejected) = match kind {
            Combinator::Race => (capability.resolve.clone(), capability.reject.clone()),
            _ => {
                let called = rt.record(vec![Value::boolean(false)]);
                let element = |rt: &mut Runtime, rejects: bool| -> Value {
                    let record = rt.record(vec![
                        called.clone(),
                        Value::int32(index),
                        values.clone(),
                        capability.promise.clone(),
                        capability.resolve.clone(),
                        capability.reject.clone(),
                        remaining.clone(),
                        Value::int32(kind as i32),
                        Value::boolean(rejects),
                    ]);
                    rt.native_function("", 1, element_function, record).into()
                };
                let count = rt.record_get(&remaining, 0).as_int32().unwrap_or(0);
                rt.record_set(&remaining, 0, Value::int32(count + 1));
                match kind {
                    Combinator::All => (element(rt, false), capability.reject.clone()),
                    Combinator::AllSettled => (element(rt, false), element(rt, true)),
                    _ => (capability.resolve.clone(), element(rt, true)),
                }
            }
        };
        rt.invoke(&promise, "then", &[on_fulfilled, on_rejected])?;
        index += 1;
    }
    if kind == Combinator::Race {
        return Ok(());
    }
    let count = rt.record_get(&remaining, 0).as_int32().unwrap_or(0) - 1;
    rt.record_set(&remaining, 0, Value::int32(count));
    if count == 0 {
        finish(rt, kind, &values, capability)?;
    }
    Ok(())
}

/// Settles a combinator's promise once no element is left: with the values, or for `any`
/// with an `AggregateError` of the reasons.
fn finish(
    rt: &mut Runtime,
    kind: Combinator,
    values: &Value,
    capability: &Capability,
) -> Result<(), Exception> {
    let list = rt.record_values(values);
    let array: Value = rt.new_array(list).into();
    match kind {
        Combinator::Any => {
            let error = rt.error(
                Intrinsic::AggregateErrorPrototype,
                "all the promises were rejected",
            );
            let object = error.to_ref::<JsObject>().expect("an error object");
            rt.define(&object, &Name::fixed(Atom::ERRORS), array, HIDDEN);
            rt.capability_reject(capability, error)
        }
        _ => rt.capability_resolve(capability, array),
    }
}

/// The function a combinator gives `then` for an element: keeps its value (or for
/// `allSettled` a record of it, for `any` its reason) at its index, once, and settles the
/// combinator's promise when it was the last.
fn element_function(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let record = call.data.clone();
    let field = |rt: &Runtime, index| rt.record_get(&record, index);
    let called = field(rt, 0);
    if rt.record_get(&called, 0).as_boolean() == Some(true) {
        return Ok(Value::UNDEFINED);
    }
    rt.record_set(&called, 0, Value::boolean(true));
    let index = field(rt, 1).as_int32().unwrap_or(0) as usize;
    let values = field(rt, 2);
    let capability = Capability {
        promise: field(rt, 3),
        resolve: field(rt, 4),
        reject: field(rt, 5),
    };
    let remaining = field(rt, 6);
    let kind = match field(rt, 7).as_int32() {
        Some(0) => Combinator::All,
        Some(1) => Combinator::AllSettled,
        _ => Combinator::Any,
    };
    let rejects = field(rt, 8).as_boolean() == Some(true);
    let value = arg(args, 0);
    let kept = match kind {
        Combinator::AllSettled => {
            let object = rt.new_object();
            let (status, key) = match rejects {
                true => ("rejected", "reason"),
                false => ("fulfilled", "value"),
            };
            let status = rt.string(status);
            let (status_key, key) = (rt.word("status"), rt.word(key));
            rt.create_data_property(&object, &status_key, status.into())?;
            rt.create_data_property(&object, &key, value)?;
            object.into()
        }
        _ => value,
    };
    rt.record_set(&values, index, kept);
    let count = rt.record_get(&remaining, 0).as_int32().unwrap_or(0) - 1;
    rt.record_set(&remaining, 0, Value::int32(count));
    if count == 0 {
        finish(rt, kind, &values, &capability)?;
    }
    Ok(Value::UNDEFINED)
}

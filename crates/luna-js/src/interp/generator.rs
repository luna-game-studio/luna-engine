//! Generators, async functions and async generators: a frame that suspends runs on the
//! value stack while it runs, and is moved into its generator object when it suspends, so
//! that what waits holds no Rust stack and is an ordinary cell under the cycle pass. An
//! async function's state is such an object too, which only the engine sees.

use std::collections::VecDeque;

use super::{Frame, Step};
use crate::atom::Atom;
use crate::builtins::promise::{Capability, Handler};
use crate::bytecode::{Code, CodeKind};
use crate::heap::{Ref, Tracer, Value};
use crate::limits::{MAX_REENTRIES, SLOTS_PER_UNIT};
use crate::object::{Class, Completion, JsObject};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};

/// Where a generator is in its life.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GeneratorState {
    /// Made, its body not started.
    SuspendedStart,
    /// Suspended at a `yield`.
    SuspendedYield,
    /// Running.
    Executing,
    /// Returned or thrown: it never runs again.
    Completed,
    /// Suspended at an `await`: running, for what asks it.
    Awaiting,
    /// An async generator that ended, settling the requests it still has, or awaiting the
    /// value of a `return` request.
    Draining,
}

/// What made a generator object, which its methods check.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Brand {
    Generator,
    AsyncGenerator,
    /// The state of an async function's call, which no script sees.
    AsyncFunction,
}

/// A generator object's state.
pub struct GeneratorData {
    pub(crate) state: GeneratorState,
    pub(crate) brand: Brand,
    /// The frame, while the generator is suspended; while it runs the box stays, empty, so
    /// that the next suspension reuses its room.
    frame: Option<Box<SavedFrame>>,
    /// An async function's promise.
    pub(crate) promise: Value,
    /// An async generator's requests, the oldest first.
    queue: VecDeque<Request>,
}

/// ECMA-262's AsyncGeneratorRequest Record: how the generator is to be resumed, and the
/// capability of the promise `next`, `return` or `throw` gave.
pub(crate) struct Request {
    how: Resume,
    value: Value,
    capability: Capability,
}

/// A suspended generator's frame.
struct SavedFrame {
    code: Option<Ref<Code>>,
    function: Value,
    this: Value,
    new_target: Value,
    argc: u32,
    /// The instruction to go on with.
    pc: usize,
    /// The register of the `yield` the generator is suspended at, which receives the value
    /// sent in, the register after it how it was resumed.
    resume: Option<u32>,
    /// The frame's registers and the arguments it keeps.
    slots: Vec<Value>,
}

impl GeneratorData {
    pub(crate) fn trace(&self, tracer: &mut Tracer<'_>) {
        if let Some(frame) = &self.frame {
            if let Some(code) = &frame.code {
                tracer.cell(code);
            }
            tracer.value(&frame.function);
            tracer.value(&frame.this);
            tracer.value(&frame.new_target);
            frame.slots.iter().for_each(|slot| tracer.value(slot));
        }
        tracer.value(&self.promise);
        for request in &self.queue {
            tracer.value(&request.value);
            tracer.value(&request.capability.promise);
            tracer.value(&request.capability.resolve);
            tracer.value(&request.capability.reject);
        }
    }

    /// The accounted size beyond the object's: the room of the saved frame.
    pub(crate) fn accounted(&self) -> u64 {
        let frame = self.frame.as_ref();
        let queue = 32 * self.queue.len() as u64;
        48 + queue + frame.map_or(0, |frame| 80 + 8 * frame.slots.capacity() as u64)
    }
}

/// How a generator is resumed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Resume {
    Next = 0,
    Throw = 1,
    Return = 2,
}

/// What a resumed generator did.
pub(crate) enum Resumed {
    /// It suspended, giving this.
    Yielded(Value),
    /// It returned this.
    Returned(Value),
}

impl Runtime {
    /// Pays for moving the running frame, whose slots start at `base`, out of the stack:
    /// a unit for each 64 of its slots. An instruction that suspends pays before it does
    /// anything, so that a limit never ends it between its effects and the frame's saving.
    pub(super) fn charge_suspend(&mut self, base: usize) -> Result<(), Exception> {
        self.charge((self.stack.len() - base) as u64 / SLOTS_PER_UNIT)
    }

    /// The generator of a generator function's running frame, whose prototype is the
    /// function's `prototype`, or `%GeneratorPrototype%` (`%AsyncGeneratorPrototype%`) of
    /// its realm when that is no object.
    pub(super) fn initial_yield(&mut self) -> Result<Step, Exception> {
        self.charge_suspend(self.frame().base)?;
        let function = self.frame().function.clone();
        let (brand, default) = match self.frame().code.kind {
            CodeKind::AsyncGenerator => (Brand::AsyncGenerator, Intrinsic::AsyncGeneratorPrototype),
            _ => (Brand::Generator, Intrinsic::GeneratorPrototype),
        };
        let prototype = self.get_v(&function, Atom::PROTOTYPE)?;
        let proto = match prototype.is::<JsObject>() {
            true => prototype,
            false => {
                let realm = self.function(&function).expect("a closure").realm.clone();
                self.heap.get(&realm).intrinsic(default)
            }
        };
        let data = GeneratorData {
            state: GeneratorState::SuspendedStart,
            brand,
            frame: None,
            promise: Value::UNDEFINED,
            queue: VecDeque::new(),
        };
        let class = Class::Generator(Box::new(data));
        let generator: Value = self
            .alloc_object(&proto, Vec::new(), Vec::new(), class)
            .into();
        self.frames
            .last_mut()
            .expect("a frame is running")
            .generator = generator.clone();
        Ok(Step::Suspend(
            generator,
            None,
            GeneratorState::SuspendedStart,
        ))
    }

    /// The state of an async function's call that starts in the running frame, with the
    /// promise the call gives.
    pub(super) fn async_start(&mut self) {
        let promise = self.new_promise();
        let data = GeneratorData {
            state: GeneratorState::Executing,
            brand: Brand::AsyncFunction,
            frame: None,
            promise,
            queue: VecDeque::new(),
        };
        let class = Class::Generator(Box::new(data));
        let state = self.alloc_object(&Value::NULL, Vec::new(), Vec::new(), class);
        self.frames
            .last_mut()
            .expect("a frame is running")
            .generator = state.into();
    }

    /// The promise of an async function's call, or `undefined` for a generator.
    pub(super) fn generator_promise(&mut self, generator: &Value) -> Value {
        self.generator_data(generator).promise.clone()
    }

    fn generator_data<'a>(&'a mut self, generator: &'a Value) -> &'a mut GeneratorData {
        let object = self.heap.payload_mut::<JsObject>(generator);
        match object.map(JsObject::class_mut) {
            Some(Class::Generator(data)) => data,
            _ => unreachable!("a generator object"),
        }
    }

    /// Moves the running frame, a generator's, into its generator object, suspended at
    /// `pc` and now in `state`. Returns the frame.
    pub(super) fn suspend(
        &mut self,
        pc: usize,
        resume: Option<u32>,
        state: GeneratorState,
    ) -> Frame {
        let mut frame = self.frames.pop().expect("a frame is running");
        self.realm = frame.caller_realm.take();
        let generator = std::mem::replace(&mut frame.generator, Value::UNDEFINED);
        let saved = self.generator_data(&generator).frame.take();
        let mut saved = saved.unwrap_or_else(|| {
            Box::new(SavedFrame {
                code: None,
                function: Value::UNDEFINED,
                this: Value::UNDEFINED,
                new_target: Value::UNDEFINED,
                argc: 0,
                pc: 0,
                resume: None,
                slots: Vec::new(),
            })
        });
        saved.slots.extend(self.stack.drain(frame.base..));
        saved.code = Some(frame.code.clone());
        saved.function = frame.function.clone();
        saved.this = frame.this.clone();
        saved.new_target = frame.new_target.clone();
        saved.argc = frame.argc;
        saved.pc = pc;
        saved.resume = resume;
        let data = self.generator_data(&generator);
        data.frame = Some(saved);
        data.state = state;
        let object = generator.to_ref::<JsObject>().expect("a generator object");
        self.heap.reaccount(&object);
        frame
    }

    /// The state of `value`, a generator object of `brand`, or `None` when it is none.
    pub(crate) fn generator_state(&self, value: &Value, brand: Brand) -> Option<GeneratorState> {
        match self.heap.payload::<JsObject>(value).map(JsObject::class) {
            Some(Class::Generator(data)) if data.brand == brand => Some(data.state),
            _ => None,
        }
    }

    /// Whether `generator` holds its suspended frame.
    pub(crate) fn saved(&mut self, generator: &Value) -> bool {
        self.generator_data(generator).frame.is_some()
    }

    pub(crate) fn set_generator_state(&mut self, generator: &Value, state: GeneratorState) {
        self.generator_data(generator).state = state;
    }

    /// Marks the generator completed and lets its frame go.
    pub(crate) fn complete_generator(&mut self, generator: &Value) {
        let data = self.generator_data(generator);
        data.state = GeneratorState::Completed;
        data.frame = None;
        let object = generator.to_ref::<JsObject>().expect("a generator object");
        self.heap.reaccount(&object);
    }

    /// Runs the suspended generator `generator` from where it is, with `sent` and `how`
    /// for the `yield` it waits at, until it suspends again or ends.
    pub(crate) fn resume(
        &mut self,
        generator: &Value,
        how: Resume,
        sent: Value,
    ) -> Result<Resumed, Exception> {
        if self.reentries == MAX_REENTRIES {
            return Err(self.range_error("Maximum call stack size exceeded"));
        }
        self.charge(1)?;
        let Some(mut saved) = self.generator_data(generator).frame.take() else {
            return Err(self.type_error("the generator is not suspended"));
        };
        let base = self.stack.len();
        if base + saved.slots.len() > self.stack_limit() {
            self.generator_data(generator).frame = Some(saved);
            return Err(self.range_error("Maximum call stack size exceeded"));
        }
        // The frame moves back onto the stack: a unit for each 64 of its slots.
        if let Err(exception) = self.charge(saved.slots.len() as u64 / SLOTS_PER_UNIT) {
            self.generator_data(generator).frame = Some(saved);
            return Err(exception);
        }
        self.stack.append(&mut saved.slots);
        if let Some(register) = saved.resume {
            let register = base + register as usize;
            self.stack[register] = sent;
            self.stack[register + 1] = Value::int32(how as i32);
        }
        let function = std::mem::replace(&mut saved.function, Value::UNDEFINED);
        let realm = self.function(&function).expect("a closure").realm.clone();
        let frame = Frame {
            code: saved.code.take().expect("a saved frame has its code"),
            function,
            this: std::mem::replace(&mut saved.this, Value::UNDEFINED),
            new_target: std::mem::replace(&mut saved.new_target, Value::UNDEFINED),
            base,
            pc: saved.pc,
            result: 0,
            argc: saved.argc,
            construct: false,
            caller_realm: None,
            generator: generator.clone(),
        };
        let data = self.generator_data(generator);
        data.state = GeneratorState::Executing;
        data.frame = Some(saved);

        // The frame that waits for this is in the middle of an instruction.
        let waiting = self.pc;
        if let Some(frame) = self.frames.last_mut() {
            frame.pc = waiting;
        }
        self.reentries += 1;
        let caller_realm = self.realm.replace(realm);
        self.frames.push(Frame {
            caller_realm,
            ..frame
        });
        let completion = self.run();
        self.reentries -= 1;
        self.pc = waiting;
        let completion = self.settle(completion);
        let state = self.generator_data(generator).state;
        let suspended = matches!(
            state,
            GeneratorState::SuspendedYield | GeneratorState::Awaiting
        );
        if !suspended {
            // An async generator that ended has settled its state itself.
            match state {
                GeneratorState::Executing => self.complete_generator(generator),
                _ => self.drop_frame(generator),
            }
        }
        match completion {
            Ok(value) if suspended => Ok(Resumed::Yielded(value)),
            Ok(value) => Ok(Resumed::Returned(value)),
            Err(exception) => Err(exception),
        }
    }

    fn drop_frame(&mut self, generator: &Value) {
        self.generator_data(generator).frame = None;
        let object = generator.to_ref::<JsObject>().expect("a generator object");
        self.heap.reaccount(&object);
    }

    // Async generators, as ECMA-262 §27.6.3 has them.

    /// AsyncGeneratorEnqueue.
    pub(crate) fn enqueue_request(
        &mut self,
        generator: &Value,
        how: Resume,
        value: Value,
        capability: Capability,
    ) {
        let request = Request {
            how,
            value,
            capability,
        };
        self.generator_data(generator).queue.push_back(request);
        let object = generator.to_ref::<JsObject>().expect("a generator object");
        self.heap.reaccount(&object);
    }

    /// How the oldest request asks the generator to go on, if there is one.
    pub(super) fn front_request(&mut self, generator: &Value) -> Option<(Resume, Value)> {
        let front = self.generator_data(generator).queue.front();
        front.map(|request| (request.how, request.value.clone()))
    }

    /// AsyncGeneratorCompleteStep: settles the oldest request's promise with an iterator
    /// result of `completion`'s value, or rejects it with what it threw.
    pub(crate) fn complete_step(
        &mut self,
        generator: &Value,
        completion: Result<Value, Value>,
        done: bool,
    ) -> Result<(), Exception> {
        let request = self.generator_data(generator).queue.pop_front();
        let request = request.expect("an async generator completes a request it has");
        let object = generator.to_ref::<JsObject>().expect("a generator object");
        self.heap.reaccount(&object);
        match completion {
            Ok(value) => {
                let result = self.iterator_result(value, done);
                self.capability_resolve(&request.capability, result)
            }
            Err(reason) => self.capability_reject(&request.capability, reason),
        }
    }

    /// What an async generator does when its body ends with `completion`: AsyncGeneratorStart's
    /// last steps.
    pub(super) fn async_generator_finish(
        &mut self,
        generator: &Value,
        completion: Result<Value, Value>,
    ) -> Result<(), Exception> {
        self.set_generator_state(generator, GeneratorState::Draining);
        self.complete_step(generator, completion, true)?;
        self.drain_queue(generator)
    }

    /// AsyncGeneratorDrainQueue: settles what is asked of a generator that ended.
    pub(crate) fn drain_queue(&mut self, generator: &Value) -> Result<(), Exception> {
        loop {
            let Some((how, value)) = self.front_request(generator) else {
                self.set_generator_state(generator, GeneratorState::Completed);
                return Ok(());
            };
            match how {
                Resume::Return => return self.await_return(generator),
                Resume::Throw => self.complete_step(generator, Err(value), true)?,
                Resume::Next => self.complete_step(generator, Ok(Value::UNDEFINED), true)?,
            }
        }
    }

    /// AsyncGeneratorAwaitReturn: the value of the oldest request, a `return`, awaited.
    pub(crate) fn await_return(&mut self, generator: &Value) -> Result<(), Exception> {
        let (_, value) = self.front_request(generator).expect("a return request");
        let constructor = self.intrinsic(Intrinsic::Promise);
        let promise = match self.promise_resolve(&constructor, value) {
            Ok(promise) => promise,
            Err(exception) if exception.terminated.is_none() => {
                self.complete_step(generator, Err(exception.value), true)?;
                return self.drain_queue(generator);
            }
            Err(exception) => return Err(exception),
        };
        let handler = Handler::AwaitReturn(generator.clone());
        self.perform_then(&promise, handler.clone(), handler, None);
        Ok(())
    }

    /// The end of what AsyncGeneratorAwaitReturn awaits.
    pub(crate) fn async_generator_return_settled(
        &mut self,
        generator: &Value,
        rejected: bool,
        value: Value,
    ) -> Result<(), Exception> {
        let completion = if rejected { Err(value) } else { Ok(value) };
        self.complete_step(generator, completion, true)?;
        self.drain_queue(generator)
    }

    /// A step of `yield*` with the iterator record at `record` on the value stack, after
    /// the generator was resumed with `sent` and `how` (as the `yield` registers hold them):
    /// the inner iterator's result to yield as it is; or with `Some(0)` its value once it is
    /// done, the value of the `yield*`; or with `Some(1)` the value the generator returns.
    /// Each step is a unit of fuel.
    pub(super) fn yield_star(
        &mut self,
        record: usize,
        sent: Value,
        how: Option<i32>,
    ) -> Result<(Value, Option<usize>), Exception> {
        self.charge(1)?;
        let (iterator, next) = (self.stack[record].clone(), self.stack[record + 1].clone());
        let result = match how {
            Some(1) => {
                let name = self.word("throw");
                let Some(throw) = self.get_method(&iterator, name.atom())? else {
                    // The protocol is broken: the inner iterator is closed first.
                    self.iterator_close(&iterator)?;
                    let message = "the iterator yield* delegates to has no throw method";
                    return Err(self.type_error(message));
                };
                self.delegate(&throw, &iterator, sent)?
            }
            Some(2) => {
                let name = self.word("return");
                let Some(method) = self.get_method(&iterator, name.atom())? else {
                    return Ok((sent, Some(1)));
                };
                let result = self.delegate(&method, &iterator, sent)?;
                if !result.is::<JsObject>() {
                    return Err(self.type_error("the iterator's result is not an object"));
                }
                if self.iterator_complete(&result)? {
                    return Ok((self.get_v(&result, Atom::VALUE)?, Some(1)));
                }
                return Ok((result, None));
            }
            _ => self.delegate(&next, &iterator, sent)?,
        };
        if !result.is::<JsObject>() {
            return Err(self.type_error("the iterator's result is not an object"));
        }
        if self.iterator_complete(&result)? {
            return Ok((self.get_v(&result, Atom::VALUE)?, Some(0)));
        }
        Ok((result, None))
    }

    /// Calls `method` of the iterator `yield*` delegates to, or resumes it directly when it
    /// is a generator and `method` its prototype's.
    fn delegate(&mut self, method: &Value, iterator: &Value, sent: Value) -> Completion {
        match self.delegated(method, iterator, sent.clone()) {
            Some(completion) => completion,
            None => self.call(method, iterator, &[sent]),
        }
    }
}

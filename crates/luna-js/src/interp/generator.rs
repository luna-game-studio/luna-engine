//! Generators: a generator's frame runs on the value stack while it runs, and is moved into
//! the generator object when it suspends, so that a suspended generator holds no Rust
//! stack and is an ordinary cell under the cycle pass.

use super::{Frame, Step};
use crate::atom::Atom;
use crate::bytecode::Code;
use crate::heap::{Ref, Tracer, Value};
use crate::limits::MAX_REENTRIES;
use crate::object::{Class, JsObject};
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
}

/// A generator object's state.
pub struct GeneratorData {
    pub(crate) state: GeneratorState,
    /// The frame, while the generator is suspended; while it runs the box stays, empty, so
    /// that the next suspension reuses its room.
    frame: Option<Box<SavedFrame>>,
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
    }

    /// The accounted size beyond the object's: the room of the saved frame.
    pub(crate) fn accounted(&self) -> u64 {
        let frame = self.frame.as_ref();
        16 + frame.map_or(0, |frame| 80 + 8 * frame.slots.capacity() as u64)
    }
}

/// How a generator is resumed.
#[derive(Clone, Copy, PartialEq, Eq)]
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
    /// The generator of a generator function's running frame, whose prototype is the
    /// function's `prototype`, or `%GeneratorPrototype%` of its realm when that is no
    /// object.
    pub(super) fn initial_yield(&mut self) -> Result<Step, Exception> {
        let function = self.frame().function.clone();
        let prototype = self.get_v(&function, Atom::PROTOTYPE)?;
        let proto = match prototype.is::<JsObject>() {
            true => prototype,
            false => {
                let realm = self.function(&function).expect("a closure").realm.clone();
                self.heap
                    .get(&realm)
                    .intrinsic(Intrinsic::GeneratorPrototype)
            }
        };
        let data = GeneratorData {
            state: GeneratorState::SuspendedStart,
            frame: None,
        };
        let class = Class::Generator(Box::new(data));
        let generator: Value = self
            .alloc_object(&proto, Vec::new(), Vec::new(), class)
            .into();
        self.frames
            .last_mut()
            .expect("a frame is running")
            .generator = generator.clone();
        Ok(Step::Suspend(generator, None))
    }

    fn generator_data<'a>(&'a mut self, generator: &'a Value) -> &'a mut GeneratorData {
        let object = self.heap.payload_mut::<JsObject>(generator);
        match object.map(JsObject::class_mut) {
            Some(Class::Generator(data)) => data,
            _ => unreachable!("a generator object"),
        }
    }

    /// Moves the running frame, a generator's, into its generator object, suspended at
    /// `pc`. Returns the frame.
    pub(super) fn suspend(&mut self, pc: usize, resume: Option<u32>) -> Frame {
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
        if resume.is_some() {
            data.state = GeneratorState::SuspendedYield;
        }
        let object = generator.to_ref::<JsObject>().expect("a generator object");
        self.heap.reaccount(&object);
        frame
    }

    /// The state of `value`, a generator object, or `None` when it is no generator.
    pub(crate) fn generator_state(&self, value: &Value) -> Option<GeneratorState> {
        match self.heap.payload::<JsObject>(value).map(JsObject::class) {
            Some(Class::Generator(data)) => Some(data.state),
            _ => None,
        }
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
        let mut saved = self
            .generator_data(generator)
            .frame
            .take()
            .expect("a suspended generator has its frame");
        let base = self.stack.len();
        if base + saved.slots.len() > self.stack_limit() {
            self.generator_data(generator).frame = Some(saved);
            return Err(self.range_error("Maximum call stack size exceeded"));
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
        let suspended = self.generator_state(generator) == Some(GeneratorState::SuspendedYield);
        match completion {
            Ok(value) if suspended => Ok(Resumed::Yielded(value)),
            Ok(value) => {
                self.complete_generator(generator);
                Ok(Resumed::Returned(value))
            }
            Err(exception) => {
                self.complete_generator(generator);
                Err(exception)
            }
        }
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
                self.call(&throw, &iterator, &[sent])?
            }
            Some(2) => {
                let name = self.word("return");
                let Some(method) = self.get_method(&iterator, name.atom())? else {
                    return Ok((sent, Some(1)));
                };
                let result = self.call(&method, &iterator, &[sent])?;
                if !result.is::<JsObject>() {
                    return Err(self.type_error("the iterator's result is not an object"));
                }
                if self.iterator_complete(&result)? {
                    return Ok((self.get_v(&result, Atom::VALUE)?, Some(1)));
                }
                return Ok((result, None));
            }
            _ => self.call(&next, &iterator, &[sent])?,
        };
        if !result.is::<JsObject>() {
            return Err(self.type_error("the iterator's result is not an object"));
        }
        if self.iterator_complete(&result)? {
            return Ok((self.get_v(&result, Atom::VALUE)?, Some(0)));
        }
        Ok((result, None))
    }
}

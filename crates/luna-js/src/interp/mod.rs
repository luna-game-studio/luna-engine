//! The interpreter: one loop over the instructions of the frame that is running. A frame's
//! registers are a window of the runtime's value stack.

#![forbid(unsafe_code)]

mod bigint;
mod class;
mod convert;
mod for_in;
pub(crate) mod generator;
mod iterate;
mod literals;

use luna_js_num::{to_int32, to_uint32};

use crate::atom::{Atom, Key, Name};
use crate::bytecode::{Code, CodeKind, Fused, Insn, Op};
use crate::heap::{Accounted, Copier, Kind, Ref, References, Trace, Tracer, Value};
use crate::limits::{
    BYTES_PER_UNIT, MAX_ARGUMENTS, MAX_REENTRIES, REENTRY_SLOTS, STACK_FRAMES, STACK_NAME_LENGTH,
};
use crate::object::{
    Callee, Class, Completion, Descriptor, Flags, Function, FunctionKind, JsObject, PrivateKind,
    length_value,
};
use crate::realm::{Intrinsic, Realm};
use crate::runtime::{Exception, Position, Room, Runtime};
use crate::shape::Prop;
use crate::string::{JsString, STRING_SIZE};
use generator::GeneratorState;

pub(crate) use convert::shown;
pub use convert::{Hint, is_white_space, number_to_string, string_to_number};

/// A variable reference: the cell a binding lives in once a closure captures it, shared by
/// the frame that declares it and the closures.
pub struct VarRef(pub Value);

impl Accounted for VarRef {
    const SIZE: u64 = 40;
}

impl Trace for VarRef {
    type Holds = References;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.0);
    }

    const COPIES: bool = true;

    fn copy(&self, copier: &mut Copier<'_>) -> VarRef {
        VarRef(copier.value(&self.0))
    }
}

/// A call in progress.
pub(crate) struct Frame {
    pub(crate) code: Ref<Code>,
    /// The function that is running; `undefined` for a script.
    pub(crate) function: Value,
    pub(crate) this: Value,
    pub(crate) new_target: Value,
    /// Where on the value stack the frame's first register is.
    pub(crate) base: usize,
    /// Where the instruction to run next is, while the frame waits for a call it made.
    pub(crate) pc: usize,
    /// Where on the value stack the caller wants the result.
    pub(crate) result: usize,
    /// How many arguments the call passed. When the code keeps them all, they follow the
    /// frame's registers on the value stack.
    pub(crate) argc: u32,
    /// Whether `new` made the call: a result that is not an object is replaced by `this`.
    pub(crate) construct: bool,
    /// The realm that was current before the call.
    pub(crate) caller_realm: Option<Ref<Realm>>,
    /// The generator object whose frame this is, or `undefined`.
    pub(crate) generator: Value,
}

/// `a === b` when it costs no fuel: of two values neither of which is a number, unless
/// both are BigInts, or both strings of a length a comparison charges for.
#[inline(always)]
fn strictly_equal_quick(a: &Value, b: &Value) -> Option<bool> {
    if a.bits() == b.bits() {
        // A number is not the same value as itself only when it is NaN.
        return Some(a.as_double().is_none_or(|double| !double.is_nan()));
    }
    match (a.kind(), b.kind()) {
        (Some(Kind::String), Some(Kind::String)) => {
            let (a, b) = (JsString::from_value(a)?, JsString::from_value(b)?);
            (a.comparison_units(&b, false) == 0).then(|| a == b)
        }
        (Some(Kind::BigInt), Some(Kind::BigInt)) => None,
        // Numbers of different bits may be equal: an int32 and a double, 0 and -0.
        _ if a.as_number().is_some() && b.as_number().is_some() => None,
        _ => Some(false),
    }
}

/// What a fast instruction gives for "the running frame changed".
const SWITCHED: usize = usize::MAX;

/// What an instruction leaves the loop to do.
enum Step {
    /// The next instruction.
    Next,
    /// The instruction at this offset.
    Goto(usize),
    /// Another frame is the running one now.
    Enter,
    /// The running frame returns this.
    Return(Value),
    /// The running frame, a generator's, suspends in this state and gives this to its
    /// caller; once resumed, the `yield` or `await` at this register receives the value
    /// sent in.
    Suspend(Value, Option<u32>, GeneratorState),
}

/// Where a call's arguments are.
pub(crate) enum Args<'a> {
    /// On the value stack: the first one's index, and how many.
    Stack(usize, usize),
    Slice(&'a [Value]),
}

impl Runtime {
    /// Pushes the frame of a call of the closure `function`, whose result goes to the value
    /// stack at `result`. Nothing is pushed when it fails.
    pub(crate) fn enter_closure(
        &mut self,
        function: &Value,
        this: Value,
        new_target: Value,
        args: Args<'_>,
        result: usize,
        construct: bool,
    ) -> Result<(), Exception> {
        let callee = self.function(function).expect("a closure");
        let FunctionKind::Closure {
            code,
            this: kept_this,
            new_target: kept_target,
            ..
        } = &callee.kind
        else {
            unreachable!("a closure");
        };
        let (code, realm) = (code.clone(), callee.realm.clone());
        if code.kind.is_class_constructor() && !construct {
            let message = format!(
                "the class constructor {} cannot be called without 'new'",
                crate::testing::text(&code.name)
            );
            // An error of the constructor's realm.
            let outer = self.enter(&realm);
            let error = self.type_error(&message);
            self.leave(outer);
            return Err(error);
        }
        let (this, new_target) = match code.kind {
            kind if kind.is_arrow() => (kept_this.clone(), kept_target.clone()),
            _ if code.strict || this.is::<JsObject>() => (this, new_target),
            // Sloppy code never sees a `this` that is not an object.
            _ if this.is_undefined() || this.is_null() => {
                (self.heap.get(&realm).global_this(), new_target)
            }
            _ => (self.to_object(&this)?.into(), new_target),
        };
        let count = match args {
            Args::Stack(_, count) => count,
            Args::Slice(args) => args.len(),
        };
        let (base, registers) = (self.stack.len(), code.registers as usize);
        let kept = if code.all_args { count } else { 0 };
        let top = base + registers + kept;
        if top > self.stack_limit() {
            return Err(self.stack_overflow());
        }
        self.stack.resize(top, Value::UNDEFINED);
        let params = code.params as usize;
        for index in 0..count {
            let arg = match args {
                Args::Stack(first, _) => self.stack[first + index].clone(),
                Args::Slice(args) => args[index].clone(),
            };
            if kept != 0 {
                self.stack[base + registers + index] = arg.clone();
            }
            if index < params {
                self.stack[base + index] = arg;
            }
        }
        let caller_realm = self.realm.replace(realm);
        self.frames.push(Frame {
            code,
            function: function.clone(),
            this,
            new_target,
            base,
            pc: 0,
            result,
            argc: count as u32,
            construct,
            caller_realm,
            generator: Value::UNDEFINED,
        });
        Ok(())
    }

    /// How many slots the frames may take: the stack's, but for those of the open
    /// re-entries.
    fn stack_limit(&self) -> usize {
        let reserved = self.reentries as usize * REENTRY_SLOTS as usize;
        self.stack_slots.saturating_sub(reserved)
    }

    /// Runs a call of the closure `function` that native code makes, to its end.
    pub(crate) fn run_closure(
        &mut self,
        function: &Value,
        this: Value,
        new_target: Value,
        args: &[Value],
        construct: bool,
    ) -> Completion {
        if self.reentries == MAX_REENTRIES {
            return Err(self.stack_overflow());
        }
        self.charge(1)?;
        // The frame that waits for this call is in the middle of an instruction.
        let waiting = self.pc;
        if let Some(frame) = self.frames.last_mut() {
            frame.pc = waiting;
        }
        self.reentries += 1;
        let native = std::mem::replace(&mut self.in_native, false);
        let args = Args::Slice(args);
        if let Err(thrown) = self.enter_closure(function, this, new_target, args, 0, construct) {
            (self.reentries, self.in_native) = (self.reentries - 1, native);
            return Err(thrown);
        }
        let completion = self.run();
        (self.reentries, self.in_native) = (self.reentries - 1, native);
        self.pc = waiting;
        self.settle(completion)
    }

    /// The arguments the running frame was called with, when its code keeps them all.
    fn arguments(&self) -> &[Value] {
        let frame = self.frame();
        let first = frame.base + frame.code.registers as usize;
        &self.stack[first..first + frame.argc as usize]
    }

    /// The `arguments` object of the running frame. With `cells`, the index on the value
    /// stack of the first parameter's variable reference, the element of each parameter
    /// an argument was passed for is that parameter's binding.
    fn arguments_object(&mut self, cells: Option<usize>) -> Result<Value, Exception> {
        let frame = self.frame();
        let (callee, params) = (frame.function.clone(), frame.code.params as usize);
        let args = self.arguments().to_vec();
        let hidden = Flags::WRITABLE.with(Flags::CONFIGURABLE);
        let (mut props, mut slots) = (Vec::new(), Vec::new());
        for (index, arg) in args.iter().enumerate() {
            let key = Name::index(index as u32).expect("fewer arguments than the stack has slots");
            let (flags, slot) = match cells {
                Some(first) if index < params => (
                    Flags::ALL.with(Flags::VARREF),
                    self.stack[first + index].clone(),
                ),
                _ => (Flags::ALL, arg.clone()),
            };
            props.push(Prop { key, flags });
            slots.push(slot);
        }
        props.push(Prop {
            key: Name::fixed(Atom::LENGTH),
            flags: hidden,
        });
        slots.push(length_value(args.len() as u32));
        let proto = self.intrinsic(Intrinsic::ObjectPrototype);
        let object = self.alloc_object(&proto, props, slots, Class::Arguments);
        let values = self.intrinsic(Intrinsic::ArrayPrototypeValues);
        let iterator = Descriptor::data(values, hidden);
        self.define_own_property(&object, &Name::fixed(Atom::SYMBOL_ITERATOR), &iterator)?;
        // Sloppy code reads its function there; other code may not ask.
        let callee = match cells {
            Some(_) => Descriptor::data(callee, hidden),
            None => {
                let thrower = self.intrinsic(Intrinsic::ThrowTypeError);
                Descriptor::accessor(thrower.clone(), thrower, Flags::NONE)
            }
        };
        self.define_own_property(&object, &Name::fixed(Atom::CALLEE), &callee)?;
        Ok(object.into())
    }

    /// Pushes a frame for `code` whose registers start at the top of the value stack.
    pub(crate) fn push_frame(
        &mut self,
        code: Ref<Code>,
        mut frame: Frame,
        extra: usize,
    ) -> Result<(), Exception> {
        let base = self.stack.len();
        let top = base + code.registers as usize + extra;
        if top > self.stack_limit() {
            return Err(self.stack_overflow());
        }
        self.stack.resize(top, Value::UNDEFINED);
        (frame.base, frame.code) = (base, code);
        self.frames.push(frame);
        Ok(())
    }

    fn pop_frame(&mut self) -> Frame {
        let mut frame = self.frames.pop().expect("a frame is running");
        self.stack.truncate(frame.base);
        self.realm = frame.caller_realm.take();
        frame
    }

    fn frame(&self) -> &Frame {
        self.frames.last().expect("a frame is running")
    }

    /// Where in its source the running frame's instruction at `pc` comes from.
    fn position(&self, pc: usize) -> Position {
        let code = &self.frame().code;
        let (line, column) = code.source.position(code.offset_at(code.start_of(pc)));
        Position {
            source: code.source.name.clone(),
            line,
            column,
        }
    }

    /// The call stack as an error's `stack` has it: a line for each frame, the innermost
    /// first, with the function's name and the place it is at.
    pub(crate) fn stack_trace(&mut self) -> Option<crate::string::JsString> {
        use std::fmt::Write as _;
        let mut lines = String::new();
        let innermost = self.frames.len().saturating_sub(1);
        let frames = self.frames.iter().enumerate().rev().take(STACK_FRAMES);
        for (index, frame) in frames {
            let code = &frame.code;
            // Where the frame goes on is just after the instruction it is in.
            let after = if index == innermost {
                self.pc
            } else {
                frame.pc
            };
            let offset = code.offset_at(code.start_of(after.saturating_sub(1)));
            let (line, column) = code.source.position(offset);
            let name = match code.kind {
                CodeKind::Script => "<script>".to_string(),
                _ if code.name.is_empty() => "<anonymous>".to_string(),
                _ => {
                    let units: Vec<u16> = code.name.units().take(STACK_NAME_LENGTH).collect();
                    let mut name = String::from_utf16_lossy(&units);
                    if code.name.len() > STACK_NAME_LENGTH {
                        name.push_str("...");
                    }
                    name
                }
            };
            let source = &code.source.name;
            let _ = writeln!(lines, "    at {name} ({source}:{line}:{column})");
        }
        // A unit a frame and for each 64 bytes, charged with the next charge.
        let frames = self.frames.len().min(STACK_FRAMES) as u64;
        self.owed += frames + lines.len() as u64 / BYTES_PER_UNIT;
        // Out of room, the error has no stack, and the next charge ends the call.
        if !self.fits(STRING_SIZE + 2 * lines.len() as u64) {
            self.out_of_room = true;
            return None;
        }
        Some(self.string(&lines))
    }

    /// Runs the frame on top of the frame stack until it returns or throws.
    pub(crate) fn run(&mut self) -> Completion {
        let entry = self.frames.len();
        let running = |rt: &Runtime| {
            let frame = rt.frame();
            (frame.code.clone(), frame.base, frame.pc)
        };
        let (mut code, mut base, mut pc) = running(self);
        loop {
            let at = pc;
            let insn = code.insns[at];
            #[cfg(feature = "profile-pairs")]
            crate::testing::note_pair(insn.op);
            let fast = match self.ic.fast {
                true => self.fast(&insn, &code, base, at, entry),
                false => None,
            };
            let mut step = match fast {
                // A fast instruction allocates nothing and charges only what it can pay at
                // once, so it leaves nothing owed but a weak reference's death, which the
                // next charge sees.
                Some(SWITCHED) => {
                    (code, base, pc) = running(self);
                    continue;
                }
                Some(next) => {
                    pc = next;
                    continue;
                }
                None => {
                    pc = at + 1;
                    self.pc = pc;
                    self.step(insn.op, &insn.a, &code, base, pc)
                }
            };
            if let Ok(Step::Goto(target)) = step
                && target <= at
            {
                // A loop went round.
                step = self.charge(1).map(|()| Step::Goto(target));
            } else if let Ok(Step::Suspend(..)) = step {
                // The instruction paid for the move before it did anything; what it owes,
                // or a cap it passed, ends the call at the next charge, once the frame is
                // saved where its promise's reactions will look for it.
            } else if step.is_ok() && self.owes() {
                // What the instruction owes is paid before the next one runs.
                step = self.charge(0).and(step);
            }
            match step {
                Ok(Step::Next) => {}
                Ok(Step::Goto(target)) => pc = target,
                Ok(Step::Enter) => (code, base, pc) = running(self),
                Ok(Step::Return(value)) => {
                    let returned = self.returned(value);
                    let frame = self.pop_frame();
                    match returned {
                        Ok(value) if self.frames.len() < entry => return Ok(value),
                        Ok(value) => self.stack[frame.result] = value,
                        // What a constructor's result throws, its caller's call throws.
                        Err(exception) if self.frames.len() < entry => return Err(exception),
                        Err(exception) => {
                            let thrower = self.frame().pc - 1;
                            if let Some((value, result)) = self.unwind(exception, thrower, entry)? {
                                if self.frames.len() < entry {
                                    return Ok(value);
                                }
                                self.stack[result] = value;
                            }
                        }
                    }
                    (code, base, pc) = running(self);
                }
                Ok(Step::Suspend(value, resume, state)) => {
                    let frame = self.suspend(pc, resume, state);
                    if self.frames.len() < entry {
                        return Ok(value);
                    }
                    self.stack[frame.result] = value;
                    (code, base, pc) = running(self);
                }
                Err(mut exception) => {
                    if exception.at.is_none() {
                        exception.at = Some(Box::new(self.position(at)));
                    }
                    if let Some((value, result)) = self.unwind(exception, at, entry)? {
                        if self.frames.len() < entry {
                            return Ok(value);
                        }
                        self.stack[result] = value;
                    }
                    (code, base, pc) = running(self);
                }
            }
        }
    }

    /// Gives `exception` to the innermost handler around the instruction at `thrower` of
    /// the running frame, or around the call each caller is waiting for; frames without one
    /// are left. An async function's frame without one rejects its promise, an async
    /// generator's its request, and returns: what it returns, with where its caller wants
    /// it. Fails with the exception when it leaves the frames this run entered.
    fn unwind(
        &mut self,
        mut exception: Exception,
        mut thrower: usize,
        entry: usize,
    ) -> Result<Option<(Value, usize)>, Exception> {
        loop {
            let frame = self.frames.last_mut().expect("a frame is running");
            let handler = frame.code.handler_at(frame.code.start_of(thrower));
            if let Some(handler) = handler.filter(|_| exception.terminated.is_none()) {
                frame.pc = frame.code.index_of(handler.target);
                let register = frame.base + handler.register as usize;
                self.caught = exception.at.map(|at| (exception.value.bits(), at));
                self.stack[register] = exception.value;
                return Ok(None);
            }
            let settles = frame.code.kind.is_async() || frame.code.kind == CodeKind::AsyncGenerator;
            if settles && !frame.generator.is_undefined() && exception.terminated.is_none() {
                match self.async_threw(exception.value.clone()) {
                    Ok(value) => {
                        let frame = self.pop_frame();
                        return Ok(Some((value, frame.result)));
                    }
                    Err(other) => {
                        exception = other;
                        continue;
                    }
                }
            }
            self.pop_frame();
            if self.frames.len() < entry {
                return Err(exception);
            }
            thrower = self.frame().pc - 1;
        }
    }

    /// What the running frame's call gives for `value`, its returned value: an async
    /// function's call its promise, which it resolves with the value; an async generator
    /// settles its request; and see [`Runtime::constructed`].
    fn returned(&mut self, value: Value) -> Completion {
        let frame = self.frame();
        let (kind, generator) = (frame.code.kind, frame.generator.clone());
        match kind {
            kind if kind.is_async() => {
                let promise = self.generator_promise(&generator);
                self.resolve_promise(&promise, value)?;
                Ok(promise)
            }
            CodeKind::AsyncGenerator => {
                self.async_generator_finish(&generator, Ok(value))?;
                Ok(Value::UNDEFINED)
            }
            _ => self.constructed(value),
        }
    }

    /// What the running frame, an async function's or an async generator's, does with
    /// `reason`, which it throws: as [`Runtime::returned`], rejected.
    fn async_threw(&mut self, reason: Value) -> Completion {
        let generator = self.frame().generator.clone();
        match self.frame().code.kind {
            CodeKind::AsyncGenerator => {
                self.async_generator_finish(&generator, Err(reason))?;
                Ok(Value::UNDEFINED)
            }
            _ => {
                let promise = self.generator_promise(&generator);
                self.reject_promise(&promise, reason);
                Ok(promise)
            }
        }
    }

    /// What the running frame's call gives for `value`, its returned value: for `new`, an
    /// object or else `this`. A derived class's constructor has its `this` in the variable
    /// reference in the register after its parameters, which `super()` must have bound, and
    /// may return no value other than an object or `undefined`.
    fn constructed(&mut self, value: Value) -> Completion {
        let frame = self.frame();
        if !frame.construct || value.is::<JsObject>() {
            return Ok(value);
        }
        if frame.code.kind != CodeKind::DerivedConstructor {
            return Ok(frame.this.clone());
        }
        // The errors are of the caller's realm: the call has ended.
        let caller = frame.caller_realm.clone();
        let in_caller = |rt: &mut Runtime, error: fn(&mut Runtime, &str) -> Exception, message| {
            let outer = caller.as_ref().map(|realm| rt.enter(realm));
            let error = error(rt, message);
            if let Some(outer) = outer {
                rt.leave(outer);
            }
            error
        };
        if !value.is_undefined() {
            let message = "a derived class's constructor may return only an object or undefined";
            return Err(in_caller(self, Runtime::type_error, message));
        }
        let cell = self.stack[frame.base + frame.code.params as usize].clone();
        let this = self.load_ref(&cell, None)?;
        if this.is_uninitialized() {
            let message = "a derived class's constructor returned before calling super()";
            return Err(in_caller(self, Runtime::reference_error, message));
        }
        Ok(this)
    }

    /// The value a property key is: what `ToPropertyKey` leaves in a register.
    pub(crate) fn key_value(&self, key: &Name) -> Value {
        match self.atoms.key(key.atom()) {
            Key::Index(index) => length_value(index),
            Key::String(string) => string.clone().into(),
            Key::Symbol(_) => {
                let symbol = self.atoms.as_symbol(key.atom());
                symbol.expect("the key is a symbol").into()
            }
        }
    }

    fn not_defined(&mut self, name: &Name) -> Exception {
        let message = format!("{} is not defined", self.describe(name.atom()));
        self.reference_error(&message)
    }

    fn uninitialized(&mut self, name: &Name) -> Exception {
        let message = format!(
            "cannot access '{}' before initialization",
            self.describe(name.atom())
        );
        self.reference_error(&message)
    }

    /// What a variable reference holds; `name` is the binding's, for the error when it is
    /// not initialised.
    fn load_ref(&mut self, cell: &Value, name: Option<&Name>) -> Completion {
        let held = self
            .heap
            .payload::<VarRef>(cell)
            .expect("a variable reference")
            .0
            .clone();
        match name {
            Some(name) if held.is_uninitialized() => Err(self.uninitialized(name)),
            _ => Ok(held),
        }
    }

    fn store_ref(&mut self, cell: &Value, value: Value) {
        self.heap
            .payload_mut::<VarRef>(cell)
            .expect("a variable reference")
            .0 = value;
    }

    /// `object[key]` where the object is an array that keeps its elements dense and the
    /// key one of their indices.
    fn fast_element(&self, object: &Value, key: &Value) -> Option<Value> {
        let index = usize::try_from(key.as_int32()?).ok()?;
        let elements = self.heap.payload::<JsObject>(object)?.fast_elements()?;
        elements.get(index).cloned()
    }

    fn nullish_base(&mut self, base: &Value, key: &Value, doing: &str) -> Result<(), Exception> {
        if base.is_undefined() || base.is_null() {
            let message = format!("cannot {doing} property {} of {base:?}", self.show(key));
            return Err(self.type_error(&message));
        }
        Ok(())
    }

    /// Runs the instruction at `at` of the frame whose registers start at `base` when it is
    /// one of the most common and its operands are the common ones: numbers for an operator,
    /// a boolean for a branch, a cached global or property, a typed array's or a dense
    /// array's element. Gives where to go on, or `None` before it changes anything, and
    /// [`Runtime::step`] runs it. It throws nothing and calls nothing.
    #[inline(always)]
    fn fast(
        &mut self,
        insn: &Insn,
        code: &Code,
        base: usize,
        at: usize,
        entry: usize,
    ) -> Option<usize> {
        let a = &insn.a;
        let r = |operand: usize| base + a[operand] as usize;
        let next = at + 1;
        // A superinstruction's later parts run while each can; where one cannot, the
        // loop goes on at it.
        match insn.fused {
            Fused::None => {}
            Fused::CompareBranch => {
                let holds = self.compare(insn, code, base)?;
                return Some(self.branch(&code.insns[next], holds, next).unwrap_or(next));
            }
            Fused::IntCompareBranch => {
                self.stack[r(0)] = Value::int32(a[1].cast_signed());
                let Some(holds) = self.compare(&code.insns[next], code, base) else {
                    return Some(next);
                };
                let jump = next + 1;
                return Some(self.branch(&code.insns[jump], holds, jump).unwrap_or(jump));
            }
            Fused::GlobalElement => {
                let value = self.global_quick(code, a[2])?;
                self.stack[r(0)] = value;
                return Some(match self.read_element(&code.insns[next], base) {
                    Some(()) => next + 1,
                    None => next,
                });
            }
            Fused::ThisField => {
                let this = self.frame().this.clone();
                self.stack[r(0)] = this;
                let field = &code.insns[next];
                let object = base + field.a[1] as usize;
                return Some(match self.get_quick(code, field.a[3], field.a[2], object) {
                    Some(value) => {
                        self.stack[base + field.a[0] as usize] = value;
                        next + 1
                    }
                    None => next,
                });
            }
            Fused::MoveMove => {
                let value = self.stack[r(1)].clone();
                self.stack[r(0)] = value;
                let second = &code.insns[next].a;
                let value = self.stack[base + second[1] as usize].clone();
                self.stack[base + second[0] as usize] = value;
                return Some(next + 1);
            }
        }
        match insn.op {
            Op::Move => {
                let value = self.stack[r(1)].clone();
                self.stack[r(0)] = value;
            }
            Op::LoadInt => self.stack[r(0)] = Value::int32(a[1].cast_signed()),
            Op::LoadConst => self.stack[r(0)] = code.value(a[1]).clone(),
            Op::LoadUndefined => self.stack[r(0)] = Value::UNDEFINED,
            Op::LoadTrue => self.stack[r(0)] = Value::boolean(true),
            Op::LoadFalse => self.stack[r(0)] = Value::boolean(false),
            Op::LoadNull => self.stack[r(0)] = Value::NULL,
            Op::Jump => return self.go(a[0] as usize, at),
            Op::JumpIfTrue | Op::JumpIfFalse => {
                let on = self.stack[r(0)].as_boolean()?;
                return match on == (insn.op == Op::JumpIfTrue) {
                    true => self.go(a[1] as usize, at),
                    false => Some(next),
                };
            }
            Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Mod => {
                let (x, y) = (&self.stack[r(1)], &self.stack[r(2)]);
                let value = arithmetic(insn.op, x, y)?;
                self.note_operands(code, a[3], x, y);
                self.stack[r(0)] = value;
            }
            Op::Lt | Op::Le | Op::Gt | Op::Ge | Op::StrictEq | Op::StrictNe => {
                self.compare(insn, code, base)?;
            }
            Op::Inc | Op::Dec | Op::ToNumeric | Op::Neg => {
                let value = &self.stack[r(1)];
                let result = match (value.as_int32(), insn.op) {
                    (Some(int), Op::Inc) => int
                        .checked_add(1)
                        .map_or_else(|| Value::number(f64::from(int) + 1.0), Value::int32),
                    (Some(int), Op::Dec) => int
                        .checked_sub(1)
                        .map_or_else(|| Value::number(f64::from(int) - 1.0), Value::int32),
                    (Some(int), Op::Neg) if int != 0 && int != i32::MIN => Value::int32(-int),
                    (Some(_), Op::ToNumeric) => value.clone(),
                    _ => {
                        let number = value.as_double()?;
                        Value::number(match insn.op {
                            Op::Inc => number + 1.0,
                            Op::Dec => number - 1.0,
                            Op::Neg => -number,
                            _ => number,
                        })
                    }
                };
                self.stack[r(0)] = result;
            }
            Op::LoadThis => self.stack[r(0)] = self.frame().this.clone(),
            Op::LoadCallee => self.stack[r(0)] = self.frame().function.clone(),
            Op::LoadNewTarget => self.stack[r(0)] = self.frame().new_target.clone(),
            Op::Call => return self.call_quick(a, code, base, next),
            Op::Return => return self.return_quick(base + a[0] as usize, entry),
            Op::GetGlobal | Op::GetGlobalOrUndefined => {
                let value = self.global_quick(code, a[2])?;
                self.stack[r(0)] = value;
            }
            Op::GetField => {
                let value = self.get_quick(code, a[3], a[2], r(1))?;
                self.stack[r(0)] = value;
            }
            Op::SetField => {
                if !self.set_quick(code, a[3], r(0), r(2)) {
                    return None;
                }
            }
            Op::SetGlobal => {
                if !self.set_global_quick(code, a[2], r(1)) {
                    return None;
                }
            }
            Op::BitAnd | Op::BitOr | Op::BitXor | Op::Shl | Op::Shr => {
                let (x, y) = (&self.stack[r(1)], &self.stack[r(2)]);
                let (int_x, int_y) = (x.as_int32()?, y.as_int32()?);
                self.note_operands(code, a[3], x, y);
                self.stack[r(0)] = Value::int32(match insn.op {
                    Op::BitAnd => int_x & int_y,
                    Op::BitOr => int_x | int_y,
                    Op::BitXor => int_x ^ int_y,
                    Op::Shl => int_x.wrapping_shl(int_y.cast_unsigned()),
                    _ => int_x.wrapping_shr(int_y.cast_unsigned()),
                });
            }
            Op::GetElem => self.read_element(insn, base)?,
            Op::SetElem => {
                let (object, key) = (&self.stack[r(0)], &self.stack[r(1)]);
                let index = key.as_int32()?;
                let (object, value) = (object.clone(), self.stack[r(2)].clone());
                if !self.set_fast_element(&object, index, &value)
                    && !self.set_typed_element(&object, index, &value)
                {
                    return None;
                }
            }
            _ => return None,
        }
        Some(next)
    }

    /// The comparison `insn` of two Numbers, its result written: whether it holds.
    #[inline(always)]
    fn compare(&mut self, insn: &Insn, code: &Code, base: usize) -> Option<bool> {
        let a = &insn.a;
        let (x, y) = (
            &self.stack[base + a[1] as usize],
            &self.stack[base + a[2] as usize],
        );
        let holds = match (x.as_number(), y.as_number()) {
            (Some(x), Some(y)) => match insn.op {
                Op::Lt => x < y,
                Op::Le => x <= y,
                Op::Gt => x > y,
                Op::Ge => x >= y,
                Op::StrictEq => x == y,
                _ => x != y,
            },
            _ if matches!(insn.op, Op::StrictEq | Op::StrictNe) => {
                strictly_equal_quick(x, y)? == (insn.op == Op::StrictEq)
            }
            _ => return None,
        };
        self.note_operands(code, a[3], x, y);
        self.stack[base + a[0] as usize] = Value::boolean(holds);
        Some(holds)
    }

    /// Where the branch `insn`, at `at`, goes on the boolean `holds`; `None` when a jump back
    /// cannot charge its unit here.
    #[inline(always)]
    fn branch(&mut self, insn: &Insn, holds: bool, at: usize) -> Option<usize> {
        match holds == (insn.op == Op::JumpIfTrue) {
            true => self.go(insn.a[1] as usize, at),
            false => Some(at + 1),
        }
    }

    /// The element read `insn` of a dense array or a typed array at an int32 index.
    #[inline(always)]
    fn read_element(&mut self, insn: &Insn, base: usize) -> Option<()> {
        let a = &insn.a;
        let (object, key) = (
            &self.stack[base + a[1] as usize],
            &self.stack[base + a[2] as usize],
        );
        let index = key.as_int32()?;
        let value = match self.fast_element(object, key) {
            Some(value) => value,
            None => self.typed_element(object, index)?,
        };
        self.stack[base + a[0] as usize] = value;
        Some(())
    }

    /// `Call` of a closure that is neither a class's constructor nor sloppy code with a
    /// primitive `this`, whose frame fits and whose unit of fuel is all the charge does: the
    /// callee's frame becomes the running one, and [`SWITCHED`] says so. `None` sends the call
    /// to [`Runtime::call_op`].
    #[inline(always)]
    fn call_quick(&mut self, a: &[u32; 6], code: &Code, base: usize, next: usize) -> Option<usize> {
        let r = |operand: usize| base + a[operand] as usize;
        let function = self.heap.payload::<JsObject>(&self.stack[r(1)])?;
        let Class::Function(function) = function.class() else {
            return None;
        };
        let Function {
            realm,
            kind:
                FunctionKind::Closure {
                    code: callee,
                    this: kept_this,
                    new_target: kept_target,
                    ..
                },
        } = &**function
        else {
            return None;
        };
        let kind = callee.kind;
        if kind.is_class_constructor() {
            return None;
        }
        let (this, new_target) = match &self.stack[r(2)] {
            _ if kind.is_arrow() => (kept_this.clone(), kept_target.clone()),
            this if callee.strict || this.is::<JsObject>() => (this.clone(), Value::UNDEFINED),
            // Sloppy code never sees a `this` that is not an object.
            this if this.is_undefined() || this.is_null() => {
                (self.heap.get(realm).global_this(), Value::UNDEFINED)
            }
            _ => return None,
        };
        let (registers, params) = (callee.registers as usize, callee.params as usize);
        let count = a[4] as usize;
        let kept = if callee.all_args { count } else { 0 };
        let callee_base = self.stack.len();
        let top = callee_base + registers + kept;
        if top > self.stack_limit() {
            return None;
        }
        let (callee, realm) = (callee.clone(), realm.clone());
        if !self.charge_quick(1) {
            return None;
        }
        self.note_call(code, a[5], &self.stack[r(1)]);
        let function = self.stack[r(1)].clone();
        self.stack.resize(top, Value::UNDEFINED);
        let first = r(3);
        for index in 0..count.min(params) {
            self.stack[callee_base + index] = self.stack[first + index].clone();
        }
        for index in 0..kept {
            self.stack[callee_base + registers + index] = self.stack[first + index].clone();
        }
        let caller_realm = self.realm.replace(realm);
        self.frames.last_mut().expect("a frame is running").pc = next;
        self.frames.push(Frame {
            code: callee,
            function,
            this,
            new_target,
            base: callee_base,
            pc: 0,
            result: r(0),
            argc: count as u32,
            construct: false,
            caller_realm,
            generator: Value::UNDEFINED,
        });
        Some(SWITCHED)
    }

    /// `Return` of the value at `value` from a frame of a plain call that a frame of this
    /// run made: the caller's frame becomes the running one again, and [`SWITCHED`] says so.
    #[inline(always)]
    fn return_quick(&mut self, value: usize, entry: usize) -> Option<usize> {
        let frame = self.frame();
        let plain = !frame.construct
            && frame.generator.is_undefined()
            && !frame.code.kind.is_async()
            && frame.code.kind != CodeKind::AsyncGenerator;
        if !plain || self.frames.len() <= entry {
            return None;
        }
        let value = self.stack[value].clone();
        let frame = self.pop_frame();
        self.stack[frame.result] = value;
        Some(SWITCHED)
    }

    /// Goes to `target` from the instruction at `at`: a jump back charges its unit, when
    /// that is all the charge does.
    #[inline(always)]
    fn go(&mut self, target: usize, at: usize) -> Option<usize> {
        (target > at || self.charge_quick(1)).then_some(target)
    }

    /// Writes `value` to the element `index` of `object` when it is an array that keeps its
    /// elements dense and has that one. Whether it did.
    fn set_fast_element(&mut self, object: &Value, index: i32, value: &Value) -> bool {
        let Ok(index) = usize::try_from(index) else {
            return false;
        };
        let elements = match self
            .heap
            .payload_mut::<JsObject>(object)
            .map(JsObject::class_mut)
        {
            Some(Class::Array(Some(elements))) => elements,
            _ => return false,
        };
        match elements.get_mut(index) {
            Some(slot) => {
                *slot = value.clone();
                true
            }
            None => false,
        }
    }

    /// Runs one instruction of the frame whose registers start at `base`.
    fn step(
        &mut self,
        op: Op,
        a: &[u32; 6],
        code: &Ref<Code>,
        base: usize,
        next: usize,
    ) -> Result<Step, Exception> {
        macro_rules! get {
            ($operand:expr) => {
                self.stack[base + a[$operand] as usize].clone()
            };
        }
        macro_rules! set {
            ($operand:expr, $value:expr) => {{
                let value = $value;
                self.stack[base + a[$operand] as usize] = value;
            }};
        }
        let jump = |target: u32| Step::Goto(target as usize);
        match op {
            Op::Wide | Op::ExtraWide | Op::Nop => {
                unreachable!("a prefix or an instruction that is never encoded")
            }
            Op::LoadUndefined => set!(0, Value::UNDEFINED),
            Op::LoadNull => set!(0, Value::NULL),
            Op::LoadTrue => set!(0, Value::boolean(true)),
            Op::LoadFalse => set!(0, Value::boolean(false)),
            Op::LoadUninit => set!(0, Value::UNINITIALIZED),
            Op::LoadInt => set!(0, Value::int32(a[1].cast_signed())),
            Op::LoadConst => set!(0, code.value(a[1]).clone()),
            Op::Move => set!(0, get!(1)),
            Op::LoadThis => set!(0, self.frame().this.clone()),
            Op::LoadNewTarget => set!(0, self.frame().new_target.clone()),
            Op::LoadCallee => set!(0, self.frame().function.clone()),
            Op::GetCapture => {
                let function = self.function(&self.frame().function);
                let Some(FunctionKind::Closure { captures, .. }) = function.map(|f| &f.kind) else {
                    unreachable!("a closure is running");
                };
                set!(0, captures[a[1] as usize].clone())
            }

            Op::Add
            | Op::Sub
            | Op::Mul
            | Op::Div
            | Op::Mod
            | Op::Exp
            | Op::BitAnd
            | Op::BitOr
            | Op::BitXor
            | Op::Shl
            | Op::Shr
            | Op::UShr
            | Op::Eq
            | Op::Ne
            | Op::StrictEq
            | Op::StrictNe
            | Op::Lt
            | Op::Le
            | Op::Gt
            | Op::Ge => {
                let (x, y) = (get!(1), get!(2));
                self.note_operands(code, a[3], &x, &y);
                set!(0, self.binary(op, &x, &y)?)
            }
            Op::In => {
                let (key, object) = (get!(1), get!(2));
                let Some(object) = object.to_ref::<JsObject>() else {
                    return Err(self.type_error("the right-hand side of 'in' is not an object"));
                };
                let key = self.to_property_key(&key)?;
                set!(
                    0,
                    Value::boolean(self.has_cached(code, a[3], &object, key.atom())?)
                )
            }
            Op::InstanceOf => set!(0, Value::boolean(self.instance_of(&get!(1), &get!(2))?)),
            Op::Neg | Op::Plus | Op::BitNot | Op::Inc | Op::Dec | Op::ToNumeric => {
                set!(0, self.unary(op, &get!(1))?)
            }
            Op::Not => set!(0, Value::boolean(!self.to_boolean(&get!(1)))),
            Op::TypeOf => {
                let kind = self.type_of(&get!(1));
                set!(0, self.name_string(kind).into())
            }
            Op::ToString => set!(0, self.to_string(&get!(1))?.into()),
            Op::CheckCoercible => self.nullish_base(&get!(0), &get!(1), "read")?,
            Op::ToPropertyKey => {
                let key = self.to_property_key(&get!(1))?;
                set!(0, self.key_value(&key))
            }

            Op::GetField => set!(
                0,
                self.get_cached(code, a[3], &get!(1), code.name(a[2]).atom())?
            ),
            Op::SetField => self.set_cached(code, a[3], &get!(0), code.name(a[1]), get!(2))?,
            Op::GetElem => {
                let (object, key) = (get!(1), get!(2));
                let value = match self.fast_element(&object, &key) {
                    Some(value) => value,
                    None => {
                        self.nullish_base(&object, &key, "read")?;
                        let key = self.to_property_key(&key)?;
                        self.get_cached(code, a[3], &object, key.atom())?
                    }
                };
                set!(0, value)
            }
            Op::SetElem => {
                let (object, key) = (get!(0), get!(1));
                self.nullish_base(&object, &key, "set")?;
                let key = self.to_property_key(&key)?;
                self.set_cached(code, a[3], &object, &key, get!(2))?
            }
            Op::DeleteField | Op::DeleteElem => {
                let object = get!(1);
                let key = match op {
                    Op::DeleteField => code.name(a[2]).clone(),
                    _ => {
                        let key = get!(2);
                        self.nullish_base(&object, &key, "delete")?;
                        self.to_property_key(&key)?
                    }
                };
                let object = self.to_object(&object)?;
                let deleted = self.delete(&object, key.atom())?;
                if !deleted && code.strict {
                    let message = format!("cannot delete property '{}'", self.describe(key.atom()));
                    return Err(self.type_error(&message));
                }
                set!(0, Value::boolean(deleted))
            }
            Op::NewObject => set!(0, self.new_object().into()),
            Op::NewRegExp => {
                let pattern = code.value(a[1]).clone();
                set!(0, self.regexp_literal(&pattern))
            }
            Op::NewArray => set!(0, self.new_array(Vec::new()).into()),
            Op::ArrayPush | Op::ArrayHole => {
                let array = get!(0).to_ref().expect("an array literal");
                let length = self.array_length(&array);
                let (key, descriptor) = match op {
                    Op::ArrayPush => (Name::index(length), Descriptor::data(get!(1), Flags::ALL)),
                    _ => (
                        Some(Name::fixed(Atom::LENGTH)),
                        Descriptor::data(length_value(length + 1), Flags::WRITABLE),
                    ),
                };
                let key = key.expect("an array literal has fewer than 2^31 elements");
                self.define_own_property(&array, &key, &descriptor)?;
            }
            Op::DefineField => {
                let object = get!(0).to_ref().expect("an object literal");
                self.define_cached(code, a[3], &object, code.name(a[1]), get!(2))?;
            }
            Op::DefineElem => {
                let object = get!(0).to_ref().expect("an object literal");
                let key = self.to_property_key(&get!(1))?;
                self.define_own_property(&object, &key, &Descriptor::data(get!(2), Flags::ALL))?;
            }

            Op::DefineGetter | Op::DefineSetter => {
                let object = get!(0).to_ref().expect("an object literal");
                let key = self.to_property_key(&get!(1))?;
                let (function, on) = (Some(get!(2)), Some(true));
                let accessor = match op {
                    Op::DefineGetter => Descriptor {
                        get: function,
                        enumerable: on,
                        configurable: on,
                        ..Descriptor::default()
                    },
                    _ => Descriptor {
                        set: function,
                        enumerable: on,
                        configurable: on,
                        ..Descriptor::default()
                    },
                };
                self.define_own_property(&object, &key, &accessor)?;
            }

            Op::GetGlobal | Op::GetGlobalOrUndefined => {
                let name = code.name(a[1]);
                let value = match self.get_global_cached(code, a[2], name)? {
                    Some(value) => value,
                    None if op == Op::GetGlobal => return Err(self.not_defined(name)),
                    None => Value::UNDEFINED,
                };
                set!(0, value)
            }
            Op::SetGlobal => self.set_global_cached(code, a[2], code.name(a[0]), get!(1))?,
            Op::InitGlobal => self.init_global(code.name(a[0]), get!(1)),
            Op::HasGlobal => set!(0, Value::boolean(self.has_global(code.name(a[1]))?)),
            Op::DeleteGlobal => set!(0, Value::boolean(self.delete_global(code.name(a[1]))?)),
            Op::DefineGlobalFunction => {
                let deletable = code.globals.deletable;
                self.define_global_function(code.name(a[0]), get!(1), deletable)?
            }

            Op::NewRef => set!(0, self.heap.alloc(VarRef(Value::UNDEFINED)).into()),
            Op::NewRefUninit => set!(0, self.heap.alloc(VarRef(Value::UNINITIALIZED)).into()),
            Op::CopyRef => {
                let held = self.load_ref(&get!(1), None)?;
                set!(0, self.heap.alloc(VarRef(held)).into())
            }
            Op::LoadRef => set!(0, self.load_ref(&get!(1), None)?),
            Op::LoadRefChecked => set!(0, self.load_ref(&get!(1), Some(code.name(a[2])))?),
            Op::StoreRef => self.store_ref(&get!(0), get!(1)),
            Op::StoreRefChecked => {
                let cell = get!(0);
                self.load_ref(&cell, Some(code.name(a[2])))?;
                self.store_ref(&cell, get!(1))
            }
            Op::CheckInit => {
                if get!(0).is_uninitialized() {
                    return Err(self.uninitialized(code.name(a[1])));
                }
            }
            Op::ThrowConstAssign => {
                let message = format!(
                    "assignment to constant variable '{}'",
                    self.describe(code.name(a[0]).atom())
                );
                return Err(self.type_error(&message));
            }

            Op::Jump => return Ok(jump(a[0])),
            Op::JumpIfTrue | Op::JumpIfFalse => {
                if self.to_boolean(&get!(0)) == (op == Op::JumpIfTrue) {
                    return Ok(jump(a[1]));
                }
            }
            Op::JumpIfNullish => {
                let value = get!(0);
                if value.is_undefined() || value.is_null() {
                    return Ok(jump(a[1]));
                }
            }
            Op::JumpIfNotUndefined => {
                if !get!(0).is_undefined() {
                    return Ok(jump(a[1]));
                }
            }
            Op::Gosub => {
                set!(0, Value::int32(next as i32));
                return Ok(jump(a[1]));
            }
            Op::Ret => {
                let back = get!(0)
                    .as_int32()
                    .expect("where the finally block was entered from");
                return Ok(Step::Goto(back as usize));
            }
            Op::Throw => return Err(Exception::new(get!(0))),
            Op::Rethrow => {
                let mut exception = Exception::new(get!(0));
                let caught = self.caught.take();
                exception.at = caught
                    .filter(|(value, _)| *value == exception.value.bits())
                    .map(|(_, at)| at);
                return Err(exception);
            }
            Op::Return => return Ok(Step::Return(get!(0))),

            Op::Call | Op::Construct | Op::TailCall | Op::CallArray | Op::ConstructArray => {
                return self.call_op(op, a, code, base, next);
            }
            Op::Closure => {
                let code = code.code(a[1]).clone();
                let frame = self.frame();
                let (this, new_target) = match code.kind {
                    kind if kind.is_arrow() => (frame.this.clone(), frame.new_target.clone()),
                    _ => (Value::UNDEFINED, Value::UNDEFINED),
                };
                set!(0, self.closure(code, this, new_target).into())
            }
            Op::Capture => {
                let (function, cell) = (get!(0), get!(1));
                let object = self.heap.payload_mut::<JsObject>(&function);
                let Some(Class::Function(function)) = object.map(JsObject::class_mut) else {
                    unreachable!("a function object");
                };
                let FunctionKind::Closure { captures, .. } = &mut function.kind else {
                    unreachable!("a closure");
                };
                captures.push(cell);
                let function = get!(0).to_ref().expect("a function object");
                self.heap.reaccount::<JsObject>(&function);
            }
            Op::CreateArguments => set!(0, self.arguments_object(None)?),
            Op::CreateMappedArguments => {
                set!(0, self.arguments_object(Some(base + a[1] as usize))?)
            }
            Op::CreateRest => {
                let rest = self
                    .arguments()
                    .get(a[1] as usize..)
                    .unwrap_or_default()
                    .to_vec();
                set!(0, self.new_array(rest).into())
            }
            Op::ForInStart => set!(0, self.for_in_start(&get!(1))?),
            Op::ForInNext => match self.for_in_next(&get!(1))? {
                Some(key) => set!(0, key.into()),
                None => return Ok(jump(a[2])),
            },

            Op::GetIterator => {
                let (iterator, next) = self.get_iterator(&get!(1))?;
                let record = base + a[0] as usize;
                self.stack[record] = iterator;
                self.stack[record + 1] = next;
                self.stack[record + 2] = Value::boolean(false);
            }
            Op::IteratorStep | Op::IteratorNext => match self.record_step(base + a[1] as usize)? {
                Some(value) => set!(0, value),
                None if op == Op::IteratorNext => return Ok(jump(a[2])),
                None => set!(0, Value::UNDEFINED),
            },
            Op::IteratorClose | Op::IteratorCloseQuietly => {
                let record = base + a[0] as usize;
                if self.stack[record + 2].as_boolean() != Some(true) {
                    // Done from here on: a close that throws is not tried again.
                    self.stack[record + 2] = Value::boolean(true);
                    let iterator = self.stack[record].clone();
                    match op {
                        Op::IteratorClose => self.iterator_close(&iterator)?,
                        _ => self.iterator_close_quietly(&iterator)?,
                    }
                }
            }
            Op::IteratorRest => {
                let record = base + a[1] as usize;
                let mut rest = Vec::new();
                if self.stack[record + 2].as_boolean() != Some(true) {
                    self.stack[record + 2] = Value::boolean(true);
                    let (iterator, next) =
                        (self.stack[record].clone(), self.stack[record + 1].clone());
                    rest = self.iterator_to_list(&iterator, &next)?;
                }
                set!(0, self.new_array(rest).into())
            }
            Op::ArraySpread => {
                let array = get!(0).to_ref().expect("an array literal");
                let (iterator, next) = self.get_iterator(&get!(1))?;
                while let Some(value) = self.iterator_step(&iterator, &next)? {
                    self.array_append(&array, value)?;
                }
            }
            Op::CopyDataProperties => {
                let excluded = &self.stack[base + a[2] as usize..][..a[3] as usize].to_vec();
                self.copy_data_properties(&get!(0), &get!(1), excluded)?;
            }
            Op::CheckObjectCoercible => {
                let value = get!(0);
                if value.is_undefined() || value.is_null() {
                    let message = format!("cannot destructure {}", self.show(&value));
                    return Err(self.type_error(&message));
                }
            }
            Op::SetFunctionName => {
                let prefix = match a[2] {
                    1 => "get ",
                    2 => "set ",
                    _ => "",
                };
                self.set_function_name(&get!(0), &get!(1), prefix)?;
            }
            Op::GetTemplate => set!(0, self.template_object(code, a[1])),

            Op::SetHome => self.set_closure_field(&get!(0), get!(1), false),
            Op::SetFields => self.set_closure_field(&get!(0), get!(1), true),
            Op::GetFields => set!(0, self.closure_fields(&get!(1))),
            Op::ClassHeritage => {
                let (proto, parent) = self.class_heritage(&get!(2))?;
                set!(0, proto);
                set!(1, parent);
            }
            Op::MakeClass => self.make_class(&get!(0), &get!(1), &get!(2))?,
            Op::NewObjectProto => set!(0, self.object_with_proto(&get!(1)).into()),
            Op::DefineMethod => self.define_method(&get!(0), &get!(1), get!(2), a[3])?,
            Op::InitField => {
                let object = get!(0).to_ref().expect("an object the code made or got");
                let key = self.to_property_key(&get!(1))?;
                self.create_data_property(&object, &key, get!(2))?;
            }
            Op::NewPrivateName => {
                let text = code.name(a[1]);
                let description = self.key_string(text);
                let symbol = self.atoms.private_symbol(&mut self.heap, description);
                set!(0, symbol.into())
            }
            Op::GetPrivate => set!(0, self.private_get(&get!(1), &get!(2))?),
            Op::SetPrivate => self.private_set(&get!(0), &get!(1), get!(2))?,
            Op::HasPrivate => set!(0, Value::boolean(self.private_has(&get!(2), &get!(1))?)),
            Op::AddPrivate => self.private_add(&get!(0), &get!(1), get!(2))?,
            Op::AddPrivateMethod => {
                let kind = match a[3] {
                    1 => PrivateKind::Getter,
                    2 => PrivateKind::Setter,
                    _ => PrivateKind::Method,
                };
                self.private_add_method(&get!(0), &get!(1), get!(2), kind)?
            }
            Op::SuperBase => set!(0, self.super_base(&get!(1))?),
            Op::GetSuper => {
                let (base, this) = (get!(1), get!(3));
                self.nullish_base(&base, &get!(2), "read")?;
                let key = self.to_property_key(&get!(2))?;
                set!(0, self.get_super(&base, &key, &this)?)
            }
            Op::SetSuper => {
                let (base, this) = (get!(0), get!(3));
                self.nullish_base(&base, &get!(1), "set")?;
                let key = self.to_property_key(&get!(1))?;
                self.set_super(&base, &key, get!(2), &this, code.strict)?
            }
            Op::SuperConstructor => {
                let function = get!(1).to_ref::<JsObject>().expect("a class constructor");
                set!(0, self.get_prototype_of(&function)?)
            }
            Op::SuperConstruct => {
                let (parent, new_target) = (get!(1), get!(2));
                if !self.is_constructor(&parent) {
                    return Err(self.type_error("the class's heritage is not a constructor"));
                }
                let list = get!(3);
                let args = self.heap.payload::<JsObject>(&list);
                let args = args.and_then(JsObject::fast_elements);
                let args = args.expect("the arguments' array is dense").to_vec();
                set!(0, self.construct(&parent, &args, &new_target)?)
            }
            Op::InitThis => {
                let cell = get!(0);
                if !self.load_ref(&cell, None)?.is_uninitialized() {
                    return Err(self.reference_error("super() was called twice"));
                }
                self.store_ref(&cell, get!(1));
            }
            Op::InitialYield => return self.initial_yield(),
            Op::Yield => {
                self.charge_suspend(base)?;
                let value = self.iterator_result(get!(1), false);
                return Ok(Step::Suspend(
                    value,
                    Some(a[0]),
                    GeneratorState::SuspendedYield,
                ));
            }
            Op::YieldResult => {
                self.charge_suspend(base)?;
                let state = GeneratorState::SuspendedYield;
                return Ok(Step::Suspend(get!(1), Some(a[0]), state));
            }
            Op::ResumeAbrupt => match self.stack[base + a[0] as usize + 1].as_int32() {
                Some(1) => return Err(Exception::new(get!(0))),
                Some(2) => return Ok(jump(a[1])),
                _ => {}
            },
            Op::YieldStar => {
                let record = base + a[1] as usize;
                let (sent, how) = (get!(2), self.stack[base + a[2] as usize + 1].as_int32());
                let (result, target) = self.yield_star(record, sent, how)?;
                set!(0, result);
                if let Some(target) = target {
                    return Ok(jump(a[3 + target]));
                }
            }
            Op::AsyncStart => self.async_start(),
            Op::Await => {
                self.charge_suspend(base)?;
                let state = self.frame().generator.clone();
                self.await_value(&state, get!(1))?;
                let value = self.generator_promise(&state);
                return Ok(Step::Suspend(value, Some(a[0]), GeneratorState::Awaiting));
            }
            Op::AsyncYield => {
                self.charge_suspend(base)?;
                let generator = self.frame().generator.clone();
                self.complete_step(&generator, Ok(get!(1)), false)?;
                let Some((how, value)) = self.front_request(&generator) else {
                    let state = GeneratorState::SuspendedYield;
                    return Ok(Step::Suspend(Value::UNDEFINED, Some(a[0]), state));
                };
                set!(0, value);
                self.stack[base + a[0] as usize + 1] = Value::int32(how as i32);
            }
            Op::ThrowTypeError => {
                let message = self.describe(code.name(a[0]).atom());
                return Err(self.type_error(&message));
            }
            Op::GetAsyncIterator => {
                let (iterator, next) = self.get_async_iterator(&get!(1))?;
                let record = base + a[0] as usize;
                self.stack[record] = iterator;
                self.stack[record + 1] = next;
                self.stack[record + 2] = Value::boolean(false);
            }
            Op::IteratorCall => {
                let record = base + a[1] as usize;
                self.stack[record + 2] = Value::boolean(true);
                let (iterator, next) = (self.stack[record].clone(), self.stack[record + 1].clone());
                self.charge(1)?;
                set!(0, self.call(&next, &iterator, &[])?)
            }
            Op::IteratorValue => {
                let result = get!(1);
                if !result.is::<JsObject>() {
                    return Err(self.type_error("the iterator's result is not an object"));
                }
                if self.iterator_complete(&result)? {
                    return Ok(jump(a[3]));
                }
                set!(0, self.get_v(&result, Atom::VALUE)?);
                self.stack[base + a[2] as usize + 2] = Value::boolean(false);
            }
            Op::AsyncCloseCall => {
                let record = base + a[1] as usize;
                if self.stack[record + 2].as_boolean() == Some(true) {
                    return Ok(jump(a[2]));
                }
                self.stack[record + 2] = Value::boolean(true);
                let iterator = self.stack[record].clone();
                let name = self.word("return");
                let Some(method) = self.get_method(&iterator, name.atom())? else {
                    return Ok(jump(a[2]));
                };
                set!(0, self.call(&method, &iterator, &[])?)
            }
            Op::CheckObject => {
                if !get!(0).is::<JsObject>() {
                    return Err(self.type_error("the iterator's return gave no object"));
                }
            }
            Op::YieldStarCall => {
                self.charge(1)?;
                let record = base + a[1] as usize;
                let (iterator, next) = (self.stack[record].clone(), self.stack[record + 1].clone());
                let sent = get!(2);
                let (name, missing) = match self.stack[base + a[2] as usize + 1].as_int32() {
                    Some(1) => ("throw", a[3]),
                    Some(2) => ("return", a[4]),
                    _ => {
                        set!(0, self.call(&next, &iterator, &[sent])?);
                        return Ok(Step::Next);
                    }
                };
                let name = self.word(name);
                let Some(method) = self.get_method(&iterator, name.atom())? else {
                    return Ok(jump(missing));
                };
                set!(0, self.call(&method, &iterator, &[sent])?)
            }
            Op::YieldStarResult => {
                let result = get!(0);
                if !result.is::<JsObject>() {
                    return Err(self.type_error("the iterator's result is not an object"));
                }
                let done = self.iterator_complete(&result)?;
                set!(0, self.get_v(&result, Atom::VALUE)?);
                if done {
                    let returning = self.stack[base + a[1] as usize + 1].as_int32() == Some(2);
                    return Ok(jump(if returning { a[3] } else { a[2] }));
                }
            }
            Op::JumpIfReturned => {
                if self.stack[base + a[0] as usize + 1].as_int32() == Some(2) {
                    return Ok(jump(a[1]));
                }
            }
            Op::SetGlobalTwin => self.set_global_twin(code.name(a[0]), get!(1))?,
            Op::ImportCall => {
                let referrer = code.source.name.clone();
                set!(0, self.import_call(&referrer, &get!(1), &get!(2))?)
            }
            Op::ImportMeta => {
                let module = self.load_ref(&get!(1), None)?;
                set!(0, self.import_meta(&module)?)
            }
            Op::CallEval | Op::CallEvalArray => {
                let function = get!(1);
                let (args, scope) = match op {
                    Op::CallEval => {
                        let first = base + a[3] as usize;
                        (self.stack[first..first + a[4] as usize].to_vec(), a[5])
                    }
                    _ => {
                        let array = self
                            .heap
                            .payload::<JsObject>(&self.stack[base + a[3] as usize]);
                        let elements = array.and_then(JsObject::fast_elements);
                        let elements = elements.expect("the arguments' array is dense");
                        (elements.to_vec(), a[4])
                    }
                };
                match self.direct_eval(&function, &args, code, scope, base)? {
                    crate::eval::Direct::Done(value) => set!(0, value),
                    crate::eval::Direct::Enter(eval) => {
                        self.frames.last_mut().expect("a frame is running").pc = next;
                        self.enter_eval(&eval, base + a[0] as usize)?;
                        return Ok(Step::Enter);
                    }
                    crate::eval::Direct::Call => {
                        if !self.is_callable(&function) {
                            return Err(self.type_error("'eval' is not a function"));
                        }
                        set!(0, self.call(&function, &get!(2), &args)?)
                    }
                }
            }
            Op::ScopeFind => {
                if get!(0).is_undefined() && self.scope_has(&get!(1), code.name(a[2]))? {
                    set!(0, get!(1))
                }
            }
            Op::ScopeGet => set!(0, self.scope_get(&get!(1), code.name(a[2]), code.strict)?),
            Op::ScopeSet => self.scope_set(&get!(0), code.name(a[1]), get!(2), code.strict)?,
            Op::ScopeDelete => {
                let object: crate::object::Object = get!(1).to_ref().expect("a scope's object");
                set!(
                    0,
                    Value::boolean(self.delete(&object, code.name(a[2]).atom())?)
                )
            }
            Op::ScopeThis => {
                let found = get!(1);
                let with = found.to_ref::<JsObject>().is_some_and(|object| {
                    !matches!(self.heap.get(&object).class(), Class::VarScope)
                });
                set!(0, if with { found } else { Value::UNDEFINED })
            }
            Op::NewVarScope => set!(0, self.var_scope()),
            Op::ScopeDeclare => self.scope_declare(&get!(0), code.name(a[1]))?,
            Op::ScopeDefine => self.scope_define(&get!(0), code.name(a[1]), get!(2))?,
            Op::WithObject => set!(0, self.to_object(&get!(1))?.into()),
            Op::JumpIfNotEval => {
                if get!(0).bits() != self.intrinsic(Intrinsic::Eval).bits() {
                    return Ok(jump(a[1]));
                }
            }
            Op::SetLiteralProto => {
                let proto = get!(1);
                if proto.is_null() || proto.is::<JsObject>() {
                    let literal = get!(0).to_ref().expect("a new object");
                    let set = self.set_prototype_of(&literal, &proto)?;
                    debug_assert!(set, "a new object takes any prototype");
                }
            }
            Op::ThrowReferenceError => {
                let message = self.describe(code.name(a[0]).atom());
                return Err(self.reference_error(&message));
            }
        }
        Ok(Step::Next)
    }

    /// `Call`, `Construct`, `TailCall` and their forms with an array of arguments: a native
    /// function runs here; a closure's frame becomes the running one.
    fn call_op(
        &mut self,
        op: Op,
        a: &[u32; 6],
        code: &Ref<Code>,
        base: usize,
        next: usize,
    ) -> Result<Step, Exception> {
        /// Where the arguments are: registers that follow each other, or an array's elements.
        enum List {
            Regs(u32, u32),
            Array(u32),
        }
        let (dst, callee, this, list, slot) = match op {
            Op::Call => (a[0], a[1], Some(a[2]), List::Regs(a[3], a[4]), a[5]),
            Op::Construct => (a[0], a[1], None, List::Regs(a[2], a[3]), a[4]),
            Op::CallArray => (a[0], a[1], Some(a[2]), List::Array(a[3]), a[4]),
            Op::ConstructArray => (a[0], a[1], None, List::Array(a[2]), a[3]),
            _ => (0, a[0], Some(a[1]), List::Regs(a[2], a[3]), a[4]),
        };
        let register = |register: u32| base + register as usize;
        const SHORT: usize = 8;
        // A native function's few arguments, copied from the registers to the Rust stack
        // rather than a list on the heap.
        if op == Op::Call
            && a[4] as usize <= SHORT
            && let Some((Callee::Native(call, data), realm)) =
                self.callee(&self.stack[register(callee)])
        {
            self.note_call(code, slot, &self.stack[register(callee)]);
            let (first, count) = (register(a[3]), a[4] as usize);
            let this = self.stack[register(a[2])].clone();
            let mut short: [Value; SHORT] = std::array::from_fn(|_| Value::UNDEFINED);
            short[..count].clone_from_slice(&self.stack[first..first + count]);
            let none = Value::UNDEFINED;
            let value = self.run_native(realm, call, data, none, this, &short[..count])?;
            self.stack[register(dst)] = value;
            return Ok(Step::Next);
        }
        let constructs = matches!(op, Op::Construct | Op::ConstructArray);
        let function = self.stack[register(callee)].clone();
        self.note_call(code, slot, &function);
        let callable = match constructs {
            true => self.is_constructor(&function),
            false => self.is_callable(&function),
        };
        if !callable && let Some(name) = code.callee(slot) {
            let kind = match constructs {
                true => "constructor",
                false => "function",
            };
            let message = format!("'{}' is not a {kind}", self.describe(name.atom()));
            return Err(self.type_error(&message));
        }
        let this = this.map(|this| self.stack[register(this)].clone());
        // The elements of an array the compiler made for a call with spread arguments: as
        // many as `apply` takes, in a list with room under the cap.
        let (mut spread, _room) = match list {
            List::Array(array) => {
                fn elements(rt: &Runtime, array: usize) -> &[Value] {
                    let elements = rt.heap.payload::<JsObject>(&rt.stack[array]);
                    let elements = elements.and_then(JsObject::fast_elements);
                    elements.expect("the arguments' array is dense")
                }
                let array = register(array);
                let length = elements(self, array).len();
                if length > MAX_ARGUMENTS {
                    return Err(self.range_error("too many arguments in a function call"));
                }
                let room = self.room(length as u64 * Room::VALUE)?;
                (Some(elements(self, array).to_vec()), Some(room))
            }
            List::Regs(..) => (None, None),
        };
        let (first, count) = match (&list, &spread) {
            (List::Regs(first, count), _) => (register(*first), *count as usize),
            (_, spread) => (0, spread.as_ref().map_or(0, Vec::len)),
        };
        let args = |rt: &Runtime, spread: &mut Option<Vec<Value>>| {
            spread
                .take()
                .unwrap_or_else(|| rt.stack[first..first + count].to_vec())
        };
        let callee = self.callee(&function);
        let is_closure = matches!(callee, Some((Callee::Closure, _)));
        let tail = op == Op::TailCall;
        match (constructs, this) {
            (false, Some(this)) if is_closure && !tail => {
                self.charge(1)?;
                self.frames.last_mut().expect("a frame is running").pc = next;
                let list = match &spread {
                    Some(spread) => Args::Slice(spread),
                    None => Args::Stack(first, count),
                };
                self.enter_closure(
                    &function,
                    this,
                    Value::UNDEFINED,
                    list,
                    register(dst),
                    false,
                )?;
                Ok(Step::Enter)
            }
            (false, Some(this)) if !tail => {
                let value = self.call(&function, &this, &args(self, &mut spread))?;
                self.stack[register(dst)] = value;
                Ok(Step::Next)
            }
            (true, _) if is_closure && self.is_constructor(&function) => {
                self.charge(1)?;
                let this = self.construct_this(&function, &function)?;
                self.frames.last_mut().expect("a frame is running").pc = next;
                let list = match &spread {
                    Some(spread) => Args::Slice(spread),
                    None => Args::Stack(first, count),
                };
                let (result, target) = (register(dst), function.clone());
                self.enter_closure(&function, this, target, list, result, true)?;
                Ok(Step::Enter)
            }
            (true, _) => {
                let value = self.construct(&function, &args(self, &mut spread), &function)?;
                self.stack[register(dst)] = value;
                Ok(Step::Next)
            }
            // A tail call: the callee's frame takes the place of this one. A frame `new`
            // made stays, because its result is still to be checked.
            (_, Some(this))
                if is_closure
                    && !self.frame().construct
                    && !self.is_class_constructor(&function) =>
            {
                self.charge(1)?;
                let args = args(self, &mut spread);
                let callee = self.function(&function).expect("a closure");
                let FunctionKind::Closure { code, .. } = &callee.kind else {
                    unreachable!("a closure");
                };
                let kept = if code.all_args { count } else { 0 };
                if base + code.registers as usize + kept > self.stack_limit() {
                    return Err(self.stack_overflow());
                }
                let frame = self.pop_frame();
                let (args, result) = (Args::Slice(&args), frame.result);
                self.enter_closure(&function, this, Value::UNDEFINED, args, result, false)
                    .expect("the frame fits where the caller's was");
                Ok(Step::Enter)
            }
            (_, this) => {
                let this = this.expect("a call has a receiver");
                Ok(Step::Return(self.call(
                    &function,
                    &this,
                    &args(self, &mut spread),
                )?))
            }
        }
    }

    fn unary(&mut self, op: Op, value: &Value) -> Completion {
        if let Some(int) = value.as_int32() {
            let result = match op {
                Op::Neg if int != 0 => int.checked_neg(),
                Op::Inc => int.checked_add(1),
                Op::Dec => int.checked_sub(1),
                Op::BitNot => Some(!int),
                Op::Plus | Op::ToNumeric => Some(int),
                _ => None,
            };
            if let Some(result) = result {
                return Ok(Value::int32(result));
            }
        }
        let number = match op {
            Op::Plus => self.to_number(value)?,
            _ => match self.to_numeric(value)? {
                bigint::Numeric::Number(number) => number,
                bigint::Numeric::BigInt(big) => return self.bigint_unary(op, big),
            },
        };
        Ok(match op {
            Op::Neg => Value::number(-number),
            Op::Inc => Value::number(number + 1.0),
            Op::Dec => Value::number(number - 1.0),
            Op::BitNot => Value::int32(!to_int32(number)),
            _ => Value::number(number),
        })
    }

    fn binary(&mut self, op: Op, a: &Value, b: &Value) -> Completion {
        if let (Some(x), Some(y)) = (a.as_int32(), b.as_int32()) {
            let int = match op {
                Op::Add => x.checked_add(y),
                Op::Sub => x.checked_sub(y),
                // A zero product is -0 when a factor is negative.
                Op::Mul => x
                    .checked_mul(y)
                    .filter(|product| *product != 0 || (x >= 0 && y >= 0)),
                Op::Mod if x >= 0 && y > 0 => Some(x % y),
                Op::BitAnd => Some(x & y),
                Op::BitOr => Some(x | y),
                Op::BitXor => Some(x ^ y),
                Op::Shl => Some(x.wrapping_shl(y.cast_unsigned())),
                Op::Shr => Some(x.wrapping_shr(y.cast_unsigned())),
                _ => None,
            };
            if let Some(int) = int {
                return Ok(Value::int32(int));
            }
        }
        let boolean = match op {
            Op::Eq => Some(self.loosely_equal(a, b)?),
            Op::Ne => Some(!self.loosely_equal(a, b)?),
            Op::StrictEq => Some(self.strictly_equal(a, b)),
            Op::StrictNe => Some(!self.strictly_equal(a, b)),
            Op::Lt => Some(self.less_than(a, b, true)? == Some(true)),
            Op::Gt => Some(self.less_than(b, a, false)? == Some(true)),
            Op::Le => Some(self.less_than(b, a, false)? == Some(false)),
            Op::Ge => Some(self.less_than(a, b, true)? == Some(false)),
            _ => None,
        };
        if let Some(boolean) = boolean {
            return Ok(Value::boolean(boolean));
        }
        if op == Op::Add {
            return self.add(a, b);
        }
        self.numeric(op, a, b)
    }
}

/// `x op y` for the operators `+`, `-`, `*`, `/` and `%` on two Numbers, as the general
/// path computes it; `None` when an operand is not a Number.
#[inline(always)]
fn arithmetic(op: Op, x: &Value, y: &Value) -> Option<Value> {
    if let (Some(i), Some(j)) = (x.as_int32(), y.as_int32()) {
        let int = match op {
            Op::Add => i.checked_add(j),
            Op::Sub => i.checked_sub(j),
            // A zero product is -0 when a factor is negative.
            Op::Mul => i
                .checked_mul(j)
                .filter(|product| *product != 0 || (i >= 0 && j >= 0)),
            Op::Mod if i >= 0 && j > 0 => Some(i % j),
            _ => None,
        };
        if let Some(int) = int {
            return Some(Value::int32(int));
        }
    }
    let (x, y) = (x.as_number()?, y.as_number()?);
    Some(Value::number(match op {
        Op::Add => x + y,
        Op::Sub => x - y,
        Op::Mul => x * y,
        Op::Div => x / y,
        _ => x % y,
    }))
}

/// The arithmetic or bitwise operator `op` on two Numbers.
pub(crate) fn number_operator(op: Op, x: f64, y: f64) -> Value {
    {
        let shift = to_uint32(y) & 31;
        match op {
            Op::Sub => Value::number(x - y),
            Op::Mul => Value::number(x * y),
            Op::Div => Value::number(x / y),
            Op::Mod => Value::number(x % y),
            Op::Exp => Value::number(luna_js_num::pow(x, y)),
            Op::BitAnd => Value::int32(to_int32(x) & to_int32(y)),
            Op::BitOr => Value::int32(to_int32(x) | to_int32(y)),
            Op::BitXor => Value::int32(to_int32(x) ^ to_int32(y)),
            Op::Shl => Value::int32(to_int32(x) << shift),
            Op::Shr => Value::int32(to_int32(x) >> shift),
            Op::UShr => length_value(to_uint32(x) >> shift),
            Op::Add => Value::number(x + y),
            _ => unreachable!("{} is not a binary operator", op.name()),
        }
    }
}

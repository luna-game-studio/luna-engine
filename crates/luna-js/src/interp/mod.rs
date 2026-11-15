//! The interpreter: one loop over the instructions of the frame that is running. A frame's
//! registers are a window of the runtime's value stack.

#![forbid(unsafe_code)]

mod convert;

use luna_js_num::{to_int32, to_uint32};

use crate::atom::{Atom, Key, Name};
use crate::bytecode::{Code, Op};
use crate::heap::{Accounted, Kind, Ref, References, Trace, Tracer, Value};
use crate::object::{Completion, Descriptor, Flags, JsObject, length_value};
use crate::realm::Realm;
use crate::runtime::{Exception, Position, Runtime};

pub use convert::{Hint, is_white_space, number_to_string, string_to_number};

/// How many slots the value stack may have.
// shortcut: a fixed count until the limits are the embedder's to set.
pub const STACK_SLOTS: usize = 256 * 1024;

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
    /// Whether `new` made the call: a result that is not an object is replaced by `this`.
    pub(crate) construct: bool,
    /// The realm that was current before the call.
    pub(crate) caller_realm: Option<Ref<Realm>>,
}

/// What an instruction leaves the loop to do.
enum Step {
    /// The next instruction.
    Next,
    /// The instruction at this offset.
    Goto(usize),
    /// The running frame returns this.
    Return(Value),
}

impl Runtime {
    /// Pushes a frame for `code` whose registers start at the top of the value stack.
    pub(crate) fn push_frame(
        &mut self,
        code: Ref<Code>,
        mut frame: Frame,
        extra: usize,
    ) -> Result<(), Exception> {
        let base = self.stack.len();
        let top = base + code.registers as usize + extra;
        if top > STACK_SLOTS {
            return Err(self.range_error("Maximum call stack size exceeded"));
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
        let (line, column) = code.source.position(code.offset_at(pc as u32));
        Position {
            source: code.source.name.clone(),
            line,
            column,
        }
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
            let (op, operands, next) = code.decode(at);
            pc = next;
            let mut step = self.step(op, &operands, &code, base, at, next);
            if let Ok(Step::Goto(target)) = step
                && target <= at
            {
                // A loop went round.
                step = self.step_taken().map(|()| Step::Goto(target));
            }
            match step {
                Ok(Step::Next) => {}
                Ok(Step::Goto(target)) => pc = target,
                Ok(Step::Return(value)) => {
                    let frame = self.pop_frame();
                    let value = match frame.construct && !value.is::<JsObject>() {
                        true => frame.this,
                        false => value,
                    };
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
                    // The innermost handler around the instruction that threw, or around
                    // the call each caller is waiting for.
                    let mut thrower = at;
                    loop {
                        let frame = self.frames.last_mut().expect("a frame is running");
                        let handler = frame.code.handler_at(thrower as u32);
                        if let Some(handler) = handler.filter(|_| exception.catchable) {
                            frame.pc = handler.target as usize;
                            let register = frame.base + handler.register as usize;
                            self.stack[register] = exception.value;
                            break;
                        }
                        self.pop_frame();
                        if self.frames.len() < entry {
                            return Err(exception);
                        }
                        thrower = self.frame().pc - 1;
                    }
                    (code, base, pc) = running(self);
                }
            }
        }
    }

    /// The value a property key is: what `ToPropertyKey` leaves in a register.
    fn key_value(&self, key: &Name) -> Value {
        match self.atoms.key(key.atom()) {
            Key::Index(index) => length_value(index),
            Key::String(string) => string.clone().into(),
            Key::Symbol(_) => key.symbol().expect("a symbol's name holds it").into(),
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

    /// Runs one instruction of the frame whose registers start at `base`.
    fn step(
        &mut self,
        op: Op,
        a: &[u32; 6],
        code: &Ref<Code>,
        base: usize,
        at: usize,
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
        let jump =
            |operand: u32| Step::Goto(at.wrapping_add_signed(operand.cast_signed() as isize));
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
                set!(0, self.binary(op, &get!(1), &get!(2))?)
            }
            Op::In => {
                let (key, object) = (get!(1), get!(2));
                let Some(object) = object.to_ref::<JsObject>() else {
                    return Err(self.type_error("the right-hand side of 'in' is not an object"));
                };
                let key = self.to_property_key(&key)?;
                set!(0, Value::boolean(self.has_property(&object, key.atom())?))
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
            Op::ToPropertyKey => {
                let key = self.to_property_key(&get!(1))?;
                set!(0, self.key_value(&key))
            }

            Op::GetField => set!(0, self.get_v(&get!(1), code.name(a[2]).atom())?),
            Op::SetField => self.set_v(&get!(0), code.name(a[1]), get!(2), code.strict)?,
            Op::GetElem => {
                let (object, key) = (get!(1), get!(2));
                let value = match self.fast_element(&object, &key) {
                    Some(value) => value,
                    None => {
                        self.nullish_base(&object, &key, "read")?;
                        let key = self.to_property_key(&key)?;
                        self.get_v(&object, key.atom())?
                    }
                };
                set!(0, value)
            }
            Op::SetElem => {
                let (object, key) = (get!(0), get!(1));
                self.nullish_base(&object, &key, "set")?;
                let key = self.to_property_key(&key)?;
                self.set_v(&object, &key, get!(2), code.strict)?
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
            Op::DefineField | Op::DefineElem => {
                let object = get!(0).to_ref().expect("an object literal");
                let key = match op {
                    Op::DefineField => code.name(a[1]).clone(),
                    _ => self.to_property_key(&get!(1))?,
                };
                self.define_own_property(&object, &key, &Descriptor::data(get!(2), Flags::ALL))?;
            }

            Op::GetGlobal | Op::GetGlobalOrUndefined => {
                let name = code.name(a[1]);
                let value = match self.get_global(name)? {
                    Some(value) => value,
                    None if op == Op::GetGlobal => return Err(self.not_defined(name)),
                    None => Value::UNDEFINED,
                };
                set!(0, value)
            }
            Op::SetGlobal => self.set_global(code.name(a[0]), get!(1), code.strict)?,
            Op::InitGlobal => self.init_global(code.name(a[0]), get!(1)),
            Op::DeleteGlobal => set!(0, Value::boolean(self.delete_global(code.name(a[1]))?)),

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
            Op::Return => return Ok(Step::Return(get!(0))),

            Op::Call => {
                let first = base + a[3] as usize;
                let args = self.stack[first..first + a[4] as usize].to_vec();
                set!(0, self.call(&get!(1), &get!(2), &args)?)
            }

            Op::GetCapture
            | Op::DefineGetter
            | Op::DefineSetter
            | Op::DefineGlobalFunction
            | Op::Construct
            | Op::TailCall
            | Op::Closure
            | Op::CreateArguments
            | Op::CreateMappedArguments
            | Op::CreateRest => unreachable!("the compiler does not emit {} yet", op.name()),
        }
        Ok(Step::Next)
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
        let number = self.to_number(value)?;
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
        let (x, y) = (self.to_number(a)?, self.to_number(b)?);
        let shift = to_uint32(y) & 31;
        Ok(match op {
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
            _ => unreachable!("{} is not a binary operator", op.name()),
        })
    }
}

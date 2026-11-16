//! `eval`, direct and indirect, and the objects names are found in at run time: those of
//! `with` statements, and those that hold the variables a sloppy direct eval declares in a
//! function.

#![forbid(unsafe_code)]

use crate::atom::{Atom, Name};
use crate::bytecode::{Code, Constant, EvalScope};
use crate::heap::{Ref, Value};
use crate::interp::Args;
use crate::object::{Call, Class, Completion, Descriptor, Flags, FunctionKind, JsObject, Object};
use crate::runtime::{Exception, Runtime};
use crate::string::JsString;

/// What `eval(x)` with no caller to see compiles: global code of its realm.
const GLOBAL: EvalScope = EvalScope {
    strict: false,
    chain: None,
    var_region: 0,
    var_object: None,
    this_cell: None,
    callee: None,
    new_target: false,
    super_call: false,
    parameters: false,
    field: false,
    late: 0,
    own: 0,
};

/// `eval(x)` called as a function: an indirect eval, which runs `x` as global code.
pub(crate) fn indirect(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let Some(text) = args.first().and_then(JsString::from_value) else {
        return Ok(args.first().cloned().unwrap_or(Value::UNDEFINED));
    };
    rt.can_compile_strings()?;
    // The script or module of the code that calls is what the eval's `import()` is from.
    let name = rt.frames.last().map(|frame| frame.code.source.name.clone());
    let (code, _) = rt.compile_eval(name.as_deref().unwrap_or("eval"), &text, &GLOBAL, false)?;
    rt.declare_globals(&code.globals)?;
    let this = rt.global().into();
    let function: Value = rt.closure(code, this, Value::UNDEFINED).into();
    rt.run_closure(&function, Value::UNDEFINED, Value::UNDEFINED, &[], false)
}

/// What a call that may be a direct eval does.
pub(crate) enum Direct {
    /// Calls the function as any other: it is not the realm's `eval`.
    Call,
    /// Gives this value: what `eval` gives back for an argument that is not a string.
    Done(Value),
    /// Calls this function, which runs the eval's code.
    Enter(Value),
}

impl Runtime {
    /// A direct eval's call of `function` with the arguments `args`, in the frame whose
    /// registers start at `base`, where `code`'s constant `scope` describes the caller's
    /// scope. The variables of the eval's code that the realm's global object takes are
    /// declared before its function is given to call.
    pub(crate) fn direct_eval(
        &mut self,
        function: &Value,
        args: &[Value],
        code: &Ref<Code>,
        scope: u32,
        base: usize,
    ) -> Result<Direct, Exception> {
        let eval = self.intrinsic(crate::realm::Intrinsic::Eval);
        if function.bits() != eval.bits() {
            return Ok(Direct::Call);
        }
        let Some(text) = args.first().and_then(JsString::from_value) else {
            return Ok(Direct::Done(
                args.first().cloned().unwrap_or(Value::UNDEFINED),
            ));
        };
        self.can_compile_strings()?;
        let Constant::Eval(scope) = &code.constants[scope as usize] else {
            unreachable!("a direct eval's scope");
        };
        // `super.x` is allowed where the caller has a home object.
        let callee = scope
            .callee
            .map(|named| self.stack[base + scope.register(named) as usize].clone());
        let home = callee.and_then(|callee| match self.function(&callee) {
            Some(crate::object::Function {
                kind: FunctionKind::Closure { home, .. },
                ..
            }) => Some(!home.is_undefined()),
            _ => None,
        });
        let name = code.source.name.clone();
        let (compiled, regs) = self.compile_eval(&name, &text, scope, home.unwrap_or(false))?;
        let captures: Vec<Value> = regs
            .iter()
            .map(|register| self.stack[base + *register as usize].clone())
            .collect();
        self.declare_globals(&compiled.globals)?;
        let frame = self.frames.last().expect("a frame is running");
        let (this, new_target) = (frame.this.clone(), frame.new_target.clone());
        let function = self.closure(compiled, this, new_target);
        let value: Value = function.clone().into();
        let object = self
            .heap
            .payload_mut::<JsObject>(&value)
            .expect("a function object");
        let Class::Function(made) = object.class_mut() else {
            unreachable!("a function object");
        };
        let FunctionKind::Closure { captures: kept, .. } = &mut made.kind else {
            unreachable!("a closure");
        };
        *kept = captures;
        self.heap.reaccount::<JsObject>(&function);
        Ok(Direct::Enter(value))
    }

    /// Calls the function of an eval's code that [`Runtime::direct_eval`] made: its frame
    /// gives its result to the register at `result` of the value stack.
    pub(crate) fn enter_eval(&mut self, function: &Value, result: usize) -> Result<(), Exception> {
        self.charge(1)?;
        let args = Args::Slice(&[]);
        self.enter_closure(
            function,
            Value::UNDEFINED,
            Value::UNDEFINED,
            args,
            result,
            false,
        )
    }

    /// Whether `object`, of a `with` statement or of an eval's variables, has the binding
    /// `name`: a property that `Symbol.unscopables` of a `with` object does not hide.
    pub(crate) fn scope_has(&mut self, object: &Value, name: &Name) -> Result<bool, Exception> {
        let object: Object = object.to_ref().expect("an object of a scope");
        if !self.has_property(&object, name.atom())? {
            return Ok(false);
        }
        if matches!(self.heap.get(&object).class(), Class::VarScope) {
            return Ok(true);
        }
        let receiver: Value = object.clone().into();
        let unscopables = self.get(&object, Atom::SYMBOL_UNSCOPABLES, &receiver)?;
        let Some(unscopables) = unscopables.to_ref::<JsObject>() else {
            return Ok(true);
        };
        let receiver: Value = unscopables.clone().into();
        let hidden = self.get(&unscopables, name.atom(), &receiver)?;
        Ok(!self.to_boolean(&hidden))
    }

    /// The value of the binding `name` of a scope's object: `undefined` once it is gone,
    /// or in strict code a `ReferenceError`.
    pub(crate) fn scope_get(&mut self, object: &Value, name: &Name, strict: bool) -> Completion {
        let object: Object = object.to_ref().expect("an object of a scope");
        if !self.has_property(&object, name.atom())? {
            return match strict {
                true => {
                    Err(self
                        .reference_error(&format!("{} is not defined", self.describe(name.atom()))))
                }
                false => Ok(Value::UNDEFINED),
            };
        }
        let receiver: Value = object.clone().into();
        self.get(&object, name.atom(), &receiver)
    }

    /// Assigns the binding `name` of a scope's object.
    pub(crate) fn scope_set(
        &mut self,
        object: &Value,
        name: &Name,
        value: Value,
        strict: bool,
    ) -> Result<(), Exception> {
        let object: Object = object.to_ref().expect("an object of a scope");
        let shown = |rt: &Runtime| rt.describe(name.atom());
        if !self.has_property(&object, name.atom())? && strict {
            return Err(self.reference_error(&format!("{} is not defined", shown(self))));
        }
        let receiver: Value = object.clone().into();
        if !self.set(&object, name, value, &receiver)? && strict {
            let message = format!("cannot assign to read-only '{}'", shown(self));
            return Err(self.type_error(&message));
        }
        Ok(())
    }

    /// Declares the variable `name` of an eval in its function's object of variables.
    pub(crate) fn scope_declare(&mut self, object: &Value, name: &Name) -> Result<(), Exception> {
        let object: Object = object.to_ref().expect("an object of a scope");
        if self.get_own_property(&object, name.atom())?.is_none() {
            let binding = Descriptor::data(Value::UNDEFINED, Flags::ALL);
            self.define_own_property(&object, name, &binding)?;
        }
        Ok(())
    }

    /// Binds the function `value` an eval declares in its function's object of variables.
    pub(crate) fn scope_define(
        &mut self,
        object: &Value,
        name: &Name,
        value: Value,
    ) -> Result<(), Exception> {
        let object: Object = object.to_ref().expect("an object of a scope");
        let binding = Descriptor::data(value, Flags::ALL);
        self.define_own_property(&object, name, &binding)?;
        Ok(())
    }

    /// A new object for the variables a sloppy direct eval declares in a function.
    pub(crate) fn var_scope(&mut self) -> Value {
        self.alloc_object(&Value::NULL, Vec::new(), Vec::new(), Class::VarScope)
            .into()
    }
}

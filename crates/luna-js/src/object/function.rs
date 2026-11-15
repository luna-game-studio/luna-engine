//! Function objects: what a function is called through, and native functions.

use super::{Class, Descriptor, Flags, JsObject, Object};
use crate::atom::{Atom, Name};
use crate::bytecode::{Code, CodeKind};
use crate::heap::{Ref, Tracer, Value};
use crate::realm::{Intrinsic, Realm};
use crate::runtime::{Exception, Runtime};
use crate::string::JsString;

/// What a call gives: a value, or the exception it threw.
pub type Completion = Result<Value, Exception>;

/// A function written in Rust. `this` is the receiver of a call and `undefined` when the
/// function is constructed; `args` are the arguments the caller passed, however many the
/// function declares.
pub type NativeFn = fn(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion;

/// What a native function is called with besides its receiver and arguments.
pub struct Call<'a> {
    /// The runtime the function runs in.
    pub rt: &'a mut Runtime,
    /// The realm the function belongs to.
    pub realm: Ref<Realm>,
    /// The data the function was created with.
    pub data: Value,
    /// The constructor `new` was applied to, when the function is constructed; `undefined`
    /// when it is called.
    pub new_target: Value,
}

/// What makes an object a function.
pub struct Function {
    /// The realm the function was created in.
    pub(crate) realm: Ref<Realm>,
    pub(crate) kind: FunctionKind,
}

pub(crate) enum FunctionKind {
    Native {
        /// What a call runs.
        call: NativeFn,
        /// What `new` runs, when the function is a constructor.
        construct: Option<NativeFn>,
        data: Value,
    },
    /// A function compiled from source.
    Closure {
        code: Ref<Code>,
        /// The variable references the code captures, as its `GetCapture`s number them.
        captures: Vec<Value>,
        /// An arrow's `this` and `new.target`: those of the code that created it.
        this: Value,
        new_target: Value,
    },
}

/// What a call runs.
pub(crate) enum Callee {
    Native(NativeFn, Value),
    Closure,
}

/// `Function.prototype.toString`: the source text of a function compiled from source, and
/// for a native one a form that no parser takes.
pub(crate) fn function_to_string(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let source = match rt.function(&this).map(|function| &function.kind) {
        Some(FunctionKind::Closure { code, .. }) => {
            let (start, end) = code.span;
            Some(code.source.text[start as usize..end as usize].to_string())
        }
        Some(FunctionKind::Native { .. }) => None,
        None => {
            return Err(rt.type_error("Function.prototype.toString needs a function as its this"));
        }
    };
    let Some(source) = source else {
        let name = rt.get_v(&this, Atom::NAME)?;
        let name = JsString::from_value(&name).unwrap_or_else(|| rt.string(""));
        let (start, end) = (rt.string("function "), rt.string("() { [native code] }"));
        let start = rt.concat(&start, &name);
        return Ok(rt.concat(&start, &end).into());
    };
    Ok(rt.string(&source).into())
}

/// The function that throws a `TypeError` whatever it is called with: what reads and
/// writes `callee` of the `arguments` of strict code.
pub(crate) fn throw_type_error(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Err(call
        .rt
        .type_error("'callee' may not be read or written in strict code"))
}

impl Function {
    /// A function of `realm` that runs `call` and is not a constructor.
    pub(crate) fn native(realm: Ref<Realm>, call: NativeFn) -> Function {
        let (construct, data) = (None, Value::UNDEFINED);
        Function {
            realm,
            kind: FunctionKind::Native {
                call,
                construct,
                data,
            },
        }
    }

    /// What a function counts for beyond its object.
    pub(super) fn accounted(&self) -> u64 {
        match &self.kind {
            FunctionKind::Native { .. } => 48,
            FunctionKind::Closure { captures, .. } => 72 + 8 * captures.len() as u64,
        }
    }

    pub(super) fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.cell(&self.realm);
        match &self.kind {
            FunctionKind::Native { data, .. } => tracer.value(data),
            FunctionKind::Closure {
                code,
                captures,
                this,
                new_target,
            } => {
                tracer.cell(code);
                captures.iter().for_each(|capture| tracer.value(capture));
                tracer.value(this);
                tracer.value(new_target);
            }
        }
    }
}

impl Runtime {
    pub(crate) fn function<'a>(&'a self, value: &'a Value) -> Option<&'a Function> {
        match &self.heap.payload::<JsObject>(value)?.class {
            Class::Function(function) => Some(function),
            _ => None,
        }
    }

    /// Whether `value` is a function.
    pub fn is_callable(&self, value: &Value) -> bool {
        self.function(value).is_some()
    }

    /// Whether `value` is a function `new` can be applied to.
    pub fn is_constructor(&self, value: &Value) -> bool {
        self.function(value)
            .is_some_and(|function| match &function.kind {
                FunctionKind::Native { construct, .. } => construct.is_some(),
                FunctionKind::Closure { code, .. } => code.kind == CodeKind::Function,
            })
    }

    /// The realm the function `value` belongs to.
    pub fn function_realm(&self, value: &Value) -> Option<Ref<Realm>> {
        self.function(value).map(|function| function.realm.clone())
    }

    /// A function object of `realm` whose prototype is `proto`, with its `length` and
    /// `name`: read-only, hidden, configurable.
    pub(crate) fn function_object(
        &mut self,
        proto: &Value,
        function: Function,
        name: &JsString,
        length: u32,
    ) -> Object {
        let class = Class::Function(Box::new(function));
        let object = self.alloc_object(proto, Vec::new(), Vec::new(), class);
        let fixed = |value| Descriptor::data(value, Flags::CONFIGURABLE);
        let length = fixed(super::length_value(length));
        self.ordinary_define_own_property(&object, &Name::fixed(Atom::LENGTH), &length);
        let name = fixed(name.clone().into());
        self.ordinary_define_own_property(&object, &Name::fixed(Atom::NAME), &name);
        object
    }

    fn native(&mut self, name: &str, length: u32, kind: FunctionKind) -> Object {
        let realm = self.realm();
        let proto = self.intrinsic(Intrinsic::FunctionPrototype);
        let name = JsString::from_str(&mut self.heap, name);
        self.function_object(&proto, Function { realm, kind }, &name, length)
    }

    /// A function of the current realm that runs `call`, with `data` for it to read.
    pub fn native_function(
        &mut self,
        name: &str,
        length: u32,
        call: NativeFn,
        data: Value,
    ) -> Object {
        let construct = None;
        self.native(
            name,
            length,
            FunctionKind::Native {
                call,
                construct,
                data,
            },
        )
    }

    /// A function of the current realm that runs `call` when it is called and `construct`
    /// when `new` is applied to it.
    pub fn native_constructor(
        &mut self,
        name: &str,
        length: u32,
        call: NativeFn,
        construct: NativeFn,
        data: Value,
    ) -> Object {
        let construct = Some(construct);
        self.native(
            name,
            length,
            FunctionKind::Native {
                call,
                construct,
                data,
            },
        )
    }

    /// Runs a native function in its realm.
    fn run_native(
        &mut self,
        realm: Ref<Realm>,
        function: NativeFn,
        data: Value,
        new_target: Value,
        this: Value,
        args: &[Value],
    ) -> Completion {
        let caller = self.realm.replace(realm.clone());
        let mut call = Call {
            rt: self,
            realm,
            data,
            new_target,
        };
        let completion = function(&mut call, this, args);
        self.realm = caller;
        completion
    }

    /// A function object of the current realm for `code`, with no captured variable yet;
    /// `this` and `new_target` are those an arrow keeps.
    pub(crate) fn closure(&mut self, code: Ref<Code>, this: Value, new_target: Value) -> Object {
        let realm = self.realm();
        let proto = self.intrinsic(Intrinsic::FunctionPrototype);
        let (name, length, constructs) = (
            code.name.clone(),
            code.length,
            code.kind == CodeKind::Function,
        );
        let kind = FunctionKind::Closure {
            code,
            captures: Vec::new(),
            this,
            new_target,
        };
        let function = self.function_object(&proto, Function { realm, kind }, &name, length);
        if constructs {
            // shortcut: every function that can construct gets its prototype object when it
            // is created; QuickJS makes it on the first read, which matters once closures
            // are created in hot loops.
            let prototype = self.new_object();
            let hidden = Flags::WRITABLE.with(Flags::CONFIGURABLE);
            let constructor = Descriptor::data(function.clone().into(), hidden);
            self.ordinary_define_own_property(
                &prototype,
                &Name::fixed(Atom::CONSTRUCTOR),
                &constructor,
            );
            let prototype = Descriptor::data(prototype.into(), Flags::WRITABLE);
            self.ordinary_define_own_property(&function, &Name::fixed(Atom::PROTOTYPE), &prototype);
        }
        function
    }

    /// What a call of `function` runs, and the realm it runs in.
    pub(crate) fn callee(&self, function: &Value) -> Option<(Callee, Ref<Realm>)> {
        let function = self.function(function)?;
        let callee = match &function.kind {
            FunctionKind::Native { call, data, .. } => Callee::Native(*call, data.clone()),
            FunctionKind::Closure { .. } => Callee::Closure,
        };
        Some((callee, function.realm.clone()))
    }

    /// ECMA-262's OrdinaryCreateFromConstructor: a new object whose prototype is the
    /// `prototype` of `new_target`, or the intrinsic `default` when that is not an object.
    pub fn create_from_constructor(
        &mut self,
        new_target: &Value,
        default: Intrinsic,
    ) -> Result<Object, Exception> {
        let mut proto = self.get_v(new_target, Atom::PROTOTYPE)?;
        if !proto.is::<JsObject>() {
            // The fallback is the intrinsic of the constructor's realm.
            let realm = self.function_realm(new_target);
            let realm = realm.unwrap_or_else(|| self.realm());
            proto = self.heap.get(&realm).intrinsic(default);
        }
        Ok(self.object_with_proto(&proto))
    }

    /// Calls `function` with `this` as its receiver.
    pub fn call(&mut self, function: &Value, this: &Value, args: &[Value]) -> Completion {
        match self.callee(function) {
            None => Err(self.type_error("the value called is not a function")),
            Some((Callee::Native(call, data), realm)) => {
                self.run_native(realm, call, data, Value::UNDEFINED, this.clone(), args)
            }
            Some((Callee::Closure, _)) => {
                let (this, new_target) = (this.clone(), Value::UNDEFINED);
                self.run_closure(function, this, new_target, args, false)
            }
        }
    }

    /// Applies `new` to `function`, with `new_target` as the constructor `new` named.
    pub fn construct(
        &mut self,
        function: &Value,
        args: &[Value],
        new_target: &Value,
    ) -> Completion {
        if !self.is_constructor(function) {
            return Err(self.type_error("the value constructed is not a constructor"));
        }
        let callee = self.function(function).expect("a constructor");
        let realm = callee.realm.clone();
        match &callee.kind {
            FunctionKind::Native {
                construct, data, ..
            } => {
                let construct = construct.expect("a constructor");
                let (data, this) = (data.clone(), Value::UNDEFINED);
                self.run_native(realm, construct, data, new_target.clone(), this, args)
            }
            FunctionKind::Closure { .. } => {
                let this = self.create_from_constructor(new_target, Intrinsic::ObjectPrototype)?;
                self.run_closure(function, this.into(), new_target.clone(), args, true)
            }
        }
    }
}

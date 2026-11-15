//! Function objects: what a function is called through, and native functions.

use super::{Class, Descriptor, Flags, JsObject, Object};
use crate::atom::{Atom, Name};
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
        48
    }

    pub(super) fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.cell(&self.realm);
        match &self.kind {
            FunctionKind::Native { data, .. } => tracer.value(data),
        }
    }
}

impl Runtime {
    fn function<'a>(&'a self, value: &'a Value) -> Option<&'a Function> {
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
            .is_some_and(|function| match function.kind {
                FunctionKind::Native { construct, .. } => construct.is_some(),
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

    /// Calls `function` with `this` as its receiver.
    pub fn call(&mut self, function: &Value, this: &Value, args: &[Value]) -> Completion {
        let Some(callee) = self.function(function) else {
            return Err(self.type_error("the value called is not a function"));
        };
        let realm = callee.realm.clone();
        match &callee.kind {
            FunctionKind::Native { call, data, .. } => {
                let (call, data) = (*call, data.clone());
                self.run_native(realm, call, data, Value::UNDEFINED, this.clone(), args)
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
        let callee = self.function(function);
        let Some((realm, kind)) = callee.map(|callee| (callee.realm.clone(), &callee.kind)) else {
            return Err(self.type_error("the value constructed is not a constructor"));
        };
        match kind {
            FunctionKind::Native {
                construct: Some(construct),
                data,
                ..
            } => {
                let (construct, data, this) = (*construct, data.clone(), Value::UNDEFINED);
                self.run_native(realm, construct, data, new_target.clone(), this, args)
            }
            FunctionKind::Native {
                construct: None, ..
            } => Err(self.type_error("the value constructed is not a constructor")),
        }
    }
}

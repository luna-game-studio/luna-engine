//! Function objects: what a function is called through, and native functions.

use super::{Class, Descriptor, Flags, JsObject, Object};
use crate::atom::{Atom, Name};
use crate::bytecode::{Code, CodeKind};
use crate::heap::{Copier, Ref, Tracer, Value};
use crate::limits::{BYTES_PER_UNIT, MAX_ARGUMENTS, MAX_REENTRIES};
use crate::realm::{Intrinsic, Realm};
use crate::runtime::{Exception, Room, Runtime};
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

impl Call<'_> {
    /// The data the embedder gave the function's realm, when it is a `T`.
    pub fn host<T: std::any::Any + Send + Sync>(&self) -> Option<std::sync::Arc<T>> {
        let data = self.rt.heap.get(&self.realm).host_data.clone()?;
        data.downcast::<T>().ok()
    }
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
        /// A method's home object, where `super` starts from; `undefined` for a function
        /// that does not use `super`.
        home: Value,
        /// A class constructor's initializer of the instance's fields and private methods,
        /// a method run on each new instance; `undefined` when the class has none.
        fields: Value,
    },
}

/// What makes an object a bound function: the function it calls, with the receiver and the
/// first arguments it calls it with.
pub struct Bound {
    pub(crate) target: Value,
    /// The function at the end of the chain of bound functions: `target`, or its `end`.
    pub(crate) end: Value,
    pub(crate) this: Value,
    pub(crate) args: Vec<Value>,
}

impl Bound {
    /// Its copy for the heap `copier` copies into.
    pub(crate) fn copy(&self, copier: &mut Copier<'_>) -> Bound {
        Bound {
            target: copier.value(&self.target),
            end: copier.value(&self.end),
            this: copier.value(&self.this),
            args: self.args.iter().map(|value| copier.value(value)).collect(),
        }
    }
}

/// What a call of a bound function runs in the end.
struct Unbound {
    target: Value,
    this: Value,
    args: Vec<Value>,
    new_target: Value,
    /// The room the arguments take under the memory cap, held while the call runs.
    _room: Ref<Room>,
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
            Some(code.source.units(start, end))
        }
        Some(FunctionKind::Native { .. }) | None if rt.is_callable(&this) => None,
        _ => {
            return Err(rt.type_error("Function.prototype.toString needs a function as its this"));
        }
    };
    let Some(source) = source else {
        // The text QuickJS gives a function that has no source, around its current name; a
        // bound function's name, `bound` and its target's, is no property name, so it has
        // none there.
        let name = match rt.bound(&this) {
            Some(_) => Value::UNDEFINED,
            None => rt.get_v(&this, Atom::NAME)?,
        };
        let name = match name.is_undefined() {
            true => rt.string(""),
            false => rt.to_string(&name)?,
        };
        let (start, end) = (
            rt.string("function "),
            rt.string("() {\n    [native code]\n}"),
        );
        let start = rt.concat(&start, &name)?;
        return Ok(rt.concat(&start, &end)?.into());
    };
    rt.charge(source.len() as u64 / BYTES_PER_UNIT)?;
    Ok(crate::string::JsString::from_utf16(&mut rt.heap, &source).into())
}

/// The function that throws a `TypeError`: what reads and writes `callee` of the
/// `arguments` of strict code, and `caller` and `arguments` of a function. As official
/// QuickJS's, it gives `undefined` instead when it is called with no argument on a sloppy
/// function that has a `prototype`, which is reading `caller` or `arguments` of one.
pub(crate) fn throw_type_error(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let sloppy = match call.rt.function(&this).map(|function| &function.kind) {
        Some(FunctionKind::Closure { code, .. }) => code.kind == CodeKind::Function && !code.strict,
        _ => false,
    };
    if sloppy && args.is_empty() {
        return Ok(Value::UNDEFINED);
    }
    Err(call.rt.type_error(
        "'callee' of strict arguments and 'caller' and 'arguments' of a function may not be read or written",
    ))
}

impl Function {
    /// The function's copy for the heap `copier` copies into.
    pub(crate) fn copy(&self, copier: &mut Copier<'_>) -> Function {
        let kind = match &self.kind {
            FunctionKind::Native {
                call,
                construct,
                data,
            } => FunctionKind::Native {
                call: *call,
                construct: *construct,
                data: copier.value(data),
            },
            FunctionKind::Closure {
                code,
                captures,
                this,
                new_target,
                home,
                fields,
            } => FunctionKind::Closure {
                code: copier.cell(code),
                captures: captures.iter().map(|value| copier.value(value)).collect(),
                this: copier.value(this),
                new_target: copier.value(new_target),
                home: copier.value(home),
                fields: copier.value(fields),
            },
        };
        Function {
            realm: copier.cell(&self.realm),
            kind,
        }
    }

    /// The data of a native function.
    pub(crate) fn native_data(&self) -> Option<&Value> {
        match &self.kind {
            FunctionKind::Native { data, .. } => Some(data),
            FunctionKind::Closure { .. } => None,
        }
    }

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
            FunctionKind::Closure { captures, .. } => 88 + 8 * captures.len() as u64,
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
                home,
                fields,
            } => {
                tracer.cell(code);
                captures.iter().for_each(|capture| tracer.value(capture));
                tracer.value(this);
                tracer.value(new_target);
                tracer.value(home);
                tracer.value(fields);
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

    /// What makes `value` a bound function, when it is one.
    pub(crate) fn bound<'a>(&'a self, value: &'a Value) -> Option<&'a Bound> {
        match &self.heap.payload::<JsObject>(value)?.class {
            Class::BoundFunction(bound) => Some(bound),
            _ => None,
        }
    }

    /// The function a call of `value` ends in: `value` itself unless it is a bound function,
    /// whose target it is, or its target's.
    fn bound_target(&self, value: &Value) -> Value {
        match self.bound(value) {
            Some(bound) => bound.end.clone(),
            None => value.clone(),
        }
    }

    /// Whether `value` is a function.
    pub fn is_callable(&self, value: &Value) -> bool {
        self.function(value).is_some()
            || self.bound(value).is_some()
            || self.proxy(value).is_some_and(|proxy| proxy.callable)
    }

    /// Whether `value` is a function `new` can be applied to.
    pub fn is_constructor(&self, value: &Value) -> bool {
        let target = self.bound_target(value);
        if let Some(proxy) = self.proxy(&target) {
            return proxy.constructor;
        }
        self.function(&target)
            .is_some_and(|function| match &function.kind {
                FunctionKind::Native { construct, .. } => construct.is_some(),
                FunctionKind::Closure { code, .. } => code.kind.constructs(),
            })
    }

    /// Whether `value` is a class's constructor, which a call without `new` refuses.
    pub(crate) fn is_class_constructor(&self, value: &Value) -> bool {
        match self.function(value).map(|function| &function.kind) {
            Some(FunctionKind::Closure { code, .. }) => code.kind.is_class_constructor(),
            _ => false,
        }
    }

    /// ECMA-262's GetFunctionRealm: the realm the function `value` belongs to, a bound
    /// function's or a proxy's its target's, a unit of fuel a proxy along the way; `None`
    /// for what has none, which the current realm stands for. A revoked proxy is a
    /// `TypeError`.
    pub fn function_realm(&mut self, value: &Value) -> Result<Option<Ref<Realm>>, Exception> {
        let mut target = self.bound_target(value);
        while self.proxy(&target).is_some() {
            self.charge(1)?;
            let (inner, _) = self.proxy_parts(&target)?;
            target = self.bound_target(&inner.into());
        }
        Ok(self
            .function(&target)
            .map(|function| function.realm.clone()))
    }

    /// A function that calls `target` with `this` as its receiver and `args` before the
    /// arguments it is called with. Its prototype is `target`'s.
    pub(crate) fn bound_function(
        &mut self,
        target: &Value,
        this: Value,
        args: Vec<Value>,
    ) -> Result<Object, Exception> {
        let proto = match target.to_ref::<JsObject>() {
            Some(object) => self.get_prototype_of(&object)?,
            None => Value::NULL,
        };
        let end = self.bound_target(target);
        let target = target.clone();
        let bound = Bound {
            target,
            end,
            this,
            args,
        };
        let class = Class::BoundFunction(Box::new(bound));
        Ok(self.alloc_object(&proto, Vec::new(), Vec::new(), class))
    }

    /// What a call of the bound function `function` runs in the end, when it passes `args`
    /// and, for a construction, names `new_target`. Each step along the chain is a unit of
    /// fuel, taken as it is walked, and each argument one; the merged arguments are counted
    /// against the memory cap before they are made.
    fn unbind(
        &mut self,
        function: &Value,
        args: &[Value],
        new_target: &Value,
    ) -> Result<Option<Unbound>, Exception> {
        if self.bound(function).is_none() {
            return Ok(None);
        }
        self.charge(args.len() as u64)?;
        let (mut new_target, mut count, mut this) =
            (new_target.clone(), args.len(), Value::UNDEFINED);
        let mut current = function.clone();
        while let Some(bound) = self.bound(&current) {
            let (target, added) = (bound.target.clone(), bound.args.len());
            this = bound.this.clone();
            if new_target.bits() == current.bits() {
                new_target = target.clone();
            }
            current = target;
            count += added;
            self.charge(1 + added as u64)?;
            if count > MAX_ARGUMENTS {
                return Err(self.range_error("too many arguments in a function call"));
            }
        }
        let room = self.room(count as u64 * Room::VALUE)?;
        // The list is filled from its end: the call's arguments, then each bound function's
        // before those of the one that bound it.
        let mut merged = vec![Value::UNDEFINED; count];
        let mut end = count - args.len();
        merged[end..].clone_from_slice(args);
        let mut outer = function.clone();
        while let Some(bound) = self.bound(&outer) {
            let start = end - bound.args.len();
            merged[start..end].clone_from_slice(&bound.args);
            end = start;
            let next = bound.target.clone();
            outer = next;
        }
        Ok(Some(Unbound {
            target: current,
            this,
            args: merged,
            new_target,
            _room: room,
        }))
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
        // Native code calling native code nests on the Rust stack: a re-entry.
        let nested = self.in_native;
        if nested && self.reentries == MAX_REENTRIES {
            return Err(self.range_error("Maximum call stack size exceeded"));
        }
        self.charge(1)?;
        self.reentries += u32::from(nested);
        self.in_native = true;
        let caller = self.realm.replace(realm.clone());
        let mut call = Call {
            rt: self,
            realm,
            data,
            new_target,
        };
        let completion = function(&mut call, this, args);
        self.realm = caller;
        self.in_native = nested;
        self.reentries -= u32::from(nested);
        completion
    }

    /// A function object of the current realm for `code`, with no captured variable yet;
    /// `this` and `new_target` are those an arrow keeps.
    pub(crate) fn closure(&mut self, code: Ref<Code>, this: Value, new_target: Value) -> Object {
        self.closure_capturing(code, this, new_target, Vec::new())
    }

    /// [`Runtime::closure`] with the variable references and values it captures, counted
    /// in its size as it is made.
    pub(crate) fn closure_capturing(
        &mut self,
        code: Ref<Code>,
        this: Value,
        new_target: Value,
        captures: Vec<Value>,
    ) -> Object {
        let realm = self.realm();
        let (proto, generators) = match code.kind {
            CodeKind::Generator => (
                Intrinsic::GeneratorFunctionPrototype,
                Some(Intrinsic::GeneratorPrototype),
            ),
            CodeKind::AsyncGenerator => (
                Intrinsic::AsyncGeneratorFunctionPrototype,
                Some(Intrinsic::AsyncGeneratorPrototype),
            ),
            CodeKind::Async | CodeKind::AsyncArrow => (Intrinsic::AsyncFunctionPrototype, None),
            _ => (Intrinsic::FunctionPrototype, None),
        };
        let proto = self.intrinsic(proto);
        let (name, length, constructs) = (
            code.name.clone(),
            code.length,
            code.kind == CodeKind::Function,
        );
        let kind = FunctionKind::Closure {
            code,
            captures,
            this,
            new_target,
            home: Value::UNDEFINED,
            fields: Value::UNDEFINED,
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
        } else if let Some(generators) = generators {
            // What the function's generators inherit from: an object of their own.
            let proto = self.intrinsic(generators);
            let prototype = self.object_with_proto(&proto);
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

    /// ECMA-262's GetPrototypeFromConstructor: the `prototype` of `new_target`, or the
    /// intrinsic `default` of its realm when that is not an object.
    pub fn prototype_from_constructor(
        &mut self,
        new_target: &Value,
        default: Intrinsic,
    ) -> Result<Value, Exception> {
        let proto = self.get_v(new_target, Atom::PROTOTYPE)?;
        if proto.is::<JsObject>() {
            return Ok(proto);
        }
        let realm = self.function_realm(new_target)?;
        let realm = realm.unwrap_or_else(|| self.realm());
        Ok(self.heap.get(&realm).intrinsic(default))
    }

    /// ECMA-262's OrdinaryCreateFromConstructor: a new object whose prototype is the
    /// `prototype` of `new_target`, or the intrinsic `default` when that is not an object.
    pub fn create_from_constructor(
        &mut self,
        new_target: &Value,
        default: Intrinsic,
    ) -> Result<Object, Exception> {
        let proto = self.prototype_from_constructor(new_target, default)?;
        Ok(self.object_with_proto(&proto))
    }

    /// The `this` a construction of the closure `function` starts with: a new object, or for
    /// a derived class's constructor none until `super()` gives it one.
    pub(crate) fn construct_this(
        &mut self,
        function: &Value,
        new_target: &Value,
    ) -> Result<Value, Exception> {
        let derived = match self.function(function).map(|function| &function.kind) {
            Some(FunctionKind::Closure { code, .. }) => code.kind == CodeKind::DerivedConstructor,
            _ => false,
        };
        match derived {
            true => Ok(Value::UNINITIALIZED),
            false => Ok(self
                .create_from_constructor(new_target, Intrinsic::ObjectPrototype)?
                .into()),
        }
    }

    /// Calls `function` with `this` as its receiver.
    pub fn call(&mut self, function: &Value, this: &Value, args: &[Value]) -> Completion {
        if let Some(unbound) = self.unbind(function, args, &Value::UNDEFINED)? {
            return self.call(&unbound.target, &unbound.this, &unbound.args);
        }
        if self.proxy(function).is_some_and(|proxy| proxy.callable) {
            return self.proxy_call(function, this, args);
        }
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
        // `new` on a bound function constructs its target, which is also what `new.target`
        // is unless a subclass was named.
        if let Some(unbound) = self.unbind(function, args, new_target)? {
            return self.construct(&unbound.target, &unbound.args, &unbound.new_target);
        }
        if self.proxy(function).is_some() {
            return self.proxy_construct(function, args, new_target);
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
                let this = self.construct_this(function, new_target)?;
                self.run_closure(function, this, new_target.clone(), args, true)
            }
        }
    }
}

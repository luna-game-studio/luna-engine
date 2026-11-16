//! What classes need at run time: heritage, constructors, methods, home objects and `super`.

use crate::atom::{Atom, Name};
use crate::heap::Value;
use crate::object::{Class, Descriptor, Flags, FunctionKind, JsObject};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};

impl Runtime {
    /// Sets a closure's home object, or with `fields` a class constructor's instance
    /// initializer.
    pub(super) fn set_closure_field(&mut self, function: &Value, value: Value, fields: bool) {
        let object = self.heap.payload_mut::<JsObject>(function);
        let Some(Class::Function(function)) = object.map(JsObject::class_mut) else {
            unreachable!("a function the code made");
        };
        let FunctionKind::Closure {
            home, fields: init, ..
        } = &mut function.kind
        else {
            unreachable!("a closure");
        };
        match fields {
            true => *init = value,
            false => *home = value,
        }
    }

    /// A class constructor's instance initializer, or `undefined`.
    pub(super) fn closure_fields(&self, function: &Value) -> Value {
        match self.function(function).map(|function| &function.kind) {
            Some(FunctionKind::Closure { fields, .. }) => fields.clone(),
            _ => Value::UNDEFINED,
        }
    }

    /// ECMA-262's ClassDefinitionEvaluation for the heritage: the prototype of the class's
    /// prototype and of its constructor.
    pub(super) fn class_heritage(&mut self, heritage: &Value) -> Result<(Value, Value), Exception> {
        let function_prototype = self.intrinsic(Intrinsic::FunctionPrototype);
        if heritage.is_null() {
            return Ok((Value::NULL, function_prototype));
        }
        if !self.is_constructor(heritage) {
            let message = format!(
                "the class extends {}, which is not a constructor",
                self.show(heritage)
            );
            return Err(self.type_error(&message));
        }
        let prototype = self.get_v(heritage, Atom::PROTOTYPE)?;
        if !prototype.is::<JsObject>() && !prototype.is_null() {
            return Err(
                self.type_error("the prototype of the class's heritage is not an object or null")
            );
        }
        Ok((prototype, heritage.clone()))
    }

    /// Makes `function` the constructor of a class: its prototype `parent` unless that is
    /// `undefined`, its `prototype` and home object the object `prototype`, whose
    /// `constructor` it is.
    pub(super) fn make_class(
        &mut self,
        function: &Value,
        parent: &Value,
        prototype: &Value,
    ) -> Result<(), Exception> {
        let object = function
            .to_ref::<JsObject>()
            .expect("a function the code made");
        if !parent.is_undefined() {
            self.set_prototype_of(&object, parent)?;
        }
        let key = Name::fixed(Atom::PROTOTYPE);
        self.define(&object, &key, prototype.clone(), Flags::NONE);
        let proto = prototype
            .to_ref::<JsObject>()
            .expect("an object the code made");
        let hidden = Flags::WRITABLE.with(Flags::CONFIGURABLE);
        self.define(
            &proto,
            &Name::fixed(Atom::CONSTRUCTOR),
            function.clone(),
            hidden,
        );
        self.set_closure_field(function, prototype.clone(), false);
        Ok(())
    }

    /// A class's method, getter (`kind` 1) or setter (2) on `object`: not enumerable.
    pub(super) fn define_method(
        &mut self,
        object: &Value,
        key: &Value,
        function: Value,
        kind: u32,
    ) -> Result<(), Exception> {
        let object = object
            .to_ref::<JsObject>()
            .expect("an object the code made");
        let key = self.to_property_key(key)?;
        let on = Some(true);
        let descriptor = match kind {
            1 => Descriptor {
                get: Some(function),
                configurable: on,
                enumerable: Some(false),
                ..Descriptor::default()
            },
            2 => Descriptor {
                set: Some(function),
                configurable: on,
                enumerable: Some(false),
                ..Descriptor::default()
            },
            _ => Descriptor::data(function, Flags::WRITABLE.with(Flags::CONFIGURABLE)),
        };
        self.define_or_throw(&object, &key, &descriptor)
    }

    /// The prototype of the home object of `method`: where `super` property lookups start.
    pub(super) fn super_base(&mut self, method: &Value) -> Result<Value, Exception> {
        let home = match self.function(method).map(|function| &function.kind) {
            Some(FunctionKind::Closure { home, .. }) => home.clone(),
            _ => Value::UNDEFINED,
        };
        match home.to_ref::<JsObject>() {
            Some(home) => self.get_prototype_of(&home),
            None => Err(self.syntax_error("'super' is not valid here")),
        }
    }

    /// `super[key]`, read with `this` as the receiver.
    pub(super) fn get_super(
        &mut self,
        base: &Value,
        key: &Name,
        this: &Value,
    ) -> Result<Value, Exception> {
        let base = self.to_object(base)?;
        self.get(&base, key.atom(), this)
    }

    /// `super[key] = value`, set on `this`.
    pub(super) fn set_super(
        &mut self,
        base: &Value,
        key: &Name,
        value: Value,
        this: &Value,
        strict: bool,
    ) -> Result<(), Exception> {
        let base = self.to_object(base)?;
        if !self.set(&base, key, value, this)? && strict {
            let message = format!("cannot assign to property '{}'", self.describe(key.atom()));
            return Err(self.type_error(&message));
        }
        Ok(())
    }
}

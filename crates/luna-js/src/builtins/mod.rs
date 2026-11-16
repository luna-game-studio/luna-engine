//! The built-in objects a realm starts with: the global object and the fundamental objects
//! of ECMA-262, and of the later clauses what test262's harness cannot load without.

#![forbid(unsafe_code)]

mod annex_b;
mod array;
pub(crate) mod array_buffer;
mod async_;
pub(crate) mod atomics;
mod bigint;
mod boolean;
mod data_view;
pub(crate) mod date;
mod date_parse;
mod error;
pub(crate) mod finalization_registry;
mod function;
mod generator;
mod global;
pub(crate) mod iterator;
pub(crate) mod json;
pub(crate) mod map;
mod math;
mod number;
mod object;
pub(crate) mod promise;
mod proxy;
mod reflect;
pub(crate) mod regexp;
mod set;
mod shared_array_buffer;
mod string;
mod symbol;
pub(crate) mod typed_array;
mod uri;
pub(crate) mod weak;
pub(crate) mod weak_ref;

use crate::atom::{Atom, Name};
use crate::heap::{Ref, Value};
use crate::object::{Descriptor, Flags, JsObject, NativeFn, Object};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Room, Runtime};

/// The attributes of a built-in's methods and of the global object's functions: writable
/// and configurable, not enumerable.
pub(crate) const HIDDEN: Flags = Flags::WRITABLE.with(Flags::CONFIGURABLE);

/// `value` as a Number value: an int32 when it is one, as an operator's result is.
pub(crate) fn number(value: f64) -> Value {
    let int = value as i32;
    match f64::from(int) == value && (int != 0 || value.is_sign_positive()) {
        true => Value::int32(int),
        false => Value::number(value),
    }
}

/// The argument at `index`, or `undefined` when the call passed fewer.
pub(crate) fn arg(args: &[Value], index: usize) -> Value {
    args.get(index).cloned().unwrap_or(Value::UNDEFINED)
}

/// Creates the built-in objects of the current realm, which has its global object and the
/// prototypes the engine itself needs.
pub(crate) fn install(rt: &mut Runtime) {
    object::install(rt);
    function::install(rt);
    error::install(rt);
    array::install(rt);
    string::install(rt);
    boolean::install(rt);
    symbol::install(rt);
    math::install(rt);
    reflect::install(rt);
    proxy::install(rt);
    iterator::install(rt);
    map::install(rt);
    set::install(rt);
    weak::install(rt);
    array_buffer::install(rt);
    shared_array_buffer::install(rt);
    typed_array::install(rt);
    data_view::install(rt);
    atomics::install(rt);
    generator::install(rt);
    promise::install(rt);
    weak_ref::install(rt);
    finalization_registry::install(rt);
    async_::install(rt);
    number::install(rt);
    bigint::install(rt);
    json::install(rt);
    date::install(rt);
    regexp::install(rt);
    #[cfg(feature = "intl")]
    crate::intl::install(rt);
    // Last: the global object names what the others made.
    global::install(rt);
}

impl Runtime {
    /// Gives `object` the data property `key`, which it does not have.
    pub(crate) fn define(&mut self, object: &Object, key: &Name, value: Value, flags: Flags) {
        let defined = self.define_own_property(object, key, &Descriptor::data(value, flags));
        assert!(
            matches!(defined, Ok(true)),
            "a built-in object takes its properties"
        );
    }

    /// Gives `object` the function `name` as a method, and returns the function.
    pub(crate) fn method(
        &mut self,
        object: &Object,
        name: &str,
        length: u32,
        call: NativeFn,
    ) -> Object {
        let function = self.native_function(name, length, call, Value::UNDEFINED);
        let key = self.name(name);
        self.define(object, &key, function.clone().into(), HIDDEN);
        function
    }

    /// Gives `object` each of `methods`: a name, a `length` and what a call runs.
    pub(crate) fn methods(&mut self, object: &Object, methods: &[(&str, u32, NativeFn)]) {
        for (name, length, call) in methods {
            self.method(object, name, *length, *call);
        }
    }

    /// Gives `object` a method whose key is the well-known symbol `key`, called `name`.
    pub(crate) fn symbol_method(
        &mut self,
        object: &Object,
        key: Atom,
        name: &str,
        call: NativeFn,
        flags: Flags,
    ) {
        let function = self.native_function(name, 1, call, Value::UNDEFINED);
        self.define(object, &Name::fixed(key), function.into(), flags);
    }

    /// Gives `object` an accessor property `name` with a getter and no setter.
    pub(crate) fn getter(&mut self, object: &Object, name: &str, get: NativeFn) {
        let function = self.native_function(&format!("get {name}"), 0, get, Value::UNDEFINED);
        let key = self.name(name);
        let accessor = Descriptor::accessor(function.into(), Value::UNDEFINED, Flags::CONFIGURABLE);
        let defined = self.define_own_property(object, &key, &accessor);
        assert!(
            matches!(defined, Ok(true)),
            "a built-in object takes its properties"
        );
    }

    /// Makes `prototype` the `prototype` of the constructor `function`, and `function` its
    /// `constructor`. An intrinsic's keys are in the order official QuickJS has them, where
    /// these two come after the functions of each object.
    pub(crate) fn link(&mut self, function: &Object, prototype: &Object) {
        let (object, key) = (prototype.clone().into(), Name::fixed(Atom::PROTOTYPE));
        self.define(function, &key, object, Flags::NONE);
        let key = Name::fixed(Atom::CONSTRUCTOR);
        self.define(prototype, &key, function.clone().into(), HIDDEN);
    }

    /// The intrinsic `which` of the current realm, an object.
    pub(crate) fn intrinsic_object(&self, which: Intrinsic) -> Object {
        let object = self.intrinsic(which).to_ref::<JsObject>();
        object.expect("the realm has the intrinsic")
    }

    /// ECMA-262's ToIntegerOrInfinity.
    pub(crate) fn to_integer_or_infinity(&mut self, value: &Value) -> Result<f64, Exception> {
        let number = self.to_number(value)?;
        Ok(if number.is_nan() {
            0.0
        } else {
            number.trunc() + 0.0
        })
    }

    /// ECMA-262's LengthOfArrayLike: the `length` of `object` as an integer from 0 to
    /// 2^53 - 1.
    pub(crate) fn length_of(&mut self, object: &Object) -> Result<u64, Exception> {
        let length = self.get(object, Atom::LENGTH, &object.clone().into())?;
        let length = self.to_integer_or_infinity(&length)?;
        Ok(length.clamp(0.0, 9_007_199_254_740_991.0) as u64)
    }

    /// The property key the integer `index` is.
    pub(crate) fn index_key(&mut self, index: u64) -> Name {
        let small = u32::try_from(index).ok().and_then(Name::index);
        small.unwrap_or_else(|| self.name(&index.to_string()))
    }

    /// The element `index` of an array-like object.
    pub(crate) fn element(&mut self, object: &Object, index: u64) -> Result<Value, Exception> {
        let key = self.index_key(index);
        self.get(object, key.atom(), &object.clone().into())
    }

    /// ECMA-262's CreateListFromArrayLike: the elements of `value`, which is to be an
    /// object, at most `max` of them: a longer list is a `RangeError`, thrown before any
    /// element is read.
    pub(crate) fn list_from_array_like(
        &mut self,
        value: &Value,
        max: usize,
    ) -> Result<(Vec<Value>, Ref<Room>), Exception> {
        let Some(object) = value.to_ref::<JsObject>() else {
            return Err(self.type_error("the list of values is not an object"));
        };
        let too_long = |rt: &mut Runtime| rt.range_error("too many arguments in a function call");
        let dense =
            |rt: &Runtime, elements: &[Value]| elements.len() as u32 == rt.array_length(&object);
        if let Some(elements) = self.heap.get(&object).fast_elements()
            && dense(self, elements)
        {
            if elements.len() > max {
                return Err(too_long(self));
            }
            let length = elements.len() as u64;
            self.charge(length)?;
            let room = self.room(length * Room::VALUE)?;
            let elements = self.heap.get(&object).fast_elements().unwrap_or_default();
            return Ok((elements.to_vec(), room));
        }
        let length = self.length_of(&object)?;
        if length > max as u64 {
            return Err(too_long(self));
        }
        // The list is counted against the memory cap before it is made.
        let room = self.room(length.saturating_mul(Room::VALUE))?;
        let mut list = Vec::new();
        for index in 0..length {
            self.charge(1)?;
            list.push(self.element(&object, index)?);
        }
        Ok((list, room))
    }

    /// ECMA-262's CreateDataPropertyOrThrow.
    pub(crate) fn create_data_property(
        &mut self,
        object: &Object,
        key: &Name,
        value: Value,
    ) -> Result<(), Exception> {
        self.define_or_throw(object, key, &Descriptor::data(value, Flags::ALL))
    }

    /// ECMA-262's DefinePropertyOrThrow.
    pub(crate) fn define_or_throw(
        &mut self,
        object: &Object,
        key: &Name,
        descriptor: &Descriptor,
    ) -> Result<(), Exception> {
        if self.define_own_property(object, key, descriptor)? {
            return Ok(());
        }
        let message = format!("cannot define property '{}'", self.describe(key.atom()));
        Err(self.type_error(&message))
    }
}

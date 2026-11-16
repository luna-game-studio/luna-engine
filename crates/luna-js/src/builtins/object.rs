//! `Object`: the constructor, its functions and the methods of `%Object.prototype%`.

use super::arg;
use crate::atom::{Atom, Key, Name};
use crate::heap::Value;
use crate::object::{Call, Class, Completion, Descriptor, Flags, JsObject, Object, same_value};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Room, Runtime};

pub(super) fn install(rt: &mut Runtime) {
    let prototype = rt.intrinsic_object(Intrinsic::ObjectPrototype);
    rt.fix_prototype(&prototype);
    let object = rt.native_constructor("Object", 1, construct, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::Object, object.clone().into());
    rt.methods(
        &object,
        &[
            ("create", 2, create),
            ("getPrototypeOf", 1, get_prototype_of),
            ("setPrototypeOf", 2, set_prototype_of),
            ("defineProperty", 3, define_property),
            ("defineProperties", 2, define_properties),
            ("getOwnPropertyNames", 1, get_own_property_names),
            ("getOwnPropertySymbols", 1, get_own_property_symbols),
            ("groupBy", 2, super::map::object_group_by),
            ("keys", 1, keys),
            ("values", 1, values),
            ("entries", 1, entries),
            ("isExtensible", 1, is_extensible),
            ("preventExtensions", 1, prevent_extensions),
            ("getOwnPropertyDescriptor", 2, get_own_property_descriptor),
            ("getOwnPropertyDescriptors", 1, get_own_property_descriptors),
            ("is", 2, is),
            ("assign", 2, assign),
            ("seal", 1, seal),
            ("freeze", 1, freeze),
            ("isSealed", 1, is_sealed),
            ("isFrozen", 1, is_frozen),
            ("fromEntries", 1, from_entries),
            ("hasOwn", 2, has_own),
        ],
    );
    rt.methods(
        &prototype,
        &[
            ("toString", 0, to_string),
            ("toLocaleString", 0, to_locale_string),
            ("valueOf", 0, value_of),
            ("hasOwnProperty", 1, has_own_property),
            ("isPrototypeOf", 1, is_prototype_of),
            ("propertyIsEnumerable", 1, property_is_enumerable),
        ],
    );
    let get = rt.native_function("get __proto__", 0, get_proto, Value::UNDEFINED);
    let set = rt.native_function("set __proto__", 1, set_proto, Value::UNDEFINED);
    let accessor = Descriptor::accessor(get.into(), set.into(), Flags::CONFIGURABLE);
    let key = rt.name("__proto__");
    let defined = rt.define_own_property(&prototype, &key, &accessor);
    assert!(
        matches!(defined, Ok(true)),
        "a built-in object takes its properties"
    );
    rt.methods(
        &prototype,
        &[
            ("__defineGetter__", 2, define_getter),
            ("__defineSetter__", 2, define_setter),
            ("__lookupGetter__", 1, lookup_getter),
            ("__lookupSetter__", 1, lookup_setter),
        ],
    );
    rt.link(&object, &prototype);
}

/// `get Object.prototype.__proto__`.
fn get_proto(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let object = call.rt.to_object(&this)?;
    call.rt.get_prototype_of(&object)
}

/// `set Object.prototype.__proto__`: a value that is not an object or `null`, or a receiver
/// that is not an object, changes nothing.
fn set_proto(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    rt.require_object_coercible(&this)?;
    let proto = arg(args, 0);
    if !proto.is::<JsObject>() && !proto.is_null() {
        return Ok(Value::UNDEFINED);
    }
    if let Some(object) = this.to_ref::<JsObject>()
        && !rt.set_prototype_of(&object, &proto)?
    {
        return Err(rt.type_error("the object's prototype cannot be changed"));
    }
    Ok(Value::UNDEFINED)
}

fn define_getter(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    define_accessor(call.rt, this, args, false)
}

fn define_setter(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    define_accessor(call.rt, this, args, true)
}

/// `__defineGetter__` and `__defineSetter__`: an enumerable, configurable accessor half.
fn define_accessor(rt: &mut Runtime, this: Value, args: &[Value], setter: bool) -> Completion {
    let object = rt.to_object(&this)?;
    let function = arg(args, 1);
    if !rt.is_callable(&function) {
        return Err(rt.type_error("an accessor is a function"));
    }
    let mut descriptor = Descriptor {
        enumerable: Some(true),
        configurable: Some(true),
        ..Descriptor::default()
    };
    match setter {
        true => descriptor.set = Some(function),
        false => descriptor.get = Some(function),
    }
    let key = rt.to_property_key(&arg(args, 0))?;
    if !rt.define_own_property(&object, &key, &descriptor)? {
        return Err(rt.type_error("the property cannot be defined"));
    }
    Ok(Value::UNDEFINED)
}

fn lookup_getter(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    lookup_accessor(call.rt, this, args, false)
}

fn lookup_setter(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    lookup_accessor(call.rt, this, args, true)
}

/// `__lookupGetter__` and `__lookupSetter__`: the accessor half of the first property of
/// the key along the prototype chain, a unit of fuel each object.
fn lookup_accessor(rt: &mut Runtime, this: Value, args: &[Value], setter: bool) -> Completion {
    let mut object = rt.to_object(&this)?;
    let key = rt.to_property_key(&arg(args, 0))?;
    loop {
        rt.charge(1)?;
        if let Some(own) = rt.get_own_property(&object, key.atom())? {
            let half = if setter { own.set } else { own.get };
            return Ok(half.unwrap_or(Value::UNDEFINED));
        }
        match rt.get_prototype_of(&object)?.to_ref::<JsObject>() {
            Some(proto) => object = proto,
            None => return Ok(Value::UNDEFINED),
        }
    }
}

/// What `Object.keys`, `values` and `entries` list of each property.
#[derive(Clone, Copy, PartialEq)]
enum Listed {
    Key,
    Value,
    Entry,
}

impl Runtime {
    /// ECMA-262's ToPropertyDescriptor.
    pub(crate) fn to_property_descriptor(
        &mut self,
        value: &Value,
    ) -> Result<Descriptor, Exception> {
        let Some(object) = value.to_ref::<JsObject>() else {
            return Err(self.type_error("a property descriptor is an object"));
        };
        let field = |rt: &mut Runtime, key: Atom| -> Result<Option<Value>, Exception> {
            match rt.has_property(&object, key)? {
                true => rt.get(&object, key, value).map(Some),
                false => Ok(None),
            }
        };
        let enumerable = field(self, Atom::ENUMERABLE)?;
        let configurable = field(self, Atom::CONFIGURABLE)?;
        let value_field = field(self, Atom::VALUE)?;
        let writable = field(self, Atom::WRITABLE)?;
        let accessor = |rt: &mut Runtime, key: Atom| -> Result<Option<Value>, Exception> {
            let function = field(rt, key)?;
            match &function {
                Some(function) if !function.is_undefined() && !rt.is_callable(function) => {
                    Err(rt.type_error("a getter or a setter is a function or undefined"))
                }
                _ => Ok(function),
            }
        };
        let get = accessor(self, Atom::GET)?;
        let set = accessor(self, Atom::SET)?;
        let boolean = |rt: &Runtime, field: Option<Value>| field.map(|field| rt.to_boolean(&field));
        let descriptor = Descriptor {
            value: value_field,
            get,
            set,
            writable: boolean(self, writable),
            enumerable: boolean(self, enumerable),
            configurable: boolean(self, configurable),
        };
        if descriptor.is_accessor() && descriptor.is_data() {
            return Err(self.type_error(
                "a property descriptor has a getter or a setter, or a value or 'writable'",
            ));
        }
        Ok(descriptor)
    }

    /// ECMA-262's FromPropertyDescriptor.
    pub(crate) fn from_property_descriptor(&mut self, descriptor: &Descriptor) -> Value {
        let object = self.new_object();
        let flag = |on: Option<bool>| on.map(Value::boolean);
        let fields = [
            (Atom::VALUE, descriptor.value.clone()),
            (Atom::WRITABLE, flag(descriptor.writable)),
            (Atom::GET, descriptor.get.clone()),
            (Atom::SET, descriptor.set.clone()),
            (Atom::ENUMERABLE, flag(descriptor.enumerable)),
            (Atom::CONFIGURABLE, flag(descriptor.configurable)),
        ];
        for (key, field) in fields {
            if let Some(field) = field {
                self.define(&object, &Name::fixed(key), field, crate::object::Flags::ALL);
            }
        }
        object.into()
    }

    /// ECMA-262's ObjectDefineProperties: every descriptor is read before the first
    /// property is defined.
    fn object_define_properties(
        &mut self,
        object: &Object,
        properties: &Value,
    ) -> Result<(), Exception> {
        let properties = self.to_object(properties)?;
        let receiver: Value = properties.clone().into();
        let mut descriptors = Vec::new();
        let keys = self.own_property_keys(&properties)?;
        // The keys and descriptors stay counted while getters run.
        let _room = self.room(keys.len() as u64 * Room::DESCRIPTOR)?;
        for key in keys {
            let own = self.get_own_property(&properties, key.atom())?;
            if own.is_some_and(|own| own.enumerable == Some(true)) {
                let described = self.get(&properties, key.atom(), &receiver)?;
                descriptors.push((key, self.to_property_descriptor(&described)?));
            }
        }
        for (key, descriptor) in descriptors {
            self.charge(1)?;
            self.define_or_throw(object, &key, &descriptor)?;
        }
        Ok(())
    }

    /// The own keys of `object` that are strings, or those that are symbols, as values.
    fn own_keys(&mut self, object: &Value, symbols: bool) -> Completion {
        let object = self.to_object(object)?;
        let mut keys = self.own_property_keys(&object)?;
        keys.retain(|key| matches!(self.atoms.key(key.atom()), Key::Symbol(_)) == symbols);
        self.key_values(&keys)
    }

    /// An array of `keys` as values.
    pub(crate) fn key_values(&mut self, keys: &[Name]) -> Completion {
        let _room = self.room(keys.len() as u64 * Room::VALUE)?;
        let mut values = Vec::with_capacity(keys.len());
        for key in keys.iter() {
            // A string made for each key: the charge sees the cap passed.
            self.charge(1)?;
            values.push(self.property_key_value(key));
        }
        Ok(self.new_array(values).into())
    }

    /// A property key as the value a script sees: a string or a symbol.
    pub(crate) fn property_key_value(&mut self, key: &Name) -> Value {
        match self.atoms.key(key.atom()) {
            Key::Symbol(_) => self.key_value(key),
            _ => self.key_string(key).into(),
        }
    }

    /// ECMA-262's EnumerableOwnProperties: of each own enumerable string key of `object`,
    /// in the order of its keys, what `listed` asks for.
    fn enumerable_own(&mut self, object: &Value, listed: Listed) -> Completion {
        let object = self.to_object(object)?;
        let receiver: Value = object.clone().into();
        let mut list = Vec::new();
        let keys = self.own_property_keys(&object)?;
        // The list stays counted while getters run, and each key charges.
        let _room = self.room(keys.len() as u64 * Room::VALUE)?;
        for key in keys {
            self.charge(1)?;
            if matches!(self.atoms.key(key.atom()), Key::Symbol(_)) {
                continue;
            }
            // A getter run for an earlier key may have deleted or hidden this one.
            let own = self.get_own_property(&object, key.atom())?;
            if own.is_none_or(|own| own.enumerable != Some(true)) {
                continue;
            }
            let name: Value = self.key_string(&key).into();
            list.push(match listed {
                Listed::Key => name,
                Listed::Value => self.get(&object, key.atom(), &receiver)?,
                Listed::Entry => {
                    let value = self.get(&object, key.atom(), &receiver)?;
                    self.new_array(vec![name, value]).into()
                }
            });
        }
        Ok(self.new_array(list).into())
    }

    /// ECMA-262's RequireObjectCoercible.
    pub(crate) fn require_object_coercible(&mut self, value: &Value) -> Result<(), Exception> {
        if value.is_undefined() || value.is_null() {
            let message = format!("{value:?} cannot be converted to an object");
            return Err(self.type_error(&message));
        }
        Ok(())
    }
}

/// `Object(value)` and `new Object(value)`.
fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let active = rt.heap.get(&call.realm).intrinsic(Intrinsic::Object);
    let new_target = &call.new_target;
    if !new_target.is_undefined() && new_target.bits() != active.bits() {
        // A subclass: its instance, whatever the argument.
        let object = rt.create_from_constructor(new_target, Intrinsic::ObjectPrototype)?;
        return Ok(object.into());
    }
    let value = arg(args, 0);
    match value.is_undefined() || value.is_null() {
        true => Ok(rt.new_object().into()),
        false => Ok(rt.to_object(&value)?.into()),
    }
}

fn create(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (proto, properties) = (arg(args, 0), arg(args, 1));
    if !proto.is::<JsObject>() && !proto.is_null() {
        return Err(rt.type_error("the prototype of a new object is an object or null"));
    }
    let object = rt.object_with_proto(&proto);
    if !properties.is_undefined() {
        rt.object_define_properties(&object, &properties)?;
    }
    Ok(object.into())
}

fn get_prototype_of(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let object = call.rt.to_object(&arg(args, 0))?;
    call.rt.get_prototype_of(&object)
}

fn set_prototype_of(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (value, proto) = (arg(args, 0), arg(args, 1));
    rt.require_object_coercible(&value)?;
    if !proto.is::<JsObject>() && !proto.is_null() {
        return Err(rt.type_error("a prototype is an object or null"));
    }
    if let Some(object) = value.to_ref::<JsObject>()
        && !rt.set_prototype_of(&object, &proto)?
    {
        return Err(rt.type_error("the object's prototype cannot be changed"));
    }
    Ok(value)
}

/// The first argument, which is to be an object.
fn object_arg(rt: &mut Runtime, args: &[Value], doing: &str) -> Result<Object, Exception> {
    let object = arg(args, 0).to_ref::<JsObject>();
    object.ok_or_else(|| rt.type_error(&format!("{doing} needs an object")))
}

fn define_property(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = object_arg(rt, args, "Object.defineProperty")?;
    let key = rt.to_property_key(&arg(args, 1))?;
    let descriptor = rt.to_property_descriptor(&arg(args, 2))?;
    rt.define_or_throw(&object, &key, &descriptor)?;
    Ok(object.into())
}

fn define_properties(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = object_arg(rt, args, "Object.defineProperties")?;
    rt.object_define_properties(&object, &arg(args, 1))?;
    Ok(object.into())
}

fn get_own_property_names(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    call.rt.own_keys(&arg(args, 0), false)
}

fn get_own_property_symbols(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    call.rt.own_keys(&arg(args, 0), true)
}

fn keys(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    call.rt.enumerable_own(&arg(args, 0), Listed::Key)
}

fn values(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    call.rt.enumerable_own(&arg(args, 0), Listed::Value)
}

fn entries(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    call.rt.enumerable_own(&arg(args, 0), Listed::Entry)
}

fn is_extensible(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let extensible = match arg(args, 0).to_ref::<JsObject>() {
        Some(object) => call.rt.is_extensible(&object)?,
        None => false,
    };
    Ok(Value::boolean(extensible))
}

fn prevent_extensions(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let value = arg(args, 0);
    if let Some(object) = value.to_ref::<JsObject>()
        && !call.rt.prevent_extensions(&object)?
    {
        return Err(call
            .rt
            .type_error("the object cannot be made not extensible"));
    }
    Ok(value)
}

fn get_own_property_descriptor(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = rt.to_object(&arg(args, 0))?;
    let key = rt.to_property_key(&arg(args, 1))?;
    Ok(match rt.get_own_property(&object, key.atom())? {
        Some(descriptor) => rt.from_property_descriptor(&descriptor),
        None => Value::UNDEFINED,
    })
}

fn get_own_property_descriptors(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = rt.to_object(&arg(args, 0))?;
    let descriptors = rt.new_object();
    for key in rt.own_property_keys(&object)? {
        // A descriptor made for each key: the charge sees the cap passed.
        rt.charge(1)?;
        if let Some(descriptor) = rt.get_own_property(&object, key.atom())? {
            let descriptor = rt.from_property_descriptor(&descriptor);
            rt.create_data_property(&descriptors, &key, descriptor)?;
        }
    }
    Ok(descriptors.into())
}

fn is(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let (a, b) = (arg(args, 0), arg(args, 1));
    call.rt
        .charge(crate::string::comparison_units(&a, &b, false))?;
    Ok(Value::boolean(same_value(&a, &b)))
}

fn assign(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let target = rt.to_object(&arg(args, 0))?;
    let receiver: Value = target.clone().into();
    for source in args.iter().skip(1) {
        rt.charge(1)?;
        if source.is_undefined() || source.is_null() {
            continue;
        }
        let from = rt.to_object(source)?;
        let from_value: Value = from.clone().into();
        for key in rt.own_property_keys(&from)? {
            rt.charge(1)?;
            let own = rt.get_own_property(&from, key.atom())?;
            if own.is_some_and(|own| own.enumerable == Some(true)) {
                let value = rt.get(&from, key.atom(), &from_value)?;
                rt.set_v(&receiver, &key, value, true)?;
            }
        }
    }
    Ok(receiver)
}

/// `Object.seal` and `Object.freeze`.
fn set_integrity(rt: &mut Runtime, args: &[Value], frozen: bool) -> Completion {
    let value = arg(args, 0);
    if let Some(object) = value.to_ref::<JsObject>() {
        let done = match frozen {
            true => rt.freeze(&object)?,
            false => rt.seal(&object)?,
        };
        if !done {
            return Err(rt.type_error("the object cannot be made not extensible"));
        }
    }
    Ok(value)
}

fn seal(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    set_integrity(call.rt, args, false)
}

fn freeze(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    set_integrity(call.rt, args, true)
}

fn is_sealed(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let sealed = match arg(args, 0).to_ref::<JsObject>() {
        Some(object) => call.rt.is_sealed(&object)?,
        None => true,
    };
    Ok(Value::boolean(sealed))
}

fn is_frozen(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let frozen = match arg(args, 0).to_ref::<JsObject>() {
        Some(object) => call.rt.is_frozen(&object)?,
        None => true,
    };
    Ok(Value::boolean(frozen))
}

fn from_entries(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let entries = arg(args, 0);
    rt.require_object_coercible(&entries)?;
    let object = rt.new_object();
    let (iterator, next) = rt.get_iterator(&entries)?;
    while let Some(entry) = rt.iterator_step(&iterator, &next)? {
        let added = (|| {
            let Some(pair) = entry.to_ref::<JsObject>() else {
                return Err(rt.type_error("an entry is an object with a key and a value"));
            };
            let (key, value) = (rt.element(&pair, 0)?, rt.element(&pair, 1)?);
            let key = rt.to_property_key(&key)?;
            rt.create_data_property(&object, &key, value)
        })();
        if let Err(thrown) = added {
            // A limit that ends the call ends it without closing.
            if thrown.terminated.is_none() {
                rt.iterator_close_quietly(&iterator)?;
            }
            return Err(thrown);
        }
    }
    Ok(object.into())
}

fn has_own(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = rt.to_object(&arg(args, 0))?;
    let key = rt.to_property_key(&arg(args, 1))?;
    let own = rt.get_own_property(&object, key.atom())?;
    Ok(Value::boolean(own.is_some()))
}

pub(super) fn to_string(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    if this.is_undefined() || this.is_null() {
        let text = match this.is_null() {
            true => "[object Null]",
            false => "[object Undefined]",
        };
        return Ok(rt.string(text).into());
    }
    let object = rt.to_object(&this)?;
    let receiver: Value = object.clone().into();
    let array = rt.is_array(&receiver)?;
    let builtin = match rt.heap.get(&object).class() {
        _ if array => "Array",
        Class::Arguments => "Arguments",
        _ if rt.is_callable(&receiver) => "Function",
        Class::Error => "Error",
        Class::Boolean(_) => "Boolean",
        Class::Number(_) => "Number",
        Class::String(_) => "String",
        Class::Date(_) => "Date",
        Class::RegExp(_) => "RegExp",
        _ => "Object",
    };
    let tag = rt.get(&object, Atom::SYMBOL_TO_STRING_TAG, &receiver)?;
    let (start, end) = (rt.string("[object "), rt.string("]"));
    let tag = match crate::string::JsString::from_value(&tag) {
        Some(tag) => tag,
        None => rt.string(builtin),
    };
    let start = rt.concat(&start, &tag)?;
    Ok(rt.concat(&start, &end)?.into())
}

fn to_locale_string(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let method = call.rt.get_v(&this, Atom::TO_STRING)?;
    call.rt.call(&method, &this, &[])
}

fn value_of(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    Ok(call.rt.to_object(&this)?.into())
}

fn has_own_property(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let key = rt.to_property_key(&arg(args, 0))?;
    let object = rt.to_object(&this)?;
    let own = rt.get_own_property(&object, key.atom())?;
    Ok(Value::boolean(own.is_some()))
}

fn is_prototype_of(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let Some(mut object) = arg(args, 0).to_ref::<JsObject>() else {
        return Ok(Value::boolean(false));
    };
    let ancestor: Value = rt.to_object(&this)?.into();
    loop {
        rt.charge(1)?;
        let proto = rt.get_prototype_of(&object)?;
        if proto.bits() == ancestor.bits() {
            return Ok(Value::boolean(true));
        }
        match proto.to_ref() {
            Some(next) => object = next,
            None => return Ok(Value::boolean(false)),
        }
    }
}

fn property_is_enumerable(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let key = rt.to_property_key(&arg(args, 0))?;
    let object = rt.to_object(&this)?;
    let own = rt.get_own_property(&object, key.atom())?;
    Ok(Value::boolean(
        own.is_some_and(|own| own.enumerable == Some(true)),
    ))
}

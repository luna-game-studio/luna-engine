//! The iterators the iteration protocol needs before `Iterator` itself: `%IteratorPrototype%`
//! with its `[Symbol.iterator]`, the array iterators of `Array.prototype`'s `values`, `keys`,
//! `entries` and `[Symbol.iterator]`, and the string iterator of
//! `String.prototype[Symbol.iterator]`.

use super::HIDDEN;
use crate::atom::{Atom, Name};
use crate::heap::Value;
use crate::object::{Call, Class, Completion, Flags, JsObject, NativeFn, Object, length_value};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};
use crate::string::JsString;

/// What an array iterator gives for each element.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    Keys,
    Values,
    Entries,
}

/// The state of an array iterator: what it iterates, `undefined` once it is done, and the
/// index of the next element.
pub struct ArrayIteration {
    pub(crate) target: Value,
    pub(crate) index: u64,
    pub(crate) kind: ListKind,
}

/// The state of a string iterator: the string, `undefined` once it is done, and where the
/// next code point starts.
pub struct StringIteration {
    pub(crate) string: Value,
    pub(crate) position: usize,
}

pub(super) fn install(rt: &mut Runtime) {
    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    let iterator_prototype = rt.object_with_proto(&object_prototype);
    rt.set_intrinsic(
        Intrinsic::IteratorPrototype,
        iterator_prototype.clone().into(),
    );
    symbol_function(
        rt,
        &iterator_prototype,
        Atom::SYMBOL_ITERATOR,
        "[Symbol.iterator]",
        0,
        return_this,
    );

    let array_iterator = rt.object_with_proto(&iterator_prototype.clone().into());
    rt.set_intrinsic(
        Intrinsic::ArrayIteratorPrototype,
        array_iterator.clone().into(),
    );
    rt.method(&array_iterator, "next", 0, array_iterator_next);
    to_string_tag(rt, &array_iterator, "Array Iterator");

    let array_prototype = rt.intrinsic_object(Intrinsic::ArrayPrototype);
    rt.methods(
        &array_prototype,
        &[("keys", 0, array_keys), ("entries", 0, array_entries)],
    );
    let values = rt.method(&array_prototype, "values", 0, array_values);
    rt.set_intrinsic(Intrinsic::ArrayPrototypeValues, values.clone().into());
    let key = Name::fixed(Atom::SYMBOL_ITERATOR);
    rt.define(&array_prototype, &key, values.into(), HIDDEN);

    let string_iterator = rt.object_with_proto(&iterator_prototype.into());
    rt.set_intrinsic(
        Intrinsic::StringIteratorPrototype,
        string_iterator.clone().into(),
    );
    rt.method(&string_iterator, "next", 0, string_iterator_next);
    to_string_tag(rt, &string_iterator, "String Iterator");
    let string_prototype = rt.intrinsic_object(Intrinsic::StringPrototype);
    symbol_function(
        rt,
        &string_prototype,
        Atom::SYMBOL_ITERATOR,
        "[Symbol.iterator]",
        0,
        string_iterator_of,
    );
}

/// Gives `object` a method under the well-known symbol `key`.
pub(crate) fn symbol_function(
    rt: &mut Runtime,
    object: &Object,
    key: Atom,
    name: &str,
    length: u32,
    call: NativeFn,
) -> Object {
    let function = rt.native_function(name, length, call, Value::UNDEFINED);
    rt.define(object, &Name::fixed(key), function.clone().into(), HIDDEN);
    function
}

/// Gives `object` its `Symbol.toStringTag`: read-only, hidden, configurable.
pub(crate) fn to_string_tag(rt: &mut Runtime, object: &Object, tag: &str) {
    let tag = rt.string(tag).into();
    let key = Name::fixed(Atom::SYMBOL_TO_STRING_TAG);
    rt.define(object, &key, tag, Flags::CONFIGURABLE);
}

/// `%IteratorPrototype%[Symbol.iterator]()`: the iterator itself.
fn return_this(_: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    Ok(this)
}

impl Runtime {
    /// ECMA-262's CreateArrayIterator.
    pub(crate) fn array_iterator(&mut self, target: Value, kind: ListKind) -> Value {
        let proto = self.intrinsic(Intrinsic::ArrayIteratorPrototype);
        let iteration = ArrayIteration {
            target,
            index: 0,
            kind,
        };
        let class = Class::ArrayIterator(Box::new(iteration));
        self.alloc_object(&proto, Vec::new(), Vec::new(), class)
            .into()
    }
}

fn array_iterator_of(call: &mut Call<'_>, this: Value, kind: ListKind) -> Completion {
    let object = call.rt.to_object(&this)?;
    Ok(call.rt.array_iterator(object.into(), kind))
}

fn array_values(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    array_iterator_of(call, this, ListKind::Values)
}

fn array_keys(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    array_iterator_of(call, this, ListKind::Keys)
}

fn array_entries(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    array_iterator_of(call, this, ListKind::Entries)
}

/// The state of the iterator `this` is, through `read`; a `TypeError` naming `what` when
/// `this` is not one.
fn iteration<T>(
    rt: &mut Runtime,
    this: &Value,
    what: &str,
    read: impl FnOnce(&Class) -> Option<T>,
) -> Result<T, Exception> {
    let state = rt.heap.payload::<JsObject>(this).map(JsObject::class);
    match state.and_then(read) {
        Some(state) => Ok(state),
        None => Err(rt.type_error(&format!("{what}.next needs an {what} as its this"))),
    }
}

/// `%ArrayIteratorPrototype%.next()`.
fn array_iterator_next(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (target, index, kind) = iteration(rt, &this, "Array Iterator", |class| match class {
        Class::ArrayIterator(state) => Some((state.target.clone(), state.index, state.kind)),
        _ => None,
    })?;
    let Some(object) = target.to_ref::<JsObject>() else {
        return Ok(rt.iterator_result(Value::UNDEFINED, true));
    };
    let length = rt.length_of(&object)?;
    if index >= length {
        if let Some(state) = array_state(rt, &this) {
            state.target = Value::UNDEFINED;
        }
        return Ok(rt.iterator_result(Value::UNDEFINED, true));
    }
    if let Some(state) = array_state(rt, &this) {
        state.index = index + 1;
    }
    let key = match u32::try_from(index) {
        Ok(index) => length_value(index),
        Err(_) => Value::number(index as f64),
    };
    let value = match kind {
        ListKind::Keys => key,
        ListKind::Values => rt.element(&object, index)?,
        ListKind::Entries => {
            let element = rt.element(&object, index)?;
            rt.new_array(vec![key, element]).into()
        }
    };
    Ok(rt.iterator_result(value, false))
}

fn array_state<'a>(rt: &'a mut Runtime, this: &'a Value) -> Option<&'a mut ArrayIteration> {
    match rt.heap.payload_mut::<JsObject>(this)?.class_mut() {
        Class::ArrayIterator(state) => Some(state),
        _ => None,
    }
}

/// `String.prototype[Symbol.iterator]()`.
fn string_iterator_of(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    if this.is_undefined() || this.is_null() {
        return Err(rt.type_error("String.prototype[Symbol.iterator] needs a this"));
    }
    let string = rt.to_string(&this)?;
    let proto = rt.intrinsic(Intrinsic::StringIteratorPrototype);
    let iteration = StringIteration {
        string: string.into(),
        position: 0,
    };
    let class = Class::StringIterator(Box::new(iteration));
    Ok(rt
        .alloc_object(&proto, Vec::new(), Vec::new(), class)
        .into())
}

/// `%StringIteratorPrototype%.next()`: the next code point, a surrogate pair as one.
fn string_iterator_next(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (string, position) = iteration(rt, &this, "String Iterator", |class| match class {
        Class::StringIterator(state) => Some((state.string.clone(), state.position)),
        _ => None,
    })?;
    let Some(string) = JsString::from_value(&string) else {
        return Ok(rt.iterator_result(Value::UNDEFINED, true));
    };
    let Some(first) = string.unit(position) else {
        if let Some(Class::StringIterator(state)) = rt
            .heap
            .payload_mut::<JsObject>(&this)
            .map(JsObject::class_mut)
        {
            state.string = Value::UNDEFINED;
        }
        return Ok(rt.iterator_result(Value::UNDEFINED, true));
    };
    let second = string.unit(position + 1);
    let pair = (0xD800..0xDC00).contains(&first)
        && second.is_some_and(|second| (0xDC00..0xE000).contains(&second));
    let units = match (pair, second) {
        (true, Some(second)) => vec![first, second],
        _ => vec![first],
    };
    let point = JsString::from_utf16(&mut rt.heap, &units);
    if let Some(Class::StringIterator(state)) = rt
        .heap
        .payload_mut::<JsObject>(&this)
        .map(JsObject::class_mut)
    {
        state.position = position + units.len();
    }
    Ok(rt.iterator_result(point.into(), false))
}

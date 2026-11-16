//! `Array`, as far as test262's harness needs it to load and an array needs to convert to
//! a string: the constructor, `isArray`, and `join`, `push`, `toLocaleString` and
//! `toString` of the prototype.

use super::arg;
use crate::atom::{Atom, Name};
use crate::heap::{Ref, Value};
use crate::limits::BYTES_PER_UNIT;
use crate::object::{Call, Class, Completion, JsObject, length_value};
use crate::realm::Intrinsic;
use crate::runtime::Runtime;
use crate::runtime::{Exception, Room};
use crate::string::{JsString, StringBuilder};

pub(super) fn install(rt: &mut Runtime) {
    let prototype = rt.intrinsic_object(Intrinsic::ArrayPrototype);
    let array = rt.native_constructor("Array", 1, construct, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::Array, array.clone().into());
    rt.method(&array, "isArray", 1, is_array);
    rt.methods(
        &prototype,
        &[
            ("join", 1, join),
            ("push", 1, push),
            ("toLocaleString", 0, to_locale_string),
            ("toString", 0, to_string),
        ],
    );
    rt.link(&array, &prototype);
}

/// `Array(...)` and `new Array(...)`: an array of the length a single number gives, or of
/// the arguments.
fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let new_target = match call.new_target.is_undefined() {
        true => rt.heap.get(&call.realm).intrinsic(Intrinsic::Array),
        false => call.new_target.clone(),
    };
    let proto = rt.prototype_from_constructor(&new_target, Intrinsic::ArrayPrototype)?;
    let (elements, length) = match args {
        [length] if length.as_number().is_some() => (Vec::new(), length.clone()),
        _ => (args.to_vec(), Value::UNDEFINED),
    };
    let array = rt.array_with_proto(&proto, elements);
    if let Some(number) = length.as_number() {
        if f64::from(luna_js_num::to_uint32(number)) != number {
            return Err(rt.range_error("an array's length is an integer below 2^32"));
        }
        rt.set_v(
            &array.clone().into(),
            &Name::fixed(Atom::LENGTH),
            length,
            true,
        )?;
    }
    Ok(array.into())
}

fn is_array(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let value = arg(args, 0);
    let object = call.rt.heap.payload::<JsObject>(&value);
    let array = object.is_some_and(|object| matches!(object.class(), Class::Array(_)));
    Ok(Value::boolean(array))
}

fn join(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = rt.to_object(&this)?;
    let length = rt.length_of(&object)?;
    let separator = match arg(args, 0) {
        separator if separator.is_undefined() => rt.string(","),
        separator => rt.to_string(&separator)?,
    };
    joined(rt, &object, length, &separator, None)
}

/// `Array.prototype.toLocaleString(locales, options)`: each element's `toLocaleString`,
/// given the locales and the options with the feature `intl` (ECMA-402) and nothing without
/// it (ECMA-262), joined by commas.
fn to_locale_string(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = rt.to_object(&this)?;
    let length = rt.length_of(&object)?;
    let separator = rt.string(",");
    let given: &[Value] = match cfg!(feature = "intl") {
        true => &[arg(args, 0), arg(args, 1)],
        false => &[],
    };
    joined(rt, &object, length, &separator, Some(given))
}

/// The elements of `object` as strings joined by `separator`, an element that is
/// `undefined` or `null` as the empty string; each converted by its `toLocaleString` called
/// with `locale_args` when they are given.
fn joined(
    rt: &mut Runtime,
    object: &crate::object::Object,
    length: u64,
    separator: &JsString,
    locale_args: Option<&[Value]>,
) -> Completion {
    let mut joined = StringBuilder::new();
    // The string being made stays counted against the cap while elements' `toString` run,
    // in steps of 64 KiB.
    let mut room: Option<Ref<Room>> = None;
    let mut append = |rt: &mut Runtime, piece: &JsString| {
        let latin1 = joined.is_latin1() && piece.is_latin1();
        let bytes = rt.string_room(joined.len() + piece.len(), latin1)?;
        rt.charge(bytes.saturating_sub(joined.len() as u64) / BYTES_PER_UNIT)?;
        if room.as_ref().is_none_or(|room| room.bytes() < bytes) {
            drop(room.take());
            room = Some(rt.room(bytes + (64 << 10))?);
        }
        joined.push_string(piece);
        Ok::<_, Exception>(())
    };
    for index in 0..length {
        rt.charge(1)?;
        if index > 0 {
            append(rt, separator)?;
        }
        let element = rt.element(object, index)?;
        if !element.is_undefined() && !element.is_null() {
            let element = match locale_args {
                Some(args) => {
                    let key = rt.name("toLocaleString");
                    let method = rt.get_v(&element, key.atom())?;
                    rt.call(&method, &element, args)?
                }
                None => element,
            };
            let piece = rt.to_string(&element)?;
            append(rt, &piece)?;
        }
    }
    drop(room);
    Ok(joined.finish(&mut rt.heap).into())
}

/// `Array.prototype.toString()`: what the array's `join` gives, or what an object without
/// one reads as.
fn to_string(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let object = call.rt.to_object(&this)?;
    let receiver: Value = object.clone().into();
    let key = call.rt.name("join");
    let join = call.rt.get(&object, key.atom(), &receiver)?;
    match call.rt.is_callable(&join) {
        true => call.rt.call(&join, &receiver, &[]),
        false => super::object::to_string(call, receiver, &[]),
    }
}

fn push(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = rt.to_object(&this)?;
    let receiver: Value = object.clone().into();
    let mut length = rt.length_of(&object)?;
    if length + args.len() as u64 > 9_007_199_254_740_991 {
        return Err(rt.type_error("the array would be longer than 2^53 - 1"));
    }
    for value in args {
        rt.charge(1)?;
        let key = rt.index_key(length);
        rt.set_v(&receiver, &key, value.clone(), true)?;
        length += 1;
    }
    let new_length = match u32::try_from(length) {
        Ok(length) => length_value(length),
        Err(_) => Value::number(length as f64),
    };
    rt.set_v(
        &receiver,
        &Name::fixed(Atom::LENGTH),
        new_length.clone(),
        true,
    )?;
    Ok(new_length)
}

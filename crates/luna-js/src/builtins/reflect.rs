//! `Reflect` (ECMA-262 28.1): the internal methods of objects as functions.

use super::arg;
use crate::atom::{Atom, Name};
use crate::heap::Value;
use crate::limits::MAX_ARGUMENTS;
use crate::object::{Call, Completion, Flags, JsObject, Object};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};

pub(super) fn install(rt: &mut Runtime) {
    let reflect = rt.new_object();
    rt.set_intrinsic(Intrinsic::Reflect, reflect.clone().into());
    rt.methods(
        &reflect,
        &[
            ("apply", 3, apply),
            ("construct", 2, construct),
            ("defineProperty", 3, define_property),
            ("deleteProperty", 2, delete_property),
            ("get", 2, get),
            ("getOwnPropertyDescriptor", 2, get_own_property_descriptor),
            ("getPrototypeOf", 1, get_prototype_of),
            ("has", 2, has),
            ("isExtensible", 1, is_extensible),
            ("ownKeys", 1, own_keys),
            ("preventExtensions", 1, prevent_extensions),
            ("set", 3, set),
            ("setPrototypeOf", 2, set_prototype_of),
        ],
    );
    let tag = rt.string("Reflect").into();
    let key = Name::fixed(Atom::SYMBOL_TO_STRING_TAG);
    rt.define(&reflect, &key, tag, Flags::CONFIGURABLE);
}

/// The first argument, which is to be an object.
fn target(rt: &mut Runtime, args: &[Value], method: &str) -> Result<Object, Exception> {
    match arg(args, 0).to_ref::<JsObject>() {
        Some(object) => Ok(object),
        None => {
            let message = format!("Reflect.{method} needs an object as its target");
            Err(rt.type_error(&message))
        }
    }
}

/// The target and the key the second argument names.
fn keyed(rt: &mut Runtime, args: &[Value], method: &str) -> Result<(Object, Name), Exception> {
    let object = target(rt, args, method)?;
    let key = rt.to_property_key(&arg(args, 1))?;
    Ok((object, key))
}

fn apply(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let function = arg(args, 0);
    if !rt.is_callable(&function) {
        return Err(rt.type_error("Reflect.apply needs a function"));
    }
    let (list, _room) = rt.list_from_array_like(&arg(args, 2), MAX_ARGUMENTS)?;
    rt.call(&function, &arg(args, 1), &list)
}

fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let function = arg(args, 0);
    if !rt.is_constructor(&function) {
        return Err(rt.type_error("Reflect.construct needs a constructor"));
    }
    let new_target = args.get(2).cloned().unwrap_or_else(|| function.clone());
    if !rt.is_constructor(&new_target) {
        return Err(rt.type_error("Reflect.construct's newTarget is not a constructor"));
    }
    let (list, _room) = rt.list_from_array_like(&arg(args, 1), MAX_ARGUMENTS)?;
    rt.construct(&function, &list, &new_target)
}

fn define_property(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, key) = keyed(rt, args, "defineProperty")?;
    let descriptor = rt.to_property_descriptor(&arg(args, 2))?;
    Ok(Value::boolean(rt.define_own_property(
        &object,
        &key,
        &descriptor,
    )?))
}

fn delete_property(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, key) = keyed(rt, args, "deleteProperty")?;
    Ok(Value::boolean(rt.delete(&object, key.atom())?))
}

fn get(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, key) = keyed(rt, args, "get")?;
    let receiver = args
        .get(2)
        .cloned()
        .unwrap_or_else(|| object.clone().into());
    rt.get(&object, key.atom(), &receiver)
}

fn get_own_property_descriptor(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, key) = keyed(rt, args, "getOwnPropertyDescriptor")?;
    match rt.get_own_property(&object, key.atom())? {
        Some(descriptor) => Ok(rt.from_property_descriptor(&descriptor)),
        None => Ok(Value::UNDEFINED),
    }
}

fn get_prototype_of(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let object = target(call.rt, args, "getPrototypeOf")?;
    call.rt.get_prototype_of(&object)
}

fn has(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, key) = keyed(rt, args, "has")?;
    Ok(Value::boolean(rt.has_property(&object, key.atom())?))
}

fn is_extensible(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let object = target(call.rt, args, "isExtensible")?;
    Ok(Value::boolean(call.rt.is_extensible(&object)?))
}

fn own_keys(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let object = target(call.rt, args, "ownKeys")?;
    let keys = call.rt.own_property_keys(&object)?;
    call.rt.key_values(&keys)
}

fn prevent_extensions(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let object = target(call.rt, args, "preventExtensions")?;
    Ok(Value::boolean(call.rt.prevent_extensions(&object)?))
}

fn set(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, key) = keyed(rt, args, "set")?;
    let receiver = args
        .get(3)
        .cloned()
        .unwrap_or_else(|| object.clone().into());
    Ok(Value::boolean(rt.set(
        &object,
        &key,
        arg(args, 2),
        &receiver,
    )?))
}

fn set_prototype_of(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = target(rt, args, "setPrototypeOf")?;
    let proto = arg(args, 1);
    if !proto.is::<JsObject>() && !proto.is_null() {
        return Err(
            rt.type_error("Reflect.setPrototypeOf needs an object or null as the prototype")
        );
    }
    Ok(Value::boolean(rt.set_prototype_of(&object, &proto)?))
}

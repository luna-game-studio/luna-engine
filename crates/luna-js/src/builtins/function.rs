//! `Function`: the constructor's object and the methods of `%Function.prototype%`.

use super::arg;
use crate::atom::{Atom, Name};
use crate::heap::Value;
use crate::limits::MAX_ARGUMENTS;
use crate::object::{
    Call, Completion, Descriptor, Flags, JsObject, function_to_string, length_value,
};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};
use crate::string::JsString;

pub(super) fn install(rt: &mut Runtime) {
    let prototype = rt.intrinsic_object(Intrinsic::FunctionPrototype);
    let function = rt.native_constructor("Function", 1, construct, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::Function, function.clone().into());
    // `caller` and `arguments` of a function throw, read or written.
    let thrower = rt.intrinsic(Intrinsic::ThrowTypeError);
    let restricted = Descriptor::accessor(thrower.clone(), thrower, Flags::CONFIGURABLE);
    for name in ["caller", "arguments"] {
        let key = rt.name(name);
        rt.define_own_property(&prototype, &key, &restricted)
            .expect("an ordinary object takes a property");
    }
    rt.methods(
        &prototype,
        &[
            ("call", 1, call),
            ("apply", 2, apply),
            ("bind", 1, bind),
            ("toString", 0, function_to_string),
        ],
    );
    let has_instance =
        rt.native_function("[Symbol.hasInstance]", 1, has_instance, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::FunctionHasInstance, has_instance.clone().into());
    let key = Name::fixed(Atom::SYMBOL_HAS_INSTANCE);
    rt.define(&prototype, &key, has_instance.into(), Flags::NONE);
    rt.link(&function, &prototype);
}

/// Makes the constructor `name` of the functions whose prototype is `prototype`, which
/// compiles them from text: not yet, it throws. Its prototype is `%Function%`.
pub(super) fn from_text(
    rt: &mut Runtime,
    name: &str,
    prototype: &crate::object::Object,
    which: Intrinsic,
) {
    let constructor = rt.native_constructor(name, 1, construct, construct, Value::UNDEFINED);
    rt.set_intrinsic(which, constructor.clone().into());
    let function = rt.intrinsic(Intrinsic::Function);
    let set = rt.set_prototype_of(&constructor, &function);
    debug_assert!(matches!(set, Ok(true)));
    rt.define(
        &constructor,
        &Name::fixed(Atom::PROTOTYPE),
        prototype.clone().into(),
        Flags::NONE,
    );
    let key = Name::fixed(Atom::CONSTRUCTOR);
    rt.define(prototype, &key, constructor.into(), Flags::CONFIGURABLE);
}

/// `Function(...)`: compiling a function from text.
fn construct(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Err(call
        .rt
        .type_error("a function made from text is not supported yet"))
}

fn not_a_function(rt: &mut Runtime, method: &str) -> Exception {
    rt.type_error(&format!(
        "Function.prototype.{method} needs a function as its this"
    ))
}

fn call(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    if !call.rt.is_callable(&this) {
        return Err(not_a_function(call.rt, "call"));
    }
    call.rt
        .call(&this, &arg(args, 0), args.get(1..).unwrap_or_default())
}

fn apply(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    if !rt.is_callable(&this) {
        return Err(not_a_function(rt, "apply"));
    }
    let list = arg(args, 1);
    if list.is_undefined() || list.is_null() {
        return rt.call(&this, &arg(args, 0), &[]);
    }
    // The list stays counted while the call runs.
    let (list, _room) = rt.list_from_array_like(&list, MAX_ARGUMENTS)?;
    rt.call(&this, &arg(args, 0), &list)
}

fn bind(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    if !rt.is_callable(&this) {
        return Err(not_a_function(rt, "bind"));
    }
    let target = this.to_ref::<JsObject>().expect("a function is an object");
    let bound_args = args.get(1..).unwrap_or_default();
    let bound = rt.bound_function(&this, arg(args, 0), bound_args.to_vec())?;

    // The `length` is what is left of the target's, when that is its own and a number.
    let mut length = 0.0;
    if rt.get_own_property(&target, Atom::LENGTH)?.is_some() {
        let target_length = rt.get(&target, Atom::LENGTH, &this)?;
        if let Some(number) = target_length.as_number() {
            let integer = rt.to_integer_or_infinity(&target_length)?;
            length = match number {
                f64::INFINITY => f64::INFINITY,
                f64::NEG_INFINITY => 0.0,
                _ => (integer - bound_args.len() as f64).max(0.0),
            };
        }
    }
    let length = match length.is_finite() && length <= f64::from(u32::MAX) {
        true => length_value(length as u32),
        false => Value::number(length),
    };
    let fixed = |value| Descriptor::data(value, Flags::CONFIGURABLE);
    rt.define_or_throw(&bound, &Name::fixed(Atom::LENGTH), &fixed(length))?;

    let name = rt.get(&target, Atom::NAME, &this)?;
    let name = JsString::from_value(&name).unwrap_or_else(|| rt.string(""));
    let prefix = rt.string("bound ");
    let name = rt.concat(&prefix, &name)?;
    rt.define_or_throw(&bound, &Name::fixed(Atom::NAME), &fixed(name.into()))?;
    Ok(bound.into())
}

fn has_instance(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let instance = call.rt.ordinary_has_instance(&this, &arg(args, 0))?;
    Ok(Value::boolean(instance))
}

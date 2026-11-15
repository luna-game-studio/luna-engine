//! `String`, as far as test262's harness needs it to load: the function, and `toString`
//! and `valueOf` of the prototype.

use crate::atom::Symbol;
use crate::heap::Value;
use crate::object::{Call, Class, Completion, JsObject};
use crate::realm::Intrinsic;
use crate::runtime::Runtime;
use crate::string::JsString;

pub(super) fn install(rt: &mut Runtime) {
    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    let class = Class::String(rt.string("").into());
    let prototype = rt.alloc_object(&object_prototype, Vec::new(), Vec::new(), class);
    rt.set_intrinsic(Intrinsic::StringPrototype, prototype.clone().into());
    let string = rt.native_constructor("String", 1, call, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::String, string.clone().into());
    rt.methods(
        &prototype,
        &[("toString", 0, this_string), ("valueOf", 0, this_string)],
    );
    rt.link(&string, &prototype);
}

/// `String(value)`: the value as a string, a symbol as its description.
fn call(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let Some(value) = args.first() else {
        return Ok(rt.string("").into());
    };
    Ok(match Symbol::from_value(value) {
        Some(symbol) => rt.symbol_descriptive_string(&symbol)?.into(),
        None => rt.to_string(value)?.into(),
    })
}

fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let value = match args.first() {
        Some(value) => rt.to_string(value)?,
        None => rt.string(""),
    };
    let proto = rt.prototype_from_constructor(&call.new_target, Intrinsic::StringPrototype)?;
    let class = Class::String(value.into());
    Ok(rt
        .alloc_object(&proto, Vec::new(), Vec::new(), class)
        .into())
}

/// `toString` and `valueOf`: the string `this` is, or wraps.
fn this_string(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    if JsString::from_value(&this).is_some() {
        return Ok(this);
    }
    match call.rt.heap.payload::<JsObject>(&this).map(JsObject::class) {
        Some(Class::String(value)) => Ok(value.clone()),
        _ => Err(call
            .rt
            .type_error("String.prototype.valueOf needs a string as its this")),
    }
}

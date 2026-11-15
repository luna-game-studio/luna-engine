//! `Boolean`.

use super::arg;
use crate::heap::Value;
use crate::object::{Call, Class, Completion, JsObject};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};

pub(super) fn install(rt: &mut Runtime) {
    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    let class = Class::Boolean(Value::boolean(false));
    let prototype = rt.alloc_object(&object_prototype, Vec::new(), Vec::new(), class);
    rt.set_intrinsic(Intrinsic::BooleanPrototype, prototype.clone().into());
    let boolean = rt.native_constructor("Boolean", 1, call, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::Boolean, boolean.clone().into());
    rt.methods(
        &prototype,
        &[("toString", 0, to_string), ("valueOf", 0, value_of)],
    );
    rt.link(&boolean, &prototype);
}

fn call(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    Ok(Value::boolean(call.rt.to_boolean(&arg(args, 0))))
}

fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let value = Value::boolean(rt.to_boolean(&arg(args, 0)));
    let proto = rt.prototype_from_constructor(&call.new_target, Intrinsic::BooleanPrototype)?;
    let wrapper = rt.alloc_object(&proto, Vec::new(), Vec::new(), Class::Boolean(value));
    Ok(wrapper.into())
}

/// The boolean `this` is, or wraps.
fn this_boolean(rt: &mut Runtime, this: &Value, method: &str) -> Result<bool, Exception> {
    if let Some(boolean) = this.as_boolean() {
        return Ok(boolean);
    }
    if let Some(Class::Boolean(value)) = rt.heap.payload::<JsObject>(this).map(JsObject::class) {
        return Ok(value.as_boolean() == Some(true));
    }
    Err(rt.type_error(&format!(
        "Boolean.prototype.{method} needs a boolean as its this"
    )))
}

fn to_string(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let boolean = this_boolean(call.rt, &this, "toString")?;
    call.rt.to_string(&Value::boolean(boolean)).map(Value::from)
}

fn value_of(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    this_boolean(call.rt, &this, "valueOf").map(Value::boolean)
}

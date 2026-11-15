//! `Math`, as far as test262's harness needs it to load: `pow`.

use super::{HIDDEN, arg};
use crate::heap::Value;
use crate::object::{Call, Completion};
use crate::realm::Intrinsic;
use crate::runtime::Runtime;

pub(super) fn install(rt: &mut Runtime) {
    let math = rt.new_object();
    rt.set_intrinsic(Intrinsic::Math, math.clone().into());
    rt.method(&math, "pow", 2, pow);
    let (global, key) = (rt.global(), rt.name("Math"));
    rt.define(&global, &key, math.into(), HIDDEN);
}

fn pow(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let base = call.rt.to_number(&arg(args, 0))?;
    let exponent = call.rt.to_number(&arg(args, 1))?;
    Ok(Value::number(luna_js_num::pow(base, exponent)))
}

//! The global object: its functions and `globalThis`. Its value properties `undefined`,
//! `NaN` and `Infinity` are there from the moment its realm is made.

use super::{HIDDEN, arg};
use crate::heap::Value;
use crate::object::{Call, Completion};
use crate::runtime::Runtime;

pub(super) fn install(rt: &mut Runtime) {
    let global = rt.global();
    rt.methods(
        &global,
        &[
            ("parseInt", 2, parse_int),
            ("parseFloat", 1, parse_float),
            ("isNaN", 1, is_nan),
            ("isFinite", 1, is_finite),
        ],
    );
    let key = rt.name("globalThis");
    rt.define(&global, &key, global.clone().into(), HIDDEN);
}

/// The code units of the argument at `index`, as a string.
fn units(call: &mut Call<'_>, args: &[Value], index: usize) -> Result<Vec<u16>, crate::Exception> {
    Ok(call.rt.to_string(&arg(args, index))?.units().collect())
}

fn parse_int(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let text = units(call, args, 0)?;
    let radix = luna_js_num::to_int32(call.rt.to_number(&arg(args, 1))?);
    Ok(number(luna_js_num::parse_int(&text, radix)))
}

fn parse_float(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let text = units(call, args, 0)?;
    Ok(number(luna_js_num::parse_float(&text)))
}

/// `value` as a number value: an int32 when it is one, as an operator's result is.
fn number(value: f64) -> Value {
    let int = value as i32;
    match f64::from(int) == value && (int != 0 || value.is_sign_positive()) {
        true => Value::int32(int),
        false => Value::number(value),
    }
}

fn is_nan(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    Ok(Value::boolean(call.rt.to_number(&arg(args, 0))?.is_nan()))
}

fn is_finite(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    Ok(Value::boolean(
        call.rt.to_number(&arg(args, 0))?.is_finite(),
    ))
}

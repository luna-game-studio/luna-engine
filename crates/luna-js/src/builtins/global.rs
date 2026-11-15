//! The global object: its value properties, its functions, `globalThis`, and the names of
//! the built-in objects.

use super::{HIDDEN, arg};
use crate::atom::{Atom, Name};
use crate::heap::Value;
use crate::object::{Call, Completion, Flags};
use crate::realm::Intrinsic;
use crate::runtime::Runtime;

/// Names the intrinsics the realm has. The keys of the global object are in the order
/// official QuickJS has them, which is the order of this function.
pub(super) fn install(rt: &mut Runtime) {
    let global = rt.global();
    let name = |rt: &mut Runtime, names: &[(&str, Intrinsic)]| {
        let global = rt.global();
        for (name, which) in names {
            let (key, value) = (rt.name(name), rt.intrinsic(*which));
            rt.define(&global, &key, value, HIDDEN);
        }
    };
    name(
        rt,
        &[
            ("Error", Intrinsic::Error),
            ("EvalError", Intrinsic::EvalError),
            ("RangeError", Intrinsic::RangeError),
            ("ReferenceError", Intrinsic::ReferenceError),
            ("SyntaxError", Intrinsic::SyntaxError),
            ("TypeError", Intrinsic::TypeError),
            ("URIError", Intrinsic::UriError),
            ("AggregateError", Intrinsic::AggregateError),
            ("Array", Intrinsic::Array),
            ("Object", Intrinsic::Object),
            ("Function", Intrinsic::Function),
        ],
    );
    rt.methods(
        &global,
        &[
            ("parseInt", 2, parse_int),
            ("parseFloat", 1, parse_float),
            ("isNaN", 1, is_nan),
            ("isFinite", 1, is_finite),
        ],
    );
    let values = [
        (Atom::INFINITY, Value::number(f64::INFINITY)),
        (Atom::NAN, Value::number(f64::NAN)),
        (Atom::UNDEFINED, Value::UNDEFINED),
    ];
    for (key, value) in values {
        rt.define(&global, &Name::fixed(key), value, Flags::NONE);
    }
    name(
        rt,
        &[
            ("Boolean", Intrinsic::Boolean),
            ("String", Intrinsic::String),
            ("Math", Intrinsic::Math),
            ("Symbol", Intrinsic::Symbol),
        ],
    );
    let key = rt.name("globalThis");
    rt.define(&global, &key, global.clone().into(), HIDDEN);
    name(rt, &[("Promise", Intrinsic::Promise)]);
}

/// The code units of the argument at `index`, as a string.
fn units(call: &mut Call<'_>, args: &[Value], index: usize) -> Result<Vec<u16>, crate::Exception> {
    let string = call.rt.to_string(&arg(args, index))?;
    call.rt.charge(string.len() as u64)?;
    Ok(string.units().collect())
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

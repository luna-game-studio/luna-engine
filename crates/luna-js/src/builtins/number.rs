//! `Number`: the constructor, its constants and tests, and the prototype's conversions to
//! text, all through `luna-js-num`.

use super::{arg, number};
use crate::heap::Value;
use crate::limits::BYTES_PER_UNIT;
use crate::object::{Call, Class, Completion, Flags, JsObject};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};
use luna_js_num::Form;

pub(super) fn install(rt: &mut Runtime) {
    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    let class = Class::Number(Value::int32(0));
    let prototype = rt.alloc_object(&object_prototype, Vec::new(), Vec::new(), class);
    rt.set_intrinsic(Intrinsic::NumberPrototype, prototype.clone().into());
    let constructor = rt.native_constructor("Number", 1, call, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::Number, constructor.clone().into());
    // `parseInt` and `parseFloat` are these functions on the global object too.
    let parse_int = rt.method(&constructor, "parseInt", 2, super::global::parse_int);
    rt.set_intrinsic(Intrinsic::ParseInt, parse_int.into());
    let parse_float = rt.method(&constructor, "parseFloat", 1, super::global::parse_float);
    rt.set_intrinsic(Intrinsic::ParseFloat, parse_float.into());
    rt.methods(
        &constructor,
        &[
            ("isNaN", 1, is_nan),
            ("isFinite", 1, is_finite),
            ("isInteger", 1, is_integer),
            ("isSafeInteger", 1, is_safe_integer),
        ],
    );
    let constants = [
        ("MAX_VALUE", f64::MAX),
        ("MIN_VALUE", 5e-324),
        ("NaN", f64::NAN),
        ("NEGATIVE_INFINITY", f64::NEG_INFINITY),
        ("POSITIVE_INFINITY", f64::INFINITY),
        ("EPSILON", f64::EPSILON),
        ("MAX_SAFE_INTEGER", MAX_SAFE),
        ("MIN_SAFE_INTEGER", -MAX_SAFE),
    ];
    for (name, value) in constants {
        let key = rt.name(name);
        rt.define(&constructor, &key, number(value), Flags::NONE);
    }
    rt.methods(
        &prototype,
        &[
            ("toExponential", 1, to_exponential),
            ("toFixed", 1, to_fixed),
            ("toPrecision", 1, to_precision),
            ("toString", 1, to_string),
            ("toLocaleString", 0, to_locale_string),
            ("valueOf", 0, value_of),
        ],
    );
    rt.link(&constructor, &prototype);
}

/// 2^53 − 1.
const MAX_SAFE: f64 = 9_007_199_254_740_991.0;

/// `Number(value)`: ToNumeric of the value, a BigInt converted; +0 without one.
fn call(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    match args.first() {
        Some(value) => Ok(number(call.rt.to_number_from_numeric(value)?)),
        None => Ok(Value::int32(0)),
    }
}

fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let value = match args.first() {
        Some(value) => number(rt.to_number_from_numeric(value)?),
        None => Value::int32(0),
    };
    let proto = rt.prototype_from_constructor(&call.new_target, Intrinsic::NumberPrototype)?;
    let wrapper = rt.alloc_object(&proto, Vec::new(), Vec::new(), Class::Number(value));
    Ok(wrapper.into())
}

fn is_nan(_: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let number = arg(args, 0).as_number();
    Ok(Value::boolean(number.is_some_and(f64::is_nan)))
}

fn is_finite(_: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let number = arg(args, 0).as_number();
    Ok(Value::boolean(number.is_some_and(f64::is_finite)))
}

fn is_integer(_: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let number = arg(args, 0).as_number();
    Ok(Value::boolean(number.is_some_and(luna_js_num::is_integer)))
}

fn is_safe_integer(_: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let safe = |x: f64| luna_js_num::is_integer(x) && x.abs() <= MAX_SAFE;
    Ok(Value::boolean(arg(args, 0).as_number().is_some_and(safe)))
}

/// ECMA-262's thisNumberValue: the Number `this` is, or wraps.
fn this_number(rt: &mut Runtime, this: &Value, method: &str) -> Result<f64, Exception> {
    if let Some(number) = this.as_number() {
        return Ok(number);
    }
    let wrapped = rt.heap.payload::<JsObject>(this).map(JsObject::class);
    if let Some(Class::Number(value)) = wrapped
        && let Some(number) = value.as_number()
    {
        return Ok(number);
    }
    Err(rt.type_error(&format!(
        "Number.prototype.{method} needs a number as its this"
    )))
}

/// A count of digits from 0 (or 1 with `from_one`) to 100, or a `RangeError`.
fn digits(rt: &mut Runtime, count: f64, from_one: bool) -> Result<u32, Exception> {
    let lowest = if from_one { 1.0 } else { 0.0 };
    match (lowest..=100.0).contains(&count) {
        true => Ok(count as u32),
        false => Err(rt.range_error("the number of digits must be from 0 to 100")),
    }
}

/// `x` written in `form`, as a string; charged for the work and a unit of fuel per 16 of
/// its digits, each worked out one by one.
fn text(rt: &mut Runtime, x: f64, form: Form) -> Completion {
    let text = rt.number_text(x, form)?;
    rt.charge(text.len() as u64 * 4 / BYTES_PER_UNIT)?;
    Ok(rt.string(&text).into())
}

fn to_exponential(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let x = this_number(rt, &this, "toExponential")?;
    let fraction = arg(args, 0);
    let f = rt.to_integer_or_infinity(&fraction)?;
    if !x.is_finite() {
        return text(rt, x, Form::Shortest);
    }
    let f = match fraction.is_undefined() {
        true => None,
        false => Some(digits(rt, f, false)?),
    };
    text(rt, x, Form::Exponential(f))
}

fn to_fixed(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let x = this_number(rt, &this, "toFixed")?;
    let f = rt.to_integer_or_infinity(&arg(args, 0))?;
    let f = digits(rt, f, false)?;
    text(rt, x, Form::Fixed(f))
}

fn to_precision(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let x = this_number(rt, &this, "toPrecision")?;
    let precision = arg(args, 0);
    if precision.is_undefined() {
        return text(rt, x, Form::Shortest);
    }
    let p = rt.to_integer_or_infinity(&precision)?;
    if !x.is_finite() {
        return text(rt, x, Form::Shortest);
    }
    let p = digits(rt, p, true)?;
    text(rt, x, Form::Precision(p))
}

fn to_string(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let x = this_number(rt, &this, "toString")?;
    let radix = match arg(args, 0) {
        radix if radix.is_undefined() => 10.0,
        radix => rt.to_integer_or_infinity(&radix)?,
    };
    if !(2.0..=36.0).contains(&radix) {
        return Err(rt.range_error("the radix must be from 2 to 36"));
    }
    text(rt, x, Form::Radix(radix as u32))
}

/// Formatted by a new `Intl.NumberFormat` of the locales and options given; without Intl,
/// as `toString()`.
fn to_locale_string(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let x = this_number(call.rt, &this, "toLocaleString")?;
    #[cfg(feature = "intl")]
    {
        let (locales, options) = (super::arg(args, 0), super::arg(args, 1));
        crate::intl::number::to_locale_string(call.rt, &Value::number(x), &locales, &options)
    }
    #[cfg(not(feature = "intl"))]
    {
        let _ = args;
        text(call.rt, x, Form::Shortest)
    }
}

fn value_of(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    this_number(call.rt, &this, "valueOf").map(number)
}

impl Runtime {
    /// The Number ToNumeric of `value` gives, a BigInt converted to the nearest Number:
    /// what `Number(value)` gives.
    pub(crate) fn to_number_from_numeric(&mut self, value: &Value) -> Result<f64, Exception> {
        let primitive = self.to_primitive(value, crate::interp::Hint::Number)?;
        match crate::bigint::BigInt::from_value(&primitive) {
            Some(big) => {
                self.charge_limb_ops(big.limb_count() as u64)?;
                Ok(crate::bigint::to_f64(&big.limbs()))
            }
            None => self.to_number(&primitive),
        }
    }
}

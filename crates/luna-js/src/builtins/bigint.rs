//! `BigInt`: the function (a constructor that refuses `new`), `asIntN` and `asUintN`, and
//! the prototype's `toString`, `toLocaleString` and `valueOf`.

use super::arg;
use crate::atom::{Atom, Name};
use crate::bigint::{self, BigInt};
use crate::heap::{Ref, Value};
use crate::object::{Call, Class, Completion, Flags, JsObject};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};

pub(super) fn install(rt: &mut Runtime) {
    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    let prototype = rt.object_with_proto(&object_prototype);
    rt.set_intrinsic(Intrinsic::BigIntPrototype, prototype.clone().into());
    let constructor = rt.native_constructor("BigInt", 1, call, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::BigInt, constructor.clone().into());
    rt.methods(
        &constructor,
        &[("asUintN", 2, as_uint_n), ("asIntN", 2, as_int_n)],
    );
    rt.methods(
        &prototype,
        &[
            ("toString", 0, to_string),
            ("toLocaleString", 0, to_locale_string),
            ("valueOf", 0, value_of),
        ],
    );
    rt.link(&constructor, &prototype);
    let tag = rt.string("BigInt").into();
    let key = Name::fixed(Atom::SYMBOL_TO_STRING_TAG);
    rt.define(&prototype, &key, tag, Flags::CONFIGURABLE);
}

/// `BigInt(value)`: a Number that is an integer converted, anything else through ToBigInt.
fn call(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let primitive = rt.to_primitive(&arg(args, 0), crate::interp::Hint::Number)?;
    if let Some(number) = primitive.as_number() {
        return rt.number_to_bigint(number);
    }
    rt.to_bigint(&primitive).map(Value::from)
}

fn construct(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Err(call.rt.type_error("BigInt is not a constructor"))
}

/// ECMA-262's ToIndex.
fn to_index(rt: &mut Runtime, value: &Value) -> Result<u64, Exception> {
    let integer = rt.to_integer_or_infinity(value)?;
    if !(0.0..=9_007_199_254_740_991.0).contains(&integer) {
        return Err(rt.range_error("the index must be from 0 to 2^53 - 1"));
    }
    Ok(integer as u64)
}

fn as_int_n(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    wrap(call, args, bigint::as_int_n)
}

fn as_uint_n(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    wrap(call, args, bigint::as_uint_n)
}

type Wrap = fn(&[u64], u64) -> Result<bigint::Limbs, bigint::TooLarge>;

fn wrap(call: &mut Call<'_>, args: &[Value], wrap: Wrap) -> Completion {
    let rt = &mut *call.rt;
    let bits = to_index(rt, &arg(args, 0))?;
    let big = rt.to_bigint(&arg(args, 1))?;
    let limbs = big.limbs();
    rt.charge_limb_ops(limbs.len() as u64)?;
    let result = wrap(&limbs, bits);
    if let Ok(result) = &result {
        rt.charge_limb_ops(result.len() as u64)?;
    }
    rt.bigint(result)
}

/// ECMA-262's thisBigIntValue.
fn this_bigint(rt: &mut Runtime, this: &Value, method: &str) -> Result<Ref<BigInt>, Exception> {
    if let Some(big) = BigInt::from_value(this) {
        return Ok(big);
    }
    let wrapped = rt.heap.payload::<JsObject>(this).map(JsObject::class);
    if let Some(Class::BigInt(value)) = wrapped
        && let Some(big) = BigInt::from_value(value)
    {
        return Ok(big);
    }
    Err(rt.type_error(&format!(
        "BigInt.prototype.{method} needs a BigInt as its this"
    )))
}

fn to_string(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let big = this_bigint(rt, &this, "toString")?;
    let radix = match arg(args, 0) {
        radix if radix.is_undefined() => 10.0,
        radix => rt.to_integer_or_infinity(&radix)?,
    };
    if !(2.0..=36.0).contains(&radix) {
        return Err(rt.range_error("the radix must be from 2 to 36"));
    }
    rt.bigint_to_string(&big, radix as u32).map(Value::from)
}

/// Formatted by a new `Intl.NumberFormat` of the locales and options given; without Intl,
/// as `toString()`.
fn to_locale_string(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let big = this_bigint(call.rt, &this, "toLocaleString")?;
    #[cfg(feature = "intl")]
    {
        let (locales, options) = (super::arg(args, 0), super::arg(args, 1));
        crate::intl::number::to_locale_string(call.rt, &Value::from(big), &locales, &options)
    }
    #[cfg(not(feature = "intl"))]
    {
        let _ = args;
        call.rt.bigint_to_string(&big, 10).map(Value::from)
    }
}

fn value_of(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    this_bigint(call.rt, &this, "valueOf").map(Value::from)
}

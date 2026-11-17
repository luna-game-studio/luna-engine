//! `Math`: every function and constant of ES2025's `Math`. The transcendentals are `libm`'s
//! through `luna-js-num`, the functions compiled code calls, with ECMA-262's results where
//! C's differ.

use std::cell::Cell;

use luna_js_num::libm;

use super::{HIDDEN, arg, number};
use crate::atom::{Atom, Name};
use crate::heap::{Accounted, Copier, Kind, Nothing, Ref, Trace, Tracer, Value};
use crate::object::{Call, Completion, Flags, NativeFn};
use crate::realm::Intrinsic;
use crate::runtime::Runtime;

/// Native functions of one Number argument, each applying a function of `f64`.
macro_rules! unary {
    ($($name:ident = $f:expr;)*) => {
        $(fn $name(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
            let x = call.rt.to_number(&arg(args, 0))?;
            Ok(number($f(x)))
        })*
    };
}

unary! {
    abs = f64::abs;
    floor = f64::floor;
    ceil = f64::ceil;
    round = luna_js_num::js_round;
    sqrt = f64::sqrt;
    acos = libm::acos;
    asin = libm::asin;
    atan = libm::atan;
    cos = libm::cos;
    exp = libm::exp;
    log = libm::log;
    sin = libm::sin;
    tan = libm::tan;
    trunc = f64::trunc;
    sign = luna_js_num::sign;
    cosh = libm::cosh;
    sinh = libm::sinh;
    tanh = libm::tanh;
    acosh = libm::acosh;
    asinh = libm::asinh;
    atanh = libm::atanh;
    expm1 = libm::expm1;
    log1p = libm::log1p;
    log2 = libm::log2;
    log10 = libm::log10;
    cbrt = libm::cbrt;
    f16round = luna_js_num::f16round;
    fround = |x: f64| f64::from(x as f32);
}

/// What `Math.random` draws from: xorshift64*, as official QuickJS's.
struct Random(Cell<u64>);

impl Accounted for Random {
    const SIZE: u64 = 40;
}

impl Trace for Random {
    type Holds = Nothing;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, _: &mut Tracer<'_>) {}

    const COPIES: bool = true;

    fn copy(&self, _: &mut Copier<'_>) -> Random {
        Random(Cell::new(self.0.get()))
    }
}

/// Where every realm's `Math.random` starts.
// shortcut: one fixed seed, so a runtime's numbers are the same on every run and target;
// an embedder's seed when one asks for randomness that differs.
const SEED: u64 = 0x2545_f491_4f6c_dd1d;

pub(super) fn install(rt: &mut Runtime) {
    let math = rt.new_object();
    rt.set_intrinsic(Intrinsic::Math, math.clone().into());
    // Official QuickJS's order.
    let functions: [(&str, u32, NativeFn); 35] = [
        ("min", 2, min),
        ("max", 2, max),
        ("abs", 1, abs),
        ("floor", 1, floor),
        ("ceil", 1, ceil),
        ("round", 1, round),
        ("sqrt", 1, sqrt),
        ("acos", 1, acos),
        ("asin", 1, asin),
        ("atan", 1, atan),
        ("atan2", 2, atan2),
        ("cos", 1, cos),
        ("exp", 1, exp),
        ("log", 1, log),
        ("pow", 2, pow),
        ("sin", 1, sin),
        ("tan", 1, tan),
        ("trunc", 1, trunc),
        ("sign", 1, sign),
        ("cosh", 1, cosh),
        ("sinh", 1, sinh),
        ("tanh", 1, tanh),
        ("acosh", 1, acosh),
        ("asinh", 1, asinh),
        ("atanh", 1, atanh),
        ("expm1", 1, expm1),
        ("log1p", 1, log1p),
        ("log2", 1, log2),
        ("log10", 1, log10),
        ("cbrt", 1, cbrt),
        ("hypot", 2, hypot),
        ("random", 0, random),
        ("f16round", 1, f16round),
        ("fround", 1, fround),
        ("imul", 2, imul),
    ];
    for (name, length, call) in functions {
        let data = match name {
            "random" => rt.heap.alloc(Random(Cell::new(SEED))).into(),
            _ => Value::UNDEFINED,
        };
        let function = rt.native_function(name, length, call, data);
        let key = rt.name(name);
        rt.define(&math, &key, function.into(), HIDDEN);
    }
    rt.method(&math, "clz32", 1, clz32);
    let tag = rt.string("Math").into();
    rt.define(
        &math,
        &Name::fixed(Atom::SYMBOL_TO_STRING_TAG),
        tag,
        Flags::CONFIGURABLE,
    );
    let constants = [
        ("E", std::f64::consts::E),
        ("LN10", std::f64::consts::LN_10),
        ("LN2", std::f64::consts::LN_2),
        ("LOG2E", std::f64::consts::LOG2_E),
        ("LOG10E", std::f64::consts::LOG10_E),
        ("PI", std::f64::consts::PI),
        ("SQRT1_2", std::f64::consts::FRAC_1_SQRT_2),
        ("SQRT2", std::f64::consts::SQRT_2),
    ];
    for (name, value) in constants {
        let key = rt.name(name);
        rt.define(&math, &key, Value::number(value), Flags::NONE);
    }
}

/// Every argument as a Number, converted in order before any is used; a unit of fuel each.
fn all_numbers(call: &mut Call<'_>, args: &[Value]) -> Result<Vec<f64>, crate::Exception> {
    let rt = &mut *call.rt;
    args.iter()
        .map(|value| {
            rt.charge(1)?;
            rt.to_number(value)
        })
        .collect()
}

fn min(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let values = all_numbers(call, args)?;
    Ok(number(
        values.into_iter().fold(f64::INFINITY, luna_js_num::min),
    ))
}

fn max(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let values = all_numbers(call, args)?;
    Ok(number(
        values.into_iter().fold(f64::NEG_INFINITY, luna_js_num::max),
    ))
}

fn atan2(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let y = call.rt.to_number(&arg(args, 0))?;
    let x = call.rt.to_number(&arg(args, 1))?;
    Ok(number(libm::atan2(y, x)))
}

pub(super) fn pow(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let base = call.rt.to_number(&arg(args, 0))?;
    let exponent = call.rt.to_number(&arg(args, 1))?;
    Ok(number(luna_js_num::pow(base, exponent)))
}

/// `Math.hypot(...values)`: official QuickJS's fold of the two-argument `hypot`, which
/// gives +∞ for an infinity whatever else there is, NaN for a NaN otherwise, and +0 for
/// nothing but zeros.
fn hypot(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let values = all_numbers(call, args)?;
    let result = match values.split_first() {
        None => 0.0,
        Some((first, [])) => first.abs(),
        Some((first, rest)) => rest.iter().fold(*first, |r, a| luna_js_num::hypot(r, *a)),
    };
    Ok(number(result))
}

fn random(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    let state: Ref<Random> = call.data.to_ref().expect("random's data is its state");
    let mut x = state.0.get();
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    state.0.set(x);
    let bits = x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 12;
    Ok(Value::number(f64::from_bits(0x3ff << 52 | bits) - 1.0))
}

fn imul(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let a = luna_js_num::to_uint32(call.rt.to_number(&arg(args, 0))?);
    let b = luna_js_num::to_uint32(call.rt.to_number(&arg(args, 1))?);
    Ok(Value::int32(a.wrapping_mul(b).cast_signed()))
}

fn clz32(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let x = luna_js_num::to_uint32(call.rt.to_number(&arg(args, 0))?);
    Ok(Value::int32(x.leading_zeros() as i32))
}

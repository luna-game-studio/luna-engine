//! The global object: its value properties, its functions, `globalThis`, and the names of
//! the built-in objects.

use super::{HIDDEN, arg, number};
use crate::atom::{Atom, Name};
use crate::heap::Value;
use crate::limits::BYTES_PER_UNIT;
use crate::object::{Call, Completion, Flags};
use crate::realm::Intrinsic;
use crate::runtime::Runtime;
use crate::string::{CodeUnits, JsString};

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
            ("Iterator", Intrinsic::Iterator),
        ],
    );
    name(
        rt,
        &[
            ("parseInt", Intrinsic::ParseInt),
            ("parseFloat", Intrinsic::ParseFloat),
        ],
    );
    rt.methods(&global, &[("isNaN", 1, is_nan), ("isFinite", 1, is_finite)]);
    super::uri::install(rt, &global);
    let values = [
        (Atom::INFINITY, Value::number(f64::INFINITY)),
        (Atom::NAN, Value::number(f64::NAN)),
        (Atom::UNDEFINED, Value::UNDEFINED),
    ];
    for (key, value) in values {
        rt.define(&global, &Name::fixed(key), value, Flags::NONE);
    }
    let eval = rt.native_function("eval", 1, crate::eval::indirect, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::Eval, eval.clone().into());
    let key = rt.name("eval");
    rt.define(&global, &key, eval.into(), HIDDEN);
    name(
        rt,
        &[
            ("Number", Intrinsic::Number),
            ("Boolean", Intrinsic::Boolean),
            ("String", Intrinsic::String),
            ("Math", Intrinsic::Math),
            ("Reflect", Intrinsic::Reflect),
            ("Symbol", Intrinsic::Symbol),
        ],
    );
    let key = rt.name("globalThis");
    rt.define(&global, &key, global.clone().into(), HIDDEN);
    name(
        rt,
        &[
            ("BigInt", Intrinsic::BigInt),
            ("Date", Intrinsic::Date),
            ("RegExp", Intrinsic::RegExp),
            ("JSON", Intrinsic::Json),
            ("Proxy", Intrinsic::Proxy),
            ("Map", Intrinsic::Map),
            ("Set", Intrinsic::Set),
            ("WeakMap", Intrinsic::WeakMap),
            ("WeakSet", Intrinsic::WeakSet),
            ("ArrayBuffer", Intrinsic::ArrayBuffer),
            ("SharedArrayBuffer", Intrinsic::SharedArrayBuffer),
            ("Uint8ClampedArray", Intrinsic::Uint8ClampedArray),
            ("Int8Array", Intrinsic::Int8Array),
            ("Uint8Array", Intrinsic::Uint8Array),
            ("Int16Array", Intrinsic::Int16Array),
            ("Uint16Array", Intrinsic::Uint16Array),
            ("Int32Array", Intrinsic::Int32Array),
            ("Uint32Array", Intrinsic::Uint32Array),
            ("BigInt64Array", Intrinsic::BigInt64Array),
            ("BigUint64Array", Intrinsic::BigUint64Array),
            ("Float16Array", Intrinsic::Float16Array),
            ("Float32Array", Intrinsic::Float32Array),
            ("Float64Array", Intrinsic::Float64Array),
            ("DataView", Intrinsic::DataView),
            ("Atomics", Intrinsic::Atomics),
        ],
    );
    name(
        rt,
        &[
            ("Promise", Intrinsic::Promise),
            ("WeakRef", Intrinsic::WeakRef),
            ("FinalizationRegistry", Intrinsic::FinalizationRegistry),
        ],
    );
    #[cfg(feature = "intl")]
    name(rt, &[("Intl", Intrinsic::Intl)]);
}

/// The argument at `index` as a string, charged a unit per 64 code units to read.
fn text(call: &mut Call<'_>, args: &[Value], index: usize) -> Result<JsString, crate::Exception> {
    let string = call.rt.to_string(&arg(args, index))?;
    call.rt.charge(string.len() as u64 / BYTES_PER_UNIT)?;
    Ok(string)
}

pub(super) fn parse_int(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let text = text(call, args, 0)?;
    let radix = luna_js_num::to_int32(call.rt.to_number(&arg(args, 1))?);
    Ok(number(match text.code_units() {
        CodeUnits::Latin1(units) => luna_js_num::parse_int(units, radix),
        CodeUnits::Utf16(units) => luna_js_num::parse_int(units, radix),
    }))
}

pub(super) fn parse_float(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let text = text(call, args, 0)?;
    Ok(number(match text.code_units() {
        CodeUnits::Latin1(units) => luna_js_num::parse_float(units),
        CodeUnits::Utf16(units) => luna_js_num::parse_float(units),
    }))
}

fn is_nan(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    Ok(Value::boolean(call.rt.to_number(&arg(args, 0))?.is_nan()))
}

fn is_finite(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    Ok(Value::boolean(
        call.rt.to_number(&arg(args, 0))?.is_finite(),
    ))
}

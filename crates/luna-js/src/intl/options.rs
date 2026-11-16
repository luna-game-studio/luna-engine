//! The option processing of ECMA-402 clause 9.2: what every Intl constructor reads its
//! options with.

use crate::heap::Value;
use crate::object::{JsObject, Object};
use crate::runtime::{Exception, Runtime};
use crate::string::JsString;

/// The options object a constructor reads: `None` stands for an object with no properties.
pub type Options = Option<Object>;

/// GetOptionsObject: `undefined` reads as no options; anything else but an object is a
/// `TypeError`.
pub fn get_options_object(rt: &mut Runtime, options: &Value) -> Result<Options, Exception> {
    if options.is_undefined() {
        return Ok(None);
    }
    match options.to_ref::<JsObject>() {
        Some(object) => Ok(Some(object)),
        None => Err(rt.type_error("the options are not an object")),
    }
}

/// CoerceOptionsToObject: `undefined` reads as no options; anything else through ToObject.
pub fn coerce_options_to_object(rt: &mut Runtime, options: &Value) -> Result<Options, Exception> {
    if options.is_undefined() {
        return Ok(None);
    }
    rt.to_object(options).map(Some)
}

/// The value of the option `property`, read once; `undefined` without options.
pub fn read(rt: &mut Runtime, options: &Options, property: &str) -> Result<Value, Exception> {
    match options {
        Some(object) => rt.get_named(object, property),
        None => Ok(Value::UNDEFINED),
    }
}

/// GetOption for a string: the option converted to a string, one of `values` when there
/// are any (else a `RangeError`), or `fallback` when it is `undefined`. Every option read
/// this way takes ASCII only, so any other value is a `RangeError` at once.
pub fn get_string(
    rt: &mut Runtime,
    options: &Options,
    property: &str,
    values: &[&str],
    fallback: Option<&str>,
) -> Result<Option<String>, Exception> {
    let value = read(rt, options, property)?;
    if value.is_undefined() {
        return Ok(fallback.map(str::to_string));
    }
    let string = rt.to_string(&value)?;
    let text = rt.ascii(&string)?;
    match text {
        Some(text) if values.is_empty() || values.contains(&text.as_str()) => Ok(Some(text)),
        _ => Err(rt.range_error(&format!(
            "the option {property} has a value it does not take"
        ))),
    }
}

/// GetOption for a string whose value is checked by the caller: the string itself.
pub fn get_js_string(
    rt: &mut Runtime,
    options: &Options,
    property: &str,
) -> Result<Option<JsString>, Exception> {
    let value = read(rt, options, property)?;
    if value.is_undefined() {
        return Ok(None);
    }
    rt.to_string(&value).map(Some)
}

/// GetOption for a boolean: the option converted to a boolean, or `fallback` when it is
/// `undefined`.
pub fn get_boolean(
    rt: &mut Runtime,
    options: &Options,
    property: &str,
    fallback: Option<bool>,
) -> Result<Option<bool>, Exception> {
    let value = read(rt, options, property)?;
    if value.is_undefined() {
        return Ok(fallback);
    }
    Ok(Some(rt.to_boolean(&value)))
}

/// What GetBooleanOrStringNumberFormatOption gives.
#[derive(Clone, Debug, PartialEq)]
pub enum BooleanOrString {
    Boolean(bool),
    String(String),
}

/// GetBooleanOrStringNumberFormatOption: `true` and `false`, a falsy value as `false`, or
/// one of `values` as a string; `fallback` when the option is `undefined`.
pub fn get_boolean_or_string(
    rt: &mut Runtime,
    options: &Options,
    property: &str,
    values: &[&str],
    fallback: BooleanOrString,
) -> Result<BooleanOrString, Exception> {
    let value = read(rt, options, property)?;
    if value.is_undefined() {
        return Ok(fallback);
    }
    if value.as_boolean() == Some(true) {
        return Ok(BooleanOrString::Boolean(true));
    }
    if !rt.to_boolean(&value) {
        return Ok(BooleanOrString::Boolean(false));
    }
    let string = rt.to_string(&value)?;
    match rt.ascii(&string)? {
        Some(text) if values.contains(&text.as_str()) => Ok(BooleanOrString::String(text)),
        _ => Err(rt.range_error(&format!(
            "the option {property} has a value it does not take"
        ))),
    }
}

/// DefaultNumberOption: `value` converted to a number, which is to be an integer from
/// `minimum` to `maximum` once its fraction is dropped, or `fallback` when it is `undefined`.
pub fn default_number(
    rt: &mut Runtime,
    value: &Value,
    minimum: i32,
    maximum: i32,
    fallback: Option<i32>,
    property: &str,
) -> Result<Option<i32>, Exception> {
    if value.is_undefined() {
        return Ok(fallback);
    }
    let number = rt.to_number(value)?;
    if number.is_nan() || number < f64::from(minimum) || number > f64::from(maximum) {
        return Err(rt.range_error(&format!(
            "the option {property} is to be from {minimum} to {maximum}"
        )));
    }
    Ok(Some(number.floor() as i32))
}

/// GetNumberOption: the option `property` read once and checked by [`default_number`].
pub fn get_number(
    rt: &mut Runtime,
    options: &Options,
    property: &str,
    minimum: i32,
    maximum: i32,
    fallback: Option<i32>,
) -> Result<Option<i32>, Exception> {
    let value = read(rt, options, property)?;
    default_number(rt, &value, minimum, maximum, fallback, property)
}

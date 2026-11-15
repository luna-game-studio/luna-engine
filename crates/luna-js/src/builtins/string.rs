//! `String`: the function, `fromCharCode`, `fromCodePoint` and `raw`, and the prototype's
//! methods but those of regular expressions and `localeCompare`. A
//! method reads the code units where they are stored, a byte or two each, and makes a string
//! a byte per unit while every unit fits one.

use super::{HIDDEN, annex_b, arg};
use crate::atom::{Atom, Symbol};
use crate::heap::Value;
use crate::object::{Call, Class, Completion, JsObject};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};
use crate::string::{CodeUnits, JsString, StringBuilder};
use crate::unicode;
use luna_js_num::Form;

pub(super) fn install(rt: &mut Runtime) {
    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    let empty = rt.string("");
    let prototype = rt.string_object(&object_prototype, empty);
    rt.set_intrinsic(Intrinsic::StringPrototype, prototype.clone().into());
    let string = rt.native_constructor("String", 1, call, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::String, string.clone().into());
    rt.methods(
        &string,
        &[
            ("fromCharCode", 1, from_char_code),
            ("fromCodePoint", 1, from_code_point),
            ("raw", 1, raw),
        ],
    );
    rt.methods(
        &prototype,
        &[
            ("at", 1, at),
            ("charCodeAt", 1, char_code_at),
            ("charAt", 1, char_at),
            ("concat", 1, concat),
            ("codePointAt", 1, code_point_at),
            ("isWellFormed", 0, is_well_formed),
            ("toWellFormed", 0, to_well_formed),
            ("indexOf", 1, index_of),
            ("lastIndexOf", 1, last_index_of),
            ("includes", 1, includes),
            ("endsWith", 1, ends_with),
            ("startsWith", 1, starts_with),
            ("substring", 2, substring),
            ("substr", 2, annex_b::substr),
            ("slice", 2, slice),
            ("repeat", 1, repeat),
            ("padEnd", 1, pad_end),
            ("padStart", 1, pad_start),
            ("trim", 0, trim),
        ],
    );
    // Annex B's `trimRight` and `trimLeft` are the same functions as `trimEnd` and
    // `trimStart`.
    for (name, alias, method) in [
        ("trimEnd", "trimRight", trim_end as crate::object::NativeFn),
        ("trimStart", "trimLeft", trim_start),
    ] {
        let function = rt.method(&prototype, name, 0, method);
        let key = rt.name(alias);
        rt.define(&prototype, &key, function.into(), HIDDEN);
    }
    rt.methods(
        &prototype,
        &[
            ("toString", 0, this_string),
            ("valueOf", 0, this_string),
            ("toLowerCase", 0, to_lower_case),
            ("toUpperCase", 0, to_upper_case),
            // Locale-independent until Intl gives them a locale.
            ("toLocaleLowerCase", 0, to_lower_case),
            ("toLocaleUpperCase", 0, to_upper_case),
        ],
    );
    annex_b::install_html_methods(rt, &prototype);
    rt.link(&string, &prototype);
    // Official QuickJS adds it after the rest, with its Unicode tables.
    rt.method(&prototype, "normalize", 0, normalize);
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
    Ok(rt.string_object(&proto, value).into())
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

/// The string a method of `String.prototype` works on: `this`, which is not `null` or
/// `undefined`, as a string.
pub(super) fn this_text(
    rt: &mut Runtime,
    this: &Value,
    method: &str,
) -> Result<JsString, Exception> {
    if this.is_undefined() || this.is_null() {
        let what = if this.is_null() { "null" } else { "undefined" };
        let message = format!("String.prototype.{method} called on {what}");
        return Err(rt.type_error(&message));
    }
    rt.to_string(this)
}

/// Before a string of `length` code units is made, a byte each when `latin1`: checks that it
/// may be, and charges a unit of fuel per 64 bytes.
pub(super) fn room(rt: &mut Runtime, length: usize, latin1: bool) -> Result<(), Exception> {
    let bytes = rt.string_room(length, latin1)?;
    rt.charge(bytes / 64)
}

/// The code units of `string` from `start` to `end`.
pub(super) fn part(
    rt: &mut Runtime,
    string: &JsString,
    start: usize,
    end: usize,
) -> Result<Value, Exception> {
    if start == 0 && end == string.len() {
        return Ok(string.clone().into());
    }
    room(rt, end.saturating_sub(start), string.is_latin1())?;
    Ok(string.slice(&mut rt.heap, start, end.max(start)).into())
}

/// The strings of `parts` one after another.
fn join(rt: &mut Runtime, parts: &[JsString]) -> Result<JsString, Exception> {
    let length = parts.iter().map(JsString::len).sum();
    room(rt, length, parts.iter().all(JsString::is_latin1))?;
    let mut builder = StringBuilder::new();
    parts.iter().for_each(|part| builder.push_string(part));
    Ok(builder.finish(&mut rt.heap))
}

/// An integer argument as an index from 0 to `length`: a negative one counts from the end.
pub(super) fn relative(integer: f64, length: usize) -> usize {
    let length = length as f64;
    let index = if integer < 0.0 {
        length + integer
    } else {
        integer
    };
    index.clamp(0.0, length) as usize
}

/// An integer argument as an index from 0 to `length`.
fn clamped(integer: f64, length: usize) -> usize {
    integer.clamp(0.0, length as f64) as usize
}

/// The code unit at an argument's index, if the string has one there.
fn unit_at(
    rt: &mut Runtime,
    this: &Value,
    args: &[Value],
    method: &str,
) -> Result<(JsString, Option<usize>), Exception> {
    let text = this_text(rt, this, method)?;
    let position = rt.to_integer_or_infinity(&arg(args, 0))?;
    let index = (0.0..text.len() as f64)
        .contains(&position)
        .then_some(position as usize);
    Ok((text, index))
}

fn single(rt: &mut Runtime, unit: u16) -> Value {
    JsString::from_utf16(&mut rt.heap, &[unit]).into()
}

fn at(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = this_text(rt, &this, "at")?;
    let relative = rt.to_integer_or_infinity(&arg(args, 0))?;
    let index = if relative < 0.0 {
        text.len() as f64 + relative
    } else {
        relative
    };
    match (0.0..text.len() as f64).contains(&index) {
        true => Ok(single(
            rt,
            text.unit(index as usize).expect("an index inside"),
        )),
        false => Ok(Value::UNDEFINED),
    }
}

fn char_at(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let (text, index) = unit_at(call.rt, &this, args, "charAt")?;
    match index.and_then(|index| text.unit(index)) {
        Some(unit) => Ok(single(call.rt, unit)),
        None => Ok(call.rt.string("").into()),
    }
}

fn char_code_at(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let (text, index) = unit_at(call.rt, &this, args, "charCodeAt")?;
    let unit = index.and_then(|index| text.unit(index));
    Ok(unit.map_or(Value::number(f64::NAN), |unit| {
        Value::int32(i32::from(unit))
    }))
}

/// ECMA-262's CodePointAt: a surrogate pair is one code point, a lone surrogate itself.
pub(super) fn code_point(text: &JsString, index: usize) -> (u32, usize) {
    let first = text.unit(index).expect("an index inside");
    if let (0xD800..=0xDBFF, Some(second @ 0xDC00..=0xDFFF)) = (first, text.unit(index + 1)) {
        let code = 0x10000 + ((u32::from(first) - 0xD800) << 10) + (u32::from(second) - 0xDC00);
        return (code, 2);
    }
    (u32::from(first), 1)
}

fn code_point_at(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let (text, index) = unit_at(call.rt, &this, args, "codePointAt")?;
    Ok(index.map_or(Value::UNDEFINED, |index| {
        Value::int32(code_point(&text, index).0 as i32)
    }))
}

fn concat(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let mut parts = vec![this_text(rt, &this, "concat")?];
    for value in args {
        rt.charge(1)?;
        parts.push(rt.to_string(value)?);
    }
    join(rt, &parts).map(Value::from)
}

fn is_well_formed(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = this_text(rt, &this, "isWellFormed")?;
    rt.charge(text.len() as u64 / 64)?;
    Ok(Value::boolean(match text.code_units() {
        CodeUnits::Latin1(_) => true,
        CodeUnits::Utf16(units) => unicode::is_well_formed(units),
    }))
}

fn to_well_formed(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = this_text(rt, &this, "toWellFormed")?;
    rt.charge(text.len() as u64 / 64)?;
    match text.code_units() {
        CodeUnits::Utf16(units) if !unicode::is_well_formed(units) => {
            room(rt, units.len(), false)?;
            let units = unicode::to_well_formed(units);
            Ok(JsString::from_wide_vec(&mut rt.heap, units).into())
        }
        _ => Ok(text.into()),
    }
}

/// Where `pattern` is in `text` at one of `starts`, the first in their order, each start
/// leaving room for the whole pattern. A unit of fuel per 64 code units compared.
fn find(
    rt: &mut Runtime,
    text: &JsString,
    pattern: &JsString,
    starts: impl Iterator<Item = usize>,
) -> Result<Option<usize>, Exception> {
    match (text.code_units(), pattern.code_units()) {
        (CodeUnits::Latin1(text), CodeUnits::Latin1(pattern)) => find_in(rt, text, pattern, starts),
        (CodeUnits::Utf16(text), CodeUnits::Latin1(pattern)) => find_in(rt, text, pattern, starts),
        (CodeUnits::Utf16(text), CodeUnits::Utf16(pattern)) => find_in(rt, text, pattern, starts),
        // A pattern stored two bytes a unit has a unit no Latin-1 text has.
        (CodeUnits::Latin1(_), CodeUnits::Utf16(_)) => Ok(None),
    }
}

fn find_in<T: Copy + Into<u16>, P: Copy + Into<u16>>(
    rt: &mut Runtime,
    text: &[T],
    pattern: &[P],
    starts: impl Iterator<Item = usize>,
) -> Result<Option<usize>, Exception> {
    let mut compared = 0;
    for start in starts {
        let window = &text[start..start + pattern.len()];
        let same = window
            .iter()
            .zip(pattern)
            .take_while(|(a, b)| (**a).into() == (**b).into())
            .count();
        compared += same as u64 + 1;
        if same == pattern.len() {
            rt.charge(compared / 64)?;
            return Ok(Some(start));
        }
        if compared >= 1 << 16 {
            rt.charge(compared / 64)?;
            compared %= 64;
        }
    }
    rt.charge(compared / 64)?;
    Ok(None)
}

/// Whether `pattern` is in `text` at `start`.
fn found_at(
    rt: &mut Runtime,
    text: &JsString,
    pattern: &JsString,
    start: usize,
) -> Result<bool, Exception> {
    Ok(find(rt, text, pattern, std::iter::once(start))?.is_some())
}

/// ECMA-262's IsRegExp.
fn is_regexp(rt: &mut Runtime, value: &Value) -> Result<bool, Exception> {
    let Some(object) = value.to_ref::<JsObject>() else {
        return Ok(false);
    };
    let matcher = rt.get(&object, Atom::SYMBOL_MATCH, value)?;
    if !matcher.is_undefined() {
        return Ok(rt.to_boolean(&matcher));
    }
    Ok(matches!(rt.heap.get(&object).class(), Class::RegExp))
}

/// The string a search looks for, which is not a regular expression.
fn search_text(rt: &mut Runtime, args: &[Value], method: &str) -> Result<JsString, Exception> {
    let value = arg(args, 0);
    if is_regexp(rt, &value)? {
        let message = format!("String.prototype.{method} does not take a regular expression");
        return Err(rt.type_error(&message));
    }
    rt.to_string(&value)
}

fn index_of(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = this_text(rt, &this, "indexOf")?;
    let pattern = rt.to_string(&arg(args, 0))?;
    let start = clamped(rt.to_integer_or_infinity(&arg(args, 1))?, text.len());
    let last = text.len().checked_sub(pattern.len());
    let found = match last {
        Some(last) if start <= last => find(rt, &text, &pattern, start..=last)?,
        _ => None,
    };
    Ok(found.map_or(Value::int32(-1), |index| Value::int32(index as i32)))
}

fn last_index_of(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = this_text(rt, &this, "lastIndexOf")?;
    let pattern = rt.to_string(&arg(args, 0))?;
    let position = rt.to_number(&arg(args, 1))?;
    let position = match position.is_nan() {
        true => f64::INFINITY,
        false => position.trunc(),
    };
    let start = clamped(position, text.len());
    let found = match text.len().checked_sub(pattern.len()) {
        Some(last) => find(rt, &text, &pattern, (0..=start.min(last)).rev())?,
        None => None,
    };
    Ok(found.map_or(Value::int32(-1), |index| Value::int32(index as i32)))
}

fn includes(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = this_text(rt, &this, "includes")?;
    let pattern = search_text(rt, args, "includes")?;
    let start = clamped(rt.to_integer_or_infinity(&arg(args, 1))?, text.len());
    let found = match text.len().checked_sub(pattern.len()) {
        Some(last) if start <= last => find(rt, &text, &pattern, start..=last)?.is_some(),
        _ => false,
    };
    Ok(Value::boolean(found))
}

fn starts_with(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = this_text(rt, &this, "startsWith")?;
    let pattern = search_text(rt, args, "startsWith")?;
    let start = clamped(rt.to_integer_or_infinity(&arg(args, 1))?, text.len());
    let fits = start + pattern.len() <= text.len();
    Ok(Value::boolean(
        fits && found_at(rt, &text, &pattern, start)?,
    ))
}

fn ends_with(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = this_text(rt, &this, "endsWith")?;
    let pattern = search_text(rt, args, "endsWith")?;
    let end = match arg(args, 1) {
        end if end.is_undefined() => text.len(),
        end => clamped(rt.to_integer_or_infinity(&end)?, text.len()),
    };
    let found = match end.checked_sub(pattern.len()) {
        Some(start) => found_at(rt, &text, &pattern, start)?,
        None => false,
    };
    Ok(Value::boolean(found))
}

fn substring(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = this_text(rt, &this, "substring")?;
    let start = clamped(rt.to_integer_or_infinity(&arg(args, 0))?, text.len());
    let end = match arg(args, 1) {
        end if end.is_undefined() => text.len(),
        end => clamped(rt.to_integer_or_infinity(&end)?, text.len()),
    };
    part(rt, &text, start.min(end), start.max(end))
}

fn slice(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = this_text(rt, &this, "slice")?;
    let start = relative(rt.to_integer_or_infinity(&arg(args, 0))?, text.len());
    let end = match arg(args, 1) {
        end if end.is_undefined() => text.len(),
        end => relative(rt.to_integer_or_infinity(&end)?, text.len()),
    };
    part(rt, &text, start, end)
}

fn repeat(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = this_text(rt, &this, "repeat")?;
    let count = rt.to_integer_or_infinity(&arg(args, 0))?;
    if count < 0.0 || count == f64::INFINITY {
        return Err(rt.range_error("the count must be from 0 to a finite number"));
    }
    if count == 0.0 || text.is_empty() {
        return Ok(rt.string("").into());
    }
    let count = count as usize;
    room(rt, text.len().saturating_mul(count), text.is_latin1())?;
    // Built once, where the string keeps it.
    Ok(match text.code_units() {
        CodeUnits::Latin1(units) => JsString::from_latin1_vec(&mut rt.heap, units.repeat(count)),
        CodeUnits::Utf16(units) => JsString::from_wide_vec(&mut rt.heap, units.repeat(count)),
    }
    .into())
}

fn pad_start(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    pad(call.rt, &this, args, "padStart")
}

fn pad_end(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    pad(call.rt, &this, args, "padEnd")
}

/// ECMA-262's StringPaddingBuiltinsImpl.
fn pad(rt: &mut Runtime, this: &Value, args: &[Value], method: &str) -> Completion {
    let text = this_text(rt, this, method)?;
    let length = rt.to_integer_or_infinity(&arg(args, 0))?;
    let length = length.clamp(0.0, 9_007_199_254_740_991.0) as usize;
    if length <= text.len() {
        return Ok(text.into());
    }
    let filler = match arg(args, 1) {
        filler if filler.is_undefined() => rt.string(" "),
        filler => rt.to_string(&filler)?,
    };
    if filler.is_empty() {
        return Ok(text.into());
    }
    room(rt, length, text.is_latin1() && filler.is_latin1())?;
    let mut builder = StringBuilder::new();
    let fill = |builder: &mut StringBuilder| {
        let units = (0..length - text.len()).map(|index| filler.unit(index % filler.len()));
        units.for_each(|unit| builder.push(unit.expect("an index inside")));
    };
    if method == "padStart" {
        fill(&mut builder);
    }
    builder.push_string(&text);
    if method == "padEnd" {
        fill(&mut builder);
    }
    Ok(builder.finish(&mut rt.heap).into())
}

/// The code units of `text`, two bytes each, after a unit of fuel for each: what case
/// conversion and normalization read, a table lookup a code unit.
fn wide_units(rt: &mut Runtime, text: &JsString) -> Result<Vec<u16>, Exception> {
    rt.charge(text.len() as u64)?;
    Ok(text.units().collect())
}

/// `units` as a new string, after checking that it may be made.
fn from_units(rt: &mut Runtime, units: Vec<u16>) -> Completion {
    room(rt, units.len(), units.iter().all(|unit| *unit < 0x100))?;
    Ok(JsString::from_utf16(&mut rt.heap, &units).into())
}

fn to_lower_case(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = this_text(rt, &this, "toLowerCase")?;
    let units = wide_units(rt, &text)?;
    from_units(rt, unicode::to_lower_case(&units))
}

fn to_upper_case(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = this_text(rt, &this, "toUpperCase")?;
    let units = wide_units(rt, &text)?;
    from_units(rt, unicode::to_upper_case(&units))
}

fn normalize(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = this_text(rt, &this, "normalize")?;
    let form = match arg(args, 0) {
        form if form.is_undefined() => unicode::Form::Nfc,
        form => {
            let name = rt.to_string(&form)?;
            let found = match name.as_latin1() {
                Some(bytes) => std::str::from_utf8(bytes)
                    .ok()
                    .and_then(unicode::Form::from_name),
                None => None,
            };
            match found {
                Some(form) => form,
                None => {
                    return Err(
                        rt.range_error("the normalization form must be NFC, NFD, NFKC or NFKD")
                    );
                }
            }
        }
    };
    let units = wide_units(rt, &text)?;
    from_units(rt, unicode::normalize(&units, form))
}

fn trim(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    trimmed(call.rt, &this, "trim", true, true)
}

fn trim_start(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    trimmed(call.rt, &this, "trimStart", true, false)
}

fn trim_end(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    trimmed(call.rt, &this, "trimEnd", false, true)
}

/// The string without ECMA-262's white space and line terminators at its start, its end, or
/// both.
fn trimmed(rt: &mut Runtime, this: &Value, method: &str, start: bool, end: bool) -> Completion {
    let text = this_text(rt, this, method)?;
    let space = |index: &usize| unicode::is_white_space(u32::from(text.unit(*index).unwrap_or(0)));
    let first = match start {
        true => (0..text.len())
            .find(|index| !space(index))
            .unwrap_or(text.len()),
        false => 0,
    };
    let last = match end {
        true => (first..text.len())
            .rev()
            .find(|index| !space(index))
            .map_or(first, |index| index + 1),
        false => text.len(),
    };
    rt.charge((first + text.len() - last) as u64 / 64)?;
    part(rt, &text, first, last)
}

fn from_char_code(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let mut units = Vec::with_capacity(args.len());
    for value in args {
        rt.charge(1)?;
        units.push(luna_js_num::to_uint16(rt.to_number(value)?));
    }
    room(rt, units.len(), false)?;
    Ok(JsString::from_utf16(&mut rt.heap, &units).into())
}

fn from_code_point(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let mut units = Vec::with_capacity(args.len());
    for value in args {
        rt.charge(1)?;
        let code = rt.to_number(value)?;
        if !luna_js_num::is_integer(code) || !(0.0..=1_114_111.0).contains(&code) {
            let shown = rt.number_text(code, Form::Shortest)?;
            return Err(rt.range_error(&format!("{shown} is not a code point")));
        }
        let character = char::from_u32(code as u32);
        match character {
            Some(character) => units.extend_from_slice(character.encode_utf16(&mut [0; 2])),
            // A surrogate stands for itself.
            None => units.push(code as u16),
        }
    }
    room(rt, units.len(), false)?;
    Ok(JsString::from_utf16(&mut rt.heap, &units).into())
}

/// `String.raw(template, ...substitutions)`: the template's raw strings with the
/// substitutions between them.
fn raw(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let cooked = rt.to_object(&arg(args, 0))?;
    let key = rt.name("raw");
    let raw = rt.get(&cooked, key.atom(), &cooked.clone().into())?;
    let literals = rt.to_object(&raw)?;
    let count = rt.length_of(&literals)?;
    let mut builder = StringBuilder::new();
    for index in 0..count {
        rt.charge(1)?;
        let literal = rt.element(&literals, index)?;
        builder.push_string(&rt.to_string(&literal)?);
        if let Some(substitution) = args.get(1 + index as usize).filter(|_| index + 1 < count) {
            builder.push_string(&rt.to_string(substitution)?);
        }
        // Checked as the string grows, so that a long list ends once it is too long.
        rt.string_room(builder.len(), builder.is_latin1())?;
    }
    room(rt, builder.len(), builder.is_latin1())?;
    Ok(builder.finish(&mut rt.heap).into())
}

//! `String`: the function, `fromCharCode`, `fromCodePoint` and `raw`, and the prototype's
//! methods but those of regular expressions; the locale methods stand on Intl with the
//! feature `intl`. A
//! method reads the code units where they are stored, a byte or two each, and makes a string
//! a byte per unit while every unit fits one.

use super::{HIDDEN, annex_b, arg, regexp};
use crate::atom::Symbol;
use crate::atom::{Atom, Name};
use crate::heap::Value;
use crate::limits::{MAX_STRING_LENGTH, Terminated};
use crate::object::{Call, Class, Completion, JsObject};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Room, Runtime};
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
            ("match", 1, match_),
            ("matchAll", 1, match_all),
            ("search", 1, search),
            ("split", 2, split),
            ("substring", 2, substring),
            ("substr", 2, annex_b::substr),
            ("slice", 2, slice),
            ("repeat", 1, repeat),
            ("replace", 2, replace),
            ("replaceAll", 2, replace_all),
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
            ("toLocaleLowerCase", 0, to_locale_lower_case),
            ("toLocaleUpperCase", 0, to_locale_upper_case),
        ],
    );
    annex_b::install_html_methods(rt, &prototype);
    rt.link(&string, &prototype);
    // Official QuickJS adds them after the rest, with its Unicode tables.
    rt.method(&prototype, "normalize", 0, normalize);
    rt.method(&prototype, "localeCompare", 1, locale_compare);
}

fn to_locale_lower_case(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    locale_case(call.rt, &this, args, false)
}

fn to_locale_upper_case(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    locale_case(call.rt, &this, args, true)
}

/// `toLocaleUpperCase` and `toLocaleLowerCase`: Unicode's default conversion, bounded as
/// `toUpperCase`'s is; with the feature `intl`, a language with its own rules (Turkish and
/// Azeri dotted i, Lithuanian dot above, Greek, Armenian, Dutch) maps by them instead.
fn locale_case(rt: &mut Runtime, this: &Value, args: &[Value], upper: bool) -> Completion {
    let method = if upper {
        "toLocaleUpperCase"
    } else {
        "toLocaleLowerCase"
    };
    let text = this_text(rt, this, method)?;
    #[cfg(feature = "intl")]
    if let Some(language) = crate::intl::case::tailored_language(rt, &arg(args, 0))? {
        return converted(rt, &text, |units, max_units, room| {
            crate::intl::case::map_within(units, &language, upper, max_units, room)
        });
    }
    #[cfg(not(feature = "intl"))]
    let _ = args;
    match upper {
        true => converted(rt, &text, unicode::to_upper_case_within),
        false => converted(rt, &text, unicode::to_lower_case_within),
    }
}

/// `localeCompare(that, locales, options)`: with the feature `intl`, the order of a
/// collator for `locales` and `options`; without it, the order of the code units.
fn locale_compare(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = this_text(rt, &this, "localeCompare")?;
    let that = rt.to_string(&arg(args, 0))?;
    #[cfg(feature = "intl")]
    {
        crate::intl::collator::locale_compare(rt, &text, &that, &arg(args, 1), &arg(args, 2))
    }
    #[cfg(not(feature = "intl"))]
    {
        rt.charge(1 + (text.len() + that.len()) as u64 / 64)?;
        let order = match text.units().cmp(that.units()) {
            std::cmp::Ordering::Less => -1.0,
            std::cmp::Ordering::Equal => 0.0,
            std::cmp::Ordering::Greater => 1.0,
        };
        Ok(Value::number(order))
    }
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

/// The string a search looks for, which is not a regular expression.
fn search_text(rt: &mut Runtime, args: &[Value], method: &str) -> Result<JsString, Exception> {
    let value = arg(args, 0);
    if rt.is_regexp(&value)? {
        let message = format!("String.prototype.{method} does not take a regular expression");
        return Err(rt.type_error(&message));
    }
    rt.to_string(&value)
}

/// The receiver of a method of `String.prototype` that a regular expression may take over,
/// which is not `null` or `undefined`.
fn coercible(rt: &mut Runtime, this: &Value, method: &str) -> Result<(), Exception> {
    if this.is_undefined() || this.is_null() {
        let what = if this.is_null() { "null" } else { "undefined" };
        let message = format!("String.prototype.{method} called on {what}");
        return Err(rt.type_error(&message));
    }
    Ok(())
}

/// The method of `value` at the well-known symbol `key`, when `value` is an object that has
/// one: what takes the call over.
fn take_over(rt: &mut Runtime, value: &Value, key: Atom) -> Result<Option<Value>, Exception> {
    match value.is::<JsObject>() {
        true => rt.get_method(value, key),
        false => Ok(None),
    }
}

/// `match`, `matchAll` and `search`: the regular expression's method, or one of a new
/// regular expression of the argument with `flags`.
fn by_symbol(
    rt: &mut Runtime,
    this: &Value,
    args: &[Value],
    key: Atom,
    method: &str,
    flags: &str,
) -> Completion {
    coercible(rt, this, method)?;
    let regexp = arg(args, 0);
    if let Some(found) = take_over(rt, &regexp, key)? {
        return rt.call(&found, &regexp, std::slice::from_ref(this));
    }
    let text = rt.to_string(this)?;
    let flags = match flags {
        "" => Value::UNDEFINED,
        flags => rt.string(flags).into(),
    };
    let created = rt.regexp_create(&regexp, &flags)?;
    let found = rt.get_v(&created, key)?;
    rt.call(&found, &created, &[text.into()])
}

fn match_(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    by_symbol(call.rt, &this, args, Atom::SYMBOL_MATCH, "match", "")
}

fn search(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    by_symbol(call.rt, &this, args, Atom::SYMBOL_SEARCH, "search", "")
}

/// A `TypeError` when `value` is a regular expression whose flags have no `g`.
fn require_global(rt: &mut Runtime, value: &Value, method: &str) -> Result<(), Exception> {
    if !value.is::<JsObject>() || !rt.is_regexp(value)? {
        return Ok(());
    }
    let key = rt.name("flags");
    let flags = rt.get_v(value, key.atom())?;
    rt.require_object_coercible(&flags)?;
    let flags = rt.to_string(&flags)?;
    match flags.units().any(|unit| unit == u16::from(b'g')) {
        true => Ok(()),
        false => {
            let message = format!("String.prototype.{method} needs a global regular expression");
            Err(rt.type_error(&message))
        }
    }
}

fn match_all(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    coercible(rt, &this, "matchAll")?;
    require_global(rt, &arg(args, 0), "matchAll")?;
    by_symbol(rt, &this, args, Atom::SYMBOL_MATCH_ALL, "matchAll", "g")
}

fn replace(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    replaced(call.rt, &this, args, false)
}

fn replace_all(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    replaced(call.rt, &this, args, true)
}

/// `replace` and `replaceAll`: the search value's `[Symbol.replace]`, or a search for the
/// string it converts to, the first place or every place it is found.
fn replaced(rt: &mut Runtime, this: &Value, args: &[Value], all: bool) -> Completion {
    let method = if all { "replaceAll" } else { "replace" };
    coercible(rt, this, method)?;
    let (search, replacer) = (arg(args, 0), arg(args, 1));
    if all {
        require_global(rt, &search, method)?;
    }
    if let Some(found) = take_over(rt, &search, Atom::SYMBOL_REPLACE)? {
        return rt.call(&found, &search, &[this.clone(), replacer]);
    }
    let text = rt.to_string(this)?;
    let pattern = rt.to_string(&search)?;
    let template = match rt.is_callable(&replacer) {
        true => None,
        false => Some(rt.to_string(&replacer)?),
    };
    // The places found are held while the replacer runs.
    let mut positions = Vec::new();
    let mut _room = rt.room(0)?;
    let advance_by = pattern.len().max(1);
    let mut start = 0;
    while let Some(last) = text
        .len()
        .checked_sub(pattern.len())
        .filter(|last| start <= *last)
    {
        let Some(found) = find(rt, &text, &pattern, start..=last)? else {
            break;
        };
        positions.push(found);
        if positions.len().is_power_of_two() {
            _room = rt.room(positions.len() as u64 * 2 * Room::VALUE)?;
        }
        if !all {
            break;
        }
        rt.charge(1)?;
        start = found + advance_by;
    }
    if positions.is_empty() {
        return Ok(text.into());
    }
    // The result is counted against the cap while the replacer runs.
    let (mut out, mut end) = (regexp::Growing::new(), 0);
    for position in positions {
        out.push_part(rt, &text, end, position)?;
        match &template {
            None => {
                let arguments = [
                    pattern.clone().into(),
                    Value::int32(position as i32),
                    text.clone().into(),
                ];
                let value = rt.call(&replacer, &Value::UNDEFINED, &arguments)?;
                let replacement = rt.to_string(&value)?;
                out.push_string(rt, &replacement)?;
            }
            Some(template) => {
                regexp::substitute(rt, &mut out, &pattern, &text, position, &[], None, template)?;
            }
        }
        end = position + pattern.len();
    }
    out.push_part(rt, &text, end, text.len())?;
    Ok(out.finish(rt)?.into())
}

/// `split(separator, limit)`: the separator's `[Symbol.split]`, or the parts between the
/// places the string it converts to is found.
fn split(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    coercible(rt, &this, "split")?;
    let (separator, limit) = (arg(args, 0), arg(args, 1));
    if let Some(found) = take_over(rt, &separator, Atom::SYMBOL_SPLIT)? {
        return rt.call(&found, &separator, &[this, limit]);
    }
    let text = rt.to_string(&this)?;
    let limit = match limit.is_undefined() {
        true => u32::MAX,
        false => luna_js_num::to_uint32(rt.to_number(&limit)?),
    } as usize;
    let pattern = rt.to_string(&separator)?;
    let array = rt.new_array(Vec::new());
    if limit == 0 {
        return Ok(array.into());
    }
    if separator.is_undefined() {
        rt.create_data_property(&array, &Name::index(0).expect("an index"), text.into())?;
        return Ok(array.into());
    }
    let mut count = 0;
    let mut push = |rt: &mut Runtime, part: Value| -> Result<bool, Exception> {
        rt.charge(1)?;
        let key = rt.index_key(count);
        rt.create_data_property(&array, &key, part)?;
        count += 1;
        Ok(count as usize == limit)
    };
    if pattern.is_empty() {
        for index in 0..text.len() {
            let unit = text.unit(index).expect("an index inside");
            let part = single(rt, unit);
            if push(rt, part)? {
                break;
            }
        }
        return Ok(array.into());
    }
    if text.is_empty() {
        push(rt, text.into())?;
        return Ok(array.into());
    }
    let mut start = 0;
    while let Some(last) = text
        .len()
        .checked_sub(pattern.len())
        .filter(|last| start <= *last)
    {
        let Some(found) = find(rt, &text, &pattern, start..=last)? else {
            break;
        };
        let part = part(rt, &text, start, found)?;
        if push(rt, part)? {
            return Ok(array.into());
        }
        start = found + pattern.len();
    }
    let rest = part(rt, &text, start, text.len())?;
    push(rt, rest)?;
    Ok(array.into())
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

/// `text` converted by `convert`, given the longest a string may be and the bytes left
/// under the cap for what it makes, which it does not make when they do not fit: then once
/// more after a cycle pass, and else the call is out of memory.
fn converted(
    rt: &mut Runtime,
    text: &JsString,
    convert: impl Fn(&[u16], usize, usize) -> Result<Vec<u16>, unicode::Passed>,
) -> Completion {
    let units = wide_units(rt, text)?;
    let left = |rt: &Runtime| usize::try_from(rt.heap.room_under_cap()).unwrap_or(usize::MAX);
    let mut out = convert(&units, MAX_STRING_LENGTH, left(rt));
    if out == Err(unicode::Passed::Room) {
        rt.collect();
        rt.charge(units.len() as u64)?;
        out = convert(&units, MAX_STRING_LENGTH, left(rt));
    }
    match out {
        Ok(out) => {
            // What a conversion writes beyond what it read: a decomposition's expansion.
            rt.charge(out.len().saturating_sub(units.len()) as u64)?;
            room(rt, out.len(), out.iter().all(|unit| *unit < 0x100))?;
            Ok(JsString::from_utf16(&mut rt.heap, &out).into())
        }
        Err(unicode::Passed::Length) => {
            Err(rt.range_error("the string would be longer than 2^30 - 1 code units"))
        }
        Err(unicode::Passed::Room) => Err(Exception::terminated(Terminated::Memory)),
    }
}

fn to_lower_case(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = this_text(rt, &this, "toLowerCase")?;
    converted(rt, &text, unicode::to_lower_case_within)
}

fn to_upper_case(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = this_text(rt, &this, "toUpperCase")?;
    converted(rt, &text, unicode::to_upper_case_within)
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
    converted(rt, &text, |units, max_units, room| {
        unicode::normalize_within(units, form, max_units, room)
    })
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

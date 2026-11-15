//! What ECMA-262's Annex B adds to `String.prototype` and the global object: `substr`, the
//! HTML methods, `escape` and `unescape`. `trimLeft` and `trimRight` are made with `String`.

use super::arg;
use super::string::{part, relative, room, this_text};
use crate::heap::Value;
use crate::object::{Call, Completion, NativeFn, Object};
use crate::runtime::{Exception, Runtime};
use crate::string::{JsString, StringBuilder};

pub(super) fn substr(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = this_text(rt, &this, "substr")?;
    let start = relative(rt.to_integer_or_infinity(&arg(args, 0))?, text.len());
    let length = match arg(args, 1) {
        length if length.is_undefined() => text.len() as f64,
        length => rt.to_integer_or_infinity(&length)?,
    };
    let end = start + length.clamp(0.0, (text.len() - start) as f64) as usize;
    part(rt, &text, start, end)
}

/// Each HTML method: its name, its tag, and the attribute its argument gives.
const HTML: [(&str, &str, Option<&str>, NativeFn); 13] = [
    ("anchor", "a", Some("name"), anchor),
    ("big", "big", None, big),
    ("blink", "blink", None, blink),
    ("bold", "b", None, bold),
    ("fixed", "tt", None, fixed),
    ("fontcolor", "font", Some("color"), fontcolor),
    ("fontsize", "font", Some("size"), fontsize),
    ("italics", "i", None, italics),
    ("link", "a", Some("href"), link),
    ("small", "small", None, small),
    ("strike", "strike", None, strike),
    ("sub", "sub", None, sub),
    ("sup", "sup", None, sup),
];

pub(super) fn install_html_methods(rt: &mut Runtime, prototype: &Object) {
    for (name, _, attribute, method) in HTML {
        rt.method(prototype, name, u32::from(attribute.is_some()), method);
    }
}

macro_rules! html {
    ($($name:ident)*) => {$(
        fn $name(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
            create_html(call.rt, &this, args, stringify!($name))
        }
    )*};
}

html!(anchor big blink bold fixed fontcolor fontsize italics link small strike sub sup);

/// ECMA-262's CreateHTML: the string inside the method's tag, with its attribute when it has
/// one, `"` in the attribute's value written `&quot;`.
fn create_html(rt: &mut Runtime, this: &Value, args: &[Value], method: &str) -> Completion {
    let (_, tag, attribute, _) = HTML
        .iter()
        .find(|html| html.0 == method)
        .expect("an HTML method");
    let text = this_text(rt, this, method)?;
    let mut parts = vec![rt.string(&format!("<{tag}"))];
    if let Some(attribute) = attribute {
        let value = rt.to_string(&arg(args, 0))?;
        let mut quoted = StringBuilder::new();
        for unit in value.units() {
            match unit {
                0x22 => quoted.push_str("&quot;"),
                unit => quoted.push(unit),
            }
        }
        parts.push(rt.string(&format!(" {attribute}=\"")));
        room(rt, quoted.len(), quoted.is_latin1())?;
        parts.push(quoted.finish(&mut rt.heap));
        parts.push(rt.string("\""));
    }
    parts.push(rt.string(">"));
    parts.push(text);
    parts.push(rt.string(&format!("</{tag}>")));
    let length = parts.iter().map(JsString::len).sum();
    room(rt, length, parts.iter().all(JsString::is_latin1))?;
    let mut builder = StringBuilder::new();
    parts.iter().for_each(|part| builder.push_string(part));
    Ok(builder.finish(&mut rt.heap).into())
}

const HEX: &[u8; 16] = b"0123456789ABCDEF";

/// `escape(string)`: every code unit but letters, digits and `@*_+-./` as `%XX`, or `%uXXXX`
/// past 255.
pub(super) fn escape(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = rt.to_string(&arg(args, 0))?;
    let mut out = Vec::with_capacity(text.len());
    for (index, unit) in text.units().enumerate() {
        match u8::try_from(unit) {
            Ok(byte) if byte.is_ascii_alphanumeric() || b"@*_+-./".contains(&byte) => {
                out.push(byte);
            }
            Ok(byte) => out.extend_from_slice(&[
                b'%',
                HEX[usize::from(byte >> 4)],
                HEX[usize::from(byte & 15)],
            ]),
            Err(_) => {
                out.extend_from_slice(b"%u");
                out.extend(
                    (0..4)
                        .rev()
                        .map(|digit| HEX[usize::from(unit >> (4 * digit)) & 15]),
                );
            }
        }
        grown(rt, index, out.len())?;
    }
    room(rt, out.len(), true)?;
    // Kept where it was built.
    Ok(JsString::from_latin1_vec(&mut rt.heap, out).into())
}

/// Every 64 code units read: a unit of fuel, and a check that the string made so far may be
/// made.
pub(super) fn grown(rt: &mut Runtime, index: usize, length: usize) -> Result<(), Exception> {
    if index % 64 == 63 {
        rt.charge(1)?;
        rt.string_room(length, true)?;
    }
    Ok(())
}

/// The value of the hexadecimal digits `units`, if they all are.
pub(super) fn hex(units: &[u16]) -> Option<u16> {
    units.iter().try_fold(0, |value, unit| {
        let digit = char::from_u32(u32::from(*unit))?.to_digit(16)?;
        Some(value << 4 | digit as u16)
    })
}

/// `unescape(string)`: each `%XX` and `%uXXXX` as the code unit it stands for.
pub(super) fn unescape(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = rt.to_string(&arg(args, 0))?;
    rt.charge(text.len() as u64 / 64)?;
    // The result is no longer than the text.
    rt.string_room(text.len(), false)?;
    let mut out = Vec::with_capacity(text.len());
    let unit = |index: usize| text.unit(index);
    let digits = |from: usize, count: usize| -> Option<u16> {
        let units: Option<Vec<u16>> = (from..from + count).map(unit).collect();
        hex(&units?)
    };
    let mut index = 0;
    while let Some(here) = unit(index) {
        let escaped = match (here, unit(index + 1)) {
            (0x25, Some(0x75)) => digits(index + 2, 4).map(|unit| (unit, 6)),
            _ => None,
        };
        let escaped = match (here, escaped) {
            (0x25, None) => digits(index + 1, 2).map(|unit| (unit, 3)),
            (_, escaped) => escaped,
        };
        let (unit, width) = escaped.unwrap_or((here, 1));
        out.push(unit);
        index += width;
    }
    room(rt, out.len(), false)?;
    Ok(JsString::from_utf16(&mut rt.heap, &out).into())
}

//! `encodeURI`, `encodeURIComponent`, `decodeURI` and `decodeURIComponent`: UTF-8 through
//! the code units, and a `URIError` for a lone surrogate or an escape that is not UTF-8.

use super::annex_b::{escape, grown, hex, unescape};
use super::arg;
use super::string::{code_point, room};
use crate::heap::Value;
use crate::object::{Call, Completion, Object};
use crate::runtime::Runtime;
use crate::string::JsString;

/// What ECMA-262 calls uriReserved, and `#`.
const RESERVED: &[u8] = b";/?:@&=+$,#";
/// uriMark: with letters and digits, uriUnreserved.
const MARKS: &[u8] = b"-_.!~*'()";

/// Gives the global object the URI functions and Annex B's `escape` and `unescape`, in
/// official QuickJS's order.
pub(super) fn install(rt: &mut Runtime, global: &Object) {
    rt.methods(
        global,
        &[
            ("decodeURI", 1, decode_uri),
            ("decodeURIComponent", 1, decode_uri_component),
            ("encodeURI", 1, encode_uri),
            ("encodeURIComponent", 1, encode_uri_component),
            ("escape", 1, escape),
            ("unescape", 1, unescape),
        ],
    );
}

fn encode_uri(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    encode(call.rt, &arg(args, 0), RESERVED)
}

fn encode_uri_component(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    encode(call.rt, &arg(args, 0), b"")
}

/// ECMA-262's Encode: every code point but letters, digits, the marks and `kept` as the
/// `%XX` of its UTF-8 bytes.
fn encode(rt: &mut Runtime, value: &Value, kept: &[u8]) -> Completion {
    let text = rt.to_string(value)?;
    let mut out = Vec::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let (code, width) = code_point(&text, index);
        let byte = u8::try_from(code).ok().filter(u8::is_ascii);
        match byte {
            Some(byte)
                if byte.is_ascii_alphanumeric()
                    || MARKS.contains(&byte)
                    || kept.contains(&byte) =>
            {
                out.push(byte);
            }
            _ => {
                let Some(character) = char::from_u32(code) else {
                    return Err(rt.uri_error("a lone surrogate cannot be encoded as UTF-8"));
                };
                for byte in character.encode_utf8(&mut [0; 4]).bytes() {
                    let hex = |half: u8| b"0123456789ABCDEF"[usize::from(half)];
                    out.extend_from_slice(&[b'%', hex(byte >> 4), hex(byte & 15)]);
                }
            }
        }
        grown(rt, index, out.len())?;
        index += width;
    }
    room(rt, out.len(), true)?;
    // Kept where it was built.
    Ok(JsString::from_latin1_vec(&mut rt.heap, out).into())
}

fn decode_uri(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    decode(call.rt, &arg(args, 0), RESERVED)
}

fn decode_uri_component(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    decode(call.rt, &arg(args, 0), b"")
}

/// ECMA-262's Decode: each `%XX` sequence of UTF-8 bytes as its code point, but an escape of
/// a character in `kept`, which stays as it is.
fn decode(rt: &mut Runtime, value: &Value, kept: &[u8]) -> Completion {
    let text = rt.to_string(value)?;
    // The result is no longer than the text.
    rt.string_room(text.len(), false)?;
    let mut out: Vec<u16> = Vec::with_capacity(text.len());
    let byte_at = |index: usize| -> Option<u8> {
        if text.unit(index)? != u16::from(b'%') {
            return None;
        }
        hex(&[text.unit(index + 1)?, text.unit(index + 2)?]).map(|byte| byte as u8)
    };
    let mut index = 0;
    while index < text.len() {
        let unit = text.unit(index).expect("an index inside");
        grown(rt, index, out.len())?;
        if unit != u16::from(b'%') {
            out.push(unit);
            index += 1;
            continue;
        }
        let Some(first) = byte_at(index) else {
            return Err(rt.uri_error("'%' is not followed by two hexadecimal digits"));
        };
        if first < 0x80 {
            match kept.contains(&first) {
                true => out.extend((index..index + 3).filter_map(|index| text.unit(index))),
                false => out.push(u16::from(first)),
            }
            index += 3;
            continue;
        }
        let count = first.leading_ones() as usize;
        let bytes: Option<Vec<u8>> = match count {
            2..=4 => (0..count).map(|next| byte_at(index + 3 * next)).collect(),
            _ => None,
        };
        let decoded = bytes.and_then(|bytes| std::str::from_utf8(&bytes).ok()?.chars().next());
        let Some(character) = decoded else {
            return Err(rt.uri_error("an escape is not a UTF-8 sequence"));
        };
        out.extend_from_slice(character.encode_utf16(&mut [0; 2]));
        index += 3 * count;
    }
    room(rt, out.len(), false)?;
    Ok(JsString::from_utf16(&mut rt.heap, &out).into())
}

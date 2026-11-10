//! Values and their scalar forms: units, words, ids, floats, base64.

use std::fmt::Debug;

use crate::Error;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    /// A number with a fraction or exponent, or `inf`/`nan`, with the text it was written as.
    Float {
        text: String,
        value: f64,
    },
    /// A number with a unit: `5kg`, `90deg`, `12m/s`.
    Number {
        value: f64,
        unit: String,
    },
    /// `none`: the empty reference.
    None,
    /// A word or a name path (`static`, `luna.physics`, `root/scene/hull`), or an asset id.
    Word(String),
    Str(String),
    /// A `"""` block; ends with a newline.
    Text(String),
    /// `#rrggbb` or `#rrggbbaa`: the bytes as written, and whether alpha was written.
    Color([u8; 4], bool),
    Tuple(Vec<Value>),
    List(Vec<Value>),
    Map(Vec<(String, Value)>),
    /// `&name/path`: an entity of this file.
    Local(String),
    /// `@path#id:part`: an asset by id with a path hint, optionally a part of it.
    Asset {
        path: String,
        id: Option<String>,
        part: Option<String>,
    },
    /// `base64"…"`
    Bytes(Vec<u8>),
}

/// Units a number may carry: name, dimension, and size in the dimension's base unit.
const UNITS: [(&str, &str, f64); 17] = [
    ("mm", "length", 0.001),
    ("cm", "length", 0.01),
    ("m", "length", 1.0),
    ("km", "length", 1000.0),
    ("g", "mass", 0.001),
    ("kg", "mass", 1.0),
    ("ms", "time", 0.001),
    ("s", "time", 1.0),
    ("min", "time", 60.0),
    ("rad", "angle", 1.0),
    ("deg", "angle", std::f64::consts::PI / 180.0),
    ("turn", "angle", std::f64::consts::TAU),
    ("px", "screen", 1.0),
    ("m/s", "velocity", 1.0),
    ("rad/s", "angular velocity", 1.0),
    ("deg/s", "angular velocity", std::f64::consts::PI / 180.0),
    ("%", "ratio", 0.01),
];

fn unit(name: &str) -> Option<(&'static str, f64)> {
    UNITS
        .iter()
        .find(|u| u.0 == name)
        .map(|&(_, dim, size)| (dim, size))
}

pub(crate) fn is_unit(name: &str) -> bool {
    unit(name).is_some()
}

impl Value {
    /// An `f32` in the shortest text that reads back to it.
    pub fn float(x: f32) -> Value {
        Value::Float {
            text: float_text(x),
            value: x as f64,
        }
    }

    /// An `f32` with a unit suffix.
    pub fn number(x: f32, unit: &str) -> Value {
        Value::Number {
            value: float_text(x).parse().unwrap_or(x as f64),
            unit: unit.to_string(),
        }
    }

    /// The number in `unit`, converting a number written with another unit of the same
    /// dimension; a number without a unit is taken as already in `unit`.
    pub fn number_in(&self, unit_name: &str) -> Result<f64, String> {
        let Some((dim, size)) = unit(unit_name) else {
            return Err(format!("`{unit_name}` is not a unit"));
        };
        match self {
            Value::Int(i) => Ok(*i as f64),
            Value::Float { value, .. } => Ok(*value),
            Value::Number { value, unit: u } => match unit(u) {
                Some((d, s)) if d == dim => Ok(value * s / size),
                Some((d, _)) => Err(format!(
                    "`{}` is a {d}, and this field takes a {dim} in `{unit_name}`",
                    self.to_text()
                )),
                None => Err(format!("`{u}` is not a unit")),
            },
            _ => Err(format!("`{}` is not a number", self.to_text())),
        }
    }

    /// One value from its text, as codecs exchange them.
    pub fn parse_one(text: &str) -> Result<Value, Error> {
        crate::parse::parse_value(text)
    }

    /// The value's text on one line.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        crate::write::inline(self, &mut out);
        out
    }
}

/// The shortest digits that read back to the same float, as plain digits between 1e-5 and
/// 1e16 and with an exponent outside; whole numbers without `.0`, except `-0.0`.
pub(crate) fn float_text<T: Debug>(x: T) -> String {
    let s = format!("{x:?}");
    match s.as_str() {
        "NaN" => "nan".into(),
        // `-0` would read back as the integer 0.
        "-0.0" => s,
        _ => s
            .strip_suffix(".0")
            .map_or_else(|| s.clone(), str::to_string),
    }
}

pub(crate) fn word_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.')
}

/// A word: a letter or `_`, then letters, digits, `_`, `-`, `.` and `::`.
pub(crate) fn is_word(s: &str) -> bool {
    let b = s.as_bytes();
    if !b
        .first()
        .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
    {
        return false;
    }
    let mut i = 1;
    while i < b.len() {
        if b[i] == b':' {
            if b.get(i + 1) != Some(&b':') || i + 2 >= b.len() {
                return false;
            }
            i += 2;
        } else if word_byte(b[i]) {
            i += 1;
        } else {
            return false;
        }
    }
    true
}

/// Words joined by `/`.
pub(crate) fn is_path(s: &str) -> bool {
    s.split('/').all(is_word)
}

/// An asset path written without quotes: segments of letters, digits, `_`, `-` and `.`.
pub(crate) fn is_bare_asset_path(s: &str) -> bool {
    s.split('/')
        .all(|seg| !seg.is_empty() && seg.bytes().all(word_byte))
}

/// Crockford's base 32 in lower case: an asset id is 10 of these.
pub(crate) fn is_id(s: &str) -> bool {
    s.len() == 10
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (c.is_ascii_lowercase() && !b"ilou".contains(&c)))
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (k, &b)| n | (b as u32) << (16 - 8 * k));
        for k in 0..4 {
            out.push(if k <= chunk.len() {
                B64[(n >> (18 - 6 * k)) as usize & 63] as char
            } else {
                '='
            });
        }
    }
    out
}

pub(crate) fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let b = text.as_bytes();
    if !b.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(b.len() / 4 * 3);
    for (q, chunk) in b.chunks(4).enumerate() {
        let last = q == b.len() / 4 - 1;
        let pad = chunk.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return None;
        }
        let mut n = 0u32;
        for (k, &c) in chunk[..4 - pad].iter().enumerate() {
            let v = B64.iter().position(|&x| x == c)? as u32;
            n |= v << (18 - 6 * k);
        }
        out.extend_from_slice(&n.to_be_bytes()[1..4 - pad]);
    }
    Some(out)
}

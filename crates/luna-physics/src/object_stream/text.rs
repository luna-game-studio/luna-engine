//! The text format: whitespace separated words, `%08X` identifiers, floats with 9 and doubles
//! with 17 significant digits (C's `%g`), strings in double quotes with `\` escapes. Writing
//! lays objects out on CRLF lines indented by two spaces per level, as Jolt does.

use super::read::{Input, eof, finite};
use super::write::Output;
use super::{DataType, ObjectStreamError, Result, Value};

pub(super) struct TextIn<'a> {
    data: &'a [u8],
    pos: usize,
}

/// C's `isspace`.
fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn invalid(what: &str, word: &str) -> ObjectStreamError {
    ObjectStreamError::new(format!("Invalid {what}: {word}"))
}

impl<'a> TextIn<'a> {
    pub(super) fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn skip_space(&mut self) {
        while self.pos < self.data.len() && is_space(self.data[self.pos]) {
            self.pos += 1;
        }
    }

    fn word(&mut self) -> Option<&'a str> {
        self.skip_space();
        let start = self.pos;
        while self.pos < self.data.len() && !is_space(self.data[self.pos]) {
            self.pos += 1;
        }
        (self.pos > start).then(|| std::str::from_utf8(&self.data[start..self.pos]).unwrap_or(""))
    }

    fn parse<T: std::str::FromStr>(&mut self, what: &str) -> Result<T> {
        let w = self.word().map_or_else(eof, Ok)?;
        w.parse().map_err(|_| invalid(what, w))
    }

    fn float(&mut self) -> Result<f32> {
        finite(self.parse("float")?, f32::is_finite)
    }

    fn double(&mut self) -> Result<f64> {
        finite(self.parse("double")?, f64::is_finite)
    }

    fn floats<const N: usize>(&mut self) -> Result<[f32; N]> {
        let mut v = [0.0; N];
        for c in &mut v {
            *c = self.float()?;
        }
        Ok(v)
    }

    fn doubles<const N: usize>(&mut self) -> Result<[f64; N]> {
        let mut v = [0.0; N];
        for c in &mut v {
            *c = self.double()?;
        }
        Ok(v)
    }

    /// A quoted string; `\n`, `\t`, `\\` and `\"` are escapes, any other escaped character
    /// is dropped, and raw tabs and newlines are ignored.
    fn string(&mut self) -> Result<String> {
        self.skip_space();
        if self.data.get(self.pos) != Some(&b'"') {
            return Err(ObjectStreamError::new("Expected a string"));
        }
        self.pos += 1;
        let mut out = Vec::new();
        let mut escaped = false;
        while let Some(&c) = self.data.get(self.pos) {
            self.pos += 1;
            match (c, escaped) {
                (b'\n' | b'\t', _) => continue,
                (b'\\', false) => {
                    escaped = true;
                    continue;
                }
                (b'"', false) => return Ok(String::from_utf8_lossy(&out).into_owned()),
                (b'n', true) => out.push(b'\n'),
                (b't', true) => out.push(b'\t'),
                (b'\\' | b'"', true) => out.push(c),
                (_, true) => {}
                (_, false) => out.push(c),
            }
            escaped = false;
        }
        eof()
    }
}

impl Input for TextIn<'_> {
    fn data_type(&mut self) -> Option<DataType> {
        self.word().and_then(DataType::from_text)
    }

    fn name(&mut self) -> Result<String> {
        self.word().map(String::from).map_or_else(eof, Ok)
    }

    fn identifier(&mut self) -> Result<u32> {
        let w = self.word().map_or_else(eof, Ok)?;
        u32::from_str_radix(w, 16).map_err(|_| invalid("identifier", w))
    }

    fn count(&mut self) -> Result<u32> {
        self.parse("count")
    }

    fn primitive(&mut self, t: DataType) -> Result<Value> {
        Ok(match t {
            // Small integers are read as 32 bit and truncated.
            DataType::U8 => Value::U8(self.parse::<u32>("uint8")? as u8),
            DataType::U16 => Value::U16(self.parse::<u32>("uint16")? as u16),
            DataType::Int => Value::Int(self.parse("int")?),
            DataType::U32 => Value::U32(self.parse("uint32")?),
            DataType::U64 => Value::U64(self.parse("uint64")?),
            DataType::Float => Value::Float(self.float()?),
            DataType::Double => Value::Double(self.double()?),
            DataType::Bool => {
                let w = self.word().map_or_else(eof, Ok)?.to_ascii_lowercase();
                match w.as_str() {
                    "true" => Value::Bool(true),
                    "false" => Value::Bool(false),
                    _ => return Err(invalid("bool", &w)),
                }
            }
            DataType::String => Value::String(self.string()?),
            DataType::Float3 => Value::Float3(self.floats()?),
            DataType::Float4 => Value::Float4(self.floats()?),
            DataType::Double3 => Value::Double3(self.doubles()?),
            DataType::Vec3 => Value::Vec3(self.floats()?),
            DataType::DVec3 => Value::DVec3(self.doubles()?),
            DataType::Vec4 => Value::Vec4(self.floats()?),
            DataType::UVec4 => {
                let mut v = [0; 4];
                for c in &mut v {
                    *c = self.parse("uint32")?;
                }
                Value::UVec4(v)
            }
            DataType::Quat => Value::Quat(self.floats()?),
            DataType::Mat44 => Value::Mat44(self.floats()?),
            DataType::DMat44 => Value::DMat44(self.floats()?, self.doubles()?),
            DataType::Declare
            | DataType::Object
            | DataType::Instance
            | DataType::Pointer
            | DataType::Array => return Err(ObjectStreamError::new("Not a primitive type")),
        })
    }

    fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }
}

/// C's `%.{precision}g`.
pub(super) fn format_g(x: f64, precision: usize) -> String {
    if x.is_nan() {
        return if x.is_sign_negative() { "-nan" } else { "nan" }.into();
    }
    if x.is_infinite() {
        return if x < 0.0 { "-inf" } else { "inf" }.into();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0" } else { "0" }.into();
    }
    let strip = |s: String| -> String {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').into()
        } else {
            s
        }
    };
    let e = format!("{:.*e}", precision - 1, x);
    let (mantissa, exponent) = e.split_once('e').expect("exponent format");
    let exponent: i32 = exponent.parse().expect("exponent");
    if exponent < -4 || exponent >= precision as i32 {
        let sign = if exponent < 0 { '-' } else { '+' };
        format!(
            "{}e{sign}{:02}",
            strip(mantissa.into()),
            exponent.unsigned_abs()
        )
    } else {
        let decimals = (precision as i32 - 1 - exponent) as usize;
        strip(format!("{x:.decimals$}"))
    }
}

pub(super) struct TextOut {
    out: Vec<u8>,
    indent: usize,
}

impl TextOut {
    pub(super) fn new() -> Self {
        Self {
            out: b"TOS 1.00".to_vec(),
            indent: 0,
        }
    }

    fn word(&mut self, w: &str) {
        self.out.extend_from_slice(w.as_bytes());
    }

    fn list(&mut self, words: impl IntoIterator<Item = String>) {
        for (i, w) in words.into_iter().enumerate() {
            if i > 0 {
                self.out.push(b' ');
            }
            self.word(&w);
        }
    }
}

fn float(f: f32) -> String {
    format_g(f64::from(f), 9)
}

fn double(d: f64) -> String {
    format_g(d, 17)
}

impl Output for TextOut {
    fn data_type(&mut self, t: DataType) {
        let w = t.text();
        if matches!(
            t,
            DataType::Declare
                | DataType::Object
                | DataType::Instance
                | DataType::Pointer
                | DataType::Array
        ) {
            self.word(&format!("{w} "));
        } else {
            self.word(w);
        }
    }

    fn name(&mut self, name: &str) {
        self.word(&format!("{name} "));
    }

    fn identifier(&mut self, id: u32) {
        self.word(&format!("{id:08X}"));
    }

    fn count(&mut self, n: u32) {
        self.word(&n.to_string());
    }

    fn primitive(&mut self, v: &Value) {
        match v {
            Value::U8(x) => self.word(&x.to_string()),
            Value::U16(x) => self.word(&x.to_string()),
            Value::Int(x) => self.word(&x.to_string()),
            Value::U32(x) => self.word(&x.to_string()),
            Value::U64(x) => self.word(&x.to_string()),
            Value::Float(x) => self.word(&float(*x)),
            Value::Double(x) => self.word(&double(*x)),
            Value::Bool(x) => self.word(if *x { "true" } else { "false" }),
            Value::String(s) => {
                let mut quoted = String::from("\"");
                for c in s.chars() {
                    match c {
                        '\\' => quoted.push_str("\\\\"),
                        '\n' => quoted.push_str("\\n"),
                        '\t' => quoted.push_str("\\t"),
                        '"' => quoted.push_str("\\\""),
                        c => quoted.push(c),
                    }
                }
                quoted.push('"');
                self.word(&quoted);
            }
            Value::Float3(v) | Value::Vec3(v) => self.list(v.map(float)),
            Value::Float4(v) | Value::Vec4(v) | Value::Quat(v) => self.list(v.map(float)),
            Value::Double3(v) | Value::DVec3(v) => self.list(v.map(double)),
            Value::UVec4(v) => self.list(v.map(|x| x.to_string())),
            Value::Mat44(v) => self.list(v.map(float)),
            Value::DMat44(r, t) => self.list(r.map(float).into_iter().chain(t.map(double))),
            Value::Array(_) | Value::Instance(_) | Value::Ref(_) => {
                unreachable!("not a primitive")
            }
        }
    }

    fn next_item(&mut self) {
        self.word("\r\n");
        for _ in 0..self.indent {
            self.word("  ");
        }
    }

    fn indent_up(&mut self) {
        self.indent += 1;
    }

    fn indent_down(&mut self) {
        self.indent -= 1;
    }

    fn finish(self: Box<Self>) -> Vec<u8> {
        self.out
    }
}

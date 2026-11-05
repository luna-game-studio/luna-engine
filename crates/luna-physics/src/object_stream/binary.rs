//! The binary format: little endian, 4 byte type codes, counts and identifiers. A string is its
//! 32 bit length and bytes the first time it appears, and later the id it got then (ids count
//! up from `0x80000000`); the empty string is length 0.

use std::collections::HashMap;

use super::read::{Input, eof, finite};
use super::write::Output;
use super::{DataType, ObjectStreamError, Result, Value};

const FIRST_STRING_ID: u32 = 0x8000_0000;

pub(super) struct BinaryIn<'a> {
    data: &'a [u8],
    pos: usize,
    strings: HashMap<u32, String>,
}

impl<'a> BinaryIn<'a> {
    pub(super) fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            strings: HashMap::new(),
        }
    }

    fn bytes<const N: usize>(&mut self) -> Result<[u8; N]> {
        let b = self.data.get(self.pos..self.pos + N).map_or_else(eof, Ok)?;
        self.pos += N;
        Ok(b.try_into().expect("length"))
    }

    fn u32(&mut self) -> Result<u32> {
        self.bytes().map(u32::from_le_bytes)
    }

    fn f32(&mut self) -> Result<f32> {
        finite(self.bytes().map(f32::from_le_bytes)?, f32::is_finite)
    }

    fn f64(&mut self) -> Result<f64> {
        finite(self.bytes().map(f64::from_le_bytes)?, f64::is_finite)
    }

    fn floats<const N: usize>(&mut self) -> Result<[f32; N]> {
        let mut v = [0.0; N];
        for c in &mut v {
            *c = self.f32()?;
        }
        Ok(v)
    }

    fn doubles<const N: usize>(&mut self) -> Result<[f64; N]> {
        let mut v = [0.0; N];
        for c in &mut v {
            *c = self.f64()?;
        }
        Ok(v)
    }

    fn string(&mut self) -> Result<String> {
        let len = self.u32()?;
        if len == 0 {
            return Ok(String::new());
        }
        if len & FIRST_STRING_ID != 0 {
            return self
                .strings
                .get(&len)
                .cloned()
                .ok_or_else(|| ObjectStreamError::new("Unknown string id"));
        }
        let end = self.pos.checked_add(len as usize).map_or_else(eof, Ok)?;
        let s = self.data.get(self.pos..end).map_or_else(eof, Ok)?;
        self.pos = end;
        let s = String::from_utf8_lossy(s).into_owned();
        let id = FIRST_STRING_ID + self.strings.len() as u32;
        self.strings.insert(id, s.clone());
        Ok(s)
    }
}

impl Input for BinaryIn<'_> {
    fn data_type(&mut self) -> Option<DataType> {
        self.u32().ok().and_then(DataType::from_code)
    }

    fn name(&mut self) -> Result<String> {
        self.string()
    }

    fn identifier(&mut self) -> Result<u32> {
        self.u32()
    }

    fn count(&mut self) -> Result<u32> {
        self.u32()
    }

    fn primitive(&mut self, t: DataType) -> Result<Value> {
        Ok(match t {
            DataType::U8 => Value::U8(self.bytes::<1>()?[0]),
            DataType::U16 => Value::U16(u16::from_le_bytes(self.bytes()?)),
            DataType::Int => Value::Int(i32::from_le_bytes(self.bytes()?)),
            DataType::U32 => Value::U32(self.u32()?),
            DataType::U64 => Value::U64(u64::from_le_bytes(self.bytes()?)),
            DataType::Float => Value::Float(self.f32()?),
            DataType::Double => Value::Double(self.f64()?),
            DataType::Bool => Value::Bool(self.bytes::<1>()?[0] != 0),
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
                    *c = self.u32()?;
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

pub(super) struct BinaryOut {
    out: Vec<u8>,
    strings: HashMap<String, u32>,
}

impl BinaryOut {
    pub(super) fn new() -> Self {
        Self {
            out: b"BOS 1.00".to_vec(),
            strings: HashMap::new(),
        }
    }

    fn u32(&mut self, v: u32) {
        self.out.extend_from_slice(&v.to_le_bytes());
    }

    fn floats(&mut self, v: &[f32]) {
        for f in v {
            self.out.extend_from_slice(&f.to_le_bytes());
        }
    }

    fn doubles(&mut self, v: &[f64]) {
        for d in v {
            self.out.extend_from_slice(&d.to_le_bytes());
        }
    }

    fn string(&mut self, s: &str) {
        if s.is_empty() {
            return self.u32(0);
        }
        if let Some(&id) = self.strings.get(s) {
            return self.u32(id);
        }
        let id = FIRST_STRING_ID + self.strings.len() as u32;
        self.strings.insert(s.into(), id);
        let len = s.len().min(0x7fff_ffff);
        self.u32(len as u32);
        self.out.extend_from_slice(&s.as_bytes()[..len]);
    }
}

impl Output for BinaryOut {
    fn data_type(&mut self, t: DataType) {
        self.u32(t as u32);
    }

    fn name(&mut self, name: &str) {
        self.string(name);
    }

    fn identifier(&mut self, id: u32) {
        self.u32(id);
    }

    fn count(&mut self, n: u32) {
        self.u32(n);
    }

    fn primitive(&mut self, v: &Value) {
        match v {
            Value::U8(x) => self.out.push(*x),
            Value::U16(x) => self.out.extend_from_slice(&x.to_le_bytes()),
            Value::Int(x) => self.out.extend_from_slice(&x.to_le_bytes()),
            Value::U32(x) => self.u32(*x),
            Value::U64(x) => self.out.extend_from_slice(&x.to_le_bytes()),
            Value::Float(x) => self.floats(&[*x]),
            Value::Double(x) => self.doubles(&[*x]),
            Value::Bool(x) => self.out.push(u8::from(*x)),
            Value::String(s) => self.string(s),
            Value::Float3(v) | Value::Vec3(v) => self.floats(v),
            Value::Float4(v) | Value::Vec4(v) | Value::Quat(v) => self.floats(v),
            Value::Double3(v) | Value::DVec3(v) => self.doubles(v),
            Value::UVec4(v) => v.iter().for_each(|x| self.u32(*x)),
            Value::Mat44(v) => self.floats(v),
            Value::DMat44(r, t) => {
                self.floats(r);
                self.doubles(t);
            }
            Value::Array(_) | Value::Instance(_) | Value::Ref(_) => {
                unreachable!("not a primitive")
            }
        }
    }

    fn finish(self: Box<Self>) -> Vec<u8> {
        self.out
    }
}

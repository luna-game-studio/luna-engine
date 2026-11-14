//! The model's hash: FNV-1a 128 over a tagged byte form, so comments, layout, key order and
//! number text change nothing.

use crate::{Item, Value};

impl Item {
    /// The hash of the value, wherever and however it was written: a type byte, then a
    /// boolean's byte, an integer's `i64`, a float's `f64` bits, a string's length and UTF-8, an
    /// array's length and items, or a table's length and its pairs sorted by key bytes.
    pub fn hash(&self) -> u128 {
        let mut h = Fnv(0x6c62272e07bb014262b821756295c58d);
        h.value(&self.value);
        h.0
    }
}

struct Fnv(u128);

impl Fnv {
    fn bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ b as u128).wrapping_mul(0x0000000001000000000000000000013b);
        }
    }

    fn str(&mut self, s: &str) {
        self.bytes(&(s.len() as u64).to_le_bytes());
        self.bytes(s.as_bytes());
    }

    fn value(&mut self, v: &Value) {
        match v {
            Value::Bool(b) => self.bytes(&[0, *b as u8]),
            Value::Int(i) => {
                self.bytes(&[1]);
                self.bytes(&i.to_le_bytes());
            }
            Value::Float(f) => {
                self.bytes(&[2]);
                self.bytes(&f.value.to_bits().to_le_bytes());
            }
            Value::String(s) => {
                self.bytes(&[3]);
                self.str(s);
            }
            Value::Array(a) => {
                self.bytes(&[4]);
                self.bytes(&(a.len() as u64).to_le_bytes());
                a.iter().for_each(|i| self.value(&i.value));
            }
            Value::Table(t) => {
                self.bytes(&[5]);
                self.bytes(&(t.len() as u64).to_le_bytes());
                let mut entries: Vec<_> = t.iter().collect();
                entries.sort_by(|a, b| a.0.name.cmp(&b.0.name));
                for (k, v) in entries {
                    self.str(&k.name);
                    self.value(&v.value);
                }
            }
        }
    }
}

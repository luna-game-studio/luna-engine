//! The model's hashes: FNV-1a 128 and 64 over a tagged byte form, so comments, layout, key
//! order and number text change nothing.

use crate::{Item, Value};

impl Item {
    /// The hash of the value, wherever and however it was written: a type byte, then a
    /// boolean's byte, an integer's `i64`, a float's `f64` bits, a string's length and UTF-8, an
    /// array's length and items, or a table's length and its pairs sorted by key bytes.
    pub fn hash(&self) -> u128 {
        let mut h = 0x6c62272e07bb014262b821756295c58du128;
        tagged(&self.value, &mut |bytes| {
            for &b in bytes {
                h = (h ^ b as u128).wrapping_mul(0x0000000001000000000000000000013b);
            }
        });
        h
    }

    /// FNV-1a 64 over the same tagged form as [`Item::hash`]. As 16 lower-case hex digits it is
    /// a translation's `source`: the hash of the English it was made from.
    pub fn hash64(&self) -> u64 {
        let mut h = 0xcbf29ce484222325u64;
        tagged(&self.value, &mut |bytes| {
            for &b in bytes {
                h = (h ^ b as u64).wrapping_mul(0x100000001b3);
            }
        });
        h
    }
}

fn str(s: &str, out: &mut impl FnMut(&[u8])) {
    out(&(s.len() as u64).to_le_bytes());
    out(s.as_bytes());
}

/// Feeds `out` the tagged byte form of `v`.
fn tagged(v: &Value, out: &mut impl FnMut(&[u8])) {
    match v {
        Value::Bool(b) => out(&[0, *b as u8]),
        Value::Int(i) => {
            out(&[1]);
            out(&i.to_le_bytes());
        }
        Value::Float(f) => {
            out(&[2]);
            out(&f.value.to_bits().to_le_bytes());
        }
        Value::String(s) => {
            out(&[3]);
            str(s, out);
        }
        Value::Array(a) => {
            out(&[4]);
            out(&(a.len() as u64).to_le_bytes());
            a.iter().for_each(|i| tagged(&i.value, out));
        }
        Value::Table(t) => {
            out(&[5]);
            out(&(t.len() as u64).to_le_bytes());
            let mut entries: Vec<_> = t.iter().collect();
            entries.sort_by(|a, b| a.0.name.cmp(&b.0.name));
            for (k, v) in entries {
                str(&k.name, out);
                tagged(&v.value, out);
            }
        }
    }
}

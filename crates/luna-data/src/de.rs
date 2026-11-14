//! Schema types from the model through serde, with each error at its position: a key's or
//! value's line and column, or the JSON Pointer of a value JSON sent.

use std::fmt;

use serde::de::value::BorrowedStrDeserializer;
use serde::de::{self, DeserializeSeed, IntoDeserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, forward_to_deserialize_any};

use crate::{Diagnostic, Item, Key, Pos, Value, Where};

/// Reads a schema type from the model. serde stops at the first error, so there is one.
pub fn from_item<'de, T: Deserialize<'de>>(item: &'de Item) -> Result<T, Vec<Diagnostic>> {
    T::deserialize(Deser(item)).map_err(|e| {
        vec![Diagnostic {
            at: match e.at {
                Some(p) => Where::Pos(p),
                None => Where::Pointer(e.path.iter().rev().map(|k| format!("/{k}")).collect()),
            },
            message: e.message,
        }]
    })
}

#[derive(Debug)]
struct Error {
    at: Option<Pos>,
    /// The keys and indices from the value to the root, for a value without a position.
    path: Vec<String>,
    message: String,
}

impl Error {
    /// Gives an error without a position the one of `at`.
    fn at(mut self, at: Pos) -> Error {
        if self.at.is_none() && at != Pos::NONE {
            self.at = Some(at);
        }
        self
    }

    fn within(mut self, key: impl fmt::Display) -> Error {
        if self.at.is_none() {
            self.path
                .push(key.to_string().replace('~', "~0").replace('/', "~1"));
        }
        self
    }
}

impl de::Error for Error {
    fn custom<T: fmt::Display>(msg: T) -> Error {
        Error {
            at: None,
            path: Vec::new(),
            message: msg.to_string(),
        }
    }

    fn unknown_field(field: &str, expected: &'static [&'static str]) -> Error {
        let list = |keys: &[&str]| {
            keys.iter()
                .map(|k| format!("`{k}`"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut near: Vec<_> = expected
            .iter()
            .map(|k| (distance(field, k), *k))
            .filter(|(d, _)| *d <= 2)
            .collect();
        near.sort_by_key(|(d, _)| *d);
        let near: Vec<_> = near.into_iter().take(3).map(|(_, k)| k).collect();
        de::Error::custom(if near.is_empty() {
            format!("unknown key `{field}`; known keys: {}", list(expected))
        } else {
            format!("unknown key `{field}`; nearest known: {}", list(&near))
        })
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

/// Edits from `a` to `b`, in characters.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let next = (diagonal + (ca != *cb) as usize)
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            diagonal = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

struct Deser<'de>(&'de Item);

impl<'de> de::Deserializer<'de> for Deser<'de> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Error> {
        match &self.0.value {
            Value::Bool(b) => v.visit_bool(*b),
            Value::Int(i) => v.visit_i64(*i),
            Value::Float(f) => v.visit_f64(f.value),
            Value::String(s) => v.visit_borrowed_str(s),
            Value::Array(a) => v.visit_seq(Seq(a.iter().enumerate())),
            Value::Table(t) => v.visit_map(Map {
                entries: t.iter(),
                value: None,
            }),
        }
        .map_err(|e| e.at(self.0.at))
    }

    /// An `f32` field reads the number's text when it has one, so it gets the nearest `f32`
    /// rather than the `f64` rounded again.
    fn deserialize_f32<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Error> {
        match &self.0.value {
            Value::Float(f) => {
                let x = f.text.as_deref().and_then(|t| t.parse().ok());
                v.visit_f32(x.unwrap_or(f.value as f32))
                    .map_err(|e: Error| e.at(self.0.at))
            }
            _ => self.deserialize_any(v),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Error> {
        v.visit_some(self)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        v: V,
    ) -> Result<V::Value, Error> {
        v.visit_newtype_struct(self)
    }

    /// An enum is the name of a unit variant.
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, Error> {
        match &self.0.value {
            Value::String(s) => v
                .visit_enum(s.as_str().into_deserializer())
                .map_err(|e: Error| e.at(self.0.at)),
            _ => self.deserialize_any(v),
        }
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f64 char str string bytes byte_buf unit
        unit_struct seq tuple tuple_struct map struct identifier ignored_any
    }
}

struct Seq<'de>(std::iter::Enumerate<std::slice::Iter<'de, Item>>);

impl<'de> SeqAccess<'de> for Seq<'de> {
    type Error = Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Error> {
        match self.0.next() {
            Some((i, item)) => seed
                .deserialize(Deser(item))
                .map(Some)
                .map_err(|e| e.within(i)),
            None => Ok(None),
        }
    }
}

struct Map<'de, I> {
    entries: I,
    value: Option<(&'de Key, &'de Item)>,
}

impl<'de, I: Iterator<Item = (&'de Key, &'de Item)>> MapAccess<'de> for Map<'de, I> {
    type Error = Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Error> {
        let Some((key, item)) = self.entries.next() else {
            return Ok(None);
        };
        self.value = Some((key, item));
        seed.deserialize(BorrowedStrDeserializer::new(&key.name))
            .map(Some)
            .map_err(|e: Error| e.at(key.at).within(&key.name))
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, Error> {
        let (key, item) = self.value.take().expect("a value follows its key");
        seed.deserialize(Deser(item))
            .map_err(|e| e.within(&key.name))
    }
}

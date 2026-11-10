//! Schema types from documents. A section is a record: its name fills the `name` (or `id`)
//! field, its attributes and lines the other fields, dotted keys nested records. A section kind
//! named like a list field (or its plural) adds an element to it, and the sections after an
//! element whose kinds are no field of the record belong to that element.

use serde::de::value::BorrowedStrDeserializer;
use serde::de::{
    self, DeserializeSeed, Deserializer, IntoDeserializer, MapAccess, SeqAccess, Visitor,
};
use serde::forward_to_deserialize_any;

use crate::{Document, Error, Op, Section, Span, Value};

/// Reads a schema type from a document. Resolve `[when]` sections first (`Document::resolve`).
pub fn from_document<'a, T: de::Deserialize<'a>>(doc: &'a Document) -> Result<T, Error> {
    let Some((head, rest)) = doc.sections.split_first() else {
        return Err(Error::new(Span::default(), "an empty document"));
    };
    T::deserialize(Record::section(head, rest)?)
}

struct Record<'a> {
    span: Span,
    kind: &'a str,
    name: Option<&'a str>,
    attrs: &'a [(String, Value)],
    lines: Vec<(&'a str, &'a Value, Span)>,
    subs: &'a [Section],
}

enum Entry<'a> {
    Str(&'a str),
    Value(&'a Value),
    Group(Record<'a>),
    Sections(Vec<(&'a Section, &'a [Section])>),
}

impl<'a> Record<'a> {
    fn section(s: &'a Section, subs: &'a [Section]) -> Result<Record<'a>, Error> {
        let lines = s
            .lines
            .iter()
            .map(|l| match &l.op {
                Op::Set(v) => Ok((l.key.as_str(), v, l.span)),
                _ => Err(Error::new(
                    l.span,
                    format!("`{}` takes a value: `{0} = …`", l.key),
                )),
            })
            .collect::<Result<_, _>>()?;
        Ok(Record {
            span: s.span,
            kind: &s.kind,
            name: s.name.as_deref(),
            attrs: &s.attrs,
            lines,
            subs,
        })
    }

    /// The record's fields for a type with `fields`, or every field when `fields` is empty.
    fn entries(self, fields: &[&'static str]) -> Result<Vec<(&'a str, Entry<'a>, Span)>, Error> {
        let any = fields.is_empty();
        let mut out: Vec<(&'a str, Entry<'a>, Span)> = Vec::new();
        if let Some(n) = self.name {
            let key = if any || fields.contains(&"name") {
                "name"
            } else if fields.contains(&"id") {
                "id"
            } else {
                return Err(Error::new(
                    self.span,
                    format!("a `[{}]` section takes no name", self.kind),
                ));
            };
            out.push((key, Entry::Str(n), self.span));
        }
        for (k, v) in self.attrs {
            out.push((k.as_str(), Entry::Value(v), self.span));
        }
        for (key, v, span) in self.lines {
            let Some((head, rest)) = key.split_once('.') else {
                out.push((key, Entry::Value(v), span));
                continue;
            };
            match out.iter_mut().find(|e| e.0 == head) {
                Some((_, Entry::Group(g), _)) => g.lines.push((rest, v, span)),
                _ => out.push((
                    head,
                    Entry::Group(Record {
                        span,
                        kind: head,
                        name: None,
                        attrs: &[],
                        lines: vec![(rest, v, span)],
                        subs: &[],
                    }),
                    span,
                )),
            }
        }
        let element = |kind: &'a str| -> Option<&'a str> {
            if any {
                return Some(kind);
            }
            fields.iter().copied().find(|f| {
                *f == kind || (f.len() == kind.len() + 1 && f.starts_with(kind) && f.ends_with('s'))
            })
        };
        let mut i = 0;
        while i < self.subs.len() {
            let s = &self.subs[i];
            let Some(key) = element(&s.kind) else {
                return Err(Error::new(
                    s.span,
                    format!("`[{}]` is not a section of `[{}]`", s.kind, self.kind),
                ));
            };
            let mut end = i + 1;
            while end < self.subs.len() && element(&self.subs[end].kind).is_none() {
                end += 1;
            }
            let item = (s, &self.subs[i + 1..end]);
            match out.iter_mut().find(|e| e.0 == key) {
                Some((_, Entry::Sections(items), _)) => items.push(item),
                _ => out.push((key, Entry::Sections(vec![item]), s.span)),
            }
            i = end;
        }
        Ok(out)
    }
}

impl<'de> Deserializer<'de> for Record<'de> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Error> {
        self.deserialize_struct("", &[], v)
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        fields: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, Error> {
        let span = self.span;
        let entries = self.entries(fields)?;
        v.visit_map(Entries {
            it: entries.into_iter(),
            next: None,
        })
        .map_err(|e| e.at(span))
    }

    fn deserialize_option<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Error> {
        v.visit_some(self)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        v: V,
    ) -> Result<V::Value, Error> {
        v.visit_newtype_struct(self)
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf unit
        unit_struct seq tuple tuple_struct map enum identifier ignored_any
    }
}

struct Entries<'a> {
    it: std::vec::IntoIter<(&'a str, Entry<'a>, Span)>,
    next: Option<(Entry<'a>, Span)>,
}

impl<'de> MapAccess<'de> for Entries<'de> {
    type Error = Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Error> {
        let Some((key, entry, span)) = self.it.next() else {
            return Ok(None);
        };
        self.next = Some((entry, span));
        seed.deserialize(BorrowedStrDeserializer::<Error>::new(key))
            .map(Some)
            .map_err(|e| e.at(span))
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, Error> {
        let (entry, span) = self.next.take().expect("a value follows its key");
        match entry {
            Entry::Str(s) => seed.deserialize(BorrowedStrDeserializer::<Error>::new(s)),
            Entry::Value(v) => seed.deserialize(ValueDe { v, span }),
            Entry::Group(r) => seed.deserialize(r),
            Entry::Sections(items) => seed.deserialize(Sections(items)),
        }
        .map_err(|e| e.at(span))
    }
}

/// The sections that make up a list field.
struct Sections<'a>(Vec<(&'a Section, &'a [Section])>);

impl<'de> Deserializer<'de> for Sections<'de> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Error> {
        v.visit_seq(Elements(self.0.into_iter()))
    }

    fn deserialize_option<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Error> {
        v.visit_some(self)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        v: V,
    ) -> Result<V::Value, Error> {
        v.visit_newtype_struct(self)
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf unit
        unit_struct seq tuple tuple_struct map struct enum identifier ignored_any
    }
}

struct Elements<'a>(std::vec::IntoIter<(&'a Section, &'a [Section])>);

impl<'de> SeqAccess<'de> for Elements<'de> {
    type Error = Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Error> {
        match self.0.next() {
            Some((s, subs)) => seed.deserialize(Record::section(s, subs)?).map(Some),
            None => Ok(None),
        }
    }
}

struct ValueDe<'a> {
    v: &'a Value,
    span: Span,
}

impl<'de> Deserializer<'de> for ValueDe<'de> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, vis: V) -> Result<V::Value, Error> {
        let span = self.span;
        match self.v {
            Value::Bool(b) => vis.visit_bool(*b),
            Value::Int(i) => vis.visit_i64(*i),
            Value::Float { value, .. } => vis.visit_f64(*value),
            Value::None => vis.visit_unit(),
            Value::Word(s) | Value::Str(s) | Value::Text(s) => vis.visit_borrowed_str(s),
            Value::Bytes(b) => vis.visit_borrowed_bytes(b),
            Value::Tuple(xs) | Value::List(xs) => vis.visit_seq(Items {
                it: xs.iter(),
                span,
            }),
            Value::Map(kv) => vis.visit_map(Entries {
                it: kv
                    .iter()
                    .map(|(k, v)| (k.as_str(), Entry::Value(v), span))
                    .collect::<Vec<_>>()
                    .into_iter(),
                next: None,
            }),
            v => vis.visit_string(v.to_text()),
        }
    }

    /// From the text, so the `f32` is the one written rather than one rounded twice.
    fn deserialize_f32<V: Visitor<'de>>(self, vis: V) -> Result<V::Value, Error> {
        match self.v {
            Value::Float { text, .. } => match text.replace('_', "").parse() {
                Ok(x) => vis.visit_f32(x),
                Err(_) => self.deserialize_any(vis),
            },
            _ => self.deserialize_any(vis),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, vis: V) -> Result<V::Value, Error> {
        match self.v {
            Value::None => vis.visit_none(),
            _ => vis.visit_some(self),
        }
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        vis: V,
    ) -> Result<V::Value, Error> {
        match self.v {
            Value::Word(s) | Value::Str(s) => vis.visit_enum(s.as_str().into_deserializer()),
            _ => self.deserialize_any(vis),
        }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        vis: V,
    ) -> Result<V::Value, Error> {
        vis.visit_newtype_struct(self)
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f64 char str string bytes byte_buf unit
        unit_struct seq tuple tuple_struct map struct identifier ignored_any
    }
}

struct Items<'a> {
    it: std::slice::Iter<'a, Value>,
    span: Span,
}

impl<'de> SeqAccess<'de> for Items<'de> {
    type Error = Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Error> {
        self.it
            .next()
            .map(|v| seed.deserialize(ValueDe { v, span: self.span }))
            .transpose()
    }
}

//! Documents from schema types. A record's fields become lines in field order (nested records
//! as dotted keys, `None` left out), a `name` or `id` field that is a name path becomes the
//! section's name, and a list of records whose serde name is a lower-case word (a type with
//! `#[serde(rename = "requires")]`) becomes sections of that kind after the record's own.
//! Fields serialized with [`attr`] go in the section's header, and strings under [`word`] are
//! written as words when they are words.

use serde::ser::{self, Impossible};
use serde::{Serialize, Serializer};

use crate::value::{float_text, is_path, is_word};
use crate::{Document, Error, Line, Section, Span, Value};

/// Serde names of the marks; other formats serialize the marked value as it is.
const ATTR: &str = "$luna_format::attr";
const WORD: &str = "$luna_format::word";

/// `#[serde(serialize_with = "luna_format::attr")]`: the field is an attribute of its section's
/// header (`[requires luna.physics version="^0.1"]`) rather than a line.
pub fn attr<T: Serialize + ?Sized, S: Serializer>(v: &T, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_newtype_struct(ATTR, v)
}

/// `#[serde(serialize_with = "luna_format::word")]`: the field's strings, or those of its list,
/// are names and are written as words when they are words (`[luna-example-gameplay::Health]`).
pub fn word<T: Serialize + ?Sized, S: Serializer>(v: &T, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_newtype_struct(WORD, v)
}

/// [`attr`] and [`word`] together: `[example lang=eval]`.
pub fn attr_word<T: Serialize + ?Sized, S: Serializer>(v: &T, s: S) -> Result<S::Ok, S::Error> {
    struct Word<'a, T: ?Sized>(&'a T);
    impl<T: Serialize + ?Sized> Serialize for Word<'_, T> {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            word(self.0, s)
        }
    }
    s.serialize_newtype_struct(ATTR, &Word(v))
}

pub fn to_document<T: Serialize + ?Sized>(value: &T, kind: &str) -> Result<Document, Error> {
    let Out::Record(_, fields) = value.serialize(Ser::default())? else {
        return Err(err("a document is made from a record"));
    };
    let mut sections = Vec::new();
    section(kind, fields, &mut sections);
    Ok(Document { sections })
}

fn err(message: &str) -> Error {
    Error::new(Span::default(), message)
}

enum Out {
    Value(Value),
    /// A struct's serde name and fields, or a map's entries with an empty name.
    Record(&'static str, Vec<(String, Out)>),
    /// The elements, and whether they form a tuple.
    Seq(Vec<Out>, bool),
    /// A header attribute.
    Attr(Box<Out>),
    /// `None`: the field is left out.
    Skip,
}

fn is_kind(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|c| c.is_ascii_lowercase() || c == b'_')
}

fn section(kind: &str, fields: Vec<(String, Out)>, out: &mut Vec<Section>) {
    let at = out.len();
    out.push(Section {
        kind: kind.to_string(),
        ..Section::default()
    });
    let mut later = Vec::new();
    for (k, v) in fields {
        match v {
            Out::Skip => {}
            Out::Value(Value::Str(n) | Value::Word(n))
                if (k == "name" || k == "id") && out[at].name.is_none() && is_path(&n) =>
            {
                out[at].name = Some(n);
            }
            Out::Attr(v) => out[at].attrs.push((k, value(*v))),
            Out::Record(_, f) => dotted(&k, f, &mut out[at].lines),
            Out::Seq(items, false)
                if !items.is_empty()
                    && items
                        .iter()
                        .all(|i| matches!(i, Out::Record(r, _) if is_kind(r))) =>
            {
                later.push(items);
            }
            v => out[at].lines.push(Line::set(k, value(v))),
        }
    }
    for item in later.into_iter().flatten() {
        if let Out::Record(kind, f) = item {
            section(kind, f, out);
        }
    }
}

fn dotted(prefix: &str, fields: Vec<(String, Out)>, lines: &mut Vec<Line>) {
    for (k, v) in fields {
        let key = format!("{prefix}.{k}");
        match v {
            Out::Skip => {}
            Out::Record(_, f) => dotted(&key, f, lines),
            v => lines.push(Line::set(key, value(v))),
        }
    }
}

fn value(o: Out) -> Value {
    match o {
        Out::Value(v) => v,
        Out::Attr(v) => value(*v),
        Out::Record(_, f) => Value::Map(
            f.into_iter()
                .filter(|(_, v)| !matches!(v, Out::Skip))
                .map(|(k, v)| (k, value(v)))
                .collect(),
        ),
        Out::Seq(items, tuple) => {
            let items = items.into_iter().map(value).collect();
            if tuple {
                Value::Tuple(items)
            } else {
                Value::List(items)
            }
        }
        Out::Skip => Value::None,
    }
}

#[derive(Clone, Copy, Default)]
struct Ser {
    /// Strings that are words are written as words.
    word: bool,
}

fn val(v: Value) -> Result<Out, Error> {
    Ok(Out::Value(v))
}

impl ser::Serializer for Ser {
    type Ok = Out;
    type Error = Error;
    type SerializeSeq = SeqOut;
    type SerializeTuple = SeqOut;
    type SerializeTupleStruct = SeqOut;
    type SerializeTupleVariant = Impossible<Out, Error>;
    type SerializeMap = MapOut;
    type SerializeStruct = StructOut;
    type SerializeStructVariant = Impossible<Out, Error>;

    fn serialize_bool(self, v: bool) -> Result<Out, Error> {
        val(Value::Bool(v))
    }
    fn serialize_i8(self, v: i8) -> Result<Out, Error> {
        val(Value::Int(v.into()))
    }
    fn serialize_i16(self, v: i16) -> Result<Out, Error> {
        val(Value::Int(v.into()))
    }
    fn serialize_i32(self, v: i32) -> Result<Out, Error> {
        val(Value::Int(v.into()))
    }
    fn serialize_i64(self, v: i64) -> Result<Out, Error> {
        val(Value::Int(v))
    }
    fn serialize_u8(self, v: u8) -> Result<Out, Error> {
        val(Value::Int(v.into()))
    }
    fn serialize_u16(self, v: u16) -> Result<Out, Error> {
        val(Value::Int(v.into()))
    }
    fn serialize_u32(self, v: u32) -> Result<Out, Error> {
        val(Value::Int(v.into()))
    }
    fn serialize_u64(self, v: u64) -> Result<Out, Error> {
        val(Value::Int(
            v.try_into().map_err(|_| err("an integer above 2^63 - 1"))?,
        ))
    }
    fn serialize_f32(self, v: f32) -> Result<Out, Error> {
        val(Value::float(v))
    }
    fn serialize_f64(self, v: f64) -> Result<Out, Error> {
        val(Value::Float {
            text: float_text(v),
            value: v,
        })
    }
    fn serialize_char(self, v: char) -> Result<Out, Error> {
        val(Value::Str(v.to_string()))
    }
    fn serialize_str(self, v: &str) -> Result<Out, Error> {
        let reserved = matches!(v, "true" | "false" | "none" | "inf" | "nan");
        val(if self.word && is_word(v) && !reserved {
            Value::Word(v.to_string())
        } else if v.ends_with('\n') && v.len() > 1 {
            Value::Text(v.to_string())
        } else {
            Value::Str(v.to_string())
        })
    }
    fn serialize_bytes(self, v: &[u8]) -> Result<Out, Error> {
        val(Value::Bytes(v.to_vec()))
    }
    fn serialize_none(self) -> Result<Out, Error> {
        Ok(Out::Skip)
    }
    fn serialize_some<T: Serialize + ?Sized>(self, v: &T) -> Result<Out, Error> {
        v.serialize(self)
    }
    fn serialize_unit(self) -> Result<Out, Error> {
        val(Value::None)
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<Out, Error> {
        val(Value::None)
    }
    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
    ) -> Result<Out, Error> {
        val(Value::Word(variant.to_string()))
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        v: &T,
    ) -> Result<Out, Error> {
        match name {
            ATTR => Ok(match v.serialize(self)? {
                Out::Skip => Out::Skip,
                o => Out::Attr(Box::new(o)),
            }),
            WORD => v.serialize(Ser { word: true }),
            _ => v.serialize(self),
        }
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<Out, Error> {
        Err(err("enum variants with data have no text form"))
    }
    fn serialize_seq(self, len: Option<usize>) -> Result<SeqOut, Error> {
        Ok(SeqOut(Vec::with_capacity(len.unwrap_or(0)), false, self))
    }
    fn serialize_tuple(self, len: usize) -> Result<SeqOut, Error> {
        Ok(SeqOut(Vec::with_capacity(len), true, self))
    }
    fn serialize_tuple_struct(self, _: &'static str, len: usize) -> Result<SeqOut, Error> {
        self.serialize_tuple(len)
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant, Error> {
        Err(err("enum variants with data have no text form"))
    }
    fn serialize_map(self, _: Option<usize>) -> Result<MapOut, Error> {
        Ok(MapOut(Vec::new(), None))
    }
    fn serialize_struct(self, name: &'static str, len: usize) -> Result<StructOut, Error> {
        Ok(StructOut(name, Vec::with_capacity(len)))
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStructVariant, Error> {
        Err(err("enum variants with data have no text form"))
    }
}

/// The elements, whether they form a tuple, and how to serialize them.
struct SeqOut(Vec<Out>, bool, Ser);

impl ser::SerializeSeq for SeqOut {
    type Ok = Out;
    type Error = Error;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), Error> {
        self.0.push(v.serialize(self.2)?);
        Ok(())
    }
    fn end(self) -> Result<Out, Error> {
        Ok(Out::Seq(self.0, self.1))
    }
}

impl ser::SerializeTuple for SeqOut {
    type Ok = Out;
    type Error = Error;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), Error> {
        ser::SerializeSeq::serialize_element(self, v)
    }
    fn end(self) -> Result<Out, Error> {
        ser::SerializeSeq::end(self)
    }
}

impl ser::SerializeTupleStruct for SeqOut {
    type Ok = Out;
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), Error> {
        ser::SerializeSeq::serialize_element(self, v)
    }
    fn end(self) -> Result<Out, Error> {
        ser::SerializeSeq::end(self)
    }
}

struct MapOut(Vec<(String, Out)>, Option<String>);

impl ser::SerializeMap for MapOut {
    type Ok = Out;
    type Error = Error;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, k: &T) -> Result<(), Error> {
        match k.serialize(Ser::default())? {
            Out::Value(Value::Str(k) | Value::Word(k)) if is_word(&k) => {
                self.1 = Some(k);
                Ok(())
            }
            _ => Err(err("map keys are words")),
        }
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), Error> {
        let k = self.1.take().expect("a key before its value");
        self.0.push((k, v.serialize(Ser::default())?));
        Ok(())
    }
    fn end(self) -> Result<Out, Error> {
        Ok(Out::Record("", self.0))
    }
}

struct StructOut(&'static str, Vec<(String, Out)>);

impl ser::SerializeStruct for StructOut {
    type Ok = Out;
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        v: &T,
    ) -> Result<(), Error> {
        self.1.push((key.to_string(), v.serialize(Ser::default())?));
        Ok(())
    }
    fn end(self) -> Result<Out, Error> {
        Ok(Out::Record(self.0, self.1))
    }
}

//! JSON to and from the model: what tools write and send. A value read from JSON has no
//! position; an error names its JSON Pointer.

use std::cell::RefCell;

use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde::ser::{Serialize, Serializer};

use crate::model::no_null;
use crate::{Diagnostic, Float, Item, Key, Pos, Table, Value, Where};

/// Reads JSON text into the model, keeping the order of its keys.
pub fn parse(text: &str) -> Result<Item, Vec<Diagnostic>> {
    let failure = RefCell::new(None);
    let mut de = serde_json::Deserializer::from_str(text);
    let item = Seed(&failure)
        .deserialize(&mut de)
        .and_then(|item| de.end().map(|()| item));
    item.map_err(|e| {
        vec![match failure.into_inner() {
            Some(Failure { path, message }) => Diagnostic {
                at: Where::Pointer(
                    path.iter()
                        .rev()
                        .map(|k| format!("/{}", escape(k)))
                        .collect(),
                ),
                message,
            },
            None => {
                let message = e.to_string();
                let message = message
                    .rfind(" at line ")
                    .map_or(&*message, |i| &message[..i]);
                let at = Pos {
                    line: e.line() as u32,
                    col: e.column() as u32,
                };
                Diagnostic::new(at, message)
            }
        }]
    })
}

/// The model of JSON that serde_json already parsed, as the MCP server hands it over.
pub fn from_value(value: &serde_json::Value) -> Result<Item, Vec<Diagnostic>> {
    let mut errors = Vec::new();
    let item = convert(value, &mut String::new(), &mut errors);
    if errors.is_empty() {
        Ok(item)
    } else {
        Err(errors)
    }
}

/// The model as compact JSON, its keys in the model's order.
pub fn write(item: &Item) -> String {
    serde_json::to_string(item).expect("the model is JSON")
}

/// The model as compact JSON with every table's keys sorted: one model, one text, whatever
/// order its keys were read or built in.
pub fn write_sorted(item: &Item) -> String {
    serde_json::to_string(&Sorted(item)).expect("the model is JSON")
}

struct Sorted<'a>(&'a Item);

impl Serialize for Sorted<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match &self.0.value {
            Value::Array(a) => s.collect_seq(a.iter().map(Sorted)),
            Value::Table(t) => {
                let mut entries: Vec<_> = t.iter().collect();
                entries.sort_by(|a, b| a.0.name.cmp(&b.0.name));
                s.collect_map(entries.into_iter().map(|(k, v)| (&k.name, Sorted(v))))
            }
            _ => self.0.serialize(s),
        }
    }
}

impl Item {
    /// The model as a JSON value: the wire and pack form.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("the model is JSON")
    }
}

/// JSON has no `inf` or `nan`: they are written as the strings `"inf"`, `"-inf"` and `"nan"`,
/// which a float field reads back.
impl Serialize for Item {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match &self.value {
            Value::Bool(b) => s.serialize_bool(*b),
            Value::Int(i) => s.serialize_i64(*i),
            Value::Float(f) if f.value.is_nan() => s.serialize_str("nan"),
            Value::Float(f) if f.value.is_infinite() => {
                s.serialize_str(if f.value > 0.0 { "inf" } else { "-inf" })
            }
            Value::Float(f) => s.serialize_f64(f.value),
            Value::String(t) => s.serialize_str(t),
            Value::Array(a) => s.collect_seq(a),
            Value::Table(t) => s.collect_map(t.iter().map(|(k, v)| (&k.name, v))),
        }
    }
}

fn escape(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

fn convert(v: &serde_json::Value, path: &mut String, errors: &mut Vec<Diagnostic>) -> Item {
    use serde_json::Value as J;
    let mut fail = |path: &str, message: String| {
        errors.push(Diagnostic {
            at: Where::Pointer(path.to_string()),
            message,
        })
    };
    let value = match v {
        J::Null => {
            fail(path, no_null("null"));
            Value::Bool(false)
        }
        J::Bool(b) => Value::Bool(*b),
        J::Number(n) => match (n.as_i64(), n.as_f64()) {
            (Some(i), _) if !n.is_f64() => Value::Int(i),
            (None, _) if n.is_u64() => {
                fail(path, too_big());
                Value::Int(0)
            }
            (_, f) => Value::Float(Float::new(f.unwrap_or(f64::NAN))),
        },
        J::String(s) => Value::String(s.clone()),
        J::Array(a) => Value::Array(
            a.iter()
                .enumerate()
                .map(|(i, v)| within(path, &i.to_string(), |p| convert(v, p, errors)))
                .collect(),
        ),
        J::Object(o) => {
            let mut t = Table::new();
            for (k, v) in o {
                let item = within(path, k, |p| convert(v, p, errors));
                t.push(
                    Key {
                        name: k.clone(),
                        at: Pos::NONE,
                    },
                    item,
                );
            }
            Value::Table(t)
        }
    };
    Item::new(value)
}

/// Runs `f` with `key` appended to the pointer `path`.
fn within<T>(path: &mut String, key: &str, f: impl FnOnce(&mut String) -> T) -> T {
    let len = path.len();
    path.push('/');
    path.push_str(&escape(key));
    let out = f(path);
    path.truncate(len);
    out
}

fn too_big() -> String {
    format!("an integer is at most {}", i64::MAX)
}

/// Where reading failed and why, the path innermost first.
struct Failure {
    path: Vec<String>,
    message: String,
}

#[derive(Clone, Copy)]
struct Seed<'a>(&'a RefCell<Option<Failure>>);

impl Seed<'_> {
    fn fail<T, E: de::Error>(self, message: String) -> Result<T, E> {
        let e = E::custom(&message);
        *self.0.borrow_mut() = Some(Failure {
            path: Vec::new(),
            message,
        });
        Err(e)
    }

    /// Passes an error out of the value at `key`, adding the key to its path.
    fn at<E>(self, key: impl FnOnce() -> String) -> impl FnOnce(E) -> E {
        move |e| {
            if let Some(f) = self.0.borrow_mut().as_mut() {
                f.path.push(key());
            }
            e
        }
    }
}

impl<'de> DeserializeSeed<'de> for Seed<'_> {
    type Value = Item;

    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<Item, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Seed<'_> {
    type Value = Item;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E>(self, v: bool) -> Result<Item, E> {
        Ok(Item::new(Value::Bool(v)))
    }

    fn visit_i64<E>(self, v: i64) -> Result<Item, E> {
        Ok(Item::new(Value::Int(v)))
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Item, E> {
        match i64::try_from(v) {
            Ok(i) => Ok(Item::new(Value::Int(i))),
            Err(_) => self.fail(too_big()),
        }
    }

    fn visit_f64<E>(self, v: f64) -> Result<Item, E> {
        Ok(Item::new(Value::Float(Float::new(v))))
    }

    fn visit_str<E>(self, v: &str) -> Result<Item, E> {
        Ok(Item::new(Value::String(v.to_string())))
    }

    fn visit_string<E>(self, v: String) -> Result<Item, E> {
        Ok(Item::new(Value::String(v)))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Item, E> {
        self.fail(no_null("null"))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Item, A::Error> {
        let mut items = Vec::with_capacity(seq.size_hint().unwrap_or(0));
        while let Some(item) = seq
            .next_element_seed(self)
            .map_err(self.at(|| items.len().to_string()))?
        {
            items.push(item);
        }
        Ok(Item::new(Value::Array(items)))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Item, A::Error> {
        let mut t = Table::new();
        while let Some(name) = map.next_key::<String>()? {
            if t.get(&name).is_some() {
                let twice = format!("`{name}` is written twice");
                return self.fail(twice).map_err(self.at(|| name.clone()));
            }
            let item = map
                .next_value_seed(self)
                .map_err(self.at(|| name.clone()))?;
            t.push(
                Key {
                    name,
                    at: Pos::NONE,
                },
                item,
            );
        }
        Ok(Item::new(Value::Table(t)))
    }
}

//! The data model every luna file holds and every tool sends.

use std::fmt;

/// A value of the data model: there is no null and no date.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Float(Float),
    String(String),
    Array(Vec<Item>),
    Table(Table),
}

/// A float and, when it was read from TOML, its text: an `f32` field parses the text.
#[derive(Clone, Debug)]
pub struct Float {
    pub value: f64,
    pub text: Option<Box<str>>,
}

impl Float {
    /// A float made by code or sent as JSON: it has no text.
    pub fn new(value: f64) -> Float {
        Float { value, text: None }
    }
}

/// Floats are equal when their bits are, so `-0.0` differs from `0.0` and NaN equals NaN.
impl PartialEq for Float {
    fn eq(&self, other: &Float) -> bool {
        self.value.to_bits() == other.value.to_bits()
            || (self.value.is_nan() && other.value.is_nan())
    }
}

/// A value and where it was written (`Pos::NONE` when code made it or JSON sent it).
#[derive(Clone, Debug)]
pub struct Item {
    pub value: Value,
    pub at: Pos,
}

impl Item {
    pub fn new(value: Value) -> Item {
        Item {
            value,
            at: Pos::NONE,
        }
    }

    pub fn as_table(&self) -> Option<&Table> {
        match &self.value {
            Value::Table(t) => Some(t),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match &self.value {
            Value::String(s) => Some(s),
            _ => None,
        }
    }
}

/// Models are equal whatever their positions, number text and key order.
impl PartialEq for Item {
    fn eq(&self, other: &Item) -> bool {
        self.value == other.value
    }
}

/// Keys in the order read or built; that order means nothing to readers.
#[derive(Clone, Debug, Default)]
pub struct Table(Vec<(Key, Item)>);

#[derive(Clone, Debug)]
pub struct Key {
    pub name: String,
    pub at: Pos,
}

impl Table {
    pub fn new() -> Table {
        Table::default()
    }

    pub fn with_capacity(capacity: usize) -> Table {
        Table(Vec::with_capacity(capacity))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&Key, &Item)> {
        self.0.iter().map(|(k, v)| (k, v))
    }

    pub fn get(&self, name: &str) -> Option<&Item> {
        self.0.iter().find(|(k, _)| k.name == name).map(|(_, v)| v)
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut Item> {
        self.0
            .iter_mut()
            .find(|(k, _)| k.name == name)
            .map(|(_, v)| v)
    }

    /// Sets `name`, in place when it is there and at the end otherwise.
    pub fn insert(&mut self, name: impl Into<String>, item: Item) {
        let name = name.into();
        match self.get_mut(&name) {
            Some(v) => *v = item,
            None => self.push(
                Key {
                    name,
                    at: Pos::NONE,
                },
                item,
            ),
        }
    }

    pub fn remove(&mut self, name: &str) -> Option<Item> {
        let i = self.0.iter().position(|(k, _)| k.name == name)?;
        Some(self.0.remove(i).1)
    }

    /// Appends a key the caller knows is not there yet.
    pub(crate) fn push(&mut self, key: Key, item: Item) {
        self.0.push((key, item));
    }
}

impl PartialEq for Table {
    fn eq(&self, other: &Table) -> bool {
        self.len() == other.len()
            && self
                .iter()
                .all(|(k, v)| other.get(&k.name).is_some_and(|o| o == v))
    }
}

/// A 1-based line and column, the column in characters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pos {
    pub line: u32,
    pub col: u32,
}

impl Pos {
    /// No position: code made the value or JSON sent it.
    pub const NONE: Pos = Pos { line: 0, col: 0 };
}

/// One error: where (a position in a file, or a JSON Pointer) and what to write instead.
#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    pub at: Where,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Where {
    Pos(Pos),
    Pointer(String),
}

impl Diagnostic {
    pub fn new(at: Pos, message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            at: Where::Pos(at),
            message: message.into(),
        }
    }
}

/// `line:col: message`, `pointer: message`, or the message alone when it has no place.
impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match &self.at {
            Where::Pos(p) if *p != Pos::NONE => write!(f, "{}:{}: {}", p.line, p.col, self.message),
            Where::Pointer(p) if !p.is_empty() => write!(f, "{p}: {}", self.message),
            _ => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for Diagnostic {}

/// What to write instead of `none` or `null`: the model has no null.
pub(crate) fn no_null(word: &str) -> String {
    format!("there is no {word}; write \"\" for no entity, or leave the key out for the default")
}

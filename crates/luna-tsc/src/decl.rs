//! Declarations: the layouts of components, channels and API records as luna lays them out, and
//! the API tables a module provides or uses, from the module's literals and the descriptions the
//! host gives.

use serde_json::{Value, json};

/// A field's scalar type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    U8,
    I8,
    Bool,
    U16,
    I16,
    U32,
    I32,
    F32,
    F64,
    U64,
    I64,
    Entity,
}

impl Kind {
    pub fn parse(s: &str) -> Option<Kind> {
        Some(match s {
            "u8" => Kind::U8,
            "i8" => Kind::I8,
            "bool" => Kind::Bool,
            "u16" => Kind::U16,
            "i16" => Kind::I16,
            "u32" => Kind::U32,
            "i32" => Kind::I32,
            "f32" => Kind::F32,
            "f64" => Kind::F64,
            "u64" => Kind::U64,
            "i64" => Kind::I64,
            "entity" => Kind::Entity,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::U8 => "u8",
            Kind::I8 => "i8",
            Kind::Bool => "bool",
            Kind::U16 => "u16",
            Kind::I16 => "i16",
            Kind::U32 => "u32",
            Kind::I32 => "i32",
            Kind::F32 => "f32",
            Kind::F64 => "f64",
            Kind::U64 => "u64",
            Kind::I64 => "i64",
            Kind::Entity => "entity",
        }
    }

    pub fn size(self) -> u32 {
        match self {
            Kind::U8 | Kind::I8 | Kind::Bool => 1,
            Kind::U16 | Kind::I16 => 2,
            Kind::U32 | Kind::I32 | Kind::F32 => 4,
            Kind::F64 | Kind::U64 | Kind::I64 | Kind::Entity => 8,
        }
    }

    /// The Rust type a field of this kind is stored as.
    pub fn rust(self) -> &'static str {
        match self {
            Kind::Bool => "u8",
            Kind::Entity => "rt::Entity",
            k => k.name(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub offset: u32,
    pub kind: Kind,
    pub count: u32,
}

/// A record layout: a component, a channel's record or an API entry's input or output.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub name: String,
    pub size: u32,
    pub align: u32,
    pub fields: Vec<Field>,
    /// The values sends, spawns and inserts start from.
    pub default: Option<Value>,
}

impl Layout {
    /// A descriptor as the host gives it; `None` if it is not one.
    pub fn from_json(v: &Value) -> Option<Layout> {
        let fields = v["fields"].as_array()?.iter().map(|f| {
            Some(Field {
                name: f["name"].as_str()?.to_string(),
                offset: f["offset"].as_u64()? as u32,
                kind: Kind::parse(f["kind"].as_str()?)?,
                count: f["count"].as_u64().unwrap_or(1) as u32,
            })
        });
        Some(Layout {
            name: v["name"].as_str()?.to_string(),
            size: v["size"].as_u64()? as u32,
            align: v["align"].as_u64()? as u32,
            fields: fields.collect::<Option<_>>()?,
            default: v.get("default").cloned(),
        })
    }

    /// `fields` laid out in declaration order with C alignment, as the runtime lays out a
    /// `component(…)` or `channel(…)` literal.
    pub fn literal(name: &str, fields: &[(String, Kind, u32)], default: Option<Value>) -> Layout {
        let (mut offset, mut align) = (0u32, 1u32);
        let mut out = Vec::new();
        for (field, kind, count) in fields {
            let size = kind.size();
            offset = offset.div_ceil(size) * size;
            align = align.max(size);
            out.push(Field {
                name: field.clone(),
                offset,
                kind: *kind,
                count: *count,
            });
            offset += size * count;
        }
        Layout {
            name: name.to_string(),
            size: offset.div_ceil(align) * align,
            align,
            fields: out,
            default,
        }
    }

    /// The descriptor the library's description holds: without hints and defaults.
    pub fn json(&self) -> Value {
        let fields: Vec<Value> = self
            .fields
            .iter()
            .map(|f| json!({ "name": f.name, "offset": f.offset, "kind": f.kind.name(), "count": f.count }))
            .collect();
        json!({ "name": self.name, "size": self.size, "align": self.align, "fields": fields })
    }

    pub fn field(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|f| f.name == name)
    }
}

/// An entry of an API table.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    /// `thread = exclusive`: it may queue commands, send and call used tables.
    pub exclusive: bool,
    pub input: Layout,
    pub output: Layout,
}

/// An API table, as its description gives it.
#[derive(Clone, Debug)]
pub struct Table {
    pub name: String,
    pub entries: Vec<Entry>,
}

impl Table {
    /// A description as the host gives it: `{api: {name}, functions: [{name, thread, input,
    /// output}]}`.
    pub fn from_json(v: &Value) -> Option<Table> {
        let entries = v["functions"].as_array()?.iter().map(|f| {
            Some(Entry {
                name: f["name"].as_str()?.to_string(),
                exclusive: f["thread"].as_str() == Some("exclusive"),
                input: Layout::from_json(&f["input"])?,
                output: Layout::from_json(&f["output"])?,
            })
        });
        Some(Table {
            name: v["api"]["name"].as_str()?.to_string(),
            entries: entries.collect::<Option<_>>()?,
        })
    }
}

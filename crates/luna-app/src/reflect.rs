//! Component bytes <-> JSON through a component descriptor's field list.
//!
//! A component is a JSON object with one entry per field. Fields with `count > 1` are arrays.
//! Entity fields are their 64-bit id (`0` is no entity). Bytes are in native byte order.

use luna_ecs::{ChannelDesc, ComponentDesc, ComponentFlags, FieldDesc, ScalarKind};
use serde_json::{Map, Value, json};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReflectError(pub String);

impl std::fmt::Display for ReflectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ReflectError {}

fn err<T>(msg: String) -> Result<T, ReflectError> {
    Err(ReflectError(msg))
}

fn check_len(desc: &ComponentDesc, len: usize) -> Result<(), ReflectError> {
    if len != desc.size as usize {
        return err(format!(
            "component `{}` is {} bytes, got {len}",
            desc.name, desc.size
        ));
    }
    Ok(())
}

/// Reads a component's bytes as a JSON object of its fields.
pub fn read(desc: &ComponentDesc, bytes: &[u8]) -> Result<Value, ReflectError> {
    check_len(desc, bytes.len())?;
    let mut out = Map::new();
    for f in &desc.fields {
        let size = f.kind.size() as usize;
        let scalars: Vec<Value> = (0..f.count as usize)
            .map(|i| {
                let at = f.offset as usize + i * size;
                read_scalar(f.kind, &bytes[at..at + size])
            })
            .collect();
        let v = if f.count == 1 {
            scalars.into_iter().next().unwrap()
        } else {
            Value::Array(scalars)
        };
        out.insert(f.name.clone(), v);
    }
    Ok(Value::Object(out))
}

/// Writes the fields present in `value` (a JSON object) into `bytes`; other fields keep their bytes.
pub fn write(desc: &ComponentDesc, value: &Value, bytes: &mut [u8]) -> Result<(), ReflectError> {
    check_len(desc, bytes.len())?;
    let Some(obj) = value.as_object() else {
        return err(format!(
            "component `{}` must be a JSON object of fields",
            desc.name
        ));
    };
    for (name, v) in obj {
        let Some(f) = desc.fields.iter().find(|f| &f.name == name) else {
            let known: Vec<_> = desc.fields.iter().map(|f| f.name.as_str()).collect();
            return err(format!(
                "component `{}` has no field `{name}` (fields: {})",
                desc.name,
                known.join(", ")
            ));
        };
        let scalars: Vec<&Value> = match (f.count, v) {
            (1, v) if !v.is_array() => vec![v],
            (n, Value::Array(a)) if n > 1 && a.len() == n as usize => a.iter().collect(),
            (n, _) => {
                return err(format!(
                    "field `{name}` of `{}` expects {}",
                    desc.name,
                    expects(f.kind, n)
                ));
            }
        };
        let size = f.kind.size() as usize;
        for (i, s) in scalars.into_iter().enumerate() {
            let at = f.offset as usize + i * size;
            write_scalar(f.kind, s, &mut bytes[at..at + size]).ok_or_else(|| {
                ReflectError(format!(
                    "field `{name}` of `{}` expects {}, got {s}",
                    desc.name,
                    expects(f.kind, f.count)
                ))
            })?;
        }
    }
    Ok(())
}

/// The descriptor as `{name, size, align, fields: [{name, offset, kind, count}]}`, plus
/// `default` (field values) when it has one and `flags` (names) when it has any.
pub fn describe(desc: &ComponentDesc) -> Value {
    let fields: Vec<Value> = desc
        .fields
        .iter()
        .map(|f| json!({ "name": f.name, "offset": f.offset, "kind": kind_name(f.kind), "count": f.count }))
        .collect();
    let mut v =
        json!({ "name": desc.name, "size": desc.size, "align": desc.align, "fields": fields });
    if !desc.default.is_empty()
        && let Ok(default) = read(desc, &desc.default)
    {
        v["default"] = default;
    }
    let flags: Vec<&str> = ComponentFlags::NAMED
        .iter()
        .filter(|(f, _)| desc.flags.contains(*f))
        .map(|(_, n)| *n)
        .collect();
    if !flags.is_empty() {
        v["flags"] = json!(flags);
    }
    v
}

/// Parses a descriptor in the shape [`describe`] produces. `count` defaults to 1; fields
/// missing from `default` are zero.
pub fn parse_descriptor(v: &Value) -> Result<ComponentDesc, ReflectError> {
    let u32_of = |v: &Value, key: &str| {
        v.get(key)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    };
    let Some(name) = v.get("name").and_then(Value::as_str) else {
        return err("component descriptor needs a string `name`".into());
    };
    let (Some(size), Some(align)) = (u32_of(v, "size"), u32_of(v, "align")) else {
        return err(format!(
            "component `{name}` needs integer `size` and `align`"
        ));
    };
    let mut fields = Vec::new();
    for f in v
        .get("fields")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(field) = f.get("name").and_then(Value::as_str) else {
            return err(format!(
                "component `{name}`: each field needs a string `name`"
            ));
        };
        let bad = |what: String| err(format!("component `{name}`: field `{field}` {what}"));
        let kind = f.get("kind").and_then(Value::as_str).unwrap_or("");
        let Some(kind) = kind_from_name(kind) else {
            return bad(format!(
                "has unknown kind `{kind}`; use u8, u16, u32, u64, i8, i16, i32, i64, f32, f64, bool or entity"
            ));
        };
        let Some(offset) = u32_of(f, "offset") else {
            return bad("needs an integer `offset`".into());
        };
        let count = match f.get("count") {
            None => 1,
            Some(_) => match u32_of(f, "count") {
                Some(n) => n,
                None => return bad("has a `count` that is not an integer".into()),
            },
        };
        fields.push(FieldDesc {
            name: field.to_string(),
            offset,
            kind,
            count,
        });
    }
    let mut flags = ComponentFlags::NONE;
    for f in v
        .get("flags")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let f = f.as_str().unwrap_or("");
        let Some((flag, _)) = ComponentFlags::NAMED.iter().find(|(_, n)| *n == f) else {
            return err(format!(
                "component `{name}` has unknown flag `{f}`; use output, managed, transient or rollback"
            ));
        };
        flags = flags | *flag;
    }
    let mut desc = ComponentDesc {
        name: name.to_string(),
        size,
        align,
        fields,
        flags,
        ..Default::default()
    };
    if let Some(default) = v.get("default") {
        let mut bytes = vec![0; size as usize];
        if desc
            .fields
            .iter()
            .any(|f| f.offset + f.kind.size() * f.count > size)
        {
            return err(format!("component `{name}` has a field outside its size"));
        }
        write(&desc, default, &mut bytes).map_err(|e| ReflectError(format!("default: {}", e.0)))?;
        desc.default = bytes;
    }
    Ok(desc)
}

/// Parses an event channel descriptor `{record: <component descriptor>, capacity,
/// payload_bytes}`.
pub fn parse_channel(v: &Value) -> Result<ChannelDesc, ReflectError> {
    let record = parse_descriptor(v.get("record").unwrap_or(&Value::Null))
        .map_err(|e| ReflectError(format!("channel record: {}", e.0)))?;
    let bound = |key: &str| {
        v.get(key)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| {
                ReflectError(format!(
                    "channel `{}` needs an integer `{key}`",
                    record.name
                ))
            })
    };
    let (capacity, payload_bytes) = (bound("capacity")?, bound("payload_bytes")?);
    Ok(ChannelDesc {
        record,
        capacity,
        payload_bytes,
    })
}

/// The channel descriptor as [`parse_channel`] reads it.
pub fn describe_channel(desc: &ChannelDesc) -> Value {
    json!({ "record": describe(&desc.record), "capacity": desc.capacity, "payload_bytes": desc.payload_bytes })
}

fn kind_from_name(name: &str) -> Option<ScalarKind> {
    use ScalarKind::*;
    [U8, U16, U32, U64, I8, I16, I32, I64, F32, F64, Bool, Entity]
        .into_iter()
        .find(|k| kind_name(*k) == name)
}

fn expects(kind: ScalarKind, count: u32) -> String {
    let k = kind_name(kind);
    if count == 1 {
        format!("a {k}")
    } else {
        format!("an array of {count} {k}")
    }
}

/// The descriptor's name for a scalar kind (`u8`, `f32`, `bool`, `entity`, ...).
pub fn kind_name(kind: ScalarKind) -> &'static str {
    use ScalarKind::*;
    match kind {
        U8 => "u8",
        U16 => "u16",
        U32 => "u32",
        U64 => "u64",
        I8 => "i8",
        I16 => "i16",
        I32 => "i32",
        I64 => "i64",
        F32 => "f32",
        F64 => "f64",
        Bool => "bool",
        Entity => "entity",
    }
}

/// Returns `None` if `v` is not a valid value of `kind`.
fn write_scalar(kind: ScalarKind, v: &Value, dst: &mut [u8]) -> Option<()> {
    use ScalarKind::*;
    macro_rules! int {
        ($t:ty, $get:ident) => {
            <$t>::try_from(v.$get()?).ok()?.to_ne_bytes()[..].to_vec()
        };
    }
    let b = match kind {
        U8 => int!(u8, as_u64),
        U16 => int!(u16, as_u64),
        U32 => int!(u32, as_u64),
        U64 | Entity => int!(u64, as_u64),
        I8 => int!(i8, as_i64),
        I16 => int!(i16, as_i64),
        I32 => int!(i32, as_i64),
        I64 => int!(i64, as_i64),
        F32 => (v.as_f64()? as f32).to_ne_bytes().to_vec(),
        F64 => v.as_f64()?.to_ne_bytes().to_vec(),
        Bool => vec![v.as_bool()? as u8],
    };
    dst.copy_from_slice(&b);
    Some(())
}

fn read_scalar(kind: ScalarKind, b: &[u8]) -> Value {
    use ScalarKind::*;
    macro_rules! ne {
        ($t:ty) => {
            <$t>::from_ne_bytes(b.try_into().unwrap())
        };
    }
    match kind {
        U8 => ne!(u8).into(),
        U16 => ne!(u16).into(),
        U32 => ne!(u32).into(),
        U64 | Entity => ne!(u64).into(),
        I8 => ne!(i8).into(),
        I16 => ne!(i16).into(),
        I32 => ne!(i32).into(),
        I64 => ne!(i64).into(),
        F32 => ne!(f32).into(),
        F64 => ne!(f64).into(),
        Bool => (b[0] != 0).into(),
    }
}

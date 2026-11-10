//! `luna.physics.codec.v2`: the scene-file codec of the shape and path blobs, registered with
//! `luna.scene.codec.v2` so a scene writes a shape as `{kind = box, half_extents = (1, 1, 1)}`.

use luna_app::{ApiCall, CapError, ModuleContext, ModuleError};
use luna_ecs::BlobId;
use luna_format::Value as Text;
use luna_scene::{BlobRef, CodecName, DECODE, VALUE_BLOB, codec_api};
use serde_json::{Value, json};

use crate::joint::{PATH_BLOB, path_bytes, path_from_bytes, path_from_json, path_json};
use crate::{SHAPE_BLOB, ShapeDesc, shape_bytes, shape_from_bytes};

/// The name of the codec table.
pub const CODEC: &str = "luna.physics.codec.v2";

/// Provides the codec table and registers it for both blobs.
pub(crate) fn provide(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.provide_api(include_str!("../api/luna.physics.codec.v2.luna"), codec)?;
    let registry = ctx.api(codec_api::NAME)?;
    let registry = ctx.registry();
    let codec = registry.intern(CODEC).0;
    for blob in [SHAPE_BLOB, PATH_BLOB] {
        let name = CodecName {
            blob: registry.intern(blob).0,
            codec,
        };
        codec_api::register(&registry, &mut *registry, &name).map_err(|s| {
            ModuleError::Failed(format!("registering the codec of {blob} failed with {s}"))
        })?;
    }
    Ok(())
}

fn codec(call: &mut ApiCall) -> i32 {
    let entry = call.entry;
    let (
        Ok(BlobRef {
            entity: Some(e),
            blob,
        }),
        Some(w),
    ) = (call.input::<BlobRef>(), call.registry.write())
    else {
        return invalid();
    };
    let (blob, value) = (BlobId(blob), w.register_blob(VALUE_BLOB));
    let name = w.blob_name(blob).unwrap_or_default().to_string();
    let done = if entry == DECODE {
        std::str::from_utf8(w.blob(e, value).unwrap_or_default())
            .map_err(|_| invalid())
            .and_then(|t| Text::parse_one(t).map_err(|_| invalid()))
            .and_then(|v| to_json(&v))
            .and_then(|v| decode(&name, &v))
            .map(|bytes| w.set_blob(e, blob, bytes))
    } else {
        encode(&name, w.blob(e, blob).unwrap_or_default())
            .map(|v| w.set_blob(e, value, v.to_text().into_bytes()))
    };
    done.map_or_else(|status| status, |_| 0)
}

/// A value, or the status of the call: `NOT_FOUND` for a blob this codec does not know,
/// `INVALID` for a value the blob cannot hold.
type Coded<T> = Result<T, i32>;

fn invalid() -> i32 {
    CapError::InvalidArgs(String::new()).status()
}

fn unknown() -> i32 {
    CapError::NotFound(String::new()).status()
}

/// The JSON form the shape and path readers take; a length with a unit in metres.
fn to_json(v: &Text) -> Coded<Value> {
    Ok(match v {
        Text::Bool(b) => json!(b),
        Text::Int(i) => json!(i),
        Text::Float { value, .. } => json!(value),
        Text::Number { .. } => json!(v.number_in("m").map_err(|_| invalid())?),
        Text::Word(s) | Text::Str(s) => json!(s),
        Text::Tuple(xs) | Text::List(xs) => {
            Value::Array(xs.iter().map(to_json).collect::<Result<_, _>>()?)
        }
        Text::Map(kv) => Value::Object(
            kv.iter()
                .map(|(k, v)| Ok::<_, i32>((k.clone(), to_json(v)?)))
                .collect::<Result<_, _>>()?,
        ),
        _ => return Err(invalid()),
    })
}

/// The value text of a JSON form: numbers as the shortest decimal of their `f32`, arrays of
/// numbers as tuples, `kind` first in a map.
fn to_text(v: &Value) -> Text {
    match v {
        Value::Bool(b) => Text::Bool(*b),
        Value::Number(n) => match n.as_i64() {
            Some(i) if !n.is_f64() => Text::Int(i),
            _ => Text::float(n.as_f64().unwrap_or_default() as f32),
        },
        Value::String(s) => match Text::parse_one(s) {
            Ok(Text::Word(w)) if w == *s => Text::Word(w),
            _ => Text::Str(s.clone()),
        },
        Value::Array(xs) if xs.iter().all(Value::is_number) => {
            Text::Tuple(xs.iter().map(to_text).collect())
        }
        Value::Array(xs) => Text::List(xs.iter().map(to_text).collect()),
        Value::Object(o) => {
            let mut kv: Vec<(String, Text)> =
                o.iter().map(|(k, v)| (k.clone(), to_text(v))).collect();
            kv.sort_by_key(|(k, _)| k != "kind");
            Text::Map(kv)
        }
        Value::Null => Text::None,
    }
}

fn decode(blob: &str, v: &Value) -> Coded<Vec<u8>> {
    match blob {
        SHAPE_BLOB => {
            let desc = crate::caps::shape_arg(Some(v)).map_err(|_| invalid())?;
            Ok(shape_bytes(&desc.create().map_err(|_| invalid())?))
        }
        PATH_BLOB => Ok(path_bytes(&path_from_json(v).map_err(|_| invalid())?)),
        _ => Err(unknown()),
    }
}

fn encode(blob: &str, bytes: &[u8]) -> Coded<Text> {
    match blob {
        SHAPE_BLOB => {
            let shape = shape_from_bytes(bytes).map_err(|_| invalid())?;
            Ok(match ShapeDesc::of(&shape) {
                Some(ShapeDesc::Box { half_extents }) => {
                    to_text(&json!({"kind": "box", "half_extents": half_extents}))
                }
                Some(ShapeDesc::Sphere { radius }) => {
                    to_text(&json!({"kind": "sphere", "radius": radius}))
                }
                Some(ShapeDesc::Capsule {
                    half_height,
                    radius,
                }) => to_text(
                    &json!({"kind": "capsule", "half_height": half_height, "radius": radius}),
                ),
                Some(ShapeDesc::Cylinder {
                    half_height,
                    radius,
                }) => to_text(
                    &json!({"kind": "cylinder", "half_height": half_height, "radius": radius}),
                ),
                None => Text::Bytes(bytes.to_vec()),
            })
        }
        PATH_BLOB => Ok(to_text(&path_json(
            &path_from_bytes(bytes).map_err(|_| invalid())?,
        ))),
        _ => Err(unknown()),
    }
}

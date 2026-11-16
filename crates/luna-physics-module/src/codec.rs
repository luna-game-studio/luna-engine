//! `luna.physics.codec.v3`: the entity-file codec of the shape and path blobs, registered with
//! `luna.scene.codec.v3` so a file writes a shape as `{ kind = "box", half_extents = [1, 1, 1] }`.

use luna_app::{ApiCall, CapError, ModuleContext, ModuleError};
use luna_ecs::BlobId;
use luna_scene::{BlobRef, CodecName, DECODE, VALUE_BLOB, codec_api};
use serde_json::{Value, json};

use crate::joint::{PATH_BLOB, path_bytes, path_from_bytes, path_from_json, path_json};
use crate::{SHAPE_BLOB, ShapeDesc, shape_bytes, shape_from_bytes};

/// The name of the codec table.
pub const CODEC: &str = "luna.physics.codec.v3";

luna_app::api! {
    pub(crate) mod physics_codec_api = "luna.physics.codec.v3", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, INVALID, NOT_FOUND)]
            fn decode(luna_scene::BlobRef) -> luna_scene::Empty;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, INVALID, NOT_FOUND)]
            fn encode(luna_scene::BlobRef) -> luna_scene::Empty;
    }
}

/// Provides the codec table and registers it for both blobs.
pub(crate) fn provide(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.provide(physics_codec_api::table(), codec)?;
    let codecs = ctx.api(codec_api::NAME)?;
    let registry = ctx.registry();
    let codec = registry.intern(CODEC).0;
    for blob in [SHAPE_BLOB, PATH_BLOB] {
        let name = CodecName {
            blob: registry.intern(blob).0,
            codec,
        };
        codec_api::register(&codecs, &mut *registry, &name).map_err(|s| {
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
        serde_json::from_slice(w.blob(e, value).unwrap_or_default())
            .map_err(|_| invalid())
            .and_then(|v| decode(&name, &v))
            .map(|bytes| w.set_blob(e, blob, bytes))
    } else {
        encode(&name, w.blob(e, blob).unwrap_or_default()).map(|v| match v {
            Some(v) => w.set_blob(e, value, serde_json::to_vec(&v).unwrap()),
            None => false,
        })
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

/// Numbers as the f64 of their `f32`'s shortest text, so `0.2` stays `0.2`.
fn short(v: Value) -> Value {
    match v {
        Value::Number(n) if n.is_f64() => {
            let x = n.as_f64().unwrap_or_default() as f32;
            json!(x.to_string().parse::<f64>().unwrap_or_default())
        }
        Value::Array(xs) => Value::Array(xs.into_iter().map(short).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, short(v))).collect()),
        v => v,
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

/// The JSON of a blob's bytes; none for a shape that is not a primitive, which files hold as its
/// bytes.
fn encode(blob: &str, bytes: &[u8]) -> Coded<Option<Value>> {
    Ok(Some(short(match blob {
        SHAPE_BLOB => {
            let shape = shape_from_bytes(bytes).map_err(|_| invalid())?;
            match ShapeDesc::of(&shape) {
                Some(ShapeDesc::Box { half_extents }) => {
                    json!({"kind": "box", "half_extents": half_extents})
                }
                Some(ShapeDesc::Sphere { radius }) => json!({"kind": "sphere", "radius": radius}),
                Some(ShapeDesc::Capsule {
                    half_height,
                    radius,
                }) => json!({"kind": "capsule", "half_height": half_height, "radius": radius}),
                Some(ShapeDesc::Cylinder {
                    half_height,
                    radius,
                }) => json!({"kind": "cylinder", "half_height": half_height, "radius": radius}),
                None => return Ok(None),
            }
        }
        PATH_BLOB => path_json(&path_from_bytes(bytes).map_err(|_| invalid())?),
        _ => return Err(unknown()),
    })))
}

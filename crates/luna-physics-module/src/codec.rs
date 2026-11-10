//! `luna.physics.codec.v1`: the scene-file codec of the shape and path blobs, registered with
//! `luna.scene.codec.v1` so a scene writes a shape as `{"kind": "box", "half_extents": [..]}`.

use luna_app::{ApiCall, CapError, ModuleContext, ModuleError};
use luna_ecs::BlobId;
use luna_scene::{BlobRef, CodecName, DECODE, JSON_BLOB, codec_api};
use serde_json::{Value, json};

use crate::joint::{PATH_BLOB, path_bytes, path_from_bytes, path_from_json, path_json};
use crate::{SHAPE_BLOB, ShapeDesc, shape_bytes, shape_from_bytes};

/// The name of the codec table.
pub const CODEC: &str = "luna.physics.codec.v1";

/// Provides the codec table and registers it for both blobs.
pub(crate) fn provide(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.provide_api(include_str!("../api/luna.physics.codec.v1.luna"), codec)?;
    let registry = ctx.api(codec_api::NAME)?;
    let world = ctx.world();
    let codec = world.intern(CODEC).0;
    for blob in [SHAPE_BLOB, PATH_BLOB] {
        let name = CodecName {
            blob: world.intern(blob).0,
            codec,
        };
        codec_api::register(&registry, &mut *world, &name).map_err(|s| {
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
    ) = (call.input::<BlobRef>(), call.world.write())
    else {
        return invalid();
    };
    let (blob, json) = (BlobId(blob), w.register_blob(JSON_BLOB));
    let name = w.blob_name(blob).unwrap_or_default().to_string();
    let done = if entry == DECODE {
        let text = w.blob(e, json).unwrap_or_default();
        serde_json::from_slice::<Value>(text)
            .map_err(|_| invalid())
            .and_then(|v| decode(&name, &v))
            .map(|bytes| w.set_blob(e, blob, bytes))
    } else {
        encode(&name, w.blob(e, blob).unwrap_or_default())
            .map(|v| w.set_blob(e, json, shortest(v).to_string().into_bytes()))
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

/// `v` with every float written as the shortest decimal of its `f32`, so `0.2` stays `0.2`.
fn shortest(v: Value) -> Value {
    match v {
        Value::Number(n) if n.is_f64() => {
            let x = n.as_f64().unwrap() as f32;
            json!(x.to_string().parse::<f64>().unwrap())
        }
        Value::Array(a) => a.into_iter().map(shortest).collect(),
        Value::Object(o) => o.into_iter().map(|(k, v)| (k, shortest(v))).collect(),
        v => v,
    }
}

fn encode(blob: &str, bytes: &[u8]) -> Coded<Value> {
    match blob {
        SHAPE_BLOB => {
            let shape = shape_from_bytes(bytes).map_err(|_| invalid())?;
            Ok(match ShapeDesc::of(&shape) {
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
                None => json!(bytes),
            })
        }
        PATH_BLOB => Ok(path_json(&path_from_bytes(bytes).map_err(|_| invalid())?)),
        _ => Err(unknown()),
    }
}

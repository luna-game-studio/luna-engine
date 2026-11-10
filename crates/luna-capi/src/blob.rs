//! Blobs: variable-size bytes an entity holds under a registered name.

use std::ffi::c_char;

use luna_ecs::{BlobId, Entity, Registry};

use crate::module::in_open_module;
use crate::*;

fn live(registry: &Registry, bits: u64) -> Res<Entity> {
    match Entity::from_bits(bits) {
        Some(e) if registry.contains(e) => Ok(e),
        _ => err(LUNA_ERR_NOT_FOUND, format!("entity {bits} does not exist")),
    }
}

/// Registers a blob name, or finds it if it is registered.
///
/// # Safety
/// `app` must be a live App; `name` must point to `len` bytes; `out_id` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_blob_register(
    app: *mut LunaApp,
    name: *const c_char,
    len: usize,
    out_id: *mut u32,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let name = text(name, len, "name")?;
        put(
            out_id,
            in_open_module(app, |w| w.register_blob(name)).0,
            "out_id",
        )
    })
}

/// Points `out_ptr` at the bytes of the entity's blob (`out_len` is their length). Fails with
/// `LUNA_ERR_NOT_FOUND` if the entity holds no such blob. The pointer stays valid until the
/// blob is set again or the entity is despawned.
///
/// # Safety
/// `app` must be a live App; `out_ptr` and `out_len` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_blob_get(
    app: *mut LunaApp,
    entity: u64,
    blob: u32,
    out_ptr: *mut *const u8,
    out_len: *mut usize,
) -> LunaStatus {
    guard(|| {
        let registry = &self::app(app)?.registry;
        let e = live(registry, entity)?;
        let Some(b) = registry.blob(e, BlobId(blob)) else {
            return err(
                LUNA_ERR_NOT_FOUND,
                format!("entity {entity} holds no blob {blob}"),
            );
        };
        put(out_ptr, b.as_ptr(), "out_ptr")?;
        put(out_len, b.len(), "out_len")
    })
}

/// Gives the entity `len` bytes as blob `blob`, replacing what it held.
///
/// # Safety
/// `app` must be a live App; `data` must point to `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_blob_set(
    app: *mut LunaApp,
    entity: u64,
    blob: u32,
    data: *const u8,
    len: usize,
) -> LunaStatus {
    guard(|| {
        let registry = &mut self::app(app)?.registry;
        let e = live(registry, entity)?;
        let bytes = bytes(data, len, "data")?;
        if !registry.set_blob(e, BlobId(blob), bytes) {
            return err(
                LUNA_ERR_NOT_FOUND,
                format!("blob id {blob} is not registered"),
            );
        }
        Ok(())
    })
}

//! Registry snapshots: the whole Registry as bytes, restored exactly or loaded as new entities.

use crate::*;

/// Saves the Registry into `out` (release it with `luna_buf_free`): descriptors, symbols,
/// singletons, entity ids, components not flagged transient, blobs and, with `channels`, the
/// events channels keep.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_registry_snapshot(
    app: *mut LunaApp,
    channels: bool,
    out: *mut LunaBuf,
) -> LunaStatus {
    guard(|| {
        let registry = &self::app(app)?.registry;
        put_buf(out, registry.snapshot(channels))
    })
}

/// Restores a snapshot made by `luna_registry_snapshot`. Without `remap` the Registry's entities,
/// blobs, symbols and singletons are replaced and entity ids are kept; with `remap` the
/// snapshot's entities are added as new entities and their entity fields rewritten.
/// `LUNA_ERR_INVALID` for bytes that are not a snapshot; nothing changes then.
///
/// # Safety
/// `app` must be a live App; `data` must point to `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_registry_restore(
    app: *mut LunaApp,
    data: *const u8,
    len: usize,
    remap: bool,
) -> LunaStatus {
    guard(|| {
        let registry = &mut self::app(app)?.registry;
        let bytes = bytes(data, len, "data")?;
        if remap {
            registry.load_remapped(bytes)?;
        } else {
            registry.restore(bytes)?;
        }
        Ok(())
    })
}

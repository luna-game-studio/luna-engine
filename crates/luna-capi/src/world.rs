//! World snapshots: the whole World as bytes, restored exactly or loaded as new entities.

use crate::*;

/// Saves the World into `out` (release it with `luna_buf_free`): descriptors, symbols,
/// singletons, entity ids, components not flagged transient, blobs and, with `channels`, the
/// events channels keep.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_world_snapshot(
    app: *mut LunaApp,
    channels: bool,
    out: *mut LunaBuf,
) -> LunaStatus {
    guard(|| {
        let world = &self::app(app)?.world;
        put_buf(out, world.snapshot(channels))
    })
}

/// Restores a snapshot made by `luna_world_snapshot`. Without `remap` the World's entities,
/// blobs, symbols and singletons are replaced and entity ids are kept; with `remap` the
/// snapshot's entities are added as new entities and their entity fields rewritten.
/// `LUNA_ERR_INVALID` for bytes that are not a snapshot; nothing changes then.
///
/// # Safety
/// `app` must be a live App; `data` must point to `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_world_restore(
    app: *mut LunaApp,
    data: *const u8,
    len: usize,
    remap: bool,
) -> LunaStatus {
    guard(|| {
        let world = &mut self::app(app)?.world;
        let bytes = bytes(data, len, "data")?;
        if remap {
            world.load_remapped(bytes)?;
        } else {
            world.restore(bytes)?;
        }
        Ok(())
    })
}

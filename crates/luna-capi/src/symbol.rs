//! Symbols (interned names) and singleton entities (entities registered under a name).

use std::ffi::c_char;

use luna_ecs::Symbol;

use crate::*;

/// The symbol id of `name`, interned if it is new. Ids follow first-interned order; a dotted
/// name's parent (`status` for `status.burning`) is interned before it.
///
/// # Safety
/// `app` must be a live App; `name` must point to `len` bytes; `out_id` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_symbol_intern(
    app: *mut LunaApp,
    name: *const c_char,
    len: usize,
    out_id: *mut u32,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let name = text(name, len, "name")?;
        put(out_id, app.registry.intern(name).0, "out_id")
    })
}

/// Writes the name of symbol `id` into `out`; `LUNA_ERR_NOT_FOUND` for an unknown id.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_symbol_name(
    app: *mut LunaApp,
    id: u32,
    out: *mut LunaBuf,
) -> LunaStatus {
    guard(|| {
        let registry = &self::app(app)?.registry;
        match registry.symbol_name(Symbol(id)) {
            Some(n) => put_buf(out, n),
            None => err(LUNA_ERR_NOT_FOUND, format!("symbol {id} does not exist")),
        }
    })
}

/// The singleton entity named `name` (usually a module name), created if there is none.
///
/// # Safety
/// `app` must be a live App; `name` must point to `len` bytes; `out_entity` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_singleton_get(
    app: *mut LunaApp,
    name: *const c_char,
    len: usize,
    out_entity: *mut u64,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let name = text(name, len, "name")?;
        put(
            out_entity,
            app.registry.singleton(name).to_bits(),
            "out_entity",
        )
    })
}

//! API tables: per-frame calls into the modules that provide them.

use luna_app::ApiRegistry;

use crate::*;

/// Calls entry `entry` of the API table named `api` (`api_len` bytes of UTF-8), served by its
/// enabled provider with the whole Registry. `input_len` must be the entry's input size and
/// `output_cap` at least its output size (`LUNA_ERR_INVALID`); the output goes to the first
/// bytes of `output`. `LUNA_ERR_NOT_FOUND` if no module provides the table or it has no such
/// entry; otherwise the provider's status.
///
/// # Safety
/// `app` must be a live App; `api`, `input` and `output` must point to `api_len`, `input_len`
/// and `output_cap` bytes (`output` writable).
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn luna_api_call(
    app: *mut LunaApp,
    api: *const c_char,
    api_len: usize,
    entry: u32,
    input: *const u8,
    input_len: usize,
    output: *mut u8,
    output_cap: usize,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let name = text(api, api_len, "api")?;
        let input = bytes(input, input_len, "input")?;
        if output.is_null() && output_cap > 0 {
            return err(LUNA_ERR_INVALID, "`output` is null");
        }
        let output: &mut [u8] = if output_cap == 0 {
            &mut []
        } else {
            // SAFETY: the caller guarantees `output_cap` writable bytes at `output`.
            unsafe { std::slice::from_raw_parts_mut(output, output_cap) }
        };
        let Some(handle) = app.api(name) else {
            return err(
                LUNA_ERR_NOT_FOUND,
                format!("no module provides API `{name}`"),
            );
        };
        match handle.call_raw(
            entry,
            ApiRegistry::Exclusive(&mut app.registry),
            input,
            output,
        ) {
            s if s < 0 => err(s, format!("API `{name}` entry {entry} failed")),
            _ => Ok(()),
        }
    })
}

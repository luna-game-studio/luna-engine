//! The platform functions under their names before they took the `luna_platform_` prefix.

use std::ffi::c_char;

use crate::*;

/// Deprecated: use `luna_platform_clipboard_get`.
///
/// # Safety
/// As `luna_platform_clipboard_get`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_clipboard_get(
    app: *mut LunaApp,
    primary: u32,
    out: *mut LunaBuf,
) -> LunaStatus {
    unsafe { luna_platform_clipboard_get(app, primary, out) }
}

/// Deprecated: use `luna_platform_clipboard_set`.
///
/// # Safety
/// As `luna_platform_clipboard_set`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_clipboard_set(
    app: *mut LunaApp,
    primary: u32,
    text: *const c_char,
    len: usize,
) -> LunaStatus {
    unsafe { luna_platform_clipboard_set(app, primary, text, len) }
}

/// Deprecated: use `luna_platform_cursor_set_shape`.
///
/// # Safety
/// As `luna_platform_cursor_set_shape`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_cursor_set_shape(app: *mut LunaApp, shape: u32) -> LunaStatus {
    unsafe { luna_platform_cursor_set_shape(app, shape) }
}

/// Deprecated: use `luna_platform_cursor_set_image`.
///
/// # Safety
/// As `luna_platform_cursor_set_image`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_cursor_set_image(
    app: *mut LunaApp,
    rgba: *const u8,
    width: u32,
    height: u32,
    hotspot_x: u32,
    hotspot_y: u32,
) -> LunaStatus {
    unsafe { luna_platform_cursor_set_image(app, rgba, width, height, hotspot_x, hotspot_y) }
}

/// Deprecated: use `luna_platform_cursor_set_shape_image`.
///
/// # Safety
/// As `luna_platform_cursor_set_shape_image`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_cursor_set_shape_image(
    app: *mut LunaApp,
    shape: u32,
    rgba: *const u8,
    width: u32,
    height: u32,
    hotspot_x: u32,
    hotspot_y: u32,
) -> LunaStatus {
    unsafe {
        luna_platform_cursor_set_shape_image(app, shape, rgba, width, height, hotspot_x, hotspot_y)
    }
}

/// Deprecated: use `luna_platform_clipboard_get_image`.
///
/// # Safety
/// As `luna_platform_clipboard_get_image`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_clipboard_get_image(
    app: *mut LunaApp,
    out: *mut LunaBuf,
    width: *mut u32,
    height: *mut u32,
) -> LunaStatus {
    unsafe { luna_platform_clipboard_get_image(app, out, width, height) }
}

/// Deprecated: use `luna_platform_clipboard_set_image`.
///
/// # Safety
/// As `luna_platform_clipboard_set_image`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_clipboard_set_image(
    app: *mut LunaApp,
    rgba: *const u8,
    width: u32,
    height: u32,
) -> LunaStatus {
    unsafe { luna_platform_clipboard_set_image(app, rgba, width, height) }
}

/// Deprecated: use `luna_platform_open_uri`.
///
/// # Safety
/// As `luna_platform_open_uri`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_open_uri(
    app: *mut LunaApp,
    uri: *const c_char,
    len: usize,
) -> LunaStatus {
    unsafe { luna_platform_open_uri(app, uri, len) }
}

/// Deprecated: use `luna_platform_dropped_file_read`.
///
/// # Safety
/// As `luna_platform_dropped_file_read`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_dropped_file_read(
    app: *mut LunaApp,
    path: *const c_char,
    len: usize,
    out: *mut LunaBuf,
) -> LunaStatus {
    unsafe { luna_platform_dropped_file_read(app, path, len, out) }
}

/// Deprecated: use `luna_platform_ime_set_surrounding`.
///
/// # Safety
/// As `luna_platform_ime_set_surrounding`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_ime_set_surrounding(
    app: *mut LunaApp,
    text: *const c_char,
    len: usize,
    cursor: usize,
    anchor: usize,
) -> LunaStatus {
    unsafe { luna_platform_ime_set_surrounding(app, text, len, cursor, anchor) }
}

/// Deprecated: use `luna_platform_ime_enable`.
///
/// # Safety
/// As `luna_platform_ime_enable`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_ime_enable(
    app: *mut LunaApp,
    purpose: u32,
    area: *const LunaRect,
) -> LunaStatus {
    unsafe { luna_platform_ime_enable(app, purpose, area) }
}

/// Deprecated: use `luna_platform_ime_update`.
///
/// # Safety
/// As `luna_platform_ime_update`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_ime_update(app: *mut LunaApp, area: *const LunaRect) -> LunaStatus {
    unsafe { luna_platform_ime_update(app, area) }
}

/// Deprecated: use `luna_platform_ime_disable`.
///
/// # Safety
/// As `luna_platform_ime_disable`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_ime_disable(app: *mut LunaApp) -> LunaStatus {
    unsafe { luna_platform_ime_disable(app) }
}

/// Deprecated: use `luna_platform_virtual_keyboard_show`.
///
/// # Safety
/// As `luna_platform_virtual_keyboard_show`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_virtual_keyboard_show(app: *mut LunaApp, purpose: u32) -> LunaStatus {
    unsafe { luna_platform_virtual_keyboard_show(app, purpose) }
}

/// Deprecated: use `luna_platform_virtual_keyboard_hide`.
///
/// # Safety
/// As `luna_platform_virtual_keyboard_hide`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_virtual_keyboard_hide(app: *mut LunaApp) -> LunaStatus {
    unsafe { luna_platform_virtual_keyboard_hide(app) }
}

/// Deprecated: use `luna_platform_input_simulate`.
///
/// # Safety
/// As `luna_platform_input_simulate`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_input_simulate(
    app: *mut LunaApp,
    json: *const c_char,
    len: usize,
) -> LunaStatus {
    unsafe { luna_platform_input_simulate(app, json, len) }
}

/// Deprecated: use `luna_platform_actions_set`.
///
/// # Safety
/// As `luna_platform_actions_set`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_actions_set(
    app: *mut LunaApp,
    json: *const c_char,
    len: usize,
) -> LunaStatus {
    unsafe { luna_platform_actions_set(app, json, len) }
}

/// Deprecated: use `luna_platform_action_state`.
///
/// # Safety
/// As `luna_platform_action_state`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_action_state(
    app: *mut LunaApp,
    name: *const c_char,
    len: usize,
    out: *mut LunaActionState,
) -> LunaStatus {
    unsafe { luna_platform_action_state(app, name, len, out) }
}

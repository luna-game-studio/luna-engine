//! Platform services (`luna.platform`): clipboard, cursor, IME, virtual keyboard, input actions,
//! simulated input and a headless frame step.

use std::ffi::c_char;
use std::time::Duration;

use luna::luna_platform::{
    Cursor, CursorImage, CursorShape, ImeArea, ImeRequest, ImeSurrounding, Instant, RgbaImage,
    TextPurpose, Time,
};
use luna::luna_platform_module::{Action, action};
use luna::{PlatformFrame, PlatformModule, Services};

use crate::*;

/// Cursor shapes for `luna_platform_cursor_set_shape`, in Godot's order.
pub const LUNA_CURSOR_ARROW: u32 = 0;
pub const LUNA_CURSOR_IBEAM: u32 = 1;
pub const LUNA_CURSOR_POINTING_HAND: u32 = 2;
pub const LUNA_CURSOR_CROSS: u32 = 3;
pub const LUNA_CURSOR_WAIT: u32 = 4;
pub const LUNA_CURSOR_BUSY: u32 = 5;
pub const LUNA_CURSOR_DRAG: u32 = 6;
pub const LUNA_CURSOR_CAN_DROP: u32 = 7;
pub const LUNA_CURSOR_FORBIDDEN: u32 = 8;
pub const LUNA_CURSOR_VSIZE: u32 = 9;
pub const LUNA_CURSOR_HSIZE: u32 = 10;
pub const LUNA_CURSOR_BDIAGSIZE: u32 = 11;
pub const LUNA_CURSOR_FDIAGSIZE: u32 = 12;
pub const LUNA_CURSOR_MOVE: u32 = 13;
pub const LUNA_CURSOR_VSPLIT: u32 = 14;
pub const LUNA_CURSOR_HSPLIT: u32 = 15;
pub const LUNA_CURSOR_HELP: u32 = 16;

/// What a text field expects, for the IME and the virtual keyboard.
pub const LUNA_TEXT_PURPOSE_TEXT: u32 = 0;
pub const LUNA_TEXT_PURPOSE_MULTILINE: u32 = 1;
pub const LUNA_TEXT_PURPOSE_NUMBER: u32 = 2;
pub const LUNA_TEXT_PURPOSE_DECIMAL: u32 = 3;
pub const LUNA_TEXT_PURPOSE_PHONE: u32 = 4;
pub const LUNA_TEXT_PURPOSE_EMAIL: u32 = 5;
pub const LUNA_TEXT_PURPOSE_PASSWORD: u32 = 6;
pub const LUNA_TEXT_PURPOSE_URL: u32 = 7;

/// A rectangle in physical pixels from the window's top-left corner.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LunaRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// An input action this frame; flags are 0 or 1, `strength` from 0 to 1.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LunaActionState {
    pub pressed: u32,
    pub just_pressed: u32,
    pub just_released: u32,
    pub strength: f32,
}

fn services(app: &mut luna_app::App) -> Res<Services> {
    match luna::luna_platform_module::services(&app.registry) {
        Some(s) => Ok(s),
        None => err(LUNA_ERR_FAILED, "luna.platform is not added"),
    }
}

fn purpose(p: u32) -> Res<TextPurpose> {
    match TextPurpose::ALL.get(p as usize) {
        Some(p) => Ok(*p),
        None => err(
            LUNA_ERR_INVALID,
            format!("{p} is not a LUNA_TEXT_PURPOSE_*"),
        ),
    }
}

fn area(rect: *const LunaRect) -> Res<ImeArea> {
    // SAFETY: the caller passes a valid pointer or null.
    let Some(r) = (unsafe { rect.as_ref() }) else {
        return err(LUNA_ERR_INVALID, "`area` is null");
    };
    Ok(ImeArea {
        x: r.x,
        y: r.y,
        width: r.width,
        height: r.height,
    })
}

/// Adds the `luna.platform` module (or re-enables it): platform capabilities, in-memory services
/// and the `ui_*` input actions.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_add_module(app: *mut LunaApp) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        if app.module("luna.platform").is_some() {
            return Ok(app.enable_module("luna.platform")?);
        }
        Ok(app.add_module(PlatformModule)?)
    })
}

/// Runs one frame `dt` seconds after the last without a window: hands the advanced frame clock to
/// `luna.platform`, which applies simulated input and updates the input actions, and runs the
/// schedule.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_step(app: *mut LunaApp, dt: f32) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        if !(dt.is_finite() && dt >= 0.0) {
            return err(LUNA_ERR_INVALID, "`dt` must be a non-negative number");
        }
        // The clock continues from the last frame `luna.platform` published.
        let mut time = Time::new(Instant::now());
        let core = app.registry.find_singleton(luna_app::CORE);
        if let Some(c) = core.and_then(|c| app.registry.get::<luna_ecs::Time>(c)) {
            time.elapsed = Duration::from_secs_f64(c.elapsed);
            time.frame = c.frame;
        }
        time.delta = Duration::from_secs_f32(dt);
        time.elapsed += time.delta;
        time.frame += 1;
        luna::step(
            app,
            PlatformFrame {
                events: Vec::new(),
                time,
            },
        );
        Ok(())
    })
}

/// Writes the clipboard's text (`primary` 1: the Linux primary selection) to `out`.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_clipboard_get(
    app: *mut LunaApp,
    primary: u32,
    out: *mut LunaBuf,
) -> LunaStatus {
    guard(|| {
        let services = services(self::app(app)?)?;
        let text = if primary != 0 {
            services.primary()
        } else {
            services.clipboard()
        };
        put_buf(out, text)
    })
}

/// Puts UTF-8 text on the clipboard (`primary` 1: the Linux primary selection).
///
/// # Safety
/// `app` must be a live App; `text` must point to `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_clipboard_set(
    app: *mut LunaApp,
    primary: u32,
    text: *const c_char,
    len: usize,
) -> LunaStatus {
    guard(|| {
        let services = services(self::app(app)?)?;
        let text = self::text(text, len, "text")?;
        if primary != 0 {
            services.set_primary(text);
        } else {
            services.set_clipboard(text);
        }
        Ok(())
    })
}

/// Shows a `LUNA_CURSOR_*` shape over the window.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_cursor_set_shape(
    app: *mut LunaApp,
    shape: u32,
) -> LunaStatus {
    guard(|| {
        let services = services(self::app(app)?)?;
        services
            .set_cursor(Cursor::Shape(self::shape(shape)?))
            .or_else(|e| err(LUNA_ERR_INVALID, e))
    })
}

/// Shows a `width` x `height` RGBA8 picture as the cursor, pointing with pixel
/// (`hotspot_x`, `hotspot_y`).
///
/// # Safety
/// `app` must be a live App; `rgba` must point to `width * height * 4` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_cursor_set_image(
    app: *mut LunaApp,
    rgba: *const u8,
    width: u32,
    height: u32,
    hotspot_x: u32,
    hotspot_y: u32,
) -> LunaStatus {
    guard(|| {
        let services = services(self::app(app)?)?;
        let image = cursor_picture(rgba, width, height, hotspot_x, hotspot_y)?;
        services
            .set_cursor(Cursor::Image(image))
            .or_else(|e| err(LUNA_ERR_INVALID, e))
    })
}

fn shape(shape: u32) -> Res<CursorShape> {
    match CursorShape::ALL.get(shape as usize) {
        Some(s) => Ok(*s),
        None => err(LUNA_ERR_INVALID, format!("{shape} is not a LUNA_CURSOR_*")),
    }
}

fn cursor_picture(
    rgba: *const u8,
    width: u32,
    height: u32,
    hotspot_x: u32,
    hotspot_y: u32,
) -> Res<CursorImage> {
    let size = |v: u32| u16::try_from(v).or_else(|_| err(LUNA_ERR_INVALID, "cursor too large"));
    let (w, h) = (size(width)?, size(height)?);
    Ok(CursorImage {
        width: w,
        height: h,
        rgba: bytes(rgba, w as usize * h as usize * 4, "rgba")?.to_vec(),
        hotspot: (size(hotspot_x)?, size(hotspot_y)?),
    })
}

/// Shows a `width` x `height` RGBA8 picture wherever the `LUNA_CURSOR_*` `shape` is asked for,
/// pointing with pixel (`hotspot_x`, `hotspot_y`); a null `rgba` restores the system cursor.
///
/// # Safety
/// `app` must be a live App; `rgba` must be null or point to `width * height * 4` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_cursor_set_shape_image(
    app: *mut LunaApp,
    shape: u32,
    rgba: *const u8,
    width: u32,
    height: u32,
    hotspot_x: u32,
    hotspot_y: u32,
) -> LunaStatus {
    guard(|| {
        let services = services(self::app(app)?)?;
        let shape = self::shape(shape)?;
        let image = match rgba.is_null() {
            true => None,
            false => Some(cursor_picture(rgba, width, height, hotspot_x, hotspot_y)?),
        };
        services
            .set_cursor_image(shape, image)
            .or_else(|e| err(LUNA_ERR_INVALID, e))
    })
}

/// Writes the clipboard's RGBA8 picture to `out` and its size to `width` and `height`; all
/// empty and 0 when the clipboard holds no picture.
///
/// # Safety
/// `app` must be a live App; `out`, `width` and `height` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_clipboard_get_image(
    app: *mut LunaApp,
    out: *mut LunaBuf,
    width: *mut u32,
    height: *mut u32,
) -> LunaStatus {
    guard(|| {
        let services = services(self::app(app)?)?;
        non_null(width, "width")?;
        non_null(height, "height")?;
        let image = services.clipboard_image().unwrap_or(RgbaImage {
            width: 0,
            height: 0,
            rgba: Vec::new(),
        });
        put_buf(out, image.rgba)?;
        put(width, image.width, "width")?;
        put(height, image.height, "height")
    })
}

/// Puts a `width` x `height` RGBA8 picture on the clipboard, replacing its text.
///
/// # Safety
/// `app` must be a live App; `rgba` must point to `width * height * 4` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_clipboard_set_image(
    app: *mut LunaApp,
    rgba: *const u8,
    width: u32,
    height: u32,
) -> LunaStatus {
    guard(|| {
        let services = services(self::app(app)?)?;
        let len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .map_or_else(|| err(LUNA_ERR_INVALID, "image too large"), Ok)?;
        let image = RgbaImage {
            width,
            height,
            rgba: bytes(rgba, len, "rgba")?.to_vec(),
        };
        services
            .set_clipboard_image(image)
            .or_else(|e| err(LUNA_ERR_INVALID, e))
    })
}

/// Opens a URI (`https:`, `mailto:`, `file:` ...) with the system's handler.
///
/// # Safety
/// `app` must be a live App; `uri` must point to `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_open_uri(
    app: *mut LunaApp,
    uri: *const c_char,
    len: usize,
) -> LunaStatus {
    guard(|| {
        let services = services(self::app(app)?)?;
        let uri = text(uri, len, "uri")?;
        services.open_uri(uri).or_else(|e| err(LUNA_ERR_INVALID, e))
    })
}

/// Writes the bytes of a file dropped onto the window (a name from a `files_dropped` event) to
/// `out`; `LUNA_ERR_NOT_FOUND` for files that were not dropped or cannot be read.
///
/// # Safety
/// `app` must be a live App; `path` must point to `len` bytes; `out` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_dropped_file_read(
    app: *mut LunaApp,
    path: *const c_char,
    len: usize,
    out: *mut LunaBuf,
) -> LunaStatus {
    guard(|| {
        let services = services(self::app(app)?)?;
        let path = text(path, len, "path")?;
        match services.dropped_file(path) {
            Some(bytes) => put_buf(out, bytes),
            None => err(LUNA_ERR_NOT_FOUND, format!("no dropped file {path}")),
        }
    })
}

/// Tells the IME the `len` bytes of UTF-8 text around the caret, with the selection from byte
/// `anchor` to byte `cursor` (equal for a caret). Fails while the IME is off.
///
/// # Safety
/// `app` must be a live App; `text` must point to `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_ime_set_surrounding(
    app: *mut LunaApp,
    text: *const c_char,
    len: usize,
    cursor: usize,
    anchor: usize,
) -> LunaStatus {
    guard(|| {
        let services = services(self::app(app)?)?;
        let text = self::text(text, len, "text")?.to_owned();
        if services.ime().is_none() {
            return err(LUNA_ERR_FAILED, "the IME is not enabled");
        }
        let surrounding = ImeSurrounding {
            text,
            cursor,
            anchor,
        };
        services
            .set_ime_surrounding(surrounding)
            .or_else(|e| err(LUNA_ERR_INVALID, e))
    })
}

/// A text field took focus: turns the IME on for a `LUNA_TEXT_PURPOSE_*` with the caret at `area`.
///
/// # Safety
/// `app` must be a live App and `area` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_ime_enable(
    app: *mut LunaApp,
    purpose: u32,
    area: *const LunaRect,
) -> LunaStatus {
    guard(|| {
        let services = services(self::app(app)?)?;
        let request = ImeRequest::Enable {
            purpose: self::purpose(purpose)?,
            area: self::area(area)?,
        };
        services.request_ime(request);
        Ok(())
    })
}

/// The caret moved to `area`. Fails while the IME is off.
///
/// # Safety
/// `app` must be a live App and `area` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_ime_update(
    app: *mut LunaApp,
    area: *const LunaRect,
) -> LunaStatus {
    guard(|| {
        let services = services(self::app(app)?)?;
        let area = self::area(area)?;
        match services.request_ime(ImeRequest::Update { area }) {
            true => Ok(()),
            false => err(LUNA_ERR_FAILED, "the IME is not enabled"),
        }
    })
}

/// The text field lost focus: turns the IME off.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_ime_disable(app: *mut LunaApp) -> LunaStatus {
    guard(|| {
        services(self::app(app)?)?.request_ime(ImeRequest::Disable);
        Ok(())
    })
}

/// Shows the on-screen keyboard for a `LUNA_TEXT_PURPOSE_*` (mobile browsers; elsewhere nothing).
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_virtual_keyboard_show(
    app: *mut LunaApp,
    purpose: u32,
) -> LunaStatus {
    guard(|| {
        let services = services(self::app(app)?)?;
        services.show_virtual_keyboard(self::purpose(purpose)?);
        Ok(())
    })
}

/// Hides the on-screen keyboard.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_virtual_keyboard_hide(app: *mut LunaApp) -> LunaStatus {
    guard(|| {
        services(self::app(app)?)?.hide_virtual_keyboard();
        Ok(())
    })
}

/// Queues input events for the next frame; `json` is `{"events": [...]}` as for the
/// `platform.input.simulate` capability.
///
/// # Safety
/// `app` must be a live App; `json` must point to `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_input_simulate(
    app: *mut LunaApp,
    json: *const c_char,
    len: usize,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        services(app)?;
        app.invoke("platform.input.simulate", json_arg(json, len, "json")?)?;
        Ok(())
    })
}

/// Adds, replaces or removes input actions. `json` is `{actions, set, reset}`: `actions` maps
/// names to `{bindings, deadzone}` (deadzone defaults to 0.2) or to null to remove the action;
/// new actions join the action set `set` (default `gameplay`); `reset: true` first restores the
/// built-in `ui` and `gameplay` sets.
///
/// # Safety
/// `app` must be a live App; `json` must point to `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_actions_set(
    app: *mut LunaApp,
    json: *const c_char,
    len: usize,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        services(app)?;
        let args = json_arg(json, len, "json")?;
        luna::luna_platform_module::set_actions(&mut app.registry, &args)?;
        Ok(())
    })
}

/// Writes the state of the named input action this frame to `out` (all zero for unknown names).
///
/// # Safety
/// `app` must be a live App; `name` must point to `len` bytes; `out` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_platform_action_state(
    app: *mut LunaApp,
    name: *const c_char,
    len: usize,
    out: *mut LunaActionState,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let name = text(name, len, "name")?;
        if app.registry.component_id::<Action>().is_none() {
            return err(LUNA_ERR_FAILED, "luna.platform is not added");
        }
        let s = action(&mut app.registry, name)
            .and_then(|e| app.registry.get::<Action>(e).copied())
            .unwrap_or_default();
        let state = LunaActionState {
            pressed: s.pressed,
            just_pressed: s.just_pressed,
            just_released: s.just_released,
            strength: s.strength,
        };
        put(out, state, "out")
    })
}

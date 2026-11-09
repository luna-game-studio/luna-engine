//! C API over `luna-app`: `extern "C"` `luna_*` functions that never unwind and return a
//! [`LunaStatus`]. The header `include/luna.h` is generated from this crate by cbindgen.

use std::cell::RefCell;
use std::ffi::c_char;
use std::panic::{AssertUnwindSafe, catch_unwind};

use luna_app::{App, CapError, ModuleError};
use serde_json::{Value, json};

mod agent_link;
mod api;
mod blob;
mod ecs;
mod events;
mod module;
mod physics;
mod physics_objects;
mod platform;
mod platform_legacy;
mod symbol;
mod ui;
mod world;

pub use agent_link::*;
pub use api::*;
pub use blob::*;
pub use ecs::*;
pub use events::*;
pub use module::*;
pub use physics::*;
pub use physics_objects::*;
pub use platform::*;
pub use platform_legacy::*;
pub use symbol::*;
pub use ui::*;
pub use world::*;

/// `0` is success, negative values are errors; `luna_last_error` has the message. The same
/// table as hot modules' host functions and agents' capability errors.
pub type LunaStatus = i32;
pub const LUNA_OK: LunaStatus = 0;
/// Bad argument: null pointer, bad UTF-8 or JSON, wrong size, unknown constant.
pub const LUNA_ERR_INVALID: LunaStatus = -1;
/// The entity, component, channel, blob, module, API or capability does not exist.
pub const LUNA_ERR_NOT_FOUND: LunaStatus = -2;
/// Not allowed in this thread class or stage.
pub const LUNA_ERR_WRONG_PHASE: LunaStatus = -3;
/// Not granted, or a write to an output or managed component.
pub const LUNA_ERR_DENIED: LunaStatus = -4;
/// Layout mismatch, access conflict, duplicate id, ordering cycle.
pub const LUNA_ERR_CONFLICT: LunaStatus = -5;
/// Capacity, fuel, memory or a bound reached.
pub const LUNA_ERR_LIMIT: LunaStatus = -6;
/// The operation failed for another reason.
pub const LUNA_ERR_FAILED: LunaStatus = -7;
/// A bug inside the library or a callback; the call was aborted.
pub const LUNA_ERR_PANIC: LunaStatus = -8;

/// A running game. Created by `luna_app_create`, used from one thread at a time.
pub struct LunaApp {
    _opaque: [u8; 0],
}

/// Bytes owned by the library; release with `luna_buf_free`. `ptr` is followed by a NUL byte
/// not counted in `len`, so text can be used as a C string.
#[repr(C)]
#[derive(Debug)]
pub struct LunaBuf {
    pub ptr: *mut u8,
    pub len: usize,
}

impl Default for LunaBuf {
    fn default() -> Self {
        LunaBuf {
            ptr: std::ptr::null_mut(),
            len: 0,
        }
    }
}

impl LunaBuf {
    fn new(bytes: impl Into<Vec<u8>>) -> Self {
        let mut v = bytes.into();
        let len = v.len();
        v.push(0);
        LunaBuf {
            ptr: Box::into_raw(v.into_boxed_slice()) as *mut u8,
            len,
        }
    }
}

pub(crate) struct Error(LunaStatus, String);

pub(crate) type Res<T = ()> = Result<T, Error>;

pub(crate) fn err<T>(code: LunaStatus, msg: impl Into<String>) -> Res<T> {
    Err(Error(code, msg.into()))
}

impl From<ModuleError> for Error {
    fn from(e: ModuleError) -> Self {
        CapError::from(e).into()
    }
}

impl From<CapError> for Error {
    fn from(e: CapError) -> Self {
        Error(e.status(), e.to_string())
    }
}

impl From<luna_ecs::EcsError> for Error {
    fn from(e: luna_ecs::EcsError) -> Self {
        let e = CapError::from(e);
        Error(e.status(), e.message())
    }
}

thread_local! {
    static LAST_ERROR: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Runs an API body: clears the thread's last error, catches panics and turns errors into a
/// status plus the thread's last error.
pub(crate) fn guard(f: impl FnOnce() -> Res) -> LunaStatus {
    LAST_ERROR.with(|e| e.borrow_mut().clear());
    let (code, msg) = match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => return LUNA_OK,
        Ok(Err(Error(code, msg))) => (code, msg),
        Err(p) => {
            let msg = p
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| p.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            (LUNA_ERR_PANIC, format!("internal error: {msg}"))
        }
    };
    LAST_ERROR.with(|e| *e.borrow_mut() = msg);
    code
}

pub(crate) fn non_null<'a, T>(p: *mut T, what: &str) -> Res<&'a mut T> {
    // SAFETY: the caller passes a valid pointer or null, as the header documents.
    unsafe { p.as_mut() }.map_or_else(|| err(LUNA_ERR_INVALID, format!("`{what}` is null")), Ok)
}

pub(crate) fn app<'a>(p: *mut LunaApp) -> Res<&'a mut App> {
    non_null(p as *mut App, "app")
}

/// `len` bytes at `p`; null is allowed when `len` is 0.
pub(crate) fn bytes<'a>(p: *const u8, len: usize, what: &str) -> Res<&'a [u8]> {
    if len == 0 {
        return Ok(&[]);
    }
    if p.is_null() {
        return err(LUNA_ERR_INVALID, format!("`{what}` is null"));
    }
    // SAFETY: the caller guarantees `len` readable bytes at `p`.
    Ok(unsafe { std::slice::from_raw_parts(p, len) })
}

pub(crate) fn text<'a>(p: *const c_char, len: usize, what: &str) -> Res<&'a str> {
    std::str::from_utf8(bytes(p as *const u8, len, what)?)
        .or_else(|_| err(LUNA_ERR_INVALID, format!("`{what}` is not UTF-8")))
}

pub(crate) fn json_arg(p: *const c_char, len: usize, what: &str) -> Res<Value> {
    let s = text(p, len, what)?;
    if s.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(s).or_else(|e| err(LUNA_ERR_INVALID, format!("`{what}` is not JSON: {e}")))
}

pub(crate) fn put<T>(out: *mut T, v: T, what: &str) -> Res {
    *non_null(out, what)? = v;
    Ok(())
}

pub(crate) fn put_json(out: *mut LunaBuf, v: &Value) -> Res {
    put_buf(out, v.to_string())
}

/// Checks `out` before allocating so a null `out` leaks nothing.
pub(crate) fn put_buf(out: *mut LunaBuf, bytes: impl Into<Vec<u8>>) -> Res {
    *non_null(out, "out")? = LunaBuf::new(bytes);
    Ok(())
}

/// Writes the message of the calling thread's previous call into `out`: empty if it succeeded.
/// Every call clears the message when it starts, this one after reading it.
///
/// # Safety
/// `out` must be a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_last_error(out: *mut LunaBuf) -> LunaStatus {
    let msg = LAST_ERROR.with(|e| e.borrow().clone());
    guard(|| put_buf(out, msg))
}

/// Releases a buffer returned by the library and resets it to empty. Empty buffers are ignored.
///
/// # Safety
/// `buf` must be null or point to a buffer filled by this library and not freed since.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_buf_free(buf: *mut LunaBuf) -> LunaStatus {
    guard(|| {
        let Some(b) = (unsafe { buf.as_mut() }) else {
            return Ok(());
        };
        if !b.ptr.is_null() {
            // SAFETY: allocated by `LunaBuf::new` as a boxed slice of `len + 1` bytes.
            drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(b.ptr, b.len + 1)) });
        }
        *b = LunaBuf::default();
        Ok(())
    })
}

/// Creates an App with the core module enabled.
///
/// # Safety
/// `out` must be a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_app_create(out: *mut *mut LunaApp) -> LunaStatus {
    guard(|| {
        let out = non_null(out, "out")?;
        *out = Box::into_raw(Box::new(App::new())) as *mut LunaApp;
        Ok(())
    })
}

/// Destroys an App and everything it owns. Null is ignored.
///
/// # Safety
/// `app` must be null or come from `luna_app_create` and not be destroyed yet.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_app_destroy(app: *mut LunaApp) -> LunaStatus {
    guard(|| {
        if !app.is_null() {
            // SAFETY: created by `luna_app_create`.
            let app = unsafe { Box::from_raw(app as *mut App) };
            module::drop_state(&app);
            drop(app);
        }
        Ok(())
    })
}

/// Runs the schedule once.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_app_update(app: *mut LunaApp) -> LunaStatus {
    guard(|| {
        self::app(app)?.update();
        Ok(())
    })
}

type AddModule = unsafe extern "C" fn(*mut LunaApp) -> LunaStatus;

unsafe extern "C" fn add_scene(app: *mut LunaApp) -> LunaStatus {
    guard(|| {
        add_or_enable(self::app(app)?, luna_scene::SCENE, || {
            luna_scene::SceneModule
        })
    })
}

unsafe extern "C" fn add_logic(app: *mut LunaApp) -> LunaStatus {
    guard(|| {
        add_or_enable(self::app(app)?, luna::luna_logic::LOGIC, || {
            luna::luna_logic::LogicModule
        })
    })
}

unsafe extern "C" fn add_script(app: *mut LunaApp) -> LunaStatus {
    guard(|| {
        add_or_enable(self::app(app)?, luna::luna_script::MODULE, || {
            luna::luna_script::ScriptHost
        })
    })
}

unsafe extern "C" fn add_agent_link(app: *mut LunaApp) -> LunaStatus {
    unsafe { luna_agent_link_add_module(app, 0) }
}

/// The static modules `luna_app_add_module` adds by name.
const MODULES: [(&str, AddModule); 8] = [
    ("luna.scene", add_scene),
    ("luna.logic", add_logic),
    ("luna.platform", luna_platform_add_module),
    ("luna.physics", luna_physics_add_module),
    ("luna.physics_hair", luna_physics_hair_add_module),
    ("luna.ui", luna_ui_add_module),
    ("luna.script", add_script),
    ("luna.agent_link", add_agent_link),
];

fn add_or_enable<M: luna_app::Module>(app: &mut App, name: &str, make: impl FnOnce() -> M) -> Res {
    if app.module(name).is_some() {
        return Ok(app.enable_module(name)?);
    }
    Ok(app.add_module(make())?)
}

/// Adds and enables a module linked into the library by its name, or enables it again if it
/// was disabled: `luna.scene`, `luna.logic`, `luna.platform`, `luna.physics` (adding
/// `luna.scene` first), `luna.physics_hair`, `luna.ui`, `luna.script` (the script host, with
/// `script.eval` off until `luna-script::ScriptSettings.eval` is 1) or `luna.agent_link` (default
/// port), as their `luna_*_add_module` functions do. `LUNA_ERR_NOT_FOUND` for another name.
///
/// # Safety
/// `app` must be a live App; `name` must point to `name_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_app_add_module(
    app: *mut LunaApp,
    name: *const c_char,
    name_len: usize,
) -> LunaStatus {
    let mut add = None;
    let status = guard(|| {
        let name = text(name, name_len, "name")?;
        match MODULES.iter().find(|(n, _)| *n == name) {
            Some((_, f)) => {
                add = Some(*f);
                Ok(())
            }
            None => {
                let names: Vec<_> = MODULES.iter().map(|(n, _)| *n).collect();
                err(
                    LUNA_ERR_NOT_FOUND,
                    format!(
                        "no module `{name}` is linked; these are: {}",
                        names.join(", ")
                    ),
                )
            }
        }
    });
    match add {
        Some(f) => unsafe { f(app) },
        None => status,
    }
}

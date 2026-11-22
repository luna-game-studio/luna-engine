//! Cross-platform API: window and event loop, input state, time, asset IO, the file system,
//! logging and tasks.
//! The same API works natively and on wasm32 in the browser.

#[cfg(not(target_arch = "wasm32"))]
mod a11y;
mod actions;
mod app;
mod assets;
pub mod fs;
#[cfg(any(target_arch = "wasm32", feature = "gamepad"))]
mod gamepad;
mod input;
mod keys;
mod logging;
#[cfg(not(target_arch = "wasm32"))]
mod native_dialog;
mod open;
mod services;
mod tasks;
mod time;
#[cfg(target_arch = "wasm32")]
mod web;
mod web_text;

pub use actions::{Action, ActionState, Actions, Binding, DEFAULT_DEADZONE, KeyMods, UI_DEADZONE};
#[cfg(target_arch = "wasm32")]
pub use app::pointer_is_locked;
pub use app::{
    CANVAS_ID, DEFAULT_TITLE, Platform, PlatformApp, PlatformError, capture_pointer, run, set_title,
};
pub use assets::{AssetError, AssetRequest, AssetResult, Assets};
pub use input::{
    A11yData, Buttons, Gamepad, GamepadAxis, GamepadButton, Ime, Input, InputEvent, KeyInput,
    Modifiers, Preedit, a11y_event,
};
pub use keys::{key_name, parse_key, parse_key_code};
pub use logging::init_logging;
pub use services::{
    Cursor, CursorImage, CursorShape, FileDialogRequest, ImeArea, ImeRequest, ImeState,
    ImeSurrounding, NATIVE_ALWAYS_ON_TOP, NATIVE_BORDERLESS, NATIVE_NO_FOCUS, NATIVE_POPUP,
    NATIVE_RESIZABLE, NATIVE_TRANSPARENT, RgbaImage, Services, TextPurpose, WindowRequest,
    takes_focus,
};
pub use tasks::{spawn_task, thread_count};
pub use time::Time;

pub use accesskit;
pub use log;
/// `std::time::Instant` natively; a `performance.now()` clock on wasm32, where std's panics.
pub use web_time::Instant;
pub use winit;
pub use winit::event::{MouseButton, TouchPhase, WindowEvent};
pub use winit::keyboard::{Key, KeyCode, NamedKey};
pub use winit::raw_window_handle;
pub use winit::window::{Window, WindowAttributes};

/// True where the shortcut modifier is Meta (Command) rather than Ctrl: macOS and iOS natively,
/// Apple devices in the browser.
pub fn command_is_meta() -> bool {
    #[cfg(target_arch = "wasm32")]
    return web_sys::window()
        .and_then(|w| w.navigator().user_agent().ok())
        .is_some_and(|ua| ["Mac", "iPhone", "iPad"].iter().any(|s| ua.contains(s)));
    #[cfg(not(target_arch = "wasm32"))]
    return cfg!(any(target_os = "macos", target_os = "ios"));
}

//! Cross-platform API: window and event loop, input state, time, asset IO, logging and tasks.
//! The same API works natively and on wasm32 in the browser.

mod app;
mod assets;
mod input;
mod logging;
mod tasks;
mod time;

pub use app::{CANVAS_ID, DEFAULT_TITLE, Platform, PlatformApp, PlatformError, run, set_title};
pub use assets::{AssetError, AssetRequest, AssetResult, Assets};
pub use input::{Buttons, Input};
pub use logging::init_logging;
pub use tasks::{spawn_task, thread_count};
pub use time::Time;

pub use log;
/// `std::time::Instant` natively; a `performance.now()` clock on wasm32, where std's panics.
pub use web_time::Instant;
pub use winit;
pub use winit::event::{MouseButton, WindowEvent};
pub use winit::keyboard::KeyCode;
pub use winit::raw_window_handle;
pub use winit::window::{Window, WindowAttributes};

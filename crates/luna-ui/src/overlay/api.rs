//! The `luna.ui.window.v1` API table: showing, hiding and focusing windows from any module.

use luna_abi::status;
use luna_app::{ApiCall, ModuleContext, ModuleError};
use luna_ecs::{Entity, component};

use super::*;
use crate::events::CAUSE_API;

component! {
    /// Input of `popup` and `set_popup_safe_rect`: a window root and a rect (x, y, width,
    /// height in the screen's logical units).
    #[derive(Default)]
    pub struct PopupRect { pub window: Option<Entity>, pub rect: [f32; 4] }
}

component! {
    /// Input of the centred popup entries: a window root, a size and a ratio of the screen.
    #[derive(Default)]
    pub struct PopupCentered { pub window: Option<Entity>, pub size: [f32; 2], pub ratio: f32 }
}

component! {
    /// Input of `hide` and `grab_focus`.
    #[derive(Default)]
    pub struct WindowNode { pub window: Option<Entity> }
}

component! {
    /// Output of the `luna.ui.window.v1` entries.
    #[derive(Default)]
    pub struct WindowDone {}
}

luna_app::api! {
    /// Typed calls into `luna.ui.window.v1`.
    pub mod window_api = "luna.ui.window.v1", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, FAILED)]
            fn popup(PopupRect) -> WindowDone;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, FAILED)]
            fn popup_centered(PopupCentered) -> WindowDone;
        2 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn popup_centered_ratio(PopupCentered) -> WindowDone;
        3 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, FAILED)]
            fn popup_centered_clamped(PopupCentered) -> WindowDone;
        4 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, FAILED)]
            fn hide(WindowNode) -> WindowDone;
        5 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn grab_focus(WindowNode) -> WindowDone;
        6 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, FAILED)]
            fn set_popup_safe_rect(PopupRect) -> WindowDone;
    }
}

pub(crate) fn provide(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.provide(window_api::table(), entry)
}

fn entry(call: &mut ApiCall) -> i32 {
    let (window, rect, size, ratio) = match call.entry {
        0 | 6 => match call.input::<PopupRect>() {
            Ok(p) => (p.window, p.rect, [0.0; 2], 0.0),
            Err(s) => return s,
        },
        1..=3 => match call.input::<PopupCentered>() {
            Ok(p) => (p.window, [0.0; 4], p.size, p.ratio),
            Err(s) => return s,
        },
        _ => match call.input::<WindowNode>() {
            Ok(p) => (p.window, [0.0; 4], [0.0; 2], 0.0),
            Err(s) => return s,
        },
    };
    let entry = call.entry;
    let Some(w) = call.registry.write() else {
        return status::WRONG_PHASE;
    };
    let Some(window) = window.filter(|&e| w.contains(e) && is_window(w, e)) else {
        return status::NOT_FOUND;
    };
    let failed = |_: String| status::FAILED;
    let done = match entry {
        0 => popup(w, window, rect).map_err(failed),
        1 => popup_centered(w, window, size).map_err(failed),
        2 => popup_centered_ratio(w, window, ratio).map_err(|_| status::INVALID),
        3 => popup_centered_clamped(w, window, size, ratio).map_err(failed),
        4 => hide_window(w, window).map_err(failed),
        5 => {
            grab_window_focus(w, Some(window), CAUSE_API);
            Ok(())
        }
        _ => set_popup_safe_rect(w, window, rect).map_err(failed),
    };
    match done {
        Ok(()) => call.output(&WindowDone {}),
        Err(s) => s,
    }
}

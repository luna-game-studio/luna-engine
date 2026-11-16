//! The `luna.ui.api.v1` API table: the UI's verbs for C, hot modules and scripts.

use luna_abi::status;
use luna_app::{ApiCall, ModuleContext, ModuleError};
use luna_ecs::{Entity, Registry, component};

use crate::widgets::button;

component! {
    /// Input of `luna.ui.api.v1` `drag_force`.
    #[derive(Default)]
    pub struct ForceDrag { pub source: Option<Entity>, pub preview: Option<Entity>, pub kind: u32 }
}

component! {
    /// Input of `luna.ui.api.v1` `range_set`.
    #[derive(Default)]
    pub struct RangeSet { pub node: Option<Entity>, pub value: f64, pub silent: bool }
}

component! {
    /// The input or output of entries that take or return nothing.
    #[derive(Default)]
    pub struct Empty {}
}

component! {
    /// Input of `luna.ui.api.v1` `button_press`.
    #[derive(Default)]
    pub struct ButtonPress { pub node: Option<Entity> }
}

component! {
    /// Input of `luna.ui.api.v1` `button_set_pressed`: `pressed` and `silent` are 0 or 1.
    #[derive(Default)]
    pub struct ButtonSetPressed { pub node: Option<Entity>, pub pressed: u32, pub silent: u32 }
}

luna_app::api! {
    /// Typed calls into `luna.ui.api.v1`.
    pub mod ui_api = "luna.ui.api.v1", minor 1 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, CONFLICT, INVALID)]
            fn drag_force(ForceDrag) -> Empty;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK)]
            fn drag_cancel(Empty) -> Empty;
        2 => #[since(1)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn range_set(RangeSet) -> Empty;
        3 => #[since(1)] #[thread(exclusive)] #[status(OK, NOT_FOUND, FAILED)]
            fn button_press(ButtonPress) -> Empty;
        4 => #[since(1)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn button_set_pressed(ButtonSetPressed) -> Empty;
    }
}

pub(crate) fn provide(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.provide(ui_api::table(), entry)
}

fn entry(call: &mut ApiCall) -> i32 {
    let done = match call.entry {
        0 => match call.input::<ForceDrag>() {
            Ok(f) => match call.registry.write() {
                Some(w) => drag_force(w, f),
                None => return status::WRONG_PHASE,
            },
            Err(s) => return s,
        },
        1 => match call.registry.write() {
            Some(w) => {
                crate::cancel_drag(w);
                status::OK
            }
            None => return status::WRONG_PHASE,
        },
        2 => return range_set(call),
        3 => match call.input::<ButtonPress>() {
            Ok(b) => match call.registry.write() {
                Some(w) => button_press(w, b.node),
                None => return status::WRONG_PHASE,
            },
            Err(s) => return s,
        },
        _ => match call.input::<ButtonSetPressed>() {
            Ok(b) => match call.registry.write() {
                Some(w) => button_set_pressed(w, b),
                None => return status::WRONG_PHASE,
            },
            Err(s) => return s,
        },
    };
    if done != status::OK {
        return done;
    }
    call.output(&Empty {})
}

fn range_set(call: &mut ApiCall) -> i32 {
    let (
        Ok(RangeSet {
            node,
            value,
            silent,
        }),
        Some(w),
    ) = (call.input::<RangeSet>(), call.registry.write())
    else {
        return status::INVALID;
    };
    let Some(node) = node.filter(|&n| w.contains(n) && w.get::<crate::UiNode>(n).is_some()) else {
        return status::NOT_FOUND;
    };
    let set = if silent {
        crate::widgets::range::set_value_silent(w, node, value)
    } else {
        crate::widgets::range::set_value(w, node, value)
    };
    if set.is_err() {
        return status::NOT_FOUND;
    }
    call.output(&Empty {})
}

fn drag_force(w: &mut Registry, f: ForceDrag) -> i32 {
    let Some(source) = f.source else {
        return status::INVALID;
    };
    if !w.contains(source) || w.get::<crate::UiNode>(source).is_none() {
        status::NOT_FOUND
    } else if crate::dragging(w) {
        status::CONFLICT
    } else if crate::force_drag(w, source, f.kind, f.preview).is_err() {
        status::INVALID
    } else {
        status::OK
    }
}

fn is_button(w: &Registry, node: Option<Entity>) -> Option<Entity> {
    node.filter(|&n| w.contains(n) && w.get::<button::UiPressable>(n).is_some())
}

fn button_press(w: &mut Registry, node: Option<Entity>) -> i32 {
    match is_button(w, node) {
        None => status::NOT_FOUND,
        Some(n) if button::press(w, n).is_err() => status::FAILED,
        Some(_) => status::OK,
    }
}

fn button_set_pressed(w: &mut Registry, b: ButtonSetPressed) -> i32 {
    let Some(n) = is_button(w, b.node) else {
        return status::NOT_FOUND;
    };
    if b.silent != 0 {
        button::set_pressed_silent(w, n, b.pressed != 0);
    } else {
        button::set_pressed(w, n, b.pressed != 0);
    }
    status::OK
}

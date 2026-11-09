//! The `luna.ui.api.v1` API table: the UI's verbs for C, hot modules and scripts.

use luna_abi::status;
use luna_app::{ApiCall, ModuleContext, ModuleError, api_facade};
use luna_ecs::{Entity, component};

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

api_facade! {
    /// Typed calls into `luna.ui.api.v1`.
    pub mod ui_api = "luna.ui.api.v1" {
        0 => fn drag_force(ForceDrag) -> Empty;
        1 => fn drag_cancel(Empty) -> Empty;
        2 => fn range_set(RangeSet) -> Empty;
    }
}

pub(crate) fn provide(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.provide_api(include_str!("../api/luna.ui.api.v1.json"), entry)
}

fn entry(call: &mut ApiCall) -> i32 {
    let entry = call.entry;
    if entry == 2 {
        return range_set(call);
    }
    let force = match entry {
        0 => match call.input::<ForceDrag>() {
            Ok(f) => Some(f),
            Err(s) => return s,
        },
        _ => None,
    };
    let Some(w) = call.world.write() else {
        return status::WRONG_PHASE;
    };
    let done = match force {
        Some(ForceDrag {
            source: Some(source),
            preview,
            kind,
        }) => {
            if !w.contains(source) || w.get::<crate::UiNode>(source).is_none() {
                status::NOT_FOUND
            } else if crate::dragging(w) {
                status::CONFLICT
            } else if crate::force_drag(w, source, kind, preview).is_err() {
                status::INVALID
            } else {
                status::OK
            }
        }
        Some(_) => status::INVALID,
        None => {
            crate::cancel_drag(w);
            status::OK
        }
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
    ) = (call.input::<RangeSet>(), call.world.write())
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

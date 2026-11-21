//! The `luna.ui.api.v1` API table: the UI's verbs for C, hot modules and scripts.

use luna_abi::status;
use luna_app::{ApiCall, ModuleContext, ModuleError};
use luna_ecs::{BlobId, Entity, Registry, Symbol, component};

use crate::draw;
use crate::events;
use crate::style;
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

component! {
    /// Publishes encoded JSON drawing on `node` using the blob `blob` on `source`.
    #[derive(Default)]
    pub struct DrawSet { pub node: Option<Entity>, pub source: Option<Entity>, pub blob: u32 }
}

component! {
    /// Immediate emission. When `payload_node` is present, copy its `payload_blob` to the event.
    #[derive(Default)]
    pub struct EventEmit {
        pub source: Option<Entity>,
        pub item: Option<Entity>,
        pub other: Option<Entity>,
        #[symbol] pub kind: u32,
        pub cause: u32,
        pub i: [i64; 2],
        pub f: [f64; 4],
        pub payload_node: Option<Entity>,
        pub payload_blob: u32,
    }
}

component! {
    /// Sequence of the event just appended to the UI log.
    #[derive(Default)]
    pub struct EventSeq { pub seq: u64 }
}

component! {
    /// An event to coalesce. Also the request channel a system can send it through.
    #[derive(Default)]
    pub struct EventQueue {
        pub source: Option<Entity>,
        #[symbol] pub kind: u32,
        pub cause: u32,
    }
}

component! {
    /// Look up `item` of `data_type`; symbol 0 goes to the node's own theme type.
    #[derive(Default)]
    pub struct ThemeResolve {
        pub node: Option<Entity>,
        #[symbol] pub item: u32,
        #[symbol] pub theme_type: u32,
        pub data_type: u8,
    }
}

component! {
    /// The resolved color, integer or resource, as chosen by the item type in the request.
    #[derive(Default)]
    pub struct ThemeResolved {
        pub color: [f32; 4],
        pub value: i32,
        pub entity: Option<Entity>,
    }
}

luna_app::api! {
    /// Typed calls into `luna.ui.api.v1`.
    pub mod ui_api = "luna.ui.api.v1", minor 2 {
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
        5 => #[since(2)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn draw_set(DrawSet) -> Empty;
        6 => #[since(2)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn event_emit(EventEmit) -> EventSeq;
        7 => #[since(2)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn event_queue(EventQueue) -> Empty;
        8 => #[since(2)] #[thread(chunk)] #[status(OK, NOT_FOUND, INVALID)]
            fn theme_resolve(ThemeResolve) -> ThemeResolved;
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
        4 => match call.input::<ButtonSetPressed>() {
            Ok(b) => match call.registry.write() {
                Some(w) => button_set_pressed(w, b),
                None => return status::WRONG_PHASE,
            },
            Err(s) => return s,
        },
        5 => draw_set(call).err().unwrap_or(status::OK),
        6 => return event_emit(call),
        7 => match (call.input::<EventQueue>(), call.registry.write()) {
            (Ok(req), Some(w)) => queue(w, req).err().unwrap_or(status::OK),
            _ => status::INVALID,
        },
        8 => return theme_resolve(call),
        _ => return status::NOT_FOUND,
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

fn draw_set(call: &mut ApiCall) -> Result<(), i32> {
    let DrawSet { node, source, blob } = call.input::<DrawSet>()?;
    let w = call.registry.write().ok_or(status::WRONG_PHASE)?;
    let node = node.filter(|&n| w.contains(n)).ok_or(status::NOT_FOUND)?;
    let bytes = source
        .and_then(|source| w.blob(source, BlobId(blob)))
        .ok_or(status::NOT_FOUND)?;
    let list = draw::encode_draw(w, bytes)?;
    draw::set_draw(w, node, &list);
    Ok(())
}

fn event_emit(call: &mut ApiCall) -> i32 {
    let run = |call: &mut ApiCall| -> Result<EventSeq, i32> {
        let req = call.input::<EventEmit>()?;
        let w = call.registry.write().ok_or(status::WRONG_PHASE)?;
        let payload = match req.payload_node {
            Some(node) => {
                let bytes = w
                    .blob(node, BlobId(req.payload_blob))
                    .ok_or(status::NOT_FOUND)?;
                if bytes.len() > events::PAYLOAD_BYTES as usize {
                    return Err(status::INVALID);
                }
                bytes.to_vec()
            }
            None => Vec::new(),
        };
        let src = req
            .source
            .filter(|&node| w.contains(node))
            .ok_or(status::NOT_FOUND)?;
        let ev = events::UiEvent {
            item: req.item,
            other: req.other,
            i: req.i,
            f: req.f,
            ..events::UiEvent::new(req.kind, req.cause, src)
        };
        let seq = publish(w, ev, &payload)?;
        Ok(EventSeq { seq })
    };
    match run(call) {
        Ok(seq) => call.output(&seq),
        Err(s) => s,
    }
}

pub(crate) fn publish(w: &mut Registry, ev: events::UiEvent, payload: &[u8]) -> Result<u64, i32> {
    if !ev.source.is_some_and(|e| w.contains(e)) {
        return Err(status::NOT_FOUND);
    }
    let ch = events::channel(w);
    if !named_symbol(w, ev.kind)
        || payload.len() > w.channel_desc(ch).unwrap().payload_bytes as usize
    {
        return Err(status::INVALID);
    }
    Ok(events::emit(w, ev, payload))
}

pub(crate) fn queue(w: &Registry, req: EventQueue) -> Result<(), i32> {
    if !named_symbol(w, req.kind) {
        return Err(status::INVALID);
    }
    let source = req.source.ok_or(status::NOT_FOUND)?;
    events::queue_symbol(w, req.kind, req.cause, source)
        .then_some(())
        .ok_or(status::NOT_FOUND)
}

fn named_symbol(w: &Registry, id: u32) -> bool {
    id != 0 && w.symbol_name(Symbol(id)).is_some()
}

fn theme_resolve(call: &mut ApiCall) -> i32 {
    let Ok(req) = call.input::<ThemeResolve>() else {
        return status::INVALID;
    };
    let w = call.registry.read();
    let Some(node) = req.node.filter(|&node| w.contains(node)) else {
        return status::NOT_FOUND;
    };
    let (Some(item), Some(ty)) = (
        w.symbol_name(Symbol(req.item))
            .filter(|item| !item.is_empty()),
        w.symbol_name(Symbol(req.theme_type)),
    ) else {
        return status::INVALID;
    };
    if req.data_type > style::DATA_STYLEBOX {
        return status::INVALID;
    }
    let value = style::resolve(w, node, req.data_type, item, ty);
    // Keep the padding between the integer and the entity initialized.
    let color = value.color().map(f32::to_ne_bytes);
    call.output[..16].copy_from_slice(color.as_flattened());
    call.output[16..20].copy_from_slice(&value.int().to_ne_bytes());
    call.output[20..24].fill(0);
    let entity = value.entity().map_or(0, Entity::to_bits);
    call.output[24..32].copy_from_slice(&entity.to_ne_bytes());
    status::OK
}

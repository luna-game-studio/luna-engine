//! Deferred UI operations sent from declared systems.

use luna_ecs::{ChannelDesc, Component, Entity, EventCursor, Registry, component};

use crate::{api, draw, events};

component! {
    /// Sets `node`'s drawing to the JSON draw list in the event payload.
    pub struct UiDrawRequest { pub node: Option<Entity> }
}

component! {
    /// Publishes an immediate UI event once the request runs, including its payload.
    pub struct UiEmitRequest {
        pub source: Option<Entity>,
        pub item: Option<Entity>,
        pub other: Option<Entity>,
        #[symbol] pub kind: u32,
        pub cause: u32,
        pub i: [i64; 2],
        pub f: [f64; 4],
    }
}

pub(crate) struct Requests {
    draw: EventCursor,
    emit: EventCursor,
    queue: EventCursor,
}

impl Requests {
    pub fn new(w: &mut Registry) -> Self {
        Self {
            draw: register::<UiDrawRequest>(w, draw::MAX_REQUEST_BYTES),
            emit: register::<UiEmitRequest>(w, events::PAYLOAD_BYTES),
            queue: register::<api::EventQueue>(w, 0),
        }
    }

    pub fn run(&mut self, w: &mut Registry) {
        for (bits, bytes) in read::<u64>(w, &mut self.draw) {
            if let Some(node) = Entity::from_bits(bits).filter(|&n| w.contains(n))
                && let Ok(list) = draw::encode_draw(w, &bytes)
            {
                draw::set_draw(w, node, &list);
            }
        }
        for (req, payload) in read::<EmitRecord>(w, &mut self.emit) {
            if let Some(source) = Entity::from_bits(req.source) {
                let ev = events::UiEvent {
                    item: Entity::from_bits(req.item),
                    other: Entity::from_bits(req.other),
                    i: req.i,
                    f: req.f,
                    ..events::UiEvent::new(req.kind, req.cause, source)
                };
                let _ = api::publish(w, ev, &payload);
            }
        }
        for (req, _) in read::<QueueRecord>(w, &mut self.queue) {
            let _ = api::queue(
                w,
                api::EventQueue {
                    source: Entity::from_bits(req.source),
                    kind: req.kind,
                    cause: req.cause,
                },
            );
        }
    }
}

fn register<T: Component>(w: &mut Registry, payload_bytes: u32) -> EventCursor {
    let ch = w
        .register_channel(ChannelDesc {
            record: T::descriptor(),
            capacity: 8192,
            payload_bytes,
        })
        .expect("UI request records have valid descriptors");
    w.channel_cursor(ch)
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct EmitRecord {
    source: u64,
    item: u64,
    other: u64,
    kind: u32,
    cause: u32,
    i: [i64; 2],
    f: [f64; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct QueueRecord {
    source: u64,
    kind: u32,
    cause: u32,
}

fn read<T: bytemuck::Pod>(w: &Registry, cursor: &mut EventCursor) -> Vec<(T, Box<[u8]>)> {
    let records = match w.read_events(cursor) {
        Ok(events) => events,
        Err(_) => w
            .read_events(cursor)
            .expect("the cursor resumes at the oldest retained request"),
    };
    records
        .map(|event| {
            (
                bytemuck::pod_read_unaligned(event.record),
                event.payload.into(),
            )
        })
        .collect()
}

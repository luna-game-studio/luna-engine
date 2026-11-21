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
        for (req, bytes) in read::<UiDrawRequest>(w, &mut self.draw) {
            if let Some(node) = req.node.filter(|&n| w.contains(n))
                && let Ok(list) = draw::encode_draw(w, &bytes)
            {
                draw::set_draw(w, node, &list);
            }
        }
        for (req, payload) in read::<UiEmitRequest>(w, &mut self.emit) {
            if let Some(source) = req.source {
                let ev = events::UiEvent {
                    item: req.item,
                    other: req.other,
                    i: req.i,
                    f: req.f,
                    ..events::UiEvent::new(req.kind, req.cause, source)
                };
                let _ = api::publish(w, ev, &payload);
            }
        }
        for (req, _) in read::<api::EventQueue>(w, &mut self.queue) {
            let _ = api::queue(w, req);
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

fn read<T: Component>(w: &Registry, cursor: &mut EventCursor) -> Vec<(T, Box<[u8]>)> {
    let records = match w.read_events(cursor) {
        Ok(events) => events,
        Err(_) => w
            .read_events(cursor)
            .expect("the cursor resumes at the oldest retained request"),
    };
    records
        .map(|e| {
            assert_eq!(e.record.len(), size_of::<T>());
            // SAFETY: this cursor's channel was registered with T's plain-data layout.
            let record = unsafe { e.record.as_ptr().cast::<T>().read_unaligned() };
            (record, e.payload.into())
        })
        .collect()
}

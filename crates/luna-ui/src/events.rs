//! UI events: records appended to the World event channel `UiEvent`, in two tiers.
//!
//! - **Immediate** ([`emit`]): appended at once, where the change happens.
//! - **Coalesced** ([`queue`]): one record per (node, kind) a frame, appended in tree order by
//!   `luna.ui.flush_events` at the end of `PostUpdate`.
//!
//! Layout events (`rect_changed`, `resized`, `pre_sort_children`, `sort_children`) are appended
//! by the layout pass in tree order, before the coalesced flush. Raw component writes never emit
//! immediate events; the `luna_ui` setters emit what the same change in Godot emits.

use luna_ecs::{ChannelDesc, ChannelId, Commands, Component, Entity, EventCursor, Missed, World};

use crate::*;

/// `UiEvent::cause` values.
pub const CAUSE_POINTER: u32 = 0;
pub const CAUSE_KEY: u32 = 1;
pub const CAUSE_TEXT: u32 = 2;
pub const CAUSE_API: u32 = 3;
pub const CAUSE_ACCESSIBILITY: u32 = 4;
pub const CAUSE_AGENT: u32 = 5;

/// Names of the `CAUSE_*` values.
pub const CAUSES: [&str; 6] = ["pointer", "key", "text", "api", "accessibility", "agent"];

luna_ecs::component! {
    /// One UI event. `kind` is an interned name (`pressed`, `resized`, ...), `source` the node
    /// that emits it; `item`, `other`, `i` and `f` carry the kind's arguments. Strings and lists
    /// travel as the event's payload.
    pub struct UiEvent {
        pub seq: u64,
        pub frame: u64,
        pub kind: u32,
        pub cause: u32,
        pub source: Option<Entity>,
        pub item: Option<Entity>,
        pub other: Option<Entity>,
        pub i: [i64; 2],
        pub f: [f64; 4],
    }
}

impl UiEvent {
    pub fn new(kind: u32, cause: u32, source: Entity) -> Self {
        UiEvent {
            seq: 0,
            frame: 0,
            kind,
            cause,
            source: Some(source),
            item: None,
            other: None,
            i: [0; 2],
            f: [0.0; 4],
        }
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: `UiEvent` is `repr(C)` plain data without padding (96 bytes, 8-aligned fields).
        unsafe { std::slice::from_raw_parts(self as *const Self as *const u8, size_of::<Self>()) }
    }

    fn from_bytes(b: &[u8]) -> Self {
        assert_eq!(b.len(), size_of::<Self>());
        // SAFETY: the channel holds `UiEvent` records of exactly this size.
        unsafe { (b.as_ptr() as *const Self).read_unaligned() }
    }
}

/// The channel and the coalesced events waiting for the end of the frame.
pub(crate) struct EventState {
    pub channel: ChannelId,
    pub frame: u64,
    /// (node, kind, cause), each pair once, in queue order.
    pending: Vec<(Entity, u32, u32)>,
}

/// Registers the `UiEvent` channel (8192 events, 1 MiB of payloads).
pub(crate) fn init(world: &mut World) {
    if world.resource::<EventState>().is_some() {
        return;
    }
    let channel = world
        .register_channel(ChannelDesc {
            record: UiEvent::descriptor(),
            capacity: 8192,
            payload_bytes: 1 << 20,
        })
        .expect("the UiEvent record is a valid descriptor");
    world.insert_resource(EventState {
        channel,
        frame: 0,
        pending: Vec::new(),
    });
}

fn state(world: &mut World) -> &mut EventState {
    init(world);
    world.resource_mut::<EventState>().unwrap()
}

/// The `UiEvent` channel.
pub fn channel(world: &mut World) -> ChannelId {
    state(world).channel
}

/// A record of `kind` from `source`, to fill in and pass to [`emit`].
pub fn event(world: &mut World, kind: &str, cause: u32, source: Entity) -> UiEvent {
    UiEvent::new(names(world).intern(kind), cause, source)
}

/// Appends an immediate event and returns its sequence number (`seq` and `frame` are filled in).
pub fn emit(world: &mut World, mut ev: UiEvent, payload: &[u8]) -> u64 {
    let s = state(world);
    let ch = s.channel;
    ev.frame = s.frame;
    ev.seq = world.channel_cursor(ch).next;
    world
        .send_event(ch, ev.bytes(), payload)
        .expect("UiEvent records fit their channel")
}

/// Marks a coalesced event of `kind` from `source`, appended once at the end of the frame.
pub fn queue(world: &mut World, kind: &str, cause: u32, source: Entity) {
    let kind = names(world).intern(kind);
    let s = state(world);
    if !s.pending.iter().any(|p| p.0 == source && p.1 == kind) {
        s.pending.push((source, kind, cause));
    }
}

/// Appends the coalesced events in tree order (roots, then parents before children) and starts
/// the next frame. Nodes outside any root come last.
pub(crate) fn flush(world: &mut World) {
    let mut pending = std::mem::take(&mut state(world).pending);
    let roots = layout::roots(world);
    let key = |e: Entity| {
        // The path of sibling positions from the root; `u32::MAX` first for a detached tree.
        let mut path = Vec::new();
        let mut x = e;
        loop {
            let n = world.get::<UiNode>(x).copied().unwrap_or_default();
            let Some(p) = n.parent else {
                let r = roots.iter().position(|&r| r == x);
                path.push(r.map_or(u32::MAX, |r| r as u32));
                break;
            };
            let mut pos = 0;
            let mut s = n.prev_sibling;
            while let Some(y) = s {
                pos += 1;
                s = world.get::<UiNode>(y).and_then(|n| n.prev_sibling);
            }
            path.push(pos);
            x = p;
        }
        path.reverse();
        path
    };
    let mut keyed: Vec<_> = pending.drain(..).map(|p| (key(p.0), p)).collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    for (_, (e, kind, cause)) in keyed {
        if world.contains(e) {
            emit(world, UiEvent::new(kind, cause, e), &[]);
        }
    }
    state(world).frame += 1;
}

/// A cursor at the end of the `UiEvent` channel: reading it returns events sent from now on.
pub fn cursor(world: &mut World) -> EventCursor {
    let ch = channel(world);
    world.channel_cursor(ch)
}

/// An event read from the log, with its payload.
pub type Received = (UiEvent, Box<[u8]>);

/// The events after the cursor with their payloads, oldest first.
pub fn read(world: &World, cursor: &mut EventCursor) -> Result<Vec<Received>, Missed> {
    Ok(world
        .read_events(cursor)?
        .map(|ev| (UiEvent::from_bytes(ev.record), ev.payload.into()))
        .collect())
}

/// Dispatches `inputs` one at a time. Structural changes a handler makes through its
/// `Commands` (spawn, despawn, reparent, show a window) are applied after that input is fully
/// handled and before the next one, so no handler sees the tree change under it.
pub fn dispatch<T>(
    world: &mut World,
    inputs: impl IntoIterator<Item = T>,
    mut handle: impl FnMut(&mut World, &mut Commands, T),
) {
    for input in inputs {
        let mut cmds = world.commands();
        handle(world, &mut cmds, input);
        cmds.apply(world);
    }
}

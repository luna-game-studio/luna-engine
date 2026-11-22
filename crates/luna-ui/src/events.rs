//! UI events: records appended to the Registry event channel `UiEvent`, in two tiers.
//!
//! - **Immediate** ([`emit`]): appended at once, where the change happens.
//! - **Coalesced** ([`queue`]): one record per (node, kind) a frame, appended in tree order by
//!   `luna.ui.flush_events` at the end of `PostUpdate`.
//!
//! Layout events (`rect_changed`, `resized`, `pre_sort_children`, `sort_children`) are appended
//! by the layout pass in tree order, before the coalesced flush. Raw component writes never emit
//! immediate events; the `luna_ui` setters emit what the same change in Godot emits.

use luna_ecs::{
    ChannelDesc, ChannelId, Commands, Component, Entity, EventCursor, Missed, Registry,
};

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

/// The event kinds emitted by the UI's built-in controls and systems.
pub(crate) const BUILTIN_KINDS: &[&str] = &[
    "about_to_popup",
    "action",
    "button_down",
    "button_up",
    "caret_changed",
    "changed",
    "close_requested",
    "drag_begin",
    "drag_end",
    "drag_ended",
    "drag_over",
    "drag_started",
    "dropped",
    "editing_toggled",
    "finished",
    "focus_changed",
    "focus_entered",
    "focus_exited",
    "id_focused",
    "id_pressed",
    "input",
    "lines_edited_from",
    "menu_changed",
    "meta_clicked",
    "meta_hover_ended",
    "meta_hover_started",
    "minimum_size_changed",
    "mouse_entered",
    "mouse_exited",
    "popup_hidden",
    "pre_sort_children",
    "pressed",
    "rect_changed",
    "resized",
    "scroll_ended",
    "scroll_started",
    "scrolling",
    "shortcut",
    "size_flags_changed",
    "sort_children",
    "text",
    "text_change_rejected",
    "text_changed",
    "text_set",
    "text_submitted",
    "texture_changed",
    "theme_changed",
    "toggled",
    "value_changed",
    "visibility_changed",
    "window_focus_entered",
    "window_focus_exited",
    "window_mouse_entered",
    "window_mouse_exited",
];

pub(crate) static KINDS: luna_app::Slot<std::collections::BTreeSet<String>> = luna_app::Slot::new();

/// Declares the kinds a module emits on `UiEvent`, while `luna.ui` is enabled.
pub fn register_kinds(registry: &Registry, kinds: &[&str]) {
    if let Some(mut registered) = KINDS.write(registry) {
        registered.extend(kinds.iter().map(|&name| name.to_string()));
    }
}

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

/// The coalesced events waiting for the end of the frame.
#[derive(Default)]
pub(crate) struct Pending {
    list: Vec<(Entity, u32, u32)>,
    queued: std::collections::HashSet<(Entity, u32), luna_ecs::EntityState>,
}

pub(crate) static PENDING: luna_app::Slot<Pending> = luna_app::Slot::new();
pub(crate) const PAYLOAD_BYTES: u32 = 1 << 20;

/// Queues a payload-free event of `kind` from `source` for the end of `PostUpdate`.
/// The first call per (source, kind) supplies the cause. Returns false if the source is
/// gone or the UI module is not running.
pub fn queue(registry: &mut Registry, kind: &str, cause: u32, source: Entity) -> bool {
    let kind = registry.intern(kind).0;
    queue_symbol(registry, kind, cause, source)
}

pub(crate) fn queue_symbol(registry: &Registry, kind: u32, cause: u32, source: Entity) -> bool {
    let Some(mut pending) = PENDING
        .write(registry)
        .filter(|_| registry.contains(source))
    else {
        return false;
    };
    if pending.queued.insert((source, kind)) {
        pending.list.push((source, kind, cause));
    }
    true
}

/// The `UiEvent` channel (8192 events, 1 MiB of payloads), registered on first use.
pub fn channel(registry: &mut Registry) -> ChannelId {
    if let Some(id) = registry.channel_id(UiEvent::NAME) {
        return id;
    }
    registry
        .register_channel(ChannelDesc {
            record: UiEvent::descriptor(),
            capacity: 8192,
            payload_bytes: PAYLOAD_BYTES,
        })
        .expect("the UiEvent record is a valid descriptor")
}

/// A record of `kind` from `source`, to fill in and pass to [`emit`].
pub fn event(registry: &mut Registry, kind: &str, cause: u32, source: Entity) -> UiEvent {
    UiEvent::new(registry.intern(kind).0, cause, source)
}

/// Appends an immediate event and returns its sequence number (`seq` and `frame`, the frame
/// number of `luna-ecs::Time` on the `luna.core` singleton, are filled in).
pub fn emit(registry: &mut Registry, mut ev: UiEvent, payload: &[u8]) -> u64 {
    let ch = channel(registry);
    let core = registry.find_singleton(luna_ecs::CORE);
    ev.frame = core
        .and_then(|c| registry.get::<luna_ecs::Time>(c))
        .map_or(0, |t| t.frame);
    ev.seq = registry.channel_cursor(ch).next;
    registry
        .send_event(ch, ev.bytes(), payload)
        .expect("UiEvent records fit their channel")
}

/// [`emit`] of each of `evs` without payloads, in order.
pub(crate) fn emit_all(registry: &mut Registry, evs: Vec<UiEvent>) {
    if evs.is_empty() {
        return;
    }
    let ch = channel(registry);
    let core = registry.find_singleton(luna_ecs::CORE);
    let frame = core
        .and_then(|c| registry.get::<luna_ecs::Time>(c))
        .map_or(0, |t| t.frame);
    for mut ev in evs {
        ev.frame = frame;
        ev.seq = registry.channel_cursor(ch).next;
        registry
            .send_event(ch, ev.bytes(), &[])
            .expect("UiEvent records fit their channel");
    }
}

/// Appends the coalesced events in tree order (roots, then parents before children). Nodes
/// outside any root come last.
pub(crate) fn flush(registry: &mut Registry) {
    let Some(mut pending) = PENDING.write(registry) else {
        return;
    };
    pending.queued.clear();
    let events = std::mem::take(&mut pending.list);
    drop(pending);
    if events.is_empty() {
        return;
    }
    let roots = layout::roots(registry);
    // Each parent's children by sibling position and each parent's path, worked out once.
    let mut positions: luna_ecs::EntityMap<luna_ecs::EntityMap<u32>> = Default::default();
    let mut paths: luna_ecs::EntityMap<Vec<u32>> = Default::default();
    let mut key = |e: Entity| {
        // The path of sibling positions from the root; `u32::MAX` first for a detached tree.
        // Climbs to the first ancestor whose path is known, then comes back down.
        let (mut up, mut x) = (vec![], e);
        let mut path = loop {
            if let Some(p) = paths.get(&x) {
                break p.clone();
            }
            match tree::parent(registry, x) {
                Some(p) => {
                    up.push((x, p));
                    x = p;
                }
                None => {
                    let r = roots.iter().position(|&r| r == x);
                    break vec![r.map_or(u32::MAX, |r| r as u32)];
                }
            }
        };
        for (x, p) in up.into_iter().rev() {
            paths.entry(p).or_insert_with(|| path.clone());
            let at = positions
                .entry(p)
                .or_insert_with(|| registry.children(p).zip(0..).collect());
            path.push(at.get(&x).copied().unwrap_or(0));
        }
        path
    };
    let mut keyed: Vec<_> = events.into_iter().map(|p| (key(p.0), p)).collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    for (_, (e, kind, cause)) in keyed {
        if registry.contains(e) {
            emit(registry, UiEvent::new(kind, cause, e), &[]);
        }
    }
}

/// A cursor at the end of the `UiEvent` channel: reading it returns events sent from now on.
pub fn cursor(registry: &mut Registry) -> EventCursor {
    let ch = channel(registry);
    registry.channel_cursor(ch)
}

/// An event read from the log, with its payload.
pub type Received = (UiEvent, Box<[u8]>);

/// The events after the cursor with their payloads, oldest first.
pub fn read(registry: &Registry, cursor: &mut EventCursor) -> Result<Vec<Received>, Missed> {
    Ok(registry
        .read_events(cursor)?
        .map(|ev| (UiEvent::from_bytes(ev.record), ev.payload.into()))
        .collect())
}

/// Dispatches `inputs` one at a time. Structural changes a handler makes through its
/// `Commands` (spawn, despawn, reparent, show a window) are applied after that input is fully
/// handled and before the next one, so no handler sees the tree change under it.
pub fn dispatch<T>(
    registry: &mut Registry,
    inputs: impl IntoIterator<Item = T>,
    mut handle: impl FnMut(&mut Registry, &mut Commands, T),
) {
    for input in inputs {
        let mut cmds = registry.commands();
        handle(registry, &mut cmds, input);
        cmds.apply(registry);
    }
}

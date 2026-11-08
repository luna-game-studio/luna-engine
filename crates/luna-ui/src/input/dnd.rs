//! Drag and drop (Godot's viewport drag state machine).
//!
//! A left press arms a drag; once the pointer has moved more than `UiSettings::drag_threshold`
//! (strictly) with the button held, the first node from the pressed one up that has a
//! [`UiDragSource`] starts it, stopping at a node that stops the mouse or a top-level node.
//! The source loses the pointer capture and never sees the release. The drag's state is
//! [`UiDrag`] on the `luna.ui` singleton and its payload the singleton's [`DRAG_DATA`] blob.

use luna_ecs::{Entity, World, component};

use super::hit;
use crate::events::{emit, event};
use crate::*;

/// Blob holding a payload: on a [`UiDragSource`] what it drags, on the `luna.ui` singleton the
/// payload of the drag in progress.
pub const DRAG_DATA: &str = "luna-ui::drag_data";

component! {
    /// A node a left-button drag can start from. The payload is of `kind` (a symbol) with the
    /// node's [`DRAG_DATA`] blob as its bytes.
    #[derive(Default)]
    pub struct UiDragSource {
        pub preview: Option<Entity>,
        pub kind: u32,
    }
}

component! {
    /// A node that takes dropped payloads whose kind is one of `kinds` (symbols; 0 names
    /// nothing) where the pointer lies in `area` (x, y, width, height in the node's rect space;
    /// a zero width or height means the whole rect).
    #[derive(Default)]
    pub struct UiDropTarget {
        pub kinds: [u32; 4],
        pub area: [f32; 4],
    }
}

component! {
    /// The drag in progress, on the `luna.ui` singleton: its `source`, payload `kind`, `preview`
    /// and the `target` under the pointer that takes it; `successful` tells whether the last
    /// drag ended in a drop.
    #[derive(Default)]
    pub struct UiDrag {
        pub source: Option<Entity>,
        pub preview: Option<Entity>,
        pub target: Option<Entity>,
        pub kind: u32,
        pub dragging: bool,
        pub successful: bool,
    }
}

/// Registers the drag components and gives the `luna.ui` singleton its `UiDrag`.
pub(crate) fn init(world: &mut World) {
    world.register::<UiDragSource>();
    world.register::<UiDropTarget>();
    world.register::<UiDrag>();
    world.register_blob(DRAG_DATA);
    if let Some(s) = settings_entity(world)
        && world.get::<UiDrag>(s).is_none()
    {
        world.insert(s, (UiDrag::default(),));
    }
}

/// The drag state, if `luna.ui` keeps one.
pub(crate) fn state(world: &mut World) -> Option<UiDrag> {
    let s = settings_entity(world)?;
    world.get::<UiDrag>(s).copied()
}

fn set_state(world: &mut World, d: UiDrag) {
    if let Some(s) = settings_entity(world) {
        world.insert(s, (d,));
    }
}

/// Whether a drag is in progress.
pub fn dragging(world: &mut World) -> bool {
    state(world).is_some_and(|d| d.dragging)
}

/// What routing keeps of a press that may become a drag.
#[derive(Default)]
pub(crate) struct Arm {
    /// Movement since the left press, root units.
    accum: [f32; 2],
    /// A drag was tried since that press.
    attempted: bool,
}

impl Arm {
    /// A left press captured a node: a new drag may start from it.
    pub fn press(&mut self) {
        *self = Arm::default();
    }

    /// The pointer moved by `delta` with the left button held over `capture`; starts a drag
    /// once the movement passes the threshold. Returns whether one started.
    pub fn motion(
        &mut self,
        world: &mut World,
        capture: Entity,
        delta: [f32; 2],
        cause: u32,
    ) -> bool {
        if self.attempted || dragging(world) {
            return false;
        }
        self.accum = [self.accum[0] + delta[0], self.accum[1] + delta[1]];
        let threshold = all::<UiSettings>(world)
            .first()
            .map_or(10.0, |(_, s)| s.drag_threshold);
        if self.accum[0].hypot(self.accum[1]) <= threshold {
            return false;
        }
        self.attempted = true;
        let Some(src) = source_from(world, capture) else {
            return false;
        };
        let s = *world.get::<UiDragSource>(src).unwrap();
        start(world, src, s.kind, s.preview, cause).is_ok()
    }
}

/// The first node from `e` up with a drag source, stopping at a node that stops the mouse and
/// at a top-level node.
fn source_from(world: &World, e: Entity) -> Option<Entity> {
    let mut n = e;
    loop {
        if world.get::<UiDragSource>(n).is_some() {
            return Some(n);
        }
        if hit::filter(world, n) == MOUSE_STOP || hit::is_top(world, n) {
            return None;
        }
        match tree::parent(world, n) {
            Some(p) if !hit::is_root(world, p) => n = p,
            _ => return None,
        }
    }
}

/// Starts a drag of `source`'s [`DRAG_DATA`] as a payload of `kind`.
fn start(
    world: &mut World,
    source: Entity,
    kind: u32,
    preview: Option<Entity>,
    cause: u32,
) -> Result<(), String> {
    if dragging(world) {
        return Err("a drag is in progress".into());
    }
    if world.get::<UiNode>(source).is_none() {
        return Err(format!("entity {} is not a UI node", source.to_bits()));
    }
    let blob = world.register_blob(DRAG_DATA);
    let payload = world.blob(source, blob).unwrap_or_default().to_vec();
    let s = settings_entity(world).ok_or("luna.ui is not loaded")?;
    world.set_blob(s, blob, payload);
    set_state(
        world,
        UiDrag {
            source: Some(source),
            preview,
            target: None,
            kind,
            dragging: true,
            successful: false,
        },
    );
    let ev = event(world, "drag_begin", cause, source);
    let name = world.symbol_name(luna_ecs::Symbol(kind)).unwrap_or("");
    let name = name.as_bytes().to_vec();
    emit(world, ev, &name);
    Ok(())
}

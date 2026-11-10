//! Drag and drop (Godot's viewport drag state machine).
//!
//! A left press arms a drag; once the pointer has moved more than `UiSettings::drag_threshold`
//! (strictly) with the button held, the first node from the pressed one up that has a
//! [`UiDragSource`] starts it, stopping at a node that stops the mouse or a top-level node.
//! The source loses the pointer capture and never sees the release. The drag's state is
//! [`UiDrag`] on the `luna.ui` singleton and its payload the singleton's [`DRAG_DATA`] blob.

use luna_ecs::{Entity, Registry, component};

use super::{focus, hit};
use crate::events::{CAUSE_API, emit, event};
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
pub(crate) fn init(registry: &mut Registry) {
    registry.register::<UiDragSource>();
    registry.register::<UiDropTarget>();
    registry.register::<UiDrag>();
    registry.register_blob(DRAG_DATA);
    if let Some(s) = settings_entity(registry)
        && registry.get::<UiDrag>(s).is_none()
    {
        registry.insert(s, (UiDrag::default(),));
    }
}

/// The drag state, if `luna.ui` keeps one.
pub(crate) fn state(registry: &mut Registry) -> Option<UiDrag> {
    let s = settings_entity(registry)?;
    registry.get::<UiDrag>(s).copied()
}

fn set_state(registry: &mut Registry, d: UiDrag) {
    if let Some(s) = settings_entity(registry) {
        registry.insert(s, (d,));
    }
}

/// Whether a drag is in progress.
pub fn dragging(registry: &mut Registry) -> bool {
    state(registry).is_some_and(|d| d.dragging)
}

/// What routing keeps of a press that may become a drag.
#[derive(Default)]
pub(crate) struct Arm {
    /// Movement since the left press, root units.
    accum: [f32; 2],
    /// A drag was tried since that press.
    attempted: bool,
    /// A drag was in progress when the last routing pass ended.
    pub(super) seen: bool,
}

impl Arm {
    /// A left press captured a node: a new drag may start from it.
    pub fn press(&mut self) {
        self.accum = [0.0; 2];
        self.attempted = false;
    }

    /// The pointer moved by `delta` with the left button held over `capture`; starts a drag
    /// once the movement passes the threshold. Returns whether one started.
    pub fn motion(
        &mut self,
        registry: &mut Registry,
        capture: Entity,
        delta: [f32; 2],
        cause: u32,
    ) -> bool {
        if self.attempted || dragging(registry) {
            return false;
        }
        self.accum = [self.accum[0] + delta[0], self.accum[1] + delta[1]];
        let threshold = all::<UiSettings>(registry)
            .first()
            .map_or(10.0, |(_, s)| s.drag_threshold);
        if self.accum[0].hypot(self.accum[1]) <= threshold {
            return false;
        }
        self.attempted = true;
        let Some(src) = source_from(registry, capture) else {
            return false;
        };
        let s = *registry.get::<UiDragSource>(src).unwrap();
        start(registry, src, s.kind, s.preview, cause).is_ok()
    }
}

/// The first node from `e` up with a drag source, stopping at a node that stops the mouse and
/// at a top-level node.
fn source_from(registry: &Registry, e: Entity) -> Option<Entity> {
    let mut n = e;
    loop {
        if registry.get::<UiDragSource>(n).is_some() {
            return Some(n);
        }
        if hit::filter(registry, n) == MOUSE_STOP || hit::is_top(registry, n) {
            return None;
        }
        match tree::parent(registry, n) {
            Some(p) if !hit::is_root(registry, p) => n = p,
            _ => return None,
        }
    }
}

/// Starts a drag from `source` at once, without a press (Godot: `Control::force_drag`): its
/// [`DRAG_DATA`] blob is the payload, of `kind` (a symbol), shown by `preview`. The next left
/// press drops it on the pressed node. Fails while another drag is in progress or when
/// `source` is not a UI node.
pub fn force_drag(
    registry: &mut Registry,
    source: Entity,
    kind: u32,
    preview: Option<Entity>,
) -> Result<(), String> {
    start(registry, source, kind, preview, CAUSE_API)
}

/// A drag key on a pressed key or gamepad record (`is`: whether it is an input of an action):
/// `ui_cancel` cancels the drag; `ui_accessibility_drag_and_drop` starts one from the focus
/// `owner` (its own source only) or drops the drag on it, whatever the point. Returns whether
/// the record was used.
pub(crate) fn key(
    registry: &mut Registry,
    owner: Option<Entity>,
    cause: u32,
    is: &mut impl FnMut(&mut Registry, &str) -> bool,
) -> bool {
    if dragging(registry) && is(registry, "ui_cancel") {
        drop_on(registry, None, None, cause);
        return true;
    }
    if !is(registry, "ui_accessibility_drag_and_drop") {
        return false;
    }
    let Some(owner) = owner else {
        return false;
    };
    if dragging(registry) {
        drop_on(registry, Some(owner), None, cause);
    } else if let Some(s) = registry.get::<UiDragSource>(owner).copied() {
        let _ = start(registry, owner, s.kind, s.preview, cause);
    } else {
        return false;
    }
    true
}

/// Ends the drag in progress without a drop (Godot: `Viewport::gui_cancel_drag`).
pub fn cancel_drag(registry: &mut Registry) {
    drop_on(registry, None, None, CAUSE_API);
}

/// Starts a drag of `source`'s [`DRAG_DATA`] as a payload of `kind`.
fn start(
    registry: &mut Registry,
    source: Entity,
    kind: u32,
    preview: Option<Entity>,
    cause: u32,
) -> Result<(), String> {
    if dragging(registry) {
        return Err("a drag is in progress".into());
    }
    if registry.get::<UiNode>(source).is_none() {
        return Err(format!("entity {} is not a UI node", source.to_bits()));
    }
    let blob = registry.register_blob(DRAG_DATA);
    let payload = registry.blob(source, blob).unwrap_or_default().to_vec();
    let s = settings_entity(registry).ok_or("luna.ui is not loaded")?;
    registry.set_blob(s, blob, payload);
    if let Some(p) = preview {
        let layer = preview_layer(registry);
        registry.attach(p, layer, None).map_err(|e| e.to_string())?;
        let at = pointer(registry);
        set_position(registry, p, at, false)?;
    }
    set_state(
        registry,
        UiDrag {
            source: Some(source),
            preview,
            target: None,
            kind,
            dragging: true,
            successful: false,
        },
    );
    let ev = event(registry, "drag_begin", cause, source);
    let name = registry.symbol_name(luna_ecs::Symbol(kind)).unwrap_or("");
    let name = name.as_bytes().to_vec();
    emit(registry, ev, &name);
    Ok(())
}

/// The `UiRoot::layer` of the root showing drag previews, above windows and every screen root
/// a game makes.
pub const PREVIEW_LAYER: i32 = 1 << 20;

/// The root showing drag previews: a screen root at [`PREVIEW_LAYER`] that takes no input,
/// made the first time a drag shows a preview.
fn preview_layer(registry: &mut Registry) -> Entity {
    let found = all::<UiRoot>(registry)
        .into_iter()
        .find(|(_, r)| r.kind == ROOT_SCREEN && r.layer == PREVIEW_LAYER);
    if let Some((e, _)) = found {
        return e;
    }
    let main = screen_root(registry).and_then(|r| registry.get::<UiRoot>(r).copied());
    let main = main.unwrap_or_default();
    let e = spawn_root(registry, ROOT_SCREEN, main.size);
    let r = registry.get_mut::<UiRoot>(e).unwrap();
    r.layer = PREVIEW_LAYER;
    r.scale = main.scale;
    r.flags |= ROOT_DISABLE_INPUT;
    e
}

/// The pointer in the screen's logical units.
pub(crate) fn pointer(registry: &mut Registry) -> [f32; 2] {
    let p = registry
        .find_singleton(luna_platform_module::PLATFORM)
        .and_then(|e| registry.get::<luna_platform_module::PointerState>(e));
    let [x, y] = p.map_or([0.0; 2], |p| [p.x, p.y]);
    let scale = screen_root(registry)
        .and_then(|r| registry.get::<UiRoot>(r))
        .map_or(1.0, |r| r.scale);
    let scale = if scale > 0.0 { scale } else { 1.0 };
    [x / scale, y / scale]
}

/// `PointerCursor` shapes while dragging over a node.
pub(crate) const CAN_DROP: u8 = 7;
pub(crate) const FORBIDDEN: u8 = 8;

/// Whether `p` (in `e`'s rect space) lies in the drop area `area` of `e`.
fn in_area(registry: &Registry, e: Entity, area: [f32; 4], p: [f32; 2]) -> bool {
    let [x, y, mut w, mut h] = area;
    if w == 0.0 || h == 0.0 {
        [w, h] = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    }
    p[0] >= x && p[1] >= y && p[0] < x + w && p[1] < y + h
}

/// The first node from `e` up whose drop target takes the drag's payload at `at` (root units;
/// `None` for a keyboard drop, which any point takes), with the point in that node's rect
/// space; the walk stops at a node that stops the mouse and at a top-level node. With
/// `notify`, every target of the payload's kind on the way gets a `drag_over` of that cause.
fn accepting(
    registry: &mut Registry,
    e: Entity,
    d: &UiDrag,
    at: Option<[f32; 2]>,
    notify: Option<u32>,
) -> Option<(Entity, [f32; 2])> {
    let mut n = e;
    loop {
        let t = registry.get::<UiDropTarget>(n).copied();
        if let Some(t) = t.filter(|t| {
            d.kind != 0 && t.kinds.contains(&d.kind) && widgets::tabs::accepts(registry, n, d)
        }) {
            let p = match at {
                Some(at) => hit::local(registry, n, widgets::subviewport::into(registry, n, at)),
                None => Some([f32::INFINITY; 2]),
            };
            if let (Some(cause), Some([x, y])) = (notify, p) {
                let mut ev = event(registry, "drag_over", cause, n);
                ev.other = d.source;
                ev.f = [x as f64, y as f64, 0.0, 0.0];
                emit(registry, ev, &[]);
            }
            if let Some(p) = p.filter(|&p| at.is_none() || in_area(registry, n, t.area, p)) {
                return Some((n, p));
            }
        }
        if hit::filter(registry, n) == MOUSE_STOP || hit::is_top(registry, n) {
            return None;
        }
        match tree::parent(registry, n) {
            Some(p) if !hit::is_root(registry, p) => n = p,
            _ => return None,
        }
    }
}

/// The pointer moved to `at` over `under` during a drag: marks the target that takes the
/// payload there and returns the cursor to show, `None` off every node.
pub(crate) fn over(
    registry: &mut Registry,
    under: Option<Entity>,
    at: [f32; 2],
    cause: u32,
) -> Option<u8> {
    let d = state(registry)?;
    if let Some(p) = d.preview.filter(|&p| registry.contains(p)) {
        let _ = set_position(registry, p, at, false);
    }
    let under = under.map(|u| widgets::subviewport::drop_node(registry, u));
    let found = under.and_then(|u| accepting(registry, u, &d, Some(at), Some(cause)));
    let target = found.map(|(t, _)| t);
    if target != d.target {
        if let Some(old) = d.target {
            focus::set_state(registry, old, STATE_DRAG_OVER, false);
        }
        if let Some(new) = target {
            focus::set_state(registry, new, STATE_DRAG_OVER, true);
        }
        set_state(registry, UiDrag { target, ..d });
    }
    under.map(|_| {
        if target.is_some() {
            CAN_DROP
        } else {
            FORBIDDEN
        }
    })
}

/// Ends the drag with a drop on `on` at `at` (root units; `None` for a keyboard drop), or
/// without one when `on` is `None` or nothing there takes the payload.
pub(crate) fn drop_on(
    registry: &mut Registry,
    on: Option<Entity>,
    at: Option<[f32; 2]>,
    cause: u32,
) {
    let Some(d) = state(registry).filter(|d| d.dragging) else {
        return;
    };
    let on = on.map(|e| widgets::subviewport::drop_node(registry, e));
    let found = on.and_then(|e| accepting(registry, e, &d, at, None));
    let blob = registry.register_blob(DRAG_DATA);
    let s = settings_entity(registry).expect("a drag implies luna.ui");
    let payload = registry.blob(s, blob).unwrap_or_default().to_vec();
    if let Some((t, [x, y])) = found {
        let mut ev = event(registry, "dropped", cause, t);
        ev.other = d.source;
        ev.f = [x as f64, y as f64, 0.0, 0.0];
        emit(registry, ev, &payload);
        widgets::tabs::dropped(registry, t, &d, &payload, [x, y], cause);
    }
    if let Some(t) = d.target {
        focus::set_state(registry, t, STATE_DRAG_OVER, false);
    }
    if let Some(p) = d.preview.filter(|&p| registry.contains(p)) {
        let _ = registry.detach(p);
    }
    registry.set_blob(s, blob, Vec::new());
    let successful = found.is_some();
    set_state(
        registry,
        UiDrag {
            successful,
            ..UiDrag::default()
        },
    );
    if let Some(src) = d.source {
        let mut ev = event(registry, "drag_end", cause, src);
        ev.i[0] = successful as i64;
        emit(registry, ev, &[]);
    }
}

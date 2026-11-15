//! Pointer routing (`luna.ui.route`, `PreUpdate`): reads the platform's `InputEvent` channel
//! in order and runs Godot's GUI input for each record against last frame's layout.
//!
//! - **Hover** follows the pointer (and the touch emulating it); see `hover`.
//! - **Capture**: the node under the first pressed button takes the pointer until every button
//!   is up; further buttons join its mask, and the release goes to it after capture ends.
//!   Each finger captures the node it touched.
//! - **Delivery** bubbles from the target up: each node that does not ignore the mouse
//!   receives the event (a `UiInputLog` node logs it as an `input` event), a `MOUSE_STOP` node
//!   ends it and marks it handled (a wheel passes on while `force_pass_scroll`, the default;
//!   pan and magnify gestures always pass), a top-level node ends it.
//! - Records nothing handled are copied to the `luna-ui::UnhandledInput` channel for the game.
//! - **Keys**, text, IME and gamepad records go to the focus owner only, then move the focus
//!   (`ui_focus_next`, `ui_up`, …), then trigger shortcuts; see `keys`.
//! - Records the game marked handled first (`set_input_as_handled`) are not routed.
//! - **Native windows**: records after an `INPUT_WINDOW` naming one reach only its nodes, with
//!   the pointer moved into the screen's space; the main window's never reach it.

mod dnd;
mod focus;
mod handled;
mod hit;
mod hover;
mod keys;
mod nav;
mod panel;
mod shortcut;
mod tooltip;
mod windows;

use std::collections::HashMap;

use luna_ecs::{
    ChannelDesc, ChannelId, Commands, Component, Entity, EventCursor, Registry, Symbol,
};
use luna_platform_module::{
    INPUT_ACCESSIBILITY, INPUT_CAUSE_AGENT, INPUT_FOCUS_LOST, INPUT_GAMEPAD_AXIS,
    INPUT_GAMEPAD_BUTTON, INPUT_IME_DELETE_SURROUNDING, INPUT_IME_START, INPUT_KEY, INPUT_MAGNIFY,
    INPUT_MOUSE_BUTTON, INPUT_PAN, INPUT_POINTER_LEFT, INPUT_POINTER_MOVED, INPUT_PRESSED,
    INPUT_TEXT, INPUT_TOUCH, INPUT_WHEEL, INPUT_WINDOW, InputEvent, PLATFORM, PointerCursor,
};

pub(crate) use dnd::pointer as drag_pointer;
pub(crate) use dnd::state as drag_state;
pub use dnd::{
    DRAG_DATA, PREVIEW_LAYER, UiDrag, UiDragSource, UiDropTarget, cancel_drag, dragging, force_drag,
};
pub(crate) use focus::grab as focus_grab;
pub(crate) use focus::mode as focus_mode;
pub(crate) use focus::provide as provide_focus_api;
pub use focus::{
    FOCUS_ACCESSIBILITY, FOCUS_ALL, FOCUS_BEHAVIOR_DISABLED, FOCUS_BEHAVIOR_ENABLED,
    FOCUS_BEHAVIOR_INHERITED, FOCUS_CLICK, FOCUS_NONE, FocusDone, FocusNode, UiWindowFocus,
    focus_api, focus_owner, grab_focus, release_focus,
};
pub use handled::{UiHandledInput, handled_channel, set_input_as_handled};
pub(crate) use hit::local as local_point;
pub use hit::{
    MOUSE_BEHAVIOR_DISABLED, MOUSE_BEHAVIOR_ENABLED, MOUSE_BEHAVIOR_INHERITED, find_control,
};
pub(crate) use hit::{find_in as find_in_root, has_point, own as own_hits, shown_in};
pub use keys::CONSUMES;
pub(crate) use keys::{action_matches, device_event, key_cause};
pub use nav::{
    SIDE_BOTTOM, SIDE_LEFT, SIDE_RIGHT, SIDE_TOP, find_focus_neighbor, find_next_valid_focus,
    find_prev_valid_focus,
};
pub use panel::UiWorldPanel;
pub(crate) use shortcut::matches as matches_shortcut;
pub use shortcut::{SHORTCUT_EVENTS, UiShortcut, UiShortcutDef};
pub(crate) use tooltip::tooltip_of;
pub use tooltip::{TOOLTIP_BLOB, set_tooltip};

use crate::events::{CAUSE_AGENT, CAUSE_POINTER, emit, event};
use crate::*;

/// Name of the channel of input records no node handled (same fields as `InputEvent`).
pub const UNHANDLED_INPUT: &str = "luna-ui::UnhandledInput";

/// `PointerState::buttons` bit of the left button.
const LEFT: u32 = 1;
/// `PointerState::buttons` bit of the right button.
const RIGHT: u32 = 2;
/// The cursor shape shown off any node (arrow).
const ARROW: u8 = 0;

luna_ecs::component! {
    /// Tag: the node's routed input is appended to the event log as `input` events (`i0` the
    /// `INPUT_*` kind, `i1` the record's sequence number in the `InputEvent` channel, `f0`, `f1`
    /// the pointer in the node's rect space, payload the `InputEvent` record bytes).
    pub struct UiInputLog {}
}

/// Registers the routing components and the `UnhandledInput` channel.
pub(crate) fn register(registry: &mut Registry) -> ChannelId {
    registry.register::<UiInputLog>();
    registry.register::<UiWorldPanel>();
    registry.register::<UiWindowFocus>();
    registry.register_blob(CONSUMES);
    registry.register_blob(TOOLTIP_BLOB);
    shortcut::register(registry);
    handled_channel(registry);
    unhandled_channel(registry)
}

/// The `luna-ui::UnhandledInput` channel: copies of `InputEvent` records (decode them with
/// `InputEvent::from_bytes`) and their payloads that the UI left unhandled, in input order.
pub fn unhandled_channel(registry: &mut Registry) -> ChannelId {
    let mut record = InputEvent::descriptor();
    record.name = UNHANDLED_INPUT.into();
    registry
        .register_channel(ChannelDesc {
            record,
            capacity: 4096,
            payload_bytes: 1 << 16,
        })
        .expect("the UnhandledInput record is a valid descriptor")
}

/// One input record on its way to a node.
struct Routed<'a> {
    seq: u64,
    record: &'a InputEvent,
    /// The pointer in root units.
    at: [f32; 2],
    /// Not logged (releases the UI makes up when focus leaves the window).
    internal: bool,
}

/// What routing keeps between records (part of the module cache).
pub(crate) struct Router {
    input: Option<EventCursor>,
    unhandled: ChannelId,
    /// The pointer, physical pixels.
    pos: [f32; 2],
    /// Whether the pointer is over the window.
    inside: bool,
    hover: hover::Hover,
    capture: Option<Entity>,
    /// Buttons held on the capture (`PointerState::buttons` bits).
    mask: u32,
    touches: HashMap<u64, Entity>,
    /// The finger that drives the pointer while touch emulates the mouse.
    mouse_finger: Option<u64>,
    cursor: Option<u32>,
    drag: dnd::Arm,
    keys: keys::Keys,
    /// Reads the game's `UiHandledInput` marks.
    handled: EventCursor,
    wm: windows::Wm,
    tooltip: tooltip::Tooltip,
    /// The OS window the records come from (`NativeWindow` entity bits; 0 the main window).
    source: u64,
}

fn cause_of(r: &InputEvent) -> u32 {
    if r.cause == INPUT_CAUSE_AGENT {
        CAUSE_AGENT
    } else {
        CAUSE_POINTER
    }
}

fn signal(registry: &mut Registry, kind: &str, e: Entity, cause: u32) {
    let ev = event(registry, kind, cause, e);
    emit(registry, ev, &[]);
}

pub(crate) fn button_bit(registry: &Registry, code: u32) -> u32 {
    match registry.symbol_name(Symbol(code)) {
        Some("Left") => 1,
        Some("Right") => 2,
        Some("Middle") => 4,
        Some("Back") => 8,
        Some("Forward") => 16,
        _ => 0,
    }
}

/// Whether a touch record starts (`.0`) or ends (`.1`) its finger's touch.
pub(crate) fn touch_phase(registry: &Registry, r: &InputEvent) -> (bool, bool) {
    let phase = registry.symbol_name(Symbol(r.code));
    let down = phase == Some("Started");
    (down, matches!(phase, Some("Ended" | "Cancelled")))
}

/// Physical pixels `p` in `root`'s logical units.
fn to_root(registry: &Registry, root: Entity, p: [f32; 2]) -> [f32; 2] {
    let scale = registry.get::<UiRoot>(root).map_or(1.0, |r| r.scale);
    let scale = if scale > 0.0 { scale } else { 1.0 };
    [p[0] / scale, p[1] / scale]
}

fn record_bytes(r: &InputEvent) -> &[u8] {
    // SAFETY: `InputEvent` is `repr(C)` plain data without padding.
    unsafe {
        std::slice::from_raw_parts(r as *const InputEvent as *const u8, size_of::<InputEvent>())
    }
}

/// Delivers `ev` to `target` and up its ancestors; returns whether a node handled it.
///
/// This is where built-in widget behaviours receive pointer input: a behaviour keyed by a
/// component is called here for each node of the chain that has it and returns whether it
/// consumed the event, which ends delivery as a `MOUSE_STOP` node does.
fn deliver(registry: &mut Registry, _commands: &mut Commands, target: Entity, ev: &Routed) -> bool {
    let scroll = ev.record.kind == INPUT_WHEEL;
    let mut n = target;
    let mut at = ev.at;
    loop {
        if !registry.contains(n) {
            return false;
        }
        if hit::is_root(registry, n) {
            // Input a hosted root left unhandled goes on to its host.
            match widgets::subviewport::out_of(registry, n, at) {
                Some((h, p)) => (n, at) = (h, p),
                None => return false,
            }
            continue;
        }
        let f = hit::filter(registry, n);
        if f != MOUSE_IGNORE && !ev.internal && registry.get::<UiInputLog>(n).is_some() {
            let [x, y] = hit::local(registry, n, at).unwrap_or_default();
            let mut log = event(registry, "input", cause_of(ev.record), n);
            log.i = [ev.record.kind as i64, ev.seq as i64];
            log.f = [x as f64, y as f64, 0.0, 0.0];
            emit(registry, log, record_bytes(ev.record));
        }
        if f != MOUSE_IGNORE
            && (widgets::split::pointer(registry, n, ev.record, at)
                || widgets::range::pointer(registry, n, ev.record, at))
        {
            return true;
        }
        if f != MOUSE_IGNORE && widgets::joystick::touch(registry, n, ev.record, at) {
            return true;
        }
        if f != MOUSE_IGNORE && widgets::panner::pointer(registry, n, ev.record, at) {
            return true;
        }
        if f != MOUSE_IGNORE && widgets::graph::pointer(registry, n, ev.record, at) {
            return true;
        }
        if f != MOUSE_IGNORE && widgets::button::pointer(registry, n, ev.record, at) {
            return true;
        }
        if f != MOUSE_IGNORE && widgets::foldable::pointer(registry, n, ev.record, at) {
            return true;
        }
        if f != MOUSE_IGNORE
            && (widgets::line_edit::pointer(registry, n, ev.record, at)
                || widgets::spin_box::pointer(registry, n, ev.record, at))
        {
            return true;
        }
        if f != MOUSE_IGNORE && widgets::tabs::pointer(registry, n, ev.record, at) {
            return true;
        }
        if f != MOUSE_IGNORE && widgets::scroll::pointer(registry, n, ev.record, at) {
            return true;
        }
        if f != MOUSE_IGNORE && widgets::text_edit::mouse::pointer(registry, n, ev.record, at) {
            return true;
        }
        if f != MOUSE_IGNORE && widgets::item_list::pointer(registry, n, ev.record, at) {
            return true;
        }
        if f != MOUSE_IGNORE && widgets::rich_text::pointer(registry, n, ev.record, at) {
            return true;
        }
        if f != MOUSE_IGNORE && widgets::tree_view::pointer(registry, n, ev.record, at) {
            return true;
        }
        // Gestures are not pointer events: a stopping node never consumes them.
        let gesture = matches!(ev.record.kind, INPUT_PAN | INPUT_MAGNIFY);
        let force_pass = scroll
            && registry
                .get::<UiMouse>(n)
                .is_some_and(|m| m.force_pass_scroll);
        if f == MOUSE_STOP && !gesture && !force_pass {
            return true;
        }
        if hit::is_top(registry, n) {
            // A top-level node ends delivery in its root; a hosted root's host goes on.
            match widgets::subviewport::out_of(registry, n, at) {
                Some((h, p)) => (n, at) = (h, p),
                None => return false,
            }
            continue;
        }
        match tree::parent(registry, n) {
            Some(p) => n = p,
            None => return false,
        }
    }
}

impl Router {
    pub fn new(registry: &mut Registry) -> Self {
        dnd::init(registry);
        Router {
            input: None,
            unhandled: unhandled_channel(registry),
            pos: [0.0; 2],
            inside: true,
            hover: hover::Hover::default(),
            capture: None,
            mask: 0,
            touches: HashMap::new(),
            mouse_finger: None,
            cursor: None,
            drag: dnd::Arm::default(),
            keys: keys::Keys::default(),
            handled: {
                let ch = handled_channel(registry);
                registry.channel_cursor(ch)
            },
            wm: windows::Wm::default(),
            tooltip: tooltip::Tooltip::default(),
            source: 0,
        }
    }

    /// The native window the records come from; none for the main window.
    fn native(&self, registry: &Registry) -> Option<Entity> {
        Entity::from_bits(self.source).filter(|&w| {
            self.source != 0 && registry.contains(w) && overlay::is_native(registry, w)
        })
    }

    /// The node under `at` (screen units): in the native window the records come from, else
    /// as `find_control`.
    fn find(&self, registry: &mut Registry, at: [f32; 2]) -> Option<Entity> {
        match self.native(registry) {
            Some(w) => hit::find_in(registry, w, at),
            None => find_control(registry, at),
        }
    }

    /// The node under the pointer on a world panel; none for a native window's records.
    fn on_panel(&self, registry: &mut Registry) -> Option<Entity> {
        if self.source != 0 {
            return None;
        }
        panel::find(registry, self.pos)
    }

    /// Routes the input records sent since the last run.
    pub fn run(&mut self, registry: &mut Registry) {
        let Some(channel) = registry.channel_id(InputEvent::NAME) else {
            return;
        };
        let Some(root) = screen_root(registry) else {
            return;
        };
        widgets::subviewport::index(registry);
        let cursor = self
            .input
            .get_or_insert_with(|| registry.channel_cursor(channel));
        let read = match registry.read_events(cursor) {
            Ok(evs) => evs,
            Err(missed) => {
                log::warn!("ui routing missed {} input events", missed.lost);
                registry
                    .read_events(cursor)
                    .expect("the cursor was moved to the oldest event")
            }
        };
        let inputs: Vec<(u64, InputEvent, Box<[u8]>)> = read
            .map(|e| (e.seq, InputEvent::from_bytes(e.record), e.payload.into()))
            .collect();
        self.validate(registry, events::CAUSE_API);
        if dnd::dragging(registry) && !self.drag.seen {
            // A drag forced since the last pass takes the pointer from its capture.
            if let Some(c) = self.capture {
                widgets::button::end_press(registry, c, events::CAUSE_API);
            }
            self.capture = None;
            self.mask = 0;
        }
        let handled = handled::read(registry, &mut self.handled);
        // Each frame's records start in the main window.
        self.source = 0;
        events::dispatch(
            registry,
            inputs,
            |registry, commands, (seq, record, payload)| {
                let mut routed = record;
                if record.kind == INPUT_WINDOW {
                    self.source = record.id;
                } else if let Some(w) = self.native(registry) {
                    overlay::to_screen(registry, w, &mut routed);
                }
                if self.source != 0 && self.native(registry).is_none() {
                    // A window that closed since: its records reach no node.
                    let sent = registry.send_event(self.unhandled, record_bytes(&record), &payload);
                    sent.expect("UnhandledInput records fit their channel");
                } else if handled.contains(&seq) {
                    self.skip(registry, root, &routed);
                } else if !self.route(registry, commands, root, seq, &routed, &payload) {
                    let sent = registry.send_event(self.unhandled, record_bytes(&record), &payload);
                    sent.expect("UnhandledInput records fit their channel");
                }
            },
        );
        self.drag.seen = dnd::dragging(registry);
        self.tooltip_tick(registry);
        widgets::spin_box::tick(registry);
        widgets::color_picker::step(registry);
    }

    /// Drops what the tree no longer holds: hovered, captured and focused nodes that were
    /// hidden or removed; rebuilds the hover chain for changed filters.
    fn validate(&mut self, registry: &mut Registry, cause: u32) {
        if self
            .capture
            .is_some_and(|c| hit::shown_in(registry, c).is_none())
        {
            self.capture = None;
            self.mask = 0;
        }
        self.touches
            .retain(|_, e| hit::shown_in(registry, *e).is_some());
        self.hover.validate(registry, cause);
        for root in hit::screens(registry)
            .into_iter()
            .chain(overlay::windows(registry))
            .chain(widgets::subviewport::roots(registry))
        {
            focus::validate(registry, root, cause);
        }
        widgets::button::sync(registry);
    }

    /// A record the game handled: the hover and the held buttons follow it, nothing else.
    fn skip(&mut self, registry: &mut Registry, root: Entity, r: &InputEvent) {
        let cause = cause_of(r);
        match r.kind {
            INPUT_POINTER_MOVED => {
                self.pos = [r.x, r.y];
                self.update_hover(registry, root, cause);
            }
            INPUT_WHEEL => {
                self.update_hover(registry, root, cause);
            }
            INPUT_MOUSE_BUTTON => {
                self.update_hover(registry, root, cause);
                if r.flags & INPUT_PRESSED == 0 {
                    self.mask &= !button_bit(registry, r.code);
                    if self.mask == 0 {
                        self.capture = None;
                    }
                }
            }
            _ => {}
        }
    }

    /// The pointer in root units.
    fn at(&self, registry: &Registry, root: Entity) -> [f32; 2] {
        to_root(registry, root, self.pos)
    }

    /// The node receiving pointer input under the pointer: in the focused window or on the
    /// screen, else on the world panel the pointer's ray meets first.
    fn hit(&self, registry: &mut Registry, root: Entity) -> Option<Entity> {
        let at = self.at(registry, root);
        if let Some(w) = self.native(registry) {
            return hit::find_in(registry, w, at);
        }
        windows::target(registry, at).or_else(|| panel::find(registry, self.pos))
    }

    /// The pointer in the units of the root of `e`'s tree (through the hosts above it).
    fn point(&self, registry: &mut Registry, e: Entity) -> [f32; 2] {
        let top = widgets::subviewport::outermost(registry, e);
        let p = panel::point(registry, top, self.pos);
        widgets::subviewport::into(registry, e, p)
    }

    /// Routes one record; returns whether a node handled it.
    fn route(
        &mut self,
        registry: &mut Registry,
        commands: &mut Commands,
        root: Entity,
        seq: u64,
        r: &InputEvent,
        payload: &[u8],
    ) -> bool {
        let cause = cause_of(r);
        if r.kind == INPUT_ACCESSIBILITY {
            return a11y::route(registry, r, payload);
        }
        if let Some(handled) = self.windows(registry, root, r) {
            return handled;
        }
        let at = match r.kind {
            INPUT_POINTER_MOVED => to_root(registry, root, [r.x, r.y]),
            _ => self.at(registry, root),
        };
        if widgets::menu::route(registry, r, at, self.keys.apple) {
            return true;
        }
        match r.kind {
            INPUT_POINTER_MOVED => {
                let from = self.at(registry, root);
                self.pos = [r.x, r.y];
                self.motion(registry, commands, root, seq, r, from)
            }
            INPUT_POINTER_LEFT => {
                self.leave(registry, root, cause);
                false
            }
            INPUT_MOUSE_BUTTON => {
                let bit = button_bit(registry, r.code);
                self.update_hover(registry, root, cause);
                if r.flags & INPUT_PRESSED != 0 {
                    self.press(registry, commands, root, seq, r, bit)
                } else {
                    self.release(registry, commands, root, seq, r, bit)
                }
            }
            INPUT_WHEEL => {
                self.update_hover(registry, root, cause);
                let target = if self.mask != 0 {
                    self.capture
                } else {
                    self.hit(registry, root)
                };
                self.send(registry, commands, target, seq, r)
            }
            INPUT_MAGNIFY | INPUT_PAN => {
                let at = to_root(registry, root, [r.x, r.y]);
                let target = self.find(registry, at);
                let at = target.map_or(at, |t| widgets::subviewport::into(registry, t, at));
                let ev = Routed {
                    seq,
                    record: r,
                    at,
                    internal: false,
                };
                target.is_some_and(|t| deliver(registry, commands, t, &ev))
            }
            INPUT_TOUCH => self.touch(registry, commands, root, seq, r),
            INPUT_FOCUS_LOST => {
                self.drop_capture(registry, commands, seq, r);
                false
            }
            INPUT_KEY
            | INPUT_TEXT
            | INPUT_IME_START..=INPUT_IME_DELETE_SURROUNDING
            | INPUT_GAMEPAD_BUTTON
            | INPUT_GAMEPAD_AXIS => {
                // An OS window's keys go to its own focus owner.
                let to = self
                    .native(registry)
                    .or_else(|| overlay::focused_window(registry));
                self.keys
                    .route(registry, to.unwrap_or(root), seq, r, payload)
            }
            _ => false,
        }
    }

    fn send(
        &self,
        registry: &mut Registry,
        commands: &mut Commands,
        target: Option<Entity>,
        seq: u64,
        r: &InputEvent,
    ) -> bool {
        let Some(target) = target else {
            return false;
        };
        let at = self.point(registry, target);
        let ev = Routed {
            seq,
            record: r,
            at,
            internal: false,
        };
        deliver(registry, commands, target, &ev)
    }

    /// Hovers the node under the pointer and returns it.
    fn update_hover(
        &mut self,
        registry: &mut Registry,
        root: Entity,
        cause: u32,
    ) -> Option<Entity> {
        let at = self.at(registry, root);
        let window = match self.native(registry) {
            Some(w) => Some((w, windows::in_content(registry, w, at))),
            None => windows::window_under(registry, at),
        };
        let window = window.filter(|_| self.inside);
        let over = if self.inside {
            self.find(registry, at).or_else(|| self.on_panel(registry))
        } else {
            None
        };
        let content = window.filter(|w| w.1).map(|w| w.0);
        if content.is_some() {
            self.track_window(registry, content, cause);
        }
        self.hover.set(registry, over, cause);
        if content.is_none() {
            self.track_window(registry, None, cause);
        }
        over
    }

    /// The pointer left the window: the hover chain drops, capture stays.
    fn leave(&mut self, registry: &mut Registry, root: Entity, cause: u32) {
        if self.inside {
            self.inside = false;
            self.hover.drop_from(registry, 0, cause);
            self.track_window(registry, None, cause);
            self.cancel_tooltip(registry);
            // A native window's exit is its own, sent with the hover above.
            if self.source == 0 {
                signal(registry, "window_mouse_exited", root, cause);
            }
        }
    }

    fn motion(
        &mut self,
        registry: &mut Registry,
        commands: &mut Commands,
        root: Entity,
        seq: u64,
        r: &InputEvent,
        from: [f32; 2],
    ) -> bool {
        let cause = cause_of(r);
        let at = self.at(registry, root);
        if let Some(c) = self.capture
            && self.mask & LEFT != 0
            && self
                .drag
                .motion(registry, c, [at[0] - from[0], at[1] - from[1]], cause)
        {
            // The source loses the pointer and never sees the release.
            widgets::button::end_press(registry, c, cause);
            self.capture = None;
            self.mask = 0;
        }
        let size = registry.get::<UiRoot>(root).map_or([0.0; 2], |s| s.size);
        let inside = match self.native(registry) {
            Some(w) => windows::in_rect(registry, w, at),
            None => at[0] >= 0.0 && at[1] >= 0.0 && at[0] < size[0] && at[1] < size[1],
        };
        if !inside {
            self.leave(registry, root, cause);
        } else if !self.inside {
            self.inside = true;
            if self.source == 0 {
                signal(registry, "window_mouse_entered", root, cause);
            }
        }
        let under = self.update_hover(registry, root, cause);
        let over = self.capture.or_else(|| self.hit(registry, root));
        // shortcut: tooltips are embedded, so none shows over a native window.
        if self.source == 0 {
            self.tooltip_motion(registry, over, at);
        }
        let mut shape = over.map_or(ARROW, |o| {
            let at = self.point(registry, o);
            self.cursor_shape(registry, o, at)
        });
        if dnd::dragging(registry) {
            shape = dnd::over(registry, under, at, cause).unwrap_or(shape);
        }
        self.show_cursor(registry, shape);
        self.send(registry, commands, over, seq, r)
    }

    /// The cursor of the first node from `over` up that wants one other than the arrow and has
    /// the pointer in its rect (any while captured), stopping at a node that stops the mouse
    /// and at a top-level node.
    fn cursor_shape(&self, registry: &Registry, over: Entity, at: [f32; 2]) -> u8 {
        // Over a sub-viewport host the root it shows decides.
        if widgets::subviewport::draws(registry, over) {
            return ARROW;
        }
        let mut c = over;
        loop {
            let shape = if self.mask != 0 || hit::has_point(registry, c, at) {
                registry.get::<UiMouse>(c).map_or(ARROW, |m| m.cursor)
            } else {
                ARROW
            };
            if shape != ARROW || hit::filter(registry, c) == MOUSE_STOP || hit::is_top(registry, c)
            {
                return shape;
            }
            match tree::parent(registry, c) {
                Some(p) if !hit::is_root(registry, p) => c = p,
                _ => return shape,
            }
        }
    }

    fn show_cursor(&mut self, registry: &mut Registry, shape: u8) {
        let shape = shape as u32;
        if self.cursor == Some(shape) {
            return;
        }
        if let Some(platform) = registry.find_singleton(PLATFORM) {
            self.cursor = Some(shape);
            registry.insert(platform, (PointerCursor { shape },));
        }
    }

    fn press(
        &mut self,
        registry: &mut Registry,
        commands: &mut Commands,
        root: Entity,
        seq: u64,
        r: &InputEvent,
        bit: u32,
    ) -> bool {
        let cause = cause_of(r);
        if bit == RIGHT && dnd::dragging(registry) {
            dnd::drop_on(registry, None, None, cause);
            return true;
        }
        if self.mask != 0 && self.mask & bit == 0 {
            // Another button is held: this one joins the capture's mask.
            if self.capture.is_none() {
                return false;
            }
        } else {
            self.capture = self.hit(registry, root);
            if self.capture.is_none() {
                if bit == LEFT {
                    focus::click_away(registry, root);
                }
                return false;
            }
            if bit == LEFT {
                self.drag.press();
            }
        }
        self.mask |= bit;
        let target = self.capture.unwrap();
        if bit == LEFT {
            focus::click(registry, target, &self.hover.chain, cause);
        }
        let handled = self.send(registry, commands, Some(target), seq, r);
        if bit == LEFT && dnd::dragging(registry) {
            // A forced drag drops on the pressed node.
            let at = self.at(registry, root);
            dnd::drop_on(registry, Some(target), Some(at), cause);
        }
        handled
    }

    fn release(
        &mut self,
        registry: &mut Registry,
        commands: &mut Commands,
        root: Entity,
        seq: u64,
        r: &InputEvent,
        bit: u32,
    ) -> bool {
        if bit == LEFT && dnd::dragging(registry) {
            let at = self.at(registry, root);
            let on = if self.inside {
                self.find(registry, at)
            } else {
                None
            };
            dnd::drop_on(registry, on, Some(at), cause_of(r));
            let shape = on.map_or(ARROW, |o| self.cursor_shape(registry, o, at));
            self.show_cursor(registry, shape);
        }
        self.mask &= !bit;
        let Some(target) = self.capture else {
            return false;
        };
        if self.mask == 0 {
            self.capture = None;
        }
        self.send(registry, commands, Some(target), seq, r)
    }

    /// Focus left the window: the capture gets a release of each held button and ends.
    fn drop_capture(
        &mut self,
        registry: &mut Registry,
        commands: &mut Commands,
        seq: u64,
        r: &InputEvent,
    ) {
        let (Some(target), mask) = (self.capture.take(), std::mem::take(&mut self.mask)) else {
            return;
        };
        let at = self.point(registry, target);
        for (bit, name) in [(1, "Left"), (2, "Right"), (4, "Middle")] {
            if mask & bit != 0 {
                let release = InputEvent {
                    kind: INPUT_MOUSE_BUTTON,
                    code: registry.intern(name).0,
                    flags: 0,
                    ..*r
                };
                let ev = Routed {
                    seq,
                    record: &release,
                    at,
                    internal: true,
                };
                deliver(registry, commands, target, &ev);
            }
        }
    }

    fn touch(
        &mut self,
        registry: &mut Registry,
        commands: &mut Commands,
        root: Entity,
        seq: u64,
        r: &InputEvent,
    ) -> bool {
        let (down, up) = touch_phase(registry, r);
        let emulate = all::<UiSettings>(registry)
            .first()
            .is_some_and(|(_, s)| s.emulate_mouse_from_touch);
        if emulate {
            self.emulate_mouse(registry, commands, root, seq, r);
        }
        let at = to_root(registry, root, [r.x, r.y]);
        let target = if down {
            let t = self.find(registry, at);
            if let Some(t) = t {
                self.touches.insert(r.id, t);
            }
            t
        } else if up {
            self.touches.remove(&r.id)
        } else {
            match self.touches.get(&r.id) {
                Some(&t) => Some(t),
                None => self.find(registry, at),
            }
        };
        let at = target.map_or(at, |t| widgets::subviewport::into(registry, t, at));
        let ev = Routed {
            seq,
            record: r,
            at,
            internal: false,
        };
        target.is_some_and(|t| deliver(registry, commands, t, &ev))
    }

    /// The first finger down drives the pointer as the left button (Godot's
    /// `emulate_mouse_from_touch`).
    fn emulate_mouse(
        &mut self,
        registry: &mut Registry,
        commands: &mut Commands,
        root: Entity,
        seq: u64,
        r: &InputEvent,
    ) {
        let (down, up) = touch_phase(registry, r);
        let mine = self.mouse_finger == Some(r.id);
        if !(down && self.mouse_finger.is_none() || mine) {
            return;
        }
        let from = self.at(registry, root);
        self.pos = [r.x, r.y];
        if down || up {
            self.mouse_finger = down.then_some(r.id);
            let button = InputEvent {
                kind: INPUT_MOUSE_BUTTON,
                code: registry.intern("Left").0,
                flags: if down { INPUT_PRESSED } else { 0 },
                ..*r
            };
            self.update_hover(registry, root, cause_of(r));
            if down {
                self.press(registry, commands, root, seq, &button, LEFT);
            } else {
                self.release(registry, commands, root, seq, &button, LEFT);
            }
        } else {
            let moved = InputEvent {
                kind: INPUT_POINTER_MOVED,
                ..*r
            };
            self.motion(registry, commands, root, seq, &moved, from);
        }
    }
}

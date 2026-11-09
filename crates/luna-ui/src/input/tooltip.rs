//! Tooltips (Godot's viewport tooltip): resting the pointer on a node for
//! `UiSettings::tooltip_delay` seconds (real time) shows the text of its `luna-ui::tooltip` blob,
//! or of the nearest parent's, in a tooltip window at the pointer plus `tooltip_offset`.
//!
//! The timer restarts when the pointer moves onto another node or more than 5 units. A shown
//! tooltip closes when the text under the pointer changes, on any button press, gesture,
//! `ui_cancel` (handled then), when the pointer leaves the window or enters the tooltip, and
//! when its node hides. The tooltip is a `popup_panel` window with the theme variation
//! `TooltipPanel` holding a `label` of variation `TooltipLabel`, taking no focus and letting the
//! pointer through.

use luna_ecs::{Entity, World};
use web_time::Instant;

use super::Router;
use super::hit::{filter, is_top, shown_in};
use crate::overlay::*;
use crate::*;

/// Blob of a node: its tooltip text (UTF-8).
pub const TOOLTIP_BLOB: &str = "luna-ui::tooltip";

/// The tooltip timer and the shown tooltip (part of routing's module cache).
#[derive(Default)]
pub(crate) struct Tooltip {
    /// The node the timer runs for.
    control: Option<Entity>,
    /// Where the pointer was when the timer started (screen logical units).
    pos: [f32; 2],
    since: Option<Instant>,
    /// The text shown.
    text: String,
    /// The shown tooltip window.
    pub window: Option<Entity>,
}

/// The tooltip text at `e`: its blob's, else its parent's, stopping after a node that stops
/// the mouse and at a top-level node (Godot's `_gui_get_tooltip`), with the node holding it.
fn text_at(world: &mut World, e: Entity) -> (String, Entity) {
    let id = world.register_blob(TOOLTIP_BLOB);
    let mut x = e;
    loop {
        let own = String::from_utf8_lossy(world.blob(x, id).unwrap_or_default());
        // What the pointer is over in a rich text label goes before its own tooltip.
        let text = crate::widgets::rich_text::tooltip(world, x).unwrap_or(own.trim().to_string());
        if !text.is_empty() || filter(world, x) == MOUSE_STOP || is_top(world, x) {
            return (text, x);
        }
        match tree::parent(world, x).filter(|&p| world.get::<UiRoot>(p).is_none()) {
            Some(p) => x = p,
            None => return (text, x),
        }
    }
}

/// Spawns the tooltip window for `owner` showing `text`.
fn spawn_tooltip(world: &mut World, owner: Entity, text: &str) -> Option<Entity> {
    let w = spawn(world, "popup_panel", None).ok()?;
    let panel = world.intern("TooltipPanel").0;
    world.get_mut::<UiStyle>(w)?.variation = panel;
    let win = world.get_mut::<UiWindow>(w)?;
    win.owner = Some(owner);
    win.flags = (win.flags | WINDOW_NO_FOCUS | WINDOW_MOUSE_PASSTHROUGH) & !WINDOW_POPUP;
    let label = spawn(world, "label", Some(w)).ok()?;
    let variation = world.intern("TooltipLabel").0;
    world.get_mut::<UiStyle>(label)?.variation = variation;
    world.get_mut::<UiPlace>(label)?.anchors = [0.0, 0.0, 1.0, 1.0];
    text::set_text(world, label, text);
    Some(w)
}

impl Router {
    /// Pointer motion over `over` with no button held: re-checks a shown tooltip's text and
    /// starts the timer for a new node or a move of more than 5 units.
    pub(super) fn tooltip_motion(&mut self, world: &mut World, over: Option<Entity>, at: [f32; 2]) {
        let Some(over) = over.filter(|_| self.mask == 0) else {
            return;
        };
        let mut shown = false;
        if self.tooltip.window.is_some() {
            if text_at(world, over).0 != self.tooltip.text {
                self.cancel_tooltip(world);
            } else {
                shown = true;
            }
        }
        let t = &mut self.tooltip;
        let (dx, dy) = (t.pos[0] - at[0], t.pos[1] - at[1]);
        if !shown && (t.control != Some(over) || dx * dx + dy * dy > 25.0) {
            t.control = Some(over);
            t.pos = at;
            t.since = Some(Instant::now());
        }
    }

    /// Shows the tooltip once the timer ran out; drops it when its node hid or left the UI.
    pub(super) fn tooltip_tick(&mut self, world: &mut World) {
        let Some(control) = self.tooltip.control else {
            return;
        };
        if shown_in(world, control).is_none() {
            self.cancel_tooltip(world);
            return;
        }
        let delay = all::<UiSettings>(world)
            .first()
            .map_or(0.5, |(_, s)| s.tooltip_delay);
        let Some(since) = self.tooltip.since else {
            return;
        };
        if since.elapsed().as_secs_f32() < delay {
            return;
        }
        self.tooltip.since = None;
        let (text, owner) = text_at(world, control);
        if text.is_empty() {
            return;
        }
        if let Some(old) = self.tooltip.window.take()
            && world.contains(old)
        {
            world.despawn(old);
        }
        let Some(w) = spawn_tooltip(world, owner, &text) else {
            return;
        };
        self.tooltip.text = text;
        self.tooltip.window = Some(w);
        popup_tooltip(world, w, self.tooltip.pos).expect("the tooltip is a window root");
    }

    /// Stops the timer and removes a shown tooltip; returns whether one was shown.
    pub(super) fn cancel_tooltip(&mut self, world: &mut World) -> bool {
        let t = std::mem::take(&mut self.tooltip);
        match t.window {
            Some(w) if world.contains(w) => {
                world.despawn(w);
                true
            }
            _ => false,
        }
    }
}

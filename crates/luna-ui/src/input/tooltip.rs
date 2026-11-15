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

use luna_ecs::{Entity, Registry};
use web_time::Instant;

use super::Router;
use super::hit::{filter, is_top, shown_in};
use crate::overlay::*;
use crate::*;

/// Blob of a node: its tooltip text (UTF-8).
pub const TOOLTIP_BLOB: &str = "luna-ui::tooltip";

/// Sets node `e`'s tooltip: plain text into its `tooltip` blob, clearing its `UiText` tooltip,
/// or a message as that tooltip and `text_args`. False when `e` does not exist.
pub fn set_tooltip(registry: &mut Registry, e: Entity, text: impl Into<luna_i18n::Text>) -> bool {
    text::bind(registry, e, text.into(), TOOLTIP_BLOB, "@tooltip", |t| {
        &mut t.tooltip
    })
}

/// Node `e`'s tooltip: its bound message resolved, else its `tooltip` blob.
pub(crate) fn tooltip_of(registry: &Registry, e: Entity) -> String {
    let bound = text::resolved(registry, e, |r| r.tooltip.clone()).flatten();
    bound.unwrap_or_else(|| text::blob_string(registry, e, TOOLTIP_BLOB))
}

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
fn text_at(registry: &mut Registry, e: Entity) -> (String, Entity) {
    let mut x = e;
    loop {
        let own = tooltip_of(registry, x);
        // What the pointer is over in a rich text label goes before its own tooltip.
        let text =
            crate::widgets::rich_text::tooltip(registry, x).unwrap_or(own.trim().to_string());
        if !text.is_empty() || filter(registry, x) == MOUSE_STOP || is_top(registry, x) {
            return (text, x);
        }
        match tree::parent(registry, x).filter(|&p| registry.get::<UiRoot>(p).is_none()) {
            Some(p) => x = p,
            None => return (text, x),
        }
    }
}

/// Spawns the tooltip window for `owner` showing `text`.
fn spawn_tooltip(registry: &mut Registry, owner: Entity, text: &str) -> Option<Entity> {
    let w = spawn(registry, "popup_panel", None).ok()?;
    let panel = registry.intern("TooltipPanel").0;
    registry.get_mut::<UiStyle>(w)?.variation = panel;
    let win = registry.get_mut::<UiWindow>(w)?;
    win.owner = Some(owner);
    win.flags = (win.flags | WINDOW_NO_FOCUS | WINDOW_MOUSE_PASSTHROUGH) & !WINDOW_POPUP;
    let label = spawn(registry, "label", Some(w)).ok()?;
    let variation = registry.intern("TooltipLabel").0;
    registry.get_mut::<UiStyle>(label)?.variation = variation;
    registry.get_mut::<UiPlace>(label)?.anchors = [0.0, 0.0, 1.0, 1.0];
    text::set_text(registry, label, text);
    Some(w)
}

impl Router {
    /// Pointer motion over `over` with no button held: re-checks a shown tooltip's text and
    /// starts the timer for a new node or a move of more than 5 units.
    pub(super) fn tooltip_motion(
        &mut self,
        registry: &mut Registry,
        over: Option<Entity>,
        at: [f32; 2],
    ) {
        let Some(over) = over.filter(|_| self.mask == 0) else {
            return;
        };
        let mut shown = false;
        if self.tooltip.window.is_some() {
            if text_at(registry, over).0 != self.tooltip.text {
                self.cancel_tooltip(registry);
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
    pub(super) fn tooltip_tick(&mut self, registry: &mut Registry) {
        let Some(control) = self.tooltip.control else {
            return;
        };
        if shown_in(registry, control).is_none() {
            self.cancel_tooltip(registry);
            return;
        }
        let delay = all::<UiSettings>(registry)
            .first()
            .map_or(0.5, |(_, s)| s.tooltip_delay);
        let Some(since) = self.tooltip.since else {
            return;
        };
        if since.elapsed().as_secs_f32() < delay {
            return;
        }
        self.tooltip.since = None;
        let (text, owner) = text_at(registry, control);
        if text.is_empty() {
            return;
        }
        if let Some(old) = self.tooltip.window.take()
            && registry.contains(old)
        {
            registry.despawn(old);
        }
        let Some(w) = spawn_tooltip(registry, owner, &text) else {
            return;
        };
        self.tooltip.text = text;
        self.tooltip.window = Some(w);
        popup_tooltip(registry, w, self.tooltip.pos).expect("the tooltip is a window root");
    }

    /// Stops the timer and removes a shown tooltip; returns whether one was shown.
    pub(super) fn cancel_tooltip(&mut self, registry: &mut Registry) -> bool {
        let t = std::mem::take(&mut self.tooltip);
        match t.window {
            Some(w) if registry.contains(w) => {
                registry.despawn(w);
                true
            }
            _ => false,
        }
    }
}

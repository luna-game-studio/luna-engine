//! The hover chain: the hovered node and the ancestors the pointer is over with it (Godot's
//! `mouse_over` and `mouse_over_hierarchy`). Nodes in the chain have `STATE_HOVERED`, the
//! hovered node `STATE_HOVERED_SELF`; entering the chain emits `mouse_entered`, leaving it
//! `mouse_exited`, outermost first in and innermost first out.

use luna_ecs::{Entity, Registry};

use super::focus::set_state;
use super::hit::{filter, is_root, is_top};
use crate::events::{emit, event};
use crate::*;

#[derive(Default)]
pub(crate) struct Hover {
    /// The hovered node.
    pub over: Option<Entity>,
    /// The chain, outermost first.
    pub chain: Vec<Entity>,
}

fn signal(registry: &mut Registry, kind: &str, e: Entity, cause: u32) {
    let ev = event(registry, kind, cause, e);
    emit(registry, ev, &[]);
}

/// The UI parent of `e` unless it is a root.
fn up(registry: &Registry, e: Entity) -> Option<Entity> {
    tree::parent(registry, e).filter(|&p| !is_root(registry, p))
}

/// The sub-viewport host of the root of `e`'s tree when it routes into it.
fn host(registry: &Registry, e: Entity) -> Option<Entity> {
    let h = widgets::subviewport::tree_host(registry, e)?;
    widgets::subviewport::hosted(registry, h).map(|_| h)
}

impl Hover {
    /// The hovered node leaves, and the chain from index `until` on, innermost first.
    pub fn drop_from(&mut self, registry: &mut Registry, until: usize, cause: u32) {
        if let Some(o) = self.over.take()
            && registry.contains(o)
        {
            set_state(registry, o, STATE_HOVERED_SELF, false);
        }
        for &c in self.chain[until.min(self.chain.len())..].iter().rev() {
            if registry.contains(c) {
                set_state(registry, c, STATE_HOVERED, false);
                signal(registry, "mouse_exited", c, cause);
            }
        }
        self.chain.truncate(until);
    }

    /// Makes `over` the hovered node: the chain keeps what it shares with `over`'s ancestors up
    /// to a node that stops the mouse or a top-level node, the rest leaves and the new part
    /// enters (Godot: `Viewport::_update_mouse_over`).
    pub fn set(&mut self, registry: &mut Registry, over: Option<Entity>, cause: u32) {
        if over == self.over && (over.is_some() || self.chain.is_empty()) {
            return;
        }
        let mut common = None;
        let mut entering = Vec::new();
        let mut x = over;
        while let Some(a) = x {
            let f = filter(registry, a);
            if f != MOUSE_IGNORE {
                if let Some(k) = self.chain.iter().position(|&c| c == a) {
                    common = Some(k);
                    break;
                }
                entering.push(a);
            }
            // The chain goes on from the host of a root a sub-viewport host shows.
            let stop = f == MOUSE_STOP || is_top(registry, a);
            x = (!stop)
                .then(|| up(registry, a))
                .flatten()
                .or_else(|| host(registry, a));
        }
        self.drop_from(registry, common.map_or(0, |k| k + 1), cause);
        let Some(o) = over else { return };
        self.over = Some(o);
        for &a in entering.iter().rev() {
            self.chain.push(a);
            set_state(registry, a, STATE_HOVERED, true);
            signal(registry, "mouse_entered", a, cause);
        }
        set_state(registry, o, STATE_HOVERED_SELF, true);
    }

    /// Rebuilds the chain above the hovered node after filters or top-level flags changed,
    /// without the pointer moving (Godot: `Viewport::_gui_update_mouse_over`).
    pub fn refresh(&mut self, registry: &mut Registry, cause: u32) {
        let Some(over) = self.over else { return };
        if self.chain.is_empty() {
            return;
        }
        let (mut kept, mut entering, mut leaving) = (Vec::new(), Vec::new(), Vec::new());
        let (mut removing, mut reached_top) = (false, false);
        let mut x = Some(over);
        while let Some(a) = x {
            let f = filter(registry, a);
            let found = self.chain.iter().position(|&c| c == a);
            if let Some(k) = found
                && (removing || f == MOUSE_IGNORE)
            {
                leaving.push(k);
            }
            if found == Some(0) {
                if removing {
                    break;
                }
                reached_top = true;
            }
            if !removing && f != MOUSE_IGNORE {
                kept.push(a);
                if found.is_none() {
                    entering.push(a);
                }
            }
            if f == MOUSE_STOP || is_top(registry, a) {
                if reached_top {
                    break;
                }
                removing = true;
            }
            x = up(registry, a).or_else(|| {
                // The host's part of the chain does not depend on the root's.
                let h = host(registry, a);
                removing &= h.is_none();
                h
            });
        }
        if leaving.is_empty() && entering.is_empty() {
            return;
        }
        if leaving.first() == Some(&(self.chain.len() - 1)) {
            set_state(registry, over, STATE_HOVERED_SELF, false);
            self.over = None;
        }
        for &k in &leaving {
            let c = self.chain[k];
            set_state(registry, c, STATE_HOVERED, false);
            signal(registry, "mouse_exited", c, cause);
        }
        kept.reverse();
        self.chain = kept;
        for &a in entering.iter().rev() {
            set_state(registry, a, STATE_HOVERED, true);
            signal(registry, "mouse_entered", a, cause);
        }
    }

    /// Drops the part of the chain that left the UI or was hidden, then rebuilds the rest for
    /// changed filters and top-level flags.
    pub fn validate(&mut self, registry: &mut Registry, cause: u32) {
        let gone = |e: &Entity| super::hit::shown_in(registry, *e).is_none();
        if let Some(k) = self.chain.iter().position(gone) {
            self.drop_from(registry, k, cause);
        } else if self.over.as_ref().is_some_and(gone) {
            self.drop_from(registry, self.chain.len(), cause);
        }
        self.refresh(registry, cause);
    }
}

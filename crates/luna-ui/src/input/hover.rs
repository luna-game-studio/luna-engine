//! The hover chain: the hovered node and the ancestors the pointer is over with it (Godot's
//! `mouse_over` and `mouse_over_hierarchy`). Nodes in the chain have `STATE_HOVERED`, the
//! hovered node `STATE_HOVERED_SELF`; entering the chain emits `mouse_entered`, leaving it
//! `mouse_exited`, outermost first in and innermost first out.

use luna_ecs::{Entity, World};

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

fn signal(world: &mut World, kind: &str, e: Entity, cause: u32) {
    let ev = event(world, kind, cause, e);
    emit(world, ev, &[]);
}

/// The UI parent of `e` unless it is a root.
fn up(world: &World, e: Entity) -> Option<Entity> {
    tree::parent(world, e).filter(|&p| !is_root(world, p))
}

/// The sub-viewport host of the root of `e`'s tree when it routes into it.
fn host(world: &World, e: Entity) -> Option<Entity> {
    let h = widgets::subviewport::tree_host(world, e)?;
    widgets::subviewport::hosted(world, h).map(|_| h)
}

impl Hover {
    /// The hovered node leaves, and the chain from index `until` on, innermost first.
    pub fn drop_from(&mut self, world: &mut World, until: usize, cause: u32) {
        if let Some(o) = self.over.take()
            && world.contains(o)
        {
            set_state(world, o, STATE_HOVERED_SELF, false);
        }
        for &c in self.chain[until.min(self.chain.len())..].iter().rev() {
            if world.contains(c) {
                set_state(world, c, STATE_HOVERED, false);
                signal(world, "mouse_exited", c, cause);
            }
        }
        self.chain.truncate(until);
    }

    /// Makes `over` the hovered node: the chain keeps what it shares with `over`'s ancestors up
    /// to a node that stops the mouse or a top-level node, the rest leaves and the new part
    /// enters (Godot: `Viewport::_update_mouse_over`).
    pub fn set(&mut self, world: &mut World, over: Option<Entity>, cause: u32) {
        if over == self.over && (over.is_some() || self.chain.is_empty()) {
            return;
        }
        let mut common = None;
        let mut entering = Vec::new();
        let mut x = over;
        while let Some(a) = x {
            let f = filter(world, a);
            if f != MOUSE_IGNORE {
                if let Some(k) = self.chain.iter().position(|&c| c == a) {
                    common = Some(k);
                    break;
                }
                entering.push(a);
            }
            // The chain goes on from the host of a root a sub-viewport host shows.
            let stop = f == MOUSE_STOP || is_top(world, a);
            x = (!stop)
                .then(|| up(world, a))
                .flatten()
                .or_else(|| host(world, a));
        }
        self.drop_from(world, common.map_or(0, |k| k + 1), cause);
        let Some(o) = over else { return };
        self.over = Some(o);
        for &a in entering.iter().rev() {
            self.chain.push(a);
            set_state(world, a, STATE_HOVERED, true);
            signal(world, "mouse_entered", a, cause);
        }
        set_state(world, o, STATE_HOVERED_SELF, true);
    }

    /// Rebuilds the chain above the hovered node after filters or top-level flags changed,
    /// without the pointer moving (Godot: `Viewport::_gui_update_mouse_over`).
    pub fn refresh(&mut self, world: &mut World, cause: u32) {
        let Some(over) = self.over else { return };
        if self.chain.is_empty() {
            return;
        }
        let (mut kept, mut entering, mut leaving) = (Vec::new(), Vec::new(), Vec::new());
        let (mut removing, mut reached_top) = (false, false);
        let mut x = Some(over);
        while let Some(a) = x {
            let f = filter(world, a);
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
            if f == MOUSE_STOP || is_top(world, a) {
                if reached_top {
                    break;
                }
                removing = true;
            }
            x = up(world, a).or_else(|| {
                // The host's part of the chain does not depend on the root's.
                let h = host(world, a);
                removing &= h.is_none();
                h
            });
        }
        if leaving.is_empty() && entering.is_empty() {
            return;
        }
        if leaving.first() == Some(&(self.chain.len() - 1)) {
            set_state(world, over, STATE_HOVERED_SELF, false);
            self.over = None;
        }
        for &k in &leaving {
            let c = self.chain[k];
            set_state(world, c, STATE_HOVERED, false);
            signal(world, "mouse_exited", c, cause);
        }
        kept.reverse();
        self.chain = kept;
        for &a in entering.iter().rev() {
            set_state(world, a, STATE_HOVERED, true);
            signal(world, "mouse_entered", a, cause);
        }
    }

    /// Drops the part of the chain that left the UI or was hidden, then rebuilds the rest for
    /// changed filters and top-level flags.
    pub fn validate(&mut self, world: &mut World, cause: u32) {
        let gone = |e: &Entity| super::hit::shown_in(world, *e).is_none();
        if let Some(k) = self.chain.iter().position(gone) {
            self.drop_from(world, k, cause);
        } else if self.over.as_ref().is_some_and(gone) {
            self.drop_from(world, self.chain.len(), cause);
        }
        self.refresh(world, cause);
    }
}

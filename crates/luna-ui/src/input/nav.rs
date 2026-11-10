//! Focus navigation: the next and previous node in tree order and the nearest node in a
//! direction (Godot: `Control::find_next_valid_focus`, `find_prev_valid_focus`,
//! `_get_focus_neighbor`).
//!
//! A root's children and top-level nodes are root controls. The search for the next or
//! previous node stays inside the root control it starts in, except that the children of a root
//! cycle into one another; the search in a direction looks at the root control's subtree.

use std::collections::HashSet;

use luna_ecs::{Entity, Registry};

use super::focus::{self, mode};
use super::hit::{self, is_top, visible_in_tree};
use crate::layout::arrangers::Arranger;
use crate::*;

/// `UiFocus::neighbors` indices.
pub const SIDE_LEFT: usize = 0;
pub const SIDE_TOP: usize = 1;
pub const SIDE_RIGHT: usize = 2;
pub const SIDE_BOTTOM: usize = 3;

/// Neighbour overrides followed before the search gives up (Godot's limit).
const MAX_NEIGHBOR_SEARCH: u32 = 512;
const CMP_EPSILON: f32 = 0.00001;

/// The UI parent of `e` unless it is a root.
fn parent_control(registry: &Registry, e: Entity) -> Option<Entity> {
    tree::parent(registry, e).filter(|&p| !hit::is_root(registry, p))
}

/// The root `e` is a child of.
fn parent_window(registry: &Registry, e: Entity) -> Option<Entity> {
    tree::parent(registry, e).filter(|&p| hit::is_root(registry, p))
}

/// A root's child or a top-level node.
fn root_control(registry: &Registry, e: Entity) -> bool {
    is_top(registry, e) || parent_control(registry, e).is_none()
}

/// Visible and not top level: a node the tree-order search walks into.
fn walkable(registry: &Registry, e: Entity) -> bool {
    visible_in_tree(registry, e) && !is_top(registry, e)
}

/// Whether `e` may take focus now (visible, focus mode click or all).
pub(crate) fn focusable(registry: &Registry, e: Entity) -> bool {
    registry.contains(e)
        && visible_in_tree(registry, e)
        && matches!(mode(registry, e), FOCUS_CLICK | FOCUS_ALL)
}

fn index(registry: &Registry, parent: Entity, e: Entity) -> usize {
    let kids = tree::children(registry, parent);
    kids.iter().position(|&c| c == e).unwrap_or(0)
}

/// The next node after `from`'s subtree in its root control.
fn next_control(registry: &Registry, from: Entity) -> Option<Entity> {
    if is_top(registry, from) {
        return None;
    }
    let parent = parent_control(registry, from)?;
    let kids = tree::children(registry, parent);
    let at = kids.iter().position(|&c| c == from)?;
    match kids[at + 1..].iter().find(|&&c| walkable(registry, c)) {
        Some(&c) => Some(c),
        None => next_control(registry, parent),
    }
}

/// The node with focus mode all after `this` in tree order, or `UiFocus::next` when it may take
/// focus.
pub fn find_next_valid_focus(registry: &Registry, this: Entity) -> Option<Entity> {
    if let Some(n) = registry.get::<UiFocus>(this).and_then(|f| f.next)
        && focusable(registry, n)
    {
        return Some(n);
    }
    let mut from = this;
    let mut checked = HashSet::from([from]);
    let mut window_next = None;
    loop {
        let first_child = tree::children(registry, from)
            .into_iter()
            .find(|&c| walkable(registry, c));
        let next = match first_child.or_else(|| next_control(registry, from)) {
            Some(n) => n,
            None => {
                // Nothing further in this root control: wrap to its top or the root's next child.
                let mut top = this;
                while !root_control(registry, top) {
                    top = parent_control(registry, top)?;
                }
                match parent_window(registry, top) {
                    Some(win) => {
                        let kids = tree::children(registry, win);
                        let start = *window_next.get_or_insert_with(|| index(registry, win, top));
                        let n = kids.len();
                        let found = (1..=n)
                            .map(|i| (start + i) % n)
                            .find(|&i| walkable(registry, kids[i]));
                        let i = found?;
                        window_next = Some(i);
                        kids[i]
                    }
                    None => top,
                }
            }
        };
        if focus::navigable(registry, next) {
            return Some(next);
        }
        if !checked.insert(next) {
            return None;
        }
        from = next;
    }
}

/// The last node of `from`'s subtree in tree order.
fn prev_control(registry: &Registry, from: Entity) -> Entity {
    let kids = tree::children(registry, from);
    match kids.into_iter().rev().find(|&c| walkable(registry, c)) {
        Some(c) => prev_control(registry, c),
        None => from,
    }
}

/// The node with focus mode all before `this` in tree order, or `UiFocus::prev` when it may take
/// focus.
pub fn find_prev_valid_focus(registry: &Registry, this: Entity) -> Option<Entity> {
    if let Some(p) = registry.get::<UiFocus>(this).and_then(|f| f.prev)
        && focusable(registry, p)
    {
        return Some(p);
    }
    let mut from = this;
    let mut checked = HashSet::from([from]);
    let mut window_prev = None;
    loop {
        let prev = match parent_control(registry, from).filter(|_| !is_top(registry, from)) {
            None => {
                let in_window = parent_window(registry, from).and_then(|win| {
                    let kids = tree::children(registry, win);
                    let start = *window_prev.get_or_insert_with(|| index(registry, win, from));
                    let n = kids.len();
                    let i = (1..=n)
                        .map(|i| (start + n * 2 - i) % n)
                        .find(|&i| walkable(registry, kids[i]))?;
                    window_prev = Some(i);
                    Some(prev_control(registry, kids[i]))
                });
                in_window.unwrap_or_else(|| prev_control(registry, from))
            }
            Some(parent) => {
                let kids = tree::children(registry, parent);
                let at = kids.iter().position(|&c| c == from).unwrap_or(0);
                match kids[..at].iter().rev().find(|&&c| walkable(registry, c)) {
                    Some(&c) => prev_control(registry, c),
                    None => parent,
                }
            }
        };
        if focus::navigable(registry, prev) {
            return Some(prev);
        }
        if !checked.insert(prev) {
            return None;
        }
        from = prev;
    }
}

/// `e`'s rect in root space as Godot's `get_global_rect`: (position, end).
fn global_rect(registry: &Registry, e: Entity) -> ([f32; 2], [f32; 2]) {
    let x = registry.get::<UiGlobal>(e).map_or(IDENTITY, |g| g.xform);
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    ([x[4], x[5]], [x[4] + size[0], x[5] + size[1]])
}

fn dot(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

fn center((p, end): ([f32; 2], [f32; 2])) -> [f32; 2] {
    [(p[0] + end[0]) / 2.0, (p[1] + end[1]) / 2.0]
}

/// The node `side` of `this` (a `SIDE_*` value): its neighbour override, else the nearest node
/// with focus mode all in that direction within its root control.
pub fn find_focus_neighbor(registry: &Registry, this: Entity, side: usize) -> Option<Entity> {
    neighbor(registry, this, side, 0)
}

fn neighbor(registry: &Registry, this: Entity, side: usize, count: u32) -> Option<Entity> {
    if count >= MAX_NEIGHBOR_SEARCH {
        return None;
    }
    if let Some(n) = registry
        .get::<UiFocus>(this)
        .and_then(|f| f.neighbors[side])
    {
        if !registry.contains(n) {
            return None;
        }
        if focusable(registry, n) {
            return Some(n);
        }
        return neighbor(registry, n, side, count + 1);
    }
    let dir = [[-1.0, 0.0], [0.0, -1.0], [1.0, 0.0], [0.0, 1.0]][side];
    let rect = global_rect(registry, this);
    let min = dot(dir, rect.0).max(dot(dir, rect.1));
    let mut base = this;
    while !root_control(registry, base) {
        base = parent_control(registry, base)?;
    }
    let mut search = Search {
        this,
        dir,
        rect,
        min,
        best: None,
        dist: 1e14,
    };
    search.visit(registry, base);
    search.best
}

/// Godot's `_window_find_focus_neighbor` without the scroll container clamping.
// shortcut: no scroll container clamps the search; add it with scroll containers.
struct Search {
    this: Entity,
    dir: [f32; 2],
    rect: ([f32; 2], [f32; 2]),
    min: f32,
    best: Option<Entity>,
    dist: f32,
}

impl Search {
    fn visit(&mut self, registry: &Registry, at: Entity) {
        let in_container =
            Arranger::of(registry, at).is_some() && focus::is_ancestor(registry, at, self.this);
        if at != self.this && mode(registry, at) == FOCUS_ALL && !in_container {
            self.consider(registry, at);
        }
        for c in tree::children(registry, at) {
            if !is_top(registry, c) && visible_in_tree(registry, c) {
                self.visit(registry, c);
            }
        }
    }

    fn consider(&mut self, registry: &Registry, c: Entity) {
        let r = global_rect(registry, c);
        let max = dot(self.dir, r.0).max(dot(self.dir, r.1));
        if max <= self.min + CMP_EPSILON {
            return;
        }
        let (cc, pc) = (center(r), center(self.rect));
        let origin = [cc[0] - pc[0], cc[1] - pc[1]];
        let size = |(p, e): ([f32; 2], [f32; 2]), i: usize| e[i] - p[i];
        let ab = |i: usize| origin[i].abs() - 0.5 * size(r, i) - 0.5 * size(self.rect, i);
        let d2 = [ab(0), ab(1)]
            .iter()
            .map(|v| v.max(0.0).powi(2))
            .sum::<f32>();
        let cross = |v: [f32; 2]| (self.dir[0] * v[1] - self.dir[1] * v[0]).abs();
        match self.best {
            Some(_) if d2 > self.dist => {}
            Some(best) if d2 == self.dist => {
                let bc = center(global_rect(registry, best));
                if cross(origin) < cross([bc[0] - pc[0], bc[1] - pc[1]]) {
                    self.best = Some(c);
                }
            }
            _ => {
                self.dist = d2;
                self.best = Some(c);
            }
        }
    }
}

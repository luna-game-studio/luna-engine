//! Hit testing: the node under a point, as Godot's `gui_find_control`.

use std::collections::HashMap;

use luna_ecs::{ChangeFeed, ChangeLogKey, Entity, Poll, Registry};

use crate::*;

/// `UiMouse::behavior_recursive` values: the parent's (roots: enabled), off for the subtree
/// (its nodes ignore the mouse and receive nothing), on for the subtree.
pub const MOUSE_BEHAVIOR_INHERITED: u8 = 0;
pub const MOUSE_BEHAVIOR_DISABLED: u8 = 1;
pub const MOUSE_BEHAVIOR_ENABLED: u8 = 2;

pub(crate) fn is_root(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiRoot>(e).is_some()
}

pub(crate) fn is_top(registry: &Registry, e: Entity) -> bool {
    registry
        .get::<UiNode>(e)
        .is_some_and(|n| n.flags & NODE_TOP_LEVEL != 0)
}

fn mouse(registry: &Registry, e: Entity) -> UiMouse {
    registry.get::<UiMouse>(e).copied().unwrap_or_default()
}

/// Whether the mouse filter of `e` applies; a disabled `behavior_recursive` turns it off for
/// the subtree.
pub(crate) fn enabled(registry: &Registry, e: Entity) -> bool {
    let mut x = e;
    loop {
        match mouse(registry, x).behavior_recursive {
            MOUSE_BEHAVIOR_DISABLED => return false,
            MOUSE_BEHAVIOR_ENABLED => return true,
            _ => match tree::parent(registry, x) {
                Some(p) => x = p,
                None => return true,
            },
        }
    }
}

/// The mouse filter of `e` with `behavior_recursive` applied.
pub(crate) fn filter(registry: &Registry, e: Entity) -> u8 {
    filter_with(registry, e, enabled(registry, e))
}

fn filter_with(registry: &Registry, e: Entity, enabled: bool) -> u8 {
    if enabled {
        mouse(registry, e).filter
    } else {
        MOUSE_IGNORE
    }
}

fn enabled_below(registry: &Registry, e: Entity, parent: bool) -> bool {
    match mouse(registry, e).behavior_recursive {
        MOUSE_BEHAVIOR_DISABLED => false,
        MOUSE_BEHAVIOR_ENABLED => true,
        _ => parent,
    }
}

fn visible(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiCanvas>(e).is_none_or(|c| c.visible)
}

/// The top of `e`'s tree when `e` and every node above it are visible.
fn visible_top(registry: &Registry, e: Entity) -> Option<Entity> {
    let mut x = e;
    loop {
        if !visible(registry, x) {
            return None;
        }
        match tree::parent(registry, x) {
            Some(p) => x = p,
            None => return Some(x),
        }
    }
}

pub(crate) fn visible_in_tree(registry: &Registry, e: Entity) -> bool {
    visible_top(registry, e).is_some()
}

/// The root of `e`'s tree when `e` exists and is visible in it.
pub(crate) fn shown_in(registry: &Registry, e: Entity) -> Option<Entity> {
    let top = visible_top(registry, e).filter(|_| registry.contains(e))?;
    is_root(registry, top).then_some(top)
}

/// `p` (root units) in the space of `e`'s rect; `None` when its transform is singular.
pub(crate) fn local(registry: &Registry, e: Entity, p: [f32; 2]) -> Option<[f32; 2]> {
    let [a, b, c, d, x, y] = registry.get::<UiGlobal>(e).map_or(IDENTITY, |g| g.xform);
    let det = a * d - b * c;
    if det == 0.0 {
        return None;
    }
    let (dx, dy) = (p[0] - x, p[1] - y);
    Some([(dx * d - dy * c) / det, (a * dy - b * dx) / det])
}

/// Whether `p` (root units) lies in the rect of `e`.
pub(crate) fn has_point(registry: &Registry, e: Entity, p: [f32; 2]) -> bool {
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    local(registry, e, p).is_some_and(|[x, y]| {
        widgets::button::mask_hit(registry, e, [x, y])
            .or_else(|| widgets::foldable::has_point(registry, e, [x, y]))
            .or_else(|| widgets::graph_frame::has_point(registry, e, [x, y]))
            .unwrap_or(x >= 0.0 && y >= 0.0 && x < size[0] && y < size[1])
    })
}

/// What hit tests keep between calls until a node moves, resizes, shows or hides or the tree
/// changes: each searched subtree's bounds and each root's searched nodes.
pub(crate) static HITS: luna_app::Slot<Hits> = luna_app::Slot::new();

pub(crate) struct Hits {
    feed: ChangeFeed,
    /// The bounding box (root units: x0, y0, x1, y1) of a node's rect and its descendants'.
    bounds: HashMap<Entity, [f32; 4]>,
    roots: HashMap<Entity, Vec<Entity>>,
    kids: HashMap<Entity, Vec<(Entity, [f32; 4])>>,
}

impl Hits {
    pub(crate) fn new(registry: &mut Registry) -> Self {
        registry.register::<UiGlobal>();
        registry.register::<UiRect>();
        registry.register::<UiCanvas>();
        registry.register::<UiNode>();
        registry.register::<luna_ecs::Hierarchy>();
        Hits {
            feed: ChangeFeed::default(),
            bounds: HashMap::new(),
            roots: HashMap::new(),
            kids: HashMap::new(),
        }
    }

    /// Forgets everything once anything it was computed from changed.
    fn refresh(&mut self, registry: &mut Registry) {
        let changed = matches!(
            self.feed.poll(registry, |w| {
                vec![
                    ChangeLogKey::Component(w.register::<UiGlobal>()),
                    ChangeLogKey::Component(w.register::<UiRect>()),
                    ChangeLogKey::Component(w.register::<UiCanvas>()),
                    ChangeLogKey::Component(w.register::<UiNode>()),
                    ChangeLogKey::Component(w.register::<luna_ecs::Hierarchy>()),
                ]
            }),
            Poll::Missed | Poll::Changed(_)
        );
        if changed {
            self.bounds.clear();
            self.roots.clear();
            self.kids.clear();
        }
    }

    fn bound(&mut self, registry: &Registry, e: Entity) -> [f32; 4] {
        if let Some(&b) = self.bounds.get(&e) {
            return b;
        }
        let [a, b, c, d, x, y] = registry.get::<UiGlobal>(e).map_or(IDENTITY, |g| g.xform);
        let [w, h] = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
        let mut out = [x, y, x, y];
        for [u, v] in [[w, 0.0], [0.0, h], [w, h]] {
            let (px, py) = (a * u + c * v + x, b * u + d * v + y);
            out = [
                out[0].min(px),
                out[1].min(py),
                out[2].max(px),
                out[3].max(py),
            ];
        }
        for k in tree::children(registry, e) {
            let kb = self.bound(registry, k);
            out = [
                out[0].min(kb[0]),
                out[1].min(kb[1]),
                out[2].max(kb[2]),
                out[3].max(kb[3]),
            ];
        }
        self.bounds.insert(e, out);
        out
    }

    /// Whether nothing of `e`'s subtree can hold `p`.
    fn misses(&mut self, registry: &Registry, e: Entity, p: [f32; 2]) -> bool {
        outside(self.bound(registry, e), p)
    }

    /// The children of `e` a search enters (not top-level ones), last first, those whose
    /// subtree may hold `p`.
    fn kids(&mut self, registry: &Registry, e: Entity, p: [f32; 2]) -> Vec<Entity> {
        if !self.kids.contains_key(&e) {
            let kids = tree::children(registry, e).into_iter().rev();
            let kids: Vec<_> = kids.filter(|&c| !is_top(registry, c)).collect();
            let kids = kids
                .into_iter()
                .map(|c| (c, self.bound(registry, c)))
                .collect();
            self.kids.insert(e, kids);
        }
        let kids = self.kids[&e].iter();
        kids.filter(|(_, b)| !outside(*b, p))
            .map(|&(c, _)| c)
            .collect()
    }
}

fn outside([x0, y0, x1, y1]: [f32; 4], p: [f32; 2]) -> bool {
    p[0] < x0 || p[1] < y0 || p[0] > x1 || p[1] > y1
}

/// The topmost node of `e`'s subtree (top-level descendants aside) under `p`.
fn find_at(
    registry: &mut Registry,
    e: Entity,
    p: [f32; 2],
    parent_enabled: bool,
    hits: &mut Option<Hits>,
) -> Option<Entity> {
    if hits.as_mut().is_some_and(|h| h.misses(registry, e, p)) {
        return None;
    }
    if !visible(registry, e) || local(registry, e, p).is_none() {
        return None;
    }
    let on = enabled_below(registry, e, parent_enabled);
    let clips = registry.get::<UiCanvas>(e).is_some_and(|c| c.clip_contents);
    if !clips || has_point(registry, e, p) {
        let kids = match hits {
            Some(h) => h.kids(registry, e, p),
            None => tree::children(registry, e).into_iter().rev().collect(),
        };
        for c in kids {
            if is_top(registry, c) {
                continue;
            }
            if let Some(hit) = find_at(registry, c, p, on, hits) {
                return Some(hit);
            }
        }
    }
    let hit = filter_with(registry, e, on) != MOUSE_IGNORE && has_point(registry, e, p);
    // A sub-viewport host is hit through the nodes of the root it shows.
    hit.then(|| widgets::subviewport::find(registry, e, p).unwrap_or(e))
}

/// The nodes searched one after another under `root`: its children and its visible
/// top-level descendants, in tree order.
fn hit_roots(registry: &Registry, root: Entity) -> Vec<Entity> {
    let mut out = Vec::new();
    let kids = tree::children(registry, root).into_iter().rev();
    let mut stack: Vec<(Entity, bool)> = kids.map(|c| (c, true)).collect();
    while let Some((e, child_of_root)) = stack.pop() {
        if !visible(registry, e) {
            continue;
        }
        if child_of_root || is_top(registry, e) {
            out.push(e);
        }
        let kids = tree::children(registry, e).into_iter().rev();
        stack.extend(kids.map(|c| (c, false)));
    }
    out
}

/// The node under `p` (root units) in `root`'s tree.
pub(crate) fn find_in(registry: &mut Registry, root: Entity, p: [f32; 2]) -> Option<Entity> {
    let input = registry
        .get::<UiRoot>(root)
        .is_some_and(|r| r.flags & ROOT_DISABLE_INPUT == 0);
    if !input || !visible(registry, root) {
        return None;
    }
    // Black bars and the space around a window hold none of its content.
    if overlay::clips_input(registry, root) && !has_point(registry, root, p) {
        return None;
    }
    // Taken, not borrowed: a sub-viewport host searches its hosted root from inside the search.
    let mut hits = HITS.take(registry);
    let searched = match &mut hits {
        Some(h) => {
            h.refresh(registry);
            h.roots
                .entry(root)
                .or_insert_with(|| hit_roots(registry, root))
                .clone()
        }
        None => hit_roots(registry, root),
    };
    let found = searched
        .into_iter()
        .rev()
        .find_map(|e| find_at(registry, e, p, enabled(registry, e), &mut hits));
    if let Some(h) = hits {
        HITS.put(registry, h);
    }
    found
}

/// Gives `registry` the hit test cache; the returned owner keeps it.
pub(crate) fn own(registry: &mut Registry) -> std::sync::Arc<dyn std::any::Any + Send + Sync> {
    let hits = Hits::new(registry);
    HITS.own(registry, Some(hits))
}

/// The screen roots, the highest layer first.
pub(crate) fn screens(registry: &mut Registry) -> Vec<Entity> {
    let mut roots: Vec<_> = all::<UiRoot>(registry)
        .into_iter()
        .filter(|(e, r)| r.kind == ROOT_SCREEN && tree::parent(registry, *e).is_none())
        .collect();
    roots.sort_by_key(|(_, r)| std::cmp::Reverse(r.layer));
    roots.into_iter().map(|(e, _)| e).collect()
}

/// The UI node under `p` (logical units of the screen), as last laid out: the topmost shown
/// window whose rect (with its title bar and resize margins) holds `p`, else screen roots by
/// layer, the highest first; within a tree later siblings before earlier ones and children
/// before their parent. Hidden nodes and nodes that ignore the mouse are never found, though
/// their children are; a node that clips its contents hides its children outside its rect
/// (Godot: `Viewport::gui_find_control`).
pub fn find_control(registry: &mut Registry, p: [f32; 2]) -> Option<Entity> {
    // A window over `p` hides the screen; only its content holds nodes.
    if let Some((w, content)) = super::windows::window_under(registry, p) {
        return content.then(|| find_in(registry, w, p)).flatten();
    }
    screens(registry)
        .into_iter()
        .find_map(|root| find_in(registry, root, p))
}

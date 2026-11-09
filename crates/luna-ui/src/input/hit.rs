//! Hit testing: the node under a point, as Godot's `gui_find_control`.

use luna_ecs::{Entity, World};

use crate::*;

/// `UiMouse::behavior_recursive` values: the parent's (roots: enabled), off for the subtree
/// (its nodes ignore the mouse and receive nothing), on for the subtree.
pub const MOUSE_BEHAVIOR_INHERITED: u8 = 0;
pub const MOUSE_BEHAVIOR_DISABLED: u8 = 1;
pub const MOUSE_BEHAVIOR_ENABLED: u8 = 2;

pub(crate) fn is_root(world: &World, e: Entity) -> bool {
    world.get::<UiRoot>(e).is_some()
}

pub(crate) fn is_top(world: &World, e: Entity) -> bool {
    world
        .get::<UiNode>(e)
        .is_some_and(|n| n.flags & NODE_TOP_LEVEL != 0)
}

fn mouse(world: &World, e: Entity) -> UiMouse {
    world.get::<UiMouse>(e).copied().unwrap_or_default()
}

/// Whether the mouse filter of `e` applies; a disabled `behavior_recursive` turns it off for
/// the subtree.
pub(crate) fn enabled(world: &World, e: Entity) -> bool {
    let mut x = e;
    loop {
        match mouse(world, x).behavior_recursive {
            MOUSE_BEHAVIOR_DISABLED => return false,
            MOUSE_BEHAVIOR_ENABLED => return true,
            _ => match tree::parent(world, x) {
                Some(p) => x = p,
                None => return true,
            },
        }
    }
}

/// The mouse filter of `e` with `behavior_recursive` applied.
pub(crate) fn filter(world: &World, e: Entity) -> u8 {
    filter_with(world, e, enabled(world, e))
}

fn filter_with(world: &World, e: Entity, enabled: bool) -> u8 {
    if enabled {
        mouse(world, e).filter
    } else {
        MOUSE_IGNORE
    }
}

fn enabled_below(world: &World, e: Entity, parent: bool) -> bool {
    match mouse(world, e).behavior_recursive {
        MOUSE_BEHAVIOR_DISABLED => false,
        MOUSE_BEHAVIOR_ENABLED => true,
        _ => parent,
    }
}

fn visible(world: &World, e: Entity) -> bool {
    world.get::<UiCanvas>(e).is_none_or(|c| c.visible)
}

/// The top of `e`'s tree when `e` and every node above it are visible.
fn visible_top(world: &World, e: Entity) -> Option<Entity> {
    let mut x = e;
    loop {
        if !visible(world, x) {
            return None;
        }
        match tree::parent(world, x) {
            Some(p) => x = p,
            None => return Some(x),
        }
    }
}

pub(crate) fn visible_in_tree(world: &World, e: Entity) -> bool {
    visible_top(world, e).is_some()
}

/// The root of `e`'s tree when `e` exists and is visible in it.
pub(crate) fn shown_in(world: &World, e: Entity) -> Option<Entity> {
    let top = visible_top(world, e).filter(|_| world.contains(e))?;
    is_root(world, top).then_some(top)
}

/// `p` (root units) in the space of `e`'s rect; `None` when its transform is singular.
pub(crate) fn local(world: &World, e: Entity, p: [f32; 2]) -> Option<[f32; 2]> {
    let [a, b, c, d, x, y] = world.get::<UiGlobal>(e).map_or(IDENTITY, |g| g.xform);
    let det = a * d - b * c;
    if det == 0.0 {
        return None;
    }
    let (dx, dy) = (p[0] - x, p[1] - y);
    Some([(dx * d - dy * c) / det, (a * dy - b * dx) / det])
}

/// Whether `p` (root units) lies in the rect of `e`.
pub(crate) fn has_point(world: &World, e: Entity, p: [f32; 2]) -> bool {
    let size = world.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    local(world, e, p).is_some_and(|[x, y]| {
        widgets::button::mask_hit(world, e, [x, y])
            .or_else(|| widgets::foldable::has_point(world, e, [x, y]))
            .or_else(|| widgets::graph_frame::has_point(world, e, [x, y]))
            .unwrap_or(x >= 0.0 && y >= 0.0 && x < size[0] && y < size[1])
    })
}

/// The topmost node of `e`'s subtree (top-level descendants aside) under `p`.
fn find_at(world: &World, e: Entity, p: [f32; 2], parent_enabled: bool) -> Option<Entity> {
    if !visible(world, e) || local(world, e, p).is_none() {
        return None;
    }
    let on = enabled_below(world, e, parent_enabled);
    let clips = world.get::<UiCanvas>(e).is_some_and(|c| c.clip_contents);
    if !clips || has_point(world, e, p) {
        for c in tree::children(world, e).into_iter().rev() {
            if is_top(world, c) {
                continue;
            }
            if let Some(hit) = find_at(world, c, p, on) {
                return Some(hit);
            }
        }
    }
    let hit = filter_with(world, e, on) != MOUSE_IGNORE && has_point(world, e, p);
    // A sub-viewport host is hit through the nodes of the root it shows.
    hit.then(|| widgets::subviewport::find(world, e, p).unwrap_or(e))
}

/// The nodes searched one after another under `root`: its children and its visible
/// top-level descendants, in tree order.
fn hit_roots(world: &World, root: Entity) -> Vec<Entity> {
    let mut out = Vec::new();
    let kids = tree::children(world, root).into_iter().rev();
    let mut stack: Vec<(Entity, bool)> = kids.map(|c| (c, true)).collect();
    while let Some((e, child_of_root)) = stack.pop() {
        if !visible(world, e) {
            continue;
        }
        if child_of_root || is_top(world, e) {
            out.push(e);
        }
        let kids = tree::children(world, e).into_iter().rev();
        stack.extend(kids.map(|c| (c, false)));
    }
    out
}

/// The node under `p` (root units) in `root`'s tree.
pub(crate) fn find_in(world: &World, root: Entity, p: [f32; 2]) -> Option<Entity> {
    let input = world
        .get::<UiRoot>(root)
        .is_some_and(|r| r.flags & ROOT_DISABLE_INPUT == 0);
    if !input || !visible(world, root) {
        return None;
    }
    // Black bars and the space around a window hold none of its content.
    if overlay::clips_input(world, root) && !has_point(world, root, p) {
        return None;
    }
    hit_roots(world, root)
        .into_iter()
        .rev()
        .find_map(|e| find_at(world, e, p, enabled(world, e)))
}

/// The screen roots, the highest layer first.
pub(crate) fn screens(world: &mut World) -> Vec<Entity> {
    let mut roots: Vec<_> = all::<UiRoot>(world)
        .into_iter()
        .filter(|(e, r)| r.kind == ROOT_SCREEN && tree::parent(world, *e).is_none())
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
pub fn find_control(world: &mut World, p: [f32; 2]) -> Option<Entity> {
    // A window over `p` hides the screen; only its content holds nodes.
    if let Some((w, content)) = super::windows::window_under(world, p) {
        return content.then(|| find_in(world, w, p)).flatten();
    }
    screens(world)
        .into_iter()
        .find_map(|root| find_in(world, root, p))
}

//! Tree edits that keep all five `UiNode` links consistent, the repair of links around nodes
//! despawned without [`despawn_recursive`], and the request components.

use std::collections::{HashMap, HashSet};

use luna_ecs::{ChangeCursor, Component, Entity, World};

use crate::*;

/// The node's links, or an error naming the entity.
pub fn node(world: &World, e: Entity) -> Result<UiNode, String> {
    world
        .get::<UiNode>(e)
        .copied()
        .ok_or_else(|| format!("entity {} is not a UI node", e.to_bits()))
}

fn links(world: &mut World, e: Entity) -> &mut UiNode {
    world.get_mut::<UiNode>(e).unwrap()
}

pub fn parent(world: &World, e: Entity) -> Option<Entity> {
    world.get::<UiNode>(e)?.parent
}

/// The children of `e` in order.
pub fn children(world: &World, e: Entity) -> Vec<Entity> {
    let mut out = Vec::new();
    let mut c = world.get::<UiNode>(e).and_then(|n| n.first_child);
    while let Some(x) = c {
        out.push(x);
        c = world.get::<UiNode>(x).and_then(|n| n.next_sibling);
    }
    out
}

/// Makes `child` a child of `parent`, before `before` (a child of `parent`) or last. A node
/// already in the tree moves with its subtree.
pub fn attach(
    world: &mut World,
    child: Entity,
    parent: Entity,
    before: Option<Entity>,
) -> Result<(), String> {
    node(world, child)?;
    node(world, parent)?;
    let mut a = Some(parent);
    while let Some(x) = a {
        if x == child {
            return Err(format!(
                "cannot attach {} under itself or its descendant {}",
                child.to_bits(),
                parent.to_bits()
            ));
        }
        a = self::parent(world, x);
    }
    if let Some(b) = before
        && (b == child || self::parent(world, b) != Some(parent))
    {
        return Err(format!(
            "`before` {} is not another child of {}",
            b.to_bits(),
            parent.to_bits()
        ));
    }
    detach(world, child);
    let prev = match before {
        Some(b) => node(world, b)?.prev_sibling,
        None => node(world, parent)?.last_child,
    };
    match prev {
        Some(p) => links(world, p).next_sibling = Some(child),
        None => links(world, parent).first_child = Some(child),
    }
    match before {
        Some(b) => links(world, b).prev_sibling = Some(child),
        None => links(world, parent).last_child = Some(child),
    }
    let n = links(world, child);
    n.parent = Some(parent);
    n.prev_sibling = prev;
    n.next_sibling = before;
    Ok(())
}

/// Takes `e` (with its subtree) out of its parent's children. No-op for a node without parent.
pub fn detach(world: &mut World, e: Entity) {
    let Ok(n) = node(world, e) else { return };
    let Some(parent) = n.parent else { return };
    match n.prev_sibling {
        Some(p) => links(world, p).next_sibling = n.next_sibling,
        None => links(world, parent).first_child = n.next_sibling,
    }
    match n.next_sibling {
        Some(x) => links(world, x).prev_sibling = n.prev_sibling,
        None => links(world, parent).last_child = n.prev_sibling,
    }
    let n = links(world, e);
    n.parent = None;
    n.prev_sibling = None;
    n.next_sibling = None;
}

/// Moves `e` before its sibling-to-be `before` under `before`'s parent.
pub fn move_before(world: &mut World, e: Entity, before: Entity) -> Result<(), String> {
    let parent = self::parent(world, before)
        .ok_or_else(|| format!("entity {} has no parent", before.to_bits()))?;
    attach(world, e, parent, Some(before))
}

/// Detaches `e` and despawns it with its whole subtree.
pub fn despawn_recursive(world: &mut World, e: Entity) {
    detach(world, e);
    let mut stack = vec![e];
    while let Some(x) = stack.pop() {
        stack.extend(children(world, x));
        world.despawn(x);
    }
}

/// Repairs links that point at despawned entities: children of a despawned node are despawned
/// with their subtrees, siblings around it are relinked in their previous order.
pub(crate) struct Repair {
    cursor: ChangeCursor,
    /// Last seen links of every node, to bridge over despawned siblings.
    seen: HashMap<Entity, UiNode>,
    scan: bool,
}

impl Repair {
    pub fn new(world: &mut World) -> Self {
        let id = world.register::<UiNode>();
        let cursor = world.track_changes(id);
        Repair {
            cursor,
            seen: all::<UiNode>(world).into_iter().collect(),
            scan: true,
        }
    }

    pub fn run(&mut self, world: &mut World) {
        match world.read_changes(&mut self.cursor) {
            None => self.scan = true,
            Some(changed) => {
                for &e in changed {
                    match world.get::<UiNode>(e) {
                        Some(n) => {
                            self.seen.insert(e, *n);
                        }
                        None => self.scan = true,
                    }
                }
            }
        }
        if std::mem::take(&mut self.scan) {
            self.repair(world);
        }
    }

    fn repair(&mut self, world: &mut World) {
        let nodes = all::<UiNode>(world);
        let gone = |x: Option<Entity>| x.is_some_and(|x| world.get::<UiNode>(x).is_none());
        let mut by_parent: HashMap<Entity, Vec<Entity>> = HashMap::new();
        let mut orphans = Vec::new();
        let mut broken = Vec::new();
        for (e, n) in &nodes {
            if let Some(p) = n.parent {
                by_parent.entry(p).or_default().push(*e);
            }
            if gone(n.parent) {
                orphans.push(*e);
            } else if gone(n.prev_sibling) || gone(n.next_sibling) {
                broken.extend(n.parent);
            }
            if gone(n.first_child) || gone(n.last_child) {
                broken.push(*e);
            }
        }
        let mut stack = orphans;
        while let Some(x) = stack.pop() {
            stack.extend(by_parent.get(&x).into_iter().flatten());
            world.despawn(x);
        }
        let mut done = HashSet::new();
        for p in broken {
            if world.contains(p) && done.insert(p) {
                let order = self.order(world, p, by_parent.get(&p).map_or(&[][..], |v| v));
                relink(world, p, &order);
            }
        }
        self.seen.retain(|e, _| world.get::<UiNode>(*e).is_some());
    }

    /// The live children of `p` in their last known order: the sibling chain, bridged over
    /// despawned nodes by their last seen links, or (for a node never seen) to the sibling
    /// whose `prev_sibling` it is; children it misses follow at the end.
    fn order(&self, world: &World, p: Entity, kids: &[Entity]) -> Vec<Entity> {
        let resolve = |y: Option<Entity>| match y {
            Some(y) if world.get::<UiNode>(y).is_none() && !self.seen.contains_key(&y) => kids
                .iter()
                .copied()
                .find(|&k| world.get::<UiNode>(k).unwrap().prev_sibling == Some(y)),
            y => y,
        };
        let next = |x: Entity| {
            resolve(match world.get::<UiNode>(x) {
                Some(n) => n.next_sibling,
                None => self.seen.get(&x).and_then(|n| n.next_sibling),
            })
        };
        let mut order = Vec::new();
        let mut visited = HashSet::new();
        let mut c = resolve(world.get::<UiNode>(p).and_then(|n| n.first_child));
        while let Some(x) = c {
            if !visited.insert(x) {
                break;
            }
            if parent(world, x) == Some(p) {
                order.push(x);
            }
            c = next(x);
        }
        let reached: HashSet<Entity> = order.iter().copied().collect();
        order.extend(kids.iter().filter(|k| !reached.contains(k)));
        order
    }
}

/// Rewrites the child links of `p` to `order`.
fn relink(world: &mut World, p: Entity, order: &[Entity]) {
    let n = links(world, p);
    n.first_child = order.first().copied();
    n.last_child = order.last().copied();
    for (i, &c) in order.iter().enumerate() {
        let n = links(world, c);
        n.prev_sibling = i.checked_sub(1).map(|j| order[j]);
        n.next_sibling = order.get(i + 1).copied();
    }
}

enum Request {
    Attach(UiAttach),
    Detach,
    Despawn,
    Spawn(UiSpawnKind),
}

fn pending<T: Component>(
    world: &mut World,
    out: &mut Vec<(u32, Entity, Request)>,
    f: impl Fn(T) -> Request,
) {
    let id = world.register::<T>();
    for (e, r) in all::<T>(world) {
        let tick = world.changed_tick(e, id).unwrap();
        out.push((tick, e, f(r)));
        world.remove::<T>(e);
    }
}

/// Applies the request components in the order they were inserted and removes them. A request
/// that fails is logged and dropped.
pub(crate) fn apply_requests(world: &mut World) {
    let mut reqs = Vec::new();
    pending::<UiSpawnKind>(world, &mut reqs, Request::Spawn);
    pending::<UiAttach>(world, &mut reqs, Request::Attach);
    pending::<UiDetach>(world, &mut reqs, |_| Request::Detach);
    pending::<UiDespawn>(world, &mut reqs, |_| Request::Despawn);
    // Ticks order requests across runs; requests inserted in one run share a tick and keep the
    // order above (spawn, attach, detach, despawn).
    reqs.sort_by_key(|r| r.0);
    for (_, e, r) in reqs {
        let res = match r {
            Request::Attach(UiAttach {
                parent: Some(p),
                before,
            }) => attach(world, e, p, before),
            Request::Attach(_) | Request::Detach => {
                detach(world, e);
                Ok(())
            }
            Request::Despawn => {
                despawn_recursive(world, e);
                Ok(())
            }
            Request::Spawn(s) => spawn_request(world, e, s),
        };
        if let Err(msg) = res {
            log::warn!("luna.ui: request on entity {} failed: {msg}", e.to_bits());
        }
    }
}

fn spawn_request(world: &mut World, e: Entity, s: UiSpawnKind) -> Result<(), String> {
    let kind = names(world).name(s.kind).unwrap_or("").to_string();
    kinds::insert_kind(world, e, &kind)?;
    match s.parent {
        Some(p) => attach(world, e, p, s.before),
        None => Ok(()),
    }
}

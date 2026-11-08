//! The UI tree: the World's hierarchy restricted to UI nodes. Edit it with `World::attach`,
//! `detach` and `move_before`; `World::despawn` takes a node's subtree along.

use luna_ecs::{Entity, World};

use crate::*;

/// The node's flags, or an error naming the entity.
pub fn node(world: &World, e: Entity) -> Result<UiNode, String> {
    world
        .get::<UiNode>(e)
        .copied()
        .ok_or_else(|| format!("entity {} is not a UI node", e.to_bits()))
}

/// The parent of `e` when it is a UI node; a node under any other entity tops its own tree.
pub fn parent(world: &World, e: Entity) -> Option<Entity> {
    world
        .parent(e)
        .filter(|&p| world.get::<UiNode>(p).is_some())
}

/// The UI node children of `e` in order.
pub fn children(world: &World, e: Entity) -> Vec<Entity> {
    let kids = world.children(e);
    kids.filter(|&c| world.get::<UiNode>(c).is_some()).collect()
}

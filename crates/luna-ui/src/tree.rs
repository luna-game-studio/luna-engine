//! The UI tree: the Registry's hierarchy restricted to UI nodes. Edit it with `Registry::attach`,
//! `detach` and `move_before`; `Registry::despawn` takes a node's subtree along.

use luna_ecs::{Entity, Registry};

use crate::*;

/// The node's flags, or an error naming the entity.
pub fn node(registry: &Registry, e: Entity) -> Result<UiNode, String> {
    registry
        .get::<UiNode>(e)
        .copied()
        .ok_or_else(|| format!("entity {} is not a UI node", e.to_bits()))
}

/// The parent of `e` when it is a UI node; a node under any other entity tops its own tree.
pub fn parent(registry: &Registry, e: Entity) -> Option<Entity> {
    registry
        .parent(e)
        .filter(|&p| registry.get::<UiNode>(p).is_some())
}

/// The UI node children of `e` in order.
pub fn children(registry: &Registry, e: Entity) -> Vec<Entity> {
    let kids = registry.children(e);
    kids.filter(|&c| registry.get::<UiNode>(c).is_some())
        .collect()
}

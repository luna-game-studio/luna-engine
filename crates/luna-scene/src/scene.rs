//! Scenes and prefabs. A scene is a tree of entities saved by [`World::snapshot_tree`] (its
//! binary form) or written as JSON; a prefab is a scene whose entities carry the core tag
//! [`Prefab`], so queries skip them, and [`instantiate`] copies it.

use luna_ecs::{EcsError, Entity, Prefab, World, component};

component! {
    /// Identity of an entity that stays the same across files and sessions.
    pub struct Guid { pub value: [u32; 4] }
}

component! {
    /// On the root of a prefab's copy: the prefab it was copied from.
    pub struct PrefabInstance { pub prefab: Option<Entity> }
}

/// Spawns the entities of a binary scene as new ones and attaches its root under `parent`.
/// When the root is a prefab, every loaded entity is tagged [`Prefab`]. Returns the root.
pub fn load(world: &mut World, scene: &[u8], parent: Option<Entity>) -> Result<Entity, EcsError> {
    let loaded: Vec<Entity> = world.load_remapped(scene)?.into_iter().map(|p| p.1).collect();
    let root = root_of(world, &loaded)?;
    if world.get::<Prefab>(root).is_some() {
        for &e in &loaded {
            world.insert(e, (Prefab {},));
        }
    }
    if let Some(p) = parent {
        world.attach(root, p, None)?;
    }
    Ok(root)
}

/// Copies the tree of `prefab` with its blobs, entity fields that point inside the tree pointing
/// at the copies, drops the [`Prefab`] tag from the copies, records [`PrefabInstance`] on the
/// copy's root and attaches it under `parent`. Returns the copy's root.
pub fn instantiate(
    world: &mut World,
    prefab: Entity,
    parent: Option<Entity>,
) -> Result<Entity, EcsError> {
    let scene = world.snapshot_tree(prefab)?;
    let copies: Vec<Entity> = world.load_remapped(&scene)?.into_iter().map(|p| p.1).collect();
    let root = root_of(world, &copies)?;
    for &e in &copies {
        world.remove::<Prefab>(e);
    }
    world.insert(root, (PrefabInstance { prefab: Some(prefab) },));
    if let Some(p) = parent {
        world.attach(root, p, None)?;
    }
    Ok(root)
}

/// The one loaded entity without a parent.
fn root_of(world: &World, loaded: &[Entity]) -> Result<Entity, EcsError> {
    let mut roots = loaded.iter().filter(|&&e| world.parent(e).is_none());
    match (roots.next(), roots.next()) {
        (Some(&r), None) => Ok(r),
        _ => Err(EcsError::InvalidSnapshot(
            "a scene has exactly one root".into(),
        )),
    }
}

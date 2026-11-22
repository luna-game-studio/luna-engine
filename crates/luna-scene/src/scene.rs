//! Scenes and prefabs. A scene is a tree of entities saved by [`Registry::snapshot_tree`] (its
//! binary form) or as an entity file (`crate::text`); a prefab is a scene whose entities carry the core tag
//! [`Prefab`], so queries skip them, and [`instantiate`] copies it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use luna_abi::status;
use luna_app::{Api, ApiRegistry};
use luna_ecs::{
    BlobId, Component, ComponentFlags, ComponentId, EcsError, Entity, Prefab, Registry, component,
};

use crate::asset_ref::{self, ASSET_REFS_BLOB, AssetRef};
use crate::database::TREE_REVISIONS_BLOB;

/// The blob codec of each blob name that has one: an API table whose entry 0 decodes the value
/// in an entity's [`VALUE_BLOB`] into the named blob and entry 1 encodes the other way, both
/// taking a [`BlobRef`].
pub type Codecs = BTreeMap<String, Api>;

/// The blob through which codecs exchange one value of the data model as JSON
/// (`{"kind": "box"}`).
pub const VALUE_BLOB: &str = "luna-scene::value";
/// Codec entry that turns the value into blob bytes.
pub const DECODE: u32 = 0;
/// Codec entry that turns blob bytes into the value.
pub const ENCODE: u32 = 1;

component! {
    /// The input of a codec entry: the entity and the blob id it converts.
    pub struct BlobRef { pub entity: Option<Entity>, pub blob: u32 }
}

component! {
    /// The id of an asset entity, the same across files and sessions: 50 bits, which files
    /// write as 10 characters (`luna_data::AssetId`).
    pub struct AssetId { pub id: u64 }
}

/// The 10 characters; an id of 2^50 or above, which no tool makes, as its number.
impl std::fmt::Display for AssetId {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match luna_data::AssetId::from_bits(self.id) {
            Some(id) => id.fmt(f),
            None => self.id.fmt(f),
        }
    }
}

component! {
    /// An entity's local name: unique among its siblings, so a path of names finds a part of an
    /// asset or an instance.
    pub struct Name { #[symbol] pub name: u32 }
}

component! {
    /// On the root of a prefab's copy: the prefab it was copied from.
    pub struct PrefabInstance { pub prefab: Option<Entity> }
}

/// Spawns the entities of a binary scene as new ones and attaches its root under `parent`.
/// When the root is a prefab, every loaded entity is tagged [`Prefab`]. Assets the tree reaches
/// that are stubs are loaded again before it returns. Returns the root.
pub fn load(
    registry: &mut Registry,
    scene: &[u8],
    parent: Option<Entity>,
) -> Result<Entity, EcsError> {
    check_alive(registry, parent)?;
    let loaded = spawn(registry, scene)?;
    let root = root_of(registry, &loaded)?;
    if registry.get::<Prefab>(root).is_some() {
        for &e in &loaded {
            registry.insert(e, (Prefab {},));
        }
    }
    if let Some(p) = parent {
        registry.attach(root, p, None)?;
    }
    crate::residency::reload_named(registry, &loaded);
    Ok(root)
}

/// Copies the tree of `prefab` with its blobs, entity fields that point inside the tree pointing
/// at the copies and the others at the same entities, drops the [`Prefab`] tag from the copies
/// and the asset's [`AssetId`], `Asset` and payload record from the copy's root, records
/// [`PrefabInstance`] on the copy's root and attaches it under `parent`. Assets the copies reach
/// that are stubs are loaded again before it returns. Returns the copy's root.
pub fn instantiate(
    registry: &mut Registry,
    prefab: Entity,
    parent: Option<Entity>,
) -> Result<Entity, EcsError> {
    check_alive(registry, parent)?;
    let tree: Vec<Entity> = std::iter::once(prefab)
        .chain(registry.descendants(prefab))
        .collect();
    let scene = registry.snapshot_tree(prefab)?;
    let pairs = registry.load_remapped(&scene)?;
    let revisions = registry.blob_id(TREE_REVISIONS_BLOB);
    // The snapshot numbers the tree in pre-order and clears references that leave it.
    for &(saved, copy) in &pairs {
        asset_ref::keep_empty(registry, tree[saved.index() as usize], copy);
    }
    let copies: Vec<Entity> = pairs.into_iter().map(|p| p.1).collect();
    let root = root_of(registry, &copies)?;
    for &e in &copies {
        registry.remove::<Prefab>(e);
        if let Some(blob) = revisions {
            registry.remove_blob(e, blob);
        }
    }
    unmark_copy(registry, root);
    registry.insert(
        root,
        (PrefabInstance {
            prefab: Some(prefab),
        },),
    );
    if let Some(p) = parent {
        registry.attach(root, p, None)?;
    }
    crate::residency::reload_named(registry, &copies);
    Ok(root)
}

/// The binary form of the tree of `root` ([`Registry::snapshot_tree`]). Entity fields that point
/// outside the tree at an asset, or at a part of one, keep pointing at it by id
/// ([`ASSET_REFS_BLOB`]); other references outside the tree are cleared.
pub fn save(registry: &Registry, root: Entity) -> Result<Vec<u8>, EcsError> {
    let scene = registry.snapshot_tree(root)?;
    let tree: Vec<Entity> = std::iter::once(root)
        .chain(registry.descendants(root))
        .collect();
    let has_revisions = registry
        .blob_id(TREE_REVISIONS_BLOB)
        .is_some_and(|b| tree.iter().any(|&e| registry.blob(e, b).is_some()));
    let inside: HashSet<Entity> = tree.iter().copied().collect();
    let mut held = Vec::new();
    for (i, &e) in tree.iter().enumerate() {
        let mut refs = Vec::new();
        for (id, desc) in registry.components() {
            if desc.flags.contains(ComponentFlags::TRANSIENT)
                || desc.flags.contains(ComponentFlags::MANAGED)
            {
                continue;
            }
            for slot in asset_ref::slots_of(registry, e, id) {
                let Some((asset, part)) = slot
                    .target
                    .filter(|t| !inside.contains(t))
                    .and_then(|t| asset_ref::asset_of(registry, t))
                else {
                    continue;
                };
                let id = registry.get::<AssetId>(asset).unwrap().id;
                refs.push(AssetRef {
                    component: desc.name.clone(),
                    field: slot.field.to_string(),
                    element: slot.element,
                    id,
                    path: crate::database::asset_path(registry, id).unwrap_or_default(),
                    part,
                });
            }
        }
        if !refs.is_empty() {
            held.push((i as u32, refs));
        }
    }
    if held.is_empty() && !has_revisions {
        return Ok(scene);
    }
    // The snapshot numbers the tree in pre-order; its copy in a scratch Registry carries the blobs.
    let mut w = Registry::new();
    let copies: HashMap<u32, Entity> = w
        .load_remapped(&scene)?
        .into_iter()
        .map(|(old, new)| (old.index(), new))
        .collect();
    if let Some(blob) = w.blob_id(TREE_REVISIONS_BLOB) {
        for &e in copies.values() {
            w.remove_blob(e, blob);
        }
    }
    if !held.is_empty() {
        let blob = w.register_blob(ASSET_REFS_BLOB);
        for (i, refs) in held {
            w.set_blob(copies[&i], blob, asset_ref::write_refs(&refs));
        }
    }
    w.snapshot_tree(copies[&0])
}

/// Drops the [`AssetId`], `Asset` and payload record a copy's root took from the asset it
/// copies: the copy is not that asset.
pub(crate) fn unmark_copy(registry: &mut Registry, root: Entity) {
    for name in [AssetId::NAME, crate::Asset::NAME] {
        if let Some(id) = registry.component_id_by_name(name) {
            registry.remove_raw(root, id);
        }
    }
    if let Some(b) = registry.blob_id(crate::residency::PAYLOAD_BLOB) {
        registry.remove_blob(root, b);
    }
}

/// Every entity with an [`AssetId`] by its id, prefabs included.
pub(crate) fn assets_by_id(registry: &mut Registry) -> BTreeMap<u64, Entity> {
    let mut all = BTreeMap::new();
    registry
        .query::<(Entity, &AssetId)>()
        .for_each(registry, |(e, a)| {
            all.insert(a.id, e);
        });
    registry
        .query::<(Entity, &AssetId, &Prefab)>()
        .for_each(registry, |(e, a, _)| {
            all.insert(a.id, e);
        });
    all
}

/// assets ([`crate::load_asset`]: the asset entity, loaded from the project when it is not
/// yet). Spawns nothing when an id or part matches no entity.
fn spawn(registry: &mut Registry, scene: &[u8]) -> Result<Vec<Entity>, EcsError> {
    let loaded = spawn_tree(registry, scene)?;
    let resolved = resolve_refs(registry, &loaded, &mut |w, id, hint| {
        crate::database::load_asset(w, id, hint)
    });
    if let Err(e) = resolved {
        for &e in &loaded {
            registry.despawn(e);
        }
        return Err(e);
    }
    Ok(loaded)
}

/// Spawns a binary scene as new entities, leaving its asset references unresolved.
pub(crate) fn spawn_tree(registry: &mut Registry, scene: &[u8]) -> Result<Vec<Entity>, EcsError> {
    Ok(registry
        .load_remapped(scene)?
        .into_iter()
        .map(|p| p.1)
        .collect())
}

/// The asset references a binary scene holds: the records of its [`ASSET_REFS_BLOB`] blobs.
pub(crate) fn refs_in(scene: &[u8]) -> Result<Vec<AssetRef>, EcsError> {
    let mut w = Registry::new();
    let loaded = spawn_tree(&mut w, scene)?;
    let Some(blob) = w.blob_id(ASSET_REFS_BLOB) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for e in loaded {
        if let Some(bytes) = w.blob(e, blob) {
            let refs = asset_ref::read_refs(bytes);
            out.extend(
                refs.ok_or_else(|| EcsError::InvalidSnapshot("bad asset references".into()))?,
            );
        }
    }
    Ok(out)
}

/// Blob `name` of the root of a binary scene, as text.
pub(crate) fn blob_in(scene: &[u8], name: &str) -> Option<String> {
    let mut w = Registry::new();
    let root = *spawn_tree(&mut w, scene).ok()?.first()?;
    let bytes = w.blob(root, w.blob_id(name)?)?;
    Some(String::from_utf8_lossy(bytes).into_owned())
}

/// Finds the asset of an id and a path hint, loading it if needed; the message says why not.
pub(crate) type Resolve<'a> = dyn FnMut(&mut Registry, u64, &str) -> Result<Entity, String> + 'a;

/// Points the entity fields that blob [`ASSET_REFS_BLOB`] of `loaded` names at the assets
/// `resolve` finds, then down their children by [`Name`], and drops the blobs.
pub(crate) fn resolve_refs(
    registry: &mut Registry,
    loaded: &[Entity],
    resolve: &mut Resolve,
) -> Result<(), EcsError> {
    let Some(blob) = registry.blob_id(ASSET_REFS_BLOB) else {
        return Ok(());
    };
    let bad = EcsError::InvalidSnapshot;
    for &e in loaded {
        let Some(bytes) = registry.blob(e, blob) else {
            continue;
        };
        let refs = asset_ref::read_refs(bytes).ok_or_else(|| bad("bad asset references".into()))?;
        registry.remove_blob(e, blob);
        for r in refs {
            let asset = resolve(registry, r.id, &r.path)
                .map_err(|m| bad(format!("no asset is {}: {m}", r.text())))?;
            let mut target = asset_ref::part_of(registry, asset, &r.part);
            // A part an import description replaced with `use=` is that asset now.
            if target.is_none()
                && let Some(to) = crate::database::used(registry, r.id, &r.part)
            {
                let asset = resolve(registry, to.id, &to.path)
                    .map_err(|m| bad(format!("no asset is {}: {m}", to.text())))?;
                target = asset_ref::part_of(registry, asset, &to.part);
            }
            let target = target.ok_or_else(|| bad(format!("no asset or part is {}", r.text())))?;
            asset_ref::set(registry, e, &r.component, &r.field, r.element, Some(target))?;
        }
    }
    Ok(())
}

/// The entity and its descendants, in pre-order.
pub(crate) fn tree(registry: &Registry, root: Entity) -> Vec<Entity> {
    std::iter::once(root)
        .chain(registry.descendants(root))
        .collect()
}

/// Loads binary scene `scene` into the tree of `target` in place, so what references the tree
/// keeps working: entities are matched by their [`Name`] path from the roots (the roots with
/// each other), a matched entity takes the rows and blobs of the scene's, entities of the old
/// tree without a counterpart are despawned, and the scene's other entities
/// join the tree where the scene has them. Entity fields that name a scene entity with a
/// counterpart name the counterpart, and asset references are resolved with `resolve`. Returns
/// the tree and the blobs the scene brought.
pub(crate) fn load_into(
    registry: &mut Registry,
    target: Entity,
    scene: &[u8],
    resolve: &mut Resolve,
) -> Result<(Vec<Entity>, BTreeSet<BlobId>), EcsError> {
    // shortcut: a component or blob the scene's entity lacks stays on its counterpart, so data
    // code wrote on an asset survives a reload (residency relies on it), and so does data a file
    // stopped naming, until the next session; drop the latter once the Registry can tell the two
    // apart.
    let new = spawn_tree(registry, scene)?;
    let brought: BTreeSet<BlobId> = (new.iter())
        .flat_map(|&e| registry.blobs_of(e).map(|(b, _)| b))
        .collect();
    let root = root_of(registry, &new)?;
    let mut map = HashMap::from([(root, target)]);
    let mut walk = vec![root];
    while let Some(n) = walk.pop() {
        let mut old: Vec<Entity> = registry.children(map[&n]).collect();
        for c in registry.children(n).collect::<Vec<_>>() {
            let name = asset_ref::name_of(registry, c);
            let same = old
                .iter()
                .position(|&o| name.is_some() && asset_ref::name_of(registry, o) == name);
            match same {
                Some(i) => {
                    map.insert(c, old.remove(i));
                    walk.push(c);
                }
                None => registry.attach(c, map[&n], None)?,
            }
        }
        for o in old {
            registry.despawn(o);
        }
    }
    let comps: Vec<(ComponentId, u32)> = registry
        .components()
        .filter(|(_, d)| !d.flags.contains(ComponentFlags::MANAGED))
        .map(|(id, d)| (id, d.size))
        .collect();
    for (&n, &o) in &map {
        for &(id, size) in &comps {
            if let Some(p) = registry.get_raw(n, id) {
                // SAFETY: the row holds `size` bytes of this component.
                let row = unsafe { std::slice::from_raw_parts(p, size as usize) }.to_vec();
                registry.insert_raw(o, &[(id, &row)])?;
            }
        }
        // Moved, not copied: the scene's entities go when this returns.
        let blobs: Vec<BlobId> = registry.blobs_of(n).map(|(b, _)| b).collect();
        for b in blobs {
            if let Some(bytes) = registry.take_blob(n, b) {
                registry.set_blob(o, b, bytes);
            }
        }
    }
    let all = tree(registry, target);
    asset_ref::remap(registry, &all, &map);
    // What is left of the scene's tree is what was copied.
    registry.despawn(root);
    resolve_refs(registry, &all, resolve)?;
    Ok((all, brought))
}

fn check_alive(registry: &Registry, e: Option<Entity>) -> Result<(), EcsError> {
    match e {
        Some(e) if !registry.contains(e) => Err(EcsError::DeadEntity(e)),
        _ => Ok(()),
    }
}

/// The one loaded entity without a parent.
pub(crate) fn root_of(registry: &Registry, loaded: &[Entity]) -> Result<Entity, EcsError> {
    let mut roots = loaded.iter().filter(|&&e| registry.parent(e).is_none());
    match (roots.next(), roots.next()) {
        (Some(&r), None) => Ok(r),
        _ => Err(EcsError::InvalidSnapshot(
            "a scene has exactly one root".into(),
        )),
    }
}

/// Calls codec entry `entry` on blob `blob` of `e`; the codec reads and writes `registry`.
pub(crate) fn run_codec(
    api: &Api,
    entry: u32,
    registry: &mut Registry,
    e: Entity,
    blob: &str,
) -> Result<(), String> {
    let id = registry.register_blob(blob);
    let input = BlobRef {
        entity: Some(e),
        blob: id.0,
    };
    // SAFETY: `BlobRef` is plain data.
    let input = unsafe {
        std::slice::from_raw_parts(&input as *const BlobRef as *const u8, size_of::<BlobRef>())
    };
    match api.call_raw(entry, ApiRegistry::Exclusive(registry), input, &mut []) {
        s if s < 0 => Err(format!(
            "the codec `{}` of blob `{blob}` failed with {}",
            api.name(),
            status::name(s).unwrap_or("an unknown status")
        )),
        _ => Ok(()),
    }
}

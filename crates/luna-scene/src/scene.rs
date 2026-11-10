//! Scenes and prefabs. A scene is a tree of entities saved by [`World::snapshot_tree`] (its
//! binary form) or written as text (`crate::text`); a prefab is a scene whose entities carry the core tag
//! [`Prefab`], so queries skip them, and [`instantiate`] copies it.

use std::collections::{BTreeMap, HashMap, HashSet};

use luna_abi::status;
use luna_app::{Api, ApiWorld};
use luna_ecs::{
    BlobId, Component, ComponentDesc, ComponentFlags, ComponentId, EcsError, Entity, Prefab,
    ScalarKind, Symbol, World, component,
};

/// The blob codec of each blob name that has one: an API table whose entry 0 decodes the value
/// text in an entity's [`VALUE_BLOB`] into the named blob and entry 1 encodes the other way,
/// both taking a [`BlobRef`].
pub type Codecs = BTreeMap<String, Api>;

/// The blob through which codecs exchange one value in the text form (`{kind = box}`).
pub const VALUE_BLOB: &str = "luna-scene::value";
/// Codec entry that turns value text into blob bytes.
pub const DECODE: u32 = 0;
/// Codec entry that turns blob bytes into value text.
pub const ENCODE: u32 = 1;

component! {
    /// The input of a codec entry: the entity and the blob id it converts.
    pub struct BlobRef { pub entity: Option<Entity>, pub blob: u32 }
}

component! {
    /// The id of an asset entity, the same across files and sessions: 50 bits, which files
    /// write as 10 characters (`luna_format::AssetId`).
    pub struct AssetId { pub id: u64 }
}

/// The 10 characters; an id of 2^50 or above, which no tool makes, as its number.
impl std::fmt::Display for AssetId {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match luna_format::AssetId::from_bits(self.id) {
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

/// Blob of a binary scene's entity whose entity fields point outside the scene at an asset (an
/// entity with an [`AssetId`]) or at a part below one (by its [`Name`] path from the asset):
/// records of the component and field names, the array element, the id, the asset's path (a
/// hint for files) and the part path. Loading points the fields at those entities and drops the
/// blob.
pub const ASSET_REFS_BLOB: &str = "luna-scene::asset_refs";

/// One record of [`ASSET_REFS_BLOB`].
#[derive(Clone)]
pub(crate) struct AssetRef {
    pub component: String,
    pub field: String,
    pub element: u32,
    pub id: u64,
    /// Where the asset's file is, as far as known; empty when unknown.
    pub path: String,
    /// `Name`s from the asset down to the entity, joined by `/`; empty for the asset itself.
    pub part: String,
}

impl AssetRef {
    /// `id` or `id:part`.
    fn text(&self) -> String {
        let id = AssetId { id: self.id }.to_string();
        match self.part.as_str() {
            "" => id,
            part => format!("{id}:{part}"),
        }
    }
}

/// Records as bytes (little-endian): a count, then per record the component and field names,
/// the element (u32), the id (u64), the path and the part, each text a u32 length and UTF-8.
pub(crate) fn write_refs(refs: &[AssetRef]) -> Vec<u8> {
    let mut o = Vec::new();
    let text = |o: &mut Vec<u8>, s: &str| {
        o.extend_from_slice(&(s.len() as u32).to_le_bytes());
        o.extend_from_slice(s.as_bytes());
    };
    o.extend_from_slice(&(refs.len() as u32).to_le_bytes());
    for r in refs {
        text(&mut o, &r.component);
        text(&mut o, &r.field);
        o.extend_from_slice(&r.element.to_le_bytes());
        o.extend_from_slice(&r.id.to_le_bytes());
        text(&mut o, &r.path);
        text(&mut o, &r.part);
    }
    o
}

pub(crate) fn read_refs(mut b: &[u8]) -> Option<Vec<AssetRef>> {
    fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (a, rest) = b.split_at_checked(n)?;
        *b = rest;
        Some(a)
    }
    let u32_ = |b: &mut &[u8]| Some(u32::from_le_bytes(take(b, 4)?.try_into().ok()?));
    let text = |b: &mut &[u8]| {
        let n = u32_(b)? as usize;
        String::from_utf8(take(b, n)?.to_vec()).ok()
    };
    let refs: Option<Vec<AssetRef>> = (0..u32_(&mut b)?)
        .map(|_| {
            Some(AssetRef {
                component: text(&mut b)?,
                field: text(&mut b)?,
                element: u32_(&mut b)?,
                id: u64::from_le_bytes(take(&mut b, 8)?.try_into().ok()?),
                path: text(&mut b)?,
                part: text(&mut b)?,
            })
        })
        .collect();
    refs.filter(|_| b.is_empty())
}

component! {
    /// On the root of a prefab's copy: the prefab it was copied from.
    pub struct PrefabInstance { pub prefab: Option<Entity> }
}

/// Spawns the entities of a binary scene as new ones and attaches its root under `parent`.
/// When the root is a prefab, every loaded entity is tagged [`Prefab`]. Returns the root.
pub fn load(world: &mut World, scene: &[u8], parent: Option<Entity>) -> Result<Entity, EcsError> {
    check_alive(world, parent)?;
    let loaded = spawn(world, scene)?;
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
/// at the copies and the others at the same entities, drops the [`Prefab`] tag from the copies
/// and the asset's [`AssetId`] and `Asset` from the copy's root, records [`PrefabInstance`] on the copy's root and attaches it under `parent`. Returns the
/// copy's root.
pub fn instantiate(
    world: &mut World,
    prefab: Entity,
    parent: Option<Entity>,
) -> Result<Entity, EcsError> {
    check_alive(world, parent)?;
    let tree: Vec<Entity> = std::iter::once(prefab)
        .chain(world.descendants(prefab))
        .collect();
    let scene = world.snapshot_tree(prefab)?;
    let pairs = world.load_remapped(&scene)?;
    // The snapshot numbers the tree in pre-order and clears references that leave it.
    for &(saved, copy) in &pairs {
        keep_outside_references(world, tree[saved.index() as usize], copy);
    }
    let copies: Vec<Entity> = pairs.into_iter().map(|p| p.1).collect();
    let root = root_of(world, &copies)?;
    for &e in &copies {
        world.remove::<Prefab>(e);
    }
    unmark_copy(world, root);
    world.insert(
        root,
        (PrefabInstance {
            prefab: Some(prefab),
        },),
    );
    if let Some(p) = parent {
        world.attach(root, p, None)?;
    }
    Ok(root)
}

/// The binary form of the tree of `root` ([`World::snapshot_tree`]). Entity fields that point
/// outside the tree at an asset, or at a part of one, keep pointing at it by id
/// ([`ASSET_REFS_BLOB`]); other references outside the tree are cleared.
pub fn save(world: &World, root: Entity) -> Result<Vec<u8>, EcsError> {
    let scene = world.snapshot_tree(root)?;
    let tree: Vec<Entity> = std::iter::once(root)
        .chain(world.descendants(root))
        .collect();
    let inside: HashSet<Entity> = tree.iter().copied().collect();
    let mut held = Vec::new();
    for (i, &e) in tree.iter().enumerate() {
        let mut refs = Vec::new();
        for (id, desc) in world.components() {
            if desc.flags.contains(ComponentFlags::TRANSIENT)
                || desc.flags.contains(ComponentFlags::MANAGED)
            {
                continue;
            }
            let Some(p) = world.get_raw(e, id) else {
                continue;
            };
            // SAFETY: the row holds `desc.size` bytes of this component.
            let bytes = unsafe { std::slice::from_raw_parts(p, desc.size as usize) };
            for (field, element, target) in entity_slots(desc, bytes) {
                let Some((asset, part)) = target
                    .filter(|t| !inside.contains(t))
                    .and_then(|t| asset_of(world, t))
                else {
                    continue;
                };
                let id = world.get::<AssetId>(asset).unwrap().id;
                refs.push(AssetRef {
                    component: desc.name.clone(),
                    field: field.to_string(),
                    element,
                    id,
                    path: crate::database::asset_path(world, id).unwrap_or_default(),
                    part,
                });
            }
        }
        if !refs.is_empty() {
            held.push((i as u32, refs));
        }
    }
    if held.is_empty() {
        return Ok(scene);
    }
    // The snapshot numbers the tree in pre-order; its copy in a scratch World carries the blobs.
    let mut w = World::new();
    let copies: HashMap<u32, Entity> = w
        .load_remapped(&scene)?
        .into_iter()
        .map(|(old, new)| (old.index(), new))
        .collect();
    let blob = w.register_blob(ASSET_REFS_BLOB);
    for (i, refs) in held {
        w.set_blob(copies[&i], blob, write_refs(&refs));
    }
    w.snapshot_tree(copies[&0])
}

/// Drops the [`AssetId`] and `Asset` a copy's root took from the asset it copies: the copy is not
/// that asset.
pub(crate) fn unmark_copy(world: &mut World, root: Entity) {
    for name in [AssetId::NAME, crate::Asset::NAME] {
        if let Some(id) = world.component_id_by_name(name) {
            world.remove_raw(root, id);
        }
    }
}

/// Every entity with an [`AssetId`] by its id, prefabs included.
pub(crate) fn assets_by_id(world: &mut World) -> BTreeMap<u64, Entity> {
    let mut all = BTreeMap::new();
    world
        .query::<(Entity, &AssetId)>()
        .for_each(world, |(e, a)| {
            all.insert(a.id, e);
        });
    world
        .query::<(Entity, &AssetId, &Prefab)>()
        .for_each(world, |(e, a, _)| {
            all.insert(a.id, e);
        });
    all
}

/// The entity below `asset` whose [`Name`] path from it is `part` (`/`-joined; empty for
/// `asset` itself); the first child with a name wins.
pub(crate) fn part_of(world: &World, asset: Entity, part: &str) -> Option<Entity> {
    part.split('/')
        .filter(|s| !s.is_empty())
        .try_fold(asset, |at, name| {
            world
                .children(at)
                .find(|&c| name_of(world, c) == Some(name))
        })
}

/// Each element of each entity field of a component's row: field name, element, entity.
pub(crate) fn entity_slots<'a>(
    desc: &'a ComponentDesc,
    bytes: &'a [u8],
) -> impl Iterator<Item = (&'a str, u32, Option<Entity>)> + 'a {
    let fields = desc.fields.iter().filter(|f| f.kind == ScalarKind::Entity);
    fields.flat_map(move |f| {
        (0..f.count).map(move |k| {
            let at = (f.offset + 8 * k) as usize;
            let bits = u64::from_ne_bytes(bytes[at..at + 8].try_into().unwrap());
            (f.name.as_str(), k, Entity::from_bits(bits))
        })
    })
}

/// The asset (an entity with an [`AssetId`]) `e` is or is a part of, and the [`Name`] path
/// from the asset to `e`.
fn asset_of(world: &World, mut e: Entity) -> Option<(Entity, String)> {
    let mut path = Vec::new();
    loop {
        if world.get::<AssetId>(e).is_some() {
            path.reverse();
            return Some((e, path.join("/")));
        }
        path.push(name_of(world, e)?);
        e = world.parent(e)?;
    }
}

pub(crate) fn name_of(world: &World, e: Entity) -> Option<&str> {
    world.symbol_name(Symbol(world.get::<Name>(e)?.name))
}

/// Points the entity fields of `copy` that its snapshot cleared at what `from`'s point at.
fn keep_outside_references(world: &mut World, from: Entity, copy: Entity) {
    let ids: Vec<ComponentId> = world
        .components()
        .filter(|(_, d)| d.fields.iter().any(|f| f.kind == ScalarKind::Entity))
        .map(|(id, _)| id)
        .collect();
    for id in ids {
        let size = world.component_desc(id).unwrap().size as usize;
        let Some(p) = world.get_raw(from, id) else {
            continue;
        };
        // SAFETY: the row holds `size` bytes of this component.
        let original = unsafe { std::slice::from_raw_parts(p, size) }.to_vec();
        let desc = world.component_desc(id).unwrap().clone();
        let Some(p) = world.get_raw_mut(copy, id) else {
            continue;
        };
        // SAFETY: as above, in the copy's row.
        let row = unsafe { std::slice::from_raw_parts_mut(p, size) };
        for f in desc.fields.iter().filter(|f| f.kind == ScalarKind::Entity) {
            for k in 0..f.count {
                let at = (f.offset + 8 * k) as usize;
                if row[at..at + 8] == [0; 8] {
                    row[at..at + 8].copy_from_slice(&original[at..at + 8]);
                }
            }
        }
    }
}

/// Spawns a binary scene as new entities and points the fields it names by asset id at those
/// assets ([`crate::load_asset`]: the asset entity, loaded from the project when it is not
/// yet). Spawns nothing when an id or part matches no entity.
fn spawn(world: &mut World, scene: &[u8]) -> Result<Vec<Entity>, EcsError> {
    let loaded = spawn_tree(world, scene)?;
    let resolved = resolve_refs(world, &loaded, &mut |w, id, hint| {
        crate::database::load_asset(w, id, hint)
    });
    if let Err(e) = resolved {
        for &e in &loaded {
            world.despawn(e);
        }
        return Err(e);
    }
    Ok(loaded)
}

/// Spawns a binary scene as new entities, leaving its asset references unresolved.
pub(crate) fn spawn_tree(world: &mut World, scene: &[u8]) -> Result<Vec<Entity>, EcsError> {
    Ok(world
        .load_remapped(scene)?
        .into_iter()
        .map(|p| p.1)
        .collect())
}

/// The asset references a binary scene holds: the records of its [`ASSET_REFS_BLOB`] blobs.
pub(crate) fn refs_in(scene: &[u8]) -> Result<Vec<AssetRef>, EcsError> {
    let mut w = World::new();
    let loaded = spawn_tree(&mut w, scene)?;
    let Some(blob) = w.blob_id(ASSET_REFS_BLOB) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for e in loaded {
        if let Some(bytes) = w.blob(e, blob) {
            let refs = read_refs(bytes);
            out.extend(
                refs.ok_or_else(|| EcsError::InvalidSnapshot("bad asset references".into()))?,
            );
        }
    }
    Ok(out)
}

/// Finds the asset of an id and a path hint, loading it if needed; the message says why not.
pub(crate) type Resolve<'a> = dyn FnMut(&mut World, u64, &str) -> Result<Entity, String> + 'a;

/// Points the entity fields that blob [`ASSET_REFS_BLOB`] of `loaded` names at the assets
/// `resolve` finds, then down their children by [`Name`], and drops the blobs.
pub(crate) fn resolve_refs(
    world: &mut World,
    loaded: &[Entity],
    resolve: &mut Resolve,
) -> Result<(), EcsError> {
    let Some(blob) = world.blob_id(ASSET_REFS_BLOB) else {
        return Ok(());
    };
    let bad = EcsError::InvalidSnapshot;
    for &e in loaded {
        let Some(bytes) = world.blob(e, blob) else {
            continue;
        };
        let refs = read_refs(bytes).ok_or_else(|| bad("bad asset references".into()))?;
        world.remove_blob(e, blob);
        for r in refs {
            let asset = resolve(world, r.id, &r.path)
                .map_err(|m| bad(format!("no asset is {}: {m}", r.text())))?;
            let mut target = part_of(world, asset, &r.part);
            // A part an import description replaced with `use=` is that asset now.
            if target.is_none()
                && let Some(to) = crate::database::used(world, r.id, &r.part)
            {
                let asset = resolve(world, to.id, &to.path)
                    .map_err(|m| bad(format!("no asset is {}: {m}", to.text())))?;
                target = part_of(world, asset, &to.part);
            }
            let target = target.ok_or_else(|| bad(format!("no asset or part is {}", r.text())))?;
            let at = world
                .component_id_by_name(&r.component)
                .and_then(|id| Some((id, world.component_desc(id)?)))
                .and_then(|(id, d)| {
                    let f = d.fields.iter().find(|f| f.name == r.field)?;
                    (f.kind == ScalarKind::Entity && r.element < f.count)
                        .then_some((id, (f.offset + 8 * r.element) as usize))
                });
            let (id, at) =
                at.ok_or_else(|| bad(format!("`{}.{}` is no entity field", r.component, r.field)))?;
            let p = world.get_raw_mut(e, id).ok_or_else(|| {
                bad(format!(
                    "asset references into `{}`, which the entity lacks",
                    r.component
                ))
            })?;
            // SAFETY: the row holds the field's 8 bytes at `at`.
            unsafe {
                p.add(at)
                    .cast::<[u8; 8]>()
                    .write_unaligned(target.to_bits().to_ne_bytes())
            };
        }
    }
    Ok(())
}

/// The entity and its descendants, in pre-order.
pub(crate) fn tree(world: &World, root: Entity) -> Vec<Entity> {
    std::iter::once(root)
        .chain(world.descendants(root))
        .collect()
}

/// Points every entity field of `entities` that names a key of `map` at its value.
pub(crate) fn repoint(world: &mut World, entities: &[Entity], map: &HashMap<Entity, Entity>) {
    let ids: Vec<ComponentId> = world
        .components()
        .filter(|(_, d)| d.fields.iter().any(|f| f.kind == ScalarKind::Entity))
        .map(|(id, _)| id)
        .collect();
    for id in ids {
        let desc = world.component_desc(id).unwrap().clone();
        for &e in entities {
            let Some(p) = world.get_raw_mut(e, id) else {
                continue;
            };
            // SAFETY: the row holds `desc.size` bytes of this component.
            let row = unsafe { std::slice::from_raw_parts_mut(p, desc.size as usize) };
            for f in desc.fields.iter().filter(|f| f.kind == ScalarKind::Entity) {
                for k in 0..f.count {
                    let at = (f.offset + 8 * k) as usize;
                    let bits = u64::from_ne_bytes(row[at..at + 8].try_into().unwrap());
                    if let Some(to) = Entity::from_bits(bits).and_then(|t| map.get(&t)) {
                        row[at..at + 8].copy_from_slice(&to.to_bits().to_ne_bytes());
                    }
                }
            }
        }
    }
}

/// Loads binary scene `scene` into the tree of `target` in place, so what references the tree
/// keeps working: entities are matched by their [`Name`] path from the roots (the roots with
/// each other), a matched entity takes the rows and blobs of the scene's, entities of the old
/// tree without a counterpart are despawned, and the scene's other entities
/// join the tree where the scene has them. Entity fields that name a scene entity with a
/// counterpart name the counterpart, and asset references are resolved with `resolve`. Returns
/// the tree.
pub(crate) fn load_into(
    world: &mut World,
    target: Entity,
    scene: &[u8],
    resolve: &mut Resolve,
) -> Result<Vec<Entity>, EcsError> {
    // shortcut: a component or blob the scene's entity lacks stays on its counterpart, so data
    // other modules keep on an asset (the UI's copy of a texture's texels) survives, and so does
    // one a file stopped naming, until the next session; drop such data once the World can tell
    // the two apart.
    let new = spawn_tree(world, scene)?;
    let root = root_of(world, &new)?;
    let mut map = HashMap::from([(root, target)]);
    let mut walk = vec![root];
    while let Some(n) = walk.pop() {
        let mut old: Vec<Entity> = world.children(map[&n]).collect();
        for c in world.children(n).collect::<Vec<_>>() {
            let name = name_of(world, c);
            let same = old
                .iter()
                .position(|&o| name.is_some() && name_of(world, o) == name);
            match same {
                Some(i) => {
                    map.insert(c, old.remove(i));
                    walk.push(c);
                }
                None => world.attach(c, map[&n], None)?,
            }
        }
        for o in old {
            world.despawn(o);
        }
    }
    let comps: Vec<(ComponentId, u32)> = world
        .components()
        .filter(|(_, d)| !d.flags.contains(ComponentFlags::MANAGED))
        .map(|(id, d)| (id, d.size))
        .collect();
    for (&n, &o) in &map {
        for &(id, size) in &comps {
            if let Some(p) = world.get_raw(n, id) {
                // SAFETY: the row holds `size` bytes of this component.
                let row = unsafe { std::slice::from_raw_parts(p, size as usize) }.to_vec();
                world.insert_raw(o, &[(id, &row)])?;
            }
        }
        let blobs: Vec<(BlobId, Vec<u8>)> =
            world.blobs_of(n).map(|(b, v)| (b, v.to_vec())).collect();
        for (b, bytes) in blobs {
            world.set_blob(o, b, bytes);
        }
    }
    let all = tree(world, target);
    repoint(world, &all, &map);
    // What is left of the scene's tree is what was copied.
    world.despawn(root);
    resolve_refs(world, &all, resolve)?;
    Ok(all)
}

fn check_alive(world: &World, e: Option<Entity>) -> Result<(), EcsError> {
    match e {
        Some(e) if !world.contains(e) => Err(EcsError::DeadEntity(e)),
        _ => Ok(()),
    }
}

/// The one loaded entity without a parent.
pub(crate) fn root_of(world: &World, loaded: &[Entity]) -> Result<Entity, EcsError> {
    let mut roots = loaded.iter().filter(|&&e| world.parent(e).is_none());
    match (roots.next(), roots.next()) {
        (Some(&r), None) => Ok(r),
        _ => Err(EcsError::InvalidSnapshot(
            "a scene has exactly one root".into(),
        )),
    }
}

/// Calls codec entry `entry` on blob `blob` of `e`; the codec reads and writes `world`.
pub(crate) fn run_codec(
    api: &Api,
    entry: u32,
    world: &mut World,
    e: Entity,
    blob: &str,
) -> Result<(), String> {
    let id = world.register_blob(blob);
    let input = BlobRef {
        entity: Some(e),
        blob: id.0,
    };
    // SAFETY: `BlobRef` is plain data.
    let input = unsafe {
        std::slice::from_raw_parts(&input as *const BlobRef as *const u8, size_of::<BlobRef>())
    };
    match api.call_raw(entry, ApiWorld::Exclusive(world), input, &mut []) {
        s if s < 0 => Err(format!(
            "the codec `{}` of blob `{blob}` failed with {}",
            api.name(),
            status::name(s).unwrap_or("an unknown status")
        )),
        _ => Ok(()),
    }
}

//! Scenes and prefabs. A scene is a tree of entities saved by [`World::snapshot_tree`] (its
//! binary form) or written as JSON; a prefab is a scene whose entities carry the core tag
//! [`Prefab`], so queries skip them, and [`instantiate`] copies it.

use std::collections::{BTreeMap, HashMap, HashSet};

use luna_abi::status;
use luna_app::{Api, ApiWorld, reflect};
use luna_ecs::{
    ComponentDesc, ComponentFlags, ComponentId, EcsError, Entity, Hierarchy, Prefab, ScalarKind,
    Symbol, World, component,
};
use serde_json::{Map, Value, json};

/// The blob codec of each blob name that has one: an API table whose entry 0 decodes the JSON
/// text in an entity's [`JSON_BLOB`] into the named blob and entry 1 encodes the other way, both
/// taking a [`BlobRef`].
pub type Codecs = BTreeMap<String, Api>;

/// The blob through which codecs exchange JSON text.
pub const JSON_BLOB: &str = "luna-scene::json";
/// Codec entry that turns JSON text into blob bytes.
pub const DECODE: u32 = 0;
/// Codec entry that turns blob bytes into JSON text.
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
/// records of the component and field names, the array element, the id and the part path.
/// Loading points the fields at those entities and drops the blob.
pub const ASSET_REFS_BLOB: &str = "luna-scene::asset_refs";

/// One record of [`ASSET_REFS_BLOB`].
struct AssetRef {
    component: String,
    field: String,
    element: u32,
    id: u64,
    /// `Name`s from the asset down to the entity, joined by `/`; empty for the asset itself.
    part: String,
}

impl AssetRef {
    /// `id` or `id:part`, as a JSON scene writes it.
    fn text(&self) -> String {
        let id = AssetId { id: self.id }.to_string();
        match self.part.as_str() {
            "" => id,
            part => format!("{id}:{part}"),
        }
    }
}

/// Records as bytes (little-endian): a count, then per record the component and field names,
/// the element (u32), the id (u64) and the part, each name a u32 length and UTF-8.
fn write_refs(refs: &[AssetRef]) -> Vec<u8> {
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
        text(&mut o, &r.part);
    }
    o
}

fn read_refs(mut b: &[u8]) -> Option<Vec<AssetRef>> {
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
/// at the copies and the others at the same entities, drops the [`Prefab`] tag from the copies,
/// records [`PrefabInstance`] on the copy's root and attaches it under `parent`. Returns the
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
            if desc.flags.contains(ComponentFlags::TRANSIENT) {
                continue;
            }
            let Some(p) = world.get_raw(e, id) else {
                continue;
            };
            // SAFETY: the row holds `desc.size` bytes of this component.
            let bytes = unsafe { std::slice::from_raw_parts(p, desc.size as usize) };
            for (field, element, target) in entity_slots(desc, bytes) {
                let Some((id, part)) = target
                    .filter(|t| !inside.contains(t))
                    .and_then(|t| asset_of(world, t))
                else {
                    continue;
                };
                refs.push(AssetRef {
                    component: desc.name.clone(),
                    field: field.to_string(),
                    element,
                    id,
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

/// Each element of each entity field of a component's row: field name, element, entity.
fn entity_slots<'a>(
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

/// The id of the asset `e` is or is a part of, and the [`Name`] path from the asset to `e`.
fn asset_of(world: &World, mut e: Entity) -> Option<(u64, String)> {
    let mut path = Vec::new();
    loop {
        if let Some(id) = world.get::<AssetId>(e) {
            path.reverse();
            return Some((id.id, path.join("/")));
        }
        path.push(name_of(world, e)?);
        e = world.parent(e)?;
    }
}

fn name_of(world: &World, e: Entity) -> Option<&str> {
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
/// assets. Spawns nothing when an id or part matches no entity.
fn spawn(world: &mut World, scene: &[u8]) -> Result<Vec<Entity>, EcsError> {
    let loaded: Vec<Entity> = world
        .load_remapped(scene)?
        .into_iter()
        .map(|p| p.1)
        .collect();
    if let Err(e) = resolve_refs(world, &loaded) {
        for &e in &loaded {
            world.despawn(e);
        }
        return Err(e);
    }
    Ok(loaded)
}

fn resolve_refs(world: &mut World, loaded: &[Entity]) -> Result<(), EcsError> {
    let Some(blob) = world.blob_id(ASSET_REFS_BLOB) else {
        return Ok(());
    };
    let bad = EcsError::InvalidSnapshot;
    let mut by_id: Option<BTreeMap<u64, Entity>> = None;
    for &e in loaded {
        let Some(bytes) = world.blob(e, blob) else {
            continue;
        };
        let refs = read_refs(bytes).ok_or_else(|| bad("bad asset references".into()))?;
        world.remove_blob(e, blob);
        let by_id = by_id.get_or_insert_with(|| {
            let mut all = BTreeMap::new();
            world
                .query::<(Entity, &AssetId)>()
                .for_each(world, |(e, a)| {
                    all.insert(a.id, e);
                });
            all
        });
        for r in refs {
            let target = by_id.get(&r.id).and_then(|&a| {
                r.part
                    .split('/')
                    .filter(|s| !s.is_empty())
                    .try_fold(a, |at, name| {
                        world
                            .children(at)
                            .find(|&c| name_of(world, c) == Some(name))
                    })
            });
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

/// Moves the asset references (`id` or `id:part`) out of a component's entity fields, leaving
/// null, and returns them as records.
fn take_refs(desc: &ComponentDesc, value: &mut Value) -> Result<Vec<AssetRef>, String> {
    let mut out = Vec::new();
    for f in desc.fields.iter().filter(|f| f.kind == ScalarKind::Entity) {
        let slots: Vec<&mut Value> = match value.get_mut(&f.name) {
            Some(Value::Array(items)) => items.iter_mut().collect(),
            Some(v) => vec![v],
            None => vec![],
        };
        for (element, v) in (0..).zip(slots) {
            let Value::String(s) = &*v else {
                continue;
            };
            let s = s.clone();
            *v = Value::Null;
            let (id, part) = s.split_once(':').unwrap_or((&s, ""));
            let id = luna_format::AssetId::parse(id).map_err(|_| {
                format!("`{s}` is neither a scene-local id nor an asset id (`7n6g68cgg2`, or `7n6g68cgg2:part/path`)")
            })?;
            out.push(AssetRef {
                component: desc.name.clone(),
                field: f.name.clone(),
                element,
                id: id.bits(),
                part: part.to_string(),
            });
        }
    }
    Ok(out)
}

fn check_alive(world: &World, e: Option<Entity>) -> Result<(), EcsError> {
    match e {
        Some(e) if !world.contains(e) => Err(EcsError::DeadEntity(e)),
        _ => Ok(()),
    }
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

/// Calls codec entry `entry` on blob `blob` of `e`; the codec reads and writes `world`.
fn run_codec(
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

/// Rewrites every entity field of a component's JSON object with `f`.
fn map_entities(
    desc: &ComponentDesc,
    value: &mut Value,
    f: &mut dyn FnMut(&Value) -> Result<Value, String>,
) -> Result<(), String> {
    for field in desc.fields.iter().filter(|f| f.kind == ScalarKind::Entity) {
        match value.get_mut(&field.name) {
            Some(Value::Array(items)) => {
                for v in items {
                    *v = f(v)?;
                }
            }
            Some(v) => *v = f(v)?,
            None => {}
        }
    }
    Ok(())
}

/// Builds a binary scene from its JSON form: `{entities: [{id, parent?, components?, blobs?}]}`
/// with scene-local ids (positive integers), components and fields by name (entity fields hold a
/// scene-local id, an asset id `7n6g68cgg2` or a part of one `7n6g68cgg2:part/path`, or null),
/// and blobs as a byte array, a string (its UTF-8 bytes) or a JSON value
/// the blob's codec in `codecs` decodes. Components are laid out as `world` registered them;
/// exactly one entity has no parent, and siblings keep the order of `entities`.
pub fn from_json(world: &World, scene: &Value, codecs: &Codecs) -> Result<Vec<u8>, String> {
    let items = scene["entities"]
        .as_array()
        .ok_or("a scene needs an `entities` array")?;
    let mut w = World::new();
    let mut ids = BTreeMap::new();
    for item in items {
        let id = item["id"]
            .as_u64()
            .filter(|&id| id > 0)
            .ok_or_else(|| format!("entity {item} needs a positive integer `id`"))?;
        if ids.insert(id, w.spawn_empty()).is_some() {
            return Err(format!("scene-local id {id} is used twice"));
        }
    }
    let local = |v: &Value| -> Result<Option<Entity>, String> {
        match v.as_u64() {
            _ if v.is_null() => Ok(None),
            Some(0) => Ok(None),
            Some(id) => ids
                .get(&id)
                .copied()
                .map(Some)
                .ok_or_else(|| format!("no entity of the scene has id {id}")),
            None => Err(format!("{v} is not a scene-local id")),
        }
    };
    let mut roots = Vec::new();
    for item in items {
        let e = ids[&item["id"].as_u64().unwrap()];
        let mut refs = Vec::new();
        for (name, value) in item["components"].as_object().into_iter().flatten() {
            let desc = world
                .component_id_by_name(name)
                .and_then(|id| world.component_desc(id))
                .ok_or_else(|| format!("component `{name}` is not registered"))?;
            if desc.flags.contains(ComponentFlags::MANAGED) {
                return Err(format!(
                    "component `{name}` cannot be written; use `parent`"
                ));
            }
            let id = w
                .register_dynamic(desc.clone())
                .map_err(|e| e.to_string())?;
            let mut value = value.clone();
            refs.extend(take_refs(desc, &mut value)?);
            map_entities(desc, &mut value, &mut |v| {
                Ok(json!(local(v)?.map_or(0, Entity::to_bits)))
            })?;
            let mut bytes = desc.default_bytes();
            reflect::write(&mut w, desc, &value, &mut bytes).map_err(|e| e.0)?;
            w.insert_raw(e, &[(id, &bytes)])
                .map_err(|e| e.to_string())?;
        }
        if !refs.is_empty() {
            let blob = w.register_blob(ASSET_REFS_BLOB);
            w.set_blob(e, blob, write_refs(&refs));
        }
        match local(&item["parent"])? {
            Some(p) => w.attach(e, p, None).map_err(|e| e.to_string())?,
            None => roots.push(e),
        }
    }
    let [root] = roots[..] else {
        return Err(format!(
            "a scene has exactly one root, this one has {}",
            roots.len()
        ));
    };
    let scratch = w.spawn_empty();
    for item in items {
        let e = ids[&item["id"].as_u64().unwrap()];
        for (name, value) in item["blobs"].as_object().into_iter().flatten() {
            let bytes: Vec<u8> = match value {
                Value::String(s) => s.clone().into_bytes(),
                Value::Array(a) if a.iter().all(|b| b.as_u64().is_some_and(|b| b < 256)) => {
                    a.iter().map(|b| b.as_u64().unwrap() as u8).collect()
                }
                v => {
                    let codec = codecs
                        .get(name)
                        .ok_or_else(|| format!("blob `{name}` has no codec to read {v}"))?;
                    let json = w.register_blob(JSON_BLOB);
                    w.set_blob(scratch, json, v.to_string().into_bytes());
                    run_codec(codec, DECODE, &mut w, scratch, name)?;
                    let id = w.register_blob(name);
                    w.blob(scratch, id)
                        .ok_or_else(|| format!("the codec of blob `{name}` wrote nothing"))?
                        .to_vec()
                }
            };
            let id = w.register_blob(name);
            w.set_blob(e, id, bytes);
        }
    }
    w.despawn(scratch);
    w.snapshot_tree(root).map_err(|e| e.to_string())
}

/// The JSON form of a binary scene (see [`from_json`]): entities in pre-order from the root with
/// ids from 1, components by name without `Hierarchy`, outputs and, below a prefab's root, the
/// [`Prefab`] tag, and blobs as byte arrays, or as the JSON value their codec in `codecs` encodes.
pub fn to_json(scene: &[u8], codecs: &Codecs) -> Result<Value, String> {
    let mut w = World::new();
    let loaded: Vec<Entity> = w
        .load_remapped(scene)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|p| p.1)
        .collect();
    let root = root_of(&w, &loaded).map_err(|e| e.to_string())?;
    let tree: Vec<Entity> = std::iter::once(root).chain(w.descendants(root)).collect();
    let local: HashMap<Entity, u64> = tree.iter().zip(1..).map(|(&e, i)| (e, i)).collect();
    let hierarchy = w.component_id::<Hierarchy>();
    // A prefab is marked on its root; loading tags the rest.
    let prefab = w
        .component_id::<Prefab>()
        .filter(|_| w.get::<Prefab>(root).is_some());
    let asset_refs = w.blob_id(ASSET_REFS_BLOB);
    let scratch = w.spawn_empty();
    let mut items = Vec::new();
    for &e in &tree {
        let refs = match asset_refs.and_then(|b| w.blob(e, b)) {
            Some(bytes) => read_refs(bytes).ok_or("bad asset references")?,
            None => Vec::new(),
        };
        let mut item = Map::new();
        item.insert("id".into(), json!(local[&e]));
        if let Some(p) = w.parent(e) {
            item.insert("parent".into(), json!(local[&p]));
        }
        let mut components = Map::new();
        for (id, desc) in w.components() {
            let below_root = e != root && Some(id) == prefab;
            if Some(id) == hierarchy || below_root || desc.flags.contains(ComponentFlags::OUTPUT) {
                continue;
            }
            let Some(p) = w.get_raw(e, id) else { continue };
            // SAFETY: the row holds `desc.size` bytes of this component.
            let bytes = unsafe { std::slice::from_raw_parts(p, desc.size as usize) };
            let mut value = reflect::read(&w, desc, bytes).map_err(|e| e.0)?;
            map_entities(desc, &mut value, &mut |v| {
                let target = v.as_u64().and_then(Entity::from_bits);
                Ok(target
                    .and_then(|t| local.get(&t))
                    .map_or(Value::Null, |id| json!(id)))
            })?;
            for r in refs.iter().filter(|r| r.component == desc.name) {
                let slot = match &mut value[&r.field] {
                    Value::Array(vs) => vs.get_mut(r.element as usize),
                    v => Some(v),
                };
                if let Some(v) = slot {
                    *v = json!(r.text());
                }
            }
            components.insert(desc.name.clone(), value);
        }
        item.insert("components".into(), Value::Object(components));
        let held: Vec<(String, Vec<u8>)> = w
            .blobs_of(e)
            .filter(|(id, _)| Some(*id) != asset_refs)
            .map(|(id, b)| (w.blob_name(id).unwrap().to_string(), b.to_vec()))
            .collect();
        let mut blobs = Map::new();
        for (name, bytes) in held {
            let value = match codecs.get(&name) {
                Some(codec) => {
                    let id = w.register_blob(&name);
                    w.set_blob(scratch, id, bytes);
                    run_codec(codec, ENCODE, &mut w, scratch, &name)?;
                    let json = w.register_blob(JSON_BLOB);
                    let text = w
                        .blob(scratch, json)
                        .ok_or_else(|| format!("the codec of blob `{name}` wrote nothing"))?;
                    serde_json::from_slice(text)
                        .map_err(|e| format!("the codec of blob `{name}` wrote bad JSON: {e}"))?
                }
                None => json!(bytes),
            };
            blobs.insert(name, value);
        }
        if !blobs.is_empty() {
            item.insert("blobs".into(), Value::Object(blobs));
        }
        items.push(Value::Object(item));
    }
    Ok(json!({ "entities": items }))
}

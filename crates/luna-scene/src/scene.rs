//! Scenes and prefabs. A scene is a tree of entities saved by [`World::snapshot_tree`] (its
//! binary form) or written as JSON; a prefab is a scene whose entities carry the core tag
//! [`Prefab`], so queries skip them, and [`instantiate`] copies it.

use std::collections::{BTreeMap, HashMap, HashSet};

use luna_abi::status;
use luna_app::{Api, ApiWorld, reflect};
use luna_ecs::{
    ComponentDesc, ComponentFlags, EcsError, Entity, Hierarchy, Prefab, ScalarKind, World,
    component,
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
    /// Identity of an entity that stays the same across files and sessions. Scene files name it
    /// as 32 hex digits, `value[0]` first.
    pub struct Guid { pub value: [u32; 4] }
}

impl Guid {
    /// Parses 32 hex digits.
    pub fn from_hex(s: &str) -> Option<Guid> {
        if s.len() != 32 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some(Guid::from_u128(u128::from_str_radix(s, 16).ok()?))
    }

    pub fn to_hex(&self) -> String {
        format!("{:032x}", self.to_u128())
    }

    pub fn from_u128(v: u128) -> Guid {
        Guid {
            value: [
                (v >> 96) as u32,
                (v >> 64) as u32,
                (v >> 32) as u32,
                v as u32,
            ],
        }
    }

    pub fn to_u128(&self) -> u128 {
        self.value.iter().fold(0, |acc, &w| acc << 32 | w as u128)
    }
}

/// Blob of a binary scene's entity whose entity fields point outside the scene at entities with
/// a [`Guid`]: JSON text `{component: {field: guid}}`, an array field holding a GUID or null per
/// element. Loading points the fields at those entities and drops the blob.
pub const GUID_REFS_BLOB: &str = "luna-scene::guid_refs";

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
/// at the copies, drops the [`Prefab`] tag from the copies, records [`PrefabInstance`] on the
/// copy's root and attaches it under `parent`. Returns the copy's root.
pub fn instantiate(
    world: &mut World,
    prefab: Entity,
    parent: Option<Entity>,
) -> Result<Entity, EcsError> {
    check_alive(world, parent)?;
    let scene = save(world, prefab)?;
    let copies = spawn(world, &scene)?;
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
/// outside the tree at an entity with a [`Guid`] keep pointing at it by GUID
/// ([`GUID_REFS_BLOB`]); other references outside the tree are cleared.
pub fn save(world: &World, root: Entity) -> Result<Vec<u8>, EcsError> {
    let scene = world.snapshot_tree(root)?;
    let tree: Vec<Entity> = std::iter::once(root)
        .chain(world.descendants(root))
        .collect();
    let inside: HashSet<Entity> = tree.iter().copied().collect();
    let guid = |v: &Value| {
        let target = v.as_u64().and_then(Entity::from_bits)?;
        let g = world
            .get::<Guid>(target)
            .filter(|_| !inside.contains(&target))?;
        Some(json!(g.to_hex()))
    };
    let mut refs = Vec::new();
    for (i, &e) in tree.iter().enumerate() {
        let mut held = Map::new();
        for (id, desc) in world.components() {
            let fields = desc.fields.iter().filter(|f| f.kind == ScalarKind::Entity);
            if desc.flags.contains(ComponentFlags::TRANSIENT) || fields.clone().next().is_none() {
                continue;
            }
            let Some(p) = world.get_raw(e, id) else {
                continue;
            };
            // SAFETY: the row holds `desc.size` bytes of this component.
            let bytes = unsafe { std::slice::from_raw_parts(p, desc.size as usize) };
            let value =
                reflect::read(world, desc, bytes).map_err(|e| EcsError::InvalidSnapshot(e.0))?;
            let mut guids = Map::new();
            for f in fields {
                let g = match &value[&f.name] {
                    Value::Array(items) => {
                        let g: Vec<Value> =
                            items.iter().map(|v| guid(v).unwrap_or_default()).collect();
                        g.iter().any(|v| !v.is_null()).then_some(Value::Array(g))
                    }
                    v => guid(v),
                };
                if let Some(g) = g {
                    guids.insert(f.name.clone(), g);
                }
            }
            if !guids.is_empty() {
                held.insert(desc.name.clone(), Value::Object(guids));
            }
        }
        if !held.is_empty() {
            refs.push((i as u32, Value::Object(held)));
        }
    }
    if refs.is_empty() {
        return Ok(scene);
    }
    // The snapshot numbers the tree in pre-order; its copy in a scratch World carries the blobs.
    let mut w = World::new();
    let copies: HashMap<u32, Entity> = w
        .load_remapped(&scene)?
        .into_iter()
        .map(|(old, new)| (old.index(), new))
        .collect();
    let blob = w.register_blob(GUID_REFS_BLOB);
    for (i, held) in refs {
        w.set_blob(copies[&i], blob, held.to_string().into_bytes());
    }
    w.snapshot_tree(copies[&0])
}

/// Spawns a binary scene as new entities and points the fields it names by GUID at the entities
/// with those GUIDs. Spawns nothing when a GUID matches no entity.
fn spawn(world: &mut World, scene: &[u8]) -> Result<Vec<Entity>, EcsError> {
    let loaded: Vec<Entity> = world
        .load_remapped(scene)?
        .into_iter()
        .map(|p| p.1)
        .collect();
    if let Err(e) = resolve_guids(world, &loaded) {
        for &e in &loaded {
            world.despawn(e);
        }
        return Err(e);
    }
    Ok(loaded)
}

fn resolve_guids(world: &mut World, loaded: &[Entity]) -> Result<(), EcsError> {
    let Some(blob) = world.blob_id(GUID_REFS_BLOB) else {
        return Ok(());
    };
    let bad = EcsError::InvalidSnapshot;
    let mut by_guid: Option<BTreeMap<u128, Entity>> = None;
    for &e in loaded {
        let Some(text) = world.blob(e, blob) else {
            continue;
        };
        let refs: Map<String, Value> =
            serde_json::from_slice(text).map_err(|e| bad(format!("bad GUID references: {e}")))?;
        world.remove_blob(e, blob);
        let by_guid = by_guid.get_or_insert_with(|| {
            let mut all = BTreeMap::new();
            world.query::<(Entity, &Guid)>().for_each(world, |(e, g)| {
                all.insert(g.to_u128(), e);
            });
            all
        });
        let resolve = |g: &Value| -> Result<Value, EcsError> {
            Guid::from_hex(g.as_str().unwrap_or_default())
                .and_then(|g| by_guid.get(&g.to_u128()))
                .map(|e| json!(e.to_bits()))
                .ok_or_else(|| bad(format!("no entity has the GUID {g}")))
        };
        for (name, guids) in refs {
            let id = world
                .component_id_by_name(&name)
                .ok_or_else(|| bad(format!("component `{name}` is not registered")))?;
            let desc = world.component_desc(id).unwrap().clone();
            let p = world.get_raw_mut(e, id).ok_or_else(|| {
                bad(format!(
                    "GUID references into `{name}`, which the entity lacks"
                ))
            })?;
            // SAFETY: the row holds `desc.size` bytes of this component.
            let bytes = unsafe { std::slice::from_raw_parts_mut(p, desc.size as usize) };
            let current = reflect::read(world, &desc, bytes).map_err(|e| bad(e.0))?;
            let mut patch = Map::new();
            for (field, g) in guids.as_object().into_iter().flatten() {
                let value = match g {
                    Value::Array(items) => {
                        let mut out = current[field].as_array().cloned().unwrap_or_default();
                        for (slot, g) in out.iter_mut().zip(items) {
                            if !g.is_null() {
                                *slot = resolve(g)?;
                            }
                        }
                        Value::Array(out)
                    }
                    g => resolve(g)?,
                };
                patch.insert(field.clone(), value);
            }
            reflect::write(world, &desc, &Value::Object(patch), bytes).map_err(|e| bad(e.0))?;
        }
    }
    Ok(())
}

/// Moves the GUID strings out of a component's entity fields, leaving null, and returns them as
/// `{field: guid}` (an array field: a GUID or null per element).
fn take_guids(desc: &ComponentDesc, value: &mut Value) -> Result<Map<String, Value>, String> {
    let take = |v: &mut Value| match v.take() {
        Value::String(s) => match Guid::from_hex(&s) {
            Some(_) => Ok(Value::String(s)),
            None => Err(format!(
                "`{s}` is neither a scene-local id nor a GUID of 32 hex digits"
            )),
        },
        other => {
            *v = other;
            Ok(Value::Null)
        }
    };
    let mut out = Map::new();
    for f in desc.fields.iter().filter(|f| f.kind == ScalarKind::Entity) {
        let g = match value.get_mut(&f.name) {
            Some(Value::Array(items)) => {
                let g = items.iter_mut().map(take).collect::<Result<Vec<_>, _>>()?;
                g.iter().any(|v| !v.is_null()).then_some(Value::Array(g))
            }
            Some(v) => Some(take(v)?).filter(|g| !g.is_null()),
            None => None,
        };
        if let Some(g) = g {
            out.insert(f.name.clone(), g);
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
/// scene-local id or null), and blobs as a byte array, a string (its UTF-8 bytes) or a JSON value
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
        let mut refs = Map::new();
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
            let guids = take_guids(desc, &mut value)?;
            if !guids.is_empty() {
                refs.insert(name.clone(), Value::Object(guids));
            }
            map_entities(desc, &mut value, &mut |v| {
                Ok(json!(local(v)?.map_or(0, Entity::to_bits)))
            })?;
            let mut bytes = desc.default_bytes();
            reflect::write(&mut w, desc, &value, &mut bytes).map_err(|e| e.0)?;
            w.insert_raw(e, &[(id, &bytes)])
                .map_err(|e| e.to_string())?;
        }
        if !refs.is_empty() {
            let blob = w.register_blob(GUID_REFS_BLOB);
            w.set_blob(e, blob, Value::Object(refs).to_string().into_bytes());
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
    let guid_refs = w.blob_id(GUID_REFS_BLOB);
    let scratch = w.spawn_empty();
    let mut items = Vec::new();
    for &e in &tree {
        let refs: Map<String, Value> = match guid_refs.and_then(|b| w.blob(e, b)) {
            Some(text) => serde_json::from_slice(text).map_err(|e| e.to_string())?,
            None => Map::new(),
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
            let guids = refs.get(&desc.name).and_then(Value::as_object);
            for (field, g) in guids.into_iter().flatten() {
                match (g, &mut value[field]) {
                    (Value::Array(gs), Value::Array(vs)) => {
                        for (v, g) in vs.iter_mut().zip(gs) {
                            if !g.is_null() {
                                *v = g.clone();
                            }
                        }
                    }
                    (g, v) => *v = g.clone(),
                }
            }
            components.insert(desc.name.clone(), value);
        }
        item.insert("components".into(), Value::Object(components));
        let held: Vec<(String, Vec<u8>)> = w
            .blobs_of(e)
            .filter(|(id, _)| Some(*id) != guid_refs)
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

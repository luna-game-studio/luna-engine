//! Residency of imports in `luna.assets`. An import nothing uses lets its payload (the blobs its
//! import put on its tree) go after an idle time, or sooner under the RAM budget, and keeps its
//! entities as a stub; a load, or a field pointed at it, brings the payload back into the same
//! entities. In use is what a mark reaches: from every live entity outside an asset tree along
//! entity fields into asset trees, and from a reached asset along its own fields.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use luna_app::ModuleCache;
use luna_ecs::{
    Access, BlobId, ChangeCursor, ComponentId, Disabled, Entity, EntityMap, Hierarchy, Prefab,
    QueryDesc, Registry, ScalarKind, Symbol, component,
};
use serde_json::{Value, json};

use crate::asset_ref::{self, ASSET_REFS_BLOB};
use crate::assets::{ASSETS, Asset, AssetSettings, REMAPS_BLOB};
use crate::database::{self, Shared, lock};
use crate::scene::AssetId;

/// Blob on each import's root: the names of the blobs its import put on its tree, its payload,
/// one a line. Unloading removes those blobs from every entity of the tree.
pub const PAYLOAD_BLOB: &str = "luna-scene::payload";
/// Label of the system that marks the assets in use, reloads the stubs among them and unloads
/// the imports nothing used for the idle time or that the budget needs.
pub const RESIDENCY: &str = "luna.assets.residency";

component! {
    /// On each import's root, written by `luna.assets`: the bytes of its payload (kept while it
    /// is a stub), when it was last found in use or loaded (milliseconds on the clock of
    /// `luna.resource`), and whether the last sweep found it in use. Bookkeeping of this
    /// session, left out of snapshots and scenes.
    pub struct AssetResidency {
        pub bytes: u64,
        pub last_used_ms: u64,
        pub in_use: bool,
    }
    flags: OUTPUT | TRANSIENT
}

component! {
    /// A hold: `asset` stays in use while this entity lives, as it does for any entity field
    /// that names it.
    #[derive(Default)]
    pub struct Preload { pub asset: Option<Entity> }
}

/// What modules declared to the mark of one Registry: blobs of fixed-size records each naming
/// an entity (name, record size, offset of the entity), and blobs that keep the asset whose tree
/// holds them in use. Every declaring module keeps it, and so does `luna.assets`.
#[derive(Default)]
pub struct DeclaredBlobs(Mutex<Declared>);

#[derive(Clone, Default)]
struct Declared {
    lists: Vec<(String, usize, usize)>,
    holding: Vec<String>,
}

static DECLARED: ModuleCache<DeclaredBlobs> = ModuleCache::new();

/// The declarations of `registry`, made on the first call.
pub(crate) fn declarations(registry: &Registry) -> Arc<DeclaredBlobs> {
    if let Some(d) = DECLARED.get(registry) {
        return d;
    }
    let d = Arc::new(DeclaredBlobs::default());
    DECLARED.set(registry, &d);
    d
}

impl DeclaredBlobs {
    fn get(&self) -> Declared {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The entity bits each `stride`-byte record of `bytes` holds at `offset`.
fn records(bytes: &[u8], stride: usize, offset: usize) -> impl Iterator<Item = u64> + '_ {
    let chunks = bytes.chunks_exact(stride);
    chunks.map(move |r| u64::from_le_bytes(r[offset..offset + 8].try_into().unwrap()))
}

/// The entities holding each declared blob, and where the mark stopped reading the blob's
/// change log; `None` until the first mark looks at every entity.
pub(crate) type Holders = BTreeMap<BlobId, (ChangeCursor, Option<BTreeSet<Entity>>)>;

/// The entities holding blob `blob`, followed from mark to mark through its change log; every
/// entity is looked at the first time and after the log dropped entries.
fn holders_of(registry: &mut Registry, kept: &mut Holders, blob: BlobId) -> Vec<Entity> {
    let (cursor, set) = kept
        .entry(blob)
        .or_insert_with(|| (registry.track_blob_changes(blob), None));
    let log = match set {
        Some(_) => registry.read_changes(cursor).map(<[Entity]>::to_vec),
        None => None,
    };
    match (set.as_mut(), log) {
        (Some(set), Some(log)) => {
            for e in log {
                match registry.blob(e, blob) {
                    Some(_) => set.insert(e),
                    None => set.remove(&e),
                };
            }
        }
        _ => {
            let all = holding(registry, None);
            *set = Some(
                all.into_iter()
                    .filter(|&e| registry.blob(e, blob).is_some())
                    .collect(),
            );
        }
    }
    set.iter().flatten().copied().collect()
}

/// Declares blob `name` a list of `stride`-byte records, each naming an entity (its bits, `u64`
/// little endian) at byte `offset`: the assets the records name are in use while the entity
/// holding the blob is, as if a field of it named them. Works in any load order; the caller
/// keeps the returned declarations for as long as they should hold (`luna.assets` keeps them
/// too).
pub fn entity_blob(
    registry: &Registry,
    name: &str,
    stride: u32,
    offset: u32,
) -> Arc<DeclaredBlobs> {
    let (stride, offset) = (stride as usize, offset as usize);
    assert!(
        offset + 8 <= stride,
        "a record of `{name}` too short to hold an entity"
    );
    let d = declarations(registry);
    let mut g = d.0.lock().unwrap_or_else(PoisonError::into_inner);
    if !g.lists.iter().any(|l| l.0 == name) {
        g.lists.push((name.to_string(), stride, offset));
    }
    drop(g);
    d
}

/// Declares blob `name` a hold: an asset whose tree holds it is in use, whatever names it (a
/// script fallback font, which no field names). Works in any load order, as [`entity_blob`].
pub fn holding_blob(registry: &Registry, name: &str) -> Arc<DeclaredBlobs> {
    let d = declarations(registry);
    let mut g = d.0.lock().unwrap_or_else(PoisonError::into_inner);
    if !g.holding.iter().any(|h| h == name) {
        g.holding.push(name.to_string());
    }
    drop(g);
    d
}

/// What the sweeps did since the module loaded, and what the next one needs: statistics, kept
/// in the database rather than the Registry.
#[derive(Default)]
pub(crate) struct Counters {
    pub unloads_idle: u64,
    pub unloads_budget: u64,
    pub reloads: u64,
    pub reload_bytes: u64,
    /// Stubs found in use that waited for a later frame under `reload_mb`, each counted once.
    pub reloads_deferred: u64,
    pub warm_hits: u64,
    pub mark_ms: f64,
    pub mark_rows: u64,
    /// The last sweep left the resident imports over the budget, all in use or not readable
    /// again.
    pub over_budget: bool,
    /// When the last sweep ran, on the clock of `luna.resource`.
    pub last_sweep: Option<u64>,
    /// The bytes of the resident imports the last sweep left, and the bytes loads added since.
    pub resident_bytes: u64,
    pub loaded_bytes: u64,
    /// The entities holding the declared blobs as of the last mark.
    pub holders: Holders,
    /// The stubs the last sweep found in use and no frame reloaded yet, and the resident
    /// imports whose remap changed, lowest entity first, and whether `reloads_deferred` counted
    /// them.
    pub waiting: BTreeMap<Entity, bool>,
    /// The resident imports among `waiting`, written over in place when their turn comes.
    pub remapping: BTreeSet<Entity>,
    /// The remaps blob as the last frame saw it.
    pub remaps: Vec<u8>,
    /// Reloads of resident imports whose remap changed, counted among `reloads` too.
    pub remap_reloads: u64,
}

fn settings(registry: &Registry) -> AssetSettings {
    let s = registry.find_singleton(ASSETS);
    let s = s.and_then(|s| registry.get::<AssetSettings>(s));
    s.copied().unwrap_or_default()
}

/// The tag sets that let queries see every row between them: a query skips `Prefab` and
/// `Disabled` rows unless it names the tag.
fn tag_sets(registry: &mut Registry) -> [Vec<ComponentId>; 4] {
    let (p, d) = (
        registry.register::<Prefab>(),
        registry.register::<Disabled>(),
    );
    [vec![], vec![p], vec![d], vec![p, d]]
}

/// Every entity holding component `id` (every live entity without one), prefab and disabled
/// ones included, sorted.
fn holding(registry: &mut Registry, id: Option<ComponentId>) -> Vec<Entity> {
    let mut out = Vec::new();
    for with in tag_sets(registry) {
        let desc = QueryDesc {
            terms: id.map(Access::Read).into_iter().collect(),
            with,
            ..QueryDesc::default()
        };
        let mut q = registry
            .query_dynamic(desc)
            .expect("a registered component");
        q.for_each_chunk_raw(registry, |c| out.extend_from_slice(c.entities));
    }
    out.sort();
    out
}

/// The entities of the asset tree of `root`: it and its descendants, except those at and below
/// another entity holding `Asset`.
pub(crate) fn asset_tree(registry: &Registry, root: Entity) -> Vec<Entity> {
    let asset = registry.component_id::<Asset>();
    let other = |c: &Entity| asset.is_some_and(|a| registry.has(*c, a));
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(e) = stack.pop() {
        out.push(e);
        stack.extend(registry.children(e).filter(|c| !other(c)));
    }
    out
}

/// The blobs the payload record of `root` names.
fn payload(registry: &Registry, root: Entity) -> Vec<BlobId> {
    let record = registry.blob_id(PAYLOAD_BLOB);
    let text = record
        .and_then(|b| registry.blob(root, b))
        .unwrap_or_default();
    let names = std::str::from_utf8(text).unwrap_or_default().lines();
    names.filter_map(|n| registry.blob_id(n)).collect()
}

/// The bytes the payload blobs of `root` hold on its tree.
fn payload_bytes(registry: &Registry, root: Entity) -> u64 {
    let blobs = payload(registry, root);
    let tree = asset_tree(registry, root);
    let held = tree
        .iter()
        .flat_map(|&e| blobs.iter().filter_map(move |&b| registry.blob(e, b)));
    held.map(|b| b.len() as u64).sum()
}

/// Records the load of import `root`: the names of the blobs `brought` onto its tree, its
/// payload, in blob [`PAYLOAD_BLOB`], and their bytes in [`AssetResidency`], used now.
pub(crate) fn loaded(
    registry: &mut Registry,
    db: &Shared,
    root: Entity,
    brought: &BTreeSet<BlobId>,
) {
    let skip = [ASSET_REFS_BLOB, PAYLOAD_BLOB].map(|n| registry.blob_id(n));
    let names: Vec<&str> = (brought.iter())
        .filter(|b| !skip.contains(&Some(**b)))
        .filter_map(|&b| registry.blob_name(b))
        .collect();
    let record = names.join("\n").into_bytes();
    let id = registry.register_blob(PAYLOAD_BLOB);
    registry.set_blob(root, id, record);
    let bytes = payload_bytes(registry, root);
    let last_used_ms = luna_resource::now_ms(registry);
    let r = AssetResidency {
        bytes,
        last_used_ms,
        in_use: true,
    };
    registry.insert(root, (r,));
    lock(db).residency.loaded_bytes += bytes;
}

/// Drops the payload of import `root` from every entity of its tree and makes it a stub.
fn unload(registry: &mut Registry, root: Entity) {
    let blobs = payload(registry, root);
    for e in asset_tree(registry, root) {
        for &b in &blobs {
            registry.remove_blob(e, b);
        }
    }
    if let Some(a) = registry.get_mut::<Asset>(root) {
        a.state = Asset::UNLOADED;
    }
}

/// Each component with entity fields but `Hierarchy` (the trees' own links): its id, its row
/// size and the offsets of its entity slots, an array's elements each a slot.
fn holders(registry: &Registry) -> Vec<(ComponentId, usize, Vec<usize>)> {
    let hierarchy = registry.component_id::<Hierarchy>();
    let comps = registry
        .components()
        .filter(|(id, _)| Some(*id) != hierarchy);
    comps
        .filter_map(|(id, d)| {
            let entity = d.fields.iter().filter(|f| f.kind == ScalarKind::Entity);
            let slots: Vec<usize> = entity
                .flat_map(|f| (0..f.count).map(move |k| (f.offset + 8 * k) as usize))
                .collect();
            (!slots.is_empty()).then_some((id, d.size as usize, slots))
        })
        .collect()
}

/// What a mark found: the asset roots (every entity holding `Asset`, sorted), whether each is in
/// use, and the rows it read.
struct Mark {
    roots: Vec<Entity>,
    in_use: Vec<bool>,
    rows: u64,
}

/// Marks what the entity `bits` names as a slot of `owner`: an asset reached from outside every
/// asset tree, or an edge from `owner`'s asset into another.
fn follow(
    of: &EntityMap<u32>,
    owner: Entity,
    bits: u64,
    reached: &mut [u64],
    edges: &mut Vec<(u32, u32)>,
) {
    let Some(&to) = Entity::from_bits(bits).and_then(|t| of.get(&t)) else {
        return;
    };
    match of.get(&owner) {
        None => reached[to as usize / 64] |= 1 << (to % 64),
        Some(&from) if from != to => edges.push((from, to)),
        Some(_) => {}
    }
}

/// Finds the assets in use. Roots are the live entities outside every asset tree, prefab and
/// disabled ones included; the rows of each component with entity fields are walked in
/// parallel over chunks, each worker setting bits in its own set of reached assets and keeping
/// the slots that lead from one asset's tree into another's as edges; the sets are merged, the
/// records of the declared entity blobs are followed as slots of the entities holding them, an
/// asset whose tree holds a declared holding blob is reached, and the edges of reached assets
/// followed.
fn mark(registry: &mut Registry, declared: &DeclaredBlobs, kept: &mut Holders) -> Mark {
    let asset = registry.register::<Asset>();
    let roots = holding(registry, Some(asset));
    let mut of: EntityMap<u32> = EntityMap::default();
    for (i, &r) in roots.iter().enumerate() {
        for e in asset_tree(registry, r) {
            of.insert(e, i as u32);
        }
    }
    let words = roots.len().div_ceil(64);
    let found = Mutex::new((vec![0u64; words], Vec::<(u32, u32)>::new(), 0u64));
    for (id, size, slots) in holders(registry) {
        for with in tag_sets(registry) {
            let desc = QueryDesc {
                terms: vec![Access::Read(id)],
                with,
                ..QueryDesc::default()
            };
            let mut q = registry
                .query_dynamic(desc)
                .expect("a registered component");
            q.par_for_each_chunk_raw(registry, |chunk| {
                let (mut reached, mut edges) = (vec![0u64; words], Vec::new());
                let rows = chunk.columns[0] as *const u8;
                for (r, &owner) in chunk.entities.iter().enumerate() {
                    for &at in &slots {
                        // SAFETY: the column holds `chunk.len` rows of `size` bytes, with an
                        // entity at `at`.
                        let bits =
                            unsafe { rows.add(r * size + at).cast::<u64>().read_unaligned() };
                        follow(&of, owner, bits, &mut reached, &mut edges);
                    }
                }
                let mut f = found.lock().unwrap_or_else(PoisonError::into_inner);
                f.0.iter_mut().zip(&reached).for_each(|(a, b)| *a |= b);
                f.1.append(&mut edges);
                f.2 += chunk.len as u64;
            });
        }
    }
    let (mut reached, mut edges, rows) = found.into_inner().unwrap_or_else(PoisonError::into_inner);
    let declared = declared.get();
    for (name, stride, offset) in &declared.lists {
        let Some(blob) = registry.blob_id(name) else {
            continue;
        };
        for owner in holders_of(registry, kept, blob) {
            for bits in records(
                registry.blob(owner, blob).unwrap_or_default(),
                *stride,
                *offset,
            ) {
                follow(&of, owner, bits, &mut reached, &mut edges);
            }
        }
    }
    for name in &declared.holding {
        let Some(blob) = registry.blob_id(name) else {
            continue;
        };
        for owner in holders_of(registry, kept, blob) {
            if let Some(&i) = of.get(&owner) {
                reached[i as usize / 64] |= 1 << (i % 64);
            }
        }
    }
    let mut in_use: Vec<bool> = (0..roots.len())
        .map(|i| reached[i / 64] >> (i % 64) & 1 == 1)
        .collect();
    let mut out = vec![Vec::new(); roots.len()];
    for (from, to) in edges {
        out[from as usize].push(to as usize);
    }
    let mut walk: Vec<usize> = (0..roots.len()).filter(|&i| in_use[i]).collect();
    while let Some(i) = walk.pop() {
        for &t in &out[i] {
            if !in_use[t] {
                in_use[t] = true;
                walk.push(t);
            }
        }
    }
    Mark {
        roots,
        in_use,
        rows,
    }
}

/// The system `luna.assets.residency`: every `sweep_ms` (0 turns residency off), and at once
/// after a load pushed the resident imports over the budget, it sweeps; every frame it reloads
/// stubs the sweep found in use, up to `reload_mb`.
pub(crate) fn run(registry: &mut Registry, db: &Shared, declared: &DeclaredBlobs) {
    queue_remapped(registry, db);
    let s = settings(registry);
    if s.sweep_ms == 0 {
        // Off, residency unloads nothing, but a switch still shows the new language's assets.
        if !lock(db).residency.waiting.is_empty() {
            reload_waiting(registry, db, &s);
        }
        return;
    }
    let now = luna_resource::now_ms(registry);
    let budget = u64::from(s.ram_budget_mb) << 20;
    let (sweeps, waits) = {
        let d = lock(db);
        let c = &d.residency;
        let due = (c.last_sweep).is_none_or(|t| now.saturating_sub(t) >= u64::from(s.sweep_ms));
        let total = c.resident_bytes + c.loaded_bytes;
        let crossed = budget > 0 && c.loaded_bytes > 0 && total > budget;
        (due || crossed, !c.waiting.is_empty())
    };
    if sweeps {
        sweep(registry, db, declared, &s, now);
    } else if waits {
        reload_waiting(registry, db, &s);
    }
}

/// When the remaps blob changed, puts each resident import whose payload is not its remap's
/// now on the reload list, so it is written over in place and shows its old payload until then.
/// A stub loads with the remap of the moment it is next in use.
fn queue_remapped(registry: &mut Registry, db: &Shared) {
    let blob = luna_app::state_blob(registry, ASSETS, REMAPS_BLOB).unwrap_or_default();
    if lock(db).residency.remaps == blob {
        return;
    }
    let blob = blob.to_vec();
    let import = registry.symbol("import").map(|s| s.0);
    let mut d = lock(db);
    let named = blob.as_chunks::<16>().0.iter();
    let named = named.map(|r| u64::from_le_bytes(r[..8].try_into().unwrap()));
    let ids: BTreeSet<u64> = named.chain(d.remapped.keys().copied()).collect();
    for id in ids {
        let Some(e) = d.loaded_entity(registry, id) else {
            continue;
        };
        let a = registry.get::<Asset>(e);
        if a.is_none_or(|a| a.state != Asset::READY || Some(a.kind) != import) {
            continue;
        }
        let shows = d.remapped.get(&id).copied().unwrap_or(id);
        if database::remap_of(registry, id) != shows {
            d.residency.remapping.insert(e);
            d.residency.waiting.entry(e).or_insert(false);
        }
    }
    d.residency.remaps = blob;
}

/// Reloads the waiting stubs, lowest entity first, while their `AssetResidency.bytes` stay
/// within `reload_mb` MiB this frame; the first always goes, so one larger than the bound
/// still returns. A stub loaded meanwhile, or despawned, leaves the list.
fn reload_waiting(registry: &mut Registry, db: &Shared, s: &AssetSettings) {
    let waiting = std::mem::take(&mut lock(db).residency.waiting);
    let bound = u64::from(s.reload_mb) << 20;
    let (mut first, mut spent, mut left, mut deferred) = (true, 0, BTreeMap::new(), 0);
    for (root, counted) in waiting {
        let state = registry.get::<Asset>(root).map(|a| a.state);
        let remap = lock(db).residency.remapping.contains(&root);
        // A switch rewrites resident imports only; one unloaded meanwhile waits for its next use.
        let wanted = match remap {
            true => state == Some(Asset::READY),
            false => state == Some(Asset::UNLOADED),
        };
        if !wanted {
            lock(db).residency.remapping.remove(&root);
            continue;
        }
        let Some(id) = registry.get::<AssetId>(root).map(|a| a.id) else {
            lock(db).residency.remapping.remove(&root);
            continue;
        };
        let shows = lock(db).remapped.get(&id).copied().unwrap_or(id);
        let changed = database::remap_of(registry, id) != shows;
        // Switched back before its turn: it shows what the language wants already.
        if remap && !changed {
            lock(db).residency.remapping.remove(&root);
            continue;
        }
        // What it held tells its size, unless it loads another language's payload now.
        let held = registry.get::<AssetResidency>(root).map_or(0, |r| r.bytes);
        let bytes = match changed {
            true => database::payload_size(registry, db, id).unwrap_or(held),
            false => held,
        };
        if !left.is_empty() || !first && spent + bytes > bound {
            deferred += u64::from(!counted);
            left.insert(root, true);
            continue;
        }
        (first, spent) = (false, spent + bytes);
        if remap {
            lock(db).residency.remapping.remove(&root);
        }
        match remap {
            true => {
                // Written over, it is no more in use than it was.
                let before = registry.get::<AssetResidency>(root).copied();
                match database::reload(registry, db, id, root) {
                    Ok(_) => lock(db).residency.remap_reloads += 1,
                    Err(m) => log::error!("luna.assets: an asset did not load its remap: {m}"),
                }
                if let (Some(b), Some(r)) = (before, registry.get_mut::<AssetResidency>(root)) {
                    (r.in_use, r.last_used_ms) = (b.in_use, b.last_used_ms);
                }
            }
            false => {
                if let Err(m) = database::load_asset(registry, id, "") {
                    log::error!("luna.assets: an asset in use did not load again: {m}");
                }
            }
        }
    }
    let mut d = lock(db);
    d.residency.waiting = left;
    d.residency.reloads_deferred += deferred;
}

/// Marks, stamps each import (one reached is in use now; one not keeps its stamp), reloads the
/// stubs in use within `reload_mb` and keeps the others waiting, unloads the warm imports
/// unused for `idle_ms`, then, while the resident ones exceed the budget, the warm one unused
/// longest (ties to the lower entity).
fn sweep(
    registry: &mut Registry,
    db: &Shared,
    declared: &DeclaredBlobs,
    s: &AssetSettings,
    now: u64,
) {
    // Times the walk for `asset.stats`; nothing simulated reads it.
    #[allow(clippy::disallowed_methods)]
    let started = luna_platform::Instant::now();
    let mut holders = std::mem::take(&mut lock(db).residency.holders);
    let mark = mark(registry, declared, &mut holders);
    lock(db).residency.holders = holders;
    let mark_ms = started.elapsed().as_secs_f64() * 1e3;
    let import = registry.symbol("import");
    let imports: Vec<(Entity, bool)> = (mark.roots.iter().zip(&mark.in_use))
        .filter(|(r, _)| registry.get::<Asset>(**r).map(|a| Symbol(a.kind)) == import)
        .map(|(r, u)| (*r, *u))
        .collect();
    let mut warm_hits = 0;
    let mut stubs = Vec::new();
    for &(root, used) in &imports {
        let state = registry.get::<Asset>(root).unwrap().state;
        let held = registry.get::<AssetResidency>(root).copied();
        if used && state == Asset::READY && held.is_some_and(|r| !r.in_use) {
            warm_hits += 1;
        }
        let r = match held {
            Some(r) if used => AssetResidency {
                last_used_ms: now,
                in_use: true,
                ..r
            },
            Some(r) => AssetResidency { in_use: false, ..r },
            // A snapshot leaves the record out; the tree says what it holds.
            None => AssetResidency {
                bytes: payload_bytes(registry, root),
                last_used_ms: now,
                in_use: used,
            },
        };
        if held != Some(r) {
            registry.insert(root, (r,));
        }
        if used && state == Asset::UNLOADED {
            stubs.push(root);
        }
    }
    // The stubs in use wait for `reload_waiting`; one this sweep no longer finds leaves.
    {
        let mut d = lock(db);
        let before = std::mem::take(&mut d.residency.waiting);
        let counted = |r: &Entity| before.get(r).copied().unwrap_or(false);
        let mut waiting: BTreeMap<Entity, bool> =
            stubs.into_iter().map(|r| (r, counted(&r))).collect();
        let ready = |r: &Entity| registry.get::<Asset>(*r).map(|a| a.state) == Some(Asset::READY);
        d.residency.remapping.retain(ready);
        let remapping = &d.residency.remapping;
        waiting.extend(before.iter().filter(|(r, _)| remapping.contains(r)));
        d.residency.waiting = waiting;
    }
    reload_waiting(registry, db, s);

    let mut total = 0;
    let mut warm = Vec::new();
    for &(root, _) in &imports {
        let (Some(a), Some(r)) = (
            registry.get::<Asset>(root),
            registry.get::<AssetResidency>(root),
        ) else {
            continue;
        };
        if a.state != Asset::READY {
            continue;
        }
        total += r.bytes;
        let id = registry.get::<AssetId>(root).map_or(0, |a| a.id);
        if !r.in_use {
            warm.push((r.last_used_ms, root, r.bytes, id));
        }
    }
    // Only what can be read back goes.
    warm.retain(|w| lock(db).reloadable(w.3));
    warm.sort();
    let (mut idle, mut budgeted) = (0, 0);
    let idle_ms = u64::from(s.idle_ms);
    let budget = u64::from(s.ram_budget_mb) << 20;
    for &(used, root, bytes, _) in &warm {
        let gone = idle_ms > 0 && now.saturating_sub(used) >= idle_ms;
        let over = budget > 0 && total > budget;
        if gone || over {
            unload(registry, root);
            total -= bytes;
            if gone {
                idle += 1;
            } else {
                budgeted += 1;
            }
        }
    }
    let mut d = lock(db);
    let c = &mut d.residency;
    c.unloads_idle += idle;
    c.unloads_budget += budgeted;
    c.warm_hits += warm_hits;
    c.mark_ms = mark_ms;
    c.mark_rows = mark.rows;
    c.over_budget = budget > 0 && total > budget;
    c.last_sweep = Some(now);
    c.resident_bytes = total;
    c.loaded_bytes = 0;
}

/// The asset `e` is part of: the nearest entity holding `Asset` at or above it.
fn asset_of(registry: &Registry, mut e: Entity) -> Option<Entity> {
    loop {
        if registry.get::<Asset>(e).is_some() {
            return Some(e);
        }
        e = registry.parent(e)?;
    }
}

/// Reloads the stubs the entity fields and declared entity blobs of `entities` name, and the
/// stubs the assets they name reach along their own (a material file a scene names keeps its
/// texture), so a tree spawned or copied is whole when its call returns.
pub(crate) fn reload_named(registry: &mut Registry, entities: &[Entity]) {
    if registry.component_id::<Asset>().is_none() {
        return;
    }
    let fields: BTreeSet<ComponentId> = holders(registry).into_iter().map(|h| h.0).collect();
    let declared = DECLARED.get(registry).map(|d| d.get()).unwrap_or_default();
    let lists: Vec<(BlobId, usize, usize)> = (declared.lists.iter())
        .filter_map(|(name, stride, offset)| Some((registry.blob_id(name)?, *stride, *offset)))
        .collect();
    let (mut seen, mut walk) = (BTreeSet::new(), entities.to_vec());
    while !walk.is_empty() {
        let mut named = BTreeSet::new();
        for e in walk.drain(..) {
            for &id in registry.component_ids(e) {
                if fields.contains(&id) {
                    let slots = asset_ref::slots_of(registry, e, id);
                    named.extend(slots.iter().filter_map(|s| asset_of(registry, s.target?)));
                }
            }
            for &(blob, stride, offset) in &lists {
                let bytes = registry.blob(e, blob).unwrap_or_default();
                let to = records(bytes, stride, offset).filter_map(Entity::from_bits);
                named.extend(to.filter_map(|t| asset_of(registry, t)));
            }
        }
        for root in named {
            if !seen.insert(root) {
                continue;
            }
            if registry.get::<Asset>(root).map(|a| a.state) == Some(Asset::UNLOADED) {
                let id = registry.get::<AssetId>(root).map(|a| a.id);
                if let Some(Err(m)) = id.map(|id| database::load_asset(registry, id, "")) {
                    log::error!("luna.assets: {m}");
                }
            }
            walk.extend(asset_tree(registry, root));
        }
    }
}

/// What `asset.stats` returns: the policy, the imports by state with their resident bytes, in
/// all and per payload blob, and the counters since the module loaded.
pub(crate) fn stats(registry: &mut Registry, db: &Shared) -> Value {
    let s = settings(registry);
    let asset = registry.register::<Asset>();
    let import = registry.symbol("import");
    let (mut resident, mut resident_bytes, mut in_use) = (0, 0, 0);
    let (mut warm, mut warm_bytes, mut unloaded) = (0, 0, 0);
    let mut by_blob: BTreeMap<String, u64> = BTreeMap::new();
    for root in holding(registry, Some(asset)) {
        let a = *registry.get::<Asset>(root).unwrap();
        if Some(Symbol(a.kind)) != import {
            continue;
        }
        let r = registry.get::<AssetResidency>(root).copied();
        match a.state {
            Asset::READY => {
                let bytes = r.map_or_else(|| payload_bytes(registry, root), |r| r.bytes);
                resident += 1;
                resident_bytes += bytes;
                if r.is_some_and(|r| !r.in_use) {
                    warm += 1;
                    warm_bytes += bytes;
                } else {
                    in_use += 1;
                }
                let tree = asset_tree(registry, root);
                for b in payload(registry, root) {
                    let held = tree.iter().filter_map(|&e| registry.blob(e, b));
                    let name = registry.blob_name(b).unwrap_or_default().to_string();
                    *by_blob.entry(name).or_default() += held.map(|h| h.len() as u64).sum::<u64>();
                }
            }
            Asset::UNLOADED => unloaded += 1,
            _ => {}
        }
    }
    let d = lock(db);
    let c = &d.residency;
    json!({
        "ram_budget_mb": s.ram_budget_mb,
        "idle_ms": s.idle_ms,
        "sweep_ms": s.sweep_ms,
        "reload_mb": s.reload_mb,
        "resident": resident,
        "resident_bytes": resident_bytes,
        "in_use": in_use,
        "warm": warm,
        "warm_bytes": warm_bytes,
        "unloaded": unloaded,
        "over_budget": c.over_budget,
        "by_blob": by_blob,
        "unloads": c.unloads_idle + c.unloads_budget,
        "unloads_idle": c.unloads_idle,
        "unloads_budget": c.unloads_budget,
        "reloads": c.reloads,
        "reload_bytes": c.reload_bytes,
        "reloads_deferred": c.reloads_deferred,
        "remap_reloads": c.remap_reloads,
        "warm_hits": c.warm_hits,
        "mark_ms": c.mark_ms,
        "mark_rows": c.mark_rows,
    })
}

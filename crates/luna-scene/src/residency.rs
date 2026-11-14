//! Residency of imports in `luna.assets`. An import nothing uses lets its payload (the blobs its
//! import put on its tree) go after an idle time, or sooner under the RAM budget, and keeps its
//! entities as a stub; a load, or a field pointed at it, brings the payload back into the same
//! entities. In use is what a mark reaches: from every live entity outside an asset tree along
//! entity fields into asset trees, and from a reached asset along its own fields.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, PoisonError};

use luna_ecs::{
    Access, BlobId, ComponentId, Disabled, Entity, EntityMap, Hierarchy, Prefab, QueryDesc,
    Registry, ScalarKind, Symbol, component,
};
use serde_json::{Value, json};

use crate::asset_ref::{self, ASSET_REFS_BLOB};
use crate::assets::{ASSETS, Asset, AssetSettings};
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

/// What the sweeps did since the module loaded, and what the next one needs: statistics, kept
/// in the database rather than the Registry.
#[derive(Default)]
pub(crate) struct Counters {
    pub unloads_idle: u64,
    pub unloads_budget: u64,
    pub reloads: u64,
    pub reload_bytes: u64,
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

/// Every entity holding component `id`, prefab and disabled ones included, sorted.
fn holding(registry: &mut Registry, id: ComponentId) -> Vec<Entity> {
    let mut out = Vec::new();
    for with in tag_sets(registry) {
        let desc = QueryDesc {
            terms: vec![Access::Read(id)],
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

/// Finds the assets in use. Roots are the live entities outside every asset tree, prefab and
/// disabled ones included; the rows of each component with entity fields are walked in
/// parallel over chunks, each worker setting bits in its own set of reached assets and keeping
/// the slots that lead from one asset's tree into another's as edges; the sets are merged, and
/// the edges of reached assets followed.
fn mark(registry: &mut Registry) -> Mark {
    let asset = registry.register::<Asset>();
    let roots = holding(registry, asset);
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
                for (r, owner) in chunk.entities.iter().enumerate() {
                    for &at in &slots {
                        // SAFETY: the column holds `chunk.len` rows of `size` bytes, with an
                        // entity at `at`.
                        let bits =
                            unsafe { rows.add(r * size + at).cast::<u64>().read_unaligned() };
                        let Some(&to) = Entity::from_bits(bits).and_then(|t| of.get(&t)) else {
                            continue;
                        };
                        match of.get(owner) {
                            None => reached[to as usize / 64] |= 1 << (to % 64),
                            Some(&from) if from != to => edges.push((from, to)),
                            Some(_) => {}
                        }
                    }
                }
                let mut f = found.lock().unwrap_or_else(PoisonError::into_inner);
                f.0.iter_mut().zip(&reached).for_each(|(a, b)| *a |= b);
                f.1.append(&mut edges);
                f.2 += chunk.len as u64;
            });
        }
    }
    let (reached, edges, rows) = found.into_inner().unwrap_or_else(PoisonError::into_inner);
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
/// after a load pushed the resident imports over the budget, it sweeps.
pub(crate) fn run(registry: &mut Registry, db: &Shared) {
    let s = settings(registry);
    if s.sweep_ms == 0 {
        return;
    }
    let now = luna_resource::now_ms(registry);
    let budget = u64::from(s.ram_budget_mb) << 20;
    {
        let d = lock(db);
        let c = &d.residency;
        let due = (c.last_sweep).is_none_or(|t| now.saturating_sub(t) >= u64::from(s.sweep_ms));
        let total = c.resident_bytes + c.loaded_bytes;
        let crossed = budget > 0 && c.loaded_bytes > 0 && total > budget;
        if !due && !crossed {
            return;
        }
    }
    sweep(registry, db, &s, now);
}

/// Marks, stamps each import (one reached is in use now; one not keeps its stamp), reloads the
/// stubs in use, unloads the warm imports unused for `idle_ms`, then, while the resident ones
/// exceed the budget, the warm one unused longest (ties to the lower entity).
fn sweep(registry: &mut Registry, db: &Shared, s: &AssetSettings, now: u64) {
    // Times the walk for `asset.stats`; nothing simulated reads it.
    #[allow(clippy::disallowed_methods)]
    let started = luna_platform::Instant::now();
    let mark = mark(registry);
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
    // shortcut: every stub in use loads again in this sweep, whatever its size; bound it by
    // `reload_mb` a frame once a scene switch measures what a frame can take.
    for root in stubs {
        let id = registry.get::<AssetId>(root).map(|a| a.id);
        if let Some(Err(m)) = id.map(|id| database::load_asset(registry, id, "")) {
            log::error!("luna.assets: an asset in use did not load again: {m}");
        }
    }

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

/// The stub `e` is part of: the nearest entity holding `Asset` at or above it, when that is
/// unloaded.
fn stub_of(registry: &Registry, mut e: Entity) -> Option<Entity> {
    loop {
        if let Some(a) = registry.get::<Asset>(e) {
            return (a.state == Asset::UNLOADED).then_some(e);
        }
        e = registry.parent(e)?;
    }
}

/// Reloads the stubs the entity fields of `entities` name, so a tree copied from a prefab is
/// whole when its call returns.
pub(crate) fn reload_named(registry: &mut Registry, entities: &[Entity]) {
    if registry.component_id::<Asset>().is_none() {
        return;
    }
    let mut stubs = BTreeSet::new();
    for (id, _, _) in holders(registry) {
        for &e in entities {
            let slots = asset_ref::slots_of(registry, e, id);
            stubs.extend(slots.iter().filter_map(|s| stub_of(registry, s.target?)));
        }
    }
    for root in stubs {
        let id = registry.get::<AssetId>(root).map(|a| a.id);
        if let Some(Err(m)) = id.map(|id| database::load_asset(registry, id, "")) {
            log::error!("luna.assets: {m}");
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
    for root in holding(registry, asset) {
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
        "warm_hits": c.warm_hits,
        "mark_ms": c.mark_ms,
        "mark_rows": c.mark_rows,
    })
}

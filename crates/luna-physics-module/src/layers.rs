//! The layer table on the `luna.physics` singleton, changed while the module runs: a new table
//! rebuilds the world (through a byte copy of its bodies and state) so every body
//! keeps its id and state. Collision group filter tables are Registry data here too.

use std::collections::BTreeMap;
use std::sync::Arc;

use luna_ecs::{Entity, Registry, component};
use luna_physics::layers::{CollisionGroup, GroupFilter, GroupFilterTable};
use luna_platform::log;
use serde_json::{Value, json};

use crate::{
    MAX_LAYERS, NO_GROUP_FILTER, PHYSICS, PhysicsLayerTable, WorldCopy, sync_in, sync_out,
};

/// Replaces the layer table, rebuilding the world with every body, constraint and object kept,
/// and writes it to the `luna.physics` singleton. Fails, changing nothing, when the table is
/// invalid or a body is in a layer that would no longer exist or allow its motion type.
pub fn set_layers(registry: &mut Registry, layers: PhysicsLayerTable) -> Result<(), String> {
    if crate::physics_of(registry).is_none() {
        return Err("luna.physics is not running".into());
    }
    layers.check()?;
    sync_in(registry);
    let physics = crate::physics_of(registry).unwrap();
    if let Some(b) = physics
        .world
        .bodies()
        .iter()
        .find(|b| !layers.allows(b.object_layer() as u32, b.motion_type()))
    {
        return Err(format!(
            "a {:?} body is in layer {}, which the new layers do not allow",
            b.motion_type(),
            b.object_layer()
        ));
    }
    drop(physics);
    let mut physics = crate::take_physics(registry).unwrap();
    physics.layers = layers;
    let mut rebuilt = WorldCopy::save(physics).restore()?;
    // What held a sleeping body up may no longer collide with it.
    let ids: Vec<_> = rebuilt
        .world
        .bodies()
        .iter()
        .filter(|b| !b.is_static())
        .map(|b| b.id())
        .collect();
    rebuilt.world.activate_bodies(&ids);
    crate::put_physics(registry, rebuilt);
    let single = registry.singleton(PHYSICS);
    if registry.get::<PhysicsLayerTable>(single) != Some(&layers) {
        registry.insert(single, (layers,));
    }
    sync_out(registry);
    Ok(())
}

/// Applies the singleton's layer table when its change log has entries since the last look (and
/// on the first look). A table that cannot be applied is logged and overwritten with the running
/// layers; a removed one is put back.
pub(crate) fn sync(registry: &mut Registry) {
    let Some(mut cursor) = crate::physics_of_mut(registry).map(|mut p| p.layer_cursor.take())
    else {
        return;
    };
    let look = match &mut cursor {
        Some(c) => registry.read_changes(c).is_none_or(|log| !log.is_empty()),
        None => {
            let id = registry.register::<PhysicsLayerTable>();
            cursor = Some(registry.track_changes(id));
            true
        }
    };
    let running = {
        let mut physics = crate::physics_of_mut(registry).unwrap();
        physics.layer_cursor = cursor;
        physics.layers
    };
    if !look {
        return;
    }
    let single = registry.singleton(PHYSICS);
    match registry.get::<PhysicsLayerTable>(single).copied() {
        Some(t) if t == running => {}
        Some(t) => {
            if let Err(e) = set_layers(registry, t) {
                log::warn!(
                    "luna.physics: layer table not applied ({e}); keeping the running layers"
                );
                registry.insert(single, (running,));
            }
        }
        None => {
            registry.insert(single, (running,));
        }
    }
}

/// The singleton's layer table.
fn table(registry: &mut Registry) -> PhysicsLayerTable {
    let single = registry.singleton(PHYSICS);
    registry
        .get::<PhysicsLayerTable>(single)
        .copied()
        .unwrap_or_default()
}

fn layers_json(t: &PhysicsLayerTable) -> Value {
    let n = t.count.min(MAX_LAYERS);
    let layers: Vec<Value> = (0..n)
        .map(|i| {
            let static_only = t.static_only & (1 << i) != 0;
            json!({"broad_phase": t.broad_phase[i as usize], "static_only": static_only})
        })
        .collect();
    let collide: Vec<[u32; 2]> = (0..n)
        .flat_map(|a| (0..=a).map(move |b| [a, b]))
        .filter(|&[a, b]| t.collides(a, b))
        .collect();
    json!({"layers": layers, "collide": collide})
}

/// `p` when both layers fit in the table.
fn in_table(p: [u32; 2]) -> Result<[u32; 2], String> {
    if p.iter().all(|&l| l < MAX_LAYERS) {
        Ok(p)
    } else {
        Err(format!(
            "layer pair {p:?} names a layer that does not exist"
        ))
    }
}

fn layers_arg(args: &Value, now: &PhysicsLayerTable) -> Result<PhysicsLayerTable, String> {
    let mut out = *now;
    if let Some(v) = args.get("layers") {
        let items = v.as_array().ok_or("`layers` must be a list")?;
        if items.len() > MAX_LAYERS as usize {
            return Err(format!("need 1 to {MAX_LAYERS} object layers"));
        }
        out.count = items.len() as u32;
        out.static_only = 0;
        out.broad_phase = [0; 32];
        for (i, l) in items.iter().enumerate() {
            let f = crate::args::Fields::new(Some(l), format!("layers[{i}]"))?;
            let bp = f.u32("broad_phase", i as u32)?;
            out.broad_phase[i] = u8::try_from(bp)
                .map_err(|_| format!("`layers[{i}].broad_phase` must be below 255"))?;
            if f.bool("static_only", false)? {
                out.static_only |= 1 << i;
            }
            f.finish()?;
        }
    }
    if let Some(v) = args.get("collide") {
        let pairs: Option<Vec<[u32; 2]>> = v.as_array().and_then(|a| {
            a.iter()
                .map(|p| {
                    let p = p.as_array().filter(|p| p.len() == 2)?;
                    let n = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
                    Some([n(&p[0])?, n(&p[1])?])
                })
                .collect()
        });
        out.collides = [0; 32];
        for p in pairs.ok_or("`collide` must list [layer, layer] pairs")? {
            let [a, b] = in_table(p)?;
            out.set_collides(a, b, true);
        }
    }
    for (key, on) in [("enable", true), ("disable", false)] {
        let Some(v) = args.get(key) else { continue };
        let pair = crate::args::floats::<2>(v)
            .filter(|p| p.iter().all(|x| *x >= 0.0 && x.fract() == 0.0))
            .ok_or_else(|| format!("`{key}` must be a [layer, layer] pair"))?;
        let [a, b] = in_table(pair.map(|x| x as u32))?;
        out.set_collides(a, b, on);
    }
    Ok(out)
}

/// The object layers and colliding pairs as JSON: `{layers: [{broad_phase, static_only}],
/// collide: [[a, b], ...]}`.
pub fn get_layers_json(registry: &mut Registry) -> Result<Value, String> {
    if crate::physics_of(registry).is_none() {
        return Err("luna.physics is not running".into());
    }
    Ok(layers_json(&table(registry)))
}

/// Changes the layer table from JSON: `layers` (`[{broad_phase, static_only}]`, layer i is
/// entry i), `collide` (every colliding `[layer, layer]` pair, replacing the table), `enable`
/// and `disable` (one pair each); absent fields keep their value. Then as [`set_layers`].
/// Returns the layers as [`get_layers_json`] does.
pub fn set_layers_json(registry: &mut Registry, args: &Value) -> Result<Value, String> {
    if crate::physics_of(registry).is_none() {
        return Err("luna.physics is not running".into());
    }
    let layers = layers_arg(args, &table(registry))?;
    set_layers(registry, layers)?;
    Ok(layers_json(&layers))
}

component! {
    /// A collision group filter table: bodies whose `RigidBody::group_filter` is `handle` and
    /// whose `group_id`s are equal collide unless their `sub_group_id`s are a pair in the
    /// entity's blob [`GROUP_FILTER_PAIRS_BLOB`]; different group ids always collide.
    /// `sub_groups` (1 to 4096) counts the sub groups. Any entity may hold one; `add_group_filter`
    /// makes them children of the `luna.physics` singleton. A change applies at the next sync-in,
    /// to bodies made from then on and to live bodies naming the handle. Of two tables with one
    /// handle the one on the lower entity is used; pairs naming a sub group that does not exist
    /// or the same one twice are left out (both logged).
    pub struct PhysicsGroupFilter {
        pub handle: u32,
        pub sub_groups: u32,
    }
}

/// The sub group pairs of a [`PhysicsGroupFilter`] table that do not collide: little-endian
/// `u32` pairs.
pub const GROUP_FILTER_PAIRS_BLOB: &str = "luna-physics-module::group_filter_pairs";

/// A group filter table as the module uses it.
pub(crate) struct GroupTable {
    sub_groups: u32,
    pairs: Vec<[u32; 2]>,
    pub(crate) filter: Arc<dyn GroupFilter>,
}

type Tables = BTreeMap<u32, (u32, Vec<[u32; 2]>)>;

/// The tables in the Registry by handle, as (sub groups, disabled pairs).
fn read_tables(registry: &mut Registry) -> Tables {
    let blob = registry.register_blob(GROUP_FILTER_PAIRS_BLOB);
    let mut found: Vec<(Entity, PhysicsGroupFilter)> = Vec::new();
    registry
        .query::<(Entity, &PhysicsGroupFilter)>()
        .for_each(registry, |(e, f)| found.push((e, *f)));
    found.sort_by_key(|(e, _)| e.to_bits());
    let mut tables = Tables::new();
    for (e, f) in found {
        if f.handle == NO_GROUP_FILTER || tables.contains_key(&f.handle) {
            log::warn!(
                "luna.physics: group filter {e:?} is not used: handle {} is taken",
                f.handle
            );
            continue;
        }
        let n = f.sub_groups.clamp(1, 4096);
        let words: Vec<u32> = (registry.blob(e, blob).unwrap_or_default())
            .as_chunks::<4>()
            .0
            .iter()
            .map(|w| u32::from_le_bytes(*w))
            .collect();
        let mut pairs = Vec::new();
        for &[a, b] in words.as_chunks::<2>().0 {
            if a < n && b < n && a != b {
                pairs.push([a, b]);
            } else {
                log::warn!("luna.physics: group filter {e:?} leaves out the pair [{a}, {b}]");
            }
        }
        tables.insert(f.handle, (n, pairs));
    }
    tables
}

/// Reads the [`PhysicsGroupFilter`] tables when their change logs have entries since the last
/// look (and on the first look), and gives live bodies naming a changed table its new filter.
pub(crate) fn sync_group_filters(registry: &mut Registry) {
    let Some(mut cursors) = crate::physics_of_mut(registry).map(|mut p| p.filter_cursors.take())
    else {
        return;
    };
    let look = match &mut cursors {
        Some([tables, pairs]) => {
            let a = (registry.read_changes(tables)).is_none_or(|log| !log.is_empty());
            let b = (registry.read_changes(pairs)).is_none_or(|log| !log.is_empty());
            a || b
        }
        None => {
            let id = registry.register::<PhysicsGroupFilter>();
            let blob = registry.register_blob(GROUP_FILTER_PAIRS_BLOB);
            cursors = Some([
                registry.track_changes(id),
                registry.track_blob_changes(blob),
            ]);
            true
        }
    };
    crate::physics_of_mut(registry).unwrap().filter_cursors = cursors;
    if !look {
        return;
    }
    let tables = read_tables(registry);
    let mut physics = crate::physics_of_mut(registry).unwrap();
    let mut old = std::mem::take(&mut physics.filters);
    let mut changed = Vec::new();
    for (handle, (sub_groups, pairs)) in tables {
        let table = match old.remove(&handle) {
            Some(t) if t.sub_groups == sub_groups && t.pairs == pairs => t,
            _ => {
                changed.push(handle);
                let mut f = GroupFilterTable::new(sub_groups);
                for &[a, b] in &pairs {
                    f.disable_collision(a, b);
                }
                GroupTable {
                    sub_groups,
                    pairs,
                    filter: Arc::new(f),
                }
            }
        };
        physics.filters.insert(handle, table);
    }
    let live: Vec<_> = physics.owners.values().copied().collect();
    for id in live {
        let rb = physics.applied.get(id.index() as usize).copied().flatten();
        let Some(rb) = rb.filter(|rb| changed.contains(&rb.group_filter)) else {
            continue;
        };
        let filter = physics.filters[&rb.group_filter].filter.clone();
        if let Some(body) = physics.world.body_mut(id) {
            body.set_collision_group(CollisionGroup {
                group_filter: Some(filter),
                group_id: rb.group_id,
                sub_group_id: rb.sub_group_id,
            });
        }
    }
}

/// Adds a collision group filter table as a child of the `luna.physics` singleton:
/// `sub_groups` sub groups that all collide except the `disabled` pairs. Returns its handle for
/// `RigidBody::group_filter`, one above every handle in use (0 for the first).
pub fn add_group_filter(
    registry: &mut Registry,
    sub_groups: u32,
    disabled: &[[u32; 2]],
) -> Result<u32, String> {
    if !(1..=4096).contains(&sub_groups) {
        return Err("`sub_groups` must be 1..=4096".into());
    }
    if let Some([a, b]) =
        (disabled.iter().copied()).find(|&[a, b]| a >= sub_groups || b >= sub_groups || a == b)
    {
        return Err(format!(
            "disabled pair [{a}, {b}] must name two different sub groups below {sub_groups}"
        ));
    }
    if crate::physics_of(registry).is_none() {
        return Err("luna.physics is not running".into());
    }
    let mut top: Option<u32> = None;
    registry
        .query::<&PhysicsGroupFilter>()
        .for_each(registry, |f| top = top.max(Some(f.handle)));
    let handle = top.map_or(0, |h| h.saturating_add(1));
    let e = registry.spawn((PhysicsGroupFilter { handle, sub_groups },));
    let single = registry.singleton(PHYSICS);
    registry
        .attach(e, single, None)
        .expect("a new entity attaches under a live one");
    let blob = registry.register_blob(GROUP_FILTER_PAIRS_BLOB);
    let bytes = disabled.iter().flatten().flat_map(|v| v.to_le_bytes());
    registry.set_blob(e, blob, bytes.collect::<Vec<u8>>());
    sync_group_filters(registry);
    Ok(handle)
}

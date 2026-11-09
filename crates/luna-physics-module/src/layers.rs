//! The layer table on the `luna.physics` singleton, changed while the module runs: a new table
//! rebuilds the world (through a byte copy of its bodies and state) so every body
//! keeps its id and state. Collision group filters are registered here too.

use std::sync::Arc;

use luna_app::{CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use luna_ecs::World;
use luna_physics::layers::GroupFilterTable;
use luna_platform::log;
use serde_json::{Value, json};

use crate::args::{desc, invalid};
use crate::{MAX_LAYERS, PHYSICS, PhysicsLayerTable, WorldCopy, sync_in, sync_out};

/// Replaces the layer table, rebuilding the world with every body, constraint and object kept,
/// and writes it to the `luna.physics` singleton. Fails, changing nothing, when the table is
/// invalid or a body is in a layer that would no longer exist or allow its motion type.
pub fn set_layers(world: &mut World, layers: PhysicsLayerTable) -> Result<(), String> {
    if crate::physics_of(world).is_none() {
        return Err("luna.physics is not running".into());
    }
    layers.check()?;
    sync_in(world);
    let physics = crate::physics_of(world).unwrap();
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
    let mut physics = crate::take_physics(world).unwrap();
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
    crate::put_physics(world, rebuilt);
    let single = world.singleton(PHYSICS);
    if world.get::<PhysicsLayerTable>(single) != Some(&layers) {
        world.insert(single, (layers,));
    }
    sync_out(world);
    Ok(())
}

/// Applies the singleton's layer table when its change log has entries since the last look (and
/// on the first look). A table that cannot be applied is logged and overwritten with the running
/// layers; a removed one is put back.
pub(crate) fn sync(world: &mut World) {
    let Some(mut cursor) = crate::physics_of_mut(world).map(|mut p| p.layer_cursor.take()) else {
        return;
    };
    let look = match &mut cursor {
        Some(c) => world.read_changes(c).is_none_or(|log| !log.is_empty()),
        None => {
            let id = world.register::<PhysicsLayerTable>();
            cursor = Some(world.track_changes(id));
            true
        }
    };
    let running = {
        let mut physics = crate::physics_of_mut(world).unwrap();
        physics.layer_cursor = cursor;
        physics.layers
    };
    if !look {
        return;
    }
    let single = world.singleton(PHYSICS);
    match world.get::<PhysicsLayerTable>(single).copied() {
        Some(t) if t == running => {}
        Some(t) => {
            if let Err(e) = set_layers(world, t) {
                log::warn!(
                    "luna.physics: layer table not applied ({e}); keeping the running layers"
                );
                world.insert(single, (running,));
            }
        }
        None => {
            world.insert(single, (running,));
        }
    }
}

/// The singleton's layer table.
fn table(world: &mut World) -> PhysicsLayerTable {
    let single = world.singleton(PHYSICS);
    world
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

/// Registers a collision group filter table: `sub_groups` sub groups that all collide except the
/// `disabled` pairs. Returns its handle for `RigidBody::group_filter`.
pub fn add_group_filter(
    world: &mut World,
    sub_groups: u32,
    disabled: &[[u32; 2]],
) -> Result<u32, String> {
    if !(1..=4096).contains(&sub_groups) {
        return Err("`sub_groups` must be 1..=4096".into());
    }
    let mut t = GroupFilterTable::new(sub_groups);
    for &[a, b] in disabled {
        if a >= sub_groups || b >= sub_groups || a == b {
            return Err(format!(
                "disabled pair [{a}, {b}] must name two different sub groups below {sub_groups}"
            ));
        }
        t.disable_collision(a, b);
    }
    let mut filters = crate::group_filters_of_mut(world).ok_or("luna.physics is not running")?;
    Ok(filters.add(Arc::new(t)))
}

pub(crate) fn register(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.capability(
        CapabilityDesc {
            idempotent: true,
            examples: vec![Example::new(json!({}), "which layers collide")],
            output_schema: Some(json!({"type": "object", "properties": {"layers": {"type": "array"}, "collide": {"type": "array"}}})),
            ..desc(
                "physics.layer.get",
                Effects::ReadOnly,
                "Get collision layers",
                "The object layers (broadphase layer, static only) and the pairs of layers that collide.",
                "Bodies name their layer in `RigidBody::layer` (physics.body.create `layer`). \
                 The same table is the `PhysicsLayerTable` component of the `luna.physics` \
                 singleton (ecs.singleton.get), which ecs.set may write.",
                &["layer", "collision", "filter", "broadphase"],
            )
        }
        .replaced_by_eval("luna.world.get(luna.world.singleton(\"luna.physics\"), PhysicsLayerTable)"),
        |app, _| {
            crate::caps::physics(app)?;
            Ok(layers_json(&table(&mut app.world)))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "properties": {
                    "layers": {"type": "array", "description": "The new object layers, [{broad_phase, static_only}]; layer i is entry i."},
                    "collide": {"type": "array", "description": "Every [layer, layer] pair that collides (replaces the table)."},
                    "enable": {"type": "array", "description": "[layer, layer]: make one pair collide."},
                    "disable": {"type": "array", "description": "[layer, layer]: make one pair stop colliding."},
                },
            }),
            examples: vec![
                Example::new(json!({"layers": [{"broad_phase": 0, "static_only": true}, {"broad_phase": 1}, {"broad_phase": 1}], "enable": [2, 0]}), "add a moving layer 2 that only hits the static layer"),
                Example::new(json!({"disable": [1, 1]}), "moving bodies stop hitting each other"),
            ],
            ..desc(
                "physics.layer.set",
                Effects::Mutating,
                "Set collision layers",
                "Change the object layers and which layer pairs collide; the world is rebuilt with every body kept.",
                "Absent fields keep their current value. Fails, changing nothing, when a body \
                 is in a layer that would no longer exist or allow its motion type. \
                 Bodies keep their ids and state and are woken.",
                &["layer", "collision", "filter", "ignore", "pair"],
            )
        }
        .replaced_by_eval("luna.world.set(luna.world.singleton(\"luna.physics\"), PhysicsLayerTable, { count, collides })"),
        |app, args| {
            crate::caps::physics(app)?;
            let layers = layers_arg(&args, &table(&mut app.world)).map_err(invalid)?;
            set_layers(&mut app.world, layers).map_err(invalid)?;
            Ok(layers_json(&layers))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "required": ["sub_groups"],
                "properties": {
                    "sub_groups": {"type": "integer", "minimum": 1, "maximum": 4096},
                    "disabled": {"type": "array", "description": "[sub group, sub group] pairs that do not collide within one group."},
                },
            }),
            output_schema: Some(json!({"type": "object", "properties": {"group_filter": {"type": "integer"}}})),
            examples: vec![Example::new(json!({"sub_groups": 3, "disabled": [[0, 1], [1, 2]]}), "a chain whose neighbouring links ignore each other")],
            ..desc(
                "physics.group_filter.create",
                Effects::Mutating,
                "Create group filter",
                "Register a collision group filter table and return its handle for physics.body.create `group_filter`.",
                "Bodies with this filter and the same `group_id` collide unless their \
                 `sub_group_id`s are a disabled pair; different group ids always collide.",
                &["collision group", "filter", "ignore", "sub group"],
            )
        },
        |app, args| {
            let n = crate::caps::integer(&args, "sub_groups", 0)?;
            let disabled: Option<Vec<[u32; 2]>> = match args.get("disabled") {
                None => Some(Vec::new()),
                Some(v) => v.as_array().and_then(|a| {
                    a.iter()
                        .map(|p| {
                            let p = p.as_array().filter(|p| p.len() == 2)?;
                            let n = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
                            Some([n(&p[0])?, n(&p[1])?])
                        })
                        .collect()
                }),
            };
            let disabled = disabled.ok_or_else(|| invalid("`disabled` must list [a, b] pairs".into()))?;
            let h = add_group_filter(&mut app.world, n, &disabled).map_err(|e| {
                if e.contains("running") { CapError::Failed(e) } else { invalid(e) }
            })?;
            Ok(json!({"group_filter": h}))
        },
    )
}

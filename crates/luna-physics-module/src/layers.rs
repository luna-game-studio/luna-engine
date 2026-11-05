//! Object layers and collision group filters changed while the module runs: a new layer table
//! rebuilds the world (through the same byte snapshot as disabling the module) so every body
//! keeps its id and state.

use std::sync::Arc;

use luna_app::{CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use luna_ecs::World;
use luna_physics::layers::GroupFilterTable;
use serde_json::{Value, json};

use crate::args::{desc, invalid};
use crate::{
    ObjectLayerDesc, Physics, PhysicsGroupFilters, PhysicsLayers, PhysicsSnapshot, sync_in,
    sync_out,
};

/// Replaces the object layers and the layer pairs that collide, rebuilding the world with every
/// body, constraint and object kept. Fails, changing nothing, when the layers are invalid or a
/// body is in a layer that would no longer exist or allow its motion type. The `PhysicsLayers` resource
/// follows, so the layers also hold after the module reloads.
pub fn set_layers(world: &mut World, layers: PhysicsLayers) -> Result<(), String> {
    if world.resource::<Physics>().is_none() {
        return Err("luna.physics is not running".into());
    }
    Physics::with_layers(layers.clone())?;
    sync_in(world);
    let physics = world.resource::<Physics>().unwrap();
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
    let mut physics = world.remove_resource::<Physics>().unwrap();
    physics.layers = layers.clone();
    let mut rebuilt = PhysicsSnapshot::save(physics).restore()?;
    // What held a sleeping body up may no longer collide with it.
    let ids: Vec<_> = rebuilt
        .world
        .bodies()
        .iter()
        .filter(|b| !b.is_static())
        .map(|b| b.id())
        .collect();
    rebuilt.world.activate_bodies(&ids);
    world.insert_resource(rebuilt);
    world.insert_resource(layers);
    sync_out(world);
    Ok(())
}

fn layers_json(l: &PhysicsLayers) -> Value {
    let layers: Vec<Value> = l
        .layers
        .iter()
        .map(|d| json!({"broad_phase": d.broad_phase, "static_only": d.static_only}))
        .collect();
    json!({"layers": layers, "collide": l.collide})
}

fn layers_arg(args: &Value, now: &PhysicsLayers) -> Result<PhysicsLayers, String> {
    let mut out = now.clone();
    if let Some(v) = args.get("layers") {
        let items = v.as_array().ok_or("`layers` must be a list")?;
        out.layers = items
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let f = crate::args::Fields::new(Some(l), format!("layers[{i}]"))?;
                let bp = f.u32("broad_phase", i as u32)?;
                let d = ObjectLayerDesc {
                    broad_phase: u8::try_from(bp)
                        .map_err(|_| format!("`layers[{i}].broad_phase` must be below 255"))?,
                    static_only: f.bool("static_only", false)?,
                };
                f.finish()?;
                Ok(d)
            })
            .collect::<Result<_, String>>()?;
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
        out.collide = pairs.ok_or("`collide` must list [layer, layer] pairs")?;
    }
    for (key, on) in [("enable", true), ("disable", false)] {
        let Some(v) = args.get(key) else { continue };
        let pair = crate::args::floats::<2>(v)
            .filter(|p| p.iter().all(|x| *x >= 0.0 && x.fract() == 0.0))
            .ok_or_else(|| format!("`{key}` must be a [layer, layer] pair"))?;
        let pair = pair.map(|x| x as u32);
        out.collide
            .retain(|p| *p != pair && *p != [pair[1], pair[0]]);
        if on {
            out.collide.push(pair);
        }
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
    let filters = world
        .resource_mut::<PhysicsGroupFilters>()
        .ok_or("luna.physics is not running")?;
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
                "Bodies name their layer in `RigidBody::layer` (physics.create_body `layer`).",
                &["layer", "collision", "filter", "broadphase"],
            )
        },
        |app, _| {
            let p = crate::caps::physics(app)?;
            Ok(layers_json(p.layers()))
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
        },
        |app, args| {
            let now = crate::caps::physics(app)?.layers().clone();
            let layers = layers_arg(&args, &now).map_err(invalid)?;
            set_layers(&mut app.world, layers).map_err(invalid)?;
            Ok(layers_json(crate::caps::physics(app)?.layers()))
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
                "Register a collision group filter table and return its handle for physics.create_body `group_filter`.",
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

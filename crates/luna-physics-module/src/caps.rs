//! The `physics.*` capabilities.

use luna_app::{App, CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use luna_ecs::{CORE, Entity, FixedTime};
use luna_physics::math::{Quat, Vec3A};
use luna_physics::shape::ShapeRef;
use luna_scene::Transform;
use serde_json::{Map, Value, json};

use crate::query::{self, BodyPush, Push, QueryFilter};
use crate::{
    LAYER_MOVING, LAYER_NON_MOVING, MotionType, NO_GROUP_FILTER, Physics, RigidBody, STATE_BLOB,
    ShapeDesc, Velocity, body_info, remove_body, restore_state, save_state, spawn_body, state,
    sync_in,
};

pub(crate) fn physics(app: &mut App) -> Result<luna_app::SlotMut<Physics>, CapError> {
    crate::physics_of_mut(&app.world)
        .ok_or_else(|| CapError::Failed("luna.physics is not running".into()))
}

/// The simulation after a sync-in, so it holds every body the components describe.
pub(crate) fn synced(app: &mut App) -> Result<luna_app::SlotMut<Physics>, CapError> {
    physics(app)?;
    sync_in(&mut app.world);
    physics(app)
}

/// `args.layers` (object layer numbers) and `args.ignore_sensors` as a query filter.
fn filter_arg(args: &Value) -> Result<QueryFilter, CapError> {
    let mut layers = 0;
    if let Some(v) = args.get("layers") {
        let bad = || invalid("`layers` must be an array of object layers 0..=31");
        for l in v.as_array().ok_or_else(bad)? {
            let l = l.as_u64().filter(|&l| l < 32).ok_or_else(bad)?;
            layers |= 1 << l;
        }
    }
    Ok(QueryFilter {
        layers,
        ignore_sensors: boolean(args, "ignore_sensors", false)?,
    })
}

fn filter_schema() -> [(&'static str, Value); 2] {
    [
        (
            "layers",
            json!({"type": "array", "items": {"type": "integer", "minimum": 0, "maximum": 31}, "description": "Object layers to report (default every layer)."}),
        ),
        (
            "ignore_sensors",
            json!({"type": "boolean", "default": false, "description": "Leave sensor bodies out."}),
        ),
    ]
}

/// `schema` with the query filter's properties added.
fn with_filter(mut schema: Value) -> Value {
    let props = schema["properties"].as_object_mut().unwrap();
    for (k, v) in filter_schema() {
        props.insert(k.into(), v);
    }
    schema
}

pub(crate) fn invalid(msg: impl Into<String>) -> CapError {
    CapError::InvalidArgs(msg.into())
}

/// `args[key]` as `N` finite numbers, `default` when absent.
pub(crate) fn floats<const N: usize>(
    args: &Value,
    key: &str,
    default: [f32; N],
) -> Result<[f32; N], CapError> {
    let Some(v) = args.get(key) else {
        return Ok(default);
    };
    let bad = || invalid(format!("`{key}` must be an array of {N} numbers"));
    let items = v.as_array().filter(|a| a.len() == N).ok_or_else(bad)?;
    let mut out = [0.0; N];
    for (o, i) in out.iter_mut().zip(items) {
        *o = i.as_f64().filter(|f| f.is_finite()).ok_or_else(bad)? as f32;
    }
    Ok(out)
}

pub(crate) fn vec3(args: &Value, key: &str) -> Result<Vec3A, CapError> {
    if args.get(key).is_none() {
        return Err(invalid(format!("`{key}` is required")));
    }
    Ok(Vec3A::from_array(floats(args, key, [0.0; 3])?))
}

pub(crate) fn number(args: &Value, key: &str, default: f32) -> Result<f32, CapError> {
    match args.get(key) {
        None => Ok(default),
        Some(v) => v
            .as_f64()
            .filter(|f| f.is_finite() && *f >= 0.0)
            .map(|f| f as f32)
            .ok_or_else(|| invalid(format!("`{key}` must be a number >= 0"))),
    }
}

pub(crate) fn integer(args: &Value, key: &str, default: u32) -> Result<u32, CapError> {
    match args.get(key) {
        None => Ok(default),
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| invalid(format!("`{key}` must be an integer >= 0"))),
    }
}

pub(crate) fn boolean(args: &Value, key: &str, default: bool) -> Result<bool, CapError> {
    match args.get(key) {
        None => Ok(default),
        Some(v) => v
            .as_bool()
            .ok_or_else(|| invalid(format!("`{key}` must be true or false"))),
    }
}

/// `args.rotation` as a normalized quaternion, identity when absent.
pub(crate) fn rotation_arg(args: &Value) -> Result<Quat, CapError> {
    let q = Quat::from_array(floats(args, "rotation", [0.0, 0.0, 0.0, 1.0])?);
    if q.length_squared() < 1.0e-12 {
        return Err(invalid(
            "`rotation` must be a nonzero quaternion [x, y, z, w]",
        ));
    }
    Ok(q.normalize())
}

pub(crate) fn entity_arg(args: &Value) -> Result<Entity, CapError> {
    args.get("entity")
        .and_then(Value::as_u64)
        .and_then(Entity::from_bits)
        .ok_or_else(|| invalid("`entity` must be an entity id (from physics.body.create)"))
}

/// `args.shape` as a shape entity id or a primitive description.
fn shape_ref_arg(world: &luna_ecs::World, args: &Value) -> Result<ShapeRef, CapError> {
    match args.get("shape").and_then(Value::as_u64) {
        Some(bits) => Entity::from_bits(bits)
            .and_then(|e| crate::shape_of(world, e))
            .ok_or_else(|| invalid("`shape` names no entity holding a valid shape")),
        None => shape_arg(args.get("shape"))?.create().map_err(invalid),
    }
}

pub(crate) fn shape_arg(v: Option<&Value>) -> Result<ShapeDesc, CapError> {
    let v = v.ok_or_else(|| invalid("`shape` is required"))?;
    let size = |key: &str| {
        v.get(key)
            .and_then(Value::as_f64)
            .map(|f| f as f32)
            .ok_or_else(|| invalid(format!("`shape.{key}` must be a number")))
    };
    let desc = match v.get("kind").and_then(Value::as_str) {
        Some("box") => ShapeDesc::Box {
            half_extents: vec3(v, "half_extents")?.to_array(),
        },
        Some("sphere") => ShapeDesc::Sphere {
            radius: size("radius")?,
        },
        Some("capsule") => ShapeDesc::Capsule {
            half_height: size("half_height")?,
            radius: size("radius")?,
        },
        Some("cylinder") => ShapeDesc::Cylinder {
            half_height: size("half_height")?,
            radius: size("radius")?,
        },
        _ => {
            return Err(invalid(
                "`shape.kind` must be box, sphere, capsule or cylinder",
            ));
        }
    };
    desc.create().map_err(invalid)?;
    Ok(desc)
}

pub(crate) fn shape_schema() -> Value {
    json!({
        "type": "object",
        "description": "box {half_extents}, sphere {radius}, capsule {half_height, radius} (half height of the cylinder part) or cylinder {half_height, radius}; meters, Y up.",
        "required": ["kind"],
        "properties": {
            "kind": {"type": "string", "enum": ["box", "sphere", "capsule", "cylinder"]},
            "half_extents": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
            "radius": {"type": "number", "exclusiveMinimum": 0},
            "half_height": {"type": "number", "exclusiveMinimum": 0},
        },
    })
}

/// A shape for a query: a primitive or a shape entity.
fn query_shape_schema() -> Value {
    json!({"anyOf": [shape_schema(), {"type": "integer", "description": "A shape entity (holding a `luna-physics-module::shape` blob)."}]})
}

pub(crate) fn vec3_schema(description: &str) -> Value {
    json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": description})
}

fn velocity_json(v: &Velocity) -> Value {
    json!({ "linear_velocity": v.linear, "angular_velocity": v.angular })
}

fn stats(app: &mut App, _: Value) -> Result<Value, CapError> {
    let p = synced(app)?;
    let s = p.stats();
    Ok(json!({
        "bodies": s.bodies,
        "active_bodies": s.active_bodies,
        "islands": s.islands,
        "contacts": s.contacts,
        "step_ms": s.step_ms,
        "steps": s.steps,
        "paused": p.paused,
    }))
}

fn create_body(app: &mut App, args: Value) -> Result<Value, CapError> {
    let shape = shape_arg(args.get("shape"))?;
    let motion = match args.get("motion_type").map(|m| m.as_str()) {
        None | Some(Some("dynamic")) => MotionType::Dynamic,
        Some(Some("kinematic")) => MotionType::Kinematic,
        Some(Some("static")) => MotionType::Static,
        _ => {
            return Err(invalid(
                "`motion_type` must be static, kinematic or dynamic",
            ));
        }
    };
    let mut body = RigidBody::new(None, motion);
    body.motion_quality = match args.get("motion_quality").map(|m| m.as_str()) {
        None | Some(Some("discrete")) => 0,
        Some(Some("linear_cast")) => 1,
        _ => return Err(invalid("`motion_quality` must be discrete or linear_cast")),
    };
    body.layer = integer(&args, "layer", body.layer)?;
    if !physics(app)?.layers().allows(body.layer, motion) {
        return Err(invalid(
            "`layer` must be an object layer that allows the motion type (by default 1, or 0 \
             for static bodies)",
        ));
    }
    body.mass = number(&args, "mass", 0.0)?;
    body.friction = number(&args, "friction", body.friction)?;
    body.restitution = number(&args, "restitution", body.restitution)?;
    body.gravity_factor = number(&args, "gravity_factor", body.gravity_factor)?;
    body.sensor = boolean(&args, "sensor", false)?;
    body.allow_sleeping = boolean(&args, "allow_sleeping", body.allow_sleeping)?;
    body.allowed_dofs = integer(&args, "allowed_dofs", body.allowed_dofs)?;
    body.group_filter = integer(&args, "group_filter", NO_GROUP_FILTER)?;
    body.group_id = integer(&args, "group_id", body.group_id)?;
    body.sub_group_id = integer(&args, "sub_group_id", body.sub_group_id)?;
    body.num_velocity_steps_override = integer(&args, "num_velocity_steps_override", 0)?;
    body.num_position_steps_override = integer(&args, "num_position_steps_override", 0)?;
    let rotation = rotation_arg(&args)?;
    let transform = Transform {
        translation: floats(&args, "position", [0.0; 3])?,
        rotation: rotation.to_array(),
        scale: [1.0; 3],
    };
    let velocity = Velocity {
        linear: floats(&args, "linear_velocity", [0.0; 3])?,
        angular: floats(&args, "angular_velocity", [0.0; 3])?,
    };
    let e = spawn_body(&mut app.world, shape, body, transform, velocity).map_err(invalid)?;
    let shape = app.world.get::<RigidBody>(e).unwrap().shape;
    Ok(json!({ "entity": e.to_bits(), "shape": shape.map(Entity::to_bits) }))
}

fn raycast(app: &mut App, args: Value) -> Result<Value, CapError> {
    let origin = vec3(&args, "origin")?;
    let direction = vec3(&args, "direction")?;
    let max = number(&args, "max_distance", 1000.0)?;
    if direction.length_squared() == 0.0 {
        return Err(invalid("`direction` must not be zero"));
    }
    let filter = filter_arg(&args)?;
    Ok(match synced(app)?.raycast(origin, direction, max, filter) {
        None => json!({ "hit": false }),
        Some(h) => json!({
            "hit": true,
            "entity": h.entity.to_bits(),
            "distance": h.distance,
            "point": h.point,
            "normal": h.normal,
        }),
    })
}

fn shape_cast(app: &mut App, args: Value) -> Result<Value, CapError> {
    let shape = shape_ref_arg(&app.world, &args)?;
    let position = Vec3A::from_array(floats(&args, "position", [0.0; 3])?);
    let rotation = rotation_arg(&args)?;
    let direction = vec3(&args, "direction")?;
    if direction.length_squared() == 0.0 {
        return Err(invalid("`direction` must not be zero"));
    }
    Ok(
        match synced(app)?.shape_cast(&shape, position, rotation, direction, filter_arg(&args)?) {
            None => json!({ "hit": false }),
            Some(h) => json!({
                "hit": true,
                "entity": h.entity.to_bits(),
                "fraction": h.fraction,
                "distance": h.distance,
                "point": h.point,
                "normal": h.normal,
                "penetration_depth": h.penetration_depth,
            }),
        },
    )
}

fn get_body(app: &mut App, args: Value) -> Result<Value, CapError> {
    let e = entity_arg(&args)?;
    synced(app)?;
    let b = body_info(&app.world, e).map_err(invalid)?;
    let motion = ["static", "kinematic", "dynamic"][b.motion_type as usize];
    let quality = ["discrete", "linear_cast"][b.motion_quality as usize];
    Ok(json!({
        "entity": e.to_bits(),
        "body": b.body,
        "shape": b.shape.map(Entity::to_bits),
        "motion_type": motion,
        "motion_quality": quality,
        "layer": b.layer,
        "active": b.active != 0,
        "sensor": b.sensor != 0,
        "position": b.position,
        "rotation": b.rotation,
        "linear_velocity": b.linear_velocity,
        "angular_velocity": b.angular_velocity,
        "mass": b.mass,
        "friction": b.friction,
        "restitution": b.restitution,
        "gravity_factor": b.gravity_factor,
        "linear_damping": b.linear_damping,
        "angular_damping": b.angular_damping,
        "allow_sleeping": b.allow_sleeping != 0,
        "allowed_dofs": b.allowed_dofs,
        "group_id": b.group_id,
        "sub_group_id": b.sub_group_id,
        "num_velocity_steps_override": b.num_velocity_steps_override,
        "num_position_steps_override": b.num_position_steps_override,
        "bounds_min": b.bounds_min,
        "bounds_max": b.bounds_max,
    }))
}

fn overlap(app: &mut App, args: Value) -> Result<Value, CapError> {
    let filter = filter_arg(&args)?;
    let entities = if args.get("point").is_some() {
        let point = vec3(&args, "point")?;
        synced(app)?.overlap_point(point, filter)
    } else {
        let shape = shape_ref_arg(&app.world, &args)
            .map_err(|e| invalid(format!("give `point` or `shape`: {e}")))?;
        let position = Vec3A::from_array(floats(&args, "position", [0.0; 3])?);
        let rotation = rotation_arg(&args)?;
        synced(app)?.overlap_shape(&shape, position, rotation, filter)
    };
    let ids: Vec<u64> = entities.iter().map(|e| e.to_bits()).collect();
    Ok(json!({ "entities": ids }))
}

fn remove(app: &mut App, args: Value) -> Result<Value, CapError> {
    let e = entity_arg(&args)?;
    synced(app)?;
    remove_body(&mut app.world, e).map_err(invalid)?;
    Ok(json!({ "removed": e.to_bits() }))
}

fn set_gravity(app: &mut App, args: Value) -> Result<Value, CapError> {
    let g = vec3(&args, "gravity")?;
    physics(app)?.world.set_gravity(g);
    Ok(json!({ "gravity": g.to_array() }))
}

fn impulse(app: &mut App, args: Value) -> Result<Value, CapError> {
    let e = entity_arg(&args)?;
    let impulse = vec3(&args, "impulse")?;
    let point = match args.get("point") {
        None => None,
        Some(_) => Some(vec3(&args, "point")?),
    };
    synced(app)?;
    crate::entity_body(&app.world, e).map_err(invalid)?;
    let push = BodyPush {
        entity: Some(e),
        vector: impulse.to_array(),
        point: point.unwrap_or_default().to_array(),
        at_point: point.is_some() as u32,
        keep_asleep: 0,
    };
    let v = query::push_body(&mut app.world, &push, Push::Impulse)
        .map_err(|_| invalid(format!("entity {} is not a dynamic body", e.to_bits())))?;
    Ok(velocity_json(&v))
}

fn set_velocity(app: &mut App, args: Value) -> Result<Value, CapError> {
    let e = entity_arg(&args)?;
    synced(app)?;
    crate::entity_body(&app.world, e).map_err(invalid)?;
    let old = *app.world.get::<Velocity>(e).unwrap();
    let new = Velocity {
        linear: floats(&args, "linear", old.linear)?,
        angular: floats(&args, "angular", old.angular)?,
    };
    *app.world.get_mut::<Velocity>(e).unwrap() = new;
    Ok(velocity_json(&new))
}

/// The settings `physics.settings.set` reads and writes, as JSON.
fn settings_json(p: &Physics, ft: &FixedTime) -> Value {
    let s = p.world.settings();
    json!({
        "fixed_dt": ft.dt,
        "collision_steps": p.collision_steps,
        "max_steps_per_frame": ft.max_steps_per_frame,
        "num_velocity_steps": s.num_velocity_steps,
        "num_position_steps": s.num_position_steps,
        "baumgarte": s.baumgarte,
        "penetration_slop": s.penetration_slop,
        "speculative_contact_distance": s.speculative_contact_distance,
        "min_velocity_for_restitution": s.min_velocity_for_restitution,
        "allow_sleeping": s.allow_sleeping,
        "time_before_sleep": s.time_before_sleep,
        "point_velocity_sleep_threshold": s.point_velocity_sleep_threshold,
        "gravity": p.world.gravity().to_array(),
    })
}

fn set_settings(app: &mut App, args: Value) -> Result<Value, CapError> {
    let core = app.world.singleton(CORE);
    let mut ft = app
        .world
        .get::<FixedTime>(core)
        .copied()
        .unwrap_or_default();
    let mut p = physics(app)?;
    let empty = Map::new();
    let args_map = args.as_object().unwrap_or(&empty);
    let known = settings_json(&p, &ft);
    if let Some(k) = args_map
        .keys()
        .find(|k| *k == "gravity" || known.get(k.as_str()).is_none())
    {
        return Err(invalid(format!(
            "unknown setting `{k}` (gravity is set with physics.gravity.set)"
        )));
    }
    let int = |key: &str, now: u32, range: std::ops::RangeInclusive<u64>| match args.get(key) {
        None => Ok(now),
        Some(v) => v
            .as_u64()
            .filter(|n| range.contains(n))
            .map(|n| n as u32)
            .ok_or_else(|| invalid(format!("`{key}` must be an integer in {range:?}"))),
    };
    let mut s = *p.world.settings();
    let fixed_dt = match args.get("fixed_dt") {
        None => ft.dt,
        Some(v) => v
            .as_f64()
            .filter(|dt| (1.0e-4..=0.25).contains(dt))
            .ok_or_else(|| invalid("`fixed_dt` must be between 0.0001 and 0.25 seconds"))?,
    };
    let collision_steps = int("collision_steps", p.collision_steps, 1..=16)?;
    let max_steps = int("max_steps_per_frame", ft.max_steps_per_frame, 1..=64)?;
    s.num_velocity_steps = int("num_velocity_steps", s.num_velocity_steps, 1..=255)?;
    s.num_position_steps = int("num_position_steps", s.num_position_steps, 0..=255)?;
    s.baumgarte = number(&args, "baumgarte", s.baumgarte)?;
    s.penetration_slop = number(&args, "penetration_slop", s.penetration_slop)?;
    s.speculative_contact_distance = number(
        &args,
        "speculative_contact_distance",
        s.speculative_contact_distance,
    )?;
    s.min_velocity_for_restitution = number(
        &args,
        "min_velocity_for_restitution",
        s.min_velocity_for_restitution,
    )?;
    s.allow_sleeping = boolean(&args, "allow_sleeping", s.allow_sleeping)?;
    s.time_before_sleep = number(&args, "time_before_sleep", s.time_before_sleep)?;
    s.point_velocity_sleep_threshold = number(
        &args,
        "point_velocity_sleep_threshold",
        s.point_velocity_sleep_threshold,
    )?;
    p.world.set_settings(s);
    p.collision_steps = collision_steps;
    (ft.dt, ft.max_steps_per_frame) = (fixed_dt, max_steps);
    let out = settings_json(&p, &ft);
    drop(p);
    app.world.insert(core, (ft,));
    Ok(out)
}

fn pause(app: &mut App, args: Value) -> Result<Value, CapError> {
    let paused = args
        .get("paused")
        .and_then(Value::as_bool)
        .ok_or_else(|| invalid("`paused` must be true or false"))?;
    physics(app)?.paused = paused;
    Ok(json!({ "paused": paused }))
}

fn step(app: &mut App, args: Value) -> Result<Value, CapError> {
    let n = match args.get("steps") {
        None => 1,
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=600).contains(n))
            .ok_or_else(|| invalid("`steps` must be an integer in 1..=600"))?,
    };
    let paused = std::mem::replace(&mut physics(app)?.paused, false);
    app.run_fixed(n);
    // Gone if a system faulted during the steps.
    if let Ok(mut p) = physics(app) {
        p.paused = paused;
    }
    let total = physics(app)?.steps();
    Ok(json!({ "steps": n, "total_steps": total }))
}

fn state_name(args: &Value) -> Result<String, CapError> {
    match args.get("name") {
        None => Ok("default".into()),
        Some(v) => v
            .as_str()
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| invalid("`name` must be a non-empty string")),
    }
}

fn save(app: &mut App, args: Value) -> Result<Value, CapError> {
    let name = state_name(&args)?;
    synced(app)?;
    let data = save_state(&app.world).map_err(CapError::Failed)?;
    let (bytes, steps) = (data.len(), physics(app)?.steps());
    let slot = state::save_slot(&mut app.world, &name, data);
    crate::hair::save_states(&mut app.world, slot);
    let names: Vec<String> = state::slots(&app.world)
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    Ok(json!({ "name": name, "bytes": bytes, "steps": steps, "saved": names }))
}

fn restore(app: &mut App, args: Value) -> Result<Value, CapError> {
    let name = state_name(&args)?;
    synced(app)?;
    let w = &app.world;
    let slot = state::slot(w, &name);
    let data = slot
        .zip(w.blob_id(STATE_BLOB))
        .and_then(|(e, b)| w.blob(e, b))
        .map(<[u8]>::to_vec)
        .ok_or_else(|| invalid(format!("no state saved as `{name}`")))?;
    restore_state(&mut app.world, &data).map_err(CapError::Failed)?;
    crate::hair::restore_states(&mut app.world, slot.unwrap());
    Ok(json!({ "name": name, "bytes": data.len() }))
}

fn desc(
    id: &str,
    effects: Effects,
    title: &str,
    summary: &str,
    description: &str,
) -> CapabilityDesc {
    CapabilityDesc {
        title: title.into(),
        summary: summary.into(),
        description: description.into(),
        keywords: vec!["physics".into(), "rigid body".into()],
        docs: vec![
            "doc:design/physics.md#implementation-notes-ecs-module-capabilities-c-api".into(),
        ],
        ..CapabilityDesc::new(id, effects)
    }
}

pub(crate) fn entity_schema() -> Value {
    json!({"type": "integer", "description": "Entity id from physics.body.create or ecs.query."})
}

pub(crate) fn register(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.capability(
        CapabilityDesc {
            idempotent: true,
            examples: vec![Example::new(json!({}), "how busy is the simulation")],
            output_schema: Some(json!({"type": "object", "properties": {
                "bodies": {"type": "integer"}, "active_bodies": {"type": "integer"},
                "islands": {"type": "integer"}, "contacts": {"type": "integer"},
                "step_ms": {"type": "number"}, "steps": {"type": "integer"}, "paused": {"type": "boolean"}}})),
            ..desc(
                "physics.stats",
                Effects::ReadOnly,
                "Physics stats",
                "Body, awake body, island and contact counts, and the last step's time.",
                "`islands` and `contacts` are those of the last fixed step (0 while every body \
                 sleeps). `step_ms` is the wall time of the last simulation step; `steps` counts \
                 simulation steps since the start (fixed steps while paused do not count).",
            )
        },
        stats,
    )?;
    ctx.capability(
        CapabilityDesc {
            keywords: vec!["physics".into(), "spawn".into(), "drop".into(), "rigid body".into(), "box".into(), "sphere".into()],
            input_schema: json!({
                "type": "object",
                "required": ["shape"],
                "properties": {
                    "shape": shape_schema(),
                    "motion_type": {"type": "string", "enum": ["static", "kinematic", "dynamic"], "default": "dynamic"},
                    "motion_quality": {"type": "string", "enum": ["discrete", "linear_cast"], "default": "discrete", "description": "linear_cast sweeps fast bodies so they do not tunnel."},
                    "position": vec3_schema("World position in meters (default origin)."),
                    "rotation": {"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4, "description": "Quaternion [x, y, z, w] (default identity)."},
                    "linear_velocity": vec3_schema("m/s"),
                    "angular_velocity": vec3_schema("rad/s"),
                    "layer": {"type": "integer", "minimum": 0, "description": format!("Object layer; by default {LAYER_NON_MOVING} non-moving (static only, default for static) and {LAYER_MOVING} moving (default otherwise).")},
                    "mass": {"type": "number", "minimum": 0, "description": "kg; 0 or absent uses density 1000 kg/m³."},
                    "friction": {"type": "number", "minimum": 0, "default": 0.2},
                    "restitution": {"type": "number", "minimum": 0, "default": 0.0},
                    "gravity_factor": {"type": "number", "minimum": 0, "default": 1.0},
                    "sensor": {"type": "boolean", "default": false, "description": "Detects contacts without colliding."},
                    "allow_sleeping": {"type": "boolean", "default": true},
                    "allowed_dofs": {"type": "integer", "minimum": 1, "maximum": 63, "default": 63, "description": "Bits 0-2 translation X, Y, Z, bits 3-5 rotation X, Y, Z; 35 keeps a body in the XY plane."},
                    "group_filter": {"type": "integer", "minimum": 0, "description": "Handle from physics.group_filter.create (or one registered in PhysicsGroupFilters); default none."},
                    "group_id": {"type": "integer", "minimum": 0, "description": "Collision group the filter is asked about."},
                    "sub_group_id": {"type": "integer", "minimum": 0},
                    "num_velocity_steps_override": {"type": "integer", "minimum": 0, "maximum": 255, "default": 0, "description": "Solver velocity iterations of an island this body touches; 0 uses the settings."},
                    "num_position_steps_override": {"type": "integer", "minimum": 0, "maximum": 255, "default": 0},
                },
            }),
            output_schema: Some(json!({"type": "object", "properties": {"entity": {"type": "integer"}, "shape": {"type": "integer"}}})),
            examples: vec![
                Example::new(json!({"shape": {"kind": "box", "half_extents": [0.5, 0.5, 0.5]}, "position": [0.0, 5.0, 0.0]}), "drop a 1 m box from 5 m"),
                Example::new(json!({"shape": {"kind": "sphere", "radius": 0.3}, "position": [0.0, 1.0, 8.0], "linear_velocity": [0.0, 2.0, -15.0], "motion_quality": "linear_cast"}), "throw a fast ball"),
                Example::new(json!({"shape": {"kind": "box", "half_extents": [10.0, 0.5, 10.0]}, "motion_type": "static", "position": [0.0, -0.5, 0.0]}), "a static floor"),
            ],
            ..desc(
                "physics.body.create",
                Effects::Mutating,
                "Create body",
                "Spawn an entity with a rigid body (box, sphere, capsule, cylinder) and return its id.",
                "The entity gets `Transform`, `RigidBody` and `Velocity`, and its shape entity as \
                 its last child; the next sync-in (the next fixed step, or any physics capability \
                 that reads the simulation) makes the body, so creating many bodies costs one \
                 batch. With the default layers moving bodies collide with everything, static \
                 bodies only with moving ones. Editing the entity's `RigidBody` later changes the \
                 body. In the demo the new entity is drawn as a box or sphere.",
            )
        }
        .replaced_by_eval("luna.world.spawn([[Transform, {}], [RigidBody, { shape, motion_type: 2 }], [Velocity, {}]]) with a shape entity from luna.api(codec).decode"),
        create_body,
    )?;
    ctx.capability(
        CapabilityDesc {
            keywords: vec!["physics".into(), "ray".into(), "pick".into(), "line of sight".into(), "hit".into()],
            input_schema: with_filter(json!({
                "type": "object",
                "required": ["origin", "direction"],
                "properties": {
                    "origin": vec3_schema("Start point."),
                    "direction": vec3_schema("Direction; its length does not matter."),
                    "max_distance": {"type": "number", "minimum": 0, "default": 1000},
                },
            })),
            output_schema: Some(json!({"type": "object", "properties": {"hit": {"type": "boolean"}, "entity": {"type": "integer"}, "distance": {"type": "number"}, "point": {"type": "array"}, "normal": {"type": "array"}}})),
            idempotent: true,
            examples: vec![Example::new(json!({"origin": [0.0, 10.0, 0.0], "direction": [0.0, -1.0, 0.0]}), "what is below this point")],
            ..desc(
                "physics.ray.cast",
                Effects::ReadOnly,
                "Ray cast",
                "First body hit by a ray: entity, distance, hit point and surface normal.",
                "Solid convex shapes: a ray starting inside one hits it at distance 0. Returns \
                 `{hit: false}` when nothing is within `max_distance`. `layers` limits the hits to \
                 bodies on those object layers; `ignore_sensors` skips sensors. Wraps \
                 `luna.physics.query.v1` `raycast`.",
            )
        }
        .replaced_by_eval("luna.api(query).raycast({ origin, direction, max_distance })"),
        raycast,
    )?;
    ctx.capability(
        CapabilityDesc {
            keywords: vec!["physics".into(), "sweep".into(), "shape cast".into(), "will it fit".into(), "move".into(), "hit".into()],
            input_schema: with_filter(json!({
                "type": "object",
                "required": ["shape", "direction"],
                "properties": {
                    "shape": query_shape_schema(),
                    "position": vec3_schema("Start position of the shape (default origin)."),
                    "rotation": {"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4, "description": "Rotation of `shape`, quaternion [x, y, z, w]."},
                    "direction": vec3_schema("Sweep, meters: its length is how far the shape moves."),
                },
            })),
            output_schema: Some(json!({"type": "object", "properties": {"hit": {"type": "boolean"}, "entity": {"type": "integer"}, "fraction": {"type": "number"}, "distance": {"type": "number"}, "point": {"type": "array"}, "normal": {"type": "array"}, "penetration_depth": {"type": "number"}}})),
            idempotent: true,
            examples: vec![Example::new(
                json!({"shape": {"kind": "sphere", "radius": 0.25}, "position": [0.0, 10.0, 0.0], "direction": [0.0, -20.0, 0.0]}),
                "sweep a ball shape down and see what it lands on",
            )],
            ..desc(
                "physics.shape.cast",
                Effects::ReadOnly,
                "Shape cast",
                "Sweep a shape along a direction and report the first body it touches.",
                "`fraction` is the part of `direction` done at the hit (the shape's position \
                 there is position + fraction * direction), `point` and `normal` are on the body \
                 that was hit. A shape that starts inside a body hits it at fraction 0 with \
                 its deepest `penetration_depth`. Returns `{hit: false}` when nothing is in the \
                 way. `shape` is a primitive or a shape entity; `layers` and `ignore_sensors` \
                 filter as in physics.ray.cast. Wraps `luna.physics.query.v1` `shape_cast`.",
            )
        }
        .replaced_by_eval("luna.api(query).shape_cast({ kind: 1, size: [0.5, 0, 0], position, direction })"),
        shape_cast,
    )?;
    ctx.capability(
        CapabilityDesc {
            keywords: vec!["physics".into(), "inspect".into(), "body".into(), "mass".into(), "velocity".into(), "state".into()],
            input_schema: json!({"type": "object", "required": ["entity"], "properties": {"entity": entity_schema()}}),
            output_schema: Some(json!({"type": "object", "properties": {
                "entity": {"type": "integer"}, "body": {"type": "integer"}, "shape": {"type": "integer"},
                "motion_type": {"type": "string"}, "motion_quality": {"type": "string"}, "layer": {"type": "integer"},
                "active": {"type": "boolean"}, "sensor": {"type": "boolean"},
                "position": {"type": "array"}, "rotation": {"type": "array"},
                "linear_velocity": {"type": "array"}, "angular_velocity": {"type": "array"},
                "mass": {"type": "number"}, "friction": {"type": "number"}, "restitution": {"type": "number"},
                "gravity_factor": {"type": "number"}, "linear_damping": {"type": "number"}, "angular_damping": {"type": "number"},
                "allow_sleeping": {"type": "boolean"}, "allowed_dofs": {"type": "integer"},
                "group_id": {"type": "integer"}, "sub_group_id": {"type": "integer"},
                "num_velocity_steps_override": {"type": "integer"}, "num_position_steps_override": {"type": "integer"},
                "bounds_min": {"type": "array"}, "bounds_max": {"type": "array"}}})),
            idempotent: true,
            examples: vec![Example::new(json!({"entity": 4294967297u64}), "inspect the body of entity 1 (generation 1)")],
            ..desc(
                "physics.body.get",
                Effects::ReadOnly,
                "Get body",
                "The live state of an entity's body: pose, velocities, mass, material, layer, sleep state.",
                "Reads the simulated body, not the components: `active` is false while it sleeps, \
                 `mass` is 0 for static and kinematic bodies. Fails when the entity has no physics \
                 body.",
            )
        }
        .replaced_by_eval("luna.api(query).get_body({ entity })"),
        get_body,
    )?;
    ctx.capability(
        CapabilityDesc {
            keywords: vec!["physics".into(), "overlap".into(), "collide".into(), "inside".into(), "area".into()],
            input_schema: with_filter(json!({
                "type": "object",
                "properties": {
                    "point": vec3_schema("Entities whose shapes contain this point."),
                    "shape": query_shape_schema(),
                    "position": vec3_schema("Where `shape` is placed (default origin)."),
                    "rotation": {"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4, "description": "Rotation of `shape`, quaternion [x, y, z, w]."},
                },
            })),
            output_schema: Some(json!({"type": "object", "properties": {"entities": {"type": "array", "items": {"type": "integer"}}}})),
            idempotent: true,
            examples: vec![
                Example::new(json!({"point": [0.0, 0.5, 0.0]}), "what is at this point"),
                Example::new(json!({"shape": {"kind": "sphere", "radius": 2.0}, "position": [0.0, 1.0, 0.0]}), "everything within 2 m"),
            ],
            ..desc(
                "physics.overlap.query",
                Effects::ReadOnly,
                "Overlap query",
                "Entities whose bodies contain a point or touch a shape placed in the world.",
                "Give `point`, or `shape` (a primitive or a shape entity) with an optional \
                 `position` and `rotation`. Entities come back in id order, each once; `layers` \
                 and `ignore_sensors` filter as in physics.ray.cast.",
            )
        }
        .replaced_by_eval("luna.api(query).overlap_shape({ kind: 0, size, position }) or overlap_point({ point })"),
        overlap,
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({"type": "object", "required": ["entity"], "properties": {"entity": entity_schema()}}),
            examples: vec![Example::new(json!({"entity": 4294967297u64}), "remove entity 1 (generation 1) and its body")],
            ..desc(
                "physics.body.remove",
                Effects::Destructive,
                "Remove body",
                "Remove an entity's rigid body and despawn the entity.",
                "Fails when the entity has no physics body.",
            )
        }
        .replaced_by_eval("luna.world.despawn(entity)"),
        remove,
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({"type": "object", "required": ["gravity"], "properties": {"gravity": vec3_schema("m/s², default [0, -9.81, 0].")}}),
            idempotent: true,
            examples: vec![
                Example::new(json!({"gravity": [0.0, -1.62, 0.0]}), "moon gravity"),
                Example::new(json!({"gravity": [0.0, 0.0, 0.0]}), "zero g"),
            ],
            ..desc(
                "physics.gravity.set",
                Effects::Mutating,
                "Set gravity",
                "Set the world's gravity vector.",
                "Sleeping bodies stay asleep until something wakes them.",
            )
        },
        set_gravity,
    )?;
    ctx.capability(
        CapabilityDesc {
            keywords: vec!["physics".into(), "tuning".into(), "solver".into(), "iterations".into(), "timestep".into(), "sleep".into()],
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "fixed_dt": {"type": "number", "minimum": 0.0001, "maximum": 0.25, "description": "Seconds per fixed step (default 1/60); the `luna-ecs::FixedTime` clock every fixed system runs on."},
                    "collision_steps": {"type": "integer", "minimum": 1, "maximum": 16, "description": "Collision sub-steps per fixed step (default 1)."},
                    "max_steps_per_frame": {"type": "integer", "minimum": 1, "maximum": 64, "description": "Fixed steps one frame may run (default 4); written to `luna-ecs::FixedTime` too."},
                    "num_velocity_steps": {"type": "integer", "minimum": 1, "maximum": 255, "description": "Solver velocity iterations (default 10)."},
                    "num_position_steps": {"type": "integer", "minimum": 0, "maximum": 255, "description": "Solver position iterations (default 2)."},
                    "baumgarte": {"type": "number", "minimum": 0, "description": "Fraction of position error corrected per iteration (default 0.2)."},
                    "penetration_slop": {"type": "number", "minimum": 0, "description": "m (default 0.02)."},
                    "speculative_contact_distance": {"type": "number", "minimum": 0, "description": "m (default 0.02)."},
                    "min_velocity_for_restitution": {"type": "number", "minimum": 0, "description": "m/s (default 1)."},
                    "allow_sleeping": {"type": "boolean"},
                    "time_before_sleep": {"type": "number", "minimum": 0, "description": "s (default 0.5)."},
                    "point_velocity_sleep_threshold": {"type": "number", "minimum": 0, "description": "m/s (default 0.03)."},
                },
            }),
            idempotent: true,
            examples: vec![
                Example::new(json!({}), "read the current settings"),
                Example::new(json!({"num_velocity_steps": 20, "collision_steps": 2}), "a stiffer, more accurate solver"),
            ],
            ..desc(
                "physics.settings.set",
                Effects::Mutating,
                "Physics settings",
                "Read or change the fixed timestep, sub-steps, solver iterations and sleep settings.",
                "Only the given fields change; the result lists every setting (and the gravity). \
                 An unknown field or an out-of-range value changes nothing.",
            )
        },
        set_settings,
    )?;
    ctx.capability(
        CapabilityDesc {
            keywords: vec!["physics".into(), "push".into(), "force".into(), "kick".into(), "impulse".into()],
            input_schema: json!({
                "type": "object",
                "required": ["entity", "impulse"],
                "properties": {
                    "entity": entity_schema(),
                    "impulse": vec3_schema("N·s; velocity change times mass."),
                    "point": vec3_schema("World point to push at (default the center of mass, which spins nothing)."),
                },
            }),
            examples: vec![Example::new(json!({"entity": 4294967297u64, "impulse": [0.0, 500.0, 0.0]}), "kick entity 1 (generation 1) up")],
            ..desc(
                "physics.impulse.apply",
                Effects::Mutating,
                "Apply impulse",
                "Push a dynamic body with an impulse, waking it; returns its new velocity.",
                "Fails for entities without a dynamic body.",
            )
        }
        .replaced_by_eval("luna.api(query).apply_impulse({ entity, vector: [0, 5, 0] })"),
        impulse,
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "required": ["entity"],
                "properties": {
                    "entity": entity_schema(),
                    "linear": vec3_schema("m/s (default unchanged)."),
                    "angular": vec3_schema("rad/s (default unchanged)."),
                },
            }),
            idempotent: true,
            examples: vec![Example::new(
                json!({"entity": 4294967297u64, "linear": [0.0, 5.0, 0.0]}),
                "launch entity 1 (generation 1) upwards",
            )],
            ..desc(
                "physics.velocity.set",
                Effects::Mutating,
                "Set velocity",
                "Set the linear and/or angular velocity of a kinematic or dynamic body.",
                "Writes the entity's `Velocity`, which the body takes over at the next sync-in. Static bodies \
                 ignore it.",
            )
        }
        .replaced_by_eval("luna.world.set(entity, Velocity, { linear: [0, 5, 0] })"),
        set_velocity,
    )?;
    ctx.capability(
        CapabilityDesc {
            keywords: vec!["physics".into(), "freeze".into(), "resume".into(), "time".into()],
            input_schema: json!({"type": "object", "required": ["paused"], "properties": {"paused": {"type": "boolean"}}}),
            idempotent: true,
            examples: vec![Example::new(json!({"paused": true}), "freeze the simulation")],
            ..desc(
                "physics.pause",
                Effects::Mutating,
                "Pause physics",
                "Pause or resume the simulation; physics.step still advances it while paused.",
                "Fixed steps go on while physics is paused: other modules' fixed systems run and \
                 edits to bodies are applied, but bodies do not move. Steps skipped while paused \
                 are not made up later.",
            )
        },
        pause,
    )?;
    ctx.capability(
        CapabilityDesc {
            keywords: vec!["physics".into(), "advance".into(), "single step".into(), "time".into()],
            input_schema: json!({"type": "object", "properties": {"steps": {"type": "integer", "minimum": 1, "maximum": 600, "default": 1}}}),
            examples: vec![Example::new(json!({"steps": 60}), "advance one second at 60 Hz")],
            ..desc(
                "physics.step",
                Effects::Mutating,
                "Step physics",
                "Run whole fixed steps now, paused or not, and write the results to the entities.",
                "Runs the `fixed` stage `steps` times, so every module's fixed systems run with \
                 physics. Each step is `fixed_dt` (see physics.settings.set). Use with \
                 physics.pause to inspect a scene step by step.",
            )
        },
        step,
    )?;
    ctx.capability(
        CapabilityDesc {
            keywords: vec!["physics".into(), "snapshot".into(), "checkpoint".into(), "rollback".into(), "save".into()],
            input_schema: json!({"type": "object", "properties": {"name": {"type": "string", "default": "default", "description": "Slot to save into; an existing slot is replaced."}}}),
            output_schema: Some(json!({"type": "object", "properties": {"name": {"type": "string"}, "bytes": {"type": "integer"}, "steps": {"type": "integer"}, "saved": {"type": "array", "items": {"type": "string"}}}})),
            examples: vec![Example::new(json!({"name": "before_throw"}), "checkpoint the simulation")],
            ..desc(
                "physics.state.save",
                Effects::Mutating,
                "Save physics state",
                "Save the simulation state under a name, for physics.state.restore.",
                "Saves every body's pose, velocity and sleep state, the contact cache (so warm \
                 starting resumes exactly), constraints, characters and the gravity, but not the \
                 set of bodies. Each slot is a child entity of the `luna.physics` singleton with \
                 `PhysicsSavedState` and the state as the blob `luna-physics-module::state`, so \
                 World snapshots keep it; `saved` lists them. Until the next step the singleton \
                 holds the state too, so a World snapshot taken now restores exactly.",
            )
        },
        save,
    )?;
    ctx.capability(
        CapabilityDesc {
            keywords: vec!["physics".into(), "snapshot".into(), "rollback".into(), "rewind".into(), "load".into()],
            input_schema: json!({"type": "object", "properties": {"name": {"type": "string", "default": "default"}}}),
            output_schema: Some(json!({"type": "object", "properties": {"name": {"type": "string"}, "bytes": {"type": "integer"}}})),
            examples: vec![Example::new(json!({"name": "before_throw"}), "roll back to the checkpoint")],
            ..desc(
                "physics.state.restore",
                Effects::Mutating,
                "Restore physics state",
                "Roll the simulation back to a state saved by physics.state.save.",
                "Bodies get their saved pose, velocity and sleep state, and the entities' \
                 `Transform` and `Velocity` follow; stepping again from there repeats the \
                 simulation bit for bit. Fails for an unknown name, or when a saved body was \
                 removed since (bodies added since keep their state).",
            )
        },
        restore,
    )
}

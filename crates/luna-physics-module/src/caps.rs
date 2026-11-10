//! The `physics.*` capabilities that act on the simulation (stats, steps, saved states), and the
//! argument helpers of the other capability files.

use luna_app::{App, CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use luna_physics::math::{Quat, Vec3A};
use serde_json::{Value, json};

use crate::{PHYSICS, Physics, PhysicsSettings, STATE_BLOB, ShapeDesc, restore_state, save_state};
use crate::{state, sync_in};

pub(crate) fn physics(app: &mut App) -> Result<luna_app::SlotMut<Physics>, CapError> {
    crate::physics_of_mut(&app.registry)
        .ok_or_else(|| CapError::Failed("luna.physics is not running".into()))
}

/// The simulation after a sync-in, so it holds every body the components describe.
pub(crate) fn synced(app: &mut App) -> Result<luna_app::SlotMut<Physics>, CapError> {
    physics(app)?;
    sync_in(&mut app.registry);
    physics(app)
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

pub(crate) fn vec3_schema(description: &str) -> Value {
    json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": description})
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

/// Sets `PhysicsSettings::paused` on the singleton and applies it.
fn set_paused(app: &mut App, paused: bool) {
    let single = app.registry.singleton(PHYSICS);
    if let Some(s) = app.registry.get_mut::<PhysicsSettings>(single) {
        s.paused = paused;
    }
    crate::settings::sync(&mut app.registry);
}

fn step(app: &mut App, args: Value) -> Result<Value, CapError> {
    let n = match args.get("steps") {
        None => 1,
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=600).contains(n))
            .ok_or_else(|| invalid("`steps` must be an integer in 1..=600"))?,
    };
    synced(app)?;
    let single = app.registry.singleton(PHYSICS);
    let paused = (app.registry.get::<PhysicsSettings>(single)).is_some_and(|s| s.paused);
    set_paused(app, false);
    app.run_fixed(n);
    // Gone if a system faulted during the steps.
    if crate::physics_of(&app.registry).is_some() {
        set_paused(app, paused);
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
    let data = save_state(&app.registry).map_err(CapError::Failed)?;
    let (bytes, steps) = (data.len(), physics(app)?.steps());
    let slot = state::save_slot(&mut app.registry, &name, data);
    crate::hair::save_states(&mut app.registry, slot);
    let names: Vec<String> = state::slots(&app.registry)
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    Ok(json!({ "name": name, "bytes": bytes, "steps": steps, "saved": names }))
}

fn restore(app: &mut App, args: Value) -> Result<Value, CapError> {
    let name = state_name(&args)?;
    synced(app)?;
    let w = &app.registry;
    let slot = state::slot(w, &name);
    let data = slot
        .zip(w.blob_id(STATE_BLOB))
        .and_then(|(e, b)| w.blob(e, b))
        .map(<[u8]>::to_vec)
        .ok_or_else(|| invalid(format!("no state saved as `{name}`")))?;
    restore_state(&mut app.registry, &data).map_err(CapError::Failed)?;
    crate::hair::restore_states(&mut app.registry, slot.unwrap());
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
            keywords: vec!["physics".into(), "advance".into(), "single step".into(), "time".into()],
            input_schema: json!({"type": "object", "properties": {"steps": {"type": "integer", "minimum": 1, "maximum": 600, "default": 1}}}),
            examples: vec![Example::new(json!({"steps": 60}), "advance one second at 60 Hz")],
            ..desc(
                "physics.step",
                Effects::Mutating,
                "Step physics",
                "Run whole fixed steps now, paused or not, and write the results to the entities.",
                "Runs the `fixed` stage `steps` times, so every module's fixed systems run with \
                 physics, then sets `PhysicsSettings.paused` back to what it was (it is false \
                 during the steps). Each step is `luna-ecs::FixedTime` `dt`. With `paused` set, \
                 a scene is inspected step by step.",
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
                 Registry snapshots keep it; `saved` lists them. Until the next step the singleton \
                 holds the state too, so a Registry snapshot taken now restores exactly.",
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

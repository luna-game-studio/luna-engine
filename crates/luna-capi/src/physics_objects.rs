//! Constraints, characters, vehicles, soft bodies, ragdolls, hair and runtime collision layers of
//! `luna.physics` and `luna.physics_hair`. Settings go in as JSON objects (for soft bodies,
//! vehicles and ragdolls the arguments of the matching `physics.*` capabilities); what a game
//! polls every frame (inputs, character and vehicle state, soft body vertices) goes through plain
//! structs and arrays.

use std::ffi::c_char;

use luna_ecs::Entity;
use luna_physics_module::character::{CharacterState, create_character, move_character};
use luna_physics_module::hair::{PHYSICS_HAIR, PhysicsHairModule, create_hair, hairs_of};
use luna_physics_module::joint::{
    create_joint, joint_info, list_joints, set_joint_enabled, set_joint_motor,
};
use luna_physics_module::layers::{add_group_filter, get_layers_json, set_layers_json};
use luna_physics_module::ragdoll::ragdoll_info;
use luna_physics_module::soft::{pin_soft_body_vertices, soft_body_info, soft_body_vertices};
use luna_physics_module::vehicle::{VehicleInput, VehicleState, drive_vehicle};
use luna_renderer::{RENDERER, RendererConfig, RendererModule, Target};
use luna_scene::{SCENE, SceneModule, Transform};
use serde_json::{Value, json};

use crate::*;

/// What `luna_physics_character_state` reports. `ground_state` is 0 on ground, 1 on a slope too
/// steep, 2 not supported (touching something but sliding off), 3 in the air.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LunaPhysicsCharacterState {
    pub ground_state: u32,
    /// The entity of the body stood on, 0 for none.
    pub ground_entity: u64,
    pub ground_normal: [f32; 3],
    pub ground_velocity: [f32; 3],
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    /// Bodies touched in the last update.
    pub contacts: u32,
}

/// What `luna_physics_vehicle_state` reports. `gear` is -1 reverse, 0 neutral, 1 and up forward;
/// `speed` is along the vehicle's forward axis (m/s).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LunaPhysicsVehicleState {
    pub engine_rpm: f32,
    pub gear: i32,
    pub speed: f32,
    pub wheels_in_contact: u32,
}

fn physics_running(app: &mut App) -> Res {
    luna_physics_module::physics_of(&app.registry).map_or_else(
        || {
            err(
                LUNA_ERR_FAILED,
                "luna.physics is not running; call luna_physics_add_module first",
            )
        },
        |_| Ok(()),
    )
}

fn live(app: &App, bits: u64) -> Res<Entity> {
    Entity::from_bits(bits)
        .filter(|&e| app.registry.contains(e))
        .map_or_else(
            || err(LUNA_ERR_NOT_FOUND, format!("entity {bits} is not live")),
            Ok,
        )
}

/// Runs the capability `id` with `args` merged over the JSON object at `json`.
fn invoke_with(
    app: &mut App,
    id: &str,
    json: *const c_char,
    len: usize,
    args: Value,
) -> Res<Value> {
    let mut all = json_arg(json, len, "settings")?;
    let Some(obj) = all.as_object_mut() else {
        return err(LUNA_ERR_INVALID, "`settings` must be a JSON object");
    };
    if let Value::Object(a) = args {
        obj.extend(a);
    }
    Ok(app.invoke(id, all)?)
}

/// Runs a create capability and writes the entity it returns.
fn create(
    app: *mut LunaApp,
    id: &str,
    json: *const c_char,
    len: usize,
    out_entity: *mut u64,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        non_null(out_entity, "out_entity")?;
        physics_running(app)?;
        let r = invoke_with(app, id, json, len, json!({}))?;
        put(out_entity, r["entity"].as_u64().unwrap_or(0), "out_entity")
    })
}

/// Writes the entity `made` returns, or fails with its message as `LUNA_ERR_INVALID`.
fn made(made: Result<Entity, String>, out_entity: *mut u64) -> Res {
    let e = made.or_else(|e| err(LUNA_ERR_INVALID, e))?;
    put(out_entity, e.to_bits(), "out_entity")
}

/// Calls `f` with the live `entity` and writes its JSON result to `out`.
fn info(
    app: *mut LunaApp,
    entity: u64,
    out: *mut LunaBuf,
    f: fn(&mut luna_ecs::Registry, Entity) -> Result<Value, String>,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        non_null(out, "out")?;
        physics_running(app)?;
        let e = live(app, entity)?;
        let r = f(&mut app.registry, e).or_else(|e| err(LUNA_ERR_INVALID, e))?;
        put_json(out, &r)
    })
}

/// Runs a capability on `entity` and writes its JSON result to `out` (when not null).
fn on_entity(
    app: *mut LunaApp,
    id: &str,
    entity: u64,
    json: *const c_char,
    len: usize,
    out: *mut LunaBuf,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        physics_running(app)?;
        let r = invoke_with(app, id, json, len, json!({"entity": entity}))?;
        if out.is_null() {
            return Ok(());
        }
        put_json(out, &r)
    })
}

/// Removes a physics object and despawns its entity: a body, constraint, character, vehicle,
/// soft body or ragdoll (its root). `LUNA_ERR_NOT_FOUND` for an entity that is not
/// live.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_remove(app: *mut LunaApp, entity: u64) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        physics_running(app)?;
        let e = live(app, entity)?;
        app.registry.despawn(e);
        luna_physics_module::sync_in(&mut app.registry);
        Ok(())
    })
}

/// Creates a constraint of `type` (`fixed`, `point`, `distance`, `hinge`, `slider`, `cone`,
/// `swing_twist`, `six_dof`, `path`, `pulley`, `gear`, `rack_and_pinion`) between `body1` (0
/// for the world) and `body2` with JSON settings (the fields of Jolt's `<Type>ConstraintSettings`
/// in snake case, `space` world or local; empty for the defaults) and writes the constraint's
/// entity: a joint entity with `PhysicsJoint` and its type's component.
///
/// # Safety
/// `app` must be a live App; `type` and `settings` point to their lengths in bytes;
/// `out_entity` valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_constraint_create(
    app: *mut LunaApp,
    r#type: *const c_char,
    type_len: usize,
    body1: u64,
    body2: u64,
    settings: *const c_char,
    settings_len: usize,
    out_entity: *mut u64,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        non_null(out_entity, "out_entity")?;
        physics_running(app)?;
        let kind = text(r#type, type_len, "type")?;
        let s = json_arg(settings, settings_len, "settings")?;
        let body1 = if body1 == 0 {
            None
        } else {
            Some(live(app, body1)?)
        };
        let body2 = live(app, body2)?;
        made(
            create_joint(&mut app.registry, kind, body1, body2, Some(&s)),
            out_entity,
        )
    })
}

/// Turns a constraint on (1) or off (0).
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_constraint_set_enabled(
    app: *mut LunaApp,
    entity: u64,
    enabled: u32,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        physics_running(app)?;
        let e = live(app, entity)?;
        set_joint_enabled(&mut app.registry, e, enabled != 0).or_else(|e| err(LUNA_ERR_INVALID, e))
    })
}

/// Sets a constraint's motor state and targets from a JSON object: `state` (`off`, `velocity`,
/// `position`, `position_and_velocity`; swing twist also `swing_state`, `twist_state`, six DOF
/// `states` by axis) and the `target_*` fields of the joint's component.
///
/// # Safety
/// `app` must be a live App; `motor` points to `motor_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_constraint_set_motor(
    app: *mut LunaApp,
    entity: u64,
    motor: *const c_char,
    motor_len: usize,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        physics_running(app)?;
        let e = live(app, entity)?;
        let args = json_arg(motor, motor_len, "motor")?;
        set_joint_motor(&mut app.registry, e, &args).or_else(|e| err(LUNA_ERR_INVALID, e))?;
        Ok(())
    })
}

/// Writes a constraint's type, bodies, enabled state, motor state and the impulses (lambdas) of
/// its last step as JSON to `out`.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_constraint_get(
    app: *mut LunaApp,
    entity: u64,
    out: *mut LunaBuf,
) -> LunaStatus {
    info(app, entity, out, joint_info)
}

/// Writes every constraint (`{constraints: [...]}`) as JSON to `out`.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_constraint_list(
    app: *mut LunaApp,
    out: *mut LunaBuf,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        non_null(out, "out")?;
        physics_running(app)?;
        let joints = list_joints(&mut app.registry).or_else(|e| err(LUNA_ERR_FAILED, e))?;
        put_json(out, &json!({ "constraints": joints }))
    })
}

/// Spawns a character from JSON settings (empty for a virtual capsule character at the origin):
/// `kind` (`virtual` or `rigid`), `shape`, `position`, `rotation`, `layer`, `max_slope_angle`,
/// `mass`, `max_strength`, `friction`, `inner_body`, `stick_to_floor`, `step_up`; writes its
/// entity.
///
/// # Safety
/// `app` must be a live App; `settings` points to `settings_len` bytes; `out_entity` valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_character_create(
    app: *mut LunaApp,
    settings: *const c_char,
    settings_len: usize,
    out_entity: *mut u64,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        non_null(out_entity, "out_entity")?;
        physics_running(app)?;
        let args = json_arg(settings, settings_len, "settings")?;
        made(create_character(&mut app.registry, &args), out_entity)
    })
}

/// Sets the character's desired horizontal `velocity` (3 floats, m/s) and a `jump` speed (m/s,
/// 0 for none, applied once when on the ground), used from the next update on.
///
/// # Safety
/// `app` must be a live App and `velocity` point to 3 floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_character_move(
    app: *mut LunaApp,
    entity: u64,
    velocity: *const f32,
    jump: f32,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        physics_running(app)?;
        let e = live(app, entity)?;
        let v = floats3(velocity, "velocity")?;
        move_character(&mut app.registry, e, v, jump).or_else(|e| err(LUNA_ERR_INVALID, e))
    })
}

/// Writes the character's ground state, position, velocity and contact count of the last update.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_character_state(
    app: *mut LunaApp,
    entity: u64,
    out: *mut LunaPhysicsCharacterState,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        non_null(out, "out")?;
        physics_running(app)?;
        let e = live(app, entity)?;
        let Some(s) = app.registry.get::<CharacterState>(e).copied() else {
            return err(
                LUNA_ERR_NOT_FOUND,
                format!("entity {entity} is not a character"),
            );
        };
        let t = app
            .registry
            .get::<Transform>(e)
            .copied()
            .unwrap_or(Transform::IDENTITY);
        let state = LunaPhysicsCharacterState {
            ground_state: s.ground_state,
            ground_entity: s.ground_entity,
            ground_normal: s.ground_normal,
            ground_velocity: s.ground_velocity,
            position: t.translation,
            velocity: s.velocity,
            contacts: s.contacts,
        };
        put(out, state, "out")
    })
}

/// Spawns a soft body with the settings of `physics.soft.create` (JSON with a `preset`: cloth,
/// rope, sphere, cube or mesh) and writes its entity.
///
/// # Safety
/// `app` must be a live App; `settings` points to `settings_len` bytes; `out_entity` valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_soft_create(
    app: *mut LunaApp,
    settings: *const c_char,
    settings_len: usize,
    out_entity: *mut u64,
) -> LunaStatus {
    create(
        app,
        "physics.soft.create",
        settings,
        settings_len,
        out_entity,
    )
}

/// Pins (`pinned` 1) or unpins (0) `count` vertices of a soft body and writes how many are pinned
/// now to `out_pinned` (may be null).
///
/// # Safety
/// `app` must be a live App; `vertices` points to `count` indices.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_soft_pin(
    app: *mut LunaApp,
    entity: u64,
    vertices: *const u32,
    count: usize,
    pinned: u32,
    out_pinned: *mut u32,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        physics_running(app)?;
        let e = live(app, entity)?;
        let raw = bytes(vertices.cast(), count * 4, "vertices")?;
        let list: Vec<u32> = raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&c| u32::from_ne_bytes(c))
            .collect();
        let n = pin_soft_body_vertices(&mut app.registry, e, &list, pinned != 0)
            .or_else(|e| err(LUNA_ERR_INVALID, e))?;
        if !out_pinned.is_null() {
            put(out_pinned, n, "out_pinned")?;
        }
        Ok(())
    })
}

/// Writes a soft body's counts, bounds, lowest point, volume and pinned vertices as JSON to `out`.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_soft_get(
    app: *mut LunaApp,
    entity: u64,
    out: *mut LunaBuf,
) -> LunaStatus {
    info(app, entity, out, |w, e| soft_body_info(w, e, false))
}

/// Copies up to `capacity` world space vertex positions (3 floats each) of a soft body into
/// `out_xyz` and writes the vertex count to `out_count`; call with `capacity` 0 to size the array.
///
/// # Safety
/// `app` must be a live App, `out_xyz` point to `3 * capacity` floats (or be null when
/// `capacity` is 0) and `out_count` be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_soft_vertices(
    app: *mut LunaApp,
    entity: u64,
    out_xyz: *mut f32,
    capacity: usize,
    out_count: *mut usize,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        non_null(out_count, "out_count")?;
        physics_running(app)?;
        let e = live(app, entity)?;
        let v = soft_body_vertices(&app.registry, e).or_else(|e| err(LUNA_ERR_NOT_FOUND, e))?;
        let n = v.len().min(capacity);
        if n > 0 {
            non_null(out_xyz, "out_xyz")?;
            // SAFETY: the caller provides room for `3 * capacity` floats.
            let out = unsafe { std::slice::from_raw_parts_mut(out_xyz, 3 * n) };
            for (o, p) in out.as_chunks_mut::<3>().0.iter_mut().zip(&v) {
                *o = *p;
            }
        }
        put(out_count, v.len(), "out_count")
    })
}

/// Spawns a vehicle with the settings of `physics.vehicle.create` (JSON with `kind`: car,
/// motorcycle or tank) and writes its (chassis) entity.
///
/// # Safety
/// `app` must be a live App; `settings` points to `settings_len` bytes; `out_entity` valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_vehicle_create(
    app: *mut LunaApp,
    settings: *const c_char,
    settings_len: usize,
    out_entity: *mut u64,
) -> LunaStatus {
    create(
        app,
        "physics.vehicle.create",
        settings,
        settings_len,
        out_entity,
    )
}

/// Sets the driver input: `forward` -1..1 (throttle, negative reverses), `right` -1..1
/// (steering; a tank turns its tracks), `brake` and `hand_brake` 0..1.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_vehicle_drive(
    app: *mut LunaApp,
    entity: u64,
    forward: f32,
    right: f32,
    brake: f32,
    hand_brake: f32,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        physics_running(app)?;
        let e = live(app, entity)?;
        let input = VehicleInput {
            forward,
            right,
            brake,
            hand_brake,
        };
        drive_vehicle(&mut app.registry, e, input).or_else(|e| err(LUNA_ERR_INVALID, e))
    })
}

/// Writes the engine rpm, gear, forward speed and wheels touching the ground.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_vehicle_state(
    app: *mut LunaApp,
    entity: u64,
    out: *mut LunaPhysicsVehicleState,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        non_null(out, "out")?;
        physics_running(app)?;
        let e = live(app, entity)?;
        let Some(s) = app.registry.get::<VehicleState>(e).copied() else {
            return err(
                LUNA_ERR_NOT_FOUND,
                format!("entity {entity} is not a vehicle"),
            );
        };
        let state = LunaPhysicsVehicleState {
            engine_rpm: s.engine_rpm,
            gear: s.gear,
            speed: s.speed,
            wheels_in_contact: s.wheels_in_contact,
        };
        put(out, state, "out")
    })
}

/// Spawns a ragdoll with the settings of `physics.ragdoll.create` (JSON, empty for Jolt's human at
/// the origin) and writes its root entity.
///
/// # Safety
/// `app` must be a live App; `settings` points to `settings_len` bytes; `out_entity` valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_ragdoll_create(
    app: *mut LunaApp,
    settings: *const c_char,
    settings_len: usize,
    out_entity: *mut u64,
) -> LunaStatus {
    create(
        app,
        "physics.ragdoll.create",
        settings,
        settings_len,
        out_entity,
    )
}

/// Poses a ragdoll or drives it to a pose: the JSON of `physics.ragdoll_pose.set` without
/// `entity` (`mode` teleport, kinematic, motors or off; `turns`).
///
/// # Safety
/// `app` must be a live App; `pose` points to `pose_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_ragdoll_set_pose(
    app: *mut LunaApp,
    entity: u64,
    pose: *const c_char,
    pose_len: usize,
) -> LunaStatus {
    on_entity(
        app,
        "physics.ragdoll_pose.set",
        entity,
        pose,
        pose_len,
        std::ptr::null_mut(),
    )
}

/// Wakes every body of a ragdoll.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_ragdoll_activate(
    app: *mut LunaApp,
    entity: u64,
) -> LunaStatus {
    on_entity(
        app,
        "physics.ragdoll.enable",
        entity,
        std::ptr::null(),
        0,
        std::ptr::null_mut(),
    )
}

/// Writes a ragdoll's root pose, bounds, drive mode and parts as JSON to `out`.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_ragdoll_get(
    app: *mut LunaApp,
    entity: u64,
    out: *mut LunaBuf,
) -> LunaStatus {
    info(app, entity, out, |w, e| ragdoll_info(w, e))
}

/// Replaces the object layers and which layer pairs collide from JSON: `layers`
/// (`[{broad_phase, static_only}]`, layer i is entry i), `collide` (every colliding
/// `[layer, layer]` pair), `enable` and `disable` (one pair each); absent fields keep their
/// value. The world is rebuilt with every body kept.
///
/// # Safety
/// `app` must be a live App; `layers` points to `layers_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_set_layers(
    app: *mut LunaApp,
    layers: *const c_char,
    layers_len: usize,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        physics_running(app)?;
        let args = json_arg(layers, layers_len, "layers")?;
        set_layers_json(&mut app.registry, &args).or_else(|e| err(LUNA_ERR_INVALID, e))?;
        Ok(())
    })
}

/// Writes the object layers and colliding layer pairs as JSON to `out`.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_get_layers(
    app: *mut LunaApp,
    out: *mut LunaBuf,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        non_null(out, "out")?;
        physics_running(app)?;
        let r = get_layers_json(&mut app.registry).or_else(|e| err(LUNA_ERR_FAILED, e))?;
        put_json(out, &r)
    })
}

/// Registers a collision group filter of `sub_groups` sub groups that all collide except the
/// `pair_count` pairs at `disabled_pairs` (2 indices each) and writes its handle; pass the handle
/// plus one as `LunaPhysicsBodyDesc::group_filter`.
///
/// # Safety
/// `app` must be a live App; `disabled_pairs` points to `2 * pair_count` indices; `out_handle`
/// valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_add_group_filter(
    app: *mut LunaApp,
    sub_groups: u32,
    disabled_pairs: *const u32,
    pair_count: usize,
    out_handle: *mut u32,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        non_null(out_handle, "out_handle")?;
        physics_running(app)?;
        let raw = bytes(disabled_pairs.cast(), pair_count * 8, "disabled_pairs")?;
        let pairs: Vec<[u32; 2]> = raw
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| {
                let w = |i: usize| u32::from_ne_bytes(c[i..i + 4].try_into().unwrap());
                [w(0), w(4)]
            })
            .collect();
        let h = add_group_filter(&mut app.registry, sub_groups, &pairs)
            .or_else(|e| err(LUNA_ERR_INVALID, e))?;
        put(out_handle, h, "out_handle")
    })
}

/// Adds and enables the `luna.physics_hair` module (GPU hair on the renderer's device); needs
/// `luna.physics`. Without `luna.renderer` it first adds one that renders offscreen (1 x 1) on
/// the first GPU found (and `luna.scene`, which the renderer needs), so the hair has a device;
/// without a GPU hair is not simulated.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_hair_add_module(app: *mut LunaApp) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        if app.module(PHYSICS_HAIR).is_some() {
            return Ok(app.enable_module(PHYSICS_HAIR)?);
        }
        if app.module(SCENE).is_none() {
            app.add_module(SceneModule)?;
        }
        if app.module(RENDERER).is_none() {
            let config = RendererConfig {
                target: Target::Offscreen {
                    width: 1,
                    height: 1,
                },
                ..RendererConfig::default()
            };
            app.add_module(RendererModule::new(config))?;
        }
        Ok(app.add_module(PhysicsHairModule::default())?)
    })
}

/// Grows hair from JSON settings (`entity` to grow on, or `position` of a new head; `strands`,
/// `segments`, `length`, `radius`) and writes the entity, which holds `PhysicsHair`.
///
/// # Safety
/// `app` must be a live App; `settings` points to `settings_len` bytes; `out_entity` valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_hair_create(
    app: *mut LunaApp,
    settings: *const c_char,
    settings_len: usize,
    out_entity: *mut u64,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        non_null(out_entity, "out_entity")?;
        if hairs_of(&app.registry).is_none() {
            return err(
                LUNA_ERR_FAILED,
                "luna.physics_hair is not running; call luna_physics_hair_add_module first",
            );
        }
        let args = json_arg(settings, settings_len, "settings")?;
        made(create_hair(&mut app.registry, &args), out_entity)
    })
}

/// Writes a groom's counts, whether it is simulated (and why not), frames, bounds and lowest tip
/// as JSON to `out`.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_hair_get(
    app: *mut LunaApp,
    entity: u64,
    out: *mut LunaBuf,
) -> LunaStatus {
    if out.is_null() {
        return guard(|| err(LUNA_ERR_INVALID, "`out` is null"));
    }
    on_entity(app, "physics_hair.get", entity, std::ptr::null(), 0, out)
}

fn floats3(p: *const f32, what: &str) -> Res<[f32; 3]> {
    let s = bytes(p.cast(), 12, what)?;
    // SAFETY: `bytes` checked the pointer; 12 readable bytes are 3 floats (unaligned read).
    Ok(unsafe { (s.as_ptr() as *const [f32; 3]).read_unaligned() })
}

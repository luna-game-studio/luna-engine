//! Rigid body physics (`luna.physics`): bodies, ray and shape casts, gravity, impulses and stats.

use std::ffi::c_char;

use luna_app::{Api, App};
use luna_ecs::{Entity, Registry};
use luna_physics_module::hair::{restore_hair_bytes, save_hair_bytes};
use luna_physics_module::luna_physics::math::Quat;
use luna_physics_module::query::{BodyPush, BodyRef, QUERY, RayQuery, ShapeQuery, query_api};
use luna_physics_module::{
    MotionType, PHYSICS, Physics, PhysicsDebugSettings, PhysicsModule, PhysicsSettings, RigidBody,
    ShapeDesc, Velocity, remove_body, restore_state, save_state, spawn_body, sync_in,
};
use luna_scene::Transform;

use crate::*;

pub const LUNA_SHAPE_BOX: u32 = 0;
pub const LUNA_SHAPE_SPHERE: u32 = 1;
pub const LUNA_SHAPE_CAPSULE: u32 = 2;
pub const LUNA_SHAPE_CYLINDER: u32 = 3;

pub const LUNA_MOTION_STATIC: u32 = 0;
pub const LUNA_MOTION_KINEMATIC: u32 = 1;
pub const LUNA_MOTION_DYNAMIC: u32 = 2;

/// A body for `luna_physics_create_body`. `size` is the box's half extents, the sphere's radius
/// in `size[0]`, or the capsule's / cylinder's half height and radius in `size[0]` and `size[1]`
/// (meters, Y up). `rotation` is a quaternion x, y, z, w; all zeros means no rotation. Zero
/// fields after `angular_velocity` keep the defaults.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LunaPhysicsBodyDesc {
    /// `LUNA_SHAPE_*`
    pub shape: u32,
    pub size: [f32; 3],
    /// `LUNA_MOTION_*`
    pub motion_type: u32,
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub linear_velocity: [f32; 3],
    pub angular_velocity: [f32; 3],
    /// Object layer plus one; 0 is the default layer of the motion type (non-moving for static
    /// bodies, moving otherwise).
    pub layer: u32,
    /// Degrees of freedom: bits 0-2 translation X, Y, Z, bits 3-5 rotation X, Y, Z; 0 is all.
    pub allowed_dofs: u32,
    /// Handle from `luna_physics_add_group_filter` plus one; 0 is no collision group filter.
    pub group_filter: u32,
    pub group_id: u32,
    pub sub_group_id: u32,
    /// Solver iterations of the body's island (0 uses the world settings).
    pub num_velocity_steps_override: u32,
    pub num_position_steps_override: u32,
}

/// The first hit of `luna_physics_raycast`; `hit` is 0 when nothing was hit.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LunaPhysicsRayHit {
    pub hit: u32,
    pub entity: u64,
    pub distance: f32,
    pub point: [f32; 3],
    pub normal: [f32; 3],
}

/// A shape swept by `luna_physics_shape_cast`: `shape` and `size` as in
/// [`LunaPhysicsBodyDesc`], starting at `position` with `rotation` (x, y, z, w; all zeros means
/// no rotation) and moving by `direction` (meters).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LunaPhysicsShapeCast {
    /// `LUNA_SHAPE_*`
    pub shape: u32,
    pub size: [f32; 3],
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub direction: [f32; 3],
}

/// The first hit of `luna_physics_shape_cast`; `hit` is 0 when nothing was hit. `fraction` is the
/// part of the sweep done at the hit; `point` and `normal` are on the body that was hit;
/// `penetration_depth` is how deep a shape starting inside the body is (fraction 0).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LunaPhysicsShapeCastHit {
    pub hit: u32,
    pub entity: u64,
    pub fraction: f32,
    pub distance: f32,
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub penetration_depth: f32,
}

/// The live state of a body, as `luna.physics.query.v1` `get_body` reports it. Flags are 0 or 1;
/// `mass` is 0 for static and kinematic bodies.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LunaPhysicsBodyInfo {
    /// `LUNA_MOTION_*`
    pub motion_type: u32,
    /// 0 discrete, 1 linear cast.
    pub motion_quality: u32,
    pub layer: u32,
    pub active: u32,
    pub sensor: u32,
    pub allow_sleeping: u32,
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub linear_velocity: [f32; 3],
    pub angular_velocity: [f32; 3],
    pub mass: f32,
    pub friction: f32,
    pub restitution: f32,
    pub gravity_factor: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    /// Bits 0-2 translation X, Y, Z, bits 3-5 rotation X, Y, Z.
    pub allowed_dofs: u32,
    pub group_id: u32,
    pub sub_group_id: u32,
    pub num_velocity_steps_override: u32,
    pub num_position_steps_override: u32,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
}

/// Counts of the simulation, as the `physics.stats` capability reports them.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LunaPhysicsStats {
    pub bodies: u32,
    pub active_bodies: u32,
    pub islands: u32,
    pub contacts: u32,
    pub step_ms: f32,
    pub steps: u64,
}

fn physics(registry: &mut Registry) -> Res<luna_app::SlotMut<Physics>> {
    luna_physics_module::physics_of_mut(registry).map_or_else(
        || {
            err(
                LUNA_ERR_FAILED,
                "luna.physics is not running; call luna_physics_add_module first",
            )
        },
        Ok,
    )
}

/// The query table, after a sync-in so the simulation holds every body the components
/// describe.
fn query(app: &mut App) -> Res<Api> {
    physics(&mut app.registry)?;
    sync_in(&mut app.registry);
    app.api(QUERY)
        .map_or_else(|| err(LUNA_ERR_FAILED, "luna.physics is not running"), Ok)
}

/// `r` with a failed query's status and `what` as the message.
fn queried<T>(r: Result<T, i32>, what: &str) -> Res<T> {
    r.or_else(|s| err(s, what))
}

fn entity(bits: u64) -> Res<Entity> {
    Entity::from_bits(bits).map_or_else(|| err(LUNA_ERR_NOT_FOUND, "entity 0 is never live"), Ok)
}

/// The shape `kind` (`LUNA_SHAPE_*`) of `size`.
fn shape_desc(kind: u32, size: [f32; 3]) -> Res<ShapeDesc> {
    let [a, b, _] = size;
    Ok(match kind {
        LUNA_SHAPE_BOX => ShapeDesc::Box { half_extents: size },
        LUNA_SHAPE_SPHERE => ShapeDesc::Sphere { radius: a },
        LUNA_SHAPE_CAPSULE => ShapeDesc::Capsule {
            half_height: a,
            radius: b,
        },
        LUNA_SHAPE_CYLINDER => ShapeDesc::Cylinder {
            half_height: a,
            radius: b,
        },
        s => return err(LUNA_ERR_INVALID, format!("unknown shape {s}")),
    })
}

/// `q` normalized; all zeros means no rotation.
fn rotation(q: [f32; 4]) -> Quat {
    let q = Quat::from_array(q);
    if q.length_squared() > 1.0e-12 {
        q.normalize()
    } else {
        Quat::IDENTITY
    }
}

fn vec3(p: *const f32, what: &str) -> Res<[f32; 3]> {
    let s = bytes(p.cast(), 12, what)?;
    // SAFETY: `bytes` checked the pointer; 12 readable bytes are 3 floats (unaligned read).
    Ok(unsafe { (s.as_ptr() as *const [f32; 3]).read_unaligned() })
}

/// Adds and enables the `luna.physics` module (and `luna.scene`, which it uses, when the App
/// lacks it); enables it again if it was disabled.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_add_module(app: *mut LunaApp) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        if app.module(luna_physics_module::PHYSICS).is_some() {
            return Ok(app.enable_module(luna_physics_module::PHYSICS)?);
        }
        if app.module(luna_scene::SCENE).is_none() {
            app.add_module(luna_scene::SceneModule)?;
        }
        Ok(app.add_module(PhysicsModule::default())?)
    })
}

/// Spawns an entity with a rigid body and writes its id to `out_entity`. The next sync-in (the
/// next fixed step, or a `luna_physics_*` call that reads the simulation) makes the body, so
/// creating many bodies one call at a time costs one batch.
///
/// # Safety
/// `app` must be a live App, `desc` and `out_entity` valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_create_body(
    app: *mut LunaApp,
    desc: *const LunaPhysicsBodyDesc,
    out_entity: *mut u64,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let d = *non_null(desc as *mut LunaPhysicsBodyDesc, "desc")?;
        non_null(out_entity, "out_entity")?;
        physics(&mut app.registry)?;
        let shape = shape_desc(d.shape, d.size)?;
        let motion = match d.motion_type {
            LUNA_MOTION_STATIC => MotionType::Static,
            LUNA_MOTION_KINEMATIC => MotionType::Kinematic,
            LUNA_MOTION_DYNAMIC => MotionType::Dynamic,
            m => return err(LUNA_ERR_INVALID, format!("unknown motion type {m}")),
        };
        let transform = Transform {
            translation: d.position,
            rotation: rotation(d.rotation).to_array(),
            scale: [1.0; 3],
        };
        let velocity = Velocity {
            linear: d.linear_velocity,
            angular: d.angular_velocity,
        };
        let mut body = RigidBody::new(None, motion);
        if d.layer != 0 {
            body.layer = d.layer - 1;
        }
        if d.allowed_dofs != 0 {
            body.allowed_dofs = d.allowed_dofs;
        }
        if d.group_filter != 0 {
            body.group_filter = d.group_filter - 1;
            body.group_id = d.group_id;
            body.sub_group_id = d.sub_group_id;
        }
        body.num_velocity_steps_override = d.num_velocity_steps_override;
        body.num_position_steps_override = d.num_position_steps_override;
        let e = spawn_body(&mut app.registry, shape, body, transform, velocity)
            .or_else(|e| err(LUNA_ERR_INVALID, e))?;
        put(out_entity, e.to_bits(), "out_entity")
    })
}

/// Removes the entity's body and despawns the entity. `LUNA_ERR_NOT_FOUND` when it has no body.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_remove_body(app: *mut LunaApp, entity: u64) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        query(app)?;
        remove_body(&mut app.registry, self::entity(entity)?).or_else(|e| err(LUNA_ERR_NOT_FOUND, e))
    })
}

/// Casts a ray from `origin` along `direction` (3 floats each; the length of `direction` does
/// not matter) up to `max_distance` and writes the first hit to `out`.
///
/// # Safety
/// `app` must be a live App, `origin` and `direction` point to 3 floats, `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_raycast(
    app: *mut LunaApp,
    origin: *const f32,
    direction: *const f32,
    max_distance: f32,
    out: *mut LunaPhysicsRayHit,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let (origin, direction) = (vec3(origin, "origin")?, vec3(direction, "direction")?);
        non_null(out, "out")?;
        let ray = RayQuery {
            origin,
            direction,
            max_distance,
            ..Default::default()
        };
        let api = query(app)?;
        let h = queried(
            query_api::raycast(&api, &app.registry, &ray),
            "need a nonzero direction and max_distance >= 0",
        )?;
        let hit = h
            .entity
            .map_or_else(LunaPhysicsRayHit::default, |e| LunaPhysicsRayHit {
                hit: 1,
                entity: e.to_bits(),
                distance: h.distance,
                point: h.point,
                normal: h.normal,
            });
        put(out, hit, "out")
    })
}

/// Sweeps the shape of `cast` along its direction and writes the first body it touches to `out`.
/// `LUNA_ERR_INVALID` for a bad shape or a zero or non-finite sweep.
///
/// # Safety
/// `app` must be a live App, `cast` and `out` valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_shape_cast(
    app: *mut LunaApp,
    cast: *const LunaPhysicsShapeCast,
    out: *mut LunaPhysicsShapeCastHit,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let c = *non_null(cast as *mut LunaPhysicsShapeCast, "cast")?;
        non_null(out, "out")?;
        let q = ShapeQuery {
            kind: c.shape,
            size: c.size,
            position: c.position,
            rotation: c.rotation,
            direction: c.direction,
            ..Default::default()
        };
        let api = query(app)?;
        let h = queried(
            query_api::shape_cast(&api, &app.registry, &q),
            "need a valid shape, a finite position and a nonzero direction",
        )?;
        let hit = h.entity.map_or_else(LunaPhysicsShapeCastHit::default, |e| {
            LunaPhysicsShapeCastHit {
                hit: 1,
                entity: e.to_bits(),
                fraction: h.fraction,
                distance: h.distance,
                point: h.point,
                normal: h.normal,
                penetration_depth: h.penetration_depth,
            }
        });
        put(out, hit, "out")
    })
}

/// Writes the live state of the entity's body to `out`. `LUNA_ERR_NOT_FOUND` when it has no body.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_get_body(
    app: *mut LunaApp,
    entity: u64,
    out: *mut LunaPhysicsBodyInfo,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        non_null(out, "out")?;
        let api = query(app)?;
        let e = BodyRef {
            entity: Some(self::entity(entity)?),
        };
        let b = queried(
            query_api::get_body(&api, &app.registry, &e),
            "the entity has no physics body",
        )?;
        let info = LunaPhysicsBodyInfo {
            motion_type: b.motion_type,
            motion_quality: b.motion_quality,
            layer: b.layer,
            active: b.active,
            sensor: b.sensor,
            allow_sleeping: b.allow_sleeping,
            position: b.position,
            rotation: b.rotation,
            linear_velocity: b.linear_velocity,
            angular_velocity: b.angular_velocity,
            mass: b.mass,
            friction: b.friction,
            restitution: b.restitution,
            gravity_factor: b.gravity_factor,
            linear_damping: b.linear_damping,
            angular_damping: b.angular_damping,
            allowed_dofs: b.allowed_dofs,
            group_id: b.group_id,
            sub_group_id: b.sub_group_id,
            num_velocity_steps_override: b.num_velocity_steps_override,
            num_position_steps_override: b.num_position_steps_override,
            bounds_min: b.bounds_min,
            bounds_max: b.bounds_max,
        };
        put(out, info, "out")
    })
}

/// Sets the world's gravity (m/s²; the default is 0, -9.81, 0): `gravity` of the
/// `luna-physics-module::PhysicsSettings` component on the `luna.physics` singleton.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_set_gravity(
    app: *mut LunaApp,
    x: f32,
    y: f32,
    z: f32,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        physics(&mut app.registry)?;
        let single = app.registry.singleton(PHYSICS);
        let mut s = app.registry.get::<PhysicsSettings>(single).copied();
        let s = s.get_or_insert_with(PhysicsSettings::default);
        s.gravity = [x, y, z];
        app.registry.insert(single, (*s,));
        Ok(())
    })
}

/// Changes what physics debug drawing shows from a JSON object of the fields of the
/// `luna-physics-module::PhysicsDebugSettings` component on the `luna.physics` singleton
/// (`{"enabled": true, "contacts": true}`; flags as booleans, `shape_color` and
/// `soft_body_constraint_color` by name; fields left out keep their value). It draws into the
/// renderer's debug overlay. `LUNA_ERR_INVALID` for unknown fields or wrong values, which change
/// nothing.
///
/// # Safety
/// `app` must be a live App; `json` must point to `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_set_debug_draw(
    app: *mut LunaApp,
    json: *const c_char,
    len: usize,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let args = json_arg(json, len, "json")?;
        physics(&mut app.registry)?;
        let single = app.registry.singleton(PHYSICS);
        let now = app.registry.get::<PhysicsDebugSettings>(single).copied();
        let new =
            (now.unwrap_or_default().with_json(&args)).or_else(|e| err(LUNA_ERR_INVALID, e))?;
        app.registry.insert(single, (new,));
        Ok(())
    })
}

/// Applies an impulse (N·s) at the center of mass of a dynamic body and wakes it.
/// `LUNA_ERR_INVALID` for entities without a dynamic body.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_apply_impulse(
    app: *mut LunaApp,
    entity: u64,
    x: f32,
    y: f32,
    z: f32,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let push = BodyPush {
            entity: Some(self::entity(entity)?),
            vector: [x, y, z],
            ..Default::default()
        };
        let api = query(app)?;
        queried(
            query_api::apply_impulse(&api, &mut app.registry, &push),
            "the entity has no dynamic body",
        )?;
        Ok(())
    })
}

/// Writes body, awake body, island and contact counts and the last step time to `out`.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_stats(
    app: *mut LunaApp,
    out: *mut LunaPhysicsStats,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        query(app)?;
        let s = physics(&mut app.registry)?.stats();
        let stats = LunaPhysicsStats {
            bodies: s.bodies,
            active_bodies: s.active_bodies,
            islands: s.islands,
            contacts: s.contacts,
            step_ms: s.step_ms,
            steps: s.steps,
        };
        put(out, stats, "out")
    })
}

/// Saves the simulation state (every body's pose, velocity and sleep state, the contact cache,
/// the gravity and the running state of every hair, read back from the GPU and waited for) into
/// `out`; free it with `luna_buf_free`.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_save_state(
    app: *mut LunaApp,
    out: *mut LunaBuf,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        non_null(out, "out")?;
        query(app)?;
        let registry = save_state(&app.registry).or_else(|e| err(LUNA_ERR_FAILED, e))?;
        let hair = save_hair_bytes(&mut app.registry).or_else(|e| err(LUNA_ERR_FAILED, e))?;
        let mut data = (registry.len() as u64).to_le_bytes().to_vec();
        data.extend(registry);
        data.extend(hair);
        put_buf(out, data)
    })
}

/// Rolls the simulation back to a state from `luna_physics_save_state` and moves the entities
/// with it; each saved hair continues from its state (hair saved for an entity that has no such
/// hair now does once it has again; other hair keeps running). `LUNA_ERR_INVALID` when the data
/// is cut off or a saved body was removed since.
///
/// # Safety
/// `app` must be a live App and `data` point to `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_physics_restore_state(
    app: *mut LunaApp,
    data: *const u8,
    len: usize,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let data = bytes(data, len, "data")?;
        physics(&mut app.registry)?;
        let cut = || Error(LUNA_ERR_INVALID, "the state is cut off".into());
        let (len, rest) = data.split_first_chunk::<8>().ok_or_else(cut)?;
        let len = usize::try_from(u64::from_le_bytes(*len)).map_err(|_| cut())?;
        let (registry, hair) = rest.split_at_checked(len).ok_or_else(cut)?;
        restore_state(&mut app.registry, registry).or_else(|e| err(LUNA_ERR_INVALID, e))?;
        restore_hair_bytes(&mut app.registry, hair).or_else(|e| err(LUNA_ERR_INVALID, e))
    })
}

//! Rigid body physics (`luna.physics`): bodies, ray casts, gravity, impulses and stats.

use luna_ecs::{Entity, World};
use luna_physics_module::luna_physics::math::{Quat, Vec3A};
use luna_physics_module::{
    MotionType, Physics, PhysicsModule, RigidBody, ShapeDesc, Velocity, apply_impulse, remove_body,
    restore_state, save_state, spawn_body,
};
use luna_renderer::Transform;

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
/// (meters, Y up). `rotation` is a quaternion x, y, z, w; all zeros means no rotation.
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

fn physics(world: &mut World) -> Res<&mut Physics> {
    world.resource_mut::<Physics>().map_or_else(
        || {
            err(
                LUNA_ERR_FAILED,
                "luna.physics is not running; call luna_physics_add_module first",
            )
        },
        Ok,
    )
}

fn entity(bits: u64) -> Res<Entity> {
    Entity::from_bits(bits).map_or_else(|| err(LUNA_ERR_NOT_FOUND, "entity 0 is never live"), Ok)
}

fn vec3(p: *const f32, what: &str) -> Res<Vec3A> {
    let s = bytes(p.cast(), 12, what)?;
    // SAFETY: `bytes` checked the pointer; 12 readable bytes are 3 floats (unaligned read).
    Ok(Vec3A::from_array(unsafe {
        (s.as_ptr() as *const [f32; 3]).read_unaligned()
    }))
}

/// Adds and enables the `luna.physics` module; enables it again if it was disabled.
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
        Ok(app.add_module(PhysicsModule)?)
    })
}

/// Spawns an entity with a rigid body and writes its id to `out_entity`. The body exists when
/// the call returns.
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
        physics(&mut app.world)?;
        let [a, b, _] = d.size;
        let shape = match d.shape {
            LUNA_SHAPE_BOX => ShapeDesc::Box {
                half_extents: d.size,
            },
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
        };
        let motion = match d.motion_type {
            LUNA_MOTION_STATIC => MotionType::Static,
            LUNA_MOTION_KINEMATIC => MotionType::Kinematic,
            LUNA_MOTION_DYNAMIC => MotionType::Dynamic,
            m => return err(LUNA_ERR_INVALID, format!("unknown motion type {m}")),
        };
        let q = Quat::from_array(d.rotation);
        let rotation = if q.length_squared() > 1.0e-12 {
            q.normalize()
        } else {
            Quat::IDENTITY
        };
        let transform = Transform {
            translation: d.position,
            rotation: rotation.to_array(),
            scale: [1.0; 3],
        };
        let velocity = Velocity {
            linear: d.linear_velocity,
            angular: d.angular_velocity,
        };
        let body = RigidBody::new(0, motion);
        let e = spawn_body(&mut app.world, shape, body, transform, velocity)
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
        physics(&mut app.world)?;
        remove_body(&mut app.world, self::entity(entity)?).or_else(|e| err(LUNA_ERR_NOT_FOUND, e))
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
        let finite = origin.is_finite() && direction.is_finite();
        if max_distance.is_nan()
            || max_distance < 0.0
            || !finite
            || direction.length_squared() == 0.0
        {
            return err(
                LUNA_ERR_INVALID,
                "need a nonzero direction and max_distance >= 0",
            );
        }
        let hit = physics(&mut app.world)?.raycast(origin, direction, max_distance);
        let hit = hit.map_or_else(LunaPhysicsRayHit::default, |h| LunaPhysicsRayHit {
            hit: 1,
            entity: h.entity.to_bits(),
            distance: h.distance,
            point: h.point,
            normal: h.normal,
        });
        put(out, hit, "out")
    })
}

/// Sets the world's gravity (m/s²; the default is 0, -9.81, 0).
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
        physics(&mut app.world)?
            .world
            .set_gravity(Vec3A::new(x, y, z));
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
        physics(&mut app.world)?;
        let e = self::entity(entity)?;
        apply_impulse(&mut app.world, e, Vec3A::new(x, y, z), None)
            .or_else(|e| err(LUNA_ERR_INVALID, e))?;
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
        let s = physics(&mut app.world)?.stats();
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

/// Saves the simulation state (every body's pose, velocity and sleep state, the contact cache and
/// the gravity) into `out`; free it with `luna_buf_free`.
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
        physics(&mut app.world)?;
        non_null(out, "out")?;
        luna_physics_module::sync_in(&mut app.world);
        let data = save_state(&app.world).or_else(|e| err(LUNA_ERR_FAILED, e))?;
        put_buf(out, data)
    })
}

/// Rolls the simulation back to a state from `luna_physics_save_state` and moves the entities
/// with it. `LUNA_ERR_INVALID` when the data is cut off or a saved body was removed since.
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
        physics(&mut app.world)?;
        restore_state(&mut app.world, data).or_else(|e| err(LUNA_ERR_INVALID, e))
    })
}

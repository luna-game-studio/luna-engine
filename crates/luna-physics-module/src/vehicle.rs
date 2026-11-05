//! Vehicles as entities: a wheeled car, a motorcycle or a tank (Jolt's samples) on a chassis
//! `RigidBody` entity, driven through a `VehicleInput` component and reporting a `VehicleState`.

use std::sync::Arc;

use luna_ecs::{Entity, World, component};
use luna_physics::body::BodyId;
use luna_physics::constraints::ConstraintId;
use luna_physics::math::{Quat, Vec3A, to_vec3a};
use luna_physics::shape::{BoxShape, OffsetCenterOfMassShape, ShapeRef};
use luna_physics::step::PhysicsStepListener;
use luna_physics::vehicle::{
    MotorcycleController, MotorcycleControllerSettings, TrackedVehicleController,
    TrackedVehicleControllerSettings, TransmissionMode, VehicleAntiRollBar, VehicleCollisionTester,
    VehicleCollisionTesterCastCylinder, VehicleCollisionTesterCastSphere,
    VehicleCollisionTesterRay, VehicleConstraint, VehicleConstraintSettings,
    VehicleDifferentialSettings, VehicleEngineSettings, VehicleStepListener,
    VehicleTransmissionSettings, WheelSettingsTv, WheelSettingsWv, WheeledVehicleController,
    WheeledVehicleControllerSettings,
};
use luna_renderer::Transform;
use serde_json::{Value, json};

use crate::args::Fields;
use crate::{LAYER_MOVING, MotionType, Physics, PhysicsShapes, RigidBody, Velocity, entity_body};

/// The vehicle kinds, in the order of `Vehicle::kind`.
pub const VEHICLE_KINDS: [&str; 3] = ["car", "motorcycle", "tank"];

component! {
    /// A vehicle of `luna.physics` on this entity's `RigidBody` (its chassis); `kind` indexes
    /// [`VEHICLE_KINDS`]. Despawning the entity removes the vehicle with its body.
    pub struct Vehicle {
        pub kind: u32,
        pub wheels: u32,
    }
}

component! {
    /// The driver: `forward` -1..1 (negative reverses), `right` -1..1 steering, `brake` and
    /// `hand_brake` 0..1. A tank turns on the spot with `right` alone.
    pub struct VehicleInput {
        pub forward: f32,
        pub right: f32,
        pub brake: f32,
        pub hand_brake: f32,
    }
}

impl Default for VehicleInput {
    fn default() -> Self {
        VehicleInput {
            forward: 0.0,
            right: 0.0,
            brake: 0.0,
            hand_brake: 0.0,
        }
    }
}

component! {
    /// The vehicle after the last frame: engine RPM, gear (negative reverse, 0 neutral), speed
    /// along its forward axis (m/s) and how many wheels touch the ground.
    pub struct VehicleState {
        pub engine_rpm: f32,
        pub gear: i32,
        pub speed: f32,
        pub wheels_in_contact: u32,
    }
}

pub(crate) struct VehicleObject {
    pub id: ConstraintId,
    listener: Arc<dyn PhysicsStepListener>,
    /// Creation order, which is the order of the step listeners.
    seq: u64,
    input: VehicleInput,
}

/// A chassis box of half extents `h` with its center of mass lowered to its bottom.
fn chassis(h: Vec3A) -> ShapeRef {
    Arc::new(OffsetCenterOfMassShape::new(
        Arc::new(BoxShape::new(h, 0.05)),
        Vec3A::new(0.0, -h.y, 0.0),
    ))
}

fn engine(f: &Fields, mut e: VehicleEngineSettings) -> Result<VehicleEngineSettings, String> {
    e.max_torque = f.f32_in("max_torque", e.max_torque, 0.0, 1.0e6)?;
    e.min_rpm = f.f32_in("min_rpm", e.min_rpm, 0.0, 1.0e5)?;
    e.max_rpm = f.f32_in("max_rpm", e.max_rpm, e.min_rpm, 1.0e5)?;
    Ok(e)
}

fn transmission(
    f: &Fields,
    mut t: VehicleTransmissionSettings,
) -> Result<VehicleTransmissionSettings, String> {
    t.mode = f.choice(
        "transmission",
        t.mode,
        &[
            ("auto", TransmissionMode::Auto),
            ("manual", TransmissionMode::Manual),
        ],
    )?;
    if let Some(g) = f.get("gear_ratios") {
        t.gear_ratios = g
            .as_array()
            .and_then(|a| a.iter().map(crate::args::num).collect::<Option<Vec<_>>>())
            .filter(|g| !g.is_empty())
            .ok_or("`settings.gear_ratios` must be a list of numbers")?;
    }
    t.shift_up_rpm = f.f32_in("shift_up_rpm", t.shift_up_rpm, 0.0, 1.0e5)?;
    t.shift_down_rpm = f.f32_in("shift_down_rpm", t.shift_down_rpm, 0.0, 1.0e5)?;
    t.clutch_strength = f.f32_in("clutch_strength", t.clutch_strength, 0.0, 1.0e6)?;
    Ok(t)
}

/// What a vehicle is made of before it exists.
struct Recipe {
    shape: ShapeRef,
    mass: f32,
    settings: VehicleConstraintSettings,
    tester: Arc<dyn VehicleCollisionTester>,
}

/// Jolt's sample car: 4 wheels, front steering, back hand brake, anti-roll bars.
fn car(f: &Fields) -> Result<Recipe, String> {
    let half = f.vec3("half_extents", Vec3A::new(0.9, 0.2, 2.0))?;
    let radius = f.f32_in("wheel_radius", 0.3, 0.01, 10.0)?;
    let width = f.f32_in("wheel_width", 0.1, 0.01, 10.0)?;
    let min_len = f.f32_in("suspension_min_length", 0.3, 0.0, 10.0)?;
    let max_len = f.f32_in("suspension_max_length", 0.5, min_len, 10.0)?;
    let steer = f.f32_in("max_steering_angle", 30f32.to_radians(), 0.0, 1.5)?;
    let four_wheel_drive = f.bool("four_wheel_drive", false)?;
    let anti_roll = f.bool("anti_roll_bars", true)?;
    let (x, z, y) = (half.x, half.z - 0.6, -0.18 * half.y / 0.2);
    let wheel = |x: f32, z: f32, steer: f32, hand_brake: f32| {
        let mut w = WheelSettingsWv {
            max_steer_angle: steer,
            max_hand_brake_torque: hand_brake,
            ..Default::default()
        };
        w.base.position = Vec3A::new(x, y, z);
        w.base.radius = radius;
        w.base.width = width;
        w.base.suspension_min_length = min_len;
        w.base.suspension_max_length = max_len;
        w.into()
    };
    let wheels = vec![
        wheel(x, z, steer, 0.0),
        wheel(-x, z, steer, 0.0),
        wheel(x, -z, 0.0, 4000.0),
        wheel(-x, -z, 0.0, 4000.0),
    ];
    let mut differentials = vec![VehicleDifferentialSettings {
        left_wheel: Some(0),
        right_wheel: Some(1),
        limited_slip_ratio: 1.4,
        ..Default::default()
    }];
    if four_wheel_drive {
        differentials.push(VehicleDifferentialSettings {
            left_wheel: Some(2),
            right_wheel: Some(3),
            limited_slip_ratio: 1.4,
            ..Default::default()
        });
        for d in &mut differentials {
            d.engine_torque_ratio = 0.5;
        }
    }
    let d = WheeledVehicleControllerSettings::default();
    let controller = WheeledVehicleControllerSettings {
        engine: engine(f, d.engine.clone())?,
        transmission: transmission(f, d.transmission.clone())?,
        differentials,
        differential_limited_slip_ratio: 1.4,
        ..d
    };
    let anti_roll_bars = if anti_roll {
        vec![
            VehicleAntiRollBar {
                left_wheel: 0,
                right_wheel: 1,
                ..Default::default()
            },
            VehicleAntiRollBar {
                left_wheel: 2,
                right_wheel: 3,
                ..Default::default()
            },
        ]
    } else {
        Vec::new()
    };
    Ok(Recipe {
        shape: chassis(half),
        mass: f.f32_in("mass", 1500.0, 1.0, 1.0e6)?,
        settings: VehicleConstraintSettings {
            max_pitch_roll_angle: 60f32.to_radians(),
            wheels,
            anti_roll_bars,
            controller: Arc::new(controller),
            ..Default::default()
        },
        tester: tester(f, LAYER_MOVING, 0.5 * width)?,
    })
}

/// Jolt's motorcycle sample: a leaning two wheeler driven at the back.
fn motorcycle(f: &Fields) -> Result<Recipe, String> {
    let half = Vec3A::new(0.2, 0.3, 0.4);
    let caster = 30f32.to_radians();
    let mut front = WheelSettingsWv {
        max_steer_angle: 30f32.to_radians(),
        max_brake_torque: 500.0,
        ..Default::default()
    };
    front.base.position = Vec3A::new(0.0, -0.9 * half.y, 0.75);
    front.base.suspension_direction = Vec3A::new(0.0, -1.0, caster.tan()).normalize();
    front.base.steering_axis = -front.base.suspension_direction;
    front.base.suspension_spring.frequency_or_stiffness = 1.5;
    let mut back = WheelSettingsWv {
        max_steer_angle: 0.0,
        max_brake_torque: 250.0,
        ..Default::default()
    };
    back.base.position = Vec3A::new(0.0, -0.9 * half.y, -0.75);
    back.base.suspension_spring.frequency_or_stiffness = 2.0;
    for w in [&mut front, &mut back] {
        w.base.radius = 0.31;
        w.base.width = 0.05;
        w.base.suspension_min_length = 0.3;
        w.base.suspension_max_length = 0.5;
    }
    let mut c = MotorcycleControllerSettings::default();
    let w = &mut c.wheeled;
    w.engine.max_torque = 150.0;
    w.engine.min_rpm = 1000.0;
    w.engine.max_rpm = 10000.0;
    w.transmission.shift_down_rpm = 2000.0;
    w.transmission.shift_up_rpm = 8000.0;
    w.transmission.gear_ratios = vec![2.27, 1.63, 1.3, 1.09, 0.96, 0.88];
    w.transmission.reverse_gear_ratios = vec![-4.0];
    w.transmission.clutch_strength = 2.0;
    w.differentials = vec![VehicleDifferentialSettings {
        left_wheel: None,
        right_wheel: Some(1),
        differential_ratio: 1.93 * 40.0 / 16.0,
        ..Default::default()
    }];
    w.engine = engine(f, w.engine.clone())?;
    w.transmission = transmission(f, w.transmission.clone())?;
    Ok(Recipe {
        shape: chassis(half),
        mass: f.f32_in("mass", 240.0, 1.0, 1.0e6)?,
        settings: VehicleConstraintSettings {
            max_pitch_roll_angle: 60f32.to_radians(),
            wheels: vec![front.into(), back.into()],
            controller: Arc::new(c),
            ..Default::default()
        },
        tester: Arc::new(VehicleCollisionTesterCastCylinder::new(
            LAYER_MOVING as _,
            1.0,
        )),
    })
}

/// Jolt's tank sample without turret: two tracks of 9 wheels.
fn tank(f: &Fields) -> Result<Recipe, String> {
    let half = Vec3A::new(1.7, 0.5, 3.2);
    let positions = [
        (0.0, 2.95),
        (-0.3, 2.1),
        (-0.3, 1.4),
        (-0.3, 0.7),
        (-0.3, 0.0),
        (-0.3, -0.7),
        (-0.3, -1.4),
        (-0.3, -2.1),
        (0.0, -2.75),
    ];
    let mut c = TrackedVehicleControllerSettings::default();
    let mut wheels = Vec::new();
    for (t, track) in c.tracks.iter_mut().enumerate() {
        track.driven_wheel = wheels.len() + positions.len() - 1;
        track.wheels.clear();
        for (i, &(y, z)) in positions.iter().enumerate() {
            let mut w = WheelSettingsTv::default();
            w.base.position = Vec3A::new(if t == 0 { half.x } else { -half.x }, y, z);
            w.base.radius = 0.3;
            w.base.width = 0.1;
            w.base.suspension_min_length = 0.3;
            w.base.suspension_max_length = if i == 0 || i == positions.len() - 1 {
                0.3
            } else {
                0.5
            };
            w.base.suspension_spring.frequency_or_stiffness = 1.0;
            track.wheels.push(wheels.len());
            wheels.push(w.into());
        }
    }
    c.engine = engine(f, c.engine.clone())?;
    c.transmission = transmission(f, c.transmission.clone())?;
    Ok(Recipe {
        shape: chassis(half),
        mass: f.f32_in("mass", 4000.0, 1.0, 1.0e6)?,
        settings: VehicleConstraintSettings {
            max_pitch_roll_angle: 60f32.to_radians(),
            wheels,
            controller: Arc::new(c),
            ..Default::default()
        },
        tester: Arc::new(VehicleCollisionTesterRay::with_layer(LAYER_MOVING as _)),
    })
}

fn tester(
    f: &Fields,
    layer: u32,
    sphere_radius: f32,
) -> Result<Arc<dyn VehicleCollisionTester>, String> {
    let layer = layer as _;
    Ok(match f.str("tester")?.unwrap_or("sphere") {
        "ray" => Arc::new(VehicleCollisionTesterRay::with_layer(layer)),
        "sphere" => Arc::new(VehicleCollisionTesterCastSphere::with_layer(
            layer,
            sphere_radius,
        )),
        "cylinder" => Arc::new(VehicleCollisionTesterCastCylinder::with_layer(layer)),
        t => {
            return Err(format!(
                "`settings.tester` must be ray, sphere or cylinder, not {t}"
            ));
        }
    })
}

/// Creates a vehicle of `kind` at `position` (see `physics.vehicle.create`) and spawns its
/// chassis entity.
pub fn create_vehicle(
    world: &mut World,
    kind: &str,
    position: Vec3A,
    rotation: Quat,
    settings: Option<&Value>,
) -> Result<Entity, String> {
    if world.resource::<Physics>().is_none() {
        return Err("luna.physics is not running".into());
    }
    let f = Fields::new(settings, "settings")?;
    let recipe = match kind {
        "car" => car(&f)?,
        "motorcycle" => motorcycle(&f)?,
        "tank" => tank(&f)?,
        k => {
            return Err(format!(
                "unknown vehicle kind `{k}`; one of {}",
                VEHICLE_KINDS.join(", ")
            ));
        }
    };
    f.finish()?;
    let handle = world
        .resource_mut::<PhysicsShapes>()
        .ok_or("luna.physics is not running")?
        .add(recipe.shape);
    let body = RigidBody {
        mass: recipe.mass,
        ..RigidBody::new(handle, MotionType::Dynamic)
    };
    let e = world.spawn((
        Transform {
            translation: position.to_array(),
            rotation: rotation.to_array(),
            scale: [1.0; 3],
        },
        body,
        Velocity::default(),
        Vehicle {
            kind: VEHICLE_KINDS.iter().position(|k| *k == kind).unwrap() as u32,
            wheels: recipe.settings.wheels.len() as u32,
        },
        VehicleInput::default(),
        VehicleState {
            engine_rpm: 0.0,
            gear: 0,
            speed: 0.0,
            wheels_in_contact: 0,
        },
    ));
    crate::sync_in(world);
    let id = match entity_body(world, e) {
        Ok(id) => id,
        Err(err) => {
            world.despawn(e);
            return Err(err);
        }
    };
    let mut physics = world.remove_resource::<Physics>().unwrap();
    let mut v = VehicleConstraint::new(physics.world.body(id).unwrap(), &recipe.settings);
    v.set_vehicle_collision_tester(recipe.tester);
    let (cid, listener) = physics.world.add_vehicle_constraint(v);
    let seq = physics
        .objects
        .vehicles
        .values()
        .map(|v| v.seq + 1)
        .max()
        .unwrap_or(0);
    physics.objects.vehicles.insert(
        e,
        VehicleObject {
            id: cid,
            listener,
            seq,
            input: VehicleInput::default(),
        },
    );
    world.insert_resource(physics);
    Ok(e)
}

/// Gives the vehicles of a rebuilt world their step listeners again, in creation order.
pub(crate) fn add_step_listeners(physics: &mut Physics) {
    let mut vehicles: Vec<&mut VehicleObject> = physics.objects.vehicles.values_mut().collect();
    vehicles.sort_by_key(|v| v.seq);
    for v in vehicles {
        v.listener = Arc::new(VehicleStepListener { constraint: v.id });
        physics.world.add_step_listener(v.listener.clone());
    }
}

fn remove(physics: &mut Physics, v: VehicleObject) {
    physics.world.remove_step_listener(&v.listener);
    physics.world.remove_constraint(v.id);
}

pub(crate) fn prune(world: &mut World, physics: &mut Physics) {
    let gone: Vec<Entity> = physics
        .objects
        .vehicles
        .iter()
        .filter(|&(&e, v)| {
            !physics.world.constraints().contains(v.id) || world.get::<Vehicle>(e).is_none()
        })
        .map(|(&e, _)| e)
        .collect();
    for e in gone {
        let v = physics.objects.vehicles.remove(&e).unwrap();
        remove(physics, v);
    }
}

fn vehicle_mut(physics: &mut Physics, id: ConstraintId) -> &mut VehicleConstraint {
    physics
        .world
        .constraint_as_mut::<VehicleConstraint>(id)
        .expect("vehicles stay in the world")
}

/// Applies changed driver input (waking the vehicle when it should move).
pub(crate) fn sync_in(world: &mut World, physics: &mut Physics) {
    let changed: Vec<(ConstraintId, VehicleInput)> = physics
        .objects
        .vehicles
        .iter_mut()
        .filter_map(|(&e, v)| {
            let input = *world.get::<VehicleInput>(e)?;
            (input != v.input).then(|| {
                v.input = input;
                (v.id, input)
            })
        })
        .collect();
    for (id, i) in changed {
        let v = vehicle_mut(physics, id);
        let body = v.vehicle_body();
        if let Some(c) = v.controller_as_mut::<MotorcycleController>() {
            c.set_driver_input(i.forward, i.right, i.brake, i.hand_brake);
        } else if let Some(c) = v.controller_as_mut::<WheeledVehicleController>() {
            c.set_driver_input(i.forward, i.right, i.brake, i.hand_brake);
        } else if let Some(c) = v.controller_as_mut::<TrackedVehicleController>() {
            let (forward, left, right) = tank_tracks(i.forward, i.right);
            c.set_driver_input(forward, left, right, i.brake.max(i.hand_brake));
        }
        if i != VehicleInput::default() {
            physics.world.activate_body(body);
        }
    }
}

/// Track ratios for a steering input: turning on the spot without throttle, else slowing the
/// track on the inside of the turn.
fn tank_tracks(forward: f32, right: f32) -> (f32, f32, f32) {
    if right == 0.0 {
        return (forward, 1.0, 1.0);
    }
    if forward == 0.0 {
        return (right.abs(), right.signum(), -right.signum());
    }
    let inside = (1.0 - 2.0 * right.abs()).clamp(-1.0, 1.0);
    if right > 0.0 {
        (forward, 1.0, inside)
    } else {
        (forward, inside, 1.0)
    }
}

fn state(physics: &Physics, id: ConstraintId) -> VehicleState {
    let v = physics
        .world
        .constraint_as::<VehicleConstraint>(id)
        .expect("vehicles stay in the world");
    let (rpm, gear) = if let Some(c) = v.controller_as::<MotorcycleController>() {
        (c.engine().current_rpm(), c.transmission().current_gear())
    } else if let Some(c) = v.controller_as::<WheeledVehicleController>() {
        (c.engine().current_rpm(), c.transmission().current_gear())
    } else if let Some(c) = v.controller_as::<TrackedVehicleController>() {
        (c.engine().current_rpm(), c.transmission().current_gear())
    } else {
        (0.0, 0)
    };
    let speed = physics.world.body(v.vehicle_body()).map_or(0.0, |b| {
        b.linear_velocity().dot(b.rotation() * v.local_forward())
    });
    VehicleState {
        engine_rpm: rpm,
        gear,
        speed,
        wheels_in_contact: v.wheels().iter().filter(|w| w.has_contact()).count() as u32,
    }
}

pub(crate) fn sync_out(world: &mut World, physics: &mut Physics) {
    for (&e, v) in &physics.objects.vehicles {
        let s = state(physics, v.id);
        if let Some(out) = world.get_mut::<VehicleState>(e)
            && *out != s
        {
            *out = s;
        }
    }
}

fn object(world: &World, entity: Entity) -> Result<(&Physics, ConstraintId), String> {
    let physics = world
        .resource::<Physics>()
        .ok_or("luna.physics is not running")?;
    let v = physics
        .objects
        .vehicles
        .get(&entity)
        .ok_or_else(|| format!("entity {} is not a vehicle", entity.to_bits()))?;
    Ok((physics, v.id))
}

/// Sets the driver input (see `VehicleInput`); takes effect at once.
pub fn drive_vehicle(world: &mut World, entity: Entity, input: VehicleInput) -> Result<(), String> {
    object(world, entity)?;
    let ok = |x: f32, lo: f32| x.is_finite() && (lo..=1.0).contains(&x);
    if !(ok(input.forward, -1.0)
        && ok(input.right, -1.0)
        && ok(input.brake, 0.0)
        && ok(input.hand_brake, 0.0))
    {
        return Err("forward and right must be in -1..=1, brake and hand_brake in 0..=1".into());
    }
    *world.get_mut::<VehicleInput>(entity).unwrap() = input;
    crate::sync_in(world);
    Ok(())
}

/// One wheel as drawn: world position and rotation (the wheel's axle along local Y), radius
/// and width, and whether it touches the ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelPose {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub radius: f32,
    pub width: f32,
    pub contact: bool,
}

/// The wheels of a vehicle in world space.
pub fn vehicle_wheels(world: &World, entity: Entity) -> Result<Vec<WheelPose>, String> {
    let (physics, id) = object(world, entity)?;
    let v = physics
        .world
        .constraint_as::<VehicleConstraint>(id)
        .unwrap();
    let body = physics
        .world
        .body(v.vehicle_body())
        .ok_or("the vehicle has no body")?;
    Ok((0..v.wheels().len())
        .map(|i| {
            let m = v.wheel_world_transform(body, i, Vec3A::Y, Vec3A::X);
            let (_, rotation, translation) = m.to_scale_rotation_translation();
            let w = v.wheel(i);
            WheelPose {
                position: translation.to_array(),
                rotation: rotation.to_array(),
                radius: w.settings().radius,
                width: w.settings().width,
                contact: w.has_contact(),
            }
        })
        .collect())
}

/// What `physics.vehicle.get` reports.
pub fn vehicle_info(world: &World, entity: Entity) -> Result<Value, String> {
    let (physics, id) = object(world, entity)?;
    let s = state(physics, id);
    let v = physics
        .world
        .constraint_as::<VehicleConstraint>(id)
        .unwrap();
    let body: BodyId = v.vehicle_body();
    let b = physics.world.body(body).ok_or("the vehicle has no body")?;
    let kind = world.get::<Vehicle>(entity).map_or(0, |k| k.kind);
    let input = world
        .get::<VehicleInput>(entity)
        .copied()
        .unwrap_or_default();
    let wheels: Vec<Value> = vehicle_wheels(world, entity)?
        .iter()
        .zip(v.wheels())
        .map(|(p, w)| {
            json!({
                "position": p.position,
                "contact": p.contact,
                "contact_entity": physics.entities.get(&w.contact_body_id()).map_or(0, |e| e.to_bits()),
                "angular_velocity": w.angular_velocity(),
                "suspension_length": w.suspension_length(),
            })
        })
        .collect();
    Ok(json!({
        "entity": entity.to_bits(),
        "kind": VEHICLE_KINDS[kind as usize],
        "position": to_vec3a(b.position()).to_array(),
        "rotation": b.rotation().to_array(),
        "engine_rpm": s.engine_rpm,
        "gear": s.gear,
        "speed": s.speed,
        "wheels_in_contact": s.wheels_in_contact,
        "active": b.is_active(),
        "input": {"forward": input.forward, "right": input.right, "brake": input.brake, "hand_brake": input.hand_brake},
        "wheels": wheels,
    }))
}

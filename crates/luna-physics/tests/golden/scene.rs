//! A busy scene that touches every simulation feature, stepped frame by frame, with a hash of
//! the complete simulated state after every frame. Compiled both into the native test and into
//! the wasm32 module, so the two can be compared bit for bit.

use std::sync::Arc;

use luna_physics::body::{
    Activation, BodyCreationSettings, BodyId, MotionQuality, MotionType, OverrideMassProperties,
};
use luna_physics::character::{
    Character, CharacterId, CharacterSettings, CharacterVirtual, CharacterVirtualSettings,
    CollideWith, ExtendedUpdateSettings,
};
use luna_physics::constraints::{
    AnyConstraintSettings, ConstraintId, DistanceConstraintSettings, HingeConstraint,
    HingeConstraintSettings, MotorSettings, MotorState, PointConstraintSettings, SliderConstraint,
    SliderConstraintSettings, SwingTwistConstraintSettings,
};
use luna_physics::layers::{
    BroadPhaseLayer, BroadPhaseLayerInterfaceTable, ObjectLayer, ObjectLayerPairFilterTable,
    ObjectVsBroadPhaseLayerFilterTable,
};
use luna_physics::math::{Quat, RVec3, Vec3, Vec3A, to_rvec3};
use luna_physics::ragdoll::{RagdollPart, RagdollSettings};
use luna_physics::shape::{BoxShape, CapsuleShape, OffsetCenterOfMassShape, ShapeRef, SphereShape};
use luna_physics::skeleton::Skeleton;
use luna_physics::soft_body::{SoftBodyCreationSettings, SoftBodySharedSettings};
use luna_physics::vehicle::{
    VehicleAntiRollBar, VehicleCollisionTesterCastSphere, VehicleConstraint,
    VehicleConstraintSettings, VehicleDifferentialSettings, WheelSettingsWv,
    WheeledVehicleController, WheeledVehicleControllerSettings,
};
use luna_physics::world::PhysicsWorld;

const NON_MOVING: ObjectLayer = 0;
const MOVING: ObjectLayer = 1;
const DT: f32 = 1.0 / 60.0;

struct Scene {
    w: PhysicsWorld,
    motor_hinge: ConstraintId,
    slider: ConstraintId,
    vehicle: ConstraintId,
    walker: CharacterVirtual,
    pusher: Character,
}

fn world() -> PhysicsWorld {
    let mut pairs = ObjectLayerPairFilterTable::new(2);
    pairs.enable_collision(NON_MOVING, MOVING);
    pairs.enable_collision(MOVING, MOVING);
    let mut bp = BroadPhaseLayerInterfaceTable::new(2, 2);
    bp.map_object_to_broad_phase_layer(NON_MOVING, BroadPhaseLayer(0));
    bp.map_object_to_broad_phase_layer(MOVING, BroadPhaseLayer(1));
    let obj_vs_bp = ObjectVsBroadPhaseLayerFilterTable::new(&bp, 2, &pairs, 2);
    PhysicsWorld::new(4096, bp, obj_vs_bp, pairs)
}

fn add(w: &mut PhysicsWorld, shape: ShapeRef, p: Vec3A, q: Quat, motion: MotionType) -> BodyId {
    let layer = if motion == MotionType::Static {
        NON_MOVING
    } else {
        MOVING
    };
    let s = BodyCreationSettings::new(shape, to_rvec3(p), q, motion, layer);
    w.create_and_add_body(&s, Activation::Activate).unwrap()
}

fn cube(half: f32) -> ShapeRef {
    Arc::new(BoxShape::new(Vec3A::splat(half), 0.05f32.min(half)))
}

fn build() -> Scene {
    let mut w = world();
    let floor = Arc::new(BoxShape::new(Vec3A::new(60.0, 1.0, 60.0), 0.0));
    add(
        &mut w,
        floor,
        Vec3A::new(0.0, -1.0, 0.0),
        Quat::IDENTITY,
        MotionType::Static,
    );

    // Box pyramids, hit by fast linear cast bodies and debris.
    for (k, cx) in [-8.0f32, 0.0].into_iter().enumerate() {
        for layer in 0..5u32 {
            let n = 5 - layer;
            let offset = -0.5 * (n as f32 - 1.0);
            for x in 0..n {
                for z in 0..n {
                    let p = Vec3A::new(
                        cx + offset + x as f32,
                        0.5 + layer as f32,
                        offset + z as f32,
                    );
                    add(&mut w, cube(0.5), p, Quat::IDENTITY, MotionType::Dynamic);
                }
            }
        }
        for i in 0..6u32 {
            let shape: ShapeRef = if i % 2 == 0 {
                Arc::new(SphereShape::new(0.3))
            } else {
                cube(0.25)
            };
            let p = Vec3A::new(cx - 1.5 + 0.6 * i as f32, 10.0 + i as f32, 0.3 * k as f32);
            let axis = Vec3::new(1.0, 1.0, 0.0).normalize();
            let mut s = BodyCreationSettings::new(
                shape,
                to_rvec3(p),
                Quat::from_axis_angle(axis, 0.7 * i as f32),
                MotionType::Dynamic,
                MOVING,
            );
            s.motion_quality = MotionQuality::LinearCast;
            s.linear_velocity = Vec3A::new(0.0, -60.0, 0.0);
            w.create_and_add_body(&s, Activation::Activate).unwrap();
        }
    }

    // A paddle on a hinge with a velocity motor, sweeping through boxes.
    let paddle = add(
        &mut w,
        Arc::new(BoxShape::new(Vec3A::new(2.0, 0.1, 0.3), 0.05)),
        Vec3A::new(8.0, 0.6, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
    );
    let hinge = HingeConstraintSettings {
        point1: RVec3::new(8.0, 0.6, 0.0),
        point2: RVec3::new(8.0, 0.6, 0.0),
        hinge_axis1: Vec3A::Y,
        hinge_axis2: Vec3A::Y,
        normal_axis1: Vec3A::X,
        normal_axis2: Vec3A::X,
        motor_settings: MotorSettings::new(2.0, 1.0, 1.0e4, 1.0e4),
        ..Default::default()
    };
    let motor_hinge = w
        .create_constraint(&hinge, BodyId::INVALID, paddle)
        .unwrap();
    for i in 0..4 {
        let p = Vec3A::new(9.2 + 0.6 * i as f32, 0.3, -1.0 + 0.6 * i as f32);
        add(&mut w, cube(0.25), p, Quat::IDENTITY, MotionType::Dynamic);
    }

    // A sled on a slider driven back and forth by a position motor.
    let sled = add(
        &mut w,
        cube(0.4),
        Vec3A::new(0.0, 0.4, 8.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
    );
    let slider = SliderConstraintSettings {
        auto_detect_point: true,
        slider_axis1: Vec3A::X,
        slider_axis2: Vec3A::X,
        normal_axis1: Vec3A::Y,
        normal_axis2: Vec3A::Y,
        limits_min: -3.0,
        limits_max: 3.0,
        motor_settings: MotorSettings::new(2.0, 1.0, 1.0e4, 1.0e4),
        ..Default::default()
    };
    let slider = w.create_constraint(&slider, BodyId::INVALID, sled).unwrap();

    // A hanging chain of point, swing twist and distance joints, swinging from horizontal.
    let mut prev = BodyId::INVALID;
    for i in 0..12 {
        let p = Vec3A::new(-6.0 + 0.3 * (i as f32 + 0.5), 8.0, -8.0);
        let link = add(
            &mut w,
            Arc::new(SphereShape::new(0.1)),
            p,
            Quat::IDENTITY,
            MotionType::Dynamic,
        );
        let joint = to_rvec3(p - Vec3A::new(0.15, 0.0, 0.0));
        let settings: AnyConstraintSettings = match i % 3 {
            0 => PointConstraintSettings {
                point1: joint,
                point2: joint,
                ..Default::default()
            }
            .into(),
            1 => SwingTwistConstraintSettings {
                position1: joint,
                position2: joint,
                normal_half_cone_angle: 0.4,
                plane_half_cone_angle: 0.6,
                twist_min_angle: -0.2,
                twist_max_angle: 0.2,
                ..Default::default()
            }
            .into(),
            _ => DistanceConstraintSettings {
                point1: joint - RVec3::new(0.03, 0.0, 0.0),
                point2: joint + RVec3::new(0.03, 0.0, 0.0),
                ..Default::default()
            }
            .into(),
        };
        w.create_constraint(&settings, prev, link).unwrap();
        prev = link;
    }

    // A soft body cube and a pressurized one dropping onto the floor and a pyramid.
    for (p, pressure) in [
        (Vec3A::new(4.0, 3.0, -4.0), 0.0),
        (Vec3A::new(-8.0, 7.0, 0.0), 500.0),
    ] {
        let mut s = SoftBodyCreationSettings::new(
            Arc::new(SoftBodySharedSettings::create_cube(4, 0.25)),
            to_rvec3(p),
            Quat::from_rotation_y(0.3),
            MOVING,
        );
        s.pressure = pressure;
        w.create_and_add_soft_body(&s, Activation::Activate)
            .unwrap();
    }

    // A ragdoll with motorized swing twist joints, dropped tumbling.
    let mut skeleton = Skeleton::new();
    let pelvis = skeleton.add_joint("pelvis", None);
    let chest = skeleton.add_joint("chest", Some(pelvis));
    skeleton.add_joint("head", Some(chest));
    skeleton.add_joint("left_leg", Some(pelvis));
    skeleton.add_joint("right_leg", Some(pelvis));
    let mut ragdoll = RagdollSettings::default();
    ragdoll.skeleton = Arc::new(skeleton);
    let root = Vec3A::new(-3.0, 4.0, 6.0);
    let lying = Quat::from_rotation_z(0.5 * std::f32::consts::PI);
    let parts = [
        (Vec3A::new(0.0, 0.0, 0.0), lying, 0.15, 0.12, Vec3A::ZERO),
        (
            Vec3A::new(0.0, 0.45, 0.0),
            lying,
            0.18,
            0.14,
            Vec3A::new(0.0, 0.25, 0.0),
        ),
        (
            Vec3A::new(0.0, 0.85, 0.0),
            Quat::IDENTITY,
            0.02,
            0.12,
            Vec3A::new(0.0, 0.7, 0.0),
        ),
        (
            Vec3A::new(-0.12, -0.5, 0.0),
            Quat::IDENTITY,
            0.25,
            0.07,
            Vec3A::new(-0.12, -0.15, 0.0),
        ),
        (
            Vec3A::new(0.12, -0.5, 0.0),
            Quat::IDENTITY,
            0.25,
            0.07,
            Vec3A::new(0.12, -0.15, 0.0),
        ),
    ];
    let mut motor = MotorSettings::new(10.0, 1.0, f32::MAX, 200.0);
    motor.set_force_limits(-f32::MAX, f32::MAX);
    for (i, &(offset, rotation, half_height, radius, pivot)) in parts.iter().enumerate() {
        let mut body = BodyCreationSettings::new(
            Arc::new(CapsuleShape::new(half_height, radius)),
            to_rvec3(root + offset),
            rotation,
            MotionType::Dynamic,
            MOVING,
        );
        body.angular_velocity = Vec3A::new(0.5, 1.0, 0.0);
        let to_parent = (i > 0).then(|| {
            let position = to_rvec3(root + pivot);
            let twist = if pivot.y > 0.0 { Vec3A::Y } else { -Vec3A::Y };
            SwingTwistConstraintSettings {
                position1: position,
                position2: position,
                twist_axis1: twist,
                twist_axis2: twist,
                plane_axis1: Vec3A::Z,
                plane_axis2: Vec3A::Z,
                twist_min_angle: -0.5,
                twist_max_angle: 0.5,
                normal_half_cone_angle: 0.6,
                plane_half_cone_angle: 0.4,
                swing_motor_settings: motor,
                twist_motor_settings: motor,
                max_friction_torque: 2.0,
                ..Default::default()
            }
            .into()
        });
        ragdoll.parts.push(RagdollPart { body, to_parent });
    }
    ragdoll.calculate_body_index_to_constraint_index();
    ragdoll.calculate_constraint_index_to_body_idx_pair();
    let ragdoll = Arc::new(ragdoll);
    let mut ragdoll = ragdoll.create_ragdoll(1, 0, &mut w).unwrap();
    ragdoll.add_to_physics_system(&mut w, Activation::Activate);

    // A car driving and steering across the scene.
    let vehicle = car(&mut w, Vec3A::new(14.0, 1.5, -10.0));

    // A virtual character walking into the boxes and a rigid character pushing the sled.
    let mut settings = CharacterVirtualSettings::new(Arc::new(CapsuleShape::new(0.5, 0.3)));
    settings.id = CharacterId::new(1);
    let walker = CharacterVirtual::new(
        &settings,
        RVec3::new(-8.0, 0.8, 6.0),
        Quat::IDENTITY,
        0,
        &mut w,
    );
    let mut settings = CharacterSettings::new(Arc::new(CapsuleShape::new(0.5, 0.3)));
    settings.layer = MOVING;
    let pusher = Character::new(
        &settings,
        RVec3::new(-4.0, 0.8, 8.0),
        Quat::IDENTITY,
        0,
        &mut w,
    );
    pusher.add_to_physics_system(&mut w, Activation::Activate);

    Scene {
        w,
        motor_hinge,
        slider,
        vehicle,
        walker,
        pusher,
    }
}

/// The reference car: a 1500 kg box with four suspended wheels, front wheel drive.
fn car(w: &mut PhysicsWorld, p: Vec3A) -> ConstraintId {
    let (half_width, half_height, half_length) = (0.9, 0.2, 2.0);
    let shape = Arc::new(OffsetCenterOfMassShape::new(
        Arc::new(BoxShape::new(
            Vec3A::new(half_width, half_height, half_length),
            0.05,
        )),
        Vec3A::new(0.0, -half_height, 0.0),
    ));
    let mut b = BodyCreationSettings::new(
        shape,
        to_rvec3(p),
        Quat::IDENTITY,
        MotionType::Dynamic,
        MOVING,
    );
    b.override_mass_properties = OverrideMassProperties::CalculateInertia;
    b.mass_properties_override.mass = 1500.0;
    let body = w.create_and_add_body(&b, Activation::Activate).unwrap();
    let wheel = |x: f32, z: f32, steer: f32, hand_brake: f32| {
        let mut w = WheelSettingsWv {
            max_steer_angle: steer,
            max_hand_brake_torque: hand_brake,
            ..Default::default()
        };
        w.base.position = Vec3A::new(x, -0.18, z);
        w.base.radius = 0.3;
        w.base.width = 0.1;
        w.base.suspension_min_length = 0.3;
        w.base.suspension_max_length = 0.5;
        w.into()
    };
    let settings = VehicleConstraintSettings {
        wheels: vec![
            wheel(half_width, 1.4, 0.5, 0.0),
            wheel(-half_width, 1.4, 0.5, 0.0),
            wheel(half_width, -1.4, 0.0, 4000.0),
            wheel(-half_width, -1.4, 0.0, 4000.0),
        ],
        anti_roll_bars: vec![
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
        ],
        controller: Arc::new(WheeledVehicleControllerSettings {
            differentials: vec![VehicleDifferentialSettings {
                left_wheel: Some(0),
                right_wheel: Some(1),
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut vehicle = VehicleConstraint::new(w.body(body).unwrap(), &settings);
    vehicle.set_vehicle_collision_tester(Arc::new(VehicleCollisionTesterCastSphere::with_layer(
        MOVING, 0.05,
    )));
    w.add_vehicle_constraint(vehicle).0
}

impl Scene {
    /// Drives the motors, the car and the characters, then steps the world one frame.
    fn step(&mut self, frame: u32) {
        let w = &mut self.w;
        let hinge = w
            .constraint_as_mut::<HingeConstraint>(self.motor_hinge)
            .unwrap();
        hinge.set_motor_state(MotorState::Velocity);
        hinge.set_target_angular_velocity(3.0);
        let slider = w
            .constraint_as_mut::<SliderConstraint>(self.slider)
            .unwrap();
        slider.set_motor_state(MotorState::Position);
        slider.set_target_position(if (frame / 60).is_multiple_of(2) {
            2.5
        } else {
            -2.5
        });
        let vehicle = w
            .constraint_as_mut::<VehicleConstraint>(self.vehicle)
            .unwrap();
        let steer = if (frame / 90).is_multiple_of(2) {
            0.4
        } else {
            -0.4
        };
        vehicle
            .controller_as_mut::<WheeledVehicleController>()
            .unwrap()
            .set_driver_input(1.0, steer, 0.0, 0.0);
        // Stepping wakes the car up if it fell asleep.
        let car = vehicle.vehicle_body();
        w.activate_body(car);

        let gravity = w.gravity();
        let mut v = Vec3A::new(
            2.0,
            0.0,
            if (frame / 45).is_multiple_of(2) {
                -1.0
            } else {
                1.0
            },
        );
        v.y = self.walker.linear_velocity().y + gravity.y * DT;
        if self.walker.is_supported() {
            v.y = v.y.max(0.0);
        }
        self.walker.set_linear_velocity(v);
        self.walker.extended_update(
            DT,
            gravity,
            &ExtendedUpdateSettings::default(),
            w,
            &CollideWith::layer(MOVING),
        );
        let pv = self.pusher.linear_velocity(w);
        self.pusher
            .set_linear_velocity(Vec3A::new(0.0, pv.y, -1.5), w);

        w.update(DT, 1);
        self.pusher.post_simulation(0.05, w);
    }

    /// FNV-1a over the bit patterns of every body (and soft body vertex) and character state.
    fn hash(&self) -> u64 {
        let mut h = Fnv(0xcbf2_9ce4_8422_2325);
        for b in self.w.bodies().iter() {
            h.reals(b.position().to_array().map(|c| c.to_bits() as u64));
            h.floats(&b.rotation().to_array());
            h.floats(&b.linear_velocity().to_array());
            h.floats(&b.angular_velocity().to_array());
            h.add(b.is_active() as u64);
            if let Some(soft) = b.soft_body() {
                for v in soft.vertices() {
                    h.floats(&v.position.to_array());
                    h.floats(&v.velocity.to_array());
                }
            }
        }
        h.reals(
            self.walker
                .position()
                .to_array()
                .map(|c| c.to_bits() as u64),
        );
        h.floats(&self.walker.rotation().to_array());
        h.floats(&self.walker.linear_velocity().to_array());
        h.0
    }
}

struct Fnv(u64);

impl Fnv {
    fn add(&mut self, bits: u64) {
        for byte in bits.to_le_bytes() {
            self.0 = (self.0 ^ byte as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn floats(&mut self, v: &[f32]) {
        v.iter().for_each(|c| self.add(c.to_bits() as u64));
    }

    /// World positions: f32 or f64 bits depending on the precision.
    fn reals<const N: usize>(&mut self, bits: [u64; N]) {
        bits.into_iter().for_each(|b| self.add(b));
    }
}

/// The state hash after each of `frames` frames of the scene.
pub fn frame_hashes(frames: u32) -> Vec<u64> {
    let mut scene = build();
    (0..frames)
        .map(|frame| {
            scene.step(frame);
            scene.hash()
        })
        .collect()
}

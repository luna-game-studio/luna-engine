use std::sync::Arc;

use super::*;
use crate::body::MotionType;
use crate::constraints::{
    DistanceConstraintSettings, HingeConstraintSettings, PointConstraintSettings,
    SixDofConstraintSettings,
};
use crate::layers::tests::{layers, test_layer_setup};
use crate::layers::{CollisionGroup, GroupFilter, GroupFilterTable};
use crate::math::{Quat, RVec3, to_rvec3};
use crate::shape::{
    BoxShape, CompoundShapeSettings, DecoratedShape, RotatedTranslatedShape, ScaledShape, ShapeRef,
    ShapeSettings, SphereShape, SphereShapeSettings, StaticCompoundShapeSettings,
};
use crate::soft_body::SoftBodySharedSettings;
use crate::stream::StreamReader;

fn world() -> PhysicsWorld {
    let (bp, obj_vs_bp, pairs) = test_layer_setup();
    PhysicsWorld::new(256, bp, obj_vs_bp, pairs)
}

fn body(shape: &ShapeRef, p: Vec3A, motion_type: MotionType) -> BodyCreationSettings {
    let layer = if motion_type == MotionType::Static {
        layers::NON_MOVING
    } else {
        layers::MOVING
    };
    BodyCreationSettings::new(
        shape.clone(),
        to_rvec3(p),
        Quat::IDENTITY,
        motion_type,
        layer,
    )
}

/// A floor, a stack of boxes sharing one shape, a compound, a chain hanging from the world,
/// bodies sharing a group filter and a soft cube.
pub(crate) fn scene() -> PhysicsScene {
    let mut scene = PhysicsScene::new();
    let floor: ShapeRef = Arc::new(BoxShape::new(Vec3A::new(20.0, 1.0, 20.0), 0.05));
    scene.add_body(body(&floor, Vec3A::new(0.0, -1.0, 0.0), MotionType::Static));
    let cube: ShapeRef = Arc::new(BoxShape::new(Vec3A::splat(0.5), 0.05));
    for i in 0..3 {
        let mut b = body(
            &cube,
            Vec3A::new(0.1 * i as f32, 0.5 + 1.01 * i as f32, 0.0),
            MotionType::Dynamic,
        );
        b.rotation = Quat::from_rotation_y(0.2 * i as f32);
        scene.add_body(b);
    }
    let mut c = CompoundShapeSettings::default();
    c.add_shape(Vec3A::ZERO, Quat::IDENTITY, cube.clone(), 0);
    c.add_shape(
        Vec3A::new(1.0, 0.0, 0.0),
        Quat::from_rotation_z(0.5),
        Arc::new(SphereShape::new(0.4)) as ShapeRef,
        1,
    );
    let compound = StaticCompoundShapeSettings(c).create().unwrap();
    scene.add_body(body(
        &compound,
        Vec3A::new(4.0, 2.0, 0.0),
        MotionType::Dynamic,
    ));

    // A chain: hinged to the world, then a point, a distance and a six DOF joint.
    let link: ShapeRef = Arc::new(BoxShape::new(Vec3A::new(0.1, 0.4, 0.1), 0.05));
    let first = scene.bodies.len() as u32;
    for i in 0..4 {
        let mut b = body(
            &link,
            Vec3A::new(-4.0 + 0.8 * i as f32, 6.0, 0.0),
            MotionType::Dynamic,
        );
        b.rotation = Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2);
        scene.add_body(b);
    }
    let at = |i: u32| to_rvec3(Vec3A::new(-4.4 + 0.8 * i as f32, 6.0, 0.0));
    scene.add_constraint(
        HingeConstraintSettings {
            point1: at(0),
            point2: at(0),
            hinge_axis1: Vec3A::Z,
            hinge_axis2: Vec3A::Z,
            ..Default::default()
        },
        FIXED_TO_WORLD,
        first,
    );
    scene.add_constraint(
        PointConstraintSettings {
            point1: at(1),
            point2: at(1),
            ..Default::default()
        },
        first,
        first + 1,
    );
    scene.add_constraint(
        DistanceConstraintSettings {
            point1: at(2),
            point2: at(2),
            ..Default::default()
        },
        first + 1,
        first + 2,
    );
    scene.add_constraint(
        SixDofConstraintSettings {
            position1: at(3),
            position2: at(3),
            ..Default::default()
        },
        first + 2,
        first + 3,
    );

    let filter: Arc<dyn GroupFilter> = Arc::new(GroupFilterTable::new(2));
    let ball: ShapeRef = Arc::new(SphereShape::new(0.3));
    for i in 0..2 {
        let mut b = body(
            &ball,
            Vec3A::new(2.0, 1.0 + i as f32, 2.0),
            MotionType::Dynamic,
        );
        b.collision_group = CollisionGroup::new(Some(filter.clone()), 1, i);
        scene.add_body(b);
    }

    let mut shared = SoftBodySharedSettings::create_cube(4, 0.2);
    shared.optimize();
    scene.add_soft_body(SoftBodyCreationSettings::new(
        Arc::new(shared),
        RVec3::new(-2.0, 2.0, 3.0),
        Quat::IDENTITY,
        layers::MOVING,
    ));
    scene
}

fn round_trip(scene: &PhysicsScene) -> PhysicsScene {
    let mut out = Vec::new();
    scene.save_binary_state(&mut out);
    let mut inp = StreamReader::new(&out);
    let restored = PhysicsScene::restore_from_binary_state(&mut inp).unwrap();
    assert!(inp.is_eof());
    restored
}

/// Every body's position, rotation and velocities, plus soft body vertices, as bits.
fn snapshot(w: &PhysicsWorld) -> Vec<u32> {
    let mut bits = Vec::new();
    for b in w.bodies().iter() {
        let p = crate::math::to_vec3a(b.position());
        bits.extend(p.to_array().map(f32::to_bits));
        bits.extend(b.rotation().to_array().map(f32::to_bits));
        bits.extend(b.linear_velocity().to_array().map(f32::to_bits));
        if let Some(sb) = b.soft_body() {
            for v in sb.vertices() {
                bits.extend(v.position.to_array().map(f32::to_bits));
            }
        }
    }
    bits
}

fn run(scene: &PhysicsScene, frames: u32) -> Vec<Vec<u32>> {
    let mut w = world();
    assert!(scene.create_bodies(&mut w));
    (0..frames)
        .map(|_| {
            w.update(1.0 / 60.0, 1);
            snapshot(&w)
        })
        .collect()
}

#[test]
fn a_restored_scene_simulates_exactly_like_the_original() {
    let scene = scene();
    let restored = round_trip(&scene);
    assert_eq!(restored.bodies.len(), scene.bodies.len());
    assert_eq!(restored.soft_bodies.len(), 1);
    assert_eq!(restored.constraints.len(), 4);
    // Shared objects stay shared.
    assert!(Arc::ptr_eq(
        &restored.bodies[1].shape,
        &restored.bodies[3].shape
    ));
    assert!(
        restored.bodies[9]
            .collision_group
            .same_filter(&restored.bodies[10].collision_group)
    );
    assert_eq!(
        format!("{:?}", restored.constraints),
        format!("{:?}", scene.constraints)
    );

    let expected = run(&scene, 90);
    assert_eq!(run(&restored, 90), expected);
    // Something happened: the stack settled, the chain swung.
    assert_ne!(expected[0], expected[89]);
}

#[test]
fn a_scene_taken_from_a_world_recreates_it() {
    let scene = scene();
    let mut w = world();
    assert!(scene.create_bodies(&mut w));
    let taken = round_trip(&PhysicsScene::from_physics_world(&w));
    assert_eq!(taken.bodies.len(), scene.bodies.len());
    assert_eq!(taken.soft_bodies.len(), 1);
    assert_eq!(taken.constraints.len(), 4);
    assert_eq!(taken.constraints[0].body1, FIXED_TO_WORLD);
    // Settings taken back from bodies and constraints are only equal up to rounding (a center of
    // mass subtracted and added again, frames turned into quaternions and back), so the two
    // simulations agree closely instead of bit for bit.
    let (a, b) = (run(&taken, 90), run(&scene, 90));
    for (x, y) in a[89].iter().zip(&b[89]) {
        let (x, y) = (f32::from_bits(*x), f32::from_bits(*y));
        assert!((x - y).abs() < 1.0e-3, "{x} vs {y}");
    }
}

#[test]
fn creating_bodies_in_a_full_world_fails_without_constraints() {
    let (bp, obj_vs_bp, pairs) = test_layer_setup();
    let mut w = PhysicsWorld::new(4, bp, obj_vs_bp, pairs);
    assert!(!scene().create_bodies(&mut w));
    assert_eq!(w.constraints().len(), 0);
}

#[test]
fn invalid_scales_are_fixed() {
    let mut scene = scene();
    let shapes: Vec<ShapeRef> = scene.bodies.iter().map(|b| b.shape.clone()).collect();
    assert!(scene.fix_invalid_scales());
    // Valid shapes stay as they are.
    for (b, s) in scene.bodies.iter().zip(&shapes) {
        assert!(Arc::ptr_eq(&b.shape, s));
    }
    // A non-uniform scale around a rotated child shears it.
    let rotated: ShapeRef = Arc::new(crate::shape::RotatedTranslatedShape::new(
        Vec3A::ZERO,
        Quat::from_rotation_z(0.7),
        Arc::new(BoxShape::new(Vec3A::ONE, 0.05)),
    ));
    let sheared: ShapeRef = Arc::new(crate::shape::ScaledShape::new(
        rotated,
        Vec3A::new(2.0, 1.0, 1.0),
    ));
    let mut b = body(&sheared, Vec3A::ZERO, MotionType::Dynamic);
    b.shape_settings = Some(Arc::new(SphereShapeSettings::new(1.0)));
    scene.add_body(b);
    assert!(scene.fix_invalid_scales());
    // The settings the old shape came from no longer describe the new one.
    assert!(scene.bodies.last().unwrap().shape_settings.is_none());
    let fixed = &scene.bodies.last().unwrap().shape;
    assert!(fixed.is_valid_scale(Vec3A::ONE));
    // The box keeps its rotation and gets the scale closest to the sheared one.
    let rt = fixed.downcast_ref::<RotatedTranslatedShape>().unwrap();
    let scaled = rt.inner_shape().downcast_ref::<ScaledShape>().unwrap();
    assert!((scaled.scale() - Vec3A::new(1.659_804_5, 1.204_961_3, 1.0)).length() < 1.0e-6);
}

#[test]
fn cut_off_scenes_are_rejected() {
    let mut out = Vec::new();
    scene().save_binary_state(&mut out);
    for len in [0, 3, out.len() / 3, out.len() - 1] {
        assert!(
            PhysicsScene::restore_from_binary_state(&mut StreamReader::new(&out[..len])).is_err()
        );
    }
}

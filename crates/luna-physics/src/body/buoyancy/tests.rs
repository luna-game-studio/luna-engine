use std::sync::Arc;

use crate::body::{Activation, BodyCreationSettings, BodyId, MotionType, OverrideMassProperties};
use crate::layers::tests::layers;
use crate::math::{Quat, RVec3, Vec3A, to_rvec3, to_vec3a};
use crate::shape::{
    BoxShape, ConvexHullShapeSettings, CylinderShape, OffsetCenterOfMassShapeSettings, ShapeRef,
    ShapeSettings, SphereShape,
};
use crate::step::tests::{Ctx, GRAVITY};
use crate::test_util::{assert_approx, assert_vec_approx};
use crate::world::PhysicsWorld;

const DT: f32 = 1.0 / 60.0;

fn surface(height: f32) -> RVec3 {
    to_rvec3(Vec3A::new(0.0, height, 0.0))
}

/// A 2 m cube of density 1000 (8000 kg) with its center of mass at `y`, no damping.
fn cube(ctx: &mut Ctx, y: f32) -> BodyId {
    ctx.create_shape_body(
        Arc::new(BoxShape::new(Vec3A::ONE, 0.05)),
        Vec3A::new(0.0, y, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        crate::body::MotionQuality::Discrete,
        layers::MOVING,
        Activation::Activate,
    )
}

#[test]
fn a_body_above_the_surface_is_left_alone() {
    let mut ctx = Ctx::default();
    let id = cube(&mut ctx, 5.0);
    ctx.body_mut(id)
        .set_linear_velocity(Vec3A::new(1.0, 0.0, 0.0));
    let applied = ctx.w.apply_buoyancy_impulse(
        id,
        surface(3.9),
        Vec3A::Y,
        2.0,
        0.5,
        0.05,
        Vec3A::ZERO,
        GRAVITY,
        DT,
    );
    assert!(!applied);
    assert_eq!(ctx.velocity(id), Vec3A::new(1.0, 0.0, 0.0));
}

#[test]
fn buoyancy_pushes_up_by_the_displaced_fluid() {
    let mut ctx = Ctx::default();
    let id = cube(&mut ctx, 0.0);
    let body = ctx.body(id);
    let v = body.submerged_volume(surface(0.0), Vec3A::Y);
    assert_approx(v.total_volume, 8.0, 1.0e-5);
    assert_approx(v.submerged_volume, 4.0, 1.0e-5);
    assert_vec_approx(v.center_of_buoyancy, Vec3A::new(0.0, -0.5, 0.0), 1.0e-6);

    // Fluid twice as dense as the cube, half of it submerged: exactly cancels gravity.
    assert!(ctx.body_mut(id).apply_buoyancy_impulse(
        surface(0.0),
        Vec3A::Y,
        2.0,
        0.5,
        0.05,
        Vec3A::ZERO,
        GRAVITY,
        DT
    ));
    assert_vec_approx(ctx.velocity(id), Vec3A::new(0.0, 9.81 * DT, 0.0), 1.0e-5);
    assert_vec_approx(ctx.body(id).angular_velocity(), Vec3A::ZERO, 1.0e-6);
}

#[test]
fn drag_follows_the_quadratic_law_and_the_submerged_fraction() {
    let mut ctx = Ctx::default();
    let id = cube(&mut ctx, 0.0);
    let volume = ctx.body(id).submerged_volume(surface(0.0), Vec3A::Y);
    let body = ctx.body_mut(id);
    body.set_linear_velocity(Vec3A::new(0.0, -1.0, 0.0));
    body.set_angular_velocity(Vec3A::new(0.0, 1.0, 0.0));
    // Fluid density 2000, a face of 4 m^2: linear drag 0.5 * 2000 * 0.5 * 4 * 1^2 = 2000 N.
    // Angular drag 0.05 * 1/2 * 2^2 * 8000 = 800 N m against an inertia of 8000 * 8 / 12.
    assert!(body.apply_buoyancy_impulse_with_volume(
        &volume,
        2.0,
        0.5,
        0.05,
        Vec3A::ZERO,
        GRAVITY,
        DT
    ));
    assert_vec_approx(
        body.linear_velocity(),
        Vec3A::new(0.0, -1.0 + (9.81 + 0.25) * DT, 0.0),
        1.0e-5,
    );
    assert_vec_approx(
        body.angular_velocity(),
        Vec3A::new(0.0, 1.0 - 0.15 * DT, 0.0),
        1.0e-5,
    );

    // Drag is clamped so it can never reverse the motion.
    body.set_linear_velocity(Vec3A::new(0.0, 0.0, -0.01));
    body.set_angular_velocity(Vec3A::ZERO);
    assert!(body.apply_buoyancy_impulse_with_volume(
        &volume,
        2.0,
        1.0e6,
        0.0,
        Vec3A::new(0.0, 0.0, 100.0),
        Vec3A::ZERO,
        DT
    ));
    assert_vec_approx(body.linear_velocity(), Vec3A::new(0.0, 0.0, 0.0), 1.0e-6);
}

#[test]
fn applying_buoyancy_wakes_the_body() {
    let mut ctx = Ctx::default();
    let id = cube(&mut ctx, 0.0);
    ctx.w.deactivate_body(id);
    assert!(!ctx.body(id).is_active());
    assert!(ctx.w.apply_buoyancy_impulse(
        id,
        surface(0.0),
        Vec3A::Y,
        2.0,
        0.5,
        0.05,
        Vec3A::ZERO,
        GRAVITY,
        DT
    ));
    assert!(ctx.body(id).is_active());
}

/// Steps the world, applying buoyancy to every body below the surface first (as the water
/// samples do).
fn simulate_in_water(ctx: &mut Ctx, ids: &[(BodyId, f32, f32, f32)], seconds: f32, level: f32) {
    ctx.simulate_with(seconds, |w: &mut PhysicsWorld| {
        for &(id, buoyancy, linear_drag, angular_drag) in ids {
            w.apply_buoyancy_impulse(
                id,
                surface(level),
                Vec3A::Y,
                buoyancy,
                linear_drag,
                angular_drag,
                Vec3A::ZERO,
                GRAVITY,
                DT,
            );
        }
    });
}

fn submerged_fraction(ctx: &Ctx, id: BodyId, level: f32) -> f32 {
    let v = ctx.body(id).submerged_volume(surface(level), Vec3A::Y);
    v.submerged_volume / v.total_volume
}

#[test]
fn bodies_float_at_the_draft_their_buoyancy_gives_and_come_to_rest() {
    let mut ctx = Ctx::default();
    let shapes: [ShapeRef; 3] = [
        Arc::new(BoxShape::new(Vec3A::new(1.0, 0.5, 1.5), 0.05)),
        Arc::new(SphereShape::new(0.8)),
        ConvexHullShapeSettings::new(vec![
            Vec3A::new(-2.0, 0.0, -2.0),
            Vec3A::new(0.0, 0.0, 2.0),
            Vec3A::new(2.0, 0.0, -2.0),
            Vec3A::new(0.0, -2.0, 0.0),
        ])
        .create()
        .unwrap(),
    ];
    let mut bodies = Vec::new();
    for (i, shape) in shapes.iter().enumerate() {
        for (j, buoyancy) in [1.25f32, 2.0, 4.0].into_iter().enumerate() {
            let mut s = BodyCreationSettings::new(
                shape.clone(),
                to_rvec3(Vec3A::new(6.0 * i as f32, 2.0, 6.0 * j as f32)),
                Quat::IDENTITY,
                MotionType::Dynamic,
                layers::MOVING,
            );
            s.allow_sleeping = false;
            // Water also slows the body down linearly, which settles the bobbing.
            s.linear_damping = 0.5;
            s.angular_damping = 0.5;
            let id = ctx.create_body(&s, Activation::Activate);
            bodies.push((id, buoyancy, 0.5, 0.05));
        }
    }
    simulate_in_water(&mut ctx, &bodies, 30.0, 0.0);
    for &(id, buoyancy, _, _) in &bodies {
        // Floating means the displaced fluid weighs as much as the body.
        assert_approx(submerged_fraction(&ctx, id, 0.0), 1.0 / buoyancy, 0.01);
        assert!(ctx.velocity(id).length() < 5.0e-3, "{:?}", ctx.velocity(id));
        assert!(ctx.body(id).angular_velocity().length() < 5.0e-3);
    }
}

#[test]
fn a_body_denser_than_the_fluid_sinks() {
    let mut ctx = Ctx::default();
    ctx.create_floor();
    let id = cube(&mut ctx, 5.0);
    simulate_in_water(&mut ctx, &[(id, 0.8, 0.3, 0.05)], 10.0, 10.0);
    // It rests on the floor (within the penetration slop).
    assert_approx(ctx.position(id).y, 1.0, 0.025);
}

/// The boat of the water samples: a tapered hull with a pointed bow and its center of mass
/// lowered to the keel.
fn boat_shape() -> ShapeRef {
    let (half_length, top, bottom, bow, half_height) = (4.0, 1.5, 1.2, 2.0, 0.75);
    let hull = ConvexHullShapeSettings::new(vec![
        Vec3A::new(-top, half_height, -half_length),
        Vec3A::new(top, half_height, -half_length),
        Vec3A::new(-top, half_height, half_length),
        Vec3A::new(top, half_height, half_length),
        Vec3A::new(-bottom, -half_height, -half_length),
        Vec3A::new(bottom, -half_height, -half_length),
        Vec3A::new(-bottom, -half_height, half_length),
        Vec3A::new(bottom, -half_height, half_length),
        Vec3A::new(0.0, half_height, half_length + bow),
    ]);
    OffsetCenterOfMassShapeSettings::new(Vec3A::new(0.0, -half_height, 0.0), hull)
        .create()
        .unwrap()
}

#[test]
fn a_boat_rights_itself_and_barrels_float() {
    let mut ctx = Ctx::default();
    let level = 5.0;
    let mut s = BodyCreationSettings::new(
        boat_shape(),
        to_rvec3(Vec3A::new(0.0, level + 2.0, 0.0)),
        Quat::from_axis_angle(glam::Vec3::Z, 20.0f32.to_radians()),
        MotionType::Dynamic,
        layers::MOVING,
    );
    s.override_mass_properties = OverrideMassProperties::CalculateInertia;
    s.mass_properties_override.mass = 1000.0;
    s.allow_sleeping = false;
    let boat = ctx.create_body(&s, Activation::Activate);
    let mut bodies = vec![(boat, 3.0, 0.5, 0.7)];
    let mut barrel = BodyCreationSettings::new(
        Arc::new(CylinderShape::new(1.0, 0.7, 0.05)),
        RVec3::ZERO,
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
    );
    barrel.override_mass_properties = OverrideMassProperties::CalculateInertia;
    barrel.mass_properties_override.mass = 50.0;
    barrel.allow_sleeping = false;
    // Light barrels bob for a long time on quadratic drag alone.
    barrel.linear_damping = 0.5;
    for i in 0..4 {
        barrel.position = to_rvec3(Vec3A::new(-6.0 + i as f32 * 4.0, level + 2.0, 10.0));
        bodies.push((
            ctx.create_body(&barrel, Activation::Activate),
            1.5,
            0.5,
            0.1,
        ));
    }

    simulate_in_water(&mut ctx, &bodies, 30.0, level);

    let up = ctx.body(boat).rotation() * Vec3A::Y;
    assert!(up.y > 2.0f32.to_radians().cos(), "boat still lists: {up}");
    assert_approx(submerged_fraction(&ctx, boat, level), 1.0 / 3.0, 0.01);
    for &(id, buoyancy, _, _) in &bodies[1..] {
        assert_approx(submerged_fraction(&ctx, id, level), 1.0 / buoyancy, 0.01);
        assert!(ctx.velocity(id).length() < 1.0e-2);
    }
    let boat_y = to_vec3a(ctx.body(boat).center_of_mass_position()).y;
    assert!(boat_y < level && boat_y > level - 1.5);
}

#[test]
fn submerged_volumes_match_reference_values() {
    use crate::geometry::Plane;
    use crate::math::Affine3A;
    use crate::shape::StaticCompoundShapeSettings;
    let t = Affine3A::from_rotation_translation(
        Quat::from_axis_angle(glam::Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7),
        [0.3, 0.2, -0.1].into(),
    );
    let surface = Plane::from_point_and_normal(
        Vec3A::new(0.0, 0.1, 0.0),
        Vec3A::new(0.1, 1.0, 0.2).normalize(),
    );
    let tetrahedron = ConvexHullShapeSettings::new(vec![
        Vec3A::new(-2.0, 0.0, -2.0),
        Vec3A::new(0.0, 0.0, 2.0),
        Vec3A::new(2.0, 0.0, -2.0),
        Vec3A::new(0.0, -2.0, 0.0),
    ])
    .create()
    .unwrap();
    let mut compound = StaticCompoundShapeSettings::new();
    compound.add_shape(
        Vec3A::new(2.0, 0.0, 0.0),
        Quat::IDENTITY,
        Arc::new(SphereShape::new(2.0)) as ShapeRef,
        0,
    );
    compound.add_shape(
        Vec3A::new(-1.0, 0.0, 0.0),
        Quat::from_axis_angle(glam::Vec3::Z, 0.3),
        Arc::new(BoxShape::new(Vec3A::new(1.0, 0.5, 0.7), 0.05)) as ShapeRef,
        0,
    );
    let offset = OffsetCenterOfMassShapeSettings::new(
        Vec3A::new(-1.0, 0.2, 0.0),
        Arc::new(BoxShape::new(Vec3A::new(2.0, 0.25, 0.25), 0.05)) as ShapeRef,
    );
    // (shape, scale, total, submerged, center of buoyancy) from a build of the reference engine.
    let cases: [(ShapeRef, Vec3A, f32, f32, [f32; 3]); 7] = [
        (
            tetrahedron.clone(),
            Vec3A::ONE,
            5.333333,
            2.27118,
            [0.01746775, -0.2246031, -0.158354],
        ),
        (
            tetrahedron,
            Vec3A::new(-1.0, 1.5, 2.0),
            16.0,
            6.945391,
            [0.06844696, -0.2994665, -0.4033293],
        ),
        (
            Arc::new(SphereShape::new(1.3)),
            Vec3A::ONE,
            9.202771,
            4.032734,
            [0.2464541, -0.3354587, -0.2070917],
        ),
        (
            Arc::new(BoxShape::new(Vec3A::new(1.0, 0.5, 1.5), 0.05)),
            Vec3A::ONE,
            6.0,
            2.435527,
            [-0.07855995, -0.1571664, -0.224609],
        ),
        (
            Arc::new(CylinderShape::new(1.0, 0.7, 0.05)),
            Vec3A::ONE,
            3.92,
            1.702821,
            [0.4375037, -0.2997973, -0.2352452],
        ),
        (
            compound.create().unwrap(),
            Vec3A::ONE,
            36.31032,
            16.60426,
            [0.01358048, -0.6692034, -0.1629256],
        ),
        (
            offset.create().unwrap(),
            Vec3A::ONE,
            1.0,
            0.2753148,
            [0.07334857, -0.224781, -0.04092163],
        ),
    ];
    for (shape, scale, total, submerged, center) in cases {
        let v = shape.submerged_volume(&t, scale, &surface);
        assert_approx(v.total_volume, total, 1.0e-5 * total);
        assert_approx(v.submerged_volume, submerged, 1.0e-5 * total);
        assert_vec_approx(v.center_of_buoyancy, Vec3A::from(center), 1.0e-5);
    }
}

#[test]
fn a_tumbling_box_in_a_current_follows_the_reference_trajectory() {
    let mut ctx = Ctx::default();
    let mut s = BodyCreationSettings::new(
        Arc::new(BoxShape::new(Vec3A::new(1.0, 0.5, 1.5), 0.05)),
        to_rvec3(Vec3A::new(0.0, 2.0, 0.0)),
        Quat::from_axis_angle(glam::Vec3::Z, 0.3),
        MotionType::Dynamic,
        layers::MOVING,
    );
    s.allow_sleeping = false;
    let id = ctx.create_body(&s, Activation::Activate);
    // Center of mass and rotation every 30 steps, from a build of the reference engine.
    let expected: [([f32; 3], [f32; 4]); 4] = [
        ([0.0, 0.7440701, 0.0], [0.0, 0.0, 0.1494381, 0.9887711]),
        (
            [0.2332334, -2.166391, 0.07345154],
            [-0.004584995, 0.006041695, -0.5476894, 0.8366475],
        ),
        (
            [0.4954169, 0.1190249, 0.1721621],
            [-0.007080602, 0.008303256, -0.8328969, 0.5533205],
        ),
        (
            [0.8958848, -0.7922009, 0.2809441],
            [-0.01161929, -0.01037999, -0.758674, -0.6512841],
        ),
    ];
    let mut checks = expected.iter();
    for step in 1..=300 {
        ctx.w.apply_buoyancy_impulse(
            id,
            surface(0.0),
            Vec3A::Y,
            1.25,
            0.5,
            0.05,
            Vec3A::new(0.2, 0.0, 0.1),
            GRAVITY,
            DT,
        );
        ctx.simulate_single_step();
        if [30, 120, 210, 300].contains(&step) {
            let (position, rotation) = checks.next().unwrap();
            let body = ctx.body(id);
            assert_vec_approx(
                to_vec3a(body.center_of_mass_position()),
                Vec3A::from(*position),
                1.0e-4,
            );
            assert!(
                body.rotation()
                    .abs_diff_eq(Quat::from_array(*rotation), 1.0e-4)
            );
        }
    }
}

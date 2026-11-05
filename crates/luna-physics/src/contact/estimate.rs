//! Predicts the outcome of a collision from its manifold, e.g. to scale an impact sound.

use crate::body::{Body, MotionType};
use crate::contact::constraint::{
    AngularFrictionPart, AxisPart, DYNAMIC, Velocities, clamp_friction,
};
use crate::contact::{ContactManifold, ContactSettings};
use crate::math::{Mat3A, StaticArray, Vec3A, normalized_perpendicular, to_vec3a};

/// Velocities and impulses predicted by [`estimate_collision_response`].
#[derive(Clone, Copy, Debug, Default)]
pub struct CollisionEstimationResult {
    pub linear_velocity1: Vec3A,
    pub angular_velocity1: Vec3A,
    pub linear_velocity2: Vec3A,
    pub angular_velocity2: Vec3A,
    /// Where friction acts, relative to the manifold's base offset.
    pub friction_point: Vec3A,
    /// Linear friction impulse (kg m/s).
    pub friction_impulse: Vec3A,
    /// Friction impulse around the normal (kg m^2/s).
    pub angular_friction_impulse: f32,
    /// Normal impulse per contact point (kg m/s).
    pub contact_impulses: StaticArray<f32, 64>,
}

/// Estimates the impulses and resulting velocities of two bodies colliding through `manifold`,
/// ignoring any other contact. With `num_iterations == 1` no friction is computed.
/// Defaults: `min_velocity_for_restitution = 1`, `num_iterations = 10`.
pub fn estimate_collision_response(
    body1: &Body,
    body2: &Body,
    manifold: &ContactManifold,
    settings: &ContactSettings,
    min_velocity_for_restitution: f32,
    num_iterations: u32,
) -> CollisionEstimationResult {
    let num_points = manifold.relative_contact_points_on1.len();
    debug_assert_eq!(num_points, manifold.relative_contact_points_on2.len());
    let normal = manifold.world_space_normal;
    let tangent1 = normalized_perpendicular(normal);
    let tangent2 = normal.cross(tangent1);

    let mut v = Velocities {
        linear1: body1.linear_velocity(),
        angular1: body1.angular_velocity(),
        linear2: body2.linear_velocity(),
        angular2: body2.angular_velocity(),
    };
    let mut result = CollisionEstimationResult::default();
    let finish = |v: &Velocities, mut r: CollisionEstimationResult| {
        r.linear_velocity1 = v.linear1;
        r.angular_velocity1 = v.angular1;
        r.linear_velocity2 = v.linear2;
        r.angular_velocity2 = v.angular2;
        r
    };
    if settings.is_sensor {
        result.contact_impulses.resize(num_points);
        return finish(&v, result);
    }

    let mass = |body: &Body, mass_scale: f32, inertia_scale: f32| {
        if body.motion_type() == MotionType::Dynamic {
            let mp = body.motion_properties().unwrap();
            (
                mass_scale * mp.inverse_mass(),
                inertia_scale * body.inverse_inertia(),
            )
        } else {
            (0.0, Mat3A::ZERO)
        }
    };
    let (inv_m1, inv_i1) = mass(body1, settings.inv_mass_scale1, settings.inv_inertia_scale1);
    let (inv_m2, inv_i2) = mass(body2, settings.inv_mass_scale2, settings.inv_inertia_scale2);

    let com1 = to_vec3a(body1.center_of_mass_position() - manifold.base_offset);
    let com2 = to_vec3a(body2.center_of_mass_position() - manifold.base_offset);

    const D: u8 = DYNAMIC;
    let mut contacts = [AxisPart::default(); 64];
    let (mut friction_point1, mut friction_point2) = (Vec3A::ZERO, Vec3A::ZERO);
    for (c, contact) in contacts.iter_mut().enumerate().take(num_points) {
        let p1 = manifold.relative_contact_points_on1[c];
        let p2 = manifold.relative_contact_points_on2[c];
        friction_point1 += p1;
        friction_point2 += p2;
        let (r1, r2) = (p1 - com1, p2 - com2);
        let mut bias = 0.0;
        if settings.combined_restitution > 0.0 {
            let relative_velocity =
                v.linear2 + v.angular2.cross(r2) - v.linear1 - v.angular1.cross(r1);
            let normal_velocity = relative_velocity.dot(normal);
            if normal_velocity < -min_velocity_for_restitution {
                bias = settings.combined_restitution * normal_velocity;
            }
        }
        contact.calculate::<D, D>(inv_m1, &inv_i1, r1, inv_m2, &inv_i2, r2, normal, bias);
    }

    friction_point1 /= num_points as f32;
    friction_point2 /= num_points as f32;
    let mut distance_to_friction_center = [0.0f32; 64];
    for (c, d) in distance_to_friction_center
        .iter_mut()
        .enumerate()
        .take(num_points)
    {
        let delta = manifold.relative_contact_points_on1[c] - friction_point1;
        *d = (delta - delta.dot(normal) * normal).length();
    }
    result.friction_point = 0.5 * (friction_point1 + friction_point2);

    let (mut friction1, mut friction2) = (AxisPart::default(), AxisPart::default());
    let mut angular_friction = AngularFrictionPart::default();
    let has_friction = settings.combined_friction > 0.0;
    if has_friction {
        let (r1, r2) = (friction_point1 - com1, friction_point2 - com2);
        let surface_velocity = settings.relative_linear_surface_velocity
            + settings.relative_angular_surface_velocity.cross(r1);
        friction1.calculate::<D, D>(
            inv_m1,
            &inv_i1,
            r1,
            inv_m2,
            &inv_i2,
            r2,
            tangent1,
            tangent1.dot(surface_velocity),
        );
        friction2.calculate::<D, D>(
            inv_m1,
            &inv_i1,
            r1,
            inv_m2,
            &inv_i2,
            r2,
            tangent2,
            tangent2.dot(surface_velocity),
        );
        if num_points > 1 {
            angular_friction.calculate::<D, D>(
                &inv_i1,
                &inv_i2,
                normal,
                settings.relative_angular_surface_velocity.dot(normal),
            );
        }
    }

    // A single frictionless point is solved exactly in one iteration.
    let iterations = if !has_friction && num_points == 1 {
        1
    } else {
        num_iterations
    };
    for _ in 0..iterations {
        if has_friction {
            let (mut max_linear, mut max_angular) = (0.0, 0.0);
            for c in 0..num_points {
                let lambda = contacts[c].total_lambda();
                max_linear += lambda;
                max_angular += distance_to_friction_center[c] * lambda;
            }
            max_linear *= settings.combined_friction;
            max_angular *= settings.combined_friction;

            let mut lambda1 = friction1.solve_total_lambda::<D, D>(&v, tangent1);
            let mut lambda2 = friction2.solve_total_lambda::<D, D>(&v, tangent2);
            clamp_friction(&mut lambda1, &mut lambda2, max_linear);
            friction1.apply_total_lambda::<D, D>(&mut v, inv_m1, inv_m2, tangent1, lambda1);
            friction2.apply_total_lambda::<D, D>(&mut v, inv_m1, inv_m2, tangent2, lambda2);
            if num_points > 1 {
                angular_friction.solve::<D, D>(&mut v, normal, -max_angular, max_angular);
            }
        }
        for contact in contacts.iter_mut().take(num_points) {
            contact.solve::<D, D>(&mut v, inv_m1, inv_m2, normal, 0.0, f32::MAX);
        }
    }

    result.contact_impulses = contacts[..num_points]
        .iter()
        .map(|c| c.total_lambda())
        .collect();
    result.friction_impulse =
        friction1.total_lambda() * tangent1 + friction2.total_lambda() * tangent2;
    result.angular_friction_impulse = angular_friction.total_lambda();
    finish(&v, result)
}

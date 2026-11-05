//! What contacts, the broadphase and ragdolls draw.

use super::*;
use crate::body::BodyCreationSettings;
use crate::constraints::HingeConstraintSettings;
use crate::math::to_rvec3;
use crate::ragdoll::{RagdollPart, RagdollSettings};
use crate::skeleton::Skeleton;

#[test]
fn contacts_of_the_last_step_are_drawn_where_a_box_touches_the_floor() {
    let mut c = Ctx::default();
    c.create_floor();
    c.create_box(
        Vec3A::new(0.0, 0.5, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
        Vec3A::splat(0.5),
    );
    for _ in 0..10 {
        c.simulate_single_step();
    }
    let mut r = simple();
    c.w.draw_contact_manifolds(&mut r);
    let lines = &r.backend.lines;
    // Four points, each a marker on both bodies (3 lines each) and an outline arrow (3 lines),
    // then the normal arrow and two tangents.
    assert_eq!(lines.len(), 4 * (3 + 3 + 3) + 3 + 2);
    let markers: Vec<_> = lines.iter().filter(|l| l.2 == Color::CYAN).collect();
    assert_eq!(markers.len(), 12);
    for m in markers {
        let center = (m.0 + m.1) * 0.5;
        // The box's bottom corners, on the floor.
        assert!(center.y.abs() < 0.02, "{center}");
        assert!((center.x.abs() - 0.5).abs() < 0.02 && (center.z.abs() - 0.5).abs() < 0.02);
    }
    let normal = lines.iter().find(|l| l.2 == Color::RED).unwrap();
    assert_vec_approx((normal.1 - normal.0).normalize(), Vec3A::Y, 1e-3);
}

#[test]
fn the_broadphase_draws_its_node_bounds_and_optionally_the_body_bounds() {
    let mut c = Ctx::default();
    for i in 0..10 {
        c.create_box(
            Vec3A::new(3.0 * i as f32, 0.0, 0.0),
            Quat::IDENTITY,
            MotionType::Dynamic,
            layers::MOVING,
            Vec3A::splat(0.5),
        );
    }
    c.w.optimize_broad_phase();
    let draw = |bodies| {
        let mut r = simple();
        c.w.draw_broad_phase(&mut r, bodies);
        r.backend.lines
    };
    let nodes = draw(false);
    let all = draw(true);
    assert!(!nodes.is_empty());
    // A wire box is 12 lines; every body adds one.
    assert_eq!(nodes.len() % 12, 0);
    assert_eq!(all.len() - nodes.len(), 10 * 12);
    // Every node box encloses the bodies in it: together they span all of them.
    let b = bounds_of(nodes.iter().flat_map(|l| [l.0, l.1]));
    assert!(b.min.x <= -0.5 + 1e-4 && b.max.x >= 27.5 - 1e-4);
}

#[test]
fn a_ragdoll_draws_only_its_own_bodies_and_constraints() {
    let mut c = Ctx::default();
    c.create_floor();
    let mut skeleton = Skeleton::new();
    skeleton.add_joint("root", None);
    skeleton.add_joint("child", Some(0));
    let shape: ShapeRef = Arc::new(BoxShape::new(Vec3A::splat(0.25), 0.05));
    let part = |x: f32| {
        BodyCreationSettings::new(
            shape.clone(),
            to_rvec3(Vec3A::new(x, 2.0, 0.0)),
            Quat::IDENTITY,
            MotionType::Dynamic,
            layers::MOVING,
        )
    };
    let pivot = to_rvec3(Vec3A::new(0.5, 2.0, 0.0));
    let hinge = HingeConstraintSettings {
        point1: pivot,
        point2: pivot,
        limits_min: -1.0,
        limits_max: 1.0,
        ..Default::default()
    };
    let mut settings = RagdollSettings::default();
    settings.skeleton = Arc::new(skeleton);
    settings.parts.push(RagdollPart {
        body: part(0.0),
        to_parent: None,
    });
    settings.parts.push(RagdollPart {
        body: part(1.0),
        to_parent: Some(hinge.into()),
    });
    settings.calculate_body_index_to_constraint_index();
    settings.calculate_constraint_index_to_body_idx_pair();
    let mut ragdoll = Arc::new(settings).create_ragdoll(0, 0, &mut c.w).unwrap();
    ragdoll.add_to_physics_system(&mut c.w, Activation::Activate);
    let mut r = simple();
    ragdoll.draw(&c.w, &only_shapes(), &mut r, true, true);
    // Two boxes, not the floor.
    let boxes: Vec<_> = r
        .backend
        .triangles
        .iter()
        .filter(|t| t.1 != Color::PURPLE * Color::WHITE)
        .collect();
    assert_eq!(boxes.len(), 24);
    // The hinge's limits: 2 rad of 64 segments per turn is 21 triangles.
    assert_eq!(r.backend.triangles.len() - boxes.len(), 21);
    assert!(
        r.backend
            .lines
            .iter()
            .any(|l| l.0 == to_vec3a(pivot) && l.2 == Color::RED)
    );
}

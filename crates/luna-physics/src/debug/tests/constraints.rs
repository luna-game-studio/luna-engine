//! What constraints draw.

use super::*;
use crate::body::BodyId;
use crate::constraints::{
    DistanceConstraintSettings, HingeConstraintSettings, PointConstraintSettings,
    SwingTwistConstraintSettings, SwingType,
};
use crate::math::to_rvec3;

fn body(c: &mut Ctx, p: Vec3A) -> BodyId {
    c.create_box(
        p,
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
        Vec3A::splat(0.5),
    )
}

#[test]
fn a_hinge_draws_its_limits_as_a_pie_around_the_hinge_axis() {
    let mut c = Ctx::default();
    let b = body(&mut c, Vec3A::new(0.0, 0.0, 0.0));
    let pivot = Vec3A::new(0.0, 2.0, 0.0);
    let s = HingeConstraintSettings {
        point1: to_rvec3(pivot),
        point2: to_rvec3(pivot),
        hinge_axis1: Vec3A::Z,
        hinge_axis2: Vec3A::Z,
        normal_axis1: Vec3A::X,
        normal_axis2: Vec3A::X,
        limits_min: -0.25 * PI,
        limits_max: 0.25 * PI,
        ..Default::default()
    };
    c.w.create_constraint(&s, BodyId::INVALID, b).unwrap();
    let mut r = simple();
    c.w.draw_constraint_limits(&mut r);
    // 64 segments per full turn: a quarter turn is 16 triangles.
    let tris = &r.backend.triangles;
    assert_eq!(tris.len(), 16);
    assert!(tris.iter().all(|t| t.1 == Color::PURPLE * Color::WHITE));
    for p in tris.iter().flat_map(|t| t.0) {
        let d = p - pivot;
        // In the plane of the hinge (normal Z), within the draw size of the pivot, and within
        // 45 degrees of the normal axis (X).
        assert!(d.z.abs() < 1e-5);
        assert!(d.length() <= 1.0 + 1e-5);
        if d.length() > 1e-3 {
            assert!(d.x / d.length() >= (0.25 * PI).cos() - 1e-4, "{d}");
        }
    }
    let h = 0.5f32.sqrt();
    let rim: Vec<_> = tris
        .iter()
        .flat_map(|t| t.0)
        .filter(|p| (*p - pivot).length() > 0.99)
        .collect();
    assert!(
        rim.iter()
            .any(|p| (*p - (pivot + Vec3A::new(h, h, 0.0))).length() < 1e-4)
    );
    assert!(
        rim.iter()
            .any(|p| (*p - (pivot + Vec3A::new(h, -h, 0.0))).length() < 1e-4)
    );

    // The constraint itself: a marker and the hinge axis for each body, and body 2's normal axis.
    let mut r = simple();
    c.w.draw_constraints(&mut r);
    assert_eq!(r.backend.lines.len(), 3 + 1 + 3 + 2);
    assert!(
        r.backend
            .lines
            .contains(&(pivot, pivot + Vec3A::Z, Color::RED))
    );
    assert!(
        r.backend
            .lines
            .contains(&(pivot, pivot + Vec3A::X, Color::WHITE))
    );
}

#[test]
fn a_distance_constraint_shows_its_length_and_where_it_is_stretched() {
    let mut c = Ctx::default();
    let a = body(&mut c, Vec3A::ZERO);
    let b = body(&mut c, Vec3A::new(3.0, 0.0, 0.0));
    let s = DistanceConstraintSettings {
        point1: to_rvec3(Vec3A::ZERO),
        point2: to_rvec3(Vec3A::new(3.0, 0.0, 0.0)),
        min_distance: 1.0,
        max_distance: 2.0,
        ..Default::default()
    };
    c.w.create_constraint(&s, a, b).unwrap();
    let mut r = simple();
    c.w.draw_constraints(&mut r);
    let l = &r.backend.lines;
    // Too long: green up to the max distance, red beyond, and two markers.
    assert_eq!(l.len(), 2 + 6);
    assert_eq!(l[0], (Vec3A::ZERO, Vec3A::new(2.0, 0.0, 0.0), Color::GREEN));
    assert_eq!(
        l[1],
        (
            Vec3A::new(2.0, 0.0, 0.0),
            Vec3A::new(3.0, 0.0, 0.0),
            Color::RED
        )
    );
    let text = (Vec3A::new(1.5, 0.0, 0.0), "3.00".to_owned(), Color::WHITE);
    assert_eq!(r.backend.texts, vec![text]);
}

#[test]
fn point_constraints_mark_both_anchors_and_reference_frames_show_both_spaces() {
    let mut c = Ctx::default();
    let a = body(&mut c, Vec3A::ZERO);
    let b = body(&mut c, Vec3A::new(1.0, 0.0, 0.0));
    let s = PointConstraintSettings {
        point1: to_rvec3(Vec3A::new(0.5, 0.0, 0.0)),
        point2: to_rvec3(Vec3A::new(0.5, 0.0, 0.0)),
        ..Default::default()
    };
    c.w.create_constraint(&s, a, b).unwrap();
    let mut r = simple();
    c.w.draw_constraints(&mut r);
    assert_eq!(r.backend.lines.len(), 6);
    let p = Vec3A::new(0.5, 0.0, 0.0);
    assert!(
        r.backend
            .lines
            .iter()
            .all(|l| ((l.0 + l.1) * 0.5 - p).length() < 1e-6)
    );
    let mut r = simple();
    c.w.draw_constraint_reference_frame(&mut r);
    assert_eq!(r.backend.lines.len(), 18);
    // Body 1's frame is drawn 1.1 times the draw size.
    let x_tip = p + Vec3A::new(1.1, 0.0, 0.0);
    assert!(
        r.backend
            .lines
            .iter()
            .any(|l| (l.1 - x_tip).length() < 1e-5)
    );
}

#[test]
fn swing_twist_limits_draw_the_swing_cone_and_the_twist_pie() {
    for swing_type in [SwingType::Cone, SwingType::Pyramid] {
        let mut c = Ctx::default();
        let a = body(&mut c, Vec3A::ZERO);
        let b = body(&mut c, Vec3A::new(1.0, 0.0, 0.0));
        let s = SwingTwistConstraintSettings {
            position1: to_rvec3(Vec3A::new(0.5, 0.0, 0.0)),
            position2: to_rvec3(Vec3A::new(0.5, 0.0, 0.0)),
            swing_type,
            normal_half_cone_angle: 0.3,
            plane_half_cone_angle: 0.5,
            twist_min_angle: -0.2,
            twist_max_angle: 0.2,
            ..Default::default()
        };
        c.w.create_constraint(&s, a, b).unwrap();
        let mut r = simple();
        c.w.draw_constraint_limits(&mut r);
        let tris = &r.backend.triangles;
        let green = Color::GREEN * Color::WHITE;
        let cone: Vec<_> = tris.iter().filter(|t| t.1 == green).collect();
        assert_eq!(cone.len(), 64, "{swing_type:?}");
        // The cone opens along the twist axis (+X) from the anchor.
        for p in cone.iter().flat_map(|t| t.0) {
            assert!(p.x >= 0.5 - 1e-5);
        }
        // The twist pie spans 0.4 rad: ceil(64 * 0.4 / 2 pi) = 5 triangles.
        assert_eq!(tris.len() - cone.len(), 5);
        // Constraint frame and the current swing and twist.
        let mut r = simple();
        c.w.draw_constraints(&mut r);
        assert_eq!(r.backend.lines.len(), 9 + 2);
    }
}

#[test]
fn constraint_geometry_made_for_limits_is_cached_while_drawn_every_frame() {
    let mut c = Ctx::default();
    let a = body(&mut c, Vec3A::ZERO);
    let s = HingeConstraintSettings {
        limits_min: -1.0,
        limits_max: 1.0,
        ..Default::default()
    };
    c.w.create_constraint(&s, BodyId::INVALID, a).unwrap();
    let mut rec = DebugRendererRecorder::new(Vec::new());
    for _ in 0..3 {
        c.w.draw_constraint_limits(&mut rec);
        rec.end_frame();
        rec.next_frame();
    }
    assert_eq!(rec.geometry_cache().cached_geometries(), 1);
    let mut playback = DebugRendererPlayback::new();
    let mut r = simple();
    playback
        .parse(&mut r, &mut StreamReader::new(rec.stream()))
        .unwrap();
    assert_eq!(playback.num_frames(), 3);
    assert!((0..3).all(|i| playback.frame(i).geometries.len() == 1));
}

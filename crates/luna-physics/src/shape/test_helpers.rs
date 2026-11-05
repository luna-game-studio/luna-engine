//! Shared shape query checks: rays through two surface points, point containment.

use crate::collision::{
    AllHitCollector, BackFaceMode, CollidePointResult, DefaultShapeFilter, RayCast, RayCastResult,
    RayCastSettings,
};
use crate::math::Vec3A;
use crate::shape::{Shape, SubShapeIdCreator};
use crate::test_util::assert_approx;

const NO_HIT: f32 = f32::MAX;

/// Runs `check(ray, first_fraction, second_fraction)` for rays starting before, at and inside the
/// segment between two surface points `hit_a` and `hit_b` of a convex shape.
fn rays_through(hit_a: Vec3A, hit_b: Vec3A, check: &mut dyn FnMut(RayCast, f32, f32)) {
    let delta = hit_b - hit_a;
    let l1 = hit_a - 2.0 * delta;
    let l2 = hit_a - 0.1 * delta;
    let i1 = hit_a + 0.1 * delta;
    let i2 = hit_b - 0.1 * delta;
    let r1 = hit_b + 0.1 * delta;
    let r2 = hit_b + 2.0 * delta;

    // Ends before the surface.
    check(RayCast::new(l1, l2 - l1), NO_HIT, NO_HIT);
    // Zero length outside.
    check(RayCast::new(l2, Vec3A::ZERO), NO_HIT, NO_HIT);
    // Enters only.
    check(RayCast::new(l2, i1 - l2), 0.5, NO_HIT);
    // Enters and exits.
    check(RayCast::new(l2, r1 - l2), 0.1 / 1.2, 1.1 / 1.2);
    // Zero length inside.
    check(RayCast::new(i2, Vec3A::ZERO), 0.0, NO_HIT);
    // Starts inside and exits.
    check(RayCast::new(i2, r1 - i2), 0.0, 0.5);
    // Starts after the shape.
    check(RayCast::new(r1, r2 - l1), NO_HIT, NO_HIT);
}

fn both_directions(hit_a: Vec3A, hit_b: Vec3A, check: &mut dyn FnMut(RayCast, f32, f32)) {
    rays_through(hit_a, hit_b, check);
    rays_through(hit_b, hit_a, check);
}

fn collect(
    shape: &dyn Shape,
    ray: RayCast,
    back_faces: BackFaceMode,
    solid: bool,
) -> Vec<RayCastResult> {
    let mut settings = RayCastSettings::default();
    settings.set_back_face_mode(back_faces);
    settings.treat_convex_as_solid = solid;
    let mut collector = AllHitCollector::new();
    shape.cast_ray_with_collector(
        &ray,
        &settings,
        SubShapeIdCreator::new(),
        &mut collector,
        &DefaultShapeFilter,
    );
    collector.hits
}

/// Checks closest-hit and multi-hit ray casts (all back face / solid combinations) against a
/// shape for rays through surface points `hit_a` and `hit_b` (given in the shape's authoring space).
pub fn check_rays(shape: &dyn Shape, hit_a: Vec3A, hit_b: Vec3A) {
    let com = shape.center_of_mass();
    let to_com = |r: RayCast| RayCast::new(r.origin - com, r.direction);

    // Closest hit.
    both_directions(hit_a, hit_b, &mut |ray, f1, _| {
        let mut hit = RayCastResult::default();
        let found = shape.cast_ray(&to_com(ray), SubShapeIdCreator::new(), &mut hit);
        if f1 != NO_HIT {
            assert!(found, "expected hit for {ray:?}");
            assert_approx(hit.fraction, f1, 1.0e-5);
        } else {
            assert!(!found, "unexpected hit {} for {ray:?}", hit.fraction);
        }
    });

    // Solid, front faces only.
    both_directions(hit_a, hit_b, &mut |ray, f1, _| {
        let hits = collect(shape, to_com(ray), BackFaceMode::IgnoreBackFaces, true);
        if f1 != NO_HIT {
            assert_eq!(hits.len(), 1, "{ray:?}");
            assert_approx(hits[0].fraction, f1, 1.0e-5);
        } else {
            assert!(hits.is_empty(), "{ray:?}");
        }
    });

    // Solid, with back faces.
    both_directions(hit_a, hit_b, &mut |ray, f1, f2| {
        let hits = collect(shape, to_com(ray), BackFaceMode::CollideWithBackFaces, true);
        check_two(&hits, f1, f2, &ray);
    });

    // Hollow, front faces only: starting inside is not a hit.
    both_directions(hit_a, hit_b, &mut |ray, f1, _| {
        let hits = collect(shape, to_com(ray), BackFaceMode::IgnoreBackFaces, false);
        if f1 != 0.0 && f1 != NO_HIT {
            assert_eq!(hits.len(), 1, "{ray:?}");
            assert_approx(hits[0].fraction, f1, 1.0e-5);
        } else {
            assert!(hits.is_empty(), "{ray:?}");
        }
    });

    // Hollow, with back faces: starting inside only reports the exit.
    both_directions(hit_a, hit_b, &mut |ray, f1, f2| {
        let hits = collect(
            shape,
            to_com(ray),
            BackFaceMode::CollideWithBackFaces,
            false,
        );
        let (f1, f2) = if f1 == 0.0 { (f2, NO_HIT) } else { (f1, f2) };
        check_two(&hits, f1, f2, &ray);
    });
}

fn check_two(hits: &[RayCastResult], f1: f32, f2: f32, ray: &RayCast) {
    if f1 != NO_HIT {
        assert!(!hits.is_empty(), "{ray:?}");
        assert_approx(hits[0].fraction, f1, 1.0e-5);
    } else {
        assert!(hits.is_empty(), "{ray:?}");
    }
    if f2 != NO_HIT {
        assert!(hits.len() >= 2, "{ray:?}");
        assert_approx(hits[1].fraction, f2, 1.0e-5);
    } else {
        assert!(hits.len() < 2, "{ray:?}");
    }
}

/// Asserts that a ray (in authoring space) misses the shape.
pub fn check_ray_miss(shape: &dyn Shape, origin: Vec3A, direction: Vec3A) {
    let mut hit = RayCastResult::default();
    let ray = RayCast::new(origin - shape.center_of_mass(), direction);
    assert!(!shape.cast_ray(&ray, SubShapeIdCreator::new(), &mut hit));
}

fn point_hits(shape: &dyn Shape, point: Vec3A) -> usize {
    let mut collector = AllHitCollector::<CollidePointResult>::new();
    shape.collide_point(
        point - shape.center_of_mass(),
        SubShapeIdCreator::new(),
        &mut collector,
        &DefaultShapeFilter,
    );
    collector.hits.len()
}

/// Asserts that `point` (authoring space) is inside the shape.
#[track_caller]
pub fn check_point_inside(shape: &dyn Shape, point: Vec3A) {
    assert_eq!(point_hits(shape, point), 1, "{point} should be inside");
}

/// Asserts that `point` (authoring space) is outside the shape.
#[track_caller]
pub fn check_point_outside(shape: &dyn Shape, point: Vec3A) {
    assert_eq!(point_hits(shape, point), 0, "{point} should be outside");
}

/// Directions towards the faces of a cube.
pub const CUBE_PROBES: [Vec3A; 6] = [
    Vec3A::NEG_X,
    Vec3A::X,
    Vec3A::NEG_Y,
    Vec3A::Y,
    Vec3A::NEG_Z,
    Vec3A::Z,
];

/// Zero plus the cube face directions.
pub const CUBE_AND_ZERO_PROBES: [Vec3A; 7] = [
    Vec3A::ZERO,
    Vec3A::NEG_X,
    Vec3A::X,
    Vec3A::NEG_Y,
    Vec3A::Y,
    Vec3A::NEG_Z,
    Vec3A::Z,
];

/// Directions in the XZ plane.
pub const XZ_PROBES: [Vec3A; 4] = [Vec3A::NEG_X, Vec3A::X, Vec3A::NEG_Z, Vec3A::Z];

/// Zero plus the XZ plane directions.
pub const XZ_AND_ZERO_PROBES: [Vec3A; 5] =
    [Vec3A::ZERO, Vec3A::NEG_X, Vec3A::X, Vec3A::NEG_Z, Vec3A::Z];

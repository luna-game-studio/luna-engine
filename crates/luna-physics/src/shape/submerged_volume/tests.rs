use super::*;
use crate::math::{PI, Quat};
use std::sync::Arc;

use crate::shape::{
    BoxShape, ConvexHullShape, ConvexHullShapeSettings, EmptyShape, OffsetCenterOfMassShape,
    PlaneShape, RotatedTranslatedShape, ScaledShape, Shape, ShapeRef, ShapeSettings, SphereShape,
    StaticCompoundShapeSettings, TriangleShape,
};
use crate::test_util::{assert_approx, assert_vec_approx};

fn plane(point: [f32; 3], normal: Vec3A) -> Plane {
    Plane::from_point_and_normal(Vec3A::from(point), normal)
}

#[test]
fn scaled_box_against_axis_aligned_surfaces() {
    let shape = BoxShape::new(Vec3A::new(1.0, 2.0, 3.0), 0.05);
    let scale = Vec3A::new(2.0, -3.0, 4.0);
    // Translated so the box rests on y = 0.
    let transform = Affine3A::from_translation([0.0, 6.0, 0.0].into());
    let full = 4.0 * 12.0 * 24.0;
    let (x, y, z) = (Vec3A::X, Vec3A::Y, Vec3A::Z);
    // (surface point, normal, submerged volume, center of buoyancy when submerged)
    let cases = [
        ([0.0, -0.001, 0.0], y, 0.0, None),
        ([0.0, 12.001, 0.0], y, full, Some([0.0, 6.0, 0.0])),
        ([0.0, 6.0, 0.0], y, 4.0 * 6.0 * 24.0, Some([0.0, 3.0, 0.0])),
        ([-4.0, 12.001, 0.0], -y, 0.0, None),
        ([0.0, -0.001, 0.0], -y, full, Some([0.0, 6.0, 0.0])),
        ([0.0, 6.0, 0.0], -y, 4.0 * 6.0 * 24.0, Some([0.0, 9.0, 0.0])),
        ([-2.001, 0.0, 0.0], x, 0.0, None),
        ([2.001, 0.0, 0.0], x, full, Some([0.0, 6.0, 0.0])),
        (
            [0.0, 0.0, 0.0],
            x,
            2.0 * 12.0 * 24.0,
            Some([-1.0, 6.0, 0.0]),
        ),
        ([2.001, 0.0, 0.0], -x, 0.0, None),
        ([-2.001, 0.0, 0.0], -x, full, Some([0.0, 6.0, 0.0])),
        (
            [0.0, 0.0, 0.0],
            -x,
            2.0 * 12.0 * 24.0,
            Some([1.0, 6.0, 0.0]),
        ),
        ([0.0, 0.0, -12.001], z, 0.0, None),
        ([0.0, 0.0, 12.001], z, full, Some([0.0, 6.0, 0.0])),
        (
            [0.0, 0.0, 0.0],
            z,
            4.0 * 12.0 * 12.0,
            Some([0.0, 6.0, -6.0]),
        ),
        ([0.0, 0.0, 12.001], -z, 0.0, None),
        ([0.0, 0.0, -12.001], -z, full, Some([0.0, 6.0, 0.0])),
        (
            [0.0, 0.0, 0.0],
            -z,
            4.0 * 12.0 * 12.0,
            Some([0.0, 6.0, 6.0]),
        ),
    ];
    for (point, normal, submerged, center) in cases {
        let v = shape.submerged_volume(&transform, scale, &plane(point, normal));
        assert_approx(v.total_volume, full, 1.0e-6);
        assert_approx(v.submerged_volume, submerged, 1.0e-6);
        if let Some(c) = center {
            assert_vec_approx(v.center_of_buoyancy, Vec3A::from(c), 1.0e-6);
        }
    }
}

fn box_points(h: Vec3A) -> Vec<Vec3A> {
    (0..8)
        .map(|i| {
            h * Vec3A::new(
                if i & 1 != 0 { 1.0 } else { -1.0 },
                if i & 2 != 0 { 1.0 } else { -1.0 },
                if i & 4 != 0 { 1.0 } else { -1.0 },
            )
        })
        .collect()
}

#[test]
fn convex_hull_of_a_box_matches_the_box() {
    let half_extent = Vec3A::new(1.0, 2.0, 3.0);
    let hull = ConvexHullShape::new(&ConvexHullShapeSettings::with_convex_radius(
        box_points(half_extent),
        0.0,
    ))
    .unwrap();
    let shape = BoxShape::new(half_extent, 0.0);
    let transform = Affine3A::from_rotation_translation(
        Quat::from_axis_angle(glam::Vec3::Z, 0.1 * PI),
        [0.0, 1.0, 0.0].into(),
    );
    for scale in [
        Vec3A::ONE,
        Vec3A::new(2.0, 3.0, 0.5),
        Vec3A::new(-2.0, 3.0, 0.5),
    ] {
        for height in [-10.0, 0.0, 1.0, 2.0, 10.0] {
            let surface = plane([0.0, height, 0.0], Vec3A::Y);
            let h = hull.submerged_volume(&transform, scale, &surface);
            let b = shape.submerged_volume(&transform, scale, &surface);
            assert_approx(h.total_volume, b.total_volume, 1.0e-5 * b.total_volume);
            assert_approx(
                h.submerged_volume,
                b.submerged_volume,
                1.0e-5 * b.total_volume,
            );
            if b.submerged_volume > 0.0 {
                assert_vec_approx(h.center_of_buoyancy, b.center_of_buoyancy, 1.0e-3);
            }
        }
    }
}

#[test]
fn convex_hull_uses_its_own_faces() {
    // An octahedron cut through its middle: a square pyramid of volume 2/3 below, whose center
    // lies a quarter of its height under the cut.
    let points = [
        Vec3A::X,
        -Vec3A::X,
        Vec3A::Y,
        -Vec3A::Y,
        Vec3A::Z,
        -Vec3A::Z,
    ];
    let hull = ConvexHullShape::new(&ConvexHullShapeSettings::with_convex_radius(
        points.to_vec(),
        0.0,
    ))
    .unwrap();
    let v = hull.submerged_volume(&Affine3A::IDENTITY, Vec3A::ONE, &plane([0.0; 3], Vec3A::Y));
    assert_approx(v.total_volume, 4.0 / 3.0, 1.0e-6);
    assert_approx(v.submerged_volume, 2.0 / 3.0, 1.0e-6);
    assert_vec_approx(v.center_of_buoyancy, Vec3A::new(0.0, -0.25, 0.0), 1.0e-6);

    // Mirrored (inside out) and fully submerged.
    let v = hull.submerged_volume(
        &Affine3A::IDENTITY,
        Vec3A::new(-2.0, 1.0, 1.0),
        &plane([0.0, 2.0, 0.0], Vec3A::Y),
    );
    assert_approx(v.submerged_volume, 8.0 / 3.0, 1.0e-6);
    assert_eq!(v.center_of_buoyancy, Vec3A::ZERO);
    // Mirrored and cut: the winding is flipped so the volume stays positive.
    let v = hull.submerged_volume(
        &Affine3A::IDENTITY,
        Vec3A::new(-2.0, 1.0, 1.0),
        &plane([0.0; 3], Vec3A::Y),
    );
    assert_approx(v.submerged_volume, 4.0 / 3.0, 1.0e-6);
}

#[test]
fn sphere_is_a_spherical_cap() {
    let sphere = SphereShape::new(1.0);
    let at = Affine3A::from_translation([0.0, 3.0, 0.0].into());
    let scale = Vec3A::splat(2.0);
    let full = 4.0 / 3.0 * PI * 8.0;
    let v = sphere.submerged_volume(&at, scale, &plane([0.0, 3.0, 0.0], Vec3A::Y));
    assert_approx(v.total_volume, full, 1.0e-5);
    assert_approx(v.submerged_volume, full / 2.0, 1.0e-5);
    assert_vec_approx(
        v.center_of_buoyancy,
        Vec3A::new(0.0, 3.0 - 0.75, 0.0),
        1.0e-6,
    );
    let v = sphere.submerged_volume(&at, scale, &plane([0.0, 5.0, 0.0], Vec3A::Y));
    assert_approx(v.submerged_volume, full, 1.0e-5);
    assert_eq!(v.center_of_buoyancy, Vec3A::new(0.0, 3.0, 0.0));
    let v = sphere.submerged_volume(&at, scale, &plane([0.0, 1.0, 0.0], Vec3A::Y));
    assert_eq!(v.submerged_volume, 0.0);
}

#[test]
fn compound_sums_its_children() {
    let mut settings = StaticCompoundShapeSettings::new();
    let cube = Arc::new(BoxShape::new(Vec3A::ONE, 0.0)) as ShapeRef;
    settings.add_shape(Vec3A::new(0.0, -2.0, 0.0), Quat::IDENTITY, cube.clone(), 0);
    settings.add_shape(Vec3A::new(0.0, 2.0, 0.0), Quat::IDENTITY, cube, 0);
    let compound = settings.create().unwrap();
    // The compound is centered on its center of mass (the origin here).
    let v = compound.submerged_volume(
        &Affine3A::IDENTITY,
        Vec3A::new(1.0, 2.0, 1.0),
        &plane([0.0; 3], Vec3A::Y),
    );
    assert_approx(v.total_volume, 32.0, 1.0e-5);
    assert_approx(v.submerged_volume, 16.0, 1.0e-5);
    assert_vec_approx(v.center_of_buoyancy, Vec3A::new(0.0, -4.0, 0.0), 1.0e-5);
}

#[test]
fn decorators_pass_their_transform_and_scale_on() {
    let cube: ShapeRef = Arc::new(BoxShape::new(Vec3A::new(1.0, 2.0, 3.0), 0.0));
    let surface = plane([0.0, 0.5, 0.0], Vec3A::Y);

    // Turned a quarter around z the box is 1 high, so 3/4 of it is below y = 0.5.
    let rotated = RotatedTranslatedShape::new(
        Vec3A::ZERO,
        Quat::from_axis_angle(glam::Vec3::Z, 0.5 * PI),
        cube.clone(),
    );
    let v = rotated.submerged_volume(&Affine3A::IDENTITY, Vec3A::ONE, &surface);
    assert_approx(v.total_volume, 48.0, 1.0e-4);
    assert_approx(v.submerged_volume, 36.0, 1.0e-4);
    assert_vec_approx(v.center_of_buoyancy, Vec3A::new(0.0, -0.25, 0.0), 1.0e-5);

    let scaled = ScaledShape::new(cube.clone(), Vec3A::new(1.0, 0.25, 1.0));
    let v = scaled.submerged_volume(&Affine3A::IDENTITY, Vec3A::ONE, &surface);
    assert_approx(v.total_volume, 12.0, 1.0e-5);
    assert_approx(v.submerged_volume, 12.0, 1.0e-5);

    // Moving the center of mass up by 1 puts the box 1 below the center of mass.
    let offset = OffsetCenterOfMassShape::new(cube, Vec3A::new(0.0, 1.0, 0.0));
    let v = offset.submerged_volume(
        &Affine3A::IDENTITY,
        Vec3A::ONE,
        &plane([0.0, -1.0, 0.0], Vec3A::Y),
    );
    assert_approx(v.submerged_volume, 24.0, 1.0e-5);
    assert_vec_approx(v.center_of_buoyancy, Vec3A::new(0.0, -2.0, 0.0), 1.0e-5);
}

#[test]
fn shapes_without_volume_report_nothing() {
    let below = plane([0.0, 100.0, 0.0], Vec3A::Y);
    let triangle = TriangleShape::new(Vec3A::ZERO, Vec3A::X, Vec3A::Z, 0.0);
    let empty = EmptyShape::new(Vec3A::ZERO);
    let ground = PlaneShape::new(Plane::new(Vec3A::Y, 0.0), 10.0);
    for shape in [&triangle as &dyn Shape, &empty, &ground] {
        let v = shape.submerged_volume(&Affine3A::IDENTITY, Vec3A::ONE, &below);
        assert_eq!(v, SubmergedVolume::default());
    }
}

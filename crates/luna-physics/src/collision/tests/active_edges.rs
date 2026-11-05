//! Ghost collisions: a probe touching internal edges of a flat triangle surface gets the face
//! normal when only active edges collide, and the edge normal when all edges do.

use std::sync::Arc;

use super::*;
use crate::collision::{
    ActiveEdgeMode, ShapeCast, ShapeCastResult, ShapeCastSettings, cast_shape_vs_shape_local_space,
};
use crate::geometry::Triangle;
use crate::math::is_close;
use crate::shape::{
    CapsuleShape, HeightFieldShapeSettings, MeshShapeSettings, ShapeRef, ShapeSettings, SphereShape,
};

const PROBE_OFFSET: f32 = 0.1;
const CAPSULE_RADIUS: f32 = 0.1;

/// Long enough that an active edge always pushes it out sideways rather than up.
fn probe() -> CapsuleShape {
    CapsuleShape::new(1.0, CAPSULE_RADIUS)
}

/// 7 x 7 flat quads around the origin; only the outer edges are active.
pub(crate) fn flat_mesh() -> ShapeRef {
    flat_mesh_settings().create().unwrap()
}

/// Settings of [`flat_mesh`].
pub(crate) fn flat_mesh_settings() -> MeshShapeSettings {
    let mut triangles = Vec::new();
    for z in 0..7 {
        for x in 0..7 {
            let (fx, fz) = (x as f32 - 3.5, z as f32 - 3.5);
            triangles.push(Triangle::new(
                [fx, 0.0, fz],
                [fx, 0.0, fz + 1.0],
                [fx + 1.0, 0.0, fz + 1.0],
            ));
            triangles.push(Triangle::new(
                [fx, 0.0, fz],
                [fx + 1.0, 0.0, fz + 1.0],
                [fx + 1.0, 0.0, fz],
            ));
        }
    }
    MeshShapeSettings::from_triangles(&triangles, Vec::new())
}

trait Hit {
    fn on2(&self) -> Vec3A;
    fn axis(&self) -> Vec3A;
}

impl Hit for CollideShapeResult {
    fn on2(&self) -> Vec3A {
        self.contact_point_on2
    }
    fn axis(&self) -> Vec3A {
        self.penetration_axis
    }
}

impl Hit for ShapeCastResult {
    fn on2(&self) -> Vec3A {
        self.contact_point_on2
    }
    fn axis(&self) -> Vec3A {
        self.penetration_axis
    }
}

#[track_caller]
fn check_match<R: Hit>(hits: &[R], expected: &[(Vec3A, Vec3A)], accuracy_sq: f32) {
    assert_eq!(hits.len(), expected.len());
    for &(position, axis) in expected {
        assert!(
            hits.iter().any(|h| is_close(h.on2(), position, accuracy_sq)
                && is_close(h.axis().normalize(), axis, accuracy_sq)),
            "no hit at {position} with axis {axis}"
        );
    }
}

#[track_caller]
fn check_collide(
    shape: &dyn Shape,
    scale: Vec3A,
    settings: &CollideShapeSettings,
    probe_position: Vec3A,
    expected: &[(Vec3A, Vec3A)],
) {
    let mut collector = AllHitCollector::new();
    collide_shape_vs_shape(
        &probe(),
        shape,
        Vec3A::ONE,
        scale,
        &translation(probe_position),
        &Affine3A::IDENTITY,
        SubShapeIdCreator::new(),
        SubShapeIdCreator::new(),
        settings,
        &mut collector,
        &DefaultShapeFilter,
    );
    check_match(&collector.hits, expected, 1.0e-8);
}

pub(super) fn check_collide_edges(shape: &dyn Shape, scale: Vec3A, active_only: bool) {
    let settings = CollideShapeSettings {
        active_edge_mode: if active_only {
            ActiveEdgeMode::CollideOnlyWithActive
        } else {
            ActiveEdgeMode::CollideWithAll
        },
        ..Default::default()
    };
    let y = PROBE_OFFSET;
    let pick = |inactive: Vec3A| if active_only { Vec3A::NEG_Y } else { inactive };

    // Outer edges are active.
    check_collide(
        shape,
        scale,
        &settings,
        v(-3.5, y, 0.0),
        &[(v(-3.5, 0.0, 0.0), Vec3A::X)],
    );
    check_collide(
        shape,
        scale,
        &settings,
        v(3.5, y, 0.0),
        &[(v(3.5, 0.0, 0.0), Vec3A::NEG_X)],
    );
    check_collide(
        shape,
        scale,
        &settings,
        v(0.0, y, -3.5),
        &[(v(0.0, 0.0, -3.5), Vec3A::Z)],
    );
    check_collide(
        shape,
        scale,
        &settings,
        v(0.0, y, 3.5),
        &[(v(0.0, 0.0, 3.5), Vec3A::NEG_Z)],
    );

    // Internal edges: one hit per triangle.
    check_collide(
        shape,
        scale,
        &settings,
        v(-2.5, y, 0.0),
        &[
            (v(-2.5, 0.0, 0.0), pick(Vec3A::NEG_X)),
            (v(-2.5, 0.0, 0.0), pick(Vec3A::X)),
        ],
    );
    check_collide(
        shape,
        scale,
        &settings,
        v(0.0, y, -2.5),
        &[
            (v(0.0, 0.0, -2.5), pick(Vec3A::NEG_Z)),
            (v(0.0, 0.0, -2.5), pick(Vec3A::NEG_Z)),
        ],
    );

    // An interior diagonal.
    check_collide(
        shape,
        scale,
        &settings,
        v(-3.0, y, 0.0),
        &[
            (
                v(-3.0, 0.0, 0.0),
                pick((scale * v(1.0, 0.0, -1.0)).normalize()),
            ),
            (
                v(-3.0, 0.0, 0.0),
                pick((scale * v(-1.0, 0.0, 1.0)).normalize()),
            ),
        ],
    );
}

#[track_caller]
fn check_cast(
    shape: &dyn Shape,
    scale: Vec3A,
    settings: &ShapeCastSettings,
    probe_position: Vec3A,
    direction: Vec3A,
    expected: &[(Vec3A, Vec3A)],
) {
    let capsule = probe();
    let cast = ShapeCast::new(&capsule, Vec3A::ONE, translation(probe_position), direction);
    let mut collector = AllHitCollector::new();
    cast_shape_vs_shape_local_space(
        &cast,
        settings,
        shape,
        scale,
        &DefaultShapeFilter,
        &Affine3A::IDENTITY,
        SubShapeIdCreator::new(),
        SubShapeIdCreator::new(),
        &mut collector,
    );
    check_match(&collector.hits, expected, 1.0e-6);
}

pub(super) fn check_cast_edges(shape: &dyn Shape, scale: Vec3A, active_only: bool) {
    let settings = ShapeCastSettings {
        active_edge_mode: if active_only {
            ActiveEdgeMode::CollideOnlyWithActive
        } else {
            ActiveEdgeMode::CollideWithAll
        },
        return_deepest_point: true,
        ..Default::default()
    };
    let y = PROBE_OFFSET;
    let pick = |inactive: Vec3A| if active_only { Vec3A::NEG_Y } else { inactive };

    // Outer edges are active.
    let cases = [
        (
            v(-4.0, y, 0.0),
            v(0.5, 0.0, 0.0),
            v(-3.5, 0.0, 0.0),
            Vec3A::X,
        ),
        (
            v(4.0, y, 0.0),
            v(-0.5, 0.0, 0.0),
            v(3.5, 0.0, 0.0),
            Vec3A::NEG_X,
        ),
        (
            v(0.0, y, -4.0),
            v(0.0, 0.0, 0.5),
            v(0.0, 0.0, -3.5),
            Vec3A::Z,
        ),
        (
            v(0.0, y, 4.0),
            v(0.0, 0.0, -0.5),
            v(0.0, 0.0, 3.5),
            Vec3A::NEG_Z,
        ),
    ];
    for (start, direction, position, axis) in cases {
        check_cast(
            shape,
            scale,
            &settings,
            start,
            direction,
            &[(position, axis)],
        );
    }

    // Internal edges: one hit per triangle.
    check_cast(
        shape,
        scale,
        &settings,
        v(-2.5 - 1.1 * CAPSULE_RADIUS, y, 0.0),
        v(0.2 * CAPSULE_RADIUS, 0.0, 0.0),
        &[
            (v(-2.5, 0.0, 0.0), pick(Vec3A::NEG_X)),
            (v(-2.5, 0.0, 0.0), pick(Vec3A::X)),
        ],
    );
    check_cast(
        shape,
        scale,
        &settings,
        v(0.0, y, -2.5 - 1.1 * CAPSULE_RADIUS),
        v(0.0, 0.0, 0.2 * CAPSULE_RADIUS),
        &[
            (v(0.0, 0.0, -2.5), pick(Vec3A::NEG_Z)),
            (v(0.0, 0.0, -2.5), pick(Vec3A::NEG_Z)),
        ],
    );
}

#[test]
fn capsule_vs_mesh_reports_face_normals_on_internal_edges() {
    let mesh = flat_mesh();
    for scale in [Vec3A::ONE, v(-1.0, 1.0, 1.0)] {
        for active_only in [false, true] {
            check_collide_edges(&*mesh, scale, active_only);
        }
    }
}

#[test]
fn capsule_cast_vs_mesh_reports_face_normals_on_internal_edges() {
    let mesh = flat_mesh();
    for scale in [Vec3A::ONE, v(-1.0, 1.0, 1.0)] {
        for active_only in [false, true] {
            check_cast_edges(&*mesh, scale, active_only);
        }
    }
}

/// 8 x 8 flat samples laid out like [`flat_mesh`].
pub(crate) fn flat_height_field() -> ShapeRef {
    HeightFieldShapeSettings::new(&[0.0; 64], v(-3.5, 0.0, -3.5), Vec3A::ONE, 8)
        .create()
        .unwrap()
}

#[test]
fn capsule_vs_height_field_reports_face_normals_on_internal_edges() {
    let field = flat_height_field();
    for scale in [Vec3A::ONE, v(-1.0, 1.0, 1.0)] {
        for active_only in [false, true] {
            check_collide_edges(&*field, scale, active_only);
        }
    }
}

#[test]
fn capsule_cast_vs_height_field_reports_face_normals_on_internal_edges() {
    let field = flat_height_field();
    for scale in [Vec3A::ONE, v(-1.0, 1.0, 1.0)] {
        for active_only in [false, true] {
            check_cast_edges(&*field, scale, active_only);
        }
    }
}

#[test]
fn edges_shared_by_three_triangles_are_active() {
    let triangles = [
        Triangle::new([0.0, 0.0, -1.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        Triangle::new([0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [-1.0, 0.0, 0.0]),
        Triangle::new([0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [-0.5, 0.0, 0.0]),
    ];
    let mesh: ShapeRef = MeshShapeSettings::from_triangles(&triangles, Vec::new())
        .create()
        .unwrap();
    let sphere = Arc::new(SphereShape::new(0.1));
    let settings = CollideShapeSettings {
        active_edge_mode: ActiveEdgeMode::CollideOnlyWithActive,
        ..Default::default()
    };

    // Next to the shared edge on either side: interior hits get the face normal, hits on the
    // active shared edge point at the sphere.
    for (x, interior, on_edge, edge_axis) in [
        (0.05, 1, 2, v(-1.0, -1.0, 0.0)),
        (-0.05, 2, 1, v(1.0, -1.0, 0.0)),
    ] {
        let hits = collide_all(
            &*sphere,
            &*mesh,
            &translation(v(x, 0.05, 0.0)),
            &Affine3A::IDENTITY,
            &settings,
        );
        assert_eq!(hits.len(), 3);
        let (mut num_interior, mut num_on_edge) = (0, 0);
        for r in &hits {
            if is_close(r.contact_point_on2, v(x, 0.0, 0.0), 1.0e-12) {
                assert!(is_close(
                    r.penetration_axis.normalize(),
                    Vec3A::NEG_Y,
                    1.0e-12
                ));
                num_interior += 1;
            } else if r.contact_point_on2.length_squared() < 1.0e-12 {
                assert!(is_close(
                    r.penetration_axis.normalize(),
                    edge_axis.normalize(),
                    1.0e-10
                ));
                num_on_edge += 1;
            }
        }
        assert_eq!((num_interior, num_on_edge), (interior, on_edge));
    }
}

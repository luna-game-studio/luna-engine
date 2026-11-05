use std::f32::consts::PI;

use super::*;
use crate::collision::{
    BackFaceMode, CollideConvexVsTriangles, CollideShapeCollector, CollideSphereVsTriangles,
};
use crate::geometry::Triangle;
use crate::math::{Quat, inverse_rotation_translation};
use crate::shape::{
    CapsuleShape, MeshShapeSettings, ShapeRef, ShapeSettings, SphereShape, SubShapeId,
    TriangleShape,
};
use crate::test_util::{assert_approx, assert_vec_approx};

const EDGE_LENGTH: f32 = 4.0;
const V1: Vec3A = Vec3A::ZERO;
const V2: Vec3A = Vec3A::new(0.0, 0.0, EDGE_LENGTH);
const V3: Vec3A = Vec3A::new(EDGE_LENGTH, 0.0, 0.0);

fn single_triangle_mesh() -> ShapeRef {
    MeshShapeSettings::from_triangles(&[Triangle::new(V1, V2, V3)], Vec::new())
        .create()
        .unwrap()
}

#[derive(Clone, Copy)]
enum Collider {
    Convex,
    Sphere,
}

#[allow(clippy::too_many_arguments)]
fn collide_triangle(
    collider: Collider,
    sphere: &SphereShape,
    sphere_transform: &Affine3A,
    triangle_transform: &Affine3A,
    id1: SubShapeId,
    settings: &CollideShapeSettings,
    collector: &mut CollideShapeCollector,
    active_edges: u8,
    id2: SubShapeId,
) {
    match collider {
        Collider::Convex => CollideConvexVsTriangles::new(
            sphere,
            Vec3A::ONE,
            Vec3A::ONE,
            sphere_transform,
            triangle_transform,
            id1,
            settings,
            collector,
        )
        .collide(V1, V2, V3, active_edges, id2),
        Collider::Sphere => CollideSphereVsTriangles::new(
            sphere,
            Vec3A::ONE,
            Vec3A::ONE,
            sphere_transform,
            triangle_transform,
            id1,
            settings,
            collector,
        )
        .collide(V1, V2, V3, active_edges, id2),
    }
}

#[track_caller]
fn check_no_hit(
    collider: Collider,
    settings: &CollideShapeSettings,
    center: Vec3A,
    radius: f32,
    active_edges: u8,
) {
    let sphere = SphereShape::new(radius);
    let mut collector = AllHitCollector::new();
    collide_triangle(
        collider,
        &sphere,
        &translation(center),
        &Affine3A::IDENTITY,
        SubShapeId::EMPTY,
        settings,
        &mut collector,
        active_edges,
        SubShapeId::EMPTY,
    );
    assert!(!collector.had_hit(), "unexpected hit at {center}");

    // A triangle shape has all edges active.
    if active_edges == 0b111 {
        let triangle = TriangleShape::new(V1, V2, V3, 0.0);
        let hits = collide_all(
            &sphere,
            &triangle,
            &translation(center),
            &Affine3A::IDENTITY,
            settings,
        );
        assert!(hits.is_empty(), "unexpected triangle shape hit at {center}");

        // So does a mesh with a single triangle.
        let hits = collide_all(
            &sphere,
            &*single_triangle_mesh(),
            &translation(center),
            &Affine3A::IDENTITY,
            settings,
        );
        assert!(hits.is_empty(), "unexpected mesh hit at {center}");
    }
}

#[allow(clippy::too_many_arguments)]
#[track_caller]
fn check_hit(
    collider: Collider,
    settings: &CollideShapeSettings,
    center: Vec3A,
    radius: f32,
    active_edges: u8,
    expected_on1: Vec3A,
    expected_on2: Vec3A,
    expected_axis: Vec3A,
    expected_depth: f32,
) {
    let sphere = SphereShape::new(radius);
    // A semi random transform for the triangle.
    let transform = Affine3A::from_rotation_translation(
        Quat::from_rotation_x(0.25 * PI),
        v(1.0, 2.0, 3.0).into(),
    );
    let inv_transform = inverse_rotation_translation(&transform);
    let sphere_transform = transform * translation(center);
    let settings = CollideShapeSettings {
        active_edge_movement_direction: transform
            .transform_vector3a(settings.active_edge_movement_direction),
        ..*settings
    };

    // `id2` None: any triangle of a mesh, whose ids are not known up front.
    let check = |hits: Vec<CollideShapeResult>, id1: SubShapeId, id2: Option<SubShapeId>| {
        assert_eq!(hits.len(), 1, "expected one hit at {center}");
        let hit = &hits[0];
        assert_eq!(hit.sub_shape_id1, id1);
        match id2 {
            Some(id2) => assert_eq!(hit.sub_shape_id2, id2),
            None => assert_ne!(hit.sub_shape_id2, SubShapeId::EMPTY),
        }
        assert_vec_approx(
            inv_transform.transform_point3a(hit.contact_point_on1),
            expected_on1,
            1.0e-4,
        );
        assert_vec_approx(
            inv_transform.transform_point3a(hit.contact_point_on2),
            expected_on2,
            1.0e-4,
        );
        assert_vec_approx(
            inv_transform
                .transform_vector3a(hit.penetration_axis)
                .normalize(),
            expected_axis.normalize(),
            1.0e-4,
        );
        assert_approx(hit.penetration_depth, expected_depth, 1.0e-4);
    };

    let (id1, id2) = (SubShapeId::from_value(123), SubShapeId::from_value(456));
    let mut collector = AllHitCollector::new();
    collide_triangle(
        collider,
        &sphere,
        &sphere_transform,
        &transform,
        id1,
        &settings,
        &mut collector,
        active_edges,
        id2,
    );
    check(collector.hits, id1, Some(id2));

    // A triangle shape has all edges active.
    if active_edges == 0b111 {
        let triangle = TriangleShape::new(V1, V2, V3, 0.0);
        let hits = collide_all(&sphere, &triangle, &sphere_transform, &transform, &settings);
        check(hits, SubShapeId::EMPTY, Some(SubShapeId::EMPTY));

        // So does a mesh with a single triangle.
        let hits = collide_all(
            &sphere,
            &*single_triangle_mesh(),
            &sphere_transform,
            &transform,
            &settings,
        );
        check(hits, SubShapeId::EMPTY, None);
    }
}

fn check_convex_vs_triangles(collider: Collider) {
    let radius = 0.5;
    let distance = 0.1;
    let distance_rs2 = distance / 2.0f32.sqrt();
    // Ensures the front side is hit.
    let epsilon = 1.0e-6;
    let max_separation = 0.5;
    let separation = 0.1;
    let quarter = v(0.25 * EDGE_LENGTH, 0.0, 0.25 * EDGE_LENGTH);

    for active_edges in 0..=0b111u8 {
        let mut settings = CollideShapeSettings {
            back_face_mode: BackFaceMode::CollideWithBackFaces,
            ..Default::default()
        };
        let settings_no_bf = CollideShapeSettings {
            back_face_mode: BackFaceMode::IgnoreBackFaces,
            ..Default::default()
        };
        let settings_max_distance = CollideShapeSettings {
            back_face_mode: BackFaceMode::CollideWithBackFaces,
            max_separation_distance: max_separation,
            ..Default::default()
        };

        // In front: no hit, unless within the max separation distance.
        let center = quarter + v(0.0, radius + separation, 0.0);
        check_no_hit(collider, &settings, center, radius, active_edges);
        check_hit(
            collider,
            &settings_max_distance,
            center,
            radius,
            active_edges,
            center - v(0.0, radius, 0.0),
            quarter,
            Vec3A::NEG_Y,
            -separation,
        );
        let center = quarter + v(0.0, radius + max_separation + separation, 0.0);
        check_no_hit(
            collider,
            &settings_max_distance,
            center,
            radius,
            active_edges,
        );

        // Behind: the same.
        let center = quarter - v(0.0, radius + separation, 0.0);
        check_no_hit(collider, &settings, center, radius, active_edges);
        check_hit(
            collider,
            &settings_max_distance,
            center,
            radius,
            active_edges,
            center + v(0.0, radius, 0.0),
            quarter,
            Vec3A::Y,
            -separation,
        );
        let center = quarter - v(0.0, radius + max_separation + separation, 0.0);
        check_no_hit(
            collider,
            &settings_max_distance,
            center,
            radius,
            active_edges,
        );

        // Interior from the front; ignoring back faces does not matter.
        let center = quarter + v(0.0, distance, 0.0);
        for s in [&settings, &settings_no_bf] {
            check_hit(
                collider,
                s,
                center,
                radius,
                active_edges,
                center - v(0.0, radius, 0.0),
                quarter,
                Vec3A::NEG_Y,
                radius - distance,
            );
        }

        // Interior from the back; filtered when ignoring back faces.
        let center = quarter - v(0.0, distance, 0.0);
        check_hit(
            collider,
            &settings,
            center,
            radius,
            active_edges,
            center + v(0.0, radius, 0.0),
            quarter,
            Vec3A::Y,
            radius - distance,
        );
        check_no_hit(collider, &settings_no_bf, center, radius, active_edges);

        // Disabled, moving into the triangle (always the edge normal), moving out of it
        // (always the triangle normal).
        for (movement, into) in [
            (Vec3A::ZERO, false),
            (Vec3A::NEG_Y, true),
            (Vec3A::Y, false),
        ] {
            settings.active_edge_movement_direction = movement;
            // (closest point, offset of the sphere center, edge mask of the feature, edge normal)
            let features = [
                (
                    v(0.0, 0.0, 0.5 * EDGE_LENGTH),
                    v(-distance, epsilon, 0.0),
                    0b001,
                    v(1.0, 0.0, 0.0),
                ),
                (
                    v(0.5 * EDGE_LENGTH, 0.0, 0.5 * EDGE_LENGTH),
                    v(distance_rs2, epsilon, distance_rs2),
                    0b010,
                    v(-1.0, 0.0, -1.0),
                ),
                (
                    v(0.5 * EDGE_LENGTH, 0.0, 0.0),
                    v(0.0, epsilon, -distance),
                    0b100,
                    v(0.0, 0.0, 1.0),
                ),
                (
                    V1,
                    v(-distance_rs2, epsilon, -distance_rs2),
                    0b101,
                    v(1.0, 0.0, 1.0),
                ),
                (
                    V2,
                    v(-distance_rs2, epsilon, distance_rs2),
                    0b011,
                    v(1.0, 0.0, -1.0),
                ),
                (
                    V3,
                    v(distance_rs2, epsilon, -distance_rs2),
                    0b110,
                    v(-1.0, 0.0, 1.0),
                ),
            ];
            for (expected2, offset, mask, edge_normal) in features {
                let center = expected2 + offset;
                let expected1 = center + edge_normal.normalize() * radius;
                let axis = if active_edges & mask != 0 || into {
                    edge_normal
                } else {
                    Vec3A::NEG_Y
                };
                check_hit(
                    collider,
                    &settings,
                    center,
                    radius,
                    active_edges,
                    expected1,
                    expected2,
                    axis,
                    radius - distance,
                );
            }
        }
    }
}

#[test]
fn convex_vs_triangle_respects_active_edges_back_faces_and_separation() {
    check_convex_vs_triangles(Collider::Convex);
}

#[test]
fn sphere_vs_triangle_respects_active_edges_back_faces_and_separation() {
    check_convex_vs_triangles(Collider::Sphere);
}

#[test]
fn capsule_vs_needle_triangle_gives_local_contact() {
    let capsule = CapsuleShape::new(0.5, 0.3);
    let v0 = v(0.252283931, -172.936920, -0.093847394);
    let v1 = v(0.242991686, 27.608593, -0.127187848);
    let v2 = v(0.228017807, 27.608591, -0.140446782);

    let settings = CollideShapeSettings::default();
    let mut collector = AllHitCollector::new();
    CollideConvexVsTriangles::new(
        &capsule,
        Vec3A::ONE,
        Vec3A::ONE,
        &Affine3A::IDENTITY,
        &Affine3A::IDENTITY,
        SubShapeId::EMPTY,
        &settings,
        &mut collector,
    )
    .collide(v0, v1, v2, 0b11, SubShapeId::EMPTY);

    assert_eq!(collector.hits.len(), 1);
    let hit = &collector.hits[0];
    assert!(hit.penetration_depth > 0.0 && hit.penetration_depth < capsule.radius());
    assert!((hit.contact_point_on2 - hit.contact_point_on1).length() < capsule.radius());
    // The capsule center is on the positive normal side, so the axis points against the normal.
    assert!(hit.penetration_axis.dot((v1 - v0).cross(v2 - v0)) < 0.0);
}

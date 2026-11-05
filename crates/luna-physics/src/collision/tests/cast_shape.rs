use std::f32::consts::PI;
use std::sync::Arc;

use super::*;
use crate::body::BodyId;
use crate::collision::{
    BackFaceMode, CastConvexVsTriangles, CastShapeCollector, CastSphereVsTriangles,
    ClosestHitPerBodyCollector, CollisionCollector, ShapeCast, ShapeCastResult, ShapeCastSettings,
    cast_shape_vs_shape_local_space, cast_shape_vs_shape_world_space,
};
use crate::geometry::Triangle;
use crate::math::Quat;
use crate::settings::DEFAULT_CONVEX_RADIUS;
use crate::shape::{
    BoxShape, CapsuleShape, CompoundShape, ConvexHullShapeSettings, CylinderShape,
    MeshShapeSettings, ScaledShape, Shape, ShapeRef, ShapeSettings, SphereShape,
    StaticCompoundShape, StaticCompoundShapeSettings, SubShapeId, TriangleShape,
};
use crate::test_util::{assert_approx, assert_vec_approx};

fn both_back_faces(back_faces: BackFaceMode) -> ShapeCastSettings {
    let mut settings = ShapeCastSettings::default();
    settings.set_back_face_mode(back_faces);
    settings
}

/// Casts against `shape` placed at `transform2` (the cast is in world space).
fn cast_world(
    cast: &ShapeCast,
    settings: &ShapeCastSettings,
    shape: &dyn Shape,
    transform2: &Affine3A,
    collector: &mut CastShapeCollector,
) {
    cast_shape_vs_shape_world_space(
        cast,
        settings,
        shape,
        Vec3A::ONE,
        &DefaultShapeFilter,
        transform2,
        SubShapeIdCreator::new(),
        SubShapeIdCreator::new(),
        collector,
    );
}

/// All hits of a cast against `shape` at the origin.
fn cast_all_local(
    cast: &ShapeCast,
    settings: &ShapeCastSettings,
    shape: &dyn Shape,
) -> Vec<ShapeCastResult> {
    let mut collector = AllHitCollector::new();
    cast_shape_vs_shape_local_space(
        cast,
        settings,
        shape,
        Vec3A::ONE,
        &DefaultShapeFilter,
        &Affine3A::IDENTITY,
        SubShapeIdCreator::new(),
        SubShapeIdCreator::new(),
        &mut collector,
    );
    collector.hits
}

/// A sphere cast that touches `position` at the end, moving along `direction`.
#[track_caller]
fn check_sphere_touches_vertex_or_edge(
    sphere: &dyn Shape,
    position: Vec3A,
    direction: Vec3A,
    triangle: &dyn Shape,
) {
    let cast = ShapeCast::new(
        sphere,
        Vec3A::ONE,
        translation(position - direction),
        direction,
    );
    let hits = cast_all_local(
        &cast,
        &both_back_faces(BackFaceMode::CollideWithBackFaces),
        triangle,
    );
    assert_eq!(hits.len(), 1);
    let hit = &hits[0];
    assert_approx(hit.fraction, 1.0 - 0.2 / direction.length(), 1.0e-4);
    assert_vec_approx(
        hit.penetration_axis.normalize(),
        direction.normalize(),
        1.0e-3,
    );
    assert_approx(hit.penetration_depth, 0.0, 1.0e-3);
    assert_vec_approx(hit.contact_point_on1, position, 1.0e-3);
    assert_vec_approx(hit.contact_point_on2, position, 1.0e-3);
}

#[test]
fn sphere_cast_hits_triangle_faces_vertices_and_edges() {
    let (a, b, c) = (v(50.0, 25.0, 0.0), v(-50.0, 25.0, 0.0), v(0.0, -25.0, 0.0));
    check_sphere_cast_vs_triangle(&TriangleShape::new(a, b, c, 0.0));
    let mesh = MeshShapeSettings::from_triangles(&[Triangle::new(a, b, c)], Vec::new())
        .create()
        .unwrap();
    check_sphere_cast_vs_triangle(&*mesh);
}

fn check_sphere_cast_vs_triangle(triangle: &dyn Shape) {
    let sphere = SphereShape::new(0.2);

    // Front face.
    let mut settings = both_back_faces(BackFaceMode::IgnoreBackFaces);
    settings.return_deepest_point = false;
    let cast = ShapeCast::new(
        &sphere,
        Vec3A::ONE,
        translation(v(0.0, 0.0, 15.0)),
        v(0.0, 0.0, -30.0),
    );
    let hits = cast_all_local(&cast, &settings, triangle);
    assert_eq!(hits.len(), 1);
    assert_approx(hits[0].fraction, (15.0 - 0.2) / 30.0, 1.0e-4);
    assert_vec_approx(hits[0].penetration_axis.normalize(), Vec3A::NEG_Z, 1.0e-3);
    assert_eq!(hits[0].penetration_depth, 0.0);
    assert_vec_approx(hits[0].contact_point_on1, Vec3A::ZERO, 1.0e-3);
    assert_vec_approx(hits[0].contact_point_on2, Vec3A::ZERO, 1.0e-3);
    assert!(!hits[0].is_back_face_hit);

    // Back face: ignored, then reported.
    let cast = ShapeCast::new(
        &sphere,
        Vec3A::ONE,
        translation(v(0.0, 0.0, -15.0)),
        v(0.0, 0.0, 30.0),
    );
    assert!(cast_all_local(&cast, &settings, triangle).is_empty());
    let mut settings = both_back_faces(BackFaceMode::CollideWithBackFaces);
    settings.return_deepest_point = false;
    let hits = cast_all_local(&cast, &settings, triangle);
    assert_eq!(hits.len(), 1);
    assert_approx(hits[0].fraction, (15.0 - 0.2) / 30.0, 1.0e-4);
    assert_vec_approx(hits[0].penetration_axis.normalize(), Vec3A::Z, 1.0e-3);
    assert_eq!(hits[0].penetration_depth, 0.0);
    assert_vec_approx(hits[0].contact_point_on1, Vec3A::ZERO, 1.0e-3);
    assert_vec_approx(hits[0].contact_point_on2, Vec3A::ZERO, 1.0e-3);
    assert!(hits[0].is_back_face_hit);

    // Back face while starting in collision: ignored, then reported.
    let cast = ShapeCast::new(
        &sphere,
        Vec3A::ONE,
        translation(v(0.0, 0.0, -0.1)),
        v(0.0, 0.0, 15.0),
    );
    let mut settings = both_back_faces(BackFaceMode::IgnoreBackFaces);
    settings.return_deepest_point = true;
    assert!(cast_all_local(&cast, &settings, triangle).is_empty());
    settings.set_back_face_mode(BackFaceMode::CollideWithBackFaces);
    let hits = cast_all_local(&cast, &settings, triangle);
    assert_eq!(hits.len(), 1);
    assert_approx(hits[0].fraction, 0.0, 1.0e-6);
    assert_vec_approx(hits[0].penetration_axis.normalize(), Vec3A::Z, 1.0e-3);
    assert_approx(hits[0].penetration_depth, 0.1, 1.0e-3);
    assert_vec_approx(hits[0].contact_point_on1, v(0.0, 0.0, 0.1), 1.0e-3);
    assert_vec_approx(hits[0].contact_point_on2, Vec3A::ZERO, 1.0e-3);
    assert!(hits[0].is_back_face_hit);

    // Vertices 1, 2 and 3.
    check_sphere_touches_vertex_or_edge(
        &sphere,
        v(50.0, 25.0, 0.0),
        v(-10.0, -10.0, 0.0),
        triangle,
    );
    check_sphere_touches_vertex_or_edge(
        &sphere,
        v(-50.0, 25.0, 0.0),
        v(10.0, -10.0, 0.0),
        triangle,
    );
    check_sphere_touches_vertex_or_edge(&sphere, v(0.0, -25.0, 0.0), v(0.0, 10.0, 0.0), triangle);
    // Edges 1, 2 and 3.
    check_sphere_touches_vertex_or_edge(&sphere, v(0.0, 25.0, 0.0), v(0.0, -10.0, 0.0), triangle);
    check_sphere_touches_vertex_or_edge(&sphere, v(-25.0, 0.0, 0.0), v(10.0, 10.0, 0.0), triangle);
    check_sphere_touches_vertex_or_edge(&sphere, v(25.0, 0.0, 0.0), v(-10.0, 10.0, 0.0), triangle);
}

/// A unit box stretched 10 times along X and rotated so X points up (top at y = 11).
fn tall_box() -> (ScaledShape, Affine3A) {
    let box_shape: ShapeRef = Arc::new(BoxShape::new(Vec3A::ONE, DEFAULT_CONVEX_RADIUS));
    (
        ScaledShape::new(box_shape, v(10.0, 1.0, 1.0)),
        Affine3A::from_rotation_translation(
            Quat::from_rotation_z(0.5 * PI),
            v(0.0, 1.0, 0.0).into(),
        ),
    )
}

#[test]
fn sphere_starting_inside_box_reports_deepest_penetration_at_every_scale_level() {
    let (scaled_box, box_transform) = tall_box();
    let mut settings = both_back_faces(BackFaceMode::CollideWithBackFaces);
    settings.return_deepest_point = true;

    let check = |cast: &ShapeCast| {
        let mut collector = AllHitCollector::new();
        cast_world(cast, &settings, &scaled_box, &box_transform, &mut collector);
        assert_eq!(collector.hits.len(), 1);
        let hit = &collector.hits[0];
        assert_approx(hit.fraction, 0.0, 1.0e-6);
        assert_vec_approx(hit.penetration_axis.normalize(), Vec3A::NEG_Y, 1.0e-3);
        assert_approx(hit.penetration_depth, 1.0, 1.0e-5);
        assert_vec_approx(hit.contact_point_on1, v(0.0, 10.0, 0.0), 1.0e-3);
        assert_vec_approx(hit.contact_point_on2, v(0.0, 11.0, 0.0), 1.0e-3);
        assert!(!hit.is_back_face_hit);
    };
    let start = translation(v(0.0, 11.0, 0.0));
    let sphere = SphereShape::new(1.0);
    check(&ShapeCast::new(&sphere, Vec3A::ONE, start, Vec3A::Y));

    let scaled_sphere = ScaledShape::new(Arc::new(SphereShape::new(0.1)), Vec3A::splat(5.0));
    check(&ShapeCast::new(
        &scaled_sphere,
        Vec3A::splat(2.0),
        start,
        Vec3A::Y,
    ));
}

#[test]
fn cylinder_touching_capsule_hits_at_start_with_tiny_penetration() {
    let capsule = CapsuleShape::new(2.03114343, 7.19732189);
    let settings = ShapeCastSettings {
        use_shrunken_shape_and_convex_radius: true,
        ..Default::default()
    };
    let cylinder = CylinderShape::new(0.3, 0.4975, DEFAULT_CONVEX_RADIUS);
    let cast = ShapeCast::new(
        &cylinder,
        Vec3A::ONE,
        translation(v(-0.951660156, -2.09155273, -7.63574218)),
        v(0.00244140625, -0.0068359375, 0.0029296875),
    );
    let mut collector = AllHitCollector::new();
    cast_world(
        &cast,
        &settings,
        &capsule,
        &Affine3A::IDENTITY,
        &mut collector,
    );
    assert_eq!(collector.hits.len(), 1);
    assert_eq!(collector.hits[0].fraction, 0.0);
    assert!(collector.hits[0].penetration_depth < 1.0e-4);
}

/// Index of the compound child that was hit.
fn child_index(compound: &StaticCompoundShape, id: SubShapeId) -> u32 {
    compound.sub_shape_index_from_id(id).0
}

#[test]
fn casts_through_row_of_slabs_order_hits_by_fraction_then_penetration() {
    // 10 slabs 0.2 thick in X next to each other from x = 0 to x = 2.
    let slab: ShapeRef = Arc::new(BoxShape::new(v(0.1, 2.0, 2.0), DEFAULT_CONVEX_RADIUS));
    let mut compound_settings = StaticCompoundShapeSettings::new();
    for i in 0..10 {
        compound_settings.add_shape(
            v(0.1 + 0.2 * i as f32, 0.0, 0.0),
            Quat::IDENTITY,
            slab.clone(),
            0,
        );
    }
    let compound = StaticCompoundShape::new(&compound_settings).unwrap();
    let compound_transform = translation(compound.center_of_mass());

    let mut settings = both_back_faces(BackFaceMode::CollideWithBackFaces);
    settings.return_deepest_point = true;
    settings.collision_tolerance = 1.0e-5;
    settings.penetration_tolerance = 1.0e-5;
    let sphere = SphereShape::new(1.0);
    let min_cos = 1.0f32.to_radians().cos();

    // From -5 to 5: the first slab.
    let cast = ShapeCast::new(
        &sphere,
        Vec3A::ONE,
        translation(v(-5.0, 0.0, 0.0)),
        v(10.0, 0.0, 0.0),
    );
    let mut collector = ClosestHitCollector::new();
    cast_world(
        &cast,
        &settings,
        &compound,
        &compound_transform,
        &mut collector,
    );
    let hit = collector.hit.expect("hit");
    assert_eq!(child_index(&compound, hit.sub_shape_id2), 0);
    assert_approx(hit.fraction, 4.0 / 10.0, 1.0e-6);
    assert!(hit.penetration_axis.normalize().dot(Vec3A::X) > min_cos);
    assert_approx(hit.penetration_depth, 0.0, 1.0e-6);
    assert_vec_approx(hit.contact_point_on1, Vec3A::ZERO, 2.0e-3);
    assert_vec_approx(hit.contact_point_on2, Vec3A::ZERO, 2.0e-3);
    assert!(!hit.is_back_face_hit);

    // From 5 to -5: the last slab.
    let cast = ShapeCast::new(
        &sphere,
        Vec3A::ONE,
        translation(v(5.0, 0.0, 0.0)),
        v(-10.0, 0.0, 0.0),
    );
    let mut collector = ClosestHitCollector::new();
    cast_world(
        &cast,
        &settings,
        &compound,
        &compound_transform,
        &mut collector,
    );
    let hit = collector.hit.expect("hit");
    assert_eq!(child_index(&compound, hit.sub_shape_id2), 9);
    assert_approx(hit.fraction, 2.0 / 10.0, 1.0e-4);
    assert!(hit.penetration_axis.normalize().dot(Vec3A::NEG_X) > min_cos);
    assert_approx(hit.penetration_depth, 0.0, 1.0e-6);
    assert_vec_approx(hit.contact_point_on1, v(2.0, 0.0, 0.0), 4.0e-4);
    assert_vec_approx(hit.contact_point_on2, v(2.0, 0.0, 0.0), 4.0e-4);
    assert!(!hit.is_back_face_hit);

    // From 1.05 to 11: overlaps every slab, deepest in slab 5.
    let cast = ShapeCast::new(
        &sphere,
        Vec3A::ONE,
        translation(v(1.05, 0.0, 0.0)),
        v(10.0, 0.0, 0.0),
    );
    let mut collector = AllHitCollector::new();
    cast_world(
        &cast,
        &settings,
        &compound,
        &compound_transform,
        &mut collector,
    );
    collector.sort();
    assert_eq!(collector.hits.len(), 10);
    let hit = &collector.hits[0];
    assert_eq!(child_index(&compound, hit.sub_shape_id2), 5);
    assert_approx(hit.fraction, 0.0, 1.0e-6);
    assert!(hit.penetration_axis.normalize().dot(Vec3A::X) > min_cos);
    assert_approx(hit.penetration_depth, 1.05, 1.0e-6);
    // The slab starts at 1.0; the sphere reaches 1 beyond its center at 1.05.
    assert_vec_approx(hit.contact_point_on1, v(2.05, 0.0, 0.0), 2.0e-5);
    assert_vec_approx(hit.contact_point_on2, v(1.0, 0.0, 0.0), 2.0e-5);
    assert!(!hit.is_back_face_hit);
}

#[test]
fn sphere_cast_misses_degenerate_sliver_triangle() {
    let sphere = SphereShape::new(0.2);
    let cast = ShapeCast::new(
        &sphere,
        Vec3A::ONE,
        translation(v(14.8314590, 8.19055080, -4.30825043)),
        v(-0.0988006592, 5.96046448e-08, 0.000732421875),
    );
    let settings = ShapeCastSettings::default();
    let mut collector = AllHitCollector::new();
    CastSphereVsTriangles::new(
        &cast,
        &settings,
        Vec3A::ONE,
        &Affine3A::IDENTITY,
        SubShapeIdCreator::new(),
        &mut collector,
    )
    .cast(
        v(14.5536213, 10.5973721, -0.00600051880),
        v(14.5536213, 10.5969315, -3.18638134),
        v(14.5536213, 10.5969315, -5.18637228),
        0b111,
        SubShapeId::EMPTY,
    );
    assert!(!collector.had_hit());
}

/// First hit of a unit box or sphere cast against a degenerate triangle.
fn cast_vs_degenerate_triangle(
    sphere: bool,
    start: Vec3A,
    direction: Vec3A,
    vertices: [Vec3A; 3],
    settings: &ShapeCastSettings,
) -> ShapeCastResult {
    let sphere_shape = SphereShape::new(1.0);
    let box_shape = BoxShape::new(Vec3A::ONE, DEFAULT_CONVEX_RADIUS);
    let shape: &dyn Shape = if sphere { &sphere_shape } else { &box_shape };
    let cast = ShapeCast::new(shape, Vec3A::ONE, translation(start), direction);
    let mut collector = AllHitCollector::new();
    let [v0, v1, v2] = vertices;
    if sphere {
        CastSphereVsTriangles::new(
            &cast,
            settings,
            Vec3A::ONE,
            &Affine3A::IDENTITY,
            SubShapeIdCreator::new(),
            &mut collector,
        )
        .cast(v0, v1, v2, 0, SubShapeId::EMPTY);
    } else {
        CastConvexVsTriangles::new(
            &cast,
            settings,
            Vec3A::ONE,
            &Affine3A::IDENTITY,
            SubShapeIdCreator::new(),
            &mut collector,
        )
        .cast(v0, v1, v2, 0, SubShapeId::EMPTY);
    }
    collector.hits.first().cloned().expect("hit")
}

#[track_caller]
fn check_cast_hit(
    hit: &ShapeCastResult,
    fraction: f32,
    point1: Vec3A,
    point2: Vec3A,
    depth: f32,
    axis: Vec3A,
) {
    assert_approx(hit.fraction, fraction, 1.0e-6);
    assert_vec_approx(hit.contact_point_on1, point1, 1.0e-6);
    assert_vec_approx(hit.contact_point_on2, point2, 1.0e-6);
    assert_approx(hit.penetration_depth, depth, 1.0e-6);
    assert_vec_approx(hit.penetration_axis.normalize(), axis, 1.0e-6);
    assert!(!hit.is_back_face_hit);
}

#[test]
fn box_and_sphere_casts_hit_line_and_point_triangles() {
    let line = [Vec3A::ZERO, Vec3A::X, v(2.0, 0.0, 0.0)];
    let point = [Vec3A::X; 3];
    let settings = ShapeCastSettings::default();
    let deepest = ShapeCastSettings {
        return_deepest_point: true,
        ..Default::default()
    };
    for sphere in [false, true] {
        let hit = cast_vs_degenerate_triangle(
            sphere,
            v(-2.0, 0.0, 0.0),
            v(2.0, 0.0, 0.0),
            line,
            &settings,
        );
        check_cast_hit(&hit, 0.5, Vec3A::ZERO, Vec3A::ZERO, 0.0, Vec3A::X);

        let hit = cast_vs_degenerate_triangle(
            sphere,
            v(3.0, 0.0, 0.0),
            v(-2.0, 0.0, 0.0),
            point,
            &settings,
        );
        check_cast_hit(&hit, 0.5, Vec3A::X, Vec3A::X, 0.0, Vec3A::NEG_X);

        // Not moving, already overlapping.
        let s = if sphere { &settings } else { &deepest };
        let hit = cast_vs_degenerate_triangle(sphere, v(1.5, 0.0, 0.0), Vec3A::ZERO, point, s);
        assert_eq!(hit.fraction, 0.0);
        check_cast_hit(&hit, 0.0, v(0.5, 0.0, 0.0), Vec3A::X, 0.5, Vec3A::NEG_X);
    }
}

/// Counts the hits passed on to a closest-hit-per-body collector.
struct CountingCollector {
    inner: ClosestHitPerBodyCollector<ShapeCastResult>,
    calls: usize,
}

impl CollisionCollector<ShapeCastResult> for CountingCollector {
    fn add_hit(&mut self, hit: &ShapeCastResult) {
        self.inner.add_hit(hit);
        self.calls += 1;
    }
    fn early_out_fraction(&self) -> f32 {
        self.inner.early_out_fraction()
    }
    fn reset_early_out_fraction(&mut self, fraction: f32) {
        self.inner.reset_early_out_fraction(fraction);
    }
    fn on_body(&mut self, body: BodyId) {
        self.inner.on_body(body);
    }
    fn on_body_end(&mut self) {
        self.inner.on_body_end();
    }
}

#[test]
fn closest_hit_per_body_keeps_first_slab_of_each_compound() {
    // A unit cube made of 10 slabs, twice: at x = 0 and x = 1.
    let slab: ShapeRef = Arc::new(BoxShape::new(v(0.05, 0.5, 0.5), DEFAULT_CONVEX_RADIUS));
    let mut compound_settings = StaticCompoundShapeSettings::new();
    for i in 0..10 {
        compound_settings.add_shape(
            v(0.1 * i as f32 - 0.45, 0.0, 0.0),
            Quat::IDENTITY,
            slab.clone(),
            0,
        );
    }
    let compound = compound_settings.create().unwrap();
    let com = compound.center_of_mass();
    let bodies = [
        (BodyId::new(1, 0), translation(com)),
        (BodyId::new(2, 0), translation(v(1.0, 0.0, 0.0) + com)),
    ];
    let settings = ShapeCastSettings::default();
    let sphere = SphereShape::new(0.1);

    for (start, direction, order) in [
        (v(-1.0, 0.0, 0.0), v(3.0, 0.0, 0.0), [0, 1]),
        (v(2.0, 0.0, 0.0), v(-3.0, 0.0, 0.0), [1, 0]),
    ] {
        let cast = ShapeCast::new(&sphere, Vec3A::ONE, translation(start), direction);
        let step = 0.1 * direction.x.signum();
        // Where the sphere touches the first slab of each body.
        let first_contact = |body: usize| v(body as f32 - 0.5 * direction.x.signum(), 0.0, 0.0);

        let mut all = AllHitCollector::new();
        for &b in &order {
            cast_world(&cast, &settings, &*compound, &bodies[b].1, &mut all);
        }
        all.sort();
        assert_eq!(all.hits.len(), 20);
        for (k, &b) in order.iter().enumerate() {
            for i in 0..10 {
                let expected = first_contact(b) + v(step * i as f32, 0.0, 0.0);
                assert_vec_approx(all.hits[10 * k + i].contact_point_on1, expected, 1.0e-5);
            }
        }

        // Spatial ordering and the early-out value give only one hit per body.
        let mut closest = CountingCollector {
            inner: ClosestHitPerBodyCollector::new(),
            calls: 0,
        };
        for &b in &order {
            closest.on_body(bodies[b].0);
            cast_world(&cast, &settings, &*compound, &bodies[b].1, &mut closest);
            closest.on_body_end();
        }
        assert_eq!(closest.calls, 2);
        closest.inner.sort();
        assert_eq!(closest.inner.hits.len(), 2);
        for (k, &b) in order.iter().enumerate() {
            assert_vec_approx(
                closest.inner.hits[k].contact_point_on1,
                first_contact(b),
                1.0e-5,
            );
        }
    }
}

#[test]
fn flat_box_cast_touching_box_surface_hits_at_start_without_penetration() {
    let (size, thickness) = (5.0, 1.0);
    let mut points = Vec::new();
    for z in [thickness, -thickness] {
        points.extend([
            v(-size, -size, z),
            v(size, -size, z),
            v(size, size, z),
            v(-size, size, z),
        ]);
    }
    let box_shape = ConvexHullShapeSettings::with_convex_radius(points, 0.0)
        .create()
        .unwrap();
    let flat = vec![
        v(-1.0, -1.0, 0.0),
        v(1.0, -1.0, 0.0),
        v(1.0, 1.0, 0.0),
        v(-1.0, 1.0, 0.0),
    ];
    let cast_shape = ConvexHullShapeSettings::with_convex_radius(flat, 0.0)
        .create()
        .unwrap();

    let settings = ShapeCastSettings {
        return_deepest_point: true,
        ..Default::default()
    };
    let cast = ShapeCast::new(
        &*cast_shape,
        Vec3A::ONE,
        translation(v(0.0, 0.0, 1.0)),
        v(0.0, 0.0, -10.0),
    );
    let mut collector = ClosestHitCollector::new();
    cast_shape_vs_shape_local_space(
        &cast,
        &settings,
        &*box_shape,
        Vec3A::ONE,
        &DefaultShapeFilter,
        &Affine3A::IDENTITY,
        SubShapeIdCreator::new(),
        SubShapeIdCreator::new(),
        &mut collector,
    );
    let hit = collector.hit.expect("hit");
    assert_eq!(hit.fraction, 0.0);
    assert_vec_approx(hit.penetration_axis.normalize(), Vec3A::NEG_Z, 1.0e-6);
    assert_approx(hit.penetration_depth, 0.0, 1.0e-6);
    assert_vec_approx(hit.contact_point_on1, v(0.0, 0.0, 1.0), 1.0e-4);
    assert_vec_approx(hit.contact_point_on2, v(0.0, 0.0, 1.0), 1.0e-4);
}

#[test]
fn extra_convex_radius_inflates_the_cast_shape() {
    let mut settings = both_back_faces(BackFaceMode::CollideWithBackFaces);
    settings.extra_convex_radius = 0.5;
    settings.return_deepest_point = true;

    // Effective radius 0.5 * 4 = 2 plus 0.5 extra; starting at y = 14 it touches y = 11 after 0.5.
    let scaled_sphere = ScaledShape::new(Arc::new(SphereShape::new(0.1)), Vec3A::splat(5.0));
    let cast = ShapeCast::new(
        &scaled_sphere,
        Vec3A::splat(4.0),
        translation(v(0.0, 14.0, 0.0)),
        v(0.0, -0.8, 0.0),
    );

    let check = |shape: &dyn Shape, transform: &Affine3A| {
        let mut collector = AllHitCollector::new();
        cast_world(&cast, &settings, shape, transform, &mut collector);
        assert_eq!(collector.hits.len(), 1);
        let hit = &collector.hits[0];
        // GJK on the rotated scaled box lands within float noise of the exact fraction.
        assert_approx(hit.fraction, 0.5 / 0.8, 2.0e-6);
        assert_vec_approx(hit.penetration_axis.normalize(), Vec3A::NEG_Y, 1.0e-6);
        assert_eq!(hit.penetration_depth, 0.0);
        assert_vec_approx(hit.contact_point_on1, v(0.0, 11.0, 0.0), 1.0e-6);
        assert_vec_approx(hit.contact_point_on2, v(0.0, 11.0, 0.0), 1.0e-6);
        assert!(!hit.is_back_face_hit);
    };
    let (scaled_box, box_transform) = tall_box();
    check(&scaled_box, &box_transform);

    let triangle = TriangleShape::new(
        v(50.0, 10.0, 0.0),
        v(-50.0, 10.0, 0.0),
        v(0.0, 10.0, 50.0),
        0.0,
    );
    check(&triangle, &translation(v(0.0, 1.0, 0.0)));
}

#[test]
fn off_center_box_starting_inside_box_hits_at_start_on_front_face() {
    let target = BoxShape::new(v(1.5, 0.5, 1.5), DEFAULT_CONVEX_RADIUS);
    let box_shape = BoxShape::new(Vec3A::splat(0.5), DEFAULT_CONVEX_RADIUS);
    let cast = ShapeCast::new(
        &box_shape,
        Vec3A::ONE,
        translation(v(0.01, 0.95, 0.0)),
        v(0.0, -0.5, 0.0),
    );
    let mut collector = ClosestHitCollector::new();
    cast_world(
        &cast,
        &ShapeCastSettings::default(),
        &target,
        &Affine3A::IDENTITY,
        &mut collector,
    );
    let hit = collector.hit.expect("hit");
    assert_eq!(hit.fraction, 0.0);
    assert!(!hit.is_back_face_hit);
}

#[test]
fn capsule_starting_inside_stacked_meshes_reports_the_deepest_hit_at_fraction_0() {
    // A 10 x 10 grid of 0.1 m quads.
    let (n, s) = (10, 0.1);
    let mut triangles = Vec::new();
    for z in 0..n {
        for x in 0..n {
            let (fx, fz) = (
                s * x as f32 - s * n as f32 / 2.0,
                s * z as f32 - s * n as f32 / 2.0,
            );
            triangles.push(Triangle::new(
                v(fx, 0.0, fz),
                v(fx, 0.0, fz + s),
                v(fx + s, 0.0, fz + s),
            ));
            triangles.push(Triangle::new(
                v(fx, 0.0, fz),
                v(fx + s, 0.0, fz + s),
                v(fx + s, 0.0, fz),
            ));
        }
    }
    let mesh = MeshShapeSettings::from_triangles(&triangles, Vec::new())
        .create()
        .unwrap();
    // Two copies, the lower one is never the deepest.
    let mut compound_settings = StaticCompoundShapeSettings::new();
    compound_settings.add_shape(Vec3A::ZERO, Quat::IDENTITY, mesh.clone(), 0);
    compound_settings.add_shape(v(0.0, -0.01, 0.0), Quat::IDENTITY, mesh, 0);
    let compound = compound_settings.create().unwrap();
    // The same compound twice, the second a little lower (as two bodies).
    let placements = [
        translation(compound.center_of_mass()),
        translation(compound.center_of_mass() + v(0.0, -0.1, 0.0)),
    ];

    let settings = ShapeCastSettings {
        return_deepest_point: true,
        ..Default::default()
    };
    let (half_height, radius, offset) = (2.0, 1.0, 0.1);
    let capsule = CapsuleShape::new(half_height, radius);
    // A long cast makes the box tests inside the mesh return small negative fractions, which
    // must not be mistaken for penetration depths.
    let cast = ShapeCast::new(
        &capsule,
        Vec3A::ONE,
        translation(v(0.0, half_height + offset, 0.0)),
        v(0.0, -100.0, 0.0),
    );

    let mut collector = ClosestHitCollector::new();
    for placement in &placements {
        cast_world(&cast, &settings, &*compound, placement, &mut collector);
    }
    let hit = collector.hit.expect("hit");
    assert_eq!(hit.fraction, 0.0);
    assert_approx(hit.penetration_depth, radius - offset, 1.0e-4);
    assert_vec_approx(hit.penetration_axis.normalize(), Vec3A::NEG_Y, 1.0e-6);
    assert_vec_approx(hit.contact_point_on2, Vec3A::ZERO, 1.0e-6);

    // A collector that stops after its first hit gets exactly one.
    struct FirstHit(u32, f32);
    impl CollisionCollector<ShapeCastResult> for FirstHit {
        fn add_hit(&mut self, _: &ShapeCastResult) {
            self.0 += 1;
            self.force_early_out();
        }
        fn early_out_fraction(&self) -> f32 {
            self.1
        }
        fn reset_early_out_fraction(&mut self, fraction: f32) {
            self.1 = fraction;
        }
    }
    let mut first = FirstHit(0, 1.0 + f32::EPSILON);
    for placement in &placements {
        if !first.should_early_out() {
            cast_world(&cast, &settings, &*compound, placement, &mut first);
        }
    }
    assert_eq!(first.0, 1);
}

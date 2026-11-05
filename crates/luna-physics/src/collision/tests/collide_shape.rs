use std::f32::consts::PI;
use std::sync::Arc;

use super::*;
use crate::collision::{
    ActiveEdgeMode, AnyHitCollector, BackFaceMode, CollectFacesMode, CollideConvexVsTriangles,
    CollideSphereVsTriangles, collide_shape_vs_shape_per_leaf,
};
use crate::geometry::{EpaPenetrationDepth, EpaStatus, TriangleConvexSupport};
use crate::math::{Quat, is_close};
use crate::settings::{
    DEFAULT_COLLISION_TOLERANCE, DEFAULT_CONVEX_RADIUS, DEFAULT_PENETRATION_TOLERANCE,
};
use crate::shape::{
    BoxShape, BoxShapeSettings, CapsuleShape, CapsuleShapeSettings, ConvexHullShapeSettings,
    CylinderShape, RotatedTranslatedShapeSettings, ScaledShape, ShapeRef, ShapeSettings,
    SphereShape, SubShapeId, SupportFunction, SupportMode, TriangleShape,
};
use crate::test_util::{assert_approx, assert_vec_approx};

fn collide_with_all_settings() -> CollideShapeSettings {
    CollideShapeSettings {
        active_edge_mode: ActiveEdgeMode::CollideWithAll,
        back_face_mode: BackFaceMode::CollideWithBackFaces,
        ..Default::default()
    }
}

/// Checks a hit between sphere 1 (`p1`, `r1`) and sphere 2 (`p2`, `r2`).
#[track_caller]
fn check_sphere_hit(p1: Vec3A, r1: f32, p2: Vec3A, r2: f32, hit: &CollideShapeResult) {
    let delta = p2 - p1;
    let len = delta.length();
    assert!(len > 0.0 && len <= r1 + r2);
    assert_vec_approx(p1 + delta * (r1 / len), hit.contact_point_on1, 1.0e-6);
    assert_vec_approx(p2 - delta * (r2 / len), hit.contact_point_on2, 1.0e-6);
    assert_vec_approx(delta / len, hit.penetration_axis.normalize(), 1.0e-6);
}

#[test]
fn overlapping_spheres_report_surface_points_and_axis() {
    let (p1a, p1b, r1) = (v(10.0, 11.0, 12.0), v(10.0, 21.0, 12.0), 2.0);
    let (p2a, p2b, r2) = (v(13.0, 11.0, 12.0), v(13.0, 22.0, 12.0), 1.5);
    let sphere1 = SphereShape::new(r1);
    let sphere2 = SphereShape::new(r2);
    let settings = collide_with_all_settings();

    let t1a = translation(p1a) * Affine3A::from_rotation_x(0.1 * PI);
    let t2a = translation(p2a);
    let hits = collide_all(&sphere1, &sphere2, &t1a, &t2a, &settings);
    assert_eq!(hits.len(), 1);
    check_sphere_hit(p1a, r1, p2a, r2, &hits[0]);

    // Sphere 2 moves away from sphere 1's original position.
    let t2b = Affine3A::from_rotation_translation(Quat::from_rotation_y(0.2 * PI), p2b.into());
    assert!(collide_all(&sphere1, &sphere2, &t1a, &t2b, &settings).is_empty());

    let t1b = translation(p1b) * Affine3A::from_rotation_z(0.3 * PI);
    let hits = collide_all(&sphere1, &sphere2, &t1b, &t2b, &settings);
    assert_eq!(hits.len(), 1);
    check_sphere_hit(p1b, r1, p2b, r2, &hits[0]);
}

#[test]
fn sphere_hits_scaled_and_rotated_box_at_every_scale_level() {
    // A box stretched 10 times along X, then rotated so X points up.
    let box_shape: ShapeRef = Arc::new(BoxShape::new(Vec3A::ONE, DEFAULT_CONVEX_RADIUS));
    let scaled_box = ScaledShape::new(box_shape, v(10.0, 1.0, 1.0));
    let box_transform = Affine3A::from_rotation_translation(
        Quat::from_rotation_z(0.5 * PI),
        v(0.0, 1.0, 0.0).into(),
    );
    let settings = collide_with_all_settings();

    let check = |hits: Vec<CollideShapeResult>| {
        assert_eq!(hits.len(), 1);
        let hit = &hits[0];
        assert_vec_approx(hit.contact_point_on1, v(0.0, 10.0, 0.0), 1.0e-4);
        assert_vec_approx(hit.contact_point_on2, v(0.0, 11.0, 0.0), 1.0e-4);
        assert_vec_approx(hit.penetration_axis.normalize(), Vec3A::NEG_Y, 1.0e-4);
        assert_approx(hit.penetration_depth, 1.0, 1.0e-5);
    };
    let sphere_transform = translation(v(0.0, 11.0, 0.0));

    let sphere = SphereShape::new(1.0);
    check(collide_all(
        &sphere,
        &scaled_box,
        &sphere_transform,
        &box_transform,
        &settings,
    ));

    // The same sphere through a scaled shape and a query scale.
    let scaled_sphere = ScaledShape::new(Arc::new(SphereShape::new(0.1)), Vec3A::splat(5.0));
    let mut collector = AllHitCollector::new();
    collide_shape_vs_shape(
        &scaled_sphere,
        &scaled_box,
        Vec3A::splat(2.0),
        Vec3A::ONE,
        &sphere_transform,
        &box_transform,
        SubShapeIdCreator::new(),
        SubShapeIdCreator::new(),
        &settings,
        &mut collector,
        &DefaultShapeFilter,
    );
    check(collector.hits);
}

#[test]
fn long_capsule_penetration_depth_separates_embedded_box() {
    let (box_min, box_max) = (v(-1.0, -2.0, 0.5), v(2.0, -0.5, 3.0));
    let box_shape = RotatedTranslatedShapeSettings::new(
        0.5 * (box_min + box_max),
        Quat::IDENTITY,
        BoxShapeSettings::new(0.5 * (box_max - box_min)),
    )
    .create()
    .unwrap();
    let box_transform = Affine3A::from_cols(
        v(0.516170502, -0.803887904, -0.295520246),
        v(0.815010250, 0.354940295, 0.458012700),
        v(-0.263298869, -0.477264702, 0.838386655),
        v(-10.2214508, -18.6808319, 40.7468987),
    );
    let capsule_shape = RotatedTranslatedShapeSettings::new(
        v(0.0, 0.0, 75.0),
        Quat::from_xyzw(0.499999970, -0.499999970, -0.499999970, 0.499999970),
        CapsuleShapeSettings::new(75.0, 1.5),
    )
    .create()
    .unwrap();
    let capsule_transform = translation(v(-9.68538570, -18.0328083, 41.3212280));
    let settings = CollideShapeSettings {
        collect_faces_mode: CollectFacesMode::NoFaces,
        ..collide_with_all_settings()
    };

    let hits = collide_all(
        &*capsule_shape,
        &*box_shape,
        &capsule_transform,
        &box_transform,
        &settings,
    );
    assert_eq!(hits.len(), 1);
    let push = hits[0].penetration_axis.normalize() * hits[0].penetration_depth;

    // Moving the box 1% further than the penetration depth separates it.
    let moved = |f: f32| translation(f * push) * box_transform;
    assert!(
        collide_all(
            &*capsule_shape,
            &*box_shape,
            &capsule_transform,
            &moved(1.01),
            &settings
        )
        .is_empty()
    );
    // 1% less still overlaps.
    assert_eq!(
        collide_all(
            &*capsule_shape,
            &*box_shape,
            &capsule_transform,
            &moved(0.99),
            &settings
        )
        .len(),
        1
    );
}

#[test]
fn small_triangle_near_large_box_is_indeterminate_for_gjk_but_not_colliding() {
    let v0 = v(-81.5637589, -126.987244, -146.771729);
    let v1 = v(-81.8749924, -127.270691, -146.544403);
    let v2 = v(-81.6972275, -127.383545, -146.773254);
    let points = vec![
        v(125.932892, -374.712250, 364.192169),
        v(319.492218, -73.2614441, 475.009613),
        v(-122.277550, -152.200287, 192.441437),
        v(71.2817841, 149.250519, 303.258881),
        v(-77.8921967, -359.410797, 678.579712),
        v(115.667137, -57.9600067, 789.397095),
        v(-326.102631, -136.898834, 506.828949),
        v(-132.543304, 164.551971, 617.646362),
    ];
    let hull = ConvexHullShapeSettings::with_convex_radius(points, 0.0)
        .create()
        .unwrap();
    let triangle = TriangleConvexSupport::new(v0, v1, v2);
    let support = hull
        .as_convex()
        .unwrap()
        .support_function(SupportMode::IncludeConvexRadius, Vec3A::ONE);

    let (mut axis, mut p1, mut p2) = (Vec3A::X, Vec3A::ZERO, Vec3A::ZERO);
    let mut pen_depth = EpaPenetrationDepth::default();
    let status = pen_depth.penetration_depth_step_gjk(
        &support,
        support.convex_radius(),
        &triangle,
        0.0,
        DEFAULT_COLLISION_TOLERANCE,
        &mut axis,
        &mut p1,
        &mut p2,
    );
    assert_eq!(status, EpaStatus::Indeterminate);
    assert!(!pen_depth.penetration_depth_step_epa(
        &support,
        &triangle,
        DEFAULT_PENETRATION_TOLERANCE,
        &mut axis,
        &mut p1,
        &mut p2
    ));
}

#[test]
fn capsule_parallel_to_triangle_is_pushed_out_through_nearest_edge() {
    let v1 = v(-0.479988575, -1.36185002, 0.269966960);
    let v2 = v(-0.104996204, 0.388152480, 0.269967079);
    let v3 = v(-0.104996204, -1.36185002, 0.269966960);
    let triangle = TriangleShape::new(v1, v2, v3, 0.0);
    let radius = 0.37;
    let capsule = CapsuleShape::new(0.5, radius);

    let hits = collide_all(
        &triangle,
        &capsule,
        &Affine3A::IDENTITY,
        &Affine3A::IDENTITY,
        &CollideShapeSettings::default(),
    );
    // The capsule center is closest to edge v2 v3; the triangle is parallel to the capsule axis.
    let to_edge = v(v3.x, 0.0, v3.z);
    assert_eq!(hits.len(), 1);
    assert_vec_approx(
        hits[0].penetration_axis.normalize(),
        -to_edge / to_edge.length(),
        1.0e-6,
    );
    assert_approx(hits[0].penetration_depth, radius - to_edge.length(), 1.0e-6);
}

#[test]
fn capsule_parallel_to_triangle_is_pushed_out_along_triangle_normal() {
    let v1 = v(-0.0904417038, -4.72410202, 0.307858467);
    let v2 = v(-0.0904417038, 5.27589798, 0.307857513);
    let v3 = v(9.90955830, 5.27589798, 0.307864189);
    let triangle = TriangleShape::new(v1, v2, v3, 0.0);
    let radius = 0.42;
    let capsule = CapsuleShape::new(0.675, radius);

    let hits = collide_all(
        &triangle,
        &capsule,
        &Affine3A::IDENTITY,
        &Affine3A::IDENTITY,
        &CollideShapeSettings::default(),
    );
    assert_eq!(hits.len(), 1);
    assert_vec_approx(hits[0].penetration_axis.normalize(), Vec3A::NEG_Z, 1.0e-6);
    assert_approx(hits[0].penetration_depth, radius - v1.z, 1.0e-6);
}

#[test]
fn capsule_almost_touching_parallel_triangle_gets_triangle_normal() {
    let v1 = v(-0.474807739, 17.2921791, 0.212532043);
    let v2 = v(-0.474807739, -2.70782185, 0.212535858);
    let v3 = v(-0.857490540, -2.70782185, -0.711341858);
    let triangle = TriangleShape::new(v1, v2, v3, 0.0);
    let capsule = CapsuleShape::new(0.649999976, 0.5);
    let settings = CollideShapeSettings {
        max_separation_distance: 0.120000005,
        ..Default::default()
    };

    let hit = collide_closest(
        &capsule,
        &triangle,
        &Affine3A::IDENTITY,
        &Affine3A::IDENTITY,
        &settings,
    )
    .expect("hit");
    let normal = (v2 - v1).cross(v3 - v1).normalize();
    assert_vec_approx(-hit.penetration_axis.normalize(), normal, 1.0e-6);
    assert_approx(
        hit.penetration_depth,
        capsule.radius() + v1.dot(normal),
        1.0e-6,
    );
}

#[test]
fn cylinder_just_touching_parallel_triangle_is_pushed_along_triangle_normal() {
    let cylinder = CylinderShape::new(0.85, 0.25, 0.02);
    let cylinder_transform = translation(v(-42.8155518, -4.32299995, 12.1734285));
    let settings = CollideShapeSettings {
        max_separation_distance: 0.001,
        ..Default::default()
    };
    let mut collector = ClosestHitCollector::new();
    CollideConvexVsTriangles::new(
        &cylinder,
        Vec3A::ONE,
        Vec3A::ONE,
        &cylinder_transform,
        &Affine3A::IDENTITY,
        SubShapeId::EMPTY,
        &settings,
        &mut collector,
    )
    .collide(
        v(-42.7954292, -0.647318780, 12.4227943),
        v(-29.9111290, -0.647318780, 12.4227943),
        v(-42.7954292, -4.86970234, 12.4227943),
        0,
        SubShapeId::EMPTY,
    );
    let hit = collector.hit.expect("hit");
    assert!(hit.penetration_depth < 1.0e-4);
    assert!(is_close(
        hit.penetration_axis.normalize(),
        Vec3A::Z,
        1.0e-12
    ));
}

/// Hit of a unit box or sphere at x = 2.5 against a degenerate triangle.
fn degenerate_triangle_hit(sphere: bool, vertices: [Vec3A; 3]) -> CollideShapeResult {
    let transform = translation(v(2.5, 0.0, 0.0));
    let settings = CollideShapeSettings::default();
    let mut collector = ClosestHitCollector::new();
    let [v0, v1, v2] = vertices;
    if sphere {
        let shape = SphereShape::new(1.0);
        CollideSphereVsTriangles::new(
            &shape,
            Vec3A::ONE,
            Vec3A::ONE,
            &transform,
            &Affine3A::IDENTITY,
            SubShapeId::EMPTY,
            &settings,
            &mut collector,
        )
        .collide(v0, v1, v2, 0, SubShapeId::EMPTY);
    } else {
        let shape = BoxShape::new(Vec3A::ONE, DEFAULT_CONVEX_RADIUS);
        CollideConvexVsTriangles::new(
            &shape,
            Vec3A::ONE,
            Vec3A::ONE,
            &transform,
            &Affine3A::IDENTITY,
            SubShapeId::EMPTY,
            &settings,
            &mut collector,
        )
        .collide(v0, v1, v2, 0, SubShapeId::EMPTY);
    }
    collector.hit.expect("hit")
}

#[test]
fn box_and_sphere_collide_with_line_and_point_triangles() {
    let line = [Vec3A::ZERO, Vec3A::X, v(2.0, 0.0, 0.0)];
    let point = [v(3.0, 0.0, 0.0); 3];
    for sphere in [false, true] {
        let hit = degenerate_triangle_hit(sphere, line);
        assert_approx(hit.penetration_depth, 0.5, 1.0e-6);
        assert_vec_approx(hit.contact_point_on1, v(1.5, 0.0, 0.0), 1.0e-6);
        assert!(is_close(
            hit.penetration_axis.normalize(),
            Vec3A::NEG_X,
            1.0e-12
        ));

        let hit = degenerate_triangle_hit(sphere, point);
        assert_approx(hit.penetration_depth, 0.5, 1.0e-6);
        assert_vec_approx(hit.contact_point_on1, v(3.5, 0.0, 0.0), 1.0e-6);
        assert!(is_close(
            hit.penetration_axis.normalize(),
            Vec3A::X,
            1.0e-12
        ));
    }
}

#[test]
fn box_resting_on_hull_within_max_separation_gets_up_normal_at_every_angle() {
    let separation_distance = 0.001;
    let box_separation_from_hull = 0.5 * separation_distance;
    let hull_height = 0.25;

    let mut box_settings = BoxShapeSettings::new(v(0.25, 0.75, 0.375));
    box_settings.convex_radius = 0.0;
    let box_shape = box_settings.create().unwrap();
    let mut hull_points = Vec::new();
    for x in [-2.5, 2.5] {
        for y in [-hull_height, hull_height] {
            for z in [-1.5, 1.5] {
                hull_points.push(v(x, y, z));
            }
        }
    }
    let hull_shape = ConvexHullShapeSettings::with_convex_radius(hull_points, 0.0)
        .create()
        .unwrap();
    let settings = CollideShapeSettings {
        max_separation_distance: separation_distance,
        ..Default::default()
    };

    let mut angle = 0.0f32;
    for _ in 0..481 {
        // Slowly rotate both box and hull.
        angle += (45.0f32).to_radians() / 60.0;
        let hull_transform = Affine3A::from_rotation_y(angle);
        let box_local = translation(v(0.1, 1.0 + box_separation_from_hull, -0.5))
            * Affine3A::from_rotation_y((-45.0f32).to_radians());
        let box_transform = hull_transform * box_local;

        let hit = collide_closest(
            &*box_shape,
            &*hull_shape,
            &box_transform,
            &hull_transform,
            &settings,
        )
        .expect("hit");
        assert_approx(
            hit.contact_point_on1.y,
            hull_height + box_separation_from_hull,
            1.0e-3,
        );
        assert_approx(hit.contact_point_on2.y, hull_height, 1.0e-6);
        assert_vec_approx(
            hit.penetration_axis.normalize_or_zero(),
            Vec3A::NEG_Y,
            1.0e-3,
        );
    }
    assert!(angle >= 2.0 * PI);
}

const DISTANCES: [f32; 11] = [
    0.0, 0.5, 1.0, 5.0, 10.0, 50.0, 100.0, 500.0, 1000.0, 5000.0, 10000.0,
];

#[test]
fn box_vs_sphere_penetration_is_exact_for_any_max_separation_distance() {
    let (radius, half_extent) = (1.0, 10.0);
    let sphere = SphereShape::new(radius);
    let box_shape = BoxShape::new(Vec3A::splat(half_extent), DEFAULT_CONVEX_RADIUS);
    for x in DISTANCES {
        for max_separation in DISTANCES {
            let settings = CollideShapeSettings {
                max_separation_distance: max_separation,
                ..Default::default()
            };
            let hit = collide_closest(
                &box_shape,
                &sphere,
                &Affine3A::IDENTITY,
                &translation(v(x, 0.0, 0.0)),
                &settings,
            );
            let expected = half_extent - (x - radius);
            match hit {
                Some(hit) => assert_approx(expected, hit.penetration_depth, 1.0e-3),
                None => assert!(expected < -max_separation),
            }
        }
    }
}

#[test]
fn triangle_vs_box_penetration_is_exact_for_any_max_separation_distance() {
    let (triangle_x, half_extent) = (-0.1, 10.0);
    let triangle = TriangleShape::new(
        v(triangle_x, -10.0, 10.0),
        v(triangle_x, -10.0, -10.0),
        v(triangle_x, 10.0, 0.0),
        0.0,
    );
    let box_shape = BoxShape::new(Vec3A::splat(half_extent), DEFAULT_CONVEX_RADIUS);
    for x in DISTANCES {
        for max_separation in DISTANCES {
            let settings = CollideShapeSettings {
                max_separation_distance: max_separation,
                ..Default::default()
            };
            let hit = collide_closest(
                &triangle,
                &box_shape,
                &Affine3A::IDENTITY,
                &translation(v(x, 0.0, 0.0)),
                &settings,
            );
            let expected = triangle_x - (x - half_extent);
            match hit {
                Some(hit) => assert_approx(expected, hit.penetration_depth, 1.0e-3),
                None => assert!(expected < -max_separation),
            }
        }
    }
}

#[test]
fn triangle_tip_penetrating_triangle_is_pushed_out_along_its_normal() {
    let penetration = 0.01;
    // In the XZ plane around the origin.
    let t1 = TriangleShape::new(v(-1.0, 0.0, 1.0), v(1.0, 0.0, 1.0), v(0.0, 0.0, -1.0), 0.0);
    // In the XY plane with its tip just below the origin.
    let t2 = TriangleShape::new(
        v(-1.0, 1.0, 0.0),
        v(1.0, 1.0, 0.0),
        v(0.0, -penetration, 0.0),
        0.0,
    );

    let hit = collide_closest(
        &t1,
        &t2,
        &Affine3A::IDENTITY,
        &Affine3A::IDENTITY,
        &CollideShapeSettings::default(),
    )
    .expect("hit");
    assert_vec_approx(hit.contact_point_on1, Vec3A::ZERO, 1.0e-6);
    assert_vec_approx(hit.contact_point_on2, v(0.0, -penetration, 0.0), 1.0e-6);
    assert_approx(hit.penetration_depth, penetration, 1.0e-6);
    assert_vec_approx(hit.penetration_axis.normalize(), Vec3A::Y, 1.0e-6);
}

#[test]
fn per_leaf_collision_reports_one_hit_per_overlapping_pair_of_leaves() {
    use crate::collision::tests::active_edges::flat_mesh;
    use crate::shape::{CompoundShapeSettings, StaticCompoundShapeSettings};
    // Two 7 x 7 meshes side by side, and two spheres that each touch both meshes.
    let compound = |children: [(Vec3A, ShapeRef); 2]| -> ShapeRef {
        let mut settings = CompoundShapeSettings::default();
        for (p, shape) in children {
            settings.add_shape(p, Quat::IDENTITY, shape, 0);
        }
        StaticCompoundShapeSettings(settings).create().unwrap()
    };
    let meshes = compound([
        (Vec3A::new(-3.5, 0.0, 0.0), flat_mesh()),
        (Vec3A::new(3.5, 0.0, 0.0), flat_mesh()),
    ]);
    let sphere: ShapeRef = Arc::new(SphereShape::new(1.5));
    let spheres = compound([
        (Vec3A::new(-0.5, 0.0, 0.0), sphere.clone()),
        (Vec3A::new(0.5, 0.0, 0.0), sphere),
    ]);
    let place = |shape: &ShapeRef| Affine3A::from_translation((-shape.center_of_mass()).into());
    let settings = collide_with_all_settings();

    let mut all = AllHitCollector::new();
    collide_shape_vs_shape(
        &*meshes,
        &*spheres,
        Vec3A::ONE,
        Vec3A::ONE,
        &place(&meshes),
        &place(&spheres),
        SubShapeIdCreator::new(),
        SubShapeIdCreator::new(),
        &settings,
        &mut all,
        &DefaultShapeFilter,
    );
    assert!(all.hits.len() > 4, "{} hits", all.hits.len());

    for closest in [false, true] {
        let mut per_leaf = AllHitCollector::new();
        let collide = if closest {
            collide_shape_vs_shape_per_leaf::<ClosestHitCollector<_>>
        } else {
            collide_shape_vs_shape_per_leaf::<AnyHitCollector<_>>
        };
        collide(
            &meshes,
            &spheres,
            Vec3A::ONE,
            Vec3A::ONE,
            &place(&meshes),
            &place(&spheres),
            SubShapeIdCreator::new(),
            SubShapeIdCreator::new(),
            &settings,
            &mut per_leaf,
            &DefaultShapeFilter,
        );
        let mut pairs: Vec<_> = per_leaf
            .hits
            .iter()
            .map(|h| (h.sub_shape_id1.pop_id(1).0, h.sub_shape_id2.pop_id(1).0))
            .collect();
        pairs.sort();
        assert_eq!(pairs, [(0, 0), (0, 1), (1, 0), (1, 1)]);
        if closest {
            // The deepest point: a sphere centered on its mesh is in it by its full radius, the
            // other mesh starts 0.5 m away.
            for h in &per_leaf.hits {
                let own = h.sub_shape_id1.pop_id(1).0 == h.sub_shape_id2.pop_id(1).0;
                assert_approx(h.penetration_depth, if own { 1.5 } else { 1.0 }, 1.0e-3);
            }
        }
    }
}

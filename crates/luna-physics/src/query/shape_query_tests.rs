use std::sync::Arc;

use crate::body::{Activation, BodyCreationSettings, BodyId, MotionType};
use crate::collision::tests::active_edges::flat_mesh_settings;
use crate::collision::{
    ActiveEdgeMode, AllHitCollector, BackFaceMode, ClosestHitCollector, ClosestHitPerBodyCollector,
    CollectFacesMode, CollideShapeResult, CollideShapeSettings, DefaultShapeFilter, ShapeCast,
    ShapeCastResult, ShapeCastSettings,
};
use crate::layers::NoFilter;
use crate::layers::tests::{layers, test_layer_setup};
use crate::math::{Affine3A, PI, Quat, RVec3, Vec3A, to_rvec3};
use crate::query::NarrowPhaseQuery;
use crate::shape::ShapeSettings;
use crate::shape::{
    BoxShape, ScaledShape, ShapeRef, SphereShape, StaticCompoundShape, StaticCompoundShapeSettings,
};
use crate::test_util::{assert_approx, assert_vec_approx};
use crate::world::PhysicsWorld;

fn test_world() -> PhysicsWorld {
    let (bp, obj_vs_bp, pairs) = test_layer_setup();
    PhysicsWorld::new(64, bp, obj_vs_bp, pairs)
}

fn static_body(w: &mut PhysicsWorld, shape: ShapeRef, p: Vec3A, r: Quat) -> BodyId {
    let s = BodyCreationSettings::new(
        shape,
        to_rvec3(p),
        r,
        MotionType::Static,
        layers::NON_MOVING,
    );
    w.create_and_add_body(&s, Activation::DontActivate).unwrap()
}

fn translation(x: f32, y: f32) -> Affine3A {
    Affine3A::from_translation(glam::Vec3::new(x, y, 0.0))
}

fn deepest_point_settings() -> ShapeCastSettings {
    let mut s = ShapeCastSettings {
        return_deepest_point: true,
        ..Default::default()
    };
    s.set_back_face_mode(BackFaceMode::CollideWithBackFaces);
    s
}

fn cast(
    w: &PhysicsWorld,
    cast: &ShapeCast,
    s: &ShapeCastSettings,
    collector: &mut crate::collision::CastShapeCollector,
) {
    w.narrow_phase_query().cast_shape(
        cast,
        s,
        RVec3::ZERO,
        collector,
        &NoFilter,
        &NoFilter,
        &NoFilter,
        &DefaultShapeFilter,
    );
}

#[test]
fn a_cast_starting_inside_a_body_reports_the_penetration_at_fraction_zero() {
    let mut w = test_world();
    let scaled_box: ShapeRef = Arc::new(ScaledShape::new(
        Arc::new(BoxShape::new(Vec3A::ONE, 0.05)),
        Vec3A::new(10.0, 1.0, 1.0),
    ));
    let rotation = Quat::from_axis_angle(glam::Vec3::Z, 0.5 * PI);
    let body = static_body(&mut w, scaled_box, Vec3A::new(0.0, 1.0, 0.0), rotation);
    let spheres: [(ShapeRef, Vec3A); 2] = [
        (Arc::new(SphereShape::new(1.0)), Vec3A::ONE),
        (
            Arc::new(ScaledShape::new(
                Arc::new(SphereShape::new(0.1)),
                Vec3A::splat(5.0),
            )),
            Vec3A::splat(2.0),
        ),
    ];
    for (shape, scale) in spheres {
        let shape_cast = ShapeCast::new(&*shape, scale, translation(0.0, 11.0), Vec3A::Y);
        let mut c = AllHitCollector::<ShapeCastResult>::default();
        cast(&w, &shape_cast, &deepest_point_settings(), &mut c);
        assert_eq!(c.hits.len(), 1);
        let r = &c.hits[0];
        assert_eq!(r.body_id2, body);
        assert_approx(r.fraction, 0.0, 1.0e-6);
        assert_vec_approx(r.penetration_axis.normalize(), -Vec3A::Y, 1.0e-3);
        assert_approx(r.penetration_depth, 1.0, 1.0e-5);
        assert_vec_approx(r.contact_point_on1, Vec3A::new(0.0, 10.0, 0.0), 1.0e-3);
        assert_vec_approx(r.contact_point_on2, Vec3A::new(0.0, 11.0, 0.0), 1.0e-3);
        assert!(!r.is_back_face_hit);
    }
}

#[test]
fn a_cast_through_a_row_of_slabs_finds_the_first_hit_and_sorts_by_depth() {
    let mut w = test_world();
    let slab: ShapeRef = Arc::new(BoxShape::new(Vec3A::new(0.1, 2.0, 2.0), 0.05));
    let bodies: Vec<BodyId> = (0..10)
        .map(|i| {
            let p = Vec3A::new(0.1 + 0.2 * i as f32, 0.0, 0.0);
            static_body(&mut w, slab.clone(), p, Quat::IDENTITY)
        })
        .collect();
    let mut s = deepest_point_settings();
    s.collision_tolerance = 1.0e-5;
    s.penetration_tolerance = 1.0e-5;
    let sphere = SphereShape::new(1.0);

    for (start, dir, body, fraction, point, tolerance) in [
        (-5.0, 10.0, bodies[0], 0.4, 0.0, 2.0e-3),
        (5.0, -10.0, bodies[9], 0.2, 2.0, 4.0e-4),
    ] {
        let shape_cast = ShapeCast::new(
            &sphere,
            Vec3A::ONE,
            translation(start, 0.0),
            Vec3A::new(dir, 0.0, 0.0),
        );
        let mut c = ClosestHitCollector::<ShapeCastResult>::default();
        cast(&w, &shape_cast, &s, &mut c);
        let hit = c.hit.expect("the cast hits a slab");
        assert_eq!(hit.body_id2, body);
        assert_approx(hit.fraction, fraction, 1.0e-4);
        let along = Vec3A::new(dir.signum(), 0.0, 0.0);
        assert!(hit.penetration_axis.normalize().dot(along) > 1f32.to_radians().cos());
        assert_approx(hit.penetration_depth, 0.0, 1.0e-5);
        assert_vec_approx(
            hit.contact_point_on1,
            Vec3A::new(point, 0.0, 0.0),
            tolerance,
        );
        assert_vec_approx(
            hit.contact_point_on2,
            Vec3A::new(point, 0.0, 0.0),
            tolerance,
        );
    }

    let shape_cast = ShapeCast::new(
        &sphere,
        Vec3A::ONE,
        translation(1.05, 0.0),
        Vec3A::new(10.0, 0.0, 0.0),
    );
    let mut c = AllHitCollector::<ShapeCastResult>::default();
    cast(&w, &shape_cast, &s, &mut c);
    c.sort();
    assert_eq!(c.hits.len(), 10);
    let r = &c.hits[0];
    assert_eq!(r.body_id2, bodies[5]);
    assert_approx(r.fraction, 0.0, 1.0e-6);
    assert_approx(r.penetration_depth, 1.05, 1.0e-5);
    assert_vec_approx(r.contact_point_on1, Vec3A::new(2.05, 0.0, 0.0), 2.0e-5);
    assert_vec_approx(r.contact_point_on2, Vec3A::new(1.0, 0.0, 0.0), 2.0e-5);
}

#[test]
fn the_closest_hit_per_body_collector_keeps_one_hit_per_compound_body() {
    let mut w = test_world();
    let mut settings = StaticCompoundShapeSettings::new();
    let slab: ShapeRef = Arc::new(BoxShape::new(Vec3A::new(0.05, 0.5, 0.5), 0.05));
    for i in 0..10 {
        let p = Vec3A::new(0.1 * i as f32 - 0.45, 0.0, 0.0);
        settings.0.add_shape(p, Quat::IDENTITY, slab.clone(), 0);
    }
    let compound: ShapeRef = Arc::new(StaticCompoundShape::new(&settings).unwrap());
    let b1 = static_body(&mut w, compound.clone(), Vec3A::ZERO, Quat::IDENTITY);
    let b2 = static_body(&mut w, compound, Vec3A::X, Quat::IDENTITY);
    let sphere = SphereShape::new(0.1);
    let settings = ShapeCastSettings::default();
    let shape_cast = ShapeCast::new(
        &sphere,
        Vec3A::ONE,
        translation(-1.0, 0.0),
        Vec3A::new(3.0, 0.0, 0.0),
    );

    let mut all = AllHitCollector::<ShapeCastResult>::default();
    cast(&w, &shape_cast, &settings, &mut all);
    all.sort();
    assert_eq!(all.hits.len(), 20);
    for (i, h) in all.hits.iter().enumerate() {
        assert_eq!(h.body_id2, if i < 10 { b1 } else { b2 });
        let x = -0.5 + 0.1 * i as f32;
        assert_vec_approx(h.contact_point_on1, Vec3A::new(x, 0.0, 0.0), 1.0e-5);
    }

    let mut closest = ClosestHitPerBodyCollector::<ShapeCastResult>::default();
    cast(&w, &shape_cast, &settings, &mut closest);
    closest.sort();
    assert_eq!(closest.hits.len(), 2);
    assert_eq!(closest.hits[0].body_id2, b1);
    assert_vec_approx(
        closest.hits[0].contact_point_on1,
        Vec3A::new(-0.5, 0.0, 0.0),
        1.0e-5,
    );
    assert_eq!(closest.hits[1].body_id2, b2);
    assert_vec_approx(
        closest.hits[1].contact_point_on1,
        Vec3A::new(0.5, 0.0, 0.0),
        1.0e-5,
    );
}

#[test]
fn collide_shape_reports_each_overlapping_body_relative_to_the_base_offset() {
    let mut w = test_world();
    let unit_sphere = || -> ShapeRef { Arc::new(SphereShape::new(1.0)) };
    let a = static_body(
        &mut w,
        unit_sphere(),
        Vec3A::new(100.0, 0.0, 0.0),
        Quat::IDENTITY,
    );
    let b = static_body(
        &mut w,
        unit_sphere(),
        Vec3A::new(102.5, 0.0, 0.0),
        Quat::IDENTITY,
    );
    static_body(
        &mut w,
        unit_sphere(),
        Vec3A::new(110.0, 0.0, 0.0),
        Quat::IDENTITY,
    );
    let probe = SphereShape::new(1.0);
    let base = RVec3::new(100.0, 0.0, 0.0);
    // At x = 101.25 the probe overlaps the first two spheres by 0.75 each.
    let transform = translation(1.25, 0.0);
    let collide = |s: &CollideShapeSettings| {
        let mut c = AllHitCollector::<CollideShapeResult>::default();
        w.narrow_phase_query().collide_shape(
            &probe,
            Vec3A::ONE,
            &transform,
            s,
            base,
            &mut c,
            &NoFilter,
            &NoFilter,
            &NoFilter,
            &DefaultShapeFilter,
        );
        c.hits.sort_by_key(|h| h.body_id2);
        c.hits
    };

    let hits = collide(&CollideShapeSettings::default());
    assert_eq!(
        hits.iter().map(|h| h.body_id2).collect::<Vec<_>>(),
        vec![a, b]
    );
    assert_approx(hits[0].penetration_depth, 0.75, 1.0e-4);
    assert_vec_approx(hits[0].contact_point_on2, Vec3A::new(1.0, 0.0, 0.0), 1.0e-4);
    assert_vec_approx(hits[1].contact_point_on2, Vec3A::new(1.5, 0.0, 0.0), 1.0e-4);

    let far = CollideShapeSettings {
        max_separation_distance: 7.0,
        ..Default::default()
    };
    assert_eq!(
        collide(&far).len(),
        3,
        "within the max separation distance counts"
    );
}

#[test]
fn collide_shape_with_internal_edge_removal_drops_hits_on_edges_shared_with_touched_faces() {
    let mut w = test_world();
    let mut mesh = flat_mesh_settings();
    // Every edge active: nothing but the removal keeps the internal edges out.
    mesh.active_edge_cos_threshold_angle = -1.0;
    static_body(&mut w, mesh.create().unwrap(), Vec3A::ZERO, Quat::IDENTITY);
    // 0.05 deep, and reaching 0.02 over the internal edge at x = 0.5: the triangles past it are
    // only touched on that edge, which pushes sideways.
    let probe = BoxShape::new(Vec3A::new(0.5, 0.5, 0.3), 0.0);
    let transform = Affine3A::from_translation(glam::Vec3::new(0.02, 0.45, 0.0));
    let settings = CollideShapeSettings {
        active_edge_mode: ActiveEdgeMode::CollideWithAll,
        collect_faces_mode: CollectFacesMode::CollectFaces,
        ..Default::default()
    };
    let collide = |remove: bool| {
        let mut c = AllHitCollector::<CollideShapeResult>::default();
        let q = w.narrow_phase_query();
        let f = if remove {
            NarrowPhaseQuery::collide_shape_with_internal_edge_removal
        } else {
            NarrowPhaseQuery::collide_shape
        };
        f(
            &q,
            &probe,
            Vec3A::ONE,
            &transform,
            &settings,
            RVec3::ZERO,
            &mut c,
            &NoFilter,
            &NoFilter,
            &NoFilter,
            &DefaultShapeFilter,
        );
        c.hits
    };
    let is_up = |h: &CollideShapeResult| -h.penetration_axis.normalize().y > 0.999;

    let all = collide(false);
    assert!(all.iter().any(|h| !is_up(h)), "a sideways hit on the edge");
    let kept = collide(true);
    assert!(!kept.is_empty());
    assert!(kept.iter().all(is_up), "{kept:?}");
    for h in &kept {
        assert_approx(h.penetration_depth, 0.05, 1.0e-4);
    }
}

#[test]
fn a_capsule_cast_starting_inside_stacked_mesh_bodies_reports_the_deepest_hit_at_fraction_0() {
    use crate::collision::CollisionCollector;
    use crate::geometry::Triangle;
    use crate::shape::{CapsuleShape, MeshShapeSettings};
    // A 10 x 10 grid of 0.1 m quads.
    let (n, s) = (10, 0.1);
    let mut triangles = Vec::new();
    for z in 0..n {
        for x in 0..n {
            let fx = s * x as f32 - s * n as f32 / 2.0;
            let fz = s * z as f32 - s * n as f32 / 2.0;
            triangles.push(Triangle::new(
                [fx, 0.0, fz],
                [fx, 0.0, fz + s],
                [fx + s, 0.0, fz + s],
            ));
            triangles.push(Triangle::new(
                [fx, 0.0, fz],
                [fx + s, 0.0, fz + s],
                [fx + s, 0.0, fz],
            ));
        }
    }
    let mesh = MeshShapeSettings::from_triangles(&triangles, Vec::new())
        .create()
        .unwrap();
    // Two copies, the lower one is never the deepest; the same compound again a little lower.
    let mut compound = StaticCompoundShapeSettings::new();
    compound.add_shape(Vec3A::ZERO, Quat::IDENTITY, mesh.clone(), 0);
    compound.add_shape(Vec3A::new(0.0, -0.01, 0.0), Quat::IDENTITY, mesh, 0);
    let compound = compound.create().unwrap();
    let mut w = test_world();
    static_body(&mut w, compound.clone(), Vec3A::ZERO, Quat::IDENTITY);
    static_body(&mut w, compound, Vec3A::new(0.0, -0.1, 0.0), Quat::IDENTITY);

    let settings = ShapeCastSettings {
        return_deepest_point: true,
        ..Default::default()
    };
    let (half_height, radius, offset) = (2.0, 1.0, 0.1);
    let capsule = CapsuleShape::new(half_height, radius);
    // A long cast makes the box tests inside the mesh return small negative fractions, which
    // must not be mistaken for penetration depths.
    let shape_cast = ShapeCast::new(
        &capsule,
        Vec3A::ONE,
        translation(0.0, half_height + offset),
        Vec3A::new(0.0, -100.0, 0.0),
    );

    let mut closest = ClosestHitCollector::new();
    cast(&w, &shape_cast, &settings, &mut closest);
    let hit = closest.hit.expect("hit");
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
    cast(&w, &shape_cast, &settings, &mut first);
    assert_eq!(first.0, 1);
}

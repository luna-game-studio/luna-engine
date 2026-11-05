//! Queries against soft bodies through their shape: rays, points, shape collision and casts,
//! triangles.

use std::ops::ControlFlow;

use super::*;
use crate::collision::{
    AllHitCollector, BackFaceMode, ClosestHitCollector, CollideShapeSettings, DefaultShapeFilter,
    RayCastResult, RayCastSettings, ShapeCast, ShapeCastSettings,
};
use crate::geometry::Plane;
use crate::geometry::closest_point::barycentric_triangle;
use crate::layers::NoFilter;
use crate::query::RRayCast;
use crate::shape::SphereShape;

/// A 1 x 1 cloth of 4 x 4 quads at height `y`, faces up, in zero gravity.
fn cloth_world(y: f32, double_sided: bool) -> (Ctx, BodyId) {
    let mut c = Ctx::default();
    c.zero_gravity();
    let mut s = create_cloth(
        5,
        5,
        0.25,
        |_, _| 1.0,
        VertexAttributes::default(),
        BendType::None,
    );
    s.optimize();
    let mut sb = SoftBodyCreationSettings::new(
        Arc::new(s),
        RVec3::new(0.0, y as crate::math::Real, 0.0),
        Quat::IDENTITY,
        layers::MOVING,
    );
    sb.faces_double_sided = double_sided;
    let id = add_soft_body(&mut c, &sb);
    (c, id)
}

fn closest_ray_hit(c: &Ctx, origin: Vec3A, direction: Vec3A) -> Option<RayCastResult> {
    let mut hit = RayCastResult::default();
    c.w.narrow_phase_query()
        .cast_ray(
            &RRayCast::new(to_rvec3(origin), direction),
            &mut hit,
            &NoFilter,
            &NoFilter,
            &NoFilter,
        )
        .then_some(hit)
}

/// The face a sub shape id names, in world space.
fn face_in_world(c: &Ctx, id: BodyId, sub_shape_id: crate::shape::SubShapeId) -> [Vec3A; 3] {
    let body = c.body(id);
    let shape = body.shape().downcast_ref::<SoftBodyShape>().unwrap();
    let face = soft(c, id).faces()[shape.face_index(sub_shape_id) as usize];
    face.vertex.map(|v| vertex_position(c, id, v as usize))
}

#[test]
fn a_ray_hits_a_cloth_on_the_face_below_it() {
    let (c, id) = cloth_world(1.0, false);
    let origin = Vec3A::new(0.1, 3.0, -0.2);
    let hit = closest_ray_hit(&c, origin, Vec3A::new(0.0, -4.0, 0.0)).expect("the ray hits");
    assert_eq!(hit.body_id, id);
    assert_approx(hit.fraction, 0.5, 1.0e-6);
    // The hit point lies on the face the sub shape id names.
    let point = origin + hit.fraction * Vec3A::new(0.0, -4.0, 0.0);
    let [a, b, d] = face_in_world(&c, id, hit.sub_shape_id2);
    let (u, v, w, _) = barycentric_triangle(a - point, b - point, d - point);
    assert!(u >= -1.0e-6 && v >= -1.0e-6 && w >= -1.0e-6);
    assert_approx(u + v + w, 1.0, 1.0e-6);
}

#[test]
fn a_ray_follows_a_falling_cloth() {
    let (mut c, id) = cloth_world(1.0, false);
    c.w.set_gravity(Vec3A::new(0.0, -9.81, 0.0));
    c.simulate(0.5);
    let y = vertex_position(&c, id, 12).y;
    assert!(y < 0.0);
    let hit = closest_ray_hit(&c, Vec3A::new(0.0, 3.0, 0.0), Vec3A::new(0.0, -10.0, 0.0)).unwrap();
    assert_approx(3.0 - 10.0 * hit.fraction, y, 1.0e-4);
}

#[test]
fn back_faces_are_skipped_unless_the_faces_are_double_sided() {
    let mut settings = RayCastSettings::default();
    settings.set_back_face_mode(BackFaceMode::IgnoreBackFaces);
    let from_below = RRayCast::new(RVec3::new(0.1, -1.0, 0.1), Vec3A::new(0.0, 4.0, 0.0));
    for double_sided in [false, true] {
        let (c, id) = cloth_world(1.0, double_sided);
        let mut hits = AllHitCollector::new();
        c.w.narrow_phase_query().cast_ray_with_collector(
            &from_below,
            &settings,
            &mut hits,
            &NoFilter,
            &NoFilter,
            &NoFilter,
            &DefaultShapeFilter,
        );
        assert_eq!(hits.hits.len(), usize::from(double_sided));
        if double_sided {
            assert_eq!(hits.hits[0].body_id, id);
            assert_approx(hits.hits[0].fraction, 0.5, 1.0e-6);
        }
        // The closest hit query always sees both sides.
        assert!(closest_ray_hit(&c, Vec3A::new(0.1, -1.0, 0.1), Vec3A::Y * 4.0).is_some());
    }
}

#[test]
fn points_inside_a_closed_soft_body_collide() {
    let mut c = Ctx::default();
    c.zero_gravity();
    let sb = SoftBodyCreationSettings::new(
        Arc::new(SoftBodySharedSettings::create_cube(5, 0.25)),
        RVec3::new(3.0, 0.0, 0.0),
        Quat::IDENTITY,
        layers::MOVING,
    );
    let id = add_soft_body(&mut c, &sb);
    let inside = |p: Vec3A| {
        let mut hits = AllHitCollector::new();
        c.w.narrow_phase_query().collide_point(
            to_rvec3(p),
            &mut hits,
            &NoFilter,
            &NoFilter,
            &NoFilter,
            &DefaultShapeFilter,
        );
        hits.hits.iter().any(|h| h.body_id == id)
    };
    assert!(inside(Vec3A::new(3.1, 0.2, -0.3)));
    assert!(!inside(Vec3A::new(3.6, 0.0, 0.0)));
}

#[test]
fn shapes_collide_with_and_sweep_onto_a_cloth() {
    let (c, id) = cloth_world(1.0, false);
    let sphere = SphereShape::new(0.2);

    // A sphere half way through the cloth.
    let mut hits = AllHitCollector::new();
    c.w.narrow_phase_query().collide_shape(
        &sphere,
        Vec3A::ONE,
        &crate::math::Affine3A::from_translation(glam::Vec3::new(0.05, 1.1, 0.05)),
        &CollideShapeSettings::default(),
        RVec3::ZERO,
        &mut hits,
        &NoFilter,
        &NoFilter,
        &NoFilter,
        &DefaultShapeFilter,
    );
    // The face below the center is 0.1 deep, faces beside it touch less.
    assert!(hits.hits.iter().all(|h| h.body_id2 == id));
    let deepest = hits
        .hits
        .iter()
        .map(|h| h.penetration_depth)
        .fold(f32::MIN, f32::max);
    assert_approx(deepest, 0.1, 1.0e-4);

    // A sphere falling onto the cloth touches it after 1.8 of its 2 m.
    let cast = ShapeCast::new(
        &sphere,
        Vec3A::ONE,
        crate::math::Affine3A::from_translation(glam::Vec3::new(0.05, 3.0, 0.05)),
        Vec3A::new(0.0, -2.0, 0.0),
    );
    let mut closest = ClosestHitCollector::new();
    c.w.narrow_phase_query().cast_shape(
        &cast,
        &ShapeCastSettings::default(),
        RVec3::ZERO,
        &mut closest,
        &NoFilter,
        &NoFilter,
        &NoFilter,
        &DefaultShapeFilter,
    );
    let hit = closest.hit.expect("the sphere hits the cloth");
    assert_eq!(hit.body_id2, id);
    assert_approx(hit.fraction, 0.9, 1.0e-4);
}

#[test]
fn a_soft_body_shape_hands_out_its_faces_and_has_no_buoyancy() {
    let (c, id) = cloth_world(1.0, false);
    let body = c.body(id);
    let mut triangles = Vec::new();
    body.shape().get_triangles(
        &crate::geometry::AABox::new(Vec3A::splat(-100.0), Vec3A::splat(100.0)),
        crate::math::to_vec3a(body.center_of_mass_position()),
        body.rotation(),
        Vec3A::ONE,
        &mut |t, _| {
            triangles.push(*t);
            ControlFlow::Continue(())
        },
    );
    assert_eq!(triangles.len(), soft(&c, id).faces().len());
    for t in &triangles {
        for p in t {
            assert_approx(p.y, 1.0, 1.0e-6);
        }
        // Faces point up.
        assert!((t[1] - t[0]).cross(t[2] - t[0]).y > 0.0);
    }
    let shape = body.shape();
    assert_eq!(shape.sub_shape_id_bits_recursive(), 5);
    let submerged = shape.submerged_volume(
        &crate::math::Affine3A::IDENTITY,
        Vec3A::ONE,
        &Plane::new(Vec3A::Y, -10.0),
    );
    assert_eq!(submerged.submerged_volume, 0.0);
}

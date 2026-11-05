use std::sync::Arc;

use super::*;
use crate::body::{Activation, BodyCreationSettings, IgnoreSingleBodyFilter, MotionType};
use crate::collision::{AllHitCollector, ClosestHitCollector, DefaultShapeFilter};
use crate::layers::tests::{layers, test_layer_setup};
use crate::layers::{NoFilter, SpecifiedObjectLayerFilter};
use crate::material::{MaterialRef, PhysicsMaterialSimple};
use crate::math::{Affine3A, PI, Quat, to_rvec3};
use crate::shape::{BoxShapeSettings, ShapeRef, ShapeSettings, SphereShape};
use crate::test_util::{assert_approx, assert_vec_approx};
use crate::world::PhysicsWorld;

fn test_world() -> PhysicsWorld {
    let (bp, obj_vs_bp, pairs) = test_layer_setup();
    PhysicsWorld::new(64, bp, obj_vs_bp, pairs)
}

fn sphere_at(
    w: &mut PhysicsWorld,
    p: Vec3A,
    radius: f32,
    layer: crate::layers::ObjectLayer,
) -> BodyId {
    let shape: ShapeRef = Arc::new(SphereShape::new(radius));
    let motion = if layer == layers::NON_MOVING {
        MotionType::Static
    } else {
        MotionType::Dynamic
    };
    let s = BodyCreationSettings::new(shape, to_rvec3(p), Quat::IDENTITY, motion, layer);
    w.create_and_add_body(&s, Activation::DontActivate).unwrap()
}

fn to_r(v: Vec3A) -> RVec3 {
    to_rvec3(v)
}

#[test]
fn transformed_shape_places_the_shape_and_answers_rays_normals_and_materials() {
    let half_extents = Vec3A::new(0.5, 1.0, 1.5);
    let scale = Vec3A::new(-2.0, 3.0, 4.0);
    let rt_translation = Vec3A::new(1.0, 3.0, 5.0);
    let rt_rotation = Quat::from_axis_angle(glam::Vec3::new(1.0, 2.0, 3.0).normalize(), 0.25 * PI);
    let translation = Vec3A::new(13.0, 9.0, 7.0);
    let rotation = Quat::from_axis_angle(glam::Vec3::Y, 0.5 * PI);
    let material: MaterialRef = Arc::new(PhysicsMaterialSimple::new(
        "Test Material",
        [255, 0, 0, 255],
    ));

    let mut box_settings = BoxShapeSettings::new(half_extents);
    box_settings.convex_radius = 0.0;
    box_settings.material = Some(material.clone());
    let shape = box_settings.create().unwrap();

    let mut w = test_world();
    let s = BodyCreationSettings::new(
        shape.clone(),
        to_r(translation),
        rotation,
        MotionType::Static,
        layers::NON_MOVING,
    );
    let body = w.create_and_add_body(&s, Activation::DontActivate).unwrap();

    let mut collector = AllHitCollector::new();
    w.narrow_phase_query().collect_transformed_shapes(
        &AABox::biggest(),
        &mut collector,
        &NoFilter,
        &NoFilter,
        &NoFilter,
    );
    assert_eq!(collector.hits.len(), 1);
    let mut ts = collector.hits.pop().unwrap();
    assert!(Arc::ptr_eq(&ts.shape, &shape));
    assert_eq!(ts.body_id, body);
    assert!(ts.world_transform().abs_diff_eq(
        Affine3A::from_rotation_translation(rotation, translation.into()),
        1.0e-5
    ));

    // Place it the way a scaled, rotated and translated decoration under the body would.
    let calc = Affine3A::from_rotation_translation(rotation, translation.into())
        * Affine3A::from_rotation_translation(rt_rotation, rt_translation.into())
        * Affine3A::from_scale(scale.into());
    ts.set_world_transform_matrix(&calc);
    assert!(ts.world_transform().abs_diff_eq(calc, 1.0e-5));

    let bounds = ts.world_space_bounds();
    for i in 0..8 {
        let corner = Vec3A::new(
            if i & 1 == 0 { -0.99 } else { 0.99 },
            if i & 2 == 0 { -0.99 } else { 0.99 },
            if i & 4 == 0 { -0.99 } else { 0.99 },
        ) * half_extents;
        assert!(bounds.contains(calc.transform_point3a(corner)));
        assert!(!bounds.contains(calc.transform_point3a(2.0 * corner)));
    }

    let point_on_box = Vec3A::new(half_extents.x - 0.01, half_extents.y - 0.01, half_extents.z);
    let normal_on_box = Vec3A::Z;
    let dir_local = Vec3A::new(1.0, 1.0, -1.0);
    let start = calc.transform_point3a(point_on_box - dir_local);
    let end = calc.transform_point3a(point_on_box + dir_local);
    let ray = RRayCast::new(to_r(start), end - start);
    let mut hit = RayCastResult::default();
    assert!(ts.cast_ray(&ray, &mut hit));
    assert_approx(hit.fraction, 0.5, 1.0e-5);
    assert_eq!(hit.body_id, body);
    assert!(Arc::ptr_eq(ts.material(hit.sub_shape_id2), &material));
    let normal = ts.world_space_surface_normal(hit.sub_shape_id2, ray.point_on_ray(hit.fraction));
    let expected = (calc.matrix3.inverse().transpose() * normal_on_box).normalize();
    assert_vec_approx(normal, expected, 1.0e-5);

    ts.set_world_transform_matrix(&Affine3A::IDENTITY);
    assert!(ts.world_transform().abs_diff_eq(Affine3A::IDENTITY, 1.0e-6));
    ts.set_world_transform_matrix(&calc);
    assert!(ts.world_transform().abs_diff_eq(calc, 1.0e-5));
}

#[test]
fn closest_ray_hit_goes_through_bodies_and_respects_filters() {
    let mut w = test_world();
    let near = sphere_at(&mut w, Vec3A::new(5.0, 0.0, 0.0), 1.0, layers::MOVING);
    let far = sphere_at(&mut w, Vec3A::new(10.0, 0.0, 0.0), 1.0, layers::NON_MOVING);
    // Bounds on the ray but the sphere itself is missed.
    let _miss = sphere_at(&mut w, Vec3A::new(2.0, 0.9, 0.9), 1.0, layers::MOVING);

    let q = w.narrow_phase_query();
    let ray = RRayCast::new(RVec3::ZERO, Vec3A::new(20.0, 0.0, 0.0));
    let mut hit = RayCastResult::default();
    assert!(q.cast_ray(&ray, &mut hit, &NoFilter, &NoFilter, &NoFilter));
    assert_eq!(hit.body_id, near);
    assert_approx(hit.fraction, 4.0 / 20.0, 1.0e-5);
    let n = w
        .body(near)
        .unwrap()
        .world_space_surface_normal(hit.sub_shape_id2, ray.point_on_ray(hit.fraction));
    assert_vec_approx(n, -Vec3A::X, 1.0e-5);

    let mut hit = RayCastResult::default();
    assert!(q.cast_ray(
        &ray,
        &mut hit,
        &NoFilter,
        &NoFilter,
        &IgnoreSingleBodyFilter(near)
    ));
    assert_eq!(hit.body_id, far);
    assert_approx(hit.fraction, 9.0 / 20.0, 1.0e-5);

    let mut hit = RayCastResult::default();
    assert!(q.cast_ray(
        &ray,
        &mut hit,
        &NoFilter,
        &SpecifiedObjectLayerFilter(layers::NON_MOVING),
        &NoFilter
    ));
    assert_eq!(hit.body_id, far);

    // Hits further than the incoming fraction are not considered.
    let mut hit = RayCastResult {
        fraction: 0.1,
        ..Default::default()
    };
    assert!(!q.cast_ray(&ray, &mut hit, &NoFilter, &NoFilter, &NoFilter));
    assert_eq!(hit.fraction, 0.1);

    let mut all = AllHitCollector::new();
    q.cast_ray_with_collector(
        &ray,
        &Default::default(),
        &mut all,
        &NoFilter,
        &NoFilter,
        &NoFilter,
        &DefaultShapeFilter,
    );
    all.sort();
    let ids: Vec<_> = all.hits.iter().map(|h| h.body_id).collect();
    assert_eq!(ids, vec![near, far]);

    let mut closest = ClosestHitCollector::new();
    q.cast_ray_with_collector(
        &ray,
        &Default::default(),
        &mut closest,
        &NoFilter,
        &NoFilter,
        &NoFilter,
        &DefaultShapeFilter,
    );
    assert_eq!(closest.hit.unwrap().body_id, near);
}

#[test]
fn removed_bodies_are_not_hit() {
    let mut w = test_world();
    let id = sphere_at(&mut w, Vec3A::new(5.0, 0.0, 0.0), 1.0, layers::MOVING);
    let ray = RRayCast::new(RVec3::ZERO, Vec3A::new(20.0, 0.0, 0.0));
    let mut hit = RayCastResult::default();
    assert!(
        w.narrow_phase_query()
            .cast_ray(&ray, &mut hit, &NoFilter, &NoFilter, &NoFilter)
    );
    w.remove_body(id);
    let mut hit = RayCastResult::default();
    assert!(
        !w.narrow_phase_query()
            .cast_ray(&ray, &mut hit, &NoFilter, &NoFilter, &NoFilter)
    );
}

#[test]
fn collide_point_reports_every_body_containing_the_point() {
    let mut w = test_world();
    let a = sphere_at(&mut w, Vec3A::ZERO, 2.0, layers::MOVING);
    let b = sphere_at(&mut w, Vec3A::new(1.0, 0.0, 0.0), 2.0, layers::NON_MOVING);
    let _c = sphere_at(&mut w, Vec3A::new(5.0, 0.0, 0.0), 2.0, layers::MOVING);
    let q = w.narrow_phase_query();

    let mut all = AllHitCollector::new();
    let p = to_r(Vec3A::new(0.5, 0.0, 0.0));
    q.collide_point(
        p,
        &mut all,
        &NoFilter,
        &NoFilter,
        &NoFilter,
        &DefaultShapeFilter,
    );
    let mut ids: Vec<_> = all.hits.iter().map(|h| h.body_id).collect();
    ids.sort();
    assert_eq!(ids, vec![a, b]);

    let mut all = AllHitCollector::new();
    q.collide_point(
        p,
        &mut all,
        &NoFilter,
        &NoFilter,
        &IgnoreSingleBodyFilter(a),
        &DefaultShapeFilter,
    );
    assert_eq!(
        all.hits.iter().map(|h| h.body_id).collect::<Vec<_>>(),
        vec![b]
    );

    // Inside the bounds corner but outside the sphere.
    let mut all = AllHitCollector::new();
    q.collide_point(
        to_r(Vec3A::splat(-1.9)),
        &mut all,
        &NoFilter,
        &NoFilter,
        &NoFilter,
        &DefaultShapeFilter,
    );
    assert!(all.hits.is_empty());
}

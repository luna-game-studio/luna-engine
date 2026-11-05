//! Behavior of decorated, compound, plane and empty shapes: scale validity, sub shape ids, ray
//! casts, point queries and shape vs shape collision.

use std::f32::consts::PI;
use std::sync::Arc;

use crate::collision::{
    AllHitCollector, CollidePointResult, CollideShapeResult, CollideShapeSettings,
    DefaultShapeFilter, RayCast, RayCastResult, ShapeCast, ShapeCastResult, ShapeCastSettings,
    cast_shape_vs_shape_world_space, collide_shape_vs_shape,
};
use crate::geometry::AABox;
use crate::geometry::Plane;
use crate::math::{Affine3A, Quat, Vec3A, is_close};
use crate::settings::DEFAULT_CONVEX_RADIUS;
use crate::shape::scale_helpers::MIN_SCALE;
use crate::shape::test_helpers::*;
use crate::shape::*;
use crate::test_util::{assert_approx, assert_vec_approx};

fn sphere(radius: f32) -> ShapeRef {
    Arc::new(SphereShape::new(radius))
}

fn triangle() -> ShapeRef {
    Arc::new(TriangleShape::new(
        Vec3A::new(1.0, 2.0, 3.0),
        Vec3A::new(4.0, 5.0, 6.0),
        Vec3A::new(7.0, 8.0, 9.0),
        0.0,
    ))
}

fn rot(axis: Vec3A, angle: f32) -> Quat {
    Quat::from_axis_angle(axis.into(), angle)
}

fn v(x: f32, y: f32, z: f32) -> Vec3A {
    Vec3A::new(x, y, z)
}

#[track_caller]
fn check_valid(shape: &dyn Shape, valid: &[Vec3A], invalid: &[Vec3A]) {
    for &s in valid {
        assert!(shape.is_valid_scale(s), "{s} should be a valid scale");
    }
    for &s in invalid {
        assert!(!shape.is_valid_scale(s), "{s} should be an invalid scale");
    }
}

#[track_caller]
fn check_min_scale(shape: &dyn Shape) {
    // Averaging can cause a slight error.
    let tolerance_sq = (1.0e-6 * MIN_SCALE) * (1.0e-6 * MIN_SCALE);
    assert!(is_close(
        shape.make_scale_valid(Vec3A::ZERO),
        Vec3A::splat(MIN_SCALE),
        tolerance_sq
    ));
}

#[test]
fn scale_validity_follows_each_shapes_symmetry() {
    let sphere = sphere(2.0);
    check_valid(
        &*sphere,
        &[v(2.0, 2.0, 2.0), v(-1.0, 1.0, -1.0)],
        &[
            Vec3A::ZERO,
            v(2.0, 1.0, 1.0),
            v(1.0, 2.0, 1.0),
            v(1.0, 1.0, 2.0),
        ],
    );
    check_min_scale(&*sphere);
    assert_eq!(
        sphere.make_scale_valid(v(-2.0, 3.0, 4.0)),
        v(-3.0, 3.0, 3.0)
    );

    let capsule: ShapeRef = Arc::new(CapsuleShape::new(2.0, 0.5));
    check_valid(
        &*capsule,
        &[v(2.0, 2.0, 2.0), v(-1.0, 1.0, -1.0)],
        &[
            Vec3A::ZERO,
            v(0.0, 1.0, 0.0),
            v(1.0, 0.0, 1.0),
            v(2.0, 1.0, 1.0),
            v(1.0, 2.0, 1.0),
            v(1.0, 1.0, 2.0),
        ],
    );
    check_min_scale(&*capsule);
    assert_eq!(
        capsule.make_scale_valid(v(-2.0, 3.0, 4.0)),
        v(-3.0, 3.0, 3.0)
    );

    let tapered_capsule = TaperedCapsuleShapeSettings::new(2.0, 0.5, 0.7)
        .create()
        .unwrap();
    check_valid(
        &*tapered_capsule,
        &[v(2.0, 2.0, 2.0), v(-1.0, 1.0, -1.0)],
        &[
            Vec3A::ZERO,
            v(2.0, 1.0, 1.0),
            v(1.0, 2.0, 1.0),
            v(1.0, 1.0, 2.0),
        ],
    );
    check_min_scale(&*tapered_capsule);
    assert_eq!(
        tapered_capsule.make_scale_valid(v(2.0, -3.0, 4.0)),
        v(3.0, -3.0, 3.0)
    );

    let cylinder: ShapeRef = Arc::new(CylinderShape::new(0.5, 2.0, DEFAULT_CONVEX_RADIUS));
    let tapered_cylinder = TaperedCylinderShapeSettings::new(0.5, 2.0, 3.0)
        .create()
        .unwrap();
    for shape in [&cylinder, &tapered_cylinder] {
        check_valid(
            &**shape,
            &[v(2.0, 2.0, 2.0), v(-1.0, 1.0, -1.0), v(1.0, 2.0, 1.0)],
            &[
                Vec3A::ZERO,
                v(0.0, 1.0, 0.0),
                v(1.0, 0.0, 1.0),
                v(2.0, 1.0, 1.0),
                v(1.0, 1.0, 2.0),
            ],
        );
        check_min_scale(&**shape);
        assert_eq!(
            shape.make_scale_valid(v(-1.0e-10, 1.0, 1.0e-10)),
            v(-MIN_SCALE, 1.0, MIN_SCALE)
        );
        assert_eq!(shape.make_scale_valid(v(2.0, 5.0, -4.0)), v(3.0, 5.0, -3.0));
    }

    let triangle = triangle();
    check_valid(
        &*triangle,
        &[
            v(2.0, 2.0, 2.0),
            v(-1.0, 1.0, -1.0),
            v(2.0, 1.0, 1.0),
            v(1.0, 2.0, 1.0),
            v(1.0, 1.0, 2.0),
        ],
        &[Vec3A::ZERO, Vec3A::X, Vec3A::Y, Vec3A::Z],
    );
    check_min_scale(&*triangle);
    assert_eq!(
        triangle.make_scale_valid(v(2.0, 5.0, -4.0)),
        v(2.0, 5.0, -4.0)
    );

    let triangle2 = TriangleShape::new(v(1.0, 2.0, 3.0), v(4.0, 5.0, 6.0), v(7.0, 8.0, 9.0), 0.01);
    check_valid(
        &triangle2,
        &[v(2.0, 2.0, 2.0), v(-1.0, 1.0, -1.0)],
        &[
            Vec3A::ZERO,
            Vec3A::X,
            Vec3A::Y,
            Vec3A::Z,
            v(2.0, 1.0, 1.0),
            v(1.0, 2.0, 1.0),
            v(1.0, 1.0, 2.0),
        ],
    );
    check_min_scale(&triangle2);
    assert_eq!(
        triangle2.make_scale_valid(v(2.0, 6.0, -4.0)),
        v(4.0, 4.0, -4.0)
    );

    let scaled: ShapeRef = Arc::new(ScaledShape::new(sphere.clone(), v(1.0, 2.0, 1.0)));
    check_valid(
        &*scaled,
        &[v(1.0, 0.5, 1.0), v(-1.0, 0.5, 1.0)],
        &[
            Vec3A::ZERO,
            v(1.0, 1.0, 1.0),
            v(2.0, 1.0, 1.0),
            v(1.0, 2.0, 1.0),
            v(1.0, 1.0, 2.0),
        ],
    );
    assert_eq!(scaled.make_scale_valid(v(3.0, 3.0, 3.0)), v(4.0, 2.0, 4.0));
    assert_eq!(scaled.make_scale_valid(v(4.0, 2.0, 4.0)), v(4.0, 2.0, 4.0));

    let scaled2 = ScaledShape::new(scaled, v(1.0, 0.5, 1.0));
    check_valid(
        &scaled2,
        &[v(2.0, 2.0, 2.0), v(-1.0, 1.0, -1.0)],
        &[
            Vec3A::ZERO,
            v(2.0, 1.0, 1.0),
            v(1.0, 2.0, 1.0),
            v(1.0, 1.0, 2.0),
        ],
    );
    assert_eq!(scaled2.make_scale_valid(v(3.0, 3.0, 3.0)), v(3.0, 3.0, 3.0));
    assert_eq!(scaled2.make_scale_valid(v(5.0, 2.0, 5.0)), v(4.0, 4.0, 4.0));

    let scaled_triangle =
        || -> ShapeRef { Arc::new(ScaledShape::new(triangle.clone(), v(10.0, 11.0, 12.0))) };
    let compounds = |mutable: bool| -> [ShapeRef; 4] {
        let build = |children: Vec<(Vec3A, Quat, ShapeRef)>| -> ShapeRef {
            let mut settings = CompoundShapeSettings::default();
            for (p, r, s) in children {
                settings.add_shape(p, r, s, 0);
            }
            if mutable {
                MutableCompoundShapeSettings(settings).create().unwrap()
            } else {
                StaticCompoundShapeSettings(settings).create().unwrap()
            }
        };
        [
            // Children that can only be scaled uniformly.
            build(vec![
                (v(1.0, 2.0, 3.0), rot(Vec3A::X, 0.1 * PI), sphere.clone()),
                (v(4.0, 5.0, 6.0), rot(Vec3A::Y, 0.1 * PI), capsule.clone()),
            ]),
            // Triangles can be scaled in any way.
            build(vec![
                (v(1.0, 2.0, 3.0), Quat::IDENTITY, triangle.clone()),
                (v(4.0, 5.0, 6.0), Quat::IDENTITY, scaled_triangle()),
            ]),
            // 90 degree rotations map axes onto axes.
            build(vec![
                (v(1.0, 2.0, 3.0), rot(Vec3A::Z, -0.5 * PI), triangle.clone()),
                (v(4.0, 5.0, 6.0), rot(Vec3A::Z, 0.5 * PI), scaled_triangle()),
            ]),
            // Other rotations would shear (except along the rotation axis).
            build(vec![
                (v(1.0, 2.0, 3.0), rot(Vec3A::Z, 0.25 * PI), triangle.clone()),
                (
                    v(1.0, 2.0, 3.0),
                    rot(Vec3A::Z, -0.25 * PI),
                    triangle.clone(),
                ),
            ]),
        ]
    };
    for mutable in [false, true] {
        let [uniform, any, rotated90, sheared] = compounds(mutable);
        check_valid(
            &*uniform,
            &[v(1.0, 1.0, 1.0), v(2.0, 2.0, 2.0)],
            &[
                Vec3A::ZERO,
                v(2.0, 1.0, 1.0),
                v(1.0, 2.0, 1.0),
                v(1.0, 1.0, 2.0),
            ],
        );
        for shape in [&any, &rotated90] {
            check_valid(
                &**shape,
                &[
                    v(1.0, 1.0, 1.0),
                    v(2.0, 2.0, 2.0),
                    v(2.0, 1.0, 1.0),
                    v(1.0, 2.0, 1.0),
                    v(1.0, 1.0, 2.0),
                ],
                &[Vec3A::ZERO],
            );
        }
        check_valid(
            &*sheared,
            &[v(1.0, 1.0, 1.0), v(2.0, 2.0, 2.0), v(1.0, 1.0, 2.0)],
            &[Vec3A::ZERO, v(2.0, 1.0, 1.0), v(1.0, 2.0, 1.0)],
        );
    }

    // A cylinder rotated from Y to X must be scaled uniformly in Y and Z.
    let lying_cylinder =
        || -> ShapeRef { Arc::new(CylinderShape::new(1.0, 0.5, DEFAULT_CONVEX_RADIUS)) };
    let mut settings = MutableCompoundShapeSettings::new();
    settings.add_shape(
        v(1.0, 2.0, 3.0),
        rot(Vec3A::Z, -0.5 * PI),
        lying_cylinder(),
        0,
    );
    let mutable_compound5 = settings.create().unwrap();
    let rt_shape5 = RotatedTranslatedShapeSettings::new(
        v(1.0, 2.0, 3.0),
        rot(Vec3A::Z, -0.5 * PI),
        lying_cylinder(),
    )
    .create()
    .unwrap();
    for shape in [&mutable_compound5, &rt_shape5] {
        check_valid(
            &**shape,
            &[Vec3A::splat(2.0), v(1.0, 2.0, 2.0), v(1.0, 2.0, -2.0)],
            &[v(2.0, 1.0, 2.0), v(2.0, 2.0, 1.0)],
        );
        for s in [
            Vec3A::splat(2.0),
            Vec3A::splat(-2.0),
            v(1.0, 2.0, 2.0),
            v(1.0, 2.0, -2.0),
        ] {
            assert!(is_close(shape.make_scale_valid(s), s, 1.0e-12));
        }
    }
    // The compound has no logic to average over Y and Z only.
    for s in [v(2.0, 1.0, 2.0), v(2.0, 2.0, 1.0)] {
        assert!(is_close(
            mutable_compound5.make_scale_valid(s),
            Vec3A::splat(5.0 / 3.0),
            1.0e-12
        ));
        assert!(is_close(
            rt_shape5.make_scale_valid(s),
            v(2.0, 1.5, 1.5),
            1.0e-12
        ));
    }

    let rt = |p: Vec3A, r: Quat, s: ShapeRef| {
        RotatedTranslatedShapeSettings::new(p, r, s)
            .create()
            .unwrap()
    };
    check_valid(
        &*rt(v(1.0, 2.0, 3.0), rot(Vec3A::X, 0.1 * PI), sphere.clone()),
        &[v(1.0, 1.0, 1.0), v(2.0, 2.0, 2.0)],
        &[
            Vec3A::ZERO,
            v(2.0, 1.0, 1.0),
            v(1.0, 2.0, 1.0),
            v(1.0, 1.0, 2.0),
        ],
    );
    for shape in [
        rt(v(4.0, 5.0, 6.0), Quat::IDENTITY, scaled_triangle()),
        rt(v(1.0, 2.0, 3.0), rot(Vec3A::Z, -0.5 * PI), triangle.clone()),
    ] {
        check_valid(
            &*shape,
            &[
                v(1.0, 1.0, 1.0),
                v(2.0, 2.0, 2.0),
                v(2.0, 1.0, 1.0),
                v(1.0, 2.0, 1.0),
                v(1.0, 1.0, 2.0),
            ],
            &[Vec3A::ZERO],
        );
    }
    check_valid(
        &*rt(v(1.0, 2.0, 3.0), rot(Vec3A::Z, 0.25 * PI), triangle.clone()),
        &[v(1.0, 1.0, 1.0), v(2.0, 2.0, 2.0), v(1.0, 1.0, 2.0)],
        &[Vec3A::ZERO, v(2.0, 1.0, 1.0), v(1.0, 2.0, 1.0)],
    );
}

/// The scale of `shape` if it is a scaled shape, and the shape it scales.
fn unscaled(shape: &ShapeRef) -> (Vec3A, &ShapeRef) {
    match shape.downcast_ref::<ScaledShape>() {
        Some(s) => (s.scale(), s.inner_shape()),
        None => (Vec3A::ONE, shape),
    }
}

#[test]
fn scaling_a_shape_rebuilds_children_whose_scale_is_invalid() {
    // Expected values printed by the reference engine's ScaleShape for the same shapes.
    let tolerance = 1.0e-6;

    // A valid scale only wraps the shape; a unit scale keeps it.
    let box_shape: ShapeRef = Arc::new(BoxShape::new(Vec3A::ONE, DEFAULT_CONVEX_RADIUS));
    let scaled = scale_shape(&box_shape, v(1.0, 2.0, 3.0)).unwrap();
    assert_eq!(unscaled(&scaled).0, v(1.0, 2.0, 3.0));
    assert!(Arc::ptr_eq(
        &scale_shape(&box_shape, Vec3A::ONE).unwrap(),
        &box_shape
    ));
    assert_eq!(
        scale_shape(&sphere(1.0), Vec3A::ZERO).unwrap_err().0,
        "Can't use zero scale!"
    );

    // A stretched sphere becomes a uniformly scaled one.
    let stretched: ShapeRef = Arc::new(ScaledShape::new(sphere(1.0), v(2.0, 1.0, 1.0)));
    let fixed = scale_shape(&stretched, Vec3A::ONE).unwrap();
    let (scale, inner) = unscaled(&fixed);
    assert_vec_approx(scale, Vec3A::splat(1.333_333_4), tolerance);
    assert_eq!(inner.sub_type(), ShapeSubType::Sphere);

    // A non-uniform scale around a rotated box would shear it: the box gets the rotation and
    // the scale closest to it.
    let rotated: ShapeRef = Arc::new(RotatedTranslatedShape::new(
        Vec3A::ZERO,
        rot(Vec3A::Z, 0.7),
        Arc::new(BoxShape::new(Vec3A::ONE, 0.05)),
    ));
    let sheared: ShapeRef = Arc::new(ScaledShape::new(rotated, v(2.0, 1.0, 1.0)));
    let fixed = scale_shape(&sheared, Vec3A::ONE).unwrap();
    let rt = fixed.downcast_ref::<RotatedTranslatedShape>().unwrap();
    assert_vec_approx(rt.position(), Vec3A::ZERO, tolerance);
    assert_vec_approx(
        rt.rotation().xyz().into(),
        v(0.0, 0.0, 0.197_983_31),
        tolerance,
    );
    let (scale, inner) = unscaled(rt.inner_shape());
    assert_vec_approx(scale, v(1.659_804_5, 1.204_961_3, 1.0), tolerance);
    assert_eq!(inner.sub_type(), ShapeSubType::Box);
    assert!(fixed.is_valid_scale(Vec3A::ONE));

    // A mirrored, non-uniform scale of a compound.
    let mut settings = StaticCompoundShapeSettings::new();
    settings.add_shape(
        v(1.0, 2.0, 3.0),
        rot(Vec3A::X, 0.3),
        Arc::new(BoxShape::new(v(0.5, 1.0, 1.5), DEFAULT_CONVEX_RADIUS)),
        0,
    );
    settings.add_shape(v(-2.0, 0.0, 1.0), Quat::IDENTITY, sphere(1.0), 0);
    let compound = settings.create().unwrap();
    let fixed = scale_shape(&compound, v(1.0, 3.0, -2.0)).unwrap();
    assert_vec_approx(
        fixed.center_of_mass(),
        v(-0.446_274_04, 3.107_451_7, -4.071_635),
        tolerance,
    );
    let children = fixed.as_compound().unwrap().sub_shapes();
    assert_eq!(children.len(), 2);
    assert_vec_approx(
        children[0].position_com(),
        v(1.446_274, 2.892_548_3, -1.928_365_2),
        tolerance,
    );
    assert_vec_approx(
        children[0].rotation().xyz().into(),
        v(-0.101_511_43, 0.0, 0.0),
        tolerance,
    );
    let (scale, inner) = unscaled(&children[0].shape);
    assert_vec_approx(scale, v(1.0, 2.926_318_2, -2.050_357_8), tolerance);
    assert_eq!(inner.sub_type(), ShapeSubType::Box);
    assert_vec_approx(
        children[1].position_com(),
        v(-1.553_726, -3.107_451_7, 2.071_634_8),
        tolerance,
    );
    assert_eq!(children[1].rotation(), Quat::IDENTITY);
    let (scale, inner) = unscaled(&children[1].shape);
    assert_vec_approx(scale, v(2.0, 2.0, -2.0), tolerance);
    assert_eq!(inner.sub_type(), ShapeSubType::Sphere);
}

#[test]
fn shape_owned_by_value_answers_queries_and_failed_creation_reports_error() {
    let settings = ConvexHullShapeSettings::new(vec![Vec3A::ZERO, Vec3A::X, Vec3A::Y, Vec3A::Z]);
    let shape = ConvexHullShape::new(&settings).unwrap();
    let mut collector = AllHitCollector::<CollidePointResult>::new();
    let com = shape.center_of_mass();
    shape.collide_point(
        Vec3A::splat(-0.1) - com,
        SubShapeIdCreator::new(),
        &mut collector,
        &DefaultShapeFilter,
    );
    assert!(collector.hits.is_empty());
    shape.collide_point(
        Vec3A::splat(0.1) - com,
        SubShapeIdCreator::new(),
        &mut collector,
        &DefaultShapeFilter,
    );
    assert_eq!(collector.hits.len(), 1);

    assert!(ConvexHullShape::new(&ConvexHullShapeSettings::new(Vec::new())).is_err());
}

#[test]
fn sub_shape_ids_are_valid_only_for_existing_children() {
    let shape1 = MutableCompoundShape::new();
    let mut settings = MutableCompoundShapeSettings::new();
    for _ in 0..3 {
        settings.add_shape(Vec3A::ZERO, Quat::IDENTITY, sphere(1.0), 0);
    }
    let shape2 = MutableCompoundShape::from_settings(&settings).unwrap();

    let ids: Vec<SubShapeId> = (0..4)
        .map(|i| {
            shape2
                .sub_shape_id_from_index(i, SubShapeIdCreator::new())
                .id()
        })
        .collect();
    assert!(shape2.is_sub_shape_id_valid(ids[0]));
    assert!(shape2.is_sub_shape_id_valid(ids[1]));
    assert!(shape2.is_sub_shape_id_valid(ids[2]));
    // There is no fourth child.
    assert!(!shape2.is_sub_shape_id_valid(ids[3]));

    for id in ids {
        assert!(!shape1.is_sub_shape_id_valid(id));
    }
}

/// A sphere that claims to need as many sub shape id bits as a 1024x1024 height field.
#[derive(Debug)]
struct ManyBitsLeaf(SphereShape);

impl Shape for ManyBitsLeaf {
    fn shape_type(&self) -> ShapeType {
        self.0.shape_type()
    }
    fn sub_type(&self) -> ShapeSubType {
        self.0.sub_type()
    }
    fn user_data(&self) -> u64 {
        0
    }
    fn set_user_data(&mut self, _: u64) {}
    fn local_bounds(&self) -> AABox {
        self.0.local_bounds()
    }
    fn sub_shape_id_bits_recursive(&self) -> u32 {
        32 - ((1023u32 * 1023 * 2).leading_zeros())
    }
    fn inner_radius(&self) -> f32 {
        self.0.inner_radius()
    }
    fn mass_properties(&self) -> MassProperties {
        self.0.mass_properties()
    }
    fn leaf_shape(&self, id: SubShapeId) -> Option<(&dyn Shape, SubShapeId)> {
        Some((self, id))
    }
    fn material(&self, id: SubShapeId) -> &crate::material::MaterialRef {
        self.0.material(id)
    }
    fn surface_normal(&self, id: SubShapeId, p: Vec3A) -> Vec3A {
        self.0.surface_normal(id, p)
    }
    fn supporting_face(
        &self,
        id: SubShapeId,
        direction: Vec3A,
        scale: Vec3A,
        transform: &Affine3A,
        out: &mut SupportingFace,
    ) {
        self.0.supporting_face(id, direction, scale, transform, out);
    }
    fn cast_ray(
        &self,
        ray: &crate::collision::RayCast,
        id: SubShapeIdCreator,
        hit: &mut crate::collision::RayCastResult,
    ) -> bool {
        self.0.cast_ray(ray, id, hit)
    }
    fn cast_ray_with_collector(
        &self,
        ray: &crate::collision::RayCast,
        settings: &crate::collision::RayCastSettings,
        id: SubShapeIdCreator,
        collector: &mut crate::collision::CastRayCollector,
        filter: &dyn crate::collision::ShapeFilter,
    ) {
        self.0
            .cast_ray_with_collector(ray, settings, id, collector, filter);
    }
    fn collide_point(
        &self,
        point: Vec3A,
        id: SubShapeIdCreator,
        collector: &mut crate::collision::CollidePointCollector,
        filter: &dyn crate::collision::ShapeFilter,
    ) {
        self.0.collide_point(point, id, collector, filter);
    }
    fn get_triangles(
        &self,
        bounds: &AABox,
        position_com: Vec3A,
        rotation: Quat,
        scale: Vec3A,
        sink: &mut TriangleSink,
    ) {
        self.0
            .get_triangles(bounds, position_com, rotation, scale, sink);
    }
    fn stats(&self) -> ShapeStats {
        self.0.stats()
    }
    fn volume(&self) -> f32 {
        self.0.volume()
    }
}

#[test]
fn nesting_compounds_fails_once_sub_shape_id_bits_run_out() {
    const BITS_PER_COMPOUND: u32 = 4;
    let mut previous: ShapeRef = Arc::new(ManyBitsLeaf(SphereShape::new(1.0)));
    let mut num_bits = 21;
    loop {
        assert_eq!(previous.sub_shape_id_bits_recursive(), num_bits);
        let mut settings = StaticCompoundShapeSettings::new();
        for i in 0..1 << BITS_PER_COMPOUND {
            settings.add_shape(v(i as f32, 0.0, 0.0), Quat::IDENTITY, previous.clone(), 0);
        }
        let result = settings.create();
        num_bits += BITS_PER_COMPOUND;
        if num_bits < SubShapeId::MAX_BITS {
            previous = result.unwrap();
        } else {
            assert!(result.is_err());
            break;
        }
    }
}

#[test]
fn empty_mutable_compound_has_point_bounds() {
    let mut compound = MutableCompoundShape::new();
    let rotation = rot(Vec3A::splat(1.0 / 3.0f32.sqrt()), 0.1 * PI);
    let point_box = |p: Vec3A| AABox::new(p, p);

    assert_eq!(compound.local_bounds(), point_box(Vec3A::ZERO));
    let position = v(100.0, 200.0, 300.0);
    let transform = Affine3A::from_rotation_translation(rotation, position.into());
    assert_eq!(
        compound.world_space_bounds(&transform, v(1.0, 2.0, 3.0)),
        point_box(position)
    );

    compound.add_shape(
        Vec3A::ZERO,
        Quat::IDENTITY,
        Arc::new(BoxShape::new(Vec3A::ONE, DEFAULT_CONVEX_RADIUS)),
        0,
        None,
    );
    assert_eq!(
        compound.local_bounds(),
        AABox::new(Vec3A::splat(-1.0), Vec3A::ONE)
    );

    compound.remove_shape(0);
    assert_eq!(compound.local_bounds(), point_box(Vec3A::ZERO));
}

/// Hull of an off center box, so the center of mass is not at the origin.
fn off_center_box_hull() -> ConvexHullShapeSettings {
    let mut points = Vec::new();
    for x in [-2.0, 3.0] {
        for y in [-4.0, 5.0] {
            for z in [-6.0, 7.0] {
                points.push(v(x, y, z));
            }
        }
    }
    ConvexHullShapeSettings::new(points)
}

#[test]
fn rays_hit_scaled_and_mirrored_hull() {
    let hull = off_center_box_hull().create().unwrap();

    let shape1 = ScaledShape::new(hull.clone(), v(2.0, 3.0, 4.0));
    check_rays(&shape1, v(-4.0, 0.0, 0.0), v(6.0, 0.0, 0.0));
    check_rays(&shape1, v(0.0, -12.0, 0.0), v(0.0, 15.0, 0.0));
    check_rays(&shape1, v(0.0, 0.0, -24.0), v(0.0, 0.0, 28.0));

    // Inside out.
    let shape2 = ScaledShape::new(hull, v(-2.0, 3.0, 4.0));
    check_rays(&shape2, v(-6.0, 0.0, 0.0), v(4.0, 0.0, 0.0));
    check_rays(&shape2, v(0.0, -12.0, 0.0), v(0.0, 15.0, 0.0));
    check_rays(&shape2, v(0.0, 0.0, -24.0), v(0.0, 0.0, 28.0));
}

fn check_compound_rays(mutable: bool) {
    let hull: Arc<dyn ShapeSettings> = Arc::new(off_center_box_hull());
    let p1 = v(10.0, 20.0, 30.0);
    let r1 = rot(Vec3A::X, 0.1 * PI) * rot(Vec3A::Y, 0.2 * PI);
    let p2 = v(40.0, 50.0, 60.0);
    let r2 = rot(Vec3A::Z, 0.3 * PI);

    let mut settings = CompoundShapeSettings::default();
    settings.add_shape(p1, r1, hull.clone(), 0);
    settings.add_shape(p2, r2, hull, 0);
    let compound = if mutable {
        MutableCompoundShapeSettings(settings).create().unwrap()
    } else {
        StaticCompoundShapeSettings(settings).create().unwrap()
    };

    for (p, r) in [(p1, r1), (p2, r2)] {
        check_rays(
            &*compound,
            p + r * v(-2.0, 0.0, 0.0),
            p + r * v(3.0, 0.0, 0.0),
        );
        check_rays(
            &*compound,
            p + r * v(0.0, -4.0, 0.0),
            p + r * v(0.0, 5.0, 0.0),
        );
        check_rays(
            &*compound,
            p + r * v(0.0, 0.0, -6.0),
            p + r * v(0.0, 0.0, 7.0),
        );
    }
}

#[test]
fn rays_hit_children_of_static_compound() {
    check_compound_rays(false);
}

#[test]
fn rays_hit_children_of_mutable_compound() {
    check_compound_rays(true);
}

const HALF_BOX: Vec3A = Vec3A::new(0.1, 0.2, 0.3);

fn small_box() -> ShapeRef {
    Arc::new(BoxShape::new(HALF_BOX, DEFAULT_CONVEX_RADIUS))
}

/// Points just inside `transform(box)` hit, points just outside miss.
#[track_caller]
fn check_box_points(shape: &dyn Shape, transform: impl Fn(Vec3A) -> Vec3A) {
    for probe in CUBE_AND_ZERO_PROBES {
        check_point_inside(shape, transform(0.99 * HALF_BOX * probe));
    }
    for probe in CUBE_PROBES {
        check_point_outside(shape, transform(1.01 * HALF_BOX * probe));
    }
}

#[test]
fn points_inside_rotated_translated_box_hit() {
    let translation = v(10.0, 11.0, 12.0);
    let rotation = rot(v(1.0, 2.0, 3.0).normalize(), 0.3 * PI);
    let shape = RotatedTranslatedShapeSettings::new(translation, rotation, small_box())
        .create()
        .unwrap();
    check_box_points(&*shape, |p| translation + rotation * p);
}

#[test]
fn points_inside_scaled_box_hit() {
    let scale = v(2.0, 3.0, -4.0);
    let shape = ScaledShape::new(small_box(), scale);
    check_box_points(&shape, |p| scale * p);
}

#[test]
fn points_inside_box_with_offset_center_of_mass_hit() {
    let shape = OffsetCenterOfMassShapeSettings::new(v(10.0, 11.0, 12.0), small_box())
        .create()
        .unwrap();
    check_box_points(&*shape, |p| p);
}

fn check_compound_points(mutable: bool) {
    let t1 = v(10.0, 11.0, 12.0);
    let r1 = rot(v(1.0, 2.0, 3.0).normalize(), 0.3 * PI);
    let t2 = v(-1.0, -2.0, -3.0);
    let r2 = rot(v(4.0, 5.0, 6.0).normalize(), 0.2 * PI);
    let mut settings = CompoundShapeSettings::default();
    settings.add_shape(t1, r1, small_box(), 0);
    settings.add_shape(t2, r2, small_box(), 0);
    let shape = if mutable {
        MutableCompoundShapeSettings(settings).create().unwrap()
    } else {
        StaticCompoundShapeSettings(settings).create().unwrap()
    };
    check_box_points(&*shape, |p| t1 + r1 * p);
    check_box_points(&*shape, |p| t2 + r2 * p);
}

#[test]
fn points_inside_static_compound_children_hit() {
    check_compound_points(false);
}

#[test]
fn points_inside_mutable_compound_children_hit() {
    check_compound_points(true);
}

fn collide(
    shape1: &dyn Shape,
    shape2: &dyn Shape,
    t1: &Affine3A,
    t2: &Affine3A,
) -> Vec<CollideShapeResult> {
    let mut collector = AllHitCollector::new();
    collide_shape_vs_shape(
        shape1,
        shape2,
        Vec3A::ONE,
        Vec3A::ONE,
        t1,
        t2,
        SubShapeIdCreator::new(),
        SubShapeIdCreator::new(),
        &CollideShapeSettings::default(),
        &mut collector,
        &DefaultShapeFilter,
    );
    collector.hits
}

fn cast(cast: &ShapeCast, shape2: &dyn Shape, t2: &Affine3A) -> Vec<ShapeCastResult> {
    let mut collector = AllHitCollector::new();
    cast_shape_vs_shape_world_space(
        cast,
        &ShapeCastSettings::default(),
        shape2,
        Vec3A::ONE,
        &DefaultShapeFilter,
        t2,
        SubShapeIdCreator::new(),
        SubShapeIdCreator::new(),
        &mut collector,
    );
    collector.hits
}

fn at(p: Vec3A) -> Affine3A {
    Affine3A::from_translation(p.into())
}

#[test]
fn sphere_sinking_into_plane_is_pushed_out_along_plane_normal_in_both_orders() {
    let plane = PlaneShapeSettings::new(Plane::new(Vec3A::Y, 0.0))
        .create()
        .unwrap();
    let ball = SphereShape::new(1.0);
    let ball_at = at(v(0.0, 0.75, 0.0));

    let hits = collide(&ball, &*plane, &ball_at, &Affine3A::IDENTITY);
    assert_eq!(hits.len(), 1);
    assert_approx(hits[0].penetration_depth, 0.25, 1.0e-6);
    assert_vec_approx(hits[0].penetration_axis.normalize(), Vec3A::NEG_Y, 1.0e-6);
    assert_vec_approx(hits[0].contact_point_on1, v(0.0, -0.25, 0.0), 1.0e-6);
    assert_vec_approx(hits[0].contact_point_on2, Vec3A::ZERO, 1.0e-6);

    // Plane first: the same contact seen from the plane.
    let hits = collide(&*plane, &ball, &Affine3A::IDENTITY, &ball_at);
    assert_eq!(hits.len(), 1);
    assert_approx(hits[0].penetration_depth, 0.25, 1.0e-6);
    assert_vec_approx(hits[0].penetration_axis.normalize(), Vec3A::Y, 1.0e-6);
    assert_vec_approx(hits[0].contact_point_on1, Vec3A::ZERO, 1.0e-6);

    assert!(collide(&ball, &*plane, &at(v(0.0, 1.5, 0.0)), &Affine3A::IDENTITY).is_empty());
}

#[test]
fn sphere_cast_onto_tilted_plane_stops_at_contact() {
    // Plane through the origin with normal Y, rotated 90 degrees around Z (normal -X).
    let plane = PlaneShape::new(Plane::new(Vec3A::Y, 0.0), 100.0);
    let plane_at = Affine3A::from_rotation_z(0.5 * PI);
    let ball = SphereShape::new(1.0);
    let c = ShapeCast::new(&ball, Vec3A::ONE, at(v(-5.0, 0.0, 0.0)), v(8.0, 0.0, 0.0));
    let hits = cast(&c, &plane, &plane_at);
    assert_eq!(hits.len(), 1);
    assert_approx(hits[0].fraction, 4.0 / 8.0, 1.0e-6);
    assert_vec_approx(hits[0].contact_point_on1, v(0.0, 0.0, 0.0), 1.0e-5);
    assert_vec_approx(hits[0].penetration_axis.normalize(), Vec3A::X, 1.0e-6);
    assert!(!hits[0].is_back_face_hit);

    // Moving away never hits.
    let c = ShapeCast::new(&ball, Vec3A::ONE, at(v(-5.0, 0.0, 0.0)), v(-8.0, 0.0, 0.0));
    assert!(cast(&c, &plane, &plane_at).is_empty());
}

#[test]
fn plane_is_solid_below_and_rejects_unnormalized_normal() {
    let plane = PlaneShape::new(Plane::new(Vec3A::Y, -1.0), 10.0);
    check_point_inside(&plane, v(0.0, 0.5, 0.0));
    check_point_outside(&plane, v(0.0, 1.5, 0.0));
    let mut hit = RayCastResult::default();
    assert!(plane.cast_ray(
        &RayCast::new(v(0.0, 5.0, 0.0), v(0.0, -8.0, 0.0)),
        SubShapeIdCreator::new(),
        &mut hit
    ));
    assert_approx(hit.fraction, 0.5, 1.0e-6);
    assert!(
        PlaneShapeSettings::new(Plane::new(v(0.0, 2.0, 0.0), 0.0))
            .create()
            .is_err()
    );
}

#[test]
fn empty_shape_never_collides_and_has_unit_mass() {
    let empty = EmptyShapeSettings::default().create().unwrap();
    let ball = SphereShape::new(100.0);
    assert!(collide(&ball, &*empty, &Affine3A::IDENTITY, &Affine3A::IDENTITY).is_empty());
    assert!(collide(&*empty, &ball, &Affine3A::IDENTITY, &Affine3A::IDENTITY).is_empty());
    let c = ShapeCast::new(&ball, Vec3A::ONE, Affine3A::IDENTITY, Vec3A::X);
    assert!(cast(&c, &*empty, &Affine3A::IDENTITY).is_empty());
    assert_eq!(empty.mass_properties().mass, 1.0);
}

#[test]
fn offset_center_of_mass_keeps_contacts_where_the_geometry_is() {
    let offset = OffsetCenterOfMassShapeSettings::new(v(0.0, -0.5, 0.0), small_box())
        .create()
        .unwrap();
    let ball = SphereShape::new(0.5);
    // The body transform places the center of mass; the box itself sits 0.5 above it.
    let box_world = v(3.0, 0.0, 0.0);
    let com_at = at(box_world + offset.center_of_mass());
    let ball_at = at(box_world + v(0.0, 0.2 + 0.4, 0.0));
    for (s1, s2, t1, t2, sign) in [
        (&ball as &dyn Shape, &*offset, &ball_at, &com_at, 1.0),
        (&*offset, &ball as &dyn Shape, &com_at, &ball_at, -1.0),
    ] {
        let hits = collide(s1, s2, t1, t2);
        assert_eq!(hits.len(), 1);
        assert_approx(hits[0].penetration_depth, 0.1, 1.0e-4);
        assert_vec_approx(
            hits[0].penetration_axis.normalize(),
            sign * Vec3A::NEG_Y,
            1.0e-4,
        );
    }
    let c = ShapeCast::new(
        &ball,
        Vec3A::ONE,
        at(box_world + v(0.0, 5.0, 0.0)),
        v(0.0, -10.0, 0.0),
    );
    let hits = cast(&c, &*offset, &com_at);
    assert_eq!(hits.len(), 1);
    // The ball touches the top of the box (y = 0.2) after moving 5 - 0.7 = 4.3.
    assert_approx(hits[0].fraction, 4.3 / 10.0, 1.0e-4);
}

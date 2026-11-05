//! Convex shapes: the support function interface and the default queries built on GJK.

use std::ops::ControlFlow;

use crate::collision::{
    BackFaceMode, CastRayCollector, CastShapeCollector, CollectFacesMode, CollidePointCollector,
    CollidePointResult, CollideShapeCollector, CollideShapeResult, CollideShapeSettings,
    DispatchTable, RayCast, RayCastResult, RayCastSettings, ShapeCast, ShapeCastResult,
    ShapeCastSettings, ShapeFilter,
};
use crate::geometry::{
    AABox, AddConvexRadius, ConvexObject, EpaPenetrationDepth, EpaStatus, GjkClosestPoint,
    OrientedBox, PointConvexSupport, TransformedConvexObject, TriangleConvexSupport,
};
use crate::material::MaterialRef;
use crate::math::{Affine3A, Quat, Vec3A, inverse_rotation_translation, is_near_zero};
use crate::settings::DEFAULT_COLLISION_TOLERANCE;
use crate::shape::{
    HullSupport, Shape, ShapeSubType, SubShapeId, SubShapeIdCreator, TriangleSink, scale_helpers,
    triangles,
};

/// Which part of the rounded shape a support function describes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupportMode {
    /// The shape shrunk by its convex radius; `convex_radius()` reports the radius to add back.
    ExcludeConvexRadius,
    /// The full shape; `convex_radius()` is 0.
    IncludeConvexRadius,
    /// Whatever is most accurate and cheap: sharp shapes include the radius, rounded ones exclude it.
    Default,
}

/// A support function plus the convex radius that still has to be added to it.
pub trait SupportFunction: ConvexObject {
    fn convex_radius(&self) -> f32;
}

/// Support function of a convex shape. Built-in shapes use an inline variant so collision code
/// never allocates; user convex shapes return `Custom`.
// The shrunk hull variant holds up to 256 points inline, like Jolt's fixed support buffer.
#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum ShapeSupport<'a> {
    /// The origin; the sphere radius is the convex radius.
    SphereCore { radius: f32 },
    /// A full sphere around the origin.
    Sphere { radius: f32 },
    /// Box `[-half_extent, half_extent]`.
    Box {
        half_extent: Vec3A,
        convex_radius: f32,
    },
    /// Segment along Y between `±half_height`; the capsule radius is the convex radius.
    CapsuleCore { half_height: f32, radius: f32 },
    /// Full capsule along Y.
    Capsule { half_height: f32, radius: f32 },
    /// Two spheres on the Y axis and their convex hull.
    TaperedCapsule {
        top_center: f32,
        bottom_center: f32,
        top_radius: f32,
        bottom_radius: f32,
        convex_radius: f32,
    },
    /// Cylinder along Y.
    Cylinder {
        half_height: f32,
        radius: f32,
        convex_radius: f32,
    },
    /// Truncated cone along Y from `bottom` to `top`.
    TaperedCylinder {
        top: f32,
        bottom: f32,
        top_radius: f32,
        bottom_radius: f32,
        convex_radius: f32,
    },
    /// Triangle inflated by `radius` (also reported as convex radius).
    Triangle { vertices: [Vec3A; 3], radius: f32 },
    /// Convex hull of points.
    Hull(HullSupport<'a>),
    /// Support function of a user convex shape.
    Custom(Box<dyn SupportFunctionDebug + 'a>),
}

/// `SupportFunction` that can be printed (for `ShapeSupport::Custom`).
pub trait SupportFunctionDebug: SupportFunction + std::fmt::Debug {}
impl<T: SupportFunction + std::fmt::Debug> SupportFunctionDebug for T {}

#[inline]
fn sphere_point(direction: Vec3A, radius: f32) -> Vec3A {
    let len = direction.length();
    if len > 0.0 {
        direction * (radius / len)
    } else {
        Vec3A::ZERO
    }
}

impl ConvexObject for ShapeSupport<'_> {
    fn support(&self, d: Vec3A) -> Vec3A {
        match self {
            ShapeSupport::SphereCore { .. } => Vec3A::ZERO,
            ShapeSupport::Sphere { radius } => sphere_point(d, *radius),
            ShapeSupport::Box { half_extent, .. } => {
                Vec3A::select(d.cmplt(Vec3A::ZERO), -*half_extent, *half_extent)
            }
            ShapeSupport::CapsuleCore { half_height, .. } => Vec3A::new(
                0.0,
                if d.y > 0.0 {
                    *half_height
                } else {
                    -*half_height
                },
                0.0,
            ),
            ShapeSupport::Capsule {
                half_height,
                radius,
            } => {
                let r = sphere_point(d, *radius);
                r + Vec3A::new(
                    0.0,
                    if d.y > 0.0 {
                        *half_height
                    } else {
                        -*half_height
                    },
                    0.0,
                )
            }
            ShapeSupport::TaperedCapsule {
                top_center,
                bottom_center,
                top_radius,
                bottom_radius,
                ..
            } => {
                let len = d.length();
                let top = Vec3A::new(0.0, *top_center, 0.0);
                if len == 0.0 {
                    return top + Vec3A::new(0.0, *top_radius, 0.0);
                }
                let support_top = top + (*top_radius / len) * d;
                let support_bottom =
                    Vec3A::new(0.0, *bottom_center, 0.0) + (*bottom_radius / len) * d;
                if support_top.dot(d) > support_bottom.dot(d) {
                    support_top
                } else {
                    support_bottom
                }
            }
            ShapeSupport::Cylinder {
                half_height,
                radius,
                ..
            } => {
                // van den Bergen, "A Fast and Robust GJK Implementation for Collision Detection of Convex Objects", p. 8
                let o = (d.x * d.x + d.z * d.z).sqrt();
                let y = if d.y >= 0.0 {
                    *half_height
                } else {
                    -*half_height
                };
                if o > 0.0 {
                    Vec3A::new(radius * d.x / o, y, radius * d.z / o)
                } else {
                    Vec3A::new(0.0, y, 0.0)
                }
            }
            ShapeSupport::TaperedCylinder {
                top,
                bottom,
                top_radius,
                bottom_radius,
                ..
            } => {
                let o = (d.x * d.x + d.z * d.z).sqrt();
                if o > 0.0 {
                    let t = Vec3A::new(top_radius * d.x / o, *top, top_radius * d.z / o);
                    let b = Vec3A::new(bottom_radius * d.x / o, *bottom, bottom_radius * d.z / o);
                    if d.dot(t) > d.dot(b) { t } else { b }
                } else if d.y > 0.0 {
                    Vec3A::new(0.0, *top, 0.0)
                } else {
                    Vec3A::new(0.0, *bottom, 0.0)
                }
            }
            ShapeSupport::Triangle { vertices, radius } => {
                let [v1, v2, v3] = *vertices;
                let p = TriangleConvexSupport::new(v1, v2, v3).support(d);
                if *radius > 0.0 {
                    p + sphere_point(d, *radius)
                } else {
                    p
                }
            }
            ShapeSupport::Hull(h) => h.support(d),
            ShapeSupport::Custom(c) => c.support(d),
        }
    }
}

impl SupportFunction for ShapeSupport<'_> {
    fn convex_radius(&self) -> f32 {
        match self {
            ShapeSupport::SphereCore { radius } | ShapeSupport::CapsuleCore { radius, .. } => {
                *radius
            }
            ShapeSupport::Sphere { .. } | ShapeSupport::Capsule { .. } => 0.0,
            ShapeSupport::Box { convex_radius, .. }
            | ShapeSupport::TaperedCapsule { convex_radius, .. }
            | ShapeSupport::Cylinder { convex_radius, .. }
            | ShapeSupport::TaperedCylinder { convex_radius, .. } => *convex_radius,
            ShapeSupport::Triangle { radius, .. } => *radius,
            ShapeSupport::Hull(h) => h.convex_radius(),
            ShapeSupport::Custom(c) => c.convex_radius(),
        }
    }
}

/// Fields every convex shape carries.
#[derive(Clone, Debug)]
pub struct ConvexCommon {
    pub user_data: u64,
    pub material: Option<MaterialRef>,
    /// Uniform interior density (kg/m^3).
    pub density: f32,
}

impl Default for ConvexCommon {
    fn default() -> Self {
        Self {
            user_data: 0,
            material: None,
            density: 1000.0,
        }
    }
}

/// Implements the `Shape` methods that are identical for all convex shapes storing a `common: ConvexCommon` field.
macro_rules! convex_shape_common {
    ($sub_type:expr) => {
        fn shape_type(&self) -> $crate::shape::ShapeType {
            $crate::shape::ShapeType::Convex
        }
        fn sub_type(&self) -> $crate::shape::ShapeSubType {
            $sub_type
        }
        fn user_data(&self) -> u64 {
            self.common.user_data
        }
        fn set_user_data(&mut self, user_data: u64) {
            self.common.user_data = user_data;
        }
        fn sub_shape_id_bits_recursive(&self) -> u32 {
            0
        }
        fn leaf_shape(
            &self,
            id: $crate::shape::SubShapeId,
        ) -> Option<(&dyn $crate::shape::Shape, $crate::shape::SubShapeId)> {
            Some((self, id))
        }
        fn material(&self, _id: $crate::shape::SubShapeId) -> &$crate::material::MaterialRef {
            $crate::material::material_or_default(&self.common.material)
        }
        fn as_convex(&self) -> Option<&dyn $crate::shape::ConvexShape> {
            Some(self)
        }
    };
}
pub(crate) use convex_shape_common;

/// Implements the density and material setters of `ConvexShape` for shapes storing a `common: ConvexCommon` field.
macro_rules! convex_density {
    () => {
        fn density(&self) -> f32 {
            self.common.density
        }
        fn set_density(&mut self, density: f32) {
            self.common.density = density;
        }
        fn set_material(&mut self, material: Option<$crate::material::MaterialRef>) {
            self.common.material = material;
        }
    };
}
pub(crate) use convex_density;

/// A shape that GJK/EPA can collide through its support function.
pub trait ConvexShape: Shape {
    /// Support function of the shape scaled by `scale` (local space, around the center of mass).
    fn support_function(&self, mode: SupportMode, scale: Vec3A) -> ShapeSupport<'_>;

    /// Uniform interior density (kg/m^3).
    fn density(&self) -> f32;

    fn set_density(&mut self, density: f32);

    /// Replaces the material (`None` = default material).
    fn set_material(&mut self, material: Option<MaterialRef>);
}

/// Ray cast through GJK on the full support function; the fallback for shapes without an analytic test.
pub fn cast_ray_gjk(
    shape: &dyn ConvexShape,
    ray: &RayCast,
    id_creator: SubShapeIdCreator,
    hit: &mut RayCastResult,
) -> bool {
    let support = shape.support_function(SupportMode::IncludeConvexRadius, Vec3A::ONE);
    let mut gjk = GjkClosestPoint::default();
    if gjk.cast_ray(
        ray.origin,
        ray.direction,
        DEFAULT_COLLISION_TOLERANCE,
        &support,
        &mut hit.fraction,
    ) {
        hit.sub_shape_id2 = id_creator.id();
        true
    } else {
        false
    }
}

/// Multi-hit ray cast for convex shapes on top of `Shape::cast_ray`: reports the entry hit and,
/// when back faces are requested, the exit hit found by casting the ray backwards.
pub fn cast_ray_with_collector(
    shape: &dyn ConvexShape,
    ray: &RayCast,
    settings: &RayCastSettings,
    id_creator: SubShapeIdCreator,
    collector: &mut CastRayCollector,
    filter: &dyn ShapeFilter,
) {
    if !filter.should_collide(shape, id_creator.id()) {
        return;
    }

    let mut hit = RayCastResult {
        fraction: collector.early_out_fraction(),
        ..Default::default()
    };
    if !shape.cast_ray(ray, id_creator, &mut hit) {
        return;
    }

    // A hit at 0 means the ray starts inside; only solid shapes report it.
    if settings.treat_convex_as_solid || hit.fraction > 0.0 {
        collector.add_hit(&hit);
    }

    if settings.back_face_mode_convex == BackFaceMode::CollideWithBackFaces
        && !collector.should_early_out()
    {
        // Cast back from the early-out fraction to the entry hit to find the exit point.
        let start_fraction = collector.early_out_fraction().min(1.0);
        let delta_fraction = hit.fraction - start_fraction;
        if delta_fraction < 0.0 {
            let inverted = RayCast::new(
                ray.origin + start_fraction * ray.direction,
                delta_fraction * ray.direction,
            );
            let mut inverted_hit = RayCastResult {
                fraction: 1.0,
                ..Default::default()
            };
            // Fraction 0 means the ray ends inside the shape: no exit hit.
            if shape.cast_ray(&inverted, id_creator, &mut inverted_hit)
                && inverted_hit.fraction > 0.0
            {
                inverted_hit.fraction =
                    hit.fraction + (inverted_hit.fraction - 1.0) * delta_fraction;
                collector.add_hit(&inverted_hit);
            }
        }
    }
}

/// Point containment through GJK (point vs full support function).
pub fn collide_point_gjk(
    shape: &dyn ConvexShape,
    point: Vec3A,
    id_creator: SubShapeIdCreator,
    collector: &mut CollidePointCollector,
    filter: &dyn ShapeFilter,
) {
    if !filter.should_collide(shape, id_creator.id()) {
        return;
    }
    if !shape.local_bounds().contains(point) {
        return;
    }
    let support = shape.support_function(SupportMode::IncludeConvexRadius, Vec3A::ONE);
    let mut gjk = GjkClosestPoint::default();
    let mut v = point;
    if gjk.intersects(
        &support,
        &PointConvexSupport { point },
        DEFAULT_COLLISION_TOLERANCE,
        &mut v,
    ) {
        collector.add_hit(&CollidePointResult {
            sub_shape_id2: id_creator.id(),
            ..Default::default()
        });
    }
}

/// Collides two convex shapes: GJK on the shrunk shapes, EPA on the full shapes when the cores overlap.
#[allow(clippy::too_many_arguments)]
pub fn collide_convex_vs_convex(
    shape1: &dyn Shape,
    shape2: &dyn Shape,
    scale1: Vec3A,
    scale2: Vec3A,
    center_of_mass_transform1: &Affine3A,
    center_of_mass_transform2: &Affine3A,
    sub_shape_id_creator1: SubShapeIdCreator,
    sub_shape_id_creator2: SubShapeIdCreator,
    settings: &CollideShapeSettings,
    collector: &mut CollideShapeCollector,
    _filter: &dyn ShapeFilter,
) {
    let shape1 = shape1.as_convex().expect("shape 1 must be convex");
    let shape2 = shape2.as_convex().expect("shape 2 must be convex");

    let transform_2_to_1 =
        inverse_rotation_translation(center_of_mass_transform1) * *center_of_mass_transform2;

    let mut max_separation_distance = settings.max_separation_distance;
    let mut bounds1 = shape1.local_bounds().scaled(scale1);
    bounds1.expand_by(Vec3A::splat(max_separation_distance));
    let bounds2 = shape2.local_bounds().scaled(scale2);
    if !OrientedBox::from_aabox(&transform_2_to_1, &bounds2).overlaps_aabox(&bounds1, 1.0e-6) {
        return;
    }

    // Shape 2 is most likely pushed out along the line between the centers of mass.
    let mut penetration_axis = transform_2_to_1.translation;
    if is_near_zero(penetration_axis, 1.0e-12) {
        penetration_axis = Vec3A::X;
    }

    let (mut point1, mut point2) = (Vec3A::ZERO, Vec3A::ZERO);
    let mut pen_depth = EpaPenetrationDepth::default();
    let status = {
        let s1 = shape1.support_function(SupportMode::ExcludeConvexRadius, scale1);
        let s2 = shape2.support_function(SupportMode::ExcludeConvexRadius, scale2);
        let transformed2 = TransformedConvexObject::new(transform_2_to_1, &s2);
        pen_depth.penetration_depth_step_gjk(
            &s1,
            s1.convex_radius() + max_separation_distance,
            &transformed2,
            s2.convex_radius(),
            settings.collision_tolerance,
            &mut penetration_axis,
            &mut point1,
            &mut point2,
        )
    };

    match status {
        EpaStatus::Colliding => {}
        EpaStatus::NotColliding => return,
        EpaStatus::Indeterminate => {
            // The shapes overlap, but EPA may numerically find them apart; a small inflation
            // (at most 1) prevents missing the collision without blowing up the shape.
            max_separation_distance = max_separation_distance.min(1.0);
            let s1 = shape1.support_function(SupportMode::IncludeConvexRadius, scale1);
            let s2 = shape2.support_function(SupportMode::IncludeConvexRadius, scale2);
            let inflated1 = AddConvexRadius::new(&s1, max_separation_distance);
            let transformed2 = TransformedConvexObject::new(transform_2_to_1, &s2);
            if !pen_depth.penetration_depth_step_epa(
                &inflated1,
                &transformed2,
                settings.penetration_tolerance,
                &mut penetration_axis,
                &mut point1,
                &mut point2,
            ) {
                return;
            }
        }
    }

    let penetration_depth = (point2 - point1).length() - max_separation_distance;
    if -penetration_depth >= collector.early_out_fraction() {
        return;
    }

    // Remove the added separation distance from point 1.
    let axis_len = penetration_axis.length();
    if axis_len > 0.0 {
        point1 -= penetration_axis * (max_separation_distance / axis_len);
    }

    let t1 = center_of_mass_transform1;
    let mut result = CollideShapeResult::new(
        t1.transform_point3a(point1),
        t1.transform_point3a(point2),
        t1.transform_vector3a(penetration_axis),
        penetration_depth,
        sub_shape_id_creator1.id(),
        sub_shape_id_creator2.id(),
    );
    if settings.collect_faces_mode == CollectFacesMode::CollectFaces {
        shape1.supporting_face(
            SubShapeId::EMPTY,
            -penetration_axis,
            scale1,
            t1,
            &mut result.shape1_face,
        );
        shape2.supporting_face(
            SubShapeId::EMPTY,
            transform_2_to_1
                .matrix3
                .transpose()
                .mul_vec3a(penetration_axis),
            scale2,
            center_of_mass_transform2,
            &mut result.shape2_face,
        );
    }
    collector.add_hit(&result);
}

/// Casts a convex shape against a convex shape (GJK ray cast on the Minkowski difference).
#[allow(clippy::too_many_arguments)]
pub fn cast_convex_vs_convex(
    shape_cast: &ShapeCast,
    settings: &ShapeCastSettings,
    shape: &dyn Shape,
    scale: Vec3A,
    _filter: &dyn ShapeFilter,
    center_of_mass_transform2: &Affine3A,
    sub_shape_id_creator1: SubShapeIdCreator,
    sub_shape_id_creator2: SubShapeIdCreator,
    collector: &mut CastShapeCollector,
) {
    let cast_shape = shape_cast
        .shape
        .as_convex()
        .expect("cast shape must be convex");
    let shape = shape.as_convex().expect("target shape must be convex");

    let mode = if settings.use_shrunken_shape_and_convex_radius {
        SupportMode::ExcludeConvexRadius
    } else {
        SupportMode::Default
    };
    let cast_support = cast_shape.support_function(mode, shape_cast.scale);
    let target_support = shape.support_function(mode, scale);

    let mut epa = EpaPenetrationDepth::default();
    let mut fraction = collector.early_out_fraction();
    let (mut point_a, mut point_b, mut contact_normal) = (Vec3A::ZERO, Vec3A::ZERO, Vec3A::ZERO);
    if !epa.cast_shape(
        &shape_cast.center_of_mass_start,
        shape_cast.direction,
        settings.collision_tolerance,
        settings.penetration_tolerance,
        &cast_support,
        &target_support,
        cast_support.convex_radius() + settings.extra_convex_radius,
        target_support.convex_radius(),
        settings.return_deepest_point,
        &mut fraction,
        &mut point_a,
        &mut point_b,
        &mut contact_normal,
    ) {
        return;
    }
    // Moving away from the hit means it is a back face.
    if settings.back_face_mode_convex == BackFaceMode::IgnoreBackFaces
        && contact_normal.dot(shape_cast.direction) < 0.0
    {
        return;
    }

    let t2 = center_of_mass_transform2;
    let mut result = ShapeCastResult::new(
        fraction,
        t2.transform_point3a(point_a),
        t2.transform_point3a(point_b),
        t2.transform_vector3a(contact_normal),
        false,
        sub_shape_id_creator1.id(),
        sub_shape_id_creator2.id(),
    );
    if fraction == 0.0 && -result.penetration_depth >= collector.early_out_fraction() {
        return;
    }

    if settings.collect_faces_mode == CollectFacesMode::CollectFaces {
        let mut transform_1_to_2 = shape_cast.center_of_mass_start;
        transform_1_to_2.translation += fraction * shape_cast.direction;
        cast_shape.supporting_face(
            SubShapeId::EMPTY,
            transform_1_to_2
                .matrix3
                .transpose()
                .mul_vec3a(-contact_normal),
            shape_cast.scale,
            &(*t2 * transform_1_to_2),
            &mut result.shape1_face,
        );
        shape.supporting_face(
            SubShapeId::EMPTY,
            contact_normal,
            scale,
            t2,
            &mut result.shape2_face,
        );
    }
    collector.add_hit(&result);
}

/// Registers convex vs convex for every pair of convex sub types.
pub(crate) fn register(table: &mut DispatchTable) {
    for s1 in ShapeSubType::CONVEX {
        for s2 in ShapeSubType::CONVEX {
            table.register_collide(s1, s2, collide_convex_vs_convex);
            table.register_cast(s1, s2, cast_convex_vs_convex);
        }
    }
}

/// Triangulates a convex shape by sampling its support function in the directions of a unit sphere mesh.
pub fn get_triangles_from_support(
    shape: &dyn ConvexShape,
    _bounds: &AABox,
    position_com: Vec3A,
    rotation: Quat,
    scale: Vec3A,
    sink: &mut TriangleSink,
) {
    let local_to_world = Affine3A::from_rotation_translation(rotation, position_com.into())
        * Affine3A::from_scale(scale.into());
    let inside_out = scale_helpers::is_inside_out(scale);
    let support = shape.support_function(SupportMode::IncludeConvexRadius, Vec3A::ONE);
    let material = shape.material(Default::default());
    for t in triangles::unit_sphere().as_chunks::<3>().0 {
        let p = |v: Vec3A| local_to_world.transform_point3a(support.support(v));
        let tri = if inside_out {
            [p(t[0]), p(t[2]), p(t[1])]
        } else {
            [p(t[0]), p(t[1]), p(t[2])]
        };
        if sink(&tri, material) == ControlFlow::Break(()) {
            return;
        }
    }
}

use std::sync::Arc;

use crate::collision::{
    BackFaceMode, CastConvexVsTriangles, CastRayCollector, CastShapeCollector,
    CastSphereVsTriangles, CollideConvexVsTriangles, CollidePointCollector, CollideShapeCollector,
    CollideShapeSettings, CollideSphereVsTriangles, DispatchTable, RayCast, RayCastResult,
    RayCastSettings, ShapeCast, ShapeCastSettings, ShapeFilter, reversed_cast_shape,
    reversed_collide_shape,
};
use crate::geometry::AABox;
use crate::geometry::ray::ray_triangle;
use crate::material::MaterialRef;
use crate::math::{Affine3A, Quat, Vec3A};
use crate::shape::convex::{ConvexCommon, convex_density, convex_shape_common};
use crate::shape::{
    ConvexShape, MassProperties, Shape, ShapeError, ShapeResult, ShapeSettings, ShapeStats,
    ShapeSubType, ShapeSupport, SphereShape, SubShapeId, SubShapeIdCreator, SupportMode,
    SupportingFace, TriangleSink, scale_helpers,
};

/// Settings for a [`TriangleShape`].
#[derive(Clone, Debug)]
pub struct TriangleShapeSettings {
    /// Vertices, counter clockwise seen from the front.
    pub v1: Vec3A,
    pub v2: Vec3A,
    pub v3: Vec3A,
    /// Only used for shape-vs-shape collision; queries treat the triangle as infinitely thin.
    pub convex_radius: f32,
    pub material: Option<MaterialRef>,
    pub density: f32,
    pub user_data: u64,
}

impl TriangleShapeSettings {
    pub fn new(v1: Vec3A, v2: Vec3A, v3: Vec3A) -> Self {
        Self {
            v1,
            v2,
            v3,
            convex_radius: 0.0,
            material: None,
            density: 1000.0,
            user_data: 0,
        }
    }
}

impl ShapeSettings for TriangleShapeSettings {
    fn create(&self) -> ShapeResult {
        if self.convex_radius < 0.0 {
            return Err(ShapeError::new("Invalid convex radius"));
        }
        let mut shape = TriangleShape::new(self.v1, self.v2, self.v3, self.convex_radius);
        shape.common = ConvexCommon {
            user_data: self.user_data,
            material: self.material.clone(),
            density: self.density,
        };
        Ok(Arc::new(shape))
    }
}

/// A single triangle as a convex shape. It has no volume (and no mass); point queries never hit.
#[derive(Clone, Debug)]
pub struct TriangleShape {
    pub(super) v1: Vec3A,
    pub(super) v2: Vec3A,
    pub(super) v3: Vec3A,
    pub(super) convex_radius: f32,
    pub(super) common: ConvexCommon,
}

impl TriangleShape {
    pub fn new(v1: Vec3A, v2: Vec3A, v3: Vec3A, convex_radius: f32) -> Self {
        debug_assert!(convex_radius >= 0.0);
        Self {
            v1,
            v2,
            v3,
            convex_radius,
            common: ConvexCommon::default(),
        }
    }

    pub fn vertices(&self) -> [Vec3A; 3] {
        [self.v1, self.v2, self.v3]
    }

    pub fn convex_radius(&self) -> f32 {
        self.convex_radius
    }
}

impl Shape for TriangleShape {
    convex_shape_common!(ShapeSubType::Triangle);
    fn collide_soft_body_vertices(
        &self,
        com_transform: &Affine3A,
        scale: Vec3A,
        vertices: &mut [crate::soft_body::SoftBodyVertex],
        colliding_shape_index: i32,
    ) {
        super::soft_body_vertices::triangle(
            self,
            com_transform,
            scale,
            vertices,
            colliding_shape_index,
        );
    }

    fn local_bounds(&self) -> AABox {
        let mut b = AABox::new(self.v1, self.v1);
        b.encapsulate(self.v2);
        b.encapsulate(self.v3);
        b.expand_by(Vec3A::splat(self.convex_radius));
        b
    }

    fn world_space_bounds(&self, com_transform: &Affine3A, scale: Vec3A) -> AABox {
        debug_assert!(self.is_valid_scale(scale));
        let p = |v: Vec3A| com_transform.transform_point3a(scale * v);
        let mut b = AABox::new(p(self.v1), p(self.v1));
        b.encapsulate(p(self.v2));
        b.encapsulate(p(self.v3));
        b.expand_by(scale.abs() * self.convex_radius);
        b
    }

    fn inner_radius(&self) -> f32 {
        self.convex_radius
    }

    /// A triangle has no volume; bodies using it must provide their own mass properties.
    fn mass_properties(&self) -> MassProperties {
        MassProperties::default()
    }

    fn surface_normal(&self, id: SubShapeId, _local_surface_position: Vec3A) -> Vec3A {
        debug_assert!(id.is_empty());
        let cross = (self.v2 - self.v1).cross(self.v3 - self.v1);
        let len = cross.length();
        if len != 0.0 { cross / len } else { Vec3A::Y }
    }

    fn supporting_face(
        &self,
        id: SubShapeId,
        _direction: Vec3A,
        scale: Vec3A,
        com_transform: &Affine3A,
        out: &mut SupportingFace,
    ) {
        debug_assert!(id.is_empty());
        out.clear();
        let p = |v: Vec3A| com_transform.transform_point3a(scale * v);
        out.push(p(self.v1));
        // Scaling inside out flips the winding.
        if scale_helpers::is_inside_out(scale) {
            out.push(p(self.v3));
            out.push(p(self.v2));
        } else {
            out.push(p(self.v2));
            out.push(p(self.v3));
        }
    }

    fn cast_ray(
        &self,
        ray: &RayCast,
        id_creator: SubShapeIdCreator,
        hit: &mut RayCastResult,
    ) -> bool {
        let fraction = ray_triangle(ray.origin, ray.direction, self.v1, self.v2, self.v3);
        if fraction < hit.fraction {
            hit.fraction = fraction;
            hit.sub_shape_id2 = id_creator.id();
            true
        } else {
            false
        }
    }

    fn cast_ray_with_collector(
        &self,
        ray: &RayCast,
        settings: &RayCastSettings,
        id_creator: SubShapeIdCreator,
        collector: &mut CastRayCollector,
        filter: &dyn ShapeFilter,
    ) {
        if !filter.should_collide(self, id_creator.id()) {
            return;
        }
        if settings.back_face_mode_triangles == BackFaceMode::IgnoreBackFaces
            && (self.v2 - self.v1)
                .cross(self.v3 - self.v1)
                .dot(ray.direction)
                > 0.0
        {
            return;
        }
        let fraction = ray_triangle(ray.origin, ray.direction, self.v1, self.v2, self.v3);
        if fraction < collector.early_out_fraction() {
            collector.add_hit(&RayCastResult {
                fraction,
                sub_shape_id2: id_creator.id(),
                ..Default::default()
            });
        }
    }

    /// A point can't be inside a triangle.
    fn collide_point(
        &self,
        _: Vec3A,
        _: SubShapeIdCreator,
        _: &mut CollidePointCollector,
        _: &dyn ShapeFilter,
    ) {
    }

    fn get_triangles(
        &self,
        _bounds: &AABox,
        position_com: Vec3A,
        rotation: Quat,
        scale: Vec3A,
        sink: &mut TriangleSink,
    ) {
        let m = Affine3A::from_rotation_translation(rotation, position_com.into())
            * Affine3A::from_scale(scale.into());
        let tri = [
            m.transform_point3a(self.v1),
            m.transform_point3a(self.v2),
            m.transform_point3a(self.v3),
        ];
        let _ = sink(&tri, self.material(SubShapeId::EMPTY));
    }

    fn stats(&self) -> ShapeStats {
        ShapeStats {
            size_bytes: std::mem::size_of::<Self>(),
            num_triangles: 1,
        }
    }

    fn submerged_volume(
        &self,
        _com_transform: &Affine3A,
        _scale: Vec3A,
        _surface: &crate::geometry::Plane,
    ) -> crate::shape::SubmergedVolume {
        // A triangle has no volume (unlike other convex shapes, not even its bounding box).
        crate::shape::SubmergedVolume::default()
    }

    fn volume(&self) -> f32 {
        0.0
    }

    /// Any scale works without convex radius; a rounded triangle needs uniform scale.
    fn is_valid_scale(&self, scale: Vec3A) -> bool {
        !scale_helpers::is_zero_scale(scale)
            && (self.convex_radius == 0.0 || scale_helpers::is_uniform_scale(scale.abs()))
    }

    fn make_scale_valid(&self, scale: Vec3A) -> Vec3A {
        let scale = scale_helpers::make_non_zero_scale(scale);
        if self.convex_radius == 0.0 {
            scale
        } else {
            scale.signum() * scale_helpers::make_uniform_scale(scale.abs())
        }
    }
}

impl ConvexShape for TriangleShape {
    convex_density!();

    fn support_function(&self, mode: SupportMode, scale: Vec3A) -> ShapeSupport<'_> {
        let vertices = [scale * self.v1, scale * self.v2, scale * self.v3];
        let radius = match mode {
            SupportMode::IncludeConvexRadius | SupportMode::Default => self.convex_radius,
            SupportMode::ExcludeConvexRadius => 0.0,
        };
        ShapeSupport::Triangle { vertices, radius }
    }
}

fn triangle_shape(shape: &dyn Shape) -> &TriangleShape {
    shape
        .downcast_ref::<TriangleShape>()
        .expect("shape must be a triangle")
}

#[allow(clippy::too_many_arguments)]
fn collide_convex_vs_triangle(
    shape1: &dyn Shape,
    shape2: &dyn Shape,
    scale1: Vec3A,
    scale2: Vec3A,
    transform1: &Affine3A,
    transform2: &Affine3A,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    settings: &CollideShapeSettings,
    collector: &mut CollideShapeCollector,
    _filter: &dyn ShapeFilter,
) {
    let t = triangle_shape(shape2);
    let convex = shape1.as_convex().expect("shape 1 must be convex");
    CollideConvexVsTriangles::new(
        convex,
        scale1,
        scale2,
        transform1,
        transform2,
        id_creator1.id(),
        settings,
        collector,
    )
    .collide(t.v1, t.v2, t.v3, 0b111, id_creator2.id());
}

#[allow(clippy::too_many_arguments)]
fn collide_sphere_vs_triangle(
    shape1: &dyn Shape,
    shape2: &dyn Shape,
    scale1: Vec3A,
    scale2: Vec3A,
    transform1: &Affine3A,
    transform2: &Affine3A,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    settings: &CollideShapeSettings,
    collector: &mut CollideShapeCollector,
    _filter: &dyn ShapeFilter,
) {
    let t = triangle_shape(shape2);
    let sphere = shape1
        .downcast_ref::<SphereShape>()
        .expect("shape 1 must be a sphere");
    CollideSphereVsTriangles::new(
        sphere,
        scale1,
        scale2,
        transform1,
        transform2,
        id_creator1.id(),
        settings,
        collector,
    )
    .collide(t.v1, t.v2, t.v3, 0b111, id_creator2.id());
}

#[allow(clippy::too_many_arguments)]
fn cast_convex_vs_triangle(
    shape_cast: &ShapeCast,
    settings: &ShapeCastSettings,
    shape: &dyn Shape,
    scale: Vec3A,
    _filter: &dyn ShapeFilter,
    transform2: &Affine3A,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    collector: &mut CastShapeCollector,
) {
    let t = triangle_shape(shape);
    CastConvexVsTriangles::new(
        shape_cast,
        settings,
        scale,
        transform2,
        id_creator1,
        collector,
    )
    .cast(t.v1, t.v2, t.v3, 0b111, id_creator2.id());
}

#[allow(clippy::too_many_arguments)]
fn cast_sphere_vs_triangle(
    shape_cast: &ShapeCast,
    settings: &ShapeCastSettings,
    shape: &dyn Shape,
    scale: Vec3A,
    _filter: &dyn ShapeFilter,
    transform2: &Affine3A,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    collector: &mut CastShapeCollector,
) {
    let t = triangle_shape(shape);
    CastSphereVsTriangles::new(
        shape_cast,
        settings,
        scale,
        transform2,
        id_creator1,
        collector,
    )
    .cast(t.v1, t.v2, t.v3, 0b111, id_creator2.id());
}

pub(crate) fn register(table: &mut DispatchTable) {
    use ShapeSubType::{Sphere, Triangle};
    for s in ShapeSubType::CONVEX {
        table.register_collide(s, Triangle, collide_convex_vs_triangle);
        table.register_cast(s, Triangle, cast_convex_vs_triangle);
        // Triangle vs triangle must not be reversed onto itself.
        if s != Triangle {
            table.register_collide(Triangle, s, reversed_collide_shape);
            table.register_cast(Triangle, s, reversed_cast_shape);
        }
    }
    table.register_collide(Sphere, Triangle, collide_sphere_vs_triangle);
    table.register_cast(Sphere, Triangle, cast_sphere_vs_triangle);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::{AllHitCollector, DefaultShapeFilter};
    use crate::shape::test_helpers::check_point_outside;

    fn triangle() -> TriangleShape {
        TriangleShape::new(Vec3A::ZERO, Vec3A::Z, Vec3A::X, 0.0)
    }

    #[test]
    fn ray_hits_from_both_sides_unless_back_faces_are_ignored() {
        let t = triangle();
        let down = RayCast::new(Vec3A::new(0.2, 1.0, 0.2), Vec3A::new(0.0, -2.0, 0.0));
        let up = RayCast::new(Vec3A::new(0.2, -1.0, 0.2), Vec3A::new(0.0, 2.0, 0.0));
        for ray in [down, up] {
            let mut hit = RayCastResult::default();
            assert!(t.cast_ray(&ray, SubShapeIdCreator::new(), &mut hit));
            assert_eq!(hit.fraction, 0.5);
        }

        let hits = |ray: &RayCast, mode| {
            let mut settings = RayCastSettings::default();
            settings.set_back_face_mode(mode);
            let mut c = AllHitCollector::new();
            t.cast_ray_with_collector(
                ray,
                &settings,
                SubShapeIdCreator::new(),
                &mut c,
                &DefaultShapeFilter,
            );
            c.hits.len()
        };
        // The front faces +Y (counter clockwise seen from above).
        assert_eq!(hits(&down, BackFaceMode::IgnoreBackFaces), 1);
        assert_eq!(hits(&up, BackFaceMode::IgnoreBackFaces), 0);
        assert_eq!(hits(&up, BackFaceMode::CollideWithBackFaces), 1);
    }

    #[test]
    fn points_never_hit_a_triangle() {
        check_point_outside(&triangle(), Vec3A::new(0.2, 0.0, 0.2));
    }

    #[test]
    fn negative_convex_radius_is_rejected() {
        let mut s = TriangleShapeSettings::new(Vec3A::ZERO, Vec3A::Z, Vec3A::X);
        s.convex_radius = -1.0;
        assert_eq!(
            s.create().unwrap_err(),
            ShapeError::new("Invalid convex radius")
        );
    }

    #[test]
    fn non_uniform_scale_needs_zero_convex_radius() {
        assert!(triangle().is_valid_scale(Vec3A::new(1.0, 2.0, 3.0)));
        assert!(
            !TriangleShape::new(Vec3A::ZERO, Vec3A::Z, Vec3A::X, 0.1)
                .is_valid_scale(Vec3A::new(1.0, 2.0, 3.0))
        );
    }

    #[test]
    fn surface_normal_follows_winding() {
        assert_eq!(
            triangle().surface_normal(SubShapeId::EMPTY, Vec3A::ZERO),
            Vec3A::Y
        );
    }
}

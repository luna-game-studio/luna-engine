use std::sync::Arc;

use crate::collision::{
    BackFaceMode, CastRayCollector, CollidePointCollector, CollidePointResult, RayCast,
    RayCastResult, RayCastSettings, ShapeFilter,
};
use crate::geometry::AABox;
use crate::geometry::ray::{RayInvDirection, ray_aabox, ray_aabox_min_max};
use crate::material::MaterialRef;
use crate::math::{Affine3A, Quat, Vec3A, lowest_component_index};
use crate::settings::DEFAULT_CONVEX_RADIUS;
use crate::shape::convex::{ConvexCommon, convex_density, convex_shape_common};
use crate::shape::{
    ConvexShape, MassProperties, Shape, ShapeError, ShapeResult, ShapeSettings, ShapeStats,
    ShapeSubType, ShapeSupport, SubShapeId, SubShapeIdCreator, SupportMode, SupportingFace,
    TriangleSink, scale_helpers, triangles,
};

/// Settings for a [`BoxShape`].
#[derive(Clone, Debug)]
pub struct BoxShapeSettings {
    pub half_extent: Vec3A,
    /// Rounding radius; clamped to the smallest half extent.
    pub convex_radius: f32,
    pub material: Option<MaterialRef>,
    pub density: f32,
    pub user_data: u64,
}

impl BoxShapeSettings {
    /// Box with the default convex radius.
    pub fn new(half_extent: Vec3A) -> Self {
        Self {
            half_extent,
            convex_radius: DEFAULT_CONVEX_RADIUS,
            material: None,
            density: 1000.0,
            user_data: 0,
        }
    }
}

impl ShapeSettings for BoxShapeSettings {
    fn create(&self) -> ShapeResult {
        if self.half_extent.min_element() < 0.0 {
            return Err(ShapeError::new("Invalid half extent"));
        }
        if self.convex_radius < 0.0 {
            return Err(ShapeError::new("Invalid convex radius"));
        }
        let mut shape = BoxShape::new(self.half_extent, self.convex_radius);
        shape.common = ConvexCommon {
            user_data: self.user_data,
            material: self.material.clone(),
            density: self.density,
        };
        Ok(Arc::new(shape))
    }
}

/// Box centered at the origin with rounded edges of `convex_radius`.
#[derive(Clone, Debug)]
pub struct BoxShape {
    pub(super) half_extent: Vec3A,
    pub(super) convex_radius: f32,
    pub(super) common: ConvexCommon,
}

/// Unit cube triangles (counter clockwise from outside).
#[rustfmt::skip]
const UNIT_BOX_TRIANGLES: [Vec3A; 36] = {
    const fn v(x: f32, y: f32, z: f32) -> Vec3A { Vec3A::new(x, y, z) }
    [
        v(-1.0, 1.0, -1.0), v(-1.0, 1.0, 1.0), v(1.0, 1.0, 1.0),
        v(-1.0, 1.0, -1.0), v(1.0, 1.0, 1.0), v(1.0, 1.0, -1.0),
        v(-1.0, -1.0, -1.0), v(1.0, -1.0, -1.0), v(1.0, -1.0, 1.0),
        v(-1.0, -1.0, -1.0), v(1.0, -1.0, 1.0), v(-1.0, -1.0, 1.0),
        v(-1.0, 1.0, -1.0), v(-1.0, -1.0, -1.0), v(-1.0, -1.0, 1.0),
        v(-1.0, 1.0, -1.0), v(-1.0, -1.0, 1.0), v(-1.0, 1.0, 1.0),
        v(1.0, 1.0, 1.0), v(1.0, -1.0, 1.0), v(1.0, -1.0, -1.0),
        v(1.0, 1.0, 1.0), v(1.0, -1.0, -1.0), v(1.0, 1.0, -1.0),
        v(-1.0, 1.0, 1.0), v(-1.0, -1.0, 1.0), v(1.0, -1.0, 1.0),
        v(-1.0, 1.0, 1.0), v(1.0, -1.0, 1.0), v(1.0, 1.0, 1.0),
        v(-1.0, 1.0, -1.0), v(1.0, 1.0, -1.0), v(1.0, -1.0, -1.0),
        v(-1.0, 1.0, -1.0), v(1.0, -1.0, -1.0), v(-1.0, -1.0, -1.0),
    ]
};

impl BoxShape {
    /// Box with default material and density; the convex radius is clamped to the smallest half extent.
    pub fn new(half_extent: Vec3A, convex_radius: f32) -> Self {
        debug_assert!(half_extent.min_element() >= 0.0 && convex_radius >= 0.0);
        Self {
            half_extent,
            convex_radius: convex_radius.min(half_extent.min_element()),
            common: ConvexCommon::default(),
        }
    }

    pub fn half_extent(&self) -> Vec3A {
        self.half_extent
    }

    pub fn convex_radius(&self) -> f32 {
        self.convex_radius
    }
}

impl Shape for BoxShape {
    convex_shape_common!(ShapeSubType::Box);
    fn collide_soft_body_vertices(
        &self,
        com_transform: &Affine3A,
        scale: Vec3A,
        vertices: &mut [crate::soft_body::SoftBodyVertex],
        colliding_shape_index: i32,
    ) {
        super::soft_body_vertices::box_shape(
            self,
            com_transform,
            scale,
            vertices,
            colliding_shape_index,
        );
    }

    fn local_bounds(&self) -> AABox {
        AABox::new(-self.half_extent, self.half_extent)
    }

    fn inner_radius(&self) -> f32 {
        self.half_extent.min_element()
    }

    fn mass_properties(&self) -> MassProperties {
        MassProperties::solid_box(2.0 * self.half_extent, self.common.density)
    }

    fn surface_normal(&self, id: SubShapeId, p: Vec3A) -> Vec3A {
        debug_assert!(id.is_empty());
        // The axis whose face is closest to the point.
        let index = lowest_component_index((p.abs() - self.half_extent).abs());
        let mut normal = Vec3A::ZERO;
        normal[index] = if p[index] > 0.0 { 1.0 } else { -1.0 };
        normal
    }

    fn supporting_face(
        &self,
        id: SubShapeId,
        direction: Vec3A,
        scale: Vec3A,
        com_transform: &Affine3A,
        out: &mut SupportingFace,
    ) {
        debug_assert!(id.is_empty());
        let he = scale.abs() * self.half_extent;
        AABox::new(-he, he).supporting_face(direction, out);
        for v in out.iter_mut() {
            *v = com_transform.transform_point3a(*v);
        }
    }

    fn cast_ray(
        &self,
        ray: &RayCast,
        id_creator: SubShapeIdCreator,
        hit: &mut RayCastResult,
    ) -> bool {
        let inv = RayInvDirection::new(ray.direction);
        let fraction = ray_aabox(ray.origin, &inv, -self.half_extent, self.half_extent).max(0.0);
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
        let inv = RayInvDirection::new(ray.direction);
        let (min_fraction, max_fraction) =
            ray_aabox_min_max(ray.origin, &inv, -self.half_extent, self.half_extent);
        if min_fraction > max_fraction
            || max_fraction < 0.0
            || min_fraction >= collector.early_out_fraction()
        {
            return;
        }
        let mut hit = RayCastResult {
            sub_shape_id2: id_creator.id(),
            ..Default::default()
        };
        if settings.treat_convex_as_solid || min_fraction > 0.0 {
            hit.fraction = min_fraction.max(0.0);
            collector.add_hit(&hit);
        }
        if settings.back_face_mode_convex == BackFaceMode::CollideWithBackFaces
            && max_fraction < collector.early_out_fraction()
        {
            hit.fraction = max_fraction;
            collector.add_hit(&hit);
        }
    }

    fn collide_point(
        &self,
        point: Vec3A,
        id_creator: SubShapeIdCreator,
        collector: &mut CollidePointCollector,
        filter: &dyn ShapeFilter,
    ) {
        if filter.should_collide(self, id_creator.id()) && point.abs().cmple(self.half_extent).all()
        {
            collector.add_hit(&CollidePointResult {
                sub_shape_id2: id_creator.id(),
                ..Default::default()
            });
        }
    }

    fn get_triangles(
        &self,
        _bounds: &AABox,
        position_com: Vec3A,
        rotation: Quat,
        scale: Vec3A,
        sink: &mut TriangleSink,
    ) {
        let local_to_world = Affine3A::from_rotation_translation(rotation, position_com.into())
            * Affine3A::from_scale((scale * self.half_extent).into());
        let _ = triangles::emit(
            &local_to_world,
            &UNIT_BOX_TRIANGLES,
            scale_helpers::is_inside_out(scale),
            self.material(SubShapeId::EMPTY),
            sink,
        );
    }

    fn stats(&self) -> ShapeStats {
        ShapeStats {
            size_bytes: std::mem::size_of::<Self>(),
            num_triangles: 12,
        }
    }

    fn volume(&self) -> f32 {
        self.local_bounds().volume()
    }
}

impl ConvexShape for BoxShape {
    convex_density!();

    fn support_function(&self, mode: SupportMode, scale: Vec3A) -> ShapeSupport<'_> {
        let scaled_half_extent = scale.abs() * self.half_extent;
        match mode {
            SupportMode::IncludeConvexRadius | SupportMode::Default => ShapeSupport::Box {
                half_extent: scaled_half_extent,
                convex_radius: 0.0,
            },
            SupportMode::ExcludeConvexRadius => {
                let convex_radius = scale_helpers::scale_convex_radius(self.convex_radius, scale);
                ShapeSupport::Box {
                    half_extent: scaled_half_extent - Vec3A::splat(convex_radius),
                    convex_radius,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::test_helpers::*;

    #[test]
    fn rays_hit_box_faces_on_every_axis() {
        let shape = BoxShape::new(Vec3A::new(2.0, 3.0, 4.0), DEFAULT_CONVEX_RADIUS);
        check_rays(
            &shape,
            Vec3A::new(-2.0, 0.0, 0.0),
            Vec3A::new(2.0, 0.0, 0.0),
        );
        check_rays(
            &shape,
            Vec3A::new(0.0, -3.0, 0.0),
            Vec3A::new(0.0, 3.0, 0.0),
        );
        check_rays(
            &shape,
            Vec3A::new(0.0, 0.0, -4.0),
            Vec3A::new(0.0, 0.0, 4.0),
        );
    }

    #[test]
    fn points_just_inside_hit_and_just_outside_miss() {
        let half = Vec3A::new(0.1, 0.2, 0.3);
        let shape = BoxShape::new(half, DEFAULT_CONVEX_RADIUS);
        for p in CUBE_AND_ZERO_PROBES {
            check_point_inside(&shape, 0.99 * half * p);
        }
        for p in CUBE_PROBES {
            check_point_outside(&shape, 1.01 * half * p);
        }
    }

    #[test]
    fn negative_extent_or_radius_is_rejected_and_zero_box_gets_zero_radius() {
        assert_eq!(
            BoxShapeSettings::new(Vec3A::new(-1.0, 1.0, 1.0))
                .create()
                .unwrap_err(),
            ShapeError::new("Invalid half extent")
        );
        let mut settings = BoxShapeSettings::new(Vec3A::ONE);
        settings.convex_radius = -1.0;
        assert_eq!(
            settings.create().unwrap_err(),
            ShapeError::new("Invalid convex radius")
        );

        let mut zero = BoxShapeSettings::new(Vec3A::ZERO);
        zero.convex_radius = 1.0;
        let created = zero.create().unwrap();
        assert_eq!(
            created.downcast_ref::<BoxShape>().unwrap().convex_radius(),
            0.0
        );
        assert_eq!(BoxShape::new(Vec3A::ZERO, 1.0).convex_radius(), 0.0);
    }

    #[test]
    fn shrunk_support_plus_radius_rebuilds_the_box() {
        let shape = BoxShape::new(Vec3A::new(1.0, 2.0, 3.0), 0.05);
        let d = Vec3A::ONE;
        let full = shape.support_function(SupportMode::IncludeConvexRadius, Vec3A::ONE);
        let shrunk = shape.support_function(SupportMode::ExcludeConvexRadius, Vec3A::ONE);
        use crate::geometry::ConvexObject;
        use crate::shape::SupportFunction;
        assert_eq!(full.support(d), Vec3A::new(1.0, 2.0, 3.0));
        assert_eq!(shrunk.convex_radius(), 0.05);
        assert!(
            (shrunk.support(d) - Vec3A::new(0.95, 1.95, 2.95))
                .abs()
                .max_element()
                < 1.0e-6
        );
    }

    #[test]
    fn surface_normal_picks_nearest_face() {
        let shape = BoxShape::new(Vec3A::new(1.0, 2.0, 3.0), 0.0);
        assert_eq!(
            shape.surface_normal(SubShapeId::EMPTY, Vec3A::new(0.99, 0.5, 0.5)),
            Vec3A::X
        );
        assert_eq!(
            shape.surface_normal(SubShapeId::EMPTY, Vec3A::new(0.5, -2.0, 0.5)),
            Vec3A::NEG_Y
        );
    }

    #[test]
    fn triangles_cover_the_box_surface() {
        let shape = BoxShape::new(Vec3A::new(1.0, 2.0, 3.0), 0.0);
        let mut area = 0.0;
        let mut count = 0;
        shape.get_triangles(
            &AABox::biggest(),
            Vec3A::ZERO,
            Quat::IDENTITY,
            Vec3A::new(-1.0, 1.0, 1.0),
            &mut |t, _| {
                let n = (t[1] - t[0]).cross(t[2] - t[0]);
                assert!(
                    n.dot((t[0] + t[1] + t[2]) / 3.0) > 0.0,
                    "triangle must face outwards"
                );
                area += 0.5 * n.length();
                count += 1;
                std::ops::ControlFlow::Continue(())
            },
        );
        assert_eq!(count, shape.stats().num_triangles);
        assert!((area - 2.0 * (2.0 * 4.0 + 4.0 * 6.0 + 6.0 * 2.0)).abs() < 1.0e-3);
    }
}

use std::sync::Arc;

use crate::collision::{
    CastRayCollector, CollidePointCollector, RayCast, RayCastResult, RayCastSettings, ShapeFilter,
};
use crate::geometry::AABox;
use crate::material::MaterialRef;
use crate::math::{Affine3A, Quat, Vec3A};
use crate::settings::CAPSULE_PROJECTION_SLOP;
use crate::shape::convex::{self, ConvexCommon, convex_density, convex_shape_common};
use crate::shape::{
    CapsuleShapeSettings, ConvexShape, MassProperties, RotatedTranslatedShapeSettings, Shape,
    ShapeError, ShapeResult, ShapeSettings, ShapeStats, ShapeSubType, ShapeSupport, SphereShape,
    SubShapeId, SubShapeIdCreator, SupportMode, SupportingFace, TriangleSink, scale_helpers,
};

/// Settings for a [`TaperedCapsuleShape`]: two spheres of different radius on the Y axis and their hull.
///
/// Equal radii create a [`CapsuleShape`](crate::shape::CapsuleShape); when one sphere contains the
/// other a [`SphereShape`] is created (wrapped in a rotated/translated shape when off center).
#[derive(Clone, Debug)]
pub struct TaperedCapsuleShapeSettings {
    /// Half the distance between the sphere centers.
    pub half_height_of_tapered_cylinder: f32,
    pub top_radius: f32,
    pub bottom_radius: f32,
    pub material: Option<MaterialRef>,
    pub density: f32,
    pub user_data: u64,
}

impl TaperedCapsuleShapeSettings {
    pub fn new(half_height_of_tapered_cylinder: f32, top_radius: f32, bottom_radius: f32) -> Self {
        Self {
            half_height_of_tapered_cylinder,
            top_radius,
            bottom_radius,
            material: None,
            density: 1000.0,
            user_data: 0,
        }
    }

    fn is_valid(&self) -> bool {
        self.top_radius > 0.0
            && self.bottom_radius > 0.0
            && self.half_height_of_tapered_cylinder >= 0.0
    }

    /// True when one sphere is inside the other.
    fn is_sphere(&self) -> bool {
        (self.top_radius - self.bottom_radius).abs() >= 2.0 * self.half_height_of_tapered_cylinder
    }
}

impl ShapeSettings for TaperedCapsuleShapeSettings {
    fn create(&self) -> ShapeResult {
        let h = self.half_height_of_tapered_cylinder;
        if self.is_valid() && self.is_sphere() {
            let (radius, center) = if self.top_radius > self.bottom_radius {
                (self.top_radius, h)
            } else {
                (self.bottom_radius, -h)
            };
            let mut sphere = SphereShape::new(radius);
            sphere.set_material(self.material.clone());
            if center.abs() > 1.0e-6 {
                return RotatedTranslatedShapeSettings::new(
                    Vec3A::new(0.0, center, 0.0),
                    Quat::IDENTITY,
                    Arc::new(sphere),
                )
                .create();
            }
            return Ok(Arc::new(sphere));
        }
        if self.top_radius == self.bottom_radius {
            let mut capsule = CapsuleShapeSettings::new(h, self.top_radius);
            capsule.material = self.material.clone();
            capsule.density = self.density;
            capsule.user_data = self.user_data;
            return capsule.create();
        }
        Ok(Arc::new(TaperedCapsuleShape::from_settings(self)?))
    }
}

/// Tapered capsule along Y, recentered on its (approximate) center of mass.
#[derive(Clone, Debug)]
pub struct TaperedCapsuleShape {
    pub(super) center_of_mass: Vec3A,
    pub(super) top_radius: f32,
    pub(super) bottom_radius: f32,
    pub(super) top_center: f32,
    pub(super) bottom_center: f32,
    pub(super) convex_radius: f32,
    pub(super) sin_alpha: f32,
    pub(super) tan_alpha: f32,
    pub(super) common: ConvexCommon,
}

impl TaperedCapsuleShape {
    fn from_settings(s: &TaperedCapsuleShapeSettings) -> Result<Self, ShapeError> {
        let (top_radius, bottom_radius) = (s.top_radius, s.bottom_radius);
        let h = s.half_height_of_tapered_cylinder;
        if top_radius <= 0.0 {
            return Err(ShapeError::new("Invalid top radius"));
        }
        if bottom_radius <= 0.0 {
            return Err(ShapeError::new("Invalid bottom radius"));
        }
        if h <= 0.0 {
            return Err(ShapeError::new("Invalid height"));
        }
        if s.is_sphere() {
            return Err(ShapeError::new(
                "One sphere embedded in other sphere, please use sphere shape instead",
            ));
        }
        // Approximation: the center of mass is half way between the top and bottom of the caps.
        let top_center = h + 0.5 * (bottom_radius - top_radius);
        let bottom_center = -h + 0.5 * (bottom_radius - top_radius);
        // Angle of the cone surface with the Y axis.
        let sin_alpha = (bottom_radius - top_radius) / (top_center - bottom_center);
        Ok(Self {
            center_of_mass: Vec3A::new(0.0, h - top_center, 0.0),
            top_radius,
            bottom_radius,
            top_center,
            bottom_center,
            convex_radius: top_radius.min(bottom_radius),
            sin_alpha,
            // tan(asin(x)) without transcendental functions, so it is identical on every platform.
            tan_alpha: sin_alpha / (1.0 - sin_alpha * sin_alpha).sqrt(),
            common: ConvexCommon {
                user_data: s.user_data,
                material: s.material.clone(),
                density: s.density,
            },
        })
    }

    pub fn top_radius(&self) -> f32 {
        self.top_radius
    }

    pub fn bottom_radius(&self) -> f32 {
        self.bottom_radius
    }

    pub fn half_height(&self) -> f32 {
        0.5 * (self.top_center - self.bottom_center)
    }

    /// Scaled (top center, bottom center, top radius, bottom radius); the sign of Y scale flips the shape.
    fn scaled(&self, scale: Vec3A) -> (f32, f32, f32, f32) {
        debug_assert!(self.is_valid_scale(scale));
        let scale_xz = scale.x.abs();
        (
            scale.y * self.top_center,
            scale.y * self.bottom_center,
            scale_xz * self.top_radius,
            scale_xz * self.bottom_radius,
        )
    }

    /// Mass and inertia are approximated by this box.
    fn inertia_approximation(&self) -> AABox {
        let avg = 0.5 * (self.top_radius + self.bottom_radius);
        AABox::new(
            Vec3A::new(-avg, self.bottom_center - self.bottom_radius, -avg),
            Vec3A::new(avg, self.top_center + self.top_radius, avg),
        )
    }
}

impl Shape for TaperedCapsuleShape {
    convex_shape_common!(ShapeSubType::TaperedCapsule);
    fn collide_soft_body_vertices(
        &self,
        com_transform: &Affine3A,
        scale: Vec3A,
        vertices: &mut [crate::soft_body::SoftBodyVertex],
        colliding_shape_index: i32,
    ) {
        super::soft_body_vertices::tapered_capsule(
            self,
            com_transform,
            scale,
            vertices,
            colliding_shape_index,
        );
    }

    fn center_of_mass(&self) -> Vec3A {
        self.center_of_mass
    }

    fn local_bounds(&self) -> AABox {
        let r = self.top_radius.max(self.bottom_radius);
        AABox::new(
            Vec3A::new(-r, self.bottom_center - self.bottom_radius, -r),
            Vec3A::new(r, self.top_center + self.top_radius, r),
        )
    }

    fn world_space_bounds(&self, com_transform: &Affine3A, scale: Vec3A) -> AABox {
        let (top, bottom, top_r, bottom_r) = self.scaled(scale);
        let bottom_center = com_transform.transform_point3a(Vec3A::new(0.0, bottom, 0.0));
        let top_center = com_transform.transform_point3a(Vec3A::new(0.0, top, 0.0));
        AABox::new(
            (top_center - Vec3A::splat(top_r)).min(bottom_center - Vec3A::splat(bottom_r)),
            (top_center + Vec3A::splat(top_r)).max(bottom_center + Vec3A::splat(bottom_r)),
        )
    }

    fn inner_radius(&self) -> f32 {
        self.top_radius.min(self.bottom_radius)
    }

    fn mass_properties(&self) -> MassProperties {
        MassProperties::solid_box(self.inertia_approximation().size(), self.common.density)
    }

    fn surface_normal(&self, id: SubShapeId, p: Vec3A) -> Vec3A {
        debug_assert!(id.is_empty());
        if p.y > self.top_center + self.sin_alpha * self.top_radius {
            (p - Vec3A::new(0.0, self.top_center, 0.0)).normalize()
        } else if p.y < self.bottom_center + self.sin_alpha * self.bottom_radius {
            (p - Vec3A::new(0.0, self.bottom_center, 0.0)).normalize()
        } else {
            let mut perpendicular = Vec3A::new(p.x, 0.0, p.z).normalize_or(Vec3A::X);
            perpendicular.y = self.tan_alpha;
            perpendicular.normalize()
        }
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
        out.clear();
        let len = direction.length();
        if len == 0.0 {
            return;
        }
        let (top, bottom, top_r, bottom_r) = self.scaled(scale);
        let support_top = Vec3A::new(0.0, top, 0.0) - (top_r / len) * direction;
        let support_bottom = Vec3A::new(0.0, bottom, 0.0) - (bottom_r / len) * direction;
        if (support_top.dot(direction) - support_bottom.dot(direction)).abs()
            < CAPSULE_PROJECTION_SLOP * len
        {
            out.push(com_transform.transform_point3a(support_top));
            out.push(com_transform.transform_point3a(support_bottom));
        }
    }

    fn cast_ray(
        &self,
        ray: &RayCast,
        id_creator: SubShapeIdCreator,
        hit: &mut RayCastResult,
    ) -> bool {
        convex::cast_ray_gjk(self, ray, id_creator, hit)
    }

    fn cast_ray_with_collector(
        &self,
        ray: &RayCast,
        settings: &RayCastSettings,
        id_creator: SubShapeIdCreator,
        collector: &mut CastRayCollector,
        filter: &dyn ShapeFilter,
    ) {
        convex::cast_ray_with_collector(self, ray, settings, id_creator, collector, filter);
    }

    fn collide_point(
        &self,
        point: Vec3A,
        id_creator: SubShapeIdCreator,
        collector: &mut CollidePointCollector,
        filter: &dyn ShapeFilter,
    ) {
        convex::collide_point_gjk(self, point, id_creator, collector, filter);
    }

    fn get_triangles(
        &self,
        bounds: &AABox,
        position_com: Vec3A,
        rotation: Quat,
        scale: Vec3A,
        sink: &mut TriangleSink,
    ) {
        convex::get_triangles_from_support(self, bounds, position_com, rotation, scale, sink);
    }

    fn stats(&self) -> ShapeStats {
        ShapeStats {
            size_bytes: std::mem::size_of::<Self>(),
            num_triangles: 0,
        }
    }

    /// Approximated by the bounding box.
    fn volume(&self) -> f32 {
        self.local_bounds().volume()
    }

    fn is_valid_scale(&self, scale: Vec3A) -> bool {
        !scale_helpers::is_zero_scale(scale) && scale_helpers::is_uniform_scale(scale.abs())
    }

    fn make_scale_valid(&self, scale: Vec3A) -> Vec3A {
        let scale = scale_helpers::make_non_zero_scale(scale);
        scale.signum() * scale_helpers::make_uniform_scale(scale.abs())
    }
}

impl ConvexShape for TaperedCapsuleShape {
    convex_density!();

    fn support_function(&self, mode: SupportMode, scale: Vec3A) -> ShapeSupport<'_> {
        let (top_center, bottom_center, top_radius, bottom_radius) = self.scaled(scale);
        match mode {
            SupportMode::IncludeConvexRadius => ShapeSupport::TaperedCapsule {
                top_center,
                bottom_center,
                top_radius,
                bottom_radius,
                convex_radius: 0.0,
            },
            SupportMode::ExcludeConvexRadius | SupportMode::Default => {
                let convex_radius = scale.x.abs() * self.convex_radius;
                ShapeSupport::TaperedCapsule {
                    top_center,
                    bottom_center,
                    top_radius: top_radius - convex_radius,
                    bottom_radius: bottom_radius - convex_radius,
                    convex_radius,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::CapsuleShape;
    use crate::shape::test_helpers::*;

    #[test]
    fn construction_picks_tapered_capsule_capsule_or_sphere() {
        let shape = TaperedCapsuleShapeSettings::new(2.0, 1.0, 3.0)
            .create()
            .unwrap();
        assert_eq!(shape.sub_type(), ShapeSubType::TaperedCapsule);
        let tapered = shape.downcast_ref::<TaperedCapsuleShape>().unwrap();
        assert_eq!(tapered.top_radius(), 1.0);
        assert_eq!(tapered.bottom_radius(), 3.0);
        assert_eq!(tapered.half_height(), 2.0);

        let shape = TaperedCapsuleShapeSettings::new(2.0, 1.0, 1.0)
            .create()
            .unwrap();
        assert_eq!(shape.sub_type(), ShapeSubType::Capsule);
        let capsule = shape.downcast_ref::<CapsuleShape>().unwrap();
        assert_eq!(capsule.radius(), 1.0);
        assert_eq!(capsule.half_height_of_cylinder(), 2.0);

        let shape = TaperedCapsuleShapeSettings::new(0.0, 4.0, 2.0)
            .create()
            .unwrap();
        assert_eq!(shape.sub_type(), ShapeSubType::Sphere);
        assert_eq!(shape.downcast_ref::<SphereShape>().unwrap().radius(), 4.0);
    }

    #[test]
    fn off_center_embedded_sphere_becomes_translated_sphere() {
        let shape = TaperedCapsuleShapeSettings::new(1.0, 2.0, 4.0)
            .create()
            .unwrap();
        assert_eq!(shape.sub_type(), ShapeSubType::RotatedTranslated);
        assert_eq!(shape.center_of_mass(), Vec3A::new(0.0, -1.0, 0.0));
        let inner = shape.as_decorated().unwrap().inner_shape();
        assert_eq!(inner.downcast_ref::<SphereShape>().unwrap().radius(), 4.0);
    }

    #[test]
    fn rays_hit_tapered_capsule_from_top_and_through_top_sphere() {
        let shape = TaperedCapsuleShapeSettings::new(3.0, 4.0, 2.0)
            .create()
            .unwrap();
        check_rays(
            &*shape,
            Vec3A::new(0.0, 7.0, 0.0),
            Vec3A::new(0.0, -5.0, 0.0),
        );
        check_rays(
            &*shape,
            Vec3A::new(-4.0, 3.0, 0.0),
            Vec3A::new(4.0, 3.0, 0.0),
        );
        check_rays(
            &*shape,
            Vec3A::new(0.0, 3.0, -4.0),
            Vec3A::new(0.0, 3.0, 4.0),
        );
    }

    #[test]
    fn points_in_both_spheres_hit_and_outside_miss() {
        let (half_height, top_radius, bottom_radius) = (0.4, 0.1, 0.2);
        let shape = TaperedCapsuleShapeSettings::new(half_height, top_radius, bottom_radius)
            .create()
            .unwrap();
        let top = Vec3A::new(0.0, half_height, 0.0);
        for p in XZ_AND_ZERO_PROBES {
            check_point_inside(&*shape, 0.99 * top_radius * p + top);
            check_point_inside(&*shape, 0.99 * bottom_radius * p - top);
        }
        check_point_inside(&*shape, Vec3A::ZERO);

        check_point_outside(
            &*shape,
            Vec3A::new(0.0, half_height + top_radius + 0.01, 0.0),
        );
        check_point_outside(
            &*shape,
            Vec3A::new(0.0, -half_height - bottom_radius - 0.01, 0.0),
        );
        for p in XZ_PROBES {
            check_point_outside(&*shape, 1.01 * top_radius * p + top);
            check_point_outside(&*shape, 1.01 * bottom_radius * p - top);
        }
    }
}

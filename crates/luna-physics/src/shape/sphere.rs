use std::sync::Arc;

use crate::collision::{
    BackFaceMode, CastRayCollector, CollidePointCollector, CollidePointResult, RayCast,
    RayCastResult, RayCastSettings, ShapeFilter,
};
use crate::debug::{CastShadow, Color, DrawMode};
use crate::geometry::AABox;
use crate::geometry::ray::{ray_sphere, ray_sphere_min_max};
use crate::material::MaterialRef;
use crate::math::{Affine3A, PI, Quat, Vec3A, normalized_perpendicular, to_rvec3};
use crate::shape::convex::{ConvexCommon, convex_density, convex_shape_common};
use crate::shape::{
    ConvexShape, MassProperties, Shape, ShapeError, ShapeResult, ShapeSettings, ShapeStats,
    ShapeSubType, ShapeSupport, SubShapeId, SubShapeIdCreator, SupportMode, TriangleSink,
    scale_helpers, triangles,
};

/// Settings for a [`SphereShape`].
#[derive(Clone, Debug)]
pub struct SphereShapeSettings {
    pub radius: f32,
    pub material: Option<MaterialRef>,
    pub density: f32,
    pub user_data: u64,
}

impl SphereShapeSettings {
    pub fn new(radius: f32) -> Self {
        Self {
            radius,
            material: None,
            density: 1000.0,
            user_data: 0,
        }
    }
}

impl ShapeSettings for SphereShapeSettings {
    fn create(&self) -> ShapeResult {
        if self.radius <= 0.0 {
            return Err(ShapeError::new("Invalid radius"));
        }
        Ok(Arc::new(SphereShape {
            radius: self.radius,
            common: ConvexCommon {
                user_data: self.user_data,
                material: self.material.clone(),
                density: self.density,
            },
        }))
    }
}

/// Sphere around its center of mass.
#[derive(Clone, Debug)]
pub struct SphereShape {
    pub(super) radius: f32,
    pub(super) common: ConvexCommon,
}

impl SphereShape {
    /// Sphere with default material and density; `radius` must be positive.
    pub fn new(radius: f32) -> Self {
        debug_assert!(radius > 0.0);
        Self {
            radius,
            common: ConvexCommon::default(),
        }
    }

    pub fn radius(&self) -> f32 {
        self.radius
    }

    fn scaled_radius(&self, scale: Vec3A) -> f32 {
        debug_assert!(self.is_valid_scale(scale));
        scale.x.abs() * self.radius
    }
}

impl Shape for SphereShape {
    convex_shape_common!(ShapeSubType::Sphere);
    fn collide_soft_body_vertices(
        &self,
        com_transform: &Affine3A,
        scale: Vec3A,
        vertices: &mut [crate::soft_body::SoftBodyVertex],
        colliding_shape_index: i32,
    ) {
        super::soft_body_vertices::sphere(
            self,
            com_transform,
            scale,
            vertices,
            colliding_shape_index,
        );
    }

    fn local_bounds(&self) -> AABox {
        AABox::from_center_radius(Vec3A::ZERO, self.radius)
    }

    fn world_space_bounds(&self, com_transform: &Affine3A, scale: Vec3A) -> AABox {
        AABox::from_center_radius(com_transform.translation, self.scaled_radius(scale))
    }

    fn inner_radius(&self) -> f32 {
        self.radius
    }

    fn mass_properties(&self) -> MassProperties {
        let r2 = self.radius * self.radius;
        let mass = (4.0 / 3.0 * PI) * self.radius * r2 * self.common.density;
        MassProperties {
            mass,
            inertia: glam::Mat3A::from_diagonal(glam::Vec3::splat(0.4 * mass * r2)),
        }
    }

    fn surface_normal(&self, id: SubShapeId, local_surface_position: Vec3A) -> Vec3A {
        debug_assert!(id.is_empty());
        let len = local_surface_position.length();
        if len != 0.0 {
            local_surface_position / len
        } else {
            Vec3A::Y
        }
    }

    fn cast_ray(
        &self,
        ray: &RayCast,
        id_creator: SubShapeIdCreator,
        hit: &mut RayCastResult,
    ) -> bool {
        let fraction = ray_sphere(ray.origin, ray.direction, Vec3A::ZERO, self.radius);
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
        let (num_results, min_fraction, max_fraction) =
            ray_sphere_min_max(ray.origin, ray.direction, Vec3A::ZERO, self.radius);
        if num_results == 0 || max_fraction < 0.0 || min_fraction >= collector.early_out_fraction()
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
        // A tangent ray (one intersection) has no separate exit.
        if settings.back_face_mode_convex == BackFaceMode::CollideWithBackFaces
            && num_results > 1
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
        if filter.should_collide(self, id_creator.id())
            && point.length_squared() <= self.radius * self.radius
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
            * Affine3A::from_scale(glam::Vec3::splat(self.scaled_radius(scale)));
        let _ = triangles::emit(
            &local_to_world,
            triangles::unit_sphere(),
            false,
            self.material(SubShapeId::EMPTY),
            sink,
        );
    }

    fn stats(&self) -> ShapeStats {
        ShapeStats {
            size_bytes: std::mem::size_of::<Self>(),
            num_triangles: 0,
        }
    }

    fn submerged_volume(
        &self,
        com_transform: &Affine3A,
        scale: Vec3A,
        surface: &crate::geometry::Plane,
    ) -> crate::shape::SubmergedVolume {
        let radius = self.scaled_radius(scale);
        let total_volume = (4.0 / 3.0 * PI) * radius * radius * radius;
        let center = com_transform.translation;
        let distance = surface.signed_distance(center);
        let (submerged_volume, center_of_buoyancy) = if distance >= radius {
            (0.0, Vec3A::ZERO)
        } else if distance <= -radius {
            (total_volume, center)
        } else {
            // A spherical cap of height h; its center lies z below the sphere center.
            let h = radius - distance;
            let volume = (PI / 3.0) * h * h * (3.0 * radius - h);
            let z = 0.75 * (2.0 * radius - h) * (2.0 * radius - h) / (3.0 * radius - h);
            // Where the sphere cuts the surface.
            crate::debug::query_draw(crate::shape::submerged_volume::draws, |r, base| {
                let normal = surface.normal();
                let circle_center = base + to_rvec3(center - distance * normal);
                let circle_radius = (radius * radius - distance * distance).sqrt();
                r.draw_pie(
                    circle_center,
                    circle_radius,
                    normal,
                    normalized_perpendicular(normal),
                    -PI,
                    PI,
                    Color::GREEN,
                    CastShadow::Off,
                    DrawMode::Solid,
                );
            });
            (volume, center - z * surface.normal())
        };
        crate::shape::submerged_volume::draw_center_of_buoyancy(center_of_buoyancy);
        crate::shape::SubmergedVolume {
            total_volume,
            submerged_volume,
            center_of_buoyancy,
        }
    }

    fn volume(&self) -> f32 {
        4.0 / 3.0 * PI * self.radius.powi(3)
    }

    fn is_valid_scale(&self, scale: Vec3A) -> bool {
        !scale_helpers::is_zero_scale(scale) && scale_helpers::is_uniform_scale(scale.abs())
    }

    fn make_scale_valid(&self, scale: Vec3A) -> Vec3A {
        let scale = scale_helpers::make_non_zero_scale(scale);
        scale.signum() * scale_helpers::make_uniform_scale(scale.abs())
    }
}

impl ConvexShape for SphereShape {
    convex_density!();

    fn support_function(&self, mode: SupportMode, scale: Vec3A) -> ShapeSupport<'_> {
        let radius = self.scaled_radius(scale);
        match mode {
            SupportMode::IncludeConvexRadius => ShapeSupport::Sphere { radius },
            SupportMode::ExcludeConvexRadius | SupportMode::Default => {
                ShapeSupport::SphereCore { radius }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::test_helpers::*;

    #[test]
    fn rays_hit_sphere_surface_on_every_axis() {
        let shape = SphereShape::new(2.0);
        check_rays(
            &shape,
            Vec3A::new(-2.0, 0.0, 0.0),
            Vec3A::new(2.0, 0.0, 0.0),
        );
        check_rays(
            &shape,
            Vec3A::new(0.0, -2.0, 0.0),
            Vec3A::new(0.0, 2.0, 0.0),
        );
        check_rays(
            &shape,
            Vec3A::new(0.0, 0.0, -2.0),
            Vec3A::new(0.0, 0.0, 2.0),
        );
    }

    #[test]
    fn points_just_inside_hit_and_just_outside_miss() {
        let radius = 0.1;
        let shape = SphereShape::new(radius);
        for p in CUBE_AND_ZERO_PROBES {
            check_point_inside(&shape, 0.99 * radius * p);
        }
        for p in CUBE_PROBES {
            check_point_outside(&shape, 1.01 * radius * p);
        }
    }

    #[test]
    fn user_data_comes_from_settings_and_can_be_changed() {
        let mut settings = SphereShapeSettings::new(2.0);
        settings.user_data = 0x1234567887654321;
        let mut sphere = settings.create().unwrap();
        assert_eq!(sphere.user_data(), 0x1234567887654321);

        Arc::get_mut(&mut sphere)
            .unwrap()
            .set_user_data(0x5678123443218765);
        assert_eq!(sphere.user_data(), 0x5678123443218765);
        assert_eq!(sphere.shape_type(), crate::shape::ShapeType::Convex);
        assert_eq!(sphere.sub_type(), ShapeSubType::Sphere);
        assert_eq!(sphere.downcast_ref::<SphereShape>().unwrap().radius(), 2.0);
    }

    #[test]
    fn non_positive_radius_is_rejected() {
        assert_eq!(
            SphereShapeSettings::new(0.0).create().unwrap_err(),
            ShapeError::new("Invalid radius")
        );
        assert!(SphereShapeSettings::new(-1.0).create().is_err());
    }

    #[test]
    fn only_uniform_scale_is_valid() {
        let shape = SphereShape::new(1.0);
        assert!(shape.is_valid_scale(Vec3A::new(2.0, -2.0, 2.0)));
        assert!(!shape.is_valid_scale(Vec3A::new(2.0, 1.0, 2.0)));
        assert!(!shape.is_valid_scale(Vec3A::ZERO));
        assert_eq!(
            shape.make_scale_valid(Vec3A::new(1.0, -2.0, 3.0)),
            Vec3A::new(2.0, -2.0, 2.0)
        );
    }

    #[test]
    fn mass_is_density_times_volume() {
        let shape = SphereShape::new(2.0);
        let m = shape.mass_properties();
        assert!((m.mass - 1000.0 * shape.volume()).abs() < 1.0e-2);
        assert!((m.inertia.x_axis.x - 0.4 * m.mass * 4.0).abs() < 1.0e-1);
    }
}

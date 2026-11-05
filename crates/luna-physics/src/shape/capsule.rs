use std::sync::{Arc, OnceLock};

use crate::collision::{
    CastRayCollector, CollidePointCollector, CollidePointResult, RayCast, RayCastResult,
    RayCastSettings, ShapeFilter,
};
use crate::geometry::AABox;
use crate::geometry::ray::ray_capsule;
use crate::material::MaterialRef;
use crate::math::{Affine3A, Mat3A, PI, Quat, Vec3A};
use crate::settings::CAPSULE_PROJECTION_SLOP;
use crate::shape::convex::{self, ConvexCommon, convex_density, convex_shape_common};
use crate::shape::{
    ConvexShape, MassProperties, Shape, ShapeError, ShapeResult, ShapeSettings, ShapeStats,
    ShapeSubType, ShapeSupport, SphereShape, SubShapeId, SubShapeIdCreator, SupportMode,
    SupportingFace, TriangleSink, scale_helpers, triangles,
};

/// Settings for a [`CapsuleShape`]. A zero height creates a [`SphereShape`].
#[derive(Clone, Debug)]
pub struct CapsuleShapeSettings {
    /// Half the distance between the centers of the two hemispheres.
    pub half_height_of_cylinder: f32,
    pub radius: f32,
    pub material: Option<MaterialRef>,
    pub density: f32,
    pub user_data: u64,
}

impl CapsuleShapeSettings {
    pub fn new(half_height_of_cylinder: f32, radius: f32) -> Self {
        Self {
            half_height_of_cylinder,
            radius,
            material: None,
            density: 1000.0,
            user_data: 0,
        }
    }
}

impl ShapeSettings for CapsuleShapeSettings {
    fn create(&self) -> ShapeResult {
        let common = ConvexCommon {
            user_data: self.user_data,
            material: self.material.clone(),
            density: self.density,
        };
        if self.radius > 0.0 && self.half_height_of_cylinder == 0.0 {
            let mut sphere = SphereShape::new(self.radius);
            sphere.set_material(self.material.clone());
            return Ok(Arc::new(sphere));
        }
        if self.half_height_of_cylinder <= 0.0 {
            return Err(ShapeError::new("Invalid height"));
        }
        if self.radius <= 0.0 {
            return Err(ShapeError::new("Invalid radius"));
        }
        Ok(Arc::new(CapsuleShape {
            radius: self.radius,
            half_height_of_cylinder: self.half_height_of_cylinder,
            common,
        }))
    }
}

/// Capsule along the Y axis: a cylinder of `2 * half_height_of_cylinder` capped by hemispheres.
#[derive(Clone, Debug)]
pub struct CapsuleShape {
    pub(super) radius: f32,
    pub(super) half_height_of_cylinder: f32,
    pub(super) common: ConvexCommon,
}

struct CapsuleTriangles {
    top: Vec<Vec3A>,
    middle: Vec<Vec3A>,
    bottom: Vec<Vec3A>,
}

fn capsule_triangles() -> &'static CapsuleTriangles {
    static T: OnceLock<CapsuleTriangles> = OnceLock::new();
    T.get_or_init(|| CapsuleTriangles {
        top: triangles::half_unit_sphere_top(2),
        middle: triangles::unit_open_cylinder(2),
        bottom: triangles::half_unit_sphere_bottom(2),
    })
}

impl CapsuleShape {
    /// Capsule with default material and density; both values must be positive.
    pub fn new(half_height_of_cylinder: f32, radius: f32) -> Self {
        debug_assert!(half_height_of_cylinder > 0.0 && radius > 0.0);
        Self {
            radius,
            half_height_of_cylinder,
            common: ConvexCommon::default(),
        }
    }

    pub fn radius(&self) -> f32 {
        self.radius
    }

    pub fn half_height_of_cylinder(&self) -> f32 {
        self.half_height_of_cylinder
    }

    fn uniform_scale(&self, scale: Vec3A) -> f32 {
        debug_assert!(self.is_valid_scale(scale));
        scale.x.abs()
    }
}

impl Shape for CapsuleShape {
    convex_shape_common!(ShapeSubType::Capsule);
    fn collide_soft_body_vertices(
        &self,
        com_transform: &Affine3A,
        scale: Vec3A,
        vertices: &mut [crate::soft_body::SoftBodyVertex],
        colliding_shape_index: i32,
    ) {
        super::soft_body_vertices::capsule(
            self,
            com_transform,
            scale,
            vertices,
            colliding_shape_index,
        );
    }

    fn local_bounds(&self) -> AABox {
        let extent = Vec3A::splat(self.radius) + Vec3A::new(0.0, self.half_height_of_cylinder, 0.0);
        AABox::new(-extent, extent)
    }

    fn world_space_bounds(&self, com_transform: &Affine3A, scale: Vec3A) -> AABox {
        let s = self.uniform_scale(scale);
        let extent = Vec3A::splat(s * self.radius);
        let height = Vec3A::new(0.0, s * self.half_height_of_cylinder, 0.0);
        let p1 = com_transform.transform_point3a(-height);
        let p2 = com_transform.transform_point3a(height);
        AABox::new(p1.min(p2) - extent, p1.max(p2) + extent)
    }

    fn inner_radius(&self) -> f32 {
        self.radius
    }

    fn mass_properties(&self) -> MassProperties {
        // Capsule inertia from https://www.gamedev.net/resources/_/technical/math-and-physics/capsule-inertia-tensor-r3856
        // (with H^2/4 in Ixx/Izz, the article's eq 14 has a typo).
        let density = self.common.density;
        let radius_sq = self.radius * self.radius;
        let height = 2.0 * self.half_height_of_cylinder;
        let cylinder_mass = PI * height * radius_sq * density;
        let hemisphere_mass = (2.0 * PI / 3.0) * radius_sq * self.radius * density;

        let height_sq = height * height;
        let mut inertia_y = radius_sq * cylinder_mass * 0.5;
        let mut inertia_xz = inertia_y * 0.5 + cylinder_mass * height_sq / 12.0;

        let temp = hemisphere_mass * 4.0 * radius_sq / 5.0;
        inertia_y += temp;
        inertia_xz += temp + hemisphere_mass * (0.5 * height_sq + 0.75 * height * self.radius);

        MassProperties {
            mass: cylinder_mass + 2.0 * hemisphere_mass,
            inertia: Mat3A::from_diagonal(glam::Vec3::new(inertia_xz, inertia_y, inertia_xz)),
        }
    }

    fn surface_normal(&self, id: SubShapeId, p: Vec3A) -> Vec3A {
        debug_assert!(id.is_empty());
        let h = self.half_height_of_cylinder;
        if p.y > h {
            (p - Vec3A::new(0.0, h, 0.0)).normalize()
        } else if p.y < -h {
            (p + Vec3A::new(0.0, h, 0.0)).normalize()
        } else {
            Vec3A::new(p.x, 0.0, p.z).normalize_or(Vec3A::X)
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
        let horizontal = Vec3A::new(direction.x, 0.0, direction.z);
        let len = horizontal.length();
        // Hit from the top or bottom: a single point, no face.
        if len == 0.0 {
            return;
        }
        let s = self.uniform_scale(scale);
        let half_height = Vec3A::new(0.0, s * self.half_height_of_cylinder, 0.0);
        let support = (s * self.radius / len) * horizontal;
        let support_top = half_height - support;
        let support_bottom = -half_height - support;
        // Only a line when both ends project (almost) equally on the direction.
        let proj_top = support_top.dot(direction);
        let proj_bottom = support_bottom.dot(direction);
        if (proj_top - proj_bottom).abs() < CAPSULE_PROJECTION_SLOP * direction.length() {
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
        let fraction = ray_capsule(
            ray.origin,
            ray.direction,
            self.half_height_of_cylinder,
            self.radius,
        );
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
        convex::cast_ray_with_collector(self, ray, settings, id_creator, collector, filter);
    }

    fn collide_point(
        &self,
        point: Vec3A,
        id_creator: SubShapeIdCreator,
        collector: &mut CollidePointCollector,
        filter: &dyn ShapeFilter,
    ) {
        if !filter.should_collide(self, id_creator.id()) {
            return;
        }
        let radius_sq = self.radius * self.radius;
        let delta_y = point.y.abs() - self.half_height_of_cylinder;
        let xz_sq = point.x * point.x + point.z * point.z;
        let in_sphere = xz_sq + delta_y * delta_y <= radius_sq;
        let in_cylinder = delta_y <= 0.0 && xz_sq <= radius_sq;
        if in_sphere || in_cylinder {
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
        let s = self.uniform_scale(scale);
        let world = Affine3A::from_rotation_translation(rotation, position_com.into())
            * Affine3A::from_scale(glam::Vec3::splat(s));
        let (r, h) = (self.radius, self.half_height_of_cylinder);
        let cap = |y: f32| {
            world
                * Affine3A::from_scale_rotation_translation(
                    glam::Vec3::splat(r),
                    Quat::IDENTITY,
                    glam::Vec3::new(0.0, y, 0.0),
                )
        };
        let middle = world * Affine3A::from_scale(glam::Vec3::new(r, h, r));
        let material = self.material(SubShapeId::EMPTY);
        let t = capsule_triangles();
        let parts = [(cap(h), &t.top), (middle, &t.middle), (cap(-h), &t.bottom)];
        for (transform, vertices) in parts {
            if triangles::emit(&transform, vertices, false, material, sink).is_break() {
                return;
            }
        }
    }

    fn stats(&self) -> ShapeStats {
        ShapeStats {
            size_bytes: std::mem::size_of::<Self>(),
            num_triangles: 0,
        }
    }

    fn volume(&self) -> f32 {
        4.0 / 3.0 * PI * self.radius.powi(3)
            + 2.0 * PI * self.half_height_of_cylinder * self.radius * self.radius
    }

    fn is_valid_scale(&self, scale: Vec3A) -> bool {
        !scale_helpers::is_zero_scale(scale) && scale_helpers::is_uniform_scale(scale.abs())
    }

    fn make_scale_valid(&self, scale: Vec3A) -> Vec3A {
        let scale = scale_helpers::make_non_zero_scale(scale);
        scale.signum() * scale_helpers::make_uniform_scale(scale.abs())
    }
}

impl ConvexShape for CapsuleShape {
    convex_density!();

    fn support_function(&self, mode: SupportMode, scale: Vec3A) -> ShapeSupport<'_> {
        let s = self.uniform_scale(scale);
        let half_height = s * self.half_height_of_cylinder;
        let radius = s * self.radius;
        match mode {
            SupportMode::IncludeConvexRadius => ShapeSupport::Capsule {
                half_height,
                radius,
            },
            SupportMode::ExcludeConvexRadius | SupportMode::Default => ShapeSupport::CapsuleCore {
                half_height,
                radius,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::test_helpers::*;

    #[test]
    fn rays_hit_capsule_surface_on_every_axis() {
        let shape = CapsuleShape::new(4.0, 2.0);
        check_rays(
            &shape,
            Vec3A::new(-2.0, 0.0, 0.0),
            Vec3A::new(2.0, 0.0, 0.0),
        );
        check_rays(
            &shape,
            Vec3A::new(0.0, -6.0, 0.0),
            Vec3A::new(0.0, 6.0, 0.0),
        );
        check_rays(
            &shape,
            Vec3A::new(0.0, 0.0, -2.0),
            Vec3A::new(0.0, 0.0, 2.0),
        );
    }

    #[test]
    fn points_in_caps_and_center_hit_and_beyond_miss() {
        let (half_height, radius) = (0.2, 0.1);
        let shape = CapsuleShape::new(half_height, radius);
        for p in XZ_AND_ZERO_PROBES {
            check_point_inside(
                &shape,
                0.99 * radius * p + Vec3A::new(0.0, half_height, 0.0),
            );
            check_point_inside(
                &shape,
                0.99 * radius * p + Vec3A::new(0.0, -half_height, 0.0),
            );
        }
        check_point_inside(&shape, Vec3A::ZERO);
        for p in CUBE_PROBES {
            check_point_outside(
                &shape,
                1.01 * Vec3A::new(radius, half_height + radius, radius) * p,
            );
        }
    }

    #[test]
    fn invalid_dimensions_are_rejected_and_zero_height_makes_a_sphere() {
        assert_eq!(
            CapsuleShapeSettings::new(-1.0, 1.0).create().unwrap_err(),
            ShapeError::new("Invalid height")
        );
        assert_eq!(
            CapsuleShapeSettings::new(1.0, 0.0).create().unwrap_err(),
            ShapeError::new("Invalid radius")
        );
        assert_eq!(
            CapsuleShapeSettings::new(0.0, 1.0)
                .create()
                .unwrap()
                .sub_type(),
            ShapeSubType::Sphere
        );
    }

    #[test]
    fn mass_is_cylinder_plus_sphere() {
        let (half_height, radius) = (5.0f32, 3.0f32);
        let mut capsule = CapsuleShape::new(half_height, radius);
        capsule.set_density(7.0);
        let mass_cylinder = 2.0 * half_height * PI * radius * radius * 7.0;
        let mass_sphere = 4.0 / 3.0 * PI * radius.powi(3) * 7.0;
        let mass = capsule.mass_properties().mass;
        assert!((mass - (mass_cylinder + mass_sphere)).abs() <= 1.0e-6 * mass);
    }
}

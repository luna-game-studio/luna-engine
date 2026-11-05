use std::sync::{Arc, OnceLock};

use crate::collision::{
    CastRayCollector, CollidePointCollector, CollidePointResult, RayCast, RayCastResult,
    RayCastSettings, ShapeFilter,
};
use crate::geometry::AABox;
use crate::geometry::ray::ray_cylinder;
use crate::material::MaterialRef;
use crate::math::{Affine3A, Mat3A, PI, Quat, Vec3A};
use crate::settings::DEFAULT_CONVEX_RADIUS;
use crate::shape::convex::{self, ConvexCommon, convex_density, convex_shape_common};
use crate::shape::{
    ConvexShape, MassProperties, Shape, ShapeError, ShapeResult, ShapeSettings, ShapeStats,
    ShapeSubType, ShapeSupport, SubShapeId, SubShapeIdCreator, SupportMode, SupportingFace,
    TriangleSink, scale_helpers, triangles,
};

/// Settings for a [`CylinderShape`].
#[derive(Clone, Debug)]
pub struct CylinderShapeSettings {
    pub half_height: f32,
    pub radius: f32,
    /// Rounding radius; clamped to the half height and radius.
    pub convex_radius: f32,
    pub material: Option<MaterialRef>,
    pub density: f32,
    pub user_data: u64,
}

impl CylinderShapeSettings {
    /// Cylinder with the default convex radius.
    pub fn new(half_height: f32, radius: f32) -> Self {
        Self {
            half_height,
            radius,
            convex_radius: DEFAULT_CONVEX_RADIUS,
            material: None,
            density: 1000.0,
            user_data: 0,
        }
    }
}

impl ShapeSettings for CylinderShapeSettings {
    fn create(&self) -> ShapeResult {
        if self.half_height < 0.0 {
            return Err(ShapeError::new("Invalid height"));
        }
        if self.radius < 0.0 {
            return Err(ShapeError::new("Invalid radius"));
        }
        if self.convex_radius < 0.0 {
            return Err(ShapeError::new("Invalid convex radius"));
        }
        let mut shape = CylinderShape::new(self.half_height, self.radius, self.convex_radius);
        shape.common = ConvexCommon {
            user_data: self.user_data,
            material: self.material.clone(),
            density: self.density,
        };
        Ok(Arc::new(shape))
    }
}

/// Cylinder along the Y axis from `-half_height` to `half_height`.
#[derive(Clone, Debug)]
pub struct CylinderShape {
    pub(super) half_height: f32,
    pub(super) radius: f32,
    pub(super) convex_radius: f32,
    pub(super) common: ConvexCommon,
}

/// Octagon approximating the top cap (y = 1).
const CYLINDER_TOP_FACE: [Vec3A; 8] = [
    Vec3A::new(0.0, 1.0, 1.0),
    Vec3A::new(0.707_106_77, 1.0, 0.707_106_77),
    Vec3A::new(1.0, 1.0, 0.0),
    Vec3A::new(0.707_106_77, 1.0, -0.707_106_77),
    Vec3A::new(-0.0, 1.0, -1.0),
    Vec3A::new(-0.707_106_77, 1.0, -0.707_106_77),
    Vec3A::new(-1.0, 1.0, 0.0),
    Vec3A::new(-0.707_106_77, 1.0, 0.707_106_77),
];

fn unit_cylinder_triangles() -> &'static [Vec3A] {
    static T: OnceLock<Vec<Vec3A>> = OnceLock::new();
    T.get_or_init(|| {
        let bottom_offset = Vec3A::new(0.0, -2.0, 0.0);
        let n = CYLINDER_TOP_FACE.len();
        let mut v = Vec::with_capacity(n * 12);
        for i in 0..n {
            let t1 = CYLINDER_TOP_FACE[i];
            let t2 = CYLINDER_TOP_FACE[(i + 1) % n];
            let (b1, b2) = (t1 + bottom_offset, t2 + bottom_offset);
            v.extend([Vec3A::Y, t1, t2]);
            v.extend([Vec3A::NEG_Y, b2, b1]);
            v.extend([t1, b1, t2, t2, b1, b2]);
        }
        v
    })
}

impl CylinderShape {
    /// Cylinder with default material and density; the convex radius is clamped to the half height and radius.
    pub fn new(half_height: f32, radius: f32, convex_radius: f32) -> Self {
        debug_assert!(half_height >= 0.0 && radius >= 0.0 && convex_radius >= 0.0);
        Self {
            half_height,
            radius,
            convex_radius: convex_radius.min(half_height.min(radius)),
            common: ConvexCommon::default(),
        }
    }

    pub fn half_height(&self) -> f32 {
        self.half_height
    }

    pub fn radius(&self) -> f32 {
        self.radius
    }

    pub fn convex_radius(&self) -> f32 {
        self.convex_radius
    }

    /// Scaled (half height, radius).
    fn scaled(&self, scale: Vec3A) -> (f32, f32) {
        debug_assert!(self.is_valid_scale(scale));
        let abs = scale.abs();
        (abs.y * self.half_height, abs.x * self.radius)
    }
}

impl Shape for CylinderShape {
    convex_shape_common!(ShapeSubType::Cylinder);
    fn collide_soft_body_vertices(
        &self,
        com_transform: &Affine3A,
        scale: Vec3A,
        vertices: &mut [crate::soft_body::SoftBodyVertex],
        colliding_shape_index: i32,
    ) {
        super::soft_body_vertices::cylinder(
            self,
            com_transform,
            scale,
            vertices,
            colliding_shape_index,
        );
    }

    fn local_bounds(&self) -> AABox {
        let extent = Vec3A::new(self.radius, self.half_height, self.radius);
        AABox::new(-extent, extent)
    }

    fn inner_radius(&self) -> f32 {
        self.half_height.min(self.radius)
    }

    fn mass_properties(&self) -> MassProperties {
        let radius_sq = self.radius * self.radius;
        let height = 2.0 * self.half_height;
        let mass = PI * radius_sq * height * self.common.density;
        let inertia_y = radius_sq * mass * 0.5;
        let inertia_x = inertia_y * 0.5 + mass * height * height / 12.0;
        MassProperties {
            mass,
            inertia: Mat3A::from_diagonal(glam::Vec3::new(inertia_x, inertia_y, inertia_x)),
        }
    }

    fn surface_normal(&self, id: SubShapeId, p: Vec3A) -> Vec3A {
        debug_assert!(id.is_empty());
        let xz = Vec3A::new(p.x, 0.0, p.z);
        let xz_len = xz.length();
        let distance_to_curved_surface = (xz_len - self.radius).abs();
        let distance_to_top_or_bottom = (p.y.abs() - self.half_height).abs();
        if distance_to_curved_surface < distance_to_top_or_bottom {
            xz / xz_len
        } else if p.y > 0.0 {
            Vec3A::Y
        } else {
            Vec3A::NEG_Y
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
        let (half_height, radius) = self.scaled(scale);
        let (x, y, z) = (direction.x, direction.y, direction.z);
        let xz_sq = x * x + z * z;
        let y_sq = y * y;
        if xz_sq > y_sq {
            // Side: a vertical line.
            let f = -radius / xz_sq.sqrt();
            let (vx, vz) = (x * f, z * f);
            out.push(com_transform.transform_point3a(Vec3A::new(vx, half_height, vz)));
            out.push(com_transform.transform_point3a(Vec3A::new(vx, -half_height, vz)));
        } else {
            // Cap. When more than ~5 degrees from vertical, rotate the octagon so a vertex points
            // towards the direction, which keeps a vertex at the deepest point.
            let mut transform = *com_transform;
            if xz_sq > 0.007_654_27 * y_sq {
                let base_x = Vec3A::new(x, 0.0, z) / xz_sq.sqrt();
                let base_z = Vec3A::new(-base_x.z, 0.0, base_x.x);
                transform *= Affine3A::from_mat3(Mat3A::from_cols(base_x, Vec3A::Y, base_z).into());
            }
            let multiplier = if y < 0.0 {
                Vec3A::new(radius, half_height, radius)
            } else {
                Vec3A::new(-radius, -half_height, radius)
            };
            transform *= Affine3A::from_scale(multiplier.into());
            for v in CYLINDER_TOP_FACE {
                out.push(transform.transform_point3a(v));
            }
        }
    }

    fn cast_ray(
        &self,
        ray: &RayCast,
        id_creator: SubShapeIdCreator,
        hit: &mut RayCastResult,
    ) -> bool {
        let fraction = ray_cylinder(ray.origin, ray.direction, self.half_height, self.radius);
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
        if filter.should_collide(self, id_creator.id())
            && point.y.abs() <= self.half_height
            && point.x * point.x + point.z * point.z <= self.radius * self.radius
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
            * Affine3A::from_scale(
                (scale * Vec3A::new(self.radius, self.half_height, self.radius)).into(),
            );
        let _ = triangles::emit(
            &local_to_world,
            unit_cylinder_triangles(),
            scale_helpers::is_inside_out(scale),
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

    fn volume(&self) -> f32 {
        2.0 * PI * self.half_height * self.radius * self.radius
    }

    fn is_valid_scale(&self, scale: Vec3A) -> bool {
        !scale_helpers::is_zero_scale(scale) && scale_helpers::is_uniform_scale_xz(scale.abs())
    }

    fn make_scale_valid(&self, scale: Vec3A) -> Vec3A {
        let scale = scale_helpers::make_non_zero_scale(scale);
        scale.signum() * scale_helpers::make_uniform_scale_xz(scale.abs())
    }
}

impl ConvexShape for CylinderShape {
    convex_density!();

    fn support_function(&self, mode: SupportMode, scale: Vec3A) -> ShapeSupport<'_> {
        let (half_height, radius) = self.scaled(scale);
        match mode {
            SupportMode::IncludeConvexRadius | SupportMode::Default => ShapeSupport::Cylinder {
                half_height,
                radius,
                convex_radius: 0.0,
            },
            SupportMode::ExcludeConvexRadius => {
                let convex_radius = scale_helpers::scale_convex_radius(self.convex_radius, scale);
                ShapeSupport::Cylinder {
                    half_height: half_height - convex_radius,
                    radius: radius - convex_radius,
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
    fn rays_hit_cylinder_side_and_caps() {
        let shape = CylinderShape::new(4.0, 2.0, DEFAULT_CONVEX_RADIUS);
        check_rays(
            &shape,
            Vec3A::new(-2.0, 0.0, 0.0),
            Vec3A::new(2.0, 0.0, 0.0),
        );
        check_rays(
            &shape,
            Vec3A::new(0.0, -4.0, 0.0),
            Vec3A::new(0.0, 4.0, 0.0),
        );
        check_rays(
            &shape,
            Vec3A::new(0.0, 0.0, -2.0),
            Vec3A::new(0.0, 0.0, 2.0),
        );
    }

    #[test]
    fn points_near_caps_and_center_hit_and_beyond_miss() {
        let (half_height, radius) = (0.2, 0.1);
        let shape = CylinderShape::new(half_height, radius, DEFAULT_CONVEX_RADIUS);
        for p in XZ_AND_ZERO_PROBES {
            check_point_inside(
                &shape,
                0.99 * (radius * p + Vec3A::new(0.0, half_height, 0.0)),
            );
            check_point_inside(
                &shape,
                0.99 * (radius * p + Vec3A::new(0.0, -half_height, 0.0)),
            );
        }
        check_point_inside(&shape, Vec3A::ZERO);
        for p in CUBE_PROBES {
            check_point_outside(&shape, 1.01 * Vec3A::new(radius, half_height, radius) * p);
        }
    }

    #[test]
    fn negative_dimensions_are_rejected_and_zero_cylinder_gets_zero_radius() {
        let with = |h: f32, r: f32, c: f32| {
            let mut s = CylinderShapeSettings::new(h, r);
            s.convex_radius = c;
            s.create()
        };
        assert_eq!(
            with(-1.0, 1.0, 1.0).unwrap_err(),
            ShapeError::new("Invalid height")
        );
        assert_eq!(
            with(1.0, -1.0, 1.0).unwrap_err(),
            ShapeError::new("Invalid radius")
        );
        assert_eq!(
            with(1.0, 1.0, -1.0).unwrap_err(),
            ShapeError::new("Invalid convex radius")
        );

        let zero = with(0.0, 0.0, 1.0).unwrap();
        assert_eq!(
            zero.downcast_ref::<CylinderShape>()
                .unwrap()
                .convex_radius(),
            0.0
        );
        assert_eq!(CylinderShape::new(0.0, 0.0, 1.0).convex_radius(), 0.0);
    }

    #[test]
    fn supporting_face_is_side_line_or_cap_octagon() {
        let shape = CylinderShape::new(1.0, 0.5, 0.0);
        let mut face = SupportingFace::new();
        shape.supporting_face(
            SubShapeId::EMPTY,
            Vec3A::X,
            Vec3A::ONE,
            &Affine3A::IDENTITY,
            &mut face,
        );
        assert_eq!(
            &*face,
            &[Vec3A::new(-0.5, 1.0, 0.0), Vec3A::new(-0.5, -1.0, 0.0)]
        );

        shape.supporting_face(
            SubShapeId::EMPTY,
            Vec3A::NEG_Y,
            Vec3A::ONE,
            &Affine3A::IDENTITY,
            &mut face,
        );
        assert_eq!(face.len(), 8);
        assert!(
            face.iter()
                .all(|v| v.y == 1.0 && (v.x * v.x + v.z * v.z - 0.25).abs() < 1.0e-6)
        );
    }
}

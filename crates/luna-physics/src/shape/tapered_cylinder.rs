use std::sync::Arc;

use crate::collision::{
    CastRayCollector, CollidePointCollector, CollidePointResult, RayCast, RayCastResult,
    RayCastSettings, ShapeFilter,
};
use crate::geometry::AABox;
use crate::material::MaterialRef;
use crate::math::{Affine3A, Mat3A, PI, Quat, Vec3A};
use crate::settings::DEFAULT_CONVEX_RADIUS;
use crate::shape::convex::{self, ConvexCommon, convex_density, convex_shape_common};
use crate::shape::{
    ConvexShape, CylinderShapeSettings, MassProperties, Shape, ShapeError, ShapeResult,
    ShapeSettings, ShapeStats, ShapeSubType, ShapeSupport, SubShapeId, SubShapeIdCreator,
    SupportMode, SupportingFace, TriangleSink, scale_helpers,
};

/// Settings for a [`TaperedCylinderShape`]. Equal radii create a [`CylinderShape`](crate::shape::CylinderShape).
#[derive(Clone, Debug)]
pub struct TaperedCylinderShapeSettings {
    pub half_height: f32,
    pub top_radius: f32,
    pub bottom_radius: f32,
    /// Rounding radius; clamped to the smallest radius.
    pub convex_radius: f32,
    pub material: Option<MaterialRef>,
    pub density: f32,
    pub user_data: u64,
}

impl TaperedCylinderShapeSettings {
    /// Tapered cylinder with the default convex radius.
    pub fn new(half_height: f32, top_radius: f32, bottom_radius: f32) -> Self {
        Self {
            half_height,
            top_radius,
            bottom_radius,
            convex_radius: DEFAULT_CONVEX_RADIUS,
            material: None,
            density: 1000.0,
            user_data: 0,
        }
    }

    pub fn with_convex_radius(mut self, convex_radius: f32) -> Self {
        self.convex_radius = convex_radius;
        self
    }
}

impl ShapeSettings for TaperedCylinderShapeSettings {
    fn create(&self) -> ShapeResult {
        if self.top_radius == self.bottom_radius {
            let mut cylinder = CylinderShapeSettings::new(self.half_height, self.top_radius);
            cylinder.convex_radius = self.convex_radius;
            cylinder.material = self.material.clone();
            cylinder.density = self.density;
            cylinder.user_data = self.user_data;
            return cylinder.create();
        }
        let (tr, br) = (self.top_radius, self.bottom_radius);
        let convex_radius = self.convex_radius.min(tr.min(br));
        if tr < 0.0 {
            return Err(ShapeError::new("Invalid top radius"));
        }
        if br < 0.0 {
            return Err(ShapeError::new("Invalid bottom radius"));
        }
        if convex_radius < 0.0 {
            return Err(ShapeError::new("Invalid convex radius"));
        }
        if self.half_height <= 0.0 {
            return Err(ShapeError::new("Invalid height"));
        }
        // Center of mass of a truncated cone of height h, measured from the bottom.
        let h = 2.0 * self.half_height;
        let (tr2, br2) = (tr * tr, br * br);
        let com = h * (3.0 * tr2 + 2.0 * br * tr + br2) / (4.0 * (tr2 + br * tr + br2));
        Ok(Arc::new(TaperedCylinderShape {
            top: h - com,
            bottom: -com,
            top_radius: tr,
            bottom_radius: br,
            convex_radius,
            common: ConvexCommon {
                user_data: self.user_data,
                material: self.material.clone(),
                density: self.density,
            },
        }))
    }
}

/// Truncated cone along Y, recentered on its center of mass.
#[derive(Clone, Debug)]
pub struct TaperedCylinderShape {
    pub(super) top: f32,
    pub(super) bottom: f32,
    pub(super) top_radius: f32,
    pub(super) bottom_radius: f32,
    pub(super) convex_radius: f32,
    pub(super) common: ConvexCommon,
}

/// Octagon approximating a cap (y = 0).
const TAPERED_CYLINDER_FACE: [Vec3A; 8] = [
    Vec3A::new(0.0, 0.0, 1.0),
    Vec3A::new(0.707_106_77, 0.0, 0.707_106_77),
    Vec3A::new(1.0, 0.0, 0.0),
    Vec3A::new(0.707_106_77, 0.0, -0.707_106_77),
    Vec3A::new(-0.0, 0.0, -1.0),
    Vec3A::new(-0.707_106_77, 0.0, -0.707_106_77),
    Vec3A::new(-1.0, 0.0, 0.0),
    Vec3A::new(-0.707_106_77, 0.0, 0.707_106_77),
];

/// Caps smaller than this are not triangulated / returned as faces.
const MIN_RADIUS: f32 = 1.0e-3;

fn side_normal_xz(p: Vec3A) -> Vec3A {
    Vec3A::new(p.x, 0.0, p.z).normalize_or(Vec3A::X)
}

fn side_normal(
    normal_xz: Vec3A,
    top: f32,
    bottom: f32,
    top_radius: f32,
    bottom_radius: f32,
) -> Vec3A {
    let tan_alpha = (bottom_radius - top_radius) / (top - bottom);
    Vec3A::new(normal_xz.x, tan_alpha, normal_xz.z).normalize()
}

/// Scaled shape parameters with top above bottom.
pub(super) struct Scaled {
    pub(super) top: f32,
    pub(super) bottom: f32,
    pub(super) top_radius: f32,
    pub(super) bottom_radius: f32,
    convex_radius: f32,
}

impl TaperedCylinderShape {
    pub fn top_radius(&self) -> f32 {
        self.top_radius
    }

    pub fn bottom_radius(&self) -> f32 {
        self.bottom_radius
    }

    pub fn convex_radius(&self) -> f32 {
        self.convex_radius
    }

    pub fn half_height(&self) -> f32 {
        0.5 * (self.top - self.bottom)
    }

    pub(super) fn scaled(&self, scale: Vec3A) -> Scaled {
        debug_assert!(self.is_valid_scale(scale));
        let abs = scale.abs();
        let scale_xz = abs.x;
        let mut s = Scaled {
            top: scale.y * self.top,
            bottom: scale.y * self.bottom,
            top_radius: scale_xz * self.top_radius,
            bottom_radius: scale_xz * self.bottom_radius,
            convex_radius: abs.y.min(scale_xz) * self.convex_radius,
        };
        // A negative Y scale flips top and bottom.
        if s.bottom > s.top {
            std::mem::swap(&mut s.top, &mut s.bottom);
            std::mem::swap(&mut s.top_radius, &mut s.bottom_radius);
        }
        s
    }
}

impl Shape for TaperedCylinderShape {
    convex_shape_common!(ShapeSubType::TaperedCylinder);
    fn collide_soft_body_vertices(
        &self,
        com_transform: &Affine3A,
        scale: Vec3A,
        vertices: &mut [crate::soft_body::SoftBodyVertex],
        colliding_shape_index: i32,
    ) {
        super::soft_body_vertices::tapered_cylinder(
            self,
            com_transform,
            scale,
            vertices,
            colliding_shape_index,
        );
    }

    fn center_of_mass(&self) -> Vec3A {
        Vec3A::new(0.0, -0.5 * (self.top + self.bottom), 0.0)
    }

    fn local_bounds(&self) -> AABox {
        let r = self.top_radius.max(self.bottom_radius);
        AABox::new(Vec3A::new(-r, self.bottom, -r), Vec3A::new(r, self.top, r))
    }

    fn inner_radius(&self) -> f32 {
        self.top_radius.min(self.bottom_radius)
    }

    fn mass_properties(&self) -> MassProperties {
        // Inertia of a tapered cylinder integrated over discs (derived with wxMaxima).
        let density = self.common.density;
        let (t, b) = (self.top, self.bottom);
        let (t2, b2) = (t * t, b * b);
        let (t3, b3) = (t * t2, b * b2);
        let br = self.bottom_radius;
        let (br2, br3) = (br * br, br * br * br);
        let br4 = br2 * br2;
        let tr = self.top_radius;
        let (tr2, tr3) = (tr * tr, tr * tr * tr);
        let tr4 = tr2 * tr2;
        let inertia_y =
            (PI / 10.0) * density * (t - b) * (br4 + tr * br3 + tr2 * br2 + tr3 * br + tr4);
        let inertia_x_delta = (PI / 30.0)
            * density
            * ((t3 + 2.0 * b * t2 + 3.0 * b2 * t - 6.0 * b3) * br2
                + (3.0 * t3 + b * t2 - b2 * t - 3.0 * b3) * tr * br
                + (6.0 * t3 - 3.0 * b * t2 - 2.0 * b2 * t - b3) * tr2);
        let inertia_x = inertia_x_delta + inertia_y / 2.0;
        MassProperties {
            mass: self.volume() * density,
            inertia: Mat3A::from_diagonal(glam::Vec3::new(inertia_x, inertia_y, inertia_x)),
        }
    }

    fn surface_normal(&self, id: SubShapeId, p: Vec3A) -> Vec3A {
        debug_assert!(id.is_empty());
        const EPSILON: f32 = 1.0e-5;
        if p.y > self.top - EPSILON {
            Vec3A::Y
        } else if p.y < self.bottom + EPSILON {
            Vec3A::NEG_Y
        } else {
            side_normal(
                side_normal_xz(p),
                self.top,
                self.bottom,
                self.top_radius,
                self.bottom_radius,
            )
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
        let s = self.scaled(scale);
        let normal_xz = side_normal_xz(-direction);
        let normal = side_normal(normal_xz, s.top, s.bottom, s.top_radius, s.bottom_radius);
        if normal.dot(direction).abs() > direction.y.abs() {
            // Side: a line from top to bottom rim.
            out.push(
                com_transform
                    .transform_point3a(normal_xz * s.top_radius + Vec3A::new(0.0, s.top, 0.0)),
            );
            out.push(
                com_transform.transform_point3a(
                    normal_xz * s.bottom_radius + Vec3A::new(0.0, s.bottom, 0.0),
                ),
            );
            return;
        }
        // Cap; rotate the octagon so a vertex points along the direction when it is not vertical.
        let mut transform = *com_transform;
        let base_x = Vec3A::new(direction.x, 0.0, direction.z);
        let xz_sq = base_x.length_squared();
        if xz_sq > 0.007_654_27 * direction.y * direction.y {
            let base_x = base_x / xz_sq.sqrt();
            let base_z = Vec3A::new(-base_x.z, 0.0, base_x.x);
            transform *= Affine3A::from_mat3(Mat3A::from_cols(base_x, Vec3A::Y, base_z).into());
        }
        if direction.y < 0.0 {
            if s.top_radius > MIN_RADIUS {
                let top = Vec3A::new(0.0, s.top, 0.0);
                for v in TAPERED_CYLINDER_FACE {
                    out.push(transform.transform_point3a(s.top_radius * v + top));
                }
            }
        } else if s.bottom_radius > MIN_RADIUS {
            let bottom = Vec3A::new(0.0, s.bottom, 0.0);
            for v in TAPERED_CYLINDER_FACE.iter().rev() {
                out.push(transform.transform_point3a(s.bottom_radius * *v + bottom));
            }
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
        if !filter.should_collide(self, id_creator.id()) {
            return;
        }
        let radius_at_y = self.bottom_radius
            + (point.y - self.bottom) * (self.top_radius - self.bottom_radius)
                / (self.top - self.bottom);
        if point.y >= self.bottom
            && point.y <= self.top
            && point.x * point.x + point.z * point.z <= radius_at_y * radius_at_y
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
        // Keep a Y flip but never turn the shape inside out.
        let scale = if scale_helpers::is_inside_out(scale) {
            scale * Vec3A::new(-1.0, 1.0, 1.0)
        } else {
            scale
        };
        let transform = Affine3A::from_rotation_translation(rotation, position_com.into())
            * Affine3A::from_scale(scale.into());
        let material = self.material(SubShapeId::EMPTY);
        let top = Vec3A::new(0.0, self.top, 0.0);
        let bottom = Vec3A::new(0.0, self.bottom, 0.0);
        let at = |center: Vec3A, radius: f32, i: usize| {
            transform.transform_point3a(center + radius * TAPERED_CYLINDER_FACE[i])
        };
        let n = TAPERED_CYLINDER_FACE.len();

        let mut emit = |tri: [Vec3A; 3]| sink(&tri, material);
        if self.top_radius >= MIN_RADIUS {
            for i in 2..n {
                if emit([
                    at(top, self.top_radius, 0),
                    at(top, self.top_radius, i - 1),
                    at(top, self.top_radius, i),
                ])
                .is_break()
                {
                    return;
                }
            }
        }
        if self.bottom_radius >= MIN_RADIUS {
            for i in 2..n {
                let r = self.bottom_radius;
                if emit([at(bottom, r, 0), at(bottom, r, i), at(bottom, r, i - 1)]).is_break() {
                    return;
                }
            }
        }
        for i in 0..n {
            let prev = (i + n - 1) % n;
            let (v0t, v0b) = (
                at(top, self.top_radius, prev),
                at(bottom, self.bottom_radius, prev),
            );
            let (v1t, v1b) = (
                at(top, self.top_radius, i),
                at(bottom, self.bottom_radius, i),
            );
            if emit([v0t, v0b, v1t]).is_break() || emit([v1t, v0b, v1b]).is_break() {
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
        let (t, b) = (self.top_radius, self.bottom_radius);
        (PI / 3.0) * (self.top - self.bottom) * (t * t + t * b + b * b)
    }

    fn is_valid_scale(&self, scale: Vec3A) -> bool {
        !scale_helpers::is_zero_scale(scale) && scale_helpers::is_uniform_scale_xz(scale.abs())
    }

    fn make_scale_valid(&self, scale: Vec3A) -> Vec3A {
        let scale = scale_helpers::make_non_zero_scale(scale);
        scale.signum() * scale_helpers::make_uniform_scale_xz(scale.abs())
    }
}

impl ConvexShape for TaperedCylinderShape {
    convex_density!();

    fn support_function(&self, mode: SupportMode, scale: Vec3A) -> ShapeSupport<'_> {
        let s = self.scaled(scale);
        match mode {
            SupportMode::IncludeConvexRadius | SupportMode::Default => {
                ShapeSupport::TaperedCylinder {
                    top: s.top,
                    bottom: s.bottom,
                    top_radius: s.top_radius,
                    bottom_radius: s.bottom_radius,
                    convex_radius: 0.0,
                }
            }
            SupportMode::ExcludeConvexRadius => ShapeSupport::TaperedCylinder {
                top: s.top - s.convex_radius,
                bottom: s.bottom + s.convex_radius,
                top_radius: s.top_radius - s.convex_radius,
                bottom_radius: s.bottom_radius - s.convex_radius,
                convex_radius: s.convex_radius,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::test_helpers::*;
    use crate::test_util::{assert_approx, assert_vec_approx};

    fn create(h: f32, top: f32, bottom: f32, convex_radius: f32) -> ShapeResult {
        TaperedCylinderShapeSettings::new(h, top, bottom)
            .with_convex_radius(convex_radius)
            .create()
    }

    #[test]
    fn mirrored_cones_have_equal_mass_and_cone_inertia() {
        let (density, radius, height) = (3.0f32, 5.0f32, 7.0f32);
        let make = |top: f32, bottom: f32| {
            let mut s = TaperedCylinderShapeSettings::new(0.5 * height, top, bottom)
                .with_convex_radius(0.0);
            s.density = density;
            s.create().unwrap()
        };
        let c1 = make(radius, 0.0);
        let c2 = make(0.0, radius);
        let t1 = c1.downcast_ref::<TaperedCylinderShape>().unwrap();
        assert_eq!(t1.top_radius(), radius);
        assert_eq!(t1.bottom_radius(), 0.0);
        assert_eq!(t1.convex_radius(), 0.0);
        assert_approx(t1.half_height(), 0.5 * height, 1.0e-6);

        let (m1, m2) = (c1.mass_properties(), c2.mass_properties());
        assert_approx(m1.mass, m2.mass, 1.0e-6);
        assert!(m1.inertia.abs_diff_eq(m2.inertia, 1.0e-6));

        // A cone's center of mass is at h/4 from the base.
        assert_vec_approx(
            c1.center_of_mass(),
            Vec3A::new(0.0, height / 4.0, 0.0),
            1.0e-6,
        );
        assert_vec_approx(
            c2.center_of_mass(),
            Vec3A::new(0.0, -height / 4.0, 0.0),
            1.0e-6,
        );

        let expected_mass = density * PI * radius * radius * height / 3.0;
        assert_approx(expected_mass, m1.mass, 1.0e-6 * expected_mass);
        let ixx = expected_mass * (3.0 / 20.0 * radius * radius + 3.0 / 80.0 * height * height);
        let iyy = expected_mass * (3.0 / 10.0 * radius * radius);
        assert_approx(ixx, m1.inertia.x_axis.x, 1.0e-3);
        assert_approx(iyy, m1.inertia.y_axis.y, 1.0e-3);
        assert_approx(ixx, m1.inertia.z_axis.z, 1.0e-3);
    }

    #[test]
    fn points_inside_the_cone_hit_and_just_outside_miss() {
        let (top_radius, bottom_radius, half_height) = (3.0, 5.0, 3.5);
        let shape = TaperedCylinderShapeSettings::new(half_height, top_radius, bottom_radius)
            .create()
            .unwrap();
        const EPS: f32 = 1.0e-3;
        check_point_inside(&*shape, Vec3A::ZERO);
        check_point_inside(&*shape, Vec3A::new(0.0, half_height - EPS, 0.0));
        check_point_outside(&*shape, Vec3A::new(0.0, half_height + EPS, 0.0));
        check_point_inside(&*shape, Vec3A::new(0.0, -half_height + EPS, 0.0));
        check_point_outside(&*shape, Vec3A::new(0.0, -half_height - EPS, 0.0));
        check_point_inside(
            &*shape,
            Vec3A::new(0.5 * (top_radius + bottom_radius) - EPS, 0.0, 0.0),
        );
        check_point_outside(
            &*shape,
            Vec3A::new(0.5 * (top_radius + bottom_radius) + EPS, 0.0, 0.0),
        );
        let h = 0.5 * half_height;
        let r =
            bottom_radius + (top_radius - bottom_radius) * (h + half_height) / (2.0 * half_height);
        check_point_inside(&*shape, Vec3A::new(0.0, h, r - EPS));
        check_point_outside(&*shape, Vec3A::new(0.0, h, r + EPS));
    }

    #[test]
    fn negative_dimensions_are_rejected_and_tiny_cylinder_gets_zero_radius() {
        assert_eq!(
            create(-1.0, 1.0, 0.1, 1.0).unwrap_err(),
            ShapeError::new("Invalid height")
        );
        assert_eq!(
            create(1.0, -1.0, 0.1, 1.0).unwrap_err(),
            ShapeError::new("Invalid top radius")
        );
        assert_eq!(
            create(1.0, 1.0, -0.1, 1.0).unwrap_err(),
            ShapeError::new("Invalid bottom radius")
        );
        assert_eq!(
            create(1.0, 1.0, 0.1, -1.0).unwrap_err(),
            ShapeError::new("Invalid convex radius")
        );

        let tiny = create(1.0e-12, 0.0, 1.0e-12, 1.0).unwrap();
        assert_eq!(
            tiny.downcast_ref::<TaperedCylinderShape>()
                .unwrap()
                .convex_radius(),
            0.0
        );
    }

    #[test]
    fn equal_radii_create_a_cylinder() {
        assert_eq!(
            create(1.0, 0.5, 0.5, 0.05).unwrap().sub_type(),
            ShapeSubType::Cylinder
        );
    }

    #[test]
    fn rays_hit_tapered_cylinder_through_center_and_at_quarter_heights() {
        let shape = TaperedCylinderShapeSettings::new(4.0, 1.0, 3.0)
            .create()
            .unwrap();
        check_rays(
            &*shape,
            Vec3A::new(-2.0, 0.0, 0.0),
            Vec3A::new(2.0, 0.0, 0.0),
        );
        check_rays(
            &*shape,
            Vec3A::new(0.0, -4.0, 0.0),
            Vec3A::new(0.0, 4.0, 0.0),
        );
        check_rays(
            &*shape,
            Vec3A::new(0.0, 0.0, -2.0),
            Vec3A::new(0.0, 0.0, 2.0),
        );
        check_rays(
            &*shape,
            Vec3A::new(-1.5, 2.0, 0.0),
            Vec3A::new(1.5, 2.0, 0.0),
        );
        check_rays(
            &*shape,
            Vec3A::new(0.0, 2.0, -1.5),
            Vec3A::new(0.0, 2.0, 1.5),
        );
        check_rays(
            &*shape,
            Vec3A::new(-2.5, -2.0, 0.0),
            Vec3A::new(2.5, -2.0, 0.0),
        );
        check_rays(
            &*shape,
            Vec3A::new(0.0, -2.0, -2.5),
            Vec3A::new(0.0, -2.0, 2.5),
        );
    }
}

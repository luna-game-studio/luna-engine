use crate::math::{Affine3A, Vec3A, Vec4};

/// Plane `x · normal + constant = 0`; the normal points to the positive half space.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Plane {
    normal_and_constant: Vec4,
}

impl Plane {
    pub fn new(normal: Vec3A, constant: f32) -> Self {
        Self {
            normal_and_constant: normal.extend(constant),
        }
    }

    pub fn from_point_and_normal(point: Vec3A, normal: Vec3A) -> Self {
        Self::new(normal, -normal.dot(point))
    }

    /// Plane through three counter clockwise points; the normal follows the right hand rule.
    pub fn from_points_ccw(v1: Vec3A, v2: Vec3A, v3: Vec3A) -> Self {
        Self::from_point_and_normal(v1, (v2 - v1).cross(v3 - v1).normalize())
    }

    pub fn normal(&self) -> Vec3A {
        Vec3A::from_vec4(self.normal_and_constant)
    }

    pub fn set_normal(&mut self, normal: Vec3A) {
        self.normal_and_constant = normal.extend(self.normal_and_constant.w);
    }

    pub fn constant(&self) -> f32 {
        self.normal_and_constant.w
    }

    pub fn set_constant(&mut self, constant: f32) {
        self.normal_and_constant.w = constant;
    }

    /// Plane moved `distance` along its normal.
    pub fn offset(&self, distance: f32) -> Plane {
        Plane::new(self.normal(), self.constant() - distance)
    }

    /// Plane transformed by a rotation + translation.
    pub fn transformed(&self, m: &Affine3A) -> Plane {
        let n = m.matrix3.mul_vec3a(self.normal());
        Plane::new(n, self.constant() - m.translation.dot(n))
    }

    /// Plane after scaling space by `scale` (non-uniform scale allowed).
    pub fn scaled(&self, scale: Vec3A) -> Plane {
        let scaled_normal = self.normal() / scale;
        let len = scaled_normal.length();
        Plane::new(scaled_normal / len, self.constant() / len)
    }

    pub fn signed_distance(&self, p: Vec3A) -> f32 {
        p.dot(self.normal()) + self.constant()
    }

    pub fn project_point_on_plane(&self, p: Vec3A) -> Vec3A {
        p - self.normal() * self.signed_distance(p)
    }

    /// The point shared by three planes, or `None` when two of them are parallel.
    pub fn intersect_planes(p1: &Plane, p2: &Plane, p3: &Plane) -> Option<Vec3A> {
        let (n1, n2, n3) = (p1.normal(), p2.normal(), p3.normal());
        let n2xn3 = n2.cross(n3);
        let denominator = n1.dot(n2xn3);
        if denominator == 0.0 {
            return None;
        }
        let numerator =
            -(p1.constant() * n2xn3 + p2.constant() * n3.cross(n1) + p3.constant() * n1.cross(n2));
        Some(numerator / denominator)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{PI, Quat};

    #[test]
    fn signed_distance_is_positive_in_front() {
        let p = Plane::from_point_and_normal(Vec3A::new(0.0, 2.0, 0.0), Vec3A::Y);
        assert_eq!(p.signed_distance(Vec3A::new(5.0, 7.0, 0.0)), 5.0);
        assert_eq!(p.signed_distance(Vec3A::new(5.0, -3.0, 0.0)), -5.0);
    }

    #[test]
    fn transformed_plane_matches_plane_of_transformed_point_and_normal() {
        let rotation = Quat::from_axis_angle(glam::Vec3::new(1.0, 2.0, 3.0).normalize(), 0.1 * PI);
        let m = Affine3A::from_rotation_translation(rotation, glam::Vec3::new(5.0, -7.0, 9.0));
        let point = Vec3A::new(11.0, 13.0, 15.0);
        let normal = Vec3A::new(-3.0, 5.0, -7.0).normalize();

        let p1 = Plane::from_point_and_normal(point, normal).transformed(&m);
        let p2 =
            Plane::from_point_and_normal(m.transform_point3a(point), m.transform_vector3a(normal));

        assert!((p1.normal() - p2.normal()).length_squared() <= 1.0e-12);
        assert!((p1.constant() - p2.constant()).abs() <= 2.0e-6);
    }

    #[test]
    fn three_planes_intersect_in_one_point_unless_parallel() {
        let p1 = Plane::from_point_and_normal(Vec3A::new(0.0, 2.0, 0.0), Vec3A::Y);
        let p2 = Plane::from_point_and_normal(Vec3A::new(3.0, 0.0, 0.0), Vec3A::X);
        let p3 = Plane::from_point_and_normal(Vec3A::new(0.0, 0.0, 4.0), Vec3A::Z);
        assert_eq!(
            Plane::intersect_planes(&p1, &p2, &p3),
            Some(Vec3A::new(3.0, 2.0, 4.0))
        );

        let p4 = Plane::from_point_and_normal(Vec3A::new(0.0, 3.0, 0.0), Vec3A::Y);
        assert_eq!(Plane::intersect_planes(&p1, &p2, &p4), None);
    }
}

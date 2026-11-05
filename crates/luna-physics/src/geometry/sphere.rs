use crate::geometry::AABox;
use crate::math::Vec3A;

/// A solid sphere (geometric primitive, not a shape).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sphere {
    pub center: Vec3A,
    pub radius: f32,
}

impl Sphere {
    pub fn new(center: Vec3A, radius: f32) -> Self {
        Self { center, radius }
    }

    /// Furthest point in `direction`; the center for a zero direction.
    pub fn support(&self, direction: Vec3A) -> Vec3A {
        let length = direction.length();
        if length > 0.0 {
            self.center + (self.radius / length) * direction
        } else {
            self.center
        }
    }

    pub fn overlaps(&self, other: &Sphere) -> bool {
        (self.center - other.center).length_squared() <= (self.radius + other.radius).powi(2)
    }

    pub fn overlaps_box(&self, b: &AABox) -> bool {
        b.sq_distance_to(self.center) <= self.radius * self.radius
    }

    /// Grows the sphere minimally so it contains `p`.
    pub fn encapsulate_point(&mut self, p: Vec3A) {
        let d_vec = p - self.center;
        let d_sq = d_vec.length_squared();
        if d_sq > self.radius * self.radius {
            let d = d_sq.sqrt();
            let radius = 0.5 * (self.radius + d);
            self.center += (radius - self.radius) / d * d_vec;
            self.radius = radius;
        }
    }
}

use crate::geometry::Plane;
use crate::math::{Affine3A, StaticArray, Vec3A, highest_component_index};

/// Axis aligned box. The default box is empty (inside out) so encapsulating a point yields that point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AABox {
    pub min: Vec3A,
    pub max: Vec3A,
}

impl Default for AABox {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl AABox {
    /// Inside-out box that contains nothing; encapsulating anything makes it valid.
    pub const EMPTY: Self = Self {
        min: Vec3A::splat(f32::MAX),
        max: Vec3A::splat(-f32::MAX),
    };

    pub const fn new(min: Vec3A, max: Vec3A) -> Self {
        Self { min, max }
    }

    /// Cube around `center` with half size `radius`.
    pub fn from_center_radius(center: Vec3A, radius: f32) -> Self {
        Self::new(center - Vec3A::splat(radius), center + Vec3A::splat(radius))
    }

    pub fn from_two_points(p1: Vec3A, p2: Vec3A) -> Self {
        Self::new(p1.min(p2), p1.max(p2))
    }

    /// The biggest box that still leaves room to compute its size without overflowing.
    pub fn biggest() -> Self {
        Self::new(Vec3A::splat(-0.5 * f32::MAX), Vec3A::splat(0.5 * f32::MAX))
    }

    pub fn is_valid(&self) -> bool {
        self.min.cmple(self.max).all()
    }

    pub fn encapsulate(&mut self, p: Vec3A) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }

    pub fn encapsulate_box(&mut self, other: &AABox) {
        self.min = self.min.min(other.min);
        self.max = self.max.max(other.max);
    }

    pub fn intersect(&self, other: &AABox) -> AABox {
        AABox::new(self.min.max(other.min), self.max.min(other.max))
    }

    /// Grows the max corner so that no edge is shorter than `min_edge_length`.
    pub fn ensure_minimal_edge_length(&mut self, min_edge_length: f32) {
        let min_length = Vec3A::splat(min_edge_length);
        self.max = Vec3A::select(
            (self.max - self.min).cmplt(min_length),
            self.min + min_length,
            self.max,
        );
    }

    pub fn expand_by(&mut self, v: Vec3A) {
        self.min -= v;
        self.max += v;
    }

    pub fn center(&self) -> Vec3A {
        0.5 * (self.min + self.max)
    }

    /// Half the size.
    pub fn extent(&self) -> Vec3A {
        0.5 * (self.max - self.min)
    }

    pub fn size(&self) -> Vec3A {
        self.max - self.min
    }

    pub fn surface_area(&self) -> f32 {
        let e = self.max - self.min;
        2.0 * (e.x * e.y + e.x * e.z + e.y * e.z)
    }

    pub fn volume(&self) -> f32 {
        let e = self.max - self.min;
        e.x * e.y * e.z
    }

    pub fn contains_box(&self, other: &AABox) -> bool {
        (self.min.cmple(other.min) & self.max.cmpge(other.max)).all()
    }

    pub fn contains(&self, p: Vec3A) -> bool {
        (self.min.cmple(p) & self.max.cmpge(p)).all()
    }

    pub fn overlaps(&self, other: &AABox) -> bool {
        !(self.min.cmpgt(other.max) | self.max.cmplt(other.min)).any()
    }

    /// True when the plane passes through the box.
    pub fn overlaps_plane(&self, plane: &Plane) -> bool {
        let n = plane.normal();
        let d1 = plane.signed_distance(self.support(n));
        let d2 = plane.signed_distance(self.support(-n));
        d1 * d2 <= 0.0
    }

    pub fn translate(&mut self, t: Vec3A) {
        self.min += t;
        self.max += t;
    }

    /// Bounds of the box after transforming it (the transform may contain scale/shear).
    pub fn transformed(&self, m: &Affine3A) -> AABox {
        let mut new_min = m.translation;
        let mut new_max = m.translation;
        for c in 0..3 {
            let col = m.matrix3.col(c);
            let a = col * self.min[c];
            let b = col * self.max[c];
            new_min += a.min(b);
            new_max += a.max(b);
        }
        AABox::new(new_min, new_max)
    }

    /// Box scaled around the origin; negative scales flip the box but it stays valid.
    pub fn scaled(&self, scale: Vec3A) -> AABox {
        AABox::from_two_points(self.min * scale, self.max * scale)
    }

    /// Furthest point of the box in `direction`.
    pub fn support(&self, direction: Vec3A) -> Vec3A {
        Vec3A::select(direction.cmplt(Vec3A::ZERO), self.min, self.max)
    }

    /// The 4 vertices of the face whose normal is most opposite to `direction`.
    pub fn supporting_face<const N: usize>(
        &self,
        direction: Vec3A,
        out: &mut StaticArray<Vec3A, N>,
    ) {
        let (mn, mx) = (self.min, self.max);
        let v = Vec3A::new;
        let axis = highest_component_index(direction.abs());
        let face = if direction[axis] < 0.0 {
            match axis {
                0 => [
                    v(mx.x, mn.y, mn.z),
                    v(mx.x, mx.y, mn.z),
                    v(mx.x, mx.y, mx.z),
                    v(mx.x, mn.y, mx.z),
                ],
                1 => [
                    v(mn.x, mx.y, mn.z),
                    v(mn.x, mx.y, mx.z),
                    v(mx.x, mx.y, mx.z),
                    v(mx.x, mx.y, mn.z),
                ],
                _ => [
                    v(mn.x, mn.y, mx.z),
                    v(mx.x, mn.y, mx.z),
                    v(mx.x, mx.y, mx.z),
                    v(mn.x, mx.y, mx.z),
                ],
            }
        } else {
            match axis {
                0 => [
                    v(mn.x, mn.y, mn.z),
                    v(mn.x, mn.y, mx.z),
                    v(mn.x, mx.y, mx.z),
                    v(mn.x, mx.y, mn.z),
                ],
                1 => [
                    v(mn.x, mn.y, mn.z),
                    v(mx.x, mn.y, mn.z),
                    v(mx.x, mn.y, mx.z),
                    v(mn.x, mn.y, mx.z),
                ],
                _ => [
                    v(mn.x, mn.y, mn.z),
                    v(mn.x, mx.y, mn.z),
                    v(mx.x, mx.y, mn.z),
                    v(mx.x, mn.y, mn.z),
                ],
            }
        };
        out.clear();
        for p in face {
            out.push(p);
        }
    }

    pub fn closest_point(&self, p: Vec3A) -> Vec3A {
        p.max(self.min).min(self.max)
    }

    pub fn sq_distance_to(&self, p: Vec3A) -> f32 {
        (self.closest_point(p) - p).length_squared()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Quat;

    #[test]
    fn empty_box_becomes_valid_after_encapsulating_a_point() {
        let mut b = AABox::EMPTY;
        assert!(!b.is_valid());
        b.encapsulate(Vec3A::new(1.0, 2.0, 3.0));
        assert!(b.is_valid());
        assert_eq!(b.min, b.max);
    }

    #[test]
    fn transformed_box_bounds_rotated_corners() {
        let b = AABox::new(Vec3A::new(-1.0, -2.0, -3.0), Vec3A::new(1.0, 2.0, 3.0));
        let m = Affine3A::from_rotation_translation(
            Quat::from_rotation_z(0.5 * crate::math::PI),
            glam::Vec3::new(10.0, 0.0, 0.0),
        );
        let t = b.transformed(&m);
        assert!((t.min - Vec3A::new(8.0, -1.0, -3.0)).abs().max_element() < 1.0e-5);
        assert!((t.max - Vec3A::new(12.0, 1.0, 3.0)).abs().max_element() < 1.0e-5);
    }

    #[test]
    fn overlap_and_containment() {
        let a = AABox::new(Vec3A::ZERO, Vec3A::ONE);
        let b = AABox::new(Vec3A::splat(0.5), Vec3A::splat(2.0));
        let c = AABox::new(Vec3A::splat(1.5), Vec3A::splat(2.0));
        assert!(a.overlaps(&b));
        assert!(!a.overlaps(&c));
        assert!(b.contains_box(&c));
        assert!(a.contains(Vec3A::splat(1.0)));
        assert!(!a.contains(Vec3A::splat(1.01)));
    }
}

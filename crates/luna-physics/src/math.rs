//! Math aliases and helpers over glam.
//!
//! Hot paths use the 16-byte SIMD types (`Vec3A`, `Mat3A`, `Affine3A`, `Quat`). World positions use
//! `RVec3`, which is `Vec3A` by default and `DVec3` with the `double-precision` feature; shapes and
//! queries stay in f32 relative to a base offset.
//!
//! Trigonometry goes through the functions here, which pick libm under
//! `cross-platform-deterministic` and the platform math library otherwise.
#![allow(clippy::disallowed_methods)]

use std::sync::OnceLock;

pub use glam::{Affine3A, BVec3A, DVec3, Mat3A, Quat, Vec2, Vec3, Vec3A, Vec4};

/// Scalar type of world positions.
#[cfg(not(feature = "double-precision"))]
pub type Real = f32;
/// Scalar type of world positions.
#[cfg(feature = "double-precision")]
pub type Real = f64;

/// World position vector.
#[cfg(not(feature = "double-precision"))]
pub type RVec3 = Vec3A;
/// World position vector.
#[cfg(feature = "double-precision")]
pub type RVec3 = DVec3;

/// Converts a single precision vector to a world position.
#[inline]
pub fn to_rvec3(v: Vec3A) -> RVec3 {
    #[cfg(not(feature = "double-precision"))]
    {
        v
    }
    #[cfg(feature = "double-precision")]
    {
        DVec3::new(v.x as f64, v.y as f64, v.z as f64)
    }
}

/// Converts a world position to single precision (lossy in double precision builds).
#[inline]
pub fn to_vec3a(v: RVec3) -> Vec3A {
    #[cfg(not(feature = "double-precision"))]
    {
        v
    }
    #[cfg(feature = "double-precision")]
    {
        Vec3A::new(v.x as f32, v.y as f32, v.z as f32)
    }
}

/// A float that is large but still leaves room for arithmetic without overflowing.
pub const LARGE_FLOAT: f32 = 1.0e15;

pub use std::f32::consts::PI;

/// Sine; uses libm when cross-platform determinism is requested.
#[inline]
pub fn sin(x: f32) -> f32 {
    #[cfg(feature = "cross-platform-deterministic")]
    {
        libm::sinf(x)
    }
    #[cfg(not(feature = "cross-platform-deterministic"))]
    {
        x.sin()
    }
}

/// Cosine; uses libm when cross-platform determinism is requested.
#[inline]
pub fn cos(x: f32) -> f32 {
    #[cfg(feature = "cross-platform-deterministic")]
    {
        libm::cosf(x)
    }
    #[cfg(not(feature = "cross-platform-deterministic"))]
    {
        x.cos()
    }
}

/// Tangent; uses libm when cross-platform determinism is requested.
#[inline]
pub fn tan(x: f32) -> f32 {
    #[cfg(feature = "cross-platform-deterministic")]
    {
        libm::tanf(x)
    }
    #[cfg(not(feature = "cross-platform-deterministic"))]
    {
        x.tan()
    }
}

/// Arc cosine with the input clamped to [-1, 1]; uses libm when cross-platform determinism is requested.
#[inline]
pub fn acos(x: f32) -> f32 {
    let x = x.clamp(-1.0, 1.0);
    #[cfg(feature = "cross-platform-deterministic")]
    {
        libm::acosf(x)
    }
    #[cfg(not(feature = "cross-platform-deterministic"))]
    {
        x.acos()
    }
}

/// Arc sine with the input clamped to [-1, 1]; uses libm when cross-platform determinism is requested.
#[inline]
pub fn asin(x: f32) -> f32 {
    let x = x.clamp(-1.0, 1.0);
    #[cfg(feature = "cross-platform-deterministic")]
    {
        libm::asinf(x)
    }
    #[cfg(not(feature = "cross-platform-deterministic"))]
    {
        x.asin()
    }
}

/// Two-argument arc tangent; uses libm when cross-platform determinism is requested.
#[inline]
pub fn atan2(y: f32, x: f32) -> f32 {
    #[cfg(feature = "cross-platform-deterministic")]
    {
        libm::atan2f(y, x)
    }
    #[cfg(not(feature = "cross-platform-deterministic"))]
    {
        y.atan2(x)
    }
}

/// `x * x`.
#[inline]
pub fn square(x: f32) -> f32 {
    x * x
}

/// True when `a` and `b` are within `sqrt(max_dist_sq)` of each other.
#[inline]
pub fn is_close(a: Vec3A, b: Vec3A, max_dist_sq: f32) -> bool {
    (a - b).length_squared() <= max_dist_sq
}

/// True when `v` is within `sqrt(max_dist_sq)` of zero.
#[inline]
pub fn is_near_zero(v: Vec3A, max_dist_sq: f32) -> bool {
    v.length_squared() <= max_dist_sq
}

/// Inverse of a rotation + translation (the rotation is transposed, not inverted).
#[inline]
pub fn inverse_rotation_translation(m: &Affine3A) -> Affine3A {
    let r = m.matrix3.transpose();
    Affine3A {
        matrix3: r,
        translation: -(r * m.translation),
    }
}

/// `m * translation(t)`: translates in the local space of `m`.
#[inline]
pub fn pre_translated(m: &Affine3A, t: Vec3A) -> Affine3A {
    Affine3A {
        matrix3: m.matrix3,
        translation: m.translation + m.matrix3 * t,
    }
}

/// Index of the largest component; on ties between X and Y this picks Y, matching Jolt.
#[inline]
pub fn highest_component_index(v: Vec3A) -> usize {
    if v.x > v.y {
        if v.z > v.x { 2 } else { 0 }
    } else if v.z > v.y {
        2
    } else {
        1
    }
}

/// Index of the smallest component; on ties between X and Y this picks Y, matching Jolt.
#[inline]
pub fn lowest_component_index(v: Vec3A) -> usize {
    if v.x < v.y {
        if v.z < v.x { 2 } else { 0 }
    } else if v.z < v.y {
        2
    } else {
        1
    }
}

/// A unit vector perpendicular to `v` (which must not be zero).
#[inline]
pub fn normalized_perpendicular(v: Vec3A) -> Vec3A {
    let (xx, yy, zz) = (v.x * v.x, v.y * v.y, v.z * v.z);
    let perp = if xx > yy {
        Vec3A::new(v.z, 0.0, -v.x)
    } else {
        Vec3A::new(0.0, v.z, -v.y)
    };
    perp / (xx.max(yy) + zz).sqrt()
}

/// Unit vector from spherical coordinates: `theta` from the +Z axis, `phi` around Z from +X.
#[inline]
pub fn unit_spherical(theta: f32, phi: f32) -> Vec3A {
    let (st, ct) = (sin(theta), cos(theta));
    let (sp, cp) = (sin(phi), cos(phi));
    Vec3A::new(st * cp, st * sp, ct)
}

/// About 1000 evenly spread unit vectors (axes plus a 3 level subdivided octahedron), like Jolt's `Vec3::sUnitSphere`.
pub fn unit_sphere() -> &'static [Vec3A] {
    static VERTS: OnceLock<Vec<Vec3A>> = OnceLock::new();
    VERTS.get_or_init(|| {
        fn add(verts: &mut Vec<Vec3A>, v: Vec3A) {
            if !verts.iter().any(|&p| is_close(p, v, 1.0e-6)) {
                verts.push(v);
            }
        }
        fn subdivide(verts: &mut Vec<Vec3A>, d1: Vec3A, d2: Vec3A, d3: Vec3A, level: u32) {
            let c1 = (d1 + d2).normalize();
            let c2 = (d2 + d3).normalize();
            let c3 = (d3 + d1).normalize();
            add(verts, c1);
            add(verts, c2);
            add(verts, c3);
            if level > 0 {
                subdivide(verts, d1, c1, c3, level - 1);
                subdivide(verts, c1, c2, c3, level - 1);
                subdivide(verts, c1, d2, c2, level - 1);
                subdivide(verts, c3, c2, d3, level - 1);
            }
        }
        let (x, y, z) = (Vec3A::X, Vec3A::Y, Vec3A::Z);
        let mut verts = vec![x, -x, y, -y, z, -z];
        for sx in [x, -x] {
            for sy in [y, -y] {
                for sz in [z, -z] {
                    subdivide(&mut verts, sx, sy, sz, 3);
                }
            }
        }
        verts
    })
}

/// Fixed-capacity inline array for allocation-free hot paths (supporting faces, simplices, clipped polygons).
#[derive(Clone, Copy)]
pub struct StaticArray<T: Copy + Default, const N: usize> {
    len: usize,
    data: [T; N],
}

impl<T: Copy + Default, const N: usize> Default for StaticArray<T, N> {
    fn default() -> Self {
        Self {
            len: 0,
            data: [T::default(); N],
        }
    }
}

impl<T: Copy + Default, const N: usize> StaticArray<T, N> {
    /// An empty array.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends `v`; panics when full.
    #[inline]
    pub fn push(&mut self, v: T) {
        self.data[self.len] = v;
        self.len += 1;
    }

    /// Removes and returns the last element.
    #[inline]
    pub fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        self.len -= 1;
        Some(self.data[self.len])
    }

    /// Removes all elements.
    #[inline]
    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// Sets the length, filling new slots with `T::default()`.
    #[inline]
    pub fn resize(&mut self, len: usize) {
        assert!(len <= N);
        for v in &mut self.data[self.len.min(len)..len] {
            *v = T::default();
        }
        self.len = len;
    }

    /// Maximum number of elements.
    pub const fn capacity(&self) -> usize {
        N
    }
}

impl<T: Copy + Default, const N: usize> std::ops::Deref for StaticArray<T, N> {
    type Target = [T];
    #[inline]
    fn deref(&self) -> &[T] {
        &self.data[..self.len]
    }
}

impl<T: Copy + Default, const N: usize> std::ops::DerefMut for StaticArray<T, N> {
    #[inline]
    fn deref_mut(&mut self) -> &mut [T] {
        &mut self.data[..self.len]
    }
}

impl<T: Copy + Default + std::fmt::Debug, const N: usize> std::fmt::Debug for StaticArray<T, N> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl<T: Copy + Default, const N: usize> FromIterator<T> for StaticArray<T, N> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        let mut a = Self::new();
        for v in iter {
            a.push(v);
        }
        a
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn world_positions_round_trip_through_single_precision() {
        let v = Vec3A::new(1.5, -2.25, 3.0);
        assert_eq!(to_vec3a(to_rvec3(v)), v);
        #[cfg(feature = "double-precision")]
        assert_eq!(std::mem::size_of::<Real>(), 8);
        #[cfg(not(feature = "double-precision"))]
        assert_eq!(std::mem::size_of::<Real>(), 4);
    }

    #[test]
    fn normalized_perpendicular_is_unit_and_orthogonal() {
        for v in [
            Vec3A::X,
            Vec3A::Y,
            Vec3A::Z,
            Vec3A::new(1.0, 2.0, 3.0),
            Vec3A::new(-3.0, 0.5, -0.1),
        ] {
            let p = normalized_perpendicular(v);
            assert!((p.length() - 1.0).abs() < 1.0e-6);
            assert!(p.dot(v).abs() < 1.0e-6);
        }
    }

    #[test]
    fn unit_spherical_matches_axes() {
        assert!(is_close(unit_spherical(0.0, 0.0), Vec3A::Z, 1.0e-12));
        assert!(is_close(unit_spherical(0.5 * PI, 0.0), Vec3A::X, 1.0e-12));
        assert!(is_close(
            unit_spherical(0.5 * PI, 0.5 * PI),
            Vec3A::Y,
            1.0e-12
        ));
    }

    #[test]
    fn tan_is_sine_over_cosine() {
        for x in [-1.2f32, -0.3, 0.0, 0.25 * PI, 1.0] {
            assert!((tan(x) - sin(x) / cos(x)).abs() <= 1.0e-6 * tan(x).abs().max(1.0));
        }
    }

    #[test]
    fn unit_sphere_has_unique_unit_vectors() {
        let s = unit_sphere();
        // An octahedron with every edge split in 16 has 4 * 16^2 + 2 vertices.
        assert_eq!(s.len(), 1026);
        assert!(s.iter().all(|v| (v.length() - 1.0).abs() < 1.0e-5));
    }

    #[test]
    fn component_index_ties_prefer_y_like_jolt() {
        assert_eq!(highest_component_index(Vec3A::new(1.0, 1.0, 0.0)), 1);
        assert_eq!(highest_component_index(Vec3A::new(2.0, 1.0, 0.0)), 0);
        assert_eq!(highest_component_index(Vec3A::new(1.0, 1.0, 3.0)), 2);
        assert_eq!(lowest_component_index(Vec3A::new(1.0, 1.0, 3.0)), 1);
    }

    #[test]
    fn static_array_push_pop_resize() {
        let mut a = StaticArray::<u32, 4>::new();
        a.push(1);
        a.push(2);
        assert_eq!(&*a, &[1, 2]);
        assert_eq!(a.pop(), Some(2));
        a.resize(3);
        assert_eq!(&*a, &[1, 0, 0]);
    }
}

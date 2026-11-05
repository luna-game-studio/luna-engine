//! Support-function objects that GJK and EPA operate on.

use crate::geometry::{AABox, Sphere};
use crate::math::{Affine3A, Vec3A};

/// A convex object described by its support function: the furthest point in a direction.
pub trait ConvexObject {
    /// Furthest point of the object in `direction` (which need not be normalized and may be zero).
    fn support(&self, direction: Vec3A) -> Vec3A;
}

impl<T: ConvexObject + ?Sized> ConvexObject for &T {
    #[inline]
    fn support(&self, direction: Vec3A) -> Vec3A {
        (**self).support(direction)
    }
}

impl ConvexObject for AABox {
    #[inline]
    fn support(&self, direction: Vec3A) -> Vec3A {
        AABox::support(self, direction)
    }
}

impl ConvexObject for Sphere {
    #[inline]
    fn support(&self, direction: Vec3A) -> Vec3A {
        Sphere::support(self, direction)
    }
}

/// A convex object placed with a rotation + translation (uniform scale at most).
#[derive(Clone, Copy, Debug)]
pub struct TransformedConvexObject<'a, T: ?Sized> {
    pub transform: Affine3A,
    pub object: &'a T,
}

impl<'a, T: ConvexObject + ?Sized> TransformedConvexObject<'a, T> {
    pub fn new(transform: Affine3A, object: &'a T) -> Self {
        Self { transform, object }
    }
}

impl<T: ConvexObject + ?Sized> ConvexObject for TransformedConvexObject<'_, T> {
    #[inline]
    fn support(&self, direction: Vec3A) -> Vec3A {
        let local_dir = self.transform.matrix3.transpose().mul_vec3a(direction);
        self.transform
            .transform_point3a(self.object.support(local_dir))
    }
}

/// Inflates a convex object by a radius (Minkowski sum with a sphere).
#[derive(Clone, Copy, Debug)]
pub struct AddConvexRadius<'a, T: ?Sized> {
    pub object: &'a T,
    pub radius: f32,
}

impl<'a, T: ConvexObject + ?Sized> AddConvexRadius<'a, T> {
    pub fn new(object: &'a T, radius: f32) -> Self {
        Self { object, radius }
    }
}

impl<T: ConvexObject + ?Sized> ConvexObject for AddConvexRadius<'_, T> {
    #[inline]
    fn support(&self, direction: Vec3A) -> Vec3A {
        let length = direction.length();
        let p = self.object.support(direction);
        if length > 0.0 {
            p + (self.radius / length) * direction
        } else {
            p
        }
    }
}

/// The Minkowski difference A - B.
#[derive(Clone, Copy, Debug)]
pub struct MinkowskiDifference<'a, A: ?Sized, B: ?Sized> {
    pub a: &'a A,
    pub b: &'a B,
}

impl<'a, A: ConvexObject + ?Sized, B: ConvexObject + ?Sized> MinkowskiDifference<'a, A, B> {
    pub fn new(a: &'a A, b: &'a B) -> Self {
        Self { a, b }
    }
}

impl<A: ConvexObject + ?Sized, B: ConvexObject + ?Sized> ConvexObject
    for MinkowskiDifference<'_, A, B>
{
    #[inline]
    fn support(&self, direction: Vec3A) -> Vec3A {
        self.a.support(direction) - self.b.support(-direction)
    }
}

/// A single point.
#[derive(Clone, Copy, Debug)]
pub struct PointConvexSupport {
    pub point: Vec3A,
}

impl ConvexObject for PointConvexSupport {
    #[inline]
    fn support(&self, _direction: Vec3A) -> Vec3A {
        self.point
    }
}

/// A triangle.
#[derive(Clone, Copy, Debug)]
pub struct TriangleConvexSupport {
    pub v1: Vec3A,
    pub v2: Vec3A,
    pub v3: Vec3A,
}

impl TriangleConvexSupport {
    pub fn new(v1: Vec3A, v2: Vec3A, v3: Vec3A) -> Self {
        Self { v1, v2, v3 }
    }
}

impl ConvexObject for TriangleConvexSupport {
    #[inline]
    fn support(&self, direction: Vec3A) -> Vec3A {
        let d1 = self.v1.dot(direction);
        let d2 = self.v2.dot(direction);
        let d3 = self.v3.dot(direction);
        if d1 > d2 {
            if d1 > d3 { self.v1 } else { self.v3 }
        } else if d2 > d3 {
            self.v2
        } else {
            self.v3
        }
    }
}

/// A convex polygon (or any point cloud) given by its vertices.
#[derive(Clone, Copy, Debug)]
pub struct PolygonConvexSupport<'a> {
    pub vertices: &'a [Vec3A],
}

impl ConvexObject for PolygonConvexSupport<'_> {
    #[inline]
    fn support(&self, direction: Vec3A) -> Vec3A {
        let mut best = self.vertices[0];
        let mut best_dot = best.dot(direction);
        for &v in &self.vertices[1..] {
            let d = v.dot(direction);
            if d > best_dot {
                best_dot = d;
                best = v;
            }
        }
        best
    }
}

use crate::math::Vec2;

/// Axis aligned 2D ellipse with radius `a` along X and `b` along Y.
#[derive(Clone, Copy, Debug)]
pub struct Ellipse {
    a: f32,
    b: f32,
}

impl Ellipse {
    pub fn new(a: f32, b: f32) -> Self {
        debug_assert!(a > 0.0 && b > 0.0);
        Self { a, b }
    }

    pub fn is_inside(&self, p: Vec2) -> bool {
        (p.x / self.a).powi(2) + (p.y / self.b).powi(2) <= 1.0
    }

    /// Closest point on the ellipse to `p`, which must lie outside it (Newton iteration, as in
    /// van den Bergen's "Rotation Joint Limits in Quaternion Space").
    pub fn closest_point(&self, p: Vec2) -> Vec2 {
        let a_sq = self.a * self.a;
        let b_sq = self.b * self.b;
        let mut t = 0.0f32;
        loop {
            let ta = t + a_sq;
            let tb = t + b_sq;
            let gt = (self.a * p.x / ta).powi(2) + (self.b * p.y / tb).powi(2) - 1.0;
            if gt.abs() < 1.0e-6 {
                return Vec2::new(a_sq * p.x / ta, b_sq * p.y / tb);
            }
            let gt_accent =
                -2.0 * (a_sq * p.x * p.x / (ta * ta * ta) + b_sq * p.y * p.y / (tb * tb * tb));
            t -= gt / gt_accent;
        }
    }

    /// Outward normal at `p` on the ellipse (not normalized).
    pub fn normal(&self, p: Vec2) -> Vec2 {
        Vec2::new(p.x / (self.a * self.a), p.y / (self.b * self.b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn point_inside_and_outside() {
        let e = Ellipse::new(1.0, 2.0);
        assert!(e.is_inside(Vec2::new(0.1, 0.1)));
        assert!(!e.is_inside(Vec2::new(2.0, 0.0)));
    }

    #[test]
    fn closest_point_on_axes_and_diagonal() {
        let e = Ellipse::new(1.0, 2.0);
        assert_eq!(e.closest_point(Vec2::new(2.0, 0.0)), Vec2::new(1.0, 0.0));
        assert_eq!(e.closest_point(Vec2::new(-2.0, 0.0)), Vec2::new(-1.0, 0.0));
        assert_eq!(e.closest_point(Vec2::new(0.0, 4.0)), Vec2::new(0.0, 2.0));
        assert_eq!(e.closest_point(Vec2::new(0.0, -4.0)), Vec2::new(0.0, -2.0));

        let circle = Ellipse::new(2.0, 2.0);
        let c = circle.closest_point(Vec2::new(4.0, 4.0));
        assert!((c - Vec2::splat(2.0f32.sqrt())).length_squared() < 1.0e-12);
    }
}

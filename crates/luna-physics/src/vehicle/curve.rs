//! A piecewise linear curve (torque curves, tire friction curves).

/// A point on a [`LinearCurve`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CurvePoint {
    pub x: f32,
    pub y: f32,
}

/// Points sorted by ascending x, joined by straight lines; flat before the first and after the
/// last point.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinearCurve {
    pub points: Vec<CurvePoint>,
}

impl LinearCurve {
    /// A curve through `(x, y)` points given in ascending x.
    pub fn new(points: &[(f32, f32)]) -> Self {
        Self {
            points: points.iter().map(|&(x, y)| CurvePoint { x, y }).collect(),
        }
    }

    /// Adds a point; points must come in ascending x, or call [`Self::sort`] afterwards.
    pub fn add_point(&mut self, x: f32, y: f32) {
        self.points.push(CurvePoint { x, y });
    }

    /// Sorts the points by ascending x.
    pub fn sort(&mut self) {
        self.points.sort_by(|a, b| a.x.total_cmp(&b.x));
    }

    pub fn min_x(&self) -> f32 {
        self.points.first().map_or(0.0, |p| p.x)
    }

    pub fn max_x(&self) -> f32 {
        self.points.last().map_or(0.0, |p| p.x)
    }

    /// The interpolated y at `x` (0 for an empty curve).
    pub fn value(&self, x: f32) -> f32 {
        let Some(first) = self.points.first() else {
            return 0.0;
        };
        let i2 = self.points.partition_point(|p| p.x < x);
        if i2 == 0 {
            return first.y;
        }
        let Some(p2) = self.points.get(i2) else {
            return self.points[i2 - 1].y;
        };
        let p1 = self.points[i2 - 1];
        p1.y + (x - p1.x) * (p2.y - p1.y) / (p2.x - p1.x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::assert_approx;

    #[test]
    fn an_empty_curve_is_zero() {
        assert_eq!(LinearCurve::default().value(1.0), 0.0);
    }

    #[test]
    fn a_one_point_curve_is_constant() {
        let mut curve = LinearCurve::default();
        curve.add_point(1.0, 20.0);
        for x in [0.9, 1.0, 1.1] {
            assert_eq!(curve.value(x), 20.0);
        }
    }

    #[test]
    fn a_two_point_curve_interpolates_after_sorting() {
        let mut curve = LinearCurve::default();
        curve.add_point(-1.0, 40.0);
        curve.add_point(-3.0, 20.0);
        curve.sort();
        for (x, y) in [
            (-3.1, 20.0),
            (-3.0, 20.0),
            (-2.0, 30.0),
            (-1.0, 40.0),
            (-0.9, 40.0),
        ] {
            assert_approx(curve.value(x), y, 1.0e-5);
        }
    }

    #[test]
    fn a_three_point_curve_interpolates_between_neighbours() {
        let mut curve = LinearCurve::default();
        curve.add_point(1.0, 20.0);
        curve.add_point(5.0, 60.0);
        curve.add_point(3.0, 40.0);
        curve.sort();
        for (x, y) in [
            (0.9, 20.0),
            (1.0, 20.0),
            (2.0, 30.0),
            (3.0, 40.0),
            (4.0, 50.0),
            (5.0, 60.0),
            (5.1, 60.0),
        ] {
            assert_approx(curve.value(x), y, 1.0e-5);
        }
    }
}

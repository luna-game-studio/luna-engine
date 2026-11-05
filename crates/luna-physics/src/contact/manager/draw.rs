//! Drawing the contact constraints of the last step.

use super::ContactConstraintManager;
use crate::body::BodyManager;
use crate::debug::{Color, DebugRenderer};
use crate::math::{RVec3, to_rvec3};

impl ContactConstraintManager {
    /// For every contact constraint: its points on body 1 (cyan) and body 2 (purple), larger
    /// when they carried an impulse, the manifold outline in `manifold_color`, and at the first
    /// point the normal (red) and the friction tangents (green, blue).
    pub(crate) fn draw(
        &self,
        bodies: &BodyManager,
        r: &mut dyn DebugRenderer,
        manifold_color: Color,
    ) {
        let manifolds = &self.read_cache().manifolds;
        for c in &self.constraints {
            let n = c.num_points;
            let Some(m) = manifolds.get(c.cached_manifold as usize) else {
                continue;
            };
            let (Some(b1), Some(b2)) = (bodies.get(c.id1), bodies.get(c.id2)) else {
                continue;
            };
            if n == 0 {
                continue;
            }
            let (t1, t2) = (b1.center_of_mass_transform(), b2.center_of_mass_transform());
            let on1 = |i: usize| -> RVec3 { to_rvec3(t1.transform_point3a(m.points[i].position1)) };
            let no_lambda = c.friction1.total_lambda() == 0.0
                && c.friction2.total_lambda() == 0.0
                && c.angular_friction.total_lambda() == 0.0;
            let mut prev = on1(n - 1);
            for i in 0..n {
                let radius = if no_lambda && c.points[i].non_penetration.total_lambda() == 0.0 {
                    0.1
                } else {
                    0.2
                };
                let next = on1(i);
                r.draw_marker(next, Color::CYAN, radius);
                let p2 = to_rvec3(t2.transform_point3a(m.points[i].position2));
                r.draw_marker(p2, Color::PURPLE, radius);
                r.draw_arrow(prev, next, manifold_color, 0.05);
                prev = next;
            }
            let wp = on1(0);
            r.draw_arrow(wp, wp + to_rvec3(c.normal), Color::RED, 0.05);
            r.draw_line(wp, wp + to_rvec3(c.tangent1), Color::GREEN);
            r.draw_line(wp, wp + to_rvec3(c.tangent2), Color::BLUE);
        }
    }
}

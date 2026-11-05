use crate::geometry::AABox;
use crate::math::{Affine3A, Vec3A};

/// Box with half extents placed by a rotation + translation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrientedBox {
    /// Places the local axis aligned box `[-half_extents, half_extents]` in world space.
    pub orientation: Affine3A,
    pub half_extents: Vec3A,
}

impl OrientedBox {
    pub fn new(orientation: Affine3A, half_extents: Vec3A) -> Self {
        Self {
            orientation,
            half_extents,
        }
    }

    /// `aabox` placed by `orientation` (rotation + translation only).
    pub fn from_aabox(orientation: &Affine3A, aabox: &AABox) -> Self {
        let mut o = *orientation;
        o.translation = orientation.transform_point3a(aabox.center());
        Self::new(o, aabox.extent())
    }

    /// Separating axis test against an axis aligned box.
    pub fn overlaps_aabox(&self, b: &AABox, epsilon: f32) -> bool {
        // B in the frame of the box center (no inversion needed since A is axis aligned).
        let mut rot = self.orientation;
        rot.translation -= b.center();
        separating_axis_overlap(&rot, b.extent(), self.half_extents, epsilon)
    }

    /// Separating axis test against another oriented box.
    pub fn overlaps(&self, other: &OrientedBox, epsilon: f32) -> bool {
        let rot = self.orientation.inverse() * other.orientation;
        separating_axis_overlap(&rot, self.half_extents, other.half_extents, epsilon)
    }
}

/// 15 axis SAT for box A (axis aligned at the origin) vs box B placed by `rot` in A's frame
/// (Ericson, Real-Time Collision Detection 4.4.1). `epsilon` guards near-parallel edges.
fn separating_axis_overlap(rot: &Affine3A, a: Vec3A, b: Vec3A, epsilon: f32) -> bool {
    let r = |i: usize, j: usize| rot.matrix3.col(j)[i];
    let abs_r = |i: usize, j: usize| r(i, j).abs() + epsilon;
    let t = rot.translation;

    // A's face axes.
    for i in 0..3 {
        let rb = b[0] * abs_r(i, 0) + b[1] * abs_r(i, 1) + b[2] * abs_r(i, 2);
        if t[i].abs() > a[i] + rb {
            return false;
        }
    }

    // B's face axes.
    for j in 0..3 {
        let ra = a[0] * abs_r(0, j) + a[1] * abs_r(1, j) + a[2] * abs_r(2, j);
        let proj = t[0] * r(0, j) + t[1] * r(1, j) + t[2] * r(2, j);
        if proj.abs() > ra + b[j] {
            return false;
        }
    }

    // Edge cross products A_i x B_j.
    for i in 0..3 {
        let (i1, i2) = ((i + 1) % 3, (i + 2) % 3);
        for j in 0..3 {
            let (j1, j2) = ((j + 1) % 3, (j + 2) % 3);
            let ra = a[i1] * abs_r(i2, j) + a[i2] * abs_r(i1, j);
            let rb = b[j1] * abs_r(i, j2) + b[j2] * abs_r(i, j1);
            if (t[i2] * r(i1, j) - t[i1] * r(i2, j)).abs() > ra + rb {
                return false;
            }
        }
    }

    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{PI, Quat};

    #[test]
    fn rotated_box_overlaps_only_when_corner_reaches() {
        let aabox = AABox::new(Vec3A::splat(-1.0), Vec3A::ONE);
        let rot = Quat::from_rotation_z(0.25 * PI);
        let place = |x: f32| {
            OrientedBox::new(
                Affine3A::from_rotation_translation(rot, glam::Vec3::new(x, 0.0, 0.0)),
                Vec3A::ONE,
            )
        };
        // The rotated unit box reaches sqrt(2) along X.
        assert!(place(2.4).overlaps_aabox(&aabox, 1.0e-6));
        assert!(!place(2.5).overlaps_aabox(&aabox, 1.0e-6));

        let other = OrientedBox::new(Affine3A::IDENTITY, Vec3A::ONE);
        assert!(place(2.4).overlaps(&other, 1.0e-6));
        assert!(!place(2.5).overlaps(&other, 1.0e-6));
    }

    #[test]
    fn edge_edge_axis_separates_crossed_boxes() {
        // Two long thin boxes crossing diagonally above each other only separate on an edge-edge axis.
        let a = OrientedBox::new(
            Affine3A::from_rotation_translation(Quat::from_rotation_y(0.25 * PI), glam::Vec3::ZERO),
            Vec3A::new(5.0, 0.1, 0.1),
        );
        let b = |y: f32| {
            OrientedBox::new(
                Affine3A::from_rotation_translation(
                    Quat::from_rotation_y(-0.25 * PI),
                    glam::Vec3::new(0.0, y, 0.0),
                ),
                Vec3A::new(5.0, 0.1, 0.1),
            )
        };
        assert!(a.overlaps(&b(0.19), 1.0e-6));
        assert!(!a.overlaps(&b(0.21), 1.0e-6));
    }
}

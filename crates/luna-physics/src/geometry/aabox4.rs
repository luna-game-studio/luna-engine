//! Four axis aligned boxes in SoA form (one `Vec4` per axis and side), tested together.
//! Bounding volume trees (broadphase, mesh, height field) use them for their child boxes.

// `Vec4` comparisons give a `BVec4` when glam runs without SIMD.
#[cfg(feature = "cross-platform-deterministic")]
use glam::BVec4 as BVec4A;
#[cfg(not(feature = "cross-platform-deterministic"))]
use glam::BVec4A;

use crate::geometry::ray::RayInvDirection;
use crate::geometry::{AABox, OrientedBox};
use crate::math::{Vec3A, Vec4};

/// Bounds of 4 boxes; a box with min > max on any axis is invalid and never hit.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bounds4 {
    pub min_x: Vec4,
    pub min_y: Vec4,
    pub min_z: Vec4,
    pub max_x: Vec4,
    pub max_y: Vec4,
    pub max_z: Vec4,
}

impl Bounds4 {
    /// Bit i set when child i overlaps `b`.
    pub(crate) fn overlaps_box(&self, b: &AABox) -> u32 {
        let s = Vec4::splat;
        let no = s(b.min.x).cmpgt(self.max_x)
            | self.min_x.cmpgt(s(b.max.x))
            | s(b.min.y).cmpgt(self.max_y)
            | self.min_y.cmpgt(s(b.max.y))
            | s(b.min.z).cmpgt(self.max_z)
            | self.min_z.cmpgt(s(b.max.z));
        !no.bitmask() & 0xf
    }

    pub(crate) fn contains_point(&self, p: Vec3A) -> u32 {
        let s = Vec4::splat;
        let inside = s(p.x).cmpge(self.min_x)
            & s(p.x).cmple(self.max_x)
            & s(p.y).cmpge(self.min_y)
            & s(p.y).cmple(self.max_y)
            & s(p.z).cmpge(self.min_z)
            & s(p.z).cmple(self.max_z);
        inside.bitmask()
    }

    pub(crate) fn overlaps_sphere(&self, center: Vec3A, radius_sq: f32) -> u32 {
        let s = Vec4::splat;
        // Empty slots clamp to a point 1e15 away, so they never pass.
        let d = |c: f32, min: Vec4, max: Vec4| s(c).max(min).min(max) - s(c);
        let (dx, dy, dz) = (
            d(center.x, self.min_x, self.max_x),
            d(center.y, self.min_y, self.max_y),
            d(center.z, self.min_z, self.max_z),
        );
        (dx * dx + dy * dy + dz * dz).cmple(s(radius_sq)).bitmask()
    }

    /// Separating axis test of the oriented box against the 4 children (Ericson 4.4.1 with the
    /// axis aligned boxes as A, so the oriented box needs no inversion).
    pub(crate) fn overlaps_oriented_box(&self, obox: &OrientedBox) -> u32 {
        const EPSILON: f32 = 1.0e-6;
        let s = Vec4::splat;
        let m = &obox.orientation.matrix3;
        // r(i, j): component i of axis j of the oriented box.
        let r = |i: usize, j: usize| m.col(j)[i];
        let abs_r = |i: usize, j: usize| r(i, j).abs() + EPSILON;
        let tr = obox.orientation.translation;
        let t = [
            s(tr.x) - (self.min_x + self.max_x) * 0.5,
            s(tr.y) - (self.min_y + self.max_y) * 0.5,
            s(tr.z) - (self.min_z + self.max_z) * 0.5,
        ];
        let a = [
            (self.max_x - self.min_x) * 0.5,
            (self.max_y - self.min_y) * 0.5,
            (self.max_z - self.min_z) * 0.5,
        ];
        let b = obox.half_extents;
        let mut ok = 0xf;
        let mut test = |proj: Vec4, ra: Vec4, rb: Vec4| ok &= proj.abs().cmple(ra + rb).bitmask();
        for i in 0..3 {
            let rb = b.x * abs_r(i, 0) + b.y * abs_r(i, 1) + b.z * abs_r(i, 2);
            test(t[i], a[i], s(rb));
        }
        for j in 0..3 {
            let ra = a[0] * abs_r(0, j) + a[1] * abs_r(1, j) + a[2] * abs_r(2, j);
            test(
                t[0] * r(0, j) + t[1] * r(1, j) + t[2] * r(2, j),
                ra,
                s(b[j]),
            );
        }
        // Cross products A_i x B_j.
        for i in 0..3 {
            let (i1, i2) = ((i + 1) % 3, (i + 2) % 3);
            for j in 0..3 {
                let (j1, j2) = ((j + 1) % 3, (j + 2) % 3);
                let ra = a[i1] * abs_r(i2, j) + a[i2] * abs_r(i1, j);
                let rb = b[j1] * abs_r(i, j2) + b[j2] * abs_r(i, j1);
                test(t[i2] * r(i1, j) - t[i1] * r(i2, j), ra, s(rb));
            }
        }
        ok
    }

    /// Entry fraction per child, `f32::MAX` on a miss (including empty slots).
    pub(crate) fn ray_fractions(&self, origin: Vec3A, inv: &RayInvDirection) -> Vec4 {
        let s = Vec4::splat;
        let axis = |min: Vec4, max: Vec4, o: f32, inv_d: f32, parallel: bool| {
            if parallel {
                // Parallel to this slab: hit only when the origin lies between the planes.
                let outside = s(o).cmplt(min) | s(o).cmpgt(max);
                (s(-f32::MAX), s(f32::MAX), outside)
            } else {
                let t1 = (min - s(o)) * s(inv_d);
                let t2 = (max - s(o)) * s(inv_d);
                (t1.min(t2), t1.max(t2), BVec4A::splat(false))
            }
        };
        let (n0, x0, o0) = axis(
            self.min_x,
            self.max_x,
            origin.x,
            inv.inv_direction.x,
            inv.is_parallel.test(0),
        );
        let (n1, x1, o1) = axis(
            self.min_y,
            self.max_y,
            origin.y,
            inv.inv_direction.y,
            inv.is_parallel.test(1),
        );
        let (n2, x2, o2) = axis(
            self.min_z,
            self.max_z,
            origin.z,
            inv.inv_direction.z,
            inv.is_parallel.test(2),
        );
        let t_min = n0.max(n1).max(n2);
        let t_max = x0.min(x1).min(x2);
        let invalid = self.min_x.cmpgt(self.max_x)
            | self.min_y.cmpgt(self.max_y)
            | self.min_z.cmpgt(self.max_z);
        let miss = t_min.cmpgt(t_max) | t_max.cmplt(s(0.0)) | invalid | o0 | o1 | o2;
        Vec4::select(miss, s(f32::MAX), t_min)
    }

    pub(crate) fn enlarged(&self, e: Vec3A) -> Bounds4 {
        let s = Vec4::splat;
        Bounds4 {
            min_x: self.min_x - s(e.x),
            min_y: self.min_y - s(e.y),
            min_z: self.min_z - s(e.z),
            max_x: self.max_x + s(e.x),
            max_y: self.max_y + s(e.y),
            max_z: self.max_z + s(e.z),
        }
    }

    /// The boxes scaled around the origin (negative scales swap min and max).
    pub(crate) fn scaled(&self, scale: Vec3A) -> Bounds4 {
        let s = Vec4::splat;
        let (ax, bx) = (self.min_x * s(scale.x), self.max_x * s(scale.x));
        let (ay, by) = (self.min_y * s(scale.y), self.max_y * s(scale.y));
        let (az, bz) = (self.min_z * s(scale.z), self.max_z * s(scale.z));
        Bounds4 {
            min_x: ax.min(bx),
            min_y: ay.min(by),
            min_z: az.min(bz),
            max_x: ax.max(bx),
            max_y: ay.max(by),
            max_z: az.max(bz),
        }
    }

    /// Squared distance from `p` to each box (0 inside).
    pub(crate) fn distance_sq_to_point(&self, p: Vec3A) -> Vec4 {
        let s = Vec4::splat;
        let d = |c: f32, min: Vec4, max: Vec4| s(c).max(min).min(max) - s(c);
        let (dx, dy, dz) = (
            d(p.x, self.min_x, self.max_x),
            d(p.y, self.min_y, self.max_y),
            d(p.z, self.min_z, self.max_z),
        );
        dx * dx + dy * dy + dz * dz
    }

    /// Bit i set when box i has min > max on some axis.
    pub(crate) fn invalid_mask(&self) -> u32 {
        (self.min_x.cmpgt(self.max_x) | self.min_y.cmpgt(self.max_y) | self.min_z.cmpgt(self.max_z))
            .bitmask()
    }
}

/// 0 for the boxes whose bit is set in `mask`, `f32::MAX` for the others.
pub(crate) fn mask_to_distances(mask: u32) -> Vec4 {
    Vec4::select(
        BVec4A::new(mask & 1 != 0, mask & 2 != 0, mask & 4 != 0, mask & 8 != 0),
        Vec4::ZERO,
        Vec4::splat(f32::MAX),
    )
}

/// The children with a distance below `early_out`, farthest first (a stack pops the closest
/// first). Equal distances keep their order. Returns `(child, distance)` pairs and their count.
pub(crate) fn sort_reverse(distances: Vec4, early_out: f32) -> ([(u32, f32); 4], usize) {
    let mut out = [(0, 0.0); 4];
    let mut n = 0;
    for (i, d) in distances.to_array().into_iter().enumerate() {
        if d < early_out {
            out[n] = (i as u32, d);
            n += 1;
        }
    }
    out[..n].sort_by(|a, b| b.1.total_cmp(&a.1));
    (out, n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn children_below_the_early_out_come_farthest_first() {
        let (out, n) = sort_reverse(Vec4::new(0.5, f32::MAX, 0.1, 0.3), 0.4);
        assert_eq!(&out[..n], &[(3, 0.3), (2, 0.1)]);
        let (out, n) = sort_reverse(mask_to_distances(0b1011), f32::MAX);
        assert_eq!(&out[..n], &[(0, 0.0), (1, 0.0), (3, 0.0)]);
    }

    #[test]
    fn negative_scale_keeps_boxes_valid() {
        let b = Bounds4 {
            min_x: Vec4::splat(1.0),
            min_y: Vec4::splat(2.0),
            min_z: Vec4::splat(3.0),
            max_x: Vec4::splat(4.0),
            max_y: Vec4::splat(5.0),
            max_z: Vec4::splat(6.0),
        }
        .scaled(Vec3A::new(-1.0, 2.0, 1.0));
        assert_eq!(b.min_x, Vec4::splat(-4.0));
        assert_eq!(b.max_x, Vec4::splat(-1.0));
        assert_eq!(b.max_y, Vec4::splat(10.0));
        assert_eq!(b.invalid_mask(), 0);
        assert_eq!(
            b.distance_sq_to_point(Vec3A::new(-2.0, 4.0, 2.0)),
            Vec4::splat(1.0)
        );
    }
}

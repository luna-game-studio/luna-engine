//! Polygon clipping (Sutherland–Hodgman) used to build contact manifolds.

use crate::geometry::AABox;
use crate::math::{StaticArray, Vec3A};

/// Clips `polygon` against the plane through `plane_origin`; the side `plane_normal` points to is kept.
/// `plane_normal` need not be normalized. `out` must be empty.
pub fn clip_poly_vs_plane<const N: usize>(
    polygon: &[Vec3A],
    plane_origin: Vec3A,
    plane_normal: Vec3A,
    out: &mut StaticArray<Vec3A, N>,
) {
    debug_assert!(polygon.len() >= 2);
    debug_assert!(out.is_empty());

    let mut e1 = polygon[polygon.len() - 1];
    let mut prev_num = (plane_origin - e1).dot(plane_normal);
    let mut prev_inside = prev_num < 0.0;
    for &e2 in polygon {
        let num = (plane_origin - e2).dot(plane_normal);
        let mut cur_inside = num < 0.0;
        if cur_inside != prev_inside {
            let e12 = e2 - e1;
            let denom = e12.dot(plane_normal);
            if denom != 0.0 {
                out.push(e1 + (prev_num / denom) * e12);
            } else {
                // Edge parallel to the plane: keep the previous side.
                cur_inside = prev_inside;
            }
        }
        if cur_inside {
            out.push(e2);
        }
        prev_num = num;
        prev_inside = cur_inside;
        e1 = e2;
    }
}

/// Clips `polygon` against the convex `clipping_polygon` (both counter clockwise around `clipping_normal`).
pub fn clip_poly_vs_poly<const N: usize>(
    polygon: &[Vec3A],
    clipping_polygon: &[Vec3A],
    clipping_normal: Vec3A,
    out: &mut StaticArray<Vec3A, N>,
) {
    debug_assert!(polygon.len() >= 2);
    debug_assert!(clipping_polygon.len() >= 3);

    let mut tmp = [
        StaticArray::<Vec3A, N>::new(),
        StaticArray::<Vec3A, N>::new(),
    ];
    let n = clipping_polygon.len();
    for i in 0..n {
        let clip_e1 = clipping_polygon[i];
        let clip_e2 = clipping_polygon[(i + 1) % n];
        // Points into the clipping polygon.
        let clip_normal = clipping_normal.cross(clip_e2 - clip_e1);

        let src = if i == 0 {
            StaticArray::from_iter(polygon.iter().copied())
        } else {
            tmp[(i - 1) & 1]
        };
        let tgt = if i == n - 1 {
            &mut *out
        } else {
            &mut tmp[i & 1]
        };
        tgt.clear();
        clip_poly_vs_plane(&src, clip_e1, clip_normal, tgt);
        if tgt.len() < 3 {
            out.clear();
            return;
        }
    }
}

/// Clips `polygon` against the edge `edge_v1`-`edge_v2` projected onto the polygon along
/// `clipping_edge_normal`; the half space in the direction of that normal is cut away and new
/// points are clamped to the edge's extent.
pub fn clip_poly_vs_edge<const N: usize>(
    polygon: &[Vec3A],
    edge_v1: Vec3A,
    edge_v2: Vec3A,
    clipping_edge_normal: Vec3A,
    out: &mut StaticArray<Vec3A, N>,
) {
    debug_assert!(polygon.len() >= 3);
    debug_assert!(out.is_empty());

    let edge = edge_v2 - edge_v1;
    let edge_normal = clipping_edge_normal.cross(edge);

    // Project the edge onto the polygon's plane.
    let polygon_normal = (polygon[2] - polygon[0]).cross(polygon[1] - polygon[0]);
    let len_sq = polygon_normal.length_squared();
    let v1 = edge_v1 + polygon_normal.dot(polygon[0] - edge_v1) * polygon_normal / len_sq;
    let v2 = edge_v2 + polygon_normal.dot(polygon[0] - edge_v2) * polygon_normal / len_sq;
    let v12 = v2 - v1;
    let v12_len_sq = v12.length_squared();

    let mut e1 = polygon[polygon.len() - 1];
    let mut prev_num = (edge_v1 - e1).dot(edge_normal);
    let mut prev_inside = prev_num < 0.0;
    for &e2 in polygon {
        let num = (edge_v1 - e2).dot(edge_normal);
        let cur_inside = num < 0.0;
        if cur_inside != prev_inside {
            let e12 = e2 - e1;
            let denom = e12.dot(edge_normal);
            let clipped = if denom != 0.0 {
                e1 + (prev_num / denom) * e12
            } else {
                e1
            };
            let projection = (clipped - v1).dot(v12);
            out.push(if projection < 0.0 {
                v1
            } else if projection > v12_len_sq {
                v2
            } else {
                clipped
            });
        }
        prev_num = num;
        prev_inside = cur_inside;
        e1 = e2;
    }
}

/// Keeps the part of `polygon` inside `aabox`.
pub fn clip_poly_vs_aabox<const N: usize>(
    polygon: &[Vec3A],
    aabox: &AABox,
    out: &mut StaticArray<Vec3A, N>,
) {
    debug_assert!(polygon.len() >= 2);
    let mut current = StaticArray::<Vec3A, N>::from_iter(polygon.iter().copied());
    for coord in 0..3 {
        for side in 0..2 {
            let mut origin = Vec3A::ZERO;
            let mut normal = Vec3A::ZERO;
            if side == 0 {
                normal[coord] = 1.0;
                origin[coord] = aabox.min[coord];
            } else {
                normal[coord] = -1.0;
                origin[coord] = aabox.max[coord];
            }
            let mut tgt = StaticArray::<Vec3A, N>::new();
            clip_poly_vs_plane(&current, origin, normal, &mut tgt);
            if tgt.len() < 3 {
                out.clear();
                return;
            }
            current = tgt;
        }
    }
    *out = current;
}

#[cfg(test)]
mod tests {
    use super::*;

    type Poly = StaticArray<Vec3A, 16>;

    fn square(half: f32, offset: Vec3A) -> Poly {
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .into_iter()
            .map(|(x, y)| Vec3A::new(x * half, y * half, 0.0) + offset)
            .collect()
    }

    fn area(p: &[Vec3A]) -> f32 {
        let mut n = Vec3A::ZERO;
        for i in 0..p.len() {
            n += p[i].cross(p[(i + 1) % p.len()]);
        }
        0.5 * n.length()
    }

    #[test]
    fn plane_clip_keeps_the_side_the_normal_points_to() {
        let mut out = Poly::new();
        clip_poly_vs_plane(&square(1.0, Vec3A::ZERO), Vec3A::ZERO, Vec3A::X, &mut out);
        assert_eq!(out.len(), 4);
        assert!(out.iter().all(|p| p.x >= 0.0));
        assert!((area(&out) - 2.0).abs() < 1.0e-6);
    }

    #[test]
    fn overlapping_squares_clip_to_their_intersection() {
        let mut out = Poly::new();
        clip_poly_vs_poly(
            &square(1.0, Vec3A::ZERO),
            &square(1.0, Vec3A::new(1.0, 1.0, 0.0)),
            Vec3A::Z,
            &mut out,
        );
        assert!((area(&out) - 1.0).abs() < 1.0e-6);

        out.clear();
        clip_poly_vs_poly(
            &square(1.0, Vec3A::ZERO),
            &square(1.0, Vec3A::new(3.0, 0.0, 0.0)),
            Vec3A::Z,
            &mut out,
        );
        assert!(out.is_empty());
    }

    #[test]
    fn box_clip_cuts_polygon_to_box() {
        let mut out = Poly::new();
        let b = AABox::new(Vec3A::new(0.0, 0.0, -1.0), Vec3A::new(2.0, 2.0, 1.0));
        clip_poly_vs_aabox(&square(1.0, Vec3A::ZERO), &b, &mut out);
        assert!((area(&out) - 1.0).abs() < 1.0e-6);
    }

    #[test]
    fn edge_clip_clamps_points_to_the_edge() {
        let mut out = Poly::new();
        // Edge along X at y = 0, cut away +y side; edge shorter than the square.
        clip_poly_vs_edge(
            &square(1.0, Vec3A::ZERO),
            Vec3A::new(-0.5, 0.0, 1.0),
            Vec3A::new(0.5, 0.0, 1.0),
            Vec3A::Z,
            &mut out,
        );
        assert_eq!(out.len(), 2);
        assert!(
            out.iter()
                .all(|p| p.x.abs() <= 0.5 + 1.0e-6 && p.y.abs() < 1.0e-6)
        );
    }
}

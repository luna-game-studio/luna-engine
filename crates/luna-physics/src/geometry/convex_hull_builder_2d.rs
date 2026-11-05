//! Quickhull in 2D (offline processing; only the X and Y components of the positions are used).

use crate::debug::{BuilderStates, Color, DebugDrawList, DebugRenderer};
use crate::math::{Vec3A, to_rvec3};

/// How the 2D hull got created.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConvexHull2dResult {
    Success,
    /// Finished, but the requested accuracy was not reached because of the vertex limit.
    MaxVerticesReached,
}

#[derive(Clone, Debug)]
struct Edge {
    normal: Vec3A,
    center: Vec3A,
    /// Last entry is the point furthest away from the edge.
    conflict_list: Vec<usize>,
    prev: usize,
    next: usize,
    start_idx: usize,
    furthest_point_distance_sq: f32,
}

impl Edge {
    fn new(start_idx: usize) -> Self {
        Self {
            normal: Vec3A::ZERO,
            center: Vec3A::ZERO,
            conflict_list: Vec::new(),
            prev: usize::MAX,
            next: usize::MAX,
            start_idx,
            furthest_point_distance_sq: 0.0,
        }
    }

    fn is_facing(&self, p: Vec3A) -> bool {
        self.normal.dot(p - self.center) > 0.0
    }
}

/// Builds a counter clockwise 2D hull out of a point set.
pub struct ConvexHullBuilder2D<'a> {
    positions: &'a [Vec3A],
    edges: Vec<Edge>,
    first_edge: usize,
    num_edges: usize,
    /// The states recorded by `initialize_drawn`.
    draw: Option<Box<BuilderStates>>,
}

impl<'a> ConvexHullBuilder2D<'a> {
    pub fn new(positions: &'a [Vec3A]) -> Self {
        Self {
            positions,
            edges: Vec::new(),
            first_edge: usize::MAX,
            num_edges: 0,
            draw: None,
        }
    }

    /// [`initialize`](Self::initialize) that also draws every step side by side along X: each
    /// edge as an arrow in a color of its own with its normal (green) and the points in front
    /// of it in its color.
    pub fn initialize_drawn(
        &mut self,
        idx1: usize,
        idx2: usize,
        idx3: usize,
        max_vertices: usize,
        tolerance: f32,
    ) -> ((ConvexHull2dResult, Vec<usize>), DebugDrawList) {
        self.draw = Some(Box::new(BuilderStates::new(self.positions)));
        let result = self.initialize(idx1, idx2, idx3, max_vertices, tolerance);
        (result, self.draw.take().unwrap().into_list())
    }

    fn draw_state(&mut self) {
        let Some(d) = self.draw.as_deref_mut() else {
            return;
        };
        let mut e = self.first_edge;
        let mut color_idx = 0;
        loop {
            let edge = &self.edges[e];
            let color = Color::distinct(color_idx);
            color_idx += 1;
            let from = d.at(self.positions[edge.start_idx]);
            let to = d.at(self.positions[self.edges[edge.next].start_idx]);
            d.r.draw_arrow(from, to, color, 0.1);
            let center = d.at(edge.center);
            let normal = to_rvec3(edge.normal.normalize_or_zero());
            d.r.draw_arrow(center, center + normal, Color::GREEN, 0.1);
            for &idx in &edge.conflict_list {
                d.r.draw_marker(d.at(self.positions[idx]), color, 0.05);
            }
            e = edge.next;
            if e == self.first_edge {
                break;
            }
        }
        d.advance();
    }

    fn calculate_normal_and_center(&mut self, e: usize) {
        let p1 = self.positions[self.edges[e].start_idx];
        let p2 = self.positions[self.edges[self.edges[e].next].start_idx];
        let edge = p2 - p1;
        let edge_ref = &mut self.edges[e];
        edge_ref.center = 0.5 * (p1 + p2);
        // Outward normal for a counter clockwise polygon.
        edge_ref.normal = Vec3A::new(edge.y, -edge.x, 0.0);
    }

    fn assign_point_to_edge(&mut self, position_idx: usize, candidates: &[usize]) {
        let point = self.positions[position_idx];
        let mut best_edge = None;
        let mut best_dist_sq = 0.0;
        for &e in candidates {
            let edge = &self.edges[e];
            let dot = edge.normal.dot(point - edge.center);
            if dot > 0.0 {
                let dist_sq = dot * dot / edge.normal.length_squared();
                if dist_sq > best_dist_sq {
                    best_edge = Some(e);
                    best_dist_sq = dist_sq;
                }
            }
        }
        if let Some(e) = best_edge {
            let edge = &mut self.edges[e];
            if best_dist_sq > edge.furthest_point_distance_sq {
                edge.furthest_point_distance_sq = best_dist_sq;
                edge.conflict_list.push(position_idx);
            } else {
                let at = edge.conflict_list.len() - 1;
                edge.conflict_list.insert(at, position_idx);
            }
        }
    }

    fn create_edge(&mut self, start_idx: usize) -> usize {
        self.edges.push(Edge::new(start_idx));
        self.edges.len() - 1
    }

    /// Builds the hull starting from the triangle `idx1, idx2, idx3` (any winding). Points closer
    /// than `tolerance` to the hull are discarded. Returns the result and the hull's vertex indices
    /// in counter clockwise order.
    pub fn initialize(
        &mut self,
        mut idx1: usize,
        mut idx2: usize,
        idx3: usize,
        max_vertices: usize,
        tolerance: f32,
    ) -> (ConvexHull2dResult, Vec<usize>) {
        self.edges.clear();
        self.num_edges = 0;
        let mut result = ConvexHull2dResult::Success;

        // Colinearity tolerance as per "Implementing Quickhull" (Dirk Gregorius).
        let vmax = self
            .positions
            .iter()
            .fold(Vec3A::ZERO, |m, v| m.max(v.abs()));
        let colinear_tolerance_sq = (2.0 * f32::EPSILON * (vmax.x + vmax.y)).powi(2);
        let tolerance_sq = colinear_tolerance_sq.max(tolerance * tolerance);

        let p = self.positions;
        if (p[idx2] - p[idx1]).cross(p[idx3] - p[idx1]).z < 0.0 {
            std::mem::swap(&mut idx1, &mut idx2);
        }

        let e1 = self.create_edge(idx1);
        let e2 = self.create_edge(idx2);
        let e3 = self.create_edge(idx3);
        self.link(e1, e2);
        self.link(e2, e3);
        self.link(e3, e1);
        self.first_edge = e1;
        self.num_edges = 3;

        let initial = [e1, e2, e3];
        for e in initial {
            self.calculate_normal_and_center(e);
        }
        for idx in 0..p.len() {
            if idx != idx1 && idx != idx2 && idx != idx3 {
                self.assign_point_to_edge(idx, &initial);
            }
        }
        self.draw_state();

        loop {
            if self.num_edges >= max_vertices {
                result = ConvexHull2dResult::MaxVerticesReached;
                break;
            }

            // Edge with the furthest point.
            let mut edge_with_furthest_point = None;
            let mut furthest_dist_sq = 0.0;
            let mut e = self.first_edge;
            loop {
                if self.edges[e].furthest_point_distance_sq > furthest_dist_sq {
                    furthest_dist_sq = self.edges[e].furthest_point_distance_sq;
                    edge_with_furthest_point = Some(e);
                }
                e = self.edges[e].next;
                if e == self.first_edge {
                    break;
                }
            }
            let Some(furthest_edge) = edge_with_furthest_point else {
                break;
            };
            if furthest_dist_sq < tolerance_sq {
                break;
            }

            let furthest_point_idx = self.edges[furthest_edge].conflict_list.pop().unwrap();
            let furthest_point = p[furthest_point_idx];

            // Horizon: the run of edges facing the new point.
            let mut first_edge = furthest_edge;
            loop {
                let prev = self.edges[first_edge].prev;
                if !self.edges[prev].is_facing(furthest_point) {
                    break;
                }
                first_edge = prev;
                if first_edge == furthest_edge {
                    break;
                }
            }
            let mut last_edge = furthest_edge;
            loop {
                let next = self.edges[last_edge].next;
                if !self.edges[next].is_facing(furthest_point) {
                    break;
                }
                last_edge = next;
                if last_edge == furthest_edge {
                    break;
                }
            }

            // Replace the run by two new edges.
            let n1 = self.create_edge(self.edges[first_edge].start_idx);
            let n2 = self.create_edge(furthest_point_idx);
            let before = self.edges[first_edge].prev;
            let after = self.edges[last_edge].next;
            self.link(before, n1);
            self.link(n1, n2);
            self.link(n2, after);
            self.first_edge = n1;
            self.num_edges += 2;

            let new_edges = [n1, n2];
            for e in new_edges {
                self.calculate_normal_and_center(e);
            }

            // Drop the old edges, redistributing their points.
            loop {
                let next = self.edges[first_edge].next;
                let conflict = std::mem::take(&mut self.edges[first_edge].conflict_list);
                for idx in conflict {
                    self.assign_point_to_edge(idx, &new_edges);
                }
                self.num_edges -= 1;
                if first_edge == last_edge {
                    break;
                }
                first_edge = next;
            }
            self.draw_state();
        }

        let mut out = Vec::with_capacity(self.num_edges);
        let mut e = self.first_edge;
        loop {
            out.push(self.edges[e].start_idx);
            e = self.edges[e].next;
            if e == self.first_edge {
                break;
            }
        }
        (result, out)
    }

    fn link(&mut self, a: usize, b: usize) {
        self.edges[a].next = b;
        self.edges[b].prev = a;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_with_interior_points_keeps_only_corners_counter_clockwise() {
        let mut positions = Vec::new();
        for x in 0..5 {
            for y in 0..5 {
                positions.push(Vec3A::new(x as f32, y as f32, 0.0));
            }
        }
        let mut builder = ConvexHullBuilder2D::new(&positions);
        let (result, edges) = builder.initialize(0, 4, 24, usize::MAX, 1.0e-3);
        assert_eq!(result, ConvexHull2dResult::Success);
        assert_eq!(edges.len(), 4);
        for c in [0, 4, 20, 24] {
            assert!(edges.contains(&c));
        }
        // Counter clockwise: positive signed area.
        let area: f32 = (0..edges.len())
            .map(|i| {
                let (a, b) = (positions[edges[i]], positions[edges[(i + 1) % edges.len()]]);
                a.x * b.y - b.x * a.y
            })
            .sum();
        assert!(area > 0.0);
    }

    #[test]
    fn vertex_limit_stops_early() {
        let positions: Vec<Vec3A> = (0..16)
            .map(|i| {
                let a = i as f32 / 16.0 * 2.0 * crate::math::PI;
                Vec3A::new(a.cos(), a.sin(), 0.0)
            })
            .collect();
        let mut builder = ConvexHullBuilder2D::new(&positions);
        let (result, edges) = builder.initialize(0, 5, 10, 6, 1.0e-3);
        assert_eq!(result, ConvexHull2dResult::MaxVerticesReached);
        assert!(edges.len() <= 7);
    }
}

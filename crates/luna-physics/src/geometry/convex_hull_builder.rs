//! Quickhull in 3D that builds hulls as accurately as possible (offline processing).
//!
//! Faces and edges live in arenas and refer to each other by index. Faces that get merged or
//! removed stay in the arena but leave the live face list.

use crate::debug::{BuilderStates, Color, DebugDrawList, DebugRenderer};
use crate::geometry::convex_hull_builder_2d::{ConvexHull2dResult, ConvexHullBuilder2D};
use crate::math::{Vec3A, normalized_perpendicular, to_rvec3};

/// How the hull got created.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConvexHullResult {
    Success,
    /// Finished, but the requested accuracy was not reached because of the vertex limit.
    MaxVerticesReached,
    TooFewPoints,
    /// Precision problems left fewer than 2 faces.
    TooFewFaces,
    Degenerate,
}

impl ConvexHullResult {
    /// True when a usable hull was produced.
    pub fn is_ok(self) -> bool {
        matches!(self, Self::Success | Self::MaxVerticesReached)
    }

    /// Error text for the failure variants.
    pub fn error_message(self) -> Option<&'static str> {
        match self {
            Self::Success | Self::MaxVerticesReached => None,
            Self::TooFewPoints => Some("Need at least 3 points to make a hull"),
            Self::TooFewFaces => Some("Too few faces in hull"),
            Self::Degenerate => {
                Some("Could not find a suitable initial triangle because its area was too small")
            }
        }
    }
}

const NONE: usize = usize::MAX;

/// Minimal squared area of a triangle (twice the area, squared) before it counts as degenerate.
const MIN_TRIANGLE_AREA_SQ: f32 = 1.0e-12;
/// Extra slop used to decide that the hull is flat / a point lies on a face.
const COPLANAR_SLOP_FACTOR: f32 = 6.0;

#[derive(Clone, Debug)]
struct Edge {
    face: usize,
    next: usize,
    neighbour: usize,
    start_idx: usize,
}

/// A polygon of the hull.
#[derive(Clone, Debug)]
pub struct HullFace {
    /// Face normal; its length is twice the face area.
    pub normal: Vec3A,
    /// Average of the face vertices.
    pub centroid: Vec3A,
    /// Points in front of this face; the last one is the furthest away.
    conflict_list: Vec<usize>,
    first_edge: usize,
    furthest_point_distance_sq: f32,
    removed: bool,
    /// Step that made the face (for drawing the states).
    iteration: u32,
}

impl HullFace {
    fn is_facing(&self, p: Vec3A) -> bool {
        self.normal.dot(p - self.centroid) > 0.0
    }
}

/// Edge on the horizon while adding a point.
struct FullEdge {
    neighbour: usize,
    start_idx: usize,
    end_idx: usize,
}

#[derive(Clone, Copy)]
struct Coplanar {
    position_idx: usize,
    distance_sq: f32,
}

/// Largest distance of an input point outside the built hull.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HullError {
    /// Face that caused the error.
    pub face: Option<usize>,
    pub max_error: f32,
    pub position_idx: Option<usize>,
    /// Points closer than this to the hull count as on it; use it as lower bound for the allowed error.
    pub coplanar_distance: f32,
}

/// Builds a convex hull out of a point cloud.
pub struct ConvexHullBuilder<'a> {
    positions: &'a [Vec3A],
    face_arena: Vec<HullFace>,
    edges: Vec<Edge>,
    /// Live faces in creation order.
    faces: Vec<usize>,
    coplanar_list: Vec<Coplanar>,
    /// The states recorded by `initialize_drawn`.
    draw: Option<Box<BuilderStates>>,
}

/// Closest point to the origin on segment `a`–`b`.
fn closest_point_on_segment(a: Vec3A, b: Vec3A) -> Vec3A {
    let ab = b - a;
    let denominator = ab.length_squared();
    let (u, v) = if denominator < f32::EPSILON * f32::EPSILON {
        if a.length_squared() < b.length_squared() {
            (1.0, 0.0)
        } else {
            (0.0, 1.0)
        }
    } else {
        let v = -a.dot(ab) / denominator;
        (1.0 - v, v)
    };
    if v <= 0.0 {
        a
    } else if u <= 0.0 {
        b
    } else {
        u * a + v * b
    }
}

impl<'a> ConvexHullBuilder<'a> {
    pub fn new(positions: &'a [Vec3A]) -> Self {
        Self {
            positions,
            face_arena: Vec::new(),
            edges: Vec::new(),
            faces: Vec::new(),
            coplanar_list: Vec::new(),
            draw: None,
        }
    }

    /// [`initialize`](Self::initialize) that also draws every step of the building, side by
    /// side along X: the faces colored by the step that made them with their normals and
    /// (after a point was added) their conflict lists, each point being added (yellow, with its
    /// index), the horizon around it (white) and the faces that get merged.
    pub fn initialize_drawn(
        &mut self,
        max_vertices: usize,
        tolerance: f32,
    ) -> (ConvexHullResult, DebugDrawList) {
        self.draw = Some(Box::new(BuilderStates::new(self.positions)));
        let result = self.initialize(max_vertices, tolerance);
        (result, self.draw.take().unwrap().into_list())
    }

    /// Draws the live faces, then moves on to the next state.
    fn draw_state(&mut self, conflict_lists: bool) {
        let Some(d) = self.draw.as_deref_mut() else {
            return;
        };
        let p = self.positions;
        d.r.draw_marker(d.at(Vec3A::ZERO), Color::RED, 0.2);
        let live = self.faces.iter().filter(|&&f| !self.face_arena[f].removed);
        for (face_idx, &f) in live.enumerate() {
            let face = &self.face_arena[f];
            let iteration_color = Color::distinct(face.iteration);
            let face_color = Color::distinct(face_idx as u32);
            let first = face.first_edge;
            let p1 = d.at(p[self.edges[first].start_idx]);
            let mut e = self.edges[first].next;
            let mut p2 = d.at(p[self.edges[e].start_idx]);
            d.r.draw_line(p1, p2, Color::GREY);
            loop {
                e = self.edges[e].next;
                let p3 = d.at(p[self.edges[e].start_idx]);
                d.r.draw_triangle(p1, p2, p3, iteration_color, Default::default());
                d.r.draw_line(p2, p3, Color::GREY);
                p2 = p3;
                if e == first {
                    break;
                }
            }
            let centroid = d.at(face.centroid);
            let normal = to_rvec3(face.normal.normalize_or_zero());
            d.r.draw_arrow(centroid, centroid + normal, face_color, 0.01);
            if conflict_lists {
                for &idx in &face.conflict_list {
                    d.r.draw_marker(d.at(p[idx]), face_color, 0.05);
                }
            }
        }
        d.advance();
    }

    /// The outline of a face as arrows with the index of every vertex.
    fn draw_wire_face(&mut self, face: usize, color: Color) {
        let Some(d) = self.draw.as_deref_mut() else {
            return;
        };
        let first = self.face_arena[face].first_edge;
        let mut e = first;
        let mut prev = d.at(self.positions[self.edges[e].start_idx]);
        loop {
            let next = self.edges[e].next;
            let cur = d.at(self.positions[self.edges[next].start_idx]);
            d.r.draw_arrow(prev, cur, color, 0.01);
            d.r.draw_text_3d(prev, &self.edges[e].start_idx.to_string(), color, 0.5);
            e = next;
            prev = cur;
            if e == first {
                break;
            }
        }
    }

    fn next_iteration(&mut self) {
        if let Some(d) = self.draw.as_deref_mut() {
            d.iteration += 1;
        }
    }

    /// Ids of the faces of the hull.
    pub fn faces(&self) -> &[usize] {
        &self.faces
    }

    pub fn face(&self, id: usize) -> &HullFace {
        &self.face_arena[id]
    }

    /// Position indices of a face, counter clockwise seen from outside.
    pub fn face_vertices(&self, id: usize) -> impl Iterator<Item = usize> + '_ {
        let first = self.face_arena[id].first_edge;
        let mut e = first;
        let mut done = false;
        std::iter::from_fn(move || {
            if done {
                return None;
            }
            let idx = self.edges[e].start_idx;
            e = self.edges[e].next;
            done = e == first;
            Some(idx)
        })
    }

    fn previous_edge(&self, e: usize) -> usize {
        let mut prev = e;
        while self.edges[prev].next != e {
            prev = self.edges[prev].next;
        }
        prev
    }

    fn calculate_normal_and_centroid(&mut self, face: usize) {
        let p = self.positions;
        let first = self.face_arena[face].first_edge;
        let y0 = p[self.edges[first].start_idx];
        let mut e = self.edges[first].next;
        let mut y1 = p[self.edges[e].start_idx];
        let mut centroid = y0 + y1;
        let mut n = 2.0f32;
        let mut normal = Vec3A::ZERO;
        e = self.edges[e].next;
        while e != first {
            let y2 = p[self.edges[e].start_idx];
            let e0 = y1 - y0;
            let e1 = y2 - y1;
            let e2 = y0 - y2;
            // Use the two shortest edges for the best normal (box2d "troublesome triangle").
            normal += if e1.length_squared() < e2.length_squared() {
                e0.cross(e1)
            } else {
                e2.cross(e0)
            };
            centroid += y2;
            n += 1.0;
            y1 = y2;
            e = self.edges[e].next;
        }
        let f = &mut self.face_arena[face];
        f.normal = normal;
        f.centroid = centroid / n;
    }

    fn create_face(&mut self) -> usize {
        self.face_arena.push(HullFace {
            normal: Vec3A::ZERO,
            centroid: Vec3A::ZERO,
            conflict_list: Vec::new(),
            first_edge: NONE,
            furthest_point_distance_sq: 0.0,
            removed: false,
            iteration: self.draw.as_ref().map_or(0, |d| d.iteration),
        });
        let id = self.face_arena.len() - 1;
        self.faces.push(id);
        id
    }

    fn create_edge(&mut self, face: usize, start_idx: usize) -> usize {
        self.edges.push(Edge {
            face,
            next: NONE,
            neighbour: NONE,
            start_idx,
        });
        self.edges.len() - 1
    }

    fn create_triangle(&mut self, i0: usize, i1: usize, i2: usize) -> usize {
        let f = self.create_face();
        let e0 = self.create_edge(f, i0);
        let e1 = self.create_edge(f, i1);
        let e2 = self.create_edge(f, i2);
        self.edges[e0].next = e1;
        self.edges[e1].next = e2;
        self.edges[e2].next = e0;
        self.face_arena[f].first_edge = e0;
        self.calculate_normal_and_centroid(f);
        f
    }

    fn link(&mut self, e1: usize, e2: usize) {
        debug_assert!(self.edges[e1].neighbour == NONE && self.edges[e2].neighbour == NONE);
        self.edges[e1].neighbour = e2;
        self.edges[e2].neighbour = e1;
    }

    fn unlink_face(&mut self, face: usize) {
        let first = self.face_arena[face].first_edge;
        let mut e = first;
        loop {
            let n = self.edges[e].neighbour;
            if n != NONE {
                self.edges[n].neighbour = NONE;
                self.edges[e].neighbour = NONE;
            }
            e = self.edges[e].next;
            if e == first {
                break;
            }
        }
    }

    /// Face the point is furthest in front of, with the squared distance.
    fn face_for_point(&self, point: Vec3A, faces: &[usize]) -> (Option<usize>, f32) {
        let mut best = None;
        let mut best_dist_sq = 0.0;
        for &fi in faces {
            let f = &self.face_arena[fi];
            if f.removed {
                continue;
            }
            let dot = f.normal.dot(point - f.centroid);
            if dot > 0.0 {
                let dist_sq = dot * dot / f.normal.length_squared();
                if dist_sq > best_dist_sq {
                    best = Some(fi);
                    best_dist_sq = dist_sq;
                }
            }
        }
        (best, best_dist_sq)
    }

    /// 0 when the point projects inside the face, otherwise the squared distance to the closest edge.
    fn distance_to_edge_sq(&self, point: Vec3A, face: usize) -> f32 {
        let f = &self.face_arena[face];
        let mut all_inside = true;
        let mut edge_dist_sq = f32::MAX;
        let first = f.first_edge;
        let mut e = first;
        let mut p1 = self.positions[self.edges[self.previous_edge(first)].start_idx];
        loop {
            let p2 = self.positions[self.edges[e].start_idx];
            if (p2 - p1).cross(point - p1).dot(f.normal) < 0.0 {
                all_inside = false;
                edge_dist_sq = edge_dist_sq
                    .min(closest_point_on_segment(p1 - point, p2 - point).length_squared());
            }
            p1 = p2;
            e = self.edges[e].next;
            if e == first {
                break;
            }
        }
        if all_inside { 0.0 } else { edge_dist_sq }
    }

    /// Puts a point on the conflict list of the face it is furthest in front of. Returns false if it
    /// was discarded or put on the coplanar list.
    fn assign_point_to_face(
        &mut self,
        position_idx: usize,
        faces: &[usize],
        tolerance_sq: f32,
    ) -> bool {
        let point = self.positions[position_idx];
        let (best_face, best_dist_sq) = self.face_for_point(point, faces);
        let Some(best_face) = best_face else {
            return false;
        };
        if best_dist_sq <= tolerance_sq {
            let dist_to_edge_sq = self.distance_to_edge_sq(point, best_face);
            if dist_to_edge_sq > tolerance_sq {
                // Outside the face and too far away to discard.
                self.coplanar_list.push(Coplanar {
                    position_idx,
                    distance_sq: dist_to_edge_sq,
                });
            }
            false
        } else {
            let f = &mut self.face_arena[best_face];
            if best_dist_sq > f.furthest_point_distance_sq {
                f.furthest_point_distance_sq = best_dist_sq;
                f.conflict_list.push(position_idx);
            } else {
                let at = f.conflict_list.len() - 1;
                f.conflict_list.insert(at, position_idx);
            }
            true
        }
    }

    /// Tolerance for coplanarity, as per "Implementing Quickhull" (Dirk Gregorius).
    fn coplanar_distance(&self) -> f32 {
        let vmax = self
            .positions
            .iter()
            .fold(Vec3A::ZERO, |m, v| m.max(v.abs()));
        3.0 * f32::EPSILON * (vmax.x + vmax.y + vmax.z)
    }

    /// Number of distinct positions referenced by the hull.
    pub fn num_vertices_used(&self) -> usize {
        let mut used = vec![false; self.positions.len()];
        for &f in &self.faces {
            for v in self.face_vertices(f) {
                used[v] = true;
            }
        }
        used.iter().filter(|&&u| u).count()
    }

    /// True when the hull has a face with these position indices (counter clockwise, any start).
    pub fn contains_face(&self, indices: &[usize]) -> bool {
        self.faces.iter().any(|&f| {
            let verts: Vec<usize> = self.face_vertices(f).collect();
            let Some(start) = indices.iter().position(|&i| i == verts[0]) else {
                return false;
            };
            let matches = verts
                .iter()
                .enumerate()
                .take_while(|&(k, &v)| indices[(start + k) % indices.len()] == v)
                .count();
            matches == indices.len()
        })
    }

    /// Builds the hull. Points closer than `tolerance` to the hull are discarded; at most `max_vertices` are used.
    pub fn initialize(&mut self, max_vertices: usize, tolerance: f32) -> ConvexHullResult {
        self.face_arena.clear();
        self.edges.clear();
        self.faces.clear();
        self.coplanar_list.clear();

        let p = self.positions;
        if p.len() < 3 {
            return ConvexHullResult::TooFewPoints;
        }

        let coplanar_tolerance_sq = self.coplanar_distance().powi(2);
        let tolerance_sq = coplanar_tolerance_sq.max(tolerance * tolerance);

        // Point furthest from the origin.
        let mut idx1 = NONE;
        let mut max_dist_sq = -1.0;
        for (i, v) in p.iter().enumerate() {
            let d = v.length_squared();
            if d > max_dist_sq {
                max_dist_sq = d;
                idx1 = i;
            }
        }

        // Point furthest from that one.
        let mut idx2 = NONE;
        max_dist_sq = -1.0;
        for (i, v) in p.iter().enumerate() {
            if i != idx1 {
                let d = (*v - p[idx1]).length_squared();
                if d > max_dist_sq {
                    max_dist_sq = d;
                    idx2 = i;
                }
            }
        }

        // Point forming the biggest triangle.
        let mut idx3 = NONE;
        let mut best_triangle_area_sq = -1.0;
        for (i, v) in p.iter().enumerate() {
            if i != idx1 && i != idx2 {
                let a = (p[idx1] - *v).cross(p[idx2] - *v).length_squared();
                if a > best_triangle_area_sq {
                    best_triangle_area_sq = a;
                    idx3 = i;
                }
            }
        }
        if best_triangle_area_sq < MIN_TRIANGLE_AREA_SQ {
            return ConvexHullResult::Degenerate;
        }

        if p.len() == 3 {
            // Two back to back triangles.
            let t1 = self.create_triangle(idx1, idx2, idx3);
            let t2 = self.create_triangle(idx1, idx3, idx2);
            let (a, b) = (
                self.face_arena[t1].first_edge,
                self.face_arena[t2].first_edge,
            );
            let (a1, a2) = (self.edges[a].next, self.edges[self.edges[a].next].next);
            let (b1, b2) = (self.edges[b].next, self.edges[self.edges[b].next].next);
            self.link(a, b2);
            self.link(a1, b1);
            self.link(a2, b);
            self.draw_state(false);
            return ConvexHullResult::Success;
        }

        // Point forming the biggest tetrahedron.
        let initial_plane_normal = (p[idx2] - p[idx1]).cross(p[idx3] - p[idx1]).normalize();
        let initial_plane_centroid = (p[idx1] + p[idx2] + p[idx3]) / 3.0;
        let mut idx4 = NONE;
        let mut max_dist = 0.0f32;
        for (i, v) in p.iter().enumerate() {
            if i != idx1 && i != idx2 && i != idx3 {
                let d = (*v - initial_plane_centroid).dot(initial_plane_normal);
                if d.abs() > max_dist.abs() {
                    max_dist = d;
                    idx4 = i;
                }
            }
        }

        if max_dist * max_dist
            <= COPLANAR_SLOP_FACTOR * COPLANAR_SLOP_FACTOR * coplanar_tolerance_sq
        {
            return self.initialize_flat(
                idx1,
                idx2,
                idx3,
                initial_plane_normal,
                max_vertices,
                tolerance,
            );
        }

        // Make the faces point outwards.
        if max_dist < 0.0 {
            std::mem::swap(&mut idx2, &mut idx3);
        }

        let t1 = self.create_triangle(idx1, idx2, idx4);
        let t2 = self.create_triangle(idx2, idx3, idx4);
        let t3 = self.create_triangle(idx3, idx1, idx4);
        let t4 = self.create_triangle(idx1, idx3, idx2);
        let edges_of = |s: &Self, f: usize| {
            let e0 = s.face_arena[f].first_edge;
            let e1 = s.edges[e0].next;
            [e0, e1, s.edges[e1].next]
        };
        let (e1, e2, e3, e4) = (
            edges_of(self, t1),
            edges_of(self, t2),
            edges_of(self, t3),
            edges_of(self, t4),
        );
        self.link(e1[0], e4[2]);
        self.link(e1[1], e2[2]);
        self.link(e1[2], e3[1]);
        self.link(e2[0], e4[1]);
        self.link(e2[1], e3[2]);
        self.link(e3[0], e4[0]);

        let initial = [t1, t2, t3, t4];
        for idx in 0..p.len() {
            if idx != idx1 && idx != idx2 && idx != idx3 && idx != idx4 {
                self.assign_point_to_face(idx, &initial, tolerance_sq);
            }
        }
        self.draw_state(true);
        self.next_iteration();

        // Overestimate of the used vertices, for the vertex limit.
        let mut num_vertices_used = 4;

        loop {
            // Face with the furthest point.
            let mut face_with_furthest_point = None;
            let mut furthest_dist_sq = 0.0;
            for &f in &self.faces {
                let d = self.face_arena[f].furthest_point_distance_sq;
                if d > furthest_dist_sq {
                    furthest_dist_sq = d;
                    face_with_furthest_point = Some(f);
                }
            }

            let furthest_point_idx;
            if let Some(f) = face_with_furthest_point {
                furthest_point_idx = self.face_arena[f].conflict_list.pop().unwrap();
            } else if !self.coplanar_list.is_empty() {
                // Reassign points (this also refreshes their distance to the hull).
                let coplanar = std::mem::take(&mut self.coplanar_list);
                let mut added = false;
                let faces = self.faces.clone();
                for c in coplanar {
                    added |= self.assign_point_to_face(c.position_idx, &faces, tolerance_sq);
                }
                if added {
                    continue;
                }
                if self.coplanar_list.is_empty() {
                    break;
                }

                // Take the coplanar point furthest from the hull that is in front of a face.
                let mut chosen = None;
                while chosen.is_none() && !self.coplanar_list.is_empty() {
                    let mut best_idx = 0;
                    let mut best_dist_sq = self.coplanar_list[0].distance_sq;
                    for (i, c) in self.coplanar_list.iter().enumerate().skip(1) {
                        if c.distance_sq > best_dist_sq {
                            best_idx = i;
                            best_dist_sq = c.distance_sq;
                        }
                    }
                    let c = self.coplanar_list.swap_remove(best_idx);
                    let (face, _) = self.face_for_point(p[c.position_idx], &self.faces);
                    chosen = face.map(|f| (f, c.position_idx));
                }
                let Some((f, idx)) = chosen else {
                    break;
                };
                face_with_furthest_point = Some(f);
                furthest_point_idx = idx;
            } else {
                break;
            }

            if num_vertices_used >= max_vertices {
                // Recount, removed vertices were not taken into account.
                num_vertices_used = self.num_vertices_used();
                if num_vertices_used >= max_vertices {
                    return ConvexHullResult::MaxVerticesReached;
                }
            }
            num_vertices_used += 1;

            let new_faces = self.add_point(
                face_with_furthest_point.unwrap(),
                furthest_point_idx,
                coplanar_tolerance_sq,
            );

            // Redistribute points of removed faces.
            for i in 0..self.faces.len() {
                let f = self.faces[i];
                if self.face_arena[f].removed {
                    let conflict = std::mem::take(&mut self.face_arena[f].conflict_list);
                    for idx in conflict {
                        self.assign_point_to_face(idx, &new_faces, tolerance_sq);
                    }
                }
            }

            // Drop removed faces from the live list.
            let arena = &self.face_arena;
            self.faces.retain(|&f| !arena[f].removed);
            self.draw_state(true);
            self.next_iteration();
        }

        // Nearly coplanar point sets can make building fail.
        if self.faces.len() < 2 {
            return ConvexHullResult::TooFewFaces;
        }
        ConvexHullResult::Success
    }

    /// The points lie in a plane: build a 2D hull and make two back to back faces from it.
    fn initialize_flat(
        &mut self,
        idx1: usize,
        idx2: usize,
        idx3: usize,
        normal: Vec3A,
        max_vertices: usize,
        tolerance: f32,
    ) -> ConvexHullResult {
        let base1 = normalized_perpendicular(normal);
        let base2 = normal.cross(base1);
        let positions_2d: Vec<Vec3A> = self
            .positions
            .iter()
            .map(|v| Vec3A::new(base1.dot(*v), base2.dot(*v), 0.0))
            .collect();
        let mut builder_2d = ConvexHullBuilder2D::new(&positions_2d);
        let (result, edges_2d) = match self.draw.as_deref_mut() {
            Some(d) => {
                let (r, mut drawn) =
                    builder_2d.initialize_drawn(idx1, idx2, idx3, max_vertices, tolerance);
                d.r.backend.append(&mut drawn);
                r
            }
            None => builder_2d.initialize(idx1, idx2, idx3, max_vertices, tolerance),
        };

        let f1 = self.create_face();
        let f2 = self.create_face();
        let edges_f1: Vec<usize> = edges_2d.iter().map(|&i| self.create_edge(f1, i)).collect();
        let edges_f2: Vec<usize> = edges_2d
            .iter()
            .rev()
            .map(|&i| self.create_edge(f2, i))
            .collect();
        let n = edges_2d.len();
        for i in 0..n {
            self.edges[edges_f1[i]].next = edges_f1[(i + 1) % n];
            self.edges[edges_f2[i]].next = edges_f2[(i + 1) % n];
        }
        self.face_arena[f1].first_edge = edges_f1[0];
        self.face_arena[f2].first_edge = edges_f2[0];
        for i in 0..n {
            self.link(edges_f1[i], edges_f2[(2 * n - 2 - i) % n]);
        }
        self.calculate_normal_and_centroid(f1);
        let (normal, centroid) = (self.face_arena[f1].normal, self.face_arena[f1].centroid);
        self.face_arena[f2].normal = -normal;
        self.face_arena[f2].centroid = centroid;
        self.draw_state(false);

        if result == ConvexHull2dResult::MaxVerticesReached {
            ConvexHullResult::MaxVerticesReached
        } else {
            ConvexHullResult::Success
        }
    }

    /// Adds a point in front of `facing_face`, returning the newly created faces.
    fn add_point(
        &mut self,
        facing_face: usize,
        idx: usize,
        coplanar_tolerance_sq: f32,
    ) -> Vec<usize> {
        let pos = self.positions[idx];
        if let Some(d) = self.draw.as_deref_mut() {
            d.r.draw_marker(d.at(pos), Color::YELLOW, 0.1);
            d.r.draw_text_3d(d.at(pos), &idx.to_string(), Color::WHITE, 0.5);
        }
        let horizon = self.find_edge(facing_face, pos);
        if let Some(d) = self.draw.as_deref_mut() {
            for e in &horizon {
                let (from, to) = (self.positions[e.start_idx], self.positions[e.end_idx]);
                d.r.draw_arrow(d.at(from), d.at(to), Color::WHITE, 0.01);
            }
        }
        self.draw_state(false);

        let new_faces: Vec<usize> = horizon
            .iter()
            .map(|e| self.create_triangle(e.start_idx, e.end_idx, idx))
            .collect();

        let n = new_faces.len();
        for i in 0..n {
            let first = self.face_arena[new_faces[i]].first_edge;
            self.link(first, horizon[i].neighbour);
            let second = self.edges[first].next;
            let next_first = self.face_arena[new_faces[(i + 1) % n]].first_edge;
            let next_third = self.edges[self.edges[next_first].next].next;
            self.link(second, next_third);
        }

        // Fix up faces until nothing changes.
        let mut affected = new_faces.clone();
        while let Some(face) = affected.pop() {
            if !self.face_arena[face].removed {
                self.merge_degenerate_face(face, &mut affected);
                if !self.face_arena[face].removed {
                    self.merge_coplanar_or_concave_faces(
                        face,
                        coplanar_tolerance_sq,
                        &mut affected,
                    );
                }
            }
        }
        new_faces
    }

    /// Flags every face that `vertex` is in front of (starting from `facing_face`) as removed and
    /// returns the horizon edges of the remaining faces.
    fn find_edge(&mut self, facing_face: usize, vertex: Vec3A) -> Vec<FullEdge> {
        struct StackEntry {
            first_edge: usize,
            current_edge: usize,
            /// The first edge has not been visited yet.
            at_start: bool,
        }

        let mut out = Vec::new();
        self.face_arena[facing_face].removed = true;
        let first = self.face_arena[facing_face].first_edge;
        let mut stack = vec![StackEntry {
            first_edge: first,
            current_edge: first,
            at_start: true,
        }];

        while let Some(entry) = stack.last_mut() {
            let e = entry.current_edge;
            let completed = !entry.at_start && e == entry.first_edge;
            entry.at_start = false;
            entry.current_edge = self.edges[e].next;

            if completed {
                // The face is done; unlink it now, it is dropped later.
                let face = self.edges[e].face;
                self.unlink_face(face);
                stack.pop();
                continue;
            }

            let ne = self.edges[e].neighbour;
            if ne == NONE {
                continue;
            }
            let n = self.edges[ne].face;
            if self.face_arena[n].removed {
                continue;
            }
            if self.face_arena[n].is_facing(vertex) {
                self.face_arena[n].removed = true;
                // The edge we came from does not need testing again.
                stack.push(StackEntry {
                    first_edge: ne,
                    current_edge: self.edges[ne].next,
                    at_start: false,
                });
            } else {
                out.push(FullEdge {
                    neighbour: ne,
                    start_idx: self.edges[e].start_idx,
                    end_idx: self.edges[ne].start_idx,
                });
            }
        }
        out
    }

    /// Merges the face on the other side of `edge` into the face of `edge`.
    fn merge_faces(&mut self, edge: usize) {
        let face = self.edges[edge].face;
        let next_edge = self.edges[edge].next;
        let prev_edge = self.previous_edge(edge);
        let other_edge = self.edges[edge].neighbour;
        let other_face = self.edges[other_edge].face;
        debug_assert_ne!(face, other_face);
        if self.draw.is_some() {
            self.draw_wire_face(face, Color::GREEN);
            self.draw_wire_face(other_face, Color::RED);
            self.draw_state(false);
        }

        // Move the other face's edges into this face.
        let mut e = self.edges[other_edge].next;
        self.edges[prev_edge].next = e;
        loop {
            self.edges[e].face = face;
            if self.edges[e].next == other_edge {
                self.edges[e].next = next_edge;
                break;
            }
            e = self.edges[e].next;
        }

        // Keep the first edge valid (and such that loops over the face still terminate).
        if self.face_arena[face].first_edge == edge {
            self.face_arena[face].first_edge = self.edges[prev_edge].next;
        }

        self.face_arena[other_face].first_edge = NONE;
        self.face_arena[other_face].removed = true;

        self.calculate_normal_and_centroid(face);

        // Merge conflict lists, keeping the furthest point last.
        let other_list = std::mem::take(&mut self.face_arena[other_face].conflict_list);
        let other_dist = self.face_arena[other_face].furthest_point_distance_sq;
        let f = &mut self.face_arena[face];
        if f.furthest_point_distance_sq > other_dist {
            let at = f.conflict_list.len() - 1;
            f.conflict_list.splice(at..at, other_list);
        } else {
            f.conflict_list.extend(other_list);
            f.furthest_point_distance_sq = other_dist;
        }
    }

    /// Merges a sliver face with the neighbour across its longest edge.
    fn merge_degenerate_face(&mut self, face: usize, affected: &mut Vec<usize>) {
        if self.face_arena[face].normal.length_squared() >= MIN_TRIANGLE_AREA_SQ {
            return;
        }
        let mut max_length_sq = 0.0;
        let mut longest_edge = NONE;
        let first = self.face_arena[face].first_edge;
        let mut e = first;
        let mut p1 = self.positions[self.edges[e].start_idx];
        loop {
            let next = self.edges[e].next;
            let p2 = self.positions[self.edges[next].start_idx];
            let length_sq = (p2 - p1).length_squared();
            if length_sq >= max_length_sq {
                max_length_sq = length_sq;
                longest_edge = e;
            }
            p1 = p2;
            e = next;
            if e == first {
                break;
            }
        }
        self.merge_faces(longest_edge);
        self.remove_invalid_edges(face, affected);
    }

    /// Merges coplanar neighbours and neighbours that form a concave edge into `face`.
    fn merge_coplanar_or_concave_faces(
        &mut self,
        face: usize,
        coplanar_tolerance_sq: f32,
        affected: &mut Vec<usize>,
    ) {
        let mut merged = false;
        let mut edge = self.face_arena[face].first_edge;
        loop {
            let next_edge = self.edges[edge].next;
            let other_face = self.edges[self.edges[edge].neighbour].face;
            let (f, o) = (&self.face_arena[face], &self.face_arena[other_face]);
            let delta_centroid = o.centroid - f.centroid;
            let dist_other = f.normal.dot(delta_centroid);
            let signed_dist_other_sq = dist_other.abs() * dist_other;
            let dist_face = -o.normal.dot(delta_centroid);
            let signed_dist_face_sq = dist_face.abs() * dist_face;
            let face_normal_len_sq = f.normal.length_squared();
            let other_normal_len_sq = o.normal.length_squared();
            if (signed_dist_other_sq > -coplanar_tolerance_sq * face_normal_len_sq
                || signed_dist_face_sq > -coplanar_tolerance_sq * other_normal_len_sq)
                && f.normal.dot(o.normal) > 0.0
            // Never merge back to back faces.
            {
                self.merge_faces(edge);
                merged = true;
            }
            edge = next_edge;
            if edge == self.face_arena[face].first_edge {
                break;
            }
        }
        if merged {
            self.remove_invalid_edges(face, affected);
            if self.draw.is_some() {
                self.draw_wire_face(face, Color::WHITE);
                self.draw_state(false);
            }
        }
    }

    fn mark_affected(face: usize, affected: &mut Vec<usize>) {
        if !affected.contains(&face) {
            affected.push(face);
        }
    }

    /// Removes interior edges and merges faces that share two edges with `face`.
    fn remove_invalid_edges(&mut self, face: usize, affected: &mut Vec<usize>) {
        let mut recalculate_plane = false;
        loop {
            let mut removed = false;
            let mut edge = self.face_arena[face].first_edge;
            let mut neighbour_face = self.edges[self.edges[edge].neighbour].face;
            loop {
                let next_edge = self.edges[edge].next;
                let next_neighbour_face = self.edges[self.edges[next_edge].neighbour].face;
                if neighbour_face == face {
                    // Remove one interior edge at a time: the edge that leads back to the start.
                    if self.edges[edge].neighbour == next_edge {
                        if self.draw.is_some() {
                            self.draw_wire_face(face, Color::BLUE);
                            self.draw_state(false);
                        }
                        let prev_edge = self.previous_edge(edge);
                        self.edges[prev_edge].next = self.edges[next_edge].next;
                        let fe = self.face_arena[face].first_edge;
                        if fe == edge || fe == next_edge {
                            self.face_arena[face].first_edge = prev_edge;
                        }
                        if self.remove_two_edge_face(face, affected) {
                            return;
                        }
                        recalculate_plane = true;
                        removed = true;
                        break;
                    }
                } else if neighbour_face == next_neighbour_face {
                    // Two edges connect to the same face: drop the second one on both sides.
                    let neighbour_edge = self.edges[next_edge].neighbour;
                    let next_neighbour_edge = self.edges[neighbour_edge].next;
                    if self.face_arena[neighbour_face].first_edge == next_neighbour_edge {
                        self.face_arena[neighbour_face].first_edge = neighbour_edge;
                    }
                    self.edges[neighbour_edge].next = self.edges[next_neighbour_edge].next;
                    self.edges[neighbour_edge].neighbour = edge;

                    if self.face_arena[face].first_edge == next_edge {
                        self.face_arena[face].first_edge = edge;
                    }
                    self.edges[edge].next = self.edges[next_edge].next;
                    self.edges[edge].neighbour = neighbour_edge;

                    if !self.remove_two_edge_face(neighbour_face, affected) {
                        self.calculate_normal_and_centroid(neighbour_face);
                        Self::mark_affected(neighbour_face, affected);
                    }
                    if self.remove_two_edge_face(face, affected) {
                        return;
                    }
                    recalculate_plane = true;
                    removed = true;
                    break;
                }
                edge = next_edge;
                neighbour_face = next_neighbour_face;
                if edge == self.face_arena[face].first_edge {
                    break;
                }
            }
            if !removed {
                break;
            }
        }
        if recalculate_plane {
            self.calculate_normal_and_centroid(face);
        }
    }

    /// Removes a face that has only 2 edges left, linking its neighbours. Returns true if removed.
    fn remove_two_edge_face(&mut self, face: usize, affected: &mut Vec<usize>) -> bool {
        let edge = self.face_arena[face].first_edge;
        let next_edge = self.edges[edge].next;
        if self.edges[next_edge].next != edge {
            return false;
        }
        let neighbour_edge = self.edges[edge].neighbour;
        let next_neighbour_edge = self.edges[next_edge].neighbour;
        Self::mark_affected(self.edges[neighbour_edge].face, affected);
        Self::mark_affected(self.edges[next_neighbour_edge].face, affected);
        self.edges[neighbour_edge].neighbour = next_neighbour_edge;
        self.edges[next_neighbour_edge].neighbour = neighbour_edge;
        self.edges[edge].neighbour = NONE;
        self.edges[next_edge].neighbour = NONE;
        self.face_arena[face].removed = true;
        true
    }

    /// Center of mass and volume of the hull (tetrahedra fanned from the average face centroid).
    pub fn center_of_mass_and_volume(&self) -> (Vec3A, f32) {
        let v4 = self
            .faces
            .iter()
            .map(|&f| self.face_arena[f].centroid)
            .sum::<Vec3A>()
            / self.faces.len() as f32;
        let mut volume = 0.0;
        let mut com = Vec3A::ZERO;
        for &f in &self.faces {
            let mut verts = self.face_vertices(f).map(|i| self.positions[i]);
            let v1 = verts.next().unwrap();
            let mut v2 = verts.next().unwrap();
            for v3 in verts {
                // Volume * 6 and center * 4, normalized after the loop.
                let vol = (v1 - v4).dot((v2 - v4).cross(v3 - v4));
                volume += vol;
                com += vol * (v1 + v2 + v3 + v4);
                v2 = v3;
            }
        }
        // A flat hull has no volume: fall back to the average point.
        let com = if volume > f32::EPSILON {
            com / (4.0 * volume)
        } else {
            v4
        };
        (com, volume / 6.0)
    }

    /// Finds the input point furthest outside the hull (non-zero means building went wrong).
    pub fn determine_max_error(&self) -> HullError {
        let coplanar_distance = self.coplanar_distance();
        let mut max_error = 0.0;
        let mut max_error_face = None;
        let mut max_error_point = None;
        for (i, &v) in self.positions.iter().enumerate() {
            // Take the minimum over all faces: a point outside one face can be inside a nearly coplanar neighbour.
            let mut min_edge_dist_sq = f32::MAX;
            let mut min_edge_dist_face = None;
            for &fi in &self.faces {
                let f = &self.face_arena[fi];
                let plane_dist = f.normal.dot(v - f.centroid) / f.normal.length();
                if plane_dist > -COPLANAR_SLOP_FACTOR * coplanar_distance {
                    let edge_dist_sq = self.distance_to_edge_sq(v, fi);
                    if edge_dist_sq < min_edge_dist_sq {
                        min_edge_dist_sq = edge_dist_sq;
                        min_edge_dist_face = Some(fi);
                    }
                    if edge_dist_sq == 0.0 && plane_dist > max_error {
                        max_error = plane_dist;
                        max_error_face = Some(fi);
                        max_error_point = Some(i);
                    }
                }
            }
            let min_edge_dist = min_edge_dist_sq.sqrt();
            if min_edge_dist_face.is_some() && min_edge_dist > max_error {
                max_error = min_edge_dist;
                max_error_face = min_edge_dist_face;
                max_error_point = Some(i);
            }
        }
        HullError {
            face: max_error_face,
            max_error,
            position_idx: max_error_point,
            coplanar_distance,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{PI, cos, sin, unit_spherical};
    use crate::test_util::TestRandom;

    const TOLERANCE: f32 = 1.0e-3;

    fn build(positions: &[Vec3A]) -> (ConvexHullBuilder<'_>, ConvexHullResult) {
        let mut b = ConvexHullBuilder::new(positions);
        let r = b.initialize(usize::MAX, TOLERANCE);
        (b, r)
    }

    #[test]
    fn too_few_or_coinciding_points_are_rejected() {
        let mut positions = vec![Vec3A::new(1.0, 2.0, 3.0)];
        assert_eq!(build(&positions).1, ConvexHullResult::TooFewPoints);
        positions.push(Vec3A::new(1.0 + 0.5 * TOLERANCE, 2.0, 3.0));
        assert_eq!(build(&positions).1, ConvexHullResult::TooFewPoints);
        positions.push(Vec3A::new(1.0, 2.0 + 0.5 * TOLERANCE, 3.0));
        assert_eq!(build(&positions).1, ConvexHullResult::Degenerate);
        positions.push(Vec3A::new(1.0, 2.0, 3.0 + 0.5 * TOLERANCE));
        assert_eq!(build(&positions).1, ConvexHullResult::Degenerate);
    }

    #[test]
    fn points_on_a_line_are_degenerate() {
        let mut positions = Vec::new();
        let mut v = 0.0f32;
        while v < 1.01 {
            positions.push(Vec3A::new(v, 0.0, 0.0));
            v += 0.1;
        }
        assert_eq!(build(&positions).1, ConvexHullResult::Degenerate);
    }

    #[test]
    fn flat_point_sets_give_two_back_to_back_faces() {
        // A triangle.
        let positions = [
            Vec3A::new(-1.0, 0.0, -1.0),
            Vec3A::new(1.0, 0.0, -1.0),
            Vec3A::new(-1.0, 0.0, 1.0),
        ];
        let (b, r) = build(&positions);
        assert_eq!(r, ConvexHullResult::Success);
        assert_eq!(b.num_vertices_used(), 3);
        assert_eq!(b.faces().len(), 2);
        assert!(b.contains_face(&[0, 1, 2]));
        assert!(b.contains_face(&[2, 1, 0]));

        // A quad with many interior points.
        let mut positions = Vec::new();
        for x in 0..10 {
            for z in 0..10 {
                positions.push(Vec3A::new(0.1 * x as f32, 0.0, 0.2 * z as f32));
            }
        }
        let (b, r) = build(&positions);
        assert_eq!(r, ConvexHullResult::Success);
        assert_eq!(b.num_vertices_used(), 4);
        assert_eq!(b.faces().len(), 2);
        assert!(b.contains_face(&[0, 9, 99, 90]));
        assert!(b.contains_face(&[90, 99, 9, 0]));

        // A disc with many interior points.
        let mut positions = Vec::new();
        for r in 0..10 {
            for phi in 0..10 {
                let f_r = 2.0 * r as f32;
                let f_phi = 2.0 * PI * phi as f32 / 10.0;
                positions.push(Vec3A::new(f_r * cos(f_phi), f_r * sin(f_phi), 0.0));
            }
        }
        let (b, r) = build(&positions);
        assert_eq!(r, ConvexHullResult::Success);
        assert_eq!(b.num_vertices_used(), 10);
        assert_eq!(b.faces().len(), 2);
        assert!(b.contains_face(&[90, 91, 92, 93, 94, 95, 96, 97, 98, 99]));
        assert!(b.contains_face(&[99, 98, 97, 96, 95, 94, 93, 92, 91, 90]));
    }

    #[test]
    fn cube_with_interior_points_has_six_quads() {
        let mut positions = Vec::new();
        for x in 0..10 {
            for y in 0..10 {
                for z in 0..10 {
                    positions.push(Vec3A::new(
                        0.1 * x as f32,
                        1.0 + 0.2 * y as f32,
                        2.0 * 0.3 * z as f32,
                    ));
                }
            }
        }
        let (b, r) = build(&positions);
        assert_eq!(r, ConvexHullResult::Success);
        assert_eq!(b.num_vertices_used(), 8);
        assert_eq!(b.faces().len(), 6);
        assert!(b.contains_face(&[0, 9, 99, 90]));
        assert!(b.contains_face(&[0, 90, 990, 900]));
        assert!(b.contains_face(&[900, 990, 999, 909]));
        assert!(b.contains_face(&[9, 909, 999, 99]));
        assert!(b.contains_face(&[90, 99, 999, 990]));
        assert!(b.contains_face(&[0, 900, 909, 9]));
    }

    #[test]
    fn sphere_with_interior_points_keeps_surface_points_within_tolerance() {
        let mut positions = Vec::new();
        for r in 0..10 {
            for phi in 0..10 {
                for theta in 0..10 {
                    let f_r = 2.0 * r as f32;
                    let f_phi = 2.0 * PI * phi as f32 / 10.0;
                    let f_theta = PI * theta as f32 / 9.0;
                    positions.push(f_r * unit_spherical(f_theta, f_phi));
                }
            }
        }
        let (b, r) = build(&positions);
        assert_eq!(r, ConvexHullResult::Success);
        // The two poles each have 10 points at the same position.
        assert_eq!(b.num_vertices_used(), 82);
        let e = b.determine_max_error();
        assert!(e.max_error < e.coplanar_distance.max(TOLERANCE));
    }

    #[test]
    fn random_point_clouds_build_accurate_hulls() {
        let mut random = TestRandom::new(0x1ee7c0de);
        for _ in 0..100 {
            let start = random.range(0.1, 0.5);
            let end = start + random.range(0.1, 2.0);
            let scale = Vec3A::new(
                random.range(0.1, 1.0),
                random.range(0.1, 1.0),
                random.range(0.1, 1.0),
            );

            let mut positions: Vec<Vec3A> = Vec::new();
            for _ in 0..100 {
                // A point, a point close to it, a point on a line to an earlier point and one close to that.
                let p1 = random.range(start, end) * random.unit_vector() * scale;
                positions.push(p1);
                let p2 = p1 + TOLERANCE * random.range(0.0, 2.0) * random.unit_vector();
                positions.push(p2);
                let fraction = random.unit();
                let other = positions[(random.next_u64() % positions.len() as u64) as usize];
                let p3 = fraction * p1 + (1.0 - fraction) * other;
                positions.push(p3);
                let p4 = p3 + TOLERANCE * random.range(0.0, 2.0) * random.unit_vector();
                positions.push(p4);
            }

            let (b, r) = build(&positions);
            assert_eq!(r, ConvexHullResult::Success);
            let e = b.determine_max_error();
            assert!(e.max_error < e.coplanar_distance.max(1.2 * TOLERANCE));
        }
    }

    #[test]
    #[allow(clippy::excessive_precision)]
    fn nearly_coplanar_inputs_build_accurate_hulls() {
        let sets: [&[Vec3A]; 2] = [
            &[
                Vec3A::new(-0.020472288, -0.195635557, 0.308015466),
                Vec3A::new(0.136248738, 0.633286834, 0.135366619),
                Vec3A::new(0.286418647, -0.228475571, 0.308084548),
                Vec3A::new(-0.267285109, 1.024676085, 0.308042824),
                Vec3A::new(0.396568149, -0.971658647, 0.308055162),
                Vec3A::new(0.321081549, -1.024676085, 0.308036327),
                Vec3A::new(0.034643859, -0.404506862, 0.308015764),
                Vec3A::new(0.189224690, -0.252762139, 0.308060408),
            ],
            &[
                Vec3A::new(0.917345762, 0.157111734, 1.650970459),
                Vec3A::new(-0.098074198, 0.157116055, 0.664742708),
                Vec3A::new(1.777100325, 0.157112047, 1.238879442),
                Vec3A::new(2.114324570, 0.157112464, 0.780688763),
                Vec3A::new(1.926570415, 0.157114446, 0.240761161),
                Vec3A::new(-1.045998096, 0.157108605, 1.548911095),
                Vec3A::new(-1.820045233, 0.157106474, 1.050360918),
                Vec3A::new(-1.918573976, 0.157108605, 0.039246202),
                Vec3A::new(0.042619467, 0.157113969, -1.405336142),
                Vec3A::new(0.575986624, 0.157114401, -1.370834589),
                Vec3A::new(1.402592659, 0.157115221, -0.834864557),
                Vec3A::new(1.110557318, 0.157113969, -1.336267948),
                Vec3A::new(1.689781666, 0.157115355, -0.308773756),
                Vec3A::new(2.205337524, 0.157113209, -0.281754494),
                Vec3A::new(-1.346967936, 0.157110974, -0.978962541),
                Vec3A::new(-1.346967936, 0.157110974, -0.978962541),
                Vec3A::new(-2.085033417, 0.157106936, -0.506602883),
                Vec3A::new(-0.981224537, 0.157110706, -1.445893764),
                Vec3A::new(-0.481085658, 0.157112658, -1.426232934),
                Vec3A::new(-0.981224537, 0.157110706, -1.445893764),
            ],
        ];
        for positions in sets {
            let (b, r) = build(positions);
            assert_eq!(r, ConvexHullResult::Success);
            let e = b.determine_max_error();
            assert!(e.max_error < e.coplanar_distance.max(1.2 * TOLERANCE));
        }
    }
}

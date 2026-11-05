//! Incremental convex hull for EPA. Trades accuracy for speed and gives up as soon as the hull
//! develops defects from limited numerical precision. All storage is fixed size.

use crate::math::{StaticArray, Vec3A};

/// Max triangles in the hull.
pub const MAX_TRIANGLES: usize = 256;
/// Max points in the hull (Euler: vertices ≈ faces / 2 + 2).
pub const MAX_POINTS: usize = MAX_TRIANGLES / 2;
/// Max edges of the horizon found when adding a point.
pub const MAX_EDGE_LENGTH: usize = 128;
/// Triangles with a smaller (doubled) area are not put in the priority queue.
const MIN_TRIANGLE_AREA: f32 = 1.0e-10;
/// Slack when deciding that the closest point is inside a triangle.
const BARYCENTRIC_EPSILON: f32 = 1.0e-3;

/// Hull positions.
pub type Points = StaticArray<Vec3A, MAX_POINTS>;

/// Index of a triangle in the builder.
pub type TriangleId = u16;

/// Edge of a triangle, linking to the neighbouring triangle across it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Edge {
    pub neighbour_triangle: Option<TriangleId>,
    /// Edge index (0..3) in the neighbour that connects to this edge.
    pub neighbour_edge: u8,
    /// Position index of the start vertex.
    pub start_idx: u16,
}

/// Hull triangle with the closest point to the origin precomputed.
#[derive(Clone, Copy, Debug)]
pub struct Triangle {
    pub edges: [Edge; 3],
    /// Normal; its length is twice the area.
    pub normal: Vec3A,
    pub centroid: Vec3A,
    /// Signed squared distance from the origin to the plane (negative when the origin is in front).
    pub closest_len_sq: f32,
    /// Barycentric coordinates of the closest point, see `lambda_relative_to_0`.
    pub lambda: [f32; 2],
    /// True: `y0 + l0 (y1 - y0) + l1 (y2 - y0)`; false: `y1 + l0 (y0 - y1) + l1 (y2 - y1)`.
    pub lambda_relative_to_0: bool,
    pub closest_point_interior: bool,
    pub removed: bool,
    /// Stays true after popping; the EPA loop frees popped triangles itself.
    pub in_queue: bool,
}

impl Default for Triangle {
    fn default() -> Self {
        Self {
            edges: [Edge::default(); 3],
            normal: Vec3A::ZERO,
            centroid: Vec3A::ZERO,
            closest_len_sq: f32::MAX,
            lambda: [0.0; 2],
            lambda_relative_to_0: false,
            closest_point_interior: false,
            removed: false,
            in_queue: false,
        }
    }
}

impl Triangle {
    fn new(i0: usize, i1: usize, i2: usize, positions: &[Vec3A]) -> Self {
        debug_assert!(i0 != i1 && i0 != i2 && i1 != i2);
        let mut t = Triangle::default();
        t.edges[0].start_idx = i0 as u16;
        t.edges[1].start_idx = i1 as u16;
        t.edges[2].start_idx = i2 as u16;

        let (y0, y1, y2) = (positions[i0], positions[i1], positions[i2]);
        t.centroid = (y0 + y1 + y2) / 3.0;

        let y10 = y1 - y0;
        let y20 = y2 - y0;
        let y21 = y2 - y1;

        // The most accurate normal uses the two shortest edges.
        let y20_dot_y20 = y20.dot(y20);
        let y21_dot_y21 = y21.dot(y21);
        if y20_dot_y20 < y21_dot_y21 {
            t.normal = y10.cross(y20);
            let normal_len_sq = t.normal.length_squared();
            if normal_len_sq > MIN_TRIANGLE_AREA {
                // Signed distance from the centroid is more accurate than going through barycentric coordinates.
                let c_dot_n = t.centroid.dot(t.normal);
                t.closest_len_sq = c_dot_n.abs() * c_dot_n / normal_len_sq;

                // Solve v = y0 + l0 y10 + l1 y20 with v ⟂ y10, y20 (Cramer's rule).
                let y10_dot_y10 = y10.length_squared();
                let y10_dot_y20 = y10.dot(y20);
                let determinant = y10_dot_y10 * y20_dot_y20 - y10_dot_y20 * y10_dot_y20;
                if determinant > 0.0 {
                    let y0_dot_y10 = y0.dot(y10);
                    let y0_dot_y20 = y0.dot(y20);
                    let l0 = (y10_dot_y20 * y0_dot_y20 - y20_dot_y20 * y0_dot_y10) / determinant;
                    let l1 = (y10_dot_y20 * y0_dot_y10 - y10_dot_y10 * y0_dot_y20) / determinant;
                    t.lambda = [l0, l1];
                    t.lambda_relative_to_0 = true;
                    // Of several coplanar triangles only the one containing the closest point is queued.
                    t.closest_point_interior = l0 > -BARYCENTRIC_EPSILON
                        && l1 > -BARYCENTRIC_EPSILON
                        && l0 + l1 < 1.0 + BARYCENTRIC_EPSILON;
                }
            }
        } else {
            t.normal = y10.cross(y21);
            let normal_len_sq = t.normal.length_squared();
            if normal_len_sq > MIN_TRIANGLE_AREA {
                let c_dot_n = t.centroid.dot(t.normal);
                t.closest_len_sq = c_dot_n.abs() * c_dot_n / normal_len_sq;

                // Same with y1 as reference vertex: v = y1 + l0 (y0 - y1) + l1 y21.
                let y10_dot_y10 = y10.length_squared();
                let y10_dot_y21 = y10.dot(y21);
                let determinant = y10_dot_y10 * y21_dot_y21 - y10_dot_y21 * y10_dot_y21;
                if determinant > 0.0 {
                    let y1_dot_y10 = y1.dot(y10);
                    let y1_dot_y21 = y1.dot(y21);
                    let l0 = (y21_dot_y21 * y1_dot_y10 - y10_dot_y21 * y1_dot_y21) / determinant;
                    let l1 = (y10_dot_y21 * y1_dot_y10 - y10_dot_y10 * y1_dot_y21) / determinant;
                    t.lambda = [l0, l1];
                    t.lambda_relative_to_0 = false;
                    t.closest_point_interior = l0 > -BARYCENTRIC_EPSILON
                        && l1 > -BARYCENTRIC_EPSILON
                        && l0 + l1 < 1.0 + BARYCENTRIC_EPSILON;
                }
            }
        }
        t
    }

    /// True when `position` is in front of the triangle.
    pub fn is_facing(&self, position: Vec3A) -> bool {
        debug_assert!(!self.removed);
        self.normal.dot(position - self.centroid) > 0.0
    }

    /// True when the origin is in front of the triangle.
    pub fn is_facing_origin(&self) -> bool {
        debug_assert!(!self.removed);
        self.normal.dot(self.centroid) < 0.0
    }
}

/// Triangles created by one `add_point` call.
pub type NewTriangles = StaticArray<TriangleId, MAX_EDGE_LENGTH>;

/// The hull: a triangle pool and a min-heap of triangles ordered by distance to the origin.
pub struct EpaConvexHullBuilder {
    triangles: [Triangle; MAX_TRIANGLES],
    free_list: StaticArray<TriangleId, MAX_TRIANGLES>,
    high_watermark: usize,
    queue: StaticArray<TriangleId, MAX_TRIANGLES>,
}

impl Default for EpaConvexHullBuilder {
    fn default() -> Self {
        Self {
            triangles: [Triangle::default(); MAX_TRIANGLES],
            free_list: StaticArray::new(),
            high_watermark: 0,
            queue: StaticArray::new(),
        }
    }
}

impl EpaConvexHullBuilder {
    pub fn triangle(&self, id: TriangleId) -> &Triangle {
        &self.triangles[id as usize]
    }

    /// Starts the hull with two back to back triangles.
    pub fn initialize(&mut self, i1: usize, i2: usize, i3: usize, positions: &[Vec3A]) {
        self.free_list.clear();
        self.high_watermark = 0;
        self.queue.clear();

        let t1 = self
            .create_triangle(i1, i2, i3, positions)
            .expect("pool is empty");
        let t2 = self
            .create_triangle(i1, i3, i2, positions)
            .expect("pool is empty");
        self.link(t1, 0, t2, 2);
        self.link(t1, 1, t2, 1);
        self.link(t1, 2, t2, 0);
        self.queue_push(t1);
        self.queue_push(t2);
    }

    pub fn has_next_triangle(&self) -> bool {
        !self.queue.is_empty()
    }

    /// The triangle closest to the origin, still queued.
    pub fn peek_closest_triangle_in_queue(&self) -> TriangleId {
        self.queue[0]
    }

    /// Removes and returns the triangle closest to the origin.
    pub fn pop_closest_triangle_from_queue(&mut self) -> TriangleId {
        let n = self.queue.len();
        self.queue.swap(0, n - 1);
        // Sift down in [0, n - 1).
        let count = n - 1;
        let mut largest = 0;
        loop {
            let mut child = (largest << 1) + 1;
            if child >= count {
                break;
            }
            let prev_largest = largest;
            if self.heap_less(self.queue[largest], self.queue[child]) {
                largest = child;
            }
            child += 1;
            if child < count && self.heap_less(self.queue[largest], self.queue[child]) {
                largest = child;
            }
            if prev_largest == largest {
                break;
            }
            self.queue.swap(prev_largest, largest);
        }
        self.queue.pop().unwrap()
    }

    /// The live triangle that `position` is furthest in front of, with that squared distance.
    /// Only valid while all points were added with an unlimited closest distance.
    pub fn find_facing_triangle(&self, position: Vec3A) -> (Option<TriangleId>, f32) {
        let mut best = None;
        let mut best_dist_sq = 0.0;
        for &id in self.queue.iter() {
            let t = &self.triangles[id as usize];
            if !t.removed {
                let dot = t.normal.dot(position - t.centroid);
                if dot > 0.0 {
                    let dist_sq = dot * dot / t.normal.length_squared();
                    if dist_sq > best_dist_sq {
                        best = Some(id);
                        best_dist_sq = dist_sq;
                    }
                }
            }
        }
        (best, best_dist_sq)
    }

    /// Adds point `idx`, replacing all triangles it is in front of (starting from `facing`).
    /// New triangles closer than `closest_dist_sq` (or with the origin in front) are queued.
    /// Returns false when the hull hit numerical limits or ran out of storage.
    pub fn add_point(
        &mut self,
        facing: TriangleId,
        idx: usize,
        closest_dist_sq: f32,
        positions: &[Vec3A],
        new_triangles: &mut NewTriangles,
    ) -> bool {
        let pos = positions[idx];

        let mut edges = StaticArray::<Edge, MAX_EDGE_LENGTH>::new();
        if !self.find_edge(facing, pos, &mut edges) {
            return false;
        }

        let num_edges = edges.len();
        for i in 0..num_edges {
            let Some(nt) = self.create_triangle(
                edges[i].start_idx as usize,
                edges[(i + 1) % num_edges].start_idx as usize,
                idx,
                positions,
            ) else {
                return false;
            };
            new_triangles.push(nt);

            let t = &self.triangles[nt as usize];
            // Main loop wants interior closest points; while encapsulating the origin, any triangle facing it.
            if (t.closest_point_interior && t.closest_len_sq < closest_dist_sq)
                || t.closest_len_sq < 0.0
            {
                self.queue_push(nt);
            }
        }

        for i in 0..num_edges {
            let e = edges[i];
            self.link(
                new_triangles[i],
                0,
                e.neighbour_triangle.expect("horizon edge has a neighbour"),
                e.neighbour_edge as usize,
            );
            self.link(new_triangles[i], 1, new_triangles[(i + 1) % num_edges], 2);
        }
        true
    }

    /// Returns a removed, unlinked triangle to the pool.
    pub fn free_triangle(&mut self, id: TriangleId) {
        debug_assert!(self.triangles[id as usize].removed);
        debug_assert!(
            self.triangles[id as usize]
                .edges
                .iter()
                .all(|e| e.neighbour_triangle.is_none())
        );
        self.free_list.push(id);
    }

    fn create_triangle(
        &mut self,
        i0: usize,
        i1: usize,
        i2: usize,
        positions: &[Vec3A],
    ) -> Option<TriangleId> {
        let id = if let Some(id) = self.free_list.pop() {
            id
        } else {
            if self.high_watermark >= MAX_TRIANGLES {
                return None;
            }
            self.high_watermark += 1;
            (self.high_watermark - 1) as TriangleId
        };
        self.triangles[id as usize] = Triangle::new(i0, i1, i2, positions);
        Some(id)
    }

    /// Heap order: `a` sorts below `b` when it is further from the origin.
    fn heap_less(&self, a: TriangleId, b: TriangleId) -> bool {
        self.triangles[a as usize].closest_len_sq > self.triangles[b as usize].closest_len_sq
    }

    fn queue_push(&mut self, id: TriangleId) {
        self.queue.push(id);
        self.triangles[id as usize].in_queue = true;
        let mut current = self.queue.len() - 1;
        while current > 0 {
            let parent = (current - 1) >> 1;
            if self.heap_less(self.queue[parent], self.queue[current]) {
                self.queue.swap(parent, current);
                current = parent;
            } else {
                break;
            }
        }
    }

    fn link(&mut self, t1: TriangleId, e1: usize, t2: TriangleId, e2: usize) {
        debug_assert!(
            self.triangles[t1 as usize].edges[e1]
                .neighbour_triangle
                .is_none()
        );
        debug_assert!(
            self.triangles[t2 as usize].edges[e2]
                .neighbour_triangle
                .is_none()
        );
        debug_assert_eq!(
            self.triangles[t1 as usize].edges[e1].start_idx,
            self.triangles[t2 as usize].edges[(e2 + 1) % 3].start_idx
        );
        debug_assert_eq!(
            self.triangles[t2 as usize].edges[e2].start_idx,
            self.triangles[t1 as usize].edges[(e1 + 1) % 3].start_idx
        );
        let edge1 = &mut self.triangles[t1 as usize].edges[e1];
        edge1.neighbour_triangle = Some(t2);
        edge1.neighbour_edge = e2 as u8;
        let edge2 = &mut self.triangles[t2 as usize].edges[e2];
        edge2.neighbour_triangle = Some(t1);
        edge2.neighbour_edge = e1 as u8;
    }

    fn unlink(&mut self, id: TriangleId) {
        for i in 0..3 {
            let edge = self.triangles[id as usize].edges[i];
            if let Some(n) = edge.neighbour_triangle {
                let ne = &mut self.triangles[n as usize].edges[edge.neighbour_edge as usize];
                debug_assert_eq!(ne.neighbour_triangle, Some(id));
                debug_assert_eq!(ne.neighbour_edge as usize, i);
                ne.neighbour_triangle = None;
                self.triangles[id as usize].edges[i].neighbour_triangle = None;
            }
        }
        // Queued triangles are freed when popped.
        if !self.triangles[id as usize].in_queue {
            self.free_triangle(id);
        }
    }

    /// Flags every triangle facing `vertex` (flood fill from `facing`) as removed and collects the
    /// horizon edges in order. False when the horizon is not a single loop of at least 3 edges.
    fn find_edge(
        &mut self,
        facing: TriangleId,
        vertex: Vec3A,
        out_edges: &mut StaticArray<Edge, MAX_EDGE_LENGTH>,
    ) -> bool {
        debug_assert!(out_edges.is_empty());
        debug_assert!(self.triangles[facing as usize].is_facing(vertex));

        self.triangles[facing as usize].removed = true;

        #[derive(Clone, Copy, Default)]
        struct StackEntry {
            triangle: TriangleId,
            edge: usize,
            iter: i32,
        }
        let mut stack = [StackEntry::default(); MAX_EDGE_LENGTH];
        let mut pos: isize = 0;
        stack[0] = StackEntry {
            triangle: facing,
            edge: 0,
            // Incremented before use.
            iter: -1,
        };

        // Detects 'islands' when the horizon doesn't connect.
        let mut next_expected_start_idx: i32 = -1;

        loop {
            let cur = &mut stack[pos as usize];
            cur.iter += 1;
            if cur.iter >= 3 {
                let t = cur.triangle;
                self.unlink(t);
                pos -= 1;
                if pos < 0 {
                    break;
                }
            } else {
                let edge_index = (cur.edge + cur.iter as usize) % 3;
                let e = self.triangles[cur.triangle as usize].edges[edge_index];
                if let Some(n) = e.neighbour_triangle
                    && !self.triangles[n as usize].removed
                {
                    if self.triangles[n as usize].is_facing(vertex) {
                        self.triangles[n as usize].removed = true;
                        pos += 1;
                        debug_assert!((pos as usize) < MAX_EDGE_LENGTH);
                        // We came over this edge, no need to test it again.
                        stack[pos as usize] = StackEntry {
                            triangle: n,
                            edge: e.neighbour_edge as usize,
                            iter: 0,
                        };
                    } else {
                        // A disconnected horizon means nearly coplanar triangles were classified
                        // inconsistently: we reached numerical precision, give up on this point.
                        if e.start_idx as i32 != next_expected_start_idx
                            && next_expected_start_idx != -1
                        {
                            return false;
                        }
                        next_expected_start_idx = self.triangles[n as usize].edges
                            [e.neighbour_edge as usize]
                            .start_idx as i32;
                        out_edges.push(e);
                    }
                }
            }
        }

        debug_assert!(
            out_edges.is_empty() || out_edges[0].start_idx as i32 == next_expected_start_idx
        );

        // A point on the plane of two back to back triangles can remove both, leaving no edges.
        out_edges.len() >= 3
    }
}

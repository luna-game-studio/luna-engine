//! Incremental convex hull for EPA. Trades accuracy for speed and gives up as soon as the hull
//! develops defects from limited numerical precision. All storage is fixed size.

use crate::debug::{
    BUILDER_DRAW_SCALE, CastShadow, Color, CullMode, DrawMode, GeometryRef, StateDrawer,
};
use crate::math::{Affine3A, Quat, RVec3, Real, StaticArray, Vec3, Vec3A, to_rvec3, to_vec3a};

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
    /// Step that made the triangle (for drawing the states).
    pub iteration: u32,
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
            iteration: 0,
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

/// Where the EPA hull draws its states: at 10 times `drawer.offset` plus the positions.
pub struct EpaDraw<'d, 'r> {
    pub drawer: &'d mut StateDrawer<'r>,
    /// Number of the current step; triangles remember the step that made them.
    pub iteration: u32,
}

impl EpaDraw<'_, '_> {
    pub fn at(&self, p: Vec3A) -> RVec3 {
        BUILDER_DRAW_SCALE * (self.drawer.offset + to_rvec3(p))
    }

    /// A text marking the next stage, then moves right.
    pub fn label(&mut self, text: &str) {
        let at = self.at(Vec3A::ZERO);
        let height = 0.1 * BUILDER_DRAW_SCALE as f32;
        self.drawer
            .renderer
            .draw_text_3d(at, text, Color::WHITE, height);
        self.drawer.offset.x += 5.0;
    }

    /// A geometry (e.g. the Minkowski difference) at the offset, then moves right past it.
    pub fn geometry(&mut self, geometry: &GeometryRef, color: Color) {
        let s = BUILDER_DRAW_SCALE as f32;
        let m = Affine3A::from_scale_rotation_translation(
            Vec3::splat(s),
            Quat::IDENTITY,
            to_vec3a(self.at(Vec3A::ZERO)).into(),
        );
        self.drawer.renderer.draw_geometry_placed(
            &m,
            color,
            geometry,
            CullMode::CullBackFace,
            CastShadow::On,
            DrawMode::Solid,
        );
        self.drawer.offset.x += (geometry.bounds.max.x - geometry.bounds.min.x) as Real;
    }

    pub fn marker(&mut self, p: Vec3A, color: Color, size: f32) {
        let at = self.at(p);
        self.drawer.renderer.draw_marker(at, color, size);
    }

    pub fn arrow(&mut self, from: Vec3A, to: Vec3A, color: Color, size: f32) {
        let (from, to) = (self.at(from), self.at(to));
        self.drawer.renderer.draw_arrow(from, to, color, size);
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
    pub fn initialize(
        &mut self,
        i1: usize,
        i2: usize,
        i3: usize,
        positions: &[Vec3A],
        draw: Option<&mut EpaDraw>,
    ) {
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
        if let Some(d) = draw {
            self.draw_state(d, positions);
            d.iteration += 1;
        }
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
        mut draw: Option<&mut EpaDraw>,
    ) -> bool {
        let pos = positions[idx];

        let mut edges = StaticArray::<Edge, MAX_EDGE_LENGTH>::new();
        let found = self.find_edge(facing, pos, &mut edges);
        if let Some(d) = draw.as_deref_mut() {
            // The horizon, with the triangles facing the point removed.
            let n = edges.len();
            for i in 0..n {
                let start = d.at(positions[edges[i].start_idx as usize]);
                let end = d.at(positions[edges[(i + 1) % n].start_idx as usize]);
                let r = &mut *d.drawer.renderer;
                r.draw_arrow(start, end, Color::YELLOW, 0.01);
                r.draw_text_3d(start, &edges[i].start_idx.to_string(), Color::WHITE, 0.5);
            }
            self.draw_state(d, positions);
        }
        if !found {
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
            if let Some(d) = draw.as_deref() {
                self.triangles[nt as usize].iteration = d.iteration;
            }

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
        if let Some(d) = draw {
            self.draw_state(d, positions);
            d.iteration += 1;
        }
        true
    }

    /// The axes at the offset and every triangle colored by the step that made them, with its
    /// normal; then moves right by the width of the positions.
    pub fn draw_state(&self, d: &mut EpaDraw, positions: &[Vec3A]) {
        let origin = Affine3A::from_translation(to_vec3a(d.at(Vec3A::ZERO)).into());
        d.drawer.renderer.draw_coordinate_system(&origin, 1.0);
        for t in &self.triangles[..self.high_watermark] {
            if t.removed {
                continue;
            }
            let [p1, p2, p3] = t.edges.map(|e| d.at(positions[e.start_idx as usize]));
            let r = &mut *d.drawer.renderer;
            r.draw_triangle(p1, p2, p3, Color::distinct(t.iteration), CastShadow::Off);
            r.draw_wire_triangle(p1, p2, p3, Color::GREY);
            let len = t.normal.length();
            if len > 0.0 {
                let centroid = d.at(t.centroid);
                let to = centroid + to_rvec3(t.normal / len);
                d.drawer
                    .renderer
                    .draw_arrow(centroid, to, Color::DARK_GREEN, 0.01);
            }
        }
        let (min_x, max_x) = positions.iter().fold((f32::MAX, -f32::MAX), |(lo, hi), p| {
            (lo.min(p.x), hi.max(p.x))
        });
        d.drawer.offset.x += (max_x - min_x + 0.5) as Real;
    }

    /// The outline of a triangle as arrows.
    pub fn draw_wire_triangle(
        &self,
        d: &mut EpaDraw,
        t: TriangleId,
        positions: &[Vec3A],
        color: Color,
    ) {
        let edges = self.triangles[t as usize].edges;
        let mut prev = d.at(positions[edges[2].start_idx as usize]);
        for e in edges {
            let cur = d.at(positions[e.start_idx as usize]);
            d.drawer.renderer.draw_arrow(prev, cur, color, 0.01);
            prev = cur;
        }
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

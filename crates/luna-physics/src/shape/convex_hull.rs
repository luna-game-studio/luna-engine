//! Convex hull shape: a polyhedron built from a point cloud, with an optional convex radius.

use std::ops::ControlFlow;
use std::sync::Arc;

use crate::collision::{
    BackFaceMode, CastRayCollector, CollidePointCollector, CollidePointResult, RayCast,
    RayCastResult, RayCastSettings, ShapeFilter,
};
use crate::geometry::{AABox, ConvexHullBuilder, ConvexObject, Plane};
use crate::material::{MaterialRef, material_or_default};
use crate::math::{Affine3A, Mat3A, Quat, StaticArray, Vec3A, cos};
use crate::settings::DEFAULT_CONVEX_RADIUS;
use crate::shape::{
    ConvexShape, MassProperties, Shape, ShapeError, ShapeResult, ShapeSettings, ShapeStats,
    ShapeSubType, ShapeSupport, ShapeType, SubShapeId, SubShapeIdCreator, SupportFunction,
    SupportMode, SupportingFace, TriangleSink, scale_helpers,
};

/// Maximum number of vertices of a hull (interior input points are discarded, so the input may be larger).
pub const MAX_POINTS_IN_HULL: usize = 256;

/// Settings for a [`ConvexHullShape`].
#[derive(Clone, Debug)]
pub struct ConvexHullShapeSettings {
    /// Input points; interior points and points on faces/edges are allowed.
    pub points: Vec<Vec3A>,
    /// Requested convex radius; lowered automatically when the hull is too thin or too sharp for it.
    /// It is subtracted internally, so the hull does not grow.
    pub max_convex_radius: f32,
    /// Maximum distance between the shrunk hull + convex radius and the actual hull.
    pub max_error_convex_radius: f32,
    /// Points may be this far outside the hull (larger values give fewer vertices).
    pub hull_tolerance: f32,
    pub material: Option<MaterialRef>,
    /// Uniform density (kg/m^3).
    pub density: f32,
    pub user_data: u64,
}

impl ConvexHullShapeSettings {
    /// Hull of `points` with the default convex radius.
    pub fn new(points: Vec<Vec3A>) -> Self {
        Self::with_convex_radius(points, DEFAULT_CONVEX_RADIUS)
    }

    pub fn with_convex_radius(points: Vec<Vec3A>, max_convex_radius: f32) -> Self {
        Self {
            points,
            max_convex_radius,
            max_error_convex_radius: 0.05,
            hull_tolerance: 1.0e-3,
            material: None,
            density: 1000.0,
            user_data: 0,
        }
    }
}

impl ShapeSettings for ConvexHullShapeSettings {
    fn create(&self) -> ShapeResult {
        Ok(Arc::new(ConvexHullShape::new(self)?))
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Point {
    pub(super) position: Vec3A,
    /// Neighbouring faces with the biggest difference in normal (used to shift the vertex by the convex radius).
    pub(super) num_faces: usize,
    pub(super) faces: [usize; 3],
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Face {
    pub(super) first_vertex: u16,
    pub(super) num_vertices: u16,
}

/// A convex polyhedron centered around its center of mass.
#[derive(Clone, Debug)]
pub struct ConvexHullShape {
    pub(super) center_of_mass: Vec3A,
    /// Inertia for density 1.
    pub(super) inertia: Mat3A,
    pub(super) local_bounds: AABox,
    pub(super) points: Vec<Point>,
    pub(super) faces: Vec<Face>,
    /// One plane per face.
    pub(super) planes: Vec<Plane>,
    /// Vertex indices (into `points`) of all faces.
    pub(super) vertex_idx: Vec<u8>,
    pub(super) convex_radius: f32,
    pub(super) volume: f32,
    pub(super) inner_radius: f32,
    pub(super) user_data: u64,
    pub(super) material: Option<MaterialRef>,
    pub(super) density: f32,
}

impl ConvexHullShape {
    /// Builds the hull, reporting the same errors as Jolt.
    pub fn new(settings: &ConvexHullShapeSettings) -> Result<Self, ShapeError> {
        if settings.max_convex_radius < 0.0 {
            return Err(ShapeError::new("Invalid convex radius"));
        }

        let input = &settings.points;
        let mut builder = ConvexHullBuilder::new(input);
        let result = builder.initialize(MAX_POINTS_IN_HULL, settings.hull_tolerance);
        if let Some(error) = result.error_message() {
            return Err(ShapeError::new(error));
        }

        // Check consistency of a fully built hull.
        if result == crate::geometry::ConvexHullResult::Success {
            let e = builder.determine_max_error();
            // The coplanar distance can exceed the tolerance when the points are far apart.
            if e.max_error > 4.0 * e.coplanar_distance.max(settings.hull_tolerance) {
                return Err(ShapeError::new(format!(
                    "Hull building failed, point {} had an error of {} (relative to tolerance: {})",
                    e.position_idx.map_or(-1, |i| i as i64),
                    e.max_error,
                    e.max_error / settings.hull_tolerance
                )));
            }
        }

        let (center_of_mass, volume) = builder.center_of_mass_and_volume();

        // Covariance of the hull from tetrahedra fanned from the center of mass, see Blow & Binstock,
        // "How to find the inertia tensor (or other mass properties) of a 3D solid body represented by a triangle mesh".
        let covariance_canonical = Mat3A::from_cols(
            Vec3A::new(1.0 / 60.0, 1.0 / 120.0, 1.0 / 120.0),
            Vec3A::new(1.0 / 120.0, 1.0 / 60.0, 1.0 / 120.0),
            Vec3A::new(1.0 / 120.0, 1.0 / 120.0, 1.0 / 60.0),
        );
        let mut covariance = Mat3A::ZERO;
        for &f in builder.faces() {
            let mut verts = builder.face_vertices(f).map(|i| input[i] - center_of_mass);
            let v1 = verts.next().unwrap();
            let mut v2 = verts.next().unwrap();
            for v3 in verts {
                // Maps the unit tetrahedron onto this one.
                let a = Mat3A::from_cols(v1, v2, v3);
                covariance += (a * covariance_canonical * a.transpose()) * a.determinant();
                v2 = v3;
            }
        }
        let trace = covariance.x_axis.x + covariance.y_axis.y + covariance.z_axis.z;
        let inertia = Mat3A::IDENTITY * trace - covariance;

        // Convert the builder's polygons, keeping only the points the hull uses.
        let mut vertex_map = vec![u8::MAX as usize + 1; input.len()];
        let mut local_bounds = AABox::EMPTY;
        let mut points: Vec<Point> = Vec::new();
        let mut faces = Vec::new();
        let mut planes = Vec::new();
        let mut vertex_idx: Vec<u8> = Vec::new();
        for &bf in builder.faces() {
            let first_vertex = vertex_idx.len() as u16;
            let mut num_vertices = 0u16;
            for original_idx in builder.face_vertices(bf) {
                let mut new_idx = vertex_map[original_idx];
                if new_idx > u8::MAX as usize {
                    if points.len() >= MAX_POINTS_IN_HULL {
                        return Err(ShapeError::new(format!(
                            "Internal error: Too many points in hull ({}), max allowed {}",
                            points.len() + 1,
                            MAX_POINTS_IN_HULL
                        )));
                    }
                    let p = input[original_idx] - center_of_mass;
                    local_bounds.encapsulate(p);
                    new_idx = points.len();
                    points.push(Point {
                        position: p,
                        ..Default::default()
                    });
                    vertex_map[original_idx] = new_idx;
                }
                vertex_idx.push(new_idx as u8);
                num_vertices += 1;
            }
            faces.push(Face {
                first_vertex,
                num_vertices,
            });
            let face = builder.face(bf);
            planes.push(Plane::from_point_and_normal(
                face.centroid - center_of_mass,
                face.normal.normalize(),
            ));
        }

        // Per point, pick the neighbouring faces used to shift it inwards by the convex radius.
        for (p, point) in points.iter_mut().enumerate() {
            let point_faces: Vec<usize> = faces
                .iter()
                .enumerate()
                .filter(|(_, f)| {
                    let start = f.first_vertex as usize;
                    vertex_idx[start..start + f.num_vertices as usize].contains(&(p as u8))
                })
                .map(|(i, _)| i)
                .collect();
            if point_faces.len() < 2 {
                return Err(ShapeError::new(
                    "A point must be connected to 2 or more faces!",
                ));
            }

            // The 3 normals spanning the largest tetrahedron (at least 5% of the maximum 1), else the
            // 2 normals furthest apart (at least 1 degree), else a single normal.
            let mut biggest_volume = 0.05;
            let mut best3 = None;
            let mut smallest_dot = cos(1.0f32.to_radians());
            let mut best2 = None;
            for (i1, &f1) in point_faces.iter().enumerate() {
                let n1 = planes[f1].normal();
                for (i2, &f2) in point_faces.iter().enumerate().skip(i1 + 1) {
                    let n2 = planes[f2].normal();
                    let cross = n1.cross(n2);
                    let dot = n1.dot(n2);
                    if dot < smallest_dot {
                        smallest_dot = dot;
                        best2 = Some([f1, f2]);
                    }
                    for &f3 in &point_faces[i2 + 1..] {
                        let volume = cross.dot(planes[f3].normal()).abs();
                        if volume > biggest_volume {
                            biggest_volume = volume;
                            best3 = Some([f1, f2, f3]);
                        }
                    }
                }
            }
            (point.num_faces, point.faces) = match (best3, best2) {
                (Some(b), _) => (3, b),
                (None, Some([a, b])) => (2, [a, b, 0]),
                (None, None) => (1, [point_faces[0], 0, 0]),
            };
        }

        let mut convex_radius = settings.max_convex_radius;

        // The hull must be at least 2 convex radii thick in every face direction.
        if convex_radius > 0.0 {
            let min_size = planes
                .iter()
                .map(|plane| {
                    // Points are behind every plane, so negate the distance.
                    points
                        .iter()
                        .fold(0.0f32, |m, p| m.max(-plane.signed_distance(p.position)))
                })
                .fold(f32::MAX, f32::min);
            convex_radius = convex_radius.min(0.5 * min_size);
        }

        // Sharp corners move a lot when faces are offset: limit the error that introduces.
        if convex_radius > 0.0 {
            for point in &points {
                if point.num_faces == 1 {
                    // Shifting back along a single plane is exact.
                    continue;
                }
                let p1 = planes[point.faces[0]];
                let p2 = planes[point.faces[1]];
                let (n3, offset_mask) = if point.num_faces == 3 {
                    (planes[point.faces[2]].normal(), Vec3A::ONE)
                } else {
                    // A third plane perpendicular to the two, through the vertex; it is not offset.
                    (p1.normal().cross(p2.normal()), Vec3A::new(1.0, 1.0, 0.0))
                };
                // Offsetting the planes by r moves the intersection by r * n^-1 * mask; the error is
                // r * |n^-1 mask| - r, so r = max_error / (|n^-1 mask| - 1).
                let n = Mat3A::from_cols(p1.normal(), p2.normal(), n3).transpose();
                if n.determinant() == 0.0 {
                    // No intersection: the point cannot be moved back.
                    convex_radius = 0.0;
                    break;
                }
                let offset = (n.inverse() * offset_mask).length();
                convex_radius =
                    convex_radius.min(settings.max_error_convex_radius / (offset - 1.0));
            }
        }

        // Inner radius: distance from the center of mass to the closest plane (clamped against
        // round-off for flat hulls).
        let inner_radius = planes
            .iter()
            .fold(f32::MAX, |m, p| m.min(-p.constant()))
            .max(0.0);

        Ok(Self {
            center_of_mass,
            inertia,
            local_bounds,
            points,
            faces,
            planes,
            vertex_idx,
            convex_radius,
            volume,
            inner_radius,
            user_data: settings.user_data,
            material: settings.material.clone(),
            density: settings.density,
        })
    }

    /// Convex radius after reduction.
    pub fn convex_radius(&self) -> f32 {
        self.convex_radius
    }

    /// Face planes (one per face, relative to the center of mass).
    pub fn planes(&self) -> &[Plane] {
        &self.planes
    }

    pub fn num_points(&self) -> usize {
        self.points.len()
    }

    /// Hull vertex relative to the center of mass.
    pub fn point(&self, index: usize) -> Vec3A {
        self.points[index].position
    }

    pub fn num_faces(&self) -> usize {
        self.faces.len()
    }

    pub fn num_vertices_in_face(&self, face: usize) -> usize {
        self.faces[face].num_vertices as usize
    }

    /// Vertex indices of a face (counter clockwise, see [`point`](Self::point)).
    pub fn face_vertices(&self, face: usize) -> impl ExactSizeIterator<Item = usize> + '_ {
        self.face_vertex_slice(face).iter().map(|&v| v as usize)
    }

    fn face_vertex_slice(&self, face: usize) -> &[u8] {
        let f = self.faces[face];
        &self.vertex_idx[f.first_vertex as usize..(f.first_vertex + f.num_vertices) as usize]
    }

    /// Entry and exit fractions of the infinite ray, or `None` on a miss.
    fn cast_ray_helper(&self, ray: &RayCast) -> Option<(f32, f32)> {
        if self.faces.len() == 2 {
            // A flat hull: hit the plane, then test the polygon edges.
            let plane = self.planes[0];
            let n = plane.normal();
            let direction_projection = ray.direction.dot(n);
            if direction_projection.abs() < 1.0e-12 {
                return None;
            }
            let fraction = -(ray.origin.dot(n) + plane.constant()) / direction_projection;
            if !(0.0..=1.0).contains(&fraction) {
                return None;
            }
            let hit = ray.origin + fraction * ray.direction;
            let verts = self.face_vertex_slice(0);
            let mut p1 = self.points[*verts.last().unwrap() as usize].position;
            for &v in verts {
                let p2 = self.points[v as usize].position;
                if (p2 - p1).cross(hit - p1).dot(n) < 0.0 {
                    return None;
                }
                p1 = p2;
            }
            return Some((fraction, fraction));
        }

        // Clip the ray against all planes.
        let mut fractions_set = 0;
        let mut all_inside = true;
        let mut min_fraction = 0.0f32;
        let mut max_fraction = 1.0 + f32::EPSILON;
        for p in &self.planes {
            let n = p.normal();
            let distance_to_plane = ray.origin.dot(n) + p.constant();
            let is_outside = distance_to_plane > 0.0;
            all_inside &= !is_outside;
            let direction_projection = ray.direction.dot(n);
            if direction_projection.abs() >= 1.0e-12 {
                let fraction = -distance_to_plane / direction_projection;
                if direction_projection < 0.0 {
                    min_fraction = min_fraction.max(fraction);
                    fractions_set |= 1;
                } else {
                    max_fraction = max_fraction.min(fraction);
                    fractions_set |= 2;
                }
            } else if is_outside {
                // Parallel and outside this plane.
                return None;
            }
        }
        if fractions_set == 3 {
            (min_fraction <= max_fraction && max_fraction >= 0.0)
                .then_some((min_fraction, max_fraction))
        } else {
            // Ray parallel to all planes or of zero length: hit only if the origin is inside.
            all_inside.then_some((0.0, 1.0 + f32::EPSILON))
        }
    }

    fn shrunk_points(&self, scale: Vec3A) -> (StaticArray<Vec3A, MAX_POINTS_IN_HULL>, f32) {
        let mut out = StaticArray::new();
        if scale_helpers::is_not_scaled(scale) {
            let r = self.convex_radius;
            for point in &self.points {
                let n1 = self.planes[point.faces[0]].normal();
                let new_point = if point.num_faces == 1 {
                    point.position - n1 * r
                } else {
                    let p1 = self.planes[point.faces[0]].offset(-r);
                    let p2 = self.planes[point.faces[1]].offset(-r);
                    let p3 = if point.num_faces == 3 {
                        self.planes[point.faces[2]].offset(-r)
                    } else {
                        Plane::from_point_and_normal(point.position, p1.normal().cross(p2.normal()))
                    };
                    // Fall back to pushing back along the first plane.
                    Plane::intersect_planes(&p1, &p2, &p3)
                        .unwrap_or(point.position - p1.normal() * r)
                };
                out.push(new_point);
            }
            (out, r)
        } else {
            let r = scale_helpers::scale_convex_radius(self.convex_radius, scale);
            let inv_scale = scale.recip();
            for point in &self.points {
                let pos = scale * point.position;
                // Normals transform with the inverse transpose of the (diagonal) scale.
                let n1 = (inv_scale * self.planes[point.faces[0]].normal()).normalize();
                let new_point = if point.num_faces == 1 {
                    pos - n1 * r
                } else {
                    let n2 = (inv_scale * self.planes[point.faces[1]].normal()).normalize();
                    let p1 = Plane::from_point_and_normal(pos, n1).offset(-r);
                    let p2 = Plane::from_point_and_normal(pos, n2).offset(-r);
                    let p3 = if point.num_faces == 3 {
                        let n3 = (inv_scale * self.planes[point.faces[2]].normal()).normalize();
                        Plane::from_point_and_normal(pos, n3).offset(-r)
                    } else {
                        Plane::from_point_and_normal(pos, n1.cross(n2))
                    };
                    Plane::intersect_planes(&p1, &p2, &p3).unwrap_or(pos - n1 * r)
                };
                out.push(new_point);
            }
            (out, r)
        }
    }
}

/// Support function of a convex hull.
#[derive(Clone, Debug)]
pub struct HullSupport<'a> {
    kind: HullSupportKind<'a>,
}

// Inline points keep support queries allocation free.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug)]
enum HullSupportKind<'a> {
    /// Vertices moved inwards by the convex radius (inline, like Jolt's support buffer).
    Shrunk {
        points: StaticArray<Vec3A, MAX_POINTS_IN_HULL>,
        convex_radius: f32,
    },
    Full(&'a ConvexHullShape),
    FullScaled(&'a ConvexHullShape, Vec3A),
}

impl ConvexObject for HullSupport<'_> {
    fn support(&self, direction: Vec3A) -> Vec3A {
        fn best(points: impl Iterator<Item = Vec3A>, d: Vec3A) -> Vec3A {
            let mut best_dot = -f32::MAX;
            let mut best_point = Vec3A::ZERO;
            for p in points {
                let dot = p.dot(d);
                if dot > best_dot {
                    best_dot = dot;
                    best_point = p;
                }
            }
            best_point
        }
        match &self.kind {
            HullSupportKind::Shrunk { points, .. } => best(points.iter().copied(), direction),
            HullSupportKind::Full(s) => best(s.points.iter().map(|p| p.position), direction),
            HullSupportKind::FullScaled(s, scale) => {
                best(s.points.iter().map(|p| *scale * p.position), direction)
            }
        }
    }
}

impl SupportFunction for HullSupport<'_> {
    fn convex_radius(&self) -> f32 {
        match &self.kind {
            HullSupportKind::Shrunk { convex_radius, .. } => *convex_radius,
            _ => 0.0,
        }
    }
}

impl Shape for ConvexHullShape {
    fn collide_soft_body_vertices(
        &self,
        com_transform: &Affine3A,
        scale: Vec3A,
        vertices: &mut [crate::soft_body::SoftBodyVertex],
        colliding_shape_index: i32,
    ) {
        super::soft_body_vertices::convex_hull(
            self,
            com_transform,
            scale,
            vertices,
            colliding_shape_index,
        );
    }
    fn shape_type(&self) -> ShapeType {
        ShapeType::Convex
    }

    fn sub_type(&self) -> ShapeSubType {
        ShapeSubType::ConvexHull
    }

    fn user_data(&self) -> u64 {
        self.user_data
    }

    fn set_user_data(&mut self, user_data: u64) {
        self.user_data = user_data;
    }

    fn center_of_mass(&self) -> Vec3A {
        self.center_of_mass
    }

    fn local_bounds(&self) -> AABox {
        self.local_bounds
    }

    fn sub_shape_id_bits_recursive(&self) -> u32 {
        0
    }

    fn inner_radius(&self) -> f32 {
        self.inner_radius
    }

    fn mass_properties(&self) -> MassProperties {
        MassProperties {
            mass: self.density * self.volume,
            inertia: self.inertia * self.density,
        }
    }

    fn leaf_shape(&self, id: SubShapeId) -> Option<(&dyn Shape, SubShapeId)> {
        Some((self, id))
    }

    fn material(&self, _id: SubShapeId) -> &MaterialRef {
        material_or_default(&self.material)
    }

    /// Normal of the face whose plane is closest to the point.
    fn surface_normal(&self, id: SubShapeId, local_surface_position: Vec3A) -> Vec3A {
        debug_assert!(id.is_empty());
        let mut best_normal = self.planes[0].normal();
        let mut best_dist = self.planes[0].signed_distance(local_surface_position).abs();
        for plane in &self.planes[1..] {
            let dist = plane.signed_distance(local_surface_position).abs();
            if dist < best_dist {
                best_dist = dist;
                best_normal = plane.normal();
            }
        }
        best_normal
    }

    fn supporting_face(
        &self,
        id: SubShapeId,
        direction: Vec3A,
        scale: Vec3A,
        com_transform: &Affine3A,
        out: &mut SupportingFace,
    ) {
        debug_assert!(id.is_empty());
        out.clear();

        // Normals transform with 1 / scale (inverse transpose of a diagonal matrix).
        let inv_scale = scale.recip();
        let mut best_face = 0;
        let mut best_dot = f32::MAX;
        for (i, plane) in self.planes.iter().enumerate() {
            let n = inv_scale * plane.normal();
            let dot = n.dot(direction) / n.length();
            if dot < best_dot {
                best_dot = dot;
                best_face = i;
            }
        }

        let verts = self.face_vertex_slice(best_face);
        // Clipping adds vertices, so return at most half the capacity, skipping vertices if needed.
        let max_vertices = out.capacity() / 2;
        let step = (verts.len() + max_vertices) / max_vertices;
        let transform = *com_transform * Affine3A::from_scale(scale.into());
        if scale_helpers::is_inside_out(scale) {
            // Flip the winding.
            for &v in verts.iter().rev().step_by(step) {
                out.push(transform.transform_point3a(self.points[v as usize].position));
            }
        } else {
            for &v in verts.iter().step_by(step) {
                out.push(transform.transform_point3a(self.points[v as usize].position));
            }
        }
    }

    fn cast_ray(
        &self,
        ray: &RayCast,
        id_creator: SubShapeIdCreator,
        hit: &mut RayCastResult,
    ) -> bool {
        match self.cast_ray_helper(ray) {
            Some((min_fraction, _)) if min_fraction < hit.fraction => {
                hit.fraction = min_fraction;
                hit.sub_shape_id2 = id_creator.id();
                true
            }
            _ => false,
        }
    }

    fn cast_ray_with_collector(
        &self,
        ray: &RayCast,
        settings: &RayCastSettings,
        id_creator: SubShapeIdCreator,
        collector: &mut CastRayCollector,
        filter: &dyn ShapeFilter,
    ) {
        if !filter.should_collide(self, id_creator.id()) {
            return;
        }
        let Some((min_fraction, max_fraction)) = self.cast_ray_helper(ray) else {
            return;
        };
        if min_fraction >= collector.early_out_fraction() {
            return;
        }
        let mut hit = RayCastResult {
            sub_shape_id2: id_creator.id(),
            ..Default::default()
        };
        if settings.treat_convex_as_solid || min_fraction > 0.0 {
            hit.fraction = min_fraction;
            collector.add_hit(&hit);
        }
        if settings.back_face_mode_convex == BackFaceMode::CollideWithBackFaces
            && max_fraction < collector.early_out_fraction()
        {
            hit.fraction = max_fraction;
            collector.add_hit(&hit);
        }
    }

    fn collide_point(
        &self,
        point: Vec3A,
        id_creator: SubShapeIdCreator,
        collector: &mut CollidePointCollector,
        filter: &dyn ShapeFilter,
    ) {
        if !filter.should_collide(self, id_creator.id()) {
            return;
        }
        if self.planes.iter().all(|p| p.signed_distance(point) <= 0.0) {
            collector.add_hit(&CollidePointResult {
                sub_shape_id2: id_creator.id(),
                ..Default::default()
            });
        }
    }

    fn get_triangles(
        &self,
        _bounds: &AABox,
        position_com: Vec3A,
        rotation: Quat,
        scale: Vec3A,
        sink: &mut TriangleSink,
    ) {
        let transform = Affine3A::from_rotation_translation(rotation, position_com.into())
            * Affine3A::from_scale(scale.into());
        let inside_out = scale_helpers::is_inside_out(scale);
        let material = self.material(SubShapeId::EMPTY);
        let p = |v: u8| transform.transform_point3a(self.points[v as usize].position);
        for face in 0..self.faces.len() {
            // Triangle fan.
            let verts = self.face_vertex_slice(face);
            let v0 = p(verts[0]);
            for w in verts[1..].windows(2) {
                let (a, b) = (p(w[0]), p(w[1]));
                let tri = if inside_out { [v0, b, a] } else { [v0, a, b] };
                if sink(&tri, material) == ControlFlow::Break(()) {
                    return;
                }
            }
        }
    }

    fn stats(&self) -> ShapeStats {
        ShapeStats {
            size_bytes: size_of::<Self>()
                + self.points.len() * size_of::<Point>()
                + self.faces.len() * size_of::<Face>()
                + self.planes.len() * size_of::<Plane>()
                + self.vertex_idx.len(),
            num_triangles: self.faces.iter().map(|f| f.num_vertices as u32 - 2).sum(),
        }
    }

    fn submerged_volume(
        &self,
        com_transform: &Affine3A,
        scale: Vec3A,
        surface: &crate::geometry::Plane,
    ) -> crate::shape::SubmergedVolume {
        use crate::shape::{PolyhedronSubmergedVolumeCalculator, SubmergedPoint};
        let abs = scale.abs();
        let total_volume = self.volume * abs.x * abs.y * abs.z;
        let inside_out = scale_helpers::is_inside_out(scale);
        let mut buffer = [SubmergedPoint::default(); MAX_POINTS_IN_HULL];
        let transform = *com_transform * Affine3A::from_scale(scale.into());
        let mut calc = PolyhedronSubmergedVolumeCalculator::new(
            &transform,
            self.points.iter().map(|p| p.position),
            surface,
            &mut buffer,
        );
        let (submerged_volume, center_of_buoyancy) = if calc.are_all_above() {
            (0.0, Vec3A::ZERO)
        } else if calc.are_all_below() {
            (total_volume, com_transform.translation)
        } else {
            let reference = calc.reference_point_index();
            for f in &self.faces {
                let start = f.first_vertex as usize;
                let idx = &self.vertex_idx[start..start + f.num_vertices as usize];
                // A face through the reference point adds no volume.
                if idx.iter().any(|&v| v as usize == reference) {
                    continue;
                }
                for w in idx[1..].windows(2) {
                    let (i1, i2, i3) = (idx[0] as usize, w[0] as usize, w[1] as usize);
                    if inside_out {
                        calc.add_face(i1, i3, i2);
                    } else {
                        calc.add_face(i1, i2, i3);
                    }
                }
            }
            calc.result()
        };
        crate::shape::submerged_volume::draw_center_of_buoyancy(center_of_buoyancy);
        crate::shape::SubmergedVolume {
            total_volume,
            submerged_volume,
            center_of_buoyancy,
        }
    }

    fn volume(&self) -> f32 {
        self.volume
    }

    fn as_convex(&self) -> Option<&dyn ConvexShape> {
        Some(self)
    }
}

impl ConvexShape for ConvexHullShape {
    fn support_function(&self, mode: SupportMode, scale: Vec3A) -> ShapeSupport<'_> {
        let unscaled = scale_helpers::is_not_scaled(scale);
        let kind = if self.convex_radius == 0.0 || mode != SupportMode::ExcludeConvexRadius {
            // No radius to remove (Default includes it: hulls are sharp).
            if unscaled {
                HullSupportKind::Full(self)
            } else {
                HullSupportKind::FullScaled(self, scale)
            }
        } else {
            let (points, convex_radius) = self.shrunk_points(scale);
            HullSupportKind::Shrunk {
                points,
                convex_radius,
            }
        };
        ShapeSupport::Hull(HullSupport { kind })
    }

    fn density(&self) -> f32 {
        self.density
    }

    fn set_density(&mut self, density: f32) {
        self.density = density;
    }

    fn set_material(&mut self, material: Option<MaterialRef>) {
        self.material = material;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::material::default_material;
    use crate::math::{PI, is_close, unit_spherical};
    use crate::test_util::{assert_approx, assert_vec_approx};

    fn box_points(half_extent: Vec3A) -> Vec<Vec3A> {
        (0..8)
            .map(|i| {
                half_extent
                    * Vec3A::new(
                        if i & 1 != 0 { 1.0 } else { -1.0 },
                        if i & 2 != 0 { 1.0 } else { -1.0 },
                        if i & 4 != 0 { 1.0 } else { -1.0 },
                    )
            })
            .collect()
    }

    fn box_hull(half_extent: Vec3A, convex_radius: f32) -> ConvexHullShape {
        ConvexHullShape::new(&ConvexHullShapeSettings::with_convex_radius(
            box_points(half_extent),
            convex_radius,
        ))
        .expect("box hull")
    }

    fn sphere_hull(radius: f32) -> ConvexHullShape {
        let mut points = vec![Vec3A::new(0.0, radius, 0.0), Vec3A::new(0.0, -radius, 0.0)];
        for t in 1..8 {
            for p in 0..12 {
                points
                    .push(unit_spherical(PI * t as f32 / 8.0, 2.0 * PI * p as f32 / 12.0) * radius);
            }
        }
        ConvexHullShape::new(&ConvexHullShapeSettings::new(points)).expect("sphere hull")
    }

    const SCALES: [Vec3A; 3] = [
        Vec3A::ONE,
        Vec3A::new(2.0, 3.0, 0.5),
        Vec3A::new(-2.0, 3.0, 0.5),
    ];

    #[test]
    fn invalid_settings_report_errors() {
        let cube = box_points(Vec3A::ONE);
        assert!(
            ConvexHullShapeSettings::with_convex_radius(cube.clone(), -1.0)
                .create()
                .is_err()
        );
        assert!(
            ConvexHullShapeSettings::new(vec![Vec3A::ZERO, Vec3A::X])
                .create()
                .is_err()
        );
        assert!(ConvexHullShapeSettings::new(cube).create().is_ok());
    }

    #[test]
    fn surface_normal_is_the_normal_of_the_closest_face() {
        let hull = box_hull(Vec3A::new(1.0, 2.0, 3.0), 0.0);
        let n = |p: Vec3A| hull.surface_normal(SubShapeId::EMPTY, p);
        assert_vec_approx(n(Vec3A::new(1.0, 0.5, 0.5)), Vec3A::X, 1.0e-6);
        assert_vec_approx(n(Vec3A::new(-1.0, 0.5, 0.5)), -Vec3A::X, 1.0e-6);
        assert_vec_approx(n(Vec3A::new(0.5, 2.0, 0.5)), Vec3A::Y, 1.0e-6);
        assert_vec_approx(n(Vec3A::new(0.5, -2.0, 0.5)), -Vec3A::Y, 1.0e-6);
        assert_vec_approx(n(Vec3A::new(0.5, 0.5, 3.0)), Vec3A::Z, 1.0e-6);
        assert_vec_approx(n(Vec3A::new(0.5, 0.5, -3.0)), -Vec3A::Z, 1.0e-6);
    }

    #[test]
    fn support_function_with_and_without_convex_radius() {
        let half_extent = Vec3A::new(1.0, 2.0, 3.0);
        let direction = Vec3A::ONE;
        for convex_radius in [0.0, 0.05] {
            let hull = box_hull(half_extent, convex_radius);
            assert_approx(hull.convex_radius(), convex_radius, 1.0e-6);
            for scale in SCALES {
                let scaled_half_extent = scale.abs() * half_extent;
                let scaled_convex_radius =
                    scale_helpers::scale_convex_radius(hull.convex_radius(), scale);

                // Including the radius gives the original box.
                for mode in [SupportMode::IncludeConvexRadius, SupportMode::Default] {
                    let support = hull.support_function(mode, scale);
                    assert_eq!(support.convex_radius(), 0.0);
                    assert_vec_approx(support.support(direction), scaled_half_extent, 1.0e-5);
                    assert_vec_approx(support.support(-direction), -scaled_half_extent, 1.0e-5);
                }

                // Excluding it gives the box shrunk by the radius.
                let support = hull.support_function(SupportMode::ExcludeConvexRadius, scale);
                assert_approx(support.convex_radius(), scaled_convex_radius, 1.0e-6);
                let shrunk = scaled_half_extent - Vec3A::splat(scaled_convex_radius);
                assert_vec_approx(support.support(direction), shrunk, 1.0e-5);
                assert_vec_approx(support.support(-direction), -shrunk, 1.0e-5);
            }
        }
    }

    #[test]
    fn supporting_face_matches_the_box_face() {
        let half_extent = Vec3A::new(1.0, 2.0, 3.0);
        let hull = box_hull(half_extent, 0.0);
        let box_shape = crate::shape::BoxShape::new(half_extent, 0.0);
        let transform = Affine3A::from_rotation_translation(
            Quat::from_rotation_y(0.1 * PI),
            glam::Vec3::new(1.0, 2.0, 3.0),
        );
        let directions = [
            Vec3A::X,
            -Vec3A::X,
            Vec3A::Y,
            -Vec3A::Y,
            Vec3A::new(0.1, 0.2, 1.0),
            Vec3A::new(0.1, 0.2, -1.0),
        ];
        for scale in SCALES {
            for direction in directions {
                let mut hull_face = SupportingFace::new();
                hull.supporting_face(
                    SubShapeId::EMPTY,
                    direction,
                    scale,
                    &transform,
                    &mut hull_face,
                );

                let mut box_face = SupportingFace::new();
                box_shape.supporting_face(
                    SubShapeId::EMPTY,
                    direction,
                    scale,
                    &transform,
                    &mut box_face,
                );

                assert_eq!(hull_face.len(), 4);
                assert_eq!(hull_face.len(), box_face.len());
                for v in hull_face.iter() {
                    assert!(box_face.iter().any(|v2| is_close(*v, *v2, 1.0e-8)));
                }

                let hull_normal = (hull_face[1] - hull_face[0]).cross(hull_face[2] - hull_face[0]);
                let box_normal = (box_face[1] - box_face[0]).cross(box_face[2] - box_face[0]);
                assert!(hull_normal.dot(box_normal) > 0.0);
            }
        }
    }

    #[test]
    fn flat_hull_is_hit_from_both_sides_inside_its_polygon() {
        let points = vec![
            Vec3A::new(-1.0, 0.0, -1.0),
            Vec3A::new(1.0, 0.0, -1.0),
            Vec3A::new(1.0, 0.0, 1.0),
            Vec3A::new(-1.0, 0.0, 1.0),
        ];
        let hull = ConvexHullShape::new(&ConvexHullShapeSettings::with_convex_radius(points, 0.0))
            .unwrap();
        assert_eq!(hull.num_faces(), 2);

        let cast = |origin: Vec3A, direction: Vec3A| {
            let mut hit = RayCastResult::default();
            hull.cast_ray(
                &RayCast::new(origin, direction),
                SubShapeIdCreator::new(),
                &mut hit,
            )
            .then_some(hit.fraction)
        };

        for y in [1.0f32, -1.0] {
            for xz in [
                Vec3A::ZERO,
                Vec3A::new(0.9, 0.0, 0.0),
                Vec3A::new(-0.9, 0.0, 0.0),
                Vec3A::new(0.0, 0.0, 0.9),
                Vec3A::new(0.0, 0.0, -0.9),
                Vec3A::new(0.9, 0.0, 0.9),
                Vec3A::new(-0.9, 0.0, -0.9),
            ] {
                let fraction = cast(xz + Vec3A::new(0.0, y, 0.0), Vec3A::new(0.0, -2.0 * y, 0.0));
                assert_approx(fraction.expect("hit"), 0.5, 1.0e-6);
            }
        }

        // Outside the polygon.
        for xz in [
            Vec3A::new(1.1, 0.0, 0.0),
            Vec3A::new(-1.1, 0.0, 0.0),
            Vec3A::new(0.0, 0.0, 1.1),
            Vec3A::new(0.0, 0.0, -1.1),
            Vec3A::new(1.1, 0.0, 1.1),
            Vec3A::new(-1.1, 0.0, -1.1),
        ] {
            assert_eq!(cast(xz + Vec3A::Y, Vec3A::new(0.0, -2.0, 0.0)), None);
        }

        // Too short or pointing away.
        assert_eq!(cast(Vec3A::Y, Vec3A::new(0.0, -0.5, 0.0)), None);
        assert_eq!(cast(Vec3A::Y, Vec3A::new(0.0, 2.0, 0.0)), None);

        // Parallel to the plane.
        assert_eq!(
            cast(Vec3A::new(-2.0, 0.0, 0.0), Vec3A::new(4.0, 0.0, 0.0)),
            None
        );
    }

    #[test]
    fn triangles_cover_the_surface_facing_outwards() {
        let half_extent = Vec3A::new(1.0, 2.0, 3.0);
        for hull in [box_hull(half_extent, 0.0), sphere_hull(2.0)] {
            let stats = hull.stats();
            assert!(stats.size_bytes > size_of::<ConvexHullShape>());

            for scale in SCALES {
                let position = Vec3A::new(1.0, 2.0, 3.0);
                let rotation = Quat::from_rotation_y(0.1 * PI);
                let mut total_triangles = 0;
                let mut total_area = 0.0;
                hull.get_triangles(&AABox::biggest(), position, rotation, scale, &mut |t, m| {
                    assert!(Arc::ptr_eq(m, default_material()));
                    let normal = (t[1] - t[0]).cross(t[2] - t[0]);
                    assert!(normal.dot((t[0] + t[1] + t[2]) / 3.0 - position) > 0.0);
                    total_area += 0.5 * normal.length();
                    total_triangles += 1;
                    ControlFlow::Continue(())
                });
                assert_eq!(total_triangles, stats.num_triangles);

                if hull.num_points() == 8 {
                    let size = 2.0 * scale.abs() * half_extent;
                    let expected = 2.0 * (size.x * size.y + size.y * size.z + size.z * size.x);
                    assert_approx(total_area, expected, 1.0e-3 * expected);
                }
            }
        }
    }

    #[test]
    fn box_hull_mass_properties_match_a_solid_box() {
        let density = 1.5;
        let points = vec![
            Vec3A::new(5.0, 6.0, 7.0),
            Vec3A::new(5.0, 6.0, 14.0),
            Vec3A::new(5.0, 12.0, 7.0),
            Vec3A::new(5.0, 12.0, 14.0),
            Vec3A::new(10.0, 6.0, 7.0),
            Vec3A::new(10.0, 6.0, 14.0),
            Vec3A::new(10.0, 12.0, 7.0),
            Vec3A::new(10.0, 12.0, 14.0),
        ];
        let mut settings = ConvexHullShapeSettings::new(points);
        settings.density = density;
        let shape = settings.create().unwrap();

        assert_vec_approx(shape.center_of_mass(), Vec3A::new(7.5, 9.0, 10.5), 1.0e-5);

        let reference = MassProperties::solid_box(Vec3A::new(5.0, 6.0, 7.0), density);
        assert_approx(reference.mass, 5.0 * 6.0 * 7.0 * density, 1.0e-6);

        let m = shape.mass_properties();
        assert_approx(m.mass, reference.mass, 1.0e-6);
        for c in 0..3 {
            assert!(is_close(m.inertia.col(c), reference.inertia.col(c), 1.0e-8));
        }

        assert_approx(shape.inner_radius(), 2.5, 1.0e-6);
    }

    fn off_center_box_hull() -> ConvexHullShape {
        let points = [
            (-2.0, -4.0, -6.0),
            (-2.0, -4.0, 7.0),
            (-2.0, 5.0, -6.0),
            (-2.0, 5.0, 7.0),
            (3.0, -4.0, -6.0),
            (3.0, -4.0, 7.0),
            (3.0, 5.0, -6.0),
            (3.0, 5.0, 7.0),
        ];
        let points = points
            .iter()
            .map(|&(x, y, z)| Vec3A::new(x, y, z))
            .collect();
        ConvexHullShape::new(&ConvexHullShapeSettings::new(points)).unwrap()
    }

    #[test]
    fn rays_hit_off_center_box_hull_and_miss_beside_it() {
        use crate::shape::test_helpers::{check_ray_miss, check_rays};
        let hull = off_center_box_hull();
        check_rays(&hull, Vec3A::new(-2.0, 0.0, 0.0), Vec3A::new(3.0, 0.0, 0.0));
        check_rays(&hull, Vec3A::new(0.0, -4.0, 0.0), Vec3A::new(0.0, 5.0, 0.0));
        check_rays(&hull, Vec3A::new(0.0, 0.0, -6.0), Vec3A::new(0.0, 0.0, 7.0));

        check_ray_miss(&hull, Vec3A::new(-3.0, -5.0, 0.0), Vec3A::Y);
        check_ray_miss(&hull, Vec3A::new(-3.0, 0.0, 0.0), Vec3A::Y);
        check_ray_miss(&hull, Vec3A::new(-3.0, 6.0, 0.0), Vec3A::Y);
    }

    #[test]
    fn points_inside_off_center_box_hull_hit_and_outside_miss() {
        use crate::shape::test_helpers::{
            CUBE_AND_ZERO_PROBES, CUBE_PROBES, check_point_inside, check_point_outside,
        };
        let half = Vec3A::new(0.1, 0.2, 0.3);
        let offset = Vec3A::new(10.0, 11.0, 12.0);
        let points = box_points(Vec3A::ONE)
            .into_iter()
            .map(|p| offset + p * half)
            .collect();
        let hull = ConvexHullShapeSettings::new(points).create().unwrap();
        for p in CUBE_AND_ZERO_PROBES {
            check_point_inside(&*hull, offset + 0.99 * half * p);
        }
        for p in CUBE_PROBES {
            check_point_outside(&*hull, offset + 1.01 * half * p);
        }
    }

    #[test]
    fn hull_of_capsule_support_points_has_slightly_less_mass_and_inertia() {
        use crate::math::unit_sphere;
        use crate::shape::CapsuleShape;
        let (half_height, radius) = (5.0f32, 3.0f32);
        let mut capsule = CapsuleShape::new(half_height, radius);
        capsule.set_density(7.0);
        let mp_capsule = capsule.mass_properties();

        let mass_cylinder = 2.0 * half_height * PI * radius * radius * 7.0;
        let mass_sphere = 4.0 / 3.0 * PI * radius.powi(3) * 7.0;
        assert_approx(
            mp_capsule.mass,
            mass_cylinder + mass_sphere,
            1.0e-6 * mp_capsule.mass,
        );

        let support = capsule.support_function(SupportMode::IncludeConvexRadius, Vec3A::ONE);
        let points = unit_sphere().iter().map(|&v| support.support(v)).collect();
        let mut settings = ConvexHullShapeSettings::new(points);
        settings.density = 7.0;
        let mp_hull = settings.create().unwrap().mass_properties();

        let mass_error = (mp_hull.mass - mp_capsule.mass) / mp_capsule.mass;
        assert!(mass_error > -0.05 && mass_error < 0.0, "{mass_error}");
        let at = |m: &Mat3A, i: usize, j: usize| m.col(j)[i];
        for i in 0..3 {
            for j in 0..3 {
                if i == j {
                    let e = (at(&mp_hull.inertia, i, j) - at(&mp_capsule.inertia, i, j))
                        / at(&mp_capsule.inertia, i, j);
                    assert!(e > -0.05 && e < 0.0, "{e}");
                } else {
                    assert_eq!(at(&mp_capsule.inertia, i, j), 0.0);
                    assert_approx(at(&mp_hull.inertia, i, j) / mp_hull.mass, 0.0, 1.0e-3);
                }
            }
        }
    }
}

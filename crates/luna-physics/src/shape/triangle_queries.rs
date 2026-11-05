//! Queries shared by the triangle based shapes (mesh, height field). Each shape walks its own
//! bounding volume hierarchy and hands every triangle that may be hit to a [`TriangleVisitor`];
//! the visitors here implement rays, shape collision, shape casts, triangle collection and soft
//! body vertices once for both.

use crate::collision::{
    BackFaceMode, CastConvexVsTriangles, CastRayCollector, CastShapeCollector,
    CastSphereVsTriangles, CollideConvexVsTriangles, CollideShapeCollector, CollideShapeSettings,
    CollideSoftBodyVerticesVsTriangles, CollideSphereVsTriangles, CollisionCollector,
    DispatchTable, RayCast, RayCastResult, RayCastSettings, ShapeCast, ShapeCastSettings,
    ShapeFilter, reversed_cast_shape, reversed_collide_shape,
};
use crate::debug::Color;
use crate::geometry::aabox4::{Bounds4, mask_to_distances};
use crate::geometry::ray::{RayInvDirection, ray_triangle};
use crate::geometry::{AABox, OrientedBox};
use crate::math::{Affine3A, Quat, Vec3A, Vec4, inverse_rotation_translation, to_rvec3, to_vec3a};
use crate::shape::{
    Shape, ShapeSubType, SphereShape, SubShapeId, SubShapeIdCreator, TriangleSink, scale_helpers,
};
use crate::soft_body::SoftBodyVertex;

/// Receives the triangles of a hierarchy walk and steers which parts are visited.
pub(crate) trait TriangleVisitor {
    /// Entry distance of the query into 4 boxes (unscaled shape space), `f32::MAX` for a miss.
    fn test_bounds(&self, bounds: &Bounds4) -> Vec4;
    /// Boxes with an entry distance below this are visited.
    fn early_out(&self) -> f32 {
        f32::MAX
    }
    /// A triangle (unscaled, counter clockwise from the front) with its active edge bits.
    fn visit_triangle(&mut self, v: [Vec3A; 3], active_edges: u8, id: SubShapeId);
    /// True when no better hit can be found anymore.
    fn should_abort(&self) -> bool;
    /// 4 boxes a height field walk is about to test: of its quarter blocks (`leaf`) or of its
    /// grid cells.
    fn draw_bounds(&self, _bounds: &Bounds4, _leaf: bool) {}
}

fn draws_walk(s: &crate::debug::StepDrawSettings) -> bool {
    s.height_field_walk
}

/// Passes a height field walk on to `inner` and draws it: the boxes tested and the triangles
/// visited, placed by `transform` (unscaled shape space to the query's space).
struct DrawWalk<'a, V> {
    inner: &'a mut V,
    transform: Affine3A,
}

impl<V: TriangleVisitor> TriangleVisitor for DrawWalk<'_, V> {
    fn test_bounds(&self, bounds: &Bounds4) -> Vec4 {
        self.inner.test_bounds(bounds)
    }
    fn early_out(&self) -> f32 {
        self.inner.early_out()
    }
    fn visit_triangle(&mut self, v: [Vec3A; 3], active_edges: u8, id: SubShapeId) {
        crate::debug::query_draw(draws_walk, |r, base| {
            let [a, b, c] = v.map(|p| base + to_rvec3(self.transform.transform_point3a(p)));
            r.draw_wire_triangle(a, b, c, Color::WHITE);
        });
        self.inner.visit_triangle(v, active_edges, id);
    }
    fn should_abort(&self) -> bool {
        self.inner.should_abort()
    }
    fn draw_bounds(&self, bounds: &Bounds4, leaf: bool) {
        let invalid = bounds.invalid_mask();
        let color = if leaf { Color::YELLOW } else { Color::GREEN };
        crate::debug::query_draw(draws_walk, |r, base| {
            let m = Affine3A::from_translation(to_vec3a(base).into()) * self.transform;
            for i in (0..4).filter(|i| invalid & (1 << i) == 0) {
                let b = AABox::new(
                    Vec3A::new(bounds.min_x[i], bounds.min_y[i], bounds.min_z[i]),
                    Vec3A::new(bounds.max_x[i], bounds.max_y[i], bounds.max_z[i]),
                );
                r.draw_wire_box_transformed(&m, &b, color);
            }
        });
    }
}

/// Walks the triangles of `shape` for `visitor`. While the query running on this thread draws
/// height field walks, a height field's walk is drawn, placed by `transform` and `scale`.
fn walk<T: WalkTriangles, V: TriangleVisitor>(
    shape: &T,
    id_creator: SubShapeIdCreator,
    visitor: &mut V,
    transform: &Affine3A,
    scale: Vec3A,
) {
    if shape.sub_type() == ShapeSubType::HeightField && crate::debug::query_draws(draws_walk) {
        let transform = *transform * Affine3A::from_scale(scale.into());
        shape.walk_triangles(
            id_creator,
            &mut DrawWalk {
                inner: visitor,
                transform,
            },
        );
    } else {
        shape.walk_triangles(id_creator, visitor);
    }
}

/// A shape made of triangles that can walk them for a visitor.
pub(crate) trait WalkTriangles: Shape {
    fn walk_triangles<V: TriangleVisitor>(&self, id_creator: SubShapeIdCreator, visitor: &mut V);
}

/// Closest ray hit; triangles are double sided.
struct CastRayVisitor<'a> {
    ray: RayCast,
    inv_direction: RayInvDirection,
    hit: &'a mut RayCastResult,
    found: bool,
}

impl TriangleVisitor for CastRayVisitor<'_> {
    fn test_bounds(&self, bounds: &Bounds4) -> Vec4 {
        bounds.ray_fractions(self.ray.origin, &self.inv_direction)
    }
    fn early_out(&self) -> f32 {
        self.hit.fraction
    }
    fn visit_triangle(&mut self, [v0, v1, v2]: [Vec3A; 3], _: u8, id: SubShapeId) {
        let fraction = ray_triangle(self.ray.origin, self.ray.direction, v0, v1, v2);
        if fraction < self.hit.fraction {
            self.hit.fraction = fraction;
            self.hit.sub_shape_id2 = id;
            self.found = true;
        }
    }
    fn should_abort(&self) -> bool {
        self.hit.fraction <= 0.0
    }
}

pub(crate) fn cast_ray<T: WalkTriangles>(
    shape: &T,
    ray: &RayCast,
    id_creator: SubShapeIdCreator,
    hit: &mut RayCastResult,
) -> bool {
    let mut visitor = CastRayVisitor {
        ray: *ray,
        inv_direction: RayInvDirection::new(ray.direction),
        hit,
        found: false,
    };
    shape.walk_triangles(id_creator, &mut visitor);
    visitor.found
}

/// Every ray hit, optionally skipping back faces.
struct CastRayCollectorVisitor<'a, 'c> {
    ray: RayCast,
    inv_direction: RayInvDirection,
    back_face_mode: BackFaceMode,
    collector: &'a mut CastRayCollector<'c>,
}

impl TriangleVisitor for CastRayCollectorVisitor<'_, '_> {
    fn test_bounds(&self, bounds: &Bounds4) -> Vec4 {
        bounds.ray_fractions(self.ray.origin, &self.inv_direction)
    }
    fn early_out(&self) -> f32 {
        self.collector.early_out_fraction()
    }
    fn visit_triangle(&mut self, [v0, v1, v2]: [Vec3A; 3], _: u8, id: SubShapeId) {
        if self.back_face_mode == BackFaceMode::IgnoreBackFaces
            && (v2 - v0).cross(v1 - v0).dot(self.ray.direction) < 0.0
        {
            return;
        }
        let fraction = ray_triangle(self.ray.origin, self.ray.direction, v0, v1, v2);
        if fraction < self.collector.early_out_fraction() {
            self.collector.add_hit(&RayCastResult {
                fraction,
                sub_shape_id2: id,
                ..Default::default()
            });
        }
    }
    fn should_abort(&self) -> bool {
        self.collector.should_early_out()
    }
}

pub(crate) fn cast_ray_with_collector<T: WalkTriangles>(
    shape: &T,
    ray: &RayCast,
    settings: &RayCastSettings,
    id_creator: SubShapeIdCreator,
    collector: &mut CastRayCollector,
    filter: &dyn ShapeFilter,
) {
    if !filter.should_collide(shape, id_creator.id()) {
        return;
    }
    shape.walk_triangles(
        id_creator,
        &mut CastRayCollectorVisitor {
            ray: *ray,
            inv_direction: RayInvDirection::new(ray.direction),
            back_face_mode: settings.back_face_mode_triangles,
            collector,
        },
    );
}

/// Sends the triangles in an oriented box to a sink.
struct GetTrianglesVisitor<'a, 's, S: Shape> {
    shape: &'a S,
    local_box: OrientedBox,
    scale: Vec3A,
    local_to_world: Affine3A,
    inside_out: bool,
    sink: &'a mut TriangleSink<'s>,
    stopped: bool,
}

impl<S: Shape> TriangleVisitor for GetTrianglesVisitor<'_, '_, S> {
    fn test_bounds(&self, bounds: &Bounds4) -> Vec4 {
        mask_to_distances(
            bounds
                .scaled(self.scale)
                .overlaps_oriented_box(&self.local_box),
        )
    }
    fn visit_triangle(&mut self, [v0, v1, v2]: [Vec3A; 3], _: u8, id: SubShapeId) {
        let p = |v: Vec3A| self.local_to_world.transform_point3a(v);
        let triangle = if self.inside_out {
            [p(v0), p(v2), p(v1)]
        } else {
            [p(v0), p(v1), p(v2)]
        };
        self.stopped = (self.sink)(&triangle, self.shape.material(id)).is_break();
    }
    fn should_abort(&self) -> bool {
        self.stopped
    }
}

pub(crate) fn get_triangles<T: WalkTriangles>(
    shape: &T,
    bounds: &AABox,
    position_com: Vec3A,
    rotation: Quat,
    scale: Vec3A,
    sink: &mut TriangleSink,
) {
    let com = Affine3A::from_rotation_translation(rotation, position_com.into());
    let mut visitor = GetTrianglesVisitor {
        shape,
        local_box: OrientedBox::from_aabox(&inverse_rotation_translation(&com), bounds),
        scale,
        local_to_world: com * Affine3A::from_scale(scale.into()),
        inside_out: scale_helpers::is_inside_out(scale),
        sink,
        stopped: false,
    };
    shape.walk_triangles(SubShapeIdCreator::new(), &mut visitor);
}

/// Deepest collision plane of soft body vertices, one vertex per walk.
struct SoftBodyVisitor(CollideSoftBodyVerticesVsTriangles);

impl TriangleVisitor for SoftBodyVisitor {
    fn test_bounds(&self, bounds: &Bounds4) -> Vec4 {
        bounds
            .scaled(self.0.scale())
            .distance_sq_to_point(self.0.local_position)
    }
    fn early_out(&self) -> f32 {
        self.0.closest_distance_sq
    }
    fn visit_triangle(&mut self, [v0, v1, v2]: [Vec3A; 3], _: u8, _: SubShapeId) {
        self.0.process_triangle(v0, v1, v2);
    }
    fn should_abort(&self) -> bool {
        false
    }
}

pub(crate) fn collide_soft_body_vertices<T: WalkTriangles>(
    shape: &T,
    com_transform: &Affine3A,
    scale: Vec3A,
    vertices: &mut [SoftBodyVertex],
    colliding_shape_index: i32,
) {
    let mut visitor = SoftBodyVisitor(CollideSoftBodyVerticesVsTriangles::new(
        com_transform,
        scale,
    ));
    for vertex in vertices.iter_mut().filter(|v| v.inv_mass > 0.0) {
        visitor.0.start_vertex(vertex);
        shape.walk_triangles(SubShapeIdCreator::new(), &mut visitor);
        visitor.0.finish_vertex(vertex, colliding_shape_index);
    }
}

struct CollideConvexVisitor<'a, 'c> {
    collider: CollideConvexVsTriangles<'a, 'c>,
    scale2: Vec3A,
    bounds1: AABox,
}

impl TriangleVisitor for CollideConvexVisitor<'_, '_> {
    fn test_bounds(&self, bounds: &Bounds4) -> Vec4 {
        mask_to_distances(bounds.scaled(self.scale2).overlaps_box(&self.bounds1))
    }
    fn visit_triangle(&mut self, [v0, v1, v2]: [Vec3A; 3], active_edges: u8, id: SubShapeId) {
        self.collider.collide(v0, v1, v2, active_edges, id);
    }
    fn should_abort(&self) -> bool {
        self.collider.collector().should_early_out()
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn collide_convex_vs<T: WalkTriangles>(
    shape1: &dyn Shape,
    shape2: &dyn Shape,
    scale1: Vec3A,
    scale2: Vec3A,
    transform1: &Affine3A,
    transform2: &Affine3A,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    settings: &CollideShapeSettings,
    collector: &mut CollideShapeCollector,
    _filter: &dyn ShapeFilter,
) {
    let shape2 = shape2
        .downcast_ref::<T>()
        .expect("shape 2 has the registered type");
    let convex = shape1.as_convex().expect("shape 1 must be convex");
    let collider = CollideConvexVsTriangles::new(
        convex,
        scale1,
        scale2,
        transform1,
        transform2,
        id_creator1.id(),
        settings,
        collector,
    );
    let bounds1 = collider.bounds_of1_in_space_of2();
    let mut visitor = CollideConvexVisitor {
        collider,
        scale2,
        bounds1,
    };
    walk(shape2, id_creator2, &mut visitor, transform2, scale2);
}

struct CollideSphereVisitor<'a, 'c> {
    collider: CollideSphereVsTriangles<'a, 'c>,
    scale2: Vec3A,
    center: Vec3A,
    radius_sq: f32,
}

impl TriangleVisitor for CollideSphereVisitor<'_, '_> {
    fn test_bounds(&self, bounds: &Bounds4) -> Vec4 {
        mask_to_distances(
            bounds
                .scaled(self.scale2)
                .overlaps_sphere(self.center, self.radius_sq),
        )
    }
    fn visit_triangle(&mut self, [v0, v1, v2]: [Vec3A; 3], active_edges: u8, id: SubShapeId) {
        self.collider.collide(v0, v1, v2, active_edges, id);
    }
    fn should_abort(&self) -> bool {
        self.collider.collector().should_early_out()
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn collide_sphere_vs<T: WalkTriangles>(
    shape1: &dyn Shape,
    shape2: &dyn Shape,
    scale1: Vec3A,
    scale2: Vec3A,
    transform1: &Affine3A,
    transform2: &Affine3A,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    settings: &CollideShapeSettings,
    collector: &mut CollideShapeCollector,
    _filter: &dyn ShapeFilter,
) {
    let shape2 = shape2
        .downcast_ref::<T>()
        .expect("shape 2 has the registered type");
    let sphere = shape1
        .downcast_ref::<SphereShape>()
        .expect("shape 1 must be a sphere");
    let collider = CollideSphereVsTriangles::new(
        sphere,
        scale1,
        scale2,
        transform1,
        transform2,
        id_creator1.id(),
        settings,
        collector,
    );
    let (center, radius_sq) = collider.sphere_in_space_of2();
    let mut visitor = CollideSphereVisitor {
        collider,
        scale2,
        center,
        radius_sq,
    };
    walk(shape2, id_creator2, &mut visitor, transform2, scale2);
}

struct CastConvexVisitor<'a, 'c> {
    caster: CastConvexVsTriangles<'a, 'c>,
    scale: Vec3A,
    inv_direction: RayInvDirection,
    box_center: Vec3A,
    box_extent: Vec3A,
}

impl TriangleVisitor for CastConvexVisitor<'_, '_> {
    fn test_bounds(&self, bounds: &Bounds4) -> Vec4 {
        bounds
            .scaled(self.scale)
            .enlarged(self.box_extent)
            .ray_fractions(self.box_center, &self.inv_direction)
    }
    fn early_out(&self) -> f32 {
        // Hits at fraction 0 carry their penetration as a negative fraction; boxes entered
        // before the start must still be visited for them.
        self.caster.collector().positive_early_out_fraction()
    }
    fn visit_triangle(&mut self, [v0, v1, v2]: [Vec3A; 3], active_edges: u8, id: SubShapeId) {
        self.caster.cast(v0, v1, v2, active_edges, id);
    }
    fn should_abort(&self) -> bool {
        self.caster.collector().should_early_out()
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn cast_convex_vs<T: WalkTriangles>(
    shape_cast: &ShapeCast,
    settings: &ShapeCastSettings,
    shape: &dyn Shape,
    scale: Vec3A,
    _filter: &dyn ShapeFilter,
    transform2: &Affine3A,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    collector: &mut CastShapeCollector,
) {
    let shape = shape
        .downcast_ref::<T>()
        .expect("shape has the registered type");
    let bounds = shape_cast.shape_world_bounds;
    let mut visitor = CastConvexVisitor {
        caster: CastConvexVsTriangles::new(
            shape_cast,
            settings,
            scale,
            transform2,
            id_creator1,
            collector,
        ),
        scale,
        inv_direction: RayInvDirection::new(shape_cast.direction),
        box_center: bounds.center(),
        box_extent: bounds.extent() + Vec3A::splat(settings.extra_convex_radius),
    };
    walk(shape, id_creator2, &mut visitor, transform2, scale);
}

struct CastSphereVisitor<'a, 'c> {
    caster: CastSphereVsTriangles<'a, 'c>,
    scale: Vec3A,
    inv_direction: RayInvDirection,
    start: Vec3A,
    radius: f32,
}

impl TriangleVisitor for CastSphereVisitor<'_, '_> {
    fn test_bounds(&self, bounds: &Bounds4) -> Vec4 {
        bounds
            .scaled(self.scale)
            .enlarged(Vec3A::splat(self.radius))
            .ray_fractions(self.start, &self.inv_direction)
    }
    fn early_out(&self) -> f32 {
        self.caster.collector().positive_early_out_fraction()
    }
    fn visit_triangle(&mut self, [v0, v1, v2]: [Vec3A; 3], active_edges: u8, id: SubShapeId) {
        self.caster.cast(v0, v1, v2, active_edges, id);
    }
    fn should_abort(&self) -> bool {
        self.caster.collector().should_early_out()
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn cast_sphere_vs<T: WalkTriangles>(
    shape_cast: &ShapeCast,
    settings: &ShapeCastSettings,
    shape: &dyn Shape,
    scale: Vec3A,
    _filter: &dyn ShapeFilter,
    transform2: &Affine3A,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    collector: &mut CastShapeCollector,
) {
    let shape = shape
        .downcast_ref::<T>()
        .expect("shape has the registered type");
    let caster = CastSphereVsTriangles::new(
        shape_cast,
        settings,
        scale,
        transform2,
        id_creator1,
        collector,
    );
    let (start, radius) = caster.sphere();
    let mut visitor = CastSphereVisitor {
        caster,
        scale,
        inv_direction: RayInvDirection::new(shape_cast.direction),
        start,
        radius,
    };
    walk(shape, id_creator2, &mut visitor, transform2, scale);
}

/// Registers convex shapes (with a sphere fast path) against triangle shape `T` both ways.
pub(crate) fn register<T: WalkTriangles>(table: &mut DispatchTable, sub_type: ShapeSubType) {
    for s in ShapeSubType::CONVEX {
        table.register_collide(s, sub_type, collide_convex_vs::<T>);
        table.register_cast(s, sub_type, cast_convex_vs::<T>);
        table.register_collide(sub_type, s, reversed_collide_shape);
        table.register_cast(sub_type, s, reversed_cast_shape);
    }
    table.register_collide(ShapeSubType::Sphere, sub_type, collide_sphere_vs::<T>);
    table.register_cast(ShapeSubType::Sphere, sub_type, cast_sphere_vs::<T>);
}

/// Treats the shape as closed: a point is inside when a ray upwards crosses an odd number of
/// triangles.
pub(crate) fn collide_point_using_ray_cast(
    shape: &dyn Shape,
    point: Vec3A,
    id_creator: SubShapeIdCreator,
    collector: &mut crate::collision::CollidePointCollector,
    filter: &dyn ShapeFilter,
) {
    struct HitCounter {
        count: u32,
        last: SubShapeId,
    }
    impl CollisionCollector<RayCastResult> for HitCounter {
        fn add_hit(&mut self, hit: &RayCastResult) {
            self.count += 1;
            self.last = hit.sub_shape_id2;
        }
        fn early_out_fraction(&self) -> f32 {
            1.0 + f32::EPSILON
        }
        fn reset_early_out_fraction(&mut self, _: f32) {}
    }

    let bounds = shape.local_bounds();
    if !bounds.contains(point) {
        return;
    }
    let mut settings = RayCastSettings::default();
    settings.set_back_face_mode(BackFaceMode::CollideWithBackFaces);
    let mut counter = HitCounter {
        count: 0,
        last: SubShapeId::EMPTY,
    };
    // 10% longer than the bounds are high.
    let ray = RayCast::new(point, Vec3A::new(0.0, 1.1 * bounds.size().y, 0.0));
    shape.cast_ray_with_collector(&ray, &settings, id_creator, &mut counter, filter);
    if counter.count % 2 == 1 {
        collector.add_hit(&crate::collision::CollidePointResult {
            sub_shape_id2: counter.last,
            ..Default::default()
        });
    }
}

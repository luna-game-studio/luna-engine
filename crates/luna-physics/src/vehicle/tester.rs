//! How a wheel finds the ground: a ray, a sphere cast or a cylinder cast along the suspension.

use std::fmt::Debug;
use std::sync::Arc;

use crate::body::{Body, BodyFilter, BodyId, IgnoreSingleBodyFilter};
use crate::collision::{
    CollisionCollector, CollisionResult, DefaultShapeFilter, RayCastResult, RayCastSettings,
    ShapeCast, ShapeCastResult, ShapeCastSettings,
};
use crate::layers::{
    BroadPhaseLayerFilter, DefaultBroadPhaseLayerFilter, DefaultObjectLayerFilter, ObjectLayer,
    ObjectLayerFilter,
};
use crate::math::{Affine3A, RVec3, Vec3A, cos, to_rvec3};
use crate::query::RRayCast;
use crate::shape::{CylinderShape, SphereShape, SubShapeId};
use crate::vehicle::VehicleConstraint;
use crate::vehicle::constraint::normalized;
use crate::world::PhysicsWorld;

/// Where a wheel touches the ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelContact {
    pub body: BodyId,
    pub sub_shape_id: SubShapeId,
    /// World space contact point.
    pub position: RVec3,
    /// Points away from the ground.
    pub normal: Vec3A,
    /// New suspension length, in [0, suspension max length].
    pub suspension_length: f32,
}

/// Finds the ground under the wheels of a vehicle.
pub trait VehicleCollisionTester: Debug + Send + Sync {
    /// Tests wheel `wheel_index` along its suspension from `origin` (the attachment point) in
    /// `direction` (unit, world space), ignoring `vehicle_body`.
    fn collide(
        &self,
        world: &PhysicsWorld,
        vehicle: &VehicleConstraint,
        wheel_index: usize,
        origin: RVec3,
        direction: Vec3A,
        vehicle_body: BodyId,
    ) -> Option<WheelContact>;

    /// Cheaply moves the last contact along: the ground is taken to be the plane through the
    /// last contact point.
    #[allow(clippy::too_many_arguments)]
    fn predict_contact_properties(
        &self,
        world: &PhysicsWorld,
        vehicle: &VehicleConstraint,
        wheel_index: usize,
        origin: RVec3,
        direction: Vec3A,
        vehicle_body: BodyId,
        contact: &mut WheelContact,
    );
}

/// Which bodies the wheels collide with.
#[derive(Clone, Default)]
pub struct VehicleCollisionFilters {
    /// The layer of the wheels, as a body's layer; used unless the filters below replace it.
    pub object_layer: ObjectLayer,
    /// Replaces the broad phase layer filter of `object_layer`.
    pub broad_phase_layer_filter: Option<Arc<dyn BroadPhaseLayerFilter + Send + Sync>>,
    /// Replaces the object layer filter of `object_layer`.
    pub object_layer_filter: Option<Arc<dyn ObjectLayerFilter + Send + Sync>>,
    /// Replaces the filter that ignores the vehicle body.
    pub body_filter: Option<Arc<dyn BodyFilter + Send + Sync>>,
}

impl Debug for VehicleCollisionFilters {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VehicleCollisionFilters")
            .field("object_layer", &self.object_layer)
            .finish_non_exhaustive()
    }
}

impl VehicleCollisionFilters {
    pub fn new(object_layer: ObjectLayer) -> Self {
        Self {
            object_layer,
            ..Default::default()
        }
    }

    /// Runs `f` with the broad phase layer, object layer and body filters to use.
    fn with<R>(
        &self,
        world: &PhysicsWorld,
        vehicle_body: BodyId,
        f: impl FnOnce(&dyn BroadPhaseLayerFilter, &dyn ObjectLayerFilter, &dyn BodyFilter) -> R,
    ) -> R {
        let bp = DefaultBroadPhaseLayerFilter::new(
            world.object_vs_broad_phase_layer_filter(),
            self.object_layer,
        );
        let obj =
            DefaultObjectLayerFilter::new(world.object_layer_pair_filter(), self.object_layer);
        let ignore = IgnoreSingleBodyFilter(vehicle_body);
        f(
            self.broad_phase_layer_filter
                .as_deref()
                .map_or(&bp as _, |f| f as _),
            self.object_layer_filter
                .as_deref()
                .map_or(&obj as _, |f| f as _),
            self.body_filter.as_deref().map_or(&ignore as _, |f| f as _),
        )
    }
}

/// The hit with the lowest early out fraction that `accept` turns into a contact (with its
/// fraction along the query).
struct BestHit<'a, R> {
    early_out: f32,
    best: Option<(WheelContact, f32)>,
    accept: &'a dyn Fn(&R) -> Option<(WheelContact, f32)>,
}

impl<'a, R: CollisionResult> BestHit<'a, R> {
    fn new(accept: &'a dyn Fn(&R) -> Option<(WheelContact, f32)>) -> Self {
        Self {
            early_out: R::INITIAL_EARLY_OUT_FRACTION,
            best: None,
            accept,
        }
    }
}

impl<R: CollisionResult> CollisionCollector<R> for BestHit<'_, R> {
    fn add_hit(&mut self, hit: &R) {
        let early_out = hit.early_out_fraction();
        if early_out < self.early_out
            && let Some(best) = (self.accept)(hit)
        {
            self.early_out = early_out;
            self.best = Some(best);
        }
    }
    fn early_out_fraction(&self) -> f32 {
        self.early_out
    }
    fn reset_early_out_fraction(&mut self, fraction: f32) {
        self.early_out = fraction;
    }
}

/// The body a wheel hit, unless it is a sensor.
fn ground(world: &PhysicsWorld, id: BodyId) -> Option<&Body> {
    world.body(id).filter(|b| !b.is_sensor())
}

/// Casts a ray from the suspension attachment point (wheel radius plus max suspension length);
/// ignores slopes steeper than the max slope angle.
#[derive(Clone, Debug)]
pub struct VehicleCollisionTesterRay {
    pub filters: VehicleCollisionFilters,
    up: Vec3A,
    cos_max_slope_angle: f32,
}

impl VehicleCollisionTesterRay {
    /// `up` is the world up, `max_slope_angle` the steepest ground the wheels stand on (rad).
    pub fn new(object_layer: ObjectLayer, up: Vec3A, max_slope_angle: f32) -> Self {
        Self {
            filters: VehicleCollisionFilters::new(object_layer),
            up,
            cos_max_slope_angle: cos(max_slope_angle),
        }
    }

    /// Up is +Y, slopes up to 80°.
    pub fn with_layer(object_layer: ObjectLayer) -> Self {
        Self::new(object_layer, Vec3A::Y, 80.0f32.to_radians())
    }
}

/// The contact on the plane through the last contact, for a ray from `origin` (shared by the
/// ray and, offset to the wheel surface, by the cylinder).
fn reproject_on_plane(
    origin: RVec3,
    direction: Vec3A,
    contact: &mut WheelContact,
) -> Option<Vec3A> {
    let d_dot_n = direction.dot(contact.normal);
    (d_dot_n < -1.0e-6).then(|| {
        let oc = crate::math::to_vec3a(contact.position - origin);
        contact.position = origin + to_rvec3(oc.dot(contact.normal) / d_dot_n * direction);
        oc
    })
}

impl VehicleCollisionTester for VehicleCollisionTesterRay {
    fn collide(
        &self,
        world: &PhysicsWorld,
        vehicle: &VehicleConstraint,
        wheel_index: usize,
        origin: RVec3,
        direction: Vec3A,
        vehicle_body: BodyId,
    ) -> Option<WheelContact> {
        let s = vehicle.wheel(wheel_index).settings();
        let wheel_radius = s.radius;
        let ray_length = s.suspension_max_length + wheel_radius;
        let ray = RRayCast::new(origin, ray_length * direction);
        let accept = |hit: &RayCastResult| {
            let body = ground(world, hit.body_id)?;
            let position = ray.point_on_ray(hit.fraction);
            let normal = body.world_space_surface_normal(hit.sub_shape_id2, position);
            // Not a wall.
            let contact = WheelContact {
                body: body.id(),
                sub_shape_id: hit.sub_shape_id2,
                position,
                normal,
                suspension_length: 0.0,
            };
            (normal.dot(self.up) > self.cos_max_slope_angle).then_some((contact, hit.fraction))
        };
        let mut collector = BestHit::new(&accept);
        self.filters.with(world, vehicle_body, |bp, obj, body| {
            world.narrow_phase_query().cast_ray_with_collector(
                &ray,
                &RayCastSettings::default(),
                &mut collector,
                bp,
                obj,
                body,
                &DefaultShapeFilter,
            )
        });
        let (mut contact, fraction) = collector.best?;
        contact.suspension_length = (ray_length * fraction - wheel_radius).max(0.0);
        Some(contact)
    }

    fn predict_contact_properties(
        &self,
        _world: &PhysicsWorld,
        vehicle: &VehicleConstraint,
        wheel_index: usize,
        origin: RVec3,
        direction: Vec3A,
        _vehicle_body: BodyId,
        contact: &mut WheelContact,
    ) {
        let s = vehicle.wheel(wheel_index).settings();
        contact.suspension_length = if reproject_on_plane(origin, direction, contact).is_some() {
            (crate::math::to_vec3a(contact.position - origin).dot(direction) - s.radius)
                .clamp(0.0, s.suspension_max_length)
        } else {
            // The ground faces away: no contact anymore.
            s.suspension_max_length
        };
    }
}

/// Casts a sphere from the suspension attachment point; ignores slopes steeper than the max
/// slope angle.
#[derive(Clone, Debug)]
pub struct VehicleCollisionTesterCastSphere {
    pub filters: VehicleCollisionFilters,
    radius: f32,
    up: Vec3A,
    cos_max_slope_angle: f32,
}

impl VehicleCollisionTesterCastSphere {
    /// A sphere of `radius`; `up` is the world up, `max_slope_angle` the steepest ground the
    /// wheels stand on (rad).
    pub fn new(object_layer: ObjectLayer, radius: f32, up: Vec3A, max_slope_angle: f32) -> Self {
        Self {
            filters: VehicleCollisionFilters::new(object_layer),
            radius,
            up,
            cos_max_slope_angle: cos(max_slope_angle),
        }
    }

    /// Up is +Y, slopes up to 80°.
    pub fn with_layer(object_layer: ObjectLayer, radius: f32) -> Self {
        Self::new(object_layer, radius, Vec3A::Y, 80.0f32.to_radians())
    }
}

/// Casts `shape` (rotated by `rotation`) from `origin` along `cast` and returns the best contact
/// on a body that is not a sensor and passes `accept`, with the fraction of the cast.
#[allow(clippy::too_many_arguments)]
fn cast(
    world: &PhysicsWorld,
    filters: &VehicleCollisionFilters,
    vehicle_body: BodyId,
    shape: &dyn crate::shape::Shape,
    rotation: Affine3A,
    origin: RVec3,
    cast: Vec3A,
    accept: &dyn Fn(Vec3A) -> bool,
) -> Option<(WheelContact, f32)> {
    let shape_cast = ShapeCast::new(shape, Vec3A::ONE, rotation, cast);
    let settings = ShapeCastSettings {
        use_shrunken_shape_and_convex_radius: true,
        return_deepest_point: true,
        ..Default::default()
    };
    let to_contact = |hit: &ShapeCastResult| {
        let body = ground(world, hit.body_id2)?;
        let normal = normalized(-hit.penetration_axis);
        let contact = WheelContact {
            body: body.id(),
            sub_shape_id: hit.sub_shape_id2,
            position: origin + to_rvec3(hit.contact_point_on2),
            normal,
            suspension_length: 0.0,
        };
        accept(normal).then_some((contact, hit.fraction))
    };
    let mut collector = BestHit::new(&to_contact);
    filters.with(world, vehicle_body, |bp, obj, body| {
        world.narrow_phase_query().cast_shape(
            &shape_cast,
            &settings,
            origin,
            &mut collector,
            bp,
            obj,
            body,
            &DefaultShapeFilter,
        )
    });
    collector.best
}

impl VehicleCollisionTester for VehicleCollisionTesterCastSphere {
    fn collide(
        &self,
        world: &PhysicsWorld,
        vehicle: &VehicleConstraint,
        wheel_index: usize,
        origin: RVec3,
        direction: Vec3A,
        vehicle_body: BodyId,
    ) -> Option<WheelContact> {
        let s = vehicle.wheel(wheel_index).settings();
        let wheel_radius = s.radius;
        let cast_length = s.suspension_max_length + wheel_radius - self.radius;
        let sphere = SphereShape::new(self.radius);
        // Not a wall.
        let accept = |normal: Vec3A| normal.dot(self.up) > self.cos_max_slope_angle;
        let (mut contact, fraction) = cast(
            world,
            &self.filters,
            vehicle_body,
            &sphere,
            Affine3A::IDENTITY,
            origin,
            direction * cast_length,
            &accept,
        )?;
        contact.suspension_length = (cast_length * fraction + self.radius - wheel_radius).max(0.0);
        Some(contact)
    }

    fn predict_contact_properties(
        &self,
        _world: &PhysicsWorld,
        vehicle: &VehicleConstraint,
        wheel_index: usize,
        origin: RVec3,
        direction: Vec3A,
        _vehicle_body: BodyId,
        contact: &mut WheelContact,
    ) {
        let s = vehicle.wheel(wheel_index).settings();
        let d_dot_n = direction.dot(contact.normal);
        if d_dot_n < -1.0e-6 {
            // The sphere center x = origin + fraction * direction lies `radius` above the plane.
            let oc_dot_n = crate::math::to_vec3a(contact.position - origin).dot(contact.normal);
            let fraction = (self.radius + oc_dot_n) / d_dot_n;
            contact.position =
                origin + to_rvec3(fraction * direction - self.radius * contact.normal);
            contact.suspension_length =
                (fraction + self.radius - s.radius).clamp(0.0, s.suspension_max_length);
        } else {
            contact.suspension_length = s.suspension_max_length;
        }
    }
}

/// Casts a cylinder the size of the wheel along the suspension.
#[derive(Clone, Debug)]
pub struct VehicleCollisionTesterCastCylinder {
    pub filters: VehicleCollisionFilters,
    convex_radius_fraction: f32,
}

impl VehicleCollisionTesterCastCylinder {
    /// The convex radius of the cylinder is this fraction of half the wheel width (or of the
    /// radius when that is smaller); 1 gives a rounded wheel.
    pub fn new(object_layer: ObjectLayer, convex_radius_fraction: f32) -> Self {
        debug_assert!((0.0..=1.0).contains(&convex_radius_fraction));
        Self {
            filters: VehicleCollisionFilters::new(object_layer),
            convex_radius_fraction,
        }
    }

    /// Convex radius fraction 0.1.
    pub fn with_layer(object_layer: ObjectLayer) -> Self {
        Self::new(object_layer, 0.1)
    }
}

/// Rotation of the wheel with its axle along Y (translation dropped).
fn wheel_rotation(
    world: &PhysicsWorld,
    vehicle: &VehicleConstraint,
    wheel_index: usize,
) -> Affine3A {
    let body = world
        .body(vehicle.vehicle_body())
        .expect("vehicle body exists");
    let t = vehicle.wheel_world_transform(body, wheel_index, Vec3A::Y, Vec3A::X);
    Affine3A::from_mat3(t.matrix3.into())
}

impl VehicleCollisionTester for VehicleCollisionTesterCastCylinder {
    fn collide(
        &self,
        world: &PhysicsWorld,
        vehicle: &VehicleConstraint,
        wheel_index: usize,
        origin: RVec3,
        direction: Vec3A,
        vehicle_body: BodyId,
    ) -> Option<WheelContact> {
        let s = vehicle.wheel(wheel_index).settings();
        let max_length = s.suspension_max_length;
        let half_width = 0.5 * s.width;
        let cylinder = CylinderShape::new(
            half_width,
            s.radius,
            half_width.min(s.radius) * self.convex_radius_fraction,
        );
        let (mut contact, fraction) = cast(
            world,
            &self.filters,
            vehicle_body,
            &cylinder,
            wheel_rotation(world, vehicle, wheel_index),
            origin,
            direction * max_length,
            &|_| true,
        )?;
        contact.suspension_length = max_length * fraction;
        Some(contact)
    }

    fn predict_contact_properties(
        &self,
        world: &PhysicsWorld,
        vehicle: &VehicleConstraint,
        wheel_index: usize,
        origin: RVec3,
        direction: Vec3A,
        _vehicle_body: BodyId,
        contact: &mut WheelContact,
    ) {
        let s = vehicle.wheel(wheel_index).settings();
        if direction.dot(contact.normal) >= -1.0e-6 {
            contact.suspension_length = s.suspension_max_length;
            return;
        }
        // The point of the wheel that touches the plane first: the cylinder's support point
        // against the normal.
        let (half_width, radius) = (0.5 * s.width, s.radius);
        let rotation = wheel_rotation(world, vehicle, wheel_index).matrix3;
        let n = -(rotation.transpose() * contact.normal);
        let o = (n.x * n.x + n.z * n.z).sqrt();
        let sign_y = if n.y < 0.0 { -1.0 } else { 1.0 };
        let support = if o > 0.0 {
            Vec3A::new(radius * n.x / o, sign_y * half_width, radius * n.z / o)
        } else {
            Vec3A::new(0.0, sign_y * half_width, 0.0)
        };
        let surface_origin = origin + to_rvec3(rotation * support);
        let oc = reproject_on_plane(surface_origin, direction, contact).expect("faces the wheel");
        contact.suspension_length = oc.dot(direction).clamp(0.0, s.suspension_max_length);
    }
}

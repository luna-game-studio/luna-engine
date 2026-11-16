//! `luna.physics.query.v1`: ray and shape casts, overlaps, a body's contacts and live state from
//! any chunk, and forces, torques and impulses from exclusive code. The `chunk` entries read the
//! simulation only, so systems call them from parallel row ranges; they see the bodies of the
//! last sync-in.

use luna_abi::status;
use luna_app::{ApiCall, ModuleContext, ModuleError};
use luna_ecs::{Entity, Registry, component};
use luna_physics::body::{Activation, Body, BodyFilter};
use luna_physics::layers::{ObjectLayer, ObjectLayerFilter};
use luna_physics::math::{Quat, Vec3A, to_rvec3, to_vec3a};
use luna_physics::shape::ShapeRef;

use crate::{BodyInfo, Physics, ShapeDesc, Velocity, body_info, entity_body, shape_of, state_of};

/// The name of the query table.
pub const QUERY: &str = "luna.physics.query.v1";

/// `flags` bit of a query: sensors are not reported.
pub const IGNORE_SENSORS: u32 = 1;
/// Entities an [`Overlaps`] holds.
pub const MAX_OVERLAPS: usize = 16;
/// Contacts a [`Contacts`] holds.
pub const MAX_CONTACTS: usize = 8;

/// Which bodies a query reports: `layers` holds a bit per object layer (0 is every layer), and
/// `ignore_sensors` leaves sensors out.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct QueryFilter {
    pub layers: u32,
    pub ignore_sensors: bool,
}

impl QueryFilter {
    fn new(layers: u32, flags: u32) -> Self {
        QueryFilter {
            layers,
            ignore_sensors: flags & IGNORE_SENSORS != 0,
        }
    }
}

impl ObjectLayerFilter for QueryFilter {
    fn should_collide(&self, layer: ObjectLayer) -> bool {
        self.layers == 0 || (layer < 32 && self.layers & (1 << layer) != 0)
    }
}

impl BodyFilter for QueryFilter {
    fn should_collide_locked(&self, body: &Body) -> bool {
        !(self.ignore_sensors && body.is_sensor())
    }
}

component! {
    /// Input of `raycast`: a ray from `origin` along `direction` (its length does not matter)
    /// up to `max_distance`; `layers` and `flags` as in [`QueryFilter`] and [`IGNORE_SENSORS`].
    #[derive(Default)]
    pub struct RayQuery {
        pub origin: [f32; 3],
        pub max_distance: f32,
        pub direction: [f32; 3],
        pub layers: u32,
        pub flags: u32,
    }
}

component! {
    /// Input of `shape_cast` and `overlap_shape`: the shape of entity `shape`, or with none the
    /// primitive `kind` (0 box of half extents `size`, 1 sphere of radius `size[0]`, 2 capsule and
    /// 3 cylinder of half height `size[0]` and radius `size[1]`), placed at `position` with
    /// `rotation` (x, y, z, w; all zeros is no rotation). A cast sweeps it by `direction`
    /// (meters); an overlap ignores `direction`.
    #[derive(Default)]
    pub struct ShapeQuery {
        pub shape: Option<Entity>,
        pub position: [f32; 3],
        pub flags: u32,
        pub rotation: [f32; 4],
        pub direction: [f32; 3],
        pub layers: u32,
        pub kind: u32,
        pub size: [f32; 3],
    }
}

component! {
    /// Input of `overlap_point`.
    #[derive(Default)]
    pub struct PointQuery {
        pub point: [f32; 3],
        pub layers: u32,
        pub flags: u32,
    }
}

component! {
    /// Output of `raycast` and `shape_cast`: `entity` is none when nothing was hit. `fraction`
    /// is the part of the ray or sweep done at the hit, `point` and `normal` are on the body hit
    /// (the normal facing the query), `penetration_depth` how deep a cast shape started inside it
    /// (fraction 0); `sub_shape` is the sub shape id hit.
    #[derive(Default)]
    pub struct QueryHit {
        pub entity: Option<Entity>,
        pub fraction: f32,
        pub distance: f32,
        pub point: [f32; 3],
        pub normal: [f32; 3],
        pub penetration_depth: f32,
        pub sub_shape: u32,
    }
}

component! {
    /// Output of the overlap entries: the first `count` of `total` entities, in id order.
    #[derive(Default)]
    pub struct Overlaps {
        pub total: u32,
        pub count: u32,
        pub entities: [Option<Entity>; MAX_OVERLAPS],
    }
}

component! {
    /// Input of `contacts_of` and `get_body`.
    #[derive(Default)]
    pub struct BodyRef {
        pub entity: Option<Entity>,
    }
}

component! {
    /// Output of `contacts_of`: the first `count` of `total` contacts the body was solved with in
    /// the last step, in the order of the other entities' ids. Per contact: the other entity, the
    /// mean contact `point`, the `normal` of the other body's surface (pointing at the body
    /// asked about) and the `impulse` (N·s) along it.
    #[derive(Default)]
    pub struct Contacts {
        pub total: u32,
        pub count: u32,
        pub other: [Option<Entity>; MAX_CONTACTS],
        pub point: [[f32; 3]; MAX_CONTACTS],
        pub normal: [[f32; 3]; MAX_CONTACTS],
        pub impulse: [f32; MAX_CONTACTS],
    }
}

component! {
    /// Input of `add_force` (N), `add_torque` (N·m) and `apply_impulse` (N·s): `vector`, at the
    /// world `point` when `at_point` is 1 (forces and impulses) or else at the center of mass.
    /// Forces and torques wake a sleeping body unless `keep_asleep` is 1.
    #[derive(Default)]
    pub struct BodyPush {
        pub entity: Option<Entity>,
        pub vector: [f32; 3],
        pub point: [f32; 3],
        pub at_point: u32,
        pub keep_asleep: u32,
    }
}

luna_app::api! {
    /// Typed calls into `luna.physics.query.v1`.
    pub mod query_api = "luna.physics.query.v1", minor 0 {
        0 => #[since(0)] #[thread(chunk)] #[status(OK, INVALID, FAILED)]
            fn raycast(RayQuery) -> QueryHit;
        1 => #[since(0)] #[thread(chunk)] #[status(OK, INVALID, NOT_FOUND, FAILED)]
            fn shape_cast(ShapeQuery) -> QueryHit;
        2 => #[since(0)] #[thread(chunk)] #[status(OK, INVALID, FAILED)]
            fn overlap_point(PointQuery) -> Overlaps;
        3 => #[since(0)] #[thread(chunk)] #[status(OK, INVALID, NOT_FOUND, FAILED)]
            fn overlap_shape(ShapeQuery) -> Overlaps;
        4 => #[since(0)] #[thread(chunk)] #[status(OK, NOT_FOUND, FAILED)]
            fn contacts_of(BodyRef) -> Contacts;
        5 => #[since(0)] #[thread(chunk)] #[status(OK, NOT_FOUND)]
            fn get_body(BodyRef) -> BodyInfo;
        6 => #[since(0)] #[thread(exclusive)] #[status(OK, INVALID, NOT_FOUND, FAILED)]
            fn add_force(BodyPush) -> Velocity;
        7 => #[since(0)] #[thread(exclusive)] #[status(OK, INVALID, NOT_FOUND, FAILED)]
            fn add_torque(BodyPush) -> Velocity;
        8 => #[since(0)] #[thread(exclusive)] #[status(OK, INVALID, NOT_FOUND, FAILED)]
            fn apply_impulse(BodyPush) -> Velocity;
    }
}

/// What a push does to a body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Push {
    Force,
    Torque,
    Impulse,
}

/// Provides the query table.
pub(crate) fn provide(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.provide(query_api::table(), entry)
}

fn entry(call: &mut ApiCall) -> i32 {
    match call.entry {
        0 => match call.input::<RayQuery>() {
            Ok(q) => answer(call, |w| raycast(w, &q)),
            Err(s) => s,
        },
        1 => match call.input::<ShapeQuery>() {
            Ok(q) => answer(call, |w| shape_cast(w, &q)),
            Err(s) => s,
        },
        2 => match call.input::<PointQuery>() {
            Ok(q) => answer(call, |w| overlap_point(w, &q)),
            Err(s) => s,
        },
        3 => match call.input::<ShapeQuery>() {
            Ok(q) => answer(call, |w| overlap_shape(w, &q)),
            Err(s) => s,
        },
        4 => match call.input::<BodyRef>() {
            Ok(q) => answer(call, |w| contacts_of(w, q.entity)),
            Err(s) => s,
        },
        5 => match call.input::<BodyRef>() {
            Ok(q) => answer(call, |w| {
                let e = q.entity.ok_or(status::NOT_FOUND)?;
                body_info(w, e).map_err(|_| status::NOT_FOUND)
            }),
            Err(s) => s,
        },
        e @ 6..=8 => {
            let Ok(q) = call.input::<BodyPush>() else {
                return status::INVALID;
            };
            let Some(w) = call.registry.write() else {
                return status::WRONG_PHASE;
            };
            let kind = [Push::Force, Push::Torque, Push::Impulse][e as usize - 6];
            match push_body(w, &q, kind) {
                Ok(v) => call.output(&v),
                Err(s) => s,
            }
        }
        _ => status::NOT_FOUND,
    }
}

/// Writes what `f` reads from the Registry as the output, or returns its status.
fn answer<T: luna_ecs::Component>(
    call: &mut ApiCall,
    f: impl FnOnce(&Registry) -> Result<T, i32>,
) -> i32 {
    match f(call.registry.read()) {
        Ok(v) => call.output(&v),
        Err(s) => s,
    }
}

fn physics(registry: &Registry) -> Result<luna_app::SlotRef<Physics>, i32> {
    crate::physics_of(registry).ok_or(status::FAILED)
}

fn finite(v: &[f32]) -> Result<(), i32> {
    if v.iter().all(|x| x.is_finite()) {
        Ok(())
    } else {
        Err(status::INVALID)
    }
}

/// `q` normalized; all zeros means no rotation.
fn rotation(q: [f32; 4]) -> Result<Quat, i32> {
    finite(&q)?;
    let q = Quat::from_array(q);
    Ok(if q.length_squared() > 1.0e-12 {
        q.normalize()
    } else {
        Quat::IDENTITY
    })
}

fn raycast(registry: &Registry, q: &RayQuery) -> Result<QueryHit, i32> {
    finite(&q.origin)?;
    finite(&q.direction)?;
    let direction = Vec3A::from_array(q.direction);
    if q.max_distance.is_nan() || q.max_distance < 0.0 || direction.length_squared() == 0.0 {
        return Err(status::INVALID);
    }
    let filter = QueryFilter::new(q.layers, q.flags);
    let origin = Vec3A::from_array(q.origin);
    let Some(h) = physics(registry)?.raycast(origin, direction, q.max_distance, filter) else {
        return Ok(QueryHit::default());
    };
    Ok(QueryHit {
        entity: Some(h.entity),
        fraction: if q.max_distance > 0.0 {
            h.distance / q.max_distance
        } else {
            0.0
        },
        distance: h.distance,
        point: h.point,
        normal: h.normal,
        penetration_depth: 0.0,
        sub_shape: h.sub_shape,
    })
}

/// The shape a [`ShapeQuery`] names, with its pose.
fn query_shape(registry: &Registry, q: &ShapeQuery) -> Result<(ShapeRef, Vec3A, Quat), i32> {
    finite(&q.position)?;
    finite(&q.size)?;
    let shape = match q.shape {
        Some(e) => (physics(registry)?.shapes.get(&e).cloned())
            .or_else(|| shape_of(registry, e))
            .ok_or(status::NOT_FOUND)?,
        None => {
            let [a, b, _] = q.size;
            let desc = match q.kind {
                0 => ShapeDesc::Box {
                    half_extents: q.size,
                },
                1 => ShapeDesc::Sphere { radius: a },
                2 => ShapeDesc::Capsule {
                    half_height: a,
                    radius: b,
                },
                3 => ShapeDesc::Cylinder {
                    half_height: a,
                    radius: b,
                },
                _ => return Err(status::INVALID),
            };
            desc.create().map_err(|_| status::INVALID)?
        }
    };
    Ok((shape, Vec3A::from_array(q.position), rotation(q.rotation)?))
}

fn shape_cast(registry: &Registry, q: &ShapeQuery) -> Result<QueryHit, i32> {
    finite(&q.direction)?;
    let direction = Vec3A::from_array(q.direction);
    if direction.length_squared() == 0.0 {
        return Err(status::INVALID);
    }
    let (shape, position, rotation) = query_shape(registry, q)?;
    let filter = QueryFilter::new(q.layers, q.flags);
    let hit = physics(registry)?.shape_cast(&shape, position, rotation, direction, filter);
    Ok(hit.map_or_else(QueryHit::default, |h| QueryHit {
        entity: Some(h.entity),
        fraction: h.fraction,
        distance: h.distance,
        point: h.point,
        normal: h.normal,
        penetration_depth: h.penetration_depth,
        sub_shape: h.sub_shape,
    }))
}

fn overlaps(entities: Vec<Entity>) -> Overlaps {
    let mut out = Overlaps {
        total: entities.len() as u32,
        count: entities.len().min(MAX_OVERLAPS) as u32,
        ..Default::default()
    };
    for (o, e) in out.entities.iter_mut().zip(entities) {
        *o = Some(e);
    }
    out
}

fn overlap_point(registry: &Registry, q: &PointQuery) -> Result<Overlaps, i32> {
    finite(&q.point)?;
    let filter = QueryFilter::new(q.layers, q.flags);
    let point = Vec3A::from_array(q.point);
    Ok(overlaps(physics(registry)?.overlap_point(point, filter)))
}

fn overlap_shape(registry: &Registry, q: &ShapeQuery) -> Result<Overlaps, i32> {
    let (shape, position, rotation) = query_shape(registry, q)?;
    let filter = QueryFilter::new(q.layers, q.flags);
    Ok(overlaps(
        physics(registry)?.overlap_shape(&shape, position, rotation, filter),
    ))
}

fn contacts_of(registry: &Registry, entity: Option<Entity>) -> Result<Contacts, i32> {
    let id =
        entity_body(registry, entity.ok_or(status::NOT_FOUND)?).map_err(|_| status::NOT_FOUND)?;
    let physics = physics(registry)?;
    let mut found = Vec::new();
    // A sleeping body was not solved; the constraints of the last step may be older than it.
    if physics.world.body(id).is_some_and(|b| b.is_active()) {
        for c in physics.world.contacts() {
            let (other, normal) = match id {
                _ if c.body1 == id => (c.body2, -c.normal),
                _ if c.body2 == id => (c.body1, c.normal),
                _ => continue,
            };
            let Some(other) = physics.entity(other) else {
                continue;
            };
            let n = c.num_points.max(1) as f32;
            let points = &c.points[..c.num_points];
            let point = points.iter().map(|&p| to_vec3a(p)).sum::<Vec3A>() / n;
            let impulse = c.impulses[..c.num_points].iter().sum::<f32>();
            found.push((other, point.to_array(), normal.to_array(), impulse));
        }
    }
    found.sort_by_key(|f| f.0.to_bits());
    let mut out = Contacts {
        total: found.len() as u32,
        count: found.len().min(MAX_CONTACTS) as u32,
        ..Default::default()
    };
    for (i, (other, point, normal, impulse)) in found.into_iter().take(MAX_CONTACTS).enumerate() {
        out.other[i] = Some(other);
        out.point[i] = point;
        out.normal[i] = normal;
        out.impulse[i] = impulse;
    }
    Ok(out)
}

/// Adds a force, a torque or an impulse to the dynamic body of `q.entity` and returns its
/// velocity. An impulse changes the velocity at once (written to `Velocity` too); forces and
/// torques act over the next step. `NOT_FOUND` without a body, `INVALID` for a body that is not
/// dynamic or a non-finite vector.
pub fn push_body(registry: &mut Registry, q: &BodyPush, kind: Push) -> Result<Velocity, i32> {
    let e = q.entity.ok_or(status::NOT_FOUND)?;
    let id = entity_body(registry, e).map_err(|_| status::NOT_FOUND)?;
    finite(&q.vector)?;
    finite(&q.point)?;
    let mut physics = crate::take_physics(registry).ok_or(status::FAILED)?;
    let dynamic = physics.world.body(id).is_some_and(|b| b.is_dynamic());
    if dynamic {
        let (v, p) = (
            Vec3A::from_array(q.vector),
            to_rvec3(Vec3A::from_array(q.point)),
        );
        let at = q.at_point != 0;
        let wake = if q.keep_asleep != 0 {
            Activation::DontActivate
        } else {
            Activation::Activate
        };
        let w = &mut physics.world;
        match kind {
            Push::Force if at => w.add_force_at(id, v, p, wake),
            Push::Force => w.add_force(id, v, wake),
            Push::Torque => w.add_torque(id, v, wake),
            Push::Impulse if at => w.add_impulse_at(id, v, p),
            Push::Impulse => w.add_impulse(id, v),
        }
        if kind == Push::Impulse {
            physics.write_back(registry, e);
        }
    }
    let (_, (linear, angular)) = state_of(physics.world.body(id).unwrap());
    crate::put_physics(registry, physics);
    if !dynamic {
        return Err(status::INVALID);
    }
    Ok(Velocity { linear, angular })
}

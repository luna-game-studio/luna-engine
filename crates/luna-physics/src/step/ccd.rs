//! Continuous collision detection for `MotionQuality::LinearCast` bodies.
//!
//! A dynamic linear cast body that would move more than `linear_cast_threshold` times its inner
//! radius in a step is rotated but not moved by the integration. Its shape is then swept along
//! the motion; on a hit the body only travels to the hit plus a little penetration (it "steals"
//! the rest of the step's time) and the impact is resolved with a one-off contact impulse.
//! Swept bodies hit soft bodies too (on a face, whose three vertices take the impulse); soft
//! bodies are never swept themselves.

use rayon::prelude::*;

use super::StepContext;
use super::narrow_phase::SimShapeFilterWrapper;
use crate::body::{Body, BodyId, BodyManager, MotionQuality, MotionType};
use crate::broadphase::{AABoxCast, BroadPhaseQuery, BroadPhaseShapeCastResult};
use crate::collision::{
    ActiveEdgeMode, CollectFacesMode, CollideShapeResult, CollisionCollector, CollisionResult,
    ManifoldDraw, ShapeCast, ShapeCastResult, ShapeCastSettings, manifold_between_two_faces,
};
use crate::contact::constraint::{AxisPart, DYNAMIC, KINEMATIC, STATIC, Velocities, motion_code};
use crate::contact::{ContactConstraintManager, ContactManifold, ContactSettings, ValidateResult};
use crate::debug::{Color, DebugDrawRecorder, DebugRenderer, draw_shape, with_query_draw};
use crate::geometry::ray::{RayInvDirection, ray_aabox};
use crate::layers::{DefaultBroadPhaseLayerFilter, DefaultObjectLayerFilter};
use crate::math::{Affine3A, Mat3A, RVec3, Vec3A, is_near_zero, to_rvec3, to_vec3a};
use crate::shape::SubShapeId;
use crate::soft_body::{
    SoftBodyContactListener, SoftBodyContactSettings, SoftBodyShape, SoftBodyValidateResult,
};
use crate::world::PhysicsWorld;

const NO_CCD_BODY: u32 = u32::MAX;

/// A body swept this step and what it hit first.
#[derive(Clone, Debug)]
pub(crate) struct CcdBody {
    /// Position in the active body list.
    active_index: u32,
    body_id1: BodyId,
    /// The movement the integration skipped.
    delta_position: Vec3A,
    /// Normal of the closest hit (towards body 2).
    contact_normal: Vec3A,
    contact_point_on2: RVec3,
    body_id2: BodyId,
    sub_shape_id2: SubShapeId,
    /// Fraction of `delta_position` at which the shapes touch.
    fraction: f32,
    /// Fraction the body moves: the hit plus the allowed penetration.
    fraction_plus_slop: f32,
    linear_cast_threshold_sq: f32,
    max_penetration: f32,
    contact_settings: ContactSettings,
    /// Manifold of the hit, relative to body 1's center of mass at the start; handed to the
    /// contact listener after the parallel sweep.
    manifold: Option<Box<ContactManifold>>,
    /// The hit's contact point on body 2 (relative to the same offset).
    hit_point_on2: Vec3A,
}

impl CcdBody {
    pub fn new(
        active_index: u32,
        body_id1: BodyId,
        delta_position: Vec3A,
        linear_cast_threshold_sq: f32,
        max_penetration: f32,
    ) -> Self {
        Self {
            active_index,
            body_id1,
            delta_position,
            contact_normal: Vec3A::ZERO,
            contact_point_on2: RVec3::ZERO,
            body_id2: BodyId::INVALID,
            sub_shape_id2: SubShapeId::EMPTY,
            fraction: 1.0,
            fraction_plus_slop: 1.0,
            linear_cast_threshold_sq,
            max_penetration,
            contact_settings: ContactSettings::default(),
            manifold: None,
            hit_point_on2: Vec3A::ZERO,
        }
    }
}

/// Buffers of the continuous collision detection, reused every step.
#[derive(Default)]
pub(crate) struct CcdBuffers {
    pub bodies: Vec<CcdBody>,
    /// Active body index to index in `bodies` (`NO_CCD_BODY` when the body is not swept).
    active_to_ccd: Vec<u32>,
    order: Vec<u32>,
    to_activate: Vec<BodyId>,
    /// What the sweep of each body drew (only while the step draws manifolds).
    draws: Vec<DebugDrawRecorder>,
}

impl CcdBuffers {
    #[cfg(test)]
    pub fn capacities(&self) -> [usize; 4] {
        [
            self.bodies.capacity(),
            self.active_to_ccd.capacity(),
            self.order.capacity(),
            self.to_activate.capacity(),
        ]
    }

    /// The swept body of `body`, if it has one this step.
    fn ccd_index(&self, body: &Body) -> Option<usize> {
        // A soft body's active index counts in the soft body list.
        if body.is_soft_body() {
            return None;
        }
        // Bodies woken after the sweep started have an index past the table.
        let ccd = *self
            .active_to_ccd
            .get(body.index_in_active_bodies() as usize)?;
        (ccd != NO_CCD_BODY).then_some(ccd as usize)
    }
}

/// The shape of `body` as a wireframe, its center of mass moved by `offset`.
fn draw_body_shape(r: &mut dyn DebugRenderer, body: &Body, offset: Vec3A, color: Color) {
    let mut com = body.center_of_mass_transform();
    com.translation += offset;
    draw_shape(r, body.shape(), &com, Vec3A::ONE, color, false, false, true);
}

/// How far a body moves this step after integration: swept bodies have not moved yet.
fn body_motion(body: &Body, dt: f32) -> Vec3A {
    match body.motion_properties() {
        Some(mp) if body.is_dynamic() && mp.motion_quality() == MotionQuality::LinearCast => {
            dt * body.linear_velocity()
        }
        _ => Vec3A::ZERO,
    }
}

fn as_collide_result(r: &ShapeCastResult) -> CollideShapeResult {
    CollideShapeResult {
        contact_point_on1: r.contact_point_on1,
        contact_point_on2: r.contact_point_on2,
        penetration_axis: r.penetration_axis,
        penetration_depth: r.penetration_depth,
        sub_shape_id1: r.sub_shape_id1,
        sub_shape_id2: r.sub_shape_id2,
        body_id2: r.body_id2,
        shape1_face: r.shape1_face,
        shape2_face: r.shape2_face,
    }
}

/// Keeps the hit that lets the body travel the shortest distance (penetrating at most
/// `max_penetration`).
struct NarrowPhaseCollector<'a> {
    bodies: &'a BodyManager,
    contacts: &'a ContactConstraintManager,
    soft_listener: Option<&'a dyn SoftBodyContactListener>,
    ccd: &'a mut CcdBody,
    result: &'a mut Option<ShapeCastResult>,
    dt: f32,
    validate_pair: bool,
    reject_all: bool,
    early_out: f32,
}

impl CollisionCollector<ShapeCastResult> for NarrowPhaseCollector<'_> {
    fn add_hit(&mut self, hit: &ShapeCastResult) {
        let fraction = hit.fraction;
        if fraction >= self.ccd.fraction_plus_slop {
            return;
        }
        let normal = hit.penetration_axis.normalize();
        // Moving `extra` further along the motion penetrates `max_penetration` along the normal.
        let denominator = normal.dot(self.ccd.delta_position);
        if denominator <= self.ccd.max_penetration {
            return;
        }
        let fraction_plus_slop = fraction + self.ccd.max_penetration / denominator;
        if fraction_plus_slop >= self.ccd.fraction_plus_slop {
            return;
        }
        let body2 = self.bodies.get(hit.body_id2).expect("hit body exists");
        if self.validate_pair && body2.is_soft_body() {
            let body1 = self
                .bodies
                .get(self.ccd.body_id1)
                .expect("swept body exists");
            // The soft body listener validates every hit of this pair at once; a contact it
            // turns into a sensor is ignored.
            let mut sb = SoftBodyContactSettings::default();
            let accept = self.soft_listener.is_none_or(|l| {
                l.on_soft_body_contact_validate(body2, body1, &mut sb)
                    == SoftBodyValidateResult::AcceptContact
            });
            if !accept || sb.is_sensor {
                self.reject_all = true;
                self.force_early_out();
                return;
            }
            // The soft body is body 1 for the listener.
            let s = &mut self.ccd.contact_settings;
            s.inv_mass_scale1 = sb.inv_mass_scale2;
            s.inv_mass_scale2 = sb.inv_mass_scale1;
            s.inv_inertia_scale1 = sb.inv_inertia_scale2;
            self.validate_pair = false;
        } else if self.validate_pair {
            let body1 = self
                .bodies
                .get(self.ccd.body_id1)
                .expect("swept body exists");
            // The base offset is the center of mass at the start of the sweep.
            match self.contacts.validate_contact_point(
                body1,
                body2,
                body1.center_of_mass_position(),
                &as_collide_result(hit),
            ) {
                ValidateResult::AcceptContact => {}
                ValidateResult::AcceptAllContactsForThisBodyPair => self.validate_pair = false,
                ValidateResult::RejectContact => return,
                ValidateResult::RejectAllContactsForThisBodyPair => {
                    self.reject_all = true;
                    self.force_early_out();
                    return;
                }
            }
        }
        self.ccd.contact_normal = normal;
        self.ccd.body_id2 = hit.body_id2;
        self.ccd.sub_shape_id2 = hit.sub_shape_id2;
        self.ccd.fraction = fraction;
        self.ccd.fraction_plus_slop = fraction_plus_slop;
        let mut result = *hit;
        // The cast assumed body 2 stands still; place the hit where body 2 will be.
        let movement2 = fraction * body_motion(body2, self.dt);
        if !is_near_zero(movement2, 1.0e-12) {
            result.contact_point_on1 += movement2;
            result.contact_point_on2 += movement2;
            for v in result
                .shape1_face
                .iter_mut()
                .chain(result.shape2_face.iter_mut())
            {
                *v += movement2;
            }
        }
        *self.result = Some(result);
        self.update_early_out_fraction(fraction_plus_slop);
    }

    fn early_out_fraction(&self) -> f32 {
        self.early_out
    }

    fn reset_early_out_fraction(&mut self, fraction: f32) {
        self.early_out = fraction;
    }
}

/// Runs the narrow phase sweep against every broadphase candidate that may be hit earlier.
struct BroadPhaseCollector<'a, 'n> {
    body1: &'a Body,
    body1_extent: Vec3A,
    shape_cast: ShapeCast<'a>,
    /// World space center of the shape's bounds at the start.
    bounds_center: Vec3A,
    settings: ShapeCastSettings,
    np: NarrowPhaseCollector<'n>,
    ccd_index: &'a dyn Fn(&Body) -> Option<usize>,
    sim_shape_filter: Option<&'a dyn super::SimShapeFilter>,
    early_out: f32,
}

impl CollisionCollector<BroadPhaseShapeCastResult> for BroadPhaseCollector<'_, '_> {
    fn add_hit(&mut self, hit: &BroadPhaseShapeCastResult) {
        if hit.body_id == self.body1.id() {
            return;
        }
        let bodies = self.np.bodies;
        let body2 = bodies.get(hit.body_id).expect("broadphase body exists");
        // Two swept bodies: only the one with the lower id looks for the other.
        if (self.ccd_index)(body2).is_some() && self.body1.id() > body2.id() {
            return;
        }
        if !self
            .body1
            .collision_group()
            .can_collide(body2.collision_group())
        {
            return;
        }
        // Sweeping into sensors is not supported.
        if body2.is_sensor() {
            return;
        }
        let direction = self.shape_cast.direction - body_motion(body2, self.np.dt);
        if direction.length_squared() < self.np.ccd.linear_cast_threshold_sq {
            return;
        }
        // A ray against body 2's bounds grown by our extent: skip bodies hit later than the best.
        let bounds = body2.world_space_bounds();
        let hit_fraction = ray_aabox(
            self.bounds_center,
            &RayInvDirection::new(direction),
            bounds.min - self.body1_extent,
            bounds.max + self.body1_extent,
        );
        if hit_fraction > self.positive_early_out_fraction() {
            return;
        }
        self.np.reset_early_out_fraction(self.early_out_fraction());
        self.np.validate_pair = true;
        self.np.reject_all = false;
        self.settings.active_edge_movement_direction = direction;
        let filter = SimShapeFilterWrapper {
            filter: self.sim_shape_filter,
            body1: self.body1,
            body2,
        };
        let cast = ShapeCast {
            direction,
            ..self.shape_cast
        };
        body2.transformed_shape().cast_shape(
            &cast,
            &self.settings,
            self.body1.center_of_mass_position(),
            &mut self.np,
            &filter,
        );
        if !self.np.reject_all {
            let f = self.np.early_out_fraction();
            self.update_early_out_fraction(f);
        }
    }

    fn early_out_fraction(&self) -> f32 {
        self.early_out
    }

    fn reset_early_out_fraction(&mut self, fraction: f32) {
        self.early_out = fraction;
    }
}

/// Velocities of a body for the impact (zero for static bodies).
fn velocities_of(body: &Body) -> (Vec3A, Vec3A) {
    if body.is_static() {
        (Vec3A::ZERO, Vec3A::ZERO)
    } else {
        (body.linear_velocity(), body.angular_velocity())
    }
}

/// Applies a one-off contact impulse (plus friction) between a swept body and what it hit.
#[allow(clippy::too_many_arguments)]
fn solve_ccd_contact<const M2: u8>(
    body1: &mut Body,
    inv_m1: f32,
    inv_i1: &Mat3A,
    r1_plus_u: Vec3A,
    body2: &mut Body,
    r2: Vec3A,
    normal: Vec3A,
    normal_velocity_bias: f32,
    friction_direction: Vec3A,
    settings: &ContactSettings,
) {
    let (inv_m2, inv_i2) = if M2 == DYNAMIC {
        (
            settings.inv_mass_scale2 * body2.motion_properties().unwrap().inverse_mass(),
            settings.inv_inertia_scale2 * body2.inverse_inertia(),
        )
    } else {
        (0.0, Mat3A::ZERO)
    };
    let (linear1, angular1) = velocities_of(body1);
    let (linear2, angular2) = if M2 == STATIC {
        (Vec3A::ZERO, Vec3A::ZERO)
    } else {
        velocities_of(body2)
    };
    let mut v = Velocities {
        linear1,
        angular1,
        linear2,
        angular2,
    };
    let mut contact = AxisPart::default();
    contact.calculate::<DYNAMIC, DYNAMIC>(
        inv_m1,
        inv_i1,
        r1_plus_u,
        inv_m2,
        &inv_i2,
        r2,
        normal,
        normal_velocity_bias,
    );
    contact.solve::<DYNAMIC, DYNAMIC>(&mut v, inv_m1, inv_m2, normal, -f32::MAX, f32::MAX);

    if settings.combined_friction > 0.0 {
        let len_sq = friction_direction.length_squared();
        if len_sq > 1.0e-12 {
            let direction = friction_direction / len_sq.sqrt();
            let max_lambda = settings.combined_friction * contact.total_lambda();
            let mut friction = AxisPart::default();
            friction.calculate::<DYNAMIC, DYNAMIC>(
                inv_m1, inv_i1, r1_plus_u, inv_m2, &inv_i2, r2, direction, 0.0,
            );
            friction.solve::<DYNAMIC, DYNAMIC>(
                &mut v,
                inv_m1,
                inv_m2,
                direction,
                -max_lambda,
                max_lambda,
            );
        }
    }

    let mp1 = body1.motion_properties_mut().unwrap();
    mp1.set_linear_velocity_clamped(v.linear1);
    mp1.set_angular_velocity_clamped(v.angular1);
    if M2 == DYNAMIC {
        let mp2 = body2.motion_properties_mut().unwrap();
        mp2.set_linear_velocity_clamped(v.linear2);
        mp2.set_angular_velocity_clamped(v.angular2);
    }
}

/// Applies a one-off contact impulse between a swept body and the face of a soft body it hit:
/// the face is a point mass of its three vertices, moving with their interpolated velocity.
/// With a soft body listener the vertices remember the contact.
#[allow(clippy::too_many_arguments)]
fn solve_ccd_contact_vs_soft_body(
    body1: &mut Body,
    v1: Vec3A,
    inv_m1: f32,
    inv_i1: &Mat3A,
    r1_plus_u: Vec3A,
    body2: &mut Body,
    c: &CcdBody,
    min_velocity_for_restitution: f32,
    mark_contact: bool,
) {
    let normal = c.contact_normal;
    let face_index = body2
        .shape()
        .downcast_ref::<SoftBodyShape>()
        .expect("soft bodies have a soft body shape")
        .face_index(c.sub_shape_id2) as usize;
    let rotation2 = body2.rotation();
    let inverse_rotation2 = rotation2.conjugate();
    let local_contact =
        inverse_rotation2 * to_vec3a(c.contact_point_on2 - body2.center_of_mass_position());
    let soft = body2.soft_body_mut().unwrap();
    let face = soft.faces()[face_index].vertex;
    let [x0, x1, x2] = face.map(|i| *soft.vertex(i as usize));
    let mass = |v: &crate::soft_body::SoftBodyVertex| {
        if v.inv_mass > 0.0 {
            1.0 / v.inv_mass
        } else {
            1.0e10
        }
    };
    let inv_m2 = 1.0 / (mass(&x0) + mass(&x1) + mass(&x2));
    let (u, v, w, _) = crate::geometry::closest_point::barycentric_triangle(
        x0.position - local_contact,
        x1.position - local_contact,
        x2.position - local_contact,
    );
    let point_velocity2 = rotation2 * (u * x0.velocity + v * x1.velocity + w * x2.velocity);
    let mp1 = body1.motion_properties_mut().unwrap();
    let normal_velocity = (point_velocity2 - v1).dot(normal);
    let restitution = c.contact_settings.combined_restitution;
    let bias = if restitution > 0.0 && normal_velocity < -min_velocity_for_restitution {
        restitution * normal_velocity
    } else {
        0.0
    };
    // An axis constraint without the inertia of body 2 (a point mass).
    let r1_plus_u_x_n = r1_plus_u.cross(normal);
    let invi1_r1_plus_u_x_n = *inv_i1 * r1_plus_u_x_n;
    let jv = r1_plus_u_x_n.dot(mp1.angular_velocity()) - normal_velocity - bias;
    let inv_effective_mass = inv_m1 + inv_m2 + invi1_r1_plus_u_x_n.dot(r1_plus_u_x_n);
    let lambda = jv / inv_effective_mass;
    mp1.set_linear_velocity_clamped(mp1.linear_velocity() - (lambda * inv_m1) * normal);
    mp1.set_angular_velocity_clamped(mp1.angular_velocity() - lambda * invi1_r1_plus_u_x_n);
    let delta_v2 = inverse_rotation2 * (lambda * normal);
    for i in face {
        let vertex = soft.vertex_mut(i as usize);
        vertex.velocity += delta_v2 * vertex.inv_mass;
    }
    // The soft body update that follows will likely find the contact again and replace this.
    if mark_contact {
        let plane = crate::geometry::Plane::from_point_and_normal(
            local_contact,
            inverse_rotation2 * normal,
        );
        soft.mark_ccd_contact(face_index, c.body_id1, plane);
    }
}

impl PhysicsWorld {
    pub(super) fn phase_find_ccd_contacts(&mut self, ctx: &mut StepContext) {
        let ccd = &mut self.buffers.ccd;
        if ccd.bodies.is_empty() {
            return;
        }
        // Integration collected them from many threads; this order does not depend on that.
        ccd.bodies.sort_unstable_by_key(|b| b.active_index);
        ccd.active_to_ccd.clear();
        ccd.active_to_ccd
            .resize(self.bodies.active_bodies().len(), NO_CCD_BODY);
        for (i, b) in ccd.bodies.iter().enumerate() {
            ccd.active_to_ccd[b.active_index as usize] = i as u32;
        }

        let settings = ShapeCastSettings {
            use_shrunken_shape_and_convex_radius: true,
            return_deepest_point: true,
            collect_faces_mode: CollectFacesMode::CollectFaces,
            active_edge_mode: if self.settings.check_active_edges {
                ActiveEdgeMode::CollideOnlyWithActive
            } else {
                ActiveEdgeMode::CollideWithAll
            },
            ..Default::default()
        };
        let dt = ctx.dt;
        let manifold_tolerance = self.settings.manifold_tolerance;
        let bodies = &self.bodies;
        let contacts = &self.contacts;
        let soft_listener = self.soft_body_contact_listener.as_deref();
        let broad_phase = &self.broad_phase;
        let (obj_vs_bp, pair_filter) = (&*self.obj_vs_bp, &*self.pair_filter);
        let sim_shape_filter = self.sim_shape_filter.as_deref();
        let step_draw = self.contacts.step_draw;
        if step_draw.motion_quality_linear_cast {
            let r = &mut self.buffers.drawn;
            for c in &ccd.bodies {
                let body = bodies.get(c.body_id1).expect("swept body exists");
                let from = body.center_of_mass_position();
                draw_body_shape(r, body, Vec3A::ZERO, Color::GREEN);
                r.draw_arrow(from, from + to_rvec3(c.delta_position), Color::GREEN, 0.1);
                draw_body_shape(r, body, c.delta_position, Color::RED);
            }
        }
        let draw_manifolds =
            step_draw.contact_point || step_draw.supporting_faces || step_draw.height_field_walk;
        if draw_manifolds {
            ccd.draws.resize_with(ccd.bodies.len(), Default::default);
        }
        let CcdBuffers {
            bodies: ccd_bodies,
            active_to_ccd,
            draws,
            ..
        } = ccd;
        let lookup = CcdBuffers {
            active_to_ccd: std::mem::take(active_to_ccd),
            ..Default::default()
        };
        let ccd_index = |b: &Body| lookup.ccd_index(b);

        let sweep = |ccd: &mut CcdBody, mut draw: Option<&mut DebugDrawRecorder>| {
            let body = bodies.get(ccd.body_id1).expect("swept body exists");
            let delta_position = ccd.delta_position;
            let base_offset = body.center_of_mass_position();
            // The sweep starts at the center of mass, which is also the base offset of the hits.
            let shape_cast = ShapeCast::new(
                &**body.shape(),
                Vec3A::ONE,
                Affine3A::from_quat(body.rotation()),
                ccd.delta_position,
            );
            let mut world_bounds = shape_cast.shape_world_bounds;
            world_bounds.translate(to_vec3a(base_offset));
            let mut result = None;
            let mut collector = BroadPhaseCollector {
                body1: body,
                body1_extent: world_bounds.extent(),
                shape_cast,
                bounds_center: world_bounds.center(),
                settings,
                np: NarrowPhaseCollector {
                    bodies,
                    contacts,
                    soft_listener,
                    ccd,
                    result: &mut result,
                    dt,
                    validate_pair: true,
                    reject_all: false,
                    early_out: ShapeCastResult::INITIAL_EARLY_OUT_FRACTION,
                },
                ccd_index: &ccd_index,
                sim_shape_filter,
                early_out: BroadPhaseShapeCastResult::INITIAL_EARLY_OUT_FRACTION,
            };
            let walks = step_draw.height_field_walk;
            let ((), mut drawn) = with_query_draw(walks, step_draw, base_offset, || {
                broad_phase.cast_aabox(
                    &AABoxCast {
                        aabox: world_bounds,
                        direction: delta_position,
                    },
                    &mut collector,
                    &DefaultBroadPhaseLayerFilter::new(obj_vs_bp, body.object_layer()),
                    &DefaultObjectLayerFilter::new(pair_filter, body.object_layer()),
                )
            });
            if let Some(r) = draw.as_deref_mut() {
                r.backend.append(&mut drawn);
            }
            if ccd.fraction_plus_slop < 1.0 {
                let hit = result.expect("a hit was recorded");
                let mut manifold = Box::new(ContactManifold {
                    base_offset,
                    world_space_normal: ccd.contact_normal,
                    penetration_depth: hit.penetration_depth,
                    sub_shape_id1: hit.sub_shape_id1,
                    sub_shape_id2: hit.sub_shape_id2,
                    ..Default::default()
                });
                manifold_between_two_faces(
                    hit.contact_point_on1,
                    hit.contact_point_on2,
                    hit.penetration_axis,
                    manifold_tolerance,
                    &hit.shape1_face,
                    &hit.shape2_face,
                    &mut manifold.relative_contact_points_on1,
                    &mut manifold.relative_contact_points_on2,
                    draw.map(|r| ManifoldDraw {
                        renderer: r,
                        base_offset,
                        settings: step_draw,
                    })
                    .as_mut(),
                );
                ccd.hit_point_on2 = hit.contact_point_on2;
                ccd.manifold = Some(manifold);
            }
        };
        if draw_manifolds {
            ccd_bodies
                .par_iter_mut()
                .zip(draws.par_iter_mut())
                .for_each(|(ccd, draw)| sweep(ccd, Some(draw)));
            for d in draws.iter_mut() {
                self.buffers.drawn.backend.append(&mut d.backend);
            }
        } else {
            ccd_bodies.par_iter_mut().for_each(|ccd| sweep(ccd, None));
        }
        self.buffers.ccd.active_to_ccd = lookup.active_to_ccd;

        // Contact callbacks in a fixed order.
        for ccd in &mut self.buffers.ccd.bodies {
            let Some(manifold) = ccd.manifold.take() else {
                continue;
            };
            let body1 = self.bodies.get(ccd.body_id1).unwrap();
            let body2 = self.bodies.get(ccd.body_id2).unwrap();
            if body2.is_soft_body() {
                // The mass scales came from the soft body listener. Soft bodies get no friction
                // here, and restitution is the same for the whole body.
                let s = &mut ccd.contact_settings;
                s.combined_friction = 0.0;
                s.combined_restitution = (self.contacts.combine_restitution)(
                    body1,
                    SubShapeId::EMPTY,
                    body2,
                    SubShapeId::EMPTY,
                );
                s.is_sensor = false;
            } else {
                ccd.contact_settings = self.contacts.on_ccd_contact_added(body1, body2, &manifold);
            }
            if ccd.contact_settings.is_sensor {
                // Made a sensor by the listener: pass through.
                ccd.fraction_plus_slop = 1.0;
                ccd.body_id2 = BodyId::INVALID;
            } else {
                // The average contact point gives the same impulse as all points together.
                let points = &manifold.relative_contact_points_on2;
                let point = if points.len() > 1 {
                    points.iter().copied().sum::<Vec3A>() / points.len() as f32
                } else {
                    ccd.hit_point_on2
                };
                ccd.contact_point_on2 = manifold.base_offset + to_rvec3(point);
            }
        }
    }

    pub(super) fn phase_resolve_ccd_contacts(&mut self) {
        let ccd = &mut self.buffers.ccd;
        if ccd.bodies.is_empty() {
            return;
        }
        // Earliest hits first (then by id), so the result does not depend on the thread count.
        ccd.order.clear();
        ccd.order.extend(0..ccd.bodies.len() as u32);
        let list = &ccd.bodies;
        ccd.order.sort_unstable_by(|&a, &b| {
            let (a, b) = (&list[a as usize], &list[b as usize]);
            a.fraction_plus_slop
                .total_cmp(&b.fraction_plus_slop)
                .then(a.body_id1.cmp(&b.body_id1))
        });
        ccd.to_activate.clear();
        let min_velocity_for_restitution = self.settings.min_velocity_for_restitution;
        for k in 0..ccd.order.len() {
            let i = ccd.order[k] as usize;
            let c = ccd.bodies[i].clone();
            if c.body_id2.is_valid() {
                let body2 = self.bodies.get(c.body_id2).unwrap();
                let other = ccd.ccd_index(body2);
                if let Some(j) = other {
                    // The other swept body hit something later: it stops where we hit it and
                    // leaves the response to us.
                    let c2 = &mut ccd.bodies[j];
                    debug_assert!(c2.body_id2 != c.body_id1);
                    if c2.fraction > c.fraction {
                        c2.body_id2 = BodyId::INVALID;
                        c2.fraction_plus_slop = c.fraction;
                    }
                }
                // If the other body moved less than us before its own hit, we never reach it.
                if other.is_none_or(|j| ccd.bodies[j].fraction >= c.fraction) {
                    let (body1, body2) = self
                        .bodies
                        .pair_by_index_mut(c.body_id1.index(), c.body_id2.index());
                    let s = &c.contact_settings;
                    let r1_plus_u = to_vec3a(
                        c.contact_point_on2
                            - (body1.center_of_mass_position()
                                + to_rvec3(c.fraction * c.delta_position)),
                    );
                    let v1 = body1.point_velocity_com(r1_plus_u);
                    let inv_m1 =
                        s.inv_mass_scale1 * body1.motion_properties().unwrap().inverse_mass();
                    let inv_i1 = s.inv_inertia_scale1 * body1.inverse_inertia();
                    let r2 = to_vec3a(c.contact_point_on2 - body2.center_of_mass_position());
                    let v2 = body2.point_velocity_com(r2);
                    let relative_velocity = v2 - v1;
                    let normal_velocity = relative_velocity.dot(c.contact_normal);
                    let bias = if s.combined_restitution > 0.0
                        && normal_velocity < -min_velocity_for_restitution
                    {
                        s.combined_restitution * normal_velocity
                    } else {
                        0.0
                    };
                    let friction_direction = relative_velocity - normal_velocity * c.contact_normal;
                    let args = (r1_plus_u, r2, c.contact_normal, bias, friction_direction);
                    if body2.is_soft_body() {
                        let mark = self.soft_body_contact_listener.is_some();
                        solve_ccd_contact_vs_soft_body(
                            body1,
                            v1,
                            inv_m1,
                            &inv_i1,
                            r1_plus_u,
                            body2,
                            &c,
                            min_velocity_for_restitution,
                            mark,
                        );
                    } else {
                        match motion_code(body2.motion_type()) {
                            STATIC => solve_ccd_contact::<STATIC>(
                                body1, inv_m1, &inv_i1, args.0, body2, args.1, args.2, args.3,
                                args.4, s,
                            ),
                            KINEMATIC => solve_ccd_contact::<KINEMATIC>(
                                body1, inv_m1, &inv_i1, args.0, body2, args.1, args.2, args.3,
                                args.4, s,
                            ),
                            _ => solve_ccd_contact::<DYNAMIC>(
                                body1, inv_m1, &inv_i1, args.0, body2, args.1, args.2, args.3,
                                args.4, s,
                            ),
                        }
                    }
                    if body2.motion_type() == MotionType::Dynamic && !body2.is_active() {
                        ccd.to_activate.push(c.body_id2);
                    }
                    if self.contacts.step_draw.motion_quality_linear_cast {
                        let r = &mut self.buffers.drawn;
                        let hit = c.fraction * c.delta_position;
                        draw_body_shape(r, body1, hit, Color::YELLOW);
                        let slop = ccd.bodies[i].fraction_plus_slop * c.delta_position;
                        draw_body_shape(r, body1, slop, Color::ORANGE);
                        let p2 = c.contact_point_on2;
                        r.draw_arrow(p2, p2 - to_rvec3(c.contact_normal), Color::YELLOW, 0.1);
                        let at = body1.center_of_mass_position() + to_rvec3(hit);
                        let (v, w) = (body1.linear_velocity(), body1.angular_velocity());
                        r.draw_arrow(at, at + to_rvec3(v), Color::ORANGE, 0.1);
                        r.draw_arrow(at, at + to_rvec3(w), Color::PURPLE, 0.1);
                    }
                }
            }
            let fraction_plus_slop = ccd.bodies[i].fraction_plus_slop;
            self.bodies
                .get_mut(c.body_id1)
                .unwrap()
                .add_position_step(c.delta_position * fraction_plus_slop);
        }
        self.bodies.activate_bodies(&ccd.to_activate);
        ccd.bodies.clear();
        ccd.active_to_ccd.clear();
    }
}

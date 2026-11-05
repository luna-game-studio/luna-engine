//! Turns manifolds into contact constraints, keeps the contact cache across steps and solves the
//! constraints with sequential impulses.

use std::sync::Arc;

use crate::body::{Body, BodyId, BodyManager, MotionType};
use crate::collision::CollideShapeResult;
use crate::contact::cache::{
    CachedBodyPair, CachedContactPoint, CachedManifold, INVALID_HANDLE, ManifoldCache,
};
use crate::contact::constraint::{
    AngularFrictionPart, AxisPart, DYNAMIC, KINEMATIC, STATIC, Velocities, clamp_friction,
    motion_code,
};
use crate::contact::{
    CombineFunction, ContactListener, ContactManifold, ContactSettings, PhysicsUpdateError,
    SubShapeIdPair, ValidateResult, default_combine_friction, default_combine_restitution,
};
use crate::math::{Mat3A, RVec3, Vec3A, normalized_perpendicular, to_vec3a};
use crate::settings::PhysicsSettings;

/// Most contact points a constraint keeps.
pub(crate) const MAX_CONTACT_POINTS: usize = 4;

#[derive(Clone, Copy, Debug, Default)]
struct WorldContactPoint {
    non_penetration: AxisPart,
    distance_to_friction_center: f32,
}

/// A contact between two bodies for one step. `body1` has the lower id.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ContactConstraint {
    pub body1: u32,
    pub body2: u32,
    pub id1: BodyId,
    pub id2: BodyId,
    motion1: MotionType,
    motion2: MotionType,
    pub sort_key: u64,
    normal: Vec3A,
    tangent1: Vec3A,
    tangent2: Vec3A,
    combined_friction: f32,
    inv_mass1: f32,
    inv_inertia_scale1: f32,
    inv_mass2: f32,
    inv_inertia_scale2: f32,
    cached_manifold: u32,
    num_points: usize,
    friction1: AxisPart,
    friction2: AxisPart,
    angular_friction: AngularFrictionPart,
    points: [WorldContactPoint; MAX_CONTACT_POINTS],
}

/// Runs `$f::<M1, M2>` for the motion types of a constraint's bodies (one dynamic at least).
macro_rules! dispatch {
    ($m1:expr, $m2:expr, $f:ident($($arg:expr),*)) => {
        match (motion_code($m1), motion_code($m2)) {
            (DYNAMIC, DYNAMIC) => $f::<DYNAMIC, DYNAMIC>($($arg),*),
            (DYNAMIC, KINEMATIC) => $f::<DYNAMIC, KINEMATIC>($($arg),*),
            (DYNAMIC, STATIC) => $f::<DYNAMIC, STATIC>($($arg),*),
            (KINEMATIC, DYNAMIC) => $f::<KINEMATIC, DYNAMIC>($($arg),*),
            (STATIC, DYNAMIC) => $f::<STATIC, DYNAMIC>($($arg),*),
            (KINEMATIC, KINEMATIC) => $f::<KINEMATIC, KINEMATIC>($($arg),*),
            (KINEMATIC, STATIC) => $f::<KINEMATIC, STATIC>($($arg),*),
            (STATIC, KINEMATIC) => $f::<STATIC, KINEMATIC>($($arg),*),
            _ => unreachable!("static vs static never collides"),
        }
    };
}

/// Per-step inputs the constraint setup needs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StepInfo {
    pub dt: f32,
    pub gravity: Vec3A,
}

pub(crate) struct ContactConstraintManager {
    caches: [ManifoldCache; 2],
    write: usize,
    pub constraints: Vec<ContactConstraint>,
    pub listener: Option<Arc<dyn ContactListener>>,
    pub combine_friction: CombineFunction,
    pub combine_restitution: CombineFunction,
    pub max_body_pairs: u32,
    pub max_contact_constraints: u32,
    /// Sleeping bodies a new contact wants awake (applied by the step between body pairs).
    pub to_activate: Vec<BodyId>,
    pub errors: PhysicsUpdateError,
    step: StepInfo,
    settings: PhysicsSettings,
}

impl ContactConstraintManager {
    pub fn new(max_body_pairs: u32, max_contact_constraints: u32) -> Self {
        Self {
            caches: Default::default(),
            write: 0,
            constraints: Vec::new(),
            listener: None,
            combine_friction: default_combine_friction,
            combine_restitution: default_combine_restitution,
            max_body_pairs,
            max_contact_constraints,
            to_activate: Vec::new(),
            errors: PhysicsUpdateError::NONE,
            step: StepInfo {
                dt: 0.0,
                gravity: Vec3A::ZERO,
            },
            settings: PhysicsSettings::default(),
        }
    }

    /// Starts a collision step: empties the constraint buffer.
    pub fn prepare(&mut self, step: StepInfo, settings: &PhysicsSettings) {
        self.step = step;
        self.settings = *settings;
        self.constraints.clear();
    }

    fn split(&mut self) -> (&mut ManifoldCache, &mut ManifoldCache) {
        let [a, b] = &mut self.caches;
        if self.write == 0 { (b, a) } else { (a, b) }
    }

    fn read_cache(&self) -> &ManifoldCache {
        &self.caches[self.write ^ 1]
    }

    pub fn validate_contact_point(
        &self,
        body1: &Body,
        body2: &Body,
        base_offset: RVec3,
        result: &CollideShapeResult,
    ) -> ValidateResult {
        match &self.listener {
            Some(l) => l.on_contact_validate(body1, body2, base_offset, result),
            None => ValidateResult::AcceptAllContactsForThisBodyPair,
        }
    }

    fn default_settings(&self, b1: &Body, b2: &Body, key: &SubShapeIdPair) -> ContactSettings {
        ContactSettings {
            combined_friction: (self.combine_friction)(
                b1,
                key.sub_shape_id1,
                b2,
                key.sub_shape_id2,
            ),
            combined_restitution: (self.combine_restitution)(
                b1,
                key.sub_shape_id1,
                b2,
                key.sub_shape_id2,
            ),
            is_sensor: b1.is_sensor() || b2.is_sensor(),
            ..Default::default()
        }
    }

    /// Copies last step's manifolds forward when the pair barely moved relative to each other.
    /// Returns true when the pair is handled (no narrow phase needed).
    pub fn get_contacts_from_cache(&mut self, a: &Body, b: &Body) -> bool {
        let (body1, body2) = if a.id() < b.id() { (a, b) } else { (b, a) };
        let key = (body1.id(), body2.id());
        let Some(input_handle) = self.read_cache().find_body_pair(key) else {
            return false;
        };
        let input = self.read_cache().body_pairs[input_handle as usize];

        let inv_r1 = body1.rotation().conjugate();
        let delta_position =
            inv_r1 * to_vec3a(body2.center_of_mass_position() - body1.center_of_mass_position());
        if (delta_position - input.delta_position).length_squared()
            > self.settings.body_pair_cache_max_delta_position_sq
        {
            return false;
        }
        // |p . q| = cos(angle / 2) of the rotation between the old and new relative orientation.
        let delta_rotation = inv_r1 * body2.rotation();
        if delta_rotation.dot(input.delta_rotation).abs()
            < self.settings.body_pair_cache_cos_max_delta_rotation_div2
        {
            return false;
        }

        if self.write_cache_full_of_body_pairs() {
            return true;
        }
        let (_, write) = self.split();
        let output_handle = write.create_body_pair(key, input);
        if input.first_manifold == INVALID_HANDLE {
            return true;
        }
        dispatch!(
            body1.motion_type(),
            body2.motion_type(),
            copy_cached_manifolds(self, body1, body2, input.first_manifold, output_handle)
        );
        true
    }

    fn write_cache_full_of_body_pairs(&mut self) -> bool {
        let full = self.caches[self.write].body_pairs.len() >= self.max_body_pairs as usize;
        if full {
            self.errors |= PhysicsUpdateError::BODY_PAIR_CACHE_FULL;
        }
        full
    }

    fn manifold_cache_full(&mut self) -> bool {
        // shortcut: manifolds share the budget of body pairs plus constraints instead of a byte arena; size it explicitly if a scene needs more.
        let full = self.caches[self.write].manifolds.len()
            >= (self.max_body_pairs + self.max_contact_constraints) as usize;
        if full {
            self.errors |= PhysicsUpdateError::MANIFOLD_CACHE_FULL;
        }
        full
    }

    /// Records that `body1` and `body2` were collided this step (even if nothing was found).
    pub fn add_body_pair(&mut self, a: &Body, b: &Body) -> Option<u32> {
        let (body1, body2) = if a.id() < b.id() { (a, b) } else { (b, a) };
        if self.write_cache_full_of_body_pairs() {
            return None;
        }
        let inv_r1 = body1.rotation().conjugate();
        let pair = CachedBodyPair {
            delta_position: inv_r1
                * to_vec3a(body2.center_of_mass_position() - body1.center_of_mass_position()),
            delta_rotation: inv_r1 * body2.rotation(),
            first_manifold: INVALID_HANDLE,
        };
        let (_, write) = self.split();
        Some(write.create_body_pair((body1.id(), body2.id()), pair))
    }

    /// Adds a manifold found by the narrow phase: fires added/persisted, caches it and makes a
    /// constraint unless it is a sensor contact or neither body can respond.
    /// `activate_and_link` is cleared after the first constraint of a body pair.
    pub fn add_contact_constraint(
        &mut self,
        activate_and_link: &mut bool,
        body_pair: u32,
        a: &Body,
        b: &Body,
        manifold: &ContactManifold,
    ) {
        debug_assert!(manifold.world_space_normal.is_normalized());
        let swapped;
        let (body1, body2, manifold) = if b.id() < a.id() {
            swapped = manifold.swap_shapes();
            (b, a, &swapped)
        } else {
            (a, b, manifold)
        };
        dispatch!(
            body1.motion_type(),
            body2.motion_type(),
            add_constraint(self, activate_and_link, body_pair, body1, body2, manifold)
        );
    }

    /// Makes the write cache the read cache and reports contacts that were not seen again.
    pub fn finalize_contact_cache(&mut self) {
        self.write ^= 1;
        let old_read = &mut self.caches[self.write];
        if let Some(listener) = &self.listener {
            for m in old_read.manifolds.iter().filter(|m| !m.persisted) {
                listener.on_contact_removed(&m.key);
            }
        }
        old_read.clear();
    }

    /// True when the last step found a manifold between the two bodies.
    pub fn were_bodies_in_contact(&self, a: BodyId, b: BodyId) -> bool {
        let key = if a < b { (a, b) } else { (b, a) };
        let read = self.read_cache();
        read.find_body_pair(key)
            .is_some_and(|h| read.body_pairs[h as usize].first_manifold != INVALID_HANDLE)
    }

    /// Orders constraint indices by (sub shape pair hash, body 1 id, body 2 id): independent of
    /// the order the narrow phase found them in.
    pub fn sort_contacts(&self, order: &mut [u32]) {
        order.sort_unstable_by_key(|&i| {
            let c = &self.constraints[i as usize];
            (c.sort_key, c.id1, c.id2)
        });
    }

    /// Applies last step's impulses; `on_dynamic` sees every dynamic body involved.
    pub fn warm_start(
        &mut self,
        bodies: &mut BodyManager,
        order: &[u32],
        ratio: f32,
        on_dynamic: &mut dyn FnMut(&Body),
    ) {
        for &i in order {
            let c = &mut self.constraints[i as usize];
            let (b1, b2) = bodies.pair_by_index_mut(c.body1, c.body2);
            dispatch!(
                c.motion1,
                c.motion2,
                warm_start_constraint(c, b1, b2, ratio)
            );
            if b1.is_dynamic() {
                on_dynamic(b1);
            }
            if b2.is_dynamic() {
                on_dynamic(b2);
            }
        }
    }

    /// One velocity iteration over `order`; returns true if any impulse was applied.
    pub fn solve_velocity(&mut self, bodies: &mut BodyManager, order: &[u32]) -> bool {
        let mut any = false;
        for &i in order {
            let c = &mut self.constraints[i as usize];
            let (b1, b2) = bodies.pair_by_index_mut(c.body1, c.body2);
            any |= dispatch!(c.motion1, c.motion2, solve_velocity_constraint(c, b1, b2));
        }
        any
    }

    /// Saves the accumulated impulses in the cache to warm start the next step.
    pub fn store_applied_impulses(&mut self, order: &[u32]) {
        let write = self.write;
        for &i in order {
            let c = &self.constraints[i as usize];
            let m = &mut self.caches[write].manifolds[c.cached_manifold as usize];
            for (cp, wcp) in m.points.iter_mut().zip(&c.points[..c.num_points]) {
                cp.non_penetration_lambda = wcp.non_penetration.total_lambda();
            }
            m.friction_lambda = [c.friction1.total_lambda(), c.friction2.total_lambda()];
            m.angular_friction_lambda = c.angular_friction.total_lambda();
        }
    }

    /// One position iteration over `order`; returns true if any body was moved.
    pub fn solve_position(&mut self, bodies: &mut BodyManager, order: &[u32]) -> bool {
        let mut any = false;
        let settings = self.settings;
        // The cache was swapped after the velocity solve, so this step's manifolds are read now.
        let cache = &self.caches[self.write ^ 1];
        for &i in order {
            let c = &mut self.constraints[i as usize];
            let m = &cache.manifolds[c.cached_manifold as usize];
            let (b1, b2) = bodies.pair_by_index_mut(c.body1, c.body2);
            any |= dispatch!(
                c.motion1,
                c.motion2,
                solve_position_constraint(c, b1, b2, m, &settings)
            );
        }
        any
    }

    /// Number of velocity and position steps for the bodies in `order` (per body overrides win
    /// over the defaults when larger).
    pub fn solver_steps(&self, bodies: &BodyManager, order: &[u32]) -> (u32, u32) {
        let (mut vel, mut pos) = (0, 0);
        let (mut default_vel, mut default_pos) = (false, false);
        for &i in order {
            let c = &self.constraints[i as usize];
            for index in [c.body1, c.body2] {
                let body = bodies.get_by_index(index).expect("constraint body exists");
                if let Some(mp) = body.motion_properties().filter(|_| body.is_dynamic()) {
                    let (v, p) = (
                        mp.num_velocity_steps_override(),
                        mp.num_position_steps_override(),
                    );
                    vel = vel.max(v);
                    pos = pos.max(p);
                    default_vel |= v == 0;
                    default_pos |= p == 0;
                }
            }
        }
        if default_vel {
            vel = vel.max(self.settings.num_velocity_steps);
        }
        if default_pos {
            pos = pos.max(self.settings.num_position_steps);
        }
        (vel, pos)
    }

    /// Reserves a constraint slot and wakes/links the bodies on the first contact of a pair.
    #[allow(clippy::too_many_arguments)]
    fn create_constraint(
        &mut self,
        activate_and_link: &mut bool,
        body1: &Body,
        body2: &Body,
        sort_key: u64,
        cached_manifold: u32,
        normal: Vec3A,
        settings: &ContactSettings,
        num_points: usize,
    ) -> Option<usize> {
        if self.constraints.len() >= self.max_contact_constraints as usize {
            self.errors |= PhysicsUpdateError::CONTACT_CONSTRAINTS_FULL;
            return None;
        }
        if std::mem::take(activate_and_link) {
            for body in [body1, body2] {
                if body.is_dynamic() && !body.is_active() {
                    self.to_activate.push(body.id());
                }
            }
        }
        let tangent1 = normalized_perpendicular(normal);
        self.constraints.push(ContactConstraint {
            body1: body1.id().index(),
            body2: body2.id().index(),
            id1: body1.id(),
            id2: body2.id(),
            motion1: body1.motion_type(),
            motion2: body2.motion_type(),
            sort_key,
            normal,
            tangent1,
            tangent2: normal.cross(tangent1),
            combined_friction: settings.combined_friction,
            inv_mass1: 0.0,
            inv_inertia_scale1: settings.inv_inertia_scale1,
            inv_mass2: 0.0,
            inv_inertia_scale2: settings.inv_inertia_scale2,
            cached_manifold,
            num_points,
            friction1: AxisPart::default(),
            friction2: AxisPart::default(),
            angular_friction: AngularFrictionPart::default(),
            points: Default::default(),
        });
        Some(self.constraints.len() - 1)
    }

    fn notify_persisted(&self, b1: &Body, b2: &Body, m: &ContactManifold, s: &mut ContactSettings) {
        if let Some(l) = &self.listener {
            l.on_contact_persisted(b1, b2, m, s);
        }
    }
}

/// A sensor contact, or one where neither body can respond, gets no constraint.
fn needs_constraint<const M1: u8, const M2: u8>(s: &ContactSettings) -> bool {
    !s.is_sensor
        && ((M1 == DYNAMIC && s.inv_mass_scale1 != 0.0)
            || (M2 == DYNAMIC && s.inv_mass_scale2 != 0.0))
}

/// Scaled inverse mass and world inverse inertia of a body (zero unless dynamic).
fn scaled_mass<const M: u8>(
    body: &Body,
    rotation: &Mat3A,
    mass_scale: f32,
    inertia_scale: f32,
) -> (f32, Mat3A) {
    if M != DYNAMIC {
        return (0.0, Mat3A::ZERO);
    }
    let mp = body
        .motion_properties()
        .expect("dynamic bodies have motion properties");
    (
        mass_scale * mp.inverse_mass(),
        inertia_scale * mp.inverse_inertia_for_rotation(rotation),
    )
}

#[allow(clippy::too_many_arguments)]
fn setup_contact_point<const M1: u8, const M2: u8>(
    wcp: &mut WorldContactPoint,
    step: StepInfo,
    body1: &Body,
    body2: &Body,
    inv_m1: f32,
    inv_m2: f32,
    inv_i1: &Mat3A,
    inv_i2: &Mat3A,
    r1: Vec3A,
    r2: Vec3A,
    penetration: f32,
    normal: Vec3A,
    settings: &ContactSettings,
    min_velocity_for_restitution: f32,
) {
    let mp1 = body1.motion_properties();
    let mp2 = body2.motion_properties();
    let point_velocity1 = || mp1.unwrap().point_velocity_com(r1);
    let point_velocity2 = || mp2.unwrap().point_velocity_com(r2);
    let relative_velocity = if M1 != STATIC && M2 != STATIC {
        point_velocity2() - point_velocity1()
    } else if M1 != STATIC {
        -point_velocity1()
    } else {
        point_velocity2()
    };
    let normal_velocity = relative_velocity.dot(normal);

    // A separated (speculative) contact may close the gap this step but not more.
    let speculative_bias = (-penetration / step.dt).max(0.0);

    let bias =
        if settings.combined_restitution > 0.0 && normal_velocity < -min_velocity_for_restitution {
            if normal_velocity < -speculative_bias {
                // Gravity and forces were applied at the start of the step although the bodies were
                // already touching: remove what they added towards the contact before bouncing.
                let mut relative_acceleration = if M1 != STATIC && M2 != STATIC {
                    step.gravity * (mp2.unwrap().gravity_factor() - mp1.unwrap().gravity_factor())
                } else if M1 != STATIC {
                    -step.gravity * mp1.unwrap().gravity_factor()
                } else {
                    step.gravity * mp2.unwrap().gravity_factor()
                };
                if M1 == DYNAMIC {
                    let mp1 = mp1.unwrap();
                    relative_acceleration -= mp1.accumulated_force() * mp1.inverse_mass();
                }
                if M2 == DYNAMIC {
                    let mp2 = mp2.unwrap();
                    relative_acceleration += mp2.accumulated_force() * mp2.inverse_mass();
                }
                let force_delta_velocity = (relative_acceleration.dot(normal) * step.dt).min(0.0);
                settings.combined_restitution * (normal_velocity - force_delta_velocity)
            } else {
                // Predicted not to hit; if other constraints make it hit, it won't bounce.
                speculative_bias
            }
        } else {
            speculative_bias
        };
    wcp.non_penetration
        .calculate::<M1, M2>(inv_m1, inv_i1, r1, inv_m2, inv_i2, r2, normal, bias);
}

/// Friction acts once at the average contact point of each body: two tangent axes bounded by
/// `friction * sum(normal impulses)` and a twist bounded by `friction * sum(distance * impulse)`.
#[allow(clippy::too_many_arguments)]
fn setup_friction<const M1: u8, const M2: u8>(
    c: &mut ContactConstraint,
    inv_i1: &Mat3A,
    inv_i2: &Mat3A,
    r1: &[Vec3A],
    r2: &[Vec3A],
    settings: &ContactSettings,
) {
    if settings.combined_friction <= 0.0 {
        c.friction1.deactivate();
        c.friction2.deactivate();
        c.angular_friction.deactivate();
        return;
    }
    let n = c.num_points;
    let mut friction_point1 = r1[0];
    let mut friction_point2 = r2[0];
    for i in 1..n {
        friction_point1 += r1[i];
        friction_point2 += r2[i];
    }
    friction_point1 /= n as f32;
    friction_point2 /= n as f32;
    let normal = c.normal;
    for (p, r) in c.points[..n].iter_mut().zip(r1) {
        let delta = *r - friction_point1;
        p.distance_to_friction_center = (delta - delta.dot(normal) * normal).length();
    }
    let surface_velocity = settings.relative_linear_surface_velocity
        + settings
            .relative_angular_surface_velocity
            .cross(friction_point1);
    let (t1, t2) = (c.tangent1, c.tangent2);
    let (m1, m2) = (c.inv_mass1, c.inv_mass2);
    c.friction1.calculate::<M1, M2>(
        m1,
        inv_i1,
        friction_point1,
        m2,
        inv_i2,
        friction_point2,
        t1,
        t1.dot(surface_velocity),
    );
    c.friction2.calculate::<M1, M2>(
        m1,
        inv_i1,
        friction_point1,
        m2,
        inv_i2,
        friction_point2,
        t2,
        t2.dot(surface_velocity),
    );
    if n > 1 {
        c.angular_friction.calculate::<M1, M2>(
            inv_i1,
            inv_i2,
            normal,
            settings.relative_angular_surface_velocity.dot(normal),
        );
    } else {
        c.angular_friction.deactivate();
    }
}

fn copy_cached_manifolds<const M1: u8, const M2: u8>(
    mgr: &mut ContactConstraintManager,
    body1: &Body,
    body2: &Body,
    first_input: u32,
    output_pair: u32,
) {
    let rotation1 = Mat3A::from_quat(body1.rotation());
    let rotation2 = Mat3A::from_quat(body2.rotation());
    let delta_com = to_vec3a(body1.center_of_mass_position() - body2.center_of_mass_position());
    let step = mgr.step;
    let min_vel = mgr.settings.min_velocity_for_restitution;

    let mut output_handle = INVALID_HANDLE;
    let mut input_handle = first_input;
    let mut link_bodies = true;
    while input_handle != INVALID_HANDLE {
        if mgr.manifold_cache_full() {
            break;
        }
        let (read, write) = mgr.split();
        let input = &mut read.manifolds[input_handle as usize];
        // Seen again, so no removed callback for it.
        input.persisted = true;
        let mut output = *input;
        output.persisted = false;
        output.next_with_same_body_pair = output_handle;
        input_handle = input.next_with_same_body_pair;
        let key = output.key;
        output_handle = write.create_manifold(output);

        let mut settings = mgr.default_settings(body1, body2, &key);
        let normal = (rotation2 * output.contact_normal).normalize();

        if mgr.listener.is_some() {
            let mut manifold = ContactManifold {
                base_offset: body1.center_of_mass_position(),
                world_space_normal: normal,
                sub_shape_id1: key.sub_shape_id1,
                sub_shape_id2: key.sub_shape_id2,
                ..Default::default()
            };
            // The depth is not cached; estimate it from the points.
            let mut depth = -f32::MAX;
            for cp in &output.points[..output.num_points as usize] {
                let p1 = rotation1 * cp.position1;
                let p2 = rotation2 * cp.position2 - delta_com;
                manifold.relative_contact_points_on1.push(p1);
                manifold.relative_contact_points_on2.push(p2);
                depth = depth.max((p1 - p2).dot(normal));
            }
            manifold.penetration_depth = depth;
            mgr.notify_persisted(body1, body2, &manifold, &mut settings);
        }
        debug_assert!(
            settings.is_sensor || !(body1.is_sensor() || body2.is_sensor()),
            "a contact listener cannot turn a sensor contact into a regular one"
        );

        if needs_constraint::<M1, M2>(&settings) {
            let num_points = output.num_points as usize;
            let Some(ci) = mgr.create_constraint(
                &mut link_bodies,
                body1,
                body2,
                key.hash64(),
                output_handle,
                normal,
                &settings,
                num_points,
            ) else {
                break;
            };
            let (inv_m1, inv_i1) = scaled_mass::<M1>(
                body1,
                &rotation1,
                settings.inv_mass_scale1,
                settings.inv_inertia_scale1,
            );
            let (inv_m2, inv_i2) = scaled_mass::<M2>(
                body2,
                &rotation2,
                settings.inv_mass_scale2,
                settings.inv_inertia_scale2,
            );
            let c = &mut mgr.constraints[ci];
            c.inv_mass1 = inv_m1;
            c.inv_mass2 = inv_m2;
            let mut r1 = [Vec3A::ZERO; MAX_CONTACT_POINTS];
            let mut r2 = [Vec3A::ZERO; MAX_CONTACT_POINTS];
            for i in 0..num_points {
                let cp = &output.points[i];
                r1[i] = rotation1 * cp.position1;
                r2[i] = rotation2 * cp.position2;
                let penetration = (r1[i] - r2[i] + delta_com).dot(normal);
                let wcp = &mut c.points[i];
                wcp.non_penetration
                    .set_total_lambda(cp.non_penetration_lambda);
                setup_contact_point::<M1, M2>(
                    wcp,
                    step,
                    body1,
                    body2,
                    inv_m1,
                    inv_m2,
                    &inv_i1,
                    &inv_i2,
                    r1[i],
                    r2[i],
                    penetration,
                    normal,
                    &settings,
                    min_vel,
                );
            }
            c.friction1.set_total_lambda(output.friction_lambda[0]);
            c.friction2.set_total_lambda(output.friction_lambda[1]);
            c.angular_friction
                .set_total_lambda(output.angular_friction_lambda);
            setup_friction::<M1, M2>(c, &inv_i1, &inv_i2, &r1, &r2, &settings);
        }
    }
    let (_, write) = mgr.split();
    write.body_pairs[output_pair as usize].first_manifold = output_handle;
}

fn add_constraint<const M1: u8, const M2: u8>(
    mgr: &mut ContactConstraintManager,
    activate_and_link: &mut bool,
    body_pair: u32,
    body1: &Body,
    body2: &Body,
    manifold: &ContactManifold,
) {
    let key = SubShapeIdPair {
        body1: body1.id(),
        sub_shape_id1: manifold.sub_shape_id1,
        body2: body2.id(),
        sub_shape_id2: manifold.sub_shape_id2,
    };
    let num_points = manifold.relative_contact_points_on1.len();
    debug_assert!(num_points <= MAX_CONTACT_POINTS);
    debug_assert_eq!(num_points, manifold.relative_contact_points_on2.len());
    if mgr.manifold_cache_full() {
        return;
    }

    // Normal in the space of body 2 (usually the static one).
    let normal_local = (body2.rotation().conjugate() * manifold.world_space_normal).normalize();
    let mut settings = mgr.default_settings(body1, body2, &key);

    let old = mgr.read_cache().find_manifold(&key);
    let old_manifold: Option<CachedManifold> = old.map(|h| {
        let (read, _) = mgr.split();
        read.manifolds[h as usize].persisted = true;
        read.manifolds[h as usize]
    });
    if let Some(l) = &mgr.listener {
        if old_manifold.is_some() {
            l.on_contact_persisted(body1, body2, manifold, &mut settings);
        } else {
            l.on_contact_added(body1, body2, manifold, &mut settings);
        }
    }
    debug_assert!(
        settings.is_sensor || !(body1.is_sensor() || body2.is_sensor()),
        "a contact listener cannot turn a sensor contact into a regular one"
    );

    let body1_com_minus_base = to_vec3a(body1.center_of_mass_position() - manifold.base_offset);
    let body2_com_minus_base = to_vec3a(body2.center_of_mass_position() - manifold.base_offset);
    let inv_r1 = body1.rotation().conjugate();
    let inv_r2 = body2.rotation().conjugate();
    let to_local1 = |p: Vec3A| inv_r1 * (p - body1_com_minus_base);
    let to_local2 = |p: Vec3A| inv_r2 * (p - body2_com_minus_base);

    let mut cached = CachedManifold {
        key,
        next_with_same_body_pair: INVALID_HANDLE,
        contact_normal: normal_local,
        friction_lambda: [0.0; 2],
        angular_friction_lambda: 0.0,
        persisted: false,
        num_points: num_points as u32,
        points: Default::default(),
    };
    for i in 0..num_points {
        cached.points[i] = CachedContactPoint {
            position1: to_local1(manifold.relative_contact_points_on1[i]),
            position2: to_local2(manifold.relative_contact_points_on2[i]),
            non_penetration_lambda: 0.0,
        };
    }
    let (_, write) = mgr.split();
    let handle = write.create_manifold(cached);

    if needs_constraint::<M1, M2>(&settings) {
        let Some(ci) = mgr.create_constraint(
            activate_and_link,
            body1,
            body2,
            key.hash64(),
            handle,
            manifold.world_space_normal,
            &settings,
            num_points,
        ) else {
            // Leave the manifold without points so the cache never warm starts from it.
            let (_, write) = mgr.split();
            write.manifolds[handle as usize].num_points = 0;
            return;
        };
        let rotation1 = Mat3A::from_quat(body1.rotation());
        let rotation2 = Mat3A::from_quat(body2.rotation());
        let (inv_m1, inv_i1) = scaled_mass::<M1>(
            body1,
            &rotation1,
            settings.inv_mass_scale1,
            settings.inv_inertia_scale1,
        );
        let (inv_m2, inv_i2) = scaled_mass::<M2>(
            body2,
            &rotation2,
            settings.inv_mass_scale2,
            settings.inv_inertia_scale2,
        );
        let step = mgr.step;
        let preserve_dist_sq = mgr.settings.contact_point_preserve_lambda_max_dist_sq;
        let min_vel = mgr.settings.min_velocity_for_restitution;
        let c = &mut mgr.constraints[ci];
        c.inv_mass1 = inv_m1;
        c.inv_mass2 = inv_m2;
        let mut r1 = [Vec3A::ZERO; MAX_CONTACT_POINTS];
        let mut r2 = [Vec3A::ZERO; MAX_CONTACT_POINTS];
        for i in 0..num_points {
            let p1 = manifold.relative_contact_points_on1[i];
            let p2 = manifold.relative_contact_points_on2[i];
            let cp = cached.points[i];
            // Warm start from a cached point close to this one on both bodies.
            let lambda = old_manifold
                .iter()
                .flat_map(|m| m.points[..m.num_points as usize].iter())
                .find(|o| {
                    (o.position1 - cp.position1).length_squared() <= preserve_dist_sq
                        && (o.position2 - cp.position2).length_squared() <= preserve_dist_sq
                })
                .map_or(0.0, |o| o.non_penetration_lambda);
            let wcp = &mut c.points[i];
            wcp.non_penetration.set_total_lambda(lambda);
            let penetration = (p1 - p2).dot(manifold.world_space_normal);
            r1[i] = p1 - body1_com_minus_base;
            r2[i] = p2 - body2_com_minus_base;
            setup_contact_point::<M1, M2>(
                wcp,
                step,
                body1,
                body2,
                inv_m1,
                inv_m2,
                &inv_i1,
                &inv_i2,
                r1[i],
                r2[i],
                penetration,
                manifold.world_space_normal,
                &settings,
                min_vel,
            );
        }
        let (f, af) = old_manifold.map_or(([0.0; 2], 0.0), |m| {
            (m.friction_lambda, m.angular_friction_lambda)
        });
        c.friction1.set_total_lambda(f[0]);
        c.friction2.set_total_lambda(f[1]);
        c.angular_friction.set_total_lambda(af);
        setup_friction::<M1, M2>(c, &inv_i1, &inv_i2, &r1, &r2, &settings);
    }

    let (_, write) = mgr.split();
    let pair = &mut write.body_pairs[body_pair as usize];
    write.manifolds[handle as usize].next_with_same_body_pair = pair.first_manifold;
    pair.first_manifold = handle;
}

fn velocities<const M1: u8, const M2: u8>(b1: &Body, b2: &Body) -> Velocities {
    let mut v = Velocities::default();
    if M1 != STATIC {
        v.linear1 = b1.linear_velocity();
        v.angular1 = b1.angular_velocity();
    }
    if M2 != STATIC {
        v.linear2 = b2.linear_velocity();
        v.angular2 = b2.angular_velocity();
    }
    v
}

fn store_velocities<const M1: u8, const M2: u8>(b1: &mut Body, b2: &mut Body, v: &Velocities) {
    if M1 == DYNAMIC {
        let mp = b1.motion_properties_mut().unwrap();
        mp.set_linear_velocity(v.linear1);
        mp.angular_velocity = v.angular1;
    }
    if M2 == DYNAMIC {
        let mp = b2.motion_properties_mut().unwrap();
        mp.set_linear_velocity(v.linear2);
        mp.angular_velocity = v.angular2;
    }
}

fn warm_start_constraint<const M1: u8, const M2: u8>(
    c: &mut ContactConstraint,
    b1: &mut Body,
    b2: &mut Body,
    ratio: f32,
) {
    let mut v = velocities::<M1, M2>(b1, b2);
    let (m1, m2) = (c.inv_mass1, c.inv_mass2);
    let mut any = false;
    if c.friction1.is_active() {
        any |= c
            .friction1
            .warm_start::<M1, M2>(&mut v, m1, m2, c.tangent1, ratio);
    }
    if c.friction2.is_active() {
        any |= c
            .friction2
            .warm_start::<M1, M2>(&mut v, m1, m2, c.tangent2, ratio);
    }
    if c.angular_friction.is_active() {
        any |= c.angular_friction.warm_start::<M1, M2>(&mut v, ratio);
    }
    for p in &mut c.points[..c.num_points] {
        any |= p
            .non_penetration
            .warm_start::<M1, M2>(&mut v, m1, m2, c.normal, ratio);
    }
    if any {
        store_velocities::<M1, M2>(b1, b2, &v);
    }
}

fn solve_velocity_constraint<const M1: u8, const M2: u8>(
    c: &mut ContactConstraint,
    b1: &mut Body,
    b2: &mut Body,
) -> bool {
    let mut v = velocities::<M1, M2>(b1, b2);
    let (m1, m2) = (c.inv_mass1, c.inv_mass2);
    let mut any = false;

    let linear_friction = c.friction1.is_active() || c.friction2.is_active();
    let angular_friction = c.angular_friction.is_active();
    // Friction is bounded by last iteration's normal impulses: non-penetration is solved last
    // because it matters most.
    let (mut max_linear, mut max_angular) = (0.0, 0.0);
    if linear_friction || angular_friction {
        for p in &c.points[..c.num_points] {
            let lambda = p.non_penetration.total_lambda();
            max_linear += lambda;
            max_angular += p.distance_to_friction_center * lambda;
        }
        max_linear *= c.combined_friction;
        max_angular *= c.combined_friction;
    }
    if linear_friction {
        let mut lambda1 = c.friction1.solve_total_lambda::<M1, M2>(&v, c.tangent1);
        let mut lambda2 = c.friction2.solve_total_lambda::<M1, M2>(&v, c.tangent2);
        clamp_friction(&mut lambda1, &mut lambda2, max_linear);
        any |= c
            .friction1
            .apply_total_lambda::<M1, M2>(&mut v, m1, m2, c.tangent1, lambda1);
        any |= c
            .friction2
            .apply_total_lambda::<M1, M2>(&mut v, m1, m2, c.tangent2, lambda2);
    }
    if angular_friction {
        any |= c
            .angular_friction
            .solve::<M1, M2>(&mut v, c.normal, -max_angular, max_angular);
    }
    for p in &mut c.points[..c.num_points] {
        // Contacts push, never pull.
        let total = p
            .non_penetration
            .solve_total_lambda::<M1, M2>(&v, c.normal)
            .max(0.0);
        any |= p
            .non_penetration
            .apply_total_lambda::<M1, M2>(&mut v, m1, m2, c.normal, total);
    }
    if any {
        store_velocities::<M1, M2>(b1, b2, &v);
    }
    any
}

fn solve_position_constraint<const M1: u8, const M2: u8>(
    c: &mut ContactConstraint,
    b1: &mut Body,
    b2: &mut Body,
    m: &CachedManifold,
    settings: &PhysicsSettings,
) -> bool {
    let mut any = false;
    // The bodies may have moved since the last iteration: recompute from the cached points.
    let rotation1 = Mat3A::from_quat(b1.rotation());
    let rotation2 = Mat3A::from_quat(b2.rotation());
    let delta_com = to_vec3a(b1.center_of_mass_position() - b2.center_of_mass_position());
    for (wcp, ccp) in c.points[..c.num_points].iter_mut().zip(&m.points) {
        let r1 = rotation1 * ccp.position1;
        let r2 = rotation2 * ccp.position2;
        // Allow `penetration_slop` so touching contacts don't flicker (and lose their warm
        // start); cap the correction per iteration at `max_penetration_distance`.
        let separation = ((r2 - r1 - delta_com).dot(c.normal) + settings.penetration_slop)
            .max(-settings.max_penetration_distance);
        if separation < 0.0 {
            let (_, inv_i1) = scaled_mass::<M1>(b1, &rotation1, 1.0, c.inv_inertia_scale1);
            let (_, inv_i2) = scaled_mass::<M2>(b2, &rotation2, 1.0, c.inv_inertia_scale2);
            wcp.non_penetration.calculate::<M1, M2>(
                c.inv_mass1,
                &inv_i1,
                r1,
                c.inv_mass2,
                &inv_i2,
                r2,
                c.normal,
                0.0,
            );
            any |= wcp.non_penetration.solve_position::<M1, M2>(
                b1,
                c.inv_mass1,
                b2,
                c.inv_mass2,
                c.normal,
                separation,
                settings.baumgarte,
            );
        }
    }
    any
}

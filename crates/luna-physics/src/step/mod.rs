//! The simulation step: a fixed list of phases run once per collision step.
//!
//! Every phase works over batches of active bodies, body pairs or constraints. The executor
//! here runs them on the calling thread in order; the batch boundaries and the reused buffers
//! are where a parallel executor plugs in.

mod narrow_phase;
#[cfg(test)]
mod tests;

pub(crate) use narrow_phase::{NarrowPhase, ReductionManifold};
pub use narrow_phase::{SimCollideBodyVsBody, SimShapeFilter, default_sim_collide_body_vs_body};

use std::sync::Arc;

use crate::body::{BodyId, BodyPair};
use crate::broadphase::UpdateState;
use crate::collision::AllHitCollector;
use crate::contact::{PhysicsUpdateError, StepInfo};
use crate::world::PhysicsWorld;

/// What a step listener is told about the collision step that is about to run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepListenerContext {
    /// Duration of this collision step (the update's delta time / collision steps).
    pub delta_time: f32,
    pub is_first_step: bool,
    pub is_last_step: bool,
}

/// Called before every collision step; may change bodies (wake them, set velocities, ...).
pub trait PhysicsStepListener: Send + Sync {
    fn on_step(&self, context: &StepListenerContext, world: &mut PhysicsWorld);
}

/// The phases of one collision step, in the order they run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepPhase {
    /// Step listeners; the active body count is snapshotted first (bodies they wake get no
    /// gravity this step).
    StepListeners,
    /// Rebuilds one dirty broadphase tree off to the side.
    BroadPhasePrepare,
    /// Gravity, forces, gyroscopic torque, damping and velocity limits of dynamic bodies that
    /// were active at the start of the step (batches of 64).
    ApplyGravity,
    /// Broadphase pairs of the active bodies (batches of 16) and their narrow phase: contact
    /// cache reuse, manifolds, contact constraints. Bodies woken by contacts join the batches.
    FindCollisions,
    /// Swaps in the rebuilt broadphase tree.
    BroadPhaseFinalize,
    /// Sorts the contacts, warm starts them and runs the velocity iterations.
    SolveVelocityConstraints,
    /// Clamps velocities and moves the active bodies (batches of 64).
    IntegrateVelocity,
    /// Swaps the contact cache and reports contacts that were not seen again.
    ContactRemovedCallbacks,
    /// Position iterations, then new bounds for the broadphase (and forces reset after the last
    /// collision step).
    SolvePositionConstraints,
}

/// The fixed phase list of a collision step.
pub const STEP_PHASES: [StepPhase; 9] = [
    StepPhase::StepListeners,
    StepPhase::BroadPhasePrepare,
    StepPhase::ApplyGravity,
    StepPhase::FindCollisions,
    StepPhase::BroadPhaseFinalize,
    StepPhase::SolveVelocityConstraints,
    StepPhase::IntegrateVelocity,
    StepPhase::ContactRemovedCallbacks,
    StepPhase::SolvePositionConstraints,
];

const APPLY_GRAVITY_BATCH: usize = 64;
const ACTIVE_BODIES_BATCH: usize = 16;
const INTEGRATE_VELOCITY_BATCH: usize = 64;

/// Buffers reused by every step so stepping does not allocate once warmed up.
#[derive(Default)]
pub(crate) struct StepBuffers {
    pairs: AllHitCollector<BodyPair>,
    manifolds: Vec<ReductionManifold>,
    contact_order: Vec<u32>,
    to_activate: Vec<BodyId>,
}

impl StepBuffers {
    /// Capacity of every buffer (to check that warmed up steps do not grow them).
    #[cfg(test)]
    pub fn capacities(&self) -> [usize; 4] {
        [
            self.pairs.hits.capacity(),
            self.manifolds.capacity(),
            self.contact_order.capacity(),
            self.to_activate.capacity(),
        ]
    }
}

/// State of one collision step shared between its phases.
pub(crate) struct StepContext {
    pub dt: f32,
    pub is_first: bool,
    pub is_last: bool,
    pub warm_start_ratio: f32,
    pub num_active_at_start: usize,
    pub broad_phase_update: Option<UpdateState>,
    pub num_position_steps: u32,
}

impl PhysicsWorld {
    /// Advances the simulation by `dt` seconds in `collision_steps` equal collision steps.
    /// Returns which fixed capacities overflowed (contacts were dropped then).
    pub fn update(&mut self, dt: f32, collision_steps: u32) -> PhysicsUpdateError {
        assert!(collision_steps > 0, "need at least one collision step");
        assert!(dt >= 0.0, "time cannot run backwards");

        if (self.bodies.active_bodies().is_empty() && self.step_listeners.is_empty()) || dt <= 0.0 {
            self.update_broad_phase();
            // Time passed, so contacts of the previous update are gone.
            if dt > 0.0 {
                self.contacts.finalize_contact_cache();
            }
            return PhysicsUpdateError::NONE;
        }

        let step_dt = dt / collision_steps as f32;
        // Warm start impulses scale with the step time; a big jump would overshoot.
        let ratio = if self.previous_step_dt > 0.0 {
            (step_dt / self.previous_step_dt).min(4.0)
        } else {
            0.0
        };
        self.previous_step_dt = step_dt;
        self.contacts.errors = PhysicsUpdateError::NONE;

        for step in 0..collision_steps {
            let is_first = step == 0;
            let mut ctx = StepContext {
                dt: step_dt,
                is_first,
                is_last: step + 1 == collision_steps,
                warm_start_ratio: match (self.settings.constraint_warm_start, is_first) {
                    (false, _) => 0.0,
                    (true, true) => ratio,
                    (true, false) => 1.0,
                },
                num_active_at_start: 0,
                broad_phase_update: None,
                num_position_steps: 0,
            };
            for phase in STEP_PHASES {
                self.run_phase(phase, &mut ctx);
            }
        }
        self.contacts.errors
    }

    fn run_phase(&mut self, phase: StepPhase, ctx: &mut StepContext) {
        match phase {
            StepPhase::StepListeners => self.phase_step_listeners(ctx),
            StepPhase::BroadPhasePrepare => {
                ctx.broad_phase_update = Some(self.broad_phase.update_prepare(&self.bodies));
            }
            StepPhase::ApplyGravity => self.phase_apply_gravity(ctx),
            StepPhase::FindCollisions => self.phase_find_collisions(ctx),
            StepPhase::BroadPhaseFinalize => {
                if let Some(state) = ctx.broad_phase_update.take() {
                    self.broad_phase.update_finalize(state);
                }
            }
            StepPhase::SolveVelocityConstraints => self.phase_solve_velocity(ctx),
            StepPhase::IntegrateVelocity => self.phase_integrate(ctx),
            StepPhase::ContactRemovedCallbacks => {
                for id in self.bodies_cache_invalid.drain(..) {
                    if let Some(b) = self.bodies.get_mut(id) {
                        b.validate_contact_cache();
                    }
                }
                self.contacts.finalize_contact_cache();
            }
            StepPhase::SolvePositionConstraints => self.phase_solve_position(ctx),
        }
    }

    fn phase_step_listeners(&mut self, ctx: &mut StepContext) {
        ctx.num_active_at_start = self.bodies.active_bodies().len();
        if self.step_listeners.is_empty() {
            return;
        }
        let context = StepListenerContext {
            delta_time: ctx.dt,
            is_first_step: ctx.is_first,
            is_last_step: ctx.is_last,
        };
        let listeners: Vec<Arc<dyn PhysicsStepListener>> = std::mem::take(&mut self.step_listeners);
        for l in &listeners {
            l.on_step(&context, self);
        }
        // Keep listeners a listener added while being called.
        let added = std::mem::replace(&mut self.step_listeners, listeners);
        self.step_listeners.extend(added);
    }

    fn phase_apply_gravity(&mut self, ctx: &mut StepContext) {
        let gravity = self.gravity;
        for start in (0..ctx.num_active_at_start).step_by(APPLY_GRAVITY_BATCH) {
            let end = (start + APPLY_GRAVITY_BATCH).min(ctx.num_active_at_start);
            for i in start..end {
                let id = self.bodies.active_bodies()[i];
                let body = self.bodies.get_mut(id).expect("active body exists");
                if !body.is_dynamic() {
                    continue;
                }
                let rotation = body.rotation();
                let gyroscopic = body.apply_gyroscopic_force();
                let mp = body.motion_properties_mut().unwrap();
                if gyroscopic {
                    mp.apply_gyroscopic_force(rotation, ctx.dt);
                }
                mp.apply_force_torque_and_drag(rotation, gravity, ctx.dt);
            }
        }
    }

    fn phase_find_collisions(&mut self, ctx: &mut StepContext) {
        self.contacts.prepare(
            StepInfo {
                dt: ctx.dt,
                gravity: self.gravity,
            },
            &self.settings,
        );
        let narrow_phase = NarrowPhase {
            settings: &self.settings,
            sim_collide: self.sim_collide,
            sim_shape_filter: self.sim_shape_filter.as_deref(),
        };
        let buffers = &mut self.buffers;
        let mut read = 0;
        // The active list grows while contacts wake bodies; they are picked up here too.
        while read < self.bodies.active_bodies().len() {
            let end = (read + ACTIVE_BODIES_BATCH).min(self.bodies.active_bodies().len());
            buffers.pairs.reset();
            self.broad_phase.find_colliding_pairs(
                &self.bodies,
                &self.bodies.active_bodies()[read..end],
                self.settings.speculative_contact_distance,
                &*self.obj_vs_bp,
                &*self.pair_filter,
                &mut buffers.pairs,
            );
            read = end;
            for &pair in &buffers.pairs.hits {
                narrow_phase.process_body_pair(
                    &self.bodies,
                    &mut self.contacts,
                    &mut buffers.manifolds,
                    pair,
                );
            }
            buffers.to_activate.clear();
            buffers.to_activate.append(&mut self.contacts.to_activate);
            self.bodies.activate_bodies(&buffers.to_activate);
        }
    }

    fn phase_solve_velocity(&mut self, ctx: &mut StepContext) {
        // shortcut: all contacts form one island; per-island solving comes with the island builder.
        let order = &mut self.buffers.contact_order;
        order.clear();
        order.extend(0..self.contacts.constraints.len() as u32);
        if order.is_empty() {
            ctx.num_position_steps = 0;
            return;
        }
        self.contacts.sort_contacts(order);
        let (num_velocity, num_position) = self.contacts.solver_steps(&self.bodies, order);
        ctx.num_position_steps = num_position;
        self.contacts
            .warm_start(&mut self.bodies, order, ctx.warm_start_ratio, &mut |_| {});
        for _ in 0..num_velocity {
            if !self.contacts.solve_velocity(&mut self.bodies, order) {
                break;
            }
        }
        self.contacts.store_applied_impulses(order);
    }

    fn phase_integrate(&mut self, ctx: &mut StepContext) {
        let num_active = self.bodies.active_bodies().len();
        for start in (0..num_active).step_by(INTEGRATE_VELOCITY_BATCH) {
            for i in start..(start + INTEGRATE_VELOCITY_BATCH).min(num_active) {
                let id = self.bodies.active_bodies()[i];
                let body = self.bodies.get_mut(id).expect("active body exists");
                if body.is_dynamic() {
                    let mp = body.motion_properties_mut().unwrap();
                    mp.clamp_linear_velocity();
                    mp.clamp_angular_velocity();
                }
                // Rotate first, then translate (symplectic Euler on the new velocities).
                // shortcut: linear cast bodies move like discrete ones until continuous collision detection exists.
                body.add_rotation_step(body.angular_velocity() * ctx.dt);
                body.add_position_step(body.linear_velocity() * ctx.dt);
            }
        }
    }

    fn phase_solve_position(&mut self, ctx: &mut StepContext) {
        let order = &self.buffers.contact_order;
        for _ in 0..ctx.num_position_steps {
            if !self.contacts.solve_position(&mut self.bodies, order) {
                break;
            }
        }
        let num_active = self.bodies.active_bodies().len();
        for i in 0..num_active {
            let id = self.bodies.active_bodies()[i];
            let body = self.bodies.get_mut(id).expect("active body exists");
            body.calculate_world_space_bounds();
            if ctx.is_last {
                body.motion_properties_mut()
                    .unwrap()
                    .reset_force_and_torque();
            }
        }
        self.broad_phase
            .notify_bodies_aabb_changed(&self.bodies, self.bodies.active_bodies());
    }
}

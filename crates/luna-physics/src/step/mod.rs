//! The simulation step: a fixed list of phases run once per collision step.
//!
//! The phases run on the current rayon thread pool. Work is split into fixed batches (of active
//! bodies, contacts or islands) whose results are combined in batch order, so the outcome is the
//! same for any number of threads. Without threads (wasm32) the same code runs on one thread.

mod ccd;
mod narrow_phase;
#[cfg(test)]
pub(crate) mod tests;

pub(crate) use ccd::CcdBuffers;
pub(crate) use narrow_phase::{NarrowPhase, ReductionManifold};
pub use narrow_phase::{SimCollideBodyVsBody, SimShapeFilter, default_sim_collide_body_vs_body};

use std::sync::atomic::AtomicU32;
use std::sync::{Arc, Mutex};

use rayon::prelude::*;

use crate::body::{BodyId, BodyManager, BodyPair, MotionQuality};
use crate::broadphase::{BroadPhaseQuadTree, FindPairsScratch, UpdateState};
use crate::collision::AllHitCollector;
use crate::contact::manager::{
    dynamic_bodies, solve_position, solve_velocity, solver_steps, sort_contacts, warm_start,
};
use crate::contact::{ContactBatch, ContactConstraintManager, PhysicsUpdateError, StepInfo};
use crate::disjoint::{BodySlots, DisjointSlice};
use crate::island::{IslandBuilder, IslandSplits, LARGE_ISLAND_THRESHOLD, SPLIT_BATCH_SIZE};
use crate::layers::{ObjectLayerPairFilter, ObjectVsBroadPhaseLayerFilter};
use crate::settings::PhysicsSettings;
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
    /// Gravity, forces, gyroscopic torque, damping and velocity limits of dynamic bodies that
    /// were active at the start of the step (batches of 64).
    ApplyGravity,
    /// Broadphase pairs of the active bodies (batches of 16) and their narrow phase: contact
    /// cache reuse, manifolds, contact constraints. One dirty broadphase tree is rebuilt
    /// alongside. Bodies woken by contacts are processed in another round.
    FindCollisions,
    /// Swaps in the rebuilt broadphase tree.
    BroadPhaseFinalize,
    /// Links the dynamic bodies of every contact (lock-free union-find) and groups bodies and
    /// contacts into islands, the ones with most contacts first.
    BuildIslands,
    /// Per island: sorts the contacts, warm starts them and runs the velocity iterations. Large
    /// islands are split into groups of contacts that share no body and solve in parallel.
    SolveVelocityConstraints,
    /// Clamps velocities and moves the active bodies (batches of 64); fast linear cast bodies
    /// are only rotated and left for continuous collision detection.
    IntegrateVelocity,
    /// Sweeps every fast linear cast body along its motion.
    FindCcdContacts,
    /// Moves the swept bodies to their first hit (earliest first) and applies the impact.
    ResolveCcdContacts,
    /// Swaps the contact cache and reports contacts that were not seen again.
    ContactRemovedCallbacks,
    /// Per island: position iterations, new bounds, and in the last collision step the sleep
    /// test (an island sleeps when all its bodies can); then the broadphase gets the bounds.
    SolvePositionConstraints,
    /// Sub-stepped XPBD update of every awake soft body (one body per task, sorted by id), then
    /// their bounds and sleep test.
    SoftBodies,
}

/// The fixed phase list of a collision step.
pub const STEP_PHASES: [StepPhase; 12] = [
    StepPhase::StepListeners,
    StepPhase::ApplyGravity,
    StepPhase::FindCollisions,
    StepPhase::BroadPhaseFinalize,
    StepPhase::BuildIslands,
    StepPhase::SolveVelocityConstraints,
    StepPhase::IntegrateVelocity,
    StepPhase::FindCcdContacts,
    StepPhase::ResolveCcdContacts,
    StepPhase::ContactRemovedCallbacks,
    StepPhase::SolvePositionConstraints,
    StepPhase::SoftBodies,
];

const APPLY_GRAVITY_BATCH: usize = 64;
const ACTIVE_BODIES_BATCH: usize = 16;
const INTEGRATE_VELOCITY_BATCH: usize = 64;

/// Scratch of one narrow phase batch.
#[derive(Default)]
struct NarrowPhaseBatch {
    contacts: ContactBatch,
    pairs: AllHitCollector<BodyPair>,
    manifolds: Vec<ReductionManifold>,
    scratch: FindPairsScratch,
}

/// Everything the narrow phase batches read.
struct FindCollisions<'a> {
    bodies: &'a BodyManager,
    broad_phase: &'a BroadPhaseQuadTree,
    contacts: &'a ContactConstraintManager,
    narrow_phase: NarrowPhase<'a>,
    obj_vs_bp: &'a dyn ObjectVsBroadPhaseLayerFilter,
    pair_filter: &'a dyn ObjectLayerPairFilter,
}

impl FindCollisions<'_> {
    fn run(&self, batch: &mut NarrowPhaseBatch, active: &[BodyId]) {
        batch.pairs.reset();
        self.broad_phase.find_colliding_pairs_with(
            &mut batch.scratch,
            self.bodies,
            active,
            self.narrow_phase.settings.speculative_contact_distance,
            self.obj_vs_bp,
            self.pair_filter,
            &mut batch.pairs,
        );
        for &pair in &batch.pairs.hits {
            self.narrow_phase.process_body_pair(
                self.bodies,
                self.contacts,
                &mut batch.contacts,
                &mut batch.manifolds,
                pair,
            );
        }
    }
}

/// Buffers reused by every step so stepping does not allocate once warmed up.
#[derive(Default)]
pub(crate) struct StepBuffers {
    batches: Vec<NarrowPhaseBatch>,
    to_activate: Vec<BodyId>,
    islands: IslandBuilder,
    splits: Vec<IslandSplits>,
    split_masks: Vec<AtomicU32>,
    ccd: CcdBuffers,
    sleeping: Vec<BodyId>,
    pub(crate) soft_bodies: crate::soft_body::SoftBodyStepBuffers,
}

impl StepBuffers {
    /// Capacity of every buffer (to check that warmed up steps do not grow them).
    #[cfg(test)]
    pub fn capacities(&self) -> Vec<usize> {
        let mut c = vec![
            self.batches.capacity(),
            self.to_activate.capacity(),
            self.splits.capacity(),
            self.split_masks.capacity(),
            self.sleeping.capacity(),
        ];
        for b in &self.batches {
            c.extend(b.contacts.capacities());
            c.extend([b.pairs.hits.capacity(), b.manifolds.capacity()]);
            c.extend(b.scratch.capacities());
        }
        c.extend(self.islands.capacities());
        c.extend(self.ccd.capacities());
        c.extend(self.soft_bodies.capacities());
        c
    }
}

impl PhysicsWorld {
    /// Simulation islands of the last collision step that had awake bodies.
    pub fn num_islands(&self) -> usize {
        self.buffers.islands.islands.len()
    }

    /// Contact constraints of the last collision step that had awake bodies.
    pub fn num_contact_constraints(&self) -> usize {
        self.contacts.constraints.len()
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
}

/// Number of islands that the large island splitter splits (they come first).
fn num_large_islands(islands: &IslandBuilder, settings: &PhysicsSettings) -> usize {
    if !settings.use_large_island_splitter {
        return 0;
    }
    islands
        .islands
        .iter()
        .take_while(|i| i.contacts.len() >= LARGE_ISLAND_THRESHOLD)
        .count()
}

/// Runs `f` on every split of a large island: the parallel splits batch by batch on all
/// threads, then the non-parallel split.
fn for_each_split_batch(splits: &IslandSplits, f: impl Fn(&[u32]) + Sync + Send) {
    for s in 0..splits.num_parallel_splits() {
        splits.split(s).par_chunks(SPLIT_BATCH_SIZE).for_each(&f);
    }
    f(splits.split(splits.num_parallel_splits()));
}

impl PhysicsWorld {
    /// Advances the simulation by `dt` seconds in `collision_steps` equal collision steps, using
    /// the current rayon thread pool. Returns which fixed capacities overflowed (contacts were
    /// dropped then).
    pub fn update(&mut self, dt: f32, collision_steps: u32) -> PhysicsUpdateError {
        assert!(collision_steps > 0, "need at least one collision step");
        assert!(dt >= 0.0, "time cannot run backwards");

        let nothing_awake = self.bodies.active_bodies().is_empty()
            && self.bodies.active_soft_bodies().is_empty()
            && self.step_listeners.is_empty();
        if nothing_awake || dt <= 0.0 {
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
            StepPhase::ApplyGravity => self.phase_apply_gravity(ctx),
            StepPhase::FindCollisions => self.phase_find_collisions(ctx),
            StepPhase::BroadPhaseFinalize => {
                if let Some(state) = ctx.broad_phase_update.take() {
                    self.broad_phase.update_finalize(state);
                }
            }
            StepPhase::BuildIslands => self.phase_build_islands(),
            StepPhase::SolveVelocityConstraints => self.phase_solve_velocity(ctx),
            StepPhase::IntegrateVelocity => self.phase_integrate(ctx),
            StepPhase::FindCcdContacts => self.phase_find_ccd_contacts(ctx),
            StepPhase::ResolveCcdContacts => self.phase_resolve_ccd_contacts(),
            StepPhase::ContactRemovedCallbacks => {
                for id in self.bodies_cache_invalid.drain(..) {
                    if let Some(b) = self.bodies.get_mut(id) {
                        b.validate_contact_cache();
                    }
                }
                self.contacts.finalize_contact_cache();
            }
            StepPhase::SolvePositionConstraints => self.phase_solve_position(ctx),
            StepPhase::SoftBodies => self.phase_soft_bodies(ctx.dt),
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
        let (gravity, dt) = (self.gravity, ctx.dt);
        let (slots, active) = self.bodies.slots_and_active();
        let bodies = BodySlots::new(slots);
        active[..ctx.num_active_at_start]
            .par_chunks(APPLY_GRAVITY_BATCH)
            .for_each(|chunk| {
                for &id in chunk {
                    // SAFETY: a body is in the active list once.
                    let body = unsafe { bodies.get_mut(id.index()) };
                    if !body.is_dynamic() {
                        continue;
                    }
                    let rotation = body.rotation();
                    let gyroscopic = body.apply_gyroscopic_force();
                    let mp = body.motion_properties_mut().unwrap();
                    if gyroscopic {
                        mp.apply_gyroscopic_force(rotation, dt);
                    }
                    mp.apply_force_torque_and_drag(rotation, gravity, dt);
                }
            });
    }

    fn phase_find_collisions(&mut self, ctx: &mut StepContext) {
        self.contacts.prepare(
            StepInfo {
                dt: ctx.dt,
                gravity: self.gravity,
            },
            &self.settings,
        );
        let mut used = 0;
        let mut read = 0;
        // Contacts wake sleeping bodies; their pairs are found in the next round.
        loop {
            let end = self.bodies.active_bodies().len();
            if read == end {
                break;
            }
            let n = (end - read).div_ceil(ACTIVE_BODIES_BATCH);
            if self.buffers.batches.len() < used + n {
                self.buffers
                    .batches
                    .resize_with(used + n, NarrowPhaseBatch::default);
            }
            let find = FindCollisions {
                bodies: &self.bodies,
                broad_phase: &self.broad_phase,
                contacts: &self.contacts,
                narrow_phase: NarrowPhase {
                    settings: &self.settings,
                    sim_collide: self.sim_collide,
                    sim_shape_filter: self.sim_shape_filter.as_deref(),
                },
                obj_vs_bp: &*self.obj_vs_bp,
                pair_filter: &*self.pair_filter,
            };
            let batches = &mut self.buffers.batches[used..used + n];
            let active = &self.bodies.active_bodies()[read..end];
            let mut run_batches = || {
                batches
                    .par_iter_mut()
                    .zip(active.par_chunks(ACTIVE_BODIES_BATCH))
                    .for_each(|(batch, ids)| find.run(batch, ids));
            };
            if ctx.broad_phase_update.is_none() {
                // The tree rebuild only reads, so it runs beside the narrow phase.
                let (state, ()) =
                    rayon::join(|| find.broad_phase.update_prepare(find.bodies), run_batches);
                ctx.broad_phase_update = Some(state);
            } else {
                run_batches();
            }
            let woken = &mut self.buffers.to_activate;
            woken.clear();
            for b in &mut self.buffers.batches[used..used + n] {
                woken.append(&mut b.contacts.to_activate);
            }
            self.bodies.activate_bodies(woken);
            used += n;
            read = end;
        }
        let batches = &mut self.buffers.batches[..used];
        self.contacts.merge(batches, |b| &b.contacts);
        batches.iter_mut().for_each(|b| b.contacts.clear());
    }

    fn phase_build_islands(&mut self) {
        let islands = &mut self.buffers.islands;
        let bodies = &self.bodies;
        islands.prepare(bodies.active_bodies().len());
        let active_index = |i: u32| bodies.get_by_index(i).unwrap().index_in_active_bodies();
        islands.link_contacts(&self.contacts.constraints, |c| {
            let (a, b) = dynamic_bodies(c);
            (a.map(active_index), b.map(active_index))
        });
        islands.finalize(bodies.active_bodies());
        for (index, island) in islands.islands.iter().enumerate() {
            for &id in
                &islands.body_islands[island.bodies.start as usize..island.bodies.end as usize]
            {
                let mp = self.bodies.get_mut(id).unwrap().motion_properties_mut();
                mp.unwrap().island_index = index as u32;
            }
        }
    }

    fn phase_solve_velocity(&mut self, ctx: &mut StepContext) {
        let settings = self.settings;
        let ratio = ctx.warm_start_ratio;
        let num_large = num_large_islands(&self.buffers.islands, &settings);
        let (slots, active) = self.bodies.slots_and_active();
        let num_active = active.len();
        let bodies = BodySlots::new(slots);
        let constraints = DisjointSlice::new(&mut self.contacts.constraints);
        let StepBuffers {
            islands,
            splits,
            split_masks,
            ..
        } = &mut self.buffers;
        let IslandBuilder {
            islands,
            contact_islands,
            ..
        } = islands;
        let contact_lists = DisjointSlice::new(contact_islands);
        if num_large > 0 {
            split_masks.resize_with(num_active.max(split_masks.len()), Default::default);
            split_masks.iter_mut().for_each(|m| *m.get_mut() = 0);
        }
        if splits.len() < num_large {
            splits.resize_with(num_large, Default::default);
        }
        let masks = &split_masks[..];
        let num_solved = islands
            .iter()
            .take_while(|i| !i.contacts.is_empty())
            .count();
        let (large, small) = islands[..num_solved].split_at_mut(num_large);
        rayon::join(
            || {
                large
                    .par_iter_mut()
                    .zip(splits[..num_large].par_iter_mut())
                    .with_max_len(1)
                    .for_each(|(island, split)| {
                        let range = island.contacts.start as usize..island.contacts.end as usize;
                        // SAFETY: islands own disjoint ranges of the contact list.
                        let contacts = unsafe { contact_lists.slice_mut(range) };
                        sort_contacts(constraints, contacts);
                        let active_index = |i: u32| {
                            // SAFETY: only reads the active index, which nothing writes now.
                            unsafe { bodies.get(i) }.index_in_active_bodies()
                        };
                        split.build(contacts, masks, |c| {
                            // SAFETY: only reads; this island owns the constraint.
                            let (a, b) = dynamic_bodies(unsafe { constraints.get(c as usize) });
                            (a.map(active_index), b.map(active_index))
                        });
                        let (num_velocity, num_position) =
                            solver_steps(constraints, bodies, contacts, &settings);
                        island.num_position_steps = num_position;
                        // Iteration 0 warm starts; split solving never stops early.
                        for iteration in 0..=num_velocity {
                            for_each_split_batch(split, |batch| {
                                if iteration == 0 {
                                    warm_start(constraints, bodies, batch, ratio);
                                } else {
                                    solve_velocity(constraints, bodies, batch);
                                }
                            });
                        }
                    });
            },
            || {
                small.par_iter_mut().with_max_len(1).for_each(|island| {
                    let range = island.contacts.start as usize..island.contacts.end as usize;
                    // SAFETY: islands own disjoint ranges of the contact list.
                    let contacts = unsafe { contact_lists.slice_mut(range) };
                    sort_contacts(constraints, contacts);
                    let (num_velocity, num_position) =
                        solver_steps(constraints, bodies, contacts, &settings);
                    island.num_position_steps = num_position;
                    warm_start(constraints, bodies, contacts, ratio);
                    for _ in 0..num_velocity {
                        if !solve_velocity(constraints, bodies, contacts) {
                            break;
                        }
                    }
                });
            },
        );
        self.contacts.store_applied_impulses();
    }

    fn phase_integrate(&mut self, ctx: &mut StepContext) {
        let dt = ctx.dt;
        let settings = &self.settings;
        let (slots, active) = self.bodies.slots_and_active();
        let bodies = BodySlots::new(slots);
        let ccd_bodies = Mutex::new(&mut self.buffers.ccd.bodies);
        active
            .par_chunks(INTEGRATE_VELOCITY_BATCH)
            .enumerate()
            .for_each(|(chunk_index, chunk)| {
                for (i, &id) in chunk.iter().enumerate() {
                    // SAFETY: a body is in the active list once.
                    let body = unsafe { bodies.get_mut(id.index()) };
                    if body.is_dynamic() {
                        let mp = body.motion_properties_mut().unwrap();
                        mp.clamp_linear_velocity();
                        mp.clamp_angular_velocity();
                    }
                    // Rotate first, then translate (symplectic Euler on the new velocities). A
                    // swept body rotates now so it can turn away from what it hits.
                    body.add_rotation_step(body.angular_velocity() * dt);
                    let delta = body.linear_velocity() * dt;
                    let quality = body.motion_properties().unwrap().motion_quality();
                    // Kinematic bodies cannot be stopped and sensors are never swept.
                    if quality == MotionQuality::LinearCast
                        && body.is_dynamic()
                        && !body.is_sensor()
                    {
                        let inner_radius = body.shape().inner_radius();
                        debug_assert!(inner_radius > 0.0, "a swept shape needs an inner radius");
                        let threshold_sq = (settings.linear_cast_threshold * inner_radius).powi(2);
                        if delta.length_squared() > threshold_sq {
                            let max_penetration = settings
                                .penetration_slop
                                .min(settings.linear_cast_max_penetration * inner_radius);
                            ccd_bodies.lock().unwrap().push(ccd::CcdBody::new(
                                (chunk_index * INTEGRATE_VELOCITY_BATCH + i) as u32,
                                id,
                                delta,
                                threshold_sq,
                                max_penetration,
                            ));
                            continue;
                        }
                    }
                    body.add_position_step(delta);
                }
            });
    }

    fn phase_solve_position(&mut self, ctx: &mut StepContext) {
        let settings = self.settings;
        let (dt, is_last) = (ctx.dt, ctx.is_last);
        let num_large = num_large_islands(&self.buffers.islands, &settings);
        let max_movement = settings.point_velocity_sleep_threshold * settings.time_before_sleep;
        let (constraints, manifolds) = self.contacts.constraints_and_manifolds();
        let constraints = DisjointSlice::new(constraints);
        let bodies = BodySlots::new(self.bodies.slots_mut());
        let IslandBuilder {
            islands,
            body_islands,
            contact_islands,
            ..
        } = &mut self.buffers.islands;
        let splits = &self.buffers.splits;
        let body_islands = &body_islands[..];
        let contact_islands = &contact_islands[..];
        islands
            .par_iter_mut()
            .enumerate()
            // One island per task: the big ones come first and must not end up in one task.
            .with_max_len(1)
            .for_each(|(index, island)| {
                let contacts =
                    &contact_islands[island.contacts.start as usize..island.contacts.end as usize];
                if index < num_large {
                    for _ in 0..island.num_position_steps {
                        for_each_split_batch(&splits[index], |batch| {
                            solve_position(constraints, bodies, manifolds, batch, &settings);
                        });
                    }
                } else if !contacts.is_empty() {
                    for _ in 0..island.num_position_steps {
                        if !solve_position(constraints, bodies, manifolds, contacts, &settings) {
                            break;
                        }
                    }
                }
                let mut all_can_sleep = settings.allow_sleeping;
                for &id in &body_islands[island.bodies.start as usize..island.bodies.end as usize] {
                    // SAFETY: a body is in one island, which this task owns.
                    let body = unsafe { bodies.get_mut(id.index()) };
                    body.calculate_world_space_bounds();
                    if is_last {
                        let can_sleep =
                            body.update_sleep_state(dt, max_movement, settings.time_before_sleep);
                        all_can_sleep &= can_sleep;
                        body.motion_properties_mut()
                            .unwrap()
                            .reset_force_and_torque();
                    }
                }
                island.can_sleep = is_last && all_can_sleep;
            });

        let islands = &self.buffers.islands;
        self.broad_phase
            .notify_bodies_aabb_changed(&self.bodies, &islands.body_islands);
        if is_last {
            let sleeping = &mut self.buffers.sleeping;
            sleeping.clear();
            for island in islands.islands.iter().filter(|i| i.can_sleep) {
                sleeping.extend_from_slice(
                    &islands.body_islands[island.bodies.start as usize..island.bodies.end as usize],
                );
            }
            self.bodies.deactivate_bodies(sleeping);
        }
    }
}

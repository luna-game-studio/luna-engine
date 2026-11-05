//! The world's constraint interface and the constraint work of the step.

use rayon::prelude::*;

use crate::body::{Body, BodyId, BodyManager};
use crate::constraints::{
    Constraint, ConstraintBody, ConstraintId, ConstraintManager, TwoBodyConstraintSettings,
};
use crate::disjoint::{BodySlots, DisjointSlice};
use crate::island::SolverSteps;
use crate::world::PhysicsWorld;

/// Constraints per parallel task when setting up the velocity constraints.
const SETUP_VELOCITY_CONSTRAINTS_BATCH: usize = 256;

impl PhysicsWorld {
    /// Adds a constraint; it is solved from the next step on. Adding does not wake its bodies
    /// (see `activate_constraint`).
    pub fn add_constraint(&mut self, constraint: Box<dyn Constraint>) -> ConstraintId {
        self.constraints.add(constraint)
    }

    /// Creates a constraint between two bodies (`BodyId::INVALID` is the world) and adds it.
    /// `None` when a body does not exist or is a soft body (constraints join rigid bodies only).
    pub fn create_constraint(
        &mut self,
        settings: &dyn TwoBodyConstraintSettings,
        body1: BodyId,
        body2: BodyId,
    ) -> Option<ConstraintId> {
        let (b1, b2) = (self.body_or_world(body1)?, self.body_or_world(body2)?);
        if b1.is_soft_body() || b2.is_soft_body() {
            return None;
        }
        let c = settings.create(b1, b2);
        Some(self.add_constraint(c))
    }

    /// Removes a constraint and gives it back. Constraints must be removed before their bodies.
    pub fn remove_constraint(&mut self, id: ConstraintId) -> Option<Box<dyn Constraint>> {
        self.constraints.remove(id)
    }

    pub fn constraints(&self) -> &ConstraintManager {
        &self.constraints
    }

    pub fn constraint(&self, id: ConstraintId) -> Option<&dyn Constraint> {
        self.constraints.get(id)
    }

    /// Changes take effect in the next step; changing a constraint does not wake its bodies.
    pub fn constraint_mut(&mut self, id: ConstraintId) -> Option<&mut dyn Constraint> {
        self.constraints.get_mut(id)
    }

    /// The constraint as its concrete type.
    pub fn constraint_as<T: Constraint>(&self, id: ConstraintId) -> Option<&T> {
        self.constraint(id)?.downcast_ref()
    }

    pub fn constraint_as_mut<T: Constraint>(&mut self, id: ConstraintId) -> Option<&mut T> {
        self.constraint_mut(id)?.downcast_mut()
    }

    /// Calls `f` with the constraint and its two bodies, for queries and setters that need the
    /// bodies (current angle, attachment points in world space, ...).
    pub fn with_constraint<T: Constraint, R>(
        &mut self,
        id: ConstraintId,
        f: impl FnOnce(&mut T, &Body, &Body) -> R,
    ) -> Option<R> {
        let c = self.constraints.get_mut(id)?.downcast_mut::<T>()?;
        let b1 = body_or_world(&self.bodies, c.body1())?;
        let b2 = body_or_world(&self.bodies, c.body2())?;
        Some(f(c, b1, b2))
    }

    /// Wakes both bodies of a constraint.
    pub fn activate_constraint(&mut self, id: ConstraintId) {
        if let Some(c) = self.constraints.get(id) {
            let ids = [c.body1(), c.body2()];
            self.bodies.activate_bodies(&ids);
        }
    }

    /// A body, or the fixed world body for `BodyId::INVALID`.
    pub fn body_or_world(&self, id: BodyId) -> Option<&Body> {
        body_or_world(&self.bodies, id)
    }

    /// Collects the constraints to solve this step (active, a body awake and a body dynamic)
    /// and wakes their sleeping dynamic bodies, so their contacts are found this step too.
    pub(crate) fn determine_active_constraints(&mut self) {
        let bodies = &self.bodies;
        let body = |id| body_or_world(bodies, id).expect("constraint bodies exist");
        self.constraints.gather_active(|c| {
            let (b1, b2) = (body(c.body1()), body(c.body2()));
            c.is_active()
                && (b1.is_active() || b2.is_active())
                && (b1.is_dynamic() || b2.is_dynamic())
        });
        let to_activate = &mut self.buffers.to_activate;
        to_activate.clear();
        for c in self.constraints.active() {
            for b in [body(c.body1()), body(c.body2())] {
                if b.is_dynamic() && !b.is_active() {
                    to_activate.push(b.id());
                }
            }
        }
        if !to_activate.is_empty() {
            self.bodies.activate_bodies(to_activate);
            // A dynamic body that is not in the broadphase stays asleep; its constraints wait.
            let bodies = &self.bodies;
            let awake = |id| {
                let b = body_or_world(bodies, id).unwrap();
                !b.is_dynamic() || b.is_active()
            };
            self.constraints
                .retain_active(|c| awake(c.body1()) && awake(c.body2()));
        }
    }
}

/// A body, or the fixed world body for `BodyId::INVALID`.
pub(crate) fn body_or_world(bodies: &BodyManager, id: BodyId) -> Option<&Body> {
    if id.is_valid() {
        bodies.get(id)
    } else {
        Some(Body::fixed_to_world())
    }
}

/// Sets up the velocity constraints of the active constraints on all threads. Only reads the
/// bodies, so it runs beside the narrow phase.
pub(crate) fn setup_velocity_constraints(
    constraints: &mut ConstraintManager,
    bodies: &BodyManager,
    dt: f32,
) {
    let (dense, active) = constraints.dense_mut_and_active();
    let dense = DisjointSlice::new(dense);
    active
        .par_chunks(SETUP_VELOCITY_CONSTRAINTS_BATCH)
        .for_each(|chunk| {
            for &i in chunk {
                // SAFETY: an active constraint is listed once.
                let c = unsafe { dense.get_mut(i as usize) };
                c.update_linked_bodies(bodies);
                let b1 = body_or_world(bodies, c.body1()).unwrap();
                let b2 = body_or_world(bodies, c.body2()).unwrap();
                c.setup_velocity_constraint(b1, b2, dt);
            }
        });
}

/// Solves the active constraints of islands from parallel tasks. Items are positions in the
/// active list; a task only passes items of its own island (or split), so the dynamic bodies it
/// touches are its own.
#[derive(Clone, Copy)]
pub(crate) struct ConstraintSolver<'a> {
    constraints: DisjointSlice<'a, Box<dyn Constraint>>,
    active: &'a [u32],
    bodies: BodySlots<'a>,
}

impl<'a> ConstraintSolver<'a> {
    pub fn new(constraints: &'a mut ConstraintManager, bodies: BodySlots<'a>) -> Self {
        let (dense, active) = constraints.dense_mut_and_active();
        Self {
            constraints: DisjointSlice::new(dense),
            active,
            bodies,
        }
    }

    /// # Safety
    /// The caller owns item `item` (no other task uses it).
    #[allow(clippy::mut_from_ref)]
    unsafe fn get_mut(&self, item: u32) -> &'a mut Box<dyn Constraint> {
        // SAFETY: forwarded to the caller.
        unsafe {
            self.constraints
                .get_mut(self.active[item as usize] as usize)
        }
    }

    /// # Safety
    /// No task writes item `item` at the same time.
    unsafe fn get(&self, item: u32) -> &'a dyn Constraint {
        // SAFETY: forwarded to the caller.
        unsafe { &**self.constraints.get(self.active[item as usize] as usize) }
    }

    /// # Safety
    /// A dynamic body is only passed to the task that owns its island.
    unsafe fn body(&self, id: BodyId) -> ConstraintBody<'a> {
        if !id.is_valid() {
            return ConstraintBody::Fixed(Body::fixed_to_world());
        }
        // SAFETY: reading the motion type; nothing changes it during the solve.
        let dynamic = unsafe { self.bodies.get(id.index()) }.is_dynamic();
        if dynamic {
            // SAFETY: the island owning this constraint owns its dynamic bodies.
            ConstraintBody::Dynamic(unsafe { self.bodies.get_mut(id.index()) })
        } else {
            // SAFETY: static and kinematic bodies are only read while solving.
            ConstraintBody::Fixed(unsafe { self.bodies.get(id.index()) })
        }
    }

    /// Runs `f` on every constraint in `order` with its two bodies.
    fn for_each(
        &self,
        order: &[u32],
        mut f: impl FnMut(&mut dyn Constraint, &mut ConstraintBody, &mut ConstraintBody),
    ) {
        for &item in order {
            // SAFETY: the caller's task owns these items and their dynamic bodies.
            let c = unsafe { self.get_mut(item) };
            let (mut b1, mut b2) = unsafe { (self.body(c.body1()), self.body(c.body2())) };
            f(&mut **c, &mut b1, &mut b2);
        }
    }

    /// Active indices of the dynamic bodies item `item` moves.
    pub fn dynamic_bodies(&self, item: u32) -> (Option<u32>, Option<u32>) {
        // SAFETY: only reads; nothing writes constraints while islands are built.
        let c = unsafe { self.get(item) };
        let index = |id: BodyId| {
            if !id.is_valid() {
                return None;
            }
            // SAFETY: only reads the motion type and active index.
            let b = unsafe { self.bodies.get(id.index()) };
            b.is_dynamic().then(|| b.index_in_active_bodies())
        };
        (index(c.body1()), index(c.body2()))
    }

    /// Sorts items by priority, then by position in the constraint list, so the solve order
    /// does not depend on how islands were built.
    pub fn sort(&self, order: &mut [u32]) {
        // SAFETY: only reads constraints of the caller's island.
        order.sort_unstable_by_key(|&item| (unsafe { self.get(item) }.constraint_priority(), item));
    }

    /// Adds the step overrides of the constraints in `order`.
    pub fn add_steps(&self, order: &[u32], steps: &mut SolverSteps) {
        for &item in order {
            // SAFETY: only reads constraints of the caller's island.
            let c = unsafe { self.get(item) };
            steps.add(
                c.num_velocity_steps_override(),
                c.num_position_steps_override(),
            );
        }
    }

    pub fn warm_start(&self, order: &[u32], ratio: f32) {
        self.for_each(order, |c, b1, b2| {
            c.warm_start_velocity_constraint(b1, b2, ratio)
        });
    }

    /// One velocity iteration; true if any impulse was applied.
    pub fn solve_velocity(&self, order: &[u32], dt: f32) -> bool {
        let mut any = false;
        self.for_each(order, |c, b1, b2| {
            any |= c.solve_velocity_constraint(b1, b2, dt)
        });
        any
    }

    /// One position iteration; true if any body was moved.
    pub fn solve_position(&self, order: &[u32], dt: f32, baumgarte: f32) -> bool {
        let mut any = false;
        self.for_each(order, |c, b1, b2| {
            any |= c.solve_position_constraint(b1, b2, dt, baumgarte)
        });
        any
    }
}

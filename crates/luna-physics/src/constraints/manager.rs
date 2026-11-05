//! Storage of the constraints of a world.

use crate::body::{Body, BodyId};
use crate::constraints::{Constraint, ConstraintBase, ConstraintBody, ConstraintSubType};
use crate::math::{Affine3A, Vec3A};

/// Generational constraint handle: low 32 bits index, high 32 bits generation (starting at 1, so
/// 0 is invalid).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConstraintId(u64);

impl ConstraintId {
    pub const INVALID: Self = Self(0);

    const fn new(index: u32, generation: u32) -> Self {
        Self(((generation as u64) << 32) | index as u64)
    }

    pub const fn index(self) -> u32 {
        self.0 as u32
    }

    pub const fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }

    pub const fn is_valid(self) -> bool {
        self.generation() != 0
    }
}

#[derive(Clone, Copy, Debug)]
struct Slot {
    generation: u32,
    /// Position in the dense list, `FREE` when the slot holds no constraint.
    dense: u32,
}

const FREE: u32 = u32::MAX;

/// The constraints of a world in one dense list. The position in that list is the constraint
/// index, which breaks ties between equal priorities when an island is solved; removing a
/// constraint moves the last one into its place.
#[derive(Debug, Default)]
pub struct ConstraintManager {
    constraints: Vec<Box<dyn Constraint>>,
    ids: Vec<ConstraintId>,
    slots: Vec<Slot>,
    free: Vec<u32>,
    /// Positions in the list of the constraints solved this step, in list order.
    active: Vec<u32>,
}

impl ConstraintManager {
    /// Adds a constraint at the end of the list.
    pub fn add(&mut self, constraint: Box<dyn Constraint>) -> ConstraintId {
        let dense = self.constraints.len() as u32;
        let index = match self.free.pop() {
            Some(i) => {
                let slot = &mut self.slots[i as usize];
                slot.generation = slot.generation.wrapping_add(1).max(1);
                slot.dense = dense;
                i
            }
            None => {
                self.slots.push(Slot {
                    generation: 1,
                    dense,
                });
                self.slots.len() as u32 - 1
            }
        };
        let id = ConstraintId::new(index, self.slots[index as usize].generation);
        self.constraints.push(constraint);
        self.ids.push(id);
        id
    }

    /// Removes a constraint and gives it back; the last constraint takes its place in the list.
    pub fn remove(&mut self, id: ConstraintId) -> Option<Box<dyn Constraint>> {
        let dense = self.dense_index(id)?;
        self.slots[id.index() as usize].dense = FREE;
        self.free.push(id.index());
        let removed = self.constraints.swap_remove(dense);
        self.ids.swap_remove(dense);
        if let Some(&moved) = self.ids.get(dense) {
            self.slots[moved.index() as usize].dense = dense as u32;
        }
        Some(removed)
    }

    fn dense_index(&self, id: ConstraintId) -> Option<usize> {
        let slot = self.slots.get(id.index() as usize)?;
        (slot.generation == id.generation() && slot.dense != FREE).then_some(slot.dense as usize)
    }

    pub fn get(&self, id: ConstraintId) -> Option<&dyn Constraint> {
        self.dense_index(id).map(|i| &*self.constraints[i])
    }

    pub fn get_mut(&mut self, id: ConstraintId) -> Option<&mut dyn Constraint> {
        self.dense_index(id).map(|i| &mut *self.constraints[i])
    }

    pub fn contains(&self, id: ConstraintId) -> bool {
        self.dense_index(id).is_some()
    }

    pub fn len(&self) -> usize {
        self.constraints.len()
    }

    pub fn is_empty(&self) -> bool {
        self.constraints.is_empty()
    }

    /// All constraints in solve tie-break order.
    pub fn iter(&self) -> impl Iterator<Item = (ConstraintId, &dyn Constraint)> {
        self.ids
            .iter()
            .copied()
            .zip(self.constraints.iter().map(|c| &**c))
    }

    /// The constraint ids in list order.
    pub fn ids(&self) -> &[ConstraintId] {
        &self.ids
    }

    /// The constraint list and the active positions at once.
    /// Writes the state of every constraint (or those the filter keeps), each after its position
    /// in the list.
    pub(crate) fn save_state(
        &self,
        out: &mut dyn crate::stream::StreamOut,
        filter: Option<&dyn crate::state::StateRecorderFilter>,
    ) {
        let saved: Vec<_> = (0..self.constraints.len())
            .filter(|&i| filter.is_none_or(|f| f.should_save_constraint(&*self.constraints[i])))
            .collect();
        out.write(&(saved.len() as u32));
        for i in saved {
            out.write(&(i as u32));
            self.constraints[i].save_state(out);
        }
    }

    /// Reads what [`save_state`](Self::save_state) wrote; false when it names a constraint that
    /// does not exist (constraints cannot be added or removed in between) or the data ends.
    pub(crate) fn restore_state(&mut self, inp: &mut dyn crate::stream::StreamIn) -> bool {
        let n: u32 = inp.read_value();
        for _ in 0..n {
            let i: u32 = inp.read_value();
            match self.constraints.get_mut(i as usize) {
                Some(c) if !inp.is_failed() => c.restore_state(inp),
                _ => return false,
            }
        }
        !inp.is_failed()
    }

    pub(crate) fn dense_mut_and_active(&mut self) -> (&mut [Box<dyn Constraint>], &[u32]) {
        (&mut self.constraints, &self.active)
    }

    /// Makes the active list the constraints for which `is_active` holds, in list order.
    pub(crate) fn gather_active(&mut self, is_active: impl Fn(&dyn Constraint) -> bool) {
        self.active.clear();
        let list = self.constraints.iter().enumerate();
        self.active.extend(
            list.filter(|(_, c)| is_active(&***c))
                .map(|(i, _)| i as u32),
        );
    }

    /// Drops the active constraints for which `keep` does not hold.
    pub(crate) fn retain_active(&mut self, keep: impl Fn(&dyn Constraint) -> bool) {
        let list = &self.constraints;
        self.active.retain(|&i| keep(&*list[i as usize]));
    }

    /// The active constraints.
    pub(crate) fn active(&self) -> impl Iterator<Item = &dyn Constraint> {
        self.active.iter().map(|&i| &*self.constraints[i as usize])
    }

    /// Positions of the active constraints in the list.
    pub(crate) fn active_positions(&self) -> &[u32] {
        &self.active
    }

    /// The constraint at a position in the list.
    pub(crate) fn at(&self, position: u32) -> &dyn Constraint {
        &*self.constraints[position as usize]
    }

    /// Takes a constraint out of the list for a call that needs the whole world (a vehicle's
    /// step); a placeholder that is never solved keeps its place until [`Self::put_back`].
    pub(crate) fn take(&mut self, id: ConstraintId) -> Option<Box<dyn Constraint>> {
        let i = self.dense_index(id)?;
        // A zero sized placeholder: boxing it does not allocate.
        Some(std::mem::replace(
            &mut self.constraints[i],
            Box::new(Vacant),
        ))
    }

    /// Puts a constraint taken out with [`Self::take`] back (dropped if `id` was removed since).
    pub(crate) fn put_back(&mut self, id: ConstraintId, constraint: Box<dyn Constraint>) {
        if let Some(i) = self.dense_index(id) {
            self.constraints[i] = constraint;
        }
    }
}

/// Holds the place of a constraint that is taken out.
#[derive(Debug)]
struct Vacant;

static VACANT_BASE: ConstraintBase = ConstraintBase::vacant();

impl Constraint for Vacant {
    fn base(&self) -> &ConstraintBase {
        &VACANT_BASE
    }

    fn base_mut(&mut self) -> &mut ConstraintBase {
        unreachable!("a taken out constraint is not changed")
    }

    fn sub_type(&self) -> ConstraintSubType {
        ConstraintSubType::User1
    }

    fn constraint_to_body1_matrix(&self) -> Affine3A {
        Affine3A::IDENTITY
    }

    fn constraint_to_body2_matrix(&self) -> Affine3A {
        Affine3A::IDENTITY
    }

    fn notify_shape_changed(&mut self, _body: BodyId, _delta_com: Vec3A) {}

    fn reset_warm_start(&mut self) {}

    fn setup_velocity_constraint(&mut self, _b1: &Body, _b2: &Body, _dt: f32) {}

    fn warm_start_velocity_constraint(
        &mut self,
        _b1: &mut ConstraintBody,
        _b2: &mut ConstraintBody,
        _ratio: f32,
    ) {
    }

    fn solve_velocity_constraint(
        &mut self,
        _b1: &mut ConstraintBody,
        _b2: &mut ConstraintBody,
        _dt: f32,
    ) -> bool {
        false
    }

    fn solve_position_constraint(
        &mut self,
        _b1: &mut ConstraintBody,
        _b2: &mut ConstraintBody,
        _dt: f32,
        _baumgarte: f32,
    ) -> bool {
        false
    }
}

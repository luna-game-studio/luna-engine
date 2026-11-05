//! Recording and restoring the simulation state (rollback, determinism checks).
//!
//! Only state the simulation changes is recorded (positions, velocities, sleep timers, the
//! contact cache, constraint impulses, ...). Configuration such as friction or motion quality is
//! not; neither is the set of bodies and constraints, which must be the same on restore.

use crate::body::{Body, BodyId};
use crate::constraints::Constraint;
use crate::stream::{StreamIn, StreamOut};

/// Which parts of the simulation to save or restore (bit flags).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StateRecorderState(pub u8);

impl StateRecorderState {
    pub const NONE: Self = Self(0);
    /// Delta time of the previous step, gravity.
    pub const GLOBAL: Self = Self(1);
    pub const BODIES: Self = Self(2);
    pub const CONTACTS: Self = Self(4);
    pub const CONSTRAINTS: Self = Self(8);
    pub const ALL: Self = Self(15);

    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl std::ops::BitOr for StateRecorderState {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl std::ops::BitAnd for StateRecorderState {
    type Output = Self;
    fn bitand(self, rhs: Self) -> Self {
        Self(self.0 & rhs.0)
    }
}

impl std::ops::BitXor for StateRecorderState {
    type Output = Self;
    fn bitxor(self, rhs: Self) -> Self {
        Self(self.0 ^ rhs.0)
    }
}

impl std::ops::Not for StateRecorderState {
    type Output = Self;
    fn not(self) -> Self {
        Self(!self.0 & Self::ALL.0)
    }
}

/// Chooses which bodies, constraints and contacts are saved and restored. Everything by default.
pub trait StateRecorderFilter {
    fn should_save_body(&self, _body: &Body) -> bool {
        true
    }
    fn should_save_constraint(&self, _constraint: &dyn Constraint) -> bool {
        true
    }
    fn should_save_contact(&self, _body1: BodyId, _body2: BodyId) -> bool {
        true
    }
    fn should_restore_contact(&self, _body1: BodyId, _body2: BodyId) -> bool {
        true
    }
}

/// The first difference a validating restore found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateMismatch {
    /// Byte offset in the recording.
    pub offset: usize,
    /// The bytes of the value in the running simulation.
    pub current: Vec<u8>,
    /// The recorded bytes, which the restore keeps.
    pub recorded: Vec<u8>,
}

/// An in-memory recording of the simulation state, written by `PhysicsWorld::save_state` and read
/// by `restore_state` (also usable for the state of characters and anything else that implements
/// [`StreamValue`](crate::stream::StreamValue)).
///
/// In validating mode a restore compares the state of the running simulation with the recording
/// before overwriting it and keeps the first difference: save, step, restore the previous state,
/// step again with validation, and any byte that differs shows where the simulation is not
/// deterministic. Validation needs the full state (`StateRecorderState::ALL`, no filter).
#[derive(Clone, Debug, Default)]
pub struct StateRecorder {
    data: Vec<u8>,
    read_pos: usize,
    failed: bool,
    validating: bool,
    not_last_part: bool,
    mismatch: Option<StateMismatch>,
}

impl StateRecorder {
    pub fn new() -> Self {
        Self::default()
    }

    /// A recorder that reads `data` (from [`data`](Self::data) of an earlier recording).
    pub fn from_data(data: Vec<u8>) -> Self {
        Self {
            data,
            ..Self::default()
        }
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn into_data(self) -> Vec<u8> {
        self.data
    }

    pub fn data_size(&self) -> usize {
        self.data.len()
    }

    /// Starts reading from the beginning again (and clears the failure and mismatch).
    pub fn rewind(&mut self) {
        self.read_pos = 0;
        self.failed = false;
        self.mismatch = None;
    }

    /// Empties the recording for reuse.
    pub fn clear(&mut self) {
        self.data.clear();
        self.rewind();
    }

    pub fn set_validating(&mut self, validating: bool) {
        self.validating = validating;
    }

    pub fn is_validating(&self) -> bool {
        self.validating
    }

    /// When a state is restored in several parts, only the last part has this set (the default).
    /// The parts must cover disjoint bodies, constraints and contacts (see
    /// [`StateRecorderFilter`]); validation does not work with parts.
    pub fn set_is_last_part(&mut self, last: bool) {
        self.not_last_part = !last;
    }

    pub fn is_last_part(&self) -> bool {
        !self.not_last_part
    }

    /// The first difference found by a validating restore since the last rewind.
    pub fn first_mismatch(&self) -> Option<&StateMismatch> {
        self.mismatch.as_ref()
    }

    pub(crate) fn read_position(&self) -> usize {
        self.read_pos
    }

    /// Keeps the first difference between `current` and the recording from the read position
    /// (16 bytes of each from there), unless one was found already.
    pub(crate) fn compare_from_read_position(&mut self, current: &[u8]) {
        let recorded = &self.data[self.read_pos.min(self.data.len())..];
        let Some(i) = (0..current.len()).find(|&i| current.get(i) != recorded.get(i)) else {
            return;
        };
        if self.mismatch.is_none() {
            let window = |b: &[u8]| b[i.min(b.len())..(i + 16).min(b.len())].to_vec();
            self.mismatch = Some(StateMismatch {
                offset: self.read_pos + i,
                current: window(current),
                recorded: window(recorded),
            });
        }
    }

    /// True when both recordings hold the same bytes.
    pub fn is_equal(&self, reference: &StateRecorder) -> bool {
        self.data == reference.data
    }
}

impl StreamOut for StateRecorder {
    fn write_bytes(&mut self, bytes: &[u8]) {
        self.data.extend_from_slice(bytes);
    }
}

impl StreamIn for StateRecorder {
    fn read_bytes(&mut self, bytes: &mut [u8]) {
        let end = self.read_pos + bytes.len();
        if self.failed || end > self.data.len() {
            self.failed = true;
            return;
        }
        let recorded = &self.data[self.read_pos..end];
        if self.validating && self.mismatch.is_none() && recorded != bytes {
            self.mismatch = Some(StateMismatch {
                offset: self.read_pos,
                current: bytes.to_vec(),
                recorded: recorded.to_vec(),
            });
        }
        bytes.copy_from_slice(recorded);
        self.read_pos = end;
    }

    fn is_failed(&self) -> bool {
        self.failed
    }

    fn is_eof(&self) -> bool {
        self.read_pos >= self.data.len()
    }

    fn requires_finite_floats(&self) -> bool {
        true
    }

    fn fail(&mut self) {
        self.failed = true;
    }
}

#[cfg(test)]
mod tests;

//! Saving and restoring the simulation state of the world.

use super::PhysicsWorld;
use crate::body::{Body, BodyId};
use crate::state::{StateRecorder, StateRecorderFilter, StateRecorderState};
use crate::stream::{StreamIn, StreamOut};

impl PhysicsWorld {
    /// Records the parts of the state in `state`: the previous step's delta time and gravity
    /// (`GLOBAL`), every body in the broadphase (`BODIES`: awake or not, center of mass
    /// transform, velocities, accumulated forces, sleep test, soft body vertices), the contact
    /// cache (`CONTACTS`) and every constraint (`CONSTRAINTS`). The filter picks bodies,
    /// contacts and constraints.
    ///
    /// Settings (friction, motion quality, layers, ...) are not recorded, and the bodies and
    /// constraints must still exist on restore.
    pub fn save_state(
        &self,
        recorder: &mut StateRecorder,
        state: StateRecorderState,
        filter: Option<&dyn StateRecorderFilter>,
    ) {
        let out: &mut dyn StreamOut = recorder;
        out.write(&state.0);
        if state.contains(StateRecorderState::GLOBAL) {
            out.write(&self.previous_step_dt);
            out.write(&self.gravity);
        }
        if state.contains(StateRecorderState::BODIES) {
            let bodies: Vec<&Body> = self
                .bodies
                .iter()
                .filter(|b| b.is_in_broad_phase() && filter.is_none_or(|f| f.should_save_body(b)))
                .collect();
            out.write(&(bodies.len() as u32));
            for b in bodies {
                out.write(&b.id());
                out.write(&b.is_active());
                b.save_state(out);
            }
        }
        if state.contains(StateRecorderState::CONTACTS) {
            self.contacts.save_state(out, filter);
        }
        if state.contains(StateRecorderState::CONSTRAINTS) {
            self.constraints.save_state(out, filter);
        }
    }

    /// Restores what [`save_state`](Self::save_state) recorded. Returns false when the recording
    /// is cut off or names a body or constraint that does not exist (the restore stops there).
    ///
    /// With a validating recorder the current state is compared with the recording first, and
    /// the first difference is kept in [`StateRecorder::first_mismatch`].
    pub fn restore_state(
        &mut self,
        recorder: &mut StateRecorder,
        filter: Option<&dyn StateRecorderFilter>,
    ) -> bool {
        if recorder.is_validating() {
            let mut state = StateRecorderState::ALL.0;
            let start = recorder.read_position();
            if let Some(&s) = recorder.data().get(start) {
                state = s;
            }
            let mut current = StateRecorder::new();
            self.save_state(&mut current, StateRecorderState(state), filter);
            recorder.compare_from_read_position(current.data());
            recorder.set_validating(false);
            let ok = self.restore_state_unchecked(recorder, filter);
            recorder.set_validating(true);
            return ok;
        }
        self.restore_state_unchecked(recorder, filter)
    }

    fn restore_state_unchecked(
        &mut self,
        recorder: &mut StateRecorder,
        filter: Option<&dyn StateRecorderFilter>,
    ) -> bool {
        let last_part = recorder.is_last_part();
        let inp: &mut dyn StreamIn = recorder;
        let state = StateRecorderState(inp.read_value());
        if state.contains(StateRecorderState::GLOBAL) {
            inp.read(&mut self.previous_step_dt);
            inp.read(&mut self.gravity);
        }
        if state.contains(StateRecorderState::BODIES) {
            let n: u32 = inp.read_value();
            for _ in 0..n {
                let id: BodyId = inp.read_value();
                let active: bool = inp.read_value();
                if inp.is_failed() || !self.restore_one_body(id, active, inp) {
                    return false;
                }
            }
            if last_part {
                let ids: Vec<BodyId> = self
                    .bodies
                    .iter()
                    .filter(|b| b.is_in_broad_phase())
                    .map(|b| b.id())
                    .collect();
                self.broad_phase
                    .notify_bodies_aabb_changed(&self.bodies, &ids);
            }
        }
        if state.contains(StateRecorderState::CONTACTS)
            && !self.contacts.restore_state(inp, filter, last_part)
        {
            return false;
        }
        if state.contains(StateRecorderState::CONSTRAINTS) && !self.constraints.restore_state(inp) {
            return false;
        }
        !inp.is_failed()
    }

    fn restore_one_body(&mut self, id: BodyId, active: bool, inp: &mut dyn StreamIn) -> bool {
        let Some(body) = self.bodies.get_mut(id) else {
            return false;
        };
        body.restore_state(inp);
        self.bodies.set_active_state(id, active);
        !inp.is_failed()
    }

    /// Records one body: whether it is awake and its [`Body::save_state`].
    pub fn save_body_state(&self, id: BodyId, out: &mut dyn StreamOut) {
        if let Some(b) = self.bodies.get(id) {
            out.write(&b.is_active());
            b.save_state(out);
        }
    }

    /// Restores one body recorded by [`save_body_state`](Self::save_body_state) and tells the
    /// broadphase. False for an unknown body or cut off data.
    pub fn restore_body_state(&mut self, id: BodyId, inp: &mut dyn StreamIn) -> bool {
        let active: bool = inp.read_value();
        if !self.restore_one_body(id, active, inp) {
            return false;
        }
        if self.bodies.get(id).is_some_and(|b| b.is_in_broad_phase()) {
            self.broad_phase
                .notify_bodies_aabb_changed(&self.bodies, &[id]);
        }
        true
    }
}

//! Saving and restoring the simulation state of the world.

use super::PhysicsWorld;
use crate::body::{Body, BodyId};
use crate::math::{LARGE_FLOAT, to_vec3a};
use crate::serialize::fits;
use crate::state::{StateRecorder, StateRecorderFilter, StateRecorderState};
use crate::stream::{StreamIn, StreamOut, StreamReader};

/// True when a world can step `body` as restored: its bounds fit the broadphase, its rotation
/// is normalized, its velocities are within their maximum and its forces and soft body
/// vertices are in range.
/// Largest linear or angular acceleration a restored force or torque may cause.
const MAX_ACCELERATION: f32 = 1.0e15;

fn is_valid_body_state(body: &Body) -> bool {
    let b = body.world_space_bounds();
    let in_broadphase =
        |v: crate::math::Vec3A| v.is_finite() && v.abs().max_element() <= LARGE_FLOAT;
    if !(fits(to_vec3a(body.position()))
        && body.rotation().is_normalized()
        && in_broadphase(b.min)
        && in_broadphase(b.max))
    {
        return false;
    }
    let Some(mp) = body.motion_properties() else {
        return true;
    };
    // Steps clamp the velocities, so recorded ones are at most a rounding above the maximum.
    let within = |v: crate::math::Vec3A, max: f32| v.length() <= max * 1.001 + 1.0e-3;
    let finite = |v: crate::math::Vec3A| v.length_squared().is_finite();
    // Forces the next step turns into velocities that still fit a float.
    let inv_inertia = mp.local_space_inverse_inertia().abs().to_cols_array();
    let inv_inertia = inv_inertia.iter().fold(0.0f32, |a, &b| a.max(b));
    within(mp.linear_velocity(), mp.max_linear_velocity())
        && within(mp.angular_velocity(), mp.max_angular_velocity())
        && mp.accumulated_force().length() * mp.inverse_mass() <= MAX_ACCELERATION
        && mp.accumulated_torque().length() * 3.0 * inv_inertia <= MAX_ACCELERATION
        && body.soft_body().is_none_or(|s| {
            s.vertices()
                .iter()
                .all(|v| fits(v.position) && finite(v.velocity))
        })
}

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

    /// Restores what [`save_state`](Self::save_state) recorded. Returns false, and leaves the
    /// state as it was, when the recording is cut off, names a body or constraint that does not
    /// exist, holds a float that is not finite, or gives a body a position outside the
    /// broadphase, a rotation that is not normalized or a velocity above its maximum. A failed
    /// part of a restore in parts also drops the contacts the parts before it restored.
    ///
    /// With a validating recorder the current state is compared with the recording first, and
    /// the first difference is kept in [`StateRecorder::first_mismatch`].
    pub fn restore_state(
        &mut self,
        recorder: &mut StateRecorder,
        filter: Option<&dyn StateRecorderFilter>,
    ) -> bool {
        let state = recorder
            .data()
            .get(recorder.read_position())
            .map_or(StateRecorderState::ALL, |&s| StateRecorderState(s));
        let mut current = StateRecorder::new();
        self.save_state(&mut current, state, filter);
        let ok = if recorder.is_validating() {
            recorder.compare_from_read_position(current.data());
            recorder.set_validating(false);
            let ok = self.restore_state_unchecked(recorder, filter);
            recorder.set_validating(true);
            ok
        } else {
            self.restore_state_unchecked(recorder, filter)
        };
        if !ok {
            self.contacts.discard_restored_contacts();
            let reverted = self.restore_state_unchecked(&mut current, filter);
            debug_assert!(reverted, "the state saved before the restore restores");
        }
        ok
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

    /// Restores one body; on failure it keeps its state.
    fn restore_one_body(&mut self, id: BodyId, active: bool, inp: &mut dyn StreamIn) -> bool {
        let Some(body) = self.bodies.get_mut(id) else {
            return false;
        };
        let mut before = Vec::new();
        body.save_state(&mut before);
        body.restore_state(inp);
        if inp.is_failed() || !is_valid_body_state(body) {
            body.restore_state(&mut StreamReader::new(&before));
            return false;
        }
        self.bodies.set_active_state(id, active);
        true
    }

    /// Records one body: whether it is awake and its [`Body::save_state`].
    pub fn save_body_state(&self, id: BodyId, out: &mut dyn StreamOut) {
        if let Some(b) = self.bodies.get(id) {
            out.write(&b.is_active());
            b.save_state(out);
        }
    }

    /// Restores one body recorded by [`save_body_state`](Self::save_body_state) and tells the
    /// broadphase. False, keeping the body as it was, for an unknown body, cut off data or a
    /// state the world cannot step (see [`restore_state`](Self::restore_state)).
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

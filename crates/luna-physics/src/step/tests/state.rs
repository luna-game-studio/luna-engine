//! Saving and restoring the simulation state: selective and multi part restores, rollback and
//! validation.

use std::cell::Cell;

use super::parallel::{busy_scene, hash_bodies, pool};
use super::*;
use crate::state::{StateRecorder, StateRecorderFilter, StateRecorderState};

fn pose(c: &Ctx, id: BodyId) -> (RVec3, Quat) {
    (c.body(id).position(), c.body(id).rotation())
}

fn save(c: &Ctx) -> StateRecorder {
    let mut r = StateRecorder::new();
    c.w.save_state(&mut r, StateRecorderState::ALL, None);
    r
}

fn restore(c: &mut Ctx, r: &StateRecorder) {
    let mut r = r.clone();
    r.rewind();
    assert!(c.w.restore_state(&mut r, None));
}

struct IgnoreBodies(Vec<BodyId>);

impl StateRecorderFilter for IgnoreBodies {
    fn should_save_body(&self, body: &Body) -> bool {
        !self.0.contains(&body.id())
    }
    fn should_save_contact(&self, a: BodyId, b: BodyId) -> bool {
        !self.0.contains(&a) && !self.0.contains(&b)
    }
}

#[test]
fn selective_state_save_and_restore() {
    for mode in 0..2 {
        let mut c = Ctx::default();
        let gravity = c.w.gravity();
        let ground = c.create_floor();
        let one = Vec3A::ONE;
        let box1 = c.create_box(
            Vec3A::new(0.0, 1.0, 0.0),
            Quat::IDENTITY,
            MotionType::Dynamic,
            layers::MOVING,
            one,
        );
        let sphere1 = c.create_sphere(
            Vec3A::new(0.0, 1.0, 0.1),
            1.0,
            MotionType::Dynamic,
            layers::MOVING,
        );
        let box2 = c.create_box(
            Vec3A::new(5.0, 1.0, 0.0),
            Quat::IDENTITY,
            MotionType::Dynamic,
            layers::MOVING,
            one,
        );
        let sphere2 = c.create_sphere(
            Vec3A::new(5.0, 1.0, 0.1),
            1.0,
            MotionType::Dynamic,
            layers::MOVING,
        );
        let set1 = [box1, sphere1];
        let set2 = [box2, sphere2];
        let all = [box1, sphere1, box2, sphere2];

        let absolute_initial = save(&c);
        let (state, filter) = if mode == 1 {
            (
                StateRecorderState::ALL ^ StateRecorderState::GLOBAL,
                IgnoreBodies(vec![ground, box2, sphere2]),
            )
        } else {
            (StateRecorderState::ALL, IgnoreBodies(vec![]))
        };
        let initial: Vec<_> = all.iter().map(|&id| pose(&c, id)).collect();
        let mut initial_state = StateRecorder::new();
        c.w.save_state(&mut initial_state, state, Some(&filter));

        c.simulate(2.0);
        let intermediate: Vec<_> = all.iter().map(|&id| pose(&c, id)).collect();
        for i in 0..4 {
            assert_ne!(intermediate[i], initial[i]);
            assert!(!c.w.is_active(all[i]));
        }
        let mut intermediate_state = StateRecorder::new();
        c.w.save_state(&mut intermediate_state, state, Some(&filter));

        c.w.set_gravity(-gravity);
        assert!(c.w.restore_state(&mut initial_state, None));
        for i in 0..2 {
            assert_eq!(pose(&c, set1[i]), initial[i]);
            assert!(c.w.is_active(set1[i]));
        }
        if mode == 0 {
            assert_eq!(c.w.gravity(), gravity);
            for i in 0..2 {
                assert_eq!(pose(&c, set2[i]), initial[2 + i]);
                assert!(c.w.is_active(set2[i]));
            }
        } else {
            assert_eq!(c.w.gravity(), -gravity);
            c.w.set_gravity(gravity);
            for i in 0..2 {
                assert_eq!(pose(&c, set2[i]), intermediate[2 + i]);
                assert!(!c.w.is_active(set2[i]));
                c.w.set_linear_velocity(set2[i], Vec3A::new(0.0, 0.0, 0.1));
            }
        }

        c.simulate(2.0);
        for i in 0..2 {
            assert_eq!(pose(&c, set1[i]), intermediate[i]);
            assert!(!c.w.is_active(set1[i]));
        }
        if mode == 0 {
            for i in 0..2 {
                assert_eq!(pose(&c, set2[i]), intermediate[2 + i]);
                assert!(!c.w.is_active(set2[i]));
            }
        } else {
            for i in 0..2 {
                assert_ne!(pose(&c, set2[i]), intermediate[2 + i]);
            }
            assert!(!c.w.is_active(box2));
            // The sphere keeps rolling.
            assert!(c.w.is_active(sphere2));
        }
        let mut final_state = StateRecorder::new();
        c.w.save_state(&mut final_state, state, Some(&filter));
        assert!(final_state.is_equal(&intermediate_state));

        restore(&mut c, &absolute_initial);
        for i in 0..4 {
            assert_eq!(pose(&c, all[i]), initial[i]);
            assert!(c.w.is_active(all[i]));
        }
        let mut single_body = Vec::new();
        c.w.save_body_state(box2, &mut single_body);

        c.simulate(2.0);
        for i in 0..4 {
            assert_eq!(pose(&c, all[i]), intermediate[i]);
            assert!(!c.w.is_active(all[i]));
        }

        let mut inp = crate::stream::StreamReader::new(&single_body);
        assert!(c.w.restore_body_state(box2, &mut inp));
        for i in 0..4 {
            let expected = if all[i] == box2 {
                initial[i]
            } else {
                intermediate[i]
            };
            assert_eq!(pose(&c, all[i]), expected);
            assert_eq!(c.w.is_active(all[i]), all[i] == box2);
        }
    }
}

/// Saves the given bodies and every contact touching one of them, counting both.
struct KeepBodies<'a> {
    bodies: &'a [BodyId],
    num_bodies: Cell<u32>,
    num_contacts: Cell<u32>,
}

impl<'a> KeepBodies<'a> {
    fn new(bodies: &'a [BodyId]) -> Self {
        Self {
            bodies,
            num_bodies: Cell::new(0),
            num_contacts: Cell::new(0),
        }
    }
}

impl StateRecorderFilter for KeepBodies<'_> {
    fn should_save_body(&self, body: &Body) -> bool {
        let keep = self.bodies.contains(&body.id());
        self.num_bodies.set(self.num_bodies.get() + keep as u32);
        keep
    }
    fn should_save_contact(&self, a: BodyId, b: BodyId) -> bool {
        let keep = self.bodies.contains(&a) || self.bodies.contains(&b);
        self.num_contacts.set(self.num_contacts.get() + keep as u32);
        keep
    }
}

#[test]
fn a_state_restored_in_parts_equals_the_full_state() {
    let mut c = Ctx::default();
    c.create_floor();
    let moving1: Vec<_> = (0..10)
        .map(|i| {
            c.create_sphere(
                Vec3A::new(0.0, 2.0 + 2.0 * i as f32, 0.01 * i as f32),
                1.0,
                MotionType::Dynamic,
                layers::MOVING,
            )
        })
        .collect();
    // Overlapping the first set but in a layer that does not collide with it: the parts are
    // disjoint.
    let moving2: Vec<_> = (0..12)
        .map(|i| {
            c.create_sphere(
                Vec3A::new(1.0, 2.0 + 2.0 * i as f32, 0.01 * i as f32),
                1.0,
                MotionType::Dynamic,
                layers::MOVING2,
            )
        })
        .collect();
    c.simulate(2.0);

    let initial = save(&c);
    let filter1 = KeepBodies::new(&moving1);
    let mut state1 = StateRecorder::new();
    c.w.save_state(&mut state1, StateRecorderState::ALL, Some(&filter1));
    assert_eq!(filter1.num_bodies.get(), 10);
    assert!(filter1.num_contacts.get() > 5);
    assert!(state1.data_size() < initial.data_size());

    let filter2 = KeepBodies::new(&moving2);
    let mut state2 = StateRecorder::new();
    c.w.save_state(
        &mut state2,
        StateRecorderState::BODIES | StateRecorderState::CONTACTS,
        Some(&filter2),
    );
    assert_eq!(filter2.num_bodies.get(), 12);
    assert!(filter2.num_contacts.get() > 6);
    assert!(state2.data_size() < initial.data_size());

    c.simulate(2.0);
    let final_state = save(&c);

    state1.set_is_last_part(false);
    assert!(c.w.restore_state(&mut state1, None));
    assert!(c.w.restore_state(&mut state2, None));
    assert!(save(&c).is_equal(&initial));

    c.simulate(2.0);
    assert!(save(&c).is_equal(&final_state));
}

/// Runs the busy scene for `frames` frames from a restored `start` and hashes every frame.
fn rerun(c: &mut Ctx, ids: &[BodyId], start: &StateRecorder, frames: u32) -> Vec<u64> {
    restore(c, start);
    (0..frames)
        .map(|_| {
            c.simulate_single_step();
            hash_bodies(c, ids)
        })
        .collect()
}

#[test]
fn rolling_back_and_stepping_again_repeats_the_run_bit_for_bit() {
    for threads in [1, 8] {
        pool(threads).install(|| {
            let (mut c, ids) = busy_scene(0, true);
            c.simulate(1.0);
            let frame_n = save(&c);
            let first: Vec<u64> = (0..90)
                .map(|_| {
                    c.simulate_single_step();
                    hash_bodies(&c, &ids)
                })
                .collect();
            let end = save(&c);
            // Some bodies fell asleep in between, so the restore wakes them again.
            assert!(
                ids.iter()
                    .any(|&id| !c.body(id).is_static() && !c.w.is_active(id))
            );
            for _ in 0..2 {
                let again = rerun(&mut c, &ids, &frame_n, 90);
                let first_difference = first.iter().zip(&again).position(|(a, b)| a != b);
                assert_eq!(first_difference, None, "{threads} threads");
                assert!(save(&c).is_equal(&end));
            }
        });
    }
}

#[test]
fn a_validating_restore_finds_no_difference_in_a_deterministic_rerun() {
    let (mut c, _) = busy_scene(0, true);
    c.simulate(0.5);
    let before = save(&c);
    for _ in 0..10 {
        c.simulate_single_step();
    }
    let after = save(&c);

    restore(&mut c, &before);
    for _ in 0..10 {
        c.simulate_single_step();
    }
    let mut check = after.clone();
    check.set_validating(true);
    assert!(c.w.restore_state(&mut check, None));
    assert_eq!(check.first_mismatch(), None);
}

#[test]
fn a_validating_restore_reports_where_the_state_differs_and_restores_the_recording() {
    let (mut c, ids) = busy_scene(0, true);
    c.simulate(0.5);
    let recorded = save(&c);
    let moved = ids[10];
    let v = c.body(moved).linear_velocity();
    c.body_mut(moved)
        .set_linear_velocity(v + Vec3A::new(0.0, 1.0, 0.0));

    let mut check = recorded.clone();
    check.set_validating(true);
    assert!(c.w.restore_state(&mut check, None));
    let m = check
        .first_mismatch()
        .expect("the velocity differs")
        .clone();
    // The recording starts with the flags, the global state and the body count.
    assert!(m.offset > 1 + 4 + 12 + 4);
    assert_ne!(m.current, m.recorded);
    assert_eq!(c.body(moved).linear_velocity(), v);
    assert!(save(&c).is_equal(&recorded));
}

#[test]
fn restoring_fails_for_cut_off_data_and_unknown_bodies() {
    let (mut c, _) = busy_scene(0, false);
    c.simulate_single_step();
    let full = save(&c);
    let mut cut = StateRecorder::from_data(full.data()[..full.data_size() / 2].to_vec());
    assert!(!c.w.restore_state(&mut cut, None));

    let mut other = Ctx::default();
    other.create_floor();
    let mut r = full.clone();
    assert!(!other.w.restore_state(&mut r, None));
}

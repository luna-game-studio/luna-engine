//! Corrupted module states: `restore_state` fails and changes nothing, or the restored
//! simulation runs on.

mod common;

use common::{body, cube, dynamic, fixed};
use luna_app::App;
use luna_physics::math::{Quat, Vec3A};
use luna_physics_module::character::{create_character, move_character};
use luna_physics_module::joint::create_joint;
use luna_physics_module::vehicle::{VehicleInput, create_vehicle, drive_vehicle};
use luna_physics_module::{restore_state, save_state};
use serde_json::json;

const CASES: usize = 200;

/// A floor, a jointed pair of boxes, both kinds of character and a car, run for a while.
fn scene() -> App {
    let mut app = common::app();
    body(&mut app, cube([30.0, 0.5, 30.0]), fixed(), [0.0, -0.5, 0.0]);
    let a = body(
        &mut app,
        cube([0.25, 0.05, 0.05]),
        dynamic(),
        [0.25, 2.0, 0.0],
    );
    let b = body(
        &mut app,
        cube([0.25, 0.05, 0.05]),
        dynamic(),
        [0.75, 2.0, 0.0],
    );
    let w = &mut app.registry;
    create_joint(
        w,
        "point",
        Some(a),
        b,
        Some(&json!({"point1": [0.5, 2.0, 0.0]})),
    )
    .unwrap();
    for (kind, z) in [("virtual", 0.0), ("rigid", 3.0)] {
        let c = create_character(w, &json!({"kind": kind, "position": [-4.0, 0.0, z]})).unwrap();
        move_character(w, c, [1.0, 0.0, 0.0], 0.0).unwrap();
    }
    let car = create_vehicle(w, "car", Vec3A::new(0.0, 1.0, 8.0), Quat::IDENTITY, None).unwrap();
    let input = VehicleInput {
        forward: 1.0,
        ..VehicleInput::default()
    };
    drive_vehicle(w, car, input).unwrap();
    for _ in 0..20 {
        app.update();
    }
    app
}

/// SplitMix64.
fn next(state: &mut u64, n: usize) -> usize {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((z ^ (z >> 31)) % n.max(1) as u64) as usize
}

/// A flipped bit, an overwritten or nudged word, or bytes cut off, inserted or removed.
fn corrupt(rng: &mut u64, valid: &[u8]) -> Vec<u8> {
    let mut d = valid.to_vec();
    let len = d.len();
    let at = next(rng, len);
    match next(rng, 5) {
        0 => d[at] ^= 1 << next(rng, 8),
        1 if at + 4 <= len => {
            let old = u32::from_le_bytes(d[at..at + 4].try_into().unwrap());
            let v = match next(rng, 4) {
                0 => u32::MAX,
                1 => 0x7f80_0000,
                _ => old.wrapping_add(next(rng, 33) as u32).wrapping_sub(16),
            };
            d[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        2 => d.truncate(at),
        3 => {
            let bytes: Vec<u8> = (0..1 + next(rng, 8))
                .map(|_| next(rng, 256) as u8)
                .collect();
            d.splice(at..at, bytes);
        }
        _ => {
            d.drain(at..(at + 1 + next(rng, 8)).min(len));
        }
    }
    d
}

fn fuzz(cases: usize) {
    let mut app = scene();
    let valid = save_state(&app.registry).unwrap();
    let mut rng = 7;
    let mut accepted = 0;
    for _ in 0..cases {
        let data = corrupt(&mut rng, &valid);
        let before = save_state(&app.registry).unwrap();
        match restore_state(&mut app.registry, &data) {
            Ok(()) => {
                accepted += 1;
                for _ in 0..3 {
                    app.update();
                }
                restore_state(&mut app.registry, &valid).unwrap();
            }
            Err(_) => assert_eq!(
                save_state(&app.registry).unwrap(),
                before,
                "a failed restore changed the simulation"
            ),
        }
    }
    assert!(accepted > 0, "no corruption was accepted");
}

#[test]
fn corrupted_states_fail_without_changes_or_restore_a_simulation_that_runs() {
    fuzz(CASES);
}

#[test]
#[ignore = "long run"]
fn corrupted_states_fail_without_changes_or_restore_a_simulation_that_runs_long_run() {
    fuzz(CASES * 25);
}

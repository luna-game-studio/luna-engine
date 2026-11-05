//! Corrupted hair settings, binary and object stream: reading fails, or the settings upload,
//! make a hair and update it (on the null device, which runs no shaders) without panicking.

mod common;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use common::*;
use glam::{Mat4, Quat, Vec3};
use luna_physics::object_stream::read_object;
use luna_physics_hair::*;
use luna_rhi::Device;

const CASES: usize = 300;

/// SplitMix64: a small deterministic generator.
struct Random(u64);

impl Random {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % n.max(1) as u64) as usize
    }
}

/// Words that break counts, indices and floats.
const INTERESTING: [u32; 10] = [
    0,
    1,
    2,
    0xff,
    0xffff,
    0x7fff_ffff,
    0x8000_0000,
    0xffff_ffff,
    0x7f80_0000, // inf
    0x7fc0_0000, // NaN
];

/// Bit flips, a byte or word overwritten, a word nudged, or bytes cut off, inserted, removed
/// or repeated.
fn corrupt(rng: &mut Random, valid: &[u8]) -> Vec<u8> {
    let mut d = valid.to_vec();
    let len = d.len();
    let at = rng.next(len);
    match rng.next(7) {
        0 => d[at] ^= 1 << rng.next(8),
        1 => d[at] = rng.next(256) as u8,
        2 if at + 4 <= len => {
            let old = u32::from_le_bytes(d[at..at + 4].try_into().unwrap());
            let v = if rng.next(2) == 0 {
                INTERESTING[rng.next(INTERESTING.len())]
            } else {
                old.wrapping_add(rng.next(33) as u32).wrapping_sub(16)
            };
            d[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        3 => d.truncate(at),
        4 => {
            let bytes: Vec<u8> = (0..1 + rng.next(8)).map(|_| rng.next(256) as u8).collect();
            d.splice(at..at, bytes);
        }
        5 => {
            d.drain(at..(at + 1 + rng.next(8)).min(len));
        }
        _ => {
            let run = d[at..(at + 1 + rng.next(32)).min(len)].to_vec();
            d.splice(at..at, run);
        }
    }
    d
}

/// Uploads the settings, makes a hair and updates it twice. The device may refuse buffers
/// that are too large, which is an error and not a panic.
fn use_settings(mut settings: HairSettings) {
    let mut device = Device::null();
    let shaders = HairShaders::new(&mut device).unwrap();
    if settings.init_compute(&mut device).is_err() {
        return;
    }
    let joints = vec![Mat4::IDENTITY; settings.scalp_inverse_bind_pose.len()];
    let mut hair = Hair::new(
        Arc::new(settings),
        Default::default(),
        Quat::IDENTITY,
        MOVING,
    );
    if hair.init(&mut device).is_err() {
        return;
    }
    let world = world();
    for _ in 0..2 {
        let joints = Some(joints.as_slice());
        if hair
            .update(
                1.0 / 60.0,
                &Mat4::IDENTITY,
                joints,
                &world,
                &shaders,
                &mut device,
            )
            .is_err()
        {
            return;
        }
    }
}

/// Reads `cases` corruptions of `valid`; returns the cases that panicked.
fn fuzz(valid: &[u8], seed: u64, cases: usize, read: impl Fn(&[u8]) -> Option<HairSettings>) {
    use_settings(read(valid).expect("the valid input reads"));
    let mut rng = Random(seed);
    let mut panicked = Vec::new();
    for case in 0..cases {
        let data = corrupt(&mut rng, valid);
        if catch_unwind(AssertUnwindSafe(|| read(&data).map(use_settings))).is_err() {
            panicked.push(case);
        }
    }
    assert!(
        panicked.is_empty(),
        "seed {seed}: cases {panicked:?} panicked"
    );
}

/// A scalp with two strands rooted on it, skinned to two joints.
fn skinned_settings() -> HairSettings {
    let (mut vertices, mut strands) = (Vec::new(), Vec::new());
    for x in [-0.3, 0.3] {
        let root = Vec3::new(x, 0.0, 0.0);
        add_strand(
            &mut vertices,
            &mut strands,
            root,
            Vec3::new(0.0, -0.05, 0.0),
            6,
            0,
        );
    }
    create_settings(&vertices, &strands, vec![soft_material()], |s| {
        s.scalp_vertices = vec![
            Vec3::new(-1.0, 0.0, -1.0),
            Vec3::new(1.0, 0.0, -1.0),
            Vec3::new(0.0, 0.0, 1.0),
        ];
        s.scalp_triangles = vec![[0, 2, 1]];
        s.scalp_inverse_bind_pose = vec![Mat4::IDENTITY; 2];
        s.scalp_num_skin_weights_per_vertex = 1;
        s.scalp_skin_weights = (0..3)
            .map(|i| SkinWeight {
                joint_idx: i % 2,
                weight: 1.0,
            })
            .collect();
    })
}

fn fuzz_binary_state(cases: usize) {
    let valid = skinned_settings().save_binary_state();
    fuzz(&valid, 1, cases, HairSettings::restore_binary_state);
}

/// Settings read from a stream are initialized by the caller, as with Jolt.
fn read_and_init(data: &[u8]) -> Option<HairSettings> {
    let mut settings: HairSettings = read_object(data).ok()?;
    settings.init();
    Some(settings)
}

fn fuzz_object_streams(cases: usize) {
    register_object_stream_types();
    for (i, name) in ["hair_settings.tof", "hair_settings.bof"]
        .iter()
        .enumerate()
    {
        let file = format!("{}/tests/assets/jolt/{name}", env!("CARGO_MANIFEST_DIR"));
        let valid = std::fs::read(file).unwrap();
        fuzz(&valid, 10 + i as u64, cases, read_and_init);
    }
}

#[test]
fn corrupted_binary_states_fail_or_restore_settings_that_simulate() {
    fuzz_binary_state(CASES);
}

#[test]
fn corrupted_object_streams_fail_or_read_settings_that_simulate() {
    fuzz_object_streams(CASES);
}

#[test]
#[ignore = "long run"]
fn corrupted_hair_settings_fail_or_simulate_long_run() {
    fuzz_binary_state(CASES * 30);
    fuzz_object_streams(CASES * 30);
}

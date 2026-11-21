//! Helpers for physics tests.

use crate::math::{PI, Quat, Vec3A, is_close};
use crate::ragdoll::RagdollSettings;
use crate::skeleton::SkeletalAnimation;
use crate::stream::StreamReader;

/// A sample from Jolt's rig assets.
pub(crate) fn jolt_asset(path: &str) -> Vec<u8> {
    let full = format!("{}/tests/assets/jolt/{path}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&full).unwrap_or_else(|e| panic!("{full}: {e}"))
}

pub(crate) fn jolt_ragdoll() -> RagdollSettings {
    // Binary state uses the build's position precision and object layer width.
    let path = match (
        cfg!(feature = "double-precision"),
        cfg!(feature = "object-layer-u32"),
    ) {
        (false, false) => "Human.bin",
        (false, true) => "Human.layer32.bin",
        (true, false) => "Human.double.bin",
        (true, true) => "Human.double.layer32.bin",
    };
    RagdollSettings::restore_binary_state(&mut StreamReader::new(&jolt_asset(path))).unwrap()
}

pub(crate) fn jolt_animation(name: &str) -> SkeletalAnimation {
    let data = jolt_asset(&format!("Human/{name}.bin"));
    SkeletalAnimation::restore_binary_state(&mut StreamReader::new(&data)).unwrap()
}

/// Small deterministic PRNG (SplitMix64) for randomized tests.
pub struct TestRandom(u64);

impl TestRandom {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in [0, 1).
    pub fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Uniform in [min, max).
    pub fn range(&mut self, min: f32, max: f32) -> f32 {
        min + (max - min) * self.unit()
    }

    /// Uniform random unit vector.
    pub fn unit_vector(&mut self) -> Vec3A {
        let z = self.range(-1.0, 1.0);
        let r = (1.0 - z * z).max(0.0).sqrt();
        let theta = self.range(0.0, 2.0 * PI);
        Vec3A::new(r * theta.sin(), r * theta.cos(), z)
    }

    /// Uniform random rotation.
    pub fn rotation(&mut self) -> Quat {
        let (x0, th1, th2) = (
            self.unit(),
            self.range(0.0, 2.0 * PI),
            self.range(0.0, 2.0 * PI),
        );
        let (r1, r2) = ((1.0 - x0).sqrt(), x0.sqrt());
        Quat::from_xyzw(
            th1.sin() * r1,
            th1.cos() * r1,
            th2.sin() * r2,
            th2.cos() * r2,
        )
        .normalize()
    }
}

/// Asserts `|a - b| <= tolerance`.
#[track_caller]
pub fn assert_approx(a: f32, b: f32, tolerance: f32) {
    assert!(
        (a - b).abs() <= tolerance,
        "{a} != {b} (tolerance {tolerance})"
    );
}

/// Asserts `|a - b| <= tolerance` for vectors.
#[track_caller]
pub fn assert_vec_approx(a: Vec3A, b: Vec3A, tolerance: f32) {
    assert!(
        is_close(a, b, tolerance * tolerance),
        "{a} != {b} (tolerance {tolerance})"
    );
}

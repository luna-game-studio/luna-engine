//! Corrupted saves never panic: every restore either fails or gives an object that a world can
//! create, query and step.
//!
//! Each test saves valid objects, then restores many deterministic corruptions of the bytes
//! (bit flips, overwritten bytes and words, nudged counts and indices, truncations, insertions,
//! deletions, repeated runs). Accepted objects are used: shapes are queried, bodies created,
//! worlds stepped.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use crate::body::{Activation, BodyCreationSettings, MotionType};
use crate::collision::{AllHitCollector, DefaultShapeFilter, RayCast, RayCastResult};
use crate::layers::{
    BroadPhaseLayer, BroadPhaseLayerInterface, ObjectLayer, ObjectLayerPairFilter,
    ObjectVsBroadPhaseLayerFilter,
};
use crate::math::{Quat, RVec3, Real, Vec3A, unit_sphere};
use crate::serialize::{IdToMaterialMap, MaterialToIdMap};
use crate::shape::{
    BoxShape, IdToShapeMap, ShapeRef, ShapeToIdMap, SphereShape, SubShapeIdCreator,
    restore_shape_with_children, save_shape_with_children,
};
use crate::stream::StreamReader;
use crate::test_util::TestRandom;
use crate::world::PhysicsWorld;

mod object_stream;
mod settings;
mod state;

/// Corruptions per input in the default run; the ignored long runs take `LONG_RUN` times more.
pub(crate) const CASES: usize = 200;
pub(crate) const LONG_RUN: usize = 50;

/// One broadphase layer that every object layer maps to and everything collides with, so any
/// restored object layer is valid.
struct OneLayer;

impl BroadPhaseLayerInterface for OneLayer {
    fn num_broad_phase_layers(&self) -> u32 {
        1
    }

    fn broad_phase_layer(&self, _layer: ObjectLayer) -> BroadPhaseLayer {
        BroadPhaseLayer(0)
    }
}

impl ObjectVsBroadPhaseLayerFilter for OneLayer {}
impl ObjectLayerPairFilter for OneLayer {}

pub(crate) fn fuzz_world() -> PhysicsWorld {
    PhysicsWorld::new(1024, OneLayer, OneLayer, OneLayer)
}

const INTERESTING: [u32; 16] = [
    0,
    1,
    2,
    3,
    0xff,
    0xffff,
    0x1_0000,
    0x7fff_ffff,
    0x8000_0000,
    0xffff_ffff,
    0xffff_fffe,
    0x7fc0_0000, // NaN
    0x7f80_0000, // +inf
    0xff80_0000, // -inf
    0x7149_f2ca, // 1e30
    0xbf80_0000, // -1.0
];

/// A deterministic corruption of `valid`.
pub(crate) fn corrupt(rng: &mut TestRandom, valid: &[u8]) -> Vec<u8> {
    let mut d = valid.to_vec();
    let mut pick = |n: usize| (rng.next_u64() % n.max(1) as u64) as usize;
    let len = d.len();
    match pick(8) {
        0 => {
            for _ in 0..1 + pick(3) {
                let at = pick(len);
                if at < len {
                    d[at] ^= 1 << pick(8);
                }
            }
        }
        1 => {
            let at = pick(len);
            if at < len {
                d[at] = pick(256) as u8;
            }
        }
        2 | 3 => {
            // A word overwritten with a value that breaks counts, indices or floats.
            let at = pick(len.saturating_sub(3));
            if at + 4 <= len {
                let v = if pick(2) == 0 {
                    INTERESTING[pick(INTERESTING.len())]
                } else {
                    let old = u32::from_le_bytes(d[at..at + 4].try_into().unwrap());
                    let delta = 1 + pick(16) as u32;
                    if pick(2) == 0 {
                        old.wrapping_add(delta)
                    } else {
                        old.wrapping_sub(delta)
                    }
                };
                d[at..at + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        4 => d.truncate(pick(len)),
        5 => {
            let at = pick(len + 1);
            let n = 1 + pick(8);
            let bytes: Vec<u8> = (0..n).map(|_| pick(256) as u8).collect();
            d.splice(at..at, bytes);
        }
        6 => {
            let at = pick(len);
            let end = (at + 1 + pick(8)).min(len);
            d.drain(at..end);
        }
        _ => {
            // A run of bytes repeated in place, as a duplicated element would be.
            let at = pick(len);
            let end = (at + 1 + pick(32)).min(len);
            let run = d[at..end].to_vec();
            d.splice(at..at, run);
        }
    }
    d
}

/// Restores `cases` corruptions of `valid` and uses every accepted object. Adds the panicking
/// cases to `failures`, so one run shows them all.
pub(crate) fn fuzz<T>(
    failures: &mut Vec<String>,
    label: &str,
    valid: &[u8],
    cases: usize,
    seed: u64,
    restore: impl Fn(&[u8]) -> Option<T>,
    use_it: impl Fn(T),
) {
    let restored = restore(valid);
    assert!(restored.is_some(), "{label}: the valid input is rejected");
    use_it(restored.unwrap());
    let mut rng = TestRandom::new(seed);
    let mut panicked = Vec::new();
    let mut accepted = 0;
    for case in 0..cases {
        let data = corrupt(&mut rng, valid);
        let result = catch_unwind(AssertUnwindSafe(|| {
            let restored = restore(&data);
            let ok = restored.is_some();
            if let Some(t) = restored {
                use_it(t);
            }
            ok
        }));
        match result {
            Ok(true) => accepted += 1,
            Ok(false) => {}
            Err(_) => panicked.push(case),
        }
    }
    if !panicked.is_empty() {
        failures.push(format!(
            "{label}: {} of {cases} corruptions panicked (seed {seed}, cases {panicked:?}); \
             {accepted} accepted",
            panicked.len()
        ));
    }
}

/// The corruption `case` of `valid` with `seed`, to look at one failing case.
#[allow(dead_code)]
pub(crate) fn corruption(valid: &[u8], seed: u64, case: usize) -> Vec<u8> {
    let mut rng = TestRandom::new(seed);
    (0..=case).map(|_| corrupt(&mut rng, valid)).last().unwrap()
}

#[track_caller]
pub(crate) fn assert_no_failures(failures: &[String]) {
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

pub(crate) fn step(w: &mut PhysicsWorld) {
    for _ in 0..3 {
        w.update(1.0 / 60.0, 1);
    }
}

/// Queries `shape` from all around and steps a world with it as a static body (and a dynamic
/// one when the shape can move on its own mass) under a falling sphere and box.
pub(crate) fn use_shape(shape: ShapeRef) {
    let center = shape.local_bounds().center();
    for d in unit_sphere().iter().step_by(23) {
        let ray = RayCast::new(center + 10.0 * *d, -20.0 * *d);
        let mut hit = RayCastResult::default();
        shape.cast_ray(&ray, SubShapeIdCreator::new(), &mut hit);
        let mut points = AllHitCollector::default();
        shape.collide_point(
            center + 0.3 * *d,
            SubShapeIdCreator::new(),
            &mut points,
            &DefaultShapeFilter,
        );
    }
    let mut bodies = vec![BodyCreationSettings::new(
        shape.clone(),
        RVec3::ZERO,
        Quat::IDENTITY,
        MotionType::Static,
        0,
    )];
    let moving = BodyCreationSettings::new(
        shape.clone(),
        RVec3::new(0.0, 3.0, 0.0),
        Quat::from_rotation_x(0.3),
        MotionType::Dynamic,
        0,
    );
    // A shape without (enough) volume needs given mass properties to move.
    if moving.validate().is_ok() {
        bodies.push(moving);
    }
    let probes: [ShapeRef; 2] = [
        Arc::new(SphereShape::new(0.5)),
        Arc::new(BoxShape::new(Vec3A::splat(0.4), 0.05)),
    ];
    for (i, p) in probes.into_iter().enumerate() {
        bodies.push(BodyCreationSettings::new(
            p,
            RVec3::new(0.3 * i as Real, 1.0 + i as Real, 0.2),
            Quat::IDENTITY,
            MotionType::Dynamic,
            0,
        ));
    }
    let mut w = fuzz_world();
    for b in &bodies {
        w.create_and_add_body(b, Activation::Activate).unwrap();
    }
    step(&mut w);
}

fn shape_bytes() -> Vec<Vec<u8>> {
    crate::shape::serialize::tests::all_shapes()
        .iter()
        .map(|s| {
            let mut out = Vec::new();
            save_shape_with_children(
                s,
                &mut out,
                &mut ShapeToIdMap::new(),
                &mut MaterialToIdMap::new(),
            );
            out
        })
        .collect()
}

fn restore_shape(data: &[u8]) -> Option<ShapeRef> {
    let mut inp = StreamReader::new(data);
    restore_shape_with_children(
        &mut inp,
        &mut IdToShapeMap::new(),
        &mut IdToMaterialMap::new(),
    )
    .ok()
    .flatten()
}

fn fuzz_shapes(cases: usize) {
    let mut failures = Vec::new();
    for (i, valid) in shape_bytes().iter().enumerate() {
        fuzz(
            &mut failures,
            &format!("shape {i}"),
            valid,
            cases,
            i as u64,
            restore_shape,
            use_shape,
        );
    }
    assert_no_failures(&failures);
}

#[test]
fn corrupted_shapes_fail_or_restore_usable_shapes() {
    fuzz_shapes(CASES);
}

#[test]
#[ignore = "long run"]
fn corrupted_shapes_fail_or_restore_usable_shapes_long_run() {
    fuzz_shapes(CASES * LONG_RUN);
}

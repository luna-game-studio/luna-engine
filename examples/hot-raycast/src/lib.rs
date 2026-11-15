//! An example hot module asking physics from its chunks: each `raycast::Probe` row casts a ray
//! straight down from its `origin` through `luna.physics.query.v1` `raycast` and writes the
//! entity hit (0 for none) and the distance, in the parallel system `raycast.probe`.

use std::sync::atomic::{AtomicU32, Ordering};

use luna_abi::{Chunk, Field, Host, HotModule, Query, System, Term, status};

/// A ray probe: cast down from `origin`, it holds what it hit.
#[repr(C)]
#[derive(Clone, Copy)]
struct Probe {
    origin: [f32; 3],
    distance: f32,
    hit: u64,
}

/// `luna-physics-module::RayQuery`.
#[repr(C)]
#[derive(Clone, Copy)]
struct RayQuery {
    origin: [f32; 3],
    max_distance: f32,
    direction: [f32; 3],
    layers: u32,
    flags: u32,
}

/// The leading fields of `luna-physics-module::QueryHit` (48 bytes).
#[repr(C)]
#[derive(Clone, Copy)]
struct QueryHit {
    entity: u64,
    fraction: f32,
    distance: f32,
    _rest: [u32; 8],
}

const PROBE: &str = "raycast::Probe";
const METERS: &str = r#"{"unit":"m"}"#;
const PROBE_SYS: u32 = 0;
/// `luna.physics.query.v1` entry `raycast`.
const RAYCAST: u32 = 0;
static QUERY: AtomicU32 = AtomicU32::new(0);

fn field<'a>(name: &'a str, offset: usize, kind: &'a str, count: u32) -> Field<'a> {
    Field {
        name,
        offset,
        kind,
        count,
        hint: "",
    }
}

struct RaycastModule;

impl HotModule for RaycastModule {
    fn load(host: Host) -> Result<(), i32> {
        host.register_component(&luna_abi::component_json(
            PROBE,
            size_of::<Probe>(),
            align_of::<Probe>(),
            &[
                Field {
                    hint: METERS,
                    ..field("origin", 0, "f32", 3)
                },
                Field {
                    hint: METERS,
                    ..field("distance", 12, "f32", 1)
                },
                field("hit", 16, "entity", 1),
            ],
        ))?;
        QUERY.store(host.use_api("luna.physics.query.v1", 0)?, Ordering::Relaxed);
        let system = System {
            name: "raycast.probe",
            stage: "update",
            query: Query {
                terms: &[Term::Write(PROBE)],
                ..Default::default()
            },
            parallel: true,
            ..Default::default()
        };
        host.register_system(&system.to_json(), PROBE_SYS)
    }

    fn run_chunk(system: u32, chunk: Chunk<'_>) -> Result<(), i32> {
        if system != PROBE_SYS {
            return Err(status::NOT_FOUND);
        }
        let query = QUERY.load(Ordering::Relaxed);
        // SAFETY: the query is (`raycast::Probe`), laid out as `Probe`.
        for p in unsafe { chunk.column_mut::<Probe>(0) } {
            let ray = RayQuery {
                origin: p.origin,
                max_distance: 1000.0,
                direction: [0.0, -1.0, 0.0],
                layers: 0,
                flags: 0,
            };
            let mut out = [0u8; size_of::<QueryHit>()];
            // SAFETY: `RayQuery` is plain data without padding.
            let input = unsafe { luna_abi::bytes_of(&ray) };
            chunk.host.api_call(query, RAYCAST, input, &mut out)?;
            // SAFETY: the output is a `QueryHit`'s bytes.
            let hit = unsafe { (out.as_ptr() as *const QueryHit).read_unaligned() };
            (p.hit, p.distance) = (hit.entity, hit.distance);
        }
        Ok(())
    }

    fn invoke(_: u32, _: Host, _: &str) -> Result<(), i32> {
        Err(status::NOT_FOUND)
    }
}

luna_abi::luna_module!(
    RaycastModule,
    manifest = "raycast.luna",
    docs = [],
    doc_files = luna_abi::embedded_docs!()
);

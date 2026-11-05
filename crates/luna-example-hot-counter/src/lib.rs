//! An example hot module: a `counter::Counter` component, a system that increments every
//! counter each update, and capabilities to spawn counters and sum them.
//!
//! Builds as a native `cdylib` and for `wasm32-unknown-unknown`. The `v2` feature increments by
//! 2 instead of 1; the `wide` feature changes the component's layout.

use std::sync::atomic::{AtomicU64, Ordering};

use luna_abi::{Capability, Chunk, Field, Host, HotModule, Query, System, Term, status};

#[cfg(not(feature = "wide"))]
type Value = u32;
#[cfg(feature = "wide")]
type Value = u64;

#[repr(C)]
#[derive(Clone, Copy)]
struct Counter {
    value: Value,
}

const COUNTER: &str = "counter::Counter";
const STEP: Value = if cfg!(feature = "v2") { 2 } else { 1 };

const INCREMENT: u32 = 0;
const SUM: u32 = 1;
const TOTAL: u32 = 0;
const SPAWN: u32 = 1;

/// Sum gathered by the `SUM` chunks of one `counter.total` invoke.
static SUM_SO_FAR: AtomicU64 = AtomicU64::new(0);

struct CounterModule;

impl HotModule for CounterModule {
    fn load(host: Host) -> Result<(), i32> {
        let kind = if cfg!(feature = "wide") { "u64" } else { "u32" };
        host.register_component(&luna_abi::component_json(
            COUNTER,
            size_of::<Counter>(),
            align_of::<Counter>(),
            &[Field {
                name: "value",
                offset: std::mem::offset_of!(Counter, value),
                kind,
                count: 1,
            }],
        ))?;
        let system = System {
            name: "counter.increment",
            stage: "update",
            query: Query {
                terms: &[Term::Write(COUNTER)],
                ..Default::default()
            },
            parallel: true,
        };
        host.register_system(&system.to_json(), INCREMENT)?;
        let total = Capability {
            id: "counter.total",
            title: "Sum counters",
            summary: "Returns the sum of all counter values.",
            description: "Every update adds a fixed step to each `counter::Counter`.",
            keywords: &["counter", "sum", "total"],
            effects: "read_only",
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{}}"#,
            output_schema: Some(r#"{"type":"object","properties":{"total":{"type":"integer"}}}"#),
            examples: &[("{}", "sum all counters")],
        };
        host.register_capability(&total.to_json(), TOTAL)?;
        let spawn = Capability {
            id: "counter.spawn",
            title: "Spawn counter",
            summary: "Spawns an entity with a counter starting at 0.",
            description: "The counter is incremented by every following update.",
            keywords: &["counter", "spawn", "create"],
            effects: "mutating",
            idempotent: false,
            input_schema: r#"{"type":"object","properties":{}}"#,
            output_schema: None,
            examples: &[("{}", "spawn a counter")],
        };
        host.register_capability(&spawn.to_json(), SPAWN)
    }

    fn run_chunk(system: u32, chunk: Chunk<'_>) -> Result<(), i32> {
        // SAFETY: term 0 of both queries is `counter::Counter`, laid out as `Counter`.
        match system {
            INCREMENT => {
                for c in unsafe { chunk.column_mut::<Counter>(0) } {
                    c.value = c.value.checked_add(STEP).expect("counter overflow");
                }
            }
            SUM => {
                let sum: u64 = unsafe { chunk.column::<Counter>(0) }
                    .iter()
                    .map(|c| c.value as u64)
                    .sum();
                SUM_SO_FAR.fetch_add(sum, Ordering::Relaxed);
            }
            _ => return Err(status::NOT_FOUND),
        }
        Ok(())
    }

    fn invoke(capability: u32, host: Host, _args: &str) -> Result<(), i32> {
        match capability {
            TOTAL => {
                SUM_SO_FAR.store(0, Ordering::Relaxed);
                let query = Query {
                    terms: &[Term::Read(COUNTER)],
                    ..Default::default()
                };
                host.query(&query.to_json(), SUM)?;
                let total = SUM_SO_FAR.load(Ordering::Relaxed);
                host.set_result(&format!(r#"{{"total":{total}}}"#))
            }
            SPAWN => {
                let id = host.component_id(COUNTER)?;
                let zero = Counter { value: 0 };
                // SAFETY: `Counter` is a single integer, no padding.
                host.spawn(&[(id, unsafe { luna_abi::bytes_of(&zero) })])?;
                host.set_result("{}")
            }
            _ => Err(status::NOT_FOUND),
        }
    }
}

luna_abi::luna_module!(CounterModule);

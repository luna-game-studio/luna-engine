//! `t.edges`, a module of Rust and TypeScript the armor example's tests run at the edges of
//! what crosses between the parts: calls that nest, fail, return what they should not, and
//! names that the generated code uses too. Its Rust part registers a system, a capability and
//! an API table of its own, and the TypeScript part's `Mark` first.

use std::sync::atomic::{AtomicU32, Ordering};

#[cfg(not(feature = "wide"))]
luna_abi::layout! {
    /// What a row of the probe system calls: `op` picks the call, `x` is its argument.
    pub struct Probe = "t.edges::Probe" { x: f32, op: u32 }
}

#[cfg(feature = "wide")]
luna_abi::layout! {
    /// What a row of the probe system calls, and a count the rebuilt Rust part keeps.
    pub struct Probe = "t.edges::Probe" { x: f32, op: u32, seen: u32, spare: u32 }
}

luna_abi::layout! {
    /// A record with a 64-bit field.
    pub struct Wide = "t.edges::Wide" { big: u64 }
}

luna_abi::record! {
    /// The input and output of `t.edges.v1` `twice`.
    pub struct TwiceX = "t.edges.v1::X" { x: f64 }
}

luna_abi::api! {
    /// The Rust part's table: `twice` calls the TypeScript part's `twice` of `x`.
    pub mod t_edges_v1 = "t.edges.v1", minor 0 {
        0 => #[since(0)] #[thread(chunk)] #[status(OK)] fn twice(TwiceX) -> TwiceX;
    }
}

pub mod script;

/// How many times the Rust part's `unload` ran in this process.
pub static UNLOADS: AtomicU32 = AtomicU32::new(0);

/// The singleton whose presence makes the Rust part's load fail.
pub const REFUSE: &str = "t.edges.refuse";

/// The Rust part's system: counts the probes' rows.
const COUNT: u32 = 0;
/// The Rust part's capability: the TypeScript part's `twice` of `x`.
const TWICE: u32 = 0;
/// The Rust part's API table.
const API: u32 = 0;

/// The probe rows the Rust part's system saw.
pub static ROWS: AtomicU32 = AtomicU32::new(0);

/// The descriptor of the TypeScript part's `Mark` the Rust part registers.
#[cfg(not(feature = "old_mark"))]
fn mark() -> String {
    ts::Mark::descriptor()
}

/// `Mark` as a library built before it had `w` registers it.
#[cfg(feature = "old_mark")]
fn mark() -> String {
    let v = luna_abi::Field {
        name: "v",
        offset: 0,
        kind: "f32",
        count: 1,
        hint: "",
    };
    luna_abi::component_json("t.edges::Mark", 4, 4, &[v])
}

/// The Rust part's load and the calls into what it registered.
pub struct EdgesRust;

impl luna_abi::HotModule for EdgesRust {
    fn load(host: luna_abi::Host) -> Result<(), i32> {
        if host.find_singleton(REFUSE).is_ok() {
            return Err(luna_abi::status::DENIED);
        }
        host.register_component(&mark())?;
        host.register_component(&Probe::descriptor())?;
        host.register_component(&Wide::descriptor())?;
        let system = luna_abi::System {
            name: "t.edges.count",
            stage: "update",
            query: luna_abi::Query {
                terms: &[luna_abi::Term::Read(Probe::NAME)],
                ..Default::default()
            },
            ..Default::default()
        };
        host.register_system(&system.to_json(), COUNT)?;
        let twice = luna_abi::Capability {
            id: "edges.twice.get",
            title: "Twice",
            summary: "The TypeScript part's `twice` of `x`, from the Rust part.",
            description: "",
            keywords: &["edges"],
            effects: "read_only",
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"x":{"type":"number"}}}"#,
            output_schema: None,
            examples: &[],
        };
        host.register_capability(&twice.to_json(), TWICE)?;
        host.provide_api(&t_edges_v1::table(), API)?;
        Ok(())
    }

    fn unload() {
        UNLOADS.fetch_add(1, Ordering::Relaxed);
    }

    fn run_chunk(system: u32, chunk: luna_abi::Chunk<'_>) -> Result<(), i32> {
        if system != COUNT {
            return Err(luna_abi::status::NOT_FOUND);
        }
        ROWS.fetch_add(chunk.len() as u32, Ordering::Relaxed);
        Ok(())
    }

    fn invoke(capability: u32, host: luna_abi::Host, args: &str) -> Result<(), i32> {
        if capability != TWICE {
            return Err(luna_abi::status::NOT_FOUND);
        }
        let x = args
            .split_once("\"x\":")
            .and_then(|(_, v)| v.trim_end_matches('}').trim().parse::<f64>().ok())
            .ok_or(luna_abi::status::INVALID)?;
        let y = ts::twice(host, x)?;
        host.set_result(&format!("{{\"y\":{y}}}"))
    }

    fn api_call(
        api: u32,
        entry: u32,
        host: luna_abi::Host,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(), i32> {
        if (api, entry) != (API, 0) {
            return Err(luna_abi::status::NOT_FOUND);
        }
        let x = f64::from_le_bytes(
            input[..8]
                .try_into()
                .map_err(|_| luna_abi::status::INVALID)?,
        );
        // From 1000 on, the TypeScript part's `deep`, which calls the Rust part back.
        let y = match x >= 1000.0 {
            true => ts::deep(host, x - 1000.0)?,
            false => ts::twice(host, x)?,
        };
        output[..8].copy_from_slice(&y.to_le_bytes());
        Ok(())
    }
}

luna_abi::luna_module!(EdgesRust, manifest = "module.toml", script = "edges.ts");

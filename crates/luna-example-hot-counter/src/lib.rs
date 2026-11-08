//! An example hot module: a `counter::Counter` component, a system that increments every
//! counter each update and sends a `counter::Stepped` event per counter, and capabilities to
//! spawn counters, sum them, read the events, read or set a counter's `counter::label` blob, read
//! the counter of a singleton found by name, intern symbols, and attach and detach entities.
//!
//! Builds as a native `cdylib` and for `wasm32-unknown-unknown`. The `v2` feature increments by
//! 2 instead of 1; the `wide` feature changes the component's layout.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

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

/// The record of the `counter::Stepped` channel.
#[repr(C)]
#[derive(Clone, Copy)]
struct Stepped {
    counter: u64,
    value: u32,
    _pad: u32,
}

const COUNTER: &str = "counter::Counter";
const STEPPED: &str = "counter::Stepped";
const LABEL: &str = "counter::label";
const STEP: Value = if cfg!(feature = "v2") { 2 } else { 1 };

const INCREMENT: u32 = 0;
const SUM: u32 = 1;
const TOTAL: u32 = 0;
const SPAWN: u32 = 1;
const EVENTS: u32 = 2;
const LABEL_CAP: u32 = 3;
const SINGLETON: u32 = 4;
const SYMBOL: u32 = 5;
const ATTACH: u32 = 6;
const DETACH: u32 = 7;

/// Sum gathered by the `SUM` chunks of one `counter.total` invoke.
static SUM_SO_FAR: AtomicU64 = AtomicU64::new(0);
/// Id of the `counter::Stepped` channel, set at load.
static STEPPED_ID: AtomicU32 = AtomicU32::new(0);

/// The unsigned integer after `"key":` in compact JSON args.
fn int_arg(args: &str, key: &str) -> Option<u64> {
    let rest = &args[args.find(&format!("\"{key}\":"))? + key.len() + 3..];
    let digits = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..digits].parse().ok()
}

/// The string after `"key":` in compact JSON args, up to the next quote (no escapes).
fn str_arg<'a>(args: &'a str, key: &str) -> Option<&'a str> {
    let rest = &args[args.find(&format!("\"{key}\":\""))? + key.len() + 4..];
    rest.split('"').next()
}

/// A JSON string literal of `s` for the simple text this module produces.
fn json_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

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
        let stepped = luna_abi::component_json(
            STEPPED,
            size_of::<Stepped>(),
            align_of::<Stepped>(),
            &[
                Field {
                    name: "counter",
                    offset: std::mem::offset_of!(Stepped, counter),
                    kind: "entity",
                    count: 1,
                },
                Field {
                    name: "value",
                    offset: std::mem::offset_of!(Stepped, value),
                    kind: "u32",
                    count: 1,
                },
            ],
        );
        let ch = host.register_channel(&luna_abi::channel_json(&stepped, 16_384, 4096))?;
        STEPPED_ID.store(ch, Ordering::Relaxed);
        host.blob_id(LABEL)?;
        let system = System {
            name: "counter.increment",
            stage: "update",
            query: Query {
                terms: &[Term::Entity, Term::Write(COUNTER)],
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
        host.register_capability(&spawn.to_json(), SPAWN)?;
        let events = Capability {
            id: "counter.events",
            title: "Counter steps",
            summary: "Lists the `counter::Stepped` events from sequence number `since` on.",
            description: "The increment system sends one event per counter it steps, in row order.",
            keywords: &["counter", "events", "steps", "history"],
            effects: "read_only",
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"since":{"type":"integer","minimum":0}}}"#,
            output_schema: Some(
                r#"{"type":"object","properties":{"events":{"type":"array"},"next":{"type":"integer"}}}"#,
            ),
            examples: &[(r#"{"since":0}"#, "every step still kept")],
        };
        host.register_capability(&events.to_json(), EVENTS)?;
        let label = Capability {
            id: "counter.label",
            title: "Counter label",
            summary: "Reads a counter's `counter::label` blob, or sets it when `label` is given.",
            description: "Returns the label as text, or null if the counter has none. Labels with quotes are not supported.",
            keywords: &["counter", "label", "name", "blob", "text"],
            effects: "mutating",
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"entity":{"type":"integer","minimum":1},"label":{"type":"string"}},"required":["entity"]}"#,
            output_schema: Some(
                r#"{"type":"object","properties":{"label":{"type":["string","null"]}}}"#,
            ),
            examples: &[(r#"{"entity":4294967296}"#, "read the label of entity 0")],
        };
        host.register_capability(&label.to_json(), LABEL_CAP)?;
        let singleton = Capability {
            id: "counter.singleton.get",
            title: "Singleton counter",
            summary: "Reads the counter of the singleton entity named `name`, creating the singleton if there is none.",
            description: "Returns the singleton's entity and its `counter::Counter` value, or null if it has none.",
            keywords: &["counter", "singleton", "settings", "global"],
            effects: "mutating",
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"name":{"type":"string"}},"required":["name"]}"#,
            output_schema: Some(
                r#"{"type":"object","properties":{"entity":{"type":"integer"},"value":{"type":["integer","null"]}}}"#,
            ),
            examples: &[(
                r#"{"name":"counter"}"#,
                "the counter module's own singleton",
            )],
        };
        host.register_capability(&singleton.to_json(), SINGLETON)?;
        let symbol = Capability {
            id: "counter.symbol.get",
            title: "Symbol",
            summary: "Interns `name` as a symbol and returns its id and the name read back by id.",
            description: "Names with quotes are not supported.",
            keywords: &["symbol", "intern", "name", "id"],
            effects: "mutating",
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"name":{"type":"string"}},"required":["name"]}"#,
            output_schema: Some(
                r#"{"type":"object","properties":{"id":{"type":"integer"},"name":{"type":"string"}}}"#,
            ),
            examples: &[(r#"{"name":"status.burning"}"#, "intern a dotted name")],
        };
        host.register_capability(&symbol.to_json(), SYMBOL)?;
        let attach = Capability {
            id: "counter.attach",
            title: "Attach entity",
            summary: "Makes `entity` a child of `parent`, in front of `before` or last.",
            description: "Deferred: applied when the call returns. Fails if `parent` is `entity` or below it.",
            keywords: &["hierarchy", "parent", "child", "attach"],
            effects: "mutating",
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"entity":{"type":"integer","minimum":1},"parent":{"type":"integer","minimum":1},"before":{"type":"integer","minimum":1}},"required":["entity","parent"]}"#,
            output_schema: Some(r#"{"type":"object"}"#),
            examples: &[(
                r#"{"entity":4294967297,"parent":4294967296}"#,
                "make entity 1 the last child of entity 0",
            )],
        };
        host.register_capability(&attach.to_json(), ATTACH)?;
        let detach = Capability {
            id: "counter.detach",
            title: "Detach entity",
            summary: "Takes `entity`, with its children, out of its parent.",
            description: "Deferred: applied when the call returns.",
            keywords: &["hierarchy", "parent", "child", "detach"],
            effects: "mutating",
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"entity":{"type":"integer","minimum":1}},"required":["entity"]}"#,
            output_schema: Some(r#"{"type":"object"}"#),
            examples: &[(r#"{"entity":4294967297}"#, "make entity 1 a root")],
        };
        host.register_capability(&detach.to_json(), DETACH)
    }

    fn run_chunk(system: u32, chunk: Chunk<'_>) -> Result<(), i32> {
        // SAFETY: the increment query is (entity, `counter::Counter`), the sum query
        // (`counter::Counter`); the counter is laid out as `Counter`.
        match system {
            INCREMENT => {
                let ch = STEPPED_ID.load(Ordering::Relaxed);
                let entities = unsafe { chunk.column::<u64>(0) };
                for (c, &e) in unsafe { chunk.column_mut::<Counter>(1) }
                    .iter_mut()
                    .zip(entities)
                {
                    c.value = c.value.checked_add(STEP).expect("counter overflow");
                    // The `wide` counter is u64; the event keeps the low 32 bits.
                    #[allow(clippy::unnecessary_cast)]
                    let ev = Stepped {
                        counter: e,
                        value: c.value as u32,
                        _pad: 0,
                    };
                    // SAFETY: `Stepped` is a u64 and two u32, no padding.
                    chunk
                        .host
                        .send_event(ch, unsafe { luna_abi::bytes_of(&ev) }, &[])?;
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

    fn invoke(capability: u32, host: Host, args: &str) -> Result<(), i32> {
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
            EVENTS => {
                let mut cursor = int_arg(args, "since").unwrap_or(0);
                let ch = host.channel_id(STEPPED)?;
                let events: Vec<String> = host
                    .read_events(ch, &mut cursor)?
                    .iter()
                    .map(|ev| {
                        // SAFETY: records of this channel are `Stepped`'s bytes.
                        let r = unsafe { (ev.record.as_ptr() as *const Stepped).read_unaligned() };
                        format!(
                            r#"{{"seq":{},"counter":{},"value":{},"payload":{}}}"#,
                            ev.seq,
                            r.counter,
                            r.value,
                            json_str(&String::from_utf8_lossy(&ev.payload))
                        )
                    })
                    .collect();
                host.set_result(&format!(
                    r#"{{"events":[{}],"next":{cursor}}}"#,
                    events.join(",")
                ))
            }
            LABEL_CAP => {
                let entity = int_arg(args, "entity").ok_or(status::INVALID)?;
                let blob = host.blob_id(LABEL)?;
                if let Some(label) = str_arg(args, "label") {
                    host.set_blob(entity, blob, label.as_bytes())?;
                    return host.set_result(&format!(r#"{{"label":{}}}"#, json_str(label)));
                }
                match host.blob(entity, blob) {
                    Ok(b) => host.set_result(&format!(
                        r#"{{"label":{}}}"#,
                        json_str(&String::from_utf8_lossy(&b))
                    )),
                    Err(status::NOT_FOUND) => host.set_result(r#"{"label":null}"#),
                    Err(e) => Err(e),
                }
            }
            SINGLETON => {
                let name = str_arg(args, "name").ok_or(status::INVALID)?;
                let entity = host.singleton(name)?;
                let mut c = Counter { value: 0 };
                // SAFETY: `Counter` is a single integer, no padding.
                let bytes = unsafe {
                    std::slice::from_raw_parts_mut(
                        &mut c as *mut Counter as *mut u8,
                        size_of::<Counter>(),
                    )
                };
                let value = match host.get(entity, host.component_id(COUNTER)?, bytes) {
                    Ok(()) => c.value.to_string(),
                    Err(status::NOT_FOUND) => "null".into(),
                    Err(e) => return Err(e),
                };
                host.set_result(&format!(r#"{{"entity":{entity},"value":{value}}}"#))
            }
            SYMBOL => {
                let name = str_arg(args, "name").ok_or(status::INVALID)?;
                let id = host.intern(name)?;
                let back = host.symbol_name(id)?;
                host.set_result(&format!(r#"{{"id":{id},"name":{}}}"#, json_str(&back)))
            }
            ATTACH => {
                let arg = |k| int_arg(args, k).ok_or(status::INVALID);
                host.attach(arg("entity")?, arg("parent")?, int_arg(args, "before"))?;
                host.set_result("{}")
            }
            DETACH => {
                host.detach(int_arg(args, "entity").ok_or(status::INVALID)?)?;
                host.set_result("{}")
            }
            _ => Err(status::NOT_FOUND),
        }
    }
}

luna_abi::luna_module!(CounterModule);

//! An example hot module: a `counter::Counter` component, a system that increments every
//! counter each update and sends a `counter::Stepped` event per counter, and capabilities to
//! spawn counters, sum them, read the events, read or set a counter's `counter::label` blob, read
//! the counter of a singleton found by name, intern symbols, and attach and detach entities.
//!
//! Two fixed-step systems show what a chunk may read beyond its query: `counter.mirror` sets
//! each `counter::Mirror` to its source entity's counter times the `counter::Gain` of the
//! `counter.input` singleton, follows the source's `counter::Stepped` events and copies its
//! label, and marks a row only when its value changes; `counter.changes` counts those changes
//! through a `changed` filter.
//!
//! It provides the API table `counter.v1`, declared with `luna_abi::api!`: `value` reads an entity's
//! counter from any chunk, `add` adds to it in exclusive code. `counter.gain.set` sets the
//! `counter::Gain` of the `counter.input` singleton. Its manifest is `luna.module`.
//!
//! Its statics are caches: ids looked up again at every load, and the sum one `counter.total.get`
//! gathers from its chunks. Counters, events and labels live in the Registry.
//!
//! Builds as a native `cdylib` (and an `rlib`). The `v2` feature increments by
//! 2 instead of 1; the `wide` feature changes the component's layout; the `undeclared` feature
//! leaves `counter::Gain` out of the mirror system's declared reads; the `step_api` feature
//! takes each increment from the `counter.step.v1` API (`step(value) -> value`), called from
//! the increment system's chunks; the `old_abi` feature exports only `luna_module_abi`,
//! reporting ABI 1.

// The `old_abi` build exports none of the module's code.
#![cfg_attr(feature = "old_abi", allow(dead_code, unused_imports))]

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

/// A follower of another entity's counter, written by the mirror system only.
#[repr(C)]
#[derive(Clone, Copy)]
struct Mirror {
    source: u64,
    /// Next unread `counter::Stepped` sequence number.
    cursor: u64,
    /// Fixed step of the source's last `counter::Stepped` event.
    step: u64,
    /// The source's counter times the gain; the only field whose change marks the row.
    value: u32,
    /// How often `value` changed, counted by the changes system.
    changes: u32,
}

const COUNTER: &str = "counter::Counter";
const STEPPED: &str = "counter::Stepped";
const LABEL: &str = "counter::label";
const MIRROR: &str = "counter::Mirror";
const GAIN: &str = "counter::Gain";
const INPUT: &str = "counter.input";
#[cfg(not(feature = "step_api"))]
const STEP: Value = if cfg!(feature = "v2") { 2 } else { 1 };

const INCREMENT: u32 = 0;
const SUM: u32 = 1;
const MIRROR_SYS: u32 = 2;
const CHANGES_SYS: u32 = 3;
const TOTAL: u32 = 0;
const SPAWN: u32 = 1;
const EVENTS: u32 = 2;
const LABEL_CAP: u32 = 3;
const SINGLETON: u32 = 4;
const SYMBOL: u32 = 5;
const ATTACH: u32 = 6;
const DETACH: u32 = 7;
const GAIN_CAP: u32 = 8;
luna_abi::record! {
    /// The input of `counter.v1` `value`: the entity whose counter is read.
    pub struct CounterRef = "counter.v1::Ref" { entity: luna_abi::Entity }
}

luna_abi::record! {
    /// The input of `counter.v1` `add`: the entity and what to add to its counter.
    pub struct CounterAdd = "counter.v1::Add" { entity: luna_abi::Entity, amount: u32 }
}

luna_abi::record! {
    /// The output of `counter.v1`'s entries: the counter's value, its low 32 bits if it is wide.
    pub struct CounterValue = "counter.v1::Value" { value: u32 }
}

luna_abi::api! {
    /// The table the module provides.
    pub mod counter_v1 = "counter.v1", minor 0 {
        0 => #[since(0)] #[thread(chunk)] #[status(OK, NOT_FOUND)]
            fn value(CounterRef) -> CounterValue;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn add(CounterAdd) -> CounterValue;
    }
}

/// The `counter.v1` table and its entries.
const COUNTER_API: u32 = 0;
const VALUE_FN: u32 = 0;
const ADD_FN: u32 = 1;

/// Sum gathered by the `SUM` chunks of one `counter.total.get` invoke.
static SUM_SO_FAR: AtomicU64 = AtomicU64::new(0);
/// Ids looked up again at every load: the `counter::Stepped` channel, the `counter::Counter`
/// and `counter::Gain` components and the `counter::label` blob.
static STEPPED_ID: AtomicU32 = AtomicU32::new(0);
static COUNTER_ID: AtomicU32 = AtomicU32::new(0);
static GAIN_ID: AtomicU32 = AtomicU32::new(0);
static LABEL_ID: AtomicU32 = AtomicU32::new(0);
/// The `counter.step.v1` handle, with the `step_api` feature.
#[cfg(feature = "step_api")]
static STEP_API: AtomicU32 = AtomicU32::new(0);

fn id(a: &AtomicU32) -> u32 {
    a.load(Ordering::Relaxed)
}

/// Fields of a single-integer component of `kind`.
fn int_field(kind: &str) -> [Field<'_>; 1] {
    [Field {
        name: "value",
        offset: 0,
        kind,
        count: 1,
        hint: "",
    }]
}

fn u64_field(name: &str, offset: usize) -> Field<'_> {
    Field {
        name,
        offset,
        kind: "u64",
        count: 1,
        hint: "",
    }
}

/// The gain on the `counter.input` singleton, 1 when there is none.
fn gain(host: Host) -> Result<u32, i32> {
    let input = match host.find_singleton(INPUT) {
        Ok(e) => e,
        Err(status::NOT_FOUND) => return Ok(1),
        Err(e) => return Err(e),
    };
    let mut g = [0; 4];
    match host.get(input, id(&GAIN_ID), &mut g) {
        Ok(()) => Ok(u32::from_ne_bytes(g)),
        Err(status::NOT_FOUND) => Ok(1),
        Err(e) => Err(e),
    }
}

/// The next value of a counter at `v`.
#[cfg(not(feature = "step_api"))]
fn step(_: Host, v: Value) -> Result<Value, i32> {
    Ok(v.checked_add(STEP).expect("counter overflow"))
}

/// The next value of a counter at `v`, from the `counter.step.v1` API.
#[cfg(feature = "step_api")]
fn step(host: Host, v: Value) -> Result<Value, i32> {
    // The `wide` counter is u64; the step API takes and returns u32.
    #[allow(clippy::unnecessary_cast)]
    let input = (v as u32).to_ne_bytes();
    let mut out = [0; 4];
    host.api_call(id(&STEP_API), 0, &input, &mut out)?;
    Ok(u32::from_ne_bytes(out) as Value)
}

/// Follows each mirror's source; marks the rows whose value changed.
fn mirror(chunk: Chunk<'_>) -> Result<(), i32> {
    let host = chunk.host;
    let factor = gain(host)?;
    let (stepped, label) = (id(&STEPPED_ID), id(&LABEL_ID));
    // SAFETY: the mirror query is (entity, `counter::Mirror`).
    let entities = unsafe { chunk.column::<u64>(0) };
    let mirrors = unsafe { chunk.column_mut::<Mirror>(1) };
    for (row, (m, &e)) in mirrors.iter_mut().zip(entities).enumerate() {
        for ev in host.read_events(stepped, &mut m.cursor)? {
            // SAFETY: records of this channel are `Stepped`'s bytes.
            let r = unsafe { (ev.record.as_ptr() as *const Stepped).read_unaligned() };
            if r.counter == m.source {
                m.step = ev.step;
            }
        }
        match host.blob(m.source, label) {
            Ok(b) => host.set_blob(e, label, &b)?,
            Err(status::NOT_FOUND) => {}
            Err(e) => return Err(e),
        }
        let mut c = [0; size_of::<Value>()];
        // The `wide` counter is u64; the mirror keeps the low 32 bits.
        #[allow(clippy::unnecessary_cast)]
        let value = match host.get(m.source, id(&COUNTER_ID), &mut c) {
            Ok(()) => (Value::from_ne_bytes(c) as u32).wrapping_mul(factor),
            Err(status::NOT_FOUND) => continue,
            Err(e) => return Err(e),
        };
        if value != m.value {
            m.value = value;
            chunk.mark_changed(row)?;
        }
    }
    Ok(())
}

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
        let counter = host.register_component(&luna_abi::component_json(
            COUNTER,
            size_of::<Counter>(),
            align_of::<Counter>(),
            &int_field(kind),
        ))?;
        COUNTER_ID.store(counter, Ordering::Relaxed);
        let gain =
            host.register_component(&luna_abi::component_json(GAIN, 4, 4, &int_field("u32")))?;
        GAIN_ID.store(gain, Ordering::Relaxed);
        host.register_component(&luna_abi::component_json_flags(
            MIRROR,
            size_of::<Mirror>(),
            align_of::<Mirror>(),
            &[
                Field {
                    name: "source",
                    offset: std::mem::offset_of!(Mirror, source),
                    kind: "entity",
                    count: 1,
                    hint: "",
                },
                u64_field("cursor", std::mem::offset_of!(Mirror, cursor)),
                u64_field("step", std::mem::offset_of!(Mirror, step)),
                Field {
                    name: "value",
                    offset: std::mem::offset_of!(Mirror, value),
                    kind: "u32",
                    count: 1,
                    hint: "",
                },
                Field {
                    name: "changes",
                    offset: std::mem::offset_of!(Mirror, changes),
                    kind: "u32",
                    count: 1,
                    hint: "",
                },
            ],
            &["output"],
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
                    hint: "",
                },
                Field {
                    name: "value",
                    offset: std::mem::offset_of!(Stepped, value),
                    kind: "u32",
                    count: 1,
                    hint: "",
                },
            ],
        );
        let ch = host.register_channel(&luna_abi::channel_json(&stepped, 65_536, 4096))?;
        STEPPED_ID.store(ch, Ordering::Relaxed);
        LABEL_ID.store(host.blob_id(LABEL)?, Ordering::Relaxed);
        let system = System {
            name: "counter.increment",
            stage: "update",
            query: Query {
                terms: &[Term::Entity, Term::Write(COUNTER)],
                ..Default::default()
            },
            sends: &[STEPPED],
            parallel: true,
            ..Default::default()
        };
        host.register_system(&system.to_json(), INCREMENT)?;
        let reads: &[&str] = if cfg!(feature = "undeclared") {
            &[COUNTER]
        } else {
            &[COUNTER, GAIN]
        };
        let mirror = System {
            name: "counter.mirror",
            stage: "fixed",
            query: Query {
                terms: &[Term::Entity, Term::WriteMarked(MIRROR)],
                ..Default::default()
            },
            reads,
            blob_reads: &[LABEL],
            blob_writes: &[LABEL],
            reads_events: &[STEPPED],
            parallel: true,
            ..Default::default()
        };
        host.register_system(&mirror.to_json(), MIRROR_SYS)?;
        let changes = System {
            name: "counter.changes",
            stage: "fixed",
            after: &["counter.mirror"],
            query: Query {
                terms: &[Term::Write(MIRROR)],
                changed: &[MIRROR],
                ..Default::default()
            },
            ..Default::default()
        };
        host.register_system(&changes.to_json(), CHANGES_SYS)?;
        let total = Capability {
            id: "counter.total.get",
            title: "Sum counters",
            summary: "Returns the sum of all counter values.",
            description: "Every update adds the same amount to each `counter::Counter`.",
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
            id: "counter.event.read",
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
            id: "counter.label.set",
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
        host.register_capability(&detach.to_json(), DETACH)?;
        let gain = Capability {
            id: "counter.gain.set",
            title: "Set gain",
            summary: "Sets the `counter::Gain` of the `counter.input` singleton, which the mirror system multiplies by.",
            description: "Creates the singleton if there is none. Deferred: applied when the call returns.",
            keywords: &["counter", "gain", "input", "mirror", "factor"],
            effects: "mutating",
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"gain":{"type":"integer","minimum":0}},"required":["gain"]}"#,
            output_schema: Some(r#"{"type":"object"}"#),
            examples: &[(r#"{"gain":3}"#, "mirrors follow their source times 3")],
        };
        host.register_capability(&gain.to_json(), GAIN_CAP)?;
        host.provide_api(&counter_v1::table(), COUNTER_API)?;
        #[cfg(feature = "step_api")]
        STEP_API.store(host.use_api("counter.step.v1", 0)?, Ordering::Relaxed);
        Ok(())
    }

    fn api_call(
        api: u32,
        entry: u32,
        host: Host,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(), i32> {
        if api != COUNTER_API || !matches!(entry, VALUE_FN | ADD_FN) {
            return Err(status::NOT_FOUND);
        }
        let u64_at = |i: usize| {
            input
                .get(i..i + 8)
                .map(|b| u64::from_ne_bytes(b.try_into().unwrap()))
        };
        let entity = u64_at(0).ok_or(status::INVALID)?;
        let mut c = [0; size_of::<Value>()];
        host.get(entity, id(&COUNTER_ID), &mut c)?;
        let mut value = Value::from_ne_bytes(c);
        if entry == ADD_FN {
            let amount = input.get(8..12).ok_or(status::INVALID)?;
            value += u32::from_ne_bytes(amount.try_into().unwrap()) as Value;
            host.insert(entity, id(&COUNTER_ID), &value.to_ne_bytes())?;
        }
        // The `wide` counter is u64; the API returns the low 32 bits.
        #[allow(clippy::unnecessary_cast)]
        output.copy_from_slice(&(value as u32).to_ne_bytes());
        Ok(())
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
                    c.value = step(chunk.host, c.value)?;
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
            MIRROR_SYS => mirror(chunk)?,
            CHANGES_SYS => {
                // SAFETY: the changes query is (`counter::Mirror`).
                for m in unsafe { chunk.column_mut::<Mirror>(0) } {
                    m.changes += 1;
                }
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
            GAIN_CAP => {
                let gain = int_arg(args, "gain").ok_or(status::INVALID)? as u32;
                let input = host.singleton(INPUT)?;
                host.insert(input, host.component_id(GAIN)?, &gain.to_ne_bytes())?;
                #[cfg(feature = "invoke_request")]
                {
                    let requests = host.channel_id("luna-app::InvokeRequest")?;
                    let disable = br#"{"id":"module.disable","args":{"name":"counter.input"}}"#;
                    host.send_event(requests, &0u64.to_ne_bytes(), disable)?;
                }
                host.set_result("{}")
            }
            _ => Err(status::NOT_FOUND),
        }
    }
}

#[cfg(not(feature = "old_abi"))]
luna_abi::luna_module!(
    CounterModule,
    manifest = "luna.module",
    doc_files = luna_abi::embedded_docs!()
);

#[cfg(feature = "old_abi")]
#[unsafe(no_mangle)]
pub extern "C" fn luna_module_abi() -> u32 {
    1
}

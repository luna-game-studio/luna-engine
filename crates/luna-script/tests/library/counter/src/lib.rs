//! The module library of `counter.ts`, written by hand in the shape `luna-tsc` emits: one Rust
//! function per compiled TypeScript function, its TypeScript above each statement, the
//! dispatch the description's ids name, and the description itself. `lib/memory.ts#remember`
//! writes module state and `counter_js.spawn` and `counter_js.gains` build arrays, so they run
//! interpreted; `remember` is reached through the trampoline.
//!
//! One deliberate difference from the TypeScript: `increment` adds in `u32` and panics past
//! it, where the TypeScript wraps to 0, so a test can fault the module with a panic in the
//! library.

// Statement by statement as the emitter writes TypeScript's index loops and comparisons.
#![allow(clippy::needless_range_loop, clippy::manual_range_contains)]

use luna_abi::{COMPILED_IDS, Compiled, Host, HotModule, status};
use luna_script_rt::{self as rt, Call, Fault, Reader, Throw, Writer};

/// The module's Rust part: none.
pub struct Counter;

impl HotModule for Counter {
    fn load(_: Host) -> Result<(), i32> {
        Ok(())
    }

    fn run_chunk(_: u32, _: luna_abi::Chunk<'_>) -> Result<(), i32> {
        Err(status::NOT_FOUND)
    }

    fn invoke(_: u32, _: Host, _: &str) -> Result<(), i32> {
        Err(status::NOT_FOUND)
    }
}

pub const COMPILED: Compiled = Compiled {
    description: DESCRIPTION,
    run_chunk,
    call,
};

luna_abi::luna_module!(
    Counter,
    manifest = "counter.luna",
    docs = [],
    compiled = COMPILED
);

const INCREMENT: u32 = COMPILED_IDS;
const SCALE: u32 = COMPILED_IDS + 1;
const CLOCK: u32 = COMPILED_IDS + 2;
const FIXED_CLOCK: u32 = COMPILED_IDS + 3;
const GAIN_SET: u32 = COMPILED_IDS + 4;
const GAIN_GET: u32 = COMPILED_IDS + 5;
const SCALED: u32 = COMPILED_IDS + 6;
const SPAWN_COUNTER: u32 = COMPILED_IDS + 7;
const REMEMBER: u32 = COMPILED_IDS + 8;
const RELAYED: u32 = COMPILED_IDS + 9;
const RELAY: u32 = COMPILED_IDS + 10;
const EDGES: u32 = COMPILED_IDS + 11;
const TIMES: u32 = COMPILED_IDS + 12;

const DESCRIPTION: &str = r#"{
  "luna_tsc": 0,
  "build": "5c1a2b3c4d5e6f70",
  "module": "example.counter_js",
  "functions": [
    {"key": "counter.ts#load/system[example.counter_js.increment].run", "fingerprint": "1677d75be4ef0327",
     "kind": "system", "id": 2147483648, "captures": [["Stepped", "handle"]]},
    {"key": "counter.ts#load/system[example.counter_js.scale].run", "fingerprint": "5177b140ffc1ec83",
     "kind": "system", "id": 2147483649, "captures": [["input", "entity"], ["Gain", "handle"]]},
    {"key": "counter.ts#load/system[example.counter_js.clock].run", "fingerprint": "82c0a63fb49c8e53",
     "kind": "system", "id": 2147483650, "captures": []},
    {"key": "counter.ts#load/system[example.counter_js.fixed_clock].run", "fingerprint": "4f8e5dc21bb9228f",
     "kind": "system", "id": 2147483651, "captures": []},
    {"key": "counter.ts#load/capability[counter_js.gain.set]", "fingerprint": "b80b9397d4e0ed69",
     "kind": "handler", "id": 2147483652, "captures": [["input", "entity"], ["Gain", "handle"]],
     "params": ["cx", {"record": [["gain", "num"]]}], "result": {"record": [["gain", "num"]]}},
    {"key": "counter.ts#load/capability[counter_js.gain.get]", "fingerprint": "cb6393ae4a0b432a",
     "kind": "handler", "id": 2147483653, "captures": [["input", "entity"], ["Gain", "handle"]],
     "params": ["cx"], "result": {"record": [["gain", "num"]]}},
    {"key": "counter.ts#scaled", "fingerprint": "2de60bebc4ea72ba",
     "kind": "helper", "id": 2147483654, "captures": [],
     "params": ["entity", "num", "num"], "result": "num"},
    {"key": "counter.ts#spawnCounter", "fingerprint": "a3ec6bdf60259cc7",
     "kind": "helper", "id": 2147483655, "captures": [["Counter", "handle"], ["Scaled", "handle"]],
     "params": ["cx"], "result": "entity"},
    {"key": "lib/memory.ts#remember", "kind": "script", "id": 2147483656,
     "params": ["num"], "result": "void"},
    {"key": "counter.ts#relayed", "fingerprint": "b1d1eb3386e0a8b6",
     "kind": "helper", "id": 2147483657, "captures": [],
     "params": ["num", "num"], "result": "num"},
    {"key": "counter.ts#relay", "kind": "script", "id": 2147483658,
     "params": ["num"], "result": "void"},
    {"key": "counter.ts#load/system[example.counter_js.edges].run", "fingerprint": "207779c9733eb958",
     "kind": "system", "id": 2147483659, "captures": [["zero", "num"], ["inf", "num"], ["nan", "num"]]},
    {"key": "counter.ts#load/capability[counter_js.times]/times", "fingerprint": "72dc741f95c7cf97",
     "kind": "helper", "id": 2147483660, "captures": [["k", "num"]],
     "params": ["num"], "result": "num"}
  ],
  "sites": [
    ["counter.ts#load/system[example.counter_js.increment].run", 0],
    ["counter.ts#load/system[example.counter_js.increment].run", 167],
    ["counter.ts#load/system[example.counter_js.scale].run", 0],
    ["counter.ts#load/system[example.counter_js.scale].run", 36],
    ["counter.ts#load/system[example.counter_js.scale].run", 269],
    ["counter.ts#load/system[example.counter_js.clock].run", 116],
    ["counter.ts#load/system[example.counter_js.fixed_clock].run", 121],
    ["counter.ts#load/capability[counter_js.gain.set]", 0],
    ["counter.ts#load/capability[counter_js.gain.set]", 101],
    ["counter.ts#load/capability[counter_js.gain.set]", 163],
    ["counter.ts#load/capability[counter_js.gain.set]", 183],
    ["counter.ts#load/capability[counter_js.gain.get]", 0],
    ["counter.ts#load/capability[counter_js.gain.get]", 36],
    ["counter.ts#scaled", 157],
    ["counter.ts#spawnCounter", 0],
    ["counter.ts#spawnCounter", 64],
    ["counter.ts#relayed", 51],
    ["counter.ts#load/system[example.counter_js.edges].run", 0],
    ["counter.ts#load/capability[counter_js.times]/times", 0]
  ],
  "cells": [],
  "layouts": {
    "components": [
      {"name": "example.counter_js::Counter", "size": 4, "align": 4,
       "fields": [{"name": "value", "offset": 0, "kind": "u32", "count": 1}]},
      {"name": "example.counter_js::Scaled", "size": 4, "align": 4,
       "fields": [{"name": "value", "offset": 0, "kind": "u32", "count": 1}]},
      {"name": "example.counter_js::Gain", "size": 4, "align": 4,
       "fields": [{"name": "value", "offset": 0, "kind": "u32", "count": 1}]},
      {"name": "example.counter_js::Clock", "size": 32, "align": 8,
       "fields": [{"name": "dt", "offset": 0, "kind": "f64", "count": 1},
                  {"name": "step", "offset": 8, "kind": "f64", "count": 1},
                  {"name": "fixedDt", "offset": 16, "kind": "f64", "count": 1},
                  {"name": "fixedStep", "offset": 24, "kind": "f64", "count": 1}]},
      {"name": "example.counter_js::Edges", "size": 24, "align": 8,
       "fields": [{"name": "zero", "offset": 0, "kind": "f64", "count": 1},
                  {"name": "inf", "offset": 8, "kind": "f64", "count": 1},
                  {"name": "nan", "offset": 16, "kind": "f64", "count": 1}]}
    ],
    "channels": [
      {"name": "example.counter_js::Stepped", "size": 16, "align": 8,
       "fields": [{"name": "counter", "offset": 0, "kind": "entity", "count": 1},
                  {"name": "value", "offset": 8, "kind": "u32", "count": 1}]}
    ]
  }
}"#;

/// The fallible sites, as `DESCRIPTION` lists them. A throw's site is where QuickJS-NG puts the
/// error it constructs: the last operand evaluated before the construction (`gain` in
/// `scaled`'s message).
mod site {
    pub const INCREMENT: u32 = 0;
    pub const INCREMENT_SEND: u32 = 1;
    pub const SCALE: u32 = 2;
    pub const SCALE_GET: u32 = 3;
    pub const SCALE_MARK: u32 = 4;
    pub const CLOCK_TIME: u32 = 5;
    pub const FIXED_CLOCK_TIME: u32 = 6;
    pub const GAIN_SET: u32 = 7;
    pub const GAIN_SET_STATUS: u32 = 8;
    pub const GAIN_SET_REMEMBER: u32 = 9;
    pub const GAIN_SET_INSERT: u32 = 10;
    pub const GAIN_GET: u32 = 11;
    pub const GAIN_GET_READ: u32 = 12;
    pub const SCALED_THROW: u32 = 13;
    pub const SPAWN_COUNTER: u32 = 14;
    pub const SPAWN_COUNTER_SPAWN: u32 = 15;
    pub const RELAYED_RELAY: u32 = 16;
    pub const EDGES: u32 = 17;
    pub const TIMES: u32 = 18;
}

/// `example.counter_js::Stepped`.
#[repr(C)]
struct Stepped {
    counter: rt::Entity,
    value: u32,
    _pad: u32,
}

/// The bytes of a plain record without padding of its own.
fn bytes<T>(v: &T) -> &[u8] {
    // SAFETY: the records here are `repr(C)` with every byte written.
    unsafe { std::slice::from_raw_parts(v as *const T as *const u8, size_of::<T>()) }
}

/// A capture record of an entity and a component handle.
struct Captures {
    input: f64,
    gain: u32,
}

impl Captures {
    fn read(cx: &Call, site: u32) -> Result<Captures, Fault> {
        let mut r = cx.closure(site)?;
        let input = r.number().map_err(|s| Fault::host(site, s))?;
        let gain = r.id().map_err(|s| Fault::host(site, s))?;
        Ok(Captures { input, gain })
    }
}

fn run_chunk(system: u32, chunk: luna_abi::Chunk<'_>) -> Result<(), i32> {
    let mut cx = Call::new(chunk.host);
    let chunk = rt::Chunk::new(chunk);
    let r = match system {
        INCREMENT => cx
            .closure(site::INCREMENT)
            .and_then(|mut c| c.id().map_err(|s| Fault::host(site::INCREMENT, s)))
            .and_then(|stepped| increment(&mut cx, &chunk, stepped)),
        SCALE => Captures::read(&cx, site::SCALE).and_then(|cap| scale(&mut cx, &chunk, &cap)),
        CLOCK => clock(&chunk),
        FIXED_CLOCK => fixed_clock(&chunk),
        EDGES => cx.closure(site::EDGES).and_then(|mut c| {
            let mut n = || c.number().map_err(|s| Fault::host(site::EDGES, s));
            edges(&chunk, [n()?, n()?, n()?])
        }),
        _ => return Err(status::NOT_FOUND),
    };
    rt::finish(&cx, r)
}

fn call(function: u32, host: Host, args: &[u8], out: &mut [u8]) -> Result<usize, i32> {
    let mut cx = Call::new(host);
    let mut args = Reader::new(args);
    let mut out = Writer::new(out);
    match function {
        GAIN_SET => {
            let (_slot, gain) = (args.id()?, args.number()?);
            let r =
                Captures::read(&cx, site::GAIN_SET).and_then(|cap| gain_set(&mut cx, &cap, gain));
            out.number(rt::finish(&cx, r)?)?;
        }
        GAIN_GET => {
            let _slot = args.id()?;
            let r = Captures::read(&cx, site::GAIN_GET).and_then(|cap| gain_get(&mut cx, &cap));
            out.number(rt::finish(&cx, r)?)?;
        }
        SCALED => {
            let (e, value, gain) = (args.number()?, args.number()?, args.number()?);
            let r = scaled(&mut cx, e, value, gain);
            out.number(rt::finish(&cx, r)?)?;
        }
        SPAWN_COUNTER => {
            let _slot = args.id()?;
            let r = spawn_counter(&mut cx);
            out.number(rt::finish(&cx, r)?)?;
        }
        TIMES => {
            let x = args.number()?;
            let r = cx.closure(site::TIMES).and_then(|mut c| {
                let k = c.number().map_err(|s| Fault::host(site::TIMES, s))?;
                // return x * k;
                Ok(x * k)
            });
            out.number(rt::finish(&cx, r)?)?;
        }
        RELAYED => {
            // Each argument is read where the function first uses it: `b` after `relay(a)`.
            let a = args.number()?;
            let r = relayed(&mut cx, a, &mut args);
            out.number(rt::finish(&cx, r)?)?;
        }
        _ => return Err(status::NOT_FOUND),
    }
    Ok(out.len())
}

/// counter.ts `load/system[example.counter_js.increment].run`
fn increment(cx: &mut Call, chunk: &rt::Chunk, stepped: u32) -> Result<(), Fault> {
    // const c = chunk.write(Counter);
    // SAFETY: term 0 is `example.counter_js::Counter`, a u32.
    let c = unsafe { chunk.column_mut::<u32>(0) };
    for i in 0..chunk.len() {
        // const v = c.value(i) + 1;
        let v = c[i]
            .checked_add(1)
            .expect("a counter past u32 (the TypeScript wraps to 0)");
        // c.setValue(i, v);
        c[i] = v;
        // chunk.send(Stepped, { counter: chunk.entity(i), value: v });
        let record = Stepped {
            counter: rt::Entity::from_number(chunk.entity(i)),
            value: v,
            _pad: 0,
        };
        cx.send(site::INCREMENT_SEND, stepped, bytes(&record))?;
    }
    Ok(())
}

/// counter.ts `load/system[example.counter_js.scale].run`
fn scale(cx: &mut Call, chunk: &rt::Chunk, cap: &Captures) -> Result<(), Fault> {
    // const gain = chunk.get(input, Gain)?.value ?? 1;
    let gain = match cx.read::<u32>(site::SCALE_GET, cap.input, cap.gain)? {
        Some(g) => f64::from(g),
        None => 1.0,
    };
    // const c = chunk.read(Counter), s = chunk.write(Scaled);
    // SAFETY: term 0 is `Counter`, term 1 `Scaled`, both a u32.
    let (c, s) = unsafe { (chunk.column::<u32>(0), chunk.column_mut::<u32>(1)) };
    for i in 0..chunk.len() {
        // const v = scaled(chunk.entity(i), c.value(i), gain);
        let v = scaled(cx, chunk.entity(i), f64::from(c[i]), gain)?;
        // if (s.value(i) !== v) s.setValue(i, v);
        if f64::from(s[i]) != v {
            s[i] = rt::to_uint32(v);
            chunk.mark(site::SCALE_MARK, i)?;
        }
    }
    Ok(())
}

/// counter.ts `load/system[example.counter_js.clock].run`
fn clock(chunk: &rt::Chunk) -> Result<(), Fault> {
    // const k = chunk.write(Clock);
    // SAFETY: term 0 is `Clock`, four f64s.
    let k = unsafe { chunk.column_mut::<[f64; 4]>(0) };
    for row in k.iter_mut() {
        // k.setDt(i, chunk.dt); k.setStep(i, chunk.step);
        let (dt, step) = chunk.time(site::CLOCK_TIME)?;
        row[0] = dt;
        row[1] = step;
    }
    Ok(())
}

/// counter.ts `load/system[example.counter_js.fixed_clock].run`
fn fixed_clock(chunk: &rt::Chunk) -> Result<(), Fault> {
    // const k = chunk.write(Clock);
    // SAFETY: as in `clock`.
    let k = unsafe { chunk.column_mut::<[f64; 4]>(0) };
    for row in k.iter_mut() {
        // k.setFixedDt(i, chunk.dt); k.setFixedStep(i, chunk.step);
        let (dt, step) = chunk.time(site::FIXED_CLOCK_TIME)?;
        row[2] = dt;
        row[3] = step;
    }
    Ok(())
}

/// counter.ts `load/system[example.counter_js.edges].run`, with `[zero, inf, nan]`.
fn edges(chunk: &rt::Chunk, captured: [f64; 3]) -> Result<(), Fault> {
    // const d = chunk.write(Edges);
    // SAFETY: term 0 is `Edges`, three f64s.
    let d = unsafe { chunk.column_mut::<[f64; 3]>(0) };
    for row in d.iter_mut() {
        // d.setZero(i, zero); d.setInf(i, inf); d.setNan(i, nan);
        *row = captured;
    }
    Ok(())
}

/// counter.ts `load/capability[counter_js.gain.set]`; returns `{ gain }`.
fn gain_set(cx: &mut Call, cap: &Captures, gain: f64) -> Result<f64, Fault> {
    // if (!(gain >= 0 && gain <= 0xffffffff)) throw new Status("INVALID", `gain ${gain} is not a u32`);
    if !(gain >= 0.0 && gain <= 4294967295.0) {
        let m = format!("gain {} is not a u32", rt::num_to_string(gain));
        return Err(cx.status(site::GAIN_SET_STATUS, status::INVALID, m));
    }
    // remember(gain);
    cx.call_script(site::GAIN_SET_REMEMBER, REMEMBER, &gain.to_le_bytes())?;
    // cx.commands.insert(input, Gain, { value: gain });
    let value = rt::to_uint32(gain).to_ne_bytes();
    cx.insert(site::GAIN_SET_INSERT, cap.input, cap.gain, &value)?;
    // return { gain };
    Ok(gain)
}

/// counter.ts `load/capability[counter_js.gain.get]`; returns `{ gain }`.
fn gain_get(cx: &mut Call, cap: &Captures) -> Result<f64, Fault> {
    // ({ gain: cx.registry.get(input, Gain)?.value ?? 1 })
    match cx.read::<u32>(site::GAIN_GET_READ, cap.input, cap.gain)? {
        Some(g) => Ok(f64::from(g)),
        None => Ok(1.0),
    }
}

/// counter.ts `scaled`
fn scaled(cx: &mut Call, e: f64, value: f64, gain: f64) -> Result<f64, Fault> {
    // const v = value * gain;
    let v = value * gain;
    // if (v > 0xffffffff) throw new RangeError(`counter ${e} times ${gain} overflows u32`);
    if v > 4294967295.0 {
        let m = format!(
            "counter {} times {} overflows u32",
            rt::num_to_string(e),
            rt::num_to_string(gain)
        );
        return Err(cx.throw(site::SCALED_THROW, Throw::RangeError, &m));
    }
    // return v;
    Ok(v)
}

/// counter.ts `relayed`, reading `b` from `args` where it uses it.
fn relayed(cx: &mut Call, a: f64, args: &mut Reader) -> Result<f64, Fault> {
    // relay(a);
    cx.call_script(site::RELAYED_RELAY, RELAY, &a.to_le_bytes())?;
    // return a + b;
    let b = args
        .number()
        .map_err(|s| Fault::host(site::RELAYED_RELAY, s))?;
    Ok(a + b)
}

/// counter.ts `spawnCounter`
fn spawn_counter(cx: &mut Call) -> Result<f64, Fault> {
    let mut r = cx.closure(site::SPAWN_COUNTER)?;
    let fail = |s| Fault::host(site::SPAWN_COUNTER, s);
    let (counter, scaled) = (r.id().map_err(fail)?, r.id().map_err(fail)?);
    // return cx.commands.spawn([[Counter, { value: 0 }], [Scaled, { value: 0 }]]);
    let zero = 0u32.to_ne_bytes();
    cx.spawn(
        site::SPAWN_COUNTER_SPAWN,
        &[(counter, &zero), (scaled, &zero)],
    )
}

//! Timing gates, run in release and pinned:
//! `taskset -c 0-11 cargo test --release -p luna-script --test gate -- --ignored --nocapture`,
//! and with `--features v8` for the V8 gates.
//!
//! The system gate adds three f32 velocity fields times `dt` to three position fields per row:
//! nine view accessor calls per row in the source, which the transform turns into indexing of
//! the columns, so QuickJS-NG interprets no call per row; V8 inlines the calls either way.
//!
//! The API call gate times a chunk whose every row calls a Rust module's `chunk` entry through
//! the wrapper `api.use` made: the input record written, the host call and the output read.
//!
//! The V8 comparisons time a frame of a script system against the same system written in Rust
//! over the same Registry: one where 10k or 100k rows are spread over 4,096 archetypes (chunks of
//! 2 to 24 rows), one that reads another entity's component per row with `chunk.get`, and one
//! where a tenth of a million entities send an event that a second system reads.
//!
//! The math gate times `luna.math.sin` against the engine's `Math.sin` on V8 over the math
//! fixture's 100,000 inputs, 20 passes per run.
//!
//! The eval gate times `script.eval` of `return 1` through `App::invoke`: a fresh context with
//! the runtime, the code transformed, run and its result parsed.
//!
//! The compiled gates build the system gate's module and the counter's `scale` system with
//! `luna_tsc::testing::build` (in release, as the test binary is) and time them from their
//! libraries: the system against the same system in Rust in the same run, `scale` against
//! itself on QuickJS-NG.
//!
//! The parallel gates run the system gate's system with `parallel` on over 1M rows on pools
//! of 1, 8 and 12 threads (one replica per thread), and the large-scale study's frame of eight
//! systems over 1M entities on 12 threads; run them one at a time (`--test-threads=1`).

#![cfg_attr(not(feature = "v8"), allow(dead_code))]

mod common;

use std::time::Instant;

use common::*;
use luna_app::{App, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState};
use luna_ecs::{QueryState, Registry};
use luna_script::testing::{Backend, with_backend};
use serde_json::json;

/// The median of `n` frames' times in milliseconds, after three warm-up frames.
fn frame_ms(app: &mut App, n: usize) -> f64 {
    for _ in 0..3 {
        app.update();
    }
    let mut times: Vec<f64> = (0..n)
        .map(|_| {
            let t = Instant::now();
            app.update();
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

const P: &str = r#"{"name": "t.gate::P", "size": 12, "align": 4, "fields": [
  {"name": "x", "offset": 0, "kind": "f32", "count": 1},
  {"name": "y", "offset": 4, "kind": "f32", "count": 1},
  {"name": "z", "offset": 8, "kind": "f32", "count": 1}]}"#;
const V: &str = r#"{"name": "t.gate::V", "size": 12, "align": 4, "fields": [
  {"name": "x", "offset": 0, "kind": "f32", "count": 1},
  {"name": "y", "offset": 4, "kind": "f32", "count": 1},
  {"name": "z", "offset": 8, "kind": "f32", "count": 1}]}"#;

const INTEGRATE: &str = r#"
import { component, f32, system } from "luna";
const P = component("t.gate::P", { x: f32, y: f32, z: f32 });
const V = component("t.gate::V", { x: f32, y: f32, z: f32 });
export function load() {
  system({ name: "t.gate.integrate", query: { read: [V], write: [P] }, run(chunk) {
    const p = chunk.write(P), v = chunk.read(V), dt = 0.016;
    for (let i = 0; i < chunk.len; i++) {
      p.setX(i, p.x(i) + v.x(i) * dt);
      p.setY(i, p.y(i) + v.y(i) * dt);
      p.setZ(i, p.z(i) + v.z(i) * dt);
    }
  }});
}
"#;

/// The script's integrate system in Rust: `P += V * dt` over a chunk.
fn integrate_chunk(c: luna_ecs::RawChunk) {
    // SAFETY: the query's columns, `len` rows each: V read, then P written, three f32s.
    let v = unsafe { std::slice::from_raw_parts(c.columns[0] as *const [f32; 3], c.len) };
    let p = unsafe { std::slice::from_raw_parts_mut(c.columns[1] as *mut [f32; 3], c.len) };
    for (p, v) in p.iter_mut().zip(v) {
        for k in 0..3 {
            p[k] += v[k] * 0.016;
        }
    }
}

fn integrate(w: &mut Registry, q: &mut QueryState) {
    q.for_each_chunk_raw(w, integrate_chunk);
}

fn integrate_par(w: &mut Registry, q: &mut QueryState) {
    q.par_for_each_chunk_raw(w, integrate_chunk);
}

/// The Rust body of a system.
type Run = fn(&mut Registry, &mut QueryState);

/// A static module that registers components and channels from their descriptors and systems
/// declared as a script declares them, each running its function: the Rust side of a
/// comparison.
struct Rust {
    components: Vec<String>,
    channels: Vec<String>,
    systems: Vec<(serde_json::Value, Run)>,
}

impl Rust {
    fn new(components: &[&str], system: serde_json::Value, run: Run) -> Self {
        Rust {
            components: components.iter().map(|c| c.to_string()).collect(),
            channels: Vec::new(),
            systems: vec![(system, run)],
        }
    }
}

impl Module for Rust {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("t.rust", "1.0.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let fail = |e: String| ModuleError::Failed(e);
        let json =
            |c: &str| serde_json::from_str::<serde_json::Value>(c).map_err(|e| fail(e.to_string()));
        for c in &self.components {
            let d = luna_app::reflect::parse_descriptor(&json(c)?).map_err(|e| fail(e.0))?;
            ctx.registry()
                .register_dynamic(d)
                .map_err(|e| fail(format!("{e:?}")))?;
        }
        for c in &self.channels {
            let d = luna_app::reflect::parse_channel(&json(c)?).map_err(|e| fail(e.0))?;
            ctx.registry()
                .register_channel(d)
                .map_err(|e| fail(format!("{e:?}")))?;
        }
        for (system, run) in &self.systems {
            let desc = luna_app::parse_system(ctx.registry(), system).map_err(fail)?;
            let run = *run;
            ctx.system(desc, move |w, q: &mut QueryState| run(w, q))?;
        }
        Ok(())
    }
}

/// The integrate system's Registry: `rows` rows, spread over `archetypes` archetypes by 1-byte tag
/// components.
fn integrate_registry(app: &mut App, rows: usize, archetypes: usize) {
    let mut tags = Vec::with_capacity(archetypes);
    for k in 0..archetypes {
        let name = format!("t.gate::T{k}");
        let d = json!({ "name": name, "size": 1, "align": 1,
            "fields": [{ "name": "v", "offset": 0, "kind": "u8", "count": 1 }] });
        let d = luna_app::reflect::parse_descriptor(&d).unwrap();
        app.registry.register_dynamic(d).unwrap();
        tags.push(name);
    }
    let vel: Vec<u8> = [1.0f32, 2.0, 3.0]
        .iter()
        .flat_map(|v| v.to_ne_bytes())
        .collect();
    for i in 0..rows {
        let tag = &tags[i % archetypes];
        let parts: [(&str, &[u8]); 3] = [("t.gate::P", &[0; 12]), ("t.gate::V", &vel), (tag, &[0])];
        spawn(app, &parts[..if archetypes > 1 { 3 } else { 2 }]);
    }
}

/// The integrate system's frame time on `backend` over `rows` rows in `archetypes` archetypes.
fn integrate_on(backend: Backend, rows: usize, archetypes: usize) -> f64 {
    let mut app = app();
    with_backend(backend, || {
        script(&mut app, "t.gate", "", INTEGRATE).unwrap()
    });
    integrate_registry(&mut app, rows, archetypes);
    let ms = frame_ms(&mut app, 20);
    assert_eq!(state(&app, "t.gate"), Some(ModuleState::Enabled));
    ms
}

/// The same frame with the system in Rust.
fn integrate_in_rust(rows: usize, archetypes: usize) -> f64 {
    let mut app = App::new();
    let system = json!({ "name": "t.rust.integrate", "terms": [
        { "access": "read", "component": "t.gate::V" },
        { "access": "write", "component": "t.gate::P" }] });
    app.add_module(Rust::new(&[P, V], system, integrate))
        .unwrap();
    integrate_registry(&mut app, rows, archetypes);
    frame_ms(&mut app, 20)
}

/// About 22.2 ms on an Intel Core i5-14490F, the same while other builds run; 25.8 ms when every
/// float store checked for a NaN in JavaScript, which this limit refuses.
#[test]
#[ignore = "timing gate: release build, pinned"]
fn a_100k_row_two_column_system_takes_at_most_25_ms_per_frame_on_quickjs() {
    let median = integrate_on(Backend::QuickJs, 100_000, 1);
    println!("100k rows, two columns, 4096-row chunks on QuickJS-NG: {median:.2} ms per frame");
    assert!(median <= 25.0, "{median:.2} ms per frame");
}

#[test]
#[ignore = "timing gate: release build, pinned"]
#[cfg(feature = "v8")]
fn a_100k_row_two_column_system_takes_at_most_0_5_ms_per_frame_on_v8() {
    let median = integrate_on(Backend::V8, 100_000, 1);
    let rust = integrate_in_rust(100_000, 1);
    println!(
        "100k rows, two columns, 4096-row chunks on V8: {median:.3} ms per frame \
         (Rust {rust:.3} ms, {:.2}x)",
        median / rust
    );
    assert!(median <= 0.5, "{median:.3} ms per frame");
}

#[test]
#[ignore = "timing gate: release build, pinned"]
#[cfg(feature = "v8")]
fn tiny_chunks_on_v8_stay_within_3x_rust() {
    for rows in [10_000, 100_000] {
        let median = integrate_on(Backend::V8, rows, 4096);
        let rust = integrate_in_rust(rows, 4096);
        let ratio = median / rust;
        println!(
            "{rows} rows over 4096 archetypes on V8: {median:.3} ms per frame \
             (Rust {rust:.3} ms, {ratio:.2}x)"
        );
        assert!(ratio <= 3.0, "{rows} rows: {ratio:.2}x Rust");
    }
}

const GET: &str = r#"
import { component, entity, f32, system } from "luna";
const T = component("t.get::T", { x: f32, y: f32, z: f32 });
const R = component("t.get::R", { target: entity, sum: f32 });
export function load() {
  system({ name: "t.get.sum", query: { write: [R] }, reads: [T], run(chunk) {
    const r = chunk.write(R);
    for (let i = 0; i < chunk.len; i++) {
      const t = chunk.get(r.target(i), T);
      r.setSum(i, t.x + t.y + t.z);
    }
  }});
}
"#;

/// The script's `chunk.get` system in Rust: each row reads its target's `T`.
fn sum_targets(w: &mut Registry, q: &mut QueryState) {
    let t = w.component_id_by_name("t.get::T").unwrap();
    let reader: *const Registry = w;
    q.for_each_chunk_raw(w, |c| {
        // SAFETY: the query's one column, `len` rows of `R` (an entity's bits, then an f32).
        let r = unsafe { std::slice::from_raw_parts_mut(c.columns[0] as *mut [u32; 4], c.len) };
        // SAFETY: the system declares reading `T`, which no query term writes.
        let registry = unsafe { &*reader };
        for row in r {
            let bits = u64::from(row[0]) | (u64::from(row[1]) << 32);
            let e = luna_ecs::Entity::from_bits(bits).unwrap();
            let p = registry.get_raw(e, t).unwrap() as *const [f32; 3];
            // SAFETY: the target has a `T`, three f32s.
            let v = unsafe { *p };
            row[2] = (v[0] + v[1] + v[2]).to_bits();
        }
    });
}

/// 100k rows of `R`, each pointing at its own entity with a `T`.
fn get_registry(app: &mut App) {
    let t: Vec<u8> = [1.0f32, 2.0, 3.0]
        .iter()
        .flat_map(|v| v.to_ne_bytes())
        .collect();
    for _ in 0..100_000 {
        let target = spawn(app, &[("t.get::T", &t)]);
        let mut r = target.to_bits().to_ne_bytes().to_vec();
        r.extend([0; 8]);
        spawn(app, &[("t.get::R", &r)]);
    }
}

#[test]
#[ignore = "timing gate: release build, pinned"]
#[cfg(feature = "v8")]
fn a_chunk_get_on_v8_takes_at_most_40_ns() {
    let mut app = app();
    with_backend(Backend::V8, || script(&mut app, "t.get", "", GET).unwrap());
    get_registry(&mut app);
    let median = frame_ms(&mut app, 20);
    assert_eq!(state(&app, "t.get"), Some(ModuleState::Enabled));
    let mut rust = App::new();
    let t = r#"{"name": "t.get::T", "size": 12, "align": 4, "fields": [
      {"name": "x", "offset": 0, "kind": "f32", "count": 1},
      {"name": "y", "offset": 4, "kind": "f32", "count": 1},
      {"name": "z", "offset": 8, "kind": "f32", "count": 1}]}"#;
    let r = r#"{"name": "t.get::R", "size": 16, "align": 8, "fields": [
      {"name": "target", "offset": 0, "kind": "entity", "count": 1},
      {"name": "sum", "offset": 8, "kind": "f32", "count": 1}]}"#;
    let system = json!({ "name": "t.rust.sum", "reads": ["t.get::T"],
        "terms": [{ "access": "write", "component": "t.get::R" }] });
    rust.add_module(Rust::new(&[t, r], system, sum_targets))
        .unwrap();
    get_registry(&mut rust);
    let rust = frame_ms(&mut rust, 20);
    let ratio = median / rust;
    let ns = median * 1e6 / 100_000.0;
    println!(
        "100k chunk.get calls on V8: {median:.3} ms per frame, {ns:.1} ns each (Rust reading the Registry directly {rust:.3} ms, {ratio:.2}x)"
    );
    assert!(ns <= 40.0, "{ns:.1} ns per chunk.get");
}

const H: &str = r#"{"name": "t.ev::H", "size": 4, "align": 4,
  "fields": [{"name": "hp", "offset": 0, "kind": "f32", "count": 1}]}"#;
const S: &str = r#"{"name": "t.ev::S", "size": 16, "align": 8, "fields": [
  {"name": "total", "offset": 0, "kind": "f64", "count": 1},
  {"name": "since", "offset": 8, "kind": "f64", "count": 1}]}"#;
const HIT: &str = r#"{"capacity": 262144, "payload_bytes": 0, "record": {
  "name": "t.ev::Hit", "size": 16, "align": 8, "fields": [
  {"name": "target", "offset": 0, "kind": "entity", "count": 1},
  {"name": "amount", "offset": 8, "kind": "f32", "count": 1}]}}"#;

const EVENTS: &str = r#"
import { channel, component, entity, f32, f64, system } from "luna";
const H = component("t.ev::H", { hp: f32 });
const S = component("t.ev::S", { total: f64, since: f64 });
const Hit = channel("t.ev::Hit", { target: entity, amount: f32 }, { capacity: 262144 });
export function load() {
  system({ name: "t.ev.send", query: { read: [H] }, sends: [Hit], run(chunk) {
    const h = chunk.read(H);
    for (let i = 0; i < chunk.len; i++) {
      const hp = h.hp(i);
      if (hp !== 0) chunk.send(Hit, { target: chunk.entity(i), amount: hp });
    }
  }});
  system({ name: "t.ev.read", after: ["t.ev.send"], query: { write: [S] }, readsEvents: [Hit],
    run(chunk) {
      const s = chunk.write(S), ev = chunk.events(Hit, s.since(0));
      let sum = 0;
      for (let i = 0; i < ev.len; i++) sum += ev.amount(i);
      s.setTotal(0, s.total(0) + sum);
      s.setSince(0, ev.next);
    }});
}
"#;

/// The script's sender in Rust: a `Hit` with the row's `hp` for every entity whose `hp` is not
/// 0.
fn send_hits(w: &mut Registry, q: &mut QueryState) {
    let hit = w.channel_id("t.ev::Hit").unwrap();
    let mut cmds = w.commands();
    q.for_each_chunk_raw(w, |c| {
        // SAFETY: the query's one column, `len` rows of `H` (one f32).
        let h = unsafe { std::slice::from_raw_parts(c.columns[0] as *const f32, c.len) };
        for (e, hp) in c.entities[..c.len].iter().zip(h) {
            if *hp != 0.0 {
                let mut record = [0; 16];
                record[..8].copy_from_slice(&e.to_bits().to_ne_bytes());
                record[8..12].copy_from_slice(&hp.to_ne_bytes());
                cmds.send_event(hit, &record, &[]);
            }
        }
    });
    cmds.apply(w);
}

/// The script's reader in Rust: adds every new `Hit`'s amount to `S.total`, its cursor in
/// `S.since`.
fn read_hits(w: &mut Registry, q: &mut QueryState) {
    let hit = w.channel_id("t.ev::Hit").unwrap();
    let reader: *const Registry = w;
    q.for_each_chunk_raw(w, |c| {
        // SAFETY: the query's one column, `len` rows of `S` (two f64s).
        let s = unsafe { std::slice::from_raw_parts_mut(c.columns[0] as *mut [f64; 2], c.len) };
        // SAFETY: the system declares reading `Hit`'s events, which no query term touches.
        let registry = unsafe { &*reader };
        for s in s {
            let mut cursor = luna_ecs::EventCursor {
                channel: hit,
                next: s[1] as u64,
            };
            let sum: f64 = registry
                .read_events(&mut cursor)
                .unwrap()
                .fold(0.0, |sum, e| {
                    sum + f64::from(f32::from_ne_bytes(e.record[8..12].try_into().unwrap()))
                });
            s[0] += sum;
            s[1] = cursor.next as f64;
        }
    });
}

/// A million entities with `H`, every tenth with hp 1 and the others 0, and one with `S`;
/// returns the one with `S`.
fn events_registry(app: &mut App) -> luna_ecs::Entity {
    for i in 0..1_000_000 {
        let hp = if i % 10 == 0 { 1f32 } else { 0.0 };
        spawn(app, &[("t.ev::H", &hp.to_ne_bytes())]);
    }
    spawn(app, &[("t.ev::S", &[0; 16])])
}

/// `S.total` of `e`.
fn total(app: &App, e: luna_ecs::Entity) -> f64 {
    let b = read(app, e, "t.ev::S").unwrap();
    f64::from_ne_bytes(b[..8].try_into().unwrap())
}

#[test]
#[ignore = "timing gate: release build, pinned"]
#[cfg(feature = "v8")]
fn events_from_a_tenth_of_a_million_entities_on_v8_stay_within_3x_rust() {
    // 3 warm-up frames and 20 timed ones, each sending 100k hits of 1.
    const SENT: f64 = 23.0 * 100_000.0;
    let mut app = app();
    with_backend(Backend::V8, || {
        script(&mut app, "t.ev", "", EVENTS).unwrap()
    });
    let s = events_registry(&mut app);
    let median = frame_ms(&mut app, 20);
    assert_eq!(state(&app, "t.ev"), Some(ModuleState::Enabled));
    assert_eq!(total(&app, s), SENT);
    let mut rust = App::new();
    let mut module = Rust::new(
        &[H, S],
        json!({ "name": "t.rust.send", "sends": ["t.ev::Hit"],
            "terms": [{ "access": "read", "component": "t.ev::H" }] }),
        send_hits,
    );
    module.channels.push(HIT.into());
    module.systems.push((
        json!({ "name": "t.rust.read", "after": ["t.rust.send"], "reads_events": ["t.ev::Hit"],
            "terms": [{ "access": "write", "component": "t.ev::S" }] }),
        read_hits,
    ));
    rust.add_module(module).unwrap();
    let rs = events_registry(&mut rust);
    let rust_ms = frame_ms(&mut rust, 20);
    assert_eq!(total(&rust, rs), SENT);
    let ratio = median / rust_ms;
    println!(
        "100k events from 1M entities on V8: {median:.3} ms per frame \
         (Rust {rust_ms:.3} ms, {ratio:.2}x)"
    );
    assert!(ratio <= 3.0, "{ratio:.2}x Rust");
}

luna_ecs::component! {
    #[derive(Default)]
    pub struct Number { pub value: f32 }
}

/// Provides `t.math.v1` with the one `chunk` entry `double`.
struct Math;

impl Module for Math {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("t.math", "1.0.0").provides_api("t.math.v1", 0)
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let layout = r#"{"name": "Number", "size": 4, "align": 4,
            "fields": [{"name": "value", "offset": 0, "kind": "f32", "count": 1}]}"#;
        let table = format!(
            r#"{{"api": {{"name": "t.math.v1", "minor": 0}}, "functions": [
                {{"name": "double", "since": 0, "thread": "chunk", "input": {layout}, "output": {layout}}}]}}"#
        );
        ctx.provide_api(&table, |call| {
            let Ok(n) = call.input::<Number>() else {
                return luna_abi::status::INVALID;
            };
            call.output(&Number {
                value: n.value * 2.0,
            })
        })
    }
}

/// One API call from a script chunk on `backend`, in microseconds.
fn api_call_us(backend: Backend) -> f64 {
    const ROWS: usize = 10_000;
    let mut app = app();
    app.add_module(Math).unwrap();
    with_backend(backend, || {
        script(
            &mut app,
            "t.calls",
            "uses.apis = [{name = \"t.math.v1\", minor = 0}]\n",
            r#"
            import { api, component, f32, system } from "luna";
            const N = component("t.calls::N", { value: f32 });
            export function load() {
              const math = api.use("t.math.v1");
              system({ name: "t.calls.double", query: { write: [N] }, run(chunk) {
                const n = chunk.write(N);
                for (let i = 0; i < chunk.len; i++) n.setValue(i, math.double({ value: n.value(i) }).value);
              }});
            }
            "#,
        )
        .unwrap()
    });
    for _ in 0..ROWS {
        spawn(&mut app, &[("t.calls::N", &1f32.to_ne_bytes())]);
    }
    let us = frame_ms(&mut app, 20) * 1e3 / ROWS as f64;
    assert_eq!(state(&app, "t.calls"), Some(ModuleState::Enabled));
    us
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn a_script_api_call_from_a_chunk_takes_at_most_2_us_on_quickjs() {
    let median = api_call_us(Backend::QuickJs);
    println!("one API call from a script chunk on QuickJS-NG: {median:.3} µs");
    assert!(median <= 2.0, "{median:.3} µs per call");
}

#[test]
#[ignore = "timing gate: release build, pinned"]
#[cfg(feature = "v8")]
fn a_script_api_call_from_a_chunk_takes_at_most_1_us_on_v8() {
    let median = api_call_us(Backend::V8);
    println!("one API call from a script chunk on V8: {median:.3} µs");
    assert!(median <= 1.0, "{median:.3} µs per call");
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn transforming_the_turret_script_takes_at_most_0_2_ms() {
    let src = include_str!("../../../research/scripting-bench/scripts/turret.ts");
    for _ in 0..50 {
        luna_script::transform("turret.ts", src).unwrap();
    }
    let mut times: Vec<f64> = (0..500)
        .map(|_| {
            let t = Instant::now();
            luna_script::transform("turret.ts", src).unwrap();
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    let size = src.len();
    println!("turret.ts ({size} bytes) to JavaScript with a source map: {median:.4} ms");
    assert!(median <= 0.2, "{median:.4} ms");
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn an_eval_of_return_1_takes_at_most_5_ms_end_to_end() {
    let mut app = eval_app();
    let run = |app: &mut luna_app::App| {
        let t = Instant::now();
        let r = app.invoke("script.eval", serde_json::json!({ "code": "return 1" }));
        assert_eq!(r.unwrap()["value"], 1);
        t.elapsed().as_secs_f64() * 1e3
    };
    for _ in 0..5 {
        run(&mut app);
    }
    let mut times: Vec<f64> = (0..50).map(|_| run(&mut app)).collect();
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    println!("script.eval of `return 1`, invoke to result: {median:.3} ms");
    assert!(median <= 5.0, "{median:.3} ms");
}

/// Milliseconds for `reps` passes of `luna.math.sin`, or of the engine's `Math.sin`, over the
/// 100,000 inputs of the math fixture, median of 9 after 2 warm-up runs.
fn sin_ms(app: &mut App, engine: bool, reps: u32) -> f64 {
    let args = json!({ "op": "sin", "engine": engine, "reps": reps });
    let mut run = || {
        let t = Instant::now();
        app.invoke("mathbits.time", args.clone()).unwrap();
        t.elapsed().as_secs_f64() * 1e3
    };
    run();
    run();
    let mut times: Vec<f64> = (0..9).map(|_| run()).collect();
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

#[test]
#[ignore = "timing gate: release build, pinned"]
#[cfg(feature = "v8")]
fn luna_math_sin_on_v8_stays_within_3x_the_engines_math_sin() {
    let mut app = with_backend(Backend::V8, || {
        let mut app = app();
        luna_script::load(&mut app, "tests/fixtures/mathbits/mathbits.luna").unwrap();
        app
    });
    let luna = sin_ms(&mut app, false, 20);
    let engine = sin_ms(&mut app, true, 20);
    let each = |ms: f64| ms * 1e6 / 2e6;
    println!(
        "2M sin on V8: luna.math {luna:.2} ms ({:.1} ns each), Math.sin {engine:.2} ms ({:.1} ns \
         each), {:.2}x",
        each(luna),
        each(engine),
        luna / engine
    );
    assert!(luna <= 3.0 * engine, "{luna:.2} ms against {engine:.2} ms");
}

/// Runs `f` on a pool of `threads` threads.
fn on_threads<R: Send>(threads: usize, f: impl FnOnce() -> R + Send) -> R {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    pool.install(f)
}

/// Runs 50 frames on V8 first: each replica's JIT warms up on its own share of the chunks, a
/// twelfth of what one context gets.
fn warm(app: &mut App, backend: Backend) {
    if backend == Backend::V8 {
        for _ in 0..50 {
            app.update();
        }
    }
}

/// The integrate system with `parallel` on: its frame time on `backend` over `rows` rows with
/// `threads` threads.
fn parallel_integrate_on(backend: Backend, threads: usize, rows: usize) -> f64 {
    on_threads(threads, || {
        let mut app = app();
        let js = INTEGRATE.replace("query:", "parallel: true, query:");
        with_backend(backend, || script(&mut app, "t.gate", "", &js).unwrap());
        integrate_registry(&mut app, rows, 1);
        warm(&mut app, backend);
        let ms = frame_ms(&mut app, 10);
        assert_eq!(state(&app, "t.gate"), Some(ModuleState::Enabled));
        ms
    })
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn a_1m_row_parallel_system_on_8_threads_is_at_least_4x_faster_than_on_1_on_quickjs() {
    let one = parallel_integrate_on(Backend::QuickJs, 1, 1_000_000);
    let eight = parallel_integrate_on(Backend::QuickJs, 8, 1_000_000);
    let twelve = parallel_integrate_on(Backend::QuickJs, 12, 1_000_000);
    let speedup = one / eight;
    println!(
        "1M rows, parallel, on QuickJS-NG: {one:.2} ms on 1 thread, {eight:.2} ms on 8 \
         ({speedup:.2}x), {twelve:.2} ms on 12"
    );
    assert!(speedup >= 4.0, "{speedup:.2}x");
}

#[test]
#[ignore = "timing gate: release build, pinned"]
#[cfg(feature = "v8")]
fn a_1m_row_parallel_system_on_v8_replicas() {
    let one = parallel_integrate_on(Backend::V8, 1, 1_000_000);
    let twelve = parallel_integrate_on(Backend::V8, 12, 1_000_000);
    let rust = on_threads(12, || {
        let mut app = App::new();
        let system = json!({ "name": "t.rust.integrate", "parallel": true, "terms": [
            { "access": "read", "component": "t.gate::V" },
            { "access": "write", "component": "t.gate::P" }] });
        app.add_module(Rust::new(&[P, V], system, integrate_par))
            .unwrap();
        integrate_registry(&mut app, 1_000_000, 1);
        frame_ms(&mut app, 10)
    });
    println!(
        "1M rows, parallel, on V8: {one:.3} ms on 1 thread, {twelve:.3} ms on 12 ({:.2}x; \
         Rust on 12 threads {rust:.3} ms, {:.2}x)",
        one / twelve,
        twelve / rust
    );
}

/// The large-scale study's frame of eight systems (steer, flock, move, bounds, cull, regen,
/// cooldown, count) as a script module; every system but the counting one is parallel.
const FRAME: &str = r#"
import { component, entity, f32, singleton, system, u32 } from "luna";
const DT = Math.fround(1 / 60);
const STEER = Math.fround(2 * DT), COHESION = Math.fround(0.5 * DT), BOUND = 120, VIEW_R2 = 3600;
const Pos = component("t.frame::Pos", { x: f32, y: f32, z: f32 });
const Vel = component("t.frame::Vel", { x: f32, y: f32, z: f32 });
const Health = component("t.frame::Health", { hp: f32, max: f32, regen: f32 });
const Cooldown = component("t.frame::Cooldown", { t: f32, period: f32 });
const Target = component("t.frame::Target", { e: entity });
const Flags = component("t.frame::Flags", { visible: u32, spare: u32 });
const Anchors = component("t.frame::Anchors", { a0: entity, a1: entity, a2: entity,
  a3: entity, a4: entity, a5: entity, a6: entity, a7: entity });
let counted = 0;
export function load() {
  const anchors = singleton("t.frame.anchors");
  system({ name: "t.frame.steer", parallel: true, query: { read: [Target, Pos], write: [Vel] },
    run(chunk) {
      const t = chunk.read(Target), p = chunk.read(Pos), v = chunk.write(Vel);
      for (let i = 0; i < chunk.len; i++) {
        const o = chunk.get(t.e(i), Pos);
        if (o === undefined) continue;
        const dx = o.x - p.x(i), dy = o.y - p.y(i), dz = o.z - p.z(i);
        const s = STEER / Math.sqrt(dx * dx + dy * dy + dz * dz + 1);
        v.setX(i, v.x(i) + dx * s);
        v.setY(i, v.y(i) + dy * s);
        v.setZ(i, v.z(i) + dz * s);
      }
    }});
  system({ name: "t.frame.flock", after: ["t.frame.steer"], parallel: true,
    query: { read: [Pos], write: [Vel] }, reads: [Anchors], run(chunk) {
      const a = chunk.get(anchors, Anchors), ax = new Float32Array(24);
      const ids = [a.a0, a.a1, a.a2, a.a3, a.a4, a.a5, a.a6, a.a7];
      for (let k = 0; k < 8; k++) {
        const q = chunk.get(ids[k], Pos);
        ax[3 * k] = q.x; ax[3 * k + 1] = q.y; ax[3 * k + 2] = q.z;
      }
      const p = chunk.read(Pos), v = chunk.write(Vel);
      for (let i = 0; i < chunk.len; i++) {
        const x = p.x(i), y = p.y(i), z = p.z(i);
        let best = Infinity, bi = 0;
        for (let k = 0; k < 8; k++) {
          const dx = ax[3 * k] - x, dy = ax[3 * k + 1] - y, dz = ax[3 * k + 2] - z;
          const d2 = dx * dx + dy * dy + dz * dz;
          if (d2 < best) { best = d2; bi = k; }
        }
        v.setX(i, v.x(i) + (ax[3 * bi] - x) * COHESION);
        v.setY(i, v.y(i) + (ax[3 * bi + 1] - y) * COHESION);
        v.setZ(i, v.z(i) + (ax[3 * bi + 2] - z) * COHESION);
      }
    }});
  system({ name: "t.frame.move", after: ["t.frame.flock"], parallel: true,
    query: { read: [Vel], write: [Pos] }, run(chunk) {
      const p = chunk.write(Pos), v = chunk.read(Vel);
      for (let i = 0; i < chunk.len; i++) {
        p.setX(i, p.x(i) + v.x(i) * DT);
        p.setY(i, p.y(i) + v.y(i) * DT);
        p.setZ(i, p.z(i) + v.z(i) * DT);
      }
    }});
  system({ name: "t.frame.bounds", after: ["t.frame.move"], parallel: true,
    query: { write: [Pos, Vel] }, run(chunk) {
      const p = chunk.write(Pos), v = chunk.write(Vel);
      for (let i = 0; i < chunk.len; i++) {
        const x = p.x(i), y = p.y(i), z = p.z(i);
        if (x > BOUND) { p.setX(i, BOUND); v.setX(i, -v.x(i)); }
        else if (x < -BOUND) { p.setX(i, -BOUND); v.setX(i, -v.x(i)); }
        if (y > BOUND) { p.setY(i, BOUND); v.setY(i, -v.y(i)); }
        else if (y < -BOUND) { p.setY(i, -BOUND); v.setY(i, -v.y(i)); }
        if (z > BOUND) { p.setZ(i, BOUND); v.setZ(i, -v.z(i)); }
        else if (z < -BOUND) { p.setZ(i, -BOUND); v.setZ(i, -v.z(i)); }
      }
    }});
  system({ name: "t.frame.cull", after: ["t.frame.bounds"], parallel: true,
    query: { read: [Pos], write: [Flags] }, run(chunk) {
      const p = chunk.read(Pos), f = chunk.write(Flags);
      for (let i = 0; i < chunk.len; i++) {
        const x = p.x(i), y = p.y(i), z = p.z(i);
        f.setVisible(i, x * x + y * y + z * z < VIEW_R2 ? 1 : 0);
      }
    }});
  system({ name: "t.frame.regen", parallel: true, query: { write: [Health] }, run(chunk) {
    const h = chunk.write(Health);
    for (let i = 0; i < chunk.len; i++) {
      const hp = h.hp(i) + h.regen(i) * DT, max = h.max(i);
      h.setHp(i, hp < 0 ? 0 : hp > max ? max : hp);
    }
  }});
  system({ name: "t.frame.cooldown", parallel: true, query: { write: [Cooldown] }, run(chunk) {
    const c = chunk.write(Cooldown);
    for (let i = 0; i < chunk.len; i++) {
      let t = c.t(i) - DT;
      if (t <= 0) t += c.period(i);
      c.setT(i, t);
    }
  }});
  system({ name: "t.frame.count", after: ["t.frame.cull", "t.frame.regen"],
    query: { read: [Health, Flags] }, run(chunk) {
      const h = chunk.read(Health), f = chunk.read(Flags);
      let k = 0;
      for (let i = 0; i < chunk.len; i++) {
        if (f.visible(i) !== 0 && h.hp(i) < 0.5 * h.max(i)) k++;
      }
      counted += k;
    }});
}
"#;

/// The study's frame Registry: `n` entities with `Pos`, `Vel`, `Health`, `Cooldown` and `Flags`,
/// every tenth also with a `Target` (another entity), initial values from a hash of the index;
/// the first eight are the flock's anchors.
fn frame_registry(app: &mut App, n: u32) {
    let hash = |i: u32, k: u32| {
        let mut h = i.wrapping_mul(0x9E37_79B9) ^ k.wrapping_mul(0x85EB_CA6B);
        h ^= h >> 15;
        h = h.wrapping_mul(0x2C1B_3C6D);
        (h ^ (h >> 12)) as f32 / u32::MAX as f32
    };
    let f32s = |v: &[f32]| v.iter().flat_map(|x| x.to_ne_bytes()).collect::<Vec<u8>>();
    let mut ids = Vec::with_capacity(n as usize);
    for i in 0..n {
        let r = |k| hash(i, k);
        let pos = f32s(&[
            r(0) * 200.0 - 100.0,
            r(1) * 200.0 - 100.0,
            r(2) * 200.0 - 100.0,
        ]);
        let vel = f32s(&[r(3) * 2.0 - 1.0, r(4) * 2.0 - 1.0, r(5) * 2.0 - 1.0]);
        let health = f32s(&[r(6) * 100.0, 100.0, r(7) * 4.0 - 1.0]);
        let cooldown = f32s(&[r(8), 0.5 + r(9)]);
        let mut parts: Vec<(&str, Vec<u8>)> = vec![
            ("t.frame::Pos", pos),
            ("t.frame::Vel", vel),
            ("t.frame::Health", health),
            ("t.frame::Cooldown", cooldown),
            ("t.frame::Flags", vec![0; 8]),
        ];
        if i % 10 == 0 && i > 0 {
            let target: luna_ecs::Entity = ids[(r(10) * i as f32) as usize % ids.len()];
            parts.push(("t.frame::Target", target.to_bits().to_ne_bytes().to_vec()));
        }
        let parts: Vec<(&str, &[u8])> = parts.iter().map(|(c, b)| (*c, &b[..])).collect();
        ids.push(spawn(app, &parts));
    }
    let anchors: Vec<u8> = ids[..8]
        .iter()
        .flat_map(|e| e.to_bits().to_ne_bytes())
        .collect();
    let e = app.registry.find_singleton("t.frame.anchors").unwrap();
    let c = id(app, "t.frame::Anchors");
    app.registry.insert_raw(e, &[(c, &anchors)]).unwrap();
}

/// The frame of eight systems over 1M entities on `backend` with `threads` threads.
fn frame_on(backend: Backend, threads: usize, frames: usize) -> f64 {
    on_threads(threads, || {
        let mut app = app();
        with_backend(backend, || script(&mut app, "t.frame", "", FRAME).unwrap());
        frame_registry(&mut app, 1_000_000);
        warm(&mut app, backend);
        let ms = frame_ms(&mut app, frames);
        assert_eq!(state(&app, "t.frame"), Some(ModuleState::Enabled));
        ms
    })
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn the_large_scale_frame_of_eight_systems_at_1m_entities_on_12_threads() {
    let quickjs = frame_on(Backend::QuickJs, 12, 5);
    println!(
        "8 systems over 1M entities on 12 threads: QuickJS-NG {quickjs:.1} ms per frame \
         (the study's quickjs-par 249 ms, rust-par 3.58 ms)"
    );
    #[cfg(feature = "v8")]
    {
        let v8 = frame_on(Backend::V8, 12, 20);
        println!(
            "8 systems over 1M entities on 12 threads: V8 {v8:.2} ms per frame \
             (the study's v8-par 9.34 ms, rust-par 3.58 ms)"
        );
    }
}

/// Module `name`'s library, `main.js` its only file, built in this build's profile.
fn compiled_library(name: &str, js: &str) -> std::path::PathBuf {
    let module = luna_tsc::Module {
        name: name.into(),
        files: vec![("main.js".into(), js.into())],
        contracts: Vec::new(),
        provides: Vec::new(),
    };
    let manifest = format!("[module {name}]\nversion = \"0.1.0\"\n");
    let built = luna_tsc::testing::build(&module, &manifest).unwrap();
    for e in &built.output.report.functions {
        let load = e.key.ends_with("#load");
        assert_eq!(e.form == luna_tsc::Form::Compiled, !load, "{e:?}");
    }
    built.library
}

/// An App with script module `name` (`main.js` is `js`), from `library` when given.
fn script_app(name: &str, js: &str, library: Option<&std::path::Path>) -> App {
    let mut app = app();
    if let Some(l) = library {
        luna_script::add_library(&mut app, name, luna_script::Library::File(l.to_path_buf()));
    }
    with_backend(Backend::QuickJs, || script(&mut app, name, "", js).unwrap());
    app
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn a_compiled_100k_row_two_column_system_takes_at_most_twice_rust_and_0_3_ms() {
    let library = compiled_library("t.gate", INTEGRATE);
    let mut app = script_app("t.gate", INTEGRATE, Some(&library));
    integrate_registry(&mut app, 100_000, 1);
    let calls = luna_script::testing::compiled_calls();
    let compiled = frame_ms(&mut app, 50);
    assert!(
        luna_script::testing::compiled_calls() > calls,
        "the system ran interpreted"
    );
    assert_eq!(state(&app, "t.gate"), Some(ModuleState::Enabled));
    let rust = integrate_in_rust(100_000, 1);
    println!(
        "100k rows, two columns: compiled {compiled:.3} ms per frame, Rust {rust:.3} ms ({:.2}x)",
        compiled / rust
    );
    assert!(
        compiled <= 2.0 * rust,
        "{compiled:.3} ms, Rust {rust:.3} ms"
    );
    assert!(compiled <= 0.3, "{compiled:.3} ms per frame");
}

/// The counter's `scale` system (`examples/demo/assets/modules/counter/counter.ts`) in the update
/// stage, alone.
const SCALE: &str = r#"
import { component, singleton, system, u32 } from "luna";
const Counter = component("example.counter_js::Counter", { value: u32 });
const Scaled = component("example.counter_js::Scaled", { value: u32 });
const Gain = component("example.counter_js::Gain", { value: u32 }, { default: { value: 1 } });
export function load() {
  const input = singleton("example.counter_js");
  system({
    name: "example.counter_js.scale",
    query: { read: [Counter], writeMarked: [Scaled] },
    reads: [Gain],
    run(chunk) {
      const gain = chunk.get(input, Gain)?.value ?? 1;
      const c = chunk.read(Counter), s = chunk.write(Scaled);
      for (let i = 0; i < chunk.len; i++) {
        const v = c.value(i) * gain;
        if (v > 0xffffffff) throw new RangeError(`counter ${chunk.entity(i)} times ${gain} overflows u32`);
        if (s.value(i) !== v) s.setValue(i, v);
      }
    },
  });
}
"#;

/// The frame time of `scale` over 100k counters, from `library` when given: every row read,
/// multiplied and compared each frame (scaled and marked in the first).
fn scale_ms(library: Option<&std::path::Path>) -> f64 {
    let mut app = script_app("example.counter_js", SCALE, library);
    for k in 0..100_000u32 {
        let v = k.to_ne_bytes();
        spawn(
            &mut app,
            &[
                ("example.counter_js::Counter", &v),
                ("example.counter_js::Scaled", &[0; 4]),
            ],
        );
    }
    let ms = frame_ms(&mut app, 20);
    assert_eq!(
        state(&app, "example.counter_js"),
        Some(ModuleState::Enabled)
    );
    ms
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn the_counters_scale_over_100k_counters_runs_at_least_20x_faster_compiled_than_on_quickjs() {
    let library = compiled_library("example.counter_js", SCALE);
    let compiled = scale_ms(Some(&library));
    let interpreted = scale_ms(None);
    println!(
        "counter's scale over 100k counters: compiled {compiled:.3} ms per frame, QuickJS-NG \
         {interpreted:.2} ms ({:.0}x)",
        interpreted / compiled
    );
    assert!(
        interpreted >= 20.0 * compiled,
        "compiled {compiled:.3} ms, QuickJS-NG {interpreted:.2} ms"
    );
}

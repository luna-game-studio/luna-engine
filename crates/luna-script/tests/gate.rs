//! Timing gates, run in release and pinned:
//! `taskset -c 0-11 cargo test --release -p luna-script --test gate -- --ignored --nocapture`,
//! and with `--features v8` for the V8 gates.
//!
//! The system gate adds three f32 velocity fields times `dt` to three position fields per row:
//! nine view accessor calls per row. QuickJS-NG interprets each call (about 25 ns), so the pass
//! takes about 2.5 times a loop over bare typed arrays; V8 inlines them.
//!
//! The API call gate times a chunk whose every row calls a Rust module's `chunk` entry through
//! the wrapper `api.use` made: the input record written, the host call and the output read.
//!
//! The V8 comparisons time a frame of a script system against the same system written in Rust
//! over the same World: one where the rows are spread over 4,096 archetypes (chunks of about 24
//! rows), and one that reads another entity's component per row with `chunk.get`.
//!
//! The eval gate times `script.eval` of `return 1` through `App::invoke`: a fresh context with
//! the runtime, the code transformed, run and its result parsed.

#![cfg_attr(not(feature = "v8"), allow(dead_code))]

mod common;

use std::time::Instant;

use common::*;
use luna_app::{App, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState};
use luna_ecs::{QueryState, World};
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

/// The script's integrate system in Rust: `P += V * dt` over the query's chunks.
fn integrate(w: &mut World, q: &mut QueryState) {
    q.for_each_chunk_raw(w, |c| {
        // SAFETY: the query's columns, `len` rows each: V read, then P written, three f32s.
        let v = unsafe { std::slice::from_raw_parts(c.columns[0] as *const [f32; 3], c.len) };
        let p = unsafe { std::slice::from_raw_parts_mut(c.columns[1] as *mut [f32; 3], c.len) };
        for (p, v) in p.iter_mut().zip(v) {
            for k in 0..3 {
                p[k] += v[k] * 0.016;
            }
        }
    });
}

/// A static module that registers components and channels from their descriptors and systems
/// declared as a script declares them, each running its function: the Rust side of a
/// comparison.
struct Rust {
    components: Vec<String>,
    channels: Vec<String>,
    systems: Vec<(serde_json::Value, fn(&mut World, &mut QueryState))>,
}

impl Rust {
    fn new(
        components: &[&str],
        system: serde_json::Value,
        run: fn(&mut World, &mut QueryState),
    ) -> Self {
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
            ctx.world()
                .register_dynamic(d)
                .map_err(|e| fail(format!("{e:?}")))?;
        }
        for c in &self.channels {
            let d = luna_app::reflect::parse_channel(&json(c)?).map_err(|e| fail(e.0))?;
            ctx.world()
                .register_channel(d)
                .map_err(|e| fail(format!("{e:?}")))?;
        }
        for (system, run) in &self.systems {
            let desc = luna_app::parse_system(ctx.world(), system).map_err(fail)?;
            let run = *run;
            ctx.system(desc, move |w, q: &mut QueryState| run(w, q))?;
        }
        Ok(())
    }
}

/// The integrate system's World: `rows` rows, spread over `archetypes` archetypes by 1-byte tag
/// components.
fn integrate_world(app: &mut App, rows: usize, archetypes: usize) {
    let mut tags = Vec::with_capacity(archetypes);
    for k in 0..archetypes {
        let name = format!("t.gate::T{k}");
        let d = json!({ "name": name, "size": 1, "align": 1,
            "fields": [{ "name": "v", "offset": 0, "kind": "u8", "count": 1 }] });
        let d = luna_app::reflect::parse_descriptor(&d).unwrap();
        app.world.register_dynamic(d).unwrap();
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
    integrate_world(&mut app, rows, archetypes);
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
    integrate_world(&mut app, rows, archetypes);
    frame_ms(&mut app, 20)
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn a_100k_row_two_column_system_takes_at_most_20_ms_per_frame_on_quickjs() {
    let median = integrate_on(Backend::QuickJs, 100_000, 1);
    println!("100k rows, two columns, 4096-row chunks on QuickJS-NG: {median:.2} ms per frame");
    assert!(median <= 20.0, "{median:.2} ms per frame");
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
fn sum_targets(w: &mut World, q: &mut QueryState) {
    let t = w.component_id_by_name("t.get::T").unwrap();
    let reader: *const World = w;
    q.for_each_chunk_raw(w, |c| {
        // SAFETY: the query's one column, `len` rows of `R` (an entity's bits, then an f32).
        let r = unsafe { std::slice::from_raw_parts_mut(c.columns[0] as *mut [u32; 4], c.len) };
        // SAFETY: the system declares reading `T`, which no query term writes.
        let world = unsafe { &*reader };
        for row in r {
            let bits = u64::from(row[0]) | (u64::from(row[1]) << 32);
            let e = luna_ecs::Entity::from_bits(bits).unwrap();
            let p = world.get_raw(e, t).unwrap() as *const [f32; 3];
            // SAFETY: the target has a `T`, three f32s.
            let v = unsafe { *p };
            row[2] = (v[0] + v[1] + v[2]).to_bits();
        }
    });
}

/// 100k rows of `R`, each pointing at its own entity with a `T`.
fn get_world(app: &mut App) {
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
    get_world(&mut app);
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
    get_world(&mut rust);
    let rust = frame_ms(&mut rust, 20);
    let ratio = median / rust;
    let ns = median * 1e6 / 100_000.0;
    println!(
        "100k chunk.get calls on V8: {median:.3} ms per frame, {ns:.1} ns each (Rust reading the World directly {rust:.3} ms, {ratio:.2}x)"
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
fn send_hits(w: &mut World, q: &mut QueryState) {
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
fn read_hits(w: &mut World, q: &mut QueryState) {
    let hit = w.channel_id("t.ev::Hit").unwrap();
    let reader: *const World = w;
    q.for_each_chunk_raw(w, |c| {
        // SAFETY: the query's one column, `len` rows of `S` (two f64s).
        let s = unsafe { std::slice::from_raw_parts_mut(c.columns[0] as *mut [f64; 2], c.len) };
        // SAFETY: the system declares reading `Hit`'s events, which no query term touches.
        let world = unsafe { &*reader };
        for s in s {
            let mut cursor = luna_ecs::EventCursor {
                channel: hit,
                next: s[1] as u64,
            };
            let sum: f64 = world.read_events(&mut cursor).unwrap().fold(0.0, |sum, e| {
                sum + f64::from(f32::from_ne_bytes(e.record[8..12].try_into().unwrap()))
            });
            s[0] += sum;
            s[1] = cursor.next as f64;
        }
    });
}

/// A million entities with `H`, every tenth with hp 1 and the others 0, and one with `S`;
/// returns the one with `S`.
fn events_world(app: &mut App) -> luna_ecs::Entity {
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
    let s = events_world(&mut app);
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
    let rs = events_world(&mut rust);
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
            "[uses]\napis = [{ name = \"t.math.v1\", minor = 0 }]\n",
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

#[test]
#[ignore = "probe"]
#[cfg(feature = "v8")]
fn zz_probe_events() {
    let variants = [
        ("loop", "if (hp !== 0) n += hp;", false),
        ("loop+entity", "if (hp !== 0) n += chunk.entity(i);", false),
        ("send-empty", "if (hp !== 0) chunk.send(Hit, {});", false),
        ("send-amount", "if (hp !== 0) chunk.send(Hit, { amount: hp });", false),
        ("send-full", "if (hp !== 0) chunk.send(Hit, { target: chunk.entity(i), amount: hp });", false),
        ("send-full+read", "if (hp !== 0) chunk.send(Hit, { target: chunk.entity(i), amount: hp });", true),
        ("send-full+events-only", "if (hp !== 0) chunk.send(Hit, { target: chunk.entity(i), amount: hp });//EVONLY", true),
    ];
    for (name, body, reader) in variants {
        let reader = if reader {
            r#"system({ name: "t.ev.read", after: ["t.ev.send"], query: { write: [S] }, readsEvents: [Hit],
    run(chunk) {
      const s = chunk.write(S), ev = chunk.events(Hit, s.since(0));
      let sum = 0;
      for (let i = 0; i < ev.len; i++) sum += ev.amount(i);
      s.setTotal(0, s.total(0) + sum);
      s.setSince(0, ev.next);
    }});"#
        } else {
            ""
        };
        let reader = if body.contains("EVONLY") {
            reader.replace(
                "for (let i = 0; i < ev.len; i++) sum += ev.amount(i);",
                "sum = ev.len;",
            )
        } else {
            reader.to_string()
        };
        let js = format!(
            r#"
import {{ channel, component, entity, f32, f64, system }} from "luna";
const H = component("t.ev::H", {{ hp: f32 }});
const S = component("t.ev::S", {{ total: f64, since: f64 }});
const Hit = channel("t.ev::Hit", {{ target: entity, amount: f32 }}, {{ capacity: 262144 }});
let n = 0;
export function load() {{
  system({{ name: "t.ev.send", query: {{ read: [H] }}, sends: [Hit], run(chunk) {{
    const h = chunk.read(H);
    for (let i = 0; i < chunk.len; i++) {{
      const hp = h.hp(i);
      {body}
    }}
  }}}});
  {reader}
}}
"#
        );
        let mut app = app();
        with_backend(Backend::V8, || script(&mut app, "t.ev", "", &js).unwrap());
        events_world(&mut app);
        let ms = frame_ms(&mut app, 20);
        assert_eq!(state(&app, "t.ev"), Some(ModuleState::Enabled));
        println!("probe {name}: {ms:.3} ms");
    }
    let mut rust = App::new();
    let mut module = Rust::new(
        &[H, S],
        json!({ "name": "t.rust.send", "sends": ["t.ev::Hit"],
            "terms": [{ "access": "read", "component": "t.ev::H" }] }),
        send_hits,
    );
    module.channels.push(HIT.into());
    rust.add_module(module).unwrap();
    events_world(&mut rust);
    println!("probe rust send only: {:.3} ms", frame_ms(&mut rust, 20));
    let mut rust = App::new();
    let module = Rust::new(
        &[H, S],
        json!({ "name": "t.rust.send", "terms": [{ "access": "read", "component": "t.ev::H" }] }),
        |w, q| {
            let mut n = 0.0;
            q.for_each_chunk_raw(w, |c| {
                // SAFETY: as in `send_hits`.
                let h = unsafe { std::slice::from_raw_parts(c.columns[0] as *const f32, c.len) };
                for hp in h {
                    if *hp != 0.0 {
                        n += f64::from(*hp);
                    }
                }
            });
            std::hint::black_box(n);
        },
    );
    rust.add_module(module).unwrap();
    events_world(&mut rust);
    println!("probe rust loop only: {:.3} ms", frame_ms(&mut rust, 20));
}

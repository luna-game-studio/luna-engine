//! Timing gates, run in release and pinned:
//! `taskset -c 0-11 cargo test --release -p luna-script --test gate -- --ignored --nocapture`.
//!
//! The system gate adds three f32 velocity fields times `dt` to three position fields per row:
//! nine view accessor calls per row in the source, which the transform turns into indexing of
//! the columns, so the engine interprets no call per row.
//!
//! The API call gate times a chunk whose every row calls a Rust module's `chunk` entry through
//! the wrapper `api.use` made: the input record written, the host call and the output read.
//!
//! The eval gate times `script.eval` of `return 1` through `App::invoke`: a fresh context with
//! the runtime, the code transformed, run and its result parsed.
//!
//! The compiled gates build the system gate's module and the counter's `scale` system with
//! `luna_tsc::testing::build` (in release, as the test binary is) and time them from their
//! libraries: the system against the same system in Rust in the same run, `scale` against
//! itself on luna-js.
//!
//! The typed tier's gates (feature `jit`) time the same two systems from the code the typed
//! tier generates at load against their libraries in the same run, and how long that code
//! takes to generate per function of the example modules (a function with an entry wrapper is
//! two generated functions). The save gate writes the test counter's file with one function
//! edited and runs frames until the code of that function and its callers is linked.
//!
//! The parallel gates run the system gate's system with `parallel` on over 1M rows on pools
//! of 1, 8 and 12 threads (one replica per thread), and the large-scale study's frame of eight
//! systems over 1M entities on 12 threads; run them one at a time (`--test-threads=1`).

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

/// The Rust body of a system.
type Run = fn(&mut Registry, &mut QueryState);

/// A static module that registers components from their descriptors and a system declared as
/// a script declares it, running its function: the Rust side of a comparison.
struct Rust {
    components: Vec<String>,
    system: (serde_json::Value, Run),
}

impl Rust {
    fn new(components: &[&str], system: serde_json::Value, run: Run) -> Self {
        Rust {
            components: components.iter().map(|c| c.to_string()).collect(),
            system: (system, run),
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
        let (system, run) = &self.system;
        let desc = luna_app::parse_system(ctx.registry(), system).map_err(fail)?;
        let run = *run;
        ctx.system(desc, move |w, q: &mut QueryState| run(w, q))?;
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

/// 108 ms on an Intel Core i5-14490F before luna-js had inline caches and fast paths; QuickJS-NG
/// took 22.2 ms.
#[test]
#[ignore = "timing gate: release build, pinned"]
fn a_100k_row_two_column_system_takes_at_most_10_ms_per_frame_on_luna_js() {
    let median = integrate_on(Backend::Luna, 100_000, 1);
    println!("100k rows, two columns, 4096-row chunks on luna-js: {median:.2} ms per frame");
    // Intel Core i5-14490F.
    assert!(median <= 10.0, "{median:.2} ms per frame");
}

/// The system gate's frames with the host timing each call into the module for `script.list`'s
/// `interpreted_ms` and without, in turn: 15 medians of 9 frames each way.
#[test]
#[ignore = "timing gate: release build, pinned"]
fn measuring_interpreted_time_adds_at_most_1_percent_to_the_gate_system() {
    use luna_script::testing::without_interpreted_timing;
    let mut app = app();
    with_backend(Backend::Luna, || {
        script(&mut app, "t.gate", "", INTEGRATE).unwrap()
    });
    integrate_registry(&mut app, 100_000, 1);
    let (mut timed, mut untimed) = (Vec::new(), Vec::new());
    for _ in 0..15 {
        timed.push(frame_ms(&mut app, 9));
        untimed.push(without_interpreted_timing(|| frame_ms(&mut app, 9)));
    }
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let (timed, untimed) = (median(timed), median(untimed));
    println!("the system gate's frame: {timed:.3} ms timed, {untimed:.3} ms not");
    // Intel Core i5-14490F.
    assert!(
        timed <= 1.01 * untimed,
        "{timed:.3} ms against {untimed:.3} ms"
    );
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
fn a_script_api_call_from_a_chunk_takes_at_most_0_74_us_on_luna_js() {
    let median = api_call_us(Backend::Luna);
    println!("one API call from a script chunk on luna-js: {median:.3} µs");
    // Intel Core i5-14490F.
    assert!(median <= 0.74, "{median:.3} µs per call");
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

/// The median time of `script.eval` of `return 1`, invoke to result, in milliseconds.
fn eval_ms() -> f64 {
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
    times[times.len() / 2]
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn an_eval_of_return_1_takes_at_most_0_79_ms_on_luna_js() {
    let median = with_backend(Backend::Luna, eval_ms);
    println!("script.eval of `return 1` on luna-js, invoke to result: {median:.3} ms");
    // Intel Core i5-14490F.
    assert!(median <= 0.79, "{median:.3} ms");
}

/// Runs `f` on a pool of `threads` threads.
fn on_threads<R: Send>(threads: usize, f: impl FnOnce() -> R + Send) -> R {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    pool.install(f)
}

/// The integrate system with `parallel` on: its frame time on `backend` over `rows` rows with
/// `threads` threads.
fn parallel_integrate_on(backend: Backend, threads: usize, rows: usize) -> f64 {
    on_threads(threads, || {
        let mut app = app();
        let js = INTEGRATE.replace("query:", "parallel: true, query:");
        with_backend(backend, || script(&mut app, "t.gate", "", &js).unwrap());
        integrate_registry(&mut app, rows, 1);
        let ms = frame_ms(&mut app, 10);
        assert_eq!(state(&app, "t.gate"), Some(ModuleState::Enabled));
        ms
    })
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn a_1m_row_parallel_system_on_8_threads_is_at_least_4x_faster_than_on_1() {
    let one = parallel_integrate_on(Backend::Luna, 1, 1_000_000);
    let eight = parallel_integrate_on(Backend::Luna, 8, 1_000_000);
    let twelve = parallel_integrate_on(Backend::Luna, 12, 1_000_000);
    let speedup = one / eight;
    println!(
        "1M rows, parallel, on luna-js: {one:.2} ms on 1 thread, {eight:.2} ms on 8 \
         ({speedup:.2}x), {twelve:.2} ms on 12"
    );
    assert!(speedup >= 4.0, "{speedup:.2}x");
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
        let ms = frame_ms(&mut app, frames);
        assert_eq!(state(&app, "t.frame"), Some(ModuleState::Enabled));
        ms
    })
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn the_large_scale_frame_of_eight_systems_at_1m_entities_on_12_threads() {
    let luna = frame_on(Backend::Luna, 12, 5);
    println!(
        "8 systems over 1M entities on 12 threads: luna-js {luna:.1} ms per frame \
         (the study's quickjs-par 249 ms, rust-par 3.58 ms)"
    );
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
    with_backend(Backend::Luna, || script(&mut app, name, "", js).unwrap());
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

/// The frame time of `scale` over 100k counters in `app`, which runs it: every row read,
/// multiplied and compared each frame (scaled and marked in the first).
fn scale_ms(mut app: App) -> f64 {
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
fn the_counters_scale_over_100k_counters_runs_at_least_20x_faster_compiled_than_on_luna_js() {
    let library = compiled_library("example.counter_js", SCALE);
    let compiled = scale_ms(script_app("example.counter_js", SCALE, Some(&library)));
    let interpreted = scale_ms(script_app("example.counter_js", SCALE, None));
    println!(
        "counter's scale over 100k counters: compiled {compiled:.3} ms per frame, luna-js \
         {interpreted:.2} ms ({:.0}x)",
        interpreted / compiled
    );
    assert!(
        interpreted >= 20.0 * compiled,
        "compiled {compiled:.3} ms, luna-js {interpreted:.2} ms"
    );
}

#[cfg(feature = "jit")]
mod tier {
    use luna_script::testing::{Jit, compiled_calls, jit_compile_times, with_jit};

    use super::*;

    /// An App with script module `name` (`main.js` is `js`) run by the typed tier, its code
    /// linked by the end of the load.
    fn tier_app(name: &str, js: &str) -> App {
        with_jit(Jit::Wait, || script_app(name, js, None))
    }

    /// The median of `times` in microseconds.
    fn median_us(mut times: Vec<std::time::Duration>) -> f64 {
        times.sort();
        times[times.len() / 2].as_secs_f64() * 1e6
    }

    #[test]
    #[ignore = "timing gate: release build, pinned"]
    fn a_typed_tier_100k_row_two_column_system_takes_at_most_1_5x_the_compiled_form() {
        let library = compiled_library("t.gate", INTEGRATE);
        let mut app = script_app("t.gate", INTEGRATE, Some(&library));
        integrate_registry(&mut app, 100_000, 1);
        let compiled = frame_ms(&mut app, 50);
        let mut app = tier_app("t.gate", INTEGRATE);
        integrate_registry(&mut app, 100_000, 1);
        let calls = compiled_calls();
        let tier = frame_ms(&mut app, 50);
        assert!(compiled_calls() > calls, "the system ran interpreted");
        assert_eq!(state(&app, "t.gate"), Some(ModuleState::Enabled));
        let mut app = script_app("t.gate", INTEGRATE, None);
        integrate_registry(&mut app, 100_000, 1);
        let luna = frame_ms(&mut app, 10);
        println!(
            "100k rows, two columns: typed tier {tier:.3} ms per frame, compiled {compiled:.3} \
             ms ({:.2}x), luna-js {luna:.2} ms",
            tier / compiled
        );
        assert!(
            tier <= 1.5 * compiled,
            "{tier:.3} ms, compiled {compiled:.3} ms"
        );
    }

    #[test]
    #[ignore = "timing gate: release build, pinned"]
    fn the_counters_scale_through_the_typed_tier_takes_at_most_1_5x_the_compiled_form() {
        let library = compiled_library("example.counter_js", SCALE);
        let compiled = scale_ms(script_app("example.counter_js", SCALE, Some(&library)));
        let calls = compiled_calls();
        let tier = scale_ms(tier_app("example.counter_js", SCALE));
        assert!(compiled_calls() > calls, "the system ran interpreted");
        println!(
            "counter's scale over 100k counters: typed tier {tier:.3} ms per frame, compiled \
             {compiled:.3} ms ({:.2}x)",
            tier / compiled
        );
        assert!(
            tier <= 1.5 * compiled,
            "{tier:.3} ms, compiled {compiled:.3} ms"
        );
    }

    /// How long typing and lowering module `name` (`main.js` is `js`) takes, which a load
    /// waits for, in microseconds: the median of `n` runs.
    fn typing_us(name: &str, js: &str, n: usize) -> f64 {
        let module = luna_tsc::Module {
            name: name.into(),
            files: vec![("main.js".into(), js.into())],
            contracts: Vec::new(),
            provides: Vec::new(),
        };
        let once = || {
            let start = Instant::now();
            let typed = luna_tsc::typed(&module, 0).unwrap();
            luna_jit::lower::lower(&typed, 0, luna_jit::flat::T::I64).unwrap();
            start.elapsed()
        };
        median_us((0..n).map(|_| once()).collect())
    }

    #[test]
    #[ignore = "timing gate: release build, pinned"]
    fn the_median_typed_tier_compile_takes_at_most_460_us_per_function() {
        // Each example module loaded five times: a function's time is its fastest compile,
        // which other work on the machine slows least.
        let (mut best, mut all) = (Vec::new(), Vec::new());
        with_jit(Jit::Wait, || {
            for (make, _) in example_modules() {
                let loads: Vec<_> = (0..5)
                    .map(|_| {
                        drop(make());
                        jit_compile_times()
                    })
                    .collect();
                for k in 0..loads[0].len() {
                    best.push(loads.iter().map(|l| l[k]).min().unwrap());
                }
                all.extend(loads.into_iter().flatten());
            }
        });
        let functions = best.len();
        let total = best.iter().sum::<std::time::Duration>();
        let (median, every) = (median_us(best), median_us(all));
        println!(
            "the example modules' {functions} typed functions: median {median:.1} us per \
             function ({every:.1} us over every compile), {:.2} ms for all of them; typing \
             and lowering before the load returns: {:.0} us for the 100k-row system's module, \
             {:.0} us for the counter's scale",
            total.as_secs_f64() * 1e3,
            typing_us("t.gate", INTEGRATE, 20),
            typing_us("example.counter_js", SCALE, 20),
        );
        assert!(functions >= 9, "{functions} functions");
        // Twice the 230 us measured on the Intel Core i5-14490F.
        assert!(median <= 460.0, "{median:.1} us per function");
    }

    #[test]
    #[ignore = "timing gate: release build, pinned"]
    fn a_save_reaches_the_new_code_within_24_ms() {
        use luna_script::testing::jit_compiles;
        let manifest = install("gate-save").0;
        let mut app = app();
        let e = app.registry.find_singleton(luna_script::MODULE).unwrap();
        let settings = app
            .registry
            .get_mut::<luna_script::ScriptSettings>(e)
            .unwrap();
        (settings.jit, settings.watch_ms) = (luna_script::JIT_ON, 1);
        luna_script::load(&mut app, &manifest).unwrap();
        // Frames until the code that compiles on another thread is linked.
        let land = |app: &mut App| {
            let before = jit_compiles();
            while jit_compiles() == before {
                app.update();
            }
        };
        land(&mut app);
        let path = manifest.with_extension("ts");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("const v = value * gain;"));
        // Each save edits `scaled`, and every typed function of the module compiles again:
        // from the file's write to their code linked.
        let mut times = Vec::new();
        for n in 1..=21u32 {
            // A modification time the watch has not seen, whatever the file system's clock.
            std::thread::sleep(std::time::Duration::from_millis(5));
            let edit = format!("const v = value * gain + {n};");
            let saved = text.replacen("const v = value * gain;", &edit, 1);
            let start = Instant::now();
            std::fs::write(&path, saved).unwrap();
            land(&mut app);
            times.push(start.elapsed());
            let args = json!({ "e": 7, "value": 6, "gain": 7 });
            let r = app.invoke("counter_js.scaled", args).unwrap();
            assert_eq!(r, json!({ "v": 42 + n }));
        }
        let median = median_us(times) / 1e3;
        println!("a save of the test counter to its new code linked: {median:.2} ms");
        // Twice the 12.0 ms measured on the Intel Core i5-14490F.
        assert!(median <= 24.0, "{median:.2} ms");
    }
}

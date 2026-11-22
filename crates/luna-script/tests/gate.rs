//! Build the timing gates with `cargo test --release -p luna-script --test gate --no-run`.
//! Run the resulting executable with `taskset -c 0-11 <gate> --ignored --nocapture --test-threads=1`.
//!
//! The system gate adds three f32 velocity fields times `dt` to three position fields per row:
//! nine view accessor calls per row in the source, which the transform turns into indexing of
//! the columns, so the engine interprets no call per row.
//!
//! The API call gate times a chunk whose every row calls a Rust module's `chunk` entry through
//! the wrapper `api.use` made: the input record written, the host call and the output read.
//!
//! The eval gates time `script.eval` through `App::invoke` and the invoke boundary after a frame.
//!
//! The compiled gates build the system gate's module and the counter's `scale` system with
//! `luna_js2rs::testing::build` (in release, as the test binary is) and time them from their
//! libraries: the system against the same system in Rust in the same run, `scale` against
//! itself on V8.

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

#[test]
#[ignore = "timing gate: release build, pinned"]
fn frame_time_of_a_100k_row_two_column_system_on_v8() {
    let median = integrate_on(Backend::V8, 100_000, 1);
    println!("100k rows, two columns, 4096-row chunks on V8: {median:.2} ms per frame");
}

/// The system gate's frames with the host timing each call into the module for `script.list`'s
/// `interpreted_ms` and without, in turn: 15 medians of 9 frames each way.
#[test]
#[ignore = "timing gate: release build, pinned"]
fn measuring_interpreted_time_adds_at_most_1_percent_to_the_gate_system() {
    use luna_script::testing::without_interpreted_timing;
    let mut app = app();
    with_backend(Backend::V8, || {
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
        let desc = luna_app::ApiDesc::parse(&table).map_err(ModuleError::Failed)?;
        ctx.provide(desc, |call| {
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
            "uses.apis = { \"t.math.v1\" = 0 }\n",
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
fn time_of_a_script_api_call_from_a_chunk_on_v8() {
    let median = api_call_us(Backend::V8);
    println!("one API call from a script chunk on V8: {median:.3} µs");
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn transforming_the_turret_script_takes_at_most_0_2_ms() {
    let src = include_str!("../examples/turret/turret.js");
    for _ in 0..50 {
        luna_script::transform("turret.js", src).unwrap();
    }
    let mut times: Vec<f64> = (0..500)
        .map(|_| {
            let t = Instant::now();
            luna_script::transform("turret.js", src).unwrap();
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    let size = src.len();
    println!("turret.js ({size} bytes) read and rewritten: {median:.4} ms");
    assert!(median <= 0.2, "{median:.4} ms");
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn time_of_an_eval_of_return_1_on_v8() {
    let mut app = eval_app();
    let run = |app: &mut App| {
        let t = Instant::now();
        let r = app.invoke("script.eval", json!({ "code": "return 1" }));
        let ms = t.elapsed().as_secs_f64() * 1e3;
        assert_eq!(r.unwrap()["value"], 1);
        ms
    };
    for _ in 0..5 {
        run(&mut app);
    }
    let mut times: Vec<f64> = (0..50).map(|_| run(&mut app)).collect();
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    println!("script.eval of `return 1` on V8, invoke to result: {median:.3} ms");
    // Intel Core i5-14490F.
    assert!(median <= 1.0, "{median:.3} ms");
}

fn eval_drag_app(queue: bool) -> (App, luna_ecs::Entity) {
    let mut app = eval_app();
    app.add_module(luna_scene::SceneModule).unwrap();
    let entity = app.registry.spawn((luna_scene::Transform::default(),));
    let bits = entity.to_bits();
    let js = format!(
        r#"
        import {{ system }} from "luna";
        let x = 0;
        const code = `
          import {{ Transform }} from "luna.scene";
          luna.registry.set(args.entity, Transform, {{ translation: [args.x, 0, 0] }});
        `;
        export function load() {{
          system({{ name: "t.drag.move", readsAll: true, run(cx) {{
            const args = {{ entity: {bits}, x: ++x }};
            if ({queue}) cx.invoke("script.eval", {{ code, args }});
          }}}});
        }}
        "#
    );
    with_backend(Backend::V8, || script(&mut app, "t.drag", "", &js)).unwrap();
    (app, entity)
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn eval_adding_one_transform_write_per_frame_on_v8() {
    use luna_scene::Transform;

    const WARMUP: usize = 5;
    const FRAMES: usize = 120;
    let (mut baseline, _) = eval_drag_app(false);
    let (mut app, entity) = eval_drag_app(true);
    let mut added = Vec::with_capacity(FRAMES);
    for frame in 1..=WARMUP + FRAMES {
        let start = Instant::now();
        baseline.update();
        let base = start.elapsed().as_secs_f64();
        let start = Instant::now();
        app.update();
        let elapsed = start.elapsed().as_secs_f64();
        assert_eq!(
            app.registry.get::<Transform>(entity).unwrap().translation,
            [frame as f32, 0.0, 0.0]
        );
        if frame > WARMUP {
            added.push((elapsed - base) * 1e3);
        }
    }
    added.sort_by(f64::total_cmp);
    let median = (added[FRAMES / 2 - 1] + added[FRAMES / 2]) / 2.0;
    let p99 = added[(99 * FRAMES).div_ceil(100) - 1];
    println!(
        "one queued Transform eval over {FRAMES} frames: {median:.3} ms added median, {p99:.3} ms p99"
    );
    // Intel Core i5-14490F.
    assert!(
        median <= 1.0 && p99 <= 2.0,
        "{median:.3} ms median, {p99:.3} ms p99"
    );
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn eval_spawning_a_20_widget_panel_on_v8() {
    use luna_ecs::{Entity, Symbol};
    use luna_ui::{UiKind, UiNode, screen_root, text};

    let mut app = eval_app();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_ui::UiModule::default()).unwrap();
    let root = screen_root(&mut app.registry).unwrap();
    for _ in 0..5 {
        app.invoke("script.eval", json!({ "code": "return 1" }))
            .unwrap();
    }

    let args = json!({
        "code": r#"
          import { blob, utf8 } from "luna";
          import { UiKind } from "luna.ui";
          const r = luna.registry;
          function widget(kind, parent) {
            const e = r.spawn([[UiKind, { kind: r.symbol(kind) }]]);
            r.attach(e, parent);
            return e;
          }
          const panel = widget("panel_container", args.root);
          const column = widget("vbox", panel);
          const text = blob("luna-ui::text");
          for (let i = 0; i < 20; i++) {
            r.setBlob(widget("label", column), text, utf8("Field " + i));
          }
          return { panel, column };
        "#,
        "args": { "root": root.to_bits() }
    });
    let start = Instant::now();
    let result = app.invoke("script.eval", args);
    let ms = start.elapsed().as_secs_f64() * 1e3;
    let out = result.unwrap();
    let entity = |key| Entity::from_bits(out["value"][key].as_u64().unwrap()).unwrap();
    let panel = entity("panel");
    let column = entity("column");
    app.update();
    assert!(app.registry.get::<UiNode>(panel).is_some());
    assert_eq!(app.registry.parent(panel), Some(root));
    assert_eq!(app.registry.parent(column), Some(panel));
    let label = app.registry.intern("label");
    let widgets: Vec<_> = app.registry.children(column).collect();
    assert_eq!(widgets.len(), 20);
    for (i, widget) in widgets.into_iter().enumerate() {
        assert!(app.registry.get::<text::UiLabel>(widget).is_some());
        assert_eq!(
            Symbol(app.registry.get::<UiKind>(widget).unwrap().kind),
            label
        );
        assert_eq!(text::text(&mut app.registry, widget), format!("Field {i}"));
    }
    println!("one eval spawning a panel with 20 widgets: {ms:.3} ms");
    // Intel Core i5-14490F.
    assert!(ms <= 3.0, "{ms:.3} ms");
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
fn parallel_speedup_of_a_1m_row_system_on_v8() {
    let one = parallel_integrate_on(Backend::V8, 1, 1_000_000);
    let eight = parallel_integrate_on(Backend::V8, 8, 1_000_000);
    let twelve = parallel_integrate_on(Backend::V8, 12, 1_000_000);
    let speedup = one / eight;
    println!(
        "1M rows, parallel, on V8: {one:.2} ms on 1 thread, {eight:.2} ms on 8 \
         ({speedup:.2}x), {twelve:.2} ms on 12"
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
        let ms = frame_ms(&mut app, frames);
        assert_eq!(state(&app, "t.frame"), Some(ModuleState::Enabled));
        ms
    })
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn the_large_scale_frame_of_eight_systems_at_1m_entities_on_12_threads() {
    let ms = frame_on(Backend::V8, 12, 5);
    println!("8 systems over 1M entities on 12 threads: V8 {ms:.1} ms per frame");
}

/// Module `name`'s library, `main.js` its only file, built in this build's profile.
fn compiled_library(name: &str, js: &str) -> std::path::PathBuf {
    let module = luna_js2rs::Module {
        name: name.into(),
        files: vec![("main.js".into(), js.into())],
        contracts: Vec::new(),
    };
    let manifest =
        format!("[module]\nname = \"{name}\"\nversion = \"0.1.0\"\nscript = \"main.js\"\n");
    let built = luna_js2rs::testing::build(&module, &manifest).unwrap();
    for e in &built.output.report.functions {
        let load = e.key.ends_with("#load");
        assert_eq!(e.form == luna_js2rs::Form::Compiled, !load, "{e:?}");
    }
    built.library
}

/// An App with script module `name` (`main.js` is `js`), from `library` when given.
fn script_app(name: &str, js: &str, library: Option<&std::path::Path>) -> App {
    let mut app = app();
    if let Some(l) = library {
        luna_script::add_library(&mut app, name, luna_script::Library::File(l.to_path_buf()));
    }
    with_backend(Backend::V8, || script(&mut app, name, "", js).unwrap());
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

/// The counter's `scale` system (`examples/demo/assets/modules/counter/counter.js`) in the update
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
fn frame_time_of_100k_counters_compiled_and_on_v8() {
    let library = compiled_library("example.counter_js", SCALE);
    let compiled = scale_ms(script_app("example.counter_js", SCALE, Some(&library)));
    let interpreted = scale_ms(script_app("example.counter_js", SCALE, None));
    println!(
        "counter's scale over 100k counters: compiled {compiled:.3} ms per frame, V8 \
         {interpreted:.2} ms ({:.0}x)",
        interpreted / compiled
    );
}

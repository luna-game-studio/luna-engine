//! Timing gates, run in release and pinned:
//! `taskset -c 0-11 cargo test --release -p luna-script --test gate -- --ignored --nocapture`.
//!
//! The system gate adds three f32 velocity fields times `dt` to three position fields per row:
//! nine view accessor calls per row. QuickJS-NG interprets each call (about 25 ns), so the pass
//! takes about 2.5 times a loop over bare typed arrays.
//!
//! The API call gate times a chunk whose every row calls a Rust module's `chunk` entry through
//! the wrapper `api.use` made: the input record written, the host call and the output read.
//!
//! The eval gate times `script.eval` of `return 1` through `App::invoke`: a fresh context with
//! the runtime, the code transformed, run and its result parsed.

mod common;

use std::time::Instant;

use common::*;

#[test]
#[ignore = "timing gate: release build, pinned"]
fn a_100k_row_two_column_system_takes_at_most_50_ms_per_frame_on_quickjs() {
    let mut app = app();
    script(
        &mut app,
        "t.gate",
        "",
        r#"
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
        "#,
    )
    .unwrap();
    let vel: Vec<u8> = [1.0f32, 2.0, 3.0]
        .iter()
        .flat_map(|v| v.to_ne_bytes())
        .collect();
    for _ in 0..100_000 {
        spawn(&mut app, &[("t.gate::P", &[0; 12]), ("t.gate::V", &vel)]);
    }
    for _ in 0..3 {
        app.update();
    }
    let mut times: Vec<f64> = (0..20)
        .map(|_| {
            let t = Instant::now();
            app.update();
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    println!("100k rows, two columns, 4096-row chunks on QuickJS-NG: {median:.2} ms per frame");
    assert_eq!(state(&app, "t.gate"), Some(luna_app::ModuleState::Enabled));
    assert!(median <= 50.0, "{median:.2} ms per frame");
}

luna_ecs::component! {
    #[derive(Default)]
    pub struct Number { pub value: f32 }
}

/// Provides `t.math.v1` with the one `chunk` entry `double`.
struct Math;

impl luna_app::Module for Math {
    fn manifest(&self) -> luna_app::ModuleManifest {
        luna_app::ModuleManifest::new("t.math", "1.0.0").provides_api("t.math.v1", 0)
    }
    fn load(&mut self, ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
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

#[test]
#[ignore = "timing gate: release build, pinned"]
fn a_script_api_call_from_a_chunk_takes_at_most_2_us_on_quickjs() {
    const ROWS: usize = 10_000;
    let mut app = app();
    app.add_module(Math).unwrap();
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
    .unwrap();
    for _ in 0..ROWS {
        spawn(&mut app, &[("t.calls::N", &1f32.to_ne_bytes())]);
    }
    for _ in 0..3 {
        app.update();
    }
    let mut times: Vec<f64> = (0..20)
        .map(|_| {
            let t = Instant::now();
            app.update();
            t.elapsed().as_secs_f64() * 1e6 / ROWS as f64
        })
        .collect();
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    println!("one API call from a script chunk on QuickJS-NG: {median:.3} µs");
    assert_eq!(state(&app, "t.calls"), Some(luna_app::ModuleState::Enabled));
    assert!(median <= 2.0, "{median:.3} µs per call");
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

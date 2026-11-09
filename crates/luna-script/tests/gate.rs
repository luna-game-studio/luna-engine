//! Timing gates, run in release and pinned:
//! `taskset -c 0-11 cargo test --release -p luna-script --test gate -- --ignored --nocapture`.
//!
//! The system gate adds three f32 velocity fields times `dt` to three position fields per row:
//! nine view accessor calls per row. QuickJS-NG interprets each call (about 25 ns), so the pass
//! takes about 2.5 times a loop over bare typed arrays.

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

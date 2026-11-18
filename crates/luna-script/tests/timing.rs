//! `script.list`'s `interpreted_ms`: the median, over the last 120 frames, of the time a frame
//! of each trusted script module spends in interpreted code, timed by the host.

mod common;

use common::*;
use luna_app::{App, InvokeResult, invoke_async, invoke_result};
use luna_ecs::Component;
use serde_json::{Value, json};

/// A module whose system goes round a loop `spins` times a frame over its one entity.
fn spinner(name: &str, spins: u32) -> String {
    format!(
        r#"
import {{ component, f32, system }} from "luna";
const C = component("{name}::C", {{ v: f32 }});
export function load() {{
  system({{ name: "{name}.spin", query: {{ read: [C] }}, run(chunk) {{
    let s = 0;
    for (let k = 0; k < {spins}; k++) s += k;
    if (s < 0) throw new Error("never");
  }}}});
}}
"#
    )
}

/// Loads a spinner as module `name`, with its entity.
fn load_spinner(app: &mut App, name: &str, spins: u32) {
    script(app, name, "", &spinner(name, spins)).unwrap();
    spawn(app, &[(&format!("{name}::C"), &[0; 4])]);
}

fn interpreted_ms(app: &mut App, name: &str) -> Value {
    listed(app, name)["interpreted_ms"].clone()
}

#[test]
fn script_list_reports_the_median_interpreted_time_per_frame_of_each_trusted_module() {
    let mut app = app();
    load_spinner(&mut app, "t.busy", 200_000);
    load_spinner(&mut app, "t.idle", 0);
    for _ in 0..5 {
        app.update();
    }
    let busy = interpreted_ms(&mut app, "t.busy").as_f64().unwrap();
    let idle = interpreted_ms(&mut app, "t.idle").as_f64().unwrap();
    assert!(busy > 0.1, "{busy} ms a frame");
    assert!(idle < busy / 20.0, "{idle} ms a frame against {busy}");
}

#[test]
fn time_in_compiled_and_typed_tier_functions_is_not_counted_as_interpreted() {
    // The same frames of the counter module, interpreted and from its library.
    let (manifest, lib) = install("timing");
    let mut interpreted = counter(&manifest, None);
    let mut compiled = counter(&manifest, Some(luna_script::Library::File(lib)));
    let mut frame_ms = Vec::new();
    for app in [&mut interpreted, &mut compiled] {
        app.invoke("counter_js.spawn", json!({ "count": 10000 }))
            .unwrap();
        let start = std::time::Instant::now();
        for _ in 0..10 {
            app.update();
        }
        frame_ms.push(start.elapsed().as_secs_f64() * 100.0);
    }
    let interpreted = interpreted_ms(&mut interpreted, MODULE).as_f64().unwrap();
    let compiled = interpreted_ms(&mut compiled, MODULE).as_f64().unwrap();
    println!("{interpreted} and {compiled} ms of frames of {frame_ms:?} ms");
    // Interpreted, most of a frame; from the library, next to none of it.
    assert!(
        interpreted > frame_ms[0] / 2.0 && compiled < frame_ms[1] / 20.0,
        "{compiled} ms a frame from the library, {interpreted} ms interpreted, of frames of \
         {frame_ms:?} ms"
    );
}

#[test]
fn the_median_is_over_the_last_120_frames_and_resets_on_reload() {
    // 70 idle frames, then busy ones.
    let source = r#"
import { component, f32, system } from "luna";
const C = component("t.phases::C", { v: f32 });
let frame = 0;
export function load() {
  system({ name: "t.phases.spin", query: { read: [C] }, run(chunk) {
    const spins = frame++ < 70 ? 0 : 200000;
    let s = 0;
    for (let k = 0; k < spins; k++) s += k;
    if (s < 0) throw new Error("never");
  }});
}
"#;
    let mut app = app();
    script(&mut app, "t.phases", "", source).unwrap();
    spawn(&mut app, &[("t.phases::C", &[0; 4])]);
    let median = |app: &mut App| interpreted_ms(app, "t.phases").as_f64().unwrap();
    for _ in 0..120 {
        app.update();
    }
    // 70 idle frames of 120: the median is an idle one.
    let mostly_idle = median(&mut app);
    for _ in 0..10 {
        app.update();
    }
    // The last 120 of 130 frames: 60 idle, 60 busy, and the median a busy one.
    let half_busy = median(&mut app);
    assert!(
        half_busy > 0.1 && mostly_idle < half_busy / 20.0,
        "{mostly_idle} ms, then {half_busy} ms"
    );
    app.reload_module("t.phases").unwrap();
    assert_eq!(median(&mut app), 0.0, "no frame since the reload");
    // The first frame's sum holds the load's time; the median of three is an idle frame.
    for _ in 0..3 {
        app.update();
    }
    assert!(median(&mut app) < half_busy / 20.0, "idle frames again");
}

#[test]
fn a_sandboxed_module_reports_no_interpreted_time() {
    let mut app = sandboxed_app();
    load_spinner(&mut app, "t.boxed", 1000);
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(interpreted_ms(&mut app, "t.boxed"), Value::Null);
}

#[test]
fn a_script_reading_script_list_gets_no_interpreted_time() {
    // The host's clock stays the host's: a script that lists the modules sees no timing.
    let mut app = eval_app();
    load_spinner(&mut app, "t.seen", 1000);
    for _ in 0..3 {
        app.update();
    }
    assert!(interpreted_ms(&mut app, "t.seen").is_f64());
    let code = r#"return luna.invoke("script.list", {}).scripts.map((s) => [s.name, "interpreted_ms" in s]);"#;
    let out = app.invoke("script.eval", json!({ "code": code })).unwrap();
    assert_eq!(out["value"], json!([["t.seen", false]]));
}

#[test]
fn script_list_answered_through_the_invoke_queue_gives_no_interpreted_time() {
    // Any system may read the invoke queue's results, a script module's among them.
    let mut app = app();
    load_spinner(&mut app, "t.queued", 1000);
    for _ in 0..3 {
        app.update();
    }
    assert!(interpreted_ms(&mut app, "t.queued").is_f64());
    let results = app.registry.channel_id(InvokeResult::NAME).unwrap();
    let mut cursor = app.registry.channel_cursor(results);
    let ticket = invoke_async(&mut app.registry, "script.list", json!({})).unwrap();
    app.update();
    let answers: Vec<_> = app
        .registry
        .read_events(&mut cursor)
        .unwrap()
        .map(|event| invoke_result(&event))
        .collect();
    let [(answered, Ok(listed))] = &answers[..] else {
        panic!("one answer: {answers:?}");
    };
    assert_eq!(*answered, ticket);
    let module = &listed["scripts"][0];
    assert_eq!(module["name"], "t.queued");
    assert!(module.get("interpreted_ms").is_none(), "{module}");
}

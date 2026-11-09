//! The browser build's entry, its linked source modules and the browser script backend's timing
//! gate.

use luna::LinkedModule;
use wasm_bindgen::prelude::wasm_bindgen;

/// The module crates the web build links in, dependencies first: the counter and jump example
/// modules, which natively load as shared libraries.
pub fn linked() -> [LinkedModule; 2] {
    [
        luna_example_hot_counter::linked(),
        luna_example_hot_jump::linked(),
    ]
}

#[wasm_bindgen(start)]
pub fn start() -> Result<(), wasm_bindgen::JsValue> {
    crate::run().map_err(|e| wasm_bindgen::JsValue::from_str(&e.to_string()))
}

/// The timing gate's script system: three f32 velocity fields times `dt` added to three
/// position fields per row, nine view accessor calls per row.
const GATE: &str = r#"import { component, f32, system } from "luna";
const P = component("gate::P", { x: f32, y: f32, z: f32 });
const V = component("gate::V", { x: f32, y: f32, z: f32 });
export function load() {
  system({ name: "gate.integrate", query: { read: [V], write: [P] }, run(chunk) {
    const p = chunk.write(P), v = chunk.read(V), dt = 0.016;
    for (let i = 0; i < chunk.len; i++) {
      p.setX(i, p.x(i) + v.x(i) * dt);
      p.setY(i, p.y(i) + v.y(i) * dt);
      p.setZ(i, p.z(i) + v.z(i) * dt);
    }
  }});
}
"#;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = performance)]
    fn now() -> f64;
}

/// A system that, halfway through its chunk, hands the host a 64 MiB blob: the engine module's
/// memory grows during the call, which replaces its buffer under the chunk's views.
const GROW: &str = r#"import { blob, component, f32, system } from "luna";
const X = component("grow::X", { x: f32 });
export function load() {
  const big = blob("grow::big");
  system({ name: "grow.write", query: { write: [X] }, blobWrites: [big], run(chunk) {
    const x = chunk.write(X);
    for (let i = 0; i < chunk.len; i++) {
      if (i === chunk.len >> 1) chunk.commands.setBlob(chunk.entity(i), big, new Uint8Array(64 << 20));
      x.setX(i, x.x(i) + 1);
    }
  }});
}
"#;

/// Runs a script system whose host call grows the engine module's memory in the middle of a
/// chunk: returns the JSON of `grew` (whether the memory grew) and `written`, the rows of the
/// 1,000 whose write landed. The browser smoke calls it from the page.
#[wasm_bindgen]
pub fn script_memory_growth() -> String {
    let mut app = luna::App::new();
    app.add_module(luna::luna_script::ScriptHost)
        .expect("luna.script module");
    let manifest = "name = \"grow\"\nversion = \"0.1.0\"\n";
    luna::luna_script::load_files(&mut app, manifest, "grow.js", [("grow.js", GROW)])
        .expect("the growth script module");
    let x = app.world.component_id_by_name("grow::X").expect("registered");
    let rows: Vec<_> = (0..1000)
        .map(|_| app.world.spawn_raw(&[(x, &[0; 4])]).expect("a row"))
        .collect();
    let pages = core::arch::wasm32::memory_size(0);
    app.update();
    let grew = core::arch::wasm32::memory_size(0) > pages;
    let written = rows.iter().filter(|&&e| {
        let p = app.world.get_raw(e, x).expect("a row") as *const f32;
        // SAFETY: the row's `grow::X` is one f32.
        unsafe { *p == 1.0 }
    });
    serde_json::json!({ "grew": grew, "written": written.count() }).to_string()
}

/// Times a 100k-row two-column script system on the browser backend, in an App of its own with
/// only the script host. Returns the JSON of `ms`, the median over 20 batches of 10 frames in
/// milliseconds per frame after three warm-up frames, the module's `backend`, and `x`, the
/// first row's position after them. The browser smoke calls it from the page.
#[wasm_bindgen]
pub fn script_gate() -> String {
    let mut app = luna::App::new();
    app.add_module(luna::luna_script::ScriptHost)
        .expect("luna.script module");
    let manifest = "name = \"gate\"\nversion = \"0.1.0\"\n";
    luna::luna_script::load_files(&mut app, manifest, "gate.js", [("gate.js", GATE)])
        .expect("the gate script module");
    let id = |name| app.world.component_id_by_name(name).expect("registered");
    let (p, v) = (id("gate::P"), id("gate::V"));
    let vel: Vec<u8> = [1.0f32, 2.0, 3.0]
        .iter()
        .flat_map(|f| f.to_ne_bytes())
        .collect();
    let first = app.world.spawn_raw(&[(p, &[0; 12]), (v, &vel)]);
    let first = first.expect("a row");
    for _ in 1..100_000 {
        app.world
            .spawn_raw(&[(p, &[0; 12]), (v, &vel)])
            .expect("a row");
    }
    for _ in 0..3 {
        app.update();
    }
    let mut batches: Vec<f64> = (0..20)
        .map(|_| {
            let t = now();
            for _ in 0..10 {
                app.update();
            }
            (now() - t) / 10.0
        })
        .collect();
    batches.sort_by(f64::total_cmp);
    let x = app.world.get_raw(first, p).expect("a position") as *const f32;
    let listed = app.invoke("script.list", serde_json::json!({}));
    let backend = listed.ok().map(|l| l["scripts"][0]["backend"].clone());
    serde_json::json!({
        "ms": batches[batches.len() / 2],
        "backend": backend,
        // SAFETY: the row's `gate::P` starts with its f32 `x`.
        "x": unsafe { *x },
    })
    .to_string()
}

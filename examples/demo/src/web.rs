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

/// Runs the demo from its web pack, which the page fetched (`pkg/demo.lpk`).
#[wasm_bindgen]
pub fn start(pack: Vec<u8>) -> Result<(), wasm_bindgen::JsValue> {
    crate::run_pack(pack).map_err(|e| wasm_bindgen::JsValue::from_str(&e))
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

const DOUBLE: &str = r#"
[api check.p.v1 minor=0]

[function double since=0 thread=chunk]
input.name = Number
input.size = 4
input.align = 4
input.fields = [{name = value, offset = 0, kind = u32, count = 1}]
output.name = Number
output.size = 4
output.align = 4
output.fields = [{name = value, offset = 0, kind = u32, count = 1}]
"#;

/// Provides `check.p.v1`.
const PROVIDER: &str = r#"import { api } from "luna";
export function load() {
  api.provide("check.p.v1", { double(cx, { value }) { return { value: value * 2 }; } });
}
"#;

/// Uses `check.p.v1` from a chunk, sends and reads events, reads a blob and a symbol's name.
const USER: &str = r#"import { api, blob, capability, channel, component, symbol, symbolName, system, u32 } from "luna";
const R = component("check.u::R", { doubled: u32, events: u32, cursor: u32, blob: u32, named: u32 });
const Ping = channel("check.u::Ping", { value: u32 });
export function load() {
  const p = api.use("check.p.v1");
  const b = blob("check.u::b");
  const id = symbol("check.u.sym");
  system({ name: "check.u.run", query: { write: [R] }, sends: [Ping], readsEvents: [Ping],
    blobReads: [b], run(chunk) {
      const r = chunk.write(R);
      for (let i = 0; i < chunk.len; i++) {
        r.setDoubled(i, p.double({ value: 21 }).value);
        chunk.send(Ping, { value: 7 });
        const ev = chunk.events(Ping, r.cursor(i));
        for (let k = 0; k < ev.len; k++) r.setEvents(i, r.events(i) + ev.value(k));
        r.setCursor(i, ev.next);
        r.setBlob(i, chunk.blob(chunk.entity(i), b)?.length ?? 0);
        r.setNamed(i, symbolName(id) === "check.u.sym" ? 1 : 0);
      }
    } });
  capability({ id: "check_u.blob.set", effects: "mutating", summary: "Gives an entity a 5-byte blob.",
    args: { entity: "entity" } }, (cx, { entity }) => { cx.commands.setBlob(entity, b, new Uint8Array(5)); return {}; });
}
"#;

/// Runs a script system on the browser backend that calls another script module's API table
/// from its chunk, sends and reads events, reads a blob a capability set and a symbol's name:
/// returns the JSON of its row's fields after three frames. The browser smoke calls it.
#[wasm_bindgen]
pub fn script_paths() -> String {
    let mut app = luna::App::new();
    app.add_module(luna::luna_script::ScriptHost)
        .expect("luna.script module");
    let manifest = "[module check.p]\nversion = \"0.1.0\"\n\
                    provides.apis = [{name = \"check.p.v1\", minor = 0}]\n";
    let files = [("p.js", PROVIDER), ("api/check.p.v1.luna", DOUBLE)];
    luna::luna_script::load_files(&mut app, manifest, "p.js", files).expect("the provider");
    let manifest = "[module check.u]\nversion = \"0.1.0\"\n\
                    uses.apis = [{name = \"check.p.v1\", minor = 0}]\n";
    luna::luna_script::load_files(&mut app, manifest, "u.js", [("u.js", USER)]).expect("the user");
    let r = app
        .registry
        .component_id_by_name("check.u::R")
        .expect("registered");
    let e = app.registry.spawn_raw(&[(r, &[0; 20])]).expect("a row");
    let args = serde_json::json!({ "entity": e.to_bits() });
    app.invoke("check_u.blob.set", args).expect("the blob set");
    for _ in 0..3 {
        app.update();
    }
    let p = app.registry.get_raw(e, r).expect("the row") as *const [u32; 5];
    // SAFETY: `check.u::R` is five u32s.
    let [doubled, events, _, blob, named] = unsafe { *p };
    serde_json::json!({ "doubled": doubled, "events": events, "blob": blob, "named": named })
        .to_string()
}

/// Runs a script system whose host call grows the engine module's memory in the middle of a
/// chunk: returns the JSON of `grew` (whether the memory grew) and `written`, the rows of the
/// 1,000 whose write landed. The browser smoke calls it from the page.
#[wasm_bindgen]
pub fn script_memory_growth() -> String {
    let mut app = luna::App::new();
    app.add_module(luna::luna_script::ScriptHost)
        .expect("luna.script module");
    let manifest = "[module grow]\nversion = \"0.1.0\"\n";
    luna::luna_script::load_files(&mut app, manifest, "grow.js", [("grow.js", GROW)])
        .expect("the growth script module");
    let x = app
        .registry
        .component_id_by_name("grow::X")
        .expect("registered");
    let rows: Vec<_> = (0..1000)
        .map(|_| app.registry.spawn_raw(&[(x, &[0; 4])]).expect("a row"))
        .collect();
    let pages = core::arch::wasm32::memory_size(0);
    app.update();
    let grew = core::arch::wasm32::memory_size(0) > pages;
    let written = rows.iter().filter(|&&e| {
        let p = app.registry.get_raw(e, x).expect("a row") as *const f32;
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
    let manifest = "[module gate]\nversion = \"0.1.0\"\n";
    luna::luna_script::load_files(&mut app, manifest, "gate.js", [("gate.js", GATE)])
        .expect("the gate script module");
    let id = |name| app.registry.component_id_by_name(name).expect("registered");
    let (p, v) = (id("gate::P"), id("gate::V"));
    let vel: Vec<u8> = [1.0f32, 2.0, 3.0]
        .iter()
        .flat_map(|f| f.to_ne_bytes())
        .collect();
    let first = app.registry.spawn_raw(&[(p, &[0; 12]), (v, &vel)]);
    let first = first.expect("a row");
    for _ in 1..100_000 {
        app.registry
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
    let x = app.registry.get_raw(first, p).expect("a position") as *const f32;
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

/// An example script module's name, manifest, entry file, files (its tests among them), and
/// whether it needs the engine modules `luna.scene`, `luna.logic` and `luna.physics`.
type Example = (
    &'static str,
    &'static str,
    &'static str,
    [(&'static str, &'static str); 2],
    bool,
);

const EXAMPLES: [Example; 3] = [
    (
        "example.counter_js",
        include_str!("../assets/modules/counter/counter.luna"),
        "counter.ts",
        [
            (
                "counter.ts",
                include_str!("../assets/modules/counter/counter.ts"),
            ),
            (
                "counter.test.ts",
                include_str!("../assets/modules/counter/counter.test.ts"),
            ),
        ],
        false,
    ),
    (
        "example.orbit",
        include_str!("../../../crates/luna-script/examples/orbit/orbit.luna"),
        "orbit.ts",
        [
            (
                "orbit.ts",
                include_str!("../../../crates/luna-script/examples/orbit/orbit.ts"),
            ),
            (
                "orbit.test.ts",
                include_str!("../../../crates/luna-script/examples/orbit/orbit.test.ts"),
            ),
        ],
        false,
    ),
    (
        "game.combat",
        include_str!("../../gameplay/scripts/combat/combat.luna"),
        "combat.ts",
        [
            (
                "combat.ts",
                include_str!("../../gameplay/scripts/combat/combat.ts"),
            ),
            (
                "combat.test.ts",
                include_str!("../../gameplay/scripts/combat/combat.test.ts"),
            ),
        ],
        true,
    ),
];

/// An App of its own with the script host and example `e`.
fn example_app(e: &Example) -> luna::App {
    let mut app = luna::App::new();
    if e.4 {
        app.add_module(luna::luna_scene::SceneModule)
            .expect("luna.scene module");
        app.add_module(luna::luna_logic::LogicModule)
            .expect("luna.logic module");
        app.add_module(luna_physics_module::PhysicsModule::default())
            .expect("physics module");
    }
    app.add_module(luna::luna_script::ScriptHost)
        .expect("luna.script module");
    luna::luna_script::load_files(&mut app, e.1, e.2, e.3).expect("the example script module");
    app
}

/// Runs the example script modules' tests (the counter, the orbit and the TypeScript gameplay
/// module `game.combat`) on the browser backend and on QuickJS-NG in the engine module, and steps the `platform` orbit example 200 fixed steps with 300 bodies on
/// each, hashing the snapshot of its tree (FNV-1a). Returns the JSON of `ran`, `problems` and
/// `orbit`, the hash by backend. The browser smoke calls it from the page.
#[wasm_bindgen]
pub fn script_tests() -> String {
    use luna::luna_script::testing::{Backend, run_script_tests, with_backend};
    let mut ran = 0;
    let mut problems = Vec::new();
    for e in &EXAMPLES {
        match run_script_tests(|| example_app(e), e.0, e.3) {
            Ok(n) => ran += n,
            Err(p) => problems.extend(p),
        }
    }
    let orbit = |backend: Backend| {
        with_backend(backend, || {
            let mut app = example_app(&EXAMPLES[1]);
            let args = serde_json::json!({ "count": 300 });
            app.invoke("orbit.spawn", args).expect("bodies");
            app.run_fixed(200);
            let root = app.registry.find_singleton("example.orbit");
            let tree = app.registry.snapshot_tree(root.expect("the orbit"));
            let fnv = |h: u64, b: &u8| (h ^ u64::from(*b)).wrapping_mul(0x100000001b3);
            let hash = tree
                .expect("a snapshot")
                .iter()
                .fold(0xcbf29ce484222325, fnv);
            format!("{hash:016x}")
        })
    };
    serde_json::json!({
        "ran": ran,
        "problems": problems,
        "orbit": { "browser": orbit(Backend::Browser), "quickjs": orbit(Backend::QuickJs) },
    })
    .to_string()
}

/// The tables of `check.i18n`, the module whose messages the i18n check resolves.
struct I18nTables;

impl luna::luna_app::Module for I18nTables {
    fn manifest(&self) -> luna::luna_app::ModuleManifest {
        luna::luna_app::ModuleManifest::new("check.i18n", "1.0.0")
    }
    fn load(&mut self, _: &mut luna::luna_app::ModuleContext) -> Result<(), luna::ModuleError> {
        Ok(())
    }
    fn strings(&self) -> Vec<luna::luna_app::StringsFile> {
        use luna::luna_app::StringsFile::Embedded;
        vec![
            Embedded(
                "strings/en.strings.json",
                r#"{"check": {"i18n": {"keys": {"one": "{count} key", "other": "{count} keys"}}}}"#,
            ),
            Embedded(
                "strings/zh-CN.strings.json",
                r#"{"check": {"i18n": {"keys": {"other": "{count} 把钥匙"}}}}"#,
            ),
        ]
    }
}

/// A script module asking `luna.i18n` for a plural message with a number.
const I18N: &str = r#"import { capability, i18n } from "luna";
export function load() {
  capability({ id: "check_i18n.text.get", effects: "read_only", summary: "The keys line in the active language." },
    () => ({ text: i18n.text("check.i18n.keys", { count: 12345 }), language: i18n.language(),
      languages: i18n.languages() }));
}
"#;

/// Runs a script module that calls `i18n.text` on the browser backend and on QuickJS-NG in the
/// engine module, in an App with `luna.i18n` started in English and in Chinese. Returns the JSON
/// of each backend's two answers (`text`, `language`, `languages`), each with `rust`, what the
/// Rust `text` gives, and the module's `backend`. The browser smoke calls it from the page.
#[wasm_bindgen]
pub fn script_i18n() -> String {
    use luna::luna_script::testing::{Backend, with_backend};
    let run = |backend: Backend, system: &str| {
        with_backend(backend, || {
            luna::luna_i18n::testing::set_system_languages(&[system]);
            let mut app = luna::App::new();
            app.add_module(luna::luna_i18n::I18nModule::default())
                .expect("luna.i18n");
            app.add_module(I18nTables).expect("the tables");
            app.add_module(luna::luna_script::ScriptHost)
                .expect("luna.script module");
            let manifest = "[module check.i18n_script]\nversion = \"0.1.0\"\n";
            luna::luna_script::load_files(&mut app, manifest, "i.js", [("i.js", I18N)])
                .expect("the i18n script module");
            let none = serde_json::json!({});
            let mut out = app
                .invoke("check_i18n.text.get", none.clone())
                .expect("the script's text");
            let count = luna::luna_i18n::args! { count: 12345 };
            out["rust"] = luna::luna_i18n::text(&app.registry, "check.i18n.keys", count).into();
            let list = app.invoke("script.list", none).expect("listed");
            out["backend"] = list["scripts"][0]["backend"].clone();
            out
        })
    };
    let both = |backend: Backend| [run(backend, "en-US"), run(backend, "zh-CN")];
    serde_json::json!({ "browser": both(Backend::Browser), "quickjs": both(Backend::QuickJs) })
        .to_string()
}

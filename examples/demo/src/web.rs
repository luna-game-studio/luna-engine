//! The browser build's entry, its linked source modules and the browser script backend's timing
//! gate.

use luna::LinkedModule;
use wasm_bindgen::prelude::wasm_bindgen;

/// The module crates the web build links in, dependencies first: the counter and jump example
/// modules, which natively load as shared libraries, and the library of the project's compiled
/// module `example.counter_js`.
pub fn linked() -> Vec<LinkedModule> {
    vec![
        luna_example_hot_counter::linked(),
        luna_example_hot_jump::linked(),
        counter_library::linked(),
    ]
}

/// Runs the demo from its web pack, which the page fetched (`pkg/demo.lpk`).
#[wasm_bindgen]
pub fn start(pack: Vec<u8>) -> Result<(), wasm_bindgen::JsValue> {
    crate::run_pack(pack).map_err(|e| wasm_bindgen::JsValue::from_str(&e))
}

/// The timing gate's script system: three f32 velocity fields times `dt` added to three
/// position fields per row, nine view accessor calls per row.
const GATE: &str = include_str!("gate/gate.js");
const GATE_MANIFEST: &str = include_str!("gate/gate.luna");

/// A system over 10k rows that holds records, an array and a map in the call's heap, reads
/// captures and a module cell, and catches a throw.
const HEAP: &str = include_str!("heap/heap.js");
const HEAP_MANIFEST: &str = include_str!("heap/heap.luna");
const HEAP_ROWS: u32 = 10_000;

/// The gate's, the orbit example's and the heap fixture's typed functions as the Rust
/// `luna-tsc` emits, compiled
/// by the build script and linked into this module: the compiled form the typed tier's code
/// is measured and compared against.
macro_rules! compiled {
    ($name:ident, $file:literal, $manifest:literal) => {
        // The module macro asks whether its crate has a `linked` feature, which says nothing
        // on wasm32, where every module is linked.
        #[allow(unexpected_cfgs)]
        mod $name {
            include!(concat!(env!("OUT_DIR"), "/", $file));

            /// The module's Rust part: none.
            pub struct Library;

            impl luna_abi::HotModule for Library {
                fn load(_: luna_abi::Host) -> Result<(), i32> {
                    Ok(())
                }

                fn run_chunk(_: u32, _: luna_abi::Chunk<'_>) -> Result<(), i32> {
                    Err(luna_abi::status::NOT_FOUND)
                }

                fn invoke(_: u32, _: luna_abi::Host, _: &str) -> Result<(), i32> {
                    Err(luna_abi::status::NOT_FOUND)
                }
            }

            luna_abi::luna_module!(Library, manifest = $manifest, compiled = COMPILED);
        }
    };
}

compiled!(gate_library, "gate_compiled.rs", "src/gate/gate.luna");
compiled!(
    orbit_library,
    "orbit_compiled.rs",
    "../../crates/luna-script/examples/orbit/orbit.luna"
);
compiled!(heap_library, "heap_compiled.rs", "src/heap/heap.luna");
compiled!(
    counter_library,
    "counter_compiled.rs",
    "assets/modules/counter/counter.luna"
);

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

/// An App with only the script host, whose script modules run on the browser backend, or
/// sandboxed on `luna-js` when `sandboxed`; and `f` run with the backend chosen, to add them.
fn host_on<R>(sandboxed: bool, f: impl FnOnce(&mut luna::App) -> R) -> (luna::App, R) {
    use luna::luna_script::testing::{Backend, with_backend};
    use luna::luna_script::{MODULE, ScriptSettings, TRUST_NONE};
    let mut app = luna::App::new();
    app.add_module(luna::luna_script::ScriptHost)
        .expect("luna.script module");
    if sandboxed {
        let host = app.registry.find_singleton(MODULE).expect("luna.script");
        let settings = app.registry.get_mut::<ScriptSettings>(host);
        settings.expect("the script settings").trust = TRUST_NONE;
    }
    let backend = if sandboxed {
        Backend::Luna
    } else {
        Backend::Browser
    };
    let r = with_backend(backend, || f(&mut app));
    (app, r)
}

/// Runs a script system that calls another script module's API table from its chunk, sends
/// and reads events, reads a blob a capability set and a symbol's name, on the browser backend
/// and sandboxed on `luna-js`: returns the JSON of its row's fields after three frames on each
/// (`browser`, `luna`). The browser smoke calls it.
#[wasm_bindgen]
pub fn script_paths() -> String {
    let on = |sandboxed| paths_on(sandboxed);
    serde_json::json!({ "browser": on(false), "luna": on(true) }).to_string()
}

fn paths_on(sandboxed: bool) -> serde_json::Value {
    let (mut app, ()) = host_on(sandboxed, |app| {
        let manifest = "[module check.p]\nversion = \"0.1.0\"\n\
                        provides.apis = [{name = \"check.p.v1\", minor = 0}]\n";
        let files = [("p.js", PROVIDER), ("api/check.p.v1.luna", DOUBLE)];
        luna::luna_script::load_files(app, manifest, "p.js", files).expect("the provider");
        let manifest = "[module check.u]\nversion = \"0.1.0\"\n\
                        uses.apis = [{name = \"check.p.v1\", minor = 0}]\n";
        luna::luna_script::load_files(app, manifest, "u.js", [("u.js", USER)]).expect("the user");
    });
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
}

/// Runs a script system whose host call grows the engine module's memory in the middle of a
/// chunk, on the browser backend and sandboxed on `luna-js`: returns the JSON of `grew`
/// (whether the memory grew) and `written`, the rows of the 1,000 whose write landed, on each
/// (`browser`, `luna`). The browser smoke calls it from the page.
#[wasm_bindgen]
pub fn script_memory_growth() -> String {
    let on = |sandboxed| growth_on(sandboxed);
    serde_json::json!({ "browser": on(false), "luna": on(true) }).to_string()
}

fn growth_on(sandboxed: bool) -> serde_json::Value {
    let (mut app, ()) = host_on(sandboxed, |app| {
        // Room for the 64 MiB the system makes when it is sandboxed.
        let manifest = "[module grow]\nversion = \"0.1.0\"\nlimits.memory_mb = 256\n";
        luna::luna_script::load_files(app, manifest, "grow.js", [("grow.js", GROW)])
            .expect("the growth script module");
    });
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
    serde_json::json!({ "grew": grew, "written": written.count() })
}

/// An App with only the script host, whose loads use the typed tier as `jit` says
/// (`ScriptSettings.jit`).
fn script_app(jit: u32) -> luna::App {
    let mut app = luna::App::new();
    app.add_module(luna::luna_script::ScriptHost)
        .expect("luna.script module");
    set_jit(&mut app, jit);
    app
}

fn set_jit(app: &mut luna::App, jit: u32) {
    use luna::luna_script::{MODULE, ScriptSettings};
    let host = app.registry.find_singleton(MODULE).expect("luna.script");
    let settings = app.registry.get_mut::<ScriptSettings>(host);
    settings.expect("the script settings").jit = jit;
}

/// The gate's App: the gate script module over 100k rows, its typed functions run as `jit`
/// says, or from `library`. Returns the App and its first row.
fn gate_app(jit: u32, library: Option<LinkedModule>) -> (luna::App, luna::Entity) {
    let mut app = script_app(jit);
    if let Some(library) = library {
        let library = luna::luna_script::Library::Linked(library);
        luna::luna_script::add_library(&mut app, "gate", library);
    }
    luna::luna_script::load_files(&mut app, GATE_MANIFEST, "gate.js", [("gate.js", GATE)])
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
    (app, first)
}

/// The median over 20 batches of 10 frames of `app`, in milliseconds per frame, after three
/// warm-up frames; the module's entry in `script.list`; and the `x` of `first`'s `component`
/// (whose first field is an f32 `x`) after them.
fn gate_ms(app: &mut luna::App, first: luna::Entity, component: &str) -> serde_json::Value {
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
    let p = app.registry.component_id_by_name(component);
    let x = app.registry.get_raw(first, p.expect("registered"));
    let x = x.expect("a position") as *const f32;
    serde_json::json!({
        "ms": batches[batches.len() / 2],
        "listed": listed(app),
        // SAFETY: the component starts with its f32 `x`.
        "x": unsafe { *x },
    })
}

/// The heap fixture's App: its module over `HEAP_ROWS` rows, its typed functions run as `jit`
/// says, or from `library`. Returns the App and its rows.
fn heap_app(jit: u32, library: Option<LinkedModule>) -> (luna::App, Vec<luna::Entity>) {
    let mut app = script_app(jit);
    if let Some(library) = library {
        let library = luna::luna_script::Library::Linked(library);
        luna::luna_script::add_library(&mut app, "heap", library);
    }
    luna::luna_script::load_files(&mut app, HEAP_MANIFEST, "heap.js", [("heap.js", HEAP)])
        .expect("the heap script module");
    let body = app.registry.component_id_by_name("heap::Body");
    let body = body.expect("registered");
    let rows = (0..HEAP_ROWS).map(|k| {
        let row: Vec<u8> = [k as f32 * 0.01, 0.5 + (k % 5) as f32 * 0.5, 0.0]
            .iter()
            .flat_map(|f| f.to_ne_bytes())
            .collect();
        app.registry.spawn_raw(&[(body, &row)]).expect("a row")
    });
    let rows = rows.collect();
    (app, rows)
}

/// Runs `frames` frames of the heap fixture, then times it as [`gate_ms`] does: the median
/// milliseconds per frame, the module's entry in `script.list`, and the FNV-1a hash of its rows
/// after.
fn heap_ms(app: &mut luna::App, rows: &[luna::Entity], frames: u32) -> serde_json::Value {
    (0..frames).for_each(|_| app.update());
    let mut gate = gate_ms(app, rows[0], "heap::Body");
    let body = app.registry.component_id_by_name("heap::Body");
    let body = body.expect("registered");
    let fnv = |h: u64, b: &u8| (h ^ u64::from(*b)).wrapping_mul(0x100000001b3);
    let hash = rows.iter().fold(0xcbf29ce484222325, |h, &e| {
        let p = app.registry.get_raw(e, body).expect("a row");
        // SAFETY: a `heap::Body` is three f32s.
        let row = unsafe { std::slice::from_raw_parts(p, 12) };
        row.iter().fold(h, fnv)
    });
    gate["hash"] = serde_json::json!(format!("{hash:016x}"));
    gate
}

/// The first script module of `app` as `script.list` shows it.
fn listed(app: &mut luna::App) -> serde_json::Value {
    let listed = app.invoke("script.list", serde_json::json!({}));
    listed.map_or(serde_json::Value::Null, |l| l["scripts"][0].clone())
}

/// Times a 100k-row two-column script system on the browser backend, in an App of its own with
/// only the script host. Returns the JSON of `ms`, the median over 20 batches of 10 frames in
/// milliseconds per frame after three warm-up frames, the module's `backend`, and `x`, the
/// first row's position after them; and `luna`, the same system sandboxed on `luna-js`, its
/// median over 5 frames after one. The browser smoke calls it from the page.
#[wasm_bindgen]
pub fn script_gate() -> String {
    let (mut app, first) = gate_app(luna::luna_script::JIT_OFF, None);
    let mut gate = gate_ms(&mut app, first, "gate::P");
    gate["backend"] = gate["listed"]["backend"].clone();
    gate["luna"] = luna_gate();
    gate.to_string()
}

/// The gate's system sandboxed on `luna-js`: `ms`, the median of 5 frames after one, the
/// module's `backend` and the first row's `x`.
fn luna_gate() -> serde_json::Value {
    let (mut app, ()) = host_on(true, |app| {
        luna::luna_script::load_files(app, GATE_MANIFEST, "gate.js", [("gate.js", GATE)])
            .expect("the gate script module");
    });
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
    app.update();
    let mut frames: Vec<f64> = (0..5)
        .map(|_| {
            let t = now();
            app.update();
            now() - t
        })
        .collect();
    frames.sort_by(f64::total_cmp);
    let x = app.registry.get_raw(first, p).expect("a position") as *const f32;
    serde_json::json!({
        "ms": frames[2],
        "backend": listed(&mut app)["backend"],
        // SAFETY: `gate::P` starts with its f32 `x`.
        "x": unsafe { *x },
    })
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

/// The mixed module `game.armor`'s manifest and TypeScript files; its Rust part is linked in.
const ARMOR_MANIFEST: &str = include_str!("../../mixed/armor/armor.luna");
const ARMOR: [(&str, &str); 2] = [
    ("armor.ts", include_str!("../../mixed/armor/armor.ts")),
    (
        "armor.test.ts",
        include_str!("../../mixed/armor/armor.test.ts"),
    ),
];

/// An App of its own with the mixed module `game.armor`: its Rust part from the library linked
/// in, its TypeScript compiled in the same library or interpreted, as `form` says.
fn armor_app(form: luna::luna_script::Form) -> luna::App {
    use luna::luna_script::{Library, add_library, load_files, set_form};
    let mut app = script_app(luna::luna_script::JIT_OFF);
    let library = Library::Linked(luna_example_armor::linked());
    add_library(&mut app, "game.armor", library);
    set_form(&mut app, "game.armor", form).expect("the armor's library is named");
    load_files(&mut app, ARMOR_MANIFEST, "armor.ts", ARMOR).expect("the armor module");
    app
}

/// The mixed module's tests in `form`, and what its capability's handler runs as and returns.
fn armor_checks(form: luna::luna_script::Form) -> (Result<usize, Vec<String>>, serde_json::Value) {
    use luna::luna_script::testing::run_script_tests;
    let ran = run_script_tests(|| armor_app(form), "game.armor", ARMOR);
    let mut app = armor_app(form);
    let args = serde_json::json!({ "module": "game.armor" });
    let described = app.invoke("script.describe", args).unwrap_or_default();
    let all = described["functions"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let key = "armor.ts#load/capability[armor.damage.get]";
    let handler = all.into_iter().find(|f| f["key"] == key);
    let args = serde_json::json!({ "reduction": 0.5, "amount": 10 });
    let taken = app.invoke("armor.damage.get", args).ok();
    let handler = handler.map_or(serde_json::Value::Null, |f| f["form"].clone());
    (
        ran,
        serde_json::json!({ "handler": handler, "taken": taken }),
    )
}

/// An App of its own with the script host and example `e`, whose typed functions run as `jit`
/// says (`ScriptSettings.jit`), or from `library`.
fn example_app(e: &Example, jit: u32, library: Option<LinkedModule>) -> luna::App {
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
    set_jit(&mut app, jit);
    if let Some(library) = library {
        let library = luna::luna_script::Library::Linked(library);
        luna::luna_script::add_library(&mut app, e.0, library);
    }
    luna::luna_script::load_files(&mut app, e.1, e.2, e.3).expect("the example script module");
    app
}

/// The FNV-1a hash of the snapshot the orbit example's tree leaves in `app` after 300 bodies
/// took 200 fixed steps.
fn orbit_hash(app: &mut luna::App) -> String {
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
}

/// Evals with `luna-js` chosen and with QuickJS-NG, in an App of each with `luna.scene` and the
/// script host: `return 1`, one that spawns a body and reads its `Transform` back, and a loop
/// given 100,000 units of fuel. Returns the JSON of each eval's `value`, or its error's
/// `status` and text, by engine (`luna`, `quickjs`). The browser smoke calls it from the page.
#[wasm_bindgen]
pub fn script_eval_on_luna_js() -> String {
    use luna::luna_script::testing::{Backend, with_backend};
    const SPAWN: &str = "import { Transform } from \"luna.scene\";
const e = luna.registry.spawn([[Transform, { translation: [1, 2, 3] }]]);
return luna.registry.get(e, Transform).translation;";
    let evals = [
        serde_json::json!({ "code": "return 1;" }),
        serde_json::json!({ "code": SPAWN }),
        serde_json::json!({ "code": "for (;;) {}", "fuel": 100_000 }),
    ];
    let run = |backend: Backend| {
        with_backend(backend, || {
            let mut app = luna::App::new();
            app.add_module(luna::luna_scene::SceneModule)
                .expect("luna.scene module");
            app.add_module(luna::luna_script::ScriptHost)
                .expect("luna.script module");
            let host = app.registry.find_singleton(luna::luna_script::MODULE);
            let host = host.expect("luna.script");
            let settings = app
                .registry
                .get_mut::<luna::luna_script::ScriptSettings>(host);
            settings.expect("the script settings").eval = 1;
            let out = evals
                .iter()
                .map(|args| match app.invoke("script.eval", args.clone()) {
                    Ok(out) => out["value"].clone(),
                    Err(e) => serde_json::json!({ "status": e.status(), "error": e.to_string() }),
                });
            out.collect::<Vec<_>>()
        })
    };
    serde_json::json!({ "luna": run(Backend::Luna), "quickjs": run(Backend::QuickJs) }).to_string()
}

/// Runs the example script modules' tests (the counter, the orbit, the TypeScript gameplay
/// module `game.combat`, and the mixed module `game.armor` compiled and interpreted) on the
/// browser backend, on QuickJS-NG and on `luna-js` in the engine module (each the tests'
/// driver too), and steps the `platform` orbit example 200 fixed steps with 300 bodies on
/// each, hashing the snapshot of its tree (FNV-1a).
/// Returns the JSON of `ran`, `problems`, `orbit`, the hash by backend, and `armor`, by form
/// what the armor's capability handler runs as and returns. The browser smoke calls it from
/// the page.
#[wasm_bindgen]
pub fn script_tests() -> String {
    use luna::luna_script::testing::{Backend, run_script_tests, with_backend};
    use luna::luna_script::{Form, JIT_OFF};
    let mut ran = 0;
    let mut problems = Vec::new();
    for e in &EXAMPLES {
        match run_script_tests(|| example_app(e, JIT_OFF, None), e.0, e.3) {
            Ok(n) => ran += n,
            Err(p) => problems.extend(p),
        }
    }
    let mut armor = serde_json::Map::new();
    for (form, name) in [
        (Form::Compiled, "compiled"),
        (Form::Interpreted, "interpreted"),
    ] {
        let (tests, checked) = armor_checks(form);
        match tests {
            Ok(n) => ran += n,
            Err(p) => problems.extend(p),
        }
        armor.insert(name.into(), checked);
    }
    let orbit = |backend: Backend| {
        with_backend(backend, || {
            orbit_hash(&mut example_app(&EXAMPLES[1], JIT_OFF, None))
        })
    };
    serde_json::json!({
        "ran": ran,
        "problems": problems,
        "orbit": {
            "browser": orbit(Backend::Browser),
            "quickjs": orbit(Backend::QuickJs),
            "luna": orbit(Backend::Luna),
        },
        "armor": armor,
    })
    .to_string()
}

/// The Apps of the typed tier's checks, kept between the page's calls: the browser compiles a
/// load's WebAssembly only once the call that loaded it returned.
#[derive(Default)]
struct Tiered {
    gate: Option<(luna::App, luna::Entity)>,
    /// The orbit's App and the frames [`script_jit_poll`] ran it.
    orbit: Option<(luna::App, u32)>,
    /// The counter's, the orbit's and `game.combat`'s Apps for their tests, in the order the
    /// tests take them.
    tests: std::collections::VecDeque<luna::App>,
    /// The heap fixture's App, its rows and the frames [`script_jit_poll`] ran it.
    heap: Option<(luna::App, Vec<luna::Entity>, u32)>,
    /// How many loads gave the typed tier a function, and how long each compile that was
    /// linked took, in milliseconds, in the order they were linked.
    tiered: usize,
    compile_ms: Vec<f64>,
}

thread_local! {
    static TIERED: std::cell::RefCell<Tiered> = std::cell::RefCell::default();
}

/// How many Apps a module's tests take on one backend: one to list its two tests, and one each.
const APPS_PER_MODULE: usize = 3;

/// Loads script modules with the typed tier on, whose WebAssembly the browser then compiles:
/// the gate at `stage` 0 (the page's first compile), the orbit example at 1 (a later one),
/// at 2 the Apps of the counter's, the orbit's and `game.combat`'s tests, and at 3 the heap
/// fixture. The browser smoke calls it for each stage, [`script_jit_poll`] after each until it
/// is true, then [`script_jit_finish`].
#[wasm_bindgen]
pub fn script_jit_start(stage: u32) {
    use luna::luna_script::JIT_ON;
    use luna::luna_script::testing::{backends, with_backend};
    TIERED.with_borrow_mut(|t| {
        let mut made = Vec::new();
        match stage {
            0 => t.gate = Some(gate_app(JIT_ON, None)),
            1 => t.orbit = Some((example_app(&EXAMPLES[1], JIT_ON, None), 0)),
            3 => {
                let (app, rows) = heap_app(JIT_ON, None);
                t.heap = Some((app, rows, 0));
            }
            _ => {
                for e in &EXAMPLES {
                    for backend in backends() {
                        let app = || example_app(e, JIT_ON, None);
                        let apps = || made.extend((0..APPS_PER_MODULE).map(|_| app()));
                        with_backend(backend, apps);
                    }
                }
            }
        }
        let gate = t.gate.as_mut().filter(|_| stage == 0).map(|g| &mut g.0);
        let orbit = t.orbit.as_mut().filter(|_| stage == 1).map(|o| &mut o.0);
        let heap = t.heap.as_mut().filter(|_| stage == 3).map(|h| &mut h.0);
        for app in gate.into_iter().chain(orbit).chain(heap).chain(&mut made) {
            t.tiered += usize::from(listed(app)["jit"].as_u64() > Some(0));
        }
        t.tests.extend(made);
    });
}

/// Runs a frame of every App [`script_jit_start`] made, which links the code that finished
/// compiling: true once every load that gave the typed tier a function has its code linked,
/// or was refused it.
#[wasm_bindgen]
pub fn script_jit_poll() -> bool {
    TIERED.with_borrow_mut(|t| {
        let orbit = t.orbit.as_mut().map(|(app, frames)| {
            *frames += 1;
            app
        });
        let heap = t.heap.as_mut().map(|(app, _, frames)| {
            *frames += 1;
            app
        });
        let apps = (t.gate.as_mut().map(|g| &mut g.0).into_iter()).chain(orbit);
        let apps = apps.chain(heap);
        let mut refused = 0;
        for app in apps.chain(&mut t.tests) {
            app.update();
            refused += usize::from(!listed(app)["jit_error"].is_null());
        }
        let linked = luna::luna_script::testing::jit_compile_times();
        (t.compile_ms).extend(linked.iter().map(|d| d.as_secs_f64() * 1e3));
        t.compile_ms.len() + refused >= t.tiered
    })
}

/// What the typed tier's WebAssembly did, as JSON: `lists`, the `script.list` entries of the
/// gate, the orbit, the counter, `game.combat` and the heap fixture (their `jit` counts and
/// `jit_error`); `compile_ms`, how long each compile took, in the order their code was linked
/// (the gate's, the orbit's, the tests' Apps', then the heap fixture's); `after`, the entry of
/// a module loaded now; `tests`, the counter's, the orbit's and `game.combat`'s tests run in
/// the Apps whose code is linked (`ran`, `problems`, and the compiled `calls` they made);
/// `orbit`, the snapshot hash through the typed tier (`jit`), from the linked library
/// (`compiled`) and `interpreted`; `gate`, the 100k-row system's milliseconds a frame through
/// the typed tier (`jit`) and from the linked library (`compiled`); and `heap`, the heap
/// fixture's milliseconds a frame, entry and hash of its rows in the same three forms.
#[wasm_bindgen]
pub fn script_jit_finish() -> String {
    use luna::luna_script::testing::{backends, compiled_calls, run_script_tests};
    use luna::luna_script::{JIT_OFF, JIT_ON};
    let t = TIERED.take();
    let (mut gate, first) = t.gate.expect("stage 0 ran");
    let (mut tiered_orbit, frames) = t.orbit.expect("stage 1 ran");
    let mut tests = t.tests;
    let (mut heap, heap_rows, heap_frames) = t.heap.expect("stage 3 ran");
    let lists = serde_json::json!({
        "gate": listed(&mut gate),
        "orbit": listed(&mut tiered_orbit),
        "counter": tests.front_mut().map(listed),
        // The third module's first App: after two modules' on every backend.
        "combat": tests.get_mut(2 * backends().len() * APPS_PER_MODULE).map(listed),
        "heap": listed(&mut heap),
    });
    let after = listed(&mut example_app(&EXAMPLES[0], JIT_ON, None));
    let (mut ran, mut problems, calls) = (0, Vec::new(), compiled_calls());
    let (pool, short) = (std::cell::RefCell::new(tests), std::cell::Cell::new(0));
    for e in &EXAMPLES {
        // An App without the tier stands in for a missing one only so the tests can go on: the
        // shortfall is a problem.
        let app = || {
            let tiered = pool.borrow_mut().pop_front();
            tiered.unwrap_or_else(|| {
                short.set(short.get() + 1);
                example_app(e, JIT_OFF, None)
            })
        };
        match run_script_tests(app, e.0, e.3) {
            Ok(n) => ran += n,
            Err(p) => problems.extend(p),
        }
    }
    let left = pool.borrow().len();
    if short.get() > 0 || left > 0 {
        problems.push(format!(
            "the tests took {} Apps the typed tier did not load and left {left} it did",
            short.get()
        ));
    }
    let calls = compiled_calls() - calls;
    // The other forms' Apps ran the frames the tiered one ran while its code compiled.
    let orbit = |library: Option<LinkedModule>| {
        let mut app = example_app(&EXAMPLES[1], JIT_OFF, library);
        (0..frames).for_each(|_| app.update());
        orbit_hash(&mut app)
    };
    let (mut compiled, compiled_first) = gate_app(JIT_OFF, Some(gate_library::linked()));
    let heap_form = |library: Option<LinkedModule>| {
        let (mut app, rows) = heap_app(JIT_OFF, library);
        heap_ms(&mut app, &rows, heap_frames)
    };
    serde_json::json!({
        "lists": lists,
        "compile_ms": t.compile_ms,
        "after": after,
        "tests": { "ran": ran, "problems": problems, "calls": calls },
        "orbit": {
            "jit": orbit_hash(&mut tiered_orbit),
            "compiled": orbit(Some(orbit_library::linked())),
            "interpreted": orbit(None),
        },
        "gate": {
            "jit": gate_ms(&mut gate, first, "gate::P"),
            "compiled": gate_ms(&mut compiled, compiled_first, "gate::P"),
        },
        "heap": {
            "jit": heap_ms(&mut heap, &heap_rows, 0),
            "compiled": heap_form(Some(heap_library::linked())),
            "interpreted": heap_form(None),
        },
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

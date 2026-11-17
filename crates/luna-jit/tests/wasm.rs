//! The typed tier's WebAssembly lowering: one module per load, which imports the engine
//! module's memory, its function table and the runtime functions its code calls, and puts its
//! functions in the table. The generated modules run under node against a wasm32 stand-in for
//! the engine module (`tests/standin`, the same runtime functions and library) and give what
//! the emitted Rust gives, bit for bit: statuses, faults, host calls and bytes.

mod common;

use common::*;
use luna_tsc::fuzz::{self, EDGES, OPERATORS, edge_value};
use serde_json::json;

/// The form compared with the emitted Rust.
const OTHER: Form = Form::Wasm;

include!("common/cases.rs");

#[test]
fn every_ir_operation_lowers_to_webassembly_that_gives_the_emitted_rust_s_bits() {
    let ran = every_operation(&|_| true);
    assert_eq!(ran.len(), OPERATORS.len() + F32_OPS.len() - 1);
}

#[test]
fn every_construct_lowers_to_webassembly_that_does_what_the_emitted_rust_does() {
    every_construct();
}

#[test]
fn a_fault_in_generated_webassembly_names_the_site_the_emitted_rust_names() {
    fault_sites();
}

#[test]
fn stores_canonicalise_nan_and_f32_arithmetic_rounds_once_as_in_the_emitted_rust() {
    // Equal to the emitted Rust's bytes over every pair, NaNs with payloads among them.
    let ran = every_operation(&|op| op.starts_with("store f") || F32_OPS.contains(&op));
    let stored = |name: &str| {
        let (_, input, wrote) = ran.iter().find(|r| r.0 == name).expect(name);
        let size = input.len() / (wrote.len() / R);
        let rows = input.chunks(size).zip(wrote.chunks(R));
        rows.map(|(i, w)| (i.to_vec(), w.to_vec()))
            .collect::<Vec<_>>()
    };
    let f64_at =
        |b: &[u8], at: usize| f64::from_bits(u64::from_le_bytes(b[at..at + 8].try_into().unwrap()));
    let f32_at =
        |b: &[u8], at: usize| f32::from_bits(u32::from_le_bytes(b[at..at + 4].try_into().unwrap()));
    // A stored NaN is a NaN, and any other number is stored as it is.
    let mut nans = 0;
    for (input, wrote) in stored(&format!("s{} store f64", index("store f64"))) {
        let (x, v) = (f64_at(&input, 0), f64_at(&wrote, 0));
        assert!(
            x.to_bits() == v.to_bits() || (x.is_nan() && v.is_nan()),
            "{x:?} stored as {v:?}"
        );
        nans += usize::from(x.is_nan());
    }
    assert!(nans >= NANS.len());
    for (input, wrote) in stored(&format!("s{} store f32", index("store f32"))) {
        let (x, f) = (f64_at(&input, 0) as f32, f32_at(&wrote, 16));
        assert!(
            x.to_bits() == f.to_bits() || (x.is_nan() && f.is_nan()),
            "{x:?} stored as {f:?}"
        );
    }
    // An `f32` operation's result is the operation in `f32`, rounded once.
    type Op = fn(f32, f32) -> f32;
    let ops: [Op; 4] = [|x, y| x + y, |x, y| x - y, |x, y| x * y, |x, y| x / y];
    for (k, op) in ops.iter().enumerate() {
        for (input, wrote) in stored(&format!("f{k} {}", F32_OPS[k])) {
            let (x, y) = (f32_at(&input, 0), f32_at(&input, 4));
            let (once, f) = (op(x, y), f32_at(&wrote, 16));
            assert!(
                once.to_bits() == f.to_bits() || (once.is_nan() && f.is_nan()),
                "{x:?} {} {y:?} gave {f:?}, not {once:?}",
                F32_OPS[k]
            );
        }
    }
}

/// The place of operator `op` among the operators' systems.
fn index(op: &str) -> usize {
    OPERATORS.iter().position(|o| *o == op).expect(op)
}

#[test]
fn one_module_per_load_holds_every_typed_function_and_validates() {
    let forms = tiers("t.ops", &operators());
    let web = forms.web();
    let typed = forms.typed.functions.len();
    assert!(typed > OPERATORS.len(), "{typed} typed functions");
    // Every typed function, and the wrapper the host enters each system through.
    assert!(
        web.lowered.funcs.len() >= typed,
        "{}",
        web.lowered.funcs.len()
    );
    assert_eq!(&web.module[..8], b"\0asm\x01\0\0\0");
    let probe = web.ask(json!({ "probe": true }));
    assert_eq!(probe["valid"], true);
    assert_eq!(probe["installed"], web.lowered.funcs.len());
}

#[test]
fn a_generated_module_imports_the_memory_the_table_and_the_host_functions_by_name() {
    let forms = all();
    let web = forms.web();
    let probe = web.ask(json!({ "probe": true }));
    let imports: Vec<(String, String, String)> = (probe["imports"].as_array().unwrap().iter())
        .map(|i| {
            let text = |k: &str| i[k].as_str().unwrap().to_string();
            (text("module"), text("name"), text("kind"))
        })
        .collect();
    let has = |module: &str, name: &str, kind: &str| {
        let found = imports
            .iter()
            .any(|i| (i.0.as_str(), i.1.as_str(), i.2.as_str()) == (module, name, kind));
        assert!(found, "no {kind} `{module}.{name}` among {imports:?}");
    };
    has("env", "memory", "memory");
    has("env", "table", "table");
    has("env", "base", "global");
    // What the module's code calls, each by the runtime function's name, and nothing else.
    let used = luna_jit::wasm::imports(&web.lowered);
    assert!(used.len() > 10, "{used:?}");
    for &k in &used {
        has("rt", luna_jit::rt::RT[k].name, "function");
    }
    assert_eq!(imports.len(), used.len() + 3, "{imports:?}");
    // A module that calls less imports less.
    let small = "import { component, f64, system } from \"luna\";\n\
        const A = component(\"t.small::A\", { x: f64 });\n\
        export function load() {\n  system({ name: \"t.small.s\", query: { write: [A] }, run(chunk) {\n    \
        const a = chunk.write(A);\n    for (let i = 0; i < chunk.len; i++) a.setX(i, a.x(i) + 1);\n  } });\n}\n";
    let small = tiers("t.small", small);
    assert!(luna_jit::wasm::imports(&small.web().lowered).len() < used.len());
}

/// What a run of one generated function leaves: its status or result, its fault, the host
/// calls it made, and its columns (none for a call) and the module cells after it.
type Ran = (
    Result<Vec<u8>, i32>,
    Option<(i32, u32, String)>,
    Vec<String>,
    Vec<Vec<u8>>,
);

/// The cells a run left, as bytes, so a NaN is compared by its bits.
fn cell_bytes(world: &World) -> Vec<u8> {
    world.cells.iter().flat_map(|c| c.to_le_bytes()).collect()
}

/// Runs function `k` of `batch` on its rows and calls in `form`.
fn fuzzed(forms: &Forms, batch: &fuzz::Batch, k: usize, form: Form) -> Vec<Ran> {
    let f = &batch.functions[k];
    // A captured handle's id is its place among the captures; a component a row holds
    // beside the query's terms is the one the function gets.
    let captures: Vec<String> = (forms.function(&f.key)["captures"]
        .as_array()
        .unwrap()
        .iter())
    .map(|c| c[0].as_str().unwrap().to_string())
    .collect();
    let id = |name: &str| {
        captures
            .iter()
            .position(|c| c == name)
            .map(|p| 100 + p as u32)
    };
    let short = |component: &str| component.rsplit("::").next().unwrap().to_string();
    let entity = |row: usize| 1u64 << 32 | (row as u64 + 1);
    let world = |terms: &[String]| {
        let mut world = World {
            captures: forms.captures(&f.key, |name| f64::from(id(name).unwrap())),
            // The module's cells, each holding a value of its own.
            cells: (0..forms.typed.cells).map(|k| k as f64 + 0.5).collect(),
            ..World::default()
        };
        for (row, parts) in f.rows.iter().enumerate() {
            for (name, bytes) in parts.iter().filter(|p| !terms.contains(&short(&p.0))) {
                // A function that never gets it does not capture it.
                if let Some(got) = id(&short(name)) {
                    world.components.insert((entity(row), got), bytes.clone());
                }
            }
        }
        world
    };
    if f.key.contains("/system[") {
        // The query's terms in the order of its columns.
        let (a, b) = f.lines;
        let text = batch.source.lines().collect::<Vec<_>>()[a - 1..b].join("\n");
        let query = text
            .split("query: {")
            .nth(1)
            .unwrap()
            .split('}')
            .next()
            .unwrap();
        let mut terms: Vec<String> = Vec::new();
        for list in [" read: [", " write: [", " writeMarked: ["] {
            let Some(names) = query.split(list).nth(1) else {
                continue;
            };
            let names = names.split(']').next().unwrap();
            terms.extend(names.split(", ").map(str::to_string));
        }
        let mut columns: Vec<Vec<u8>> = (terms.iter())
            .map(|t| {
                let part = |row: &Vec<(String, Vec<u8>)>| {
                    row.iter()
                        .find(|p| short(&p.0) == *t)
                        .expect("a row holds every term")
                        .1
                        .clone()
                };
                f.rows.iter().flat_map(part).collect()
            })
            .collect();
        let mut world = world(&terms);
        let status = forms.run(form, &f.key, &mut world, f.rows.len(), &mut columns);
        columns.push(cell_bytes(&world));
        return vec![(Err(status), world.failed, world.log, columns)];
    }
    let mut ran = Vec::new();
    for (args, row) in &f.calls {
        let number = |name: &str| args[name].as_f64().unwrap_or(0.0);
        let e = row.map_or(number("e"), |r| entity(r) as f64);
        let mut world = world(&[]);
        let mut r = forms.call(
            form,
            &f.key,
            &mut world,
            &self::args(&[number("a"), number("b"), e], &[]),
        );
        // A result's number is encoded as it was computed, and the sign of a NaN an operation
        // gives is the processor's: x86 and WebAssembly differ. (A store into a column
        // canonicalises, so columns are compared as they are.)
        if let Ok(bytes) = &mut r
            && let Some(first) = bytes.first_chunk_mut::<8>()
            && f64::from_le_bytes(*first).is_nan()
        {
            *first = f64::NAN.to_le_bytes();
        }
        let cells = vec![cell_bytes(&world)];
        ran.push((r, world.failed, world.log, cells));
    }
    ran
}

#[test]
fn the_fuzzer_s_functions_give_in_webassembly_what_the_typed_tier_s_machine_code_gives() {
    let (mut functions, mut runs, mut faults) = (0, 0, 0);
    // The seeds and sizes the fuzzer runs the other forms with.
    for seed in 0..20 {
        let batch = fuzz::batch("t.fz.web", seed, 100);
        let forms = tiers(&batch.module, &batch.source);
        let probe = forms.web().ask(json!({ "probe": true }));
        assert_eq!(probe["valid"], true, "seed {seed}");
        for (k, f) in batch.functions.iter().enumerate() {
            // A helper runs when what calls it does.
            if !f.compiles || !(f.key.contains("/system[") || !f.calls.is_empty()) {
                continue;
            }
            let (code, web) = (
                fuzzed(&forms, &batch, k, Form::Jit),
                fuzzed(&forms, &batch, k, Form::Wasm),
            );
            assert_eq!(
                web,
                code,
                "WebAssembly, then machine code: {}",
                batch.describe(k)
            );
            functions += 1;
            runs += web.len();
            faults += web.iter().filter(|r| r.1.is_some()).count();
        }
    }
    println!("{functions} functions, {runs} runs, {faults} faults, no difference");
    assert!(functions >= 2000, "{functions}");
    // Most runs end without a fault, so most compare columns and results.
    assert!(faults * 2 < runs, "{faults} faults in {runs} runs");
}

#[test]
fn the_deepest_function_the_typer_takes_is_typed_and_lowered_on_a_browser_engine_s_stack() {
    // A sum of `terms` terms nests once per term; one more function is typed when it is
    // not too deep.
    let sum = |terms: usize| {
        let sum = vec!["a.x(i)"; terms].join(" + ");
        format!(
            "import {{ component, f64, system }} from \"luna\";\n\
             const A = component(\"t.deep::A\", {{ x: f64, y: f64 }});\n\
             export function load() {{\n  system({{ name: \"t.deep.s\", query: {{ write: [A] }}, run(chunk) {{\n    \
             const a = chunk.write(A);\n    for (let i = 0; i < chunk.len; i++) a.setY(i, {sum});\n  }} }});\n}}\n"
        )
    };
    let forms = tiers("t.small", &sum(1));
    // How many functions are typed; `u32::MAX` when the module is refused before typing.
    let count = |source: &str| forms.web().ask(json!({ "lower": source }))["typed"].clone();
    let typed = |terms: usize| count(&sum(terms)) == 1;
    let deepest = (1..=luna_tsc::NESTING).rev().find(|&n| typed(n));
    let deepest = deepest.expect("a sum the typer takes");
    assert!(deepest + 8 >= luna_tsc::NESTING, "{deepest} terms");
    // One term deeper than the typer takes: parsed, then left untyped by the typer.
    assert_eq!(count(&sum(luna_tsc::NESTING + 1)), 0);
    assert_eq!(count("export function load( {"), u32::MAX);
}

/// Whether node's engine takes `bytes` as a WebAssembly module.
fn node_validates(bytes: &[u8]) -> bool {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/jit-standin");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("validate-{}.wasm", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    let node = std::env::var("LUNA_NODE").unwrap_or_else(|_| "node".into());
    let script =
        "process.exit(WebAssembly.validate(require('fs').readFileSync(process.argv[1])) ? 0 : 1)";
    let status = std::process::Command::new(&node)
        .args(["-e", script])
        .arg(&path)
        .status();
    let _ = std::fs::remove_file(&path);
    status
        .unwrap_or_else(|e| panic!("running `{node}`: {e}"))
        .success()
}

#[test]
fn a_function_with_more_locals_than_a_browser_takes_and_its_callers_are_taken_out_of_the_module() {
    // `big` has one local per sine; the handler `big` calls it, `small` does not.
    let line = vec!["Math.sin(a)"; 100].join(" + ");
    let lines = vec![format!("  s += {line};\n"); 510].concat();
    let handler = |name: &str, result: &str| {
        format!(
            "  capability({{ id: \"t_big.{name}\", effects: \"mutating\", summary: \"Test.\", \
             args: {{ a: \"number\" }} }}, (cx, {{ a }}) => ({{ v: {result} }}));\n"
        )
    };
    let source = format!(
        "import {{ capability }} from \"luna\";\nfunction big(a) {{\n  let s = 0;\n{lines}  return s;\n}}\n\
         export function load() {{\n{}{}}}\n",
        handler("big", "big(a)"),
        handler("small", "a + 1")
    );
    let module = luna_tsc::Module {
        name: "t.big".into(),
        files: vec![("main.js".into(), source)],
        contracts: Vec::new(),
        provides: Vec::new(),
    };
    let typed = luna_tsc::typed(&module, IDS).unwrap();
    let mut lowered = luna_jit::lower::lower(&typed, IDS, luna_jit::flat::T::I32).unwrap();
    assert!(!node_validates(&luna_jit::wasm::module(&lowered, false)));
    let description: serde_json::Value = serde_json::from_str(&typed.description).unwrap();
    let key = |k: usize| {
        let all = description["functions"].as_array().unwrap().iter();
        let f = all.clone().find(|f| f["id"] == IDS + k as u32).unwrap();
        f["key"].as_str().unwrap().to_string()
    };
    let refused: Vec<(String, String)> = (luna_jit::wasm::refuse(&mut lowered).into_iter())
        .map(|(k, why)| (key(k), why))
        .collect();
    assert_eq!(
        refused,
        [
            (
                "main.js#big".into(),
                "51005 locals, more than a browser takes".into()
            ),
            (
                "main.js#load/capability[t_big.big]".into(),
                "calls a function too large for a browser".into()
            )
        ]
    );
    assert!(node_validates(&luna_jit::wasm::module(&lowered, false)));
}

#[test]
fn the_module_imports_the_engine_s_memory_shared_when_the_engine_s_is() {
    let empty = luna_jit::flat::Lowered {
        funcs: Vec::new(),
        entries: Vec::new(),
        texts: Vec::new(),
    };
    // Which memories node instantiates the module with: not shared, shared.
    let takes = |shared: bool| {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/jit-standin");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("shared-{shared}-{}.wasm", std::process::id()));
        std::fs::write(&path, luna_jit::wasm::module(&empty, shared)).unwrap();
        let script = r#"
const m = new WebAssembly.Module(require("fs").readFileSync(process.argv[1]));
const table = new WebAssembly.Table({ initial: 1, element: "anyfunc" });
const base = new WebAssembly.Global({ value: "i32", mutable: false }, 0);
const takes = (shared) => {
  const memory = new WebAssembly.Memory({ initial: 1, maximum: 16, shared });
  try { new WebAssembly.Instance(m, { env: { memory, table, base } }); return true; } catch { return false; }
};
console.log(JSON.stringify([takes(false), takes(true)]));
"#;
        let node = std::env::var("LUNA_NODE").unwrap_or_else(|_| "node".into());
        let out = std::process::Command::new(&node)
            .args(["-e", script])
            .arg(&path)
            .output();
        let _ = std::fs::remove_file(&path);
        let out = out.unwrap_or_else(|e| panic!("running `{node}`: {e}"));
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        serde_json::from_str::<[bool; 2]>(text.trim())
            .unwrap_or_else(|e| panic!("{e}: {text}{}", String::from_utf8_lossy(&out.stderr)))
    };
    assert_eq!(takes(false), [true, false]);
    assert_eq!(takes(true), [false, true]);
}

#[test]
fn arena_records_arrays_and_maps_lower_to_the_imported_runtime_calls() {
    heap_operations();
}

#[test]
fn try_finally_runs_finally_on_both_paths_in_webassembly() {
    try_paths();
}

#[test]
fn module_cells_written_by_webassembly_are_seen_through_the_cell_block() {
    module_cells();
}

//! The native lowering: each operation of the typed IR, lowered through Cranelift, gives the
//! bits the Rust the emitter writes for it gives, and faults at the same sites.

mod common;

use common::*;
use luna_tsc::fuzz::{EDGES, OPERATORS, edge_value};

/// The form compared with the emitted Rust.
const OTHER: Form = Form::Jit;

include!("common/cases.rs");

#[test]
fn every_ir_operation_lowers_and_gives_the_emitted_rust_s_bits() {
    let ran = every_operation(&|_| true);
    assert_eq!(ran.len(), OPERATORS.len() + F32_OPS.len() - 1);
}

#[test]
fn every_construct_lowers_and_does_what_the_emitted_rust_does() {
    every_construct();
}

#[test]
fn a_fault_in_generated_code_names_the_site_the_emitted_rust_names() {
    fault_sites();
}

#[test]
fn the_deepest_function_the_typer_takes_lowers_compiles_and_runs_on_a_1_mib_stack() {
    // A sum of `terms` terms, which nests once per term.
    let source = |terms: usize| {
        let sum = vec!["a.x(i)"; terms].join(" + ");
        format!(
            "import {{ component, f64, system }} from \"luna\";\n\
             const A = component(\"t.deep::A\", {{ x: f64, y: f64 }});\n\
             export function load(): void {{\n  system({{ name: \"t.deep.s\", query: {{ write: [A] }}, run(chunk) {{\n    \
             const a = chunk.write(A);\n    for (let i = 0; i < chunk.len; i++) a.setY(i, {sum});\n  }} }});\n}}\n"
        )
    };
    let key = "main.ts#load/system[t.deep.s].run";
    let small = |f: Box<dyn FnOnce() -> Option<Vec<u8>> + Send>| {
        let thread = std::thread::Builder::new().stack_size(1 << 20).spawn(f);
        thread.unwrap().join().unwrap()
    };
    // What the system leaves of a row (1.5, 0) as machine code and as WebAssembly, when the
    // typer takes it: typed, lowered for both and compiled on the small stack.
    let run = |terms: usize, form: Form| {
        small(Box::new(move || {
            let module = luna_tsc::Module {
                name: "t.deep".into(),
                files: vec![("main.ts".into(), source(terms))],
                contracts: Vec::new(),
                provides: Vec::new(),
            };
            let typed = luna_tsc::typed(&module, IDS).unwrap();
            // The description lists the functions that run interpreted too, with why.
            let compiled = (typed.report.functions.iter())
                .any(|e| e.key == key && e.form == luna_tsc::Form::Compiled);
            compiled.then(|| {
                let forms = tiers("t.deep", &source(terms));
                let mut row = 1.5f64.to_le_bytes().to_vec();
                row.extend([0; 8]);
                let mut columns = [row];
                let status = forms.run(form, key, &mut World::default(), 1, &mut columns);
                assert_eq!(status, 0);
                columns[0].clone()
            })
        }))
    };
    let deepest = (1..=luna_tsc::NESTING)
        .rev()
        .find(|&n| run(n, Form::Jit).is_some());
    let deepest = deepest.expect("a sum the typer takes");
    assert!(deepest + 8 >= luna_tsc::NESTING, "{deepest} terms");
    let mut row = 1.5f64.to_le_bytes().to_vec();
    row.extend((1.5 * deepest as f64).to_le_bytes());
    assert_eq!(run(deepest, Form::Jit), Some(row.clone()));
    assert_eq!(run(deepest, Form::Wasm), Some(row));
}

#[test]
fn arena_records_arrays_and_maps_lower_to_the_runtime_s_calls() {
    heap_operations();
}

#[test]
fn try_finally_runs_finally_on_both_paths_and_a_rethrow_faults_at_its_throw() {
    try_paths();
}

#[test]
fn a_closure_s_captures_are_read_from_the_capture_record() {
    closure_captures();
}

#[test]
fn module_cells_written_by_generated_code_are_seen_through_the_cell_block() {
    module_cells();
}

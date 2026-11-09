fn module(run: &str) -> String {
    format!(
        "import {{ component, system, f32 }} from \"luna\";\n\
         export const P = component(\"bench::Pos\", {{ x: f32, y: f32, z: f32 }});\n\
         export function load(): void {{\n  system({{ name: \"t\", query: {{ write: [P] }}, run(chunk) {{\n{run}\n  }} }});\n}}\n"
    )
}

#[test]
fn the_bench_module_translates() {
    let code = ts2rs::translate(tsjs::BENCH_TS).unwrap();
    assert!(code.contains("fn sys_0("), "{code}");
    assert!(code.contains("SysDesc { name: \"bench.read\".into()"));
}

#[test]
fn a_loop_counter_stays_an_integer() {
    let code = ts2rs::translate(&module(
        "const p = chunk.write(P); for (let i = 0; i < chunk.len; i++) p.setX(i, 1);",
    ))
    .unwrap();
    assert!(code.contains("let mut v1_i: i64 = 0i64;"), "{code}");
}

#[test]
fn a_variable_given_an_integer_and_a_fraction_is_a_float() {
    let code = ts2rs::translate(&module("let s = 0; s += 0.5; return s;")).unwrap();
    assert!(code.contains("let mut v0_s: f64"), "{code}");
}

#[test]
fn negating_an_integer_gives_a_float_so_minus_zero_survives() {
    let code = ts2rs::translate(&module(
        "const p = chunk.write(P); const z = 0; p.setX(0, -z);",
    ))
    .unwrap();
    assert!(code.contains("(-((v1_z) as f64))"), "{code}");
}

#[test]
fn a_closure_is_rejected_with_its_position() {
    let e = ts2rs::translate(&module("const f = () => 1; return f();")).unwrap_err();
    assert!(
        e.contains("bench.ts:5:") && e.contains("not in the subset"),
        "{e}"
    );
}

#[test]
fn a_string_is_rejected() {
    let e = ts2rs::translate(&module("const s = \"a\"; return 0;")).unwrap_err();
    assert!(e.contains("not in the subset"), "{e}");
}

#[test]
fn writing_a_read_term_is_rejected() {
    let src = module("const p = chunk.read(P); p.setX(0, 1);").replace("write: [P]", "read: [P]");
    let e = ts2rs::translate(&src).unwrap_err();
    assert!(e.contains("read term"), "{e}");
}

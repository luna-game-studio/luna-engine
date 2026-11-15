//! The typer: what luna proves about a module's values, what it compiles, and why the rest runs
//! interpreted. Types come from luna's declarations and proofs, never from annotations.

use luna_tsc::{Form, Module, Output, Reason};

/// The module `t.typing` with `main` as its only file.
fn compile(main: &str) -> Output {
    try_compile(main).unwrap_or_else(|e| panic!("{e}"))
}

fn try_compile(main: &str) -> Result<Output, String> {
    luna_tsc::compile(&Module {
        name: "t.typing".into(),
        files: vec![("main.ts".into(), main.into())],
        contracts: Vec::new(),
        provides: vec![table()],
    })
}

/// `t.typing.v1`, which the module may provide: `peek` from any chunk and `poke` from
/// exclusive code, each taking an entity and giving a number.
fn table() -> serde_json::Value {
    let input = serde_json::json!({ "name": "t.typing.v1::In", "size": 8, "align": 8,
        "fields": [{ "name": "e", "offset": 0, "kind": "entity", "count": 1 }] });
    let output = serde_json::json!({ "name": "t.typing.v1::Out", "size": 8, "align": 8,
        "fields": [{ "name": "v", "offset": 0, "kind": "f64", "count": 1 }] });
    serde_json::json!({ "api": { "name": "t.typing.v1" }, "functions": [
        { "name": "peek", "thread": "chunk", "input": input, "output": output },
        { "name": "poke", "thread": "exclusive", "input": input, "output": output },
    ] })
}

/// A module whose system `t.typing.step` runs `body` over `query`, with the components
/// `P { x: f64, y: f64 }`, `U { a: u32, b: u32 }` and `F { x: f32, y: f32 }`.
fn system(query: &str, body: &str) -> String {
    format!(
        r#"import {{ component, f32, f64, system, u32 }} from "luna";
import type {{ Chunk }} from "luna";
const P = component("t.typing::P", {{ x: f64, y: f64 }});
const U = component("t.typing::U", {{ a: u32, b: u32 }});
const F = component("t.typing::F", {{ x: f32, y: f32 }});
export function load(): void {{
  system({{
    name: "t.typing.step",
    query: {query},
    run(chunk: Chunk) {{
{body}
    }},
  }});
}}
"#
    )
}

const STEP: &str = "main.ts#load/system[t.typing.step].run";

fn compiled(out: &Output, key: &str) -> String {
    let e = out
        .entry(key)
        .unwrap_or_else(|| panic!("no {key} in {:?}", out.report));
    assert_eq!(e.form, Form::Compiled, "{key}: {:?} {}", e.reason, e.detail);
    out.function(key).unwrap().to_string()
}

/// Function `key`'s reason and detail; it must run interpreted.
fn interpreted(out: &Output, key: &str) -> (Reason, String) {
    let e = out
        .entry(key)
        .unwrap_or_else(|| panic!("no {key} in {:?}", out.report));
    assert_eq!(e.form, Form::Interpreted, "{key} compiled");
    (e.reason.unwrap(), e.detail.clone())
}

/// Where `needle` is in `hay`.
fn at(hay: &str, needle: &str) -> usize {
    hay.find(needle)
        .unwrap_or_else(|| panic!("no `{needle}` in {hay}"))
}

#[test]
fn a_loop_index_below_chunk_len_is_an_integer_and_its_row_reads_have_no_bounds_check() {
    let out = compile(&system(
        "{ write: [P] }",
        "      const p = chunk.write(P);
      for (let i = 0; i < chunk.len; i++) {
        p.setX(i, p.x(i) + p.y(i));
      }",
    ));
    let rust = compiled(&out, STEP);
    assert_eq!(out.type_of(STEP, "i"), Some("index"));
    assert!(rust.contains("for l_i in 0..chunk.len()"), "{rust}");
    assert!(
        rust.contains("[l_i].x") && rust.contains("[l_i].y"),
        "{rust}"
    );
    assert!(!rust.contains(".get("), "{rust}");
}

#[test]
fn u32_times_u32_stays_a_double_and_its_store_wraps_as_a_typed_array_store() {
    let out = compile(&system(
        "{ write: [U] }",
        "      const u = chunk.write(U);
      for (let i = 0; i < chunk.len; i++) {
        const v = u.a(i) * u.b(i);
        u.setA(i, v);
      }",
    ));
    let rust = compiled(&out, STEP);
    assert_eq!(out.type_of(STEP, "v"), Some("num"));
    assert!(
        rust.contains("let l_v: f64 = (f64::from(t0[l_i].a) * f64::from(t0[l_i].b));"),
        "{rust}"
    );
    assert!(rust.contains("t0[l_i].a = rt::to_uint32(l_v);"), "{rust}");
}

#[test]
fn fround_of_f32_operands_is_f32_arithmetic() {
    let out = compile(&system(
        "{ write: [F] }",
        "      const f = chunk.write(F);
      for (let i = 0; i < chunk.len; i++) {
        const s = Math.fround(f.x(i) * f.y(i));
        const d = Math.fround(f.x(i) * 2);
        f.setX(i, s);
        f.setY(i, d);
      }",
    ));
    let rust = compiled(&out, STEP);
    assert_eq!(out.type_of(STEP, "s"), Some("f32"));
    assert_eq!(out.type_of(STEP, "d"), Some("f32"));
    assert!(
        rust.contains("let l_s: f32 = (t0[l_i].x * t0[l_i].y);"),
        "{rust}"
    );
    // A double operand: the product in f64, then rounded once.
    assert!(
        rust.contains("let l_d: f32 = ((f64::from(t0[l_i].x) * 2.0_f64) as f32);"),
        "{rust}"
    );
    // A float store makes a NaN the NaN literal.
    assert!(rust.contains("t0[l_i].x = rt::store_f32(l_s);"), "{rust}");
}

#[test]
fn bit_operators_give_int32() {
    let out = compile(&system(
        "{ write: [U] }",
        "      const u = chunk.write(U);
      for (let i = 0; i < chunk.len; i++) {
        const a = u.a(i) | 0;
        const b = u.b(i) >>> 1;
        const c = ~a ^ (b << 3);
        u.setA(i, c);
        u.setB(i, b);
      }",
    ));
    let rust = compiled(&out, STEP);
    assert_eq!(out.type_of(STEP, "a"), Some("int32"));
    assert_eq!(out.type_of(STEP, "b"), Some("uint32"));
    assert_eq!(out.type_of(STEP, "c"), Some("int32"));
    assert!(
        rust.contains("let l_a: i32 = (rt::to_int32(f64::from(t0[l_i].a)) | 0);")
            || rust.contains("rt::to_int32(f64::from(t0[l_i].a))"),
        "{rust}"
    );
    assert!(rust.contains(".wrapping_shr("), "{rust}");
    // An int32 stored in a u32 field wraps as ToUint32 does.
    assert!(
        rust.contains("t0[l_i].a = (l_c).cast_unsigned();"),
        "{rust}"
    );
    assert!(rust.contains("t0[l_i].b = l_b;"), "{rust}");
}

#[test]
fn an_annotation_never_changes_a_type_and_a_disagreeing_one_warns() {
    let out = compile(&system(
        "{ write: [P] }",
        "      const p = chunk.write(P);
      for (let i = 0; i < chunk.len; i++) {
        const k: number = i;
        const s: string = p.y(i);
        p.setX(i, k + s);
      }",
    ));
    compiled(&out, STEP);
    assert_eq!(out.type_of(STEP, "k"), Some("index"));
    assert_eq!(out.type_of(STEP, "s"), Some("num"));
    let annotated: Vec<&String> = out
        .warnings
        .iter()
        .filter(|w| w.contains("annotated"))
        .collect();
    assert_eq!(annotated.len(), 1, "{:?}", out.warnings);
    assert!(
        annotated[0].starts_with("main.ts:14:15: 's' is annotated string, luna says number"),
        "{}",
        annotated[0]
    );
}

#[test]
fn as_any_and_non_null_keep_a_function_interpreted_unless_luna_proves_them() {
    let out = compile(&system(
        "{ write: [P] }",
        "      const p = chunk.write(P);
      for (let i = 0; i < chunk.len; i++) {
        p.setX(i, (p.y(i) as any) + 1);
      }",
    ));
    let (reason, detail) = interpreted(&out, STEP);
    assert_eq!(reason, Reason::Unsound);
    assert!(detail.contains("'as' at main.ts:13:20"), "{detail}");

    let out = compile(
        r#"import { api, capability, component, f64 } from "luna";
import type { ApiContext, CapabilityContext, Entity } from "luna";
const P = component("t.typing::P", { x: f64, y: f64 });
export function load(): void {
  capability({ id: "t.typing.x", args: { e: "entity" } }, (cx: CapabilityContext, { e }: { e: Entity }) => {
    return { x: cx.registry.get(e, P)!.x };
  });
  api.provide("t.typing.v1", {
    peek(cx: ApiContext, { e }: { e: Entity }) {
      return { v: cx.registry.get(e, P)?.x ?? 0 };
    },
    poke(cx: ApiContext, { e }: { e: Entity }) {
      cx.commands!.insert(e, P, { x: 1 });
      return { v: 1 };
    },
  });
}
"#,
    );
    let (reason, detail) = interpreted(&out, "main.ts#load/capability[t.typing.x]");
    assert_eq!(reason, Reason::Unsound);
    assert!(detail.contains("'!' at main.ts:6:17"), "{detail}");
    compiled(&out, "main.ts#load/api[t.typing.v1].peek");
    let rust = compiled(&out, "main.ts#load/api[t.typing.v1].poke");
    assert!(rust.contains("cx.insert("), "{rust}");
}

#[test]
fn eval_of_a_string_new_function_and_function_fail_the_build_with_their_position() {
    for (line, at) in [
        ("  eval(\"1 + 1\");", "main.ts:3:3: `eval` of a string"),
        (
            "  const f = new Function(\"return 1\");",
            "main.ts:3:13: `Function`",
        ),
        (
            "  const g = Function(\"return 1\");",
            "main.ts:3:13: `Function`",
        ),
    ] {
        let e = try_compile(&format!(
            "export function load(): void {{\n  const x = 1;\n{line}\n}}\n"
        ))
        .err()
        .unwrap_or_else(|| panic!("{line} built"));
        assert!(e.starts_with(at), "{e}");
    }
    // A binding of the module named `eval` is not the global.
    try_compile(
        "function eval(x: number) { return x; }\nexport function load(): void { eval(1); }\n",
    )
    .unwrap();
}

#[test]
fn a_helper_called_with_two_types_is_interpreted_as_polymorphic() {
    let out = compile(&format!(
        "{}function note(x: number | boolean): void {{}}\n",
        system(
            "{ read: [P] }",
            "      const p = chunk.read(P);
      for (let i = 0; i < chunk.len; i++) {
        note(p.x(i));
        note(p.y(i) > 0);
      }",
        )
    ));
    let (reason, detail) = interpreted(&out, "main.ts#note");
    assert_eq!(reason, Reason::Polymorphic);
    assert!(
        detail.contains("(number) at main.ts:13:9") && detail.contains("(boolean) at main.ts:14:9"),
        "{detail}"
    );
}

#[test]
fn using_the_result_of_an_interpreted_function_keeps_the_caller_interpreted() {
    let module = system(
        "{ write: [P] }",
        "      const p = chunk.write(P);
      for (let i = 0; i < chunk.len; i++) {
        p.setX(i, twice(p.y(i)));
      }",
    );
    let out = compile(&format!(
        "{module}function twice(x: number): number {{ return [x, x].length; }}\n"
    ));
    assert_eq!(interpreted(&out, "main.ts#twice").0, Reason::Construct);
    let (reason, detail) = interpreted(&out, STEP);
    assert_eq!(reason, Reason::UntypedResult);
    assert!(detail.contains("'twice'"), "{detail}");
    // Once it compiles, so does its caller.
    let out = compile(&format!(
        "{module}function twice(x: number): number {{ return x * 2; }}\n"
    ));
    compiled(&out, "main.ts#twice");
    let rust = compiled(&out, STEP);
    assert!(
        rust.contains("t0[l_i].x = rt::store_f64(f1_twice(cx, &Cap1 {  }, t0[l_i].y)?);"),
        "{rust}"
    );
}

#[test]
fn operands_are_evaluated_in_source_order() {
    // `a[l_i] += f()` of an array compiles with arrays; here the same order on a column and a
    // local: the left operand is read before `f` runs, and arguments run left to right.
    let out = compile(&format!(
        "{}function f(x: number): number {{ return x + 1; }}\nfunction g(x: number): number {{ return x * 2; }}\n",
        system(
            "{ write: [P] }",
            "      const p = chunk.write(P);
      for (let i = 0; i < chunk.len; i++) {
        let a = p.x(i);
        a += f(a);
        p.setY(i, p.y(i) + g(a) - f(a));
      }",
        )
    ));
    let rust = compiled(&out, STEP);
    assert!(
        rust.contains("l_a = (l_a + f1_f(cx, &Cap1 {  }, l_a)?);"),
        "{rust}"
    );
    let store = &rust[at(&rust, "t0[l_i].y = ")..];
    let (read, g, f) = (
        at(store, "t0[l_i].y +"),
        at(store, "f2_g("),
        at(store, "f1_f("),
    );
    assert!(read < g && g < f, "{store}");
}

#[test]
fn math_hypot_is_the_runtime_s_hypot_compiled_in_its_own_crate() {
    // libm's `hypot`, copied into a module's crate where every call of a codegen unit passes
    // -0 as `y`, compiles to a function that returns 0.
    let out = compile(&system(
        "{ write: [P] }",
        "      const p = chunk.write(P);
      for (let i = 0; i < chunk.len; i++) {
        p.setX(i, Math.hypot(p.y(i), -0));
      }",
    ));
    let rust = compiled(&out, STEP);
    assert!(
        rust.contains("t0[l_i].x = rt::store_f64(rt::hypot(t0[l_i].y, (-0.0_f64)));"),
        "{rust}"
    );
}

/// Runs `f` on a thread with a 1 MiB stack, half of what a thread gets by default.
fn on_a_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let thread = std::thread::Builder::new().stack_size(1 << 20).spawn(f);
    thread.unwrap().join().unwrap()
}

/// The module whose system stores a sum of `terms` terms, which nests once per term.
fn sum(terms: usize) -> String {
    let sum = vec!["p.x(i)"; terms].join(" + ");
    let body =
        format!("const p = chunk.write(P);\nfor (let i = 0; i < chunk.len; i++) p.setY(i, {sum});");
    system("{ write: [P] }", &body)
}

#[test]
fn a_function_nested_deeper_than_the_typer_follows_runs_interpreted_and_says_so() {
    // Far past the bound: the typer stops there, on any stack.
    let out = on_a_small_stack(|| compile(&sum(2000)));
    let e = out.entry(STEP).unwrap();
    assert_eq!(
        (e.form, e.reason),
        (Form::Interpreted, Some(Reason::Construct))
    );
    let bound = format!("nested deeper than {} levels", luna_tsc::NESTING);
    assert!(e.detail.contains(&bound), "{}", e.detail);
    // The deepest sum it takes is typed and emitted on that stack too, and is as deep as
    // the bound says.
    let compiles = |terms: usize| {
        let out = on_a_small_stack(move || compile(&sum(terms)));
        out.form(STEP) == Some(Form::Compiled)
    };
    let deepest = (1..=luna_tsc::NESTING).rev().find(|&n| compiles(n));
    let deepest = deepest.expect("a sum that compiles");
    assert!(deepest + 8 >= luna_tsc::NESTING, "{deepest} terms");
    assert!(!compiles(deepest + 1));
}

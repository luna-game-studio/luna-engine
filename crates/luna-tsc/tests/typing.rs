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
    })
}

/// `t.typing.v1`, which a module may declare after its `load` to provide it: `peek` from any
/// chunk and `poke` from exclusive code, each taking an entity and giving a number. Its file
/// imports `api`, `entity`, `f64` and `record`.
const TABLE: &str = r#"
const In = record("t.typing.v1::In", { e: entity });
const Out = record("t.typing.v1::Out", { v: f64 });
const TypingV1 = api("t.typing.v1", { minor: 0 }, {
  peek: { since: 0, thread: "chunk", input: In, output: Out },
  poke: { since: 0, thread: "exclusive", input: In, output: Out },
});
"#;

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
        &(r#"import { api, capability, component, entity, f64, record } from "luna";
import type { ApiContext, CapabilityContext, Entity } from "luna";
const P = component("t.typing::P", { x: f64, y: f64 });
export function load(): void {
  capability({ id: "t.typing.x", args: { e: "entity" } }, (cx: CapabilityContext, { e }: { e: Entity }) => {
    return { x: cx.registry.get(e, P)!.x };
  });
  api.provide(TypingV1, {
    peek(cx: ApiContext, { e }: { e: Entity }) {
      return { v: cx.registry.get(e, P)?.x ?? 0 };
    },
    poke(cx: ApiContext, { e }: { e: Entity }) {
      cx.commands!.insert(e, P, { x: 1 });
      return { v: 1 };
    },
  });
}
"#
        .to_string()
            + TABLE),
    );
    let (reason, detail) = interpreted(&out, "main.ts#load/capability[t.typing.x]");
    assert_eq!(reason, Reason::Unsound);
    assert!(detail.contains("'!' at main.ts:6:17"), "{detail}");
    compiled(&out, "main.ts#load/api[t.typing.v1].peek");
    let rust = compiled(&out, "main.ts#load/api[t.typing.v1].poke");
    assert!(rust.contains("cx.insert("), "{rust}");
}

#[test]
fn luna_tsc_types_api_provide_from_the_declaration() {
    let out = compile(
        r#"import { api, component, entity, f64, record, u32 } from "luna";
import type { ApiContext, Entity } from "luna";
const P = component("t.decl::P", { x: f64 });
const Ref = record("t.decl.v1::Ref", { e: entity, n: u32 });
export const DeclV1 = api("t.decl.v1", { minor: 0 }, {
  /** Reads `x` of `e`, plus `n`. */
  read: { since: 0, thread: "chunk", status: ["OK"], input: Ref, output: record("t.decl.v1::X", { x: f64 }) },
});
export function load(): void {
  api.provide(DeclV1, {
    read(cx: ApiContext, { e, n }: { e: Entity; n: number }) {
      const x = cx.registry.get(e, P)?.x ?? 0;
      return { x: x + n };
    },
  });
}
"#,
    );
    let key = "main.ts#load/api[t.decl.v1].read";
    compiled(&out, key);
    assert_eq!(out.type_of(key, "x"), Some("num"));
}

#[test]
fn an_entry_of_a_table_luna_cannot_read_runs_interpreted_with_the_reason() {
    let module = |fields: &str| {
        format!(
            r#"import {{ api, f64, record, u32 }} from "luna";
import type {{ ApiContext }} from "luna";
const base = {{ n: u32 }};
const In = record("t.spread::In", {fields});
const Out = record("t.spread::Out", {{ x: f64 }});
const T = api("t.spread.v1", {{ minor: 0 }}, {{
  read: {{ since: 0, thread: "chunk", input: In, output: Out }},
}});
export function load(): void {{
  api.provide(T, {{ read(cx: ApiContext, {{ n }}: {{ n: number }}) {{ return {{ x: n }}; }} }});
}}
"#
        )
    };
    let key = "main.ts#load/api[t.spread.v1].read";
    compiled(&compile(&module("{ n: u32 }")), key);
    let (reason, detail) = interpreted(&compile(&module("{ ...base }")), key);
    assert_eq!(reason, Reason::Construct);
    assert!(detail.contains("spread"), "{detail}");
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
        "{module}function twice(x: number): number {{ return `${{x}}`.length; }}\n"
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
        rust.contains("t0[l_i].x = rt::store_f64(f1_twice(cx, hp, &Cap1 {  }, t0[l_i].y)?);"),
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
        rust.contains("l_a = (l_a + f1_f(cx, hp, &Cap1 {  }, l_a)?);"),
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

#[test]
fn a_record_written_after_it_is_stored_in_a_map_is_written_in_the_map() {
    let out = compile(&system(
        "{ read: [P] }",
        "      const seen = new Map<number, { x: number; y: number }>();
      for (let i = 0; i < chunk.len; i++) {
        const e = chunk.entity(i);
        const r = seen.get(e) ?? chunk.get(e, P);
        if (!r) continue;
        seen.set(e, r);
        r.x = r.x + 1;
      }
      for (const [k, v] of seen) chunk.commands.insert(k, P, v);",
    ));
    let rust = compiled(&out, STEP);
    // The record is one object of the call's heap, which the map and the local both name.
    assert_eq!(
        out.type_of(STEP, "r"),
        Some("object { x: number; y: number } | undefined")
    );
    assert_eq!(
        out.type_of(STEP, "seen"),
        Some("Map<num, object { x: number; y: number }>")
    );
    assert!(
        rust.contains("(l_r).x.set(((l_r).x.get() + 1.0_f64));"),
        "{rust}"
    );
    // The record `chunk.get` gives becomes an object where it may be stored.
    let get = at(&rust, "cx.read::<P>");
    assert!(rust[get..].contains("hp.alloc("), "{rust}");
}

#[test]
fn a_record_that_is_only_read_stays_a_value() {
    let out = compile(&system(
        "{ write: [P] }",
        "      const p = chunk.write(P);
      for (let i = 0; i < chunk.len; i++) {
        const r = chunk.get(chunk.entity(i), P);
        if (!r) continue;
        p.setX(i, r.x + r.y);
      }",
    ));
    let rust = compiled(&out, STEP);
    assert_eq!(out.type_of(STEP, "r"), Some("P | undefined"));
    assert!(!rust.contains("hp.alloc"), "{rust}");
}

#[test]
fn an_input_record_written_through_another_name_is_one_object_of_the_heap() {
    let out = compile(
        &(r#"import { api, entity, f64, record } from "luna";
import type { ApiContext, Entity } from "luna";
export function load(): void {
  api.provide(TypingV1, {
    peek(cx: ApiContext, input: { e: Entity }) {
      return { v: input.e };
    },
    poke(cx: ApiContext, input: { e: Entity }) {
      const other = input;
      other.e = input.e;
      return { v: input.e };
    },
  });
}
"#
        .to_string()
            + TABLE),
    );
    // Only read: the record the host handed over, by value.
    let rust = compiled(&out, "main.ts#load/api[t.typing.v1].peek");
    assert!(!rust.contains("hp.alloc("), "{rust}");
    let rust = compiled(&out, "main.ts#load/api[t.typing.v1].poke");
    assert!(
        rust.contains("let l_input: &'h Object")
            && rust.contains("= ({ let __t1 = input; hp.alloc("),
        "{rust}"
    );
    assert!(rust.contains("let l_other: &'h Object"), "{rust}");
    assert!(rust.contains(" = l_input;"), "{rust}");
}

#[test]
fn an_array_element_is_written_only_where_luna_proves_the_index() {
    let body = |write: &str| {
        system(
            "{ write: [P] }",
            &format!(
                "      const p = chunk.write(P);
      const xs = [1, 2, 3];
      let n = 0;
      for (let i = 0; i < chunk.len; i++) {{
        const x = p.x(i);
        {write}
        p.setX(i, xs.length + n);
      }}"
            ),
        )
    };
    let out = compile(&body("if (n < xs.length) xs[n++] = x;"));
    let rust = compiled(&out, STEP);
    assert_eq!(out.type_of(STEP, "xs"), Some("num[]"));
    assert!(rust.contains(".set(__o1, "), "{rust}");
    // Past the end an array of numbers would get holes, which it cannot hold.
    let out = compile(&body("xs[n++] = x;"));
    let (reason, detail) = interpreted(&out, STEP);
    assert_eq!(reason, Reason::Unsound, "{detail}");
    assert!(detail.contains("main.ts:16:9"), "{detail}");
}

#[test]
fn an_event_is_read_only_by_the_number_a_loop_over_its_events_counts() {
    let code = |read: &str| {
        format!(
            r#"import {{ channel, component, f64, system }} from "luna";
import type {{ Chunk }} from "luna";

const P = component("t.typing::P", {{ x: f64, y: f64 }});
const Hit = channel("t.typing::Hit", {{ amount: f64 }});

export function load(): void {{
  system({{ name: "t.typing.step", stage: "fixed", query: {{ write: [P] }}, readsEvents: [Hit],
    run(chunk: Chunk) {{
      const p = chunk.write(P);
      const hits = chunk.events(Hit, 0), more = chunk.events(Hit, hits.next);
      for (let r = 0; r < chunk.len; r++) {{
        let sum = more.len;
        for (let i = 0; i < hits.len; i++) {{
          {read}
        }}
        p.setX(r, sum);
      }}
    }},
  }});
}}
"#
        )
    };
    let out = compile(&code("sum += hits.amount(i) + hits.seq(i);"));
    let rust = compiled(&out, STEP);
    assert!(
        rust.contains("l_hits.record(l_i as usize)?.amount"),
        "{rust}"
    );
    // Events of the same name read inside the loop are another read's.
    let again = "const hits = chunk.events(Hit, 1); sum += hits.amount(i);";
    let (reason, detail) = interpreted(&compile(&code(again)), STEP);
    assert_eq!(reason, Reason::Unsound, "{detail}");
    // And the events have the one name that read them.
    let named = "{ const hits = more; sum += hits.amount(i); }";
    let (reason, detail) = interpreted(&compile(&code(named)), STEP);
    assert_eq!(reason, Reason::Construct, "{detail}");
    assert!(detail.contains("another name"), "{detail}");
    // A field named as one of the events' own properties is hidden by it.
    let hidden = code("sum += hits.amount(i);").replace("amount", "len");
    let (reason, detail) = interpreted(&compile(&hidden), STEP);
    assert_eq!(reason, Reason::Construct, "{detail}");
    // The number of one read's events proves nothing about another's, nor about the chunk's
    // rows; a row of the chunk proves nothing about the events.
    for read in [
        "sum += more.amount(i);",
        "sum += hits.amount(r);",
        "sum += hits.amount(0);",
        "sum += p.x(i);",
    ] {
        let out = compile(&code(read));
        let (reason, detail) = interpreted(&out, STEP);
        assert_eq!(reason, Reason::Unsound, "{read}: {detail}");
        assert!(detail.contains("main.ts:15:"), "{read}: {detail}");
    }
}

/// A module whose system `t.typing.step`, declared with `flags`, runs `body`; `count` is the
/// file's and `seen` is `load`'s.
fn counting(flags: &str, top: &str, body: &str) -> String {
    format!(
        r#"import {{ component, f64, system }} from "luna";
import type {{ Chunk }} from "luna";
const P = component("t.typing::P", {{ x: f64, y: f64 }});
let count = 0;
{top}
export function load(): void {{
  let seen = -1;
  system({{ name: "t.typing.step", query: {{ write: [P] }},{flags}
    run(chunk: Chunk) {{
      const p = chunk.write(P);
{body}
      for (let i = 0; i < chunk.len; i++) p.setX(i, count + seen);
    }},
  }});
}}
"#
    )
}

#[test]
fn a_captured_let_a_callback_writes_is_a_cell_of_the_module() {
    let out = compile(&counting(
        "",
        "",
        "      count += chunk.len;\n      seen++;",
    ));
    let rust = compiled(&out, STEP);
    assert!(rust.contains("cx.set_cell(0, 2, 0, __c)?;"), "{rust}");
    assert!(rust.contains("cx.cell(0, 2, 1)?"), "{rust}");
    let cells = r#""cells":[{"file":"main.ts","function":null,"name":"count"},{"file":"main.ts","function":"main.ts#load","name":"seen"}]"#;
    assert!(out.rust.contains(cells), "{}", out.rust);
    assert!(out.rust.contains(r#""cells":[0,1]"#), "{}", out.rust);
    // What a cell holds is a number: a binding assigned anything else is no cell.
    let out = compile(&counting("", "", "      count = chunk.len > 1;"));
    let (reason, detail) = interpreted(&out, STEP);
    assert_eq!(reason, Reason::Capture, "{detail}");
    assert!(
        detail.contains(
            "captures 'count', which is assigned after it is initialised and is no module cell"
        ),
        "{detail}"
    );
    // A use outside the module's functions is not a use of the cell: the binding stays one.
    let out = compile(&counting("", "count = 2;", "      count += 1;"));
    let (reason, detail) = interpreted(&out, STEP);
    assert_eq!(reason, Reason::Capture, "{detail}");
    assert!(
        detail.contains("captures 'count', which is assigned"),
        "{detail}"
    );
}

#[test]
fn a_binding_an_interpreted_function_assigns_a_non_number_is_no_cell() {
    // `note` runs interpreted, since it builds a string; what it stores in `count` is a boolean.
    let note = |value: &str| {
        format!(
            r#"export function note(s: string): void {{ count = {value}; }}
export function noted(): string {{ return `${{count}}`; }}"#
        )
    };
    let out = compile(&counting(
        "",
        &note("(s.length > 5) as any"),
        "      count++;",
    ));
    let (reason, detail) = interpreted(&out, STEP);
    assert_eq!(reason, Reason::Capture, "{detail}");
    assert!(
        detail.contains(
            "captures 'count', which is assigned after it is initialised and is no module cell"
        ),
        "{detail}"
    );
    assert!(!out.rust.contains(r#""name":"count""#), "{}", out.rust);
    // A number luna types from the interpreted function's own values keeps the cell.
    for value in ["7", "-count * 2", "Math.max(count, 3)"] {
        let out = compile(&counting("", &note(value), "      count++;"));
        compiled(&out, STEP);
        assert!(
            out.rust.contains(r#""name":"count""#),
            "{value}: {}",
            out.rust
        );
    }
    // So do increments anywhere; a destructuring write is no assignment luna types.
    let out = compile(&counting(
        "",
        "export function up(): void { count--; }",
        "      count++;",
    ));
    compiled(&out, STEP);
    let out = compile(&counting(
        "",
        "export function set(a: number[]): void { [count] = a; }",
        "      count++;",
    ));
    assert_eq!(interpreted(&out, STEP).0, Reason::Capture);
}

#[test]
fn a_let_of_load_after_a_registration_or_a_return_is_no_cell() {
    // `load` may end before the declaration runs, and the interpreter's reads then throw.
    let module = |before: &str, after: &str| {
        format!(
            r#"import {{ capability }} from "luna";
import type {{ CapabilityContext }} from "luna";
export function load(): void {{
{before}
  capability({{ id: "t.typing.bump", effects: "mutating", summary: "Adds one." }},
    (cx: CapabilityContext) => {{
    n += 1;
    return {{ n }};
  }});
{after}
}}
"#
        )
    };
    const BUMP: &str = "main.ts#load/capability[t.typing.bump]";
    let out = compile(&module("  let n = 0;", ""));
    compiled(&out, BUMP);
    for (before, after) in [
        ("", "  let n = 0;"),
        (
            "  const early = true;\n  if (early) return;\n  let n = 0;",
            "",
        ),
    ] {
        let out = compile(&module(before, after));
        let (reason, detail) = interpreted(&out, BUMP);
        assert_eq!(reason, Reason::Capture, "{before}{after}: {detail}");
        assert!(!out.rust.contains(r#""name":"n""#), "{}", out.rust);
    }
}

#[test]
fn an_element_or_the_length_of_a_record_s_array_field_is_read_without_an_array() {
    let code = r#"import { array, capability, component, f32 } from "luna";
import type { CapabilityContext, Entity } from "luna";
const Path = component("t.typing::Path", { at: array(f32, 3) });
export function load(): void {
  capability({ id: "t.typing.at", effects: "read_only", summary: "An element.",
    args: { e: "entity", i: "number" } },
    (cx: CapabilityContext, { e, i }: { e: Entity; i: number }) => {
    const p = cx.registry.get(e, Path);
    if (!p) return { at: -1, n: 0 };
    return { at: p.at[i] ?? -2, n: p.at.length };
  });
}
"#;
    let rust = compiled(&compile(code), "main.ts#load/capability[t.typing.at]");
    assert!(!rust.contains("JsArray"), "{rust}");
}

#[test]
fn a_parallel_system_that_writes_a_cell_is_interpreted_with_parallel_cell() {
    let out = compile(&counting(
        " parallel: true,",
        "",
        "      count += chunk.len;",
    ));
    let (reason, detail) = interpreted(&out, STEP);
    assert_eq!(reason, Reason::ParallelCell, "{detail}");
    assert_eq!(detail, "a parallel system writes module cell 'count'");
    let entry = out.entry(STEP).unwrap();
    assert!(
        out.warnings.iter().any(|w| w.contains(&entry.detail)),
        "{:?}",
        out.warnings
    );
    // Each replica has the module's variables for itself, so reading one is no better.
    let out = compile(&counting(
        " parallel: true,",
        "function bump(): void { count++; }",
        "",
    ));
    let (reason, detail) = interpreted(&out, STEP);
    assert_eq!(reason, Reason::ParallelCell, "{detail}");
    assert_eq!(detail, "a parallel system reads module cell 'count'");
    // The same system, not parallel, compiles.
    let out = compile(&counting(
        " parallel: false,",
        "",
        "      count += chunk.len;",
    ));
    compiled(&out, STEP);
}

#[test]
fn a_catch_that_reads_its_binding_is_interpreted() {
    let body = |inside: &str| {
        system(
            "{ write: [P] }",
            &format!(
                "      const p = chunk.write(P);
      for (let i = 0; i < chunk.len; i++) {{
        try {{
          if (p.x(i) < 0) throw new RangeError(\"below\");
          p.setX(i, 1);
        }} catch (e) {{
{inside}
        }} finally {{
          p.setY(i, 2);
        }}
      }}"
            ),
        )
    };
    // Unused, or thrown again: the fault passes through compiled code as it is.
    for inside in ["", "          p.setX(i, 3);\n          throw e;"] {
        let out = compile(&body(inside));
        let rust = compiled(&out, STEP);
        assert!(rust.contains("Err(__e) =>"), "{rust}");
    }
    // What was caught is a value of the interpreter's.
    let out = compile(&body(
        "          if (e instanceof RangeError) p.setX(i, 3);",
    ));
    let (reason, detail) = interpreted(&out, STEP);
    assert_eq!(reason, Reason::Construct, "{detail}");
    let out = compile(&body("          const again = e;\n          throw again;"));
    let (reason, detail) = interpreted(&out, STEP);
    assert_eq!(reason, Reason::Construct, "{detail}");
    assert!(detail.contains("what a `catch` caught"), "{detail}");
    // A closure cannot leave a loop outside it, and a `try` block is one.
    let out = compile(&body("          continue;"));
    let (reason, detail) = interpreted(&out, STEP);
    assert_eq!(reason, Reason::Construct, "{detail}");
    assert!(
        detail.contains("leaves a `try` block or a `catch` clause"),
        "{detail}"
    );
}

#[test]
fn a_closure_that_captures_a_string_is_interpreted_with_capture() {
    let code = |declared: &str, used: &str| {
        format!(
            r#"import {{ component, f64, system }} from "luna";
import type {{ Chunk }} from "luna";
const P = component("t.typing::P", {{ x: f64, y: f64 }});
export function load(): void {{
  {declared}
  system({{ name: "t.typing.step", query: {{ write: [P] }},
    run(chunk: Chunk) {{
      const p = chunk.write(P);
      for (let i = 0; i < chunk.len; i++) p.setX(i, {used});
    }},
  }});
}}
"#
        )
    };
    // Numbers and booleans cross by value.
    let out = compile(&code("const scale = 2.5, on = true;", "on ? scale : 0"));
    let rust = compiled(&out, STEP);
    assert!(rust.contains("cap.scale"), "{rust}");
    for (declared, used, what) in [
        (
            "const label = \"zone\";",
            "label.length",
            "captures 'label', a string",
        ),
        (
            "const names = [\"a\", \"b\"];",
            "names.length",
            "captures 'names', an array",
        ),
        (
            "const sizes = new Map<number, number>();",
            "sizes.size",
            "captures 'sizes', an object",
        ),
    ] {
        let out = compile(&code(declared, used));
        let (reason, detail) = interpreted(&out, STEP);
        assert_eq!(reason, Reason::Capture, "{detail}");
        assert_eq!(detail, what);
        let warned = out.warnings.iter().any(|w| w.contains(what));
        assert!(warned, "{:?}", out.warnings);
    }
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

#[test]
fn a_module_is_typed_from_contract_files_without_an_app() {
    use luna_app::App;
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("typed-from-contracts");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let modules = |app: &mut App| {
        if app.module("luna.scene").is_none() {
            app.add_module(luna_scene::SceneModule).unwrap();
        }
        app.add_module(luna_logic::LogicModule).unwrap();
        app.add_module(luna_physics_module::PhysicsModule::default())
            .unwrap();
        app.add_module(luna_script::ScriptHost).unwrap();
    };
    // The modules `game.combat` imports write their contract files as they load.
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_scene::AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    modules(&mut app);
    drop(app);

    let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest = workspace.join("examples/gameplay/scripts/combat/module.toml");
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let contracts = root.join(".luna-cache/contracts");
    luna_tsc::build_at(&manifest, None, &out, Some(&contracts)).unwrap();
    let built = std::fs::read_to_string(out.join("luna_compiled.rs")).unwrap();

    // The same module typed against the running modules: the same Rust, fingerprint included.
    let make_app = || {
        let mut app = App::new();
        modules(&mut app);
        luna_script::load(&mut app, &manifest).unwrap();
        app
    };
    let module = luna_script::testing::module(make_app, manifest.parent().unwrap()).unwrap();
    assert_eq!(
        module.contracts.len(),
        3,
        "luna.core, luna.logic and luna.physics"
    );
    let expected = luna_tsc::compile(&module).unwrap();
    assert!(expected.rust == built, "the Rust differs");
    let compiled = expected.report.functions.iter();
    assert_eq!(compiled.filter(|e| e.form == Form::Compiled).count(), 2);

    // A module inside a project, built without a directory named, is typed against the
    // project's contract files, as a module crate's build script builds it.
    std::fs::write(root.join("luna.toml"), "[project]\nname = \"Typed\"\n").unwrap();
    let inside = root.join("scripts/combat");
    std::fs::create_dir_all(&inside).unwrap();
    for file in ["module.toml", "combat.ts"] {
        std::fs::copy(manifest.parent().unwrap().join(file), inside.join(file)).unwrap();
    }
    let found = root.join("found");
    std::fs::create_dir_all(&found).unwrap();
    luna_tsc::build_at(&inside.join("module.toml"), None, &found, None).unwrap();
    let found = std::fs::read_to_string(found.join("luna_compiled.rs")).unwrap();
    assert!(found == built, "the Rust differs");

    // A module whose import has no contract file says which file it looked for.
    let empty = root.join("none");
    let err = luna_tsc::build_at(&manifest, None, &out, Some(&empty)).unwrap_err();
    assert!(err.contains("luna.core.json"), "{err}");
}

#[test]
fn a_module_built_without_a_contracts_directory_watches_where_its_project_keeps_them() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("contracts-watched");
    let _ = std::fs::remove_dir_all(&root);
    let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let combat = workspace.join("examples/gameplay/scripts/combat");
    let copy = |dir: &std::path::Path| {
        std::fs::create_dir_all(dir).unwrap();
        for file in ["module.toml", "combat.ts"] {
            std::fs::copy(combat.join(file), dir.join(file)).unwrap();
        }
    };
    let has = |lines: &[String], line: String| lines.contains(&line);

    // A fresh clone: the project is there, its contract files are not written yet. The module
    // is typed without them, with a warning, and built again once they are.
    let project = root.join("game");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("luna.toml"), "[project]\nname = \"Fresh\"\n").unwrap();
    let inside = project.join("scripts/combat");
    copy(&inside);
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let lines = luna_tsc::build_at(&inside.join("module.toml"), None, &out, None).unwrap();
    let watched = |p: std::path::PathBuf| format!("cargo:rerun-if-changed={}", p.display());
    assert!(
        has(&lines, watched(project.join("luna.toml"))),
        "{lines:#?}"
    );
    assert!(
        has(&lines, watched(project.join(".luna-cache/contracts"))),
        "{lines:#?}"
    );
    let warned = lines
        .iter()
        .any(|l| l.starts_with("cargo:warning=") && l.contains("luna-module build"));
    assert!(warned, "{lines:#?}");

    // No project above it: the directory a project file would be in is watched.
    let alone = root.join("alone/combat");
    copy(&alone);
    let lines = luna_tsc::build_at(&alone.join("module.toml"), None, &out, None).unwrap();
    assert!(has(&lines, watched(alone.clone())), "{lines:#?}");
}

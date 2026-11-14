//! The front names a script module's functions and fingerprints them: what `luna.script`
//! links a module library's compiled functions by.

use luna_tsc::front::{Function, functions};

const MAIN: &str = r#"import { api, capability, component, singleton, system, u32 } from "luna";
import { half } from "./util";

export const Counter = component("t.front::Counter", { value: u32 });
const LIMIT = 100;

export function load(): void {
  const input = singleton("t.front");
  system({
    name: "t.front.step",
    query: { write: [Counter] },
    run(chunk) {
      const c = chunk.write(Counter);
      for (let i = 0; i < chunk.len; i++) c.setValue(i, next(c.value(i)));
    },
  });
  capability({ id: "t_front.get", effects: "read_only" }, (cx) => ({ v: half(LIMIT), input }));
  api.provide("t.front.v1", {
    value(cx, input) { return { value: clamp(input.value) }; },
  });
  function local(x: number) { return x + 1; }
  local(1);
}

function next(v: number): number {
  return clamp(v + 1);
}

const clamp = (v: number) => (v > LIMIT ? LIMIT : v);
"#;

const UTIL: &str = r#"export function half(x: number): number {
  return x / 2;
}
"#;

/// The module's functions, `main.ts` importing `./util` (`util.ts`).
fn front(main: &str) -> Vec<Function> {
    let files = [("main.ts", main), ("util.ts", UTIL)];
    let resolve = |_: &str, spec: &str| (spec == "./util").then(|| "util.ts".to_string());
    functions(&files, resolve).unwrap()
}

fn fingerprint(fs: &[Function], key: &str) -> u64 {
    let f = fs.iter().find(|f| f.key == key);
    f.unwrap_or_else(|| {
        panic!(
            "no {key} among {:?}",
            fs.iter().map(|f| &f.key).collect::<Vec<_>>()
        )
    })
    .fingerprint
}

#[test]
fn keys_name_callbacks_by_their_system_capability_or_entry_and_helpers_by_name() {
    let keys: Vec<String> = front(MAIN).into_iter().map(|f| f.key).collect();
    assert_eq!(
        keys,
        [
            "main.ts#load",
            "main.ts#load/system[t.front.step].run",
            "main.ts#load/capability[t_front.get]",
            "main.ts#load/api[t.front.v1].value",
            "main.ts#load/local",
            "main.ts#next",
            "main.ts#clamp",
            "util.ts#half",
        ]
    );
}

#[test]
fn a_fingerprint_changes_with_the_function_text_a_constant_it_reads_or_a_callee_and_not_with_a_move()
 {
    let base = front(MAIN);
    let run = "main.ts#load/system[t.front.step].run";
    let get = "main.ts#load/capability[t_front.get]";
    let changed =
        |edited: &str, key: &str| fingerprint(&front(edited), key) != fingerprint(&base, key);

    let text = MAIN.replace("next(c.value(i))", "next(c.value(i) + 0)");
    assert!(changed(&text, run), "its own text");
    assert!(
        !changed(&text, "main.ts#next"),
        "a caller's text is not the callee's"
    );

    let constant = MAIN.replace("const LIMIT = 100;", "const LIMIT = 200;");
    assert!(changed(&constant, "main.ts#clamp"), "a constant it reads");
    assert!(changed(&constant, get), "a constant it reads");

    let callee = MAIN.replace("(v > LIMIT ? LIMIT : v)", "(v >= LIMIT ? LIMIT : v)");
    assert!(changed(&callee, "main.ts#next"), "a callee");
    assert!(changed(&callee, run), "a callee's callee");
    assert!(!changed(&callee, get), "a function that calls neither");

    let moved = MAIN.replace(
        "function next(v: number): number {\n  return clamp(v + 1);\n}\n",
        "",
    ) + "\nfunction next(v: number): number {\n  return clamp(v + 1);\n}\n";
    assert_ne!(moved, MAIN);
    let after = front(&moved);
    for f in &base {
        assert_eq!(
            fingerprint(&after, &f.key),
            f.fingerprint,
            "{} after a move",
            f.key
        );
    }
    let start = |fs: &[Function]| fs.iter().find(|f| f.key == "main.ts#next").unwrap().start;
    assert!(
        start(&after) > start(&base),
        "the moved function starts further down"
    );
}

#[test]
fn a_callbacks_fingerprint_changes_with_the_call_that_registers_it() {
    let base = front(MAIN);
    let run = "main.ts#load/system[t.front.step].run";
    let get = "main.ts#load/capability[t_front.get]";
    let changed =
        |edited: &str, key: &str| fingerprint(&front(edited), key) != fingerprint(&base, key);
    let query = MAIN.replace(
        "query: { write: [Counter] },",
        "query: { read: [Counter] },",
    );
    assert!(changed(&query, run), "the system's query");
    let desc = MAIN.replace("effects: \"read_only\" }", "effects: \"mutating\" }");
    assert!(changed(&desc, get), "the capability's description");
    assert!(
        !changed(&query, "main.ts#next"),
        "a helper the system calls"
    );
}

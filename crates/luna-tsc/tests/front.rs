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
fn a_library_s_fingerprints_hold_the_code_around_its_compiled_functions() {
    let run = "main.ts#load/system[t.front.step].run";
    let compiled = [run, "main.ts#next", "main.ts#clamp", "util.ts#half"];
    let linked = |main: &str, util: &str| {
        let files = [("main.ts", main), ("util.ts", util)];
        let resolve = |_: &str, spec: &str| (spec == "./util").then(|| "util.ts".to_string());
        let mut fs = functions(&files, resolve).unwrap();
        luna_tsc::front::link(&mut fs, &files, |key| compiled.contains(&key));
        fs
    };
    let base = linked(MAIN, UTIL);
    // The compiled functions whose fingerprints an edit changes.
    let changed = |main: &str, util: &str| {
        let after = linked(main, util);
        let differs = |key: &&str| fingerprint(&after, key) != fingerprint(&base, key);
        compiled.into_iter().filter(differs).collect::<Vec<_>>()
    };
    assert_eq!(changed(MAIN, UTIL), [] as [&str; 0]);
    // Inside a compiled function: it and its callers.
    let inside = MAIN.replace("return clamp(v + 1);", "return clamp(v + 2);");
    assert_eq!(changed(&inside, UTIL), [run, "main.ts#next"]);
    // Anywhere else, in any file: every compiled function. `load` runs interpreted.
    for (what, main, util) in [
        (
            "in `load`",
            MAIN.replace("local(1);", "local(2);"),
            UTIL.to_string(),
        ),
        (
            "a new local of `load`",
            MAIN.replace("  const input", "  const LIMIT = 7;\n  const input"),
            UTIL.to_string(),
        ),
        (
            "at the top level",
            MAIN.replace(
                "export const Counter",
                "const other = 1;\nexport const Counter",
            ),
            UTIL.to_string(),
        ),
        (
            "a comment",
            MAIN.replace("const LIMIT", "// The most.\nconst LIMIT"),
            UTIL.to_string(),
        ),
        (
            "in another file",
            MAIN.to_string(),
            format!("{UTIL}const other = 1;\n"),
        ),
    ] {
        assert_eq!(changed(&main, &util), compiled, "{what}");
    }
    // A compiled function that moves among other code changes the code around it.
    let next = "function next(v: number): number {\n  return clamp(v + 1);\n}\n";
    let moved = MAIN.replace(next, "") + "\n" + next;
    assert_eq!(changed(&moved, UTIL), compiled);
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

/// Whether `main.ts`'s `caller`, which imports with `import` and returns `call`, changes its
/// fingerprint when the module's other files change from `before` to `after` (each a list of
/// files, `util.ts` first; `./x` resolves to `x.ts`).
fn caller_changes(
    import: &str,
    call: &str,
    before: &[(&str, &str)],
    after: &[(&str, &str)],
) -> bool {
    let main = format!("{import}\nexport function caller(s: any): number {{ return {call}; }}\n");
    let print = |others: &[(&str, &str)]| {
        let mut files = vec![("main.ts", main.as_str())];
        files.extend_from_slice(others);
        let resolve = |_: &str, spec: &str| spec.strip_prefix("./").map(|f| format!("{f}.ts"));
        fingerprint(&functions(&files, resolve).unwrap(), "main.ts#caller")
    };
    print(before) != print(after)
}

#[test]
fn a_caller_of_a_renamed_export_changes_with_the_function() {
    let util = |k: &str| {
        format!("function scale(x: number) {{ return x * {k}; }}\nexport {{ scale as double }};\n")
    };
    let (a, b) = (util("2"), util("3"));
    assert!(caller_changes(
        "import { double } from \"./util\";",
        "double(1)",
        &[("util.ts", &a)],
        &[("util.ts", &b)]
    ));
}

#[test]
fn a_caller_of_a_default_import_changes_with_the_function() {
    let util = |k: &str| format!("export default function half(x: number) {{ return x / {k}; }}\n");
    let (a, b) = (util("2"), util("3"));
    assert!(caller_changes(
        "import half from \"./util\";",
        "half(1)",
        &[("util.ts", &a)],
        &[("util.ts", &b)]
    ));
}

#[test]
fn a_caller_through_a_namespace_import_changes_with_the_function() {
    let util = |k: &str| format!("export function half(x: number) {{ return x / {k}; }}\n");
    let (a, b) = (util("2"), util("3"));
    assert!(caller_changes(
        "import * as u from \"./util\";",
        "u.half(1)",
        &[("util.ts", &a)],
        &[("util.ts", &b)]
    ));
}

#[test]
fn a_caller_of_a_re_export_changes_with_the_function_it_names() {
    let util = "export { third } from \"./other\";\n";
    let other = |k: &str| format!("export function third(x: number) {{ return x / {k}; }}\n");
    let (a, b) = (other("3"), other("4"));
    assert!(caller_changes(
        "import { third } from \"./util\";",
        "third(1)",
        &[("util.ts", util), ("other.ts", &a)],
        &[("util.ts", util), ("other.ts", &b)],
    ));
}

#[test]
fn a_caller_of_an_imported_enum_class_or_type_changes_with_it() {
    let cases = [
        (
            "Mode",
            "Mode.A",
            "export enum Mode { A = 1 }\n",
            "export enum Mode { A = 2 }\n",
        ),
        (
            "Box",
            "new Box().v()",
            "export class Box { v() { return 1; } }\n",
            "export class Box { v() { return 2; } }\n",
        ),
        (
            "Shape",
            "(s as Shape).w",
            "export interface Shape { w: number }\n",
            "export interface Shape { w: string }\n",
        ),
        (
            "Size",
            "(s as Size)",
            "export type Size = number;\n",
            "export type Size = string;\n",
        ),
    ];
    for (name, call, a, b) in cases {
        let import = format!("import {{ {name} }} from \"./util\";");
        assert!(
            caller_changes(&import, call, &[("util.ts", a)], &[("util.ts", b)]),
            "{name}"
        );
    }
}

#[test]
fn a_constant_turned_into_a_variable_changes_its_readers() {
    let import = "import { K } from \"./util\";";
    assert!(caller_changes(
        import,
        "K",
        &[("util.ts", "export const K = 1;\n")],
        &[("util.ts", "export let K = 1;\n")]
    ));
    let main = MAIN.replace("const LIMIT = 100;", "let LIMIT = 100;");
    assert_ne!(
        fingerprint(&front(&main), "main.ts#clamp"),
        fingerprint(&front(MAIN), "main.ts#clamp")
    );
}

#[test]
fn a_reader_of_an_enum_as_tsc_writes_it_changes_with_a_member_s_value() {
    // The variable's declaration says nothing: the call after it gives the enum its members.
    let module = |run: u32| {
        format!(
            r#"var Mode;
(function (Mode) {{
    Mode[Mode["Idle"] = 0] = "Idle";
    Mode[Mode["Run"] = {run}] = "Run";
}})(Mode || (Mode = {{}}));
export function speed(x) {{ return x * Mode.Run; }}
"#
        )
    };
    let front = |text: &str| {
        let fs = functions(&[("main.js", text)], |_, _| None).unwrap();
        fingerprint(&fs, "main.js#speed")
    };
    assert_ne!(front(&module(4)), front(&module(5)));
    assert_eq!(front(&module(4)), front(&module(4)));
    // Imported from another file, too.
    let reader =
        "import { Mode } from \"./mode\";\nexport function speed(x) { return x * Mode.Run; }\n";
    let front = |run: u32| {
        let exported = module(run).replace("var Mode;", "export var Mode;");
        let files = [("main.js", reader), ("mode.js", exported.as_str())];
        let resolve = |_: &str, spec: &str| (spec == "./mode").then(|| "mode.js".to_string());
        fingerprint(&functions(&files, resolve).unwrap(), "main.js#speed")
    };
    assert_ne!(front(4), front(5));
}

/// `enum Mode { Run = 4 }` in the shape `tsc` writes an enum.
const TSC_ENUM: &str = "var Mode;
(function (Mode) {
    Mode[Mode[\"Run\"] = 4] = \"Run\";
})(Mode || (Mode = {}));";

/// The fingerprint of `speed`, which reads `read`, in a `main.js` that begins with `top`,
/// beside the files `others`.
fn reader(top: &str, read: &str, others: &[(&str, &str)]) -> u64 {
    let main = format!("{top}\nexport function speed(x) {{ return x * {read}; }}\n");
    let files: Vec<(&str, &str)> = [("main.js", main.as_str())]
        .into_iter()
        .chain(others.iter().copied())
        .collect();
    let resolve = |_: &str, spec: &str| {
        let path = spec.strip_prefix("./")?;
        files
            .iter()
            .any(|(p, _)| *p == path)
            .then(|| path.to_string())
    };
    fingerprint(&functions(&files, resolve).unwrap(), "main.js#speed")
}

#[test]
fn a_reader_of_an_enum_changes_when_anything_in_the_module_starts_writing_the_enum() {
    let built = reader(TSC_ENUM, "Mode.Run", &[]);
    // A line that only reads a member changes nothing.
    let read = format!("{TSC_ENUM}\nconst run = Mode.Run;");
    assert_eq!(reader(&read, "Mode.Run", &[]), built);
    for after in [
        "Mode.Run = 9;",
        "Object.assign(Mode, { Run: 9 });",
        "function tune() { Mode.Run = 9; }",
        "const tune = () => { delete Mode.Run; };",
        "var Mode = { Run: 9 };",
        "for (var Mode of [{ Run: 9 }]) {}",
        "export default Mode;",
    ] {
        let edited = format!("{TSC_ENUM}\n{after}");
        assert_ne!(reader(&edited, "Mode.Run", &[]), built, "{after}");
    }
    // esbuild's declaration holds the enum's value, and an assignment still counts.
    let esbuild = "var Mode = /* @__PURE__ */ ((Mode2) => {
  Mode2[Mode2[\"Run\"] = 4] = \"Run\";
  return Mode2;
})(Mode || {});";
    let edited = format!("{esbuild}\nMode = {{ Run: 9 }};");
    assert_ne!(
        reader(&edited, "Mode.Run", &[]),
        reader(esbuild, "Mode.Run", &[])
    );
}

#[test]
fn a_reader_of_an_imported_enum_changes_when_another_file_starts_writing_the_enum() {
    let mode = TSC_ENUM.replace("var Mode;", "export var Mode;");
    let top = "import { Mode } from \"./mode.js\";\nimport \"./tune.js\";";
    let with = |tune: &str, mid: &str| {
        let others = [
            ("mode.js", mode.as_str()),
            ("tune.js", tune),
            ("mid.js", mid),
        ];
        reader(top, "Mode.Run", &others)
    };
    let built = with("export {};", "export {};");
    let read = "import { Mode } from \"./mode.js\";\nexport const run = Mode.Run;";
    assert_eq!(with(read, "export {};"), built);
    let hands_on = "import { Mode } from \"./mode.js\";\nexport { Mode };";
    for (tune, mid) in [
        (
            "import { Mode } from \"./mode.js\";\nMode.Run = 9;",
            "export {};",
        ),
        (
            "import * as mode from \"./mode.js\";\nmode.Mode.Run = 9;",
            "export {};",
        ),
        (
            "import { Mode } from \"./mid.js\";\nMode.Run = 9;",
            hands_on,
        ),
    ] {
        assert_ne!(with(tune, mid), built, "{tune}");
    }
}

#[test]
fn a_reader_of_a_variable_changes_when_the_module_starts_assigning_or_redeclaring_it() {
    let built = reader("let K = 2;", "K", &[]);
    assert_eq!(reader("let K = 2;\nconst twice = K * 2;", "K", &[]), built);
    for after in [
        "K = 9;",
        "function tune() { K = 9; }",
        "const tune = () => K++;",
    ] {
        let edited = format!("let K = 2;\n{after}");
        assert_ne!(reader(&edited, "K", &[]), built, "{after}");
    }
    // A `var` declared again, or moved into a block that may not run.
    let built = reader("var K = 2;", "K", &[]);
    assert_ne!(reader("var K = 2;\nvar K = 3;", "K", &[]), built);
    assert_ne!(
        reader("if (globalThis.nope) { var K = 2; }", "K", &[]),
        built
    );
}

//! The generated TypeScript declarations: `luna.d.ts` against the runtime, and
//! `script.describe`, which hands them to agents.

mod common;
#[path = "../examples/luna-script-types.rs"]
mod types_example;

use std::collections::BTreeSet;

use serde_json::json;

use luna_js_syntax::ast::{Declaration, Statement};
use luna_js_syntax::{Arena, Context, Goal, Source, Unbounded, parse};

/// The values a JavaScript module exports by declaration.
fn value_exports(path: &str, text: &str) -> BTreeSet<String> {
    let source = Source::new(text).unwrap();
    let arena = Arena::new();
    let parsed = parse(
        &arena,
        &source,
        Goal::Module,
        &Context::default(),
        &mut Unbounded,
    );
    let parsed = parsed.unwrap_or_else(|e| panic!("{path}: {e:?}"));
    let mut names = BTreeSet::new();
    for s in &parsed.program.body {
        let Statement::ExportDeclaration(e) = s else {
            continue;
        };
        match &e.declaration {
            Declaration::VariableDeclaration(v) => {
                let ids = v
                    .declarations
                    .iter()
                    .filter_map(|d| d.id.get_identifier_name());
                names.extend(ids.map(|n| n.to_string()));
            }
            Declaration::FunctionDeclaration(f) => {
                names.extend(f.id.as_ref().map(|i| i.name.to_string()));
            }
            Declaration::ClassDeclaration(c) => {
                names.extend(c.id.as_ref().map(|i| i.name.to_string()));
            }
        }
    }
    names
}

/// The values declarations export: each `export declare const`, `function` or `class`.
fn declared_values(text: &str) -> BTreeSet<String> {
    let kinds = [
        "export declare const ",
        "export declare function ",
        "export declare class ",
    ];
    let names = text.lines().filter_map(|line| {
        let rest = kinds.iter().find_map(|k| line.strip_prefix(k))?;
        let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'));
        Some(rest[..end.unwrap_or(rest.len())].to_string())
    });
    names.collect()
}

/// Compares generated declarations with the expected file `tests/declarations/<name>`;
/// `LUNA_WRITE_DECLARATIONS=1` writes the file instead.
fn expected(name: &str, text: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/declarations");
    if std::env::var_os("LUNA_WRITE_DECLARATIONS").is_some() {
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join(name), text).unwrap();
    }
    let want = std::fs::read_to_string(path.join(name)).unwrap_or_default();
    assert_eq!(text, want, "{name} is not the expected declarations");
}

#[test]
fn luna_d_ts_matches_the_runtime() {
    let runtime = value_exports("luna.js", include_str!("../src/runtime/luna.js"));
    let declared = declared_values(luna_script::LUNA_D_TS);
    assert!(runtime.contains("component") && runtime.contains("Status"));
    assert_eq!(runtime, declared);
}

#[test]
fn describe_returns_the_declarations_of_luna_physics_query() {
    let mut app = common::app();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_physics_module::PhysicsModule::default())
        .unwrap();
    let d = app
        .invoke("script.describe", json!({ "api": "luna.physics.query.v1" }))
        .unwrap();

    let text = d["declarations"].as_str().unwrap();
    assert!(
        text.contains("import { query } from \"luna.physics\"")
            && text.contains("export declare const query: ApiTable<QueryEntries>;")
            && text.contains("  raycast(input: { origin: [number, number, number];"),
        "{text}"
    );
    let docs = d["docs"].as_array().unwrap();
    let raycast = docs
        .iter()
        .find(|e| e["id"] == "luna.physics.query.v1.raycast")
        .unwrap_or_else(|| panic!("{docs:?}"));
    let summary = raycast["summary"].as_str().unwrap();
    assert!(
        summary.starts_with("The first body a ray hits"),
        "{summary}"
    );

    let runtime = app.invoke("script.describe", json!({})).unwrap();
    assert_eq!(runtime["declarations"], luna_script::LUNA_D_TS);
    let one = app.invoke(
        "script.describe",
        json!({ "component": "luna-scene::Transform" }),
    );
    let one = one.unwrap()["declarations"].as_str().unwrap().to_string();
    assert!(
        one.contains("export interface Transform {") && !one.contains("raycast"),
        "{one}"
    );
    for (name, interface) in [
        ("luna-scene::AssetId", "export interface AssetId {"),
        ("luna-scene::Name", "export interface Name {"),
    ] {
        let d = app.invoke("script.describe", json!({ "component": name }));
        let d = d.unwrap()["declarations"].as_str().unwrap().to_string();
        assert!(d.contains(interface), "{d}");
    }
    let none = app.invoke("script.describe", json!({ "channel": "t.none::X" }));
    assert_eq!(none.unwrap_err().status(), luna_abi::status::NOT_FOUND);
}

#[test]
fn script_describe_takes_api_entry_summaries_from_docs_get() {
    let mut app = common::app();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_physics_module::PhysicsModule::default())
        .unwrap();
    let got = app.invoke("docs.get", json!({ "id": "luna.physics.query.v1.raycast" }));
    let summary = got.unwrap()["entry"]["summary"]
        .as_str()
        .unwrap()
        .to_string();
    let d = app
        .invoke("script.describe", json!({ "api": "luna.physics.query.v1" }))
        .unwrap();
    let text = d["declarations"].as_str().unwrap();
    let line = format!("  /** {summary} (chunk) */\n  raycast(input: {{");
    assert!(text.contains(&line), "{line}\nin\n{text}");
}

#[test]
fn cx_api_and_api_use_of_a_table_name_are_typed_by_the_table() {
    let d = luna_script::LUNA_D_TS;
    assert!(d.contains("export interface ApiTables {}"), "{d}");
    // A table's name gives its entries through `ApiTables`, in load and in a capability.
    assert!(
        d.contains("  use<N extends keyof ApiTables>(table: N): ApiTables[N];"),
        "{d}"
    );
    assert!(
        d.contains("  api<N extends keyof ApiTables>(table: N): ApiTables[N];"),
        "{d}"
    );

    let mut app = common::app();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_physics_module::PhysicsModule::default())
        .unwrap();
    let text = luna_script::contract_declarations(&mut app, "luna.physics").unwrap();
    // The contract module's declarations extend `ApiTables` with each of its tables.
    let augment = "declare module \"luna\" {\n  interface ApiTables {\n    \"luna.physics.query.v1\": QueryEntries;\n  }\n}\n";
    assert!(text.contains(augment), "{text}");
    assert!(
        text.contains("export declare const query: ApiTable<QueryEntries>;"),
        "{text}"
    );
    assert!(text.contains("export interface QueryEntries {\n"), "{text}");
    expected("luna.physics.d.ts", &text);
}

#[test]
fn channel_options_take_a_default() {
    let d = luna_script::LUNA_D_TS;
    let start = d.find("export declare function channel<").unwrap();
    let channel = &d[start..start + d[start..].find(";\n").unwrap()];
    assert!(
        channel.contains(
            "opts?: { capacity?: number; payloadBytes?: number; default?: Partial<StoredValues<F>> }"
        ),
        "{channel}"
    );
}

/// The names `lib.luna.d.ts` declares as values (`declare var`, `declare function`) and the
/// members of each interface it declares, merged across declarations.
fn lib_globals() -> (
    BTreeSet<String>,
    std::collections::BTreeMap<String, BTreeSet<String>>,
) {
    let mut app = common::app();
    let files = luna_script::declarations(&mut app);
    let lib = files.iter().find(|(f, _)| f == "lib.luna.d.ts");
    let (_, text) = lib.expect("lib.luna.d.ts is among the declarations");
    let name = |rest: &str| {
        let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'));
        rest[..end.unwrap_or(rest.len())].to_string()
    };
    let mut values = BTreeSet::new();
    let mut interfaces: std::collections::BTreeMap<String, BTreeSet<String>> = Default::default();
    let mut open: Option<String> = None;
    for line in text.lines() {
        if let Some(rest) = ["declare var ", "declare function "]
            .iter()
            .find_map(|k| line.strip_prefix(k))
        {
            values.insert(name(rest));
        } else if let Some(rest) = line.strip_prefix("interface ") {
            open = Some(name(rest));
        } else if line.starts_with('}') {
            open = None;
        } else if let Some(interface) = &open
            && let Some(member) = line.strip_prefix("    ")
            && !member.starts_with([' ', '/', '*', '[', '('])
        {
            let member = member.strip_prefix("readonly ").unwrap_or(member);
            let member = name(member);
            if !member.is_empty() {
                interfaces
                    .entry(interface.clone())
                    .or_default()
                    .insert(member);
            }
        }
    }
    (values, interfaces)
}

#[test]
fn the_lib_leaves_out_every_pruned_global() {
    let (values, interfaces) = lib_globals();
    for kept in [
        "Math",
        "Map",
        "Array",
        "Object",
        "Number",
        "JSON",
        "Promise",
        "Float32Array",
    ] {
        assert!(values.contains(kept), "{kept} is declared");
    }
    for pruned in [
        "Date",
        "performance",
        "setTimeout",
        "setInterval",
        "WeakRef",
        "FinalizationRegistry",
        "SharedArrayBuffer",
        "Atomics",
        "eval",
        "Function",
    ] {
        assert!(!values.contains(pruned), "{pruned} is declared");
    }
    let math = &interfaces["Math"];
    assert!(math.contains("sin") && !math.contains("random"), "{math:?}");
}

#[test]
fn the_tsconfig_sets_no_lib_and_maps_each_module() {
    let mut app = common::app();
    app.add_module(luna_scene::SceneModule).unwrap();
    let files = luna_script::declarations(&mut app);
    let tsconfig = files.iter().find(|(f, _)| f == "tsconfig.json").unwrap();
    let tsconfig: serde_json::Value = serde_json::from_str(&tsconfig.1).unwrap();
    let options = &tsconfig["compilerOptions"];
    assert_eq!(options["noLib"], true, "{tsconfig}");
    assert_eq!(tsconfig["files"], json!(["lib.luna.d.ts"]), "{tsconfig}");
    let declared: BTreeSet<&str> = (files.iter())
        .map(|(f, _)| f.as_str())
        .filter(|f| f.ends_with(".d.ts") && *f != "lib.luna.d.ts")
        .collect();
    assert!(declared.contains("luna.scene.d.ts"), "{declared:?}");
    let paths = options["paths"].as_object().unwrap();
    assert_eq!(paths.len(), declared.len(), "{paths:?}");
    for file in declared {
        let module = file.trim_end_matches(".d.ts");
        assert_eq!(paths[module], json!([format!("./{file}")]), "{module}");
    }
}

#[test]
fn the_generated_declarations_compile_with_tsc() {
    let tsc = luna_js2rs::testing::tsc().unwrap_or_else(|e| panic!("{e}"));
    let mut app = common::app();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_physics_module::PhysicsModule::default())
        .unwrap();
    app.add_module(luna_ui::UiModule::default()).unwrap();
    app.add_module(luna_ui_kit::UiKitModule).unwrap();
    luna_ui::define_kind(&mut app.registry, "test-widget", "Control").unwrap();
    let ui = app.invoke("ui.kinds.list", json!({})).unwrap();
    assert!(
        ui["events"]
            .as_array()
            .unwrap()
            .contains(&json!("luna.ui_kit.dialog.confirmed")),
        "{ui}"
    );
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("declarations-tsc");
    let _ = std::fs::remove_dir_all(&dir);
    let files = luna_script::declarations(&mut app);
    let mut declared = Vec::new();
    for (file, text) in &files {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        if file.ends_with(".d.ts") {
            declared.push(file.clone());
        }
    }
    // Checks `files` through the generated settings: whether tsc passed them, and what it said.
    let check = |files: &[String]| {
        let check = json!({ "extends": "./tsconfig.json", "files": files });
        std::fs::write(dir.join("check.json"), check.to_string()).unwrap();
        let out = std::process::Command::new(&tsc)
            .arg("-p")
            .arg(dir.join("check.json"))
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        (out.status.success(), said.into_owned())
    };
    let (passed, said) = check(&declared);
    assert!(passed, "{said}");
    assert!(declared.iter().any(|file| file == "capabilities.d.ts"));
    let script = r#"
        import type { Chunk, EvalLuna, LayoutDesc, Registry, UiKind, UiEventKind } from "luna";
        import type { Capabilities } from "capabilities";
        import { array, channel, hint as fieldHint, system, u32 } from "luna";
        import { Name } from "luna.scene";

        export const save = (luna: EvalLuna, args: Capabilities["scene.save"]["input"]) =>
          luna.invoke("scene.save", args);
        export const kind: UiKind = "test-widget";
        export const event: UiEventKind = "pressed";
        export const confirm: UiEventKind = "luna.ui_kit.dialog.confirmed";
        export const hint = (layout: LayoutDesc) => layout.fields[0].hint;
        const Sig = channel("test::Sig", { names: fieldHint(array(u32, 2), { symbol: true }) });
        export function symbols(r: Registry, chunk: Chunk) {
          const r0 = r.get(1, Name)?.name;
          const r1: string | undefined = r0;
          const column: number = chunk.read(Name).name(0);
          const event: string = r.events(Sig).names(0, 1);
          const reflected = r.events("test::Sig");
          reflected.name(0);
          reflected.names(0, 1);
          r.send(Sig, { names: [r1 ?? "", event] });
          r.set(1, Name, { name: "named" });
          // @ts-expect-error numeric IDs belong to chunk columns
          r.insert(1, Name, { name: column });
        }

        system({ name: "test.read", readsAll: true, run(cx) {
          const tag: bigint = cx.invoke("script.eval", { code: save.toString(), args: { root: 1 } });
          cx.registry.query(cx.registry.handle("luna-scene::Transform"));
        }});

        export function errors(luna: EvalLuna) {
          // @ts-expect-error root is an entity id
          luna.invoke("scene.save", { root: "object" });
          // @ts-expect-error root is required
          luna.invoke("scene.save");
          // @ts-expect-error an undefined widget kind
          const bad: UiKind = "unused-widget";
        }
    "#;
    std::fs::write(dir.join("editor.ts"), script).unwrap();
    let (passed, said) = check(&["editor.ts".into(), "lib.luna.d.ts".into()]);
    assert!(passed, "{said}");
    // A script that reads time or randomness is reported: scripts have neither.
    let script = "import { Transform } from \"luna.scene\";\n\
                  export const t: Transform | null = null;\n\
                  export const r = Math.random();\n\
                  export const d = new Date();\n";
    std::fs::write(dir.join("uses.ts"), script).unwrap();
    let (passed, said) = check(&[declared, vec!["uses.ts".into()]].concat());
    assert!(!passed, "{said}");
    assert!(
        said.contains("'random'") && said.contains("'Date'"),
        "{said}"
    );
    assert_eq!(said.matches("error TS").count(), 2, "{said}");
}

/// The files below `dir`, by path, outside `skip`.
fn files_below(dir: &std::path::Path, skip: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(at) = todo.pop() {
        for entry in std::fs::read_dir(&at).unwrap().flatten() {
            let path = entry.path();
            let name = path
                .strip_prefix(dir)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if name == skip {
                continue;
            }
            match path.is_dir() {
                true => todo.push(path),
                false => drop(out.insert(name)),
            }
        }
    }
    out
}

#[test]
fn the_editor_files_luna_script_types_writes_are_read_by_tsc_which_writes_nothing() {
    let tsc = luna_js2rs::testing::tsc().unwrap_or_else(|e| panic!("{e}"));
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("script-types");
    let _ = std::fs::remove_dir_all(&dir);
    let guide = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/guide");
    std::fs::create_dir_all(dir.join("guide")).unwrap();
    for file in ["luna.module", "spin.js", "spin.test.js"] {
        std::fs::copy(guide.join(file), dir.join("guide").join(file)).unwrap();
    }
    // An author's TypeScript, which its own tool builds: no `.js` may appear beside it.
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/util.ts"), "export const x: number = 1;\n").unwrap();
    // The example program, built as it is now beside the tests.
    let mut build = std::process::Command::new(env!("CARGO"));
    build.args([
        "build",
        "-q",
        "-p",
        "luna-script",
        "--example",
        "luna-script-types",
    ]);
    if !cfg!(debug_assertions) {
        build.arg("--release");
    }
    let built = build.status().unwrap();
    assert!(built.success());
    let exe = std::env::current_exe().unwrap();
    let program = exe.parent().unwrap().join("../examples/luna-script-types");
    let out = std::process::Command::new(program)
        .arg(&dir)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "{said}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let config = said
        .strip_prefix("wrote ")
        .unwrap()
        .split(" and ")
        .next()
        .unwrap();
    let before = files_below(&dir, "types");
    let out = std::process::Command::new(tsc)
        .arg("-p")
        .arg(config)
        .output()
        .unwrap();
    let checked = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{checked}");
    assert_eq!(files_below(&dir, "types"), before, "tsc wrote files");
}

#[test]
fn the_types_example_declares_the_script_modules_of_the_examples_directory() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut app = types_example::app(&dir);
    let files: BTreeSet<String> = luna_script::declarations(&mut app)
        .into_iter()
        .map(|(file, _)| file)
        .collect();
    for module in ["game.turret.d.ts", "example.orbit.d.ts"] {
        assert!(files.contains(module), "no {module} in {files:?}");
    }
}

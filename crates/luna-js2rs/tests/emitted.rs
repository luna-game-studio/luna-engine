//! JavaScript as other tools emit it: a module built by `tsc`, esbuild or a bundler types and
//! compiles as luna's example written in JavaScript does. The corpus under `tests/emitted/` is
//! the examples' TypeScript, and the forms they do not hold, as those tools built them;
//! `emitted.toml` there records the tools and the modules, and `build.sh` builds it again.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use luna_app::App;
use luna_js2rs::{Form, Module, Output, Reason};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The corpus's directory.
fn corpus() -> PathBuf {
    root().join("crates/luna-js2rs/tests/emitted")
}

/// The corpus's record: its tools' directories, each with the modules the tool built, and
/// its modules, each with the directory its TypeScript is in and the files the tools were
/// given.
struct Record {
    tools: BTreeMap<String, Vec<String>>,
    modules: BTreeMap<String, (String, Vec<String>)>,
}

fn record() -> Record {
    let text = std::fs::read_to_string(corpus().join("emitted.toml")).unwrap();
    let record: toml::Table = toml::from_str(&text).unwrap();
    let strings = |v: &toml::Value| {
        let all = v.as_array().expect("an array").iter();
        all.map(|s| s.as_str().expect("a string").to_string())
            .collect::<Vec<_>>()
    };
    let table = |name: &str| record[name].as_table().expect("a table").iter();
    Record {
        tools: table("tool")
            .map(|(tool, t)| (tool.clone(), strings(&t["modules"])))
            .collect(),
        modules: table("module")
            .map(|(module, m)| {
                let source = m["source"].as_str().expect("a string").to_string();
                (module.clone(), (source, strings(&m["files"])))
            })
            .collect(),
    }
}

/// The names of what directory `dir` holds.
fn names(dir: &Path) -> BTreeSet<String> {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{dir:?}: {e}"));
    entries
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect()
}

#[test]
fn the_corpus_holds_what_its_record_lists_and_nothing_else() {
    let record = record();
    let set = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<BTreeSet<_>>();
    let mut top = set(&["emitted.toml", "build.sh", "src"]);
    top.extend(record.tools.keys().cloned());
    assert_eq!(names(&corpus()), top);
    let mut built = BTreeSet::new();
    for (tool, modules) in &record.tools {
        let dir = corpus().join(tool);
        assert_eq!(names(&dir), modules.iter().cloned().collect(), "{tool}");
        for module in modules {
            built.insert(module.clone());
            let (source, files) = &record.modules[module];
            let dir = dir.join(module);
            let written = files.iter().flat_map(|f| {
                let js = f.replace(".ts", ".js");
                [format!("{js}.map"), js]
            });
            assert_eq!(names(&dir), written.collect(), "{tool}/{module}");
            // Each file's source map names the TypeScript the record says it was built from.
            for file in files {
                let map = dir.join(file.replace(".ts", ".js.map"));
                let map: serde_json::Value =
                    serde_json::from_str(&std::fs::read_to_string(&map).unwrap()).unwrap();
                let first = map["sources"][0].as_str().expect("a source");
                let named = dir.join(first).canonicalize();
                let named = named.unwrap_or_else(|e| panic!("{tool}/{module}: {first}: {e}"));
                let from = root().join(source).join(file).canonicalize().unwrap();
                assert_eq!(named, from, "{tool}/{module}");
            }
        }
    }
    // Every module is built by a tool, and is an example or one of the forms tested below.
    assert_eq!(built, record.modules.keys().cloned().collect());
    let mut tested = set(&["ops", "enums", "computed", "bundle"]);
    tested.extend(EXAMPLES.iter().map(|(name, ..)| name.to_string()));
    assert_eq!(built, tested);
}

#[test]
fn the_corpus_sources_are_the_typescript_build_sh_names() {
    let record = record();
    let build = std::fs::read_to_string(corpus().join("build.sh")).unwrap();
    for (module, (source, files)) in &record.modules {
        assert_eq!(
            *source,
            format!("crates/luna-js2rs/tests/emitted/src/{module}"),
            "{module}"
        );
        for file in files {
            assert!(root().join(source).join(file).is_file(), "{module}: {file}");
            assert!(file.ends_with(".ts"), "{module}: {file}");
            let named = format!("\"$OUT/src/{module}/{file}\"");
            assert!(build.contains(&named), "build.sh does not name {named}");
        }
    }
}

/// `dir`'s files, by path under it.
fn tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(at) = todo.pop() {
        for entry in std::fs::read_dir(&at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                todo.push(path);
            } else {
                let name = path
                    .strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                files.insert(name, std::fs::read(&path).unwrap());
            }
        }
    }
    files
}

/// A source map with each name of its `sources` made the file it resolves to from `dir`.
fn resolved(map: &[u8], dir: &Path) -> serde_json::Value {
    let mut map: serde_json::Value = serde_json::from_slice(map).unwrap();
    for source in map["sources"].as_array_mut().unwrap() {
        let file = dir.join(source.as_str().unwrap()).canonicalize().unwrap();
        *source = file.to_string_lossy().into_owned().into();
    }
    map
}

#[test]
fn the_corpus_rebuilds_byte_for_byte() {
    let tsc = luna_js2rs::testing::tsc().unwrap_or_else(|e| panic!("{e}"));
    let text = std::fs::read_to_string(corpus().join("emitted.toml")).unwrap();
    let text: toml::Table = toml::from_str(&text).unwrap();
    let record = record();
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("emitted");
    let _ = std::fs::remove_dir_all(&out);
    let mut rebuilt = 0;
    // shortcut: tsc's output only, the tool the repository pins; esbuild's is checked against
    // its record by the tests above, not rebuilt.
    for (tool, modules) in &record.tools {
        let t = &text["tool"][tool.as_str()];
        if t["tool"].as_str() != Some("tsc") {
            continue;
        }
        let version = t["version"].as_str().unwrap();
        assert!(
            tsc.ends_with(format!("{version}/tsc")),
            "{tool} was built by tsc {version}, not the pinned {tsc:?}"
        );
        let command = t["command"].as_str().unwrap();
        for module in modules {
            let (source, files) = &record.modules[module];
            let dir = out.join(tool).join(module);
            let corpus_dir = corpus().join(tool).join(module);
            let mut args = Vec::new();
            for word in command.split_whitespace().skip(1) {
                match word {
                    "<files>" => args.extend(files.iter().map(|f| format!("{source}/{f}"))),
                    w if w.ends_with("/<module>") => args.push(dir.to_string_lossy().into_owned()),
                    w => args.push(w.to_string()),
                }
            }
            let run = std::process::Command::new(&tsc)
                .args(&args)
                .current_dir(root())
                .output()
                .unwrap();
            assert!(
                run.status.success(),
                "{tool}/{module}: {}",
                String::from_utf8_lossy(&run.stdout)
            );
            let (built, kept) = (tree(&dir), tree(&corpus_dir));
            assert_eq!(
                built.keys().collect::<Vec<_>>(),
                kept.keys().collect::<Vec<_>>(),
                "{tool}/{module}"
            );
            for (file, bytes) in &built {
                // A map names its sources from where it is; the rebuilt one is elsewhere.
                if file.ends_with(".map") {
                    let (b, k) = (resolved(bytes, &dir), resolved(&kept[file], &corpus_dir));
                    assert_eq!(b, k, "{tool}/{module}/{file}");
                } else {
                    assert!(*bytes == kept[file], "{tool}/{module}/{file} differs");
                }
                rebuilt += 1;
            }
        }
    }
    assert!(rebuilt > 0);
}

/// An App with the script host, the modules `add` adds and the script module of `manifest`.
fn app(manifest: &str, add: fn(&mut App)) -> App {
    let mut app = App::new();
    app.add_module(luna_script::ScriptHost).unwrap();
    add(&mut app);
    luna_script::load(&mut app, root().join(manifest)).unwrap();
    app
}

fn scene(app: &mut App) {
    app.add_module(luna_scene::SceneModule).unwrap();
}

fn physics(app: &mut App) {
    scene(app);
    app.add_module(luna_physics_module::PhysicsModule::default())
        .unwrap();
}

fn logic(app: &mut App) {
    app.add_module(luna_logic::LogicModule).unwrap();
    physics(app);
}

/// An example module: its directory in the corpus, its manifest, and the modules its App needs.
type Example = (&'static str, &'static str, fn(&mut App));

const EXAMPLES: [Example; 5] = [
    (
        "counter",
        "examples/demo/assets/modules/counter/counter.luna",
        |_| {},
    ),
    (
        "orbit",
        "crates/luna-script/examples/orbit/orbit.luna",
        |_| {},
    ),
    ("spin", "crates/luna-script/examples/guide/spin.luna", scene),
    (
        "turret",
        "crates/luna-script/examples/turret/turret.luna",
        physics,
    ),
    (
        "game.combat",
        "examples/gameplay/scripts/combat/combat.luna",
        logic,
    ),
];

/// What a report says of each function, whatever its file is called and wherever in it the
/// function is: its key without the file's extension, its form, and why it runs interpreted.
/// A position inside a detail is left out: the tool laid the lines out again.
fn forms(out: &Output) -> Vec<(String, Form, Option<Reason>, String)> {
    let entries = out.report.functions.iter();
    entries
        .map(|e| {
            let (file, path) = e.key.split_once('#').unwrap();
            let stem = file.rsplit_once('.').unwrap().0;
            let mut detail = String::new();
            let mut rest = e.detail.as_str();
            while let Some(at) = rest.find(file) {
                let after = &rest[at + file.len()..];
                let position = after.len()
                    - after
                        .trim_start_matches(|c: char| c == ':' || c.is_ascii_digit())
                        .len();
                detail += &rest[..at];
                detail += stem;
                rest = &after[position..];
            }
            detail += rest;
            (format!("{stem}#{path}"), e.form, e.reason, detail)
        })
        .collect()
}

#[test]
fn the_example_modules_built_by_tsc_and_esbuild_compile_as_the_example_s_javascript_does() {
    let record = record();
    let mut compared = 0;
    for (name, manifest, add) in EXAMPLES {
        let dir = root().join(manifest).parent().unwrap().to_path_buf();
        let javascript = luna_script::testing::module(|| app(manifest, add), &dir).unwrap();
        let [(entry, _)] = javascript.files.as_slice() else {
            panic!("{name} is more than one file");
        };
        let expected = luna_js2rs::compile(&javascript).unwrap();
        let compiled = |out: &Output| {
            let all = out.report.functions.iter();
            all.filter(|e| e.form == Form::Compiled).count()
        };
        // Every callback and helper compiles; `load` runs interpreted by rule.
        let all = expected.report.functions.len();
        assert_eq!(
            compiled(&expected),
            all - 1,
            "{name}: {:?}",
            forms(&expected)
        );
        let tools = record.tools.iter();
        for (tool, _) in tools.filter(|(_, modules)| modules.iter().any(|m| m == name)) {
            let path = corpus().join(format!("{tool}/{name}/{entry}"));
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
            let emitted = luna_js2rs::compile(&Module {
                name: javascript.name.clone(),
                files: vec![(entry.clone(), text)],
                contracts: javascript.contracts.clone(),
                provides: javascript.provides.clone(),
            });
            let emitted = emitted.unwrap();
            assert_eq!(forms(&emitted), forms(&expected), "{name} built by {tool}");
            compared += 1;
        }
    }
    // Every example at ES2020 and ES2022, and the counter, which uses `?.` and `??`, below.
    assert_eq!(compared, 17);
}

/// The module `t.emitted` with the JavaScript `main` as its only file.
fn compile(main: &str) -> Output {
    compile_files(main, &[])
}

/// The module `t.emitted` of `main.js` and the files `others`, by path.
fn compile_files(main: &str, others: &[(&str, &str)]) -> Output {
    let files: Vec<_> = [("main.js", main)]
        .into_iter()
        .chain(others.iter().copied())
        .collect();
    compile_module(&files)
}

/// The module `t.emitted` of `files`, by path, its entry first.
fn compile_module(files: &[(&str, &str)]) -> Output {
    let files = files.iter();
    let module = Module {
        name: "t.emitted".into(),
        files: files.map(|(p, t)| (p.to_string(), t.to_string())).collect(),
        contracts: Vec::new(),
        provides: Vec::new(),
    };
    luna_js2rs::compile(&module).unwrap_or_else(|e| panic!("{e}"))
}

/// A JavaScript module with `top` at its top level, whose system `t.emitted.step` runs `body`
/// over the rows of `P { x: f64, y: f64 }` and may read `G { value: u32 }` of the singleton
/// `input`.
fn system(top: &str, body: &str) -> String {
    format!(
        r#"import {{ component, f64, singleton, system, u32 }} from "luna";
const P = component("t.emitted::P", {{ x: f64, y: f64 }});
const G = component("t.emitted::G", {{ value: u32 }});
{top}
export function load() {{
  const input = singleton("t.emitted");
  system({{
    name: "t.emitted.step",
    query: {{ write: [P] }},
    reads: [G],
    run(chunk) {{
{body}
    }},
  }});
}}
"#
    )
}

const STEP: &str = "main.js#load/system[t.emitted.step].run";

/// The Rust of function `key`, which must have compiled.
fn compiled(out: &Output, key: &str) -> String {
    let e = out.entry(key).unwrap_or_else(|| panic!("no {key}"));
    assert_eq!(e.form, Form::Compiled, "{key}: {:?} {}", e.reason, e.detail);
    out.function(key).unwrap().to_string()
}

/// Function `key`'s reason and detail; it must run interpreted.
fn interpreted(out: &Output, key: &str) -> (Reason, String) {
    let e = out.entry(key).unwrap_or_else(|| panic!("no {key}"));
    assert_eq!(e.form, Form::Interpreted, "{key} compiled");
    (e.reason.unwrap(), e.detail.clone())
}

#[test]
fn a_var_used_after_its_declaration_types_as_a_local() {
    let out = compile(&system(
        "",
        "      var p = chunk.write(P);
      for (var i = 0; i < chunk.len; i++) {
        var v = p.x(i) + 1;
        v += p.y(i);
        p.setX(i, v);
      }",
    ));
    let rust = compiled(&out, STEP);
    assert_eq!(out.type_of(STEP, "i"), Some("index"));
    assert_eq!(out.type_of(STEP, "v"), Some("num"));
    assert!(rust.contains("for l_i in 0..chunk.len()"), "{rust}");
    assert!(rust.contains("let mut l_v: f64"), "{rust}");
}

#[test]
fn a_var_read_before_its_declaration_keeps_its_function_interpreted_with_the_reason() {
    let reads_before = "reads `v` before its `var`".to_string();
    // Read on the line above its declaration: `undefined` there, and the last row's value in
    // every later turn of the loop.
    let out = compile(&system(
        "",
        "      var p = chunk.write(P);
      for (var i = 0; i < chunk.len; i++) {
        p.setX(i, v);
        var v = p.y(i);
      }",
    ));
    assert_eq!(interpreted(&out, STEP), (Reason::Construct, reads_before));
    // Read after the block that declares it, which may not have run.
    let out = compile(&system(
        "",
        "      var p = chunk.write(P);
      for (var i = 0; i < chunk.len; i++) {
        if (p.x(i) > 0) {
          var v = p.y(i);
        }
        p.setX(i, v);
      }",
    ));
    let outside = "reads `v` outside the block its `var` is in".to_string();
    assert_eq!(interpreted(&out, STEP), (Reason::Construct, outside));
    // Declared twice: the second declaration assigns to the first's variable.
    let out = compile(&system(
        "",
        "      var p = chunk.write(P);
      for (var i = 0; i < chunk.len; i++) {
        var v = p.x(i);
        var v = p.y(i);
        p.setX(i, v);
      }",
    ));
    let twice = "declares `v` with `var` more than once".to_string();
    assert_eq!(interpreted(&out, STEP), (Reason::Construct, twice));
    // Declared by a statement that is no block: it may not have run either.
    let out = compile(&system(
        "",
        "      var p = chunk.write(P);
      for (var i = 0; i < chunk.len; i++) {
        if (p.x(i) > 0) var v = p.y(i);
        p.setX(i, 1);
      }",
    ));
    let outside = "declares `v` with `var` outside a block".to_string();
    assert_eq!(interpreted(&out, STEP), (Reason::Construct, outside));
}

/// A system's body that adds `value` to `x` of every row.
fn adds(value: &str) -> String {
    format!(
        "      const p = chunk.write(P);
      for (let i = 0; i < chunk.len; i++) p.setX(i, p.x(i) + {value});"
    )
}

#[test]
fn a_captured_var_holds_one_value_from_its_declaration_on() {
    // At the top level and in `load`, declared once and by a statement of its own.
    for top in ["var K = 2;", "export var K = 2;"] {
        compiled(&compile(&system(top, &adds("K"))), STEP);
    }
    let in_load = |before: &str, after: &str| {
        let main = system("", &adds("K"));
        let main = main.replace("  const input", &format!("{before}\n  const input"));
        main.replace("\n}\n", &format!("\n{after}\n}}\n"))
    };
    compiled(&compile(&in_load("  var K = 2;", "")), STEP);
    let twice = "captures 'K', which is declared with `var` more than once";
    let inside = "captures 'K', which is declared with `var` inside a block or a loop";
    for (main, detail) in [
        // The second declaration assigns after the system is registered.
        (in_load("  var K = 2;", "  var K = 3;"), twice),
        (system("var K = 2;\nvar K = 3;", &adds("K")), twice),
        // The declaration may not run, and the variable then holds `undefined`.
        (
            system("if (globalThis.nope) { var K = 2; }", &adds("K")),
            inside,
        ),
        (in_load("  if (globalThis.nope) { var K = 2; }", ""), inside),
        (system("for (var K = 2; K < 2;) {}", &adds("K")), inside),
    ] {
        let why = (Reason::Capture, detail.to_string());
        assert_eq!(interpreted(&compile(&main), STEP), why, "{main}");
    }
}

#[test]
fn void_0_is_undefined() {
    // esbuild writes every `undefined` as `void 0`.
    let body = |undefined: &str| {
        format!(
            "      const p = chunk.write(P);
      const g = chunk.get(input, G);
      if (g === {undefined}) return;
      const h = chunk.get(input, G);
      const scale = h !== {undefined} ? 2 : 1;
      for (let i = 0; i < chunk.len; i++) p.setX(i, p.x(i) * g.value * scale);"
        )
    };
    let emitted = compile(&system("", &body("void 0")));
    let written = compile(&system("", &body("undefined")));
    let rust = compiled(&emitted, STEP);
    assert_eq!(code(&rust), code(&compiled(&written, STEP)));
    assert!(rust.contains("is_none()"), "{rust}");
    // It is a value like `undefined`, which no variable keeps.
    let out = compile(&system("", "      let u = void 0;"));
    let kept = "keeps `undefined` in a variable".to_string();
    assert_eq!(interpreted(&out, STEP), (Reason::Construct, kept));
}

/// Emitted Rust without the comments that quote the source's lines.
fn code(rust: &str) -> Vec<String> {
    let lines = rust.lines().filter(|l| !l.trim_start().starts_with("//"));
    lines.map(str::to_string).collect()
}

/// A module whose system uses `?.` and `??`, and what `tsc` and esbuild wrote of it for ES2019.
const OPS: &str = include_str!("emitted/src/ops/main.ts");
const OPS_TSC: &str = include_str!("emitted/tsc-es2019/ops/main.js");
const OPS_ESBUILD: &str = include_str!("emitted/esbuild-es2019/ops/main.js");

#[test]
fn downleveled_optional_chaining_and_nullish_coalescing_type_as_the_operators() {
    let step = |file: &str| format!("{file}#load/system[t.ops.step].run");
    // The operators as the author wrote them, the types gone.
    let mut ops = OPS.to_string();
    for (typed, plain) in [
        ("import type { Chunk } from \"luna\";\n", ""),
        ("load(): void", "load()"),
        ("chunk: Chunk", "chunk"),
    ] {
        assert!(ops.contains(typed), "{typed}");
        ops = ops.replace(typed, plain);
    }
    let expected = compile_module(&[("main.js", &ops)]);
    let rust = compiled(&expected, &step("main.js"));
    assert!(rust.contains("None => 2.0_f64"), "{rust}");
    for (tool, text, written) in [
        (
            "tsc",
            OPS_TSC,
            "=== null || _a === void 0 ? void 0 : _a.value",
        ),
        ("esbuild", OPS_ESBUILD, "== null ? void 0 : _a.value"),
    ] {
        assert!(text.contains(written), "{tool} wrote no `{written}`");
        let out = compile_module(&[("main.js", text)]);
        assert_eq!(
            code(&compiled(&out, &step("main.js"))),
            code(&rust),
            "{tool}"
        );
        for local in ["gain", "v", "w"] {
            let ty = out.type_of(&step("main.js"), local);
            assert_eq!(
                ty,
                expected.type_of(&step("main.js"), local),
                "{tool}: {local}"
            );
        }
    }
    // swc was not run: this is `tsc`'s test with temporaries named as swc names them, written
    // by hand, beside the operators it stands for.
    let rows = "      for (let i = 0; i < chunk.len; i++) p.setX(i, p.x(i) * gain + w);";
    let operators = "      const p = chunk.write(P);
      const gain = chunk.get(input, G)?.value ?? 1;
      const g = chunk.get(input, G);
      const v = g?.value;
      const w = v ?? 2;";
    let swc = "      var _chunk_get;
      var _chunk_get_value;
      const p = chunk.write(P);
      const gain = (_chunk_get_value = (_chunk_get = chunk.get(input, G)) === null || _chunk_get === void 0 ? void 0 : _chunk_get.value) !== null && _chunk_get_value !== void 0 ? _chunk_get_value : 1;
      const g = chunk.get(input, G);
      const v = g === null || g === void 0 ? void 0 : g.value;
      const w = v !== null && v !== void 0 ? v : 2;";
    let build = |body: &str| compile(&system("", &format!("{body}\n{rows}")));
    let expected = build(operators);
    let out = build(swc);
    assert_eq!(
        code(&compiled(&out, STEP)),
        code(&compiled(&expected, STEP))
    );
    for local in ["gain", "v", "w"] {
        assert_eq!(out.type_of(STEP, local), expected.type_of(STEP, local));
    }
    // A temporary holds a value only inside the operator written out with it.
    let out = build(
        "      var _a;
      const p = chunk.write(P);
      const gain = (_a = chunk.get(input, G)) == null ? void 0 : _a.value;
      const w = _a == null ? 2 : 1;",
    );
    let unset = "uses `_a`, which is declared without a value".to_string();
    assert_eq!(interpreted(&out, STEP), (Reason::Construct, unset));
}

/// A module that reads three enums (one of its own, one it exports and one of `mode.ts`), as
/// `tsc` and esbuild wrote its two files for ES2019. esbuild writes a read of an enum of the
/// same file as the number, so its `main.js` reads only the imported one by name.
const ENUMS_TSC: [&str; 2] = [
    include_str!("emitted/tsc-es2019/enums/main.js"),
    include_str!("emitted/tsc-es2019/enums/mode.js"),
];
const ENUMS_ESBUILD: [&str; 2] = [
    include_str!("emitted/esbuild-es2019/enums/main.js"),
    include_str!("emitted/esbuild-es2019/enums/mode.js"),
];

/// `enum Mode { Idle, Run = 4, Back = -1 }` as `tsc` writes it: the corpus's `mode.js`
/// without its `export`, which a test checks.
const TSC_ENUM: &str = r#"var Mode;
(function (Mode) {
    Mode[Mode["Idle"] = 0] = "Idle";
    Mode[Mode["Run"] = 4] = "Run";
    Mode[Mode["Back"] = -1] = "Back";
})(Mode || (Mode = {}));"#;

/// The same enum as esbuild writes it: the corpus's `mode.js` without its export list, which
/// a test checks.
const ESBUILD_ENUM: &str = r#"var Mode = /* @__PURE__ */ ((Mode2) => {
  Mode2[Mode2["Idle"] = 0] = "Idle";
  Mode2[Mode2["Run"] = 4] = "Run";
  Mode2[Mode2["Back"] = -1] = "Back";
  return Mode2;
})(Mode || {});"#;

/// The same enum in the shape swc is known to write, written by hand: swc was not run, so
/// nothing here is swc's own output.
const SWC_ENUM: &str = r#"var Mode = /*#__PURE__*/ function(Mode) {
    Mode[Mode["Idle"] = 0] = "Idle";
    Mode[Mode["Run"] = 4] = "Run";
    Mode[Mode["Back"] = -1] = "Back";
    return Mode;
}(Mode || {});"#;

/// A system's body that reads two members of `Mode`.
const READS_MODE: &str = "      const p = chunk.write(P);
      for (let i = 0; i < chunk.len; i++) {
        const m = Mode.Run + Mode.Back;
        p.setX(i, p.x(i) + m);
      }";

#[test]
fn a_tsc_enum_and_an_esbuild_enum_become_numeric_constants() {
    let step = "main.js#load/system[t.enums.step].run";
    let numbers = |main: &str| {
        let main = main.replace("Mode.Run", "4").replace("Local.Back", "-1");
        main.replace("Dir.Up", "1")
    };
    for (tool, [main, mode]) in [("tsc", ENUMS_TSC), ("esbuild", ENUMS_ESBUILD)] {
        assert!(
            main.contains("Mode.Run"),
            "{tool} wrote no read of a member"
        );
        let out = compile_module(&[("main.js", main), ("mode.js", mode)]);
        let rust = compiled(&out, step);
        assert_eq!(out.type_of(step, "m"), Some("int53"), "{tool}");
        // The same Rust as with the members' numbers written where they are read.
        let expected = compile_module(&[("main.js", &numbers(main)), ("mode.js", mode)]);
        assert_eq!(code(&rust), code(&compiled(&expected, step)), "{tool}");
    }
    // The enum the tests below declare is the one the tools wrote for `mode.ts`.
    let [_, tsc] = ENUMS_TSC;
    let tsc = tsc.replace("export var Mode;", "var Mode;");
    assert_eq!(tsc.split("\n//# ").next(), Some(TSC_ENUM));
    let [_, esbuild] = ENUMS_ESBUILD;
    assert_eq!(esbuild.split("\nexport {").next(), Some(ESBUILD_ENUM));
    // In one file with its reader, where `tsc` leaves the read as it is, and in the shape
    // swc writes.
    let literals = READS_MODE.replace("Mode.Run + Mode.Back", "4 + -1");
    let expected = compile(&system("", &literals));
    for (tool, top) in [
        ("tsc", TSC_ENUM),
        ("esbuild", ESBUILD_ENUM),
        ("swc", SWC_ENUM),
    ] {
        let out = compile(&system(top, READS_MODE));
        let rust = compiled(&out, STEP);
        assert_eq!(code(&rust), code(&compiled(&expected, STEP)), "{tool}");
        assert_eq!(out.type_of(STEP, "m"), Some("int53"), "{tool}");
    }
}

#[test]
fn a_function_calls_a_reader_of_an_enum_of_another_file() {
    // The enum is not in scope where the caller is, and need not be: a reader captures
    // nothing of its enum.
    let util = format!("{TSC_ENUM}\nexport function run(x) {{ return x + Mode.Run; }}");
    let top = "import { run } from \"./util.js\";\nfunction twice(x) { return run(x) + run(x); }";
    let main = system(top, &adds("run(1) + twice(1)"));
    let out = compile_files(&main, &[("util.js", &util)]);
    for key in [STEP, "main.js#twice", "util.js#run"] {
        compiled(&out, key);
    }
}

#[test]
fn an_enum_whose_members_are_read_where_values_are_read_stays_its_constants() {
    let reads = "const table = { [Mode.Run]: 1, back: Mode.Back };
function pick(m = Mode.Idle) {
  switch (m) { case Mode.Run: return 1; }
  return m === Mode.Back ? Mode.Run : -Mode.Idle;
}
const list = [Mode.Run, (Mode.Back)];
let last;
last = Mode.Run;
for (let i = Mode.Idle; i < Mode.Run; i++) { String(Mode.Run, `${Mode.Back}`); }
if (Mode.Run) { Mode.Run.toFixed(); list[Mode.Idle]; }
while (!Mode.Run) { throw Mode.Run; }";
    for top in [TSC_ENUM, ESBUILD_ENUM] {
        let out = compile(&system(&format!("{top}\n{reads}"), READS_MODE));
        compiled(&out, STEP);
    }
    // A place that is not known to read the member's value is taken to write it.
    let written = "captures 'Mode', an enum that is written or handed on after its declaration";
    for unknown in [
        "Mode.Run`x`;",
        "for (Mode.Run of [9]) {}",
        "Mode.Run ||= 9;",
    ] {
        let out = compile(&system(&format!("{TSC_ENUM}\n{unknown}"), READS_MODE));
        let why = (Reason::Capture, written.to_string());
        assert_eq!(interpreted(&out, STEP), why, "{unknown}");
    }
}

/// The corpus's module `computed` as `tsc` and as esbuild wrote it: `main.js`, then `mode.js`.
const COMPUTED: [(&str, [&str; 2]); 2] = [
    (
        "tsc",
        [
            include_str!("emitted/tsc-es2019/computed/main.js"),
            include_str!("emitted/tsc-es2019/computed/mode.js"),
        ],
    ),
    (
        "esbuild",
        [
            include_str!("emitted/esbuild-es2019/computed/main.js"),
            include_str!("emitted/esbuild-es2019/computed/mode.js"),
        ],
    ),
];

#[test]
fn an_enum_with_a_computed_or_a_string_member_gives_one_reason_in_tsc_s_shape_and_esbuild_s() {
    for (tool, [main, mode]) in COMPUTED {
        let out = compile_module(&[("main.js", main), ("mode.js", mode)]);
        for (system, name) in [("step", "Computed"), ("text", "Text")] {
            let key = format!("main.js#load/system[t.computed.{system}].run");
            let detail =
                format!("captures '{name}', an enum with a member that is not a number literal");
            assert_eq!(interpreted(&out, &key), (Reason::Capture, detail), "{tool}");
        }
    }
}

#[test]
fn an_import_of_a_name_a_file_exports_from_another_says_it_is_not_followed() {
    // `mode.js` declares an enum `Mode` it does not export, and exports another file's.
    let mode = format!("{TSC_ENUM}\nexport * from \"./third.js\";");
    let third = "export const Mode = { Nope: 9 };";
    let body = READS_MODE.replace("Mode.Run + Mode.Back", "Mode.Nope");
    let main = system("import { Mode } from \"./mode.js\";", &body);
    let out = compile_files(&main, &[("mode.js", &mode), ("third.js", third)]);
    let detail = "imports `Mode`, which `mode.js` does not export from its own top level (a \
                  name a file exports from another is not followed)";
    assert_eq!(
        interpreted(&out, STEP),
        (Reason::Construct, detail.to_string())
    );
}

#[test]
fn an_enum_written_after_its_declaration_keeps_its_readers_interpreted() {
    let written = "captures 'Mode', an enum that is written or handed on after its declaration";
    for top in [TSC_ENUM, ESBUILD_ENUM] {
        for after in [
            "Mode = { Run: 9, Back: 9 };",
            "Mode.Run = 9;",
            "Mode.Run++;",
            "delete Mode.Run;",
            "[Mode.Run] = [9];",
            "Object.assign(Mode, { Run: 9 });",
            "Mode[\"Run\"] = 9;",
        ] {
            let out = compile(&system(&format!("{top}\n{after}"), READS_MODE));
            let why = (Reason::Capture, written.to_string());
            assert_eq!(interpreted(&out, STEP), why, "{after}");
        }
    }
    // Written in another file of the module, which may do so before the reader runs.
    let exported = TSC_ENUM.replace("var Mode;", "export var Mode;");
    let main = system(
        "import { Mode } from \"./mode.js\";\nimport \"./tune.js\";",
        READS_MODE,
    );
    for tune in [
        "import { Mode as M } from \"./mode.js\";\nM.Run = 9;",
        "import * as mode from \"./mode.js\";\nmode.Mode.Run = 9;",
        "export { Mode } from \"./mode.js\";",
        "export * from \"./mode.js\";",
    ] {
        let out = compile_files(&main, &[("mode.js", &exported), ("tune.js", tune)]);
        let why = (Reason::Capture, written.to_string());
        assert_eq!(interpreted(&out, STEP), why, "{tune}");
    }
    // A member that is not a number literal: luna has no value to put where it is read.
    let text = TSC_ENUM.replace(
        "Mode[Mode[\"Run\"] = 4] = \"Run\";",
        "Mode[\"Run\"] = \"run\";",
    );
    let out = compile(&system(&text, READS_MODE));
    let detail = "captures 'Mode', an enum with a member that is not a number literal";
    let why = (Reason::Capture, detail.to_string());
    assert_eq!(interpreted(&out, STEP), why);
}

/// A module of `main.ts` and `lib/math.ts` (each declares a `count`, and `lib/math.ts` an enum
/// `Mode` that `main.ts` reads) as esbuild bundled it: one file, top-level bindings as `var`,
/// the second `count` renamed, the enum's member inlined and the exports in a list at the end.
const BUNDLE: &str = include_str!("emitted/esbuild-bundle/bundle/main.js");

#[test]
fn bundler_renamed_bindings_pure_comments_and_export_lists_compile() {
    let step = "main.js#load/system[t.bundle.step].run";
    let out = compile(BUNDLE);
    let rust = compiled(&out, step);
    assert!(rust.contains("cap.count2"), "{rust}");
    let scale = compiled(&out, "main.js#scale");
    assert!(scale.contains("cap.count)"), "{scale}");
    compiled(&out, "main.js#clamp");
    assert_eq!(out.warnings, [] as [&str; 0]);
    // Written by hand in the shapes bundlers also emit: a directive at the top of the file
    // and of a function, a call marked as free of side effects, and a name exported under
    // another.
    assert!(BUNDLE.contains("var count2 = 3;") && BUNDLE.contains("4 /* Run */"));
    let marked = BUNDLE
        .replacen("import {", "\"use strict\";\nimport {", 1)
        .replace(
            "    run(chunk) {\n",
            "    run(chunk) {\n      \"use strict\";\n",
        )
        .replace("var P = component(", "var P = /* @__PURE__ */ component(")
        .replace("  P,\n", "  P as Body,\n");
    let out = compile(&marked);
    assert_eq!(code(&compiled(&out, step)), code(&rust));
    compiled(&out, "main.js#scale");
}

#[test]
fn an_object_that_is_not_filled_as_tools_fill_an_enum_is_no_enum() {
    let member = "Mode[Mode[\"Run\"] = 4] = \"Run\";";
    let tsc =
        |body: &str| format!("var Mode;\n(function (Mode) {{ {body} }})(Mode || (Mode = {{}}));");
    let fill = tsc(member).replace("var Mode;\n", "");
    let one = tsc(member);
    compiled(&compile(&system(&one, &adds("Mode.Run"))), STEP);
    let assigned = "which is assigned after it is initialised and is no module cell";
    let no_enum = "a namespace or another object that a function fills, not an enum";
    let shapes = [
        // The object the function fills is not the variable's.
        (
            "var Mode;\n(function (M) { M[M[\"Run\"] = 4] = \"Run\"; })(Mode || {});".to_string(),
            "which has no value",
        ),
        (
            "var Mode = ((M) => { M[M[\"Run\"] = 4] = \"Run\"; })(Mode || {});".to_string(),
            "which luna cannot type",
        ),
        (
            format!("var Mode = (function (Mode) {{ {member} }})(Mode || (Mode = {{}}));"),
            assigned,
        ),
        // A member's slot is assigned something else than its name.
        (
            tsc("Mode[Mode[\"Run\"] = 4] = (Mode[\"Run\"] = 9);"),
            no_enum,
        ),
        (tsc("Mode[Mode[\"Run\"] = 4] = \"Walk\";"), no_enum),
        // A value that is not finite takes the slot of a member named `Infinity`.
        (
            tsc(&format!("{member} Mode[Mode[\"Far\"] = 1e999] = \"Far\";")),
            no_enum,
        ),
        // Declared again, or as a `let`.
        (format!("{one}\nvar Mode = {{ Run: 9 }};"), assigned),
        (
            format!("{one}\nfor (var Mode of [{{ Run: 9 }}]) {{}}"),
            assigned,
        ),
        (
            format!("{ESBUILD_ENUM}\nvar Mode = {{ Run: 9 }};"),
            "which is declared with `var` more than once",
        ),
        (one.replace("var Mode;", "let Mode;"), assigned),
        // Filled where the call may not run, or declared where the declaration may not.
        (format!("var Mode;\nfunction init() {{ {fill} }}"), assigned),
        (
            format!("var Mode;\nif (globalThis.nope) {{ {fill} }}"),
            assigned,
        ),
        (
            format!("var Mode;\nconst init = () => {{ {fill} }};"),
            assigned,
        ),
        (format!("{{ {one} }}"), assigned),
        (
            format!("if (globalThis.nope) {{ {ESBUILD_ENUM} }}"),
            "which is declared with `var` inside a block or a loop",
        ),
    ];
    for (top, what) in shapes {
        let out = compile(&system(&top, &adds("Mode.Run")));
        let why = (Reason::Capture, format!("captures 'Mode', {what}"));
        assert_eq!(interpreted(&out, STEP), why, "{top}");
    }
    // `__proto__` names no property of the object.
    let out = compile(&system(
        &tsc("Mode[Mode[\"__proto__\"] = 4] = \"__proto__\";"),
        &adds("Mode.__proto__"),
    ));
    let why = (Reason::Capture, format!("captures 'Mode', {no_enum}"));
    assert_eq!(interpreted(&out, STEP), why);
    // A namespace, which `tsc` writes in the shape of an enum.
    let space = "var Tune;\n(function (Tune) { Tune.gain = 2; })(Tune || (Tune = {}));";
    let out = compile(&system(space, &adds("Tune.gain")));
    let why = (Reason::Capture, format!("captures 'Tune', {no_enum}"));
    assert_eq!(interpreted(&out, STEP), why);
}

#[test]
fn an_enum_that_a_file_hands_on_or_imports_as_a_default_keeps_its_readers_interpreted() {
    let written = "captures 'Mode', an enum that is written or handed on after its declaration";
    let why = (Reason::Capture, written.to_string());
    let exported = TSC_ENUM.replace("var Mode;", "export var Mode;");
    let import = "import { Mode } from \"./mode.js\";";
    let main = system(&format!("{import}\nimport \"./tune.js\";"), READS_MODE);
    // A file that only reads members changes nothing.
    let reads = format!("{import}\nexport const run = Mode.Run;");
    let out = compile_files(&main, &[("mode.js", &exported), ("tune.js", &reads)]);
    compiled(&out, STEP);
    // A file that exports the enum it imports hands it to a third, which writes it.
    let mid = format!("{import}\nexport {{ Mode }};");
    let tune = "import { Mode } from \"./mid.js\";\nMode.Run = 9;";
    let files = [
        ("mode.js", exported.as_str()),
        ("tune.js", tune),
        ("mid.js", &mid),
    ];
    assert_eq!(interpreted(&compile_files(&main, &files), STEP), why);
    // The reader's own file exports it under another name.
    let renamed = system(
        &format!("{import}\nimport \"./tune.js\";\nexport {{ Mode as Other }};"),
        READS_MODE,
    );
    let tune = "import { Other } from \"./main.js\";\nOther.Run = 9;";
    let files = [("mode.js", exported.as_str()), ("tune.js", tune)];
    assert_eq!(interpreted(&compile_files(&renamed, &files), STEP), why);
    // The enum is its file's default export too, and a default import writes it.
    let both = format!("{TSC_ENUM}\nexport {{ Mode, Mode as default }};");
    let tune = "import M from \"./mode.js\";\nM.Run = 9;";
    let files = [("mode.js", both.as_str()), ("tune.js", tune)];
    assert_eq!(interpreted(&compile_files(&main, &files), STEP), why);
    // A dynamic import gives the file's namespace to code no rule follows.
    let tune = "import(\"./mode.js\").then((m) => { m.Mode.Run = 9; });";
    let files = [("mode.js", exported.as_str()), ("tune.js", tune)];
    assert_eq!(interpreted(&compile_files(&main, &files), STEP), why);
    // A default import that only reads members changes nothing.
    let tune = "import M from \"./mode.js\";\nexport const run = M.Run;";
    let files = [("mode.js", both.as_str()), ("tune.js", tune)];
    compiled(&compile_files(&main, &files), STEP);
}

#[test]
fn object_assign_as_tools_write_a_spread_before_es2018_runs_interpreted_with_a_reason() {
    let spread = "      const o = { a: 1, b: 2 };\n      const q = { ...o, b: 3 };\n";
    let compiled_out = compile(&system("", &format!("{spread}{}", adds("q.a + q.b"))));
    compiled(&compiled_out, STEP);
    let assign = spread.replace(
        "{ ...o, b: 3 }",
        "Object.assign(Object.assign({}, o), { b: 3 })",
    );
    let out = compile(&system("", &format!("{assign}{}", adds("q.a + q.b"))));
    let (_, detail) = interpreted(&out, STEP);
    assert_eq!(detail, "calls `.assign` of `Object`");
}

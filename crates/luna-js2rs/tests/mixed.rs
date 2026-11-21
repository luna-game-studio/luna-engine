//! A module crate of Rust and JavaScript as its build script builds it: the functions of the
//! entry file the Rust part calls are the ones `src/script.rs` declares with
//! `luna_abi::script_exports!`.

use std::path::PathBuf;

#[test]
fn module_toml_names_the_javascript_entry_and_its_imports() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mixed/source");
    std::fs::create_dir_all(dir.join("lib")).unwrap();
    let write = |p: &str, t: &str| std::fs::write(dir.join(p), t).unwrap();
    write(
        "module.toml",
        "[module]\nname = 't.source'\nversion = '0.1.0'\nscript = 'lib/entry.js'\n\
         [module.when.web]\nscript = 'lib/web.js'\n",
    );
    write(
        "lib/entry.js",
        "import './helper';\nexport function load() {}\n",
    );
    write("lib/helper.js", "export const answer = 42;\n");
    write("lib/web.js", "export function load() {}\n");
    let sources = luna_js2rs::sources(&dir.join("module.toml")).unwrap();
    assert_eq!(sources.name, "t.source");
    let files: Vec<&str> = sources.files.iter().map(|(p, _)| p.as_str()).collect();
    assert_eq!(files, ["lib/entry.js", "lib/helper.js"]);
    let web = luna_js2rs::sources_for(&dir.join("module.toml"), &["web", "debug"]).unwrap();
    assert_eq!(
        web.files,
        [("lib/web.js".into(), "export function load() {}\n".into())]
    );
}

#[test]
fn a_relative_import_with_only_typescript_reports_the_source_file() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mixed/typescript");
    std::fs::create_dir_all(&dir).unwrap();
    let write = |p: &str, t: &str| std::fs::write(dir.join(p), t).unwrap();
    write("module.toml", MANIFEST);
    write("m.js", "import './helper';\nexport function load() {}\n");
    write("helper.ts", "export const answer: number = 42;\n");
    let why = luna_js2rs::sources(&dir.join("module.toml")).err().unwrap();
    assert!(
        why.contains("helper.ts") && why.contains("JavaScript"),
        "{why}"
    );
}

#[test]
fn the_library_records_the_layout_of_a_script_api_entry() {
    let rust = build(
        "api",
        r#"import { api as table, record as row, f64 as number, u32 } from "luna";
const Input = row("t.mixed.v1::Input", { increment: u32, value: number });
const Output = row("t.mixed.v1::Output", { value: number });
const Reads = table("t.mixed.v1", { minor: 1 }, {
  read: { since: 1, thread: "chunk", input: Input, output: Output },
});
export function load() {
  table.provide(Reads, {
    read(cx, { increment, value }) { return { value: value + increment }; },
  });
}
"#,
        "",
    )
    .unwrap();
    assert!(rust.contains("m.js#load/api[t.mixed.v1].read"), "{rust}");
    assert!(rust.contains(r#""kind":"api_entry""#), "{rust}");
    assert!(
        rust.contains(r#""api":{"minor":1,"name":"t.mixed.v1"}"#),
        "{rust}"
    );
    assert!(
        rust.contains(r#""kind":"f64","name":"value","offset":8"#),
        "{rust}"
    );
}

#[test]
fn an_api_entry_with_a_field_luna_cannot_emit_runs_interpreted() {
    let source = r#"import { api, record, u32 } from "luna";
const Input = record("t.mixed.v1::Input", { "1": u32 });
const Output = record("t.mixed.v1::Output", { value: u32 });
const Table = api("t.mixed.v1", { minor: 0 }, {
  read: { since: 0, thread: "chunk", input: Input, output: Output },
});
export function load() {
  api.provide(Table, { read() { return { value: 42 }; } });
}
"#;
    let output = luna_js2rs::compile(&luna_js2rs::Module {
        name: "t.mixed".into(),
        files: vec![("main.js".into(), source.into())],
        contracts: Vec::new(),
    })
    .unwrap();
    let entry = output.entry("main.js#load/api[t.mixed.v1].read").unwrap();
    assert_eq!(entry.form, luna_js2rs::Form::Interpreted);
    assert!(entry.detail.contains("field `1`"), "{entry:?}");
}

const MANIFEST: &str = "[module]\nname = 't.mixed'\nversion = '0.1.0'\nscript = 'm.js'\n";

/// A crate in a directory of its own named `test`: manifest `module.toml`, entry `m.js` of
/// `script`, and `src/script.rs` of `rust`. Builds it and gives the generated Rust, or why the
/// build failed.
fn build(test: &str, script: &str, rust: &str) -> Result<String, String> {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("mixed")
        .join(test);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let write = |p: &str, t: &str| std::fs::write(dir.join(p), t).unwrap();
    write("module.toml", MANIFEST);
    write("m.js", script);
    write("src/script.rs", rust);
    write("src/lib.rs", "pub mod script;\n");
    luna_js2rs::build_at(&dir.join("module.toml"), Some(&dir.join("src")), &dir, None)?;
    Ok(std::fs::read_to_string(dir.join("luna_compiled.rs")).unwrap())
}

const SCRIPT: &str = "export function twice(x) { return x * 2; }
export function negative(x) { return x < 0; }
export function load() {}
";

#[test]
fn an_export_the_rust_part_declares_gets_a_rust_symbol() {
    let rust = build(
        "declared",
        SCRIPT,
        "luna_abi::script_exports! {\n    /// Twice `x`.\n    fn twice(x: f64) -> f64;\n    \
         fn negative(x: f64) -> bool;\n}\n",
    )
    .unwrap();
    assert!(
        rust.contains("pub fn twice(__host: luna_abi::Host, x: f64) -> Result<f64, i32>"),
        "{rust}"
    );
    assert!(
        rust.contains("pub fn negative(__host: luna_abi::Host, x: f64) -> Result<bool, i32>"),
        "{rust}"
    );
}

#[test]
fn a_declared_export_the_entry_does_not_export_is_a_build_error_naming_it() {
    let why = build(
        "missing",
        SCRIPT,
        "luna_abi::script_exports! {\n    fn thrice(x: f64) -> f64;\n}\n",
    )
    .unwrap_err();
    assert!(why.contains("`thrice`"), "{why}");
    assert!(why.contains("m.js"), "{why}");
    assert!(why.contains("script_exports!"), "{why}");
}

#[test]
fn a_declared_export_with_another_number_of_parameters_is_a_build_error() {
    let why = build(
        "arity",
        SCRIPT,
        "luna_abi::script_exports! {\n    fn twice(x: f64, y: f64) -> f64;\n}\n",
    )
    .unwrap_err();
    assert!(why.contains("`twice`"), "{why}");
    assert!(
        why.contains("2 parameters") && why.contains("takes 1"),
        "{why}"
    );
}

#[test]
fn an_export_without_a_declaration_has_no_rust_symbol_and_no_warning() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mixed/undeclared");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let write = |p: &str, t: &str| std::fs::write(dir.join(p), t).unwrap();
    write("module.toml", MANIFEST);
    write("m.js", SCRIPT);
    write("src/script.rs", "pub fn half(x: f64) -> f64 { x / 2.0 }\n");
    write("src/lib.rs", "pub mod script;\n");
    let lines =
        luna_js2rs::build_at(&dir.join("module.toml"), Some(&dir.join("src")), &dir, None).unwrap();
    // A function without callers runs interpreted, and is said to; nothing says it lacks a
    // Rust symbol.
    let warned: Vec<&String> = (lines.iter())
        .filter(|l| l.starts_with("cargo:warning=") && l.contains("Rust"))
        .collect();
    assert!(warned.is_empty(), "{warned:?}");
    let rust = std::fs::read_to_string(dir.join("luna_compiled.rs")).unwrap();
    assert!(!rust.contains("pub fn twice("), "{rust}");
    assert!(!rust.contains("pub fn negative("), "{rust}");
}

#[test]
fn a_declared_type_crosses_by_its_whole_path_not_its_last_name() {
    for ty in ["other::Entity", "luna_abi::f64", "my::bool"] {
        let why = build(
            "path",
            SCRIPT,
            &format!("luna_abi::script_exports! {{\n    fn twice(x: {ty}) -> f64;\n}}\n"),
        )
        .unwrap_err();
        assert!(why.contains("does not cross"), "{ty}: {why}");
    }
    for ty in ["Entity", "luna_js_rt::Entity", "::luna_js_rt::Entity"] {
        let rust = build(
            "path",
            SCRIPT,
            &format!("luna_abi::script_exports! {{\n    fn twice(x: {ty}) -> f64;\n}}\n"),
        )
        .unwrap();
        assert!(rust.contains("pub fn twice("), "{ty}: {rust}");
    }
}

#[test]
fn a_script_entry_outside_the_module_s_directory_is_refused_as_the_load_refuses_it() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mixed/outside");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("m")).unwrap();
    std::fs::write(root.join("outside.js"), "export function load() {}\n").unwrap();
    let outside = root.join("outside.js");
    for script in [
        "../outside.js",
        "lib/../../outside.js",
        outside.to_str().unwrap(),
    ] {
        let manifest = root.join("m/module.toml");
        let text = format!("[module]\nname = 't.out'\nversion = '0.1.0'\nscript = {script:?}\n");
        std::fs::write(&manifest, text).unwrap();
        let why = luna_js2rs::entry(&manifest).unwrap_err();
        assert!(why.contains("module's directory"), "{script}: {why}");
        let why = luna_js2rs::sources(&manifest).err().unwrap();
        assert!(why.contains("module's directory"), "{script}: {why}");
    }
}

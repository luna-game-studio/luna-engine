//! The scripting guide: its example module works, and every code block of the guide is an
//! excerpt of the example script modules or of this file, and so is every script block of the
//! module-authoring guide (the mixed module's among them).

mod common;

use std::path::{Path, PathBuf};

use common::*;
use luna_app::App;
use luna_script::testing::check_script_module;

fn spin_app() -> App {
    let mut app = eval_app();
    app.add_module(luna_scene::SceneModule).unwrap();
    luna_script::load(&mut app, "examples/guide/luna.module").unwrap();
    app
}

#[test]
fn the_guide_module_keeps_the_module_contract_and_passes_its_tests() {
    check_script_module(spin_app, "examples/guide").unwrap();
}

/// Every file under `dir`, recursively.
fn files(dir: &Path, into: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, into);
        } else {
            into.push(path);
        }
    }
}

/// The code blocks of the guide at `path` whose language `check` accepts, as (language, code).
fn blocks(root: &Path, path: &str, check: fn(&str) -> bool) -> Vec<(String, String)> {
    let guide = std::fs::read_to_string(root.join(path)).unwrap();
    let fence = "`".repeat(3);
    let blocks = guide.split(&fence).skip(1).step_by(2);
    blocks
        .map(|b| b.split_once('\n').unwrap())
        .filter(|(lang, _)| check(lang))
        .map(|(lang, code)| (lang.to_string(), code.trim_end().to_string()))
        .collect()
}

#[test]
fn every_code_block_of_the_scripting_guide_is_an_excerpt_of_the_examples() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut paths = Vec::new();
    files(&root.join("crates/luna-script/examples"), &mut paths);
    files(
        &root.join("examples/fps-and-replay/assets/modules"),
        &mut paths,
    );
    files(&root.join("fixtures/gameplay/scripts"), &mut paths);
    files(&root.join("fixtures/mixed/armor"), &mut paths);
    paths.push(root.join("crates/luna-script/tests/guide.rs"));
    let sources: Vec<String> = paths
        .iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .collect();
    let guide = blocks(&root, "docs/guides/scripting.md", |lang| lang != "text");
    // The module-authoring guide's other blocks are sketches in Rust, C and the text format.
    let authoring = blocks(&root, "docs/guides/module-authoring.md", |lang| {
        lang == "ts" || lang == "js"
    });
    assert!(guide.len() >= 10, "only {} code blocks found", guide.len());
    assert!(
        !authoring.is_empty(),
        "the module-authoring guide shows no script"
    );
    for (lang, code) in guide.iter().chain(&authoring) {
        assert!(
            sources.iter().any(|s| s.contains(code.as_str())),
            "a {lang} block of a guide is not in the examples:\n{code}"
        );
    }
}

//! The scripting guide: its example module works, and every code block of the guide is an
//! excerpt of the example script modules or of this file.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use luna_app::App;
use luna_script::testing::check_script_module;

fn spin_app() -> App {
    let mut app = eval_app();
    app.add_module(luna_scene::SceneModule).unwrap();
    luna_script::load(&mut app, "examples/guide/spin.toml").unwrap();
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

#[test]
fn every_code_block_of_the_scripting_guide_is_an_excerpt_of_the_examples() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut paths = Vec::new();
    files(&root.join("crates/luna-script/examples"), &mut paths);
    files(&root.join("crates/luna-example-gameplay/scripts"), &mut paths);
    paths.push(root.join("crates/luna-script/tests/guide.rs"));
    let sources: Vec<String> = paths
        .iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .collect();
    let guide = std::fs::read_to_string(root.join("docs/guides/scripting.md")).unwrap();
    let fence = "`".repeat(3);
    let mut checked = 0;
    for block in guide.split(&fence).skip(1).step_by(2) {
        let (lang, code) = block.split_once('\n').unwrap();
        if lang == "text" {
            continue;
        }
        assert!(
            sources.iter().any(|s| s.contains(code.trim_end())),
            "a {lang} block of the guide is not in the examples:\n{code}"
        );
        checked += 1;
    }
    assert!(checked >= 10, "only {checked} code blocks found");
}

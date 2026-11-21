//! The manifest of a `[module."<name>"]` table: `luna.module` in its directory.

use luna_scene::{Form, ModuleSection, module_manifest_at};

fn section(name: &str) -> ModuleSection {
    ModuleSection {
        name: name.into(),
        path: "m".into(),
        form: Form::Interpreted,
    }
}

/// A project root of its own with `luna.module` of `text` in `m/`, unless `text` is `None`.
fn project(test: &str, text: Option<&str>) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
        "luna-module-manifest-{test}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("m")).unwrap();
    if let Some(text) = text {
        std::fs::write(root.join("m/luna.module"), text).unwrap();
    }
    root
}

#[test]
fn the_manifest_of_a_module_table_is_module_toml_in_its_directory() {
    let root = project(
        "found",
        Some("[module]\nname = \"game.x\"\nversion = \"0.1.0\"\n"),
    );
    assert_eq!(
        module_manifest_at(&root, &section("game.x")).unwrap(),
        "m/luna.module"
    );
}

#[test]
fn a_manifest_that_does_not_parse_is_reported_at_its_line() {
    let root = project("broken", Some("[module]\nversion = \n"));
    let err = module_manifest_at(&root, &section("game.x")).unwrap_err();
    assert!(err.starts_with("m/luna.module:2:"), "{err}");
}

#[test]
fn a_directory_holding_another_module_s_manifest_or_none_is_refused_naming_both() {
    let root = project(
        "other",
        Some("[module]\nname = \"game.y\"\nversion = \"0.1.0\"\n"),
    );
    let err = module_manifest_at(&root, &section("game.x")).unwrap_err();
    assert!(err.contains("game.x") && err.contains("game.y"), "{err}");
    let root = project("none", None);
    let err = module_manifest_at(&root, &section("game.x")).unwrap_err();
    assert!(
        err.contains("game.x") && err.contains("luna.module"),
        "{err}"
    );
}

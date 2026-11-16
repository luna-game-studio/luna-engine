//! The manifest of a `[module."<name>"]` table among the files of its directory.

use luna_scene::{Form, ModuleSection, module_manifest};

fn section(name: &str) -> ModuleSection {
    ModuleSection {
        name: name.into(),
        path: "m".into(),
        form: Form::Interpreted,
    }
}

fn files(files: &[(&str, &str)]) -> Vec<(String, String)> {
    let all = files.iter();
    all.map(|(p, t)| (p.to_string(), t.to_string())).collect()
}

#[test]
fn a_manifest_that_does_not_parse_is_reported_at_its_line_when_none_matches() {
    let broken = "[module game.x]\nversion = \n";
    let err = module_manifest(&section("game.x"), files(&[("m/a.luna", broken)])).unwrap_err();
    assert!(err.starts_with("m/a.luna:2:"), "{err}");
}

#[test]
fn two_manifests_of_one_module_in_its_directory_are_refused_by_name() {
    let text = "[module game.x]\nversion = \"0.1.0\"\n";
    let both = files(&[("m/a.luna", text), ("m/b.luna", text)]);
    let err = module_manifest(&section("game.x"), both).unwrap_err();
    assert!(
        err.contains("m/a.luna") && err.contains("m/b.luna"),
        "{err}"
    );
}

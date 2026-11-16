//! A project's own modules: its `[module <name>]` sections, the form each takes per build, how
//! the App loads them, and `luna-module`, which builds their libraries.

use std::path::{Path, PathBuf};

use luna::Project;
use luna::luna_scene::{Form, ModuleSection};

/// A fresh project directory named after `test` holding `files`; returns its `project.luna`.
fn project(test: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("modules-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    for (path, text) in files {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    root.join("project.luna")
}

const SECTIONS: &str = "[project]\nname = \"Sections\"\nmodules = [luna.script]\n\n\
                        [module game.combat]\npath = \"scripts/combat/combat.luna\"\n\
                        form = compiled\n\n\
                        [when web]\nform = interpreted\n\n\
                        [module game.armor]\npath = \"modules/armor/armor.luna\"\n\
                        form = compiled\n\n\
                        [when debug]\nform = compiled\n\n\
                        [module game.ui]\npath = \"ui/ui.luna\"\n\n\
                        [when release]\nform = jit\n";

fn sections(tags: &[&str]) -> Vec<(String, String, Form)> {
    let project = Project::from_text(SECTIONS, tags).unwrap();
    let all = project.module_sections.iter();
    let all = all.map(|ModuleSection { name, path, form }| (name.clone(), path.clone(), *form));
    all.collect()
}

#[test]
fn module_sections_give_each_module_its_path_and_form_per_build() {
    let section = |name: &str, path: &str, form| (name.to_string(), path.to_string(), form);
    let combat = |form| section("game.combat", "scripts/combat/combat.luna", form);
    let armor = |form| section("game.armor", "modules/armor/armor.luna", form);
    let ui = |form| section("game.ui", "ui/ui.luna", form);
    // A release build takes each section's `form`, `interpreted` when it names none, and the
    // `[when]` sections that match its tags.
    assert_eq!(
        sections(&["native", "release"]),
        [
            combat(Form::Compiled),
            armor(Form::Compiled),
            ui(Form::Jit)
        ]
    );
    assert_eq!(
        sections(&["web", "release"]),
        [
            combat(Form::Interpreted),
            armor(Form::Compiled),
            ui(Form::Jit)
        ]
    );
    // A debug build runs each module through the typed tier unless a `[when]` names its form.
    assert_eq!(
        sections(&["native", "debug"]),
        [combat(Form::Jit), armor(Form::Compiled), ui(Form::Jit)]
    );
    assert_eq!(
        sections(&["web", "debug"]),
        [
            combat(Form::Interpreted),
            armor(Form::Compiled),
            ui(Form::Jit)
        ]
    );
}

#[test]
fn a_module_section_without_a_path_or_with_an_unknown_form_fails_at_its_line() {
    let text = "[project]\nname = \"Bad\"\n\n[module game.x]\nform = compiled\n";
    let err = Project::from_text(text, &["native", "release"]).unwrap_err();
    assert!(err.starts_with("4:1:") && err.contains("`path`"), "{err}");
    let text = "[project]\nname = \"Bad\"\n\n[module game.x]\npath = \"x/x.luna\"\n\
                form = native\n";
    let err = Project::from_text(text, &["native", "release"]).unwrap_err();
    assert!(err.starts_with("6:1:") && err.contains("compiled, jit or interpreted"), "{err}");
}

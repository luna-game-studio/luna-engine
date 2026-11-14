//! The asset tool, `luna-asset`: check, import and pack over a project, headless.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A fresh project directory named after `test` holding `files`; returns its root.
fn project(test: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("asset-tool-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    for (path, bytes) in files {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes).unwrap();
    }
    root
}

fn tool(root: &Path, args: &[&str]) -> Output {
    let project = root.join("project.luna");
    Command::new(env!("CARGO_BIN_EXE_luna-asset"))
        .arg("--project")
        .arg(&project)
        .args(args)
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

const PROJECT: &[u8] = b"[project]\nname = \"Tool\"\nmodules = [luna.scene, luna.assets]\n";

#[test]
fn luna_asset_check_reports_errors_with_positions_and_exits_nonzero() {
    let root = project(
        "check",
        &[
            ("project.luna", PROJECT),
            (
                "scenes/good.scene.toml",
                b"[scene]\nid = \"4nqfxpn5nv\"\nTransform = {}\n",
            ),
            (
                "scenes/bad.scene.toml",
                b"[scene]\nid = \"5k6m7n8p9q\"\n\n[[entity]]\nname = \"a\"\nTransform.scal = [2, 2, 2]\n",
            ),
        ],
    );
    let out = tool(&root, &["check"]);
    let err = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("scenes/bad.scene.toml:6:11"), "{err}");
    assert!(err.contains("scal"), "{err}");
    assert!(!err.contains("good.scene.toml"), "{err}");

    std::fs::remove_file(root.join("scenes/bad.scene.toml")).unwrap();
    let out = tool(&root, &["check"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(tool(&root, &["nonsense"]).status.code(), Some(2));
}

#[test]
fn luna_asset_pack_reuses_the_import_cache_and_id_prints_a_new_id() {
    let checker = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/demo/assets/checker.png"
    ));
    let root = project(
        "pack",
        &[
            (
                "project.luna",
                b"[project]\nname = \"Tool\"\nmodules = [luna.scene, luna.assets, luna.renderer, \
                  luna.render_import]\n",
            ),
            ("checker.png", &checker.unwrap()),
            (
                "checker.png.import.toml",
                b"[import]\nid = \"7n6g68cgg2\"\nimporter = \"luna.render_import.image\"\n",
            ),
            (
                "packages/web.luna",
                b"[package web]\nplatform = web\nprofile = release\ninclude_paths = [\"*.png\"]\n\
                  output = \"out/web.lpk\"\n",
            ),
        ],
    );
    let first = tool(&root, &["pack", "web"]);
    assert!(first.status.success(), "{}", text(&first.stderr));
    assert!(
        text(&first.stdout).contains("imported checker.png"),
        "{}",
        text(&first.stdout)
    );
    let pack = luna::luna_scene::Pack::read(std::fs::read(root.join("out/web.lpk")).unwrap());
    assert_eq!(
        pack.unwrap().get_path("checker.png").unwrap().kind,
        "import"
    );

    let again = tool(&root, &["pack", "web"]);
    assert!(again.status.success(), "{}", text(&again.stderr));
    assert!(
        !text(&again.stdout).contains("imported"),
        "{}",
        text(&again.stdout)
    );

    let id = tool(&root, &["id"]);
    let id = text(&id.stdout);
    assert!(luna_data::AssetId::parse(id.trim()).is_ok(), "{id}");
}

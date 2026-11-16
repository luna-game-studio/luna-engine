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
    let project = root.join("luna.toml");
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

const PROJECT: &[u8] = b"[project]\nname = \"Tool\"\nmodules = [\"luna.scene\", \"luna.assets\"]\n";

#[test]
fn luna_asset_check_reports_errors_with_positions_and_exits_nonzero() {
    let root = project(
        "check",
        &[
            ("luna.toml", PROJECT),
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
fn luna_asset_check_runs_i18n_check_when_the_project_enables_luna_i18n() {
    let en = b"[menu.start]\ntext = \"Start\"\n";
    let zh = "[menu.start]\ntext = \"开始\"\nsource = \"87e8621085cbb69a\"\n\n[menu.strat]\ntext = \"x\"\nsource = \"87e8621085cbb69a\"\n";
    let files: [(&str, &[u8]); 3] = [
        ("luna.toml", PROJECT),
        ("strings/en.strings.toml", en),
        ("strings/zh-CN.strings.toml", zh.as_bytes()),
    ];
    // Without luna.i18n the tables are no concern of the check.
    let root = project("check-i18n", &files);
    let out = tool(&root, &["check"]);
    assert!(out.status.success(), "{}", text(&out.stderr));

    let with_i18n =
        b"[project]\nname = \"Tool\"\nmodules = [\"luna.scene\", \"luna.assets\", \"luna.i18n\"]\n";
    std::fs::write(root.join("luna.toml"), with_i18n).unwrap();
    let out = tool(&root, &["check"]);
    let err = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(
        err.contains(
            "strings/zh-CN.strings.toml:5:1: English has no menu.strat; nearest: menu.start"
        ),
        "{err}"
    );

    let fixed = "[menu.start]\ntext = \"开始\"\nsource = \"87e8621085cbb69a\"\n";
    std::fs::write(root.join("strings/zh-CN.strings.toml"), fixed).unwrap();
    let out = tool(&root, &["check"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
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
                "luna.toml",
                b"[project]\nname = \"Tool\"\nmodules = [\"luna.scene\", \"luna.assets\", \
                  \"luna.renderer\", \"luna.render_import\"]\n",
            ),
            ("checker.png", &checker.unwrap()),
            (
                "checker.png.import.toml",
                b"[import]\nid = \"7n6g68cgg2\"\nimporter = \"luna.render_import.image\"\n",
            ),
            (
                "packages/web.package.toml",
                b"[package]\nplatform = \"web\"\nprofile = \"release\"\ninclude_paths = [\"*.png\"]\n\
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

#[test]
fn luna_asset_pack_prints_what_it_packed_per_language_and_the_pack_runs_with_its_fonts() {
    // `世你好界` and nothing else.
    let cjk = include_bytes!("../../luna-text/tests/fonts/cjk_subset.ttf");
    let root = project(
        "pack-languages",
        &[
            (
                "luna.toml",
                "[project]\nname = \"Tool\"\nmodules = [\"luna.scene\", \"luna.assets\", \"luna.ui\", \
                 \"luna.ui_import\"]\nlanguages = [\"en\", \"zh-CN\", \"fr\"]\n\n[fonts]\n\
                 zh-CN = [\"@fonts/cjk.ttf\"]\nHani = { fonts = [\"@fonts/whole.ttf\"], full = true }\n"
                    .as_bytes(),
            ),
            ("fonts/cjk.ttf", cjk),
            ("fonts/whole.ttf", cjk),
            (
                "strings/en.strings.toml",
                b"[menu.start]\ntext = \"Start\"\n\n[menu.render]\ntext = \"Rendering\"\n",
            ),
            (
                "strings/zh-CN.strings.toml",
                "[menu.start]\ntext = \"你好\"\n\n[menu.render]\ntext = \"渲染\"\n".as_bytes(),
            ),
            (
                "strings/fr.strings.toml",
                "[menu.start]\ntext = \"Départ\"\n".as_bytes(),
            ),
            (
                "packages/web.package.toml",
                b"[package]\nplatform = \"web\"\nprofile = \"release\"\nlanguages = [\"en\", \"zh-CN\"]\n\
                  output = \"out/web.lpk\"\n",
            ),
        ],
    );
    let packed = tool(&root, &["pack", "web"]);
    assert!(packed.status.success(), "{}", text(&packed.stderr));
    let out = text(&packed.stdout);
    let lines: Vec<&str> = out.lines().collect();
    for line in [
        "en: 2 messages",
        "zh-CN: 2 messages",
        "Hani fonts/whole.ttf: whole",
        "zh-CN: 渲染 (menu.render) is in no font",
    ] {
        assert!(lines.contains(&line), "no line `{line}` in:\n{out}");
    }
    let cut = lines
        .iter()
        .find(|l| l.starts_with("zh-CN fonts/cjk.ttf: "));
    let cut = cut.unwrap_or_else(|| panic!("{out}"));
    assert!(
        cut.starts_with("zh-CN fonts/cjk.ttf: 2 characters kept, ") && cut.ends_with(" lacking"),
        "{cut}"
    );
    assert!(!out.contains("fr:"), "{out}");

    // The game on the pack: the package's languages, and the font held, cut.
    let project = luna::Project::open(root.join("out/web.lpk")).unwrap();
    assert_eq!(project.languages, ["en", "zh-CN"]);
    let mut app = project.app(&[]).unwrap();
    let font = luna::luna_scene::load_path(&mut app.registry, "fonts/cjk.ttf").unwrap();
    let data = app.registry.blob_id("luna-ui::font_data").unwrap();
    let data = app.registry.blob(font, data).unwrap();
    assert!(data.len() < cjk.len(), "{} bytes", data.len());
}

#[test]
fn the_packed_game_offers_only_the_package_s_languages() {
    let table = b"[menu.start]\ntext = \"Start\"\n";
    let root = project(
        "pack-offers",
        &[
            (
                "luna.toml",
                b"[project]\nname = \"Tool\"\nmodules = [\"luna.scene\", \"luna.assets\", \"luna.i18n\"]\n\
                  languages = [\"en\", \"zh-CN\", \"fr\"]\n\n\
                  [project.when.native]\nlanguages = [\"en\", \"fr\", \"zh-CN\"]\n",
            ),
            ("strings/en.strings.toml", table),
            ("strings/zh-CN.strings.toml", table),
            ("strings/fr.strings.toml", table),
            (
                "packages/web.package.toml",
                b"[package]\nplatform = \"web\"\nprofile = \"release\"\nlanguages = [\"en\", \"zh-CN\"]\n\
                  output = \"out/web.lpk\"\n",
            ),
        ],
    );
    let packed = tool(&root, &["pack", "web"]);
    assert!(packed.status.success(), "{}", text(&packed.stderr));

    // This build is native, and the pack's languages are the package's all the same.
    let project = luna::Project::open(root.join("out/web.lpk")).unwrap();
    let app = project.app(&[]).unwrap();
    assert_eq!(luna::luna_i18n::languages(&app.registry), ["en", "zh-CN"]);
}

#[test]
fn luna_asset_pack_fails_on_a_project_the_packed_game_could_not_open() {
    let root = project(
        "pack-unopenable",
        &[
            (
                "luna.toml",
                b"[project]\nname = \"Tool\"\nmodules = [\"luna.scene\", \"luna.assets\", \"luna.ui\", \
                  \"luna.ui_import\"]\nlanguages = [\"en\", \"zh-CN\"]\n",
            ),
            (
                "fonts/cjk.ttf",
                include_bytes!("../../luna-text/tests/fonts/cjk_subset.ttf"),
            ),
            (
                "packages/web.package.toml",
                b"[package]\nplatform = \"web\"\nprofile = \"release\"\noutput = \"out/web.lpk\"\n\n\
                  [fonts]\nHans = [\"@fonts/cjk.ttf\"]\n",
            ),
        ],
    );
    let packed = tool(&root, &["pack", "web"]);
    assert!(!packed.status.success());
    let err = text(&packed.stderr);
    assert!(
        err.contains("the packed luna.json would not open: ") && err.contains("`Hani`"),
        "{err}"
    );
    assert!(!root.join("out/web.lpk").exists());
}

#[test]
fn a_package_is_named_by_its_file_name_and_asset_pack_finds_it_by_that_name() {
    let web = b"[package]\nplatform = \"web\"\nprofile = \"release\"\noutput = \"out/web.lpk\"\n";
    let linux =
        b"[package]\nplatform = \"linux\"\nprofile = \"debug\"\noutput = \"out/linux.lpk\"\n";
    let root = project(
        "package-names",
        &[
            ("luna.toml", PROJECT),
            ("packages/web.package.toml", web),
            ("builds/linux.package.toml", linux),
        ],
    );
    for name in ["web", "linux"] {
        let out = tool(&root, &["pack", name]);
        assert!(out.status.success(), "{name}: {}", text(&out.stderr));
        assert!(root.join(format!("out/{name}.lpk")).is_file(), "{name}");
    }
    let out = tool(&root, &["pack", "mac"]);
    let err = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(
        err.contains("no package is named `mac`") && err.contains("packages/web.package.toml"),
        "{err}"
    );

    // The file names the package, so the package does not.
    let named = b"[package]\nname = \"web\"\nplatform = \"web\"\nprofile = \"release\"\n\
                  output = \"out/web.lpk\"\n";
    std::fs::write(root.join("packages/web.package.toml"), named).unwrap();
    let err = text(&tool(&root, &["pack", "web"]).stderr);
    assert!(
        err.contains("packages/web.package.toml:2:1: unknown key `name`"),
        "{err}"
    );
}

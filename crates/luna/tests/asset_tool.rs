//! The asset tool, `luna-asset`: check, import and pack over a project, headless.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};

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
    let project = root.join("luna.project");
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
            ("luna.project", PROJECT),
            (
                "scenes/good.scene",
                b"[scene]\nid = \"4nqfxpn5nv\"\nTransform = {}\n",
            ),
            (
                "scenes/bad.scene",
                b"[scene]\nid = \"5k6m7n8p9q\"\n\n[[entity]]\nname = \"a\"\nTransform.scal = [2, 2, 2]\n",
            ),
        ],
    );
    let out = tool(&root, &["check"]);
    let err = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("scenes/bad.scene:6:11"), "{err}");
    assert!(err.contains("scal"), "{err}");
    assert!(!err.contains("good.scene"), "{err}");

    std::fs::remove_file(root.join("scenes/bad.scene")).unwrap();
    let out = tool(&root, &["check"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(tool(&root, &["nonsense"]).status.code(), Some(2));
}

#[test]
fn luna_asset_check_runs_i18n_check_when_the_project_enables_luna_i18n() {
    let en = b"[menu.start]\ntext = \"Start\"\n";
    let zh = "[menu.start]\ntext = \"开始\"\nsource = \"87e8621085cbb69a\"\n\n[menu.strat]\ntext = \"x\"\nsource = \"87e8621085cbb69a\"\n";
    let files: [(&str, &[u8]); 3] = [
        ("luna.project", PROJECT),
        ("strings/en.strings", en),
        ("strings/zh-CN.strings", zh.as_bytes()),
    ];
    // Without luna.i18n the tables are no concern of the check.
    let root = project("check-i18n", &files);
    let out = tool(&root, &["check"]);
    assert!(out.status.success(), "{}", text(&out.stderr));

    let with_i18n =
        b"[project]\nname = \"Tool\"\nmodules = [\"luna.scene\", \"luna.assets\", \"luna.i18n\"]\n";
    std::fs::write(root.join("luna.project"), with_i18n).unwrap();
    let out = tool(&root, &["check"]);
    let err = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(
        err.contains("strings/zh-CN.strings:5:1: English has no menu.strat; nearest: menu.start"),
        "{err}"
    );

    let fixed = "[menu.start]\ntext = \"开始\"\nsource = \"87e8621085cbb69a\"\n";
    std::fs::write(root.join("strings/zh-CN.strings"), fixed).unwrap();
    let out = tool(&root, &["check"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
}

#[test]
fn luna_asset_pack_reuses_the_import_cache_and_id_prints_a_new_id() {
    let checker = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/fps-and-replay/assets/checker.png"
    ));
    let root = project(
        "pack",
        &[
            (
                "luna.project",
                b"[project]\nname = \"Tool\"\nmodules = [\"luna.scene\", \"luna.assets\", \
                  \"luna.renderer\", \"luna.render_import\"]\n",
            ),
            ("checker.png", &checker.unwrap()),
            (
                "checker.png.import",
                b"[import]\nid = \"7n6g68cgg2\"\nimporter = \"luna.render_import.image\"\n",
            ),
            (
                "packages/web.package",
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
                "luna.project",
                "[project]\nname = \"Tool\"\nmodules = [\"luna.scene\", \"luna.assets\", \"luna.ui\", \
                 \"luna.ui_import\"]\nlanguages = [\"en\", \"zh-CN\", \"fr\"]\n\n[fonts]\n\
                 zh-CN = [\"@fonts/cjk.ttf\"]\nHani = { fonts = [\"@fonts/whole.ttf\"], full = true }\n"
                    .as_bytes(),
            ),
            ("fonts/cjk.ttf", cjk),
            ("fonts/whole.ttf", cjk),
            (
                "strings/en.strings",
                b"[menu.start]\ntext = \"Start\"\n\n[menu.render]\ntext = \"Rendering\"\n",
            ),
            (
                "strings/zh-CN.strings",
                "[menu.start]\ntext = \"你好\"\n\n[menu.render]\ntext = \"渲染\"\n".as_bytes(),
            ),
            (
                "strings/fr.strings",
                "[menu.start]\ntext = \"Départ\"\n".as_bytes(),
            ),
            (
                "packages/web.package",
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
                "luna.project",
                b"[project]\nname = \"Tool\"\nmodules = [\"luna.scene\", \"luna.assets\", \"luna.i18n\"]\n\
                  languages = [\"en\", \"zh-CN\", \"fr\"]\n\n\
                  [project.when.native]\nlanguages = [\"en\", \"fr\", \"zh-CN\"]\n",
            ),
            ("strings/en.strings", table),
            ("strings/zh-CN.strings", table),
            ("strings/fr.strings", table),
            (
                "packages/web.package",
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
                "luna.project",
                b"[project]\nname = \"Tool\"\nmodules = [\"luna.scene\", \"luna.assets\", \"luna.ui\", \
                  \"luna.ui_import\"]\nlanguages = [\"en\", \"zh-CN\"]\n",
            ),
            (
                "fonts/cjk.ttf",
                include_bytes!("../../luna-text/tests/fonts/cjk_subset.ttf"),
            ),
            (
                "packages/web.package",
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
            ("luna.project", PROJECT),
            ("packages/web.package", web),
            ("builds/linux.package", linux),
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
        err.contains("no package is named `mac`") && err.contains("packages/web.package"),
        "{err}"
    );

    // The file names the package, so the package does not.
    let named = b"[package]\nname = \"web\"\nplatform = \"web\"\nprofile = \"release\"\n\
                  output = \"out/web.lpk\"\n";
    std::fs::write(root.join("packages/web.package"), named).unwrap();
    let err = text(&tool(&root, &["pack", "web"]).stderr);
    assert!(
        err.contains("packages/web.package:2:1: unknown key `name`"),
        "{err}"
    );
}

/// Every engine module the asset tool can add headless.
const ENGINE: &[u8] = b"[project]\nname = \"Engine\"\nmodules = [\"luna.scene\", \"luna.assets\", \
    \"luna.logic\", \"luna.resource\", \"luna.renderer\", \"luna.render_import\", \"luna.physics\", \
    \"luna.physics_hair\", \"luna.i18n\", \"luna.ui\", \"luna.ui_import\", \"luna.video\", \
    \"luna.script\"]\n";

/// The schemas `luna-asset schemas` wrote below `root`, by kind.
fn written_schemas(root: &Path) -> Vec<(String, serde_json::Value)> {
    let dir = root.join(".luna-cache/schemas");
    let mut out = Vec::new();
    for e in std::fs::read_dir(&dir).unwrap() {
        let path = e.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        let kind = name
            .strip_suffix(".schema.json")
            .expect("a schema file")
            .to_string();
        let text = std::fs::read_to_string(&path).unwrap();
        out.push((kind, serde_json::from_str(&text).unwrap()));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// A project with every engine module, its schemas and `.taplo.toml` written.
fn engine_schemas(test: &str) -> PathBuf {
    let root = project(test, &[("luna.project", ENGINE)]);
    let out = tool(&root, &["schemas"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    root
}

/// Whether TOML file `path` (relative to the directory of the `.taplo.toml`) matches Taplo glob
/// `glob`: `**/` any directories, none included, and `*` any characters but `/`.
fn glob_matches(glob: &str, path: &str) -> bool {
    let mut re = String::from("^");
    let mut rest = glob;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("**/") {
            re.push_str("(.*/)?");
            rest = r;
        } else if let Some(r) = rest.strip_prefix('*') {
            re.push_str("[^/]*");
            rest = r;
        } else {
            let c = rest.chars().next().unwrap();
            re.push_str(&regex::escape(&c.to_string()));
            rest = &rest[c.len_utf8()..];
        }
    }
    re.push('$');
    regex::Regex::new(&re).unwrap().is_match(path)
}

/// Every way `value` breaks `schema` (within `root`, which holds its `definitions`), each as
/// `pointer: what`, read with the keywords drafts 4 to 2020-12 share.
fn violations(root: &Value, schema: &Value, value: &Value, at: &str, out: &mut Vec<String>) {
    if let Some(r) = schema.get("$ref") {
        let name = r.as_str().unwrap().strip_prefix("#/definitions/").unwrap();
        let target = &root["definitions"][name];
        assert!(target.is_object(), "{at}: no definition {name}");
        return violations(root, target, value, at, out);
    }
    let mut fail = |m: String| out.push(format!("{at}: {m}"));
    if let Some(t) = schema.get("type") {
        let types: Vec<&str> = match t {
            Value::Array(ts) => ts.iter().filter_map(Value::as_str).collect(),
            t => vec![t.as_str().unwrap()],
        };
        let is = |t: &str| match t {
            "object" => value.is_object(),
            "array" => value.is_array(),
            "string" => value.is_string(),
            "boolean" => value.is_boolean(),
            "number" => value.is_number(),
            "integer" => value.is_i64() || value.is_u64(),
            other => panic!("type {other}"),
        };
        if !types.iter().any(|t| is(t)) {
            return fail(format!("{value} is no {types:?}"));
        }
    }
    if let Some(list) = schema.get("enum")
        && !list.as_array().unwrap().contains(value)
    {
        fail(format!("{value} is none of {list}"));
    }
    if let (Some(p), Some(s)) = (schema.get("pattern"), value.as_str())
        && !regex::Regex::new(p.as_str().unwrap()).unwrap().is_match(s)
    {
        fail(format!("\"{s}\" does not match {p}"));
    }
    if let (Some(m), Some(n)) = (schema.get("minimum"), value.as_f64())
        && n < m.as_f64().unwrap()
    {
        fail(format!("{value} is below {m}"));
    }
    if let (Some(m), Some(n)) = (schema.get("maximum"), value.as_f64())
        && n > m.as_f64().unwrap()
    {
        fail(format!("{value} is above {m}"));
    }
    if let Some(any) = schema.get("anyOf") {
        let fits = any.as_array().unwrap().iter().any(|s| {
            let mut errors = Vec::new();
            violations(root, s, value, at, &mut errors);
            errors.is_empty()
        });
        if !fits {
            fail(format!("{value} fits none of {any}"));
        }
    }
    if let Value::Object(o) = value {
        for r in schema
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if !o.contains_key(r.as_str().unwrap()) {
                fail(format!("lacks {r}"));
            }
        }
        let properties = schema.get("properties");
        for (k, v) in o {
            let at = format!("{at}/{k}");
            match (
                properties.and_then(|p| p.get(k)),
                schema.get("additionalProperties"),
            ) {
                (Some(s), _) => violations(root, s, v, &at, out),
                (None, Some(Value::Bool(false))) => out.push(format!("{at}: not allowed")),
                (None, Some(s @ Value::Object(_))) => violations(root, s, v, &at, out),
                _ => {}
            }
        }
    }
    if let Value::Array(a) = value {
        let n = a.len() as u64;
        if schema
            .get("minItems")
            .is_some_and(|m| n < m.as_u64().unwrap())
        {
            out.push(format!(
                "{at}: {n} items, fewer than {}",
                schema["minItems"]
            ));
        }
        if schema
            .get("maxItems")
            .is_some_and(|m| n > m.as_u64().unwrap())
        {
            out.push(format!("{at}: {n} items, more than {}", schema["maxItems"]));
        }
        if let Some(items) = schema.get("items") {
            for (k, v) in a.iter().enumerate() {
                violations(root, items, v, &format!("{at}/{k}"), out);
            }
        }
    }
}

/// The repository's Luna files with schemas, by path from the repository root.
fn luna_files(repo: &Path, kinds: &BTreeSet<&str>) -> Vec<(String, String)> {
    fn walk(dir: &Path, repo: &Path, kinds: &BTreeSet<&str>, out: &mut Vec<(String, String)>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_string();
            if path.is_dir() {
                if !name.starts_with('.') && name != "target" && name != "node_modules" {
                    walk(&path, repo, kinds, out);
                }
                continue;
            }
            let kind = match name.as_str() {
                "luna.project" => "project",
                "luna.module" => "module",
                _ => match name.rsplit_once('.') {
                    Some((stem, kind))
                        if !stem.is_empty()
                            && !matches!(kind, "project" | "module")
                            && kinds.contains(kind) =>
                    {
                        kind
                    }
                    _ => continue,
                },
            };
            let rel = path
                .strip_prefix(repo)
                .unwrap()
                .to_str()
                .unwrap()
                .to_string();
            out.push((rel, kind.to_string()));
        }
    }
    let mut out = Vec::new();
    for top in ["crates", "examples", "docs"] {
        walk(&repo.join(top), repo, kinds, &mut out);
    }
    out.sort();
    out
}

#[test]
fn luna_asset_schemas_writes_schemas_and_a_taplo_config_when_missing() {
    let root = project("schemas", &[("luna.project", PROJECT)]);
    let out = tool(&root, &["schemas"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let kinds: Vec<String> = written_schemas(&root).into_iter().map(|s| s.0).collect();
    for kind in ["import", "module", "package", "preset", "project", "scene"] {
        assert!(kinds.iter().any(|k| k == kind), "{kind} in {kinds:?}");
    }
    let taplo = std::fs::read_to_string(root.join(".taplo.toml")).expect(".taplo.toml");
    let config = luna_data::toml::parse(&taplo).unwrap().to_json();
    let includes = config["include"].as_array().expect("top-level include");
    for path in [
        "Cargo.toml",
        "luna.project",
        "modules/paint/luna.module",
        "scenes/demo.scene",
        "packages/web.package",
        "textures/checker.png.import",
        "presets/props.preset",
        "strings/en.strings",
        "modules/paint/docs/zh-CN.docs",
    ] {
        assert!(
            includes
                .iter()
                .any(|g| glob_matches(g.as_str().unwrap(), path)),
            "{path} is outside Taplo's top-level include: {taplo}"
        );
    }
    let rules = config["rule"].as_array().expect("[[rule]] tables");
    assert_eq!(rules.len(), kinds.len(), "one rule per kind: {taplo}");
    let rule = |kind: &str| {
        let path = format!(".luna-cache/schemas/{kind}.schema.json");
        let found = rules.iter().find(|r| r["schema"]["path"] == path.as_str());
        found.unwrap_or_else(|| panic!("no rule for {kind}: {taplo}"))["include"].clone()
    };
    assert_eq!(rule("scene"), json!(["**/*.scene"]));
    assert_eq!(rule("project"), json!(["luna.project"]));
    assert_eq!(rule("module"), json!(["**/luna.module"]));
    assert_eq!(rule("package"), json!(["**/*.package"]));
    assert!(
        text(&out.stdout).contains("wrote .taplo.toml"),
        "{}",
        text(&out.stdout)
    );

    // Unchanged schemas are not written again, and say nothing.
    let again = tool(&root, &["schemas"]);
    assert!(again.status.success(), "{}", text(&again.stderr));
    assert_eq!(text(&again.stdout), "", "nothing changed");
}

#[test]
fn luna_asset_finds_the_project_of_the_directory_it_runs_in() {
    let bad = b"[scene]\nid = \"5k6m7n8p9q\"\nTransform.scal = [2, 2, 2]\n";
    let root = project(
        "here",
        &[("luna.project", PROJECT), ("scenes/bad.scene", bad)],
    );
    let here = |args: &[&str]| {
        let mut tool = Command::new(env!("CARGO_BIN_EXE_luna-asset"));
        tool.current_dir(&root).args(args).output().unwrap()
    };
    let out = here(&["check"]);
    let err = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("scenes/bad.scene:3:11"), "{err}");

    let out = here(&["schemas"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(root.join(".luna-cache/schemas/scene.schema.json").is_file());
    let taplo = std::fs::read_to_string(root.join(".taplo.toml")).unwrap();
    assert!(taplo.contains("scene.schema.json"), "{taplo}");
}

#[test]
fn an_existing_taplo_config_is_left_alone() {
    let own = b"# Our own rules.\n[[rule]]\ninclude = [\"luna.project\"]\n";
    let root = project(
        "taplo-kept",
        &[("luna.project", PROJECT), (".taplo.toml", own)],
    );
    let out = tool(&root, &["schemas"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(std::fs::read(root.join(".taplo.toml")).unwrap(), own);
    assert!(root.join(".luna-cache/schemas/scene.schema.json").is_file());
    assert!(
        !text(&out.stdout).contains(".taplo.toml"),
        "{}",
        text(&out.stdout)
    );
}

#[test]
fn a_project_schema_comes_from_the_project_type() {
    let root = project("project-schema", &[("luna.project", PROJECT)]);
    let out = tool(&root, &["schemas"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let schemas = written_schemas(&root);
    let project = &schemas
        .iter()
        .find(|s| s.0 == "project")
        .expect("project")
        .1;
    for table in ["project", "singleton", "importer", "module", "fonts"] {
        assert!(
            project["properties"].get(table).is_some(),
            "{table}: {project}"
        );
    }
    assert_eq!(project["additionalProperties"], false);
    let head = &project["properties"]["project"];
    let head = match head.get("$ref") {
        Some(r) => {
            &project["definitions"][r.as_str().unwrap().strip_prefix("#/definitions/").unwrap()]
        }
        None => head,
    };
    assert_eq!(head["required"], json!(["name"]));
    assert_eq!(head["additionalProperties"], false);
    let fields = &head["properties"];
    assert_eq!(fields["module_dirs"]["type"], "array");
    assert_eq!(fields["module_dirs"]["items"]["type"], "string");
    let cpu = fields["cpu"]["description"].as_str().unwrap_or_default();
    assert!(cpu.starts_with("The x86-64 level"), "{}", fields["cpu"]);
    assert_eq!(fields["cpu"]["enum"], json!(["baseline", "x86-64-v3"]));
    let package = &schemas
        .iter()
        .find(|s| s.0 == "package")
        .expect("package")
        .1;
    let package = &package["properties"]["package"]["properties"];
    let platforms = json!(["linux", "windows", "macos", "web"]);
    assert_eq!(package["platform"]["enum"], platforms);
    assert_eq!(package["profile"]["enum"], json!(["debug", "release"]));
    // What the type reads from other tables, or keeps for itself, is no key of `[project]`.
    for skipped in ["fonts", "module_sections", "root", "packs", "model"] {
        assert!(fields.get(skipped).is_none(), "{skipped}: {head}");
    }
    // `when` tables hold the same keys, none of them required.
    let when = &head["properties"]["when"]["additionalProperties"];
    assert_eq!(when["properties"]["module_dirs"], fields["module_dirs"]);
    assert!(when.get("required").is_none(), "{when}");
}

#[test]
fn schemas_use_only_keywords_common_to_drafts_4_to_2020_12() {
    const COMMON: [&str; 15] = [
        "type",
        "minimum",
        "maximum",
        "properties",
        "additionalProperties",
        "required",
        "items",
        "minItems",
        "maxItems",
        "enum",
        "pattern",
        "description",
        "anyOf",
        "$ref",
        "definitions",
    ];
    fn check(schema: &Value, at: &str, out: &mut Vec<String>) {
        let Value::Object(o) = schema else {
            return out.push(format!("{at}: a schema is an object, not {schema}"));
        };
        for (k, v) in o {
            let at = format!("{at}/{k}");
            if !COMMON.contains(&k.as_str()) {
                out.push(format!("{at}: not a common keyword"));
                continue;
            }
            match (k.as_str(), v) {
                ("properties" | "definitions", Value::Object(m)) => m
                    .iter()
                    .for_each(|(n, s)| check(s, &format!("{at}/{n}"), out)),
                ("additionalProperties", Value::Bool(_)) => {}
                ("additionalProperties" | "items", s) => check(s, &at, out),
                ("anyOf", Value::Array(a)) => {
                    (a.iter().enumerate()).for_each(|(n, s)| check(s, &format!("{at}/{n}"), out))
                }
                ("$ref", Value::String(r)) if r.starts_with("#/definitions/") => {}
                ("$ref", r) => out.push(format!("{at}: {r} is not into definitions")),
                ("type", Value::String(_) | Value::Array(_)) => {}
                ("required" | "enum", Value::Array(_)) => {}
                ("minItems" | "maxItems" | "minimum" | "maximum", Value::Number(_)) => {}
                ("pattern" | "description", Value::String(_)) => {}
                (_, v) => out.push(format!("{at}: {v} is not what the keyword takes")),
            }
        }
    }
    let root = engine_schemas("schema-keywords");
    let schemas = written_schemas(&root);
    assert!(
        schemas.len() >= 8,
        "{:?}",
        schemas.iter().map(|s| &s.0).collect::<Vec<_>>()
    );
    // Bounds mean the same in every draft, so they stay.
    let module = &schemas.iter().find(|s| s.0 == "module").unwrap().1;
    let limits = &module["properties"]["module"]["properties"]["limits"]["properties"];
    assert_eq!(limits["timeout_ms"]["minimum"], 0, "{limits}");
    let mut wrong = Vec::new();
    for (kind, schema) in &schemas {
        check(schema, kind, &mut wrong);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_repository_s_luna_files_match_their_schemas() {
    let root = engine_schemas("schema-repository");
    let schemas = written_schemas(&root);
    let taplo = std::fs::read_to_string(root.join(".taplo.toml")).unwrap();
    let generated = luna_data::toml::parse(&taplo).unwrap().to_json();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let kinds = schemas.iter().map(|(kind, _)| kind.as_str()).collect();
    let files = luna_files(&repo, &kinds);
    assert!(files.len() > 40, "{files:?}");
    let mut wrong = Vec::new();
    for (path, kind) in &files {
        // A file's patterns apply from its project's root, the directory of the nearest
        // `luna.project`, whose `.taplo.toml` is the one committed there, if any; else the
        // generated one's apply from the repository's root.
        let dir = (Path::new(path).ancestors().skip(1))
            .find(|d| repo.join(d).join("luna.project").is_file());
        let rel = match dir {
            Some(d) if !d.as_os_str().is_empty() => {
                path.strip_prefix(&format!("{}/", d.display())).unwrap()
            }
            _ => path.as_str(),
        };
        let committed = dir
            .map(|d| repo.join(d).join(".taplo.toml"))
            .filter(|t| t.is_file());
        let config = match committed {
            Some(t) => {
                let text = std::fs::read_to_string(t).unwrap();
                luna_data::toml::parse(&text).unwrap().to_json()
            }
            None => generated.clone(),
        };
        let included = config["include"]
            .as_array()
            .is_some_and(|globs| globs.iter().any(|g| glob_matches(g.as_str().unwrap(), rel)));
        if !included {
            wrong.push(format!("{path}: the top-level Taplo include misses {rel}"));
        }
        let rules = config["rule"].as_array().unwrap();
        let matched: Vec<&Value> = (rules.iter())
            .filter(|r| {
                (r["include"].as_array().unwrap().iter())
                    .any(|g| glob_matches(g.as_str().unwrap(), rel))
            })
            .collect();
        let expected = format!(".luna-cache/schemas/{kind}.schema.json");
        if matched.len() != 1 || matched[0]["schema"]["path"] != expected.as_str() {
            wrong.push(format!(
                "{path}: the rules matching {rel} are {matched:?}, not one naming {expected}"
            ));
            continue;
        }
        let Some((_, schema)) = schemas.iter().find(|s| s.0 == *kind) else {
            wrong.push(format!("{path}: no schema of kind {kind}"));
            continue;
        };
        let text = std::fs::read_to_string(repo.join(path)).unwrap();
        let value = luna_data::toml::parse(&text).unwrap().to_json();
        let mut errors = Vec::new();
        violations(schema, schema, &value, "", &mut errors);
        wrong.extend(errors.into_iter().map(|e| format!("{path}: {e}")));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A project and a manifest that set values per build in every table that takes `when`.
const WHEN_PROJECT: &str = r#"[project]
name = "When"
languages = ["en", "zh-CN"]

[project.when.web]
modules = ["luna.scene"]

[fonts]
zh-CN = ["@fonts/a.woff2#kzxwez5rts"]

[fonts.when.web]
zh-CN = ["@fonts/b.woff2#kzxwez5rts"]

[module."game.x"]
path = "x"

[module.when.web."game.x"]
form = "interpreted"

[importer."luna.render_import.image".ImageImport]
max_size = 4096

[importer."luna.render_import.image".ImageImport.when.web]
max_size = 1024
"#;

const WHEN_MODULE: &str = r#"[module]
name = "game.x"
version = "0.1.0"
script = "x.js"

[module.when.web]
script = "x.web.js"

[module.grants]
gpu = false

[module.grants.when.debug]
gpu = true

[requires]
"luna.scene" = "*"

[requires.when.web]
"luna.ui" = "*"
"#;

#[test]
fn when_tables_validate_wherever_the_files_take_them() {
    // Both files read as luna reads them, for a web debug build.
    let tags = ["web", "debug"];
    luna::Project::from_text(WHEN_PROJECT, &tags).unwrap_or_else(|e| panic!("{e}"));
    let manifest = luna_app::ModuleManifest::from_text(WHEN_MODULE, &tags);
    let manifest = manifest.unwrap_or_else(|e| panic!("{e}"));
    assert!(manifest.grants.gpu && manifest.requires.contains_key("luna.ui"));

    let root = engine_schemas("schema-when");
    let schemas = written_schemas(&root);
    let schema = |kind: &str| &schemas.iter().find(|s| s.0 == kind).unwrap().1;
    let errors = |kind: &str, text: &str| {
        let value = luna_data::toml::parse(text).unwrap().to_json();
        let mut errors = Vec::new();
        violations(schema(kind), schema(kind), &value, "", &mut errors);
        errors
    };
    let wrong = [
        errors("project", WHEN_PROJECT),
        errors("module", WHEN_MODULE),
    ]
    .concat();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // What a `when` table sets is checked as the table's own keys are.
    let misspelt =
        "[module]\nname = \"g.x\"\nversion = \"0.1.0\"\n\n[module.when.web]\nlibary = \"x\"\n";
    assert!(!errors("module", misspelt).is_empty());
}

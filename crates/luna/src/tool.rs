//! `luna-asset`: checks, imports and packs a project's assets headless, through the same
//! capabilities agents use, in the App the project builds (with the null renderer backend, no
//! window and no main scene), and writes the schemas of its files for editors.

use std::path::Path;
use std::process::ExitCode;

use luna_app::App;
use luna_renderer::{Backend, RendererConfig, RendererModule, Target};
use serde_json::{Value, json};

use crate::{AddLinked, Linked, Project};

const USAGE: &str = "usage: luna-asset [--project <luna.toml>] <command>
commands:
  check [fix]      check every file of the project, and its string tables when it enables
                   luna.i18n; `fix` rewrites stale path hints
  import           import every asset whose import cache entry is stale
  pack <package>   cook the package <package>.package.toml into its pack; prints the messages
                   packed per language, the fonts cut, and the characters no font has
  id               print a new asset id
  schemas          write the schema of each kind of file below .luna-cache/schemas/, and a
                   .taplo.toml that attaches them to the files when the project has none";

/// Runs the asset tool's command `args` (`--project <file>` picks another project than
/// `project`) over the App the project builds with the game's modules `linked`. Exits with 1
/// when the command fails or finds errors, 2 for a bad command line.
pub fn asset_tool(args: &[String], project: &Path, linked: &Linked) -> ExitCode {
    let mut args = args.to_vec();
    let mut project = project.to_path_buf();
    if let Some(i) = args.iter().position(|a| a == "--project") {
        let Some(p) = args.get(i + 1) else {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        };
        project = p.into();
        args.drain(i..i + 2);
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if !matches!(
        args[..],
        ["check"] | ["check", "fix"] | ["import"] | ["pack", _] | ["id"] | ["schemas"]
    ) {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let mut app = match headless(&project, linked) {
        Ok(app) => app,
        Err(e) => {
            eprintln!("luna-asset: {e}");
            return ExitCode::FAILURE;
        }
    };
    let root = project.parent().unwrap_or(Path::new(""));
    match run(&mut app, &args, root) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("luna-asset: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The App of the project at `path` with the null renderer backend, without its main scene.
fn headless(path: &Path, linked: &Linked) -> Result<App, String> {
    headless_app(&Project::open(path)?, linked)
}

/// The App of `project` with the null renderer backend, without its main scene.
pub(crate) fn headless_app(project: &Project, linked: &Linked) -> Result<App, String> {
    let mut project = project.clone();
    project.main_scene = None;
    let renderer = |app: &mut App| {
        app.add_module(RendererModule::new(RendererConfig {
            target: Target::Offscreen {
                width: 1,
                height: 1,
            },
            backend: Backend::Null,
            ..RendererConfig::default()
        }))
    };
    let mut all: Vec<(&str, AddLinked)> = vec![("luna.renderer", &renderer)];
    all.extend(linked.iter().map(|(n, f)| (*n, *f)));
    project.app(&all)
}

/// Runs one command over the project at `root`; false when it found errors.
fn run(app: &mut App, args: &[&str], root: &Path) -> Result<bool, String> {
    if args == ["schemas"] {
        let written = luna_scene::write_schemas(&app.registry).map_err(|e| e.to_string())?;
        for (kind, _) in written.iter().filter(|w| w.1) {
            println!("wrote .luna-cache/schemas/{kind}.schema.json");
        }
        let kinds: Vec<String> = written.into_iter().map(|w| w.0).collect();
        let taplo = root.join(".taplo.toml");
        if !kinds.is_empty() && !taplo.exists() {
            std::fs::write(&taplo, luna_scene::taplo_config(&kinds)).map_err(|e| e.to_string())?;
            println!("wrote .taplo.toml");
        }
        return Ok(true);
    }
    let mut invoke = |id: &str, args: Value| app.invoke(id, args).map_err(|e| e.to_string());
    match args {
        ["check", rest @ ..] => {
            let out = invoke("asset.check", json!({ "fix": !rest.is_empty() }))?;
            for r in out["repairs"].as_array().into_iter().flatten() {
                println!("repaired: {}", r.as_str().unwrap_or_default());
            }
            for f in out["fixed"].as_array().into_iter().flatten() {
                println!("fixed {}", f.as_str().unwrap_or_default());
            }
            let errors = out["errors"].as_array().cloned().unwrap_or_default();
            for e in &errors {
                let text = |k: &str| e[k].as_str().unwrap_or_default().to_string();
                eprintln!(
                    "{}:{}:{}: {}",
                    text("path"),
                    e["line"],
                    e["col"],
                    text("message")
                );
            }
            if app.capabilities().get("i18n.check").is_none() {
                return Ok(errors.is_empty());
            }
            let strings = app
                .invoke("i18n.check", json!({}))
                .map_err(|e| e.to_string())?;
            for p in strings["problems"].as_array().into_iter().flatten() {
                let text = |k: &str| p[k].as_str().unwrap_or_default().to_string();
                eprintln!("{}: {}", text("at"), text("message"));
            }
            Ok(errors.is_empty() && strings["ok"] == true)
        }
        ["import"] => {
            let list = invoke("asset.list", json!({ "kind": "import" }))?;
            let mut ok = true;
            for a in list.as_array().into_iter().flatten() {
                let path = a["path"].as_str().unwrap_or_default();
                match invoke("asset.import", json!({ "path": path })) {
                    Ok(out) if out["cached"] == false => println!("imported {path}"),
                    Ok(_) => {}
                    Err(e) => {
                        eprintln!("{path}: {e}");
                        ok = false;
                    }
                }
            }
            Ok(ok)
        }
        ["pack", package] => {
            let out = invoke("asset.pack", json!({ "package": package }))?;
            for p in out["imported"].as_array().into_iter().flatten() {
                println!("imported {}", p.as_str().unwrap_or_default());
            }
            let list = |key: &str| out[key].as_array().cloned().unwrap_or_default();
            let text = |v: &Value, key: &str| v[key].as_str().unwrap_or_default().to_string();
            for l in list("languages") {
                println!("{}: {} messages", text(&l, "language"), l["messages"]);
            }
            for f in list("fonts") {
                let (key, font) = (text(&f, "key"), text(&f, "font"));
                let (kept, lacking) = (&f["kept"], &f["lacking"]);
                match f["whole"] == true {
                    true => println!("{key} {font}: whole"),
                    false => println!("{key} {font}: {kept} characters kept, {lacking} lacking"),
                }
            }
            for l in list("lacking") {
                let (language, message) = (text(&l, "language"), text(&l, "message"));
                println!(
                    "{language}: {} ({message}) is in no font",
                    text(&l, "characters")
                );
            }
            let output = out["output"].as_str().unwrap_or_default();
            println!("{output}: {} entries", out["entries"]);
            Ok(true)
        }
        _ => {
            let list = invoke("asset.list", json!({}))?;
            let taken: Vec<&str> = list
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| a["id"].as_str())
                .collect();
            let id = luna_data::AssetId::new_random(|b| {
                taken
                    .iter()
                    .any(|t| luna_data::AssetId::parse(t).is_ok_and(|i| i.bits() == b))
            });
            println!("{id}");
            Ok(true)
        }
    }
}

//! `luna-module`: builds the libraries of a project's compiled script modules. It loads the
//! project headless first, as `luna-asset` does, so every module writes its contract file and
//! a script's types come from those files. A native build can make shared libraries or use
//! the crate the web build uses, `luna-project-modules`, to link them into the game.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use luna_scene::{Form, ModuleSection};
use serde_json::Value;

use crate::{Linked, Project};

const USAGE: &str = "usage: luna-module [--project <project.luna>] <command>
commands:
  build [--web|--linked] [--release] [<module>...]   build the project's compiled modules
  report <module>                          print a module's last build report
  new <js|ts> <name> [--addon]             write a new module's files and list it";

/// Runs the module tool's command `args` (`--project <file>` picks another project than
/// `project`) over the App the project builds with the game's modules `linked`. Exits with 1
/// when the command fails, 2 for a bad command line.
pub fn module_tool(args: &[String], project: &Path, linked: &Linked) -> ExitCode {
    let mut args = args.to_vec();
    let mut path = project.to_path_buf();
    if let Some(i) = args.iter().position(|a| a == "--project") {
        let Some(p) = args.get(i + 1) else {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        };
        path = p.into();
        args.drain(i..i + 2);
    }
    let ran = match args.first().map(String::as_str) {
        Some("build") => {
            let flag = |f: &str| args.iter().any(|a| a == f);
            let modules = args[1..].iter().map(String::as_str);
            let modules = modules.filter(|a| !a.starts_with("--")).collect();
            let unknown = args[1..].iter().find(|a| {
                a.starts_with("--") && !["--web", "--linked", "--release"].contains(&a.as_str())
            });
            if unknown.is_some() {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
            let web = flag("--web");
            build(
                &path,
                linked,
                web,
                web || flag("--linked"),
                flag("--release"),
                modules,
            )
        }
        Some("report") if args.len() == 2 => report(&path, &args[1]),
        Some("new") if (3..=4).contains(&args.len()) => {
            let addon = args.len() == 4 && args[3] == "--addon";
            match (args[1].as_str(), args.len() == 3 || addon) {
                ("js" | "ts", true) => scaffold(&path, args[1] == "ts", &args[2], addon),
                _ => {
                    eprintln!("{USAGE}");
                    return ExitCode::from(2);
                }
            }
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match ran {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("luna-module: {e}");
            ExitCode::FAILURE
        }
    }
}

/// What one module's build is made of.
struct Target {
    section: ModuleSection,
    /// The directory of its manifest, absolute.
    dir: PathBuf,
    /// A module crate: the crate's directory is the manifest's.
    krate: bool,
    /// It has a script (its manifest's `script`, or `<stem>.js` beside it): a module crate
    /// without one is all Rust.
    script: bool,
}

impl Target {
    /// The generated crate of a script module, and where its build report goes.
    fn generated(&self, root: &Path) -> PathBuf {
        root.join(".luna-cache/modules").join(&self.section.name)
    }

    /// Its build report: the generated crate's, or a module crate's copy; none for a crate
    /// all of Rust.
    fn report(&self, root: &Path) -> Option<PathBuf> {
        self.script
            .then(|| self.generated(root).join("report.json"))
    }
}

/// The name of the crate `luna-module` generates for script module `module`.
fn crate_name(module: &str) -> String {
    let name: String = module
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    format!("luna-module-{name}")
}

/// The headless App of `project`, whose modules write their contract files as they load, and
/// the declarations of what it loaded written to `.luna-cache/types/`.
fn load(project: &Project, linked: &Linked) -> Result<crate::App, String> {
    let mut app = crate::tool::headless_app(project, linked)?;
    let types = project.root.join(".luna-cache/types");
    std::fs::create_dir_all(&types).map_err(|e| e.to_string())?;
    for (file, text) in luna_script::declarations(&mut app) {
        let at = types.join(&file);
        std::fs::create_dir_all(at.parent().unwrap()).map_err(|e| e.to_string())?;
        write_if_changed(&at, &text)?;
    }
    Ok(app)
}

fn build(
    path: &Path,
    linked: &Linked,
    web: bool,
    static_link: bool,
    release: bool,
    only: Vec<&str>,
) -> Result<(), String> {
    if path.extension().is_some_and(|ext| ext == "lpk") {
        return Err("a packaged build's project has no modules to build".into());
    }
    let profile = if release { "release" } else { "debug" };
    let mut project = if web {
        Project::open(path)?
    } else {
        Project::open_for_native_build(path, profile)?
    };
    project.root = std::path::absolute(&project.root).map_err(|e| e.to_string())?;
    project.keep_going = true;
    let root = project.root.clone();

    let (sections, cpu) = if web {
        let tags = ["web", profile];
        (project.module_sections_for(&tags)?, project.cpu_for(&tags)?)
    } else {
        (project.module_sections.clone(), project.cpu.clone())
    };
    if let Some(m) = only
        .iter()
        .find(|m| !sections.iter().any(|s| s.name == **m))
    {
        return Err(format!("the project has no `[module {m}]` section"));
    }
    let targets: Vec<Target> = sections
        .into_iter()
        .filter_map(|section| {
            let manifest = root.join(&section.path);
            let dir = manifest.parent()?.to_path_buf();
            let krate = dir.join("Cargo.toml").is_file();
            let entry = luna_tsc::entry(&manifest).ok();
            let script = entry.is_some_and(|e| dir.join(e).is_file());
            // A module crate's Rust part runs from its library in every form.
            let builds = section.form == Form::Compiled || krate;
            builds.then_some(Target {
                section,
                dir,
                krate,
                script,
            })
        })
        .collect();
    let chosen = |t: &&Target| only.is_empty() || only.contains(&t.section.name.as_str());
    let imports = |t: &Target| -> Result<Vec<String>, String> {
        if !t.script {
            return Ok(Vec::new());
        }
        let manifest = root.join(&t.section.path);
        let sources =
            luna_tsc::sources(&manifest).map_err(|e| format!("`{}`: {e}", t.section.name))?;
        Ok(sources.imports)
    };
    // The script modules luna-module compiles itself: those asked for, and in a linked build any
    // other the list links whose compiled functions are not written yet.
    let compiled: Vec<&Target> = (targets.iter())
        .filter(|t| !t.krate)
        .filter(|t| {
            chosen(t) || (static_link && !t.generated(&root).join("luna_compiled.rs").is_file())
        })
        .collect();
    let mut imported = Vec::new();
    for t in &compiled {
        imported.extend(imports(t)?);
    }
    // Module crates load from their libraries, so they are built first: then the App that
    // types the rest has them, and their contracts. A linked build compiles them itself, and
    // needs here only those a script imports, and those they import.
    let mut crates: Vec<&Target> = Vec::new();
    loop {
        let more: Vec<&Target> = (targets.iter())
            .filter(|t| t.krate && !crates.iter().any(|c| c.section.name == t.section.name))
            .filter(|t| match static_link {
                false => chosen(t),
                true => imported.contains(&t.section.name),
            })
            .collect();
        if more.is_empty() {
            break;
        }
        for t in &more {
            imported.extend(imports(t)?);
        }
        crates.extend(more);
    }
    let rustflags = match cpu.as_deref() {
        Some("x86-64-v3") if !cfg!(target_arch = "x86_64") => {
            return Err(
                "`cpu = \"x86-64-v3\"` builds for x86-64, which this machine is not".into(),
            );
        }
        Some("x86-64-v3") if !web => Some("-C target-cpu=x86-64-v3"),
        _ => None,
    };
    let cargo = Cargo {
        root: &root,
        release,
        rustflags,
    };
    // The App the engine's modules and every module that loads write their contracts in; a
    // module crate is built once the modules it imports have loaded, and the App loads again
    // with it.
    let mut app = load(&project, linked)?;
    let mut pending = crates;
    while !pending.is_empty() {
        let mut next = None;
        for (i, t) in pending.iter().enumerate() {
            let waits = imports(t)?;
            let waits = waits
                .iter()
                .any(|m| pending.iter().any(|p| p.section.name == *m));
            if !waits {
                next = Some(i);
                break;
            }
        }
        let names: Vec<&str> = pending.iter().map(|t| t.section.name.as_str()).collect();
        let t =
            pending.remove(next.ok_or_else(|| {
                format!("the module crates {} import each other", names.join(", "))
            })?);
        loaded(&app, t, &imports(t)?)?;
        let built = native(&cargo, &[t])?;
        install(&cargo, &[t], built)?;
        drop(app);
        app = load(&project, linked)?;
    }

    let contracts = root.join(".luna-cache/contracts");
    for t in &compiled {
        loaded(&app, t, &imports(t)?)?;
        let out = t.generated(&root);
        std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        let manifest = root.join(&t.section.path);
        luna_tsc::build_at(&manifest, None, &out, Some(&contracts))
            .map_err(|e| format!("`{}`: {e}", t.section.name))?;
    }
    drop(app);
    if static_link {
        return linked_crate(&root, &targets);
    }
    let compiled: Vec<&Target> = compiled.into_iter().filter(chosen).collect();
    let built = native(&cargo, &compiled)?;
    install(&cargo, &compiled, built)
}

/// Whether every module of `imports`, which `t` imports, loaded in `app`: a module that did not
/// wrote no contract, or one of what it was before, so `t` cannot be typed against it.
fn loaded(app: &crate::App, t: &Target, imports: &[String]) -> Result<(), String> {
    use luna_app::ModuleState::{Core, Enabled};
    let ok = |m: &String| matches!(app.module_state(m), Some(Enabled | Core));
    match imports.iter().find(|m| !ok(m)) {
        Some(m) => Err(format!(
            "`{}` imports `{m}`, which did not load in the project's App (see above): what \
             `{m}` is now is not known to type `{}` against",
            t.section.name, t.section.name
        )),
        None => Ok(()),
    }
}

/// How luna-module runs cargo: for the project at `root`, in `release` or not, with
/// `rustflags` for the libraries' own crates.
struct Cargo<'a> {
    root: &'a Path,
    release: bool,
    rustflags: Option<&'a str>,
}

/// Copies each of `targets`' library, `built`, where the App looks for it, with its build
/// report beside its generated crate, and prints the report.
fn install(
    cargo: &Cargo,
    targets: &[&Target],
    built: Vec<(PathBuf, Option<PathBuf>)>,
) -> Result<(), String> {
    let root = cargo.root;
    let profile = if cargo.release { "release" } else { "debug" };
    let dir = luna_scene::library_dir(root, profile);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for (t, (library, report)) in targets.iter().zip(built) {
        let name = &t.section.name;
        // A running App watches the file: it is written only when it changed, whole under a
        // temporary name and renamed.
        let to = dir.join(luna_scene::library_file(name));
        let bytes = std::fs::read(&library).map_err(|e| format!("{}: {e}", library.display()))?;
        // Its CPU level first, which a loader reads before it opens the library.
        let level = match cargo.rustflags {
            Some(_) => "x86-64-v3\n",
            None => "baseline\n",
        };
        write_if_changed(&luna_scene::library_cpu_file(&to), level)?;
        if std::fs::read(&to).ok().as_ref() != Some(&bytes) {
            let tmp = dir.join(format!(".{}.tmp", luna_scene::library_file(name)));
            std::fs::write(&tmp, &bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
            std::fs::rename(&tmp, &to).map_err(|e| e.to_string())?;
        }
        if let Some(copied) = t.report(root) {
            if let Some(report) = report.filter(|r| *r != copied) {
                std::fs::create_dir_all(t.generated(root)).map_err(|e| e.to_string())?;
                std::fs::copy(&report, &copied)
                    .map_err(|e| format!("{}: {e}", report.display()))?;
            }
            print_report(name, &copied, false)?;
        }
        println!("{name}: {}", to.display());
    }
    Ok(())
}

/// Builds each target's shared library with cargo: the generated crates in one workspace below
/// `.luna-cache/modules/`, each module crate from its own manifest, all into one target
/// directory, the library's own crate alone with the `rustflags`. The library file of each
/// target, and the build report of a module crate with a script.
fn native(cargo: &Cargo, targets: &[&Target]) -> Result<Vec<(PathBuf, Option<PathBuf>)>, String> {
    let root = cargo.root;
    let modules = root.join(".luna-cache/modules");
    let target_dir = modules.join("target");
    let engine = engine_crates()?;
    let mut members = Vec::new();
    for t in targets.iter().filter(|t| !t.krate) {
        let dir = t.generated(root);
        let manifest = relative(&dir, &root.join(&t.section.path));
        let rel = relative(&dir, &engine);
        let cargo = format!(
            "# Generated by luna-module from the script module `{module}`; every build writes it.\n\
             [package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\
             publish = false\n\n[lib]\ncrate-type = [\"cdylib\", \"rlib\"]\npath = \"lib.rs\"\n\n\
             [features]\n# Linked into a binary with other modules: no unmangled entry points.\n\
             linked = []\n\n[dependencies]\n\
             luna-abi = {{ path = \"{rel}/luna-abi\" }}\n\
             luna-script-rt = {{ path = \"{rel}/luna-script-rt\" }}\n",
            module = t.section.name,
            name = crate_name(&t.section.name),
            rel = slashes(&rel),
        );
        write_if_changed(&dir.join("Cargo.toml"), &cargo)?;
        let lib = format!(
            "//! The library of the script module `{module}`, generated by luna-module: its \
             compiled functions\n//! (`luna_compiled.rs`) and no Rust of its own.\n\n\
             include!(\"luna_compiled.rs\");\n\n{part}\n\
             luna_abi::luna_module!(Library, manifest = \"{manifest}\", compiled = COMPILED);\n",
            module = t.section.name,
            part = EMPTY_PART,
            manifest = slashes(&manifest),
        );
        write_if_changed(&dir.join("lib.rs"), &lib)?;
    }
    // Every generated crate is a member, so one built alone keeps the others' lock and target.
    if let Ok(read) = std::fs::read_dir(&modules) {
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.path().join("lib.rs").is_file() {
                members.push(format!("{name:?}"));
            }
        }
    }
    members.sort();
    let workspace = format!(
        "# The crates luna-module generates for the project's compiled script modules.\n\
         [workspace]\nresolver = \"3\"\nmembers = [{}]\n",
        members.join(", ")
    );
    std::fs::create_dir_all(&modules).map_err(|e| e.to_string())?;
    write_if_changed(&modules.join("Cargo.toml"), &workspace)?;

    let mut out = Vec::new();
    for t in targets {
        let (manifest, package) = match t.krate {
            true => (t.dir.join("Cargo.toml"), None),
            false => (
                modules.join("Cargo.toml"),
                Some(crate_name(&t.section.name)),
            ),
        };
        // `cargo rustc` gives the flags to the library's crate alone: its dependencies and
        // build scripts are built as cargo is configured.
        let mut c = Command::new(std::env::var_os("CARGO").unwrap_or("cargo".into()));
        c.arg(if cargo.rustflags.is_some() {
            "rustc"
        } else {
            "build"
        })
        .arg("--lib")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--target-dir")
        .arg(&target_dir)
        .arg("--message-format=json-render-diagnostics");
        if let Some(p) = &package {
            c.args(["-p", p]);
        }
        if cargo.release {
            c.arg("--release");
        }
        c.env("LUNA_CONTRACTS", root.join(".luna-cache/contracts"));
        if let Some(flags) = cargo.rustflags {
            c.arg("--").args(flags.split(' '));
        }
        let run = c.output().map_err(|e| format!("running cargo: {e}"))?;
        if !run.status.success() {
            let err = String::from_utf8_lossy(&run.stderr);
            return Err(format!(
                "cargo build of `{}` ({}) failed:\n{err}",
                t.section.name,
                manifest.display()
            ));
        }
        let text = String::from_utf8_lossy(&run.stdout);
        let messages: Vec<Value> = (text.lines())
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        let manifest = match t.krate {
            true => manifest,
            false => t.generated(root).join("Cargo.toml"),
        };
        let manifest = manifest.canonicalize().map_err(|e| e.to_string())?;
        let same = |m: &Value| {
            let path = m["manifest_path"].as_str().map(Path::new);
            path.and_then(|p| p.canonicalize().ok()).as_ref() == Some(&manifest)
        };
        let artifact = messages.iter().find(|m| {
            m["reason"] == "compiler-artifact"
                && same(m)
                && (m["target"]["kind"].as_array().into_iter().flatten()).any(|k| k == "cdylib")
        });
        let artifact =
            artifact.ok_or_else(|| format!("cargo built no library of `{}`", t.section.name))?;
        let suffix = std::env::consts::DLL_SUFFIX;
        let files = artifact["filenames"].as_array().into_iter().flatten();
        let library = files
            .filter_map(Value::as_str)
            .find(|f| f.ends_with(suffix))
            .ok_or_else(|| format!("cargo built no shared library of `{}`", t.section.name))?;
        // A module crate's build script writes its report beside the compiled Rust.
        let report = match t.krate && t.script {
            false => None,
            true => messages
                .iter()
                .find(|m| {
                    m["reason"] == "build-script-executed"
                        && m["package_id"] == artifact["package_id"]
                })
                .and_then(|m| m["out_dir"].as_str())
                .map(|d| Path::new(d).join("report.json")),
        };
        out.push((PathBuf::from(library), report));
    }
    Ok(out)
}

/// The Rust part of a script module without one.
const EMPTY_PART: &str = "/// The module's Rust part: none.
pub struct Library;

impl luna_abi::HotModule for Library {
    fn load(_: luna_abi::Host) -> Result<(), i32> {
        Ok(())
    }

    fn run_chunk(_: u32, _: luna_abi::Chunk<'_>) -> Result<(), i32> {
        Err(luna_abi::status::NOT_FOUND)
    }

    fn invoke(_: u32, _: luna_abi::Host, _: &str) -> Result<(), i32> {
        Err(luna_abi::status::NOT_FOUND)
    }
}
";

/// Writes the crate `luna-project-modules` to `linked-modules/` beside the project file, which
/// a web build links in: the compiled functions of each compiled script module, each module
/// crate by path, and `linked()`, their libraries, which the game's web entry passes to
/// [`Project::run`](crate::Project::run).
fn linked_crate(root: &Path, targets: &[Target]) -> Result<(), String> {
    let dir = root.join("linked-modules");
    let src = dir.join("src");
    std::fs::create_dir_all(&src).map_err(|e| e.to_string())?;
    let engine = engine_crates()?;
    let rel = slashes(&relative(&dir, &engine));
    let mut deps = String::new();
    let (mut modules, mut list) = (String::new(), Vec::new());
    for t in targets {
        let name = &t.section.name;
        if t.krate {
            let text =
                std::fs::read_to_string(t.dir.join("Cargo.toml")).map_err(|e| e.to_string())?;
            let package = text.lines().find_map(|l| {
                let v = l.trim().strip_prefix("name")?.trim().strip_prefix('=')?;
                Some(v.trim().trim_matches('"').to_string())
            });
            let package =
                package.ok_or_else(|| format!("`{name}`: its Cargo.toml names no package"))?;
            let path = slashes(&relative(&dir, &t.dir));
            deps += &format!("{package} = {{ path = \"{path}\", features = [\"linked\"] }}\n");
            list.push(format!("{}::linked()", package.replace('-', "_")));
            continue;
        }
        let ident = format!("m_{}", crate_name(name).replace('-', "_"));
        let compiled = std::fs::read_to_string(t.generated(root).join("luna_compiled.rs"))
            .map_err(|e| e.to_string())?;
        write_if_changed(&src.join(format!("{ident}.rs")), &compiled)?;
        let manifest = slashes(&relative(&dir, &root.join(&t.section.path)));
        let part: Vec<String> = (EMPTY_PART.lines())
            .map(|l| match l.is_empty() {
                true => String::new(),
                false => format!("    {l}"),
            })
            .collect();
        modules += &format!(
            "\n/// The script module `{name}`.\n#[rustfmt::skip]\npub mod {ident} {{\n    \
             include!(\"{ident}.rs\");\n\n{}\n\n    luna_abi::luna_module!(Library, manifest = \
             \"{manifest}\", compiled = COMPILED);\n}}\n",
            part.join("\n")
        );
        list.push(format!("{ident}::linked()"));
    }
    let cargo = format!(
        "# Generated by `luna-module build --linked` or `--web`: modules linked into the game.\n\
         [package]\nname = \"luna-project-modules\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\
         publish = false\n\n[features]\n# Many modules in one binary: no unmangled entry points.\n\
         default = [\"linked\"]\nlinked = []\n\n[dependencies]\n\
         luna-abi = {{ path = \"{rel}/luna-abi\" }}\n\
         luna-script-rt = {{ path = \"{rel}/luna-script-rt\" }}\n{deps}"
    );
    write_if_changed(&dir.join("Cargo.toml"), &cargo)?;
    let lib = format!(
        "//! The project's linked modules, registered before the scripts that need them.\n{modules}\n\
         /// The libraries of the project's compiled modules.\n\
         #[rustfmt::skip]\n\
         pub fn linked() -> Vec<luna_abi::LinkedModule> {{\n    vec![{}]\n}}\n",
        list.join(", ")
    );
    write_if_changed(&src.join("lib.rs"), &lib)?;
    for t in targets {
        if let Some(report) = t.report(root) {
            print_report(&t.section.name, &report, true)?;
        }
    }
    println!("luna-project-modules: {}", dir.display());
    Ok(())
}

fn report(path: &Path, module: &str) -> Result<(), String> {
    let project = Project::open(path)?;
    let file = project
        .root
        .join(".luna-cache/modules")
        .join(module)
        .join("report.json");
    print_report(module, &file, false)
}

/// Prints module `name`'s build report `file`: how many functions compiled and how many run
/// interpreted, and each of those with its reason; `missing` leaves out a report a module
/// crate's own build keeps.
fn print_report(name: &str, file: &Path, missing: bool) -> Result<(), String> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(_) if missing => return Ok(()),
        Err(e) => {
            return Err(format!(
                "`{name}` has no build report {}: {e}",
                file.display()
            ));
        }
    };
    let report: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    println!(
        "{name}: {} compiled, {} interpreted",
        report["compiled"], report["interpreted"]
    );
    for f in report["functions"].as_array().into_iter().flatten() {
        if f["form"] == "interpreted" {
            let text = |k: &str| f[k].as_str().unwrap_or_default().to_string();
            println!(
                "  {} '{}' runs interpreted: {}",
                text("at"),
                text("key"),
                text("detail")
            );
        }
    }
    Ok(())
}

/// The directory of the engine's crates this tool was built from, which generated crates
/// depend on by path.
fn engine_crates() -> Result<PathBuf, String> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    crates
        .canonicalize()
        .map_err(|e| format!("the engine's crates {}: {e}", crates.display()))
}

/// The path from directory `from` to `to`, both absolute.
fn relative(from: &Path, to: &Path) -> PathBuf {
    let canonical = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let (from, to) = (canonical(from), canonical(to));
    let shared = from
        .components()
        .zip(to.components())
        .take_while(|(a, b)| a == b)
        .count();
    let mut path = PathBuf::new();
    for _ in from.components().skip(shared) {
        path.push("..");
    }
    for c in to.components().skip(shared) {
        path.push(c);
    }
    path
}

/// `path` with forward slashes, as Cargo.toml and `include!` take it on every platform.
fn slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Writes `text` to `path` unless it already holds it, so cargo rebuilds only what changed.
fn write_if_changed(path: &Path, text: &str) -> Result<(), String> {
    if std::fs::read_to_string(path).is_ok_and(|t| t == text) {
        return Ok(());
    }
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The settings every TypeScript module of a game shares, each module's own paths through
/// `${configDir}`: the generated declarations' settings, and a project of its own that builds
/// `ts/` into `js/`.
const TSCONFIG_BASE: &str = r#"{
  "extends": "./.luna-cache/types/tsconfig.json",
  "compilerOptions": {
    "composite": true,
    "rootDir": "${configDir}/ts",
    "outDir": "${configDir}/js",
    "sourceMap": true
  },
  "include": ["${configDir}/ts"]
}
"#;

/// `luna-module new`: writes the files of module `name` (`<owner>.<area>`) in `modules/<area>/`
/// beside the project file `path`, or in `addons/<area>/` for one from outside, and lists it in
/// the project. A JavaScript module gets its entry, a test, a `jsconfig.json` that gives an
/// editor the generated declarations for completion, and docs; a TypeScript module the same in
/// `ts/`, as a TypeScript project of its own that builds into `js/`, referenced from the game's
/// solution `tsconfig.json` and sharing `tsconfig.base.json`. It writes no file that exists,
/// adds to the project and the solution only what they lack, and runs no tool.
fn scaffold(path: &Path, typescript: bool, name: &str, addon: bool) -> Result<(), String> {
    // Each part starts with a letter, so the component's handle is an identifier.
    let word = |w: &str| {
        w.starts_with(|c: char| c.is_ascii_alphabetic())
            && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let area = match name.rsplit_once('.') {
        Some((owner, area)) if owner.split('.').all(word) && word(area) => area,
        _ => {
            return Err(format!(
                "a module's name is `<owner>.<area>`, each part a letter and then letters, \
                 digits or `_`; not `{name}`"
            ));
        }
    };
    let handle: String = area
        .split('_')
        .filter(|w| !w.is_empty())
        .map(|w| w[..1].to_uppercase() + &w[1..])
        .collect();
    let root = path.parent().unwrap_or(Path::new("")).to_path_buf();
    let rel = format!("{}/{area}", if addon { "addons" } else { "modules" });
    let types = "../../.luna-cache/types";
    let (entry, test, comment) = match typescript {
        true => (
            format!("ts/{area}.ts"),
            format!("ts/{area}.test.ts"),
            format!(
                "`ts/` is built into `js/` by `tsc -b` at the game's root; its entry file is `js/{area}.js`"
            ),
        ),
        false => (
            format!("{area}.js"),
            format!("{area}.test.js"),
            format!("Its entry file is `{area}.js` beside it"),
        ),
    };
    let script = match typescript {
        true => format!("script = \"js/{area}.js\"\n"),
        false => String::new(),
    };
    let manifest = format!(
        "// The module {name}. {comment}.\n[module {name}]\nversion = \"0.1.0\"\n{script}\
         contract.components = [{name}::{handle}]\ndocs = \"docs\"\n"
    );
    let (void, test_type, test_import) = match typescript {
        true => (": void", "t: Test", "import type { Test } from \"luna\";\n"),
        false => ("", "t", ""),
    };
    let entry_text = format!(
        "import {{ component, f32 }} from \"luna\";\n\n\
         /** What an entity of {name} holds. */\n\
         export const {handle} = component(\"{name}::{handle}\", {{ value: f32 }});\n\n\
         export function load(){void} {{}}\n"
    );
    let test_text = format!(
        "{test_import}import {{ {handle} }} from \"{name}\";\n\n\
         export function test_an_entity_keeps_its_value({test_type}){void} {{\n\
         \x20 const e = t.registry.spawn([[{handle}, {{ value: 1 }}]]);\n\
         \x20 t.equal(t.registry.get(e, {handle})?.value, 1);\n}}\n"
    );
    let doc = format!(
        "+++\nid = \"{name}::{handle}\"\nsummary = \"What an entity of `{name}` holds.\"\n+++\n"
    );
    // The module's own name types its tests from its source: its declarations exist only
    // once it has loaded.
    let own = match typescript {
        true => format!("./ts/{area}.ts"),
        false => format!("./{area}.js"),
    };
    let paths = serde_json::json!({ "luna": [format!("{types}/luna.d.ts")], name: [own] });
    let config = match typescript {
        true => (
            "tsconfig.json",
            serde_json::json!({
                "extends": "../../tsconfig.base.json",
                "compilerOptions": { "paths": paths },
            }),
        ),
        false => (
            "jsconfig.json",
            serde_json::json!({
                "extends": format!("{types}/tsconfig.json"),
                "compilerOptions": { "checkJs": false, "paths": paths },
                "include": ["**/*.js"],
            }),
        ),
    };
    let pretty = |v: &serde_json::Value| serde_json::to_string_pretty(v).expect("JSON") + "\n";
    let mut files = vec![
        (format!("{area}.luna"), manifest),
        (entry, entry_text),
        (test, test_text),
        (format!("docs/component/{handle}.md"), doc),
        (config.0.to_string(), pretty(&config.1)),
    ];
    if typescript {
        files.push((".gitignore".into(), "js/\n".into()));
    }
    let dir = root.join(&rel);
    // The project lists it, as it lists every module of the game's.
    let project = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let doc = luna_format::parse(&project).map_err(|e| format!("{}: {e}", path.display()))?;
    let listed =
        (doc.sections.iter()).any(|s| s.kind == "module" && s.name.as_deref() == Some(name));
    // The directory is one module's: another's, listed there or with a manifest there, is
    // refused.
    let in_dir = |p: &str| p.rsplit_once('/').is_some_and(|(d, _)| d == rel);
    let elsewhere = (doc.sections.iter()).find_map(|s| {
        let at = s.lines.iter().find(|l| l.key == "path")?;
        let here = matches!(&at.op, luna_format::Op::Set(luna_format::Value::Str(p)) if in_dir(p));
        (s.kind == "module" && here && s.name.as_deref() != Some(name)).then(|| s.name.clone())?
    });
    let other = elsewhere.or_else(|| {
        let files = std::fs::read_dir(root.join(&rel)).ok()?.flatten();
        let manifests = files.filter(|f| f.file_name().to_string_lossy().ends_with(".luna"));
        manifests.into_iter().find_map(|f| {
            let text = std::fs::read_to_string(f.path()).ok()?;
            let doc = luna_format::parse(&text).ok()?;
            let first = doc.sections.into_iter().next()?;
            first.name.filter(|n| n != name)
        })
    });
    if let Some(other) = other {
        return Err(format!(
            "{rel}/ is the directory of `{other}`: `{name}` needs another (`--addon` puts it \
             in addons/, or give it another area)"
        ));
    }
    // The game's solution gains the module's reference, worked out before anything is
    // written.
    let solution = match typescript {
        true => {
            let at = root.join("tsconfig.json");
            let text =
                std::fs::read_to_string(&at).unwrap_or_else(|_| "{\n  \"files\": []\n}\n".into());
            let edited = with_reference(&text, &rel).map_err(|e| {
                format!(
                    "{}: {e}: add {{ \"path\": \"{rel}\" }} to its references by hand",
                    at.display()
                )
            })?;
            edited.map(|text| (at, text))
        }
        false => None,
    };
    for (file, text) in files {
        write_new(&dir.join(file), &text)?;
    }

    if !listed {
        let gap = if project.ends_with("\n\n") || project.is_empty() {
            ""
        } else if project.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        };
        let section = format!("{gap}[module {name}]\npath = \"{rel}/{area}.luna\"\n");
        std::fs::write(path, project + &section).map_err(|e| e.to_string())?;
    }
    if typescript {
        write_new(&root.join("tsconfig.base.json"), TSCONFIG_BASE)?;
    }
    if let Some((at, text)) = solution {
        std::fs::write(&at, text).map_err(|e| format!("{}: {e}", at.display()))?;
    }
    Ok(())
}

/// The solution `tsconfig.json` `text` with `{ "path": "<rel>" }` added to its `references`,
/// or a `references` holding it added last; the rest of the text as it was. None when it
/// references `rel` already; an error for a text that is not a JSON object with a list of
/// references (a comment, say).
fn with_reference(text: &str, rel: &str) -> Result<Option<String>, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let refs = match value.as_object().ok_or("not an object")?.get("references") {
        Some(r) => Some(r.as_array().ok_or("`references` is not a list")?),
        None => None,
    };
    if refs.is_some_and(|l| l.iter().any(|r| r["path"] == rel)) {
        return Ok(None);
    }
    let entry = format!("{{ \"path\": {} }}", Value::from(rel));
    // The top-level object's `{` and `}`, and the references list's `[` and `]`.
    let (mut open, mut close, mut list) = (None, 0, None::<(usize, usize)>);
    let (mut depth, mut string, mut key, mut in_refs) = (0, false, (0, 0), false);
    let mut i = 0;
    let b = text.as_bytes();
    while i < b.len() {
        match b[i] {
            b'\\' if string => i += 1,
            b'"' if string => {
                string = false;
                key.1 = i;
            }
            _ if string => {}
            b'"' => {
                string = true;
                key.0 = i + 1;
            }
            b':' if depth == 1 => in_refs = &text[key.0..key.1] == "references",
            b',' if depth == 1 => in_refs = false,
            b'{' | b'[' => {
                depth += 1;
                if depth == 1 {
                    open = Some(i);
                } else if depth == 2 && in_refs {
                    list = Some((i, 0));
                }
            }
            b'}' | b']' => {
                if depth == 2 && in_refs {
                    list = list.map(|(o, _)| (o, i));
                } else if depth == 1 {
                    close = i;
                }
                depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    // Lines end as the file's do.
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    // After the last thing before `end` (from `start`): `, <new>` on one line, else a line
    // of its own indented as that thing's line.
    let after = |start: usize, end: usize, new: &str| {
        let at = text[..end].trim_end().len();
        let line = text[..at].rfind('\n').map_or(0, |n| n + 1);
        let indent: String = text[line..]
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        let gap = match text[start..at].contains('\n') {
            true => format!(",{newline}{indent}"),
            false => ", ".to_string(),
        };
        format!("{}{gap}{new}{}", &text[..at], &text[at..])
    };
    // A key JSON reads but the text does not spell plainly (an escape in it) is left alone.
    if refs.is_some() && list.is_none() {
        return Err("its `references` key is not written plainly".into());
    }
    let open = open.ok_or("not an object")?;
    Ok(Some(match list {
        Some((o, c)) if text[o + 1..c].trim().is_empty() => {
            format!("{}{entry}{}", &text[..=o], &text[c..])
        }
        Some((o, c)) => after(o, c, &entry),
        None if text[open + 1..close].trim().is_empty() => format!(
            "{}\"references\": [{entry}]{}",
            &text[..=open],
            &text[close..]
        ),
        None => after(open, close, &format!("\"references\": [{entry}]")),
    }))
}

/// Writes `text` to `path` unless a file is there.
fn write_new(path: &Path, text: &str) -> Result<(), String> {
    if path.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

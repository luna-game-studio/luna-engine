//! `luna-module`: builds the libraries of a project's compiled script modules. It loads the
//! project headless first, as `luna-asset` does, so every module writes its contract file and
//! a script's types come from those files; then natively each compiled module becomes a shared
//! library of its own, and for the web one crate, `luna-project-modules`, links them all.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use luna_scene::{Form, ModuleSection};
use serde_json::Value;

use crate::{Linked, Project};

const USAGE: &str = "usage: luna-module [--project <project.luna>] <command>
commands:
  build [--web] [--release] [<module>...]   build the project's compiled modules
  report <module>                          print a module's last build report";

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
            let unknown = args[1..]
                .iter()
                .find(|a| a.starts_with("--") && !["--web", "--release"].contains(&a.as_str()));
            if unknown.is_some() {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
            build(&path, linked, flag("--web"), flag("--release"), modules)
        }
        Some("report") if args.len() == 2 => report(&path, &args[1]),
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
    /// A module crate of Rust and TypeScript: the crate's directory is the manifest's.
    mixed: bool,
}

impl Target {
    /// The generated crate of a script module, and where its build report goes.
    fn generated(&self, root: &Path) -> PathBuf {
        root.join(".luna-cache/modules").join(&self.section.name)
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

fn build(
    path: &Path,
    linked: &Linked,
    web: bool,
    release: bool,
    only: Vec<&str>,
) -> Result<(), String> {
    let mut project = Project::open(path)?;
    if !project.packs.is_empty() {
        return Err("a packaged build's project has no modules to build".into());
    }
    project.root = std::path::absolute(&project.root).map_err(|e| e.to_string())?;
    let root = project.root.clone();
    // The App writes every loaded module's contract file, which types the scripts below.
    project.keep_going = true;
    let mut app = crate::tool::headless_app(&project, linked)?;
    let types = root.join(".luna-cache/types");
    std::fs::create_dir_all(&types).map_err(|e| e.to_string())?;
    for (file, text) in luna_script::declarations(&mut app) {
        let at = types.join(&file);
        std::fs::create_dir_all(at.parent().unwrap()).map_err(|e| e.to_string())?;
        write_if_changed(&at, &text)?;
    }
    drop(app);

    let profile = if release { "release" } else { "debug" };
    let mut tags = vec![if web { "web" } else { "native" }];
    let os = std::env::consts::OS;
    if !web && ["linux", "windows", "macos"].contains(&os) {
        tags.push(os);
    }
    tags.push(profile);
    let sections = project.module_sections_for(&tags)?;
    if let Some(m) = only
        .iter()
        .find(|m| !sections.iter().any(|s| s.name == **m))
    {
        return Err(format!("the project has no `[module {m}]` section"));
    }
    let targets: Vec<Target> = sections
        .into_iter()
        .filter(|s| only.is_empty() || only.contains(&s.name.as_str()))
        .filter_map(|section| {
            let manifest = root.join(&section.path);
            let dir = manifest.parent()?.to_path_buf();
            let mixed = dir.join("Cargo.toml").is_file();
            // A module crate's Rust part runs from its library in every form.
            let builds = section.form == Form::Compiled || mixed;
            builds.then_some(Target {
                section,
                dir,
                mixed,
            })
        })
        .collect();
    let contracts = root.join(".luna-cache/contracts");
    // The script parts luna-module compiles itself; a module crate's build script does its own.
    for t in targets.iter().filter(|t| !t.mixed) {
        let out = t.generated(&root);
        std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        let manifest = root.join(&t.section.path);
        luna_tsc::build_at(&manifest, None, &out, Some(&contracts))
            .map_err(|e| format!("`{}`: {e}", t.section.name))?;
    }
    if web {
        return linked_crate(&root, &targets);
    }
    let libraries = native(&project, &targets, release)?;
    let dir = luna_scene::library_dir(&root, profile);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for (t, (library, report)) in targets.iter().zip(libraries) {
        let name = &t.section.name;
        // A running App watches the file: it is written only when it changed, whole under a
        // temporary name and renamed.
        let to = dir.join(luna_scene::library_file(name));
        let bytes = std::fs::read(&library).map_err(|e| format!("{}: {e}", library.display()))?;
        if std::fs::read(&to).ok().as_ref() != Some(&bytes) {
            let tmp = dir.join(format!(".{}.tmp", luna_scene::library_file(name)));
            std::fs::write(&tmp, &bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
            std::fs::rename(&tmp, &to).map_err(|e| e.to_string())?;
        }
        let copied = t.generated(&root).join("report.json");
        if let Some(report) = report.filter(|r| *r != copied) {
            std::fs::create_dir_all(t.generated(&root)).map_err(|e| e.to_string())?;
            std::fs::copy(&report, &copied).map_err(|e| format!("{}: {e}", report.display()))?;
        }
        print_report(name, &copied, false)?;
        println!("{name}: {}", to.display());
    }
    Ok(())
}

/// Builds each target's shared library with cargo: the generated crates in one workspace below
/// `.luna-cache/modules/`, each module crate from its own manifest, all into one target
/// directory. The library file of each target, and the build report of a module crate.
fn native(
    project: &Project,
    targets: &[Target],
    release: bool,
) -> Result<Vec<(PathBuf, Option<PathBuf>)>, String> {
    let root = &project.root;
    let modules = root.join(".luna-cache/modules");
    let target_dir = modules.join("target");
    let engine = engine_crates()?;
    let mut members = Vec::new();
    for t in targets.iter().filter(|t| !t.mixed) {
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
        members.push(format!("{:?}", t.section.name));
    }
    let workspace = format!(
        "# The crates luna-module generates for the project's compiled script modules.\n\
         [workspace]\nresolver = \"3\"\nmembers = [{}]\n",
        members.join(", ")
    );
    std::fs::create_dir_all(&modules).map_err(|e| e.to_string())?;
    write_if_changed(&modules.join("Cargo.toml"), &workspace)?;

    let rustflags = match project.cpu.as_deref() {
        Some("x86-64-v3") if !cfg!(target_arch = "x86_64") => {
            return Err(
                "`cpu = \"x86-64-v3\"` builds for x86-64, which this machine is not".into(),
            );
        }
        Some("x86-64-v3") => Some("-C target-cpu=x86-64-v3"),
        _ => None,
    };
    let cargo = |manifest: &Path, packages: &[String]| -> Result<Vec<Value>, String> {
        let mut c = Command::new(std::env::var_os("CARGO").unwrap_or("cargo".into()));
        c.arg("build")
            .arg("--lib")
            .arg("--manifest-path")
            .arg(manifest);
        c.arg("--target-dir").arg(&target_dir);
        c.arg("--message-format=json-render-diagnostics");
        for p in packages {
            c.args(["-p", p]);
        }
        if release {
            c.arg("--release");
        }
        c.env("LUNA_CONTRACTS", root.join(".luna-cache/contracts"));
        if let Some(flags) = rustflags {
            let all = std::env::var("RUSTFLAGS").unwrap_or_default();
            c.env("RUSTFLAGS", format!("{all} {flags}").trim().to_string());
        }
        let out = c.output().map_err(|e| format!("running cargo: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!(
                "cargo build of {} failed:\n{err}",
                manifest.display()
            ));
        }
        let text = String::from_utf8_lossy(&out.stdout);
        Ok(text
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect())
    };
    let mut messages = Vec::new();
    let generated: Vec<String> = targets
        .iter()
        .filter(|t| !t.mixed)
        .map(|t| crate_name(&t.section.name))
        .collect();
    if !generated.is_empty() {
        messages.extend(cargo(&modules.join("Cargo.toml"), &generated)?);
    }
    for t in targets.iter().filter(|t| t.mixed) {
        messages.extend(cargo(&t.dir.join("Cargo.toml"), &[])?);
    }

    let mut out = Vec::new();
    for t in targets {
        let manifest = match t.mixed {
            true => t.dir.join("Cargo.toml"),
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
        let report = match t.mixed {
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

/// Writes the crate `luna-project-modules` to `.luna-cache/modules/linked/`, which a web build
/// links in: the compiled functions of each compiled script module, each module crate by
/// path, and `linked()`, their libraries, which the game's web entry passes to
/// [`Project::run`](crate::Project::run).
fn linked_crate(root: &Path, targets: &[Target]) -> Result<(), String> {
    let dir = root.join(".luna-cache/modules/linked");
    let src = dir.join("src");
    std::fs::create_dir_all(&src).map_err(|e| e.to_string())?;
    let engine = engine_crates()?;
    let rel = slashes(&relative(&dir, &engine));
    let mut deps = String::new();
    let (mut modules, mut list) = (String::new(), Vec::new());
    for t in targets {
        let name = &t.section.name;
        if t.mixed {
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
        "# Generated by `luna-module build --web`: the project's compiled modules, linked into its web\n\
         # build. Every such build writes it.\n\
         [package]\nname = \"luna-project-modules\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\
         publish = false\n\n[features]\n# Many modules in one binary: no unmangled entry points.\n\
         default = [\"linked\"]\nlinked = []\n\n[dependencies]\n\
         luna-abi = {{ path = \"{rel}/luna-abi\" }}\n\
         luna-script-rt = {{ path = \"{rel}/luna-script-rt\" }}\n{deps}"
    );
    write_if_changed(&dir.join("Cargo.toml"), &cargo)?;
    let lib = format!(
        "//! The project's compiled modules, generated by `luna-module build --web`: what its web build\n\
         //! links in, registered with `luna.script` before the scripts that need them.\n{modules}\n\
         /// The libraries of the project's compiled modules.\n\
         #[rustfmt::skip]\n\
         pub fn linked() -> Vec<luna_abi::LinkedModule> {{\n    vec![{}]\n}}\n",
        list.join(", ")
    );
    write_if_changed(&src.join("lib.rs"), &lib)?;
    for t in targets {
        print_report(
            &t.section.name,
            &t.generated(root).join("report.json"),
            true,
        )?;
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

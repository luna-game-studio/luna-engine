//! A project's own modules: its `[module."<name>"]` tables, each with the module's directory and
//! the form the module takes in the build the tags describe.

use std::path::{Path, PathBuf};

use luna_data::{Diagnostic, Item, Pos, Value};

/// The form a project's script module takes in one build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// Its library's functions run compiled, the rest interpreted.
    Compiled,
    /// The typed tier compiles its typed functions when it loads; no build step.
    Jit,
    /// Its source runs on the interpreter alone.
    Interpreted,
}

impl Form {
    /// The word a project writes it as.
    pub fn name(self) -> &'static str {
        match self {
            Form::Compiled => "compiled",
            Form::Jit => "jit",
            Form::Interpreted => "interpreted",
        }
    }
}

/// One of the game's own modules, listed in the project by a `[module."<name>"]` table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleSection {
    pub name: String,
    /// Its directory, relative to the project root: `""` for the root itself (`path = "."`).
    pub path: String,
    pub form: Form,
}

/// The file name of script module `module`'s library on this platform (`libgame.combat.so`):
/// in a project below [`library_dir`], in a packaged build in `modules/` beside the pack.
pub fn library_file(module: &str) -> String {
    let (prefix, suffix) = (std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
    format!("{prefix}{module}{suffix}")
}

/// The file beside library `library` that names the CPU level it was built for (`baseline` or
/// `x86-64-v3`), which a loader reads before opening the library: `<library>.cpu`.
pub fn library_cpu_file(library: &Path) -> PathBuf {
    let mut name = library.as_os_str().to_owned();
    name.push(".cpu");
    PathBuf::from(name)
}

/// Why this CPU cannot run the library at `library`, from the level its
/// [`library_cpu_file`] names; none without that file.
pub fn library_cpu_refused(library: &Path) -> Option<String> {
    let level = std::fs::read_to_string(library_cpu_file(library)).ok()?;
    let level = level.trim();
    (!luna_app::cpu::runs(level)).then(|| {
        format!(
            "its library {} was built for {level} (AVX2, FMA, BMI1, BMI2, LZCNT, MOVBE), which \
             this CPU lacks: build it with `cpu = \"baseline\"`",
            library.display()
        )
    })
}

/// Where `luna-module build` puts the libraries of the project at `root` built at `profile`
/// (`debug` or `release`).
pub fn library_dir(root: &Path, profile: &str) -> PathBuf {
    root.join(".luna-cache").join("libraries").join(profile)
}

/// The `[module."<name>"]` tables of project `project` (the model of `luna.toml`), read with
/// their `when` tables for `tags`: `form` is the form of a release build, `interpreted` when a
/// table names none; a debug build runs every module as `jit` unless one of its matching `when`
/// tables names the form. Errors start with their `line:col`.
pub fn module_sections<T: AsRef<str>>(
    project: &Item,
    tags: &[T],
) -> Result<Vec<ModuleSection>, String> {
    // Read as written first, so a debug build reports what a release build would.
    let written = read(project, tags, Form::Interpreted)?;
    if !tags.iter().any(|t| t.as_ref() == "debug") {
        return Ok(written);
    }
    // A debug build drops each table's own `form`, so only a `when` table's form is left.
    let mut project = project.clone();
    if let Value::Table(top) = &mut project.value
        && let Some(Value::Table(modules)) = top.get_mut("module").map(|m| &mut m.value)
    {
        let names: Vec<String> = modules.iter().map(|(k, _)| k.name.clone()).collect();
        for name in names.iter().filter(|n| *n != "when") {
            if let Some(Value::Table(t)) = modules.get_mut(name).map(|m| &mut m.value) {
                t.remove("form");
            }
        }
    }
    read(&project, tags, Form::Jit)
}

/// `message` at `at`, as `line:col: message`.
fn at(at: Pos, message: impl Into<String>) -> String {
    Diagnostic::new(at, message).to_string()
}

/// The module tables of `project` for `tags`; a table that names no form takes `default`.
fn read<T: AsRef<str>>(
    project: &Item,
    tags: &[T],
    default: Form,
) -> Result<Vec<ModuleSection>, String> {
    let lines = |errors: Vec<Diagnostic>| {
        let lines: Vec<String> = errors.iter().map(Diagnostic::to_string).collect();
        lines.join("\n")
    };
    let resolved = luna_data::when::resolve(project, tags).map_err(lines)?;
    let Some(modules) = resolved.as_table().and_then(|t| t.get("module")) else {
        return Ok(Vec::new());
    };
    let Some(modules) = modules.as_table() else {
        return Err(at(
            modules.at,
            "`module` holds a table per module: [module.\"game.combat\"]",
        ));
    };
    let mut out = Vec::new();
    for (key, item) in modules.iter() {
        let name = key.name.clone();
        let Some(table) = item.as_table() else {
            let m = format!("[module.\"{name}\"] is a table of `path` and `form`");
            return Err(at(key.at, m));
        };
        let (mut path, mut form) = (None, default);
        for (k, v) in table.iter() {
            match (k.name.as_str(), &v.value) {
                ("path", Value::String(p)) => {
                    let p = p.trim_end_matches('/');
                    path = Some(if p == "." { "" } else { p }.to_string());
                }
                ("form", Value::String(w)) => {
                    form = match w.as_str() {
                        "compiled" => Form::Compiled,
                        "jit" => Form::Jit,
                        "interpreted" => Form::Interpreted,
                        _ => {
                            let m = format!("`form` is compiled, jit or interpreted, not `{w}`");
                            return Err(at(v.at, m));
                        }
                    }
                }
                ("form", _) => return Err(at(v.at, "`form` is compiled, jit or interpreted")),
                ("path", _) => {
                    let m = "`path` is the module's directory as a string, from the project root";
                    return Err(at(v.at, m));
                }
                (other, _) => {
                    let m = format!("[module.\"{name}\"] takes `path` and `form`, not `{other}`");
                    return Err(at(k.at, m));
                }
            }
        }
        let path = path.ok_or_else(|| {
            let m = format!(
                "[module.\"{name}\"] needs `path`, the module's directory from the project root"
            );
            at(key.at, m)
        })?;
        out.push(ModuleSection { name, path, form });
    }
    Ok(out)
}

/// The path of the manifest of `section`'s module from the project root:
/// `<path>/module.toml`, or `<path>/module.json` in a pack (`json`).
pub fn module_manifest_path(section: &ModuleSection, json: bool) -> String {
    let file = if json { "module.json" } else { "module.toml" };
    match section.path.as_str() {
        "" => file.to_string(),
        dir => format!("{dir}/{file}"),
    }
}

/// Checks that `file`, the model of the manifest at `path` (or `None` when there is none), is
/// the manifest of `section`'s module: one that does not exist or names another module is an
/// error naming both.
pub fn module_manifest(
    section: &ModuleSection,
    path: &str,
    file: Option<&Item>,
) -> Result<(), String> {
    let (name, dir) = (&section.name, &section.path);
    let dir = if dir.is_empty() { "." } else { dir };
    let Some(file) = file else {
        return Err(format!(
            "[module.\"{name}\"]: `{dir}` holds no `module.toml`"
        ));
    };
    let named = file
        .as_table()
        .and_then(|t| t.get("module")?.as_table()?.get("name")?.as_str());
    match named {
        Some(n) if n == name => Ok(()),
        Some(other) => Err(format!(
            "[module.\"{name}\"]: `{path}` is the manifest of `{other}`, not of `{name}`"
        )),
        None => Err(format!("{path}: its `[module]` table names no module")),
    }
}

/// The path of the manifest of `section`'s module in the project at `root` (see
/// [`module_manifest_path`]), checked with [`module_manifest`]; a manifest that does not parse
/// is the error, at its `<file>:<line>:<col>`.
pub fn module_manifest_at(root: &Path, section: &ModuleSection) -> Result<String, String> {
    let path = module_manifest_path(section, false);
    let file = match std::fs::read_to_string(root.join(&path)) {
        Ok(text) => {
            let file = crate::database::parse_toml(&text);
            Some(file.map_err(|e| format!("{path}:{}", e[0]))?)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{path}: {e}")),
    };
    module_manifest(section, &path, file.as_ref())?;
    Ok(path)
}

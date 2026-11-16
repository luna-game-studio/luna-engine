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

/// The manifest of `section`'s module among `manifests`, the path and text of the `.luna` files
/// directly in its directory: the one whose header is `[module <name>]`.
/// When none is, a file that does not parse is the error, at its `<file>:<line>:<col>`; two
/// that are are refused by name.
// shortcut: a manifest is found by its header while manifests are `.luna` files; once they are
// `module.toml`, it is that file of the directory.
pub fn module_manifest(
    section: &ModuleSection,
    manifests: impl IntoIterator<Item = (String, String)>,
) -> Result<(String, String), String> {
    let (mut found, mut others, mut broken) = (Vec::new(), Vec::new(), None);
    for (path, text) in manifests {
        let first = match luna_format::parse(&text) {
            Ok(d) => d.sections.into_iter().next(),
            Err(e) => {
                broken.get_or_insert(format!("{path}:{e}"));
                continue;
            }
        };
        match first {
            Some(s) if s.kind == "module" && s.name.as_deref() == Some(&section.name) => {
                found.push((path, text));
            }
            Some(s) if s.kind == "module" => others.extend(s.name),
            _ => {}
        }
    }
    let (name, dir) = (&section.name, &section.path);
    let dir = if dir.is_empty() { "." } else { dir };
    if found.len() > 1 {
        let paths: Vec<&str> = found.iter().map(|(p, _)| p.as_str()).collect();
        let paths = paths.join("` and `");
        return Err(format!(
            "[module.\"{name}\"]: `{paths}` are both its manifest"
        ));
    }
    if let Some(one) = found.pop() {
        return Ok(one);
    }
    Err(match (broken, others.first()) {
        (Some(broken), _) => broken,
        (None, Some(other)) => {
            format!("[module.\"{name}\"]: `{dir}` holds the manifest of `{other}`, not of `{name}`")
        }
        (None, None) => format!("[module.\"{name}\"]: `{dir}` holds no module manifest"),
    })
}

/// [`module_manifest`] of `section` in the project at `root`, read from its files.
pub fn module_manifest_at(
    root: &Path,
    section: &ModuleSection,
) -> Result<(String, String), String> {
    let mut found = Vec::new();
    for item in std::fs::read_dir(root.join(&section.path))
        .into_iter()
        .flatten()
        .flatten()
    {
        let file = item.file_name().to_string_lossy().into_owned();
        if !file.ends_with(".luna") || !item.path().is_file() {
            continue;
        }
        let path = match section.path.as_str() {
            "" => file,
            dir => format!("{dir}/{file}"),
        };
        if let Ok(text) = std::fs::read_to_string(item.path()) {
            found.push((path, text));
        }
    }
    found.sort();
    module_manifest(section, found)
}

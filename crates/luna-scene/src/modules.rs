//! A project's own modules: its `[module <name>]` sections, each with the path of the module's
//! manifest and the form the module takes in the build the tags describe.

use std::path::{Path, PathBuf};

use luna_format::{Document, Line, Op, Value};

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

/// One of the game's own modules, listed in the project by a `[module <name>]` section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleSection {
    pub name: String,
    /// Its manifest, relative to the project root.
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

/// The `[module]` sections of project `doc`, read with its `[when]` sections for `tags`: `form`
/// is the form of a release build, `interpreted` when a section names none; a debug build runs
/// every module as `jit` unless one of its matching `[when]` sections names the form. Errors
/// start with their `line:col`.
pub fn module_sections<T: AsRef<str>>(
    doc: &Document,
    tags: &[T],
) -> Result<Vec<ModuleSection>, String> {
    // Read as written first, so a debug build reports what a release build would.
    let written = read(doc, tags)?;
    if !tags.iter().any(|t| t.as_ref() == "debug") {
        return Ok(written);
    }
    let mut doc = doc.clone();
    for s in doc.sections.iter_mut().filter(|s| s.kind == "module") {
        s.lines.retain(|l| l.key != "form");
        let mut jit = Line::set("form", Value::Word("jit".into()));
        jit.span = s.span;
        s.lines.push(jit);
    }
    read(&doc, tags)
}

fn read<T: AsRef<str>>(doc: &Document, tags: &[T]) -> Result<Vec<ModuleSection>, String> {
    let at = |span: luna_format::Span, message: String| {
        let e = luna_format::Error {
            line: span.line,
            col: span.col,
            message,
        };
        e.to_string()
    };
    let mut out = Vec::new();
    for s in doc
        .resolve(tags)
        .sections
        .iter()
        .filter(|s| s.kind == "module")
    {
        let name = s.name.clone().ok_or_else(|| {
            at(
                s.span,
                "a `[module]` section names its module: `[module game.combat]`".into(),
            )
        })?;
        let (mut path, mut form) = (None, Form::Interpreted);
        for line in &s.lines {
            match (line.key.as_str(), &line.op) {
                ("path", Op::Set(Value::Str(p))) => path = Some(p.clone()),
                ("form", Op::Set(Value::Word(w) | Value::Str(w))) => {
                    form = match w.as_str() {
                        "compiled" => Form::Compiled,
                        "jit" => Form::Jit,
                        "interpreted" => Form::Interpreted,
                        _ => {
                            let m = format!("`form` is compiled, jit or interpreted, not `{w}`");
                            return Err(at(line.span, m));
                        }
                    }
                }
                ("form", _) => {
                    let m = "`form` is compiled, jit or interpreted".to_string();
                    return Err(at(line.span, m));
                }
                ("path", _) => {
                    let m = "`path` is the module's manifest as a string, from the project root";
                    return Err(at(line.span, m.into()));
                }
                (key, _) => {
                    let m = format!("`[module {name}]` takes `path` and `form`, not `{key}`");
                    return Err(at(line.span, m));
                }
            }
        }
        let path = path.ok_or_else(|| {
            let m = format!("`[module {name}]` needs `path`, its manifest from the project root");
            at(s.span, m)
        })?;
        out.push(ModuleSection { name, path, form });
    }
    Ok(out)
}

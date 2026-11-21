//! `luna-js2rs`, the compiler of script modules' JavaScript to Rust. [`compile`] types every
//! function it can type completely and writes the module library's Rust; every other function
//! runs interpreted, reported with its reason. [`front`] names a module's functions, and
//! [`fingerprint`] is of everything a library is built from: `luna.script` links a library at
//! load only when the module it loads has the library's fingerprint.

mod check;
mod compiler_hash;
pub mod decl;
mod emit;
pub mod front;
pub mod fuzz;
pub mod ir;
mod report;
pub mod rust;
mod sema;
pub mod testing;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use luna_data::{Diagnostic, Item};
use luna_js_syntax::Arena;
use luna_js_syntax::module::ModuleRecord;
use serde_json::Value;

pub use check::NESTING;
pub use report::{Entry, Form, Reason, Report};

/// A script module to compile.
pub struct Module {
    /// Its name, as its manifest gives it.
    pub name: String,
    /// Its files by path relative to its directory, the entry first, in the order the module's
    /// program reads them.
    pub files: Vec<(String, String)>,
    /// The contract modules its files import, by module name.
    pub contracts: Vec<Contract>,
}

/// What a module's contract module exports, by export name: component and channel descriptors
/// and API table descriptions, as the host describes them, each in the order of its full name.
#[derive(Clone, Debug, Default)]
pub struct Contract {
    pub module: String,
    pub components: Vec<(String, Value)>,
    pub channels: Vec<(String, Value)>,
    pub apis: Vec<(String, Value)>,
    /// The functions of a module crate's Rust part, by name: their signatures as
    /// [`rust::read`] gives them. Only the contract `"<module>/rust"` has any.
    pub functions: Vec<(String, Value)>,
    /// The functions of the entry file the Rust part calls, as it declares them with
    /// `luna_abi::script_exports!`. Only the contract `"<module>/rust"` has any.
    pub exports: Vec<rust::Export>,
}

impl Contract {
    /// The contract module of the module whose contract file (`.luna-cache/contracts/
    /// <module>.json`, which `luna.assets` writes as a module loads) is `text`: exported as the
    /// host exports them when a script imports the module.
    pub fn from_file(text: &str) -> Result<Contract, String> {
        let file: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let module =
            (file["contract"].as_str()).ok_or("a contract file names its module in `contract`")?;
        let list = |key: &str| file[key].as_array().cloned().unwrap_or_default();
        let mut used = std::collections::HashSet::new();
        let mut fresh = |name: String| used.insert(name.clone()).then_some(name);
        let mut c = Contract {
            module: module.to_string(),
            ..Contract::default()
        };
        for mut d in list("components") {
            // The fields' defaults are entity files'; the descriptor's own is the script's.
            for f in d["fields"].as_array_mut().into_iter().flatten() {
                f.as_object_mut().map(|f| f.remove("default"));
            }
            let name = d["name"].as_str().ok_or("a component has a `name`")?;
            c.components.extend(fresh(data_name(name)).map(|n| (n, d)));
        }
        for d in list("channels") {
            let name = d["name"].as_str().ok_or("a channel has a `name`")?;
            c.channels
                .extend(fresh(data_name(name)).map(|n| (n, d["record"].clone())));
        }
        for d in list("apis") {
            let table = d["api"]["name"].as_str().ok_or("an API table has a name")?;
            c.apis
                .extend(fresh(api_name(module, table)).map(|n| (n, d)));
        }
        Ok(c)
    }
}

/// `name` as a JavaScript identifier: other characters become `_`.
fn ident(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| match c.is_alphanumeric() || c == '_' || c == '$' {
            true => c,
            false => '_',
        })
        .collect();
    if s.is_empty() || s.starts_with(|c: char| c.is_ascii_digit()) {
        s.insert(0, '_');
    }
    s
}

/// The name a contract module exports a component or channel by: its name after the crate
/// prefix (`Transform` for `luna-scene::Transform`).
pub fn data_name(name: &str) -> String {
    ident(name.rsplit_once("::").map_or(name, |(_, short)| short))
}

/// The name a contract module exports an API table by: its name without the `.v<n>` suffix and
/// the provider's name in front (`query` for `luna.physics.query.v1` of `luna.physics`), else
/// its last part (`scene` for `luna.scene.v1`).
pub fn api_name(module: &str, table: &str) -> String {
    let base = match table.rsplit_once(".v") {
        Some((base, v)) if !v.is_empty() && v.chars().all(|c| c.is_ascii_digit()) => base,
        _ => table,
    };
    let inner = base.strip_prefix(module).and_then(|s| s.strip_prefix('.'));
    let name = inner.unwrap_or_else(|| base.rsplit('.').next().unwrap_or(base));
    ident(name)
}

/// A compiled module.
pub struct Output {
    /// The module library's Rust: layouts, compiled functions, dispatch and description.
    pub rust: String,
    pub report: Report,
    /// One per function that runs interpreted.
    pub warnings: Vec<String>,
    /// Per compiled function, its Rust and the types of its locals.
    functions: BTreeMap<String, (String, BTreeMap<String, String>)>,
}

impl Output {
    /// The form of function `key`.
    pub fn form(&self, key: &str) -> Option<Form> {
        self.entry(key).map(|e| e.form)
    }

    /// Function `key`'s line of the report.
    pub fn entry(&self, key: &str) -> Option<&Entry> {
        self.report.functions.iter().find(|e| e.key == key)
    }

    /// The Rust of compiled function `key`.
    pub fn function(&self, key: &str) -> Option<&str> {
        self.functions.get(key).map(|(rust, _)| rust.as_str())
    }

    /// The type luna gave local `name` of compiled function `key`: `num`, `int53`, `index`,
    /// `int32`, `uint32`, `f32`, `bool`, or a record's name.
    pub fn type_of(&self, key: &str, name: &str) -> Option<&str> {
        let (_, types) = self.functions.get(key)?;
        types.get(name).map(String::as_str)
    }
}

/// What sets the code this compiler emits: the hash of its own sources at its build. A library
/// built by any other compiler is stale.
pub const COMPILER: &str = env!("LUNA_JS2RS_SOURCES");

/// The first line of generated Rust, including the fingerprint of the compiler that wrote it.
pub const GENERATED_SOURCE_HEADER: &str =
    concat!("// Generated by luna-js2rs ", env!("LUNA_JS2RS_SOURCES"));

const DESCRIPTION_VERSION_FIELD: &str = "luna_js2rs";
const DESCRIPTION_VERSION: u64 = 0;

/// Checks that a module library's description uses the compiler schema this host supports.
pub fn check_description_version(description: &Value) -> Result<(), String> {
    match description[DESCRIPTION_VERSION_FIELD].as_u64() {
        Some(DESCRIPTION_VERSION) => Ok(()),
        Some(major) => Err(format!(
            "the host supports luna-js2rs {DESCRIPTION_VERSION} and the library uses {major}. Rebuild it with luna-js2rs {DESCRIPTION_VERSION}"
        )),
        None => Err(
            "the library description has no luna-js2rs version. Rebuild it with luna-js2rs".into(),
        ),
    }
}

/// The fingerprint of a module as the compiler takes it: the 64-bit FNV-1a of [`COMPILER`],
/// the module's `name`, every byte of its `files` (path and text, in the order of
/// their paths) and the `contracts` it is typed against, in the order of their modules. What a
/// library holds of a module is true of exactly this, so a library is used only for a module
/// with its fingerprint: a changed comment is another module. The API tables a module provides are
/// what its own files register, so the files stand for them.
pub fn fingerprint(name: &str, files: &[(&str, &str)], contracts: &[Contract]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    // Each part with its length, so no two lists of parts are the same bytes.
    let mut part = |bytes: &[u8]| {
        let length = (bytes.len() as u64).to_le_bytes();
        for &b in length.iter().chain(bytes) {
            h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    part(testing::compiler().as_bytes());
    part(name.as_bytes());
    let mut files = files.to_vec();
    files.sort();
    part(&(files.len() as u64).to_le_bytes());
    for (path, text) in files {
        part(path.as_bytes());
        part(text.as_bytes());
    }
    let mut contracts: Vec<&Contract> = contracts.iter().collect();
    contracts.sort_by(|a, b| a.module.cmp(&b.module));
    for c in contracts {
        let typed = serde_json::json!([c.module, c.components, c.channels, c.apis]);
        part(typed.to_string().as_bytes());
    }
    h
}

/// Compiles `module`. A file that does not parse, and `eval` of a string, `new Function` or
/// `Function`, are errors naming their position.
pub fn compile(module: &Module) -> Result<Output, String> {
    checked(module, |cx, typed, m| {
        let emitted = emit::emit(m);
        let (entries, warnings) = entries(cx, typed);
        let functions = typed
            .functions
            .iter()
            .map(|(_, f)| {
                let rust = emitted.functions.get(&f.key).cloned().unwrap_or_default();
                (f.key.clone(), (rust, f.locals.clone()))
            })
            .collect();
        Output {
            rust: emitted.rust,
            report: Report {
                module: module.name.clone(),
                build: emitted.build,
                functions: entries,
            },
            warnings,
            functions,
        }
    })
}

/// Parses and types `module`, and gives `then` the checker, the typed functions and what the
/// emitter reads of them.
fn checked<R>(
    module: &Module,
    then: impl FnOnce(&check::Ctx, &check::Typed, &emit::Module) -> R,
) -> Result<R, String> {
    let texts: Vec<(&str, &str)> = (module.files.iter())
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let arena = Arena::new();
    let sources = (texts.iter())
        .map(|(path, text)| sema::source(path, text))
        .collect::<Result<Vec<_>, _>>()?;
    let parsed = (texts.iter().zip(&sources))
        .map(|((path, _), source)| sema::parse(&arena, source, path))
        .collect::<Result<Vec<_>, _>>()?;
    let mut front = Vec::new();
    let mut files = Vec::new();
    for ((path, text), parsed) in texts.iter().zip(&parsed) {
        refuse_eval(path, text, parsed)?;
        let file = check::File::new(&arena, parsed, path, text)?;
        front.extend(front::functions_of(path, file.semantic(), &file.tables));
        files.push(file);
    }
    // A module crate's own Rust part is built with its library: no fingerprint holds it.
    let own = rust::specifier(&module.name);
    let rust = module.contracts.iter().find(|c| c.module == own);
    let mut typed_against: Vec<Contract> = (module.contracts.iter())
        .filter(|c| c.module != own)
        .cloned()
        .collect();
    typed_against.sort_by(|a, b| a.module.cmp(&b.module));
    let mut cx = check::Ctx::new(files, &front, &module.contracts);
    // The functions the Rust part calls are typed by its declarations, as a compiled caller
    // types a helper.
    let declared = rust.map_or(&[][..], |r| &r.exports[..]);
    let entry = &cx.files[0];
    rust::exported(declared, entry.semantic().program(), &entry.path)?;
    let exports: Vec<(String, rust::Export)> = (declared.iter())
        .map(|e| (format!("{}#{}", entry.path, e.name), e.clone()))
        .collect();
    for (key, e) in &exports {
        let params: Vec<char> = e.params.iter().map(|(_, c)| *c).collect();
        cx.seed(key, &params);
    }
    let ts = cx.components();
    if let Some(rust) = rust {
        rust::conflicts(rust, &ts)?;
    }
    let typed = cx.check();
    let scripts = (typed.scripts.iter())
        .map(|(g, p)| (cx.funs[*g].key.clone(), p.clone()))
        .collect();
    let m = emit::Module {
        name: &module.name,
        shapes: &cx.shapes,
        functions: &typed.functions,
        scripts,
        sites: &typed.sites,
        fingerprint: fingerprint(&module.name, &texts, &typed_against),
        contracts: typed_against.iter().map(|c| c.module.as_str()).collect(),
        interpreted: (cx.funs.iter().enumerate())
            .filter_map(|(k, fun)| {
                let w = typed.why.get(&k)?;
                Some((fun.key.clone(), w.reason.name(), w.detail.clone()))
            })
            .collect(),
        cells: (cx.cells.iter())
            .map(|(file, _, name, function)| {
                (name.clone(), function.clone(), cx.files[*file].path.clone())
            })
            .collect(),
        rust,
        rust_fns: rust::functions(&module.contracts)
            .into_iter()
            .map(|(_, f)| f)
            .collect(),
        ts,
        exports,
        apis: (cx.files.iter().flat_map(|f| &f.tables))
            .filter_map(|d| d.table.as_ref().ok().cloned())
            .collect(),
    };
    Ok(then(&cx, &typed, &m))
}

/// The report's line of each function, and the warnings: one per function that runs
/// interpreted beside the typer's own.
fn entries(cx: &check::Ctx, typed: &check::Typed) -> (Vec<Entry>, Vec<String>) {
    let mut entries = Vec::new();
    let mut warnings = typed.warnings.clone();
    for (k, fun) in cx.funs.iter().enumerate() {
        let at = cx.files[fun.file].at(fun.start);
        let entry = match typed.why.get(&k) {
            None => Entry {
                key: fun.key.clone(),
                at,
                form: Form::Compiled,
                reason: None,
                detail: String::new(),
            },
            Some(w) => {
                if !fun.key.ends_with("#load") {
                    let path = &fun.key[fun.key.find('#').map_or(0, |i| i + 1)..];
                    warnings.push(format!("{at} '{path}' runs interpreted: {}", w.detail));
                }
                Entry {
                    key: fun.key.clone(),
                    at,
                    form: Form::Interpreted,
                    reason: Some(w.reason),
                    detail: w.detail.clone(),
                }
            }
        };
        entries.push(entry);
    }
    (entries, warnings)
}

/// Fails on code built from a string, with its position.
fn refuse_eval<'a>(
    path: &str,
    text: &str,
    parsed: &'a luna_js_syntax::Parsed<'a>,
) -> Result<(), String> {
    match front::code_from_string(&parsed.program, &parsed.analysis) {
        Some((at, what)) => {
            let before = &text[..at as usize];
            let line = before.matches('\n').count() + 1;
            let start = before.rfind('\n').map_or(0, |i| i + 1);
            let col = before[start..].chars().count() + 1;
            Err(format!("{path}:{line}:{col}: {what}"))
        }
        None => Ok(()),
    }
}

/// Compiles, in the `build.rs` of a module crate of Rust and JavaScript, the JavaScript of the
/// script module whose `luna.module` is `manifest` (a path from the crate's directory), typed
/// against the crate's Rust part as
/// [`rust::read`] reads it from `src/` and, when the environment names a directory of contract
/// files in `LUNA_CONTRACTS` (as `luna-module build` does) or else those of the project the
/// crate is in, the contract modules it imports:
/// writes `luna_compiled.rs` to `OUT_DIR` (`luna_module!(…, script = "<entry>")` includes it)
/// and `report.json` and the manifest's JSON form beside it, prints a `cargo:warning=` per fallback and
/// `cargo:rerun-if-changed=` for every file it read. The module's own declarations type it. A
/// component both parts declare with different layouts is an error (`CONFLICT`).
pub fn build(manifest: &str) -> Result<(), String> {
    let var =
        |k: &str| std::env::var(k).map_err(|_| format!("`{k}` is not set: run from build.rs"));
    let root = PathBuf::from(var("CARGO_MANIFEST_DIR")?);
    let path = root.join(manifest);
    let out = PathBuf::from(var("OUT_DIR")?);
    println!("cargo:rerun-if-env-changed=LUNA_CONTRACTS");
    println!("cargo:rerun-if-env-changed=LUNA_FEATURE_TAGS");
    let contracts = std::env::var_os("LUNA_CONTRACTS").map(PathBuf::from);
    let tags: Vec<String> = match std::env::var("LUNA_FEATURE_TAGS") {
        Ok(tags) => tags.lines().map(str::to_string).collect(),
        Err(std::env::VarError::NotPresent) => {
            let web = var("CARGO_CFG_TARGET_ARCH")? == "wasm32";
            let os = var("CARGO_CFG_TARGET_OS")?;
            let release = var("PROFILE")? == "release";
            let mut tags: Vec<_> = platform_tags(web, &os, release)
                .into_iter()
                .map(str::to_string)
                .collect();
            if let Some(project) = path.parent().and_then(project_file) {
                println!("cargo:rerun-if-changed={}", project.display());
                tags.extend(project_tags(project)?);
            }
            tags
        }
        Err(e) => return Err(format!("`LUNA_FEATURE_TAGS`: {e}")),
    };
    let src = root.join("src");
    for line in build_at_for(&path, Some(&src), &out, contracts.as_deref(), &tags)? {
        println!("{line}");
    }
    #[cfg(not(target_arch = "wasm32"))]
    luna_data::build::json(manifest);
    Ok(())
}

/// [`build`] of the manifest at `path` into `out`, with the Rust part whose sources are in
/// `src` if any, typed against the contract files in `contracts` (`<module>.json`) of the
/// modules its files import, or else those of the project the manifest is in: the lines for
/// cargo. Files `out` already holds as
/// they would be written are left as they are.
pub fn build_at(
    path: &Path,
    src: Option<&Path>,
    out: &Path,
    contracts: Option<&Path>,
) -> Result<Vec<String>, String> {
    build_at_for(path, src, out, contracts, &host_tags())
}

/// [`build_at`] for a project's active feature tags.
pub fn build_at_for(
    path: &Path,
    src: Option<&Path>,
    out: &Path,
    contracts: Option<&Path>,
    tags: &[impl AsRef<str>],
) -> Result<Vec<String>, String> {
    let Sources {
        name,
        dir,
        files,
        imports,
        ..
    } = sources_for(path, tags)?;
    let mut lines = vec![format!("cargo:rerun-if-changed={}", path.display())];
    for (file, _) in &files {
        lines.push(format!(
            "cargo:rerun-if-changed={}",
            dir.join(file).display()
        ));
    }
    let mut contracts = typed_against(&name, &dir, &imports, contracts, tags, &mut lines)?;
    if let Some(src) = src {
        let part = rust::read(&name, src)?;
        for file in &part.files {
            lines.push(format!("cargo:rerun-if-changed={}", file.display()));
        }
        contracts.push(part.contract);
    }
    let output = compile(&Module {
        name,
        files,
        contracts,
    })?;
    lines.extend(output.warnings.iter().map(|w| format!("cargo:warning={w}")));
    // Written only when changed, so a build that watches the files rebuilds only then.
    let write = |file: &str, text: &str| {
        let path = out.join(file);
        if std::fs::read_to_string(&path).is_ok_and(|t| t == text) {
            return Ok(());
        }
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
    };
    write("luna_compiled.rs", &output.rust)?;
    let report = serde_json::to_string_pretty(&output.report.json()).expect("JSON serializes");
    write("report.json", &report)?;
    Ok(lines)
}

/// A script module's files as `luna.script` reads them, from its manifest.
pub struct Sources {
    pub name: String,
    /// The manifest's directory.
    pub dir: PathBuf,
    /// The manifest's text.
    pub text: String,
    /// The entry and every file it reaches by relative imports, by path from `dir`.
    pub files: Vec<(String, String)>,
    /// The modules the files import by name (not `luna` or the module's own Rust part), sorted.
    pub imports: Vec<String>,
}

/// The JavaScript entry named by `[module].script` in the module's `luna.module`.
pub fn entry(path: &Path) -> Result<String, String> {
    entry_for(path, &host_tags())
}

/// [`entry`] for a project's active feature tags.
pub fn entry_for(path: &Path, tags: &[impl AsRef<str>]) -> Result<String, String> {
    let (_, entry) = manifest_fields(path, &read_manifest(path)?, tags)?;
    Ok(entry)
}

/// The sources of the script module whose manifest is at `path`: its [`entry`] and every file
/// it reaches by relative imports.
pub fn sources(path: &Path) -> Result<Sources, String> {
    sources_for(path, &host_tags())
}

/// [`sources`] for a project's active feature tags.
pub fn sources_for(path: &Path, tags: &[impl AsRef<str>]) -> Result<Sources, String> {
    let manifest = path.display().to_string();
    let text = read_manifest(path)?;
    let (name, entry) = manifest_fields(path, &text, tags)?;
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .to_path_buf();
    if !dir.join(&entry).is_file() {
        return Err(format!("{manifest}: no `{entry}` beside it"));
    }
    // The entry and every file it reaches by relative imports, as `luna.script` reads the
    // module: the same files under the same paths, so the library holds the fingerprint of
    // the module the host loads.
    let mut files: Vec<(String, String)> = Vec::new();
    // The modules the files import by name, whose contract modules type them.
    let mut imported: Vec<String> = Vec::new();
    let rust_part = rust::specifier(&name);
    let inside = |path: &str| luna_data::within(path).map(|path| dir.join(path));
    let exists = |path: &str| inside(path).is_some_and(|p| p.is_file());
    let mut queue = vec![entry];
    while let Some(file) = queue.pop() {
        if files.iter().any(|(p, _)| *p == file) {
            continue;
        }
        let path =
            inside(&file).ok_or_else(|| format!("`{file}` leaves the module's directory"))?;
        let text = read_text(&path)?;
        for spec in requests(&file, &text)? {
            let spec = spec.as_str();
            let relative = spec.starts_with("./") || spec.starts_with("../");
            if !relative {
                let named = spec != "luna" && spec != rust_part;
                if named && !imported.iter().any(|i| i == spec) {
                    imported.push(spec.to_string());
                }
                continue;
            }
            let path = relative_path(&file, spec)
                .ok_or_else(|| format!("{file}: `{spec}` leaves the module's directory"))?;
            let found = javascript_file(&path, exists).ok_or_else(|| {
                let stem = path.strip_suffix(".js").unwrap_or(&path);
                let ts = [path.clone(), format!("{stem}.ts")]
                    .into_iter()
                    .find(|p| is_typescript(p) && exists(p));
                match ts {
                    Some(ts) => format!("{file}: {}", typescript(&ts)),
                    None => format!("{file}: `{spec}` names a missing file"),
                }
            })?;
            queue.push(found);
        }
        files.push((file, text));
    }
    imported.sort();
    Ok(Sources {
        name,
        dir,
        text,
        files,
        imports: imported,
    })
}

/// A relative import's path from the module's directory.
fn relative_path(base: &str, specifier: &str) -> Option<String> {
    let mut parts: Vec<&str> = base.split('/').collect();
    parts.pop();
    for part in specifier.split('/') {
        match part {
            "." | "" => {}
            ".." => drop(parts.pop()?),
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

fn javascript_file(path: &str, has: impl Fn(&str) -> bool) -> Option<String> {
    [path.to_string(), format!("{path}.js")]
        .into_iter()
        .find(|p| !is_typescript(p) && has(p))
}

fn is_typescript(path: &str) -> bool {
    [".ts", ".mts", ".cts", ".tsx"]
        .iter()
        .any(|ext| path.ends_with(ext))
}

fn typescript(path: &str) -> String {
    format!("`{path}` is TypeScript: compile it to JavaScript with tsc, esbuild or swc")
}

/// The specifiers the module file `text`, at `path`, imports from, in source order.
fn requests(path: &str, text: &str) -> Result<Vec<String>, String> {
    let arena = Arena::new();
    let source = sema::source(path, text)?;
    let parsed = sema::parse(&arena, &source, path)?;
    let record = ModuleRecord::new(&arena, &mut luna_js_syntax::Unbounded, &parsed.program)
        .map_err(|_| format!("{path}: nests too deep to read"))?;
    let specs = record.requests.iter();
    Ok(specs
        .map(|r| String::from_utf16_lossy(r.specifier))
        .collect())
}

/// The contracts of `imports`, which module `name` in `dir` imports, from the contract files in
/// `contracts`, or else those of the project `dir` is in (the nearest `luna.project` at or above
/// it: a project nested in another uses its own). Adds the lines for cargo: a rerun when a file
/// read changes, or the project file or its contracts directory, or, with no project, `dir`,
/// where one would go. A project whose contract files are not written yet (a fresh clone) types
/// the module without them, with a warning.
fn typed_against(
    name: &str,
    dir: &Path,
    imports: &[String],
    contracts: Option<&Path>,
    tags: &[impl AsRef<str>],
    lines: &mut Vec<String>,
) -> Result<Vec<Contract>, String> {
    let rerun = |p: &Path| format!("cargo:rerun-if-changed={}", p.display());
    let found;
    let contracts = match contracts {
        Some(c) => c,
        None => {
            let dir = std::path::absolute(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            let Some(project) = project_file(&dir) else {
                lines.push(rerun(&dir));
                return Ok(Vec::new());
            };
            let cache = if tags.iter().any(|tag| tag.as_ref() == "web") {
                ".luna-cache/web/contracts"
            } else {
                ".luna-cache/contracts"
            };
            found = project.with_file_name(cache);
            lines.push(rerun(&project));
            lines.push(rerun(&found));
            if !found.is_dir() && !imports.is_empty() {
                lines.push(format!(
                    "cargo:warning=`{name}` is typed without the contract files of what it \
                     imports, which {} does not hold yet: run `luna-module build` to type it \
                     against them",
                    found.display()
                ));
                return Ok(Vec::new());
            }
            &found
        }
    };
    let mut typed = Vec::new();
    for module in imports {
        let file = contracts.join(format!("{module}.json"));
        let text = std::fs::read_to_string(&file).map_err(|e| {
            format!(
                "{}: {e}: the contract file of `{module}`, which `{name}` imports, is written \
                 when `{module}` loads in the project's App",
                file.display()
            )
        })?;
        let contract =
            Contract::from_file(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        lines.push(format!("cargo:rerun-if-changed={}", file.display()));
        typed.push(contract);
    }
    Ok(typed)
}

/// The fingerprint of the script module whose manifest is at `path` as [`build_at`] builds it
/// with `contracts`: what its library holds when it was built from the files as they are.
pub fn fingerprint_at(path: &Path, contracts: Option<&Path>) -> Result<u64, String> {
    fingerprint_at_for(path, contracts, &host_tags())
}

/// [`fingerprint_at`] for a project's active feature tags.
pub fn fingerprint_at_for(
    path: &Path,
    contracts: Option<&Path>,
    tags: &[impl AsRef<str>],
) -> Result<u64, String> {
    let s = sources_for(path, tags)?;
    let typed = typed_against(
        &s.name,
        &s.dir,
        &s.imports,
        contracts,
        tags,
        &mut Vec::new(),
    )?;
    let files: Vec<(&str, &str)> = (s.files.iter())
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    Ok(fingerprint(&s.name, &files, &typed))
}

fn read_text(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The model of a TOML file. Build scripts and tools read it natively.
pub(crate) fn manifest_model(text: &str) -> Result<Item, String> {
    #[cfg(not(target_arch = "wasm32"))]
    return luna_data::toml::parse(text).map_err(diagnostic_lines);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = text;
        Err("1:1: the web build reads no TOML".into())
    }
}

fn diagnostic_lines(errors: Vec<Diagnostic>) -> String {
    errors
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

fn read_manifest(path: &Path) -> Result<String, String> {
    if path.file_name().is_none_or(|name| name != "luna.module") {
        return Err(format!(
            "{}: a script module's manifest is named luna.module",
            path.display()
        ));
    }
    read_text(path)
}

fn manifest_fields(
    path: &Path,
    text: &str,
    tags: &[impl AsRef<str>],
) -> Result<(String, String), String> {
    let manifest = path.display();
    let located = |message| format!("{manifest}:{message}");
    let syntax = manifest_model(text).map_err(located)?;
    let file = luna_data::when::resolve(&syntax, tags).map_err(|e| located(diagnostic_lines(e)))?;
    let (module, fields) = file
        .as_table()
        .and_then(|t| t.get("module"))
        .and_then(|item| Some((item, item.as_table()?)))
        .ok_or_else(|| located("1:1: a module manifest has a `[module]` table".into()))?;
    let field = |key: &str| {
        let item = fields.get(key);
        item.and_then(|v| Some((v.as_str()?, v.at))).ok_or_else(|| {
            let at = item.unwrap_or(module).at;
            located(Diagnostic::new(at, format!("`[module].{key}` takes a string")).to_string())
        })
    };
    let (name, _) = field("name")?;
    let (script, at) = field("script")?;
    let entry = luna_data::within(script).ok_or_else(|| {
        let why = format!("`script = {script:?}` names a file outside the module's directory");
        located(Diagnostic::new(at, why).to_string())
    })?;
    if is_typescript(&entry) {
        return Err(located(Diagnostic::new(at, typescript(&entry)).to_string()));
    }
    Ok((name.to_string(), entry))
}

fn project_file(dir: &Path) -> Option<PathBuf> {
    dir.ancestors()
        .map(|d| d.join("luna.project"))
        .find(|p| p.is_file())
}

fn project_tags(path: PathBuf) -> Result<Vec<String>, String> {
    let text = read_text(&path)?;
    let file = manifest_model(&text).map_err(|e| format!("{}:{e}", path.display()))?;
    let tags = file
        .as_table()
        .and_then(|t| t.get("project")?.as_table()?.get("tags"));
    let Some(tags) = tags else {
        return Ok(Vec::new());
    };
    luna_data::from_item(tags).map_err(|e| format!("{}:{}", path.display(), diagnostic_lines(e)))
}

fn platform_tags(web: bool, os: &str, release: bool) -> Vec<&str> {
    let mut tags = if web { vec!["web"] } else { vec!["native"] };
    if !web && ["linux", "macos", "windows"].contains(&os) {
        tags.push(os);
    }
    tags.push(if release { "release" } else { "debug" });
    tags
}

fn host_tags() -> Vec<&'static str> {
    platform_tags(
        cfg!(target_arch = "wasm32"),
        std::env::consts::OS,
        !cfg!(debug_assertions),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn build_writes_the_library_and_report_and_names_every_file_it_read() {
        let dir = std::env::temp_dir().join(format!("luna-js2rs-build-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("lib")).unwrap();
        let write = |p: &str, t: &str| std::fs::write(dir.join(p), t).unwrap();
        write(
            "luna.module",
            "[module]\nname = 't.build'\nversion = '0.1.0'\nscript = 'm.js'\n",
        );
        write(
            "m.js",
            "import { twice } from \"./lib/math\";\n\
             export function load() { const n = 1; twice(n); }\n",
        );
        write(
            "lib/math.js",
            "import { one } from \"../lib/./one.js\";\n\
             export function twice(x) { return [x].length + one; }\n",
        );
        write("lib/one.js", "export const one = 1;\n");
        let old = dir.join("module.toml");
        std::fs::copy(dir.join("luna.module"), &old).unwrap();
        let why = super::build_at(&old, None, &dir, None).unwrap_err();
        assert!(why.contains("luna.module"), "{why}");

        let lines = super::build_at(&dir.join("luna.module"), None, &dir, None).unwrap();
        // With no project above it, the directory a project file would be in is watched.
        let watched = format!("cargo:rerun-if-changed={}", dir.display());
        assert!(lines.contains(&watched), "{lines:?}");
        let read: Vec<&String> = lines
            .iter()
            .filter(|l| l.starts_with("cargo:rerun-if-changed=") && **l != watched)
            .collect();
        // The manifest and the files the module runs.
        assert_eq!(read.len(), 4, "{lines:?}");
        let warned: Vec<&String> = lines
            .iter()
            .filter(|l| l.starts_with("cargo:warning="))
            .collect();
        assert_eq!(warned.len(), 1, "{lines:?}");
        assert!(
            warned[0].contains("=lib/math.js:2:8 'twice' runs interpreted"),
            "{}",
            warned[0]
        );
        let rust = std::fs::read_to_string(dir.join("luna_compiled.rs")).unwrap();
        assert!(rust.contains("pub const COMPILED: luna_abi::Compiled"));
        // The library holds the fingerprint of the module as the host reads it: the same
        // files under the same paths.
        let host = || {
            let mut app = luna_app::App::new();
            app.add_module(luna_script::ScriptHost).unwrap();
            app
        };
        let loaded = luna_script::testing::module(host, &dir).unwrap();
        let mut paths: Vec<&str> = loaded.files.iter().map(|(p, _)| p.as_str()).collect();
        paths.sort();
        assert_eq!(paths, ["lib/math.js", "lib/one.js", "m.js"]);
        let files: Vec<(&str, &str)> = (loaded.files.iter())
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .collect();
        assert!(loaded.contracts.is_empty());
        let of = super::fingerprint(&loaded.name, &files, &[]);
        assert!(rust.contains(&format!("{of:016x}")), "no {of:016x}");
        assert!(dir.join("report.json").is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

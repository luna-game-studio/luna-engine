//! `luna-tsc`, the compiler of script modules' JavaScript to Rust. [`compile`] types every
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

use std::collections::{BTreeMap, HashMap};

use luna_js::syntax::Arena;
use luna_js::syntax::module::ModuleRecord;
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
    /// The descriptions of the API tables it provides, as the host describes them.
    pub provides: Vec<Value>,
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

/// A module typed: what the emitter writes Rust from, for another lowering of the same
/// functions.
pub struct Typed {
    /// The record shapes the functions' types name by index.
    pub shapes: Vec<ir::Shape>,
    /// The functions that typed completely, in the order of their ids.
    pub functions: Vec<ir::Function>,
    /// Per module function index an `E::Call` names, its index in `functions`.
    pub callees: HashMap<usize, usize>,
    /// The parameters each interpreted function compiled code calls is passed, in the order
    /// of their ids, which follow the functions'.
    pub scripts: Vec<Vec<ir::Param>>,
    /// How many module cells the module has.
    pub cells: usize,
    /// The library's description with ids from `ids` up: the module's fingerprint, keys,
    /// signatures, captures, fault sites and layouts.
    pub description: String,
    pub report: Report,
    /// One per function that runs interpreted.
    pub warnings: Vec<String>,
}

/// Types `module` as [`compile`] does, without writing Rust; the description numbers the
/// functions from `ids` up.
pub fn typed(module: &Module, ids: u32) -> Result<Typed, String> {
    checked(module, |cx, typed, m| {
        let description = emit::description(m, ids);
        let build = format!("{:016x}", emit::fnv(&description));
        let description = description.replace("\"build\":\"\"", &format!("\"build\":\"{build}\""));
        let (entries, warnings) = entries(cx, typed);
        let param = |p: &check::PTy| match p {
            check::PTy::Cx(_) => ir::Param::Cx,
            check::PTy::Val(t) => ir::Param::Value(String::new(), t.clone()),
        };
        Typed {
            shapes: cx.shapes.clone(),
            functions: typed.functions.iter().map(|(_, f)| f.clone()).collect(),
            callees: (typed.functions.iter().enumerate())
                .map(|(k, (f, _))| (*f, k))
                .collect(),
            scripts: (m.scripts.iter())
                .map(|(_, ps)| ps.iter().map(param).collect())
                .collect(),
            cells: m.cells.len(),
            description,
            report: Report {
                module: module.name.clone(),
                build,
                functions: entries,
            },
            warnings,
        }
    })
}

/// What sets the code this compiler emits: the hash of its own sources at its build. A library
/// built by any other compiler is stale.
pub const COMPILER: &str = env!("LUNA_TSC_SOURCES");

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
        front.extend(front::functions_of(path, &parsed.program));
        files.push(check::File::new(&arena, parsed, path, text)?);
    }
    // A module crate's own Rust part is built with its library: no fingerprint holds it.
    let own = rust::specifier(&module.name);
    let rust = module.contracts.iter().find(|c| c.module == own);
    let mut typed_against: Vec<Contract> = (module.contracts.iter())
        .filter(|c| c.module != own)
        .cloned()
        .collect();
    typed_against.sort_by(|a, b| a.module.cmp(&b.module));
    let mut cx = check::Ctx::new(files, &front, &module.contracts, &module.provides);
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
    parsed: &'a luna_js::syntax::Parsed<'a>,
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
/// script module whose manifest is `manifest` (a path from the crate's directory; its entry is
/// the `.js` file of the same stem), typed against the crate's Rust part as
/// [`rust::read`] reads it from `src/` and, when the environment names a directory of contract
/// files in `LUNA_CONTRACTS` (as `luna-module build` does) or else those of the project the
/// crate is in, the contract modules it imports:
/// writes `luna_compiled.rs` to `OUT_DIR` (`luna_module!(…, script = "<entry>")` includes it)
/// and `report.json` beside it, prints a `cargo:warning=` per fallback and
/// `cargo:rerun-if-changed=` for every file it read. The module's own declarations type it. A
/// component both parts declare with different layouts is an error (`CONFLICT`).
pub fn build(manifest: &str) -> Result<(), String> {
    use std::path::PathBuf;
    let var =
        |k: &str| std::env::var(k).map_err(|_| format!("`{k}` is not set: run from build.rs"));
    let root = PathBuf::from(var("CARGO_MANIFEST_DIR")?);
    let out = PathBuf::from(var("OUT_DIR")?);
    println!("cargo:rerun-if-env-changed=LUNA_CONTRACTS");
    let contracts = std::env::var_os("LUNA_CONTRACTS").map(PathBuf::from);
    let src = root.join("src");
    for line in build_at(&root.join(manifest), Some(&src), &out, contracts.as_deref())? {
        println!("{line}");
    }
    Ok(())
}

/// [`build`] of the manifest at `path` into `out`, with the Rust part whose sources are in
/// `src` if any, typed against the contract files in `contracts` (`<module>.json`) of the
/// modules its files import, or else those of the project the manifest is in: the lines for
/// cargo. Files `out` already holds as
/// they would be written are left as they are.
pub fn build_at(
    path: &std::path::Path,
    src: Option<&std::path::Path>,
    out: &std::path::Path,
    contracts: Option<&std::path::Path>,
) -> Result<Vec<String>, String> {
    let Sources {
        name,
        dir,
        text,
        files,
        imports,
    } = sources(path)?;
    let manifest = path.display().to_string();
    let read = |p: &std::path::Path| {
        std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))
    };
    let mut lines = vec![format!("cargo:rerun-if-changed={}", path.display())];
    for (file, _) in &files {
        lines.push(format!(
            "cargo:rerun-if-changed={}",
            dir.join(file).display()
        ));
    }
    let mut contracts = typed_against(&name, &dir, &imports, contracts, &mut lines)?;
    if let Some(src) = src {
        let part = rust::read(&name, src)?;
        for file in &part.files {
            lines.push(format!("cargo:rerun-if-changed={}", file.display()));
        }
        contracts.push(part.contract);
    }
    let mut provides = Vec::new();
    for api in provided(&text).map_err(|why| format!("{manifest}: {why}"))? {
        let file = dir.join("api").join(format!("{api}.luna"));
        let table = read(&file)?;
        let table = description(&table).map_err(|why| format!("{}: {why}", file.display()))?;
        lines.push(format!("cargo:rerun-if-changed={}", file.display()));
        provides.push(table);
    }
    let output = compile(&Module {
        name,
        files,
        contracts,
        provides,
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
    pub dir: std::path::PathBuf,
    /// The manifest's text.
    pub text: String,
    /// The entry and every file it reaches by relative imports, by path from `dir`.
    pub files: Vec<(String, String)>,
    /// The modules the files import by name (not `luna` or the module's own Rust part), sorted.
    pub imports: Vec<String>,
}

/// The entry file of the script module whose manifest is at `path`, relative to the manifest:
/// the manifest's `script`, which may not leave the manifest's directory, or the `.js` file of
/// the same stem beside it; as `luna.script` loads it.
pub fn entry(path: &std::path::Path) -> Result<String, String> {
    use luna_format::{Op, Value};
    let manifest = path.display();
    let text = std::fs::read_to_string(path).map_err(|e| format!("{manifest}: {e}"))?;
    let doc = luna_format::parse(&text).map_err(|e| format!("{manifest}: {e}"))?;
    let lines = doc
        .sections
        .first()
        .map(|s| s.lines.as_slice())
        .unwrap_or_default();
    let script = lines
        .iter()
        .find(|l| l.key == "script")
        .map(|l| match &l.op {
            Op::Set(Value::Str(s)) => Ok(s.clone()),
            _ => Err(format!("{manifest}: `script` takes a path in quotes")),
        });
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let Some(script) = script.transpose()? else {
        return Ok(format!("{stem}.js"));
    };
    luna_format::within(&script).ok_or_else(|| {
        format!(
            "{manifest}: `script = \"{script}\"` names a file outside the module's directory, \
             where its entry must be"
        )
    })
}

/// The sources of the script module whose manifest is at `path`: its [`entry`] and every file
/// it reaches by relative imports.
pub fn sources(path: &std::path::Path) -> Result<Sources, String> {
    use std::path::Path;
    let manifest = path.display().to_string();
    let root = Path::new("");
    let read = |p: &Path| std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
    let text = read(path)?;
    let name = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("[module ")?.split([' ', ']']).next())
        .ok_or_else(|| format!("{manifest}: no `[module <name>]` section"))?
        .to_string();
    let dir = path.parent().unwrap_or(root).to_path_buf();
    let entry = entry(path)?;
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
    let mut queue = vec![entry];
    while let Some(file) = queue.pop() {
        if files.iter().any(|(p, _)| *p == file) {
            continue;
        }
        let text = read(&dir.join(&file))?;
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
            // The path from the module's directory, without `.` and `..`.
            let mut parts: Vec<&str> = file.split('/').collect();
            parts.pop();
            for part in spec.split('/') {
                match part {
                    "." | "" => {}
                    ".." => {
                        let left = parts.pop();
                        left.ok_or_else(|| {
                            format!("{file}: `{spec}` leaves the module's directory")
                        })?;
                    }
                    part => parts.push(part),
                }
            }
            let base = parts.join("/");
            let found = [base.clone(), format!("{base}.js")]
                .into_iter()
                .find(|c| !c.ends_with(".ts") && dir.join(c).is_file());
            queue.extend(found);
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

/// The specifiers the module file `text`, at `path`, imports from, in source order.
fn requests(path: &str, text: &str) -> Result<Vec<String>, String> {
    let arena = Arena::new();
    let source = sema::source(path, text)?;
    let parsed = sema::parse(&arena, &source, path)?;
    let record = ModuleRecord::new(&arena, &mut luna_js::syntax::Unbounded, &parsed.program)
        .map_err(|_| format!("{path}: nests too deep to read"))?;
    let specs = record.requests.iter();
    Ok(specs
        .map(|r| String::from_utf16_lossy(r.specifier))
        .collect())
}

/// The contracts of `imports`, which module `name` in `dir` imports, from the contract files in
/// `contracts`, or else those of the project `dir` is in (the nearest `project.luna` at or above
/// it: a project nested in another uses its own). Adds the lines for cargo: a rerun when a file
/// read changes, or the project file or its contracts directory, or, with no project, `dir`,
/// where one would go. A project whose contract files are not written yet (a fresh clone) types
/// the module without them, with a warning.
fn typed_against(
    name: &str,
    dir: &std::path::Path,
    imports: &[String],
    contracts: Option<&std::path::Path>,
    lines: &mut Vec<String>,
) -> Result<Vec<Contract>, String> {
    let rerun = |p: &std::path::Path| format!("cargo:rerun-if-changed={}", p.display());
    let found;
    let contracts = match contracts {
        Some(c) => c,
        None => {
            let dir = std::path::absolute(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            let Some(project) = dir.ancestors().find(|d| d.join("project.luna").is_file()) else {
                lines.push(rerun(&dir));
                return Ok(Vec::new());
            };
            found = project.join(".luna-cache/contracts");
            lines.push(rerun(&project.join("project.luna")));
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
pub fn fingerprint_at(
    path: &std::path::Path,
    contracts: Option<&std::path::Path>,
) -> Result<u64, String> {
    let s = sources(path)?;
    let typed = typed_against(&s.name, &s.dir, &s.imports, contracts, &mut Vec::new())?;
    let files: Vec<(&str, &str)> = (s.files.iter())
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    Ok(fingerprint(&s.name, &files, &typed))
}

/// The API tables manifest `text` says the module provides (`provides.apis`), by name.
fn provided(text: &str) -> Result<Vec<String>, String> {
    let doc = luna_format::parse(text).map_err(|e| e.to_string())?;
    let module = doc.sections.iter().find(|s| s.kind == "module");
    let lines = module.into_iter().flat_map(|s| &s.lines);
    let Some(apis) = lines
        .filter(|l| l.key == "provides.apis")
        .find_map(|l| match &l.op {
            luna_format::Op::Set(v) => Some(v),
            _ => None,
        })
    else {
        return Ok(Vec::new());
    };
    let luna_format::Value::List(apis) = apis else {
        return Err("`provides.apis` is a list of `{name, minor}`".into());
    };
    let name = |api: &luna_format::Value| match api {
        luna_format::Value::Map(m) => {
            m.iter()
                .find(|(k, _)| k == "name")
                .and_then(|(_, v)| match v {
                    luna_format::Value::Word(n) | luna_format::Value::Str(n) => Some(n.clone()),
                    _ => None,
                })
        }
        _ => None,
    };
    (apis.iter())
        .map(|api| name(api).ok_or_else(|| "a table of `provides.apis` has no `name`".into()))
        .collect()
}

/// An API description file's `text` in the JSON form the host describes a table by: `{api:
/// {name, minor}, functions: [{name, since, thread, status, input, output}]}`.
fn description(text: &str) -> Result<Value, String> {
    use luna_format::Value as V;
    fn json(v: &V) -> Value {
        match v {
            V::Bool(b) => Value::Bool(*b),
            V::Int(i) => serde_json::json!(i),
            V::Float { value, .. } | V::Number { value, .. } => serde_json::json!(value),
            V::Word(s) | V::Str(s) | V::Text(s) | V::Local(s) => Value::String(s.clone()),
            V::Tuple(l) | V::List(l) => Value::Array(l.iter().map(json).collect()),
            V::Map(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), json(v))).collect()),
            _ => Value::Null,
        }
    }
    /// `section`'s name, attributes and `key = value` lines (dotted keys nest).
    fn object(section: &luna_format::Section) -> Value {
        let mut o = serde_json::json!({ "name": section.name });
        for (k, v) in &section.attrs {
            o[k] = json(v);
        }
        for line in &section.lines {
            let luna_format::Op::Set(v) = &line.op else {
                continue;
            };
            let mut at = &mut o;
            for key in line.key.split('.') {
                at = &mut at[key];
            }
            *at = json(v);
        }
        o
    }
    let doc = luna_format::parse(text).map_err(|e| e.to_string())?;
    let Some(api) = doc.sections.first().filter(|s| s.kind == "api") else {
        return Err("an API description starts with `[api <table> minor=<n>]`".into());
    };
    let functions = doc.sections.iter().filter(|s| s.kind == "function");
    Ok(serde_json::json!({
        "api": object(api),
        "functions": functions.map(object).collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn build_writes_the_library_and_report_and_names_every_file_it_read() {
        let dir = std::env::temp_dir().join(format!("luna-tsc-build-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("lib")).unwrap();
        let write = |p: &str, t: &str| std::fs::write(dir.join(p), t).unwrap();
        write("m.luna", "[module t.build]\nversion = \"0.1.0\"\n");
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
        let lines = super::build_at(&dir.join("m.luna"), None, &dir, None).unwrap();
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

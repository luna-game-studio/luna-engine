//! `luna-tsc`, the compiler of script modules' TypeScript to Rust. [`front`] names a module's
//! functions and fingerprints them; `luna.script` uses it at load to link the functions a
//! module library compiled. [`compile`] types every function it can type completely and writes
//! the module library's Rust; every other function runs interpreted, reported with its reason.

mod check;
pub mod decl;
mod emit;
pub mod front;
pub mod fuzz;
pub mod ir;
mod report;
pub mod testing;

use std::collections::{BTreeMap, HashMap};

use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_semantic::{Semantic, SemanticBuilder};
use oxc_span::SourceType;
use oxc_syntax::module_record::{ExportExportName, ExportLocalName};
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
/// and API table descriptions, as the host describes them.
#[derive(Clone, Debug, Default)]
pub struct Contract {
    pub module: String,
    pub components: Vec<(String, Value)>,
    pub channels: Vec<(String, Value)>,
    pub apis: Vec<(String, Value)>,
}

/// A compiled module.
pub struct Output {
    /// The module library's Rust: layouts, compiled functions, dispatch and description.
    pub rust: String,
    pub report: Report,
    /// One per function that runs interpreted, and one per annotation luna disagrees with.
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
    /// The library's description with ids from `ids` up: keys, fingerprints, signatures,
    /// captures, fault sites and layouts.
    pub description: String,
    pub report: Report,
    /// One per function that runs interpreted, and one per annotation luna disagrees with.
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
    let paths: Vec<&str> = module.files.iter().map(|(p, _)| p.as_str()).collect();
    let texts: Vec<(&str, &str)> = (module.files.iter())
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let front = front::functions(&texts, |base, name| check::resolve(&paths, base, name))?;
    let allocator = Allocator::default();
    let mut files = Vec::new();
    for (path, text) in &texts {
        let ty = if path.ends_with(".ts") {
            SourceType::ts()
        } else {
            SourceType::mjs()
        };
        let parsed = Parser::new(&allocator, text, ty.with_module(true)).parse();
        let mut exports = HashMap::new();
        for e in &parsed.module_record.local_export_entries {
            if let (ExportExportName::Name(n), ExportLocalName::Name(l)) =
                (&e.export_name, &e.local_name)
            {
                exports.insert(n.name.to_string(), l.name.to_string());
            }
        }
        let program = allocator.alloc(parsed.program);
        let semantic = SemanticBuilder::new()
            .with_build_nodes(true)
            .build(program)
            .semantic;
        refuse_eval(path, text, &semantic)?;
        files.push(check::File::new(path, text, semantic, exports));
    }
    let mut cx = check::Ctx::new(files, &front, &module.contracts, &module.provides);
    let typed = cx.check();
    let fingerprints: HashMap<String, u64> = front
        .iter()
        .map(|f| (f.key.clone(), f.fingerprint))
        .collect();
    let scripts = (typed.scripts.iter())
        .map(|(g, p)| (cx.funs[*g].key.clone(), p.clone()))
        .collect();
    let m = emit::Module {
        name: &module.name,
        shapes: &cx.shapes,
        functions: &typed.functions,
        scripts,
        sites: &typed.sites,
        fingerprints: &fingerprints,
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
fn refuse_eval(path: &str, text: &str, semantic: &Semantic) -> Result<(), String> {
    match front::code_from_string(semantic.nodes().program(), semantic.scoping()) {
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

/// Compiles, in a crate's `build.rs`, the TypeScript of the script module whose manifest is
/// `manifest` (a path from the crate's directory; its entry is the `.ts` or `.js` file of the
/// same stem): writes `luna_compiled.rs` to `OUT_DIR` (`include!` it and pass its `COMPILED`
/// to `luna_module!`) and `report.json` beside it, prints a `cargo:warning=` per fallback and
/// `cargo:rerun-if-changed=` for every file it read. The module's own declarations type it.
pub fn build(manifest: &str) -> Result<(), String> {
    use std::path::PathBuf;
    let var =
        |k: &str| std::env::var(k).map_err(|_| format!("`{k}` is not set: run from build.rs"));
    let root = PathBuf::from(var("CARGO_MANIFEST_DIR")?);
    let out = PathBuf::from(var("OUT_DIR")?);
    for line in build_at(&root.join(manifest), &out)? {
        println!("{line}");
    }
    Ok(())
}

/// [`build`] of the manifest at `path` into `out`: the lines for cargo.
fn build_at(path: &std::path::Path, out: &std::path::Path) -> Result<Vec<String>, String> {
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
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let entry = [".ts", ".js"]
        .map(|e| format!("{stem}{e}"))
        .into_iter()
        .find(|e| dir.join(e).is_file())
        .ok_or_else(|| format!("{manifest}: no `{stem}.ts` or `{stem}.js` beside it"))?;
    // The entry and every file it reaches by relative imports, in the order they are read.
    let mut files: Vec<(String, String)> = Vec::new();
    let mut queue = vec![entry];
    while let Some(file) = queue.pop() {
        if files.iter().any(|(p, _)| *p == file) {
            continue;
        }
        let text = read(&dir.join(&file))?;
        let allocator = Allocator::default();
        let ty = if file.ends_with(".ts") {
            SourceType::ts()
        } else {
            SourceType::mjs()
        };
        let parsed = Parser::new(&allocator, &text, ty.with_module(true)).parse();
        for spec in parsed.module_record.requested_modules.keys() {
            if !(spec.starts_with("./") || spec.starts_with("../")) {
                continue;
            }
            let base = Path::new(&file)
                .parent()
                .unwrap_or(Path::new(""))
                .join(spec.as_str());
            let base = base.to_string_lossy().replace('\\', "/");
            let ts = base.strip_suffix(".js").map(|b| format!("{b}.ts"));
            let found = [
                Some(base.clone()),
                Some(format!("{base}.ts")),
                Some(format!("{base}.js")),
                ts,
            ]
            .into_iter()
            .flatten()
            .find(|c| dir.join(c).is_file());
            queue.extend(found);
        }
        files.push((file, text));
    }
    let mut lines = vec![format!("cargo:rerun-if-changed={}", path.display())];
    for (file, _) in &files {
        lines.push(format!(
            "cargo:rerun-if-changed={}",
            dir.join(file).display()
        ));
    }
    let output = compile(&Module {
        name,
        files,
        contracts: Vec::new(),
        provides: Vec::new(),
    })?;
    lines.extend(output.warnings.iter().map(|w| format!("cargo:warning={w}")));
    std::fs::write(out.join("luna_compiled.rs"), &output.rust).map_err(|e| e.to_string())?;
    let report = serde_json::to_string_pretty(&output.report.json()).expect("JSON serializes");
    std::fs::write(out.join("report.json"), report).map_err(|e| e.to_string())?;
    Ok(lines)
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
            "m.ts",
            "import { twice } from \"./lib/math\";\nexport function load(): void { twice(1); }\n",
        );
        write(
            "lib/math.ts",
            "export function twice(x: number): number { return [x].length; }\n",
        );
        let lines = super::build_at(&dir.join("m.luna"), &dir).unwrap();
        let read: Vec<&String> = lines
            .iter()
            .filter(|l| l.starts_with("cargo:rerun-if-changed="))
            .collect();
        assert_eq!(read.len(), 3, "{lines:?}");
        let warned: Vec<&String> = lines
            .iter()
            .filter(|l| l.starts_with("cargo:warning="))
            .collect();
        assert_eq!(warned.len(), 1, "{lines:?}");
        assert!(
            warned[0].contains("lib/math.ts:1:8 'twice' runs interpreted"),
            "{}",
            warned[0]
        );
        let rust = std::fs::read_to_string(dir.join("luna_compiled.rs")).unwrap();
        assert!(rust.contains("pub const COMPILED: luna_abi::Compiled"));
        assert!(dir.join("report.json").is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

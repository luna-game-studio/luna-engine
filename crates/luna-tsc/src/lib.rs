//! `luna-tsc`, the compiler of script modules' TypeScript to Rust. [`front`] names a module's
//! functions and fingerprints them; `luna.script` uses it at load to link the functions a
//! module library compiled. [`compile`] types every function it can type completely and writes
//! the module library's Rust; every other function runs interpreted, reported with its reason.

mod check;
mod decl;
mod emit;
pub mod front;
mod ir;
mod report;
pub mod testing;

use std::collections::{BTreeMap, HashMap};

use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_ast::ast::{Argument, Expression};
use oxc_parser::Parser;
use oxc_semantic::{Semantic, SemanticBuilder};
use oxc_span::SourceType;
use oxc_syntax::module_record::{ExportExportName, ExportLocalName};
use serde_json::Value;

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

/// Compiles `module`. A file that does not parse, and `eval` of a string, `new Function` or
/// `Function`, are errors naming their position.
pub fn compile(module: &Module) -> Result<Output, String> {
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
    let emitted = emit::emit(&emit::Module {
        name: &module.name,
        shapes: &cx.shapes,
        functions: &typed.functions,
        scripts,
        sites: &typed.sites,
        fingerprints: &fingerprints,
    });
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
    let functions = typed
        .functions
        .iter()
        .map(|(_, f)| {
            let rust = emitted.functions.get(&f.key).cloned().unwrap_or_default();
            (f.key.clone(), (rust, f.locals.clone()))
        })
        .collect();
    Ok(Output {
        rust: emitted.rust,
        report: Report {
            module: module.name.clone(),
            build: emitted.build,
            functions: entries,
        },
        warnings,
        functions,
    })
}

/// Fails on `eval(…)`, `Function(…)` and `new Function(…)` of the globals: code built from a
/// string, which neither form can run as the other does.
fn refuse_eval(path: &str, text: &str, semantic: &Semantic) -> Result<(), String> {
    let scoping = semantic.scoping();
    let global = |e: &Expression, name: &str| match e {
        Expression::Identifier(id) => {
            id.name == name
                && id
                    .reference_id
                    .get()
                    .is_none_or(|r| scoping.get_reference(r).symbol_id().is_none())
        }
        _ => false,
    };
    for node in semantic.nodes().iter() {
        let (callee, start, args) = match node.kind() {
            AstKind::CallExpression(c) => (&c.callee, c.span.start, &c.arguments),
            AstKind::NewExpression(n) => (&n.callee, n.span.start, &n.arguments),
            _ => continue,
        };
        let what = if global(callee, "eval") && matches!(node.kind(), AstKind::CallExpression(_)) {
            "`eval` of a string"
        } else if global(callee, "Function") {
            "`Function`, which builds code from a string,"
        } else {
            continue;
        };
        let _ = args.iter().map(Argument::as_expression);
        let before = &text[..start as usize];
        let line = before.matches('\n').count() + 1;
        let col = before[before.rfind('\n').map_or(0, |i| i + 1)..]
            .chars()
            .count()
            + 1;
        return Err(format!(
            "{path}:{line}:{col}: {what} is not allowed in a script module"
        ));
    }
    Ok(())
}

//! A module crate of Rust and TypeScript, the parts as each other sees them. The Rust part, as
//! the TypeScript imports it from `"<module>/rust"`: the crate's `layout!` components and the
//! public functions of its `script` module, read with `syn`. The TypeScript part, as the Rust
//! calls it: the functions its entry file exports, typed by their annotations.

use std::path::{Path, PathBuf};
use syn::ext::IdentExt;

use oxc_ast::ast::{BindingPattern, Declaration, Statement, TSType, TSTypeAnnotation, TSTypeName};
use serde_json::{Value, json};
use syn::parse::{Parse, ParseStream};

use crate::Contract;
use crate::decl::{Kind, Layout};

/// The import specifier of module `module`'s Rust part.
pub fn specifier(module: &str) -> String {
    format!("{module}/rust")
}

/// A type that crosses between the parts.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RustTy {
    /// `f64`, `f32`, `i32` or `u32`: a number.
    Num(&'static str),
    Bool,
    Unit,
    /// A `layout!` struct, by its export name, at its Rust path.
    Layout {
        name: String,
        rust: String,
    },
}

impl RustTy {
    pub(crate) fn json(&self) -> Value {
        match self {
            RustTy::Num(t) => json!(t),
            RustTy::Bool => json!("bool"),
            RustTy::Unit => json!("void"),
            RustTy::Layout { name, rust } => json!({ "layout": name, "rust": rust }),
        }
    }

    fn from_json(v: &Value) -> Option<RustTy> {
        Some(match v.as_str() {
            Some("f64") => RustTy::Num("f64"),
            Some("f32") => RustTy::Num("f32"),
            Some("i32") => RustTy::Num("i32"),
            Some("u32") => RustTy::Num("u32"),
            Some("bool") => RustTy::Bool,
            Some("void") => RustTy::Unit,
            Some(_) => return None,
            None => RustTy::Layout {
                name: v["layout"].as_str()?.into(),
                rust: v["rust"].as_str()?.into(),
            },
        })
    }
}

/// A public function of the Rust part's `script` module.
#[derive(Clone, Debug)]
pub(crate) struct RustFn {
    pub(crate) name: String,
    /// Takes the call's `luna_abi::Host` first.
    pub(crate) host: bool,
    pub(crate) params: Vec<(String, RustTy)>,
    pub(crate) result: RustTy,
    /// Returns `Result<_, i32>`: an `Err` is a status the TypeScript side throws.
    pub(crate) fallible: bool,
}

impl RustFn {
    pub(crate) fn from_json(name: &str, v: &Value) -> Option<RustFn> {
        let params = v["params"]
            .as_array()?
            .iter()
            .map(|p| Some((p[0].as_str()?.to_string(), RustTy::from_json(&p[1])?)));
        Some(RustFn {
            name: name.into(),
            host: v["host"].as_bool()?,
            params: params.collect::<Option<_>>()?,
            result: RustTy::from_json(&v["result"])?,
            fallible: v["fallible"].as_bool()?,
        })
    }
}

/// The Rust part of a crate read from its sources: its contract module and the files read.
pub struct Part {
    pub contract: Contract,
    pub files: Vec<PathBuf>,
}

/// `layout! { … pub struct Name = "component" { field: type, … } }`.
struct LayoutDef {
    name: syn::Ident,
    component: syn::LitStr,
    fields: Vec<(syn::Ident, syn::Type)>,
}

impl Parse for LayoutDef {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        input.call(syn::Attribute::parse_outer)?;
        input.parse::<syn::Visibility>()?;
        input.parse::<syn::Token![struct]>()?;
        let name = input.parse()?;
        input.parse::<syn::Token![=]>()?;
        let component = input.parse()?;
        let body;
        syn::braced!(body in input);
        let mut fields = Vec::new();
        while !body.is_empty() {
            body.call(syn::Attribute::parse_outer)?;
            let field = body.parse()?;
            body.parse::<syn::Token![:]>()?;
            fields.push((field, body.parse()?));
            if body.is_empty() {
                break;
            }
            body.parse::<syn::Token![,]>()?;
        }
        Ok(LayoutDef {
            name,
            component,
            fields,
        })
    }
}

/// The single identifier `ty` is, if it is one.
fn single(ty: &syn::Type) -> Option<String> {
    match ty {
        syn::Type::Path(p) if p.qself.is_none() => {
            let last = p.path.segments.last()?;
            last.arguments.is_empty().then(|| last.ident.to_string())
        }
        _ => None,
    }
}

/// The `.rs` files below `dir`, sorted.
fn sources(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            sources(&p, out)?;
        } else if p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
    Ok(())
}

/// The Rust path of the module file `file` of the crate whose sources are in `src`.
fn module_path(src: &Path, file: &Path) -> String {
    let rel = file.strip_prefix(src).unwrap_or(file).with_extension("");
    let mut parts = vec!["crate".to_string()];
    for c in rel.components() {
        let c = c.as_os_str().to_string_lossy().into_owned();
        if c != "lib" && c != "main" && c != "mod" {
            parts.push(c);
        }
    }
    parts.join("::")
}

/// The doc comment of `attrs`, its lines joined.
fn doc(attrs: &[syn::Attribute]) -> String {
    let lines = attrs.iter().filter_map(|a| match &a.meta {
        syn::Meta::NameValue(nv) if nv.path.is_ident("doc") => match &nv.value {
            syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(s),
                ..
            }) => Some(s.value().trim().to_string()),
            _ => None,
        },
        _ => None,
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// The reserved words of JavaScript: no name of a binding.
pub const RESERVED: &[&str] = &[
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

/// Whether an item with `attrs` is in this build: `#[cfg(feature = "…")]` and
/// `#[cfg(not(feature = "…"))]` are read against the features cargo gives the build script
/// (`CARGO_FEATURE_*`); an item under any other `cfg` is read as in the build.
fn enabled(attrs: &[syn::Attribute]) -> bool {
    fn holds(meta: &syn::Meta) -> bool {
        match meta {
            syn::Meta::NameValue(nv) if nv.path.is_ident("feature") => match &nv.value {
                syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(s),
                    ..
                }) => {
                    let var = s.value().to_uppercase().replace('-', "_");
                    std::env::var_os(format!("CARGO_FEATURE_{var}")).is_some()
                }
                _ => true,
            },
            syn::Meta::List(l) if l.path.is_ident("not") => {
                l.parse_args::<syn::Meta>().map_or(true, |m| !holds(&m))
            }
            _ => true,
        }
    }
    let cfgs = attrs.iter().filter(|a| a.path().is_ident("cfg"));
    cfgs.filter_map(|a| a.parse_args::<syn::Meta>().ok())
        .all(|m| holds(&m))
}

/// Reads the Rust part of module `module` from the crate sources in `src`: every `layout!` of
/// every file, and the public functions of `script.rs` (or `script/mod.rs`). A layout with a
/// field that is no scalar, or a public function with a parameter or result that does not
/// cross, is an error naming it.
pub fn read(module: &str, src: &Path) -> Result<Part, String> {
    let mut files = Vec::new();
    sources(src, &mut files)?;
    let mut components = Vec::new();
    let mut layouts: Vec<(String, String)> = Vec::new();
    let mut parsed = Vec::new();
    for path in &files {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let file = syn::parse_file(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let at = path.display();
        for item in &file.items {
            let syn::Item::Macro(m) = item else { continue };
            if !enabled(&m.attrs) {
                continue;
            }
            if m.mac
                .path
                .segments
                .last()
                .is_none_or(|s| s.ident != "layout")
            {
                continue;
            }
            let def: LayoutDef = m
                .mac
                .parse_body()
                .map_err(|e| format!("{at}: layout!: {e}"))?;
            let name = def.name.to_string();
            let mut fields = Vec::new();
            for (field, ty) in &def.fields {
                let kind = single(ty).as_deref().and_then(Kind::parse);
                let kind = kind.filter(|k| !matches!(k, Kind::Bool | Kind::Entity));
                let Some(kind) = kind else {
                    return Err(format!(
                        "{at}: layout! `{name}`: field `{field}` is not a number type \
                         (u8, i8, u16, i16, u32, i32, u64, i64, f32, f64)"
                    ));
                };
                fields.push((field.to_string(), kind, 1));
            }
            let layout = Layout::literal(&def.component.value(), &fields, None);
            let rust = format!("{}::{name}", module_path(src, path));
            let mut desc = layout.json();
            desc["flags"] = json!([]);
            desc["rust"] = json!(rust);
            components.push((name.clone(), desc));
            layouts.push((name, rust));
        }
        parsed.push((path, file));
    }
    let script = [src.join("script.rs"), src.join("script/mod.rs")];
    let mut functions = Vec::new();
    for (path, file) in &parsed {
        if !script.contains(path) {
            continue;
        }
        for item in &file.items {
            let syn::Item::Fn(f) = item else { continue };
            if !matches!(f.vis, syn::Visibility::Public(_)) || !enabled(&f.attrs) {
                continue;
            }
            let name = f.sig.ident.unraw().to_string();
            let at = format!("{}: `{name}`", path.display());
            if RESERVED.contains(&name.as_str()) {
                return Err(format!(
                    "{at} is named by a reserved word of JavaScript, which TypeScript cannot \
                     import: rename it"
                ));
            }
            let crossing = |ty: &syn::Type| -> Option<RustTy> {
                let t = single(ty)?;
                Some(match t.as_str() {
                    "f64" => RustTy::Num("f64"),
                    "f32" => RustTy::Num("f32"),
                    "i32" => RustTy::Num("i32"),
                    "u32" => RustTy::Num("u32"),
                    "bool" => RustTy::Bool,
                    other => {
                        let (n, rust) = layouts.iter().find(|(n, _)| n == other)?;
                        RustTy::Layout {
                            name: n.clone(),
                            rust: rust.clone(),
                        }
                    }
                })
            };
            let mut host = false;
            let mut params = Vec::new();
            for (k, input) in f.sig.inputs.iter().enumerate() {
                let syn::FnArg::Typed(p) = input else {
                    return Err(format!("{at} takes `self`"));
                };
                let pname = match &*p.pat {
                    syn::Pat::Ident(i) => i.ident.unraw().to_string(),
                    _ => format!("arg{k}"),
                };
                if k == 0 && single(&p.ty).as_deref() == Some("Host") {
                    host = true;
                    continue;
                }
                let ty = crossing(&p.ty).ok_or_else(|| {
                    format!(
                        "{at}: parameter `{pname}` does not cross to TypeScript (f64, f32, \
                         i32, u32, bool, a layout! struct, and a first luna_abi::Host)"
                    )
                })?;
                params.push(json!([pname, ty.json()]));
            }
            let (result, fallible) = match &f.sig.output {
                syn::ReturnType::Default => (Some(RustTy::Unit), false),
                syn::ReturnType::Type(_, ty) => match &**ty {
                    syn::Type::Tuple(t) if t.elems.is_empty() => (Some(RustTy::Unit), false),
                    syn::Type::Path(p)
                        if p.path.segments.last().is_some_and(|s| s.ident == "Result") =>
                    {
                        let args = match &p.path.segments.last().map(|s| &s.arguments) {
                            Some(syn::PathArguments::AngleBracketed(a)) => a.args.iter().collect(),
                            _ => Vec::new(),
                        };
                        let types: Vec<&syn::Type> = args
                            .iter()
                            .filter_map(|a| match a {
                                syn::GenericArgument::Type(t) => Some(t),
                                _ => None,
                            })
                            .collect();
                        match types.as_slice() {
                            [ok, err] if single(err).as_deref() == Some("i32") => {
                                let ok = match ok {
                                    syn::Type::Tuple(t) if t.elems.is_empty() => Some(RustTy::Unit),
                                    t => crossing(t),
                                };
                                (ok, true)
                            }
                            _ => (None, true),
                        }
                    }
                    t => (crossing(t), false),
                },
            };
            let result = result
                .filter(|r| !matches!(r, RustTy::Layout { .. }))
                .ok_or_else(|| {
                    format!(
                        "{at}: its result does not cross to TypeScript (f64, f32, i32, u32, \
                         bool or nothing, or `Result` of one with an `i32` status)"
                    )
                })?;
            functions.push((
                name,
                json!({
                    "doc": doc(&f.attrs), "host": host, "params": params,
                    "result": result.json(), "fallible": fallible,
                }),
            ));
        }
    }
    Ok(Part {
        contract: Contract {
            module: specifier(module),
            components,
            functions,
            ..Contract::default()
        },
        files,
    })
}

/// Fails with `CONFLICT` when a component the Rust part `rust` declares is declared with
/// another layout by the TypeScript part, whose layouts are `ts`.
pub(crate) fn conflicts(rust: &Contract, ts: &[Layout]) -> Result<(), String> {
    for (_, desc) in &rust.components {
        let Some(ours) = Layout::from_json(desc) else {
            continue;
        };
        if let Some(theirs) = ts.iter().find(|l| l.name == ours.name)
            && theirs.json() != ours.json()
        {
            return Err(format!(
                "CONFLICT: component `{}` is declared by the Rust part ({}) and by the \
                 TypeScript part ({}) with different layouts",
                ours.name,
                ours.json(),
                theirs.json()
            ));
        }
    }
    Ok(())
}

/// A function the entry file exports, as the Rust part calls it.
#[derive(Clone, Debug)]
pub(crate) struct Export {
    pub(crate) name: String,
    /// Its parameters' names and types, `n`, `e` or `b`.
    pub(crate) params: Vec<(String, char)>,
    /// `n`, `e`, `b` or `v`.
    pub(crate) result: char,
}

/// The type an annotation gives a value crossing to Rust: `n` (number), `e` (`Entity`), `b`
/// (boolean), `v` (void, for a result).
fn letter(a: Option<&TSTypeAnnotation>) -> Option<char> {
    Some(match &a?.type_annotation {
        TSType::TSNumberKeyword(_) => 'n',
        TSType::TSBooleanKeyword(_) => 'b',
        TSType::TSVoidKeyword(_) => 'v',
        TSType::TSTypeReference(r) => match &r.type_name {
            TSTypeName::IdentifierReference(id) if id.name == "Entity" => 'e',
            _ => return None,
        },
        _ => return None,
    })
}

/// The functions `program`, a module's entry file, exports by declaration other than `load`
/// and `unload`, whose parameters and result are annotated with types that cross to Rust;
/// the rest are warnings.
pub(crate) fn exports(program: &oxc_ast::ast::Program, path: &str) -> (Vec<Export>, Vec<String>) {
    let (mut out, mut warnings) = (Vec::new(), Vec::new());
    for s in &program.body {
        let Statement::ExportDeclaration(d) = s else {
            continue;
        };
        let Declaration::FunctionDeclaration(f) = &d.declaration else {
            continue;
        };
        let Some(id) = &f.id else { continue };
        let name = id.name.to_string();
        if name == "load" || name == "unload" || f.r#async || f.generator {
            continue;
        }
        let params = f.params.items.iter().map(|p| match &p.pattern {
            BindingPattern::BindingIdentifier(b) => {
                Some((b.name.to_string(), letter(p.type_annotation.as_deref())?))
            }
            _ => None,
        });
        let params: Option<Vec<(String, char)>> = params.collect();
        let result = letter(f.return_type.as_deref());
        match (params, result) {
            (Some(params), Some(result))
                if f.params.rest.is_none() && params.iter().all(|(_, c)| *c != 'v') =>
            {
                out.push(Export {
                    name,
                    params,
                    result,
                })
            }
            _ => warnings.push(format!(
                "{path}: `{name}` has no Rust symbol: annotate its parameters and result with \
                 number, boolean or Entity (void for no result)"
            )),
        }
    }
    (out, warnings)
}

/// The Rust functions `contracts` give, in the order the checker and the emitter number them.
pub(crate) fn functions(contracts: &[Contract]) -> Vec<(String, RustFn)> {
    let all = contracts.iter().flat_map(|c| {
        let of = c.functions.iter();
        of.filter_map(|(n, v)| Some((c.module.clone(), RustFn::from_json(n, v)?)))
    });
    all.collect()
}

/// The contract module of `module`'s Rust part as a library's description holds it (its
/// `rust`): what the typed tier types the script part against.
pub fn from_description(module: &str, rust: &Value) -> Contract {
    let list = |k: &str| rust[k].as_array().cloned().unwrap_or_default();
    let components = list("components").into_iter().map(|d| {
        let path = d["rust"].as_str().unwrap_or_default();
        (path.rsplit("::").next().unwrap_or(path).to_string(), d)
    });
    let functions = list("functions").into_iter().map(|f| {
        let name = f["name"].as_str().unwrap_or_default().to_string();
        (name, f)
    });
    Contract {
        module: specifier(module),
        components: components.collect(),
        functions: functions.collect(),
        ..Contract::default()
    }
}

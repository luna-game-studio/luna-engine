//! A module crate of Rust and JavaScript, the parts as each other sees them. The Rust part, as
//! the script imports it from `"<module>/rust"`: the crate's `layout!` components and the
//! public functions of its `script` module, read with `syn`. The script part, as the Rust calls
//! it: the functions of its entry file that the `script` module declares with
//! `luna_abi::script_exports!`.

use std::path::{Path, PathBuf};
use syn::ext::IdentExt;

use luna_js::syntax::ast::{BindingPattern, Declaration, Program, Statement};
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
    /// Returns `Result<_, i32>`: an `Err` is a status the script throws.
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
    /// The struct's attributes inside the macro.
    attrs: Vec<syn::Attribute>,
    name: syn::Ident,
    component: syn::LitStr,
    /// Each field with its attributes.
    fields: Vec<(syn::Ident, syn::Type, Vec<syn::Attribute>)>,
}

impl Parse for LayoutDef {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let attrs = input.call(syn::Attribute::parse_outer)?;
        input.parse::<syn::Visibility>()?;
        input.parse::<syn::Token![struct]>()?;
        let name = input.parse()?;
        input.parse::<syn::Token![=]>()?;
        let component = input.parse()?;
        let body;
        syn::braced!(body in input);
        let mut fields = Vec::new();
        while !body.is_empty() {
            let attrs = body.call(syn::Attribute::parse_outer)?;
            let field = body.parse()?;
            body.parse::<syn::Token![:]>()?;
            fields.push((field, body.parse()?, attrs));
            if body.is_empty() {
                break;
            }
            body.parse::<syn::Token![,]>()?;
        }
        Ok(LayoutDef {
            attrs,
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

/// The `cfg` names whose `CARGO_CFG_*` cargo leaves unset when they do not hold.
const CFG_NAMES: &[&str] = &[
    "debug_assertions",
    "overflow_checks",
    "panic",
    "relocation_model",
    "target_abi",
    "target_arch",
    "target_endian",
    "target_env",
    "target_family",
    "target_feature",
    "target_has_atomic",
    "target_os",
    "target_pointer_width",
    "target_thread_local",
    "target_vendor",
    "ub_checks",
    "unix",
    "windows",
];

/// Whether condition `meta` holds in this build, read as the build script reads it: features
/// from `CARGO_FEATURE_*`, everything else from `CARGO_CFG_*` (by `var`). A name cargo does
/// not give the build script (`test`, `doc`, a `--cfg` flag the build does not pass) is an
/// error naming it.
fn holds(meta: &syn::Meta, var: &dyn Fn(&str) -> Option<String>) -> Result<bool, String> {
    let path = |p: &syn::Path| {
        let names: Vec<String> = p.segments.iter().map(|s| s.ident.to_string()).collect();
        names.join("::")
    };
    let shown = || format!("`{}` is no condition", path(meta.path()));
    let name = |p: &syn::Path| p.get_ident().map(|i| i.to_string()).ok_or_else(shown);
    let read = |name: &str, value: Option<&str>| -> Result<bool, String> {
        if name == "feature" {
            let value = value.ok_or_else(shown)?;
            let feature = value.to_uppercase().replace('-', "_");
            return Ok(var(&format!("CARGO_FEATURE_{feature}")).is_some());
        }
        match var(&format!("CARGO_CFG_{}", name.to_uppercase())) {
            Some(set) => Ok(value.is_none_or(|v| set.split(',').any(|s| s == v))),
            None if CFG_NAMES.contains(&name) => Ok(false),
            None => Err(format!(
                "`{name}` is a condition the build script cannot read (it reads features and \
                 the target's `CARGO_CFG_*`)"
            )),
        }
    };
    match meta {
        syn::Meta::Path(p) => read(&name(p)?, None),
        syn::Meta::NameValue(nv) => match &nv.value {
            syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(s),
                ..
            }) => read(&name(&nv.path)?, Some(&s.value())),
            _ => Err(shown()),
        },
        syn::Meta::List(l) => {
            let all = l
                .parse_args_with(
                    syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
                )
                .map_err(|e| format!("{}: {e}", shown()))?;
            let mut each = all.iter().map(|m| holds(m, var));
            match name(&l.path)?.as_str() {
                "all" => each.try_fold(true, |a, h| Ok(a && h?)),
                "any" => each.try_fold(false, |a, h| Ok(a || h?)),
                "not" if all.len() == 1 => Ok(!holds(&all[0], var)?),
                _ => Err(shown()),
            }
        }
    }
}

/// Whether the item `at` with `attrs` is in this build: every `#[cfg]` holds, as do those of
/// a `#[cfg_attr]` whose condition holds; see [`holds`].
fn enabled(
    attrs: &[syn::Attribute],
    at: &str,
    var: &dyn Fn(&str) -> Option<String>,
) -> Result<bool, String> {
    fn of(meta: &syn::Meta, var: &dyn Fn(&str) -> Option<String>) -> Result<bool, String> {
        let syn::Meta::List(l) = meta else {
            return Ok(true);
        };
        let args = || {
            l.parse_args_with(
                syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
            )
            .map_err(|e| e.to_string())
        };
        if l.path.is_ident("cfg") {
            let args = args()?;
            return match args.len() {
                1 => holds(&args[0], var),
                _ => Err("`cfg` takes one condition".into()),
            };
        }
        if l.path.is_ident("cfg_attr") {
            let mut args = args()?.into_iter();
            let Some(cond) = args.next() else {
                return Err("`cfg_attr` takes a condition".into());
            };
            if !holds(&cond, var)? {
                return Ok(true);
            }
            for a in args {
                if !of(&a, var)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
    for a in attrs {
        if !of(&a.meta, var).map_err(|why| format!("{at}: {why}"))? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `attrs` hold a condition: `#[cfg]` or `#[cfg_attr]`.
fn conditional(attrs: &[syn::Attribute]) -> bool {
    attrs
        .iter()
        .any(|a| a.path().is_ident("cfg") || a.path().is_ident("cfg_attr"))
}

/// Reads the Rust part of module `module` from the crate sources in `src`: every `layout!` of
/// every file, and the public functions of `script.rs` (or `script/mod.rs`). A layout with a
/// field that is no scalar, or a public function with a parameter or result that does not
/// cross, is an error naming it. Items under `#[cfg]` are read as the build script reads
/// the build's conditions: see [`holds`].
pub fn read(module: &str, src: &Path) -> Result<Part, String> {
    read_with(module, src, &|k| std::env::var(k).ok())
}

/// [`read`] with the build script's environment variables from `var`.
fn read_with(
    module: &str,
    src: &Path,
    var: &dyn Fn(&str) -> Option<String>,
) -> Result<Part, String> {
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
            if !enabled(&m.attrs, &format!("{at}: layout! `{name}`"), var)? {
                continue;
            }
            let under = |what: String| {
                format!(
                    "{at}: layout! `{name}`: {what} is under a condition, which `layout!` does \
                     not take inside it: put the whole `layout!` under `#[cfg]`"
                )
            };
            if conditional(&def.attrs) {
                return Err(under("its struct".into()));
            }
            let mut fields = Vec::new();
            for (field, ty, attrs) in &def.fields {
                if conditional(attrs) {
                    return Err(under(format!("field `{field}`")));
                }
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
    let mut exports = Vec::new();
    for (path, file) in &parsed {
        if !script.contains(path) {
            continue;
        }
        for item in &file.items {
            if let syn::Item::Macro(m) = item
                && m.mac
                    .path
                    .segments
                    .last()
                    .is_some_and(|s| s.ident == "script_exports")
            {
                let at = path.display().to_string();
                if enabled(&m.attrs, &format!("{at}: script_exports!"), var)? {
                    exports.extend(declared(m, &at)?);
                }
                continue;
            }
            let syn::Item::Fn(f) = item else { continue };
            if !matches!(f.vis, syn::Visibility::Public(_)) {
                continue;
            }
            let name = f.sig.ident.unraw().to_string();
            let at = format!("{}: `{name}`", path.display());
            if !enabled(&f.attrs, &at, var)? {
                continue;
            }
            if RESERVED.contains(&name.as_str()) {
                return Err(format!(
                    "{at} is named by a reserved word of JavaScript, which a script cannot \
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
                        "{at}: parameter `{pname}` does not cross to the script (f64, f32, \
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
                        "{at}: its result does not cross to the script (f64, f32, i32, u32, \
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
            exports,
            ..Contract::default()
        },
        files,
    })
}

/// Fails with `CONFLICT` when a component the Rust part `rust` declares is declared with
/// another layout by the script part, whose layouts are `ts`.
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
                 script part ({}) with different layouts",
                ours.name,
                ours.json(),
                theirs.json()
            ));
        }
    }
    Ok(())
}

/// A function of the entry file the Rust part calls, as `script_exports!` declares it.
#[derive(Clone, Debug, PartialEq)]
pub struct Export {
    pub name: String,
    /// Its parameters' names and types: `n` (`f64`), `e` (`Entity`) or `b` (`bool`).
    pub params: Vec<(String, char)>,
    /// `n`, `e`, `b`, or `v` for `()`.
    pub result: char,
    /// Its doc comment.
    pub doc: String,
}

impl Export {
    pub(crate) fn json(&self) -> Value {
        let params: Vec<Value> = (self.params.iter())
            .map(|(n, c)| json!([n, c.to_string()]))
            .collect();
        json!({
            "name": self.name, "params": params, "result": self.result.to_string(),
            "doc": self.doc,
        })
    }

    pub(crate) fn from_json(v: &Value) -> Option<Export> {
        let letter = |v: &Value| v.as_str()?.chars().next();
        let params = v["params"].as_array()?.iter();
        let params = params.map(|p| Some((p[0].as_str()?.to_string(), letter(&p[1])?)));
        Some(Export {
            name: v["name"].as_str()?.into(),
            params: params.collect::<Option<_>>()?,
            result: letter(&v["result"])?,
            doc: v["doc"].as_str().unwrap_or_default().into(),
        })
    }
}

/// `luna_abi::script_exports! { fn name(param: type, …) -> type; … }`.
struct Declared(Vec<syn::ForeignItemFn>);

impl Parse for Declared {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let mut out = Vec::new();
        while !input.is_empty() {
            out.push(input.parse()?);
        }
        Ok(Declared(out))
    }
}

/// The letter of a type crossing from the script part: `n` (`f64`), `b` (`bool`), `e`
/// (`Entity` or `luna_script_rt::Entity`), `v` (`()`, for a result).
fn crossing_letter(ty: &syn::Type) -> Option<char> {
    let syn::Type::Path(p) = ty else {
        return matches!(ty, syn::Type::Tuple(t) if t.elems.is_empty()).then_some('v');
    };
    let names: Vec<String> = (p.path.segments.iter())
        .map(|s| s.arguments.is_empty().then(|| s.ident.to_string()))
        .collect::<Option<_>>()?;
    if p.qself.is_some() {
        return None;
    }
    Some(match names.join("::").as_str() {
        "f64" => 'n',
        "bool" => 'b',
        "Entity" | "luna_script_rt::Entity" => 'e',
        _ => return None,
    })
}

/// The exports `m`, a `script_exports!` of the file at `at`, declares.
fn declared(m: &syn::ItemMacro, at: &str) -> Result<Vec<Export>, String> {
    let Declared(fns) = m
        .mac
        .parse_body()
        .map_err(|e| format!("{at}: script_exports!: {e}"))?;
    let mut out = Vec::new();
    for f in fns {
        let name = f.sig.ident.unraw().to_string();
        let at = format!("{at}: script_exports! `{name}`");
        let crosses = "does not cross from the script (f64, bool, luna_script_rt::Entity, \
                       and () for a result)";
        let mut params = Vec::new();
        for (k, input) in f.sig.inputs.iter().enumerate() {
            let syn::FnArg::Typed(p) = input else {
                return Err(format!("{at} takes `self`"));
            };
            let pname = match &*p.pat {
                syn::Pat::Ident(i) => i.ident.unraw().to_string(),
                _ => format!("arg{k}"),
            };
            match crossing_letter(&p.ty) {
                Some(c) if c != 'v' => params.push((pname, c)),
                _ => return Err(format!("{at}: parameter `{pname}` {crosses}")),
            }
        }
        let result = match &f.sig.output {
            syn::ReturnType::Default => 'v',
            syn::ReturnType::Type(_, ty) => {
                crossing_letter(ty).ok_or_else(|| format!("{at}: its result {crosses}"))?
            }
        };
        out.push(Export {
            name,
            params,
            result,
            doc: doc(&f.attrs),
        });
    }
    Ok(out)
}

/// The declared `exports` held against `program`, the entry file at `path`: each one must be
/// a function the file exports by declaration, with as many parameters. A declaration the file
/// does not meet is an error naming both.
pub(crate) fn exported(exports: &[Export], program: &Program, path: &str) -> Result<(), String> {
    for e in exports {
        let found = program.body.iter().find_map(|s| match s {
            Statement::ExportDeclaration(d) => match &d.declaration {
                Declaration::FunctionDeclaration(f)
                    if f.id.as_ref().is_some_and(|id| id.name == e.name) =>
                {
                    Some(f)
                }
                _ => None,
            },
            _ => None,
        });
        let declared = format!(
            "`{}`, which the Rust part declares with script_exports!",
            e.name
        );
        let Some(f) = found.filter(|f| !f.r#async && !f.generator) else {
            return Err(format!(
                "{declared}, is no function {path} exports by declaration \
                 (`export function {}(…)`)",
                e.name
            ));
        };
        let simple = (f.params.items.iter())
            .all(|p| matches!(p.pattern, BindingPattern::BindingIdentifier(_)));
        if f.params.items.len() != e.params.len() || f.params.rest.is_some() || !simple {
            return Err(format!(
                "{declared} with {} parameters, takes {} in {path}",
                e.params.len(),
                f.params.items.len()
            ));
        }
    }
    Ok(())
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
    let exports = list("exports")
        .iter()
        .filter_map(Export::from_json)
        .collect();
    Contract {
        module: specifier(module),
        components: components.collect(),
        functions: functions.collect(),
        exports,
        ..Contract::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads the Rust part of `script.rs` and `lib.rs` as a build script whose cargo sets
    /// `vars` reads it.
    fn read_as(script: &str, lib: &str, vars: &[(&str, &str)]) -> Result<Part, String> {
        let dir = std::env::temp_dir().join(format!(
            "luna-tsc-cfg-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("script.rs"), script).unwrap();
        std::fs::write(dir.join("lib.rs"), lib).unwrap();
        let var = |k: &str| (vars.iter().find(|(n, _)| *n == k)).map(|(_, v)| v.to_string());
        let part = read_with("t.cfg", &dir, &var);
        std::fs::remove_dir_all(&dir).unwrap();
        part
    }

    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    const NATIVE: &[(&str, &str)] = &[
        ("CARGO_CFG_TARGET_ARCH", "x86_64"),
        ("CARGO_CFG_TARGET_OS", "linux"),
        ("CARGO_CFG_TARGET_FAMILY", "unix"),
        ("CARGO_CFG_UNIX", ""),
        ("CARGO_CFG_TARGET_FEATURE", "fxsr,sse,sse2"),
        ("CARGO_FEATURE_FAST", "1"),
    ];
    const WEB: &[(&str, &str)] = &[
        ("CARGO_CFG_TARGET_ARCH", "wasm32"),
        ("CARGO_CFG_TARGET_OS", "unknown"),
        ("CARGO_CFG_TARGET_FAMILY", "wasm"),
    ];

    const TARGETS: &str = "
        #[cfg(not(target_arch = \"wasm32\"))]
        pub fn native_only(x: f64) -> f64 { x }
        #[cfg(target_arch = \"wasm32\")]
        pub fn web_only(x: f64) -> f64 { x }
        #[cfg(all(unix, any(feature = \"fast\", target_feature = \"sse2\")))]
        pub fn fast_unix(x: f64) -> f64 { x }
        #[cfg_attr(not(unix), cfg(feature = \"never\"))]
        pub fn not_on_the_web_without_never(x: f64) -> f64 { x }
        #[cfg_attr(unix, inline)]
        pub fn everywhere(x: f64) -> f64 { x }
    ";

    fn names(part: &Part) -> Vec<&str> {
        part.contract
            .functions
            .iter()
            .map(|(n, _)| n.as_str())
            .collect()
    }

    #[test]
    fn conditions_are_read_from_the_target_and_features_cargo_gives_the_build_script() {
        let native = read_as(TARGETS, "", NATIVE).unwrap();
        assert_eq!(
            names(&native),
            [
                "native_only",
                "fast_unix",
                "not_on_the_web_without_never",
                "everywhere"
            ]
        );
        let web = read_as(TARGETS, "", WEB).unwrap();
        assert_eq!(names(&web), ["web_only", "everywhere"]);
    }

    #[test]
    fn a_condition_the_build_script_cannot_read_is_an_error_naming_the_item() {
        let script = "#[cfg(test)]\npub fn probe(x: f64) -> f64 { x }\n";
        let why = read_as(script, "", NATIVE).err().unwrap();
        assert!(why.contains("`probe`"), "{why}");
        assert!(why.contains("`test`"), "{why}");
        let lib = "#[cfg(my_flag)]\nluna_abi::layout! { pub struct P = \"t::P\" { x: f32 } }\n";
        let why = read_as("", lib, NATIVE).err().unwrap();
        assert!(why.contains("layout! `P`"), "{why}");
        assert!(why.contains("`my_flag`"), "{why}");
        // A flag the build passes with `--cfg` is set for the build script too.
        let flagged = [NATIVE, &[("CARGO_CFG_MY_FLAG", "")]].concat();
        let part = read_as("", lib, &flagged).unwrap();
        assert_eq!(part.contract.components.len(), 1);
    }

    #[test]
    fn a_layout_field_under_a_condition_is_an_error_naming_it() {
        let lib = "luna_abi::layout! {\n    pub struct P = \"t::P\" {\n        x: f32,\n        \
                   #[cfg(feature = \"fast\")]\n        y: f32,\n    }\n}\n";
        let why = read_as("", lib, NATIVE).err().unwrap();
        assert!(why.contains("layout! `P`: field `y`"), "{why}");
        // A field's doc comment is no condition.
        let lib = "luna_abi::layout! { pub struct P = \"t::P\" { /// The x.\n x: f32 } }\n";
        assert!(read_as("", lib, NATIVE).is_ok());
    }
}

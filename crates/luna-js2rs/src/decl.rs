//! Declarations: the layouts of components, channels and API records as luna lays them out, and
//! the API tables a module provides or uses, from the module's literals and the descriptions the
//! host gives.

use crate::sema::{PatternExt, Semantic, StrValue};
use luna_js_syntax::Cooked;
use luna_js_syntax::ast::{
    AssignmentExpression, AssignmentOperator, AssignmentTarget, BindingPattern, CallExpression,
    Declaration, Expression, IdentifierReference, LogicalOperator, ObjectExpression,
    ObjectPropertyKind, PropertyKey, PropertyKind, Statement, UnaryOperator,
    VariableDeclarationKind,
};
use luna_js_syntax::scope::SymbolId;
use luna_js_syntax::visit::AstKind;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// `e` without parentheses.
fn bare<'b, 'a>(e: &'b Expression<'a>) -> &'b Expression<'a> {
    match e {
        Expression::ParenthesizedExpression(p) => bare(&p.expression),
        e => e,
    }
}

/// The parameter and statements of the function `c` calls, when it is a function written
/// there that takes one name.
fn called<'b, 'a>(c: &'b CallExpression<'a>) -> Option<(&'b str, &'b [Statement<'a>])> {
    let (params, body) = match bare(&c.callee) {
        Expression::FunctionExpression(f) if !f.r#async && !f.generator => {
            (&f.params, &**f.body.as_ref()?)
        }
        Expression::ArrowFunctionExpression(f) if !f.r#async => match &f.body {
            luna_js_syntax::ast::ArrowFunctionBody::FunctionBody(body) => (&f.params, &**body),
            _ => return None,
        },
        _ => return None,
    };
    match (params.items.as_slice(), &params.rest) {
        ([p], None) => match &p.pattern {
            BindingPattern::BindingIdentifier(id) => Some((id.name, &body.statements)),
            _ => None,
        },
        _ => None,
    }
}

/// The variable `c` fills when it is the call that makes a TypeScript enum as tools write it,
/// and whether the call assigns it: `(function (E) { … })(E || (E = {}))` from `tsc`, which
/// does, and `((E2) => { …; return E2; })(E || {})` from esbuild, whose value the variable's
/// declaration takes.
pub(crate) fn enum_variable<'b, 'a>(
    c: &'b CallExpression<'a>,
) -> Option<(&'b IdentifierReference<'a>, bool)> {
    let [arg] = c.arguments.as_slice() else {
        return None;
    };
    let Expression::LogicalExpression(l) = bare(arg.as_expression()?) else {
        return None;
    };
    let Expression::Identifier(id) = bare(&l.left) else {
        return None;
    };
    let empty = |e: &Expression| matches!(bare(e), Expression::ObjectExpression(o) if o.properties.is_empty());
    let assigns = match bare(&l.right) {
        Expression::AssignmentExpression(a)
            if a.operator == AssignmentOperator::Assign
                && matches!(&a.left, AssignmentTarget::AssignmentTargetIdentifier(t) if t.name == id.name)
                && empty(&a.right) =>
        {
            true
        }
        e if empty(e) => false,
        _ => return None,
    };
    (l.operator == LogicalOperator::Or && called(c).is_some()).then_some((&**id, assigns))
}

/// What the function of an enum's call does when it does more than fill an enum.
pub(crate) const NOT_AN_ENUM: &str =
    "a namespace or another object that a function fills, not an enum";

/// An enum's members by name, in the order they are written.
pub(crate) type Members = Vec<(String, f64)>;

/// Whether the function of the call `c` ends by returning the object it fills, as esbuild's
/// does, whatever it fills it with.
pub(crate) fn enum_returned(c: &CallExpression) -> bool {
    called(c).is_some_and(|(param, statements)| {
        matches!(statements.last(), Some(Statement::ReturnStatement(r))
            if matches!(&r.argument, Some(Expression::Identifier(id)) if id.name == param))
    })
}

/// The members of the enum the call `c` makes, each `E[E["Name"] = value] = "Name";`, by name;
/// or what the call makes instead of an enum whose members are number literals. Its function
/// may end by returning the object it filled.
pub(crate) fn enum_members(c: &CallExpression) -> Result<Members, &'static str> {
    let not_a_number = "an enum with a member that is not a number literal";
    let (param, statements) = called(c).ok_or(NOT_AN_ENUM)?;
    let object = |e: &Expression| matches!(e, Expression::Identifier(id) if id.name == param);
    // `E["Name"] = …`, assigned with `=`: the name.
    let named = |a: &AssignmentExpression| match &a.left {
        AssignmentTarget::ComputedMemberExpression(m)
            if object(&m.object) && a.operator == AssignmentOperator::Assign =>
        {
            match &m.expression {
                Expression::StringLiteral(name) => match name.value() {
                    Cooked::Utf8(text) => Some(text.into_owned()),
                    Cooked::Units(_) => None,
                },
                _ => None,
            }
        }
        _ => None,
    };
    let mut members = Vec::new();
    for (k, s) in statements.iter().enumerate() {
        match s {
            Statement::ExpressionStatement(s) => {
                let Expression::AssignmentExpression(outer) = &s.expression else {
                    return Err(NOT_AN_ENUM);
                };
                // A string member, `E["Name"] = "text";`.
                if named(outer).is_some() && matches!(outer.right, Expression::StringLiteral(_)) {
                    return Err(not_a_number);
                }
                // `E[E["Name"] = value] = "Name";`: the name gets the value, and the value's
                // own slot the name.
                let AssignmentTarget::ComputedMemberExpression(slot) = &outer.left else {
                    return Err(NOT_AN_ENUM);
                };
                let Expression::AssignmentExpression(valued) = &slot.expression else {
                    return Err(NOT_AN_ENUM);
                };
                let Some(name) = named(valued) else {
                    return Err(NOT_AN_ENUM);
                };
                let reverse = matches!(&outer.right, Expression::StringLiteral(n)
                    if matches!(n.value(), Cooked::Utf8(text) if text == name.as_str()));
                if !object(&slot.object) || outer.operator != AssignmentOperator::Assign || !reverse
                {
                    return Err(NOT_AN_ENUM);
                }
                let value = match &valued.right {
                    Expression::NumericLiteral(n) => n.value,
                    Expression::UnaryExpression(u)
                        if u.operator == UnaryOperator::UnaryNegation =>
                    {
                        match &u.argument {
                            Expression::NumericLiteral(n) => -n.value,
                            _ => return Err(not_a_number),
                        }
                    }
                    _ => return Err(not_a_number),
                };
                // `__proto__` names no property of its own, and a value that is not finite
                // takes the slot of a member named `Infinity`.
                if name == "__proto__" || !value.is_finite() {
                    return Err(NOT_AN_ENUM);
                }
                members.push((name, value));
            }
            Statement::ReturnStatement(r)
                if k + 1 == statements.len() && r.argument.as_ref().is_some_and(object) => {}
            _ => return Err(NOT_AN_ENUM),
        }
    }
    Ok(members)
}

/// The members of the enum `init` is when it is a plain object of number literals, `{ Idle: 0,
/// Run: 1 }` or `Object.freeze` of one: every property a plain name or string key and a finite
/// number literal (a minus sign included), none named `__proto__`. Anything else is an
/// ordinary object.
pub(crate) fn plain_enum(init: &Expression) -> Option<Members> {
    let object = match bare(init) {
        Expression::ObjectExpression(o) => o,
        Expression::CallExpression(c) => {
            let Expression::StaticMemberExpression(m) = bare(&c.callee) else {
                return None;
            };
            let frozen = matches!(&m.object, Expression::Identifier(o) if o.name == "Object")
                && m.property.name == "freeze";
            match c.arguments.as_slice() {
                [arg] if frozen => match bare(arg.as_expression()?) {
                    Expression::ObjectExpression(o) => o,
                    _ => return None,
                },
                _ => return None,
            }
        }
        _ => return None,
    };
    let mut members = Vec::new();
    for p in &object.properties {
        let ObjectPropertyKind::ObjectProperty(p) = p else {
            return None;
        };
        if p.computed || p.method || p.shorthand || p.kind != PropertyKind::Init {
            return None;
        }
        let name = match &p.key {
            PropertyKey::StaticIdentifier(id) => id.name.to_string(),
            PropertyKey::Expression(Expression::StringLiteral(s)) => match s.value() {
                Cooked::Utf8(text) => text.into_owned(),
                Cooked::Units(_) => return None,
            },
            _ => return None,
        };
        let value = match &p.value {
            Expression::NumericLiteral(n) => n.value,
            Expression::UnaryExpression(u) if u.operator == UnaryOperator::UnaryNegation => {
                match &u.argument {
                    Expression::NumericLiteral(n) => -n.value,
                    _ => return None,
                }
            }
            _ => return None,
        };
        if name == "__proto__" || !value.is_finite() || members.iter().any(|(n, _)| *n == name) {
            return None;
        }
        members.push((name, value));
    }
    Some(members)
}

/// A field's scalar type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    U8,
    I8,
    Bool,
    U16,
    I16,
    U32,
    I32,
    F32,
    F64,
    U64,
    I64,
    Entity,
}

impl Kind {
    pub fn parse(s: &str) -> Option<Kind> {
        Some(match s {
            "u8" => Kind::U8,
            "i8" => Kind::I8,
            "bool" => Kind::Bool,
            "u16" => Kind::U16,
            "i16" => Kind::I16,
            "u32" => Kind::U32,
            "i32" => Kind::I32,
            "f32" => Kind::F32,
            "f64" => Kind::F64,
            "u64" => Kind::U64,
            "i64" => Kind::I64,
            "entity" => Kind::Entity,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::U8 => "u8",
            Kind::I8 => "i8",
            Kind::Bool => "bool",
            Kind::U16 => "u16",
            Kind::I16 => "i16",
            Kind::U32 => "u32",
            Kind::I32 => "i32",
            Kind::F32 => "f32",
            Kind::F64 => "f64",
            Kind::U64 => "u64",
            Kind::I64 => "i64",
            Kind::Entity => "entity",
        }
    }

    pub fn size(self) -> u32 {
        match self {
            Kind::U8 | Kind::I8 | Kind::Bool => 1,
            Kind::U16 | Kind::I16 => 2,
            Kind::U32 | Kind::I32 | Kind::F32 => 4,
            Kind::F64 | Kind::U64 | Kind::I64 | Kind::Entity => 8,
        }
    }

    /// The Rust type a field of this kind is stored as.
    pub fn rust(self) -> &'static str {
        match self {
            Kind::Bool => "u8",
            Kind::Entity => "rt::Entity",
            k => k.name(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub offset: u32,
    pub kind: Kind,
    pub count: u32,
    pub symbol: bool,
}

/// A record layout: a component, a channel's record or an API entry's input or output.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub name: String,
    pub size: u32,
    pub align: u32,
    pub fields: Vec<Field>,
    /// The values sends, spawns and inserts start from.
    pub default: Option<Value>,
}

impl Layout {
    /// A descriptor as the host gives it; `None` if it is not one.
    pub fn from_json(v: &Value) -> Option<Layout> {
        let fields = v["fields"].as_array()?.iter().map(|f| {
            Some(Field {
                name: f["name"].as_str()?.to_string(),
                offset: f["offset"].as_u64()? as u32,
                kind: Kind::parse(f["kind"].as_str()?)?,
                count: f["count"].as_u64().unwrap_or(1) as u32,
                symbol: f["hint"]["symbol"] == true,
            })
        });
        Some(Layout {
            name: v["name"].as_str()?.to_string(),
            size: v["size"].as_u64()? as u32,
            align: v["align"].as_u64()? as u32,
            fields: fields.collect::<Option<_>>()?,
            default: v.get("default").cloned(),
        })
    }

    /// `fields` laid out in declaration order with C alignment, as the runtime lays out a
    /// `component(…)` or `channel(…)` literal.
    pub fn literal(name: &str, fields: &[(String, Kind, u32)], default: Option<Value>) -> Layout {
        let (mut offset, mut align) = (0u32, 1u32);
        let mut out = Vec::new();
        for (field, kind, count) in fields {
            let size = kind.size();
            offset = offset.div_ceil(size) * size;
            align = align.max(size);
            out.push(Field {
                name: field.clone(),
                offset,
                kind: *kind,
                count: *count,
                symbol: false,
            });
            offset += size * count;
        }
        Layout {
            name: name.to_string(),
            size: offset.div_ceil(align) * align,
            align,
            fields: out,
            default,
        }
    }

    /// The descriptor the library uses to check field layouts and Symbol semantics.
    pub fn json(&self) -> Value {
        let fields: Vec<Value> = self
            .fields
            .iter()
            .map(|f| {
                let mut field = json!({ "name": f.name, "offset": f.offset, "kind": f.kind.name(), "count": f.count });
                if f.symbol {
                    field["hint"] = json!({ "symbol": true });
                }
                field
            })
            .collect();
        json!({ "name": self.name, "size": self.size, "align": self.align, "fields": fields })
    }

    pub fn field(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|f| f.name == name)
    }
}

/// An entry of an API table.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    /// `thread = exclusive`: it may queue commands, send and call used tables.
    pub exclusive: bool,
    pub input: Layout,
    pub output: Layout,
}

/// An API table, as its description gives it.
#[derive(Clone, Debug)]
pub struct Table {
    pub name: String,
    pub entries: Vec<Entry>,
}

impl Table {
    /// A description as the host gives it: `{api: {name}, functions: [{name, thread, input,
    /// output}]}`.
    pub fn from_json(v: &Value) -> Option<Table> {
        let entries = v["functions"].as_array()?.iter().map(|f| {
            Some(Entry {
                name: f["name"].as_str()?.to_string(),
                exclusive: f["thread"].as_str() == Some("exclusive"),
                input: Layout::from_json(&f["input"])?,
                output: Layout::from_json(&f["output"])?,
            })
        });
        Some(Table {
            name: v["api"]["name"].as_str()?.to_string(),
            entries: entries.collect::<Option<_>>()?,
        })
    }
}

/// A table a file declares with `api(name, { minor }, entries)`, where its binding is.
#[derive(Clone, Debug)]
pub(crate) struct Declared {
    pub(crate) symbol: SymbolId,
    pub(crate) name: String,
    /// Its description as the runtime builds it from the call, or why luna does not read it,
    /// worded to follow the table's name.
    pub(crate) table: Result<Value, String>,
}

/// The properties of object literal `o`, in order: their static names, or why one has none.
fn props<'b, 'a>(o: &'b ObjectExpression<'a>) -> Result<Vec<(String, &'b Expression<'a>)>, String> {
    (o.properties.iter())
        .map(|p| match p {
            ObjectPropertyKind::ObjectProperty(p) if !p.computed => {
                let name = p.key.static_name().map(|n| n.into_owned());
                name.map(|n| (n, &p.value))
                    .ok_or_else(|| "has a computed key".to_string())
            }
            ObjectPropertyKind::ObjectProperty(_) => Err("has a computed key".into()),
            ObjectPropertyKind::SpreadProperty(_) => Err("has spread fields".into()),
        })
        .collect()
}

/// The name `luna` exports `id` by, when `id` is an import from `luna`.
pub(crate) fn luna_name(semantic: &Semantic<'_>, id: &IdentifierReference) -> Option<String> {
    let sym = semantic
        .scoping()
        .get_reference(id.reference_id.get()?)
        .symbol_id()?;
    let decl = semantic.symbol_declaration(sym);
    match (decl.kind(), semantic.nodes().parent_kind(decl.id())) {
        (AstKind::ImportSpecifier(s), AstKind::ImportDeclaration(d))
            if d.source.value_str().as_deref() == Some("luna") =>
        {
            Some(s.imported.name().to_string())
        }
        _ => None,
    }
}

/// The arguments of `e` when it calls `luna`'s function `name`.
fn args<'b, 'a>(
    semantic: &Semantic<'_>,
    e: &'b Expression<'a>,
    name: &str,
) -> Option<Vec<&'b Expression<'a>>> {
    let Expression::CallExpression(c) = bare(e) else {
        return None;
    };
    if !matches!(bare(&c.callee),
        Expression::Identifier(id) if luna_name(semantic, id).as_deref() == Some(name))
    {
        return None;
    }
    c.arguments
        .iter()
        .map(|a| a.as_expression().map(bare))
        .collect()
}

/// A field type, `u32`, `array(t, n)` or `hint(t, …)` of `luna`.
fn field_type(semantic: &Semantic<'_>, e: &Expression) -> Option<(Kind, u32)> {
    if let Expression::Identifier(id) = bare(e) {
        return Some((Kind::parse(&luna_name(semantic, id)?)?, 1));
    }
    if let Some(a) = args(semantic, e, "hint") {
        return field_type(semantic, a.first()?);
    }
    match args(semantic, e, "array")?.as_slice() {
        [t, Expression::NumericLiteral(n)] => Some((field_type(semantic, t)?.0, n.value as u32)),
        _ => None,
    }
}

/// A literal's value: a string, an integer or an array of them; `null` otherwise.
fn literal(e: &Expression) -> Value {
    match bare(e) {
        Expression::StringLiteral(s) => json!(s.value_str()),
        Expression::NumericLiteral(n) if n.value.fract() == 0.0 => json!(n.value as i64),
        Expression::ArrayExpression(a) => (a.elements.iter())
            .map(|x| x.as_expression().map_or(Value::Null, literal))
            .collect(),
        _ => Value::Null,
    }
}

/// The API tables a file declares with `luna`'s `api(name, opts, entries)`, each bound to a `const`:
/// what luna reads of each. It reads a table bound to a `const` at the top level whose records
/// are `luna`'s `record(name, fields)`, bound to top-level `const`s or written in place, all
/// of literals; a table declared elsewhere, or by more than one `api()`, it does not read.
pub(crate) fn tables(semantic: &Semantic<'_>) -> Vec<Declared> {
    // The top-level `const`s, by symbol.
    let mut top = HashMap::new();
    for s in &semantic.nodes().program().body {
        let d = match s {
            Statement::VariableDeclaration(d) => &**d,
            Statement::ExportDeclaration(e) => match &e.declaration {
                Declaration::VariableDeclaration(d) => &**d,
                _ => continue,
            },
            _ => continue,
        };
        if d.kind != VariableDeclarationKind::Const {
            continue;
        }
        for v in &d.declarations {
            if let (Some(id), Some(init)) = (v.id.get_binding_identifier(), &v.init) {
                top.extend(id.symbol_id.get().map(|s| (s, init)));
            }
        }
    }
    let record = |e: &Expression| -> Result<Value, String> {
        let not = || "is not a `record()` luna reads".to_string();
        let e = match bare(e) {
            Expression::Identifier(id) => {
                let r = id.reference_id.get().ok_or_else(not)?;
                let sym = semantic
                    .scoping()
                    .get_reference(r)
                    .symbol_id()
                    .ok_or_else(not)?;
                *top.get(&sym).ok_or_else(not)?
            }
            e => e,
        };
        let [
            Expression::StringLiteral(name),
            Expression::ObjectExpression(fields),
        ] = args(semantic, e, "record").ok_or_else(not)?.as_slice()
        else {
            return Err(not());
        };
        let mut laid = Vec::new();
        let mut names = HashSet::new();
        for (field, t) in props(fields)? {
            let rust = crate::check::ident(&field);
            if syn::parse_str::<syn::Ident>(&rust).is_err() || !names.insert(rust) {
                return Err(format!(
                    "has field `{field}` whose name luna cannot compile"
                ));
            }
            let (kind, count) = field_type(semantic, t)
                .ok_or_else(|| format!("has field `{field}` of a type luna does not read"))?;
            laid.push((field, kind, count));
        }
        Ok(Layout::literal(&name.value_str().unwrap_or_default(), &laid, None).json())
    };
    let table = |opts: &ObjectExpression, entries: &ObjectExpression| -> Result<Value, String> {
        let opts = props(opts).map_err(|why| format!("whose options {why}"))?;
        let minor = opts.into_iter().find(|(k, _)| k == "minor");
        let minor = minor.map_or(json!(0), |(_, v)| literal(v));
        let mut functions = Vec::new();
        for (entry, e) in props(entries).map_err(|why| format!("whose entries {why}"))? {
            let Expression::ObjectExpression(e) = bare(e) else {
                return Err(format!("whose `{entry}` is not an object literal"));
            };
            let mut f = json!({ "name": entry });
            for (k, v) in props(e).map_err(|why| format!("whose `{entry}` {why}"))? {
                f[&k] = match k.as_str() {
                    "input" | "output" => {
                        record(v).map_err(|why| format!("whose `{entry}` {k} {why}"))?
                    }
                    "since" | "thread" | "status" | "deprecated" => literal(v),
                    _ => continue,
                };
            }
            functions.push(f);
        }
        Ok(json!({ "api": { "minor": minor }, "functions": functions }))
    };
    let mut out: Vec<Declared> = Vec::new();
    for node in semantic.nodes().iter() {
        let AstKind::VariableDeclarator(v) = node.kind() else {
            continue;
        };
        let (Some(id), Some(init)) = (v.id.get_binding_identifier(), &v.init) else {
            continue;
        };
        let Some(args) = args(semantic, init, "api") else {
            continue;
        };
        let Some(Expression::StringLiteral(name)) = args.first() else {
            continue;
        };
        let (Some(symbol), Some(name)) = (id.symbol_id.get(), name.value_str()) else {
            continue;
        };
        let read = match args.as_slice() {
            _ if !top.contains_key(&symbol) => {
                Err("which is declared outside a top-level `const`".to_string())
            }
            [
                _,
                Expression::ObjectExpression(o),
                Expression::ObjectExpression(e),
            ] => table(o, e),
            _ => Err("whose options and entries are not object literals".into()),
        };
        let table = read.map(|mut t| {
            t["api"]["name"] = json!(&name);
            t
        });
        out.push(Declared {
            symbol,
            name: name.to_string(),
            table,
        });
    }
    let twice: Vec<String> = (out.iter())
        .filter(|d| out.iter().filter(|o| o.name == d.name).count() > 1)
        .map(|d| d.name.clone())
        .collect();
    for d in out.iter_mut().filter(|d| twice.contains(&d.name)) {
        d.table = Err("which more than one `api()` declares".into());
    }
    out
}

/// The table declared in this file that `api.provide(table, impl)` names and its entries.
pub(crate) fn provided<'a>(
    semantic: &Semantic<'a>,
    tables: &[Declared],
    call: &'a CallExpression<'a>,
) -> Option<(usize, &'a ObjectExpression<'a>)> {
    let Expression::StaticMemberExpression(member) = bare(&call.callee) else {
        return None;
    };
    if member.property.name != "provide"
        || !matches!(bare(&member.object),
            Expression::Identifier(id) if luna_name(semantic, id).as_deref() == Some("api"))
    {
        return None;
    }
    let [table, implementation] = call.arguments.as_slice() else {
        return None;
    };
    let Expression::Identifier(id) = bare(table.as_expression()?) else {
        return None;
    };
    let Expression::ObjectExpression(entries) = bare(implementation.as_expression()?) else {
        return None;
    };
    let symbol = semantic
        .scoping()
        .get_reference(id.reference_id.get()?)
        .symbol_id()?;
    let table = tables.iter().position(|d| d.symbol == symbol)?;
    Some((table, entries))
}

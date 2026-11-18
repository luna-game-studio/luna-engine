//! Declarations: the layouts of components, channels and API records as luna lays them out, and
//! the API tables a module provides or uses, from the module's literals and the descriptions the
//! host gives.

use luna_js::syntax::Cooked;
use luna_js::syntax::ast::{
    AssignmentExpression, AssignmentOperator, AssignmentTarget, BindingPattern, CallExpression,
    Expression, IdentifierReference, LogicalOperator, ObjectPropertyKind, PropertyKey,
    PropertyKind, Statement, UnaryOperator,
};
use serde_json::{Value, json};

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
            luna_js::syntax::ast::ArrowFunctionBody::FunctionBody(body) => (&f.params, &**body),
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

    /// The descriptor the library's description holds: without hints and defaults.
    pub fn json(&self) -> Value {
        let fields: Vec<Value> = self
            .fields
            .iter()
            .map(|f| json!({ "name": f.name, "offset": f.offset, "kind": f.kind.name(), "count": f.count }))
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

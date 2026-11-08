//! Builders for the JSON descriptors hot modules register.

use std::fmt::Write;

/// A JSON string literal.
fn s(v: &str) -> String {
    let mut out = String::with_capacity(v.len() + 2);
    out.push('"');
    for c in v.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn list<T>(items: &[T], f: impl Fn(&T) -> String) -> String {
    let parts: Vec<String> = items.iter().map(f).collect();
    format!("[{}]", parts.join(","))
}

/// One field of a component layout. `kind` is one of `u8 u16 u32 u64 i8 i16 i32 i64 f32 f64
/// bool entity`; arrays use `count > 1`.
pub struct Field<'a> {
    pub name: &'a str,
    pub offset: usize,
    pub kind: &'a str,
    pub count: u32,
}

/// A component layout descriptor `{name, size, align, fields: [{name, offset, kind, count}]}`.
pub fn component_json(name: &str, size: usize, align: usize, fields: &[Field]) -> String {
    let fields = list(fields, |f| {
        format!(
            r#"{{"name":{},"offset":{},"kind":{},"count":{}}}"#,
            s(f.name),
            f.offset,
            s(f.kind),
            f.count
        )
    });
    format!(
        r#"{{"name":{},"size":{size},"align":{align},"fields":{fields}}}"#,
        s(name)
    )
}

/// An event channel descriptor `{record, capacity, payload_bytes}`; `record` is a layout from
/// [`component_json`].
pub fn channel_json(record: &str, capacity: u32, payload_bytes: u32) -> String {
    format!(r#"{{"record":{record},"capacity":{capacity},"payload_bytes":{payload_bytes}}}"#)
}

/// One query term; components are named.
pub enum Term<'a> {
    Entity,
    Read(&'a str),
    Write(&'a str),
}

/// Which rows a system or an invoke-time query visits.
#[derive(Default)]
pub struct Query<'a> {
    pub terms: &'a [Term<'a>],
    pub with: &'a [&'a str],
    pub without: &'a [&'a str],
}

impl Query<'_> {
    fn fields(&self) -> String {
        let terms = list(self.terms, |t| match t {
            Term::Entity => r#"{"access":"entity"}"#.to_string(),
            Term::Read(c) => format!(r#"{{"access":"read","component":{}}}"#, s(c)),
            Term::Write(c) => format!(r#"{{"access":"write","component":{}}}"#, s(c)),
        });
        let names = |v: &[&str]| list(v, |n| s(n));
        format!(
            r#""terms":{terms},"with":{},"without":{}"#,
            names(self.with),
            names(self.without)
        )
    }

    /// `{terms, with, without}`.
    pub fn to_json(&self) -> String {
        format!("{{{}}}", self.fields())
    }
}

/// A system descriptor. `stage` is one of `startup first pre_update fixed_first fixed_update
/// fixed_post_update update post_update render last`. `parallel` is the system's switch: on, its
/// chunks may run on several threads at once (native only).
pub struct System<'a> {
    pub name: &'a str,
    pub stage: &'a str,
    pub query: Query<'a>,
    pub parallel: bool,
}

impl System<'_> {
    /// `{name, stage, terms, with, without, parallel}`.
    pub fn to_json(&self) -> String {
        format!(
            r#"{{"name":{},"stage":{},{},"parallel":{}}}"#,
            s(self.name),
            s(self.stage),
            self.query.fields(),
            self.parallel
        )
    }
}

/// A capability descriptor. Schemas and example arguments are raw JSON text.
pub struct Capability<'a> {
    /// `<area>.<name>`.
    pub id: &'a str,
    pub title: &'a str,
    pub summary: &'a str,
    pub description: &'a str,
    pub keywords: &'a [&'a str],
    /// `read_only`, `mutating` or `destructive`.
    pub effects: &'a str,
    pub idempotent: bool,
    pub input_schema: &'a str,
    pub output_schema: Option<&'a str>,
    /// `(args JSON, note)`.
    pub examples: &'a [(&'a str, &'a str)],
}

impl Capability<'_> {
    pub fn to_json(&self) -> String {
        format!(
            r#"{{"id":{},"title":{},"summary":{},"description":{},"keywords":{},"effects":{},"idempotent":{},"input_schema":{},"output_schema":{},"examples":{}}}"#,
            s(self.id),
            s(self.title),
            s(self.summary),
            s(self.description),
            list(self.keywords, |k| s(k)),
            s(self.effects),
            self.idempotent,
            self.input_schema,
            self.output_schema.unwrap_or("null"),
            list(self.examples, |(args, note)| format!(
                r#"{{"args":{args},"note":{}}}"#,
                s(note)
            )),
        )
    }
}

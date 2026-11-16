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
/// bool entity`; arrays use `count > 1`. `hint` is empty or a JSON hint object: `{"unit":"m"}`,
/// `{"values":{"walk":0}}`, `{"flags":{"on":1}}`, `{"color":"linear"}` or `{"symbol":true}`.
pub struct Field<'a> {
    pub name: &'a str,
    pub offset: usize,
    pub kind: &'a str,
    pub count: u32,
    pub hint: &'a str,
}

/// A component layout descriptor `{name, size, align, fields: [{name, offset, kind, count, hint?}]}`.
pub fn component_json(name: &str, size: usize, align: usize, fields: &[Field]) -> String {
    component_json_flags(name, size, align, fields, &[])
}

/// [`component_json`] with `flags` (`output`, `managed`, `transient`, `rollback`).
pub fn component_json_flags(
    name: &str,
    size: usize,
    align: usize,
    fields: &[Field],
    flags: &[&str],
) -> String {
    let fields = list(fields, |f| {
        let hint = match f.hint {
            "" => String::new(),
            h => format!(r#","hint":{h}"#),
        };
        format!(
            r#"{{"name":{},"offset":{},"kind":{},"count":{}{hint}}}"#,
            s(f.name),
            f.offset,
            s(f.kind),
            f.count
        )
    });
    format!(
        r#"{{"name":{},"size":{size},"align":{align},"fields":{fields},"flags":{}}}"#,
        s(name),
        names(flags)
    )
}

fn names(v: &[&str]) -> String {
    list(v, |n| s(n))
}

/// An API table's record `{name, size, align, fields: [{name, offset, kind, count}]}`: a
/// layout without hints or flags.
pub fn record_json(name: &str, size: usize, align: usize, fields: &[Field]) -> String {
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

/// One entry of an API table, its records from [`record_json`].
pub struct ApiEntry<'a> {
    pub name: &'a str,
    pub since: u32,
    pub thread: &'a str,
    pub status: &'a [&'a str],
    pub deprecated: Option<&'a str>,
    pub input: String,
    pub output: String,
}

/// An API table's description `{api: {name, minor}, functions: [{name, since, thread, status?,
/// deprecated?, input, output}]}`, its entries in id order.
pub fn api_json(name: &str, minor: u32, entries: &[ApiEntry]) -> String {
    let functions = list(entries, |e| {
        let status = match e.status {
            [] => String::new(),
            st => format!(r#","status":{}"#, names(st)),
        };
        let deprecated = e
            .deprecated
            .map_or(String::new(), |d| format!(r#","deprecated":{}"#, s(d)));
        format!(
            r#"{{"name":{},"since":{},"thread":{}{status}{deprecated},"input":{},"output":{}}}"#,
            s(e.name),
            e.since,
            s(e.thread),
            e.input,
            e.output
        )
    });
    format!(
        r#"{{"api":{{"name":{},"minor":{minor}}},"functions":{functions}}}"#,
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
    /// Every row handed out counts as written.
    Write(&'a str),
    /// Only rows marked with [`crate::Chunk::mark_changed`] count as written.
    WriteMarked(&'a str),
}

/// Which rows a system or an invoke-time query visits.
#[derive(Default)]
pub struct Query<'a> {
    pub terms: &'a [Term<'a>],
    pub with: &'a [&'a str],
    pub without: &'a [&'a str],
    /// Rows match only if each of these components changed since the query's last run.
    pub changed: &'a [&'a str],
}

impl Query<'_> {
    fn fields(&self) -> String {
        let term =
            |access: &str, c: &str| format!(r#"{{"access":"{access}","component":{}}}"#, s(c));
        let terms = list(self.terms, |t| match t {
            Term::Entity => r#"{"access":"entity"}"#.to_string(),
            Term::Read(c) => term("read", c),
            Term::Write(c) => term("write", c),
            Term::WriteMarked(c) => term("write_marked", c),
        });
        format!(
            r#""terms":{terms},"with":{},"without":{},"changed":{}"#,
            names(self.with),
            names(self.without),
            names(self.changed)
        )
    }

    /// `{terms, with, without, changed}`.
    pub fn to_json(&self) -> String {
        format!("{{{}}}", self.fields())
    }
}

/// A system descriptor: what the system runs on and everything its chunks touch beyond the
/// query. `stage` is one of `startup first pre_update fixed update post_update render last`.
/// Components, blobs and channels are named (a channel by its record's name). `parallel` is
/// the system's switch: on, its chunks may run on several threads at once (native only).
#[derive(Default)]
pub struct System<'a> {
    pub name: &'a str,
    pub stage: &'a str,
    pub labels: &'a [&'a str],
    pub before: &'a [&'a str],
    pub after: &'a [&'a str],
    pub query: Query<'a>,
    /// Components (singleton ones included) read beyond the query.
    pub reads: &'a [&'a str],
    /// Components written, inserted or removed beyond the query (through commands).
    pub writes: &'a [&'a str],
    pub blob_reads: &'a [&'a str],
    pub blob_writes: &'a [&'a str],
    pub sends: &'a [&'a str],
    pub reads_events: &'a [&'a str],
    pub parallel: bool,
}

impl System<'_> {
    /// `{name, stage, labels, before, after, terms, with, without, changed, reads, writes,
    /// blob_reads, blob_writes, sends, reads_events, parallel}`.
    pub fn to_json(&self) -> String {
        format!(
            r#"{{"name":{},"stage":{},"labels":{},"before":{},"after":{},{},"reads":{},"writes":{},"blob_reads":{},"blob_writes":{},"sends":{},"reads_events":{},"parallel":{}}}"#,
            s(self.name),
            s(self.stage),
            names(self.labels),
            names(self.before),
            names(self.after),
            self.query.fields(),
            names(self.reads),
            names(self.writes),
            names(self.blob_reads),
            names(self.blob_writes),
            names(self.sends),
            names(self.reads_events),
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

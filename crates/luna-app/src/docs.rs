//! Structured docs: the operations each module ships as `docs/<name>.md`, its components' and
//! channels' files (`docs/component/<Name>.md`, `docs/channel/<Name>.md`) joined with their
//! registered descriptors, and the reference entries of its `docs/*.luna`, with their
//! translations (one table per docs directory and language, `docs/<lang>.docs.toml`), loaded with
//! the module, dropped on unload, searched with BM25 and served by `docs.search` and `docs.get`
//! in the language asked for.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use luna_ecs::{ChannelId, ComponentDesc, FieldHint, Registry};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{CapError, CapabilityDesc, CapabilityRegistry};

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod markdown;

/// One doc file a module embeds: its path relative to the docs root (`crates/<crate>/docs/
/// <file>.luna`) and its text. With a docs root set, the file at that path is read instead.
pub type DocFile = (&'static str, &'static str);

/// The doc files a static module embeds for [`Module::docs`](crate::Module::docs): those of its
/// docs directory `dir` (its path under the docs root, `crates/luna-ui/docs`) in the list its
/// crate's `build.rs` wrote with `luna_abi::docs::embed_files`. Natively the `(path, text)`
/// pairs, on wasm32 none, since the browser takes these entries and their translations from the
/// pack as JSON.
#[macro_export]
macro_rules! doc_files {
    ($dir:literal) => {{
        #[cfg(not(target_arch = "wasm32"))]
        let files: ::std::vec::Vec<$crate::DocFile> = {
            const DIRS: &[(&str, &[$crate::DocFile])] =
                include!(concat!(env!("OUT_DIR"), "/doc_files.rs"));
            let listed = DIRS.iter().filter(|d| d.0 == $dir);
            listed.flat_map(|d| d.1.iter().copied()).collect()
        };
        #[cfg(target_arch = "wasm32")]
        let files: ::std::vec::Vec<$crate::DocFile> = ::std::vec::Vec::new();
        files
    }};
}

/// One documented thing. `kind` is one of `luna_abi::docs::KINDS`; only `id`, `kind` and
/// `summary` are required. In a doc file it is an `[entry <id> kind=…]` section.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename = "entry", default, deny_unknown_fields)]
pub struct DocEntry {
    pub id: String,
    #[serde(serialize_with = "luna_format::attr_word")]
    pub kind: String,
    /// One line, at most 160 characters.
    pub summary: String,
    /// Markdown.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub details: String,
    /// Extra search terms.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    /// Arguments or inputs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<DocField>,
    /// A component's, record's or singleton's fields.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<DocField>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub returns: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<DocError>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<DocExample>,
    /// The module version (or `2.<minor>` ABI version) that added it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub since: String,
    /// Why it is deprecated and what replaces it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deprecated: Option<String>,
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        serialize_with = "luna_format::word"
    )]
    pub see_also: Vec<String>,
    /// An operation's goal.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub goal: String,
    /// An operation's steps, in order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<String>,
    /// The entries an operation uses; `docs.get` returns them with it.
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        serialize_with = "luna_format::word"
    )]
    pub refs: Vec<String>,
    /// The language it is served in: `en`, or that of the translation applied. The store sets
    /// it when it serves the entry; files never hold it.
    #[serde(skip_serializing_if = "String::is_empty", skip_deserializing)]
    pub lang: String,
    /// Served from a translation made from English that has changed since. The store sets it.
    #[serde(skip_serializing_if = "std::ops::Not::not", skip_deserializing)]
    pub stale: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DocField {
    #[serde(serialize_with = "luna_format::word")]
    pub name: String,
    #[serde(
        rename = "type",
        skip_serializing_if = "String::is_empty",
        serialize_with = "luna_format::word"
    )]
    pub ty: String,
    /// The unit of a number: `m`, `s`, `rad`, `px`, ...
    #[serde(skip_serializing_if = "String::is_empty")]
    pub unit: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub summary: String,
}

/// An error status of the status table and when it happens.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DocError {
    #[serde(serialize_with = "luna_format::word")]
    pub status: String,
    pub when: String,
}

/// `lang = "invoke"` examples are a JSON list of `{id, args}` capability calls, run in order by
/// `testing::check_docs`; `lang = "eval"` examples are `script.eval` code, which it runs when the
/// App has the script host; other languages are shown as they are. In a doc file it is an
/// `[example lang=… title=…]` section after its entry's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename = "example", default, deny_unknown_fields)]
pub struct DocExample {
    #[serde(serialize_with = "luna_format::attr_word")]
    pub lang: String,
    #[serde(
        skip_serializing_if = "String::is_empty",
        serialize_with = "luna_format::attr"
    )]
    pub title: String,
    pub code: String,
}

/// An operation file's front matter.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OperationFront {
    id: String,
    summary: String,
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(default)]
    refs: Vec<String>,
    #[serde(default)]
    see_also: Vec<String>,
    #[serde(default)]
    since: String,
    #[serde(default)]
    deprecated: Option<String>,
}

/// Parses an operation file (`docs/<name>.md`): TOML front matter between `+++` lines with the
/// entry's keys, then the goal (the paragraphs before the steps), the steps (the first ordered
/// list), the examples (each `## Example: <title>` section's first fenced block, its info
/// string the language) and the details (the rest). Errors are at their `line:col` in the file.
#[cfg(not(target_arch = "wasm32"))]
pub fn parse_operation(text: &str) -> Result<DocEntry, Vec<luna_data::Diagnostic>> {
    let md = markdown::read(text, None)?;
    let front: OperationFront = md.front()?;
    Ok(DocEntry {
        id: front.id,
        kind: "operation".into(),
        summary: front.summary,
        keywords: front.keywords,
        refs: front.refs,
        see_also: front.see_also,
        since: front.since,
        deprecated: front.deprecated,
        goal: md.goal,
        steps: md.steps.into_iter().map(|s| s.0).collect(),
        details: md.details,
        examples: md.examples.into_iter().map(|e| e.0).collect(),
        ..Default::default()
    })
}

/// An entry's text in another language. Served in that language, the entry takes each field the
/// translation holds; the rest, example code included, stays the English entry's.
#[derive(Clone, Debug, Default)]
pub(crate) struct Translation {
    pub(crate) lang: String,
    /// Its text in an entry's shape: `summary`, `keywords`, `goal`, `steps`, `details`, the
    /// examples' titles, one example per English example, and the fields' descriptions by name.
    pub(crate) entry: DocEntry,
    /// The hash of the English it was made from, as written.
    pub(crate) source: String,
}

/// The keys of an operation's, a component's and a channel's translation. A top-level table of
/// a translation table holding one of them is an entry; one holding only tables is a dotted id
/// written unquoted.
// shortcut: the kinds read from Markdown so far; the other reference kinds bring their keys.
#[cfg(not(target_arch = "wasm32"))]
const KEYS: [&str; 8] = [
    "summary", "keywords", "details", "goal", "steps", "examples", "fields", "source",
];

/// Doc file `path` split into its directory and its name, at its last `/` or `\`.
pub(crate) fn split_dir(path: &str) -> (&str, &str) {
    path.rsplit_once(['/', '\\']).unwrap_or(("", path))
}

/// Reads translation table `name` (`<dir>/<lang>.docs.toml`) into translations of the
/// operations `docs` read from its directory. Each rule an entry breaks is an error at its
/// `name:line:col`, and that entry is left out. A table that does not parse, or whose name is
/// not a language as the docs spell it, gives its errors only.
#[cfg(not(target_arch = "wasm32"))]
fn read_table(name: &str, text: &str, docs: &Parsed) -> (Vec<Translation>, Vec<String>) {
    let (dir, file) = split_dir(name);
    let lang = file.strip_suffix(".docs.toml").unwrap_or(file);
    let refused = match crate::lang::spelling(lang) {
        Err(e) => Some(format!("{name}: {e}")),
        Ok(tag) if tag != lang => Some(format!("{name}: write the language as {tag}")),
        Ok(_) if lang == "en" => Some(format!(
            "{name}: English has no table; its text is the docs directory's files"
        )),
        Ok(_) => None,
    };
    if let Some(e) = refused {
        return (Vec::new(), vec![e]);
    }
    let model = match luna_data::toml::parse(text) {
        Ok(model) => model,
        Err(found) => {
            return (
                Vec::new(),
                found.iter().map(|d| format!("{name}:{d}")).collect(),
            );
        }
    };
    let at = |p: luna_data::Pos, m: &str| format!("{name}:{}:{}: {m}", p.line, p.col);
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    for (key, item) in model.as_table().into_iter().flat_map(|t| t.iter()) {
        let Some(table) = item.as_table() else {
            let m = format!(
                "a doc id holds its translation's keys: write [\"{}\"]",
                key.name
            );
            errors.push(at(key.at, &m));
            continue;
        };
        // Only this reader knows a top-level key is one id: TOML read `[op.x]` as levels.
        let ids = dotted(&key.name, table);
        if !holds_key(table) && !ids.is_empty() {
            let quoted = ids
                .iter()
                .map(|id| format!("a doc id is one key: quote it: [\"{id}\"]"));
            errors.extend(quoted.map(|m| at(key.at, &m)));
            continue;
        }
        match translation(&key.name, table, dir, docs) {
            Ok(mut t) => {
                t.lang = lang.to_string();
                out.push(t);
            }
            Err(found) => errors.extend(found.iter().map(|(p, m)| at(p.unwrap_or(key.at), m))),
        }
    }
    (out, errors)
}

#[cfg(not(target_arch = "wasm32"))]
fn holds_key(table: &luna_data::Table) -> bool {
    table.iter().any(|(k, _)| KEYS.contains(&k.name.as_str()))
}

/// The ids a top-level table read as levels of a dotted id joins into: each path of names down
/// to a table holding a translation key.
#[cfg(not(target_arch = "wasm32"))]
fn dotted(name: &str, table: &luna_data::Table) -> Vec<String> {
    if holds_key(table) {
        return vec![name.to_string()];
    }
    let tables = table.iter().filter_map(|(k, v)| Some((k, v.as_table()?)));
    tables
        .flat_map(|(k, t)| dotted(&format!("{name}.{}", k.name), t))
        .collect()
}

/// The text a key of a translation holds.
#[cfg(not(target_arch = "wasm32"))]
enum Held {
    One(String),
    /// Each string with its position.
    List(Vec<(String, luna_data::Pos)>),
}

#[cfg(not(target_arch = "wasm32"))]
impl Held {
    fn one(&self) -> &str {
        match self {
            Held::One(s) => s,
            Held::List(_) => "",
        }
    }

    fn all(&self) -> Vec<String> {
        match self {
            Held::List(l) => l.iter().map(|x| x.0.clone()).collect(),
            Held::One(_) => Vec::new(),
        }
    }
}

/// The key paths below `prefix` of an entry's table with what they hold, each at its last
/// key's position (`examples.1.title = …` at `title`).
#[cfg(not(target_arch = "wasm32"))]
fn flatten<'a>(
    prefix: &str,
    table: &'a luna_data::Table,
    out: &mut Vec<(String, luna_data::Pos, &'a luna_data::Item)>,
) {
    for (k, v) in table.iter() {
        let path = match prefix {
            "" => k.name.clone(),
            _ => format!("{prefix}.{}", k.name),
        };
        match v.as_table() {
            Some(t) => flatten(&path, t, out),
            None => out.push((path, k.at, v)),
        }
    }
}

/// `n` of key path `examples.<n>.title`, counted from 1.
#[cfg(not(target_arch = "wasm32"))]
fn example_number(path: &str) -> Option<usize> {
    let n = path.strip_prefix("examples.")?.strip_suffix(".title")?;
    let digits = n.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| n.parse().ok()).flatten().filter(|n| *n > 0)
}

/// A component's or channel's file's front matter.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReferenceFront {
    id: String,
    summary: String,
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(default)]
    see_also: Vec<String>,
    #[serde(default)]
    since: String,
    #[serde(default)]
    deprecated: Option<String>,
}

/// Parses the file of a component or channel (`kind`): front matter as an operation's, without
/// `refs`; a `## Fields` list describing fields, `- `name`: description`; examples as an
/// operation's; the rest the details. Its fields come from its descriptor when it is joined.
#[cfg(not(target_arch = "wasm32"))]
fn parse_reference(
    text: &str,
    kind: &str,
) -> Result<(DocEntry, Vec<markdown::ListItem>), Vec<luna_data::Diagnostic>> {
    let md = markdown::read(text, Some(kind))?;
    let front: ReferenceFront = md.front()?;
    let entry = DocEntry {
        id: front.id,
        kind: kind.into(),
        summary: front.summary,
        keywords: front.keywords,
        see_also: front.see_also,
        since: front.since,
        deprecated: front.deprecated,
        details: md.details,
        examples: md.examples.into_iter().map(|e| e.0).collect(),
        ..Default::default()
    };
    Ok((entry, md.fields))
}

/// The kind of reference doc file `path`, from the kind directory it is in
/// (`docs/component/Wheel.md`, one of `luna_abi::docs::FILE_KINDS`), else `None`: an
/// operation's.
pub(crate) fn reference_kind(path: &str) -> Option<&'static str> {
    let (dir, _) = split_dir(path);
    let kind = split_dir(dir).1;
    luna_abi::docs::FILE_KINDS.into_iter().find(|k| *k == kind)
}

/// The docs directory doc file `path` is read from: its directory, above its kind directory.
pub(crate) fn docs_dir(path: &str) -> &str {
    let (dir, _) = split_dir(path);
    match reference_kind(path) {
        Some(_) => split_dir(dir).0,
        None => dir,
    }
}

/// The descriptors of the components and channels in `registry` that the reference files among
/// `files` may document: each named as its file is (`component/Wheel.md`, `<crate>::Wheel`).
pub(crate) fn declared(files: &[Text], registry: &Registry) -> Vec<(&'static str, ComponentDesc)> {
    let mut out = Vec::new();
    for f in files {
        let name = f.name();
        let stem = split_dir(&name).1.strip_suffix(".md");
        let named = |n: &str| n.rsplit_once("::").map(|(_, s)| s) == stem;
        match reference_kind(&name) {
            Some("component") => out.extend(
                (registry.components())
                    .filter(|(_, d)| named(&d.name))
                    .map(|(_, d)| ("component", d.clone())),
            ),
            Some("channel") => out.extend(
                (0..)
                    .map_while(|i| registry.channel_desc(ChannelId(i)))
                    .filter(|d| named(&d.record.name))
                    .map(|d| ("channel", d.record.clone())),
            ),
            _ => {}
        }
    }
    out
}

/// Component or channel entry `e`, read from `path`, with the fields of its descriptor `d` in
/// their order: name, type and unit from `d`, a description from the item naming it. An item
/// naming no field, and a field described twice, are errors at the item.
#[cfg(not(target_arch = "wasm32"))]
fn join(
    e: &mut DocEntry,
    d: &ComponentDesc,
    items: &[markdown::ListItem],
    path: &str,
    errors: &mut Vec<String>,
) {
    let field = |f: &luna_ecs::FieldDesc| DocField {
        name: f.name.clone(),
        ty: match (crate::reflect::kind_name(f.kind), f.count) {
            (kind, 1) => kind.to_string(),
            (kind, n) => format!("{kind}[{n}]"),
        },
        unit: match f.hint {
            FieldHint::Unit(u) => u.name().to_string(),
            _ => String::new(),
        },
        summary: String::new(),
    };
    e.fields = d.fields.iter().map(field).collect();
    let short = e.id.rsplit_once("::").map_or(e.id.as_str(), |(_, n)| n);
    for (n, item) in items.iter().enumerate() {
        let at = |m: String| located(path, &luna_data::Diagnostic::new(item.at, &m));
        if let Some(first) = items[..n].iter().find(|i| i.name == item.name) {
            let (a, b) = (first.at, item.at);
            errors.push(at(format!(
                "field \"{}\" is described twice: at {}:{} and {}:{}",
                item.name, a.line, a.col, b.line, b.col
            )));
            continue;
        }
        match e.fields.iter_mut().find(|f| f.name == item.name) {
            Some(f) => f.summary.clone_from(&item.text),
            None => {
                let names: Vec<&str> = d.fields.iter().map(|f| f.name.as_str()).collect();
                errors.push(at(format!(
                    "{short} has no field \"{}\"; its fields: {}",
                    item.name,
                    names.join(", ")
                )));
            }
        }
    }
}

/// Translation `id` of table directory `dir`, read from its table `table`: of the entry of `docs`
/// with that id whose file is in `dir` (an operation, a component or a channel). Else every rule
/// it breaks, each at its key's position or (`None`) at its id's.
#[cfg(not(target_arch = "wasm32"))]
fn translation(
    id: &str,
    table: &luna_data::Table,
    dir: &str,
    docs: &Parsed,
) -> Result<Translation, Vec<(Option<luna_data::Pos>, String)>> {
    use luna_data::{Pos, Value as Model};
    let in_dir = |path: &String| docs_dir(path) == dir;
    let here = docs.files.iter().any(|(i, path)| i == id && in_dir(path));
    let english = (docs.entries.iter()).find(|e| here && e.id == id);
    let Some(e) = english else {
        let elsewhere = docs.files.iter().find(|(i, _)| i == id);
        let own = docs.files.iter().filter(|(_, path)| in_dir(path));
        let near = own.min_by_key(|(i, _)| crate::capability::edit_distance(id, i));
        let why = match (elsewhere, near) {
            (Some((_, path)), _) => {
                let other = docs_dir(path);
                format!("{dir} documents no \"{id}\"; {other} does: translate it in its table")
            }
            (None, Some((n, _))) => format!("{dir} documents no \"{id}\"; nearest: {n}"),
            (None, None) => format!("{dir} documents no \"{id}\""),
        };
        return Err(vec![(None, why)]);
    };
    let mut keys = Vec::new();
    flatten("", table, &mut keys);
    let source = source_of(e);
    let operation = e.kind == "operation";
    let short = id.rsplit_once("::").map_or(id, |(_, n)| n);
    // `fields.<name>`'s name, for a component or channel.
    let field = |path: &str| {
        let name = path.strip_prefix("fields.")?;
        (!operation && !name.contains('.')).then_some(name.to_string())
    };
    let mut problems: Vec<(Option<Pos>, String)> = Vec::new();
    // Each key with its position, its value's and its text.
    let mut held: Vec<(String, Pos, Pos, Held)> = Vec::new();
    for (path, key_at, item) in keys.iter() {
        let list = match path.as_str() {
            "keywords" => true,
            "steps" if operation => true,
            "summary" | "details" | "source" => false,
            "goal" if operation => false,
            _ if example_number(path).is_some() || field(path).is_some() => false,
            _ => {
                let (a, takes) = match operation {
                    true => (
                        "an",
                        "summary, keywords, details, goal, steps, examples.<n>.title and source",
                    ),
                    false => (
                        "a",
                        "summary, keywords, details, fields.<name>, examples.<n>.title and source",
                    ),
                };
                let kind = &e.kind;
                let m = format!("{id} is {a} {kind}; its translation takes {takes}, not {path}");
                problems.push((Some(*key_at), m));
                continue;
            }
        };
        let text = match (&item.value, list) {
            (Model::String(s), false) => Held::One(s.clone()),
            (Model::Array(a), true) if a.iter().all(|i| i.as_str().is_some()) => {
                let strings = a
                    .iter()
                    .map(|i| (i.as_str().unwrap_or("").to_string(), i.at));
                Held::List(strings.collect())
            }
            (_, false) => {
                problems.push((Some(*key_at), format!("{path} is a string")));
                continue;
            }
            (_, true) => {
                problems.push((Some(*key_at), format!("{path} is a list of strings")));
                continue;
            }
        };
        // `""` translates nothing: a key left out serves its English, but `summary` and
        // `source` are never left out.
        let empty = match (&text, path.as_str()) {
            (Held::List(l), _) if l.iter().any(|x| x.0.is_empty()) => Some(format!(
                "{path} holds an empty string, which translates nothing; write it, or leave the \
                 key out to serve its English"
            )),
            (Held::List(l), _) if !l.is_empty() => None,
            (Held::One(s), _) if !s.is_empty() => None,
            (_, "summary") => {
                Some("summary is empty; write it, since every translation has one".into())
            }
            (_, "source") => Some(format!(
                "source is empty; the English hashes to \"{source}\""
            )),
            _ => Some(format!(
                "{path} is empty; leave a key out to serve its English"
            )),
        };
        if let Some(m) = empty {
            problems.push((Some(*key_at), m));
            continue;
        }
        held.push((path.clone(), *key_at, item.at, text));
    }
    let written = |key: &str| keys.iter().any(|k| k.0 == key);
    let one = |key: &str| {
        held.iter().find_map(|(k, key_at, _, t)| match t {
            Held::One(s) if k == key => Some((s.as_str(), *key_at)),
            _ => None,
        })
    };
    if !written("summary") {
        problems.push((None, "summary is missing".into()));
    }
    let hex = |s: &str| s.len() == 16 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let written_source = one("source");
    match written_source {
        None if !written("source") => {
            let m = format!("source is missing; the English hashes to \"{source}\"");
            problems.push((None, m));
        }
        Some((s, at)) if !hex(s) => {
            let m =
                format!("source is 16 lower-case hex digits; the English hashes to \"{source}\"");
            problems.push((Some(at), m));
        }
        _ => {}
    }
    // A stale translation's key whose English has no text any more is neither served nor
    // failed: its translator drops it when updating the entry.
    let fresh = written_source.is_some_and(|(s, _)| s == source);
    let mut t = Translation {
        source: written_source.map_or(String::new(), |(s, _)| s.to_string()),
        ..Default::default()
    };
    let tr = &mut t.entry;
    (tr.id, tr.kind) = (id.to_string(), e.kind.clone());
    tr.examples = vec![DocExample::default(); e.examples.len()];
    // Each field compared with its English when fresh: what it is called, where, both texts.
    let mut compared: Vec<(String, Pos, &str, &str)> = Vec::new();
    for (path, key_at, at, text) in &held {
        let number = example_number(path);
        let lacks = match path.as_str() {
            "goal" if e.goal.is_empty() => Some(format!("{id}'s English has no goal")),
            "details" if e.details.is_empty() => Some(format!("{id}'s English has no details")),
            "steps" if e.steps.is_empty() => Some(format!("{id}'s English has no steps")),
            _ => match (number, field(path)) {
                (Some(n), _) if n > e.examples.len() => Some(format!(
                    "{id}'s English has no example {n}; it has {}",
                    e.examples.len()
                )),
                (Some(n), _) if e.examples[n - 1].title.is_empty() => {
                    Some(format!("{id}'s English example {n} has no title"))
                }
                (_, Some(name)) if described(e, &name).is_none() => {
                    let names: Vec<&str> = (e.fields.iter())
                        .filter(|f| !f.summary.is_empty())
                        .map(|f| f.name.as_str())
                        .collect();
                    let names = match names.is_empty() {
                        true => "none".to_string(),
                        false => names.join(", "),
                    };
                    Some(format!(
                        "{short}'s English describes no field \"{name}\"; it describes {names}"
                    ))
                }
                _ => None,
            },
        };
        if let Some(m) = lacks {
            if fresh {
                problems.push((Some(*key_at), m));
            }
            continue;
        }
        // A multi-line string's line end before its closing quotes is not part of its text.
        let block = text.one().strip_suffix('\n').unwrap_or(text.one());
        match path.as_str() {
            "summary" => {
                tr.summary = text.one().to_string();
                compared.push(("the summary".into(), *at, &e.summary, text.one()));
            }
            "keywords" => tr.keywords = text.all(),
            "goal" => {
                tr.goal = block.to_string();
                compared.push(("the goal".into(), *at, &e.goal, block));
            }
            "details" => {
                tr.details = block.to_string();
                compared.push(("the details".into(), *at, &e.details, block));
            }
            "steps" => {
                tr.steps = text.all();
                if fresh && tr.steps.len() != e.steps.len() {
                    let (n, m) = (tr.steps.len(), e.steps.len());
                    problems.push((Some(*key_at), format!("{n} steps; its English has {m}")));
                }
                if let Held::List(l) = text {
                    for (n, ((zh, at), en)) in l.iter().zip(&e.steps).enumerate() {
                        compared.push((format!("step {}", n + 1), *at, en, zh));
                    }
                }
            }
            _ => {
                if let Some(n) = number {
                    tr.examples[n - 1].title = text.one().to_string();
                    let en = &e.examples[n - 1].title;
                    compared.push((format!("example {n}'s title"), *at, en, text.one()));
                } else if let Some(name) = field(path) {
                    let en = described(e, &name).unwrap_or("");
                    compared.push((format!("field {name}"), *at, en, text.one()));
                    let summary = text.one().to_string();
                    tr.fields.push(DocField {
                        name,
                        summary,
                        ..Default::default()
                    });
                }
            }
        }
    }
    if fresh {
        if let Some((_, at)) = one("summary").filter(|(s, _)| s.chars().count() > 160) {
            problems.push((Some(at), "summary is longer than 160 characters".into()));
        }
        for (field, at, en, zh) in &compared {
            problems.extend(
                differences(field, en, zh)
                    .into_iter()
                    .map(|m| (Some(*at), m)),
            );
        }
    }
    match problems.is_empty() {
        true => Ok(t),
        false => Err(problems),
    }
}

/// The description entry `e` gives its field `name`, if it describes it.
#[cfg(not(target_arch = "wasm32"))]
fn described<'a>(e: &'a DocEntry, name: &str) -> Option<&'a str> {
    let f = e
        .fields
        .iter()
        .find(|f| f.name == name && !f.summary.is_empty());
    f.map(|f| f.summary.as_str())
}

/// How the code spans (compared as sets with counts) and the link targets of `field`'s
/// translation `zh` differ from its English `en`.
#[cfg(not(target_arch = "wasm32"))]
fn differences(field: &str, en: &str, zh: &str) -> Vec<String> {
    let (en, zh) = (markdown::spans(en), markdown::spans(zh));
    let mut out = Vec::new();
    let kinds = [
        ("the code span", "the code span", &en.0, &zh.0),
        ("the link to", "a link to", &en.1, &zh.1),
    ];
    for (lacks, has, en, zh) in kinds {
        let count = |list: &Vec<String>, x: &String| list.iter().filter(|y| *y == x).count();
        let mut seen = std::collections::BTreeSet::new();
        for x in en.iter().filter(|x| seen.insert(*x)) {
            if count(zh, x) < count(en, x) {
                out.push(format!("{field} lacks {lacks} {x}"));
            }
        }
        for x in zh.iter().filter(|x| seen.insert(*x)) {
            out.push(format!("{field} has {has} {x}, which its English has not"));
        }
    }
    out
}

/// The English an entry's translation is made from: its text under the keys a translation uses,
/// empty fields left out (`summary`, `details`, `keywords`, `goal`, `steps`, `fields.<name>` for
/// each described field and `examples.<n>.title`, its examples counted from 1). Example code is
/// in no translation, so it is not in the view either.
pub(crate) fn english_view(e: &DocEntry) -> Value {
    let mut view = serde_json::Map::new();
    let texts = [
        ("summary", &e.summary),
        ("details", &e.details),
        ("goal", &e.goal),
    ];
    for (key, text) in texts.into_iter().filter(|(_, t)| !t.is_empty()) {
        view.insert(key.into(), json!(text));
    }
    for (key, list) in [("keywords", &e.keywords), ("steps", &e.steps)] {
        if !list.is_empty() {
            view.insert(key.into(), json!(list));
        }
    }
    let titled = (e.examples.iter().enumerate()).filter(|(_, x)| !x.title.is_empty());
    let examples: serde_json::Map<String, Value> = titled
        .map(|(n, x)| ((n + 1).to_string(), json!({ "title": x.title })))
        .collect();
    if !examples.is_empty() {
        view.insert("examples".into(), Value::Object(examples));
    }
    let fields: serde_json::Map<String, Value> = (e.fields.iter())
        .filter(|f| !f.summary.is_empty())
        .map(|f| (f.name.clone(), json!(f.summary)))
        .collect();
    if !fields.is_empty() {
        view.insert("fields".into(), Value::Object(fields));
    }
    Value::Object(view)
}

/// Translation `t` in the table form a pack holds: the text it translates under the keys of an
/// English view (example titles, no code), and its `source`.
pub(crate) fn table(t: &Translation) -> Value {
    let text = DocEntry {
        kind: String::new(),
        ..t.entry.clone()
    };
    let mut table = english_view(&text);
    table["source"] = json!(t.source);
    table
}

/// The `source` a translation of `e` made now writes: the FNV-1a 64 hash of its English view, as
/// 16 lower-case hex digits.
pub(crate) fn source_of(e: &DocEntry) -> String {
    let view = luna_data::json::from_value(&english_view(e)).expect("the view holds only text");
    format!("{:016x}", view.hash64())
}

/// `e` as served with translation `t` (or in English without one): each field `t` holds replaces
/// the English one, example code stays English, and `lang` and `stale` say what was served.
fn served(e: &DocEntry, t: Option<&Translation>) -> DocEntry {
    let mut out = e.clone();
    out.lang = "en".into();
    let Some(t) = t else {
        return out;
    };
    let tr = &t.entry;
    for (to, from) in [
        (&mut out.summary, &tr.summary),
        (&mut out.details, &tr.details),
        (&mut out.goal, &tr.goal),
    ] {
        if !from.is_empty() {
            to.clone_from(from);
        }
    }
    for (to, from) in [
        (&mut out.keywords, &tr.keywords),
        (&mut out.steps, &tr.steps),
    ] {
        if !from.is_empty() {
            to.clone_from(from);
        }
    }
    for (x, title) in out
        .examples
        .iter_mut()
        .zip(tr.examples.iter().map(|x| &x.title))
    {
        if !title.is_empty() {
            x.title.clone_from(title);
        }
    }
    // A described field keeps its type and unit, and takes its translated description.
    for f in out.fields.iter_mut().filter(|f| !f.summary.is_empty()) {
        if let Some(t) = tr.fields.iter().find(|t| t.name == f.name) {
            f.summary.clone_from(&t.summary);
        }
    }
    out.lang.clone_from(&t.lang);
    out.stale = t.source != source_of(e);
    out
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    entry: Vec<DocEntry>,
}

/// Parses one doc file (`[docs]`, then an `[entry]` section per entry); checks each entry's
/// kind and that `id` and `summary` are set.
pub fn parse_doc_file(text: &str) -> Result<Vec<DocEntry>, String> {
    let doc = luna_format::parse(text).map_err(|e| e.to_string())?;
    if doc.sections.first().is_none_or(|s| s.kind != "docs") {
        return Err("a doc file starts with `[docs]`".into());
    }
    let file: File = luna_format::from_document(&doc).map_err(|e| e.to_string())?;
    for e in &file.entry {
        if !luna_abi::docs::KINDS.contains(&e.kind.as_str()) {
            return Err(format!("entry `{}`: unknown kind `{}`", e.id, e.kind));
        }
        if e.id.is_empty() || e.summary.trim().is_empty() {
            return Err(format!("entry `{}`: `id` and `summary` are required", e.id));
        }
        if e.kind == "operation" {
            return Err(format!(
                "entry `{}`: an operation is a Markdown file, docs/<name>.md, its keys in TOML \
                 front matter between `+++` lines",
                e.id
            ));
        }
        if e.kind == "component" || e.kind == "channel" {
            let name = e.id.rsplit_once("::").map_or(e.id.as_str(), |(_, n)| n);
            return Err(format!(
                "entry `{}`: a {} is a Markdown file, docs/{}/{name}.md, its keys in TOML front \
                 matter between `+++` lines",
                e.id, e.kind, e.kind
            ));
        }
    }
    Ok(file.entry)
}

pub(crate) enum Text {
    /// Embedded, at this path under the docs root.
    Embedded(&'static str, &'static str),
    /// A hot module's file.
    // A browser has no files to read.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    File(PathBuf),
}

impl Text {
    fn name(&self) -> Cow<'_, str> {
        match self {
            Text::Embedded(path, _) => Cow::Borrowed(path),
            Text::File(path) => path.to_string_lossy(),
        }
    }
}

struct ModuleDocs {
    module: String,
    files: Vec<Text>,
    /// The descriptors its component and channel files are joined with.
    declared: Vec<(&'static str, ComponentDesc)>,
    /// Parsed on first use.
    parsed: Option<Parsed>,
}

/// A module's docs, parsed: its entries, their translations and why some of its files did not
/// load.
#[derive(Default)]
pub(crate) struct Parsed {
    pub(crate) entries: Vec<DocEntry>,
    pub(crate) translations: Vec<Translation>,
    /// Its Markdown files (operations', components' and channels'), by the id each holds: empty
    /// for one that did not parse.
    pub(crate) files: Vec<(String, String)>,
    /// The component and channel files naming nothing registered, as `(kind, id, path)`: not
    /// served, kept for the check.
    pub(crate) unjoined: Vec<(String, String, String)>,
    pub(crate) errors: Vec<String>,
}

impl Parsed {
    pub(crate) fn translation(&self, id: &str, lang: &str) -> Option<&Translation> {
        (self.translations.iter()).find(|t| t.lang == lang && t.entry.id == id)
    }
}

/// The entries of the loaded modules, and the index over them.
#[derive(Default)]
pub(crate) struct DocStore {
    root: Option<PathBuf>,
    /// A packed project's docs as JSON, by module (`luna.scene`: its operations) and by module
    /// and language (`luna.scene.zh-CN`: its translations): they replace the modules'
    /// Markdown.
    packed: Option<HashMap<String, String>>,
    modules: Vec<ModuleDocs>,
    version: u64,
    /// Built for this docs version and catalog version.
    index: Option<(u64, u64, Index)>,
}

impl DocStore {
    /// Adds `module`'s doc files, its component and channel files joined with the descriptors
    /// of `registry`.
    pub(crate) fn insert(&mut self, module: &str, files: Vec<Text>, registry: &Registry) {
        self.remove(module);
        self.modules.push(ModuleDocs {
            module: module.to_string(),
            declared: declared(&files, registry),
            files,
            parsed: None,
        });
        self.version += 1;
    }

    /// Joins `module`'s component and channel files again, with what `registry` holds now.
    pub(crate) fn declare(&mut self, module: &str, registry: &Registry) {
        if let Some(m) = self.modules.iter_mut().find(|m| m.module == module) {
            (m.declared, m.parsed) = (declared(&m.files, registry), None);
            self.version += 1;
        }
    }

    pub(crate) fn remove(&mut self, module: &str) {
        self.modules.retain(|m| m.module != module);
        self.version += 1;
    }

    pub(crate) fn set_root(&mut self, root: Option<PathBuf>) {
        self.root = root;
        self.modules.iter_mut().for_each(|m| m.parsed = None);
        self.version += 1;
    }

    pub(crate) fn set_packed(&mut self, operations: HashMap<String, String>) {
        self.packed = Some(operations);
        self.modules.iter_mut().for_each(|m| m.parsed = None);
        self.version += 1;
    }

    /// `(module, docs)` of every loaded module, parsing what was not parsed yet.
    pub(crate) fn modules(&mut self) -> impl Iterator<Item = (&str, &Parsed)> {
        let names: std::collections::HashSet<String> =
            self.modules.iter().map(|m| m.module.clone()).collect();
        let todo: Vec<&mut ModuleDocs> = self
            .modules
            .iter_mut()
            .filter(|m| m.parsed.is_none())
            .collect();
        let (root, packed) = (self.root.as_deref(), self.packed.as_ref());
        let parsed = par_map(&todo, |m| {
            let Some(packed) = packed else {
                return parse_files(m, root, true);
            };
            let mut docs = parse_files(m, root, false);
            let json = packed.get(&m.module).map_or("[]", String::as_str);
            match serde_json::from_str::<Vec<DocEntry>>(json) {
                Ok(operations) => docs.entries.extend(operations),
                Err(e) => (docs.errors).push(format!("docs/{}.json in the pack: {e}", m.module)),
            }
            // `<module>.<lang>` holds translations, unless it names a loaded module itself.
            for (key, json) in packed.iter().filter(|(k, _)| !names.contains(*k)) {
                let lang = key
                    .strip_prefix(m.module.as_str())
                    .and_then(|r| r.strip_prefix('.'));
                let Some(lang) = lang.filter(|l| crate::lang::parse(l).is_ok_and(|c| c == *l))
                else {
                    continue;
                };
                match packed_translations(lang, json, &docs.entries) {
                    Ok(t) => docs.translations.extend(t),
                    Err(e) => docs
                        .errors
                        .push(format!("docs/{key}.json in the pack: {e}")),
                }
            }
            docs
        });
        // Nothing else reads them at run time: a file that did not load says so here.
        let errors = parsed.iter().flat_map(|p| &p.errors);
        errors.for_each(|e| eprintln!("{e}"));
        todo.into_iter()
            .zip(parsed)
            .for_each(|(m, p)| m.parsed = Some(p));
        let modules = self.modules.iter();
        modules.map(|m| (m.module.as_str(), m.parsed.as_ref().unwrap()))
    }

    /// `module`'s docs, parsed.
    pub(crate) fn module(&mut self, module: &str) -> Option<&Parsed> {
        self.modules().find(|(m, _)| *m == module).map(|(_, p)| p)
    }

    /// The language `tag` asks for among those the store serves (English, and every language a
    /// loaded translation is in), as `lang::resolve` resolves it; English without a tag.
    fn lang(&mut self, tag: Option<&str>) -> Result<String, CapError> {
        let Some(tag) = tag else {
            return Ok("en".into());
        };
        let mut langs: Vec<String> = self
            .modules()
            .flat_map(|(_, d)| d.translations.iter().map(|t| t.lang.clone()))
            .collect();
        langs.sort();
        langs.dedup();
        crate::lang::resolve(tag, &langs).map_err(|e| CapError::InvalidArgs(e.0))
    }

    /// `entry` of `module` served in `lang`.
    fn serve(&mut self, module: &str, entry: &DocEntry, lang: &str) -> DocEntry {
        let docs = self.module(module);
        served(entry, docs.and_then(|d| d.translation(&entry.id, lang)))
    }

    fn index(&mut self, caps: &CapabilityRegistry) -> &Index {
        let fresh = |i: &(u64, u64, Index)| i.0 == self.version && i.1 == caps.version();
        if !self.index.as_ref().is_some_and(fresh) {
            let (version, index) = (self.version, Index::new(self.modules(), caps));
            self.index = Some((version, caps.version(), index));
        }
        &self.index.as_ref().unwrap().2
    }

    /// The entry with this id (a capability alias reaches its capability's entry), with its
    /// module.
    fn find(&mut self, caps: &CapabilityRegistry, id: &str) -> Option<(String, DocEntry)> {
        let id = caps.get(id).map_or(id, |d| d.id.as_str());
        let found = self.modules().find_map(|(m, docs)| {
            let e = docs.entries.iter().find(|e| e.id == id)?;
            Some((m.to_string(), e.clone()))
        });
        found.or_else(|| {
            caps.get(id)
                .map(|d| (d.module.clone(), capability_entry(d)))
        })
    }
}

/// The translations a pack holds as `docs/<module>.<lang>.json`, in the table form `table`
/// writes, of the module's `english` entries. An example's number must be one of its English
/// entry's, counted from 1.
fn packed_translations(
    lang: &str,
    json: &str,
    english: &[DocEntry],
) -> Result<Vec<Translation>, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Table {
        #[serde(default)]
        summary: String,
        #[serde(default)]
        details: String,
        #[serde(default)]
        keywords: Vec<String>,
        #[serde(default)]
        goal: String,
        #[serde(default)]
        steps: Vec<String>,
        #[serde(default)]
        examples: std::collections::BTreeMap<usize, Title>,
        #[serde(default)]
        fields: std::collections::BTreeMap<String, String>,
        source: String,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Title {
        title: String,
    }
    let tables: HashMap<String, Table> = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let translation = |(id, t): (String, Table)| {
        let of = english.iter().find(|e| e.id == id);
        let count = of.map_or(0, |e| e.examples.len());
        if let Some(n) = t.examples.keys().find(|n| **n == 0 || **n > count) {
            return Err(format!(
                "`{id}` titles examples.{n}, but its English has {count} examples, counted from 1"
            ));
        }
        let mut examples = vec![DocExample::default(); count];
        t.examples
            .into_iter()
            .for_each(|(n, x)| examples[n - 1].title = x.title);
        let entry = DocEntry {
            id,
            summary: t.summary,
            details: t.details,
            keywords: t.keywords,
            goal: t.goal,
            steps: t.steps,
            examples,
            fields: (t.fields.into_iter())
                .map(|(name, summary)| DocField {
                    name,
                    summary,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        Ok(Translation {
            lang: lang.to_string(),
            entry,
            source: t.source,
        })
    };
    tables.into_iter().map(translation).collect()
}

fn capability_entry(d: &CapabilityDesc) -> DocEntry {
    DocEntry {
        id: d.id.clone(),
        kind: "capability".into(),
        summary: d.summary.clone(),
        since: d.since.clone(),
        ..Default::default()
    }
}

/// Whether doc file `name` is Markdown or a translation table.
fn markdown_or_table(name: &str) -> bool {
    name.ends_with(".md") || name.ends_with(".docs.toml")
}

/// Parses a module's doc files; its Markdown files and translation tables only with
/// `markdown`. Files that do not load are in its `errors`.
fn parse_files(m: &ModuleDocs, root: Option<&Path>, markdown: bool) -> Parsed {
    let files = &m.files;
    let mut docs = Parsed::default();
    #[cfg(not(target_arch = "wasm32"))]
    let mut texts: Vec<(String, String)> = Vec::new();
    // The browser reads no Markdown or TOML: its operations and translations come from the pack.
    let markdown = markdown && cfg!(not(target_arch = "wasm32"));
    for f in files
        .iter()
        .filter(|f| markdown || !markdown_or_table(&f.name()))
    {
        let (name, text): (Cow<str>, Option<Cow<str>>) = match f {
            Text::Embedded(path, text) => {
                let on_disk = root.and_then(|r| read(&r.join(path)));
                (
                    Cow::Borrowed(*path),
                    Some(on_disk.map_or(Cow::Borrowed(*text), Cow::Owned)),
                )
            }
            Text::File(path) => (
                path.display().to_string().into(),
                read(path).map(Cow::Owned),
            ),
        };
        let Some(text) = text else {
            docs.errors.push(format!("doc file {name}: cannot be read"));
            continue;
        };
        #[cfg(not(target_arch = "wasm32"))]
        if markdown_or_table(&name) {
            texts.push((name.into_owned(), text.into_owned()));
            continue;
        }
        match parse_doc_file(&text) {
            Ok(e) => docs.entries.extend(e),
            Err(e) => docs.errors.push(format!("doc file {name}: {e}")),
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    markdown_and_tables(texts, &m.declared, &mut docs);
    docs
}

/// Reads `(name, text)` Markdown files and translation tables into `docs`: every `*.md` of a
/// kind directory (`component/`, `channel/`) a reference doc joined with its descriptor among
/// `declared`, every other `*.md` an operation, whatever its name, and every `<lang>.docs.toml`
/// the translations of the entries read from its directory.
#[cfg(not(target_arch = "wasm32"))]
fn markdown_and_tables(
    files: Vec<(String, String)>,
    declared: &[(&str, ComponentDesc)],
    docs: &mut Parsed,
) {
    let (tables, markdown): (Vec<_>, Vec<_>) = files
        .iter()
        .partition(|(name, _)| name.ends_with(".docs.toml"));
    for (name, text) in markdown {
        let Some(kind) = reference_kind(name) else {
            match parse_operation(text) {
                Ok(e) => {
                    docs.files.push((e.id.clone(), name.clone()));
                    docs.entries.push(e);
                }
                Err(found) => docs.errors.extend(found.iter().map(|d| located(name, d))),
            }
            continue;
        };
        let (mut e, items) = match parse_reference(text, kind) {
            Ok(read) => read,
            Err(found) => {
                docs.files.push((String::new(), name.clone()));
                docs.errors.extend(found.iter().map(|d| located(name, d)));
                continue;
            }
        };
        // The file is named for the part of its id after `::`.
        let own = e.id.rsplit_once("::").map_or(e.id.as_str(), |(_, n)| n);
        if split_dir(name).1 != format!("{own}.md") {
            docs.files.push((e.id.clone(), name.clone()));
            docs.errors.push(format!(
                "doc file {name}: it holds `{}`: name it {kind}/{own}.md",
                e.id
            ));
            continue;
        }
        match declared.iter().find(|(k, d)| *k == kind && d.name == e.id) {
            Some((_, d)) => {
                join(&mut e, d, &items, name, &mut docs.errors);
                docs.files.push((e.id.clone(), name.clone()));
                docs.entries.push(e);
            }
            None => (docs.unjoined).push((kind.to_string(), e.id, name.clone())),
        }
    }
    for (name, text) in tables {
        let (translations, errors) = read_table(name, text, docs);
        docs.translations.extend(translations);
        docs.errors.extend(errors);
    }
}

/// `doc file <path>:<line>:<col>: <message>`.
#[cfg(not(target_arch = "wasm32"))]
fn located(path: &str, d: &luna_data::Diagnostic) -> String {
    match d.at {
        luna_data::Where::Pos(p) if p != luna_data::Pos::NONE => format!("doc file {path}:{d}"),
        _ => format!("doc file {path}: {d}"),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

#[cfg(target_arch = "wasm32")]
fn read(_: &Path) -> Option<String> {
    None
}

/// The `*.luna` and `*.md` files and the translation tables of a hot or script module's doc
/// directory, and the `*.md` files of its kind directories, sorted by path.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn dir_files(dir: &Path) -> Vec<Text> {
    let listed = |dir: &Path| -> Vec<PathBuf> {
        let read = std::fs::read_dir(dir).into_iter().flatten();
        read.filter_map(|e| Some(e.ok()?.path())).collect()
    };
    let name = |p: &PathBuf| {
        p.file_name()
            .map_or(String::new(), |n| n.to_string_lossy().into())
    };
    let mut paths: Vec<PathBuf> = listed(dir)
        .into_iter()
        .filter(|p| name(p).ends_with(".luna") || markdown_or_table(&name(p)))
        .collect();
    for kind in luna_abi::docs::FILE_KINDS {
        let md = listed(&dir.join(kind)).into_iter();
        paths.extend(md.filter(|p| name(p).ends_with(".md")));
    }
    paths.sort();
    paths.into_iter().map(Text::File).collect()
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn dir_files(_: &Path) -> Vec<Text> {
    Vec::new()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchArgs {
    query: String,
    module: Option<String>,
    /// One kind or a list of kinds.
    kind: Option<Value>,
    since: Option<String>,
    limit: Option<usize>,
    /// A BCP 47 tag; hits are served in the language it resolves to.
    lang: Option<String>,
}

const DEFAULT_LIMIT: usize = 8;
const MAX_LIMIT: usize = 50;

/// `docs.search`: `{hits: [{id, kind, module, title, summary, score, lang, stale?}], total}`.
pub(crate) fn search(
    store: &mut DocStore,
    caps: &CapabilityRegistry,
    args: Value,
) -> Result<Value, CapError> {
    let a: SearchArgs =
        serde_json::from_value(args).map_err(|e| CapError::InvalidArgs(e.to_string()))?;
    let kinds: Vec<String> = match a.kind {
        None => Vec::new(),
        Some(Value::String(k)) => vec![k],
        Some(k) => serde_json::from_value(k).map_err(|e| CapError::InvalidArgs(e.to_string()))?,
    };
    if let Some(k) = kinds
        .iter()
        .find(|k| !luna_abi::docs::KINDS.contains(&k.as_str()))
    {
        let all = luna_abi::docs::KINDS.join(", ");
        return Err(CapError::InvalidArgs(format!(
            "unknown kind `{k}`; kinds: {all}"
        )));
    }
    let lang = store.lang(a.lang.as_deref())?;
    let hits = store.index(caps).search(&a.query, &lang, |e| {
        (kinds.is_empty() || kinds.contains(&e.kind))
            && a.module
                .as_ref()
                .is_none_or(|m| e.module == *m || e.area() == m)
            && a.since
                .as_ref()
                .is_none_or(|s| !e.since.is_empty() && !older(&e.since, s))
    });
    let total = hits.len();
    // A listing (empty query) is never cut: the docs browser shows whole modules and kinds.
    let limit = match a.query.trim() {
        "" => total,
        _ => a.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT),
    };
    let hits: Vec<Value> = hits.into_iter().take(limit).collect();
    Ok(json!({ "hits": hits, "total": total }))
}

/// `items` mapped by `f`, in order, on rayon's pool where there are threads: parsing and
/// indexing every module's docs is the first search's cost.
#[cfg(not(target_arch = "wasm32"))]
fn par_map<T: Sync, U: Send>(items: &[T], f: impl Fn(&T) -> U + Sync + Send) -> Vec<U> {
    use rayon::prelude::*;
    items.par_iter().map(f).collect()
}

#[cfg(target_arch = "wasm32")]
fn par_map<T, U>(items: &[T], f: impl Fn(&T) -> U) -> Vec<U> {
    items.iter().map(f).collect()
}

/// Whether version `a` comes before `b`, comparing dot-separated numbers.
fn older(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> { v.split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    parts(a) < parts(b)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetArgs {
    id: String,
    lang: Option<String>,
}

/// `docs.get`: `{entry, module, capability?, refs?}`, the entry and its refs in the language
/// `lang` resolves to, the capability's descriptor in English.
pub(crate) fn get(
    store: &mut DocStore,
    caps: &CapabilityRegistry,
    args: Value,
) -> Result<Value, CapError> {
    let a: GetArgs =
        serde_json::from_value(args).map_err(|e| CapError::InvalidArgs(e.to_string()))?;
    let lang = store.lang(a.lang.as_deref())?;
    let Some((module, entry)) = store.find(caps, &a.id) else {
        let near = store.index(caps).closest(&a.id, 3);
        return Err(CapError::NotFound(format!(
            "no doc entry `{}`; closest: {}",
            a.id,
            near.join(", ")
        )));
    };
    let mut entry = store.serve(&module, &entry, &lang);
    let cap = caps.get(&entry.id);
    if entry.deprecated.is_none() {
        entry.deprecated = cap.and_then(|d| d.deprecated.clone());
    }
    let mut out = json!({ "entry": entry, "module": module });
    if let Some(d) = cap {
        out["capability"] = d.to_json();
    }
    if !entry.refs.is_empty() {
        let found: Vec<(String, DocEntry)> = entry
            .refs
            .iter()
            .filter_map(|r| store.find(caps, r))
            .collect();
        let refs: Vec<DocEntry> = (found.iter())
            .map(|(m, e)| store.serve(m, e, &lang))
            .collect();
        out["refs"] = json!(refs);
    }
    Ok(out)
}

/// Lowercase terms: alphanumeric runs split at `.`, `_`, `-`, `:` and camelCase; CJK runs
/// become overlapping character bigrams (a lone CJK character stays a unigram).
pub fn tokenize(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut word = String::new();
    let mut cjk: Vec<char> = Vec::new();
    for (i, &c) in chars.iter().enumerate() {
        if is_cjk(c) {
            flush_word(&mut word, &mut out);
            cjk.push(c);
            continue;
        }
        flush_cjk(&mut cjk, &mut out);
        if !c.is_alphanumeric() {
            flush_word(&mut word, &mut out);
            continue;
        }
        if c.is_uppercase() && i > 0 {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
            if prev.is_lowercase() || prev.is_ascii_digit() || (prev.is_uppercase() && next_lower) {
                flush_word(&mut word, &mut out);
            }
        }
        word.extend(c.to_lowercase());
    }
    flush_word(&mut word, &mut out);
    flush_cjk(&mut cjk, &mut out);
    out
}

fn flush_word(word: &mut String, out: &mut Vec<String>) {
    if !word.is_empty() {
        out.push(std::mem::take(word));
    }
}

fn flush_cjk(run: &mut Vec<char>, out: &mut Vec<String>) {
    match run.len() {
        0 => {}
        1 => out.push(run[0].to_string()),
        _ => out.extend(run.windows(2).map(|w| w.iter().collect())),
    }
    run.clear();
}

pub(crate) fn is_cjk(c: char) -> bool {
    matches!(c,
        '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}'
        | '\u{f900}'..='\u{faff}' | '\u{ac00}'..='\u{d7af}' | '\u{20000}'..='\u{2ffff}')
}

const ID_BOOST: f64 = 3.0;
const TITLE_BOOST: f64 = 3.0;
const KEYWORD_BOOST: f64 = 2.0;
const SUMMARY_BOOST: f64 = 2.0;
const PARAM_BOOST: f64 = 1.5;
const BODY_BOOST: f64 = 1.0;
/// An operation is what an agent doing a task needs, so its score counts this much more than a
/// reference entry's (a C or host function, a component) matching the same words.
const OPERATION_BOOST: f64 = 1.5;
const K1: f64 = 1.2;
const B: f64 = 0.75;

pub(crate) struct Indexed {
    id: String,
    kind: String,
    module: String,
    /// A capability's title, else the id.
    title: String,
    summary: String,
    since: String,
    /// The entry or its capability is deprecated; it ranks after every other hit.
    deprecated: bool,
    /// `en`, or a translation's language.
    lang: String,
    /// A translation made from English that has changed since.
    stale: bool,
    /// Field-boosted term frequencies.
    tf: HashMap<String, f64>,
    len: f64,
}

impl Indexed {
    /// Its id, kind, module, title, since and deprecation, without terms.
    fn clone_head(&self) -> Indexed {
        Indexed {
            id: self.id.clone(),
            kind: self.kind.clone(),
            module: self.module.clone(),
            title: self.title.clone(),
            summary: String::new(),
            since: self.since.clone(),
            deprecated: self.deprecated,
            lang: String::new(),
            stale: false,
            tf: HashMap::new(),
            len: 0.0,
        }
    }

    /// The first segment of the id: a capability's area.
    fn area(&self) -> &str {
        self.id.split('.').next().unwrap_or("")
    }

    fn add(&mut self, text: &str, boost: f64) {
        for t in tokenize(text) {
            *self.tf.entry(t).or_insert(0.0) += boost;
            self.len += boost;
        }
    }
}

/// BM25 over the loaded entries and the capabilities that have none, with per-field boosts: a
/// document per entry in English and one per translation, lengths averaged per language, rarity
/// counted per entry over its documents in every language, hits merged by entry.
pub(crate) struct Index {
    entries: Vec<Indexed>,
    /// Each translation's document, after the index in `entries` of the entry it translates.
    translated: Vec<(usize, Indexed)>,
    df: HashMap<String, usize>,
    /// The average document length per language.
    avg_len: HashMap<String, f64>,
}

impl Index {
    fn new<'a>(
        modules: impl Iterator<Item = (&'a str, &'a Parsed)>,
        caps: &CapabilityRegistry,
    ) -> Self {
        let mut work: Vec<(&str, Cow<DocEntry>, Option<&CapabilityDesc>)> = Vec::new();
        let mut translations: Vec<&Translation> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (module, docs) in modules {
            let mut won = std::collections::HashSet::new();
            for e in docs.entries.iter().filter(|e| seen.insert(e.id.as_str())) {
                let cap = (e.kind == "capability").then(|| caps.get(&e.id)).flatten();
                work.push((module, Cow::Borrowed(e), cap));
                won.insert(e.id.as_str());
            }
            // A translation goes with its module's entry: an id another module won is not its.
            translations.extend(
                docs.translations
                    .iter()
                    .filter(|t| won.contains(t.entry.id.as_str())),
            );
        }
        for (module, d) in caps.iter().filter(|(_, d)| !seen.contains(d.id.as_str())) {
            work.push((module, Cow::Owned(capability_entry(d)), Some(d)));
        }
        let entries = par_map(&work, |(module, e, cap)| indexed(module, e, *cap));
        let at: HashMap<&str, usize> = (work.iter().enumerate())
            .map(|(i, w)| (w.1.id.as_str(), i))
            .collect();
        let translated: Vec<(usize, Indexed)> = (translations.iter())
            .filter_map(|t| at.get(t.entry.id.as_str()).map(|&i| (i, t)))
            .map(|(i, t)| (i, translation_indexed(&entries[i], &work[i].1, t)))
            .collect();
        // A term is as rare as the entries it is in, in any of their languages, so the English
        // and code a translation repeats changes no English score.
        let mut df: HashMap<String, usize> = HashMap::new();
        for term in entries.iter().flat_map(|e| e.tf.keys()) {
            *df.entry(term.clone()).or_insert(0) += 1;
        }
        let mut counted = std::collections::HashSet::new();
        for (i, t) in &translated {
            let new = |term: &&String| !entries[*i].tf.contains_key(*term);
            for term in t.tf.keys().filter(new) {
                if counted.insert((*i, term.as_str())) {
                    *df.entry(term.clone()).or_insert(0) += 1;
                }
            }
        }
        let mut lengths: HashMap<String, (f64, usize)> = HashMap::new();
        for e in entries.iter().chain(translated.iter().map(|t| &t.1)) {
            let l = lengths.entry(e.lang.clone()).or_default();
            *l = (l.0 + e.len, l.1 + 1);
        }
        let avg_len = (lengths.into_iter())
            .map(|(lang, (sum, n))| (lang, sum / n as f64))
            .collect();
        Index {
            entries,
            translated,
            df,
            avg_len,
        }
    }

    /// Matching entries that pass `keep`, best first, as hit JSON in language `lang`. An entry
    /// scores its best document's score. An exact id or title match (case-insensitive) always
    /// ranks first, deprecated entries after every other hit. An empty query matches every
    /// entry, in id order.
    fn search(&self, query: &str, lang: &str, keep: impl Fn(&Indexed) -> bool) -> Vec<Value> {
        let listing = query.trim().is_empty();
        let mut terms = tokenize(query);
        terms.sort();
        terms.dedup();
        let exact = query.trim().to_lowercase();
        let n = self.entries.len() as f64;
        // A translation scores only the terms its English document lacks, so an English query
        // scores an entry the same whether or not it is translated.
        let bm25 = |e: &Indexed, english: Option<&Indexed>| {
            let avg_len = self.avg_len[&e.lang];
            let mut score = 0.0;
            for t in terms
                .iter()
                .filter(|t| english.is_none_or(|en| !en.tf.contains_key(*t)))
            {
                let Some(&tf) = e.tf.get(t) else { continue };
                let df = self.df[t] as f64;
                let idf = (1.0 + (n - df + 0.5) / (df + 0.5)).ln();
                score += idf * tf * (K1 + 1.0) / (tf + K1 * (1.0 - B + B * e.len / avg_len));
            }
            if e.kind == "operation" {
                score *= OPERATION_BOOST;
            }
            score
        };
        let mut best: Vec<f64> = vec![0.0; self.entries.len()];
        let mut shown: Vec<&Indexed> = self.entries.iter().collect();
        for (i, t) in &self.translated {
            if !listing {
                best[*i] = best[*i].max(bm25(t, Some(&self.entries[*i])));
            }
            if t.lang == lang {
                shown[*i] = t;
            }
        }
        let mut scored: Vec<(bool, f64, &Indexed)> = Vec::new();
        for (i, e) in self.entries.iter().enumerate().filter(|(_, e)| keep(e)) {
            let score = if listing {
                0.0
            } else {
                bm25(e, None).max(best[i])
            };
            let is_exact = e.id.to_lowercase() == exact || e.title.to_lowercase() == exact;
            if score > 0.0 || is_exact || listing {
                scored.push((is_exact, score, shown[i]));
            }
        }
        if listing {
            scored.sort_by(|a, b| a.2.id.cmp(&b.2.id));
        }
        // What replaces a deprecated capability (an API entry, a component, an eval example)
        // comes before it; a listing keeps id order.
        let demoted = |e: &Indexed| e.deprecated && !listing;
        scored.sort_by(|a, b| {
            (b.0.cmp(&a.0))
                .then(demoted(a.2).cmp(&demoted(b.2)))
                .then(b.1.total_cmp(&a.1))
        });
        let hit = |(_, score, e): (bool, f64, &Indexed)| {
            let mut hit = json!({ "id": e.id, "kind": e.kind, "module": e.module,
                                  "title": e.title, "summary": e.summary,
                                  "score": (score * 1000.0).round() / 1000.0, "lang": e.lang });
            if e.stale {
                hit["stale"] = json!(true);
            }
            hit
        };
        scored.into_iter().map(hit).collect()
    }

    /// Up to `n` ids ordered by edit distance to `id`.
    fn closest(&self, id: &str, n: usize) -> Vec<String> {
        let mut ids: Vec<(usize, &str)> = self
            .entries
            .iter()
            .map(|e| (crate::capability::edit_distance(id, &e.id), e.id.as_str()))
            .collect();
        ids.sort();
        ids.into_iter()
            .take(n)
            .map(|(_, id)| id.to_string())
            .collect()
    }
}

fn indexed(module: &str, e: &DocEntry, cap: Option<&CapabilityDesc>) -> Indexed {
    let mut i = Indexed {
        id: e.id.clone(),
        kind: e.kind.clone(),
        module: module.to_string(),
        title: cap.map_or(e.id.clone(), |c| c.title.clone()),
        summary: e.summary.clone(),
        since: e.since.clone(),
        deprecated: e.deprecated.is_some() || cap.is_some_and(|c| c.deprecated.is_some()),
        lang: "en".into(),
        stale: false,
        tf: HashMap::new(),
        len: 0.0,
    };
    i.add(&e.id, ID_BOOST);
    i.add(&e.keywords.join(" "), KEYWORD_BOOST);
    i.add(&e.summary, SUMMARY_BOOST);
    for f in e.params.iter().chain(&e.fields) {
        i.add(&f.name, PARAM_BOOST);
        i.add(&f.summary, PARAM_BOOST);
    }
    i.add(&e.details, BODY_BOOST);
    i.add(&e.goal, BODY_BOOST);
    i.add(&e.steps.join(" "), BODY_BOOST);
    if let Some(c) = cap {
        i.add(&c.title, TITLE_BOOST);
        i.add(&c.keywords.join(" "), KEYWORD_BOOST);
        if e.summary != c.summary {
            i.add(&c.summary, SUMMARY_BOOST);
        }
        let mut params = String::new();
        schema_params(&c.input_schema, &mut params);
        i.add(&params, PARAM_BOOST);
        i.add(&c.description, BODY_BOOST);
    }
    i
}

/// The document of translation `t` of `english` (the entry `e`'s document): its id and the
/// translation's own fields with the same boosts; the fields it leaves to English are in the
/// English document only.
fn translation_indexed(english: &Indexed, e: &DocEntry, t: &Translation) -> Indexed {
    let tr = &t.entry;
    let summary = if tr.summary.is_empty() {
        &e.summary
    } else {
        &tr.summary
    };
    let mut i = Indexed {
        summary: summary.clone(),
        lang: t.lang.clone(),
        stale: t.source != source_of(e),
        tf: HashMap::new(),
        len: 0.0,
        ..english.clone_head()
    };
    i.add(&tr.id, ID_BOOST);
    i.add(&tr.keywords.join(" "), KEYWORD_BOOST);
    i.add(&tr.summary, SUMMARY_BOOST);
    for f in &tr.fields {
        i.add(&f.summary, PARAM_BOOST);
    }
    i.add(&tr.details, BODY_BOOST);
    i.add(&tr.goal, BODY_BOOST);
    i.add(&tr.steps.join(" "), BODY_BOOST);
    i
}

/// Parameter names and descriptions from a JSON Schema, walked through nested properties.
fn schema_params(schema: &Value, out: &mut String) {
    let Some(props) = schema.get("properties").and_then(Value::as_object) else {
        return;
    };
    for (name, prop) in props {
        out.push_str(name);
        out.push(' ');
        if let Some(d) = prop.get("description").and_then(Value::as_str) {
            out.push_str(d);
            out.push(' ');
        }
        schema_params(prop, out);
        if let Some(items) = prop.get("items") {
            schema_params(items, out);
        }
    }
}

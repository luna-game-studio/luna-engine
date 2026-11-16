//! Structured docs: the operations each module ships as `docs/<name>.md`, its reference docs
//! joined with their declarations (components and channels, `docs/component/<Name>.md`, with
//! their registered descriptors; API entries, `docs/api/<table>/<entry>.md`, with the tables it
//! provides; host and C functions, `docs/host_function/<name>.md`, with `abi.json`), the entries
//! generated from its capabilities and singletons, and their translations (one table per docs
//! directory and language, `docs/<lang>.docs.toml`), loaded with the module, dropped on unload,
//! searched with BM25 and served by `docs.search` and `docs.get` in the language asked for.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use luna_ecs::{ChannelId, ComponentDesc, Registry};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{CapError, CapabilityDesc, CapabilityRegistry};

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod markdown;

/// One doc file a module embeds: its path relative to the docs root (`crates/<crate>/docs/
/// <file>.md`) and its text. With a docs root set, the file at that path is read instead.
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
/// `summary` are required.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DocEntry {
    pub id: String,
    pub kind: String,
    /// A capability's title.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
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
    /// An API entry's output record, or a host or C function's result: its type, or a
    /// paragraph on it.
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
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub see_also: Vec<String>,
    /// An operation's goal.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub goal: String,
    /// An operation's steps, in order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<String>,
    /// The entries an operation uses; `docs.get` returns them with it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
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
    pub name: String,
    #[serde(rename = "type", skip_serializing_if = "String::is_empty")]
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
    pub status: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub when: String,
}

/// `lang = "invoke"` examples are a JSON list of `{id, args}` capability calls, run in order by
/// `testing::check_docs`; `lang = "eval"` examples are `script.eval` code, which it runs when the
/// App has the script host; other languages are shown as they are. In a Markdown file it is a
/// `## Example: <title>` section's first fenced block, its info string the language.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DocExample {
    pub lang: String,
    #[serde(skip_serializing_if = "String::is_empty")]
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

/// The top-level keys of a translation of any kind. A top-level table of a translation table
/// holding one of them is an entry; one holding only tables is a dotted id written unquoted.
#[cfg(not(target_arch = "wasm32"))]
const KEYS: [&str; 13] = [
    "summary",
    "keywords",
    "title",
    "details",
    "deprecated",
    "goal",
    "steps",
    "examples",
    "fields",
    "params",
    "returns",
    "errors",
    "source",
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
    let keys: Vec<_> = model
        .as_table()
        .into_iter()
        .flat_map(|t| t.iter())
        .collect();
    // Each entry's translation is read on its own, on rayon's pool as the Markdown files are.
    let read = par_map(&keys, |(key, item)| {
        let Some(table) = item.as_table() else {
            let m = format!(
                "a doc id holds its translation's keys: write [\"{}\"]",
                key.name
            );
            return Err(vec![at(key.at, &m)]);
        };
        // Only this reader knows a top-level key is one id: TOML read `[op.x]` as levels.
        let ids = dotted(&key.name, table);
        if !holds_key(table) && !ids.is_empty() {
            let quoted = ids
                .iter()
                .map(|id| format!("a doc id is one key: quote it: [\"{id}\"]"));
            return Err(quoted.map(|m| at(key.at, &m)).collect());
        }
        match translation(&key.name, table, dir, docs) {
            Ok(t) => Ok(Translation {
                lang: lang.to_string(),
                ..t
            }),
            Err(found) => Err(found
                .iter()
                .map(|(p, m)| at(p.unwrap_or(key.at), m))
                .collect()),
        }
    });
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    for r in read {
        match r {
            Ok(t) => out.push(t),
            Err(e) => errors.extend(e),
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

/// The front matter of an API entry's, a host function's or a C function's file: their `since`
/// and deprecation are their declaration's.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeclaredFront {
    id: String,
    summary: String,
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(default)]
    see_also: Vec<String>,
}

/// Parses the file of a reference doc of `kind`: front matter as an operation's, without
/// `refs` (and for an API entry or a host or C function without `since` and `deprecated`); its
/// kind's sections describing what its declaration declares (`- `name`: description`);
/// examples as an operation's; the rest the details. Its structure comes from its declaration
/// when it is joined.
#[cfg(not(target_arch = "wasm32"))]
fn parse_reference(
    text: &str,
    kind: &str,
) -> Result<(DocEntry, markdown::Markdown), Vec<luna_data::Diagnostic>> {
    let mut md = markdown::read(text, Some(kind))?;
    let mut entry = match kind {
        "component" | "channel" => {
            let front: ReferenceFront = md.front()?;
            DocEntry {
                id: front.id,
                summary: front.summary,
                keywords: front.keywords,
                see_also: front.see_also,
                since: front.since,
                deprecated: front.deprecated,
                ..Default::default()
            }
        }
        _ => {
            let front: DeclaredFront = md.front()?;
            DocEntry {
                id: front.id,
                summary: front.summary,
                keywords: front.keywords,
                see_also: front.see_also,
                ..Default::default()
            }
        }
    };
    entry.kind = kind.into();
    entry.details = std::mem::take(&mut md.details);
    entry.examples = std::mem::take(&mut md.examples)
        .into_iter()
        .map(|e| e.0)
        .collect();
    Ok((entry, md))
}

/// The kind of reference doc file `path`, from the kind directory it is in
/// (`docs/component/Wheel.md`, one of `luna_abi::docs::FILE_KINDS`; an API entry's
/// `docs/api/<table>/<entry>.md`), else `None`: an operation's.
pub(crate) fn reference_kind(path: &str) -> Option<&'static str> {
    let (dir, _) = split_dir(path);
    let (up, kind) = split_dir(dir);
    let in_kind = |k: &str| luna_abi::docs::FILE_KINDS.into_iter().find(|f| *f == k);
    match in_kind(kind) {
        Some("api") => None,
        Some(k) => Some(k),
        None => in_kind(split_dir(up).1).filter(|k| *k == "api"),
    }
}

/// The docs directory doc file `path` is read from: its directory, above its kind directory
/// (and an API entry's table directory).
pub(crate) fn docs_dir(path: &str) -> &str {
    let (dir, _) = split_dir(path);
    match reference_kind(path) {
        Some("api") => split_dir(split_dir(dir).0).0,
        Some(_) => split_dir(dir).0,
        None => dir,
    }
}

/// The docs of a module that is not loaded, as its contract file gives them: the docs directory
/// its files were read from, and the descriptors they are joined with.
#[derive(Clone, Debug, Default)]
pub struct NotLoadedDocs {
    /// Its docs directory: a static module's under the docs root, read only while one is set; a
    /// hot or script module's as it is, below the project root.
    pub dir: Option<PathBuf>,
    pub under_docs_root: bool,
    pub components: Vec<ComponentDesc>,
    /// Its channels' records.
    pub channels: Vec<ComponentDesc>,
    /// The descriptions of the API tables it provides, in their JSON form.
    pub apis: Vec<Value>,
    pub capabilities: Vec<CapabilityDesc>,
}

/// What a module's reference docs are joined with, and its generated entries.
// The browser joins nothing: its entries come from the pack.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Default)]
pub(crate) struct Declared {
    /// The descriptors of its components and channels, as [`data`] finds them.
    pub(crate) data: Vec<(&'static str, ComponentDesc)>,
    /// The descriptions of the API tables it provides, in their JSON form.
    pub(crate) apis: Vec<Value>,
    /// The tables' output records that are registered components: each has an entry of its own.
    pub(crate) components: Vec<String>,
    /// The entries of its capabilities and singletons, generated from their declarations.
    pub(crate) generated: Vec<DocEntry>,
    /// The docs directory its manifest names, whose tables translate the generated entries.
    pub(crate) home: Option<String>,
}

/// Where a module translates its capabilities and singletons: `named`, its manifest's docs
/// directory, when one of `files` is in it, else the docs directory of the first of `files`. A
/// linked module's manifest names its directory relative to itself, while its embedded files
/// are named under the workspace.
fn home(named: Option<String>, files: &[Text]) -> Option<String> {
    let dirs: Vec<String> = files
        .iter()
        .map(|f| docs_dir(&f.name()).to_string())
        .collect();
    named
        .filter(|n| dirs.contains(n))
        .or_else(|| dirs.into_iter().next())
}

/// The descriptors of the components and channels in `registry` that the reference files among
/// `files` may document: each named as its file is (`component/Wheel.md`, `<crate>::Wheel`).
pub(crate) fn data(files: &[Text], registry: &Registry) -> Vec<(&'static str, ComponentDesc)> {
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

/// A field's type as an entry shows it: its kind, with `[count]` when the count is not 1.
#[cfg(not(target_arch = "wasm32"))]
fn field_type(kind: &str, count: u64) -> String {
    match count {
        1 => kind.to_string(),
        n => format!("{kind}[{n}]"),
    }
}

/// The name an entry's messages give it: a component's after its crate, an API entry's after
/// its table.
#[cfg(not(target_arch = "wasm32"))]
fn short(id: &str) -> &str {
    match id.rsplit_once("::") {
        Some((_, n)) => n,
        None => id.rsplit_once('.').map_or(id, |(_, n)| n),
    }
}

/// The descriptions the items of `section` give the names `declared` (field, param or status
/// names), in `declared`'s order, empty where none. An item naming none of them is an error at
/// the item, `unknown` saying why, and so is a name described twice.
#[cfg(not(target_arch = "wasm32"))]
fn described_by(
    md: &markdown::Markdown,
    section: &str,
    declared: &[&str],
    (path, errors): (&str, &mut Vec<String>),
    unknown: impl Fn(&str) -> String,
) -> Vec<String> {
    let mut out = vec![String::new(); declared.len()];
    let items: Vec<&markdown::ListItem> =
        md.items.iter().filter(|i| i.section == section).collect();
    let noun = match section {
        "Params" => "param",
        "Errors" => "status",
        _ => "field",
    };
    for (n, item) in items.iter().enumerate() {
        let at = |m: String| located(path, &luna_data::Diagnostic::new(item.at, &m));
        if let Some(first) = items[..n].iter().find(|i| i.name == item.name) {
            let (a, b) = (first.at, item.at);
            errors.push(at(format!(
                "{noun} \"{}\" is described twice: at {}:{} and {}:{}",
                item.name, a.line, a.col, b.line, b.col
            )));
            continue;
        }
        match declared.iter().position(|d| *d == item.name) {
            Some(i) => out[i].clone_from(&item.text),
            None => errors.push(at(unknown(&item.name))),
        }
    }
    out
}

/// `names` as a message lists them.
#[cfg(not(target_arch = "wasm32"))]
fn listed(names: &[&str]) -> String {
    match names.is_empty() {
        true => "none".into(),
        false => names.join(", "),
    }
}

/// A section `md` holds that its entry does not take: an error at its heading.
#[cfg(not(target_arch = "wasm32"))]
fn refuse_section(
    md: &markdown::Markdown,
    section: &str,
    why: &str,
    path: &str,
    errors: &mut Vec<String>,
) {
    for (_, at) in md.sections.iter().filter(|(s, _)| *s == section) {
        errors.push(located(path, &luna_data::Diagnostic::new(*at, why)));
    }
}

/// `fields` named and typed as a layout's or descriptor's JSON fields, described in order.
#[cfg(not(target_arch = "wasm32"))]
fn typed(fields: &[Value], described: Vec<String>) -> Vec<DocField> {
    let fields = fields.iter().zip(
        described
            .into_iter()
            .chain(std::iter::repeat_with(String::new)),
    );
    fields
        .map(|(f, summary)| DocField {
            name: f["name"].as_str().unwrap_or_default().to_string(),
            ty: match f.get("type") {
                Some(t) => t.as_str().unwrap_or_default().to_string(),
                None => field_type(
                    f["kind"].as_str().unwrap_or_default(),
                    f["count"].as_u64().unwrap_or(1),
                ),
            },
            summary,
            ..Default::default()
        })
        .collect()
}

/// The names of a layout's or descriptor's JSON fields.
#[cfg(not(target_arch = "wasm32"))]
fn names(fields: &[Value]) -> Vec<&str> {
    fields.iter().filter_map(|f| f["name"].as_str()).collect()
}

/// Component or channel entry `e`, read from `path`, with the fields of its descriptor `d` in
/// their order: name, type and unit from `d`, a description from the item naming it.
#[cfg(not(target_arch = "wasm32"))]
fn join(
    e: &mut DocEntry,
    d: &ComponentDesc,
    md: &markdown::Markdown,
    path: &str,
    errors: &mut Vec<String>,
) {
    let declared: Vec<&str> = d.fields.iter().map(|f| f.name.as_str()).collect();
    let (name, list) = (short(&e.id), listed(&declared));
    let unknown = |n: &str| format!("{name} has no field \"{n}\"; its fields: {list}");
    let described = described_by(md, "Fields", &declared, (path, errors), unknown);
    let field = |(f, summary): (&luna_ecs::FieldDesc, String)| DocField {
        name: f.name.clone(),
        ty: field_type(crate::reflect::kind_name(f.kind), f.count as u64),
        unit: match f.hint {
            luna_ecs::FieldHint::Unit(u) => u.name().to_string(),
            _ => String::new(),
        },
        summary,
    };
    e.fields = d.fields.iter().zip(described).map(field).collect();
}

/// API entry `e`, read from `path`, with its table's description of it, `f` (table `table`):
/// `params` the input record's fields, `returns` the output record's name and `fields` its
/// fields (none when it is a registered `component`, which has its own entry), `errors` every
/// status it declares but `OK`, and its `since` and deprecation; each described by the item
/// naming it.
#[cfg(not(target_arch = "wasm32"))]
fn join_api(
    e: &mut DocEntry,
    (table, f): (&str, &Value),
    component: bool,
    md: &markdown::Markdown,
    path: &str,
    errors: &mut Vec<String>,
) {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let (input, output) = (list(&f["input"]["fields"]), list(&f["output"]["fields"]));
    let name = short(&e.id).to_string();
    let (list, inputs) = (listed(&names(&input)), names(&input));
    let unknown = |n: &str| format!("{name} has no param \"{n}\"; its params: {list}");
    let params = described_by(md, "Params", &inputs, (path, errors), unknown);
    e.params = typed(&input, params);
    e.returns = f["output"]["name"].as_str().unwrap_or_default().to_string();
    if component {
        let m = format!(
            "{} has its own entry, so {}'s file takes no `## Returns`",
            e.returns,
            short(&e.id)
        );
        refuse_section(md, "Returns", &m, path, errors);
    } else {
        let (list, outputs) = (listed(&names(&output)), names(&output));
        let record = &e.returns;
        let unknown = |n: &str| format!("{record} has no field \"{n}\"; its fields: {list}");
        let fields = described_by(md, "Returns", &outputs, (path, errors), unknown);
        e.fields = typed(&output, fields);
    }
    let statuses: Vec<&str> = (f["status"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .filter(|s| *s != "OK")
        .collect();
    let list = listed(&statuses);
    let unknown = |n: &str| format!("{name} declares no status \"{n}\"; it declares {list}");
    let whens = described_by(md, "Errors", &statuses, (path, errors), unknown);
    e.errors = (statuses.iter().zip(whens))
        .map(|(s, when)| DocError {
            status: s.to_string(),
            when,
        })
        .collect();
    // An entry's `since` is its table's minor; a table's major version ends its name (`.v1`).
    let major = table.rsplit_once(".v").map_or("", |(_, v)| v);
    e.since = format!("{major}.{}", f["since"].as_u64().unwrap_or(0));
    e.deprecated = f["deprecated"].as_str().map(str::to_string);
}

/// `abi.json`, natively: what host and C functions' files are joined with.
#[cfg(not(target_arch = "wasm32"))]
fn abi() -> &'static Value {
    static ABI: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    ABI.get_or_init(|| serde_json::from_str(luna_abi::ABI_JSON).expect("abi.json is JSON"))
}

/// Host or C function `e`, read from `path`, with its declaration `f` in `abi.json`: `params`
/// with their C types, `returns` the result's type or the `## Returns` paragraph, `since` as
/// `2.<minor>` and its deprecation; params described by their items, and `errors` the items,
/// each a status of the status table.
#[cfg(not(target_arch = "wasm32"))]
fn join_abi(
    e: &mut DocEntry,
    f: &Value,
    md: &markdown::Markdown,
    path: &str,
    errors: &mut Vec<String>,
) {
    let params = f["params"].as_array().cloned().unwrap_or_default();
    let (name, list) = (e.id.clone(), listed(&names(&params)));
    let unknown = |n: &str| format!("{name} has no param \"{n}\"; its params: {list}");
    let described = described_by(md, "Params", &names(&params), (path, errors), unknown);
    e.params = typed(&params, described);
    e.returns = f["result"].as_str().unwrap_or_default().to_string();
    if !md.returns.is_empty() {
        e.returns.clone_from(&md.returns);
        if !returns_prose(&e.returns) {
            let m = "a `## Returns` paragraph says what the result is, in more than one word";
            refuse_section(md, "Returns", m, path, errors);
        }
    }
    let statuses: Vec<&str> = luna_abi::status::ALL[1..].iter().map(|s| s.1).collect();
    let list = listed(&statuses);
    let unknown = |n: &str| format!("\"{n}\" is not a status; the statuses: {list}");
    let whens = described_by(md, "Errors", &statuses, (path, errors), unknown);
    let described = statuses.iter().zip(whens).filter(|(_, w)| !w.is_empty());
    e.errors = described
        .map(|(s, when)| DocError {
            status: s.to_string(),
            when,
        })
        .collect();
    let abi_major = abi()["abi"]["major"].as_u64().unwrap_or(2);
    e.since = format!("{abi_major}.{}", f["since"].as_u64().unwrap_or(0));
    e.deprecated = f["deprecated"].as_str().map(str::to_string);
}

/// Whether `returns` is a paragraph on the result rather than a type's or record's name.
// shortcut: told by a space, which no result type of `abi.json` (one word) or record name has;
// carry the form beside the entry if a result type of two words (`const char *`) comes.
pub(crate) fn returns_prose(returns: &str) -> bool {
    returns.contains(char::is_whitespace)
}

/// The keys a translation of an entry of `kind` takes, as its messages list them.
#[cfg(not(target_arch = "wasm32"))]
fn takes(kind: &str) -> &'static str {
    match kind {
        "operation" => {
            "summary, keywords, details, deprecated, goal, steps, examples.<n>.title and source"
        }
        "component" | "channel" => {
            "summary, keywords, details, deprecated, fields.<name>, examples.<n>.title and source"
        }
        "api" => {
            "summary, keywords, details, deprecated, params.<name>, fields.<name>, \
             errors.<STATUS>, examples.<n>.title and source"
        }
        "host_function" | "c_function" => {
            "summary, keywords, details, deprecated, params.<name>, returns, errors.<STATUS>, \
             examples.<n>.title and source"
        }
        "capability" => {
            "summary, keywords, title, details, deprecated, params.<name>, examples.<n>.title \
             and source"
        }
        _ => "summary, keywords and source",
    }
}

/// A key of a translation: what it translates, as its kind's English names it.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, PartialEq)]
enum Key {
    /// `summary`, `keywords`, `details`, `goal`, `steps`, `title`, `returns`, `deprecated` or
    /// `source`.
    Text(&'static str),
    Example(usize),
    Field(String),
    Param(String),
    Error(String),
}

/// The key `path` names in a translation of an entry of `kind`, if that kind takes it.
#[cfg(not(target_arch = "wasm32"))]
fn key(path: &str, kind: &str) -> Option<Key> {
    let named = |prefix: &str| {
        let name = path.strip_prefix(prefix)?;
        (!name.contains('.')).then(|| name.to_string())
    };
    let (op, data) = (kind == "operation", matches!(kind, "component" | "channel"));
    let (api, abi) = (
        kind == "api",
        matches!(kind, "host_function" | "c_function"),
    );
    let (cap, single) = (kind == "capability", kind == "singleton");
    let text = match path {
        "summary" => Some("summary"),
        "keywords" => Some("keywords"),
        "source" => Some("source"),
        "details" if !single => Some("details"),
        "deprecated" if !single => Some("deprecated"),
        "goal" if op => Some("goal"),
        "steps" if op => Some("steps"),
        "title" if cap => Some("title"),
        "returns" if abi => Some("returns"),
        _ => None,
    };
    if let Some(t) = text {
        return Some(Key::Text(t));
    }
    if let Some(n) = example_number(path).filter(|_| !single) {
        return Some(Key::Example(n));
    }
    let field = named("fields.").filter(|_| data || api).map(Key::Field);
    field
        .or_else(|| {
            named("params.")
                .filter(|_| api || abi || cap)
                .map(Key::Param)
        })
        .or_else(|| named("errors.").filter(|_| api || abi).map(Key::Error))
}

/// Translation `id` of table directory `dir`, read from its table `table`: of the entry of `docs`
/// with that id whose file is in `dir`, or of a capability or singleton of the module when `dir`
/// is the docs directory its manifest names. Else every rule it breaks, each at its key's
/// position or (`None`) at its id's.
#[cfg(not(target_arch = "wasm32"))]
fn translation(
    id: &str,
    table: &luna_data::Table,
    dir: &str,
    docs: &Parsed,
) -> Result<Translation, Vec<(Option<luna_data::Pos>, String)>> {
    use luna_data::{Pos, Value as Model};
    let in_dir = |path: &String| docs_dir(path) == dir;
    let generated = |e: &DocEntry| matches!(e.kind.as_str(), "capability" | "singleton");
    let home = docs.home.as_deref();
    let filed = docs.files.iter().any(|(i, path)| i == id && in_dir(path));
    let english = (docs.entries.iter())
        .find(|e| e.id == id && ((filed && !generated(e)) || (generated(e) && home == Some(dir))));
    let Some(e) = english else {
        let made = (docs.entries.iter()).any(|e| e.id == id && generated(e));
        let elsewhere = docs
            .files
            .iter()
            .find(|(i, _)| i == id)
            .map(|f| docs_dir(&f.1));
        let elsewhere = elsewhere.or(home.filter(|_| made));
        let own = docs
            .files
            .iter()
            .filter(|(_, path)| in_dir(path))
            .map(|f| &f.0);
        let made_here = (docs.entries.iter()).filter(|e| generated(e) && home == Some(dir));
        let near = own
            .chain(made_here.map(|e| &e.id))
            .min_by_key(|i| crate::capability::edit_distance(id, i));
        let why = match (elsewhere, near) {
            (Some(other), _) => {
                format!("{dir} documents no \"{id}\"; {other} does: translate it in its table")
            }
            (None, Some(n)) => format!("{dir} documents no \"{id}\"; nearest: {n}"),
            (None, None) => format!("{dir} documents no \"{id}\""),
        };
        return Err(vec![(None, why)]);
    };
    let mut keys = Vec::new();
    flatten("", table, &mut keys);
    let source = source_of(e);
    let name = short(id);
    let mut problems: Vec<(Option<Pos>, String)> = Vec::new();
    // Each key with its position, its value's and its text.
    let mut held: Vec<(Key, Pos, Pos, Held)> = Vec::new();
    for (path, key_at, item) in keys.iter() {
        let Some(k) = key(path, &e.kind) else {
            let a = match e.kind.as_str() {
                "operation" => "an",
                _ => "a",
            };
            let (kind, takes) = (&e.kind, takes(&e.kind));
            let m = format!("{id} is {a} {kind}; its translation takes {takes}, not {path}");
            problems.push((Some(*key_at), m));
            continue;
        };
        let list = matches!(k, Key::Text("keywords" | "steps"));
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
        held.push((k, *key_at, item.at, text));
    }
    let written = |key: &str| keys.iter().any(|k| k.0 == key);
    let one = |key: &str| {
        held.iter().find_map(|(k, key_at, _, t)| match t {
            Held::One(s) if matches!(k, Key::Text(t) if *t == key) => Some((s.as_str(), *key_at)),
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
    let describes = |list: &[DocField], what: &str, n: &str| {
        let names: Vec<&str> = (list.iter())
            .filter(|f| !f.summary.is_empty())
            .map(|f| f.name.as_str())
            .collect();
        format!(
            "{name}'s English describes no {what} \"{n}\"; it describes {}",
            listed(&names)
        )
    };
    let error_text = |s: &str| (e.errors.iter()).find(|x| x.status == s && !x.when.is_empty());
    // Each field compared with its English when fresh: what it is called, where, both texts.
    let mut compared: Vec<(String, Pos, &str, &str)> = Vec::new();
    for (k, key_at, at, text) in &held {
        let lacks = match k {
            Key::Text("goal") if e.goal.is_empty() => Some(format!("{id}'s English has no goal")),
            Key::Text("details") if e.details.is_empty() => {
                Some(format!("{id}'s English has no details"))
            }
            Key::Text("steps") if e.steps.is_empty() => {
                Some(format!("{id}'s English has no steps"))
            }
            Key::Text("title") if e.title.is_empty() => {
                Some(format!("{id}'s English has no title"))
            }
            Key::Text("deprecated") if e.deprecated.is_none() => {
                Some(format!("{id}'s English is not deprecated"))
            }
            Key::Text("returns") if !returns_prose(&e.returns) => Some(format!(
                "{id}'s English returns {}, a type, not a paragraph",
                e.returns
            )),
            Key::Example(n) if *n > e.examples.len() => Some(format!(
                "{id}'s English has no example {n}; it has {}",
                e.examples.len()
            )),
            Key::Example(n) if e.examples[n - 1].title.is_empty() => {
                Some(format!("{id}'s English example {n} has no title"))
            }
            Key::Field(n) if described(&e.fields, n).is_none() => {
                Some(describes(&e.fields, "field", n))
            }
            Key::Param(n) if described(&e.params, n).is_none() => {
                Some(describes(&e.params, "param", n))
            }
            Key::Error(s) if error_text(s).is_none() => {
                let statuses: Vec<&str> = (e.errors.iter())
                    .filter(|x| !x.when.is_empty())
                    .map(|x| x.status.as_str())
                    .collect();
                Some(format!(
                    "{name}'s English describes no status \"{s}\"; it describes {}",
                    listed(&statuses)
                ))
            }
            _ => None,
        };
        if let Some(m) = lacks {
            if fresh {
                problems.push((Some(*key_at), m));
            }
            continue;
        }
        // A multi-line string's line end before its closing quotes is not part of its text.
        let block = text.one().strip_suffix('\n').unwrap_or(text.one());
        let one = text.one().to_string();
        let field = |name: &String, summary: String| DocField {
            name: name.clone(),
            summary,
            ..Default::default()
        };
        match k {
            Key::Text("summary") => {
                tr.summary = one;
                compared.push(("the summary".into(), *at, &e.summary, text.one()));
            }
            Key::Text("keywords") => tr.keywords = text.all(),
            Key::Text("goal") => {
                tr.goal = block.to_string();
                compared.push(("the goal".into(), *at, &e.goal, block));
            }
            Key::Text("details") => {
                tr.details = block.to_string();
                compared.push(("the details".into(), *at, &e.details, block));
            }
            Key::Text("title") => {
                tr.title = one;
                compared.push(("the title".into(), *at, &e.title, text.one()));
            }
            Key::Text("deprecated") => {
                tr.deprecated = Some(one);
                let en = e.deprecated.as_deref().unwrap_or("");
                compared.push(("the deprecation".into(), *at, en, text.one()));
            }
            Key::Text("returns") => {
                tr.returns = block.to_string();
                compared.push(("the returns".into(), *at, &e.returns, block));
            }
            Key::Text("steps") => {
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
            Key::Example(n) => {
                tr.examples[n - 1].title = one;
                let en = &e.examples[n - 1].title;
                compared.push((format!("example {n}'s title"), *at, en, text.one()));
            }
            Key::Field(n) => {
                let en = described(&e.fields, n).unwrap_or("");
                compared.push((format!("field {n}"), *at, en, text.one()));
                tr.fields.push(field(n, one));
            }
            Key::Param(n) => {
                let en = described(&e.params, n).unwrap_or("");
                compared.push((format!("param {n}"), *at, en, text.one()));
                tr.params.push(field(n, one));
            }
            Key::Error(s) => {
                let en = error_text(s).map_or("", |x| x.when.as_str());
                compared.push((format!("error {s}"), *at, en, text.one()));
                tr.errors.push(DocError {
                    status: s.clone(),
                    when: one,
                });
            }
            Key::Text(_) => {}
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

/// The description `list` (fields or params) gives `name`, if it describes it.
#[cfg(not(target_arch = "wasm32"))]
fn described<'a>(list: &'a [DocField], name: &str) -> Option<&'a str> {
    let f = list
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
/// empty fields left out (`summary`, `title`, `details`, `deprecated`, `keywords`, `goal`,
/// `steps`, `returns` when it is a paragraph, `fields.<name>` and `params.<name>` for each
/// described field and param, `errors.<STATUS>` for each described status, and
/// `examples.<n>.title`, its examples counted from 1). Example code is in no translation, so it
/// is not in the view either.
pub(crate) fn english_view(e: &DocEntry) -> Value {
    let mut view = serde_json::Map::new();
    let returns = match returns_prose(&e.returns) {
        true => e.returns.as_str(),
        false => "",
    };
    let texts = [
        ("summary", e.summary.as_str()),
        ("title", &e.title),
        ("details", &e.details),
        ("deprecated", e.deprecated.as_deref().unwrap_or("")),
        ("goal", &e.goal),
        ("returns", returns),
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
    let described = |list: &[DocField]| -> serde_json::Map<String, Value> {
        (list.iter())
            .filter(|f| !f.summary.is_empty())
            .map(|f| (f.name.clone(), json!(f.summary)))
            .collect()
    };
    let errors = (e.errors.iter())
        .filter(|x| !x.when.is_empty())
        .map(|x| (x.status.clone(), json!(x.when)))
        .collect();
    let maps = [
        ("examples", examples),
        ("fields", described(&e.fields)),
        ("params", described(&e.params)),
        ("errors", errors),
    ];
    for (key, map) in maps.into_iter().filter(|(_, m)| !m.is_empty()) {
        view.insert(key.into(), Value::Object(map));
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
    // A translated paragraph needs no space (Chinese has none): it is kept whenever written.
    if !t.entry.returns.is_empty() {
        table["returns"] = json!(t.entry.returns);
    }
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
    let returns = match returns_prose(&out.returns) {
        true => &tr.returns,
        false => &String::new(),
    };
    for (to, from) in [
        (&mut out.summary, &tr.summary),
        (&mut out.title, &tr.title),
        (&mut out.details, &tr.details),
        (&mut out.goal, &tr.goal),
        (&mut out.returns, returns),
    ] {
        if !from.is_empty() {
            to.clone_from(from);
        }
    }
    if let (Some(to), Some(from)) = (&mut out.deprecated, &tr.deprecated) {
        to.clone_from(from);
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
    // A described field or param keeps its type and unit, and takes its translated description.
    for (list, from) in [(&mut out.fields, &tr.fields), (&mut out.params, &tr.params)] {
        for f in list.iter_mut().filter(|f| !f.summary.is_empty()) {
            if let Some(t) = from.iter().find(|t| t.name == f.name) {
                f.summary.clone_from(&t.summary);
            }
        }
    }
    for x in out.errors.iter_mut().filter(|x| !x.when.is_empty()) {
        if let Some(t) = tr.errors.iter().find(|t| t.status == x.status) {
            x.when.clone_from(&t.when);
        }
    }
    out.lang.clone_from(&t.lang);
    out.stale = t.source != source_of(e);
    out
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
    /// Loaded and enabled; a disabled module's docs stay, and so do those of a module that is
    /// not loaded.
    enabled: bool,
    /// A module that is not loaded: its docs directory, under the docs root when the flag is set,
    /// listed when its docs are parsed, and the module that served it.
    not_loaded: Option<(Option<PathBuf>, bool, String)>,
    files: Vec<Text>,
    /// What its reference files are joined with, and its generated entries.
    declared: Declared,
    /// Parsed on first use.
    parsed: Option<Parsed>,
}

/// A module's docs, parsed: its entries, their translations and why some of its files did not
/// load.
#[derive(Default)]
pub(crate) struct Parsed {
    pub(crate) entries: Vec<DocEntry>,
    pub(crate) translations: Vec<Translation>,
    /// Its Markdown files (operations' and reference docs'), by the id each holds: empty for one
    /// that did not parse.
    pub(crate) files: Vec<(String, String)>,
    /// The reference files naming nothing declared, as `(kind, id, path)`: not served, kept for
    /// the check.
    pub(crate) unjoined: Vec<(String, String, String)>,
    /// The docs directory the module's manifest names, whose tables translate its capabilities
    /// and singletons.
    pub(crate) home: Option<String>,
    pub(crate) errors: Vec<String>,
    /// Its module is loaded and enabled.
    pub(crate) enabled: bool,
    /// Its module is in the App, enabled or not.
    pub(crate) loaded: bool,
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
    /// Adds `module`'s doc files, its reference files joined with what it declares: `declared`,
    /// and the descriptors of its components and channels in `registry`.
    pub(crate) fn insert(
        &mut self,
        module: &str,
        files: Vec<Text>,
        registry: &Registry,
        declared: Declared,
    ) {
        self.remove(module);
        self.modules.push(ModuleDocs {
            module: module.to_string(),
            enabled: true,
            not_loaded: None,
            declared: Declared {
                data: data(&files, registry),
                home: home(declared.home.clone(), &files),
                ..declared
            },
            files,
            parsed: None,
        });
        self.order();
    }

    /// Orders the modules enabled, then disabled, then not loaded, so an entry of an enabled
    /// module wins over one with the same id of a module that is not.
    fn order(&mut self) {
        (self.modules).sort_by_key(|m| (!m.enabled, m.not_loaded.is_some()));
        self.version += 1;
    }

    /// Joins `module`'s reference files again, with what it declares now.
    pub(crate) fn declare(&mut self, module: &str, registry: &Registry, declared: Declared) {
        if let Some(m) = self.modules.iter_mut().find(|m| m.module == module) {
            let (data, home) = (
                data(&m.files, registry),
                home(declared.home.clone(), &m.files),
            );
            (m.declared, m.parsed) = (
                Declared {
                    data,
                    home,
                    ..declared
                },
                None,
            );
            self.version += 1;
        }
    }

    pub(crate) fn remove(&mut self, module: &str) {
        self.modules.retain(|m| m.module != module);
        self.version += 1;
    }

    /// Keeps `module`'s entries, served with `enabled: false`.
    pub(crate) fn disable(&mut self, module: &str) {
        for m in self.modules.iter_mut().filter(|m| m.module == module) {
            m.enabled = false;
            m.parsed.iter_mut().for_each(|p| p.enabled = false);
        }
        self.order();
    }

    /// Serves `module`, which is not loaded, from `docs` on behalf of module `by`, unless a loaded
    /// module of that name has docs here.
    pub(crate) fn not_loaded(&mut self, module: &str, docs: crate::NotLoadedDocs, by: &str) {
        let loaded = |m: &ModuleDocs| m.module == module && m.not_loaded.is_none();
        if self.modules.iter().any(loaded) {
            return;
        }
        self.remove(module);
        let components = docs.components.iter().map(|d| d.name.clone());
        let components: Vec<String> = components.collect();
        let outputs = docs.apis.iter().flat_map(|d| {
            let functions = d["functions"].as_array().into_iter().flatten();
            functions.filter_map(|f| f["output"]["name"].as_str())
        });
        let outputs = outputs.filter(|n| components.iter().any(|c| c == n));
        let data = (docs.components.into_iter().map(|d| ("component", d)))
            .chain(docs.channels.into_iter().map(|d| ("channel", d)));
        self.modules.push(ModuleDocs {
            module: module.to_string(),
            enabled: false,
            not_loaded: Some((docs.dir, docs.under_docs_root, by.to_string())),
            files: Vec::new(),
            declared: Declared {
                data: data.collect(),
                components: outputs.map(str::to_string).collect(),
                generated: docs.capabilities.iter().map(capability_entry).collect(),
                apis: docs.apis,
                home: None,
            },
            parsed: None,
        });
        self.order();
    }

    /// The English entries of loaded module `module`'s components that its reference files
    /// describe, fields joined with their descriptors; files that do not parse are left out. Only
    /// its component files are read, unless its docs are parsed already.
    pub(crate) fn components(&self, module: &str) -> Vec<DocEntry> {
        let loaded = |m: &&ModuleDocs| m.module == module && m.not_loaded.is_none();
        let Some(m) = self.modules.iter().find(loaded) else {
            return Vec::new();
        };
        if let Some(p) = &m.parsed {
            return (p.entries.iter())
                .filter(|e| e.kind == "component")
                .cloned()
                .collect();
        }
        #[cfg(target_arch = "wasm32")]
        return Vec::new();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let read = |f: &Text| match f {
                Text::Embedded(path, text) => (self.root.as_ref())
                    .and_then(|r| read(&r.join(path)))
                    .or_else(|| Some(text.to_string())),
                Text::File(path) => read(path),
            };
            let files = m.files.iter();
            let files = files.filter(|f| reference_kind(&f.name()) == Some("component"));
            let mut out = Vec::new();
            for text in files.filter_map(read) {
                let Ok((mut e, md)) = parse_reference(&text, "component") else {
                    continue;
                };
                let d = (m.declared.data.iter()).find(|(k, d)| *k == "component" && d.name == e.id);
                if let Some((_, d)) = d {
                    join(&mut e, d, &md, "", &mut Vec::new());
                    out.push(e);
                }
            }
            out
        }
    }

    /// Drops the docs module `by` served for modules that are not loaded.
    pub(crate) fn drop_served_by(&mut self, by: &str) {
        (self.modules).retain(|m| m.not_loaded.as_ref().is_none_or(|n| n.2 != by));
        self.version += 1;
    }

    /// The docs directory of loaded module `module`'s files, whose tables translate its
    /// capabilities and singletons.
    pub(crate) fn home(&self, module: &str) -> Option<String> {
        let m = self.modules.iter().find(|m| m.module == module);
        m.filter(|m| m.not_loaded.is_none())?.declared.home.clone()
    }

    /// Whether `module` is enabled, and whether it is in the App; both true for one without docs
    /// here.
    fn state(&mut self, module: &str) -> (bool, bool) {
        self.module(module)
            .map_or((true, true), |d| (d.enabled, d.loaded))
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
        #[serde(default)]
        title: String,
        #[serde(default)]
        deprecated: Option<String>,
        #[serde(default)]
        params: std::collections::BTreeMap<String, String>,
        #[serde(default)]
        returns: String,
        #[serde(default)]
        errors: std::collections::BTreeMap<String, String>,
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
        let described = |map: std::collections::BTreeMap<String, String>| {
            let fields = map.into_iter().map(|(name, summary)| DocField {
                name,
                summary,
                ..Default::default()
            });
            fields.collect()
        };
        let errors = (t.errors.into_iter())
            .map(|(status, when)| DocError { status, when })
            .collect();
        let entry = DocEntry {
            id,
            summary: t.summary,
            title: t.title,
            details: t.details,
            deprecated: t.deprecated,
            keywords: t.keywords,
            goal: t.goal,
            steps: t.steps,
            examples,
            fields: described(t.fields),
            params: described(t.params),
            returns: t.returns,
            errors,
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

/// A capability's entry, generated from its descriptor: its title, summary, keywords, its
/// description as the details, its input schema's properties as params, its examples (as
/// `invoke` calls titled by their notes), its `docs` as `see_also`, its `since` and deprecation.
pub(crate) fn capability_entry(d: &CapabilityDesc) -> DocEntry {
    let props = d.input_schema.get("properties").and_then(Value::as_object);
    let params = props.into_iter().flatten().map(|(name, p)| {
        let text = |key: &str| p.get(key).and_then(Value::as_str).unwrap_or("").to_string();
        DocField {
            name: name.clone(),
            ty: text("type"),
            summary: text("description"),
            ..Default::default()
        }
    });
    let examples = d.examples.iter().map(|x| DocExample {
        lang: "invoke".into(),
        title: x.note.clone(),
        code: json!([{ "id": d.id, "args": x.args }]).to_string(),
    });
    DocEntry {
        id: d.id.clone(),
        kind: "capability".into(),
        title: d.title.clone(),
        summary: d.summary.clone(),
        details: d.description.clone(),
        keywords: d.keywords.clone(),
        params: params.collect(),
        examples: examples.collect(),
        see_also: d.docs.clone(),
        since: d.since.clone(),
        deprecated: d.deprecated.clone(),
        ..Default::default()
    }
}

/// A singleton's entry, generated: `module` made it, and it holds `components` and `blobs`. The
/// summary is one sentence in every App, so one translation serves it wherever it runs; what the
/// singleton holds now is listed as its fields, by name and with no text to translate.
pub(crate) fn singleton_entry(
    name: &str,
    module: &str,
    components: Vec<String>,
    blobs: &[String],
) -> DocEntry {
    let held = |names: &[String], ty: &str| -> Vec<DocField> {
        let field = |n: &String| DocField {
            name: n.clone(),
            ty: ty.into(),
            ..Default::default()
        };
        names.iter().map(field).collect()
    };
    let mut fields = held(&components, "component");
    fields.extend(held(blobs, "blob"));
    DocEntry {
        id: name.to_string(),
        kind: "singleton".into(),
        summary: format!("Singleton of `{module}`."),
        fields,
        see_also: components,
        ..Default::default()
    }
}

/// Whether doc file `name` is Markdown or a translation table.
fn markdown_or_table(name: &str) -> bool {
    name.ends_with(".md") || name.ends_with(".docs.toml")
}

/// Parses a module's doc files, with its generated entries; its Markdown files and translation
/// tables only with `markdown`. Files that do not load are in its `errors`.
fn parse_files(m: &ModuleDocs, root: Option<&Path>, markdown: bool) -> Parsed {
    let mut docs = Parsed {
        entries: m.declared.generated.clone(),
        home: m.declared.home.clone(),
        enabled: m.enabled,
        loaded: m.not_loaded.is_none(),
        ..Default::default()
    };
    // A module that is not loaded has the files of its docs directory now, if it can be read: a
    // static module's only under a docs root.
    let listed: Vec<Text>;
    let files = match &m.not_loaded {
        None => &m.files,
        Some((dir, under_docs_root, _)) => {
            let dir = match (dir, *under_docs_root) {
                (Some(dir), true) => root.map(|r| r.join(dir)),
                (dir, _) => dir.clone(),
            };
            docs.home = dir.as_ref().map(|d| d.display().to_string());
            listed = dir.as_deref().map(dir_files).unwrap_or_default();
            &listed
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    let mut texts: Vec<(String, String)> = Vec::new();
    // The browser reads no Markdown or TOML: its entries and translations come from the pack.
    let markdown = markdown && cfg!(not(target_arch = "wasm32"));
    for f in files {
        let name = f.name();
        if !markdown_or_table(&name) {
            docs.errors.push(format!(
                "doc file {name}: a docs directory holds Markdown files and `<lang>.docs.toml` \
                 tables, not this file"
            ));
            continue;
        }
        if !markdown {
            continue;
        }
        let text = match f {
            Text::Embedded(path, text) => {
                let on_disk = root.and_then(|r| read(&r.join(path)));
                Some(on_disk.unwrap_or_else(|| text.to_string()))
            }
            Text::File(path) => read(path),
        };
        let Some(_text) = text else {
            docs.errors.push(format!("doc file {name}: cannot be read"));
            continue;
        };
        #[cfg(not(target_arch = "wasm32"))]
        texts.push((name.into_owned(), _text));
    }
    #[cfg(not(target_arch = "wasm32"))]
    markdown_and_tables(texts, &m.declared, &mut docs);
    docs
}

/// Reads `(name, text)` Markdown files and translation tables into `docs`: every `*.md` of a
/// kind directory a reference doc joined with its declaration among `declared`, every other
/// `*.md` an operation, whatever its name, and every `<lang>.docs.toml` the translations of the
/// entries read from its directory.
#[cfg(not(target_arch = "wasm32"))]
fn markdown_and_tables(files: Vec<(String, String)>, declared: &Declared, docs: &mut Parsed) {
    let (tables, markdown): (Vec<_>, Vec<_>) = files
        .iter()
        .partition(|(name, _)| name.ends_with(".docs.toml"));
    // Each file parses on its own, so a large directory parses on rayon's pool too.
    let parsed = par_map(&markdown, |(name, text)| match reference_kind(name) {
        None => Err(Box::new(parse_operation(text))),
        Some(kind) => Ok((kind, parse_reference(text, kind))),
    });
    for ((name, _), read) in markdown.into_iter().zip(parsed) {
        let (kind, read) = match read {
            Ok(read) => read,
            Err(operation) => {
                match *operation {
                    Ok(e) => {
                        docs.files.push((e.id.clone(), name.clone()));
                        docs.entries.push(e);
                    }
                    Err(found) => docs.errors.extend(found.iter().map(|d| located(name, d))),
                }
                continue;
            }
        };
        let (mut e, md) = match read {
            Ok(read) => read,
            Err(found) => {
                docs.files.push((String::new(), name.clone()));
                docs.errors.extend(found.iter().map(|d| located(name, d)));
                continue;
            }
        };
        // A component's file is named for the part of its id after `::`, an API entry's for its
        // entry in its table's directory, a function's for its name.
        let own = match kind {
            "api" => {
                let (table, entry) = e.id.rsplit_once('.').unwrap_or(("", &e.id));
                format!("{table}/{entry}.md")
            }
            _ => format!("{}.md", short(&e.id)),
        };
        if !name.replace('\\', "/").ends_with(&format!("{kind}/{own}")) {
            docs.files.push((e.id.clone(), name.clone()));
            docs.errors.push(format!(
                "doc file {name}: it holds `{}`: name it {kind}/{own}",
                e.id
            ));
            continue;
        }
        let errors = &mut docs.errors;
        let joined = match kind {
            "component" | "channel" => (declared.data.iter())
                .find(|(k, d)| *k == kind && d.name == e.id)
                .map(|(_, d)| join(&mut e, d, &md, name, errors)),
            "api" => {
                let (table, entry) = e.id.rsplit_once('.').unwrap_or_default();
                let (table, entry) = (table.to_string(), entry.to_string());
                let desc = (declared.apis.iter()).find(|d| d["api"]["name"] == table);
                let functions = desc.and_then(|d| d["functions"].as_array());
                let f = functions.and_then(|f| f.iter().find(|f| f["name"] == entry));
                f.map(|f| {
                    let component = declared
                        .components
                        .iter()
                        .any(|c| f["output"]["name"] == **c);
                    join_api(&mut e, (&table, f), component, &md, name, errors)
                })
            }
            _ => {
                let surface = match kind {
                    "host_function" => "host",
                    _ => "capi",
                };
                let functions = abi()["functions"].as_array().into_iter().flatten();
                let mut named = functions.filter(|f| f["name"] == e.id.as_str());
                let f = named.find(|f| {
                    let surfaces = f["surfaces"].as_array().into_iter().flatten();
                    surfaces.into_iter().any(|s| s == surface)
                });
                f.map(|f| join_abi(&mut e, f, &md, name, errors))
            }
        };
        match joined {
            Some(()) => {
                docs.files.push((e.id.clone(), name.clone()));
                docs.entries.push(e);
            }
            None => (docs.unjoined).push((kind.to_string(), e.id, name.clone())),
        }
    }
    // Each table is read on its own, on rayon's pool too.
    let read = par_map(&tables, |(name, text)| read_table(name, text, docs));
    for (translations, errors) in read {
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

/// The files of a hot or script module's docs directory: its `*.md` files and translation
/// tables, its reference files, and any `*.luna` file, which the store refuses; sorted by path.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn dir_files(dir: &Path) -> Vec<Text> {
    let read = std::fs::read_dir(dir).into_iter().flatten();
    let mut paths: Vec<PathBuf> = read.filter_map(|e| Some(e.ok()?.path())).collect();
    paths.retain(|p| {
        let name = p
            .file_name()
            .map_or(String::new(), |n| n.to_string_lossy().into());
        name.ends_with(".luna") || markdown_or_table(&name)
    });
    paths.extend(luna_abi::docs::kind_files(dir).iter().map(|f| dir.join(f)));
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

/// `docs.search`: `{hits: [{id, kind, module, title, summary, score, lang, stale?, enabled,
/// loaded}], total}`; `enabled` is false for an entry of a module that is disabled or not
/// loaded, `loaded` false for one of a module that is not in the App.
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

/// `docs.get`: `{entry, module, enabled, loaded, capability?, refs?}`, the entry and its refs in the
/// language `lang` resolves to, the capability's descriptor in English.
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
    let (enabled, loaded) = store.state(&module);
    let mut out = json!({ "entry": entry, "module": module, "enabled": enabled, "loaded": loaded });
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
    /// Its module is loaded and enabled.
    enabled: bool,
    /// Its module is in the App.
    loaded: bool,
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
            enabled: self.enabled,
            loaded: self.loaded,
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
    /// The average document length per language.
    avg_len: HashMap<String, f64>,
}

impl Index {
    fn new<'a>(
        modules: impl Iterator<Item = (&'a str, &'a Parsed)>,
        caps: &CapabilityRegistry,
    ) -> Self {
        // Each entry with its module, its capability and its module's `(enabled, loaded)`.
        type Work<'a> = (
            &'a str,
            Cow<'a, DocEntry>,
            Option<&'a CapabilityDesc>,
            (bool, bool),
        );
        let mut work: Vec<Work> = Vec::new();
        let mut translations: Vec<&Translation> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (module, docs) in modules {
            let mut won = std::collections::HashSet::new();
            for e in docs.entries.iter().filter(|e| seen.insert(e.id.as_str())) {
                let cap = (e.kind == "capability").then(|| caps.get(&e.id)).flatten();
                work.push((module, Cow::Borrowed(e), cap, (docs.enabled, docs.loaded)));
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
            work.push((
                module,
                Cow::Owned(capability_entry(d)),
                Some(d),
                (true, true),
            ));
        }
        let entries = par_map(&work, |(module, e, cap, state)| {
            indexed(module, e, *cap, *state)
        });
        let at: HashMap<&str, usize> = (work.iter().enumerate())
            .map(|(i, w)| (w.1.id.as_str(), i))
            .collect();
        let of: Vec<(usize, &Translation)> = (translations.iter())
            .filter_map(|t| at.get(t.entry.id.as_str()).map(|&i| (i, *t)))
            .collect();
        // Each translation's document is built on its own, on rayon's pool as the English ones.
        let translated = par_map(&of, |&(i, t)| {
            (i, translation_indexed(&entries[i], &work[i].1, t))
        });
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
        // A term is as rare as the entries it is in, in any of their languages, so the English
        // and code a translation repeats changes no English score. Counted for the query's terms
        // only, so building the index counts none.
        let df: HashMap<&str, f64> = (terms.iter())
            .map(|t| {
                let mut has: Vec<bool> = (self.entries.iter())
                    .map(|e| e.tf.contains_key(t))
                    .collect();
                for (i, d) in &self.translated {
                    has[*i] |= d.tf.contains_key(t);
                }
                (t.as_str(), has.into_iter().filter(|h| *h).count() as f64)
            })
            .collect();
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
                let df = df[t.as_str()];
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
                                  "score": (score * 1000.0).round() / 1000.0, "lang": e.lang,
                                  "enabled": e.enabled, "loaded": e.loaded });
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

/// `(enabled, loaded)` is its module's state.
fn indexed(
    module: &str,
    e: &DocEntry,
    cap: Option<&CapabilityDesc>,
    (enabled, loaded): (bool, bool),
) -> Indexed {
    let mut i = Indexed {
        id: e.id.clone(),
        kind: e.kind.clone(),
        module: module.to_string(),
        title: match e.title.is_empty() {
            true => e.id.clone(),
            false => e.title.clone(),
        },
        summary: e.summary.clone(),
        since: e.since.clone(),
        deprecated: e.deprecated.is_some() || cap.is_some_and(|c| c.deprecated.is_some()),
        lang: "en".into(),
        stale: false,
        enabled,
        loaded,
        tf: HashMap::new(),
        len: 0.0,
    };
    i.add(&e.id, ID_BOOST);
    i.add(&e.title, TITLE_BOOST);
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
        // A capability's nested properties are its params too.
        let mut params = String::new();
        let top = c.input_schema.get("properties").and_then(Value::as_object);
        for p in top.into_iter().flat_map(|t| t.values()) {
            schema_params(p, &mut params);
            if let Some(items) = p.get("items") {
                schema_params(items, &mut params);
            }
        }
        i.add(&params, PARAM_BOOST);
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
    if !tr.title.is_empty() {
        i.title.clone_from(&tr.title);
    }
    i.add(&tr.id, ID_BOOST);
    i.add(&tr.title, TITLE_BOOST);
    i.add(&tr.keywords.join(" "), KEYWORD_BOOST);
    i.add(&tr.summary, SUMMARY_BOOST);
    for f in tr.params.iter().chain(&tr.fields) {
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

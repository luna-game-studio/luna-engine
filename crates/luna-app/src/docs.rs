//! Structured docs: the entries each module ships in `docs/*.luna`, loaded with the module,
//! dropped on unload, searched with BM25 and served by `docs.search` and `docs.get`.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{CapError, CapabilityDesc, CapabilityRegistry};

/// One doc file a module embeds: its path relative to the docs root (`crates/<crate>/docs/
/// <file>.luna`) and its text. With a docs root set, the file at that path is read instead.
pub type DocFile = (&'static str, &'static str);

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

struct ModuleDocs {
    module: String,
    files: Vec<Text>,
    /// Parsed on first use, with the problems of files that did not parse.
    parsed: Option<(Vec<DocEntry>, Vec<String>)>,
}

/// The entries of the loaded modules, and the index over them.
#[derive(Default)]
pub(crate) struct DocStore {
    root: Option<PathBuf>,
    modules: Vec<ModuleDocs>,
    version: u64,
    /// Built for this docs version and catalog version.
    index: Option<(u64, u64, Index)>,
}

impl DocStore {
    pub(crate) fn insert(&mut self, module: &str, files: Vec<Text>) {
        self.remove(module);
        self.modules.push(ModuleDocs {
            module: module.to_string(),
            files,
            parsed: None,
        });
        self.version += 1;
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

    /// `(module, entries)` of every loaded module, parsing what was not parsed yet.
    pub(crate) fn modules(&mut self) -> impl Iterator<Item = (&str, &[DocEntry])> {
        let todo: Vec<&mut ModuleDocs> = self
            .modules
            .iter_mut()
            .filter(|m| m.parsed.is_none())
            .collect();
        let root = self.root.as_deref();
        let parsed = par_map(&todo, |m| parse_files(&m.files, root));
        todo.into_iter()
            .zip(parsed)
            .for_each(|(m, p)| m.parsed = Some(p));
        let modules = self.modules.iter();
        modules.map(|m| (m.module.as_str(), &m.parsed.as_ref().unwrap().0[..]))
    }

    /// Why some of `module`'s doc files did not load.
    pub(crate) fn errors(&mut self, module: &str) -> Vec<String> {
        let _ = self.modules().count();
        let m = self.modules.iter().find(|m| m.module == module);
        m.and_then(|m| m.parsed.as_ref())
            .map_or(Vec::new(), |p| p.1.clone())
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
        let found = self.modules().find_map(|(m, entries)| {
            let e = entries.iter().find(|e| e.id == id)?;
            Some((m.to_string(), e.clone()))
        });
        found.or_else(|| {
            caps.get(id)
                .map(|d| (d.module.clone(), capability_entry(d)))
        })
    }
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

fn parse_files(files: &[Text], root: Option<&Path>) -> (Vec<DocEntry>, Vec<String>) {
    let (mut entries, mut errors) = (Vec::new(), Vec::new());
    for f in files {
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
        let parsed = text.ok_or_else(|| "cannot be read".to_string());
        match parsed.and_then(|t| parse_doc_file(&t)) {
            Ok(e) => entries.extend(e),
            Err(e) => errors.push(format!("doc file {name}: {e}")),
        }
    }
    errors.iter().for_each(|e| eprintln!("{e}"));
    (entries, errors)
}

#[cfg(not(target_arch = "wasm32"))]
fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

#[cfg(target_arch = "wasm32")]
fn read(_: &Path) -> Option<String> {
    None
}

/// The `*.luna` files of a hot module's doc directory, sorted by name.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn dir_files(dir: &Path) -> Vec<Text> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = read
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "luna"))
        .collect();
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
}

const DEFAULT_LIMIT: usize = 8;
const MAX_LIMIT: usize = 50;

/// `docs.search`: `{hits: [{id, kind, module, title, summary, score}], total}`.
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
    let hits = store.index(caps).search(&a.query, |e| {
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
}

/// `docs.get`: `{entry, module, capability?, refs?}`.
pub(crate) fn get(
    store: &mut DocStore,
    caps: &CapabilityRegistry,
    args: Value,
) -> Result<Value, CapError> {
    let a: GetArgs =
        serde_json::from_value(args).map_err(|e| CapError::InvalidArgs(e.to_string()))?;
    let Some((module, mut entry)) = store.find(caps, &a.id) else {
        let near = store.index(caps).closest(&a.id, 3);
        return Err(CapError::NotFound(format!(
            "no doc entry `{}`; closest: {}",
            a.id,
            near.join(", ")
        )));
    };
    let cap = caps.get(&entry.id);
    if entry.deprecated.is_none() {
        entry.deprecated = cap.and_then(|d| d.deprecated.clone());
    }
    let mut out = json!({ "entry": entry, "module": module });
    if let Some(d) = cap {
        out["capability"] = d.to_json();
    }
    if !entry.refs.is_empty() {
        let refs: Vec<Value> = entry
            .refs
            .iter()
            .filter_map(|r| store.find(caps, r))
            .map(|(_, e)| json!(e))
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

fn is_cjk(c: char) -> bool {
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
    /// Field-boosted term frequencies.
    tf: HashMap<String, f64>,
    len: f64,
}

impl Indexed {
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

/// BM25 over the loaded entries and the capabilities that have none, with per-field boosts.
pub(crate) struct Index {
    entries: Vec<Indexed>,
    df: HashMap<String, usize>,
    avg_len: f64,
}

impl Index {
    fn new<'a>(
        modules: impl Iterator<Item = (&'a str, &'a [DocEntry])>,
        caps: &CapabilityRegistry,
    ) -> Self {
        let mut work: Vec<(&str, Cow<DocEntry>, Option<&CapabilityDesc>)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (module, list) in modules {
            for e in list.iter().filter(|e| seen.insert(e.id.as_str())) {
                let cap = (e.kind == "capability").then(|| caps.get(&e.id)).flatten();
                work.push((module, Cow::Borrowed(e), cap));
            }
        }
        for (module, d) in caps.iter().filter(|(_, d)| !seen.contains(d.id.as_str())) {
            work.push((module, Cow::Owned(capability_entry(d)), Some(d)));
        }
        let entries = par_map(&work, |(module, e, cap)| indexed(module, e, *cap));
        let mut df = HashMap::new();
        for e in &entries {
            for term in e.tf.keys() {
                *df.entry(term.clone()).or_insert(0) += 1;
            }
        }
        let avg_len = entries.iter().map(|e| e.len).sum::<f64>() / entries.len().max(1) as f64;
        Index {
            entries,
            df,
            avg_len,
        }
    }

    /// Matching entries that pass `keep`, best first, as hit JSON. An exact id or title match
    /// (case-insensitive) always ranks first, deprecated entries after every other hit. An empty
    /// query matches every entry, in id order.
    fn search(&self, query: &str, keep: impl Fn(&Indexed) -> bool) -> Vec<Value> {
        let listing = query.trim().is_empty();
        let mut terms = tokenize(query);
        terms.sort();
        terms.dedup();
        let exact = query.trim().to_lowercase();
        let n = self.entries.len() as f64;
        let mut scored: Vec<(bool, f64, &Indexed)> = Vec::new();
        for e in self.entries.iter().filter(|e| keep(e)) {
            let mut score = 0.0;
            for t in &terms {
                let Some(&tf) = e.tf.get(t) else { continue };
                let df = self.df[t] as f64;
                let idf = (1.0 + (n - df + 0.5) / (df + 0.5)).ln();
                score += idf * tf * (K1 + 1.0) / (tf + K1 * (1.0 - B + B * e.len / self.avg_len));
            }
            if e.kind == "operation" {
                score *= OPERATION_BOOST;
            }
            let is_exact = e.id.to_lowercase() == exact || e.title.to_lowercase() == exact;
            if score > 0.0 || is_exact || listing {
                scored.push((is_exact, score, e));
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
            json!({ "id": e.id, "kind": e.kind, "module": e.module, "title": e.title,
                    "summary": e.summary, "score": (score * 1000.0).round() / 1000.0 })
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

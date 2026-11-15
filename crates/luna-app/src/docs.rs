//! Structured docs: the operations each module ships as `docs/<name>.md` and the reference
//! entries of its `docs/*.luna`, with their translations (`docs/<name>.<lang>.md`), loaded with
//! the module, dropped on unload, searched with BM25 and served by `docs.search` and `docs.get`
//! in the language asked for.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{CapError, CapabilityDesc, CapabilityRegistry};

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod markdown;

/// One doc file a module embeds: its path relative to the docs root (`crates/<crate>/docs/
/// <file>.luna`) and its text. With a docs root set, the file at that path is read instead.
pub type DocFile = (&'static str, &'static str);

/// The doc files a static module embeds for [`Module::docs`](crate::Module::docs), each named by
/// its path under the docs root (the workspace): natively the `(path, text)` pairs, on wasm32
/// none, since the browser takes operations and their translations from the pack as JSON.
// shortcut: the text is read two directories above the calling crate, where every module crate
// of the workspace sits (`crates/<name>`, `examples/<name>`); give the macro the crate's path
// when a module crate sits elsewhere.
#[macro_export]
macro_rules! doc_files {
    ($($path:literal),* $(,)?) => {{
        #[cfg(not(target_arch = "wasm32"))]
        let files: ::std::vec::Vec<$crate::DocFile> = ::std::vec![$((
            $path,
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../", $path)),
        )),*];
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
    let md = markdown::read(text)?;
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

/// A translated operation file's front matter.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TranslationFront {
    id: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(default)]
    source: String,
}

/// An entry's text in another language. Served in that language, the entry takes each field the
/// translation holds; the rest, example code included, stays the English entry's.
// The browser reads no translation file, so it never checks one.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Clone, Debug, Default)]
pub(crate) struct Translation {
    pub(crate) lang: String,
    /// The file it was read from.
    pub(crate) file: String,
    /// Its text in an entry's shape: `summary`, `keywords`, `goal`, `steps`, `details` and the
    /// examples' titles (and their code, which only the checks read).
    pub(crate) entry: DocEntry,
    /// The hash of the English it was made from, as written.
    pub(crate) source: String,
    /// Where its parts are in the file.
    pub(crate) lines: Lines,
}

/// The lines a translation file's parts start on.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Clone, Debug, Default)]
pub(crate) struct Lines {
    pub(crate) front: u32,
    pub(crate) id: u32,
    pub(crate) summary: u32,
    pub(crate) goal: u32,
    pub(crate) details: u32,
    pub(crate) steps: Vec<u32>,
    pub(crate) examples: Vec<u32>,
}

/// Parses a translated operation file (`docs/<name>.<lang>.md`): front matter with `id`,
/// `summary`, `keywords` and `source`, and either no body or the whole body translated.
#[cfg(not(target_arch = "wasm32"))]
fn parse_translation(text: &str) -> Result<Translation, Vec<luna_data::Diagnostic>> {
    let md = markdown::read(text)?;
    let front: TranslationFront = md.front()?;
    let at = |key: &str| {
        let item = md.front.as_table().and_then(|t| t.get(key));
        item.map_or(md.at(0).line, |i| i.at.line + md.front_line)
    };
    let lines = Lines {
        front: md.at(0).line,
        id: at("id"),
        summary: at("summary"),
        goal: md.goal_line,
        details: md.details_line,
        steps: md.steps.iter().map(|s| s.1).collect(),
        examples: md.examples.iter().map(|e| e.1).collect(),
    };
    Ok(Translation {
        entry: DocEntry {
            id: front.id,
            kind: "operation".into(),
            summary: front.summary,
            keywords: front.keywords,
            goal: md.goal,
            steps: md.steps.into_iter().map(|s| s.0).collect(),
            details: md.details,
            examples: md.examples.into_iter().map(|e| e.0).collect(),
            ..Default::default()
        },
        source: front.source,
        lines,
        ..Default::default()
    })
}

/// The English an entry's translation is made from: its text under the keys a translation uses,
/// empty fields left out (`summary`, `details`, `keywords`, `goal`, `steps`,
/// `examples.<n>.title`, and an operation's `examples.<n>.code`, which its translated file
/// copies).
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
    let mut examples = serde_json::Map::new();
    for (n, x) in e.examples.iter().enumerate() {
        let mut example = serde_json::Map::new();
        if !x.title.is_empty() {
            example.insert("title".into(), json!(x.title));
        }
        if e.kind == "operation" {
            example.insert("code".into(), json!(x.code));
        }
        if !example.is_empty() {
            examples.insert(n.to_string(), Value::Object(example));
        }
    }
    if !examples.is_empty() {
        view.insert("examples".into(), Value::Object(examples));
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
    /// Parsed on first use.
    parsed: Option<Parsed>,
}

/// A module's docs, parsed: its entries, their translations and why some of its files did not
/// load.
#[derive(Default)]
pub(crate) struct Parsed {
    pub(crate) entries: Vec<DocEntry>,
    pub(crate) translations: Vec<Translation>,
    /// The operations' files, by id: their paths without `.md`.
    pub(crate) files: Vec<(String, String)>,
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
    /// and language (`luna.scene.zh-Hans`: its translations): they replace the modules'
    /// Markdown.
    packed: Option<HashMap<String, String>>,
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
                return parse_files(&m.files, root, true);
            };
            let mut docs = parse_files(&m.files, root, false);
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
                match packed_translations(key, lang, json, &docs.entries) {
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
    /// loaded translation is in), through CLDR's fallback chain; English without a tag.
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

/// The translations a pack holds as `docs/<key>.json`, in the table form `table` writes, of
/// the module's `english` entries. An example index must be one of its English entry's.
fn packed_translations(
    key: &str,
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
        if let Some(n) = t.examples.keys().find(|n| **n >= count) {
            return Err(format!(
                "`{id}` titles examples.{n}, but its English has {count} examples"
            ));
        }
        let mut examples = vec![DocExample::default(); count];
        t.examples
            .into_iter()
            .for_each(|(n, x)| examples[n].title = x.title);
        let entry = DocEntry {
            id,
            summary: t.summary,
            details: t.details,
            keywords: t.keywords,
            goal: t.goal,
            steps: t.steps,
            examples,
            ..Default::default()
        };
        Ok(Translation {
            lang: lang.to_string(),
            file: format!("docs/{key}.json"),
            entry,
            source: t.source,
            ..Default::default()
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

/// Parses a module's doc files; its Markdown ones only with `markdown`. Files that do not load
/// are in its `errors`.
fn parse_files(files: &[Text], root: Option<&Path>, markdown: bool) -> Parsed {
    let mut docs = Parsed::default();
    #[cfg(not(target_arch = "wasm32"))]
    let mut operations: Vec<(String, String)> = Vec::new();
    // The browser reads no Markdown: its operations come from the pack.
    let markdown = markdown && cfg!(not(target_arch = "wasm32"));
    for f in files
        .iter()
        .filter(|f| markdown || !f.name().ends_with(".md"))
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
        if name.ends_with(".md") {
            operations.push((name.into_owned(), text.into_owned()));
            continue;
        }
        match parse_doc_file(&text) {
            Ok(e) => docs.entries.extend(e),
            Err(e) => docs.errors.push(format!("doc file {name}: {e}")),
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    markdown_files(operations, &mut docs);
    docs
}

/// Reads `(name, text)` Markdown files into `docs`: operations, and translations, each of which
/// must name its English file by its stem (`<stem>.<lang>.md`) and hold that file's id.
#[cfg(not(target_arch = "wasm32"))]
fn markdown_files(files: Vec<(String, String)>, docs: &mut Parsed) {
    let mut english: Vec<(&str, String)> = Vec::new();
    let mut translated: Vec<(&str, &str, Translation)> = Vec::new();
    for (name, text) in &files {
        let stem = name.strip_suffix(".md").unwrap_or(name);
        // An English operation's file name holds no dot before `.md`; its directories may.
        let file = stem.rsplit(['/', '\\']).next().unwrap_or(stem);
        let tagged = file.rsplit_once('.').map(|(_, tag)| tag);
        let parsed = match tagged.map(|tag| (&stem[..stem.len() - tag.len() - 1], tag)) {
            Some((of, tag)) => parse_translation(text).map(|mut t| {
                t.lang = tag.to_string();
                translated.push((name, of, t));
            }),
            None => parse_operation(text).map(|e| {
                english.push((stem, e.id.clone()));
                docs.entries.push(e);
            }),
        };
        if let Err(found) = parsed {
            docs.errors.extend(found.iter().map(|d| located(name, d)));
        }
    }
    docs.files.extend(
        english
            .iter()
            .map(|(stem, id)| (id.clone(), stem.to_string())),
    );
    for (name, of, mut t) in translated {
        let id = english.iter().find(|(stem, _)| *stem == of).map(|e| &e.1);
        let problem = match (crate::lang::spelling(&t.lang), id) {
            (Err(e), _) => Some(format!("doc file {name}: {e}")),
            (Ok(tag), _) if tag != t.lang => {
                Some(format!("doc file {name}: write the language as {tag}"))
            }
            (_, None) => Some(format!(
                "doc file {name}: {of}.md, the English file it translates, is not beside it; a \
                 translation is named <English file's stem>.<language>.md"
            )),
            (_, Some(id)) if *id != t.entry.id => Some(format!(
                "doc file {name}:{}:1: `id` is \"{}\"; its English file's is \"{id}\"",
                t.lines.id, t.entry.id
            )),
            _ => None,
        };
        match problem {
            Some(p) => docs.errors.push(p),
            None => {
                t.file = name.to_string();
                docs.translations.push(t);
            }
        }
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

/// The `*.luna` and `*.md` files of a hot module's doc directory, sorted by name.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn dir_files(dir: &Path) -> Vec<Text> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = read
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "luna" || e == "md"))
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

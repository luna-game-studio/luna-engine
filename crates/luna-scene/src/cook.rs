//! Cooking: a package (kind `package`) describes one build, and [`cook`] turns the project into
//! that build's pack. Its roots (the project's `main_scene`, the package's `include` and the
//! assets its `include_paths` match) and everything they reference become binary scenes;
//! files its `include_paths` match that are no asset ship raw; the project file, the module
//! manifests below its `module_dirs` and their sources (and docs, when `docs` lists languages)
//! ship as text. With `docs`, each enabled module's operations ship as `docs/<module>.json`, and
//! its translations into each other language listed as `docs/<module>.<lang>.json`. The string
//! tables of the package's `languages` ship as JSON: the project's as
//! `strings/<lang>.strings.json` and those of the modules below `module_dirs` as
//! `strings/<module>/<lang>.strings.json`. Sources, import descriptions, presets and settings
//! never ship.

use std::collections::HashSet;
use std::path::Path;

use luna_data::{Item, Table};
use luna_ecs::Registry;
use luna_format::{Document, Line, Op, Section, Value};
use serde::Deserialize;

use crate::assets::{ASSETS, PROJECT_BLOB};
use crate::database::{self, Shared, find, has_id, lock, parse_toml, read, read_doc};
use crate::index::is_source;
use crate::pack::{PackEntry, write_pack};
use crate::scene::{AssetId, refs_in, save};

/// A package file (kind `package`): one build of the project.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    /// The header's name (`web`).
    pub name: String,
    /// `linux`, `windows`, `macos` or `web`.
    pub platform: String,
    /// `debug` or `release`.
    pub profile: String,
    /// Custom feature tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// References (`@path#id`) to roots beyond the project's `main_scene`.
    #[serde(default)]
    pub include: Vec<String>,
    /// Globs of project paths to ship: assets with what they reference, other files raw.
    #[serde(default)]
    pub include_paths: Vec<String>,
    /// Globs of project paths never shipped; they win over everything else.
    #[serde(default)]
    pub exclude_paths: Vec<String>,
    /// The languages whose docs the pack carries, English first (`[en, zh-CN]`): the docs of
    /// the modules below the project's `module_dirs`, every enabled module's operations and, for
    /// each other language, their translations. None when left out.
    #[serde(default)]
    pub docs: Vec<String>,
    /// The languages whose string tables and fonts the pack carries, English first, each one
    /// of the project's (`[en, zh-CN]`); the project's when left out.
    #[serde(default)]
    pub languages: Vec<String>,
    /// Where the pack is written, relative to the project root.
    pub output: String,
    /// The file's text: its `[importer]` sections replace the project's while cooking, and its
    /// `[singleton]` sections add to the project's in the pack.
    #[serde(skip)]
    text: String,
}

impl Package {
    /// Reads a package file's text, `[when]` sections applied for the package's own tags.
    /// Errors start with their `line:col`.
    pub fn from_text(text: &str) -> Result<Package, String> {
        let doc = luna_format::parse(text).map_err(|e| e.to_string())?;
        let Some(head) = doc.sections.first().filter(|s| s.kind == "package") else {
            return Err("a package file starts with `[package <name>]`".into());
        };
        let header = |s: &Section| -> Result<Package, String> {
            let only = Document {
                sections: vec![s.clone()],
            };
            luna_format::from_document(&only).map_err(|e| e.to_string())
        };
        let own = header(head)?;
        let at = |span: luna_format::Span, m: String| {
            let e = luna_format::Error {
                line: span.line,
                col: span.col,
                message: m,
            };
            e.to_string()
        };
        if !["linux", "windows", "macos", "web"].contains(&own.platform.as_str()) {
            let m = format!(
                "`platform` is linux, windows, macos or web, not `{}`",
                own.platform
            );
            return Err(at(head.span, m));
        }
        if !["debug", "release"].contains(&own.profile.as_str()) {
            let m = format!("`profile` is debug or release, not `{}`", own.profile);
            return Err(at(head.span, m));
        }
        let doc = doc.resolve(&own.feature_tags());
        for s in doc.sections.iter().skip(1) {
            if !matches!(s.kind.as_str(), "singleton" | "importer") || s.name.is_none() {
                let m = format!(
                    "`[{}]` is not a section of a package; it has `[importer <importer>]` and \
                     `[singleton <module>]`",
                    s.kind
                );
                return Err(at(s.span, m));
            }
        }
        let mut package = header(&doc.sections[0])?;
        // Spelled as the docs' and the tables' file names spell it, so `zh-Hans` is not packed
        // as nothing.
        for (key, list) in [("docs", &package.docs), ("languages", &package.languages)] {
            let line = doc.sections[0].lines.iter().rfind(|l| l.key == key);
            let span = line.map_or(head.span, |l| l.span);
            for lang in list {
                let m = match luna_app::lang::spelling(lang) {
                    Ok(s) if &s == lang => continue,
                    Ok(s) => format!("`{key}` lists `{lang}`: write `{s}`"),
                    Err(e) => format!("`{key}` lists `{lang}`: {e}"),
                };
                return Err(at(span, m));
            }
            if key == "languages" && list.first().is_some_and(|l| l != "en") {
                let m = "`languages` starts with en, which every other language is translated \
                         from";
                return Err(at(span, m.into()));
            }
        }
        package.text = text.to_string();
        Ok(package)
    }

    /// The feature tags active while cooking: `web`, or `native` and the platform's; the
    /// profile; the custom tags.
    pub fn feature_tags(&self) -> Vec<String> {
        let mut tags = match self.platform.as_str() {
            "web" => vec!["web".to_string()],
            os => vec!["native".to_string(), os.to_string()],
        };
        tags.push(self.profile.clone());
        tags.extend(self.tags.iter().cloned());
        tags
    }
}

/// A cooked package: the pack's bytes, the sources whose importer ran (none when the import
/// cache held them all), and per language packed, in the package's order, the messages of its
/// packed tables.
#[derive(Debug)]
pub struct Cooked {
    pub pack: Vec<u8>,
    pub imported: Vec<String>,
    pub languages: Vec<(String, usize)>,
}

/// Whether `path` matches `glob`: `*` any characters but `/`, `?` one of them, `**` any
/// characters, and `**/` also no directory at all.
pub(crate) fn glob(glob: &str, path: &str) -> bool {
    fn at(g: &[u8], p: &[u8]) -> bool {
        match g {
            [] => p.is_empty(),
            [b'*', b'*', rest @ ..] => {
                let zero_dirs = rest.strip_prefix(b"/").is_some_and(|r| at(r, p));
                zero_dirs || (0..=p.len()).any(|i| at(rest, &p[i..]))
            }
            [b'*', rest @ ..] => (0..=p.len())
                .take_while(|&i| i == 0 || p[i - 1] != b'/')
                .any(|i| at(rest, &p[i..])),
            [b'?', rest @ ..] => p.first().is_some_and(|&c| c != b'/') && at(rest, &p[1..]),
            [c, rest @ ..] => p.first() == Some(c) && at(rest, &p[1..]),
        }
    }
    at(glob.as_bytes(), path.as_bytes())
}

/// Cooks `package` from the project of `luna.assets` in `registry` into a pack, with the
/// package's feature tags active and its `[importer]` sections in place of the project's;
/// the App's tags are put back after. Imports reuse the import cache's entries whose key
/// matches. `operations` (by module; `asset.pack` hands the enabled modules' when the package
/// lists docs languages) ship as `docs/<module>.json`, each the JSON list of the module's
/// entries, and `translations` (module, language, the module's translations keyed by entry id)
/// as `docs/<module>.<lang>.json`, with sorted keys.
pub fn cook(
    registry: &mut Registry,
    package: &Package,
    operations: &[(String, Vec<luna_app::DocEntry>)],
    translations: &[(String, String, serde_json::Value)],
) -> Result<Cooked, String> {
    let db = database::get(registry).ok_or("luna.assets is not loaded")?;
    let before = luna_app::tags(registry);
    luna_app::set_tags(registry, &package.feature_tags());
    lock(&db).package = Some(package.text.clone());
    let cooked = cook_in(registry, &db, package, operations, translations);
    lock(&db).package = None;
    luna_app::set_tags(registry, &before);
    cooked
}

/// The words and strings of a list value.
fn words(list: Option<&Value>) -> Vec<String> {
    let Some(Value::List(list)) = list else {
        return Vec::new();
    };
    let word = |v: &Value| match v {
        Value::Str(s) | Value::Word(s) => Some(s.clone()),
        _ => None,
    };
    list.iter().filter_map(word).collect()
}

/// The value of header line `key` of `doc`.
fn header_value<'a>(doc: &'a Document, key: &str) -> Option<&'a Value> {
    let line = doc.sections.first()?.lines.iter().find(|l| l.key == key)?;
    match &line.op {
        Op::Set(v) => Some(v),
        _ => None,
    }
}

/// The keys of a message that hold text a player reads.
const FORMS: [&str; 7] = ["text", "zero", "one", "two", "few", "many", "other"];

/// A string table as a pack carries it: without the `description` of any message, which is
/// written for translators.
fn packed_table(item: &Item) -> Item {
    let Some(table) = item.as_table() else {
        return item.clone();
    };
    let mut out = Table::new();
    for (key, item) in table.iter().filter(|(k, _)| k.name != "description") {
        out.insert(key.name.as_str(), packed_table(item));
    }
    Item::new(luna_data::Value::Table(out))
}

/// The messages of a string table below `id`, each id with the text of its forms.
fn messages(table: &Table, id: &str, out: &mut Vec<(String, String)>) {
    let mut text = String::new();
    for (key, item) in table.iter() {
        match &item.value {
            luna_data::Value::String(s) if FORMS.contains(&key.name.as_str()) => text.push_str(s),
            luna_data::Value::Table(t) if id.is_empty() => messages(t, &key.name, out),
            luna_data::Value::Table(t) => messages(t, &format!("{id}.{}", key.name), out),
            _ => {}
        }
    }
    if !text.is_empty() {
        out.push((id.to_string(), text));
    }
}

/// The language a table file is named for (`strings/zh-CN.strings.toml`), when it sits in
/// directory `dir`.
fn table_language<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    let name = path.strip_prefix(dir)?.strip_suffix(".strings.toml")?;
    (!name.contains('/')).then_some(name)
}

/// `.luna` text in canonical form.
fn canonical(path: &str, text: &str) -> Result<String, String> {
    let doc = luna_format::parse(text).map_err(|e| format!("{path}:{e}"))?;
    Ok(luna_format::write(&doc))
}

fn cook_in(
    registry: &mut Registry,
    db: &Shared,
    package: &Package,
    operations: &[(String, Vec<luna_app::DocEntry>)],
    translations: &[(String, String, serde_json::Value)],
) -> Result<Cooked, String> {
    let tags = luna_app::tags(registry);
    let project = luna_app::state_blob(registry, ASSETS, PROJECT_BLOB).unwrap_or_default();
    let project = String::from_utf8_lossy(project).into_owned();
    let project_doc = match project.is_empty() {
        true => Document::default(),
        false => luna_format::parse(&project).map_err(|e| format!("project.luna:{e}"))?,
    };
    let resolved = project_doc.resolve(&tags);
    let excluded = |p: &str| package.exclude_paths.iter().any(|g| glob(g, p));
    let included = |p: &str| package.include_paths.iter().any(|g| glob(g, p));
    let (root, files) = {
        let d = lock(db);
        (d.root.clone(), d.index.files().clone())
    };
    // The languages packed: the package's, else the project's, else every language a table is
    // in.
    let listed = words(header_value(&resolved, "languages"));
    let spelled = |t: String| luna_app::lang::parse(&t).unwrap_or(t);
    let listed: Vec<String> = listed.into_iter().map(spelled).collect();
    let foreign = |l: &&String| !listed.is_empty() && !listed.contains(l);
    if let Some(lang) = package.languages.iter().find(foreign) {
        return Err(format!(
            "package `languages` lists `{lang}`, which the project does not list; its languages \
             are {}",
            listed.join(", ")
        ));
    }
    let languages = match package.languages.is_empty() {
        true => listed,
        false => package.languages.clone(),
    };
    let packs = |lang: &str| languages.is_empty() || languages.iter().any(|l| l == lang);

    let mut entries = Vec::new();
    let mut roots = Vec::new();
    let reference = |v: &Value, key| {
        let r = crate::luna_text::asset_ref(v, key)?;
        Ok::<_, String>((r.id, r.path))
    };
    if let Some(v) = header_value(&resolved, "main_scene") {
        roots.push(reference(v, "main_scene").map_err(|m| format!("project.luna: {m}"))?);
    }
    for r in &package.include {
        let v = Value::parse_one(r).map_err(|e| format!("package `include`: {e}"))?;
        roots.push(reference(&v, "include").map_err(|m| format!("package `include`: {m}"))?);
    }
    for (path, e) in &files {
        if !included(path) || excluded(path) {
            continue;
        }
        if !is_source(path) {
            if has_id(registry, &e.kind) && !matches!(e.kind.as_str(), "import" | "preset") {
                roots.push((e.id, path.clone()));
            }
            continue;
        }
        match lock(db).index.id(path) {
            Some(id) => roots.push((id, path.clone())),
            None => entries.push(PackEntry {
                id: 0,
                kind: "raw".into(),
                path: path.clone(),
                data: read(&root, path).map_err(|e| e.to_string())?,
            }),
        }
    }

    let mut seen = HashSet::new();
    let mut imported = Vec::new();
    while let Some((id, hint)) = roots.pop() {
        if !seen.insert(id) {
            continue;
        }
        let path = lock(db).path_of(id).map(str::to_string);
        let path = path
            .or_else(|| (!hint.is_empty()).then_some(hint))
            .ok_or_else(|| format!("no file of the project has the id {}", AssetId { id }))?;
        if excluded(&path) {
            continue;
        }
        let (kind, scene) = if is_source(&path) {
            let (scene, ran) = cook_import(registry, db, id, &path)?;
            if ran {
                imported.push(path.clone());
            }
            ("import".to_string(), scene)
        } else {
            let bytes = read(&root, &path).map_err(|e| e.to_string())?;
            let (kind, file) = database::read_entity_file(&path, &String::from_utf8_lossy(&bytes))?;
            let scene = read_doc(registry, &file).map_err(|errors| {
                let lines: Vec<String> = errors.iter().map(|e| format!("{path}:{e}")).collect();
                lines.join("\n")
            })?;
            (kind.to_string(), scene)
        };
        for r in refs_in(&scene).map_err(|e| format!("{path}: {e}"))? {
            if let Some(to) = database::used(registry, r.id, &r.part) {
                roots.push((to.id, to.path));
            }
            roots.push((r.id, r.path));
        }
        entries.push(PackEntry {
            id,
            kind,
            path,
            data: scene,
        });
    }

    let text = |path: &str, text: String, kind: &str| PackEntry {
        id: 0,
        kind: kind.into(),
        path: path.into(),
        data: text.into_bytes(),
    };
    if !project.is_empty() {
        // The header and its `[when]` sections, then the singleton sections of the project and
        // the package's; importer defaults are for cooking only.
        let header = project_doc.sections.iter().skip(1);
        let header = header.take_while(|s| s.kind == "when").cloned();
        let mut doc = Document {
            sections: project_doc
                .sections
                .iter()
                .take(1)
                .cloned()
                .chain(header)
                .collect(),
        };
        if !package.languages.is_empty() {
            // The packed game offers the package's languages, whatever tags it runs with.
            for s in &mut doc.sections {
                s.lines.retain(|l| l.key != "languages");
            }
            let list = languages.iter().cloned().map(Value::Word).collect();
            doc.sections[0]
                .lines
                .push(Line::set("languages", Value::List(list)));
        }
        doc.sections.extend(sections_of(&project_doc, "singleton"));
        let package_doc = luna_format::parse(&package.text).unwrap_or_default();
        doc.sections.extend(sections_of(&package_doc, "singleton"));
        entries.push(text("project.luna", luna_format::write(&doc), "project"));
    }
    let dirs = words(header_value(&resolved, "module_dirs"));
    let dirs: Vec<&str> = dirs.iter().map(|d| d.trim_end_matches('/')).collect();
    let in_dirs = |p: &str| {
        dirs.iter()
            .any(|d| p.strip_prefix(d).is_some_and(|r| r.starts_with('/')))
    };
    // Where string tables are read from and packed to: the project's, then each module's.
    let mut owners = vec![("strings/".to_string(), "strings/".to_string())];
    for (path, e) in files.iter().filter(|(p, _)| in_dirs(p) && !excluded(p)) {
        let ships = match e.kind.as_str() {
            "module" | "api" => true,
            "docs" => !package.docs.is_empty(),
            _ => path.ends_with(".ts") || path.ends_with(".js"),
        };
        if !ships {
            continue;
        }
        let bytes = read(&root, path).map_err(|e| e.to_string())?;
        let body = String::from_utf8_lossy(&bytes).into_owned();
        if e.kind == "module" {
            let manifest = luna_app::ModuleManifest::from_text(&body, &tags);
            let name = manifest.map_err(|e| format!("{path}:{e}"))?.name;
            let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
            owners.push((format!("{dir}/strings/"), format!("strings/{name}/")));
        }
        entries.push(match e.kind.as_str() {
            "" => text(path, body, "raw"),
            kind => text(path, canonical(path, &body)?, kind),
        });
    }
    let mut counts: Vec<(String, usize)> = languages.iter().map(|l| (l.clone(), 0)).collect();
    for (from, to) in &owners {
        for path in files.keys().filter(|p| !excluded(p)) {
            let Some(lang) = table_language(path, from).filter(|l| packs(l)) else {
                continue;
            };
            let bytes = read(&root, path).map_err(|e| e.to_string())?;
            let table = parse_toml(&String::from_utf8_lossy(&bytes)).map_err(|errors| {
                let lines: Vec<String> = errors.iter().map(|e| format!("{path}:{e}")).collect();
                lines.join("\n")
            })?;
            let mut found = Vec::new();
            messages(table.as_table().unwrap_or(&Table::new()), "", &mut found);
            match counts.iter_mut().find(|(l, _)| l == lang) {
                Some((_, n)) => *n += found.len(),
                None => counts.push((lang.to_string(), found.len())),
            }
            let json = luna_data::json::write_sorted(&packed_table(&table));
            entries.push(text(&format!("{to}{lang}.strings.json"), json, "strings"));
        }
    }
    for (module, list) in operations {
        let json = serde_json::to_string(list).map_err(|e| e.to_string())?;
        entries.push(text(&format!("docs/{module}.json"), json, "docs"));
    }
    for (module, lang, table) in translations {
        let path = format!("docs/{module}.{lang}.json");
        entries.push(text(&path, table.to_string(), "docs"));
    }
    let mut paths = HashSet::new();
    entries.retain(|e| paths.insert(e.path.clone()));
    imported.sort();
    Ok(Cooked {
        pack: write_pack(entries),
        imported,
        languages: counts,
    })
}

/// The binary scene of the import of source `path` (asset `id`) for the active tags, and
/// whether an importer ran.
fn cook_import(
    registry: &mut Registry,
    db: &Shared,
    id: u64,
    path: &str,
) -> Result<(Vec<u8>, bool), String> {
    let root = lock(db).root.clone();
    if !Path::new(&root).join(path).is_file() {
        // shortcut: a source imported from bytes the binary carries has no file to import
        // again with the package's settings, so its asset ships as loaded; give such sources
        // files if one needs per-package settings.
        let e = find(registry, id)
            .ok_or_else(|| format!("`{path}` is neither a file nor an imported asset"))?;
        return Ok((save(registry, e).map_err(|e| e.to_string())?, false));
    }
    crate::import::cook(registry, db, path).map_err(|e| e.to_string())
}

/// The sections of `doc` after the header whose kind is `kind`, each with the `[when]` sections
/// after it.
fn sections_of(doc: &Document, kind: &str) -> Vec<Section> {
    let mut keep = false;
    let mut out = Vec::new();
    for s in doc.sections.iter().skip(1) {
        if s.kind != "when" {
            keep = s.kind == kind;
        }
        if keep {
            out.push(s.clone());
        }
    }
    out
}

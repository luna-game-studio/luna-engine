//! Cooking: a package (kind `package`) describes one build, and [`cook`] turns the project into
//! that build's pack. Its roots (the project's `main_scene`, the package's `include` and the
//! assets its `include_paths` match) and everything they reference become binary scenes;
//! files its `include_paths` match that are no asset ship raw; the project file, the module
//! manifests below its `module_dirs` and of its `[module]` sections and their JavaScript (and
//! docs, when `docs` lists languages) ship as text, and a native package's compiled modules'
//! libraries beside the pack. A module whose manifest says `tooling = true` stays out, and a
//! module that ships may not require one. With `docs`, each enabled module's operations ship as `docs/<module>.json`, and
//! its translations into each other language listed as `docs/<module>.<lang>.json`. The string
//! tables of the package's `languages` ship as JSON: the project's as
//! `strings/<lang>.strings.json` and those of the modules below `module_dirs` as
//! `strings/<module>/<lang>.strings.json`. The fonts `[fonts]` names for those languages and
//! for scripts are roots too, each cut to the characters the pack's text is drawn with (the
//! packed tables', the tables' compiled into the enabled modules, the packed scene and entity
//! files', their capitals, what modules add for each language, and a base set), unless its
//! entry says `full = true`. Sources, import descriptions, presets and settings never ship.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use luna_data::{Item, Table};
use luna_ecs::Registry;
use luna_format::{Document, Line, Op, Section, Value};
use serde::{Deserialize, Serialize};

use crate::assets::{ASSETS, LACKING_CHARS_BLOB, PROJECT_BLOB};
use crate::database::{self, Shared, find, has_id, lock, normalize, parse_toml, read, read_doc};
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
    /// The file's text: its `[importer]` sections replace the project's while cooking, its
    /// `[singleton]` sections add to the project's in the pack, and each entry of its `[fonts]`
    /// replaces the project's for its key.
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
            let named = matches!(s.kind.as_str(), "singleton" | "importer") && s.name.is_some();
            if !named && (s.kind != "fonts" || s.name.is_some()) {
                let m = format!(
                    "`[{}]` is not a section of a package; it has `[importer <importer>]`, \
                     `[singleton <module>]` and `[fonts]`",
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
            let twice = (1..list.len()).find(|&i| list[..i].contains(&list[i]));
            if let Some(lang) = twice.map(|i| &list[i]) {
                return Err(at(span, format!("`{key}` lists `{lang}` twice")));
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
/// cache held them all), for a native package the libraries of its compiled modules, which
/// ship beside the pack in `modules/` (each file's name there and where it is now), per
/// language packed, in the package's order, the messages of its packed tables, the fonts of
/// `[fonts]` packed, and the characters no font of their language has.
#[derive(Debug)]
pub struct Cooked {
    pub pack: Vec<u8>,
    pub imported: Vec<String>,
    pub libraries: Vec<(String, std::path::PathBuf)>,
    pub languages: Vec<(String, usize)>,
    pub fonts: Vec<PackedFont>,
    pub lacking: Vec<Lacking>,
    /// A web package's Intl data, per language: `en`'s bytes, then each other language's
    /// beyond `en`'s.
    pub intl: Vec<(String, usize)>,
}

/// Where a web package's pack holds Intl's data for its languages: an ICU4X blob.
pub const INTL_DATA: &str = "intl/data.postcard";

/// A font packed for one key of `[fonts]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PackedFont {
    /// The language or script it is named for.
    pub key: String,
    /// Its path in the project.
    pub font: String,
    /// Packed as it is: an entry naming it says `full`.
    pub whole: bool,
    /// For a cut font, the characters asked for that it has, and so keeps.
    pub kept: usize,
    /// For a cut font, the characters asked for that it lacks.
    pub lacking: usize,
}

/// Characters of a message that none of its language's cut fonts has.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Lacking {
    pub language: String,
    /// The message's id.
    pub message: String,
    pub characters: String,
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

/// One entry of `[fonts]`: the fonts of a language or a script, each an id when its reference
/// has one and a path, and whether they ship whole.
struct Fonts {
    line: Line,
    fonts: Vec<(Option<u64>, String)>,
    full: bool,
}

/// Whether a `[fonts]` key names a script (`Hani`) and not a language.
fn is_script(key: &str) -> bool {
    key.len() == 4 && key.bytes().all(|b| b.is_ascii_alphabetic())
}

/// Reads the `[fonts]` sections of `doc` (the file `from`) into `into`, by key as the project
/// spells it (`zh-CN`, `Hani`), each entry in place of one read before.
fn read_fonts(
    doc: &Document,
    from: &str,
    into: &mut BTreeMap<String, Fonts>,
) -> Result<(), String> {
    for line in (doc.sections.iter().filter(|s| s.kind == "fonts")).flat_map(|s| &s.lines) {
        let wrong = || {
            format!(
                "{from}:{}:{}: `{}` takes an array of font references (`[@fonts/…]`) or a table \
                 of `fonts` and `full`",
                line.span.line, line.span.col, line.key
            )
        };
        let (list, full) = match &line.op {
            Op::Set(Value::Map(fields)) => {
                let (mut list, mut full) = (None, false);
                for (field, value) in fields {
                    match (field.as_str(), value) {
                        ("fonts", list_of) => list = Some(list_of),
                        ("full", Value::Bool(b)) => full = *b,
                        ("full", _) => return Err(wrong()),
                        _ => {
                            return Err(format!(
                                "{from}:{}:{}: `{}` takes `fonts` and `full`, not `{field}`",
                                line.span.line, line.span.col, line.key
                            ));
                        }
                    }
                }
                (list, full)
            }
            Op::Set(v) => (Some(v), false),
            _ => (None, false),
        };
        let Some(Value::List(list)) = list else {
            return Err(wrong());
        };
        let mut fonts = Vec::new();
        for font in list {
            let Value::Asset { path, id, .. } = font else {
                return Err(wrong());
            };
            let id = id
                .as_ref()
                .and_then(|id| luna_data::AssetId::parse(id).ok());
            fonts.push((id.map(|id| id.bits()), path.clone()));
        }
        let key = match is_script(&line.key) {
            true => line.key[..1].to_ascii_uppercase() + &line.key[1..].to_ascii_lowercase(),
            false => luna_app::lang::parse(&line.key).unwrap_or_else(|_| line.key.clone()),
        };
        let line = line.clone();
        into.insert(key, Fonts { line, fonts, full });
    }
    Ok(())
}

/// What every cut font keeps whatever the pack's text is: ASCII, CJK symbols and punctuation,
/// full-width forms, the curly quotes, ellipsis, middle dot and dash, and what the engine draws
/// by itself: the bullet of password fields and lists, the soft hyphen shown where a line breaks
/// at one, and the tatweel that stretches justified Arabic.
pub fn base_set() -> impl Iterator<Item = char> {
    let ranges = ('\u{20}'..='\u{7e}')
        .chain('\u{3000}'..='\u{303f}')
        .chain('\u{ff01}'..='\u{ff5e}');
    ranges.chain("‘’“”…·—•\u{ad}\u{640}".chars())
}

/// A message's text as a font draws it: without its `{name}` placeholders and its markup tags
/// (`[b]`, `[/color]`), a doubled brace one brace.
fn shown(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        let name = after.trim_start_matches('/');
        let end = match c {
            '{' | '}' if after.starts_with(c) => {
                out.push(c);
                Some(1)
            }
            '{' => rest.find('}'),
            '[' if name.starts_with(|c: char| c.is_ascii_alphabetic()) => rest.find(']'),
            _ => None,
        };
        if end.is_none() {
            out.push(c);
        }
        rest = &rest[end.map_or(c.len_utf8(), |end| end + 1)..];
    }
    out
}

/// The language a table file is named for (`strings/zh-CN.strings.toml`), when it sits in
/// directory `dir`.
fn table_language<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    let name = path.strip_prefix(dir)?.strip_suffix(".strings.toml")?;
    (!name.contains('/')).then_some(name)
}

/// The assets `[assets]` of string table `path` shows in place of others: id and path. One that
/// names no asset fails the cook, since the packed game could not show it.
fn remap_targets(db: &Shared, path: &str, table: &Item) -> Result<Vec<(u64, String)>, String> {
    let assets = table.as_table().and_then(|t| t.get("assets"));
    let pairs = assets
        .and_then(Item::as_table)
        .into_iter()
        .flat_map(|t| t.iter());
    let mut out = Vec::new();
    for (_, to) in pairs {
        let at = match to.at == luna_data::Pos::NONE {
            true => path.to_string(),
            false => format!("{path}:{}:{}", to.at.line, to.at.col),
        };
        let Some(text) = to.as_str() else {
            return Err(format!(
                "{at}: [assets] takes the asset shown instead: \"@path#id\""
            ));
        };
        let none = || format!("{at}: {text} names no asset of the project");
        let Ok(luna_data::Reference::Asset { path, id, .. }) = luna_data::Reference::parse(text)
        else {
            return Err(none());
        };
        let d = lock(db);
        let id = match id {
            Some(id) => Some(id.bits()).filter(|&id| d.path_of(id).is_some()),
            None => normalize(&path).ok().and_then(|p| d.id_of(&p)),
        };
        out.push((id.ok_or_else(none)?, path));
    }
    Ok(out)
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

    let text = |path: &str, text: String, kind: &str| PackEntry {
        id: 0,
        kind: kind.into(),
        path: path.into(),
        data: text.into_bytes(),
    };
    let dirs: Vec<String> = (words(header_value(&resolved, "module_dirs")).into_iter())
        .map(|d| d.trim_end_matches('/').to_string())
        .collect();
    // The project's own modules ship with the files of their manifests' directories.
    let sections = crate::modules::module_sections(&project_doc, &tags)
        .map_err(|e| format!("project.luna:{e}"))?;
    let mut dirs = dirs;
    let module_dir =
        |s: &crate::ModuleSection| s.path.rsplit_once('/').map_or("", |(d, _)| d).to_string();
    // A module whose manifest is at the root ships its manifest and the files it reads alone.
    let mut own = Vec::new();
    for s in &sections {
        match module_dir(s).as_str() {
            "" => {
                own.push(s.path.clone());
                // Cooking is native: the web build reads no project files.
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let read = luna_tsc::sources(&Path::new(&root).join(&s.path));
                    own.extend(read.into_iter().flat_map(|r| r.files).map(|(p, _)| p));
                }
            }
            dir => dirs.push(dir.to_string()),
        }
    }
    let in_dirs = |p: &str| {
        own.iter().any(|o| o == p)
            || dirs.iter().any(|d| {
                d.is_empty()
                    || p.strip_prefix(d.as_str())
                        .is_some_and(|r| r.starts_with('/'))
            })
    };
    // Tooling modules stay out of the pack, and no module it carries may require one.
    let mut tooling = Vec::new();
    let mut carried = Vec::new();
    for (path, _) in (files.iter()).filter(|(p, e)| e.kind == "module" && in_dirs(p)) {
        let bytes = read(&root, path).map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&bytes);
        let m = luna_app::ModuleManifest::from_text(&text, &tags);
        let m = m.map_err(|e| format!("{path}:{e}"))?;
        let dir = path.rsplit_once('/').map_or("", |(d, _)| d).to_string();
        match m.tooling {
            true => tooling.push((m.name, dir)),
            false => carried.push(m),
        }
    }
    for m in &carried {
        let required = m.requires.iter().map(|r| &r.name);
        if let Some(t) = required
            .into_iter()
            .find(|r| tooling.iter().any(|(n, _)| n == *r))
        {
            return Err(format!(
                "`{}` would ship and requires `{t}`, a tooling module, which packs leave out",
                m.name
            ));
        }
    }
    let in_tooling = |p: &str| {
        (tooling.iter()).any(|(_, d)| {
            p.strip_prefix(d.as_str())
                .is_some_and(|r| r.starts_with('/'))
        })
    };
    // A native build carries the library of each compiled module, and of each module crate
    // of Rust and JavaScript, whose Rust part runs from it in every form; the web build links
    // them in.
    let mut libraries = Vec::new();
    let packed = |s: &&crate::ModuleSection| package.platform != "web" && !in_tooling(&s.path);
    for s in sections.iter().filter(packed) {
        let manifest = Path::new(&root).join(&s.path);
        let dir = manifest.parent().unwrap_or(Path::new(""));
        let in_crate = dir.join("Cargo.toml").is_file();
        if s.form != crate::Form::Compiled && !in_crate {
            continue;
        }
        let file = crate::library_file(&s.name);
        let from = crate::library_dir(Path::new(&root), &package.profile).join(&file);
        let build = match package.profile.as_str() {
            "release" => "luna-module build --release",
            _ => "luna-module build",
        };
        if !from.is_file() {
            return Err(format!(
                "`{}` ships compiled, and its library {} is not built: run `{build}`",
                s.name,
                from.display(),
            ));
        }
        // A compiled script module's library must be of its files as they are.
        #[cfg(not(target_arch = "wasm32"))]
        if s.form == crate::Form::Compiled
            && luna_tsc::entry(&manifest).is_ok_and(|e| dir.join(e).is_file())
        {
            let contracts = Path::new(&root).join(".luna-cache/contracts");
            library_fits(&s.name, &manifest, &from, &contracts).map_err(|why| {
                format!(
                    "`{}` ships compiled, and its library {} {why}: run `{build}`",
                    s.name,
                    from.display()
                )
            })?;
        }
        libraries.push((file, from));
    }
    let shipped = |p: &str| in_dirs(p) && !excluded(p) && !in_tooling(p);

    // The string tables: the project's, then those beside each module's manifest. `tables`
    // holds every message a packed language shows, the modules' compiled in among them.
    let mut entries = Vec::new();
    let mut owners = vec![("strings/".to_string(), "strings/".to_string())];
    for (path, _) in (files.iter()).filter(|(p, e)| e.kind == "module" && shipped(p)) {
        let bytes = read(&root, path).map_err(|e| e.to_string())?;
        let manifest = luna_app::ModuleManifest::from_text(&String::from_utf8_lossy(&bytes), &tags);
        let name = manifest.map_err(|e| format!("{path}:{e}"))?.name;
        let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        owners.push((format!("{dir}/strings/"), format!("strings/{name}/")));
    }
    let mut counts: Vec<(String, usize)> = languages.iter().map(|l| (l.clone(), 0)).collect();
    let mut tables: Vec<(String, Vec<(String, String)>)> = Vec::new();
    // The assets the packed translations show in place of others, which ship as roots.
    let mut targets = Vec::new();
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
            tables.push((lang.to_string(), found));
            if lang != "en" {
                targets.extend(remap_targets(db, path, &table)?);
            }
            let json = luna_data::json::write_sorted(&packed_table(&table));
            entries.push(text(&format!("{to}{lang}.strings.json"), json, "strings"));
        }
    }
    let compiled = lock(db).strings.clone();
    for (module, path, json) in compiled {
        let name = path.rsplit('/').next().unwrap_or(path);
        let lang = name.split_once(".strings.").map_or(name, |(lang, _)| lang);
        if let (true, Ok(table)) = (packs(lang), luna_data::json::parse(json)) {
            let mut found = Vec::new();
            messages(table.as_table().unwrap_or(&Table::new()), "", &mut found);
            tables.push((lang.to_string(), found));
            if lang != "en" {
                targets.extend(remap_targets(db, &format!("{module} {path}"), &table)?);
            }
        }
    }

    let mut roots = targets;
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

    // The fonts of the packed languages and of scripts, the package's entries over the
    // project's; a font is cut unless an entry naming it says `full`.
    let package_doc = luna_format::parse(&package.text).unwrap_or_default();
    let (mut fonts, mut own) = (BTreeMap::new(), BTreeMap::new());
    read_fonts(&resolved, "project.luna", &mut fonts)?;
    fonts.retain(|key, _| is_script(key) || packs(key));
    read_fonts(&package_doc.resolve(&tags), "package", &mut own)?;
    if let Some(key) = own.keys().find(|key| !is_script(key) && !packs(key)) {
        return Err(format!(
            "package `[fonts]` names `{key}`, which is not one of the languages it packs: {}",
            languages.join(", ")
        ));
    }
    fonts.extend(own);
    let (mut cut, mut whole) = (HashSet::new(), HashSet::new());
    for (key, entry) in &mut fonts {
        for (id, path) in &mut entry.fonts {
            if id.or_else(|| lock(db).id_of(path)).is_none() {
                // A font nothing imported yet gets its id as it would on its first use.
                database::load_path(registry, path)
                    .map_err(|e| format!("loading `{path}` of `[fonts]` {key}: {e}"))?;
            }
            let found = id.or_else(|| lock(db).id_of(path));
            let found = found.ok_or_else(|| format!("`{path}` of `[fonts]` {key} has no id"))?;
            *id = Some(found);
            roots.push((found, path.clone()));
            match entry.full {
                true => whole.insert(found),
                false => cut.insert(found),
            };
        }
    }
    // What a cut font keeps, once the text of every packed scene is known: the characters of
    // the tables, of the scenes, of what modules draw in each packed language, the base set,
    // and the capitals of them all, which a label set to upper case shows.
    let spoken: BTreeSet<&str> = match languages.is_empty() {
        true => tables.iter().map(|t| t.0.as_str()).chain(["en"]).collect(),
        false => languages.iter().map(String::as_str).collect(),
    };
    let kept = |scenes: &BTreeSet<char>| -> String {
        let mut keep: BTreeSet<char> = (tables.iter())
            .flat_map(|(_, found)| found.iter().flat_map(|(_, text)| text.chars()))
            .chain(scenes.iter().copied())
            .chain(base_set())
            .collect();
        let drawn = lock(db).characters.clone();
        for (language, (_, of)) in spoken
            .iter()
            .flat_map(|l| drawn.iter().map(move |d| (l, d)))
        {
            keep.extend(of(language).chars());
        }
        let capitals: Vec<char> = keep.iter().flat_map(|c| c.to_uppercase()).collect();
        keep.extend(capitals);
        keep.into_iter().collect()
    };
    let mut keep: Option<String> = None;
    let mut scenes = BTreeSet::new();
    // The fonts to cut, which wait until every other root is cooked.
    let mut waiting = Vec::new();
    // Per packed font of `[fonts]`: its path and, when it was cut, the characters it lacks.
    let mut packed: BTreeMap<u64, (String, Option<String>)> = BTreeMap::new();

    let mut seen = HashSet::new();
    let mut imported = Vec::new();
    loop {
        while let Some((id, hint)) = roots.pop() {
            if !seen.insert(id) {
                continue;
            }
            let path = lock(db).path_of(id).map(str::to_string);
            let path = path
                .or_else(|| (!hint.is_empty()).then_some(hint))
                .ok_or_else(|| format!("no file of the project has the id {}", AssetId { id }))?;
            let cuts = cut.contains(&id) && !whole.contains(&id);
            let named = cuts || whole.contains(&id);
            if excluded(&path) && named {
                return Err(format!(
                    "`{path}` of `[fonts]` is left out by `exclude_paths`; the packed game \
                     could not load it"
                ));
            }
            if excluded(&path) {
                continue;
            }
            let mut lacking = None;
            let (kind, scene) = if is_source(&path) {
                if cuts && keep.is_none() {
                    waiting.push((id, path));
                    continue;
                }
                let keep = keep.as_ref().filter(|_| cuts);
                let (scene, ran) = cook_import(registry, db, id, &path, keep)?;
                if ran {
                    imported.push(path.clone());
                }
                if cuts {
                    lacking = crate::scene::blob_in(&scene, LACKING_CHARS_BLOB);
                }
                ("import".to_string(), scene)
            } else {
                let bytes = read(&root, &path).map_err(|e| e.to_string())?;
                let text = String::from_utf8_lossy(&bytes);
                scenes.extend(text.chars());
                let (kind, file) = database::read_entity_file(&path, &text)?;
                let scene = read_doc(registry, &file).map_err(|errors| {
                    let lines: Vec<String> = errors.iter().map(|e| format!("{path}:{e}")).collect();
                    lines.join("\n")
                })?;
                (kind.to_string(), scene)
            };
            if named {
                packed.insert(id, (path.clone(), lacking));
            }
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
        if waiting.is_empty() {
            break;
        }
        keep = Some(kept(&scenes));
        for (id, path) in waiting.drain(..) {
            seen.remove(&id);
            roots.push((id, path));
        }
    }

    // The fonts packed under each key naming them, and per language whose fonts were all cut
    // the characters of its messages that none of them has.
    let asked = keep.iter().flat_map(|k| k.chars());
    let asked = asked.filter(|c| !c.is_control()).count();
    let (mut packed_fonts, mut lacking) = (Vec::new(), Vec::new());
    for (key, entry) in &fonts {
        let of: Vec<&(String, Option<String>)> = (entry.fonts.iter())
            .filter_map(|(id, _)| packed.get(&(*id)?))
            .collect();
        for (font, lacks) in &of {
            let lacks = lacks.as_ref().map(|l| l.chars().count());
            packed_fonts.push(PackedFont {
                key: key.clone(),
                font: font.clone(),
                whole: lacks.is_none(),
                kept: lacks.map_or(0, |n| asked - n),
                lacking: lacks.unwrap_or(0),
            });
        }
        let lacks: Vec<&String> = of.iter().filter_map(|(_, l)| l.as_ref()).collect();
        if lacks.is_empty() || lacks.len() != entry.fonts.len() {
            continue;
        }
        // A space no font has would not show in the list.
        let in_none = |c: &char| !c.is_whitespace() && lacks.iter().all(|l| l.contains(*c));
        for (id, text) in tables.iter().filter(|t| &t.0 == key).flat_map(|t| &t.1) {
            let mut characters = String::new();
            for c in shown(text).chars().filter(in_none) {
                if !characters.contains(c) {
                    characters.push(c);
                }
            }
            if !characters.is_empty() {
                lacking.push(Lacking {
                    language: key.clone(),
                    message: id.clone(),
                    characters,
                });
            }
        }
    }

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
        if !languages.is_empty() {
            // The packed game offers the languages cooked, whatever tags it runs with.
            for s in &mut doc.sections {
                s.lines.retain(|l| l.key != "languages");
            }
            let list = languages.iter().cloned().map(Value::Word).collect();
            doc.sections[0]
                .lines
                .push(Line::set("languages", Value::List(list)));
        }
        doc.sections.extend(sections_of(&project_doc, "singleton"));
        // A tooling module's section, with the `[when]` sections after it, stays out with it.
        let mut packed = true;
        let modules = sections_of(&project_doc, "module").into_iter().filter(|s| {
            if s.kind != "when" {
                packed = !tooling.iter().any(|(n, _)| Some(n) == s.name.as_ref());
            }
            packed
        });
        doc.sections.extend(modules);
        doc.sections.extend(sections_of(&package_doc, "singleton"));
        if !fonts.is_empty() {
            // The fonts the packed game holds: the entries as cooked, for any tags.
            doc.sections.push(Section {
                kind: "fonts".into(),
                lines: fonts.values().map(|f| f.line.clone()).collect(),
                ..Section::default()
            });
        }
        let written = luna_format::write(&doc);
        let check = lock(db).project_check;
        if let Some(Err(e)) = check.map(|check| check(&written, &tags)) {
            return Err(format!("the packed project.luna would not open: {e}"));
        }
        entries.push(text("project.luna", written, "project"));
    }
    for (path, e) in files.iter().filter(|(p, _)| shipped(p)) {
        let ships = match e.kind.as_str() {
            "module" | "api" => true,
            // A module's JavaScript: its TypeScript and declarations are the author's tools'.
            _ => path.ends_with(".js"),
        };
        if !ships {
            continue;
        }
        let bytes = read(&root, path).map_err(|e| e.to_string())?;
        let body = String::from_utf8_lossy(&bytes).into_owned();
        entries.push(match e.kind.as_str() {
            "" => text(path, body, "raw"),
            kind => text(path, canonical(path, &body)?, kind),
        });
    }
    for (module, list) in operations {
        let json = serde_json::to_string(list).map_err(|e| e.to_string())?;
        entries.push(text(&format!("docs/{module}.json"), json, "docs"));
    }
    for (module, lang, table) in translations {
        let path = format!("docs/{module}.{lang}.json");
        entries.push(text(&path, table.to_string(), "docs"));
    }
    // A web build reads Intl's data for the languages packed (each table's, when nothing lists
    // them) from the pack.
    #[cfg(all(not(target_arch = "wasm32"), not(feature = "intl-export")))]
    if package.platform == "web" {
        return Err(
            "a web package carries Intl's data, which this build cannot export: build the game \
             with the feature `luna/intl-export`, or cook with `cargo run -p luna --features \
             intl-export --bin luna-asset -- …`"
                .into(),
        );
    }
    #[cfg(all(not(target_arch = "wasm32"), feature = "intl-export"))]
    let intl = match package.platform == "web" {
        true => {
            let spoken: Vec<String> = counts.iter().map(|(l, _)| l.clone()).collect();
            let (blob, bytes) = intl_data(&spoken)?;
            entries.push(PackEntry {
                id: 0,
                kind: "intl".into(),
                path: INTL_DATA.into(),
                data: blob,
            });
            bytes
        }
        false => Vec::new(),
    };
    #[cfg(any(target_arch = "wasm32", not(feature = "intl-export")))]
    let intl = Vec::new();
    let mut paths = HashSet::new();
    entries.retain(|e| paths.insert(e.path.clone()));
    imported.sort();
    Ok(Cooked {
        pack: write_pack(entries),
        imported,
        libraries,
        languages: counts,
        fonts: packed_fonts,
        lacking,
        intl,
    })
}

/// Bytes per language: `en`'s alone, then what each other language adds to it.
#[cfg(all(not(target_arch = "wasm32"), feature = "intl-export"))]
type LanguageBytes = Vec<(String, usize)>;

/// Intl's data for `languages` and `en`, and its bytes per language.
#[cfg(all(not(target_arch = "wasm32"), feature = "intl-export"))]
fn intl_data(languages: &[String]) -> Result<(Vec<u8>, LanguageBytes), String> {
    let others: Vec<String> = languages.iter().filter(|l| *l != "en").cloned().collect();
    let en = luna_js::intl::export_blob(&[])?.len();
    let mut bytes = vec![("en".to_string(), en)];
    for language in &others {
        let with = luna_js::intl::export_blob(std::slice::from_ref(language))?.len();
        bytes.push((language.clone(), with.saturating_sub(en)));
    }
    Ok((luna_js::intl::export_blob(&others)?, bytes))
}

/// Whether the library at `file` holds script module `module` as its manifest at `manifest`
/// and its files are now, typed against the contract files in `contracts`: why not.
#[cfg(not(target_arch = "wasm32"))]
fn library_fits(
    module: &str,
    manifest: &Path,
    file: &Path,
    contracts: &Path,
) -> Result<(), String> {
    let lib = luna_app::NativeLibrary::open(file).map_err(|e| format!("does not open: {e}"))?;
    let description = lib.compiled().ok_or("has no compiled functions")?;
    let description: serde_json::Value = serde_json::from_slice(description)
        .map_err(|e| format!("has a description that does not parse: {e}"))?;
    if description["module"] != module {
        return Err(format!("was built for module {}", description["module"]));
    }
    let ours = luna_tsc::fingerprint_at(manifest, Some(contracts))?;
    if description["fingerprint"] != format!("{ours:016x}").as_str() {
        return Err(
            "is stale: it was built from other files or contracts than the module's".into(),
        );
    }
    Ok(())
}

/// The binary scene of the import of source `path` (asset `id`) for the active tags, and
/// whether an importer ran.
fn cook_import(
    registry: &mut Registry,
    db: &Shared,
    id: u64,
    path: &str,
    keep: Option<&String>,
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
    crate::import::cook(registry, db, path, keep.map(String::as_str)).map_err(|e| e.message())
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

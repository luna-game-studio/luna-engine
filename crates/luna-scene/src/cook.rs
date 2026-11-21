//! Cooking: a package (`<name>.package`) describes one build, and [`cook`] turns the project
//! into that build's pack. Its roots (the project's `main_scene`, the package's `include` and the
//! assets its `include_paths` match) and everything they reference become binary scenes; files its
//! `include_paths` match that are no asset ship raw; the project ships as `luna.json`, the model as
//! sorted JSON; the module manifests below its `module_dirs` and in the directories of its
//! `[module."…"]` tables ship as `<dir>/module.json`, sorted JSON of their model, and their JavaScript
//! (and docs, when `docs` lists languages) as text, and a native package's compiled modules'
//! libraries beside the pack. With `docs`, each enabled module's operations ship as
//! `docs/<module>.json`, and its translations into each other language listed as
//! `docs/<module>.<lang>.json`. The string tables of the package's `languages` ship as JSON: the
//! project's as `strings/<lang>.strings.json` and those of the modules below `module_dirs` as
//! `strings/<module>/<lang>.strings.json`. The fonts `[fonts]` names for those languages and for
//! scripts are roots too, each cut to the characters the pack's text is drawn with (the packed
//! tables', the tables' compiled into the enabled modules, the packed scene and entity files',
//! their capitals, what modules add for each language, and a base set), unless its entry says
//! `full = true`. Sources, import descriptions, presets, packages and settings never ship.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use luna_data::{Diagnostic, Item, Pos, Reference, Table};
use luna_ecs::Registry;
use serde::{Deserialize, Serialize};

use crate::assets::LACKING_CHARS_BLOB;
use crate::database::{self, Shared, find, lock, normalize, parse_toml, read, read_doc};
use crate::index::{self, SCHEMA_KINDS};
use crate::pack::{PackEntry, write_pack};
use crate::scene::{AssetId, refs_in, save};

/// A package file (`<name>.package`, named by its file): one build of the project.
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Package {
    /// `linux`, `windows`, `macos` or `web`.
    #[cfg_attr(
        not(target_arch = "wasm32"),
        schemars(extend("enum" = ["linux", "windows", "macos", "web"]))
    )]
    pub platform: String,
    /// `debug` or `release`.
    #[cfg_attr(
        not(target_arch = "wasm32"),
        schemars(extend("enum" = ["debug", "release"]))
    )]
    pub profile: String,
    /// Custom feature tags, in place of the project's development tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// References (`@path#id`, or `@path`) to roots beyond the project's `main_scene`.
    #[serde(default)]
    pub include: Vec<String>,
    /// Globs of project paths to ship: assets with what they reference, other files raw.
    #[serde(default)]
    pub include_paths: Vec<String>,
    /// Globs of project paths never shipped; they win over everything else.
    #[serde(default)]
    pub exclude_paths: Vec<String>,
    /// The languages whose docs the pack carries, English first (`["en", "zh-CN"]`): the docs of
    /// the modules below the project's `module_dirs`, every enabled module's operations and, for
    /// each other language, their translations. None when left out.
    #[serde(default)]
    pub docs: Vec<String>,
    /// The languages whose string tables and fonts the pack carries, English first, each one
    /// of the project's (`["en", "zh-CN"]`); the project's when left out.
    #[serde(default)]
    pub languages: Vec<String>,
    /// The game links its module libraries into the binary. Web builds always do.
    #[serde(default)]
    pub linked_modules: bool,
    /// Where the pack is written, relative to the project root.
    pub output: String,
    /// The file's model, `when` tables kept: its `[importer."…"]` tables replace the project's
    /// while cooking, its `[singleton."…"]` tables add to the project's in the pack, and each
    /// entry of its `[fonts]` replaces the project's for its key.
    #[serde(skip)]
    model: Table,
    /// The file it was read from, which messages name.
    #[serde(skip)]
    pub(crate) file: String,
}

/// The tables a package file has.
const PACKAGE_TABLES: [&str; 4] = ["package", "importer", "singleton", "fonts"];

impl Package {
    /// Reads a package file's TOML, `when` tables applied for the package's own tags. Errors
    /// start with their `line:col`.
    pub fn from_text(text: &str) -> Result<Package, String> {
        let file = crate::database::parse_toml(text).map_err(|e| lines(&e))?;
        Package::from_item(&file)
    }

    /// Reads a package file's model, `when` tables applied for the package's own tags.
    pub fn from_item(file: &Item) -> Result<Package, String> {
        let at = |pos: Pos, m: String| Diagnostic::new(pos, m).to_string();
        let top = file.as_table().ok_or("a package file is a table")?;
        for (key, _) in top.iter() {
            if !PACKAGE_TABLES.contains(&key.name.as_str()) {
                let m = format!(
                    "`{}` is no table of a package; it has [package], [importer.\"<importer>\"], \
                     [singleton.\"<module>\"] and [fonts]",
                    key.name
                );
                return Err(at(key.at, m));
            }
        }
        let head = |file: &Item| -> Result<Package, String> {
            let Some(head) = file.as_table().and_then(|t| t.get("package")) else {
                return Err(at(
                    Pos { line: 1, col: 1 },
                    "a package file has a [package] table".into(),
                ));
            };
            luna_data::from_item(head).map_err(|e| lines(&e))
        };
        // The platform, profile and tags as written, which give the tags `when` tables apply for.
        let base = luna_data::when::resolve(file, &[] as &[&str]).map_err(|e| lines(&e))?;
        let own = head(&base)?;
        let package_at = top.get("package").map_or(Pos::NONE, |p| p.at);
        let value_at = |key: &str| {
            let t = base.as_table().and_then(|t| t.get("package")?.as_table());
            t.and_then(|t| t.get(key)).map_or(package_at, |v| v.at)
        };
        if !["linux", "windows", "macos", "web"].contains(&own.platform.as_str()) {
            let m = format!(
                "`platform` is linux, windows, macos or web, not `{}`",
                own.platform
            );
            return Err(at(value_at("platform"), m));
        }
        if !["debug", "release"].contains(&own.profile.as_str()) {
            let m = format!("`profile` is debug or release, not `{}`", own.profile);
            return Err(at(value_at("profile"), m));
        }
        let resolved =
            luna_data::when::resolve(file, &own.feature_tags()).map_err(|e| lines(&e))?;
        let mut package = head(&resolved)?;
        let table = resolved
            .as_table()
            .and_then(|t| t.get("package")?.as_table());
        // Spelled as the docs' and the tables' file names spell it, so `zh-Hans` is not packed
        // as nothing.
        for (key, list) in [("docs", &package.docs), ("languages", &package.languages)] {
            let pos = (table.into_iter().flat_map(|t| t.iter()))
                .find(|(k, _)| k.name == key)
                .map_or(package_at, |(k, _)| k.at);
            for lang in list {
                let m = match luna_app::lang::spelling(lang) {
                    Ok(s) if &s == lang => continue,
                    Ok(s) => format!("`{key}` lists `{lang}`: write `{s}`"),
                    Err(e) => format!("`{key}` lists `{lang}`: {e}"),
                };
                return Err(at(pos, m));
            }
            let twice = (1..list.len()).find(|&i| list[..i].contains(&list[i]));
            if let Some(lang) = twice.map(|i| &list[i]) {
                return Err(at(pos, format!("`{key}` lists `{lang}` twice")));
            }
            if key == "languages" && list.first().is_some_and(|l| l != "en") {
                let m = "`languages` starts with en, which every other language is translated \
                         from";
                return Err(at(pos, m.into()));
            }
        }
        package.model = top.clone();
        package.file = "package".into();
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

    /// A native package's module build cache, relative to the project root. Linked builds
    /// use temporary shared libraries to load contract providers at build time.
    pub fn native_module_cache(&self) -> Option<PathBuf> {
        if self.platform == "web" {
            return None;
        }
        let mut tags = self.feature_tags();
        tags.sort_unstable();
        tags.dedup();
        let key = serde_json::to_vec(&(&self.platform, &self.profile, self.linked_modules, tags))
            .expect("native build settings serialize to JSON");
        let key = crate::index::fnv1a_128(&key);
        Some(Path::new(".luna-cache/packages").join(format!("{key:032x}")))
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
}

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
/// package's feature tags active and its `[importer."…"]` tables in place of the project's;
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
    let model = Item::new(luna_data::Value::Table(package.model.clone()));
    lock(&db).package = Some((package.file.clone(), model));
    let cooked = cook_in(registry, &db, package, operations, translations);
    lock(&db).package = None;
    luna_app::set_tags(registry, &before);
    cooked
}

/// Errors one per line, each as `line:col: message`.
fn lines(errors: &[Diagnostic]) -> String {
    let lines: Vec<String> = errors.iter().map(Diagnostic::to_string).collect();
    lines.join("\n")
}

/// The strings of array `key` of `table`.
fn strings(table: Option<&Table>, key: &str) -> Vec<String> {
    let list = table.and_then(|t| t.get(key));
    let list = list.and_then(|l| match &l.value {
        luna_data::Value::Array(a) => Some(a),
        _ => None,
    });
    let list = list.into_iter().flatten();
    list.filter_map(|i| i.as_str().map(str::to_string))
        .collect()
}

/// Removes from `table`'s `when` tables, and from `table` itself when `leaves`, the values
/// `over` sets; the values `over`'s own `when` tables set leave only `table`'s `when` tables.
/// So `over` merged in afterwards wins over `table` for any tags, as if written after it.
fn forget(table: &mut Table, over: &Table, leaves: bool) {
    if let Some(luna_data::Value::Table(when)) = table.get_mut("when").map(|w| &mut w.value) {
        let tags: Vec<String> = when.iter().map(|(k, _)| k.name.clone()).collect();
        for tag in tags {
            if let Some(luna_data::Value::Table(t)) = when.get_mut(&tag).map(|t| &mut t.value) {
                forget(t, over, true);
            }
        }
    }
    if let Some(luna_data::Value::Table(when)) = over.get("when").map(|w| &w.value) {
        for (_, w) in when.iter() {
            if let luna_data::Value::Table(w) = &w.value {
                forget(table, w, false);
            }
        }
    }
    for (k, o) in over.iter().filter(|(k, _)| k.name != "when") {
        match (table.get_mut(&k.name).map(|t| &mut t.value), &o.value) {
            (Some(luna_data::Value::Table(t)), luna_data::Value::Table(o)) => forget(t, o, leaves),
            (Some(_), _) if leaves => _ = table.remove(&k.name),
            _ => {}
        }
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

/// One entry of `[fonts]`: as written, the fonts of a language or a script, each an id when its
/// reference has one and a path, and whether they ship whole.
struct Fonts {
    entry: Item,
    fonts: Vec<(Option<u64>, String)>,
    full: bool,
}

/// Whether a `[fonts]` key names a script (`Hani`) and not a language.
fn is_script(key: &str) -> bool {
    key.len() == 4 && key.bytes().all(|b| b.is_ascii_alphabetic())
}

/// Reads the `[fonts]` table of `file` (the file `from`, its `when` tables resolved) into
/// `into`, by key as the project spells it (`zh-CN`, `Hani`), each entry in place of one read
/// before.
fn read_fonts(file: &Item, from: &str, into: &mut BTreeMap<String, Fonts>) -> Result<(), String> {
    let at = |pos: Pos, m: String| format!("{from}:{}", Diagnostic::new(pos, m));
    let Some(table) = file.as_table().and_then(|t| t.get("fonts")) else {
        return Ok(());
    };
    let Some(table) = table.as_table() else {
        return Err(at(
            table.at,
            "[fonts] is a table of languages and scripts".into(),
        ));
    };
    for (key, entry) in table.iter() {
        let wrong = || {
            let m = format!(
                "`{}` takes an array of font references ([\"@fonts/…\"]) or a table of `fonts` \
                 and `full`",
                key.name
            );
            at(key.at, m)
        };
        let (mut list, mut full) = (Some(entry), false);
        if let Some(fields) = entry.as_table() {
            list = None;
            for (field, value) in fields.iter() {
                match (field.name.as_str(), &value.value) {
                    ("fonts", _) => list = Some(value),
                    ("full", luna_data::Value::Bool(b)) => full = *b,
                    ("full", _) => return Err(wrong()),
                    (other, _) => {
                        let m = format!("`{}` takes `fonts` and `full`, not `{other}`", key.name);
                        return Err(at(field.at, m));
                    }
                }
            }
        }
        let Some(luna_data::Value::Array(list)) = list.map(|l| &l.value) else {
            return Err(wrong());
        };
        let mut fonts = Vec::new();
        for font in list {
            let Some(Ok(Reference::Asset { path, id, .. })) = font.as_str().map(Reference::parse)
            else {
                return Err(wrong());
            };
            fonts.push((id.map(|id| id.bits()), path));
        }
        let name = &key.name;
        let key = match is_script(name) {
            true => name[..1].to_ascii_uppercase() + &name[1..].to_ascii_lowercase(),
            false => luna_app::lang::parse(name).unwrap_or_else(|_| name.clone()),
        };
        let entry = entry.clone();
        into.insert(key, Fonts { entry, fonts, full });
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

/// The language a table file is named for (`strings/zh-CN.strings`), when it sits in
/// directory `dir`.
fn table_language<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    let name = path.strip_prefix(dir)?.strip_suffix(".strings")?;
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

fn cook_in(
    registry: &mut Registry,
    db: &Shared,
    package: &Package,
    operations: &[(String, Vec<luna_app::DocEntry>)],
    translations: &[(String, String, serde_json::Value)],
) -> Result<Cooked, String> {
    let tags = luna_app::tags(registry);
    let in_project = |e: &[Diagnostic]| {
        let lines: Vec<String> = e.iter().map(|e| format!("luna.project:{e}")).collect();
        lines.join("\n")
    };
    let project = lock(db).project.clone();
    let resolved = match &project {
        Some(p) => luna_data::when::resolve(p, &tags).map_err(|e| in_project(&e))?,
        None => Item::new(luna_data::Value::Table(Table::new())),
    };
    let head = resolved
        .as_table()
        .and_then(|t| t.get("project")?.as_table());
    let excluded_by_glob = |p: &str| package.exclude_paths.iter().any(|g| glob(g, p));
    let included = |p: &str| package.include_paths.iter().any(|g| glob(g, p));
    let (root, files) = {
        let d = lock(db);
        (d.root.clone(), d.index.files().clone())
    };
    // The languages packed: the package's, else the project's, else every language a table is
    // in.
    let listed = strings(head, "languages");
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
    let mut dirs: Vec<String> = (strings(head, "module_dirs").into_iter())
        .map(|d| d.trim_end_matches('/').to_string())
        .collect();
    // The project's own modules ship with the files of their directories.
    let sections = match &project {
        Some(p) => {
            crate::modules::module_sections(p, &tags).map_err(|e| format!("luna.project:{e}"))?
        }
        None => Vec::new(),
    };
    let mut manifests = Vec::new();
    for s in &sections {
        let manifest = crate::modules::module_manifest_at(Path::new(&root), s)
            .map_err(|e| format!("luna.project: {e}"))?;
        manifests.push(manifest);
    }
    // A module at the root ships its manifest and the files it reads alone.
    let mut own = Vec::new();
    for (s, manifest) in sections.iter().zip(&manifests) {
        match s.path.as_str() {
            "" => {
                own.push(manifest.clone());
                // Cooking is native: the web build reads no project files.
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let read = luna_js2rs::sources_for(&Path::new(&root).join(manifest), &tags);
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
    let mut modules = Vec::new();
    for (path, _) in files
        .iter()
        .filter(|(p, e)| e.kind == "module" && in_dirs(p) && !excluded_by_glob(p))
    {
        let bytes = read(&root, path).map_err(|e| e.to_string())?;
        let file =
            parse_toml(&String::from_utf8_lossy(&bytes)).map_err(|e| format!("{path}:{}", e[0]))?;
        let manifest =
            luna_app::ModuleManifest::from_item(&file, &tags).map_err(|e| format!("{path}:{e}"))?;
        modules.push((path.as_str(), file, manifest));
    }
    let tooling: BTreeSet<&str> = modules
        .iter()
        .filter(|(_, _, m)| m.tooling)
        .map(|(_, _, m)| m.name.as_str())
        .collect();
    let in_tooling = |path: &str| {
        modules.iter().any(|(manifest, _, m)| {
            m.tooling
                && match manifest.rsplit_once('/') {
                    Some((dir, _)) => path.strip_prefix(dir).is_some_and(|r| r.starts_with('/')),
                    None => own.iter().any(|file| path == file),
                }
        })
    };
    let excluded = |path: &str| excluded_by_glob(path) || in_tooling(path);
    let shipped = |p: &str| in_dirs(p) && !excluded(p);
    let mut statics = strings(head, "modules");
    statics.extend([luna_app::CORE, crate::SCENE, crate::ASSETS].map(str::to_string));
    for (_, _, m) in modules.iter().filter(|(path, _, _)| shipped(path)) {
        if let Some(t) = m.requires.keys().find(|n| tooling.contains(n.as_str())) {
            return Err(format!(
                "`{}` would ship and requires `{t}`, a tooling module",
                m.name
            ));
        }
        for (api, &minor) in &m.uses.apis {
            let compatible = |apis: &luna_app::Apis| apis.get(api).is_some_and(|&p| p >= minor);
            let Some((_, _, tool)) = modules
                .iter()
                .find(|(_, _, p)| p.tooling && compatible(&p.provides.apis))
            else {
                continue;
            };
            let available = modules.iter().any(|(path, _, p)| {
                p.name != m.name && shipped(path) && compatible(&p.provides.apis)
            }) || lock(db).static_apis.iter().any(|(name, apis)| {
                (project.is_none() || statics.contains(name)) && compatible(apis)
            });
            if !available {
                return Err(format!(
                    "`{}` would ship and uses `{api}` at minor {minor}, supplied only by tooling \
                     modules such as `{}`",
                    m.name, tool.name
                ));
            }
        }
    }
    // The native shared libraries beside a pack also supply the Rust parts of mixed modules.
    let root_path = Path::new(&root);
    let target_cache = if package.linked_modules {
        None
    } else {
        package
            .native_module_cache()
            .map(|cache| root_path.join(cache))
    };
    let dev_header = project
        .as_ref()
        .and_then(|p| p.as_table()?.get("project")?.as_table());
    let development_tags = strings(dev_header, "tags");
    let legacy = package.platform == std::env::consts::OS
        && package.tags.iter().all(|t| development_tags.contains(t))
        && development_tags.iter().all(|t| package.tags.contains(t))
        && target_cache.as_ref().is_some_and(|p| !p.is_dir());
    let dev_cache = root_path.join(".luna-cache");
    let mut libraries = Vec::new();
    for (s, manifest) in sections.iter().zip(&manifests) {
        let Some(cache) = &target_cache else { break };
        if in_tooling(manifest) {
            continue;
        }
        // Cooking is native: the web build never checks a library against its files.
        #[cfg(not(target_arch = "wasm32"))]
        let manifest = root_path.join(manifest);
        let in_crate = root_path.join(&s.path).join("Cargo.toml").is_file();
        if s.form != crate::Form::Compiled && !in_crate {
            continue;
        }
        let file = crate::library_file(&s.name);
        let cache = if legacy { &dev_cache } else { cache };
        let from = cache.join("libraries").join(&package.profile).join(&file);
        let build = if package.file.ends_with(".package") {
            format!(
                "`luna-module build --package {:?}`",
                root_path.join(&package.file)
            )
        } else {
            "`luna-module build --package <file.package>`".into()
        };
        let build = if legacy {
            let option = if package.profile == "release" {
                " --release"
            } else {
                ""
            };
            format!("`luna-module build{option}` or {build}")
        } else {
            build
        };
        if !from.is_file() {
            return Err(format!(
                "`{}` ships compiled, and its library {} is not built: run {build}",
                s.name,
                from.display(),
            ));
        }
        // Mixed modules need a compatible library for their Rust part in every form.
        #[cfg(not(target_arch = "wasm32"))]
        if names_script(&manifest, &tags)? {
            let contracts = (s.form == crate::Form::Compiled).then(|| cache.join("contracts"));
            library_fits(&s.name, &manifest, &from, contracts.as_deref(), &tags).map_err(
                |why| {
                    format!(
                        "`{}` ships compiled, and its library {} {why}: run {build}",
                        s.name,
                        from.display()
                    )
                },
            )?;
        }
        libraries.push((file, from));
    }
    // The string tables: the project's, then those beside each module's manifest. `tables`
    // holds every message a packed language shows, the modules' compiled in among them.
    let mut entries = Vec::new();
    let mut owners = vec![("strings/".to_string(), "strings/".to_string())];
    for (path, _, manifest) in modules.iter().filter(|(path, _, _)| shipped(path)) {
        let dir = path.strip_suffix("luna.module").unwrap_or_default();
        owners.push((
            format!("{dir}strings/"),
            format!("strings/{}/", manifest.name),
        ));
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
        if tooling.contains(module.as_str()) {
            continue;
        }
        let name = path.rsplit('/').next().unwrap_or(path);
        let Some(lang) = name.strip_suffix(".strings") else {
            continue;
        };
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
    let reference = |registry: &Registry, v: &Item, key| {
        let ids = |p: &str| database::id_by_path(registry, p);
        let r = crate::text::asset_ref(v, key, &ids)?;
        Ok::<_, String>((r.id, r.path))
    };
    if let Some(v) = head.and_then(|t| t.get("main_scene")) {
        let main = reference(registry, v, "main_scene");
        roots.push(main.map_err(|m| format!("luna.project:{}", Diagnostic::new(v.at, m)))?);
    }
    for r in &package.include {
        let v = Item::new(luna_data::Value::String(r.clone()));
        let found = reference(registry, &v, "include");
        roots.push(found.map_err(|m| format!("{}: `include`: {m}", package.file))?);
    }
    for (path, e) in &files {
        if !included(path) || excluded(path) {
            continue;
        }
        if !e.kind.is_empty() || index::is_table(path) {
            if !e.kind.is_empty() && !SCHEMA_KINDS.contains(&e.kind.as_str()) {
                roots.push((e.id, path.clone()));
            }
            continue;
        }
        let id = {
            let d = lock(db);
            d.index.id(path, &d.data_kinds)
        };
        match id {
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
    let package_model = Item::new(luna_data::Value::Table(package.model.clone()));
    let package_resolved = luna_data::when::resolve(&package_model, &tags)
        .map_err(|e| format!("{}:{}", package.file, lines(&e)))?;
    let (mut fonts, mut own) = (BTreeMap::new(), BTreeMap::new());
    read_fonts(&resolved, "luna.project", &mut fonts)?;
    fonts.retain(|key, _| is_script(key) || packs(key));
    read_fonts(&package_resolved, &package.file, &mut own)?;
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
            let is_source = lock(db).is_source(&path);
            let (kind, scene) = if is_source {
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

    if let Some(top) = project.as_ref().and_then(Item::as_table) {
        entries.push(text(
            "luna.json",
            packed_project(db, top, package, &languages, &fonts, &tags, &tooling)?,
            "project",
        ));
    }
    for (path, file, _) in modules.iter().filter(|(p, _, _)| shipped(p)) {
        let dir = path.strip_suffix("luna.module").unwrap_or_default();
        let json = luna_data::json::write_sorted(file);
        entries.push(text(&format!("{dir}module.json"), json, "module"));
    }
    for path in files.keys().filter(|p| p.ends_with(".js") && shipped(p)) {
        let bytes = read(&root, path).map_err(|e| e.to_string())?;
        entries.push(text(
            path,
            String::from_utf8_lossy(&bytes).into_owned(),
            "raw",
        ));
    }
    for (module, list) in operations
        .iter()
        .filter(|(m, _)| !tooling.contains(m.as_str()))
    {
        let json = serde_json::to_string(list).map_err(|e| e.to_string())?;
        entries.push(text(&format!("docs/{module}.json"), json, "docs"));
    }
    for (module, lang, table) in translations
        .iter()
        .filter(|(m, _, _)| !tooling.contains(m.as_str()))
    {
        let path = format!("docs/{module}.{lang}.json");
        entries.push(text(&path, table.to_string(), "docs"));
    }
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
    })
}

/// The project as the pack holds it, sorted JSON of the model (`luna.json`): its `[project]` and
/// `[module."…"]` tables and its `[singleton."…"]` tables with the package's merged in, `when`
/// tables kept, the package's `tags` and packed `languages` in place of the project's, and the
/// `[fonts]` entries as cooked. Fails when `project_check` would not open it.
fn packed_project(
    db: &Shared,
    top: &Table,
    package: &Package,
    languages: &[String],
    fonts: &BTreeMap<String, Fonts>,
    tags: &[String],
    tooling: &BTreeSet<&str>,
) -> Result<String, String> {
    let mut out = Table::new();
    if let Some(head) = top.get("project") {
        let mut head = head.clone();
        if let luna_data::Value::Table(t) = &mut head.value {
            let list = |values: &[String]| {
                let items = values.iter().cloned().map(luna_data::Value::String);
                Item::new(luna_data::Value::Array(items.map(Item::new).collect()))
            };
            let mut packed = Table::new();
            packed.insert("tags", list(&package.tags));
            if !languages.is_empty() {
                packed.insert("languages", list(languages));
            }
            forget(t, &packed, true);
            if package.tags.is_empty() {
                packed.remove("tags");
            }
            luna_data::when::merge(t, &packed);
        }
        out.insert("project", head);
    }
    let mut singletons = top
        .get("singleton")
        .and_then(Item::as_table)
        .cloned()
        .unwrap_or_default();
    if let Some(theirs) = package.model.get("singleton").and_then(Item::as_table) {
        // The package's values win over the project's, whatever tags the game runs with.
        forget(&mut singletons, theirs, true);
        luna_data::when::merge(&mut singletons, theirs);
    }
    if !singletons.is_empty() {
        out.insert("singleton", Item::new(luna_data::Value::Table(singletons)));
    }
    if let Some(modules) = top.get("module") {
        let mut modules = modules.clone();
        remove_tooling(&mut modules, tooling);
        out.insert("module", modules);
    }
    if !fonts.is_empty() {
        // The fonts the packed game holds: the entries as cooked, for any tags.
        let mut table = Table::new();
        for (key, f) in fonts {
            table.insert(key.clone(), f.entry.clone());
        }
        out.insert("fonts", Item::new(luna_data::Value::Table(table)));
    }
    let model = Item::new(luna_data::Value::Table(out));
    let check = lock(db).project_check;
    if let Some(Err(e)) = check.map(|check| check(&model, tags)) {
        return Err(format!("the packed luna.json would not open: {e}"));
    }
    Ok(luna_data::json::write_sorted(&model))
}

fn remove_tooling(modules: &mut Item, tooling: &BTreeSet<&str>) {
    let luna_data::Value::Table(modules) = &mut modules.value else {
        return;
    };
    for name in tooling {
        modules.remove(name);
    }
    if let Some(luna_data::Value::Table(when)) = modules.get_mut("when").map(|item| &mut item.value)
    {
        let tags: Vec<_> = when.iter().map(|(tag, _)| tag.name.clone()).collect();
        for tag in tags {
            if let Some(over) = when.get_mut(&tag) {
                remove_tooling(over, tooling);
            }
        }
    }
}

/// Whether the manifest at `path` names a `script`.
#[cfg(not(target_arch = "wasm32"))]
fn names_script(path: &Path, tags: &[String]) -> Result<bool, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let manifest = luna_app::ModuleManifest::from_text(&text, tags);
    Ok(manifest
        .map_err(|e| format!("{}:{e}", path.display()))?
        .script
        .is_some())
}

/// Whether the library at `file` holds script module `module` as its manifest at `manifest`
/// and its files are now, typed against the contract files in `contracts`: why not.
#[cfg(not(target_arch = "wasm32"))]
fn library_fits(
    module: &str,
    manifest: &Path,
    file: &Path,
    contracts: Option<&Path>,
    tags: &[String],
) -> Result<(), String> {
    let lib = luna_app::NativeLibrary::open(file).map_err(|e| format!("does not open: {e}"))?;
    let description = lib.compiled().ok_or("has no compiled functions")?;
    let description: serde_json::Value = serde_json::from_slice(description)
        .map_err(|e| format!("has a description that does not parse: {e}"))?;
    luna_js2rs::check_description_version(&description)?;
    if description["module"] != module {
        return Err(format!("was built for module {}", description["module"]));
    }
    if let Some(contracts) = contracts {
        let ours = luna_js2rs::fingerprint_at_for(manifest, Some(contracts), tags)?;
        if description["fingerprint"] != format!("{ours:016x}").as_str() {
            return Err("is stale after a change to its source, contracts, or compiler".into());
        }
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

//! The project index: every file below the project root with its size, modification time and
//! content hash, and for luna's files their kind and id. The file's extension gives its kind
//! (`luna.project`, `luna.module`, `<name>.<kind>`); its id is its kind table's, and an
//! import description's (`<source>.import`) is its source's. A scan builds
//! the index, written to `.luna-cache/index.json`, and repairs what moves outside the tools
//! broke.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use luna_data::{Diagnostic, Item, Pos, Reference, Table, Value as Model};
use serde_json::json;

use crate::import::{DESCRIPTION, description_path};

/// Where the index is written, below the project root.
pub(crate) const INDEX_FILE: &str = ".luna-cache/index.json";

/// One file of the project.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Entry {
    /// The header's id; for a source, its description's. 0 for none.
    pub id: u64,
    /// The header's kind (`scene`, `material`, `import`, …); empty for a source.
    pub kind: String,
    pub hash: u128,
    pub size: u64,
    /// Nanoseconds since the Unix epoch.
    pub mtime: u64,
}

/// The files of a project by path (`/`-separated, relative to the root), sorted by bytes.
#[derive(Clone, Debug, Default)]
pub(crate) struct Index {
    files: BTreeMap<String, Entry>,
    /// Asset id to the asset's path: an entity file's own path, a source's for its description.
    by_id: HashMap<u64, String>,
}

/// Kinds whose schema comes from the engine rather than component descriptors.
pub(crate) const SCHEMA_KINDS: [&str; 5] = ["import", "preset", "project", "package", "module"];

/// Tool configuration such as `Cargo.toml` is outside the project index.
pub(crate) fn ignored(path: &str) -> bool {
    path.ends_with(".toml")
}

/// Whether `path` is a string table (`<lang>.strings`) or a docs translation table
/// (`<lang>.docs`): luna's files, but no assets, with no kind table to read. The scan
/// lists them without parsing them.
pub(crate) fn is_table(path: &str) -> bool {
    path.ends_with(".strings") || path.ends_with(".docs")
}

fn kind_word(kind: &str) -> bool {
    kind.starts_with(|c: char| c.is_ascii_lowercase())
        && kind
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Whether a module can declare `kind` as the extension of a data asset.
pub(crate) fn data_kind_name(kind: &str) -> bool {
    kind_word(kind)
        && !matches!(kind, "scene" | "strings" | "docs" | "toml" | "luna")
        && !SCHEMA_KINDS.contains(&kind)
}

/// The kind a name gives if used as a luna file.
pub(crate) fn kind_of_name(path: &str) -> Option<&str> {
    let name = path.rsplit('/').next()?;
    match name {
        "luna.project" => Some("project"),
        "luna.module" => Some("module"),
        _ => {
            let (stem, kind) = name.rsplit_once('.')?;
            let typed =
                matches!(kind, "scene" | "package" | "import" | "preset") || data_kind_name(kind);
            (!stem.is_empty() && typed).then_some(kind)
        }
    }
}

/// The file kind in a project with the given data kinds. Other extensions are sources.
pub(crate) fn kind_for<'p>(path: &'p str, data_kinds: &BTreeSet<String>) -> Option<&'p str> {
    kind_of_name(path).filter(|kind| {
        *kind == "scene" || SCHEMA_KINDS.contains(kind) || data_kinds.contains(*kind)
    })
}

/// Whether `path` can name an import source, even before the file exists.
pub(crate) fn is_source(path: &str, data_kinds: &BTreeSet<String>) -> bool {
    !ignored(path) && !is_table(path) && kind_for(path, data_kinds).is_none()
}

/// Checks that entity file `file` starts with the kind table its name gives, `[<kind>]`; the
/// error is at its first line.
pub(crate) fn check_kind(kind: &str, file: &Item) -> Result<(), Diagnostic> {
    let first = Pos { line: 1, col: 1 };
    let found = file
        .as_table()
        .and_then(|t| t.iter().find(|(k, _)| k.name != "entity"));
    let article = if kind.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "an"
    } else {
        "a"
    };
    match found {
        Some((k, _)) if k.name == kind => Ok(()),
        Some((k, _)) => Err(Diagnostic::new(
            first,
            format!(
                "{article} {kind} file starts with [{kind}]; this one has [{}]",
                k.name
            ),
        )),
        None => Err(Diagnostic::new(
            first,
            format!("{article} {kind} file starts with [{kind}]; this one has no kind table"),
        )),
    }
}

/// The text of entity file `file`: `old`, the file's text now, edited into it (what did not
/// change stays byte for byte, comments included), or new text in the canonical layout.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn write_toml(old: Option<&str>, file: &Table) -> Result<String, String> {
    use luna_data::toml::Width;
    let Some(old) = old else {
        return Ok(luna_data::toml::write(file, Width::F32));
    };
    let mut edit = luna_data::Edit::open(old, Width::F32).map_err(|e| e[0].to_string())?;
    edit.apply(file);
    Ok(edit.text())
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn write_toml(_: Option<&str>, _: &Table) -> Result<String, String> {
    Err("no project files in the browser".into())
}

/// Sets the values at the key paths of `edits` in TOML text `text`, each an edit that keeps the
/// rest of the file byte for byte.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn set_values(text: &str, edits: &[(Vec<String>, Item)]) -> Option<String> {
    let mut edit = luna_data::Edit::open(text, luna_data::toml::Width::F32).ok()?;
    for (path, item) in edits {
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        edit.set(&path, item).ok()?;
    }
    Some(edit.text())
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn set_values(_: &str, _: &[(Vec<String>, Item)]) -> Option<String> {
    None
}

/// TOML text `text` with the kind table `kind`'s `id` set to `id`, as an edit.
pub(crate) fn set_id(text: &str, kind: &str, id: &str) -> Option<String> {
    let id = Item::new(Model::String(id.to_string()));
    set_values(text, &[(vec![kind.to_string(), "id".into()], id)])
}

/// Rewrites the asset references (`@path#id`) of TOML text `text` that `f` changes (it gets
/// each one's path and id text), as edits of those strings: a string, or the array holding it.
/// None when nothing changed or the text does not parse.
pub(crate) fn edit_toml_refs(
    text: &str,
    f: &mut dyn FnMut(&mut String, &mut String) -> bool,
) -> Option<String> {
    fn walk(
        item: &Item,
        path: &mut Vec<String>,
        f: &mut dyn FnMut(&mut String, &mut String) -> bool,
        out: &mut Vec<(Vec<String>, Item)>,
    ) {
        match &item.value {
            Model::Table(t) => {
                for (k, v) in t.iter() {
                    path.push(k.name.clone());
                    walk(v, path, f, out);
                    path.pop();
                }
            }
            Model::Array(a) if a.iter().all(|e| e.as_table().is_some()) && !a.is_empty() => {
                for (i, e) in a.iter().enumerate() {
                    path.push(i.to_string());
                    walk(e, path, f, out);
                    path.pop();
                }
            }
            _ => {
                let mut new = item.clone();
                if rewrite(&mut new, f) {
                    out.push((path.clone(), new));
                }
            }
        }
    }
    /// Rewrites the references in a value; true when one changed.
    fn rewrite(item: &mut Item, f: &mut dyn FnMut(&mut String, &mut String) -> bool) -> bool {
        match &mut item.value {
            Model::String(s) => {
                let Ok(Reference::Asset {
                    mut path,
                    id: Some(id),
                    part,
                }) = Reference::parse(s)
                else {
                    return false;
                };
                let mut id_text = id.to_string();
                if !f(&mut path, &mut id_text) {
                    return false;
                }
                let id = luna_data::AssetId::parse(&id_text).ok();
                match Reference::asset(&path, id, part.as_deref()) {
                    Ok(r) => {
                        *s = r.to_string();
                        true
                    }
                    Err(_) => false,
                }
            }
            Model::Array(a) => a.iter_mut().fold(false, |any, x| rewrite(x, f) | any),
            Model::Table(t) => {
                let keys: Vec<String> = t.iter().map(|(k, _)| k.name.clone()).collect();
                keys.iter()
                    .fold(false, |any, k| rewrite(t.get_mut(k).unwrap(), f) | any)
            }
            _ => false,
        }
    }
    let file = crate::database::parse_toml(text).ok()?;
    let mut edits = Vec::new();
    walk(&file, &mut Vec::new(), f, &mut edits);
    if edits.is_empty() {
        return None;
    }
    set_values(text, &edits)
}

/// The path references name the asset of file `path` by: a description's source, else itself.
pub(crate) fn asset_path<'a>(path: &'a str, e: &Entry) -> &'a str {
    match e.kind.as_str() {
        "import" => path.strip_suffix(DESCRIPTION).unwrap_or(path),
        _ => path,
    }
}

impl Index {
    pub(crate) fn files(&self) -> &BTreeMap<String, Entry> {
        &self.files
    }

    pub(crate) fn get(&self, path: &str) -> Option<&Entry> {
        self.files.get(path)
    }

    /// The path of the asset with id `id`.
    pub(crate) fn path(&self, id: u64) -> Option<&str> {
        self.by_id.get(&id).map(String::as_str)
    }

    pub(crate) fn has_duplicate_id(&self, id: u64, data_kinds: &BTreeSet<String>) -> bool {
        self.files
            .iter()
            .filter(|(path, e)| e.id == id && Self::holds_asset(path, e, data_kinds))
            .nth(1)
            .is_some()
    }

    /// The id of the asset at `path`: an entity file, or a source through its description.
    pub(crate) fn id(&self, path: &str, data_kinds: &BTreeSet<String>) -> Option<u64> {
        if let Some(entry) = self.files.get(path).filter(|e| !e.kind.is_empty()) {
            return (entry.kind != "import" && entry.id != 0).then_some(entry.id);
        }
        let description = description_path(path);
        let entry = self.files.get(&description)?;
        (entry.kind == "import" && Self::holds_asset(&description, entry, data_kinds))
            .then_some(entry.id)
    }

    /// Whether this entry names an asset. An import description requires a source name.
    pub(crate) fn holds_asset(path: &str, entry: &Entry, data_kinds: &BTreeSet<String>) -> bool {
        entry.id != 0
            && !entry.kind.is_empty()
            && (entry.kind != "import" || is_source(asset_path(path, entry), data_kinds))
    }

    /// Adds or replaces the entry of `path`.
    pub(crate) fn set(&mut self, path: &str, e: Entry, data_kinds: &BTreeSet<String>) {
        self.remove(path);
        if Self::holds_asset(path, &e, data_kinds) {
            self.by_id.insert(e.id, asset_path(path, &e).to_string());
        }
        self.files.insert(path.to_string(), e);
    }

    pub(crate) fn remove(&mut self, path: &str) {
        if let Some(old) = self.files.remove(path)
            && self.by_id.get(&old.id).map(String::as_str) == Some(asset_path(path, &old))
        {
            self.by_id.remove(&old.id);
        }
    }

    pub(crate) fn rebuild_ids(&mut self, data_kinds: &BTreeSet<String>) {
        self.by_id = self
            .files
            .iter()
            .rev() // The first path keeps a duplicate id when the scan repairs it.
            .filter(|(path, e)| Self::holds_asset(path, e, data_kinds))
            .map(|(path, e)| (e.id, asset_path(path, e).to_string()))
            .collect();
    }

    /// The index as JSON: `{"files": {path: {id, kind, size, mtime, hash}}}`, `id` and `kind`
    /// left out where a file has none.
    pub(crate) fn text(&self) -> String {
        let files: serde_json::Map<String, serde_json::Value> = self
            .files
            .iter()
            .map(|(path, e)| {
                let mut v =
                    json!({ "size": e.size, "mtime": e.mtime, "hash": format!("{:032x}", e.hash) });
                if let Some(id) = luna_data::AssetId::from_bits(e.id).filter(|_| e.id != 0) {
                    v["id"] = json!(id.to_string());
                }
                if !e.kind.is_empty() {
                    v["kind"] = json!(e.kind);
                }
                (path.clone(), v)
            })
            .collect();
        let mut text = serde_json::to_string_pretty(&json!({ "files": files })).unwrap();
        text.push('\n');
        text
    }

    /// Reads an index file; entries it cannot read are left out (the next scan rebuilds them).
    pub(crate) fn parse(text: &str, data_kinds: &BTreeSet<String>) -> Index {
        let mut index = Index::default();
        let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
            return index;
        };
        let Some(files) = v["files"].as_object() else {
            return index;
        };
        for (path, f) in files {
            let (Some(size), Some(mtime), Some(hash)) = (
                f["size"].as_u64(),
                f["mtime"].as_u64(),
                f["hash"]
                    .as_str()
                    .and_then(|h| u128::from_str_radix(h, 16).ok()),
            ) else {
                continue;
            };
            let id = f["id"]
                .as_str()
                .and_then(|i| luna_data::AssetId::parse(i).ok());
            let e = Entry {
                id: id.map_or(0, |i| i.bits()),
                kind: f["kind"].as_str().unwrap_or_default().to_string(),
                hash,
                size,
                mtime,
            };
            index.set(path, e, data_kinds);
        }
        index
    }
}

/// FNV-1a with 128 bits.
pub(crate) fn fnv1a_128(bytes: &[u8]) -> u128 {
    const OFFSET: u128 = 0x6c62272e07bb014262b821756295c58d;
    const PRIME: u128 = 0x0000000001000000000000000000013b;
    bytes
        .iter()
        .fold(OFFSET, |h, &b| (h ^ b as u128).wrapping_mul(PRIME))
}

/// The id from a file's kind table (0 when it has none or does not parse).
fn toml_id(kind: &str, text: &str) -> u64 {
    let file = crate::database::parse_toml(text).ok();
    let id = file
        .as_ref()
        .and_then(Item::as_table)
        .and_then(|t| t.get(kind)?.as_table()?.get("id")?.as_str())
        .and_then(|id| luna_data::AssetId::parse(id).ok());
    id.map_or(0, |i| i.bits())
}

/// The entry of a file from its bytes and metadata.
fn entry(kind: &str, bytes: &[u8], size: u64, mtime: u64) -> Entry {
    let id = if kind.is_empty() {
        0
    } else {
        toml_id(kind, &String::from_utf8_lossy(bytes))
    };
    Entry {
        id,
        kind: kind.to_string(),
        hash: fnv1a_128(bytes),
        size,
        mtime,
    }
}

/// Size and modification time of a file.
pub(crate) fn stat(file: &Path) -> Option<(u64, u64)> {
    let meta = std::fs::metadata(file).ok()?;
    let mtime = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH);
    Some((meta.len(), mtime.map_or(0, |d| d.as_nanos() as u64)))
}

/// What a scan did beyond listing: files it read and hashed, the repairs it made, and the
/// files of the retired text format it found new or changed.
#[derive(Default)]
pub(crate) struct Scan {
    pub index: Index,
    pub hashed: usize,
    pub repairs: Vec<String>,
    pub retired: Vec<String>,
}

/// What the scan says of a file of the retired text format `path`, holding `text`: the name
/// its text has now, by the kind its header line (`[scene id=…]`) names.
fn retired(path: &str, text: &str) -> String {
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = name.strip_suffix(".luna").unwrap_or(name);
    let header = text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with('['));
    let kind: String = header
        .map_or("", |l| &l[1..])
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    let now = match kind.as_str() {
        "project" => "luna.project".to_string(),
        "module" => "luna.module".to_string(),
        "" => format!("{stem}.<kind>"),
        kind => format!("{stem}.{kind}"),
    };
    let now = match dir {
        "" => now,
        dir => format!("{dir}/{now}"),
    };
    format!(
        "`{path}` is in a text format luna no longer reads, so it is no asset; its text belongs in `{now}`"
    )
}

/// Lists every file below `root` except under `.luna-cache/`, `target/`, `node_modules/`,
/// dot-directories and the `build/` beside `luna.project` or `luna.module`,
/// reading and hashing only those whose size, modification time or kind differ from `old`.
/// A missing root lists nothing.
pub(crate) fn scan(root: &Path, old: &Index, data_kinds: &BTreeSet<String>) -> Scan {
    let mut out = Scan::default();
    let mut dirs = vec![String::new()];
    while let Some(dir) = dirs.pop() {
        let Ok(read) = std::fs::read_dir(root.join(&dir)) else {
            continue;
        };
        for item in read.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            let path = if dir.is_empty() {
                name.clone()
            } else {
                format!("{dir}/{name}")
            };
            let Ok(t) = item.file_type() else { continue };
            if t.is_dir() {
                let parent = root.join(&dir);
                let tools = matches!(name.as_str(), "target" | "node_modules")
                    || name == "build"
                        && (dir.is_empty() && parent.join("luna.project").is_file()
                            || parent.join("luna.module").is_file());
                if !name.starts_with('.') && !tools {
                    dirs.push(path);
                }
                continue;
            }
            if ignored(&path) {
                continue;
            }
            let Some((size, mtime)) = stat(&item.path()) else {
                continue;
            };
            let kind = kind_for(&path, data_kinds).unwrap_or_default();
            let known = old
                .get(&path)
                .filter(|e| e.size == size && e.mtime == mtime && e.kind == kind);
            let e = match known {
                Some(e) => e.clone(),
                None => {
                    let Ok(bytes) = std::fs::read(item.path()) else {
                        continue;
                    };
                    out.hashed += 1;
                    if path.ends_with(".luna") {
                        out.retired
                            .push(retired(&path, &String::from_utf8_lossy(&bytes)));
                    }
                    entry(kind, &bytes, size, mtime)
                }
            };
            out.index.files.insert(path, e);
        }
    }
    out
}

/// Refreshes indexed paths whose file kind has changed after a module or contract declares it.
pub(crate) fn reclassify(
    root: &Path,
    index: &mut Index,
    previous_kinds: &BTreeSet<String>,
    data_kinds: &BTreeSet<String>,
    repair: bool,
) -> Option<Vec<String>> {
    let paths: Vec<String> = index
        .files
        .iter()
        .filter(|(path, e)| e.kind != kind_for(path, data_kinds).unwrap_or_default())
        .map(|(path, _)| path.clone())
        .collect();
    // A registration also changes whether the description of a missing file is an asset.
    let descriptions_changed = index.files.iter().any(|(path, e)| {
        e.kind == "import"
            && Index::holds_asset(path, e, previous_kinds)
                != Index::holds_asset(path, e, data_kinds)
    });
    if paths.is_empty() && !descriptions_changed {
        return None;
    }
    for path in paths {
        refresh(root, &path, index, data_kinds);
    }
    let mut repairs = Vec::new();
    if repair {
        repair_ids(root, index, &mut repairs, data_kinds);
    }
    index.rebuild_ids(data_kinds);
    Some(repairs)
}

/// Repairs the files of `index` (not yet keyed by id) and returns what it did:
/// - a description whose source is gone moves beside the file without a description whose
///   bytes hash as that source did in `old`;
/// - when files share an id, the one whose path sorts first by bytes keeps it, each other gets
///   a new id, and references naming that other file by its path hint are rewritten.
pub(crate) fn repair(
    root: &Path,
    old: &Index,
    index: &mut Index,
    data_kinds: &BTreeSet<String>,
) -> Vec<String> {
    let mut repairs = repair_descriptions(root, old, index, data_kinds, |_, _| true);
    repair_ids(root, index, &mut repairs, data_kinds);
    repairs
}

/// Moves orphan descriptions whose new source path and description id satisfy `accept`.
pub(crate) fn repair_descriptions(
    root: &Path,
    old: &Index,
    index: &mut Index,
    data_kinds: &BTreeSet<String>,
    accept: impl Fn(&str, u64) -> bool,
) -> Vec<String> {
    let mut repairs = Vec::new();
    let files = &index.files;
    let orphans: Vec<String> = files
        .iter()
        .filter(|(p, e)| {
            e.kind == "import" && {
                let source = asset_path(p, e);
                is_source(source, data_kinds) && !files.contains_key(source)
            }
        })
        .map(|(p, _)| p.clone())
        .collect();
    for d in orphans {
        let was = asset_path(&d, &index.files[&d]).to_string();
        let Some(hash) = old.get(&was).map(|e| e.hash) else {
            continue;
        };
        let id = index.files[&d].id;
        let files = &index.files;
        let found = files.iter().find(|(p, e)| {
            e.kind.is_empty()
                && !is_table(p)
                && e.hash == hash
                && !files.contains_key(&description_path(p))
                && accept(p, id)
        });
        let Some(source) = found.map(|f| f.0.clone()) else {
            continue;
        };
        let to = description_path(&source);
        if std::fs::rename(root.join(&d), root.join(&to)).is_ok() {
            let e = index.files.remove(&d).unwrap();
            index.files.insert(to.clone(), e);
            repairs.push(format!(
                "`{d}` lost its source `{was}`; moved it to `{to}` beside the same bytes"
            ));
        }
    }

    repairs
}

fn repair_ids(
    root: &Path,
    index: &mut Index,
    repairs: &mut Vec<String>,
    data_kinds: &BTreeSet<String>,
) {
    let mut by_id: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    for (p, e) in &index.files {
        if Index::holds_asset(p, e, data_kinds) {
            by_id.entry(e.id).or_default().push(p.clone());
        }
    }
    for (id, paths) in by_id.into_iter().filter(|(_, p)| p.len() > 1) {
        let old_id = luna_data::AssetId::from_bits(id).unwrap().to_string();
        let keeper = &paths[0];
        for other in &paths[1..] {
            let taken = |bits: u64| index.files.values().any(|e| e.id == bits);
            let new = luna_data::AssetId::new_random(taken);
            let file = root.join(other);
            let text = std::fs::read_to_string(&file).ok();
            let kind = index.files[other].kind.clone();
            let Some(text) = text.and_then(|t| set_id(&t, &kind, &new.to_string())) else {
                continue;
            };
            if std::fs::write(&file, &text).is_err() {
                continue;
            }
            refresh(root, other, index, data_kinds);
            repairs.push(format!(
                "`{other}` had the id {old_id} of `{keeper}`; it now has {new}"
            ));
            let hint = asset_path(other, &index.files[other]).to_string();
            let paths: Vec<String> = index
                .files
                .iter()
                .filter(|(p, e)| !e.kind.is_empty() || is_table(p))
                .map(|(p, _)| p.clone())
                .collect();
            for p in paths {
                let changed = edit_file(root, &p, |path, rid| {
                    if *rid == old_id && *path == hint {
                        *rid = new.to_string();
                        true
                    } else {
                        false
                    }
                });
                if changed {
                    refresh(root, &p, index, data_kinds);
                    repairs.push(format!(
                        "`{p}`: references to `{hint}` now use its new id {new}"
                    ));
                }
            }
        }
    }
}

/// Reads `path` again into `index` after a tool wrote it.
pub(crate) fn refresh(root: &Path, path: &str, index: &mut Index, data_kinds: &BTreeSet<String>) {
    if ignored(path) {
        index.remove(path);
        return;
    }
    let file = root.join(path);
    match (std::fs::read(&file), stat(&file)) {
        (Ok(bytes), Some((size, mtime))) => {
            let kind = kind_for(path, data_kinds).unwrap_or_default();
            index.set(path, entry(kind, &bytes, size, mtime), data_kinds);
        }
        _ => index.remove(path),
    }
}

/// Rewrites the references of file `path` below `root` that `f` changes (it gets each one's
/// path and id), as edits of those strings ([`edit_toml_refs`]); writes the file only when one
/// changed. Returns whether it did.
pub(crate) fn edit_file(
    root: &Path,
    path: &str,
    mut f: impl FnMut(&mut String, &mut String) -> bool,
) -> bool {
    let Ok(text) = std::fs::read_to_string(root.join(path)) else {
        return false;
    };
    edit_toml_refs(&text, &mut f).is_some_and(|new| std::fs::write(root.join(path), new).is_ok())
}

#[cfg(test)]
mod tests {
    #[test]
    fn fnv1a_128_matches_the_reference_values() {
        assert_eq!(super::fnv1a_128(b""), 0x6c62272e07bb014262b821756295c58d);
        assert_eq!(super::fnv1a_128(b"a"), 0xd228cb696f1a8caf78912b704e4a8964);
    }

    #[test]
    fn toml_files_are_luna_s_by_their_names() {
        use super::kind_of_name;
        assert_eq!(kind_of_name("a/crate.scene"), Some("scene"));
        assert_eq!(kind_of_name("red.material"), Some("material"));
        assert_eq!(kind_of_name("luna.project"), Some("project"));
        assert_eq!(kind_of_name("mods/x/luna.module"), Some("module"));
        for other in ["Cargo.toml", "rustfmt.toml", ".taplo.toml", "a.Scene"] {
            assert_eq!(kind_of_name(other), None, "{other}");
        }
    }

    #[test]
    fn an_index_reads_back_from_its_text() {
        let mut index = super::Index::default();
        let e = super::Entry {
            id: 42,
            kind: "import".into(),
            hash: u128::MAX - 7,
            size: 3,
            mtime: 1_700_000_000_000_000_000,
        };
        let kinds = std::collections::BTreeSet::new();
        index.set("my dir/a.png.import", e.clone(), &kinds);
        let back = super::Index::parse(&index.text(), &kinds);
        assert_eq!(back.get("my dir/a.png.import"), Some(&e));
        assert_eq!(back.path(42), Some("my dir/a.png"));
        assert_eq!(back.id("my dir/a.png", &kinds), Some(42));
    }
}

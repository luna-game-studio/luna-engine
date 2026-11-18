//! The project index: every file below the project root with its size, modification time and
//! content hash, and for luna's files their kind and id. A `.toml` file is luna's by its name
//! (`luna.toml`, `module.toml`, `<name>.<kind>.toml`), which gives its kind; its id is its kind
//! table's, and an import description's (`<source>.import.toml`) is its source's. A `.luna`
//! file's kind and id are its header's. A scan builds the index, written to
//! `.luna-cache/index.json`, and repairs what moves outside the tools broke.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use luna_data::{Diagnostic, Item, Pos, Reference, Table, Value as Model};
use luna_format::{Document, Span, Value};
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

/// Whether `path` is a source rather than one of luna's files. No `.toml` file is a source:
/// one whose name is not luna's (`Cargo.toml`) is no file of the project at all.
pub(crate) fn is_source(path: &str) -> bool {
    !path.ends_with(".luna") && !path.ends_with(".toml")
}

/// Whether `path` is a string table (`<lang>.strings.toml`) or a docs translation table
/// (`<lang>.docs.toml`): luna's files, but no assets, with no kind table to read. The scan
/// lists them without opening them.
pub(crate) fn is_table(path: &str) -> bool {
    path.ends_with(".strings.toml") || path.ends_with(".docs.toml")
}

/// The kind a `.toml` file's name gives: `luna.toml` a project, `module.toml` a module, and
/// `<name>.<kind>.toml`, `<kind>` a lower-case word, that kind; none for a table
/// ([`is_table`]) or any other name.
pub(crate) fn kind_of_name(path: &str) -> Option<&str> {
    if is_table(path) {
        return None;
    }
    let name = path.rsplit('/').next()?.strip_suffix(".toml")?;
    match name {
        "luna" => Some("project"),
        "module" => Some("module"),
        _ => {
            let (stem, kind) = name.rsplit_once('.')?;
            let word = kind.starts_with(|c: char| c.is_ascii_lowercase())
                && kind
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            (word && !stem.is_empty()).then_some(kind)
        }
    }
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
fn set_values(text: &str, edits: &[(Vec<String>, Item)]) -> Option<String> {
    let mut edit = luna_data::Edit::open(text, luna_data::toml::Width::F32).ok()?;
    for (path, item) in edits {
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        edit.set(&path, item).ok()?;
    }
    Some(edit.text())
}

#[cfg(target_arch = "wasm32")]
fn set_values(_: &str, _: &[(Vec<String>, Item)]) -> Option<String> {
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

    /// The id of the asset at `path`: an entity file, or a source through its description.
    pub(crate) fn id(&self, path: &str) -> Option<u64> {
        let own = self.files.get(path).filter(|e| e.kind != "import");
        let own = own.map(|e| e.id).filter(|&id| id != 0);
        own.or_else(|| {
            let d = self.files.get(&description_path(path))?;
            (d.kind == "import" && d.id != 0).then_some(d.id)
        })
    }

    /// Adds or replaces the entry of `path`.
    pub(crate) fn set(&mut self, path: &str, e: Entry) {
        self.remove(path);
        if e.id != 0 && !is_source(path) {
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
    pub(crate) fn parse(text: &str) -> Index {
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
            index.set(path, e);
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

/// The kind and id of a `.luna` file's header line; an empty kind when it has none.
pub(crate) fn header(text: &str) -> (String, u64) {
    let line = text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with('['));
    let section = line
        .and_then(|l| luna_format::parse(l).ok())
        .and_then(|d| d.sections.into_iter().next());
    let Some(s) = section else {
        return (String::new(), 0);
    };
    let id = s
        .attrs
        .iter()
        .find(|a| a.0 == "id")
        .and_then(|a| match &a.1 {
            Value::Word(w) => luna_format::AssetId::parse(w).ok(),
            _ => None,
        });
    (s.kind, id.map_or(0, |i| i.bits()))
}

/// The kind and id of a `.toml` file of luna's: the kind its name gives, the id its kind
/// table's `id` (0 when it has none or does not parse).
fn toml_header(path: &str, text: &str) -> (String, u64) {
    let kind = kind_of_name(path).unwrap_or_default().to_string();
    let file = crate::database::parse_toml(text).ok();
    let id = file
        .as_ref()
        .and_then(Item::as_table)
        .and_then(|t| t.get(&kind)?.as_table()?.get("id")?.as_str())
        .and_then(|id| luna_data::AssetId::parse(id).ok());
    (kind, id.map_or(0, |i| i.bits()))
}

/// The entry of a file from its bytes and metadata.
pub(crate) fn entry(path: &str, bytes: &[u8], size: u64, mtime: u64) -> Entry {
    let text = || String::from_utf8_lossy(bytes);
    let (kind, id) = if is_source(path) || is_table(path) {
        (String::new(), 0)
    } else if path.ends_with(".toml") {
        toml_header(path, &text())
    } else {
        header(&text())
    };
    Entry {
        id,
        kind,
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

/// What a scan did beyond listing: files it read and hashed, and the repairs it made.
#[derive(Default)]
pub(crate) struct Scan {
    pub index: Index,
    pub hashed: usize,
    pub repairs: Vec<String>,
}

/// Lists every file below `root` except under `.luna-cache/`, `target/`, `node_modules/`,
/// dot-directories and the `build/` beside a `.luna` manifest (in the project root or a
/// module's directory): the output and packages of tools, not the project's files,
/// reading and hashing only those whose size or modification time differ from `old`; then
/// repairs moved descriptions and duplicate ids ([`repair`]). A missing root lists nothing.
pub(crate) fn scan(root: &Path, old: &Index) -> Scan {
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
                let tools = ["target", "node_modules"].contains(&&*name)
                    || name == "build" && holds_manifest(&root.join(&dir));
                if !name.starts_with('.') && !tools {
                    dirs.push(path);
                }
                continue;
            }
            if path.ends_with(".toml") && kind_of_name(&path).is_none() && !is_table(&path) {
                continue;
            }
            let Some((size, mtime)) = stat(&item.path()) else {
                continue;
            };
            let known = old
                .get(&path)
                .filter(|e| e.size == size && e.mtime == mtime);
            let e = match known {
                Some(e) => e.clone(),
                None => {
                    let Ok(bytes) = std::fs::read(item.path()) else {
                        continue;
                    };
                    out.hashed += 1;
                    entry(&path, &bytes, size, mtime)
                }
            };
            out.index.files.insert(path, e);
        }
    }
    out.repairs = repair(root, old, &mut out.index);
    out.index.by_id.clear();
    let files = std::mem::take(&mut out.index.files);
    for (path, e) in files {
        out.index.set(&path, e);
    }
    out
}

/// Whether `dir` holds a `.luna` manifest: it is the project root or a module's directory.
fn holds_manifest(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|read| {
        read.flatten()
            .any(|e| e.file_name().to_string_lossy().ends_with(".luna"))
    })
}

/// Repairs the files of `index` (not yet keyed by id) and returns what it did:
/// - a description whose source is gone moves beside the file without a description whose
///   bytes hash as that source did in `old`;
/// - when files share an id, the one whose path sorts first by bytes keeps it, each other gets
///   a new id, and references naming that other file by its path hint are rewritten.
fn repair(root: &Path, old: &Index, index: &mut Index) -> Vec<String> {
    let mut repairs = Vec::new();
    let files = &index.files;
    let orphans: Vec<String> = files
        .iter()
        .filter(|(p, e)| e.kind == "import" && !files.contains_key(asset_path(p, e)))
        .map(|(p, _)| p.clone())
        .collect();
    for d in orphans {
        let was = asset_path(&d, &index.files[&d]).to_string();
        let Some(hash) = old.get(&was).map(|e| e.hash) else {
            continue;
        };
        let files = &index.files;
        let found = files.iter().find(|(p, e)| {
            is_source(p) && e.hash == hash && !files.contains_key(&description_path(p))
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

    let mut by_id: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    for (p, e) in &index.files {
        if e.id != 0 && !is_source(p) {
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
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            let text = match kind_of_name(other) {
                Some(kind) => match set_id(&text, kind, &new.to_string()) {
                    Some(t) => t,
                    None => continue,
                },
                None => text.replacen(&format!("id={old_id}"), &format!("id={new}"), 1),
            };
            if std::fs::write(&file, &text).is_err() {
                continue;
            }
            refresh(root, other, index);
            repairs.push(format!(
                "`{other}` had the id {old_id} of `{keeper}`; it now has {new}"
            ));
            let hint = asset_path(other, &index.files[other]).to_string();
            let paths: Vec<String> = index.files.keys().cloned().collect();
            for p in paths.iter().filter(|p| !is_source(p)) {
                let changed = edit_file(root, p, |path, rid| {
                    if *rid == old_id && *path == hint {
                        *rid = new.to_string();
                        true
                    } else {
                        false
                    }
                });
                if changed {
                    refresh(root, p, index);
                    repairs.push(format!(
                        "`{p}`: references to `{hint}` now use its new id {new}"
                    ));
                }
            }
        }
    }
    repairs
}

/// Reads `path` again into `index` after a tool wrote it.
pub(crate) fn refresh(root: &Path, path: &str, index: &mut Index) {
    let file = root.join(path);
    match (std::fs::read(&file), stat(&file)) {
        (Ok(bytes), Some((size, mtime))) => {
            index.set(path, entry(path, &bytes, size, mtime));
        }
        _ => index.remove(path),
    }
}

/// Calls `f` with the span of its line or section and the path and id of every asset
/// reference in `doc` (in attributes, lines and nested values); `f` edits them in place and
/// returns whether it did. Returns whether any was.
pub(crate) fn edit_refs<F>(doc: &mut Document, f: &mut F) -> bool
where
    F: FnMut(Span, &mut String, &mut String) -> bool,
{
    fn value<F>(at: Span, v: &mut Value, f: &mut F) -> bool
    where
        F: FnMut(Span, &mut String, &mut String) -> bool,
    {
        match v {
            Value::Asset {
                path, id: Some(id), ..
            } => f(at, path, id),
            Value::Tuple(xs) | Value::List(xs) => {
                xs.iter_mut().fold(false, |any, x| value(at, x, f) | any)
            }
            Value::Map(xs) => xs
                .iter_mut()
                .fold(false, |any, x| value(at, &mut x.1, f) | any),
            _ => false,
        }
    }
    let mut any = false;
    for s in &mut doc.sections {
        for a in &mut s.attrs {
            any |= value(s.span, &mut a.1, f);
        }
        for l in &mut s.lines {
            if let luna_format::Op::Set(v) = &mut l.op {
                any |= value(l.span, v, f);
            }
        }
    }
    any
}

/// Rewrites the references of file `path` below `root` that `f` changes (it gets each one's
/// path and id): a `.toml` file as edits of those strings ([`edit_toml_refs`]), a `.luna` file
/// with [`edit_refs`]; writes the file only when one changed. Returns whether it did.
pub(crate) fn edit_file(
    root: &Path,
    path: &str,
    mut f: impl FnMut(&mut String, &mut String) -> bool,
) -> bool {
    let Ok(text) = std::fs::read_to_string(root.join(path)) else {
        return false;
    };
    let new = match path.ends_with(".toml") {
        true => edit_toml_refs(&text, &mut f),
        false => luna_format::parse(&text).ok().and_then(|mut doc| {
            edit_refs(&mut doc, &mut |_, p, id| f(p, id)).then(|| luna_format::write(&doc))
        }),
    };
    new.is_some_and(|new| std::fs::write(root.join(path), new).is_ok())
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
        assert_eq!(kind_of_name("a/crate.scene.toml"), Some("scene"));
        assert_eq!(kind_of_name("red.material.toml"), Some("material"));
        assert_eq!(kind_of_name("luna.toml"), Some("project"));
        assert_eq!(kind_of_name("mods/x/module.toml"), Some("module"));
        for other in [
            "Cargo.toml",
            "rustfmt.toml",
            ".taplo.toml",
            "a.Scene.toml",
            "a.scene.luna",
        ] {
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
        index.set("my dir/a.png.import.toml", e.clone());
        let back = super::Index::parse(&index.text());
        assert_eq!(back.get("my dir/a.png.import.toml"), Some(&e));
        assert_eq!(back.path(42), Some("my dir/a.png"));
        assert_eq!(back.id("my dir/a.png"), Some(42));
    }
}

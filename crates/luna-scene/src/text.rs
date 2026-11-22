//! Entity files: an entity tree as the data model. The kind table (`[scene]`, or a data kind's
//! `[material]`) is the root, local name `root`; each `[[entity]]` table is another entity, an
//! instance of an asset, or a part of one. Keys whose part after the last `::` starts upper case
//! are components and the other keys that are not structural are blobs, checked against the
//! component descriptors of a Registry.

use std::collections::{BTreeMap, BTreeSet};

use luna_data::{Diagnostic, Float, Item, Pos, Reference, Table, Value, Where};
use luna_ecs::{
    Component, ComponentDesc, ComponentFlags, ComponentId, Entity, FieldDesc, FieldHint, Registry,
    STRUCTURAL_KEYS, ScalarKind, Symbol,
};

use crate::asset_ref::{
    self as refs_mod, ASSET_REFS_BLOB, AssetRef, name_of, part_of, read_refs, write_refs,
};
use crate::contract::Contracts;
use crate::scene::{
    AssetId, Codecs, DECODE, ENCODE, Name, PrefabInstance, VALUE_BLOB, root_of, run_codec, save,
    unmark_copy,
};

/// The name a component is registered under.
fn component_name(registry: &Registry, id: ComponentId) -> String {
    registry
        .component_desc(id)
        .map(|d| d.name.clone())
        .unwrap_or_default()
}

/// Blob on the `luna.assets` singleton listing the data kinds: one `kind component` per line.
pub const KINDS_BLOB: &str = "luna-scene::kinds";

/// The data kinds registered in `registry`: kind name and the full name of its root component.
pub(crate) fn kinds(registry: &Registry) -> Vec<(String, String)> {
    let text = luna_app::state_blob(registry, crate::ASSETS, KINDS_BLOB).unwrap_or_default();
    String::from_utf8_lossy(text)
        .lines()
        .filter_map(|l| l.split_once(' '))
        .map(|(k, c)| (k.to_string(), c.to_string()))
        .collect()
}

/// Up to the names closest to `name` by edit distance, if any is close.
pub(crate) fn nearest<'a>(name: &str, candidates: impl IntoIterator<Item = &'a str>) -> String {
    fn distance(a: &str, b: &str) -> usize {
        let b: Vec<char> = b.chars().collect();
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, ca) in a.chars().enumerate() {
            let mut prev = row[0];
            row[0] = i + 1;
            for (j, &cb) in b.iter().enumerate() {
                let next = (prev + (ca != cb) as usize)
                    .min(row[j] + 1)
                    .min(row[j + 1] + 1);
                prev = row[j + 1];
                row[j + 1] = next;
            }
        }
        row[b.len()]
    }
    let limit = (name.chars().count() / 3).max(1);
    let mut close: Vec<(usize, &str)> = candidates
        .into_iter()
        .map(|c| (distance(name, c), c))
        .filter(|&(d, _)| d <= limit)
        .collect();
    let Some(best) = close.iter().map(|c| c.0).min() else {
        return String::new();
    };
    close.retain(|c| c.0 == best);
    close.sort();
    close.dedup();
    let names: Vec<String> = close.iter().map(|c| format!("\"{}\"", c.1)).collect();
    format!("; did you mean {}?", names.join(" or "))
}

/// The part of a full name after `::`.
fn short(name: &str) -> &str {
    name.rsplit_once("::").map_or(name, |(_, s)| s)
}

/// The full name `name` gives among `all`: itself, or the one full name whose part after `::`
/// it is. An unknown name lists the nearest; an ambiguous one every candidate.
fn resolve<'a, I: Iterator<Item = &'a str>>(
    name: &str,
    what: &str,
    all: impl Fn() -> I,
) -> Result<&'a str, String> {
    if let Some(full) = all().find(|f| *f == name) {
        return Ok(full);
    }
    let mut found: Vec<&str> = all().filter(|f| short(f) == name).collect();
    found.sort();
    found.dedup();
    match found[..] {
        [one] => Ok(one),
        [] => Err(format!(
            "no {what} is named \"{name}\"{}",
            nearest(name, all().map(short))
        )),
        _ => Err(format!(
            "\"{name}\" names several {what}s: {}; write the full name",
            found.join(", ")
        )),
    }
}

fn resolve_component<'a>(
    registry: &'a Registry,
    contracts: &Contracts<'a>,
    name: &str,
) -> Result<&'a str, String> {
    resolve(name, "component", || {
        registry
            .components()
            .map(|(_, d)| d.name.as_str())
            .chain(contracts.components())
    })
}

/// Short names where they are unique among a set of full names.
struct Names {
    by_short: BTreeMap<String, Vec<String>>,
}

impl Names {
    fn new(full: impl IntoIterator<Item = String>) -> Names {
        let mut full: Vec<String> = full.into_iter().collect();
        full.sort();
        full.dedup();
        let mut by_short: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for f in &full {
            by_short.entry(short(f).into()).or_default().push(f.clone());
        }
        Names { by_short }
    }

    /// The short name when it is unique, else the full one.
    fn display<'a>(&self, full: &'a str) -> &'a str {
        match self.by_short.get(short(full)).map(Vec::len) {
            Some(1) => short(full),
            _ => full,
        }
    }
}

/// An error at an item: its position when it was read from TOML, else its JSON Pointer `ptr`.
pub(crate) fn diag(at: Pos, ptr: &str, message: impl Into<String>) -> Diagnostic {
    let at = match at {
        Pos::NONE => Where::Pointer(ptr.to_string()),
        p => Where::Pos(p),
    };
    Diagnostic {
        at,
        message: message.into(),
    }
}

/// `ptr` with `key` appended, escaped as JSON Pointers escape it.
fn child(ptr: &str, key: &str) -> String {
    match key.contains(['~', '/']) {
        true => format!("{ptr}/{}", key.replace('~', "~0").replace('/', "~1")),
        false => format!("{ptr}/{key}"),
    }
}

/// Where an item is, for messages that name a second place.
fn place(at: Pos, ptr: &str) -> String {
    match at {
        Pos::NONE => ptr.to_string(),
        p => format!("{}:{}", p.line, p.col),
    }
}

/// An item as JSON, for messages.
fn show(v: &Item) -> String {
    luna_data::json::write(v)
}

/// Whether `key` names a component: its part after the last `::` starts upper case.
pub(crate) fn is_component(key: &str) -> bool {
    short(key).starts_with(char::is_uppercase)
}

/// Whether `s` can be an entity's local name: not empty, without `/`, `:` or `#`, and not
/// starting with `&` or `@`, which start references.
pub(crate) fn is_name(s: &str) -> bool {
    !s.is_empty() && !s.contains(['/', ':', '#']) && !s.starts_with(['&', '@'])
}

/// Builds the binary scene ([`Registry::snapshot_tree`]) of an entity file: components and fields
/// by full or short name with descriptor defaults for the rest, blobs from strings,
/// `{ base64 = "…" }` bytes or their codec in `codecs`, `&name` references to the file's
/// entities and `@path#id` references kept by id ([`ASSET_REFS_BLOB`]); a path-only `@path`
/// takes the id the project's index (or a mounted pack) has for that path. Every entity gets
/// [`Name`], the root `root`, and the kind table's `id` becomes the root's [`AssetId`]. A data
/// kind's root must hold the component its kind names. Components, blobs and kinds the Registry
/// does not know resolve against the contract files `luna.assets` lists; a blob whose codec
/// belongs to a module that is not loaded is checked for its form only and left out.
///
/// Composition is expanded: `from = "@path#id"` on an entry (or on the kind table, for a
/// variant) copies the asset `find` gives for the id, or the part of it the reference names, as
/// an instance with [`PrefabInstance`] pointing at it, and the entry's keys write to the copy's
/// root. An entry named by a path (`crate_2/lid`) writes to the copied entity at that `Name`
/// path, `without` takes components or blobs off a copied entity, `removed = true` drops a
/// copied subtree, and `use = "@…"` on a part drops the part and points every reference to it
/// at that asset. Returns every error found, each at its position or JSON Pointer.
pub fn read_scene(
    registry: &Registry,
    file: &Item,
    codecs: &Codecs,
    find: &dyn Fn(u64) -> Option<Entity>,
) -> Result<Vec<u8>, Vec<Diagnostic>> {
    let mut r = Reader::new(registry, codecs, find);
    let root = r.read(file);
    r.finish(root)
}

/// TOML text `text` of an import description with an entry appended that replaces part
/// `part` of the import by the asset `to` refers to (`@path#id`), as an edit: the rest of the
/// file stays byte for byte.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn part_use_section(text: &str, part: &str, to: &str) -> Result<String, String> {
    let mut entry = Table::new();
    entry.insert("name", string(format!("root/{part}")));
    entry.insert("use", string(to));
    let mut edit = luna_data::Edit::open(text, luna_data::toml::Width::F32).map_err(|e| {
        e.iter()
            .map(|d| d.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    edit.push_entry("entity", &entry)?;
    Ok(edit.text())
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn part_use_section(_: &str, _: &str, _: &str) -> Result<String, String> {
    Err("no project files in the browser".into())
}

/// Applies the entries of an import description to the output an importer made for asset `id`,
/// the tree of `output` in `registry`, as a variant of it whose root is `root`. Returns the
/// binary scene of the result, which is the asset's tree: its root is no instance.
pub(crate) fn read_parts(
    registry: &Registry,
    entries: &[Item],
    id: u64,
    output: Entity,
    codecs: &Codecs,
) -> Result<Vec<u8>, Vec<Diagnostic>> {
    let find = |i| (i == id).then_some(output);
    let mut r = Reader::new(registry, codecs, &find);
    let from = AssetRef {
        component: String::new(),
        field: String::new(),
        element: 0,
        id,
        path: String::new(),
        part: String::new(),
    };
    let root = match r.copy(from) {
        Ok(root) => root,
        Err(m) => {
            r.errors.push(diag(Pos::NONE, "", m));
            return r.finish(None);
        }
    };
    let mut names = BTreeMap::new();
    r.name_tree(root, "root", 0, &mut names);
    r.read_rows(root, Vec::new(), entries, &mut names);
    r.w.remove::<PrefabInstance>(root);
    let mut refs = r.refs(root);
    refs.retain(|r| r.component != PrefabInstance::NAME);
    r.set_refs(root, refs);
    r.finish(Some(root))
}

struct Reader<'a> {
    registry: &'a Registry,
    /// What the contract files of modules list, for names the Registry does not know.
    contracts: Contracts<'a>,
    codecs: &'a Codecs,
    find: &'a dyn Fn(u64) -> Option<Entity>,
    /// The scratch Registry the tree is built in.
    w: Registry,
    /// The components the file names: their ids in `w` and descriptors.
    comps: Vec<(ComponentId, ComponentDesc)>,
    /// Component names as written, to their place in `comps`.
    resolved: BTreeMap<String, usize>,
    /// Entities copied from assets, which `without` may take from.
    copied: BTreeSet<Entity>,
    /// The entry each entity was written in (0 for the kind table), so a `parent` can be
    /// checked to come first.
    written: BTreeMap<Entity, usize>,
    /// Parts replaced by `use`, with the asset that replaces each.
    used: Vec<(Entity, AssetRef)>,
    errors: Vec<Diagnostic>,
}

/// What a table of an entity file writes to.
#[derive(Clone, Copy, PartialEq)]
enum Target {
    /// The root, the kind table's.
    Root(Entity),
    /// An entity of the file's own, or an instance.
    New(Entity),
    /// An entity inside an instance.
    Part(Entity),
    /// A part dropped with `removed`.
    Remove(Entity),
}

/// One table of an entity file, where it is and what it writes to.
struct Row<'t> {
    table: &'t Table,
    at: Pos,
    ptr: String,
    index: usize,
    target: Target,
}

impl<'a> Reader<'a> {
    fn new(
        registry: &'a Registry,
        codecs: &'a Codecs,
        find: &'a dyn Fn(u64) -> Option<Entity>,
    ) -> Reader<'a> {
        Reader {
            registry,
            contracts: Contracts::of(registry),
            codecs,
            find,
            w: Registry::new(),
            comps: Vec::new(),
            resolved: BTreeMap::new(),
            copied: BTreeSet::new(),
            written: BTreeMap::new(),
            used: Vec::new(),
            errors: Vec::new(),
        }
    }

    /// The binary scene of the tree read, or every error found.
    fn finish(self, root: Option<Entity>) -> Result<Vec<u8>, Vec<Diagnostic>> {
        if !self.errors.is_empty() {
            return Err(self.errors);
        }
        self.w
            .snapshot_tree(root.unwrap())
            .map_err(|e| vec![diag(Pos::NONE, "", e.to_string())])
    }

    fn read(&mut self, file: &Item) -> Option<Entity> {
        let Some(top) = file.as_table() else {
            let m = "an entity file is a table: its kind table and its `entity` array";
            self.errors.push(diag(file.at, "", m));
            return None;
        };
        let mut tables = top.iter().filter(|(k, _)| k.name != "entity");
        let Some((key, kind_table)) = tables.next() else {
            let m =
                "an entity file starts with its kind table: [scene], or a data kind's ([material])";
            self.errors.push(diag(file.at, "", m));
            return None;
        };
        for (other, v) in tables {
            let m = format!(
                "an entity file has one kind table, [{}]; `{}` is a second; write entities as [[entity]] tables",
                key.name, other.name
            );
            self.errors
                .push(diag(at_key(other.at, v.at), &child("", &other.name), m));
        }
        let ptr = child("", &key.name);
        let Some(table) = kind_table.as_table() else {
            let m = format!("the kind table [{}] is a table", key.name);
            self.errors.push(diag(kind_table.at, &ptr, m));
            return None;
        };
        let kind = self.kind(&key.name, at_key(key.at, kind_table.at), &ptr);
        let entries: &[Item] = match top.get("entity").map(|e| (&e.value, e.at)) {
            None => &[],
            Some((Value::Array(a), _)) => a,
            Some((_, at)) => {
                let m = "`entity` is an array of tables: write [[entity]]";
                self.errors.push(diag(at, "/entity", m));
                &[]
            }
        };
        let mut names = BTreeMap::new();
        let root = self.entity(table, kind_table.at, &ptr, "root", 0, &mut names);
        let row = Row {
            table,
            at: kind_table.at,
            ptr: ptr.clone(),
            index: 0,
            target: Target::Root(root),
        };
        self.read_rows(root, vec![row], entries, &mut names);
        if let Some((kind, component)) = kind {
            let held =
                (self.w.component_id_by_name(&component)).is_some_and(|id| self.w.has(root, id));
            if !held {
                let m = format!("the root of a `{kind}` file holds `{component}`");
                self.errors
                    .push(diag(at_key(key.at, kind_table.at), &ptr, m));
            }
        }
        Some(root)
    }

    /// Reads the entries into the tree rooted at `root`, after `rows` (the kind table's):
    /// entities and instances first, then parents and composition, then components and blobs,
    /// so a reference may name an entity written later; parts replaced by `use` and removed
    /// ones go last.
    fn read_rows<'t>(
        &mut self,
        root: Entity,
        mut rows: Vec<Row<'t>>,
        entries: &'t [Item],
        names: &mut BTreeMap<String, Entity>,
    ) {
        let mut first: BTreeMap<String, (Pos, usize)> = BTreeMap::new();
        for (i, item) in entries.iter().enumerate() {
            let ptr = format!("/entity/{i}");
            let Some(table) = item.as_table() else {
                let m = format!("an entity is a table, not {}", show(item));
                self.errors.push(diag(item.at, &ptr, m));
                continue;
            };
            let target = self.target(table, item.at, &ptr, i + 1, names, &mut first);
            rows.push(Row {
                table,
                at: item.at,
                ptr,
                index: i + 1,
                target,
            });
        }
        for row in &rows {
            self.attrs(row, root, names);
        }
        for row in &rows {
            if let Target::Root(e) | Target::New(e) | Target::Part(e) = row.target {
                self.keys(row, e, names);
            }
        }
        self.replace_used(root);
        for row in &rows {
            if let Target::Remove(e) = row.target {
                self.w.despawn(e);
            }
        }
    }

    /// What entry `t` writes to: a new entity or instance under its name, or a part of an
    /// instance by its name path.
    fn target(
        &mut self,
        t: &Table,
        at: Pos,
        ptr: &str,
        index: usize,
        names: &mut BTreeMap<String, Entity>,
        first: &mut BTreeMap<String, (Pos, usize)>,
    ) -> Target {
        let lost = |r: &mut Reader| Target::New(r.w.spawn_empty());
        let (name, name_at) = match t.get("name") {
            Some(Item {
                value: Value::String(s),
                at,
            }) => (s.as_str(), *at),
            Some(other) => {
                let m = format!("`name` is a string, not {}", show(other));
                self.errors.push(diag(other.at, &child(ptr, "name"), m));
                return lost(self);
            }
            None => {
                let m = "an entity needs a `name`, unique in the file";
                self.errors.push(diag(at, ptr, m));
                return lost(self);
            }
        };
        let name_ptr = || child(ptr, "name");
        if name.contains('/') {
            if let Some(bad) = name.split('/').find(|n| !is_name(n)) {
                let m = format!("`{name}` holds `{bad}`, which is no name: {NAME_RULE}");
                self.errors.push(diag(name_at, &name_ptr(), m));
                return lost(self);
            }
            let removed = t.get("removed").is_some();
            return match names.get(name).filter(|e| self.copied.contains(e)) {
                Some(&e) if removed => Target::Remove(e),
                Some(&e) => Target::Part(e),
                None => {
                    let m = format!(
                        "`{name}` names no part of an instance written before it; a name path addresses a part, never a new entity"
                    );
                    self.errors.push(diag(name_at, &name_ptr(), m));
                    lost(self)
                }
            };
        }
        if !is_name(name) {
            let m = format!("`{name}` is no name: {NAME_RULE}");
            self.errors.push(diag(name_at, &name_ptr(), m));
            return lost(self);
        }
        if let Some(&(there_at, there)) = first.get(name) {
            let there = place(there_at, &child(&format!("/entity/{}", there - 1), "name"));
            let here = place(name_at, &name_ptr());
            let m = format!("the name `{name}` is written twice: at {there} and {here}");
            self.errors.push(diag(name_at, &name_ptr(), m));
            return lost(self);
        }
        if names.contains_key(name) {
            let m = format!("`{name}` names the kind table's entity; give this one another name");
            self.errors.push(diag(name_at, &name_ptr(), m));
            return lost(self);
        }
        first.insert(name.to_string(), (name_at, index));
        Target::New(self.entity(t, at, ptr, name, index, names))
    }

    /// The entity of table `t` with local name `local`: a copy of the asset its `from` names,
    /// whose entities `names` gets by their paths below `local`, or a new one.
    fn entity(
        &mut self,
        t: &Table,
        at: Pos,
        ptr: &str,
        local: &str,
        index: usize,
        names: &mut BTreeMap<String, Entity>,
    ) -> Entity {
        let e = match t.get("from") {
            Some(from) => match self.asset(from, "from").and_then(|r| self.copy(r)) {
                Ok(e) => e,
                Err(m) => {
                    self.errors
                        .push(diag(at_key(from.at, at), &child(ptr, "from"), m));
                    self.w.spawn_empty()
                }
            },
            None => self.w.spawn_empty(),
        };
        self.name_tree(e, local, index, names)
    }

    /// Names `e` as `local` and every entity below it by its path from `e`, so entries that
    /// name a part of an instance resolve; all count as written in entry `index`.
    fn name_tree(
        &mut self,
        e: Entity,
        local: &str,
        index: usize,
        names: &mut BTreeMap<String, Entity>,
    ) -> Entity {
        let name = self.w.intern(local).0;
        self.w.insert(e, (Name { name },));
        names.insert(local.to_string(), e);
        self.written.insert(e, index);
        if self.w.children(e).next().is_none() {
            return e;
        }
        let mut paths = BTreeMap::from([(e, local.to_string())]);
        let parts: Vec<Entity> = self.w.descendants(e).collect();
        for p in parts {
            self.written.insert(p, index);
            let (Some(parent), Some(n)) = (
                self.w.parent(p).and_then(|q| paths.get(&q)),
                name_of(&self.w, p),
            ) else {
                continue;
            };
            let path = format!("{parent}/{n}");
            names.entry(path.clone()).or_insert(p);
            paths.insert(p, path);
        }
        e
    }

    /// The asset reference `v` holds for key `key`: `@path#id`, `@path#id:part`, or a path the
    /// project's index has an id for.
    fn asset(&self, v: &Item, key: &str) -> Result<AssetRef, String> {
        let registry = self.registry;
        asset_ref(v, key, &|p: &str| crate::database::id_by_path(registry, p))
    }

    /// A copy in `w` of the asset or part `from` names, with [`PrefabInstance`] pointing at it.
    fn copy(&mut self, from: AssetRef) -> Result<Entity, String> {
        let text = asset_text(&from);
        let prefab = (self.find)(from.id)
            .and_then(|a| part_of(self.registry, a, &from.part))
            .ok_or_else(|| format!("no asset or part is `{text}`"))?;
        let bytes = save(self.registry, prefab).map_err(|e| e.to_string())?;
        let pairs = self.w.load_remapped(&bytes).map_err(|e| e.to_string())?;
        let copies: Vec<Entity> = pairs.into_iter().map(|p| p.1).collect();
        let root = root_of(&self.w, &copies).map_err(|e| e.to_string())?;
        for &c in &copies {
            self.w.remove::<luna_ecs::Prefab>(c);
            self.copied.insert(c);
        }
        unmark_copy(&mut self.w, root);
        self.w.register::<PrefabInstance>();
        self.w.insert(root, (PrefabInstance { prefab: None },));
        let mut refs = self.refs(root);
        refs.retain(|r| r.component != PrefabInstance::NAME);
        refs.push(AssetRef {
            component: PrefabInstance::NAME.into(),
            field: "prefab".into(),
            ..from
        });
        self.set_refs(root, refs);
        Ok(root)
    }

    /// The asset references `e` holds in `w`.
    fn refs(&self, e: Entity) -> Vec<AssetRef> {
        let blob = self.w.blob_id(ASSET_REFS_BLOB);
        blob.and_then(|b| self.w.blob(e, b))
            .and_then(read_refs)
            .unwrap_or_default()
    }

    fn set_refs(&mut self, e: Entity, refs: Vec<AssetRef>) {
        let blob = self.w.register_blob(ASSET_REFS_BLOB);
        if refs.is_empty() {
            self.w.remove_blob(e, blob);
        } else {
            self.w.set_blob(e, blob, write_refs(&refs));
        }
    }

    /// Points every entity field of the tree that holds a part replaced by `use` at the
    /// replacing asset, and drops the parts.
    fn replace_used(&mut self, root: Entity) {
        if self.used.is_empty() {
            return;
        }
        let tree: Vec<Entity> = std::iter::once(root)
            .chain(self.w.descendants(root))
            .collect();
        let with_entities: Vec<ComponentId> = (self.w.components())
            .filter(|(_, d)| !d.flags.contains(ComponentFlags::MANAGED))
            .filter(|(_, d)| d.fields.iter().any(|f| f.kind == ScalarKind::Entity))
            .map(|(id, _)| id)
            .collect();
        for e in tree {
            let mut refs = Vec::new();
            let mut cleared = Vec::new();
            for id in &with_entities {
                for slot in refs_mod::slots_of(&self.w, e, *id) {
                    let Some((_, to)) = self.used.iter().find(|u| Some(u.0) == slot.target) else {
                        continue;
                    };
                    refs.push(AssetRef {
                        component: component_name(&self.w, *id),
                        field: slot.field.into(),
                        element: slot.element,
                        ..to.clone()
                    });
                    cleared.push((*id, slot.field.to_string(), slot.element));
                }
            }
            for (id, field, element) in cleared {
                let component = component_name(&self.w, id);
                let _ = refs_mod::set(&mut self.w, e, &component, &field, element, None);
            }
            if !refs.is_empty() {
                let mut all = self.refs(e);
                all.extend(refs);
                self.set_refs(e, all);
            }
        }
        for (part, _) in std::mem::take(&mut self.used) {
            self.w.despawn(part);
        }
    }

    /// The data kind of kind table `kind` and its component; none for `scene`.
    fn kind(&mut self, kind: &str, at: Pos, ptr: &str) -> Option<(String, String)> {
        if kind == "scene" {
            return None;
        }
        let mut kinds = kinds(self.registry);
        let offline = self.contracts.kinds().map(|(k, c)| (k.into(), c.into()));
        kinds.extend(offline);
        match kinds.iter().find(|k| k.0 == kind) {
            Some(k) => Some(k.clone()),
            None => {
                let known = kinds.iter().map(|k| k.0.as_str()).chain(["scene"]);
                let m = format!("no file kind is named \"{kind}\"{}", nearest(kind, known));
                self.errors.push(diag(at, ptr, m));
                None
            }
        }
    }

    /// Applies the composition keys of a row: `parent` on an entity, `use` and `removed` on a
    /// part; reports the ones its table may not hold.
    fn attrs(&mut self, row: &Row, root: Entity, names: &BTreeMap<String, Entity>) {
        let t = row.table;
        let key = |k: &str| t.iter().find(|(key, _)| key.name == k);
        let fail = |r: &mut Reader, k: &str, m: String| {
            let (key, v) = key(k).unwrap();
            r.errors
                .push(diag(at_key(key.at, v.at), &child(&row.ptr, k), m));
        };
        match row.target {
            Target::Root(e) => {
                for k in ["name", "parent", "use", "removed"] {
                    if key(k).is_some() {
                        let m =
                            format!("`{k}` is a key of an [[entity]]; the kind table is the root");
                        fail(self, k, m);
                    }
                }
                if let Some((_, v)) = key("id") {
                    match v.as_str().map(luna_data::AssetId::parse) {
                        Some(Ok(id)) => {
                            self.w.insert(e, (AssetId { id: id.bits() },));
                        }
                        Some(Err(err)) => fail(self, "id", err.message),
                        None => fail(self, "id", format!("`id` is a string, not {}", show(v))),
                    }
                }
            }
            Target::New(e) => {
                for k in ["id", "use", "removed"] {
                    if key(k).is_some() {
                        let m = match k {
                            "id" => "`id` is the kind table's".to_string(),
                            _ => format!(
                                "`{k}` is a key of a part, an entry named by its path (`crate/lid`)"
                            ),
                        };
                        fail(self, k, m);
                    }
                }
                let mut parent = Some(root);
                if let Some((_, v)) = key("parent") {
                    let found = match v.as_str() {
                        None => Err(format!("`parent` is a name path, not {}", show(v))),
                        Some(p) => match names.get(p) {
                            None => Err(format!("no entity of this file is named `{p}`")),
                            Some(&to) if self.written.get(&to) > Some(&row.index) => Err(format!(
                                "parent = \"{p}\" names an entity written later; write the parent first"
                            )),
                            Some(&to) => Ok(to),
                        },
                    };
                    parent = found.map_err(|m| fail(self, "parent", m)).ok();
                }
                if let Some(p) = parent
                    && let Err(err) = self.w.attach(e, p, None)
                {
                    self.errors.push(diag(row.at, &row.ptr, err.to_string()));
                }
            }
            Target::Part(e) => {
                for k in ["id", "parent", "from", "removed"] {
                    if key(k).is_some() {
                        let m = match k {
                            "id" => "`id` is the kind table's".to_string(),
                            "removed" => "`removed` is true or left out".to_string(),
                            _ => format!(
                                "a part keeps its place in its instance; `{k}` is for entities of the file"
                            ),
                        };
                        fail(self, k, m);
                    }
                }
                if let Some((_, v)) = key("use") {
                    match self.asset(v, "use") {
                        Ok(r) => self.used.push((e, r)),
                        Err(m) => fail(self, "use", m),
                    }
                    if let Some((k, _)) =
                        t.iter().find(|(k, _)| !["name", "use"].contains(&&*k.name))
                    {
                        let m =
                            format!("an entry with `use` holds nothing else; `{}` goes", k.name);
                        fail(self, &k.name.clone(), m);
                    }
                }
            }
            Target::Remove(_) => {
                if key("removed").is_some_and(|(_, v)| v.value != Value::Bool(true)) {
                    fail(self, "removed", "`removed` is true or left out".into());
                }
                if let Some((k, _)) = t
                    .iter()
                    .find(|(k, _)| !["name", "removed"].contains(&&*k.name))
                {
                    let m = format!(
                        "an entry with `removed` holds nothing else; `{}` goes",
                        k.name
                    );
                    fail(self, &k.name.clone(), m);
                }
            }
        }
    }

    /// The place in `comps` of the component `name` resolves to.
    fn component(&mut self, name: &str) -> Result<usize, String> {
        if let Some(&i) = self.resolved.get(name) {
            return Ok(i);
        }
        let full = resolve_component(self.registry, &self.contracts, name)?;
        let i = match self.comps.iter().position(|(_, d)| d.name == full) {
            Some(i) => i,
            None => {
                let desc = match self.registry.component_id_by_name(full) {
                    Some(id) => self.registry.component_desc(id).unwrap().clone(),
                    None => self.contracts.descriptor(full, &mut self.w)?,
                };
                if desc.flags.contains(ComponentFlags::MANAGED) {
                    return Err(format!("`{full}` is managed by the engine and not written"));
                }
                let id = self
                    .w
                    .register_dynamic(desc.clone())
                    .map_err(|e| e.to_string())?;
                self.comps.push((id, desc));
                self.comps.len() - 1
            }
        };
        self.resolved.insert(name.to_string(), i);
        Ok(i)
    }

    /// Applies the components and blobs of a row to `e`: fields over the row `e` holds (a copied
    /// part's) or the default, blobs, and for a copied entity `without`.
    fn keys(&mut self, row: &Row, e: Entity, names: &BTreeMap<String, Entity>) {
        let mut rows: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
        let mut refs = Vec::new();
        let mut blobs = Vec::new();
        // Entity fields the keys set and components `without` takes, whose old references go.
        let mut replaced: Vec<(String, String)> = Vec::new();
        let mut dropped: Vec<String> = Vec::new();
        let registry = self.registry;
        let ids = |p: &str| crate::database::id_by_path(registry, p);
        let copied = self.copied.contains(&e);
        for (k, v) in row.table.iter() {
            let ptr = || child(&row.ptr, &k.name);
            let at = at_key(k.at, v.at);
            match k.name.as_str() {
                "without" => {
                    if !copied {
                        let m = "`without` takes components and blobs off an instance, a part or a variant's root, and this is none";
                        self.errors.push(diag(at, &ptr(), m));
                        continue;
                    }
                    let Value::Array(xs) = &v.value else {
                        let m = format!("`without` is an array of names, not {}", show(v));
                        self.errors.push(diag(v.at, &ptr(), m));
                        continue;
                    };
                    for (i, x) in xs.iter().enumerate() {
                        let found = match x.as_str() {
                            Some(n) => self.remove(e, n, &mut rows, &mut dropped),
                            None => Err(format!("`without` takes names, not {}", show(x))),
                        };
                        if let Err(m) = found {
                            self.errors.push(diag(x.at, &format!("{}/{i}", ptr()), m));
                        }
                    }
                }
                "when" => {
                    let m = "an entity takes no `when`: a save from the Registry could not write it back";
                    self.errors.push(diag(at, &ptr(), m));
                }
                "importer" | "preset" => {
                    let m = format!("`{}` is a key of an import description's [import]", k.name);
                    self.errors.push(diag(at, &ptr(), m));
                }
                k if STRUCTURAL_KEYS.contains(&k) => {}
                name if is_component(name) => {
                    let i = match self.component(name) {
                        Ok(i) => i,
                        Err(m) => {
                            self.errors.push(diag(at, &ptr(), m));
                            continue;
                        }
                    };
                    let Some(fields) = v.as_table() else {
                        let m = format!(
                            "`{name}` is a component: write it as a table, `{name} = {{ … }}`, not {}",
                            show(v)
                        );
                        self.errors.push(diag(v.at, &ptr(), m));
                        continue;
                    };
                    let (id, desc) = &self.comps[i];
                    let row = rows
                        .entry(i)
                        .or_insert_with(|| match self.w.get_raw(e, *id) {
                            // SAFETY: the row holds `desc.size` bytes of this component.
                            Some(p) => unsafe { std::slice::from_raw_parts(p, desc.size as usize) }
                                .to_vec(),
                            None => desc.default_bytes(),
                        });
                    for (fk, fv) in fields.iter() {
                        let fptr = || child(&ptr(), &fk.name);
                        let Some(f) = desc.fields.iter().find(|f| f.name == fk.name) else {
                            let fields = desc.fields.iter().map(|f| f.name.as_str());
                            let m = format!(
                                "{name} has no field \"{}\"{}",
                                fk.name,
                                nearest(&fk.name, fields)
                            );
                            self.errors.push(diag(at_key(fk.at, fv.at), &fptr(), m));
                            continue;
                        };
                        // A copied entity's old reference for this field goes.
                        if copied && f.kind == ScalarKind::Entity {
                            replaced.push((desc.name.clone(), f.name.clone()));
                        }
                        let mut targets = Targets {
                            names,
                            refs: &mut refs,
                            ids: &ids,
                        };
                        let read = read_field(&mut self.w, desc, f, fv, &fptr, row, &mut targets);
                        if let Err(d) = read {
                            self.errors.push(d);
                        }
                    }
                }
                _ => blobs.push((k, v)),
            }
        }
        // All at once: one move of the entity between tables.
        let rows: Vec<(ComponentId, &[u8])> = (rows.iter())
            .map(|(&i, bytes)| (self.comps[i].0, bytes.as_slice()))
            .collect();
        if !rows.is_empty()
            && let Err(err) = self.w.insert_raw(e, &rows)
        {
            self.errors.push(diag(row.at, &row.ptr, err.to_string()));
        }
        if !replaced.is_empty() || !dropped.is_empty() {
            let mut old = self.refs(e);
            old.retain(|r| {
                !dropped.contains(&r.component)
                    && !replaced
                        .iter()
                        .any(|(c, f)| *c == r.component && *f == r.field)
            });
            refs.splice(0..0, old);
            self.set_refs(e, refs);
        } else if !refs.is_empty() {
            let blob = self.w.register_blob(ASSET_REFS_BLOB);
            self.w.set_blob(e, blob, write_refs(&refs));
        }
        for (k, v) in blobs {
            if let Err(m) = self.blob(&k.name, v, e) {
                let ptr = child(&row.ptr, &k.name);
                self.errors.push(diag(at_key(k.at, v.at), &ptr, m));
            }
        }
    }

    /// Takes the component or blob `name` off `e`, which must hold it.
    fn remove(
        &mut self,
        e: Entity,
        name: &str,
        rows: &mut BTreeMap<usize, Vec<u8>>,
        dropped: &mut Vec<String>,
    ) -> Result<(), String> {
        let registry = self.registry;
        let component = resolve(name, "component", || {
            registry.components().map(|(_, d)| d.name.as_str())
        });
        let found = match component {
            Ok(full) => {
                let id = self.w.component_id_by_name(full);
                rows.retain(|&i, _| self.comps[i].1.name != full);
                dropped.push(full.to_string());
                id.is_some_and(|id| self.w.remove_raw(e, id))
            }
            Err(m) => {
                let all = || registry.blob_names().map(|(_, n)| n);
                let full = resolve(name, "blob", all).map_err(|_| m)?;
                let id = self.w.blob_id(full);
                id.is_some_and(|id| self.w.remove_blob(e, id))
            }
        };
        match found {
            true => Ok(()),
            false => Err(format!(
                "`without` names `{name}`, which the entity does not hold"
            )),
        }
    }

    fn blob(&mut self, name: &str, v: &Item, e: Entity) -> Result<(), String> {
        let (registry, codecs, contracts) = (self.registry, self.codecs, &self.contracts);
        let all = || {
            let codecs = codecs.keys().map(String::as_str);
            let loaded = registry.blob_names().map(|(_, n)| n).chain(codecs);
            loaded.chain(contracts.blobs())
        };
        let full = resolve(name, "blob", all)?.to_string();
        let bytes = match (self.codecs.get(&full), &v.value) {
            // The codec's module is not loaded: the value is left out.
            (None, _) if registry.blob_id(&full).is_none() && contracts.has_codec(&full) => {
                return Ok(());
            }
            // Bytes are bytes, with or without a codec.
            (_, Value::Table(t)) if t.len() == 1 && t.get("base64").is_some() => t
                .get("base64")
                .and_then(Item::as_str)
                .and_then(base64_decode)
                .ok_or_else(|| format!("blob `{full}`: `base64` holds no base64 text"))?,
            (Some(codec), _) => {
                let scratch = self.w.spawn_empty();
                let value = self.w.register_blob(VALUE_BLOB);
                self.w
                    .set_blob(scratch, value, luna_data::json::write(v).into_bytes());
                let decoded =
                    run_codec(codec, DECODE, &mut self.w, scratch, &full).and_then(|_| {
                        let id = self.w.register_blob(&full);
                        self.w
                            .blob(scratch, id)
                            .map(<[u8]>::to_vec)
                            .ok_or_else(|| format!("the codec of blob `{full}` wrote nothing"))
                    });
                self.w.despawn(scratch);
                decoded.map_err(|m| format!("{m}; the value was {}", show(v)))?
            }
            (None, Value::String(s)) => s.clone().into_bytes(),
            (None, _) => {
                return Err(format!(
                    "blob `{full}` has no codec to read {}; give a string, or {{ base64 = \"…\" }} for bytes",
                    show(v)
                ));
            }
        };
        let id = self.w.register_blob(&full);
        self.w.set_blob(e, id, bytes);
        Ok(())
    }
}

/// Where to report something about a key: the key's position, else its value's (keys built by
/// code have none).
fn at_key(key: Pos, value: Pos) -> Pos {
    if key == Pos::NONE { value } else { key }
}

/// What a name may be, for messages.
pub(crate) const NAME_RULE: &str =
    "a name is any text without `/`, `:` or `#` that does not start with `&` or `@`";

/// The asset reference `v` holds for key `key`: `@path#id`, `@path#id:part`, or a path-only
/// `@path` whose id `ids` gives.
pub(crate) fn asset_ref(
    v: &Item,
    key: &str,
    ids: &dyn Fn(&str) -> Option<u64>,
) -> Result<AssetRef, String> {
    let text = v
        .as_str()
        .ok_or_else(|| format!("`{key}` takes an asset, \"@path#id\", not {}", show(v)))?;
    match Reference::parse(text)? {
        Reference::Asset { path, id, part } => Ok(AssetRef {
            component: String::new(),
            field: String::new(),
            element: 0,
            id: asset_id(&path, id, ids)?,
            path,
            part: part.unwrap_or_default(),
        }),
        _ => Err(format!(
            "`{key}` takes an asset, \"@path#id\", not \"{text}\""
        )),
    }
}

/// The id a reference gives, or for a path-only one the id `ids` has for its path.
fn asset_id(
    path: &str,
    id: Option<luna_data::AssetId>,
    ids: &dyn Fn(&str) -> Option<u64>,
) -> Result<u64, String> {
    match id {
        Some(id) => Ok(id.bits()),
        None => ids(path).ok_or_else(|| format!("no asset of the project is at `{path}`")),
    }
}

/// What entity fields resolve against while a tree is read.
pub(crate) struct Targets<'a> {
    /// The file's entities by local name and name path.
    pub names: &'a BTreeMap<String, Entity>,
    /// The asset references read, kept by id.
    pub refs: &'a mut Vec<AssetRef>,
    /// The id of the asset at a path, for path-only references.
    pub ids: &'a dyn Fn(&str) -> Option<u64>,
}

/// Writes field `f` of a component row from `v`, whose JSON Pointer is `ptr`; symbols are
/// interned in `w`.
pub(crate) fn read_field(
    w: &mut Registry,
    desc: &ComponentDesc,
    f: &FieldDesc,
    v: &Item,
    ptr: &dyn Fn() -> String,
    row: &mut [u8],
    targets: &mut Targets,
) -> Result<(), Diagnostic> {
    let size = f.kind.size() as usize;
    let at = f.offset as usize;
    let row = &mut row[at..at + size * f.count as usize];
    // Messages are made only for errors: a file reads without formatting any.
    let field = || format!("{}.{}", short(&desc.name), f.name);
    let bad = |x: &Item, what: &str| format!("{} takes {what}, not {}", field(), show(x));
    if let Value::String(s) = &v.value
        && s.starts_with(|c: char| {
            c == '#' || c == '.' || c == '-' || c == '+' || c.is_ascii_digit()
        })
        && let Some(m) = spelled(f, &field(), s)
    {
        return Err(diag(v.at, &ptr(), m));
    }
    if let (Value::Array(xs), FieldHint::Flags(names)) = (&v.value, &f.hint) {
        for (k, x) in xs.iter().enumerate() {
            if let Value::String(s) = &x.value
                && !names.iter().any(|n| n.0 == *s)
            {
                let m = format!(
                    "{}: no flag is named \"{s}\"; the flags are {}",
                    field(),
                    declared(names)
                );
                return Err(diag(x.at, &format!("{}/{k}", ptr()), m));
            }
        }
    }
    let one = std::slice::from_ref(v);
    let (elements, many): (&[Item], bool) = match (&v.value, &f.hint) {
        (Value::Array(_), FieldHint::Flags(_)) if f.count == 1 => (one, false),
        (Value::Array(xs), _) if f.count > 1 => {
            if xs.len() != f.count as usize {
                let m = bad(v, &format!("{} elements", f.count));
                return Err(diag(v.at, &ptr(), m));
            }
            (xs, true)
        }
        _ if f.count > 1 => {
            let m = bad(v, &format!("an array of {} elements", f.count));
            return Err(diag(v.at, &ptr(), m));
        }
        _ => (one, false),
    };
    let xptr = |k: usize| match many {
        true => format!("{}/{k}", ptr()),
        false => ptr(),
    };
    for (k, x) in elements.iter().enumerate() {
        let out = &mut row[k * size..(k + 1) * size];
        if f.kind == ScalarKind::Entity {
            let target = entity_ref(x, desc, f, k as u32, targets)
                .map_err(|m| diag(x.at, &xptr(k), format!("{}: {m}", field())))?;
            out.copy_from_slice(&target.map_or(0, Entity::to_bits).to_ne_bytes());
            continue;
        }
        let s = scalar(w, f, x).map_err(|m| {
            let m = match m {
                Some(m) => format!("{}: {m}", field()),
                None => bad(x, kind_name(f)),
            };
            diag(x.at, &xptr(k), m)
        })?;
        store(f.kind, s, out).map_err(|m| diag(x.at, &xptr(k), format!("{}: {m}", field())))?;
    }
    Ok(())
}

/// The entity an entity field's element names: none for `""`, an entity of the file for
/// `&name`, and none for an asset, whose reference goes to `targets.refs`.
fn entity_ref(
    x: &Item,
    desc: &ComponentDesc,
    f: &FieldDesc,
    element: u32,
    targets: &mut Targets,
) -> Result<Option<Entity>, String> {
    let Some(s) = x.as_str() else {
        return Err(format!(
            "takes a reference, \"&name\", \"@path#id\" or \"\" for none, not {}",
            show(x)
        ));
    };
    // An entity of the file, found without parsing the reference.
    if let Some(e) = s.strip_prefix('&').and_then(|n| targets.names.get(n)) {
        return Ok(Some(*e));
    }
    match Reference::parse(s)? {
        Reference::None => Ok(None),
        Reference::Name(n) => targets
            .names
            .get(&n)
            .map(|e| Some(*e))
            .ok_or_else(|| format!("no entity of this file is named `{n}`")),
        Reference::Asset { path, id, part } => {
            let id = asset_id(&path, id, targets.ids)?;
            targets.refs.push(AssetRef {
                component: desc.name.clone(),
                field: f.name.clone(),
                element,
                id,
                path,
                part: part.unwrap_or_default(),
            });
            Ok(None)
        }
    }
}

/// Writes the fields `components` sets (`{ Component = { field = value } }`, components by full
/// or short name) over the rows `e` holds, or the defaults of components it lacks. Nothing is
/// written when a value is wrong; every wrong one is returned.
pub(crate) fn write_fields(
    registry: &mut Registry,
    e: Entity,
    components: &Table,
) -> Result<(), Vec<Diagnostic>> {
    let mut rows: BTreeMap<ComponentId, Vec<u8>> = BTreeMap::new();
    let mut errors = Vec::new();
    let names = BTreeMap::new();
    let mut refs = Vec::new();
    for (k, v) in components.iter() {
        let ptr = child("", &k.name);
        let all = || registry.components().map(|(_, d)| d.name.as_str());
        let full = match resolve(&k.name, "component", all) {
            Ok(full) => full.to_string(),
            Err(m) => {
                errors.push(diag(at_key(k.at, v.at), &ptr, m));
                continue;
            }
        };
        let id = registry.component_id_by_name(&full).unwrap();
        let desc = registry.component_desc(id).unwrap().clone();
        let Some(fields) = v.as_table() else {
            let m = format!("`{}` is a component: write it as a table", k.name);
            errors.push(diag(v.at, &ptr, m));
            continue;
        };
        let row = rows
            .entry(id)
            .or_insert_with(|| match registry.get_raw(e, id) {
                // SAFETY: the row holds `desc.size` bytes of this component.
                Some(p) => unsafe { std::slice::from_raw_parts(p, desc.size as usize) }.to_vec(),
                None => desc.default_bytes(),
            });
        for (fk, fv) in fields.iter() {
            let fptr = child(&ptr, &fk.name);
            let Some(f) = desc.fields.iter().find(|f| f.name == fk.name) else {
                let all = desc.fields.iter().map(|f| f.name.as_str());
                let m = format!(
                    "{} has no field \"{}\"{}",
                    k.name,
                    fk.name,
                    nearest(&fk.name, all)
                );
                errors.push(diag(at_key(fk.at, fv.at), &fptr, m));
                continue;
            };
            let mut targets = Targets {
                names: &names,
                refs: &mut refs,
                ids: &|_| None,
            };
            if let Err(d) = read_field(registry, &desc, f, fv, &|| fptr.clone(), row, &mut targets)
            {
                errors.push(d);
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    for (id, row) in rows {
        registry
            .insert_raw(e, &[(id, &row)])
            .map_err(|err| vec![diag(Pos::NONE, "", err.to_string())])?;
    }
    Ok(())
}

/// The message for a string that spells a value the field takes in another form: a number with
/// a unit, or a `#hex` colour.
fn spelled(f: &FieldDesc, field: &str, s: &str) -> Option<String> {
    let key = field.rsplit('.').next().unwrap_or(field);
    if let FieldHint::Color { linear } = f.hint
        && let Some(hex) = s.strip_prefix('#')
    {
        let bytes: Option<Vec<u8>> = (hex.len() == 6 || hex.len() == 8)
            .then(|| {
                (0..hex.len() / 2)
                    .map(|i| u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok())
                    .collect()
            })
            .flatten();
        let space = if linear { "a linear" } else { "an sRGB" };
        let channels = if f.count == 3 {
            "[r, g, b]"
        } else {
            "[r, g, b, a]"
        };
        let Some(mut bytes) = bytes else {
            return Some(format!("{field} is {space} colour {channels}, not \"{s}\""));
        };
        bytes.resize(4, 255);
        let xs: Vec<String> = (0..f.count as usize)
            .map(|k| channel(bytes[k], linear && k < 3).to_string())
            .collect();
        return Some(format!(
            "{field} is {space} colour {channels}: {s} is [{}]",
            xs.join(", ")
        ));
    }
    let (number, unit) = UNITS
        .iter()
        .filter(|u| s.ends_with(u.0))
        .max_by_key(|u| u.0.len())
        .and_then(|u| Some((s[..s.len() - u.0.len()].trim().parse::<f64>().ok()?, *u)))?;
    let to = match &f.hint {
        FieldHint::Unit(u) => UNITS.iter().find(|x| x.0 == u.name()),
        _ => None,
    };
    Some(match to {
        Some(to) if to.1 == unit.1 => {
            let x = number * unit.2 / to.2;
            let x = match f.kind {
                ScalarKind::F32 => (x as f32).to_string(),
                _ => x.to_string(),
            };
            format!("{field} is a number in {}: write {key} = {x}", to.0)
        }
        Some(to) => format!("{field} is a number in {}, and `{s}` is a {}", to.0, unit.1),
        None => format!("{field} is a number without a unit: write {key} = {number}"),
    })
}

/// Units a number may have been written with: name, dimension, and size in the dimension's
/// base unit.
const UNITS: [(&str, &str, f64); 17] = [
    ("mm", "length", 0.001),
    ("cm", "length", 0.01),
    ("m", "length", 1.0),
    ("km", "length", 1000.0),
    ("g", "mass", 0.001),
    ("kg", "mass", 1.0),
    ("ms", "time", 0.001),
    ("s", "time", 1.0),
    ("min", "time", 60.0),
    ("rad", "angle", 1.0),
    ("deg", "angle", std::f64::consts::PI / 180.0),
    ("turn", "angle", std::f64::consts::TAU),
    ("px", "screen length", 1.0),
    ("m/s", "velocity", 1.0),
    ("rad/s", "angular velocity", 1.0),
    ("deg/s", "angular velocity", std::f64::consts::PI / 180.0),
    ("%", "ratio", 0.01),
];

/// One scalar of field `f` from `v`; `Err(None)` for a value of the wrong form.
fn scalar(w: &mut Registry, f: &FieldDesc, v: &Item) -> Result<Scalar, Option<String>> {
    use ScalarKind::*;
    Ok(match (&v.value, &f.hint) {
        (Value::Bool(b), _) if f.kind == Bool => Scalar::Int(*b as i64),
        (Value::Int(i), _) if f.kind == F32 => Scalar::F32(*i as f32),
        (Value::Int(i), _) if f.kind == F64 => Scalar::F64(*i as f64),
        (Value::Int(i), _) if f.kind != Bool => Scalar::Int(*i),
        (Value::Float(x), _) if f.kind == F32 => Scalar::F32(nearest_f32(x)),
        (Value::Float(x), _) if f.kind == F64 => Scalar::F64(x.value),
        // JSON spells the numbers it has not.
        (Value::String(s), _) if matches!(&**s, "inf" | "-inf" | "nan") && f.kind == F32 => {
            Scalar::F32(s.parse().unwrap())
        }
        (Value::String(s), _) if matches!(&**s, "inf" | "-inf" | "nan") && f.kind == F64 => {
            Scalar::F64(s.parse().unwrap())
        }
        (Value::String(s), FieldHint::Values(names)) => {
            let n = names.iter().find(|n| n.0 == *s).ok_or_else(|| {
                Some(format!(
                    "no value is named \"{s}\"; the values are {}",
                    declared(names)
                ))
            })?;
            Scalar::Int(n.1 as i64)
        }
        (Value::Array(xs), FieldHint::Flags(names)) => {
            let mut bits = 0u64;
            for x in xs {
                bits |=
                    match &x.value {
                        Value::Int(i) => *i as u64,
                        Value::String(s) => names
                            .iter()
                            .find(|n| n.0 == *s)
                            .map(|n| n.1)
                            .ok_or_else(|| {
                                Some(format!(
                                    "no flag is named \"{s}\"; the flags are {}",
                                    declared(names)
                                ))
                            })?,
                        _ => return Err(None),
                    };
            }
            Scalar::Int(bits as i64)
        }
        (Value::String(s), FieldHint::Symbol) => Scalar::Int(w.intern(s).0 as i64),
        _ => return Err(None),
    })
}

/// The nearest f32 of a float's text as written, not of the f64 the text rounds to. The two
/// differ only when that f64 lies exactly halfway between two f32s, so only then is the text
/// parsed again.
fn nearest_f32(x: &Float) -> f32 {
    let y = x.value as f32;
    let other = if (y as f64) < x.value {
        y.next_up()
    } else {
        y.next_down()
    };
    if (y as f64 + other as f64) / 2.0 != x.value {
        return y;
    }
    (x.text.as_deref())
        .and_then(|t| t.parse().ok())
        .unwrap_or(y)
}

/// The names of an enum or a flag set, for messages.
fn declared(names: &[(String, u64)]) -> String {
    let names: Vec<&str> = names.iter().map(|n| n.0.as_str()).collect();
    names.join(", ")
}

/// What a field's scalar kind takes, for messages.
fn kind_name(f: &FieldDesc) -> &'static str {
    match (&f.kind, &f.hint) {
        (_, FieldHint::Values(_)) => "a value name or an integer",
        (_, FieldHint::Flags(_)) => "an array of flag names",
        (_, FieldHint::Symbol) => "a string",
        (ScalarKind::Bool, _) => "`true` or `false`",
        (ScalarKind::F32 | ScalarKind::F64, _) => "a number",
        _ => "an integer",
    }
}

enum Scalar {
    Int(i64),
    F32(f32),
    F64(f64),
}

/// Stores `s` as one scalar of `kind` in `out`.
fn store(kind: ScalarKind, s: Scalar, out: &mut [u8]) -> Result<(), String> {
    use ScalarKind::*;
    let range = |i: i64| format!("{i} does not fit {kind:?}");
    match (kind, s) {
        (F32, Scalar::F32(x)) => out.copy_from_slice(&x.to_ne_bytes()),
        (F32, Scalar::F64(x)) => out.copy_from_slice(&(x as f32).to_ne_bytes()),
        (F64, Scalar::F32(x)) => out.copy_from_slice(&(x as f64).to_ne_bytes()),
        (F64, Scalar::F64(x)) => out.copy_from_slice(&x.to_ne_bytes()),
        (F32 | F64, Scalar::Int(i)) => return store(kind, Scalar::F64(i as f64), out),
        (_, Scalar::Int(i)) => match kind {
            U8 => out.copy_from_slice(&u8::try_from(i).map_err(|_| range(i))?.to_ne_bytes()),
            U16 => out.copy_from_slice(&u16::try_from(i).map_err(|_| range(i))?.to_ne_bytes()),
            U32 => out.copy_from_slice(&u32::try_from(i).map_err(|_| range(i))?.to_ne_bytes()),
            U64 | I64 => out.copy_from_slice(&i.to_ne_bytes()),
            I8 => out.copy_from_slice(&i8::try_from(i).map_err(|_| range(i))?.to_ne_bytes()),
            I16 => out.copy_from_slice(&i16::try_from(i).map_err(|_| range(i))?.to_ne_bytes()),
            I32 => out.copy_from_slice(&i32::try_from(i).map_err(|_| range(i))?.to_ne_bytes()),
            Bool => out[0] = (i != 0) as u8,
            F32 | F64 | Entity => unreachable!(),
        },
        (_, _) => return Err(format!("{kind:?} takes an integer")),
    }
    Ok(())
}

/// The value a `#hex` channel byte reads as: sRGB-decoded to linear, or `n / 255`.
pub(crate) fn channel(n: u8, linear: bool) -> f32 {
    let c = n as f64 / 255.0;
    if !linear {
        return c as f32;
    }
    (if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }) as f32
}

/// An f64 field's value: its shortest text rides along, so a file-wide f32 width does not cut
/// it.
fn float64(x: f64) -> Value {
    let s = format!("{x:?}");
    let text = match s.as_str() {
        "NaN" => "nan".into(),
        "-0.0" => s,
        _ => s
            .strip_suffix(".0")
            .map_or_else(|| s.clone(), str::to_string),
    };
    Value::Float(Float {
        value: x,
        text: Some(text.into()),
    })
}

fn string(s: impl Into<String>) -> Item {
    Item::new(Value::String(s.into()))
}

/// `file`, an entity file of kind `kind`, in the order new text is written in: the kind table
/// first, other tables by name, then the entries; in the kind table and each entry the
/// structural keys, then components and blobs by full name; a component's fields in descriptor
/// order. Keys that name nothing the Registry holds go after, in their order.
pub(crate) fn canonical(registry: &Registry, kind: &str, file: &mut Table) {
    let rank = |k: &str| match k {
        k if k == kind => 0,
        "entity" => 2,
        _ => 1,
    };
    sort(file, |k| (rank(k), k.to_string()));
    each(file, |_, v| match &mut v.value {
        Value::Table(t) => entity_order(registry, t),
        Value::Array(entries) => {
            for e in entries {
                if let Value::Table(t) = &mut e.value {
                    entity_order(registry, t);
                }
            }
        }
        _ => {}
    });
}

fn entity_order(registry: &Registry, t: &mut Table) {
    let full = |k: &str| {
        let all = || registry.components().map(|(_, d)| d.name.as_str());
        resolve(k, "component", all).ok().map(String::from)
    };
    let blob = |k: &str| {
        let all = || registry.blob_names().map(|(_, n)| n);
        resolve(k, "blob", all).ok().map(String::from)
    };
    sort(t, |k| match STRUCTURAL_KEYS.iter().position(|s| *s == k) {
        Some(i) => (0, format!("{i:02}")),
        None if is_component(k) => (1, full(k).unwrap_or_else(|| format!("~{k}"))),
        None => (2, blob(k).unwrap_or_else(|| format!("~{k}"))),
    });
    each(t, |k, v| {
        let (Some(name), Value::Table(fields)) = (full(k), &mut v.value) else {
            return;
        };
        let id = registry.component_id_by_name(&name).unwrap();
        let desc = registry.component_desc(id).unwrap();
        let at = |f: &str| {
            desc.fields
                .iter()
                .position(|d| d.name == f)
                .unwrap_or(usize::MAX)
        };
        sort(fields, at);
    });
}

/// `t` with its keys in the order of `by`, stable among equal ones.
fn sort<K: Ord>(t: &mut Table, by: impl Fn(&str) -> K) {
    let mut pairs: Vec<(String, Item)> =
        t.iter().map(|(k, v)| (k.name.clone(), v.clone())).collect();
    pairs.sort_by_key(|(k, _)| by(k));
    *t = Table::new();
    for (k, v) in pairs {
        t.insert(k, v);
    }
}

/// Calls `f` on each key of `t` and its value.
fn each(t: &mut Table, mut f: impl FnMut(&str, &mut Item)) {
    let keys: Vec<String> = t.iter().map(|(k, _)| k.name.clone()).collect();
    for k in keys {
        f(&k, t.get_mut(&k).unwrap());
    }
}

/// Visits entity fields and structural asset references, with their paths in the file.
pub(crate) fn edit_asset_fields(
    registry: &Registry,
    kind: &str,
    file: &mut Table,
    mut edit: impl FnMut(&[String], &mut Item),
) {
    let contracts = Contracts::of(registry);
    let mut scratch = None;
    let mut reference_fields = BTreeMap::<String, Vec<String>>::new();
    let mut row = |path: &[String], table: &mut Table, structural: &[&str]| {
        let mut at = path.to_vec();
        for &key in structural {
            if let Some(item) = table.get_mut(key) {
                at.push(key.to_string());
                edit(&at, item);
                at.pop();
            }
        }
        each(table, |name, item| {
            let Value::Table(fields) = &mut item.value else {
                return;
            };
            if !is_component(name) {
                return;
            }
            let refs = reference_fields.entry(name.to_string()).or_insert_with(|| {
                let Ok(full) = resolve_component(registry, &contracts, name) else {
                    return Vec::new();
                };
                let fields = |desc: &ComponentDesc| {
                    desc.fields
                        .iter()
                        .filter(|f| f.kind == ScalarKind::Entity)
                        .map(|f| f.name.clone())
                        .collect()
                };
                if let Some(desc) = registry
                    .component_id_by_name(full)
                    .and_then(|id| registry.component_desc(id))
                {
                    fields(desc)
                } else {
                    contracts
                        .descriptor(full, scratch.get_or_insert_with(Registry::new))
                        .map_or_else(|_| Vec::new(), |desc| fields(&desc))
                }
            });
            at.push(name.to_string());
            for field in refs {
                if let Some(item) = fields.get_mut(field) {
                    at.push(field.clone());
                    edit(&at, item);
                    at.pop();
                }
            }
            at.pop();
        });
    };
    fn settings(
        table: &mut Table,
        path: &mut Vec<String>,
        structural: &[&str],
        row: &mut impl FnMut(&[String], &mut Table, &[&str]),
    ) {
        row(path, table, structural);
        if let Some(Item {
            value: Value::Table(when),
            ..
        }) = table.get_mut("when")
        {
            path.push("when".into());
            each(when, |tag, value| {
                if let Value::Table(table) = &mut value.value {
                    path.push(tag.to_string());
                    settings(table, path, structural, row);
                    path.pop();
                }
            });
            path.pop();
        }
    }
    if let Some(Item {
        value: Value::Table(root),
        ..
    }) = file.get_mut(kind)
    {
        let mut path = vec![kind.to_string()];
        match kind {
            "import" => settings(root, &mut path, &["preset"], &mut row),
            "preset" => settings(root, &mut path, &[], &mut row),
            _ => row(&path, root, &["from"]),
        }
    }
    if let Some(Item {
        value: Value::Array(entries),
        ..
    }) = file.get_mut("entity")
    {
        for (i, entry) in entries.iter_mut().enumerate() {
            if let Value::Table(table) = &mut entry.value {
                row(&["entity".into(), i.to_string()], table, &["from", "use"]);
            }
        }
    }
}

/// The entity file of the tree of `root` as the model, in the canonical order: the kind table
/// first (its kind the data kind whose component the root holds, else `scene`, with the root's
/// [`AssetId`] as `id`), then the other entities in pre-order as `entity` with their [`Name`]s
/// or generated unique names (`camera_1`, `entity_1`); components by full name and fields in
/// descriptor order, short names where unique, fields at their default left out; outputs,
/// transient and managed components, `Name`, `AssetId`, `Asset`, `PrefabInstance`, `Prefab`
/// below the root and an import's payload record left out; references outside the tree as
/// `@path#id`; blobs through their codec in `codecs`, else as strings or `{ base64 = "…" }`.
///
/// An entity whose [`PrefabInstance`] points at an asset or a part of one is written as an
/// instance: `from` and what differs from the asset. Its parts are matched with the asset's
/// entities by `Name` path; a part that differs gets an entry named by its path, a missing one
/// an entry with `removed = true` after the instance, a component or blob the asset's entity
/// holds and the part does not goes in `without`, and an entity without a counterpart is
/// written as an entity of the file with `parent`. The root as an instance makes the file a
/// variant.
pub fn write_scene(registry: &Registry, root: Entity, codecs: &Codecs) -> Result<Table, String> {
    write_scene_inner(
        registry,
        root,
        codecs,
        #[cfg(not(target_arch = "wasm32"))]
        &mut BTreeMap::new(),
    )
}

#[cfg(not(target_arch = "wasm32"))]
type SceneFields<'a> = BTreeMap<(Entity, &'a str, &'a str), Option<FieldEdit>>;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct FieldEdit {
    pub entity_name: String,
    pub component_key: String,
    pub component_name: String,
    pub field: String,
    pub value: Item,
    pub implicit: bool,
}

/// The model values of the selected fields, using the same names and references as a full save.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn write_scene_fields(
    registry: &Registry,
    root: Entity,
    fields: &[(Entity, &str, &str)],
) -> Result<Vec<FieldEdit>, String> {
    let mut selected: SceneFields<'_> = fields.iter().map(|&field| (field, None)).collect();
    if selected.len() != fields.len() {
        return Err("each field may appear only once".into());
    }
    write_scene_inner(registry, root, &Codecs::new(), &mut selected)?;
    fields
        .iter()
        .map(|key @ (entity, component, field)| {
            selected.remove(key).flatten().ok_or_else(|| {
                format!("{entity:?} has no savable field {component}.{field} in the tree")
            })
        })
        .collect()
}

fn write_scene_inner(
    registry: &Registry,
    root: Entity,
    codecs: &Codecs,
    #[cfg(not(target_arch = "wasm32"))] selected: &mut SceneFields<'_>,
) -> Result<Table, String> {
    #[cfg(not(target_arch = "wasm32"))]
    let fields_only = !selected.is_empty();
    let scene = save(registry, root).map_err(|e| e.to_string())?;
    let originals: Vec<Entity> = std::iter::once(root)
        .chain(registry.descendants(root))
        .collect();
    let mut w = Registry::new();
    let loaded: Vec<Entity> = w
        .load_remapped(&scene)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|p| p.1)
        .collect();
    let root = root_of(&w, &loaded).map_err(|e| e.to_string())?;
    let tree: Vec<Entity> = std::iter::once(root).chain(w.descendants(root)).collect();
    let asset_refs = w.blob_id(ASSET_REFS_BLOB);
    let refs_of = |w: &Registry, e: Entity| -> Result<Vec<AssetRef>, String> {
        match asset_refs.and_then(|b| w.blob(e, b)) {
            Some(bytes) => read_refs(bytes).ok_or_else(|| "bad asset references".into()),
            None => Ok(Vec::new()),
        }
    };

    // Instances: each copies its asset into `w`, and its entities are matched with the copy's.
    let mut base: BTreeMap<Entity, Entity> = BTreeMap::new();
    let mut counterpart: BTreeMap<Entity, Entity> = BTreeMap::new();
    // Each part's instance root and path below it.
    let mut parts: BTreeMap<Entity, (Entity, String)> = BTreeMap::new();
    // Per instance: its root, where it was copied from, and the paths of its missing parts.
    let mut instances: Vec<(usize, AssetRef, Vec<String>)> = Vec::new();
    for (i, &e) in tree.iter().enumerate() {
        if base.contains_key(&e) {
            continue;
        }
        let prefab = registry
            .get::<PrefabInstance>(originals[i])
            .and_then(|p| p.prefab);
        let from = refs_of(&w, e)?
            .into_iter()
            .find(|r| r.component == PrefabInstance::NAME && r.field == "prefab");
        let (Some(prefab), Some(from)) = (prefab.filter(|&p| registry.contains(p)), from) else {
            continue;
        };
        let bytes = save(registry, prefab).map_err(|e| e.to_string())?;
        let copies: Vec<Entity> = w
            .load_remapped(&bytes)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|p| p.1)
            .collect();
        let copy = root_of(&w, &copies).map_err(|e| e.to_string())?;
        base.insert(e, copy);
        counterpart.insert(copy, e);
        let mut paths = BTreeMap::from([(copy, String::new())]);
        let mut missing = Vec::new();
        for c in w.descendants(copy) {
            let (Some(parent), Some(n)) = (w.parent(c), name_of(&w, c)) else {
                continue;
            };
            let Some(path) = paths.get(&parent) else {
                continue;
            };
            let path = match path.as_str() {
                "" => n.to_string(),
                p => format!("{p}/{n}"),
            };
            let found = counterpart
                .get(&parent)
                .and_then(|&p| w.children(p).find(|&x| name_of(&w, x) == Some(n)));
            match found {
                Some(x) => {
                    base.insert(x, c);
                    counterpart.insert(c, x);
                    parts.insert(x, (e, path.clone()));
                    paths.insert(c, path);
                }
                None => missing.push(path),
            }
        }
        instances.push((i, from, missing));
    }

    // Short names must be unique among the contract files' names too.
    let contracts = Contracts::of(registry);
    let components = registry.components().map(|(_, d)| d.name.as_str());
    let components = Names::new(components.chain(contracts.components()).map(String::from));
    let blob_names = registry
        .blob_names()
        .map(|(_, n)| n)
        .chain(contracts.blobs());
    let blob_names = Names::new(blob_names.map(String::from));
    let left_out = [
        w.component_id::<Name>(),
        w.component_id::<AssetId>(),
        w.component_id::<crate::Asset>(),
        w.component_id::<PrefabInstance>(),
    ];
    let prefab = w.component_id::<luna_ecs::Prefab>();
    let mut written: Vec<(ComponentId, ComponentDesc)> = w
        .components()
        .filter(|(id, d)| {
            !left_out.contains(&Some(*id))
                && !d.flags.contains(ComponentFlags::OUTPUT)
                && !d.flags.contains(ComponentFlags::TRANSIENT)
                && !d.flags.contains(ComponentFlags::MANAGED)
        })
        .map(|(id, d)| (id, d.clone()))
        .collect();
    written.sort_by(|a, b| a.1.name.cmp(&b.1.name));
    let w = &w;
    // `Prefab` is written on the root alone, unless the root is an instance: copies drop it.
    let holds = |e: Entity, id: ComponentId, compared: bool| {
        w.has(e, id) && ((e == root && !compared) || Some(id) != prefab)
    };

    // Local names: kept where they are unique names, generated for the rest; a part's is its
    // instance's name and its path, and an asset's entity is named as its counterpart.
    let mut local: BTreeMap<Entity, String> = BTreeMap::from([(root, "root".to_string())]);
    let mut taken: BTreeSet<String> = BTreeSet::from(["root".to_string()]);
    let name_of = |e: Entity| {
        w.get::<Name>(e)
            .and_then(|n| w.symbol_name(Symbol(n.name)))
            .filter(|n| is_name(n))
    };
    let own = || tree[1..].iter().filter(|e| !parts.contains_key(e));
    for &e in own() {
        if let Some(n) = name_of(e).filter(|n| !taken.contains(*n)) {
            taken.insert(n.to_string());
            local.insert(e, n.to_string());
        }
    }
    for &e in own() {
        if local.contains_key(&e) {
            continue;
        }
        let base = name_of(e).map_or_else(
            || {
                let first = written.iter().find(|(id, _)| holds(e, *id, false));
                first.map_or("entity".into(), |(_, d)| short(&d.name).to_lowercase())
            },
            str::to_string,
        );
        let n = (1..)
            .map(|k| format!("{base}_{k}"))
            .find(|n| !taken.contains(n))
            .unwrap();
        taken.insert(n.clone());
        local.insert(e, n);
    }
    for &e in &tree {
        if let Some((inst, path)) = parts.get(&e) {
            local.insert(e, format!("{}/{path}", local[inst]));
        }
    }
    for (&c, e) in &counterpart {
        local.insert(c, local[e].clone());
    }

    let kinds = kinds(registry);
    let kind = kinds
        .iter()
        .find(|(_, c)| {
            w.component_id_by_name(c)
                .is_some_and(|id| w.get_raw(root, id).is_some())
        })
        .map_or("scene", |k| k.0.as_str());
    // Removed parts follow the last entity of their instance's subtree, inner instances first.
    let mut closing: BTreeMap<usize, Vec<Item>> = BTreeMap::new();
    for (i, _, missing) in &instances {
        let e = tree[*i];
        let last = i + w.descendants(e).count();
        let removals = missing.iter().map(|path| {
            let mut t = Table::new();
            t.insert("name", string(format!("{}/{path}", local[&e])));
            t.insert("removed", Item::new(Value::Bool(true)));
            Item::new(Value::Table(t))
        });
        closing.entry(last).or_default().splice(0..0, removals);
    }
    // Codecs run in a Registry of their own.
    let mut cw = Registry::new();
    let scratch = cw.spawn_empty();
    let mut blob_value = |full: &str, bytes: Vec<u8>| -> Result<Item, String> {
        let Some(codec) = codecs.get(full) else {
            return Ok(match String::from_utf8(bytes) {
                Ok(s) if s.chars().all(|c| !c.is_control() || c == '\n' || c == '\t') => string(s),
                Ok(s) => base64_item(s.as_bytes()),
                Err(e) => base64_item(e.as_bytes()),
            });
        };
        let id = cw.register_blob(full);
        cw.set_blob(scratch, id, bytes.clone());
        let value = cw.register_blob(VALUE_BLOB);
        cw.remove_blob(scratch, value);
        run_codec(codec, ENCODE, &mut cw, scratch, full)?;
        // A codec writes no value for bytes it has no form for.
        let Some(text) = cw.blob(scratch, value) else {
            return Ok(base64_item(&bytes));
        };
        let text = std::str::from_utf8(text)
            .map_err(|_| format!("the codec of blob `{full}` wrote no text"))?;
        luna_data::json::parse(text).map_err(|e| {
            let e: Vec<String> = e.iter().map(ToString::to_string).collect();
            format!(
                "the codec of blob `{full}` wrote `{text}`, which is no JSON: {}",
                e.join("; ")
            )
        })
    };
    // An import's record of its payload is the session's bookkeeping, not the file's.
    let payload = w.blob_id(crate::residency::PAYLOAD_BLOB);
    let blobs = |e: Entity| -> BTreeMap<String, Vec<u8>> {
        w.blobs_of(e)
            .filter(|(id, _)| Some(*id) != asset_refs && Some(*id) != payload)
            .map(|(id, b)| (w.blob_name(id).unwrap().to_string(), b.to_vec()))
            .collect()
    };

    let mut kind_table = Table::new();
    let mut entries = Vec::new();
    for (i, &e) in tree.iter().enumerate() {
        #[cfg(not(target_arch = "wasm32"))]
        if fields_only
            && !selected
                .keys()
                .any(|(entity, _, _)| *entity == originals[i])
        {
            continue;
        }
        let b = base.get(&e).copied();
        let part = parts.contains_key(&e);
        let mut t = Table::new();
        if e != root {
            t.insert("name", string(local[&e].clone()));
        } else if let Some(id) = w.get::<AssetId>(e) {
            t.insert("id", string(id.to_string()));
        }
        if let Some(p) = w.parent(e).filter(|&p| p != root && !part) {
            t.insert("parent", string(local[&p].clone()));
        }
        if let Some((_, from, _)) = instances.iter().find(|x| x.0 == i) {
            t.insert("from", string(asset_text(from)));
        }
        let mut without = Vec::new();
        let mut keys = Vec::new();
        let refs = refs_of(w, e)?;
        let base_refs = match b {
            Some(b) => refs_of(w, b)?,
            None => Vec::new(),
        };
        for (id, desc) in &written {
            #[cfg(not(target_arch = "wasm32"))]
            if fields_only
                && !selected
                    .keys()
                    .any(|(entity, name, _)| *entity == originals[i] && *name == desc.name)
            {
                continue;
            }
            let theirs = b.filter(|&b| holds(b, *id, true));
            if !holds(e, *id, b.is_some()) {
                if theirs.is_some() {
                    without.push(string(components.display(&desc.name)));
                }
                continue;
            }
            let row = |e: Entity| {
                // SAFETY: the row holds `desc.size` bytes of this component.
                unsafe {
                    std::slice::from_raw_parts(w.get_raw(e, *id).unwrap(), desc.size as usize)
                }
            };
            let default = desc.default_bytes();
            let mut fields = Table::new();
            for f in &desc.fields {
                #[cfg(not(target_arch = "wasm32"))]
                let edit = selected
                    .iter_mut()
                    .find(|((entity, component, field), _)| {
                        *entity == originals[i] && *component == desc.name && *field == f.name
                    })
                    .map(|(_, edit)| edit);
                #[cfg(not(target_arch = "wasm32"))]
                if fields_only && edit.is_none() {
                    continue;
                }
                let span = f.offset as usize..(f.offset + f.kind.size() * f.count) as usize;
                let on = |refs: &'_ [AssetRef]| -> Vec<AssetRef> {
                    let mine = refs
                        .iter()
                        .filter(|r| r.component == desc.name && r.field == f.name);
                    mine.cloned().collect()
                };
                let mine = on(&refs);
                let v = || field_value(w, f, &row(e)[span.clone()], &local, &mine);
                let same = match theirs {
                    Some(t) if f.kind != ScalarKind::Entity => {
                        row(e)[span.clone()] == row(t)[span.clone()]
                    }
                    Some(t) => {
                        v() == field_value(w, f, &row(t)[span.clone()], &local, &on(&base_refs))
                    }
                    None => row(e)[span.clone()] == default[span.clone()] && mine.is_empty(),
                };
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(edit) = edit {
                    *edit = Some(FieldEdit {
                        entity_name: local[&e].clone(),
                        component_key: components.display(&desc.name).to_string(),
                        component_name: desc.name.clone(),
                        field: f.name.clone(),
                        value: v(),
                        implicit: same,
                    });
                    continue;
                }
                if !same {
                    fields.insert(f.name.clone(), v());
                }
            }
            if !fields.is_empty() || theirs.is_none() {
                keys.push((components.display(&desc.name).to_string(), fields));
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if fields_only {
            continue;
        }
        let mut blob_keys = Vec::new();
        let mine = blobs(e);
        let theirs = b.map(blobs).unwrap_or_default();
        let all: BTreeSet<&String> = mine.keys().chain(theirs.keys()).collect();
        for full in all {
            let key = blob_names.display(full);
            match (mine.get(full), theirs.get(full)) {
                (Some(a), Some(t)) if a == t => {}
                (Some(a), _) => blob_keys.push((key.to_string(), blob_value(full, a.clone())?)),
                (None, _) => without.push(string(key)),
            }
        }
        if !without.is_empty() {
            t.insert("without", Item::new(Value::Array(without)));
        }
        for (k, fields) in keys {
            t.insert(k, Item::new(Value::Table(fields)));
        }
        for (k, v) in blob_keys {
            t.insert(k, v);
        }
        if e == root {
            kind_table = t;
        } else if !(part && t.len() == 1) {
            entries.push(Item::new(Value::Table(t)));
        }
        entries.extend(closing.remove(&i).unwrap_or_default());
    }
    let mut file = Table::new();
    file.insert(kind, Item::new(Value::Table(kind_table)));
    if !entries.is_empty() {
        file.insert("entity", Item::new(Value::Array(entries)));
    }
    Ok(file)
}

/// `@path#id` or `@path#id:part`.
pub(crate) fn asset_text(r: &AssetRef) -> String {
    let mut s = format!("@{}#{}", r.path, AssetId { id: r.id });
    if !r.part.is_empty() {
        s.push(':');
        s.push_str(&r.part);
    }
    s
}

/// The model value of a field's bytes.
pub(crate) fn field_value(
    w: &Registry,
    f: &FieldDesc,
    bytes: &[u8],
    local: &BTreeMap<Entity, String>,
    refs: &[AssetRef],
) -> Item {
    let size = f.kind.size() as usize;
    let scalar = |k: usize| &bytes[k * size..(k + 1) * size];
    let element = |k: usize| -> Value {
        let b = scalar(k);
        use ScalarKind::*;
        let int = match f.kind {
            U8 => b[0] as i64,
            U16 => u16::from_ne_bytes(b.try_into().unwrap()) as i64,
            U32 => u32::from_ne_bytes(b.try_into().unwrap()) as i64,
            U64 | I64 => i64::from_ne_bytes(b.try_into().unwrap()),
            I8 => b[0] as i8 as i64,
            I16 => i16::from_ne_bytes(b.try_into().unwrap()) as i64,
            I32 => i32::from_ne_bytes(b.try_into().unwrap()) as i64,
            Bool => return Value::Bool(b[0] != 0),
            F32 => {
                let x = f32::from_ne_bytes(b.try_into().unwrap());
                // The f64 of its shortest text, so JSON shows 0.2 and not 0.20000000298023224.
                return Value::Float(Float::new(x.to_string().parse().unwrap()));
            }
            F64 => return float64(f64::from_ne_bytes(b.try_into().unwrap())),
            Entity => {
                if let Some(r) = refs.iter().find(|r| r.element == k as u32) {
                    return Value::String(asset_text(r));
                }
                let target = luna_ecs::Entity::from_bits(u64::from_ne_bytes(b.try_into().unwrap()));
                return Value::String(
                    target
                        .and_then(|t| local.get(&t))
                        .map_or(String::new(), |n| format!("&{n}")),
                );
            }
        };
        match &f.hint {
            FieldHint::Values(names) => names
                .iter()
                .find(|n| n.1 as i64 == int)
                .map_or(Value::Int(int), |n| Value::String(n.0.clone())),
            FieldHint::Flags(names) => {
                let mut left = int as u64;
                let mut out = Vec::new();
                for (n, bit) in names {
                    if left & bit != 0 {
                        out.push(string(n.clone()));
                        left &= !bit;
                    }
                }
                if left != 0 {
                    out.push(Item::new(Value::Int(left as i64)));
                }
                Value::Array(out)
            }
            FieldHint::Symbol => match w.symbol_name(Symbol(int as u32)) {
                Some(n) => Value::String(n.into()),
                None => Value::Int(int),
            },
            _ => Value::Int(int),
        }
    };
    match f.count {
        1 => Item::new(element(0)),
        n => Item::new(Value::Array(
            (0..n as usize).map(|k| Item::new(element(k))).collect(),
        )),
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Bytes without a codec that are no text: `{ base64 = "…" }`.
pub(crate) fn base64_item(bytes: &[u8]) -> Item {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk.iter().enumerate()).fold(0u32, |n, (k, &b)| n | (b as u32) << (16 - 8 * k));
        for k in 0..4 {
            out.push(match k <= chunk.len() {
                true => B64[(n >> (18 - 6 * k)) as usize & 63] as char,
                false => '=',
            });
        }
    }
    let mut t = Table::new();
    t.insert("base64", string(out));
    Item::new(Value::Table(t))
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let b = text.as_bytes();
    if !b.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(b.len() / 4 * 3);
    for (q, chunk) in b.chunks(4).enumerate() {
        let last = q == b.len() / 4 - 1;
        let pad = chunk.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return None;
        }
        let mut n = 0u32;
        for (k, &c) in chunk[..4 - pad].iter().enumerate() {
            let v = B64.iter().position(|&x| x == c)? as u32;
            n |= v << (18 - 6 * k);
        }
        out.extend_from_slice(&n.to_be_bytes()[1..4 - pad]);
    }
    Some(out)
}

//! Scene files: an entity tree as `.luna` text. The header section is the root (local name
//! `root`), `[entity name parent=…]` sections are the rest, and lines set component fields and
//! blobs, checked against the component descriptors of a Registry.

use std::collections::{BTreeMap, BTreeSet};

use luna_ecs::{
    Component, ComponentDesc, ComponentFlags, ComponentId, Entity, FieldDesc, FieldHint, Registry,
    ScalarKind, Symbol,
};
use luna_format::{Document, Error, Line, Op, Section, Span, Value};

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

/// The name prefix of the section that replaces a part of an import with another file:
/// `[entity root/<part> use=@path#id]`. The reader takes it back in `import::used`.
pub(crate) const PART_SECTION_ROOT: &str = "root/";

/// The section that replaces part `part` of an import with the asset `to`, as the format writes
/// it: `[entity root/<part> use=@path#id]`.
pub(crate) fn part_use_section(part: &str, to: luna_format::Value) -> String {
    let doc = luna_format::Document {
        sections: vec![luna_format::Section {
            kind: "entity".into(),
            name: Some(format!("{PART_SECTION_ROOT}{part}")),
            attrs: vec![("use".into(), to)],
            ..Default::default()
        }],
    };
    luna_format::write(&doc)
}

/// The asset `v` references, for attribute `key`; component and field are left empty.
pub(crate) fn asset_ref(v: &Value, key: &str) -> Result<AssetRef, String> {
    match v {
        Value::Asset {
            path,
            id: Some(id),
            part,
        } => Ok(AssetRef {
            component: String::new(),
            field: String::new(),
            element: 0,
            id: luna_format::AssetId::parse(id)
                .map_err(|e| e.message)?
                .bits(),
            path: path.clone(),
            part: part.clone().unwrap_or_default(),
        }),
        _ => Err(format!(
            "`{key}=` takes an asset with its id (`@path#id`), not `{}`",
            v.to_text()
        )),
    }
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
fn nearest<'a>(name: &str, candidates: impl IntoIterator<Item = &'a str>) -> String {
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

fn error(span: Span, col: u32, message: impl Into<String>) -> Error {
    Error {
        line: span.line,
        col: span.col + col,
        message: message.into(),
    }
}

/// Builds the binary scene ([`Registry::snapshot_tree`]) of an entity file: components and fields
/// by full or short name with descriptor defaults for the rest, blobs from strings, `base64`
/// bytes or their codec in `codecs`, `&name` references to the file's entities and `@path#id`
/// references kept by id ([`ASSET_REFS_BLOB`]). Every entity gets [`Name`], the root `root`, and
/// the header's `id=` becomes the root's [`AssetId`]. A data kind's root must hold the component
/// its kind names. Components, blobs and kinds the Registry does not know resolve against the
/// contract files `luna.assets` lists; a blob whose codec belongs to a module that is not loaded
/// is checked for syntax only and left out.
///
/// Composition is expanded: `from=@path#id` on a section (or on the header, for a variant) copies
/// the asset `find` gives for the id, or the part of it the reference names, as an instance with
/// [`PrefabInstance`] pointing at it, and the section's lines write to the copy's root.
/// `[entity inst/path]` writes to the copied entity at that `Name` path, `-key` removes a
/// component or blob from a copied entity, `[remove inst/path]` drops a copied subtree, and
/// `use=@…` on a part section drops the part and points every reference to it at that asset.
/// Returns every error found, each at its line and column.
pub fn read_scene(
    registry: &Registry,
    doc: &Document,
    codecs: &Codecs,
    find: &dyn Fn(u64) -> Option<Entity>,
) -> Result<Vec<u8>, Vec<Error>> {
    let mut r = Reader::new(registry, codecs, find);
    let root = r.read(doc);
    r.finish(root)
}

/// Applies the part sections of an import description (`sections`, after its header) to the
/// output an importer made for asset `id`, the tree of `output` in `registry`, as a variant of it
/// whose root is `root`. Returns the binary scene of the result, which is the asset's tree:
/// its root is no instance.
pub(crate) fn read_parts(
    registry: &Registry,
    sections: &[Section],
    id: u64,
    output: Entity,
    codecs: &Codecs,
) -> Result<Vec<u8>, Vec<Error>> {
    let from = Value::Asset {
        path: String::new(),
        id: Some(AssetId { id }.to_string()),
        part: None,
    };
    let find = |i| (i == id).then_some(output);
    let mut r = Reader::new(registry, codecs, &find);
    let root = match r.instance(&from) {
        Ok(root) => root,
        Err(m) => {
            r.errors.push(error(Span::default(), 0, m));
            return r.finish(None);
        }
    };
    let mut names = BTreeMap::new();
    r.name_tree(root, "root", &mut names);
    r.read_sections(root, None, sections, &mut names);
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
    /// The components lines name: their ids in `w` and descriptors.
    comps: Vec<(ComponentId, ComponentDesc)>,
    /// Component names as written, to their place in `comps`.
    resolved: BTreeMap<String, usize>,
    /// Entities copied from prefabs, which `-key` may remove from.
    copied: BTreeSet<Entity>,
    /// Parts replaced by `use=`, with the asset that replaces each.
    used: Vec<(Entity, AssetRef)>,
    errors: Vec<Error>,
}

/// What a section of an entity file writes to.
#[derive(Clone, Copy)]
enum Target {
    /// The root or an entity of the file's own.
    New(Entity),
    /// An entity inside an instance.
    Part(Entity),
    Remove(Entity),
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
            used: Vec::new(),
            errors: Vec::new(),
        }
    }

    /// The binary scene of the tree read, or every error found.
    fn finish(self, root: Option<Entity>) -> Result<Vec<u8>, Vec<Error>> {
        if !self.errors.is_empty() {
            return Err(self.errors);
        }
        self.w
            .snapshot_tree(root.unwrap())
            .map_err(|e| vec![error(Span::default(), 0, e.to_string())])
    }

    fn read(&mut self, doc: &Document) -> Option<Entity> {
        let Some(header) = doc.sections.first() else {
            self.errors.push(error(
                Span::default(),
                0,
                "a scene file needs a header section",
            ));
            return None;
        };
        let kind = self.kind(header);
        let mut names = BTreeMap::new();
        let root = self.entity(header, "root", &mut names);
        self.read_sections(root, Some(header), &doc.sections[1..], &mut names);
        if let Some((kind, component)) = kind {
            let held =
                (self.w.component_id_by_name(&component)).is_some_and(|id| self.w.has(root, id));
            if !held {
                self.errors.push(error(
                    header.span,
                    0,
                    format!("the root of a `{kind}` file holds `{component}`"),
                ));
            }
        }
        Some(root)
    }

    /// Reads `rest` into the tree rooted at `root`: new entities, parts of an instance by their
    /// path, and removals, in the order the file gives them. `root_section` is the section the
    /// root itself came from, when the file has one; a caller that already has the root (an
    /// import applying its part sections) reads without it.
    fn read_sections(
        &mut self,
        root: Entity,
        root_section: Option<&Section>,
        rest: &[Section],
        names: &mut BTreeMap<String, Entity>,
    ) {
        let mut sections: Vec<&Section> = Vec::with_capacity(rest.len() + 1);
        let mut targets: Vec<Target> = Vec::with_capacity(rest.len() + 1);
        if let Some(s) = root_section {
            sections.push(s);
            targets.push(Target::New(root));
        }
        for s in rest {
            sections.push(s);
            let target = match (s.kind.as_str(), s.name.as_deref()) {
                ("entity" | "remove", Some(n)) if n.contains('/') => {
                    match names.get(n).filter(|e| self.copied.contains(e)) {
                        Some(&e) if s.kind == "remove" => Ok(Target::Remove(e)),
                        Some(&e) => Ok(Target::Part(e)),
                        None => Err(format!("`{n}` names no entity inside an instance")),
                    }
                }
                ("entity", Some(n)) if names.contains_key(n) => {
                    Err(format!("the local name `{n}` is used twice"))
                }
                ("entity", Some(n)) => Ok(Target::New(self.entity(s, n, names))),
                ("entity", None) => Err("an `[entity]` section needs a name".into()),
                ("remove", _) => Err("`[remove]` names an entity inside an instance".into()),
                (k, _) => Err(format!(
                    "a scene file holds `[entity]` and `[remove]` sections, not `[{k}]`"
                )),
            };
            targets.push(target.unwrap_or_else(|m| {
                self.errors.push(error(s.span, 0, m));
                // Its lines are still checked.
                Target::New(self.w.spawn_empty())
            }));
        }
        for (s, &t) in sections.iter().zip(&targets) {
            match t {
                Target::New(e) => self.attrs(s, e, root, false, names),
                Target::Part(e) => self.attrs(s, e, root, true, names),
                Target::Remove(_) if !s.attrs.is_empty() || !s.lines.is_empty() => self
                    .errors
                    .push(error(s.span, 0, "a `[remove]` section holds nothing")),
                Target::Remove(_) => {}
            }
        }
        for (s, &t) in sections.iter().zip(&targets) {
            if let Target::New(e) | Target::Part(e) = t {
                self.lines(s, e, names);
            }
        }
        self.replace_used(root);
        for t in targets {
            if let Target::Remove(e) = t {
                self.w.despawn(e);
            }
        }
    }

    /// The entity of a section with local name `local`: a copy of the prefab its `from=` names,
    /// whose entities `names` gets by their paths below `local`, or a new one.
    fn entity(&mut self, s: &Section, local: &str, names: &mut BTreeMap<String, Entity>) -> Entity {
        let from = s.attrs.iter().find(|a| a.0 == "from");
        let e = match from.map(|(_, v)| self.instance(v)) {
            Some(Ok(e)) => e,
            Some(Err(m)) => {
                self.errors.push(error(s.span, 0, m));
                self.w.spawn_empty()
            }
            None => self.w.spawn_empty(),
        };
        self.name_tree(e, local, names)
    }

    /// Names `e` as `local` and every entity below it by its path from `e`, so sections that
    /// name a part of an instance resolve.
    fn name_tree(
        &mut self,
        e: Entity,
        local: &str,
        names: &mut BTreeMap<String, Entity>,
    ) -> Entity {
        let name = self.w.intern(local).0;
        self.w.insert(e, (Name { name },));
        names.insert(local.to_string(), e);
        let mut paths = BTreeMap::from([(e, local.to_string())]);
        let parts: Vec<Entity> = self.w.descendants(e).collect();
        for p in parts {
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

    /// A copy in `w` of the prefab `from` names, with [`PrefabInstance`] pointing at it.
    fn instance(&mut self, from: &Value) -> Result<Entity, String> {
        let r = asset_ref(from, "from")?;
        let prefab = (self.find)(r.id)
            .and_then(|a| part_of(self.registry, a, &r.part))
            .ok_or_else(|| format!("no asset or part is `{}`", from.to_text()))?;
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
            ..r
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

    /// Points every entity field of the tree that holds a part replaced by `use=` at the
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

    /// The data kind of the header and its component; none for `scene`.
    fn kind(&mut self, header: &Section) -> Option<(String, String)> {
        if header.kind == "scene" {
            return None;
        }
        let mut kinds = kinds(self.registry);
        let offline = self.contracts.kinds().map(|(k, c)| (k.into(), c.into()));
        kinds.extend(offline);
        match kinds.iter().find(|k| k.0 == header.kind) {
            Some(k) => Some(k.clone()),
            None => {
                let known = kinds.iter().map(|k| k.0.as_str()).chain(["scene"]);
                self.errors.push(error(
                    header.span,
                    0,
                    format!(
                        "no file kind is named \"{}\"{}",
                        header.kind,
                        nearest(&header.kind, known)
                    ),
                ));
                None
            }
        }
    }

    /// Applies the header attributes of `s`; `part` for a section that writes to an entity
    /// inside an instance.
    fn attrs(
        &mut self,
        s: &Section,
        e: Entity,
        root: Entity,
        part: bool,
        names: &BTreeMap<String, Entity>,
    ) {
        let mut parent = (e != root && !part).then_some(root);
        for (key, value) in &s.attrs {
            let result = match (key.as_str(), value) {
                ("id", Value::Word(id)) if e == root => luna_format::AssetId::parse(id)
                    .map(|id| {
                        self.w.insert(e, (AssetId { id: id.bits() },));
                    })
                    .map_err(|err| err.message),
                ("format", _) if e == root => Ok(()),
                ("from", _) if !part => Ok(()),
                ("use", v) if part => asset_ref(v, "use").map(|r| self.used.push((e, r))),
                ("parent", Value::Word(p)) if e != root && !part => match names.get(p) {
                    Some(&p) => {
                        parent = Some(p);
                        Ok(())
                    }
                    None => Err(format!("no entity of this file is named `{p}`")),
                },
                _ => Err(format!("`{key}=` is not an attribute of this section")),
            };
            if let Err(m) = result {
                self.errors.push(error(s.span, 0, m));
            }
        }
        if let Some(p) = parent
            && let Err(err) = self.w.attach(e, p, None)
        {
            self.errors.push(error(s.span, 0, err.to_string()));
        }
    }

    /// The place in `comps` of the component `name` resolves to.
    fn component(&mut self, name: &str) -> Result<usize, String> {
        if let Some(&i) = self.resolved.get(name) {
            return Ok(i);
        }
        let (registry, contracts) = (self.registry, &self.contracts);
        let all = || {
            let loaded = registry.components().map(|(_, d)| d.name.as_str());
            loaded.chain(contracts.components())
        };
        let full = resolve(name, "component", all)?;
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

    /// Applies the lines of `s` to `e`: fields over the row `e` holds (a copied part's) or the
    /// default, blobs, and for a copied entity removals.
    fn lines(&mut self, s: &Section, e: Entity, names: &BTreeMap<String, Entity>) {
        let mut rows: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
        let mut refs = Vec::new();
        let mut blobs = Vec::new();
        // Entity fields the lines set and components they remove, whose old references go.
        let mut replaced: Vec<(String, String)> = Vec::new();
        let mut dropped: Vec<String> = Vec::new();
        for line in &s.lines {
            // `luna-scene::Transform.scale`: the component ends at the first `.` after `::`.
            let after = line.key.find("::").map_or(0, |i| i + 2);
            let (name, field) = match line.key[after..].find('.') {
                Some(i) => (&line.key[..after + i], Some(&line.key[after + i + 1..])),
                None => (line.key.as_str(), None),
            };
            let result = match (&line.op, field) {
                (Op::Remove, None) if self.copied.contains(&e) => {
                    self.remove(e, name, &mut rows, &mut dropped)
                }
                (Op::Remove, _) => Err(format!(
                    "`-{}` removes from an entity inside an instance, and this is none",
                    line.key
                )),
                (Op::Set(v), None) => {
                    blobs.push((line, v));
                    Ok(())
                }
                (Op::Add, Some(_)) => Err(format!(
                    "`{}` names a field; give it a value, or name the component alone",
                    line.key
                )),
                (op, field) => self.component(name).and_then(|i| {
                    let (id, desc) = &self.comps[i];
                    let row = rows
                        .entry(i)
                        .or_insert_with(|| match self.w.get_raw(e, *id) {
                            // SAFETY: the row holds `desc.size` bytes of this component.
                            Some(p) => unsafe { std::slice::from_raw_parts(p, desc.size as usize) }
                                .to_vec(),
                            None => desc.default_bytes(),
                        });
                    match (op, field) {
                        (Op::Set(v), Some(field)) => {
                            let Some(f) = desc.fields.iter().find(|f| f.name == field) else {
                                let col = (line.key.len() - field.len()) as u32;
                                let fields = desc.fields.iter().map(|f| f.name.as_str());
                                self.errors.push(error(
                                    line.span,
                                    col,
                                    format!(
                                        "{name} has no field \"{field}\"{}",
                                        nearest(field, fields)
                                    ),
                                ));
                                return Ok(());
                            };
                            if f.kind == ScalarKind::Entity {
                                replaced.push((desc.name.clone(), f.name.clone()));
                            }
                            read_field(&mut self.w, desc, f, v, row, names, &mut refs)
                        }
                        _ => Ok(()),
                    }
                }),
            };
            if let Err(m) = result {
                self.errors.push(error(line.span, 0, m));
            }
        }
        for (i, bytes) in rows {
            if let Err(err) = self.w.insert_raw(e, &[(self.comps[i].0, &bytes)]) {
                self.errors.push(error(s.span, 0, err.to_string()));
            }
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
        for (line, v) in blobs {
            if let Err(m) = self.blob(&line.key, v, e) {
                self.errors.push(error(line.span, 0, m));
            }
        }
    }

    /// `-name`: removes the component or blob `name` from `e`, which must hold it.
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
            false => Err(format!("`-{name}`: the entity holds no `{name}`")),
        }
    }

    fn blob(&mut self, name: &str, v: &Value, e: Entity) -> Result<(), String> {
        let (registry, codecs, contracts) = (self.registry, self.codecs, &self.contracts);
        let all = || {
            let codecs = codecs.keys().map(String::as_str);
            let loaded = registry.blob_names().map(|(_, n)| n).chain(codecs);
            loaded.chain(contracts.blobs())
        };
        let full = resolve(name, "blob", all)?.to_string();
        let bytes = match (self.codecs.get(&full), v) {
            (_, Value::Bytes(b)) => b.clone(),
            // The codec's module is not loaded: the value was only checked for syntax.
            (None, _) if registry.blob_id(&full).is_none() && contracts.has_codec(&full) => {
                return Ok(());
            }
            (Some(codec), v) => {
                let scratch = self.w.spawn_empty();
                let value = self.w.register_blob(VALUE_BLOB);
                self.w.set_blob(scratch, value, v.to_text().into_bytes());
                let decoded =
                    run_codec(codec, DECODE, &mut self.w, scratch, &full).and_then(|_| {
                        let id = self.w.register_blob(&full);
                        self.w
                            .blob(scratch, id)
                            .map(<[u8]>::to_vec)
                            .ok_or_else(|| format!("the codec of blob `{full}` wrote nothing"))
                    });
                self.w.despawn(scratch);
                decoded?
            }
            (None, Value::Str(s) | Value::Text(s)) => s.clone().into_bytes(),
            (None, v) => {
                return Err(format!(
                    "blob `{full}` has no codec to read `{}`; give a string or base64 bytes",
                    v.to_text()
                ));
            }
        };
        let id = self.w.register_blob(&full);
        self.w.set_blob(e, id, bytes);
        Ok(())
    }
}

/// Writes field `f` of a component row from `v`; symbols are interned in `w`.
pub(crate) fn read_field(
    w: &mut Registry,
    desc: &ComponentDesc,
    f: &FieldDesc,
    v: &Value,
    row: &mut [u8],
    names: &BTreeMap<String, Entity>,
    refs: &mut Vec<AssetRef>,
) -> Result<(), String> {
    let size = f.kind.size() as usize;
    let at = f.offset as usize;
    let row = &mut row[at..at + size * f.count as usize];
    let bad = |what: &str| {
        format!(
            "{}.{} takes {what}, not `{}`",
            desc.name,
            f.name,
            v.to_text()
        )
    };
    let elements: Vec<&Value> = match (v, &f.hint) {
        (Value::Color(c, alpha), FieldHint::Color { linear }) => {
            if *alpha && f.count == 3 && c[3] != 255 {
                return Err(bad("three channels"));
            }
            for (k, &n) in c.iter().take(f.count as usize).enumerate() {
                let x = channel(n, *linear && k < 3);
                store(f.kind, Scalar::F32(x), &mut row[k * size..(k + 1) * size])?;
            }
            return Ok(());
        }
        (Value::List(_), FieldHint::Flags(_)) if f.count == 1 => vec![v],
        (Value::Tuple(xs) | Value::List(xs), _) if f.count > 1 => {
            if xs.len() != f.count as usize {
                return Err(bad(&format!("{} elements", f.count)));
            }
            xs.iter().collect()
        }
        _ if f.count > 1 => return Err(bad(&format!("{} elements", f.count))),
        _ => vec![v],
    };
    for (k, x) in elements.into_iter().enumerate() {
        let out = &mut row[k * size..(k + 1) * size];
        if f.kind == ScalarKind::Entity {
            let target = match x {
                Value::None => None,
                Value::Local(n) => Some(
                    *names
                        .get(n)
                        .ok_or_else(|| format!("no entity of this file is named `{n}`"))?,
                ),
                Value::Asset { path, id, part } => {
                    let id = id
                        .as_deref()
                        .ok_or_else(|| format!("`{}` needs the asset's id (`#…`)", x.to_text()))?;
                    refs.push(AssetRef {
                        component: desc.name.clone(),
                        field: f.name.clone(),
                        element: k as u32,
                        id: luna_format::AssetId::parse(id)
                            .map_err(|e| e.message)?
                            .bits(),
                        path: path.clone(),
                        part: part.clone().unwrap_or_default(),
                    });
                    None
                }
                _ => return Err(bad("an entity (`&name`, `@path#id` or `none`)")),
            };
            out.copy_from_slice(&target.map_or(0, Entity::to_bits).to_ne_bytes());
            continue;
        }
        let s = scalar(w, f, x).map_err(|m| match m {
            Some(m) => format!("{}.{}: {m}", desc.name, f.name),
            None => bad(kind_name(f)),
        })?;
        store(f.kind, s, out).map_err(|m| format!("{}.{}: {m}", desc.name, f.name))?;
    }
    Ok(())
}

/// Writes the fields `lines` set (`Component.field = value`, components by full or short name)
/// over the rows `e` holds, or the defaults of components it lacks. Nothing is written when a
/// line is wrong; every wrong line is returned.
pub(crate) fn write_lines(
    registry: &mut Registry,
    e: Entity,
    lines: &[Line],
) -> Result<(), Vec<Error>> {
    let mut rows: BTreeMap<ComponentId, Vec<u8>> = BTreeMap::new();
    let mut errors = Vec::new();
    for line in lines {
        let after = line.key.find("::").map_or(0, |i| i + 2);
        let (Op::Set(v), Some(dot)) = (&line.op, line.key[after..].find('.')) else {
            errors.push(error(line.span, 0, format!("`{}` sets no field", line.key)));
            continue;
        };
        let (name, field) = (&line.key[..after + dot], &line.key[after + dot + 1..]);
        let all = || registry.components().map(|(_, d)| d.name.as_str());
        let full = resolve(name, "component", all).map(str::to_string);
        let result = full.and_then(|full| {
            let id = registry.component_id_by_name(&full).unwrap();
            let desc = registry.component_desc(id).unwrap().clone();
            let row = rows
                .entry(id)
                .or_insert_with(|| match registry.get_raw(e, id) {
                    // SAFETY: the row holds `desc.size` bytes of this component.
                    Some(p) => {
                        unsafe { std::slice::from_raw_parts(p, desc.size as usize) }.to_vec()
                    }
                    None => desc.default_bytes(),
                });
            let fields = || desc.fields.iter().map(|f| f.name.as_str());
            let Some(f) = desc.fields.iter().find(|f| f.name == field) else {
                return Err(format!(
                    "{name} has no field \"{field}\"{}",
                    nearest(field, fields())
                ));
            };
            read_field(
                registry,
                &desc,
                f,
                v,
                row,
                &BTreeMap::new(),
                &mut Vec::new(),
            )
        });
        if let Err(m) = result {
            errors.push(error(line.span, 0, m));
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    for (id, row) in rows {
        registry
            .insert_raw(e, &[(id, &row)])
            .map_err(|err| vec![error(Span::default(), 0, err.to_string())])?;
    }
    Ok(())
}

/// One scalar of field `f` from `v`; `Err(None)` for a value of the wrong form.
fn scalar(w: &mut Registry, f: &FieldDesc, v: &Value) -> Result<Scalar, Option<String>> {
    use ScalarKind::*;
    let unit = match &f.hint {
        FieldHint::Unit(u) => Some(u.name()),
        _ => None,
    };
    let float = matches!(f.kind, F32 | F64);
    Ok(match (v, &f.hint) {
        (Value::Bool(b), _) if f.kind == Bool => Scalar::Int(*b as i64),
        (Value::Int(i), _) if f.kind != Bool => {
            if float {
                Scalar::F64(*i as f64)
            } else {
                Scalar::Int(*i)
            }
        }
        (Value::Float { text, value }, _) if float => match f.kind {
            F32 => Scalar::F32(text.parse().unwrap_or(*value as f32)),
            _ => Scalar::F64(*value),
        },
        (Value::Number { unit: u, .. }, _) => {
            let Some(unit) = unit else {
                return Err(Some(format!(
                    "takes no unit, and `{}` has `{u}`",
                    v.to_text()
                )));
            };
            let x = v.number_in(unit).map_err(Some)?;
            if float {
                Scalar::F64(x)
            } else {
                Scalar::Int(x.round() as i64)
            }
        }
        (Value::Word(w), FieldHint::Values(names)) => {
            let found = names.iter().find(|n| n.0 == *w);
            let n = found.ok_or_else(|| {
                Some(format!(
                    "no value is named \"{w}\"{}",
                    nearest(w, names.iter().map(|n| n.0.as_str()))
                ))
            })?;
            Scalar::Int(n.1 as i64)
        }
        (Value::List(xs), FieldHint::Flags(names)) => {
            let mut bits = 0u64;
            for x in xs {
                bits |=
                    match x {
                        Value::Int(i) => *i as u64,
                        Value::Word(w) => names
                            .iter()
                            .find(|n| n.0 == *w)
                            .map(|n| n.1)
                            .ok_or_else(|| {
                                Some(format!(
                                    "no flag is named \"{w}\"{}",
                                    nearest(w, names.iter().map(|n| n.0.as_str()))
                                ))
                            })?,
                        _ => return Err(None),
                    };
            }
            Scalar::Int(bits as i64)
        }
        (Value::Word(s) | Value::Str(s), FieldHint::Symbol) => Scalar::Int(w.intern(s).0 as i64),
        _ => return Err(None),
    })
}

/// What a field's scalar kind takes, for messages.
fn kind_name(f: &FieldDesc) -> &'static str {
    match (&f.kind, &f.hint) {
        (_, FieldHint::Values(_)) => "a value name or an integer",
        (_, FieldHint::Flags(_)) => "a list of flag names",
        (_, FieldHint::Symbol) => "a word or a string",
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
fn channel(n: u8, linear: bool) -> f32 {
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

/// The byte whose channel value is exactly `x`, if one is.
fn channel_byte(x: f32, linear: bool) -> Option<u8> {
    let c = if linear && x > 0.0031308 {
        1.055 * (x as f64).powf(1.0 / 2.4) - 0.055
    } else if linear {
        x as f64 * 12.92
    } else {
        x as f64
    };
    let n = (c * 255.0).round();
    (0.0..=255.0)
        .contains(&n)
        .then_some(n as u8)
        .filter(|&n| channel(n, linear).to_bits() == x.to_bits())
}

/// A float field's value in the shortest text that reads back to the same `f64`.
fn float64(x: f64) -> Value {
    let s = format!("{x:?}");
    let text = match s.as_str() {
        "NaN" => "nan".into(),
        "-0.0" => s,
        _ => s
            .strip_suffix(".0")
            .map_or_else(|| s.clone(), str::to_string),
    };
    Value::Float { text, value: x }
}

pub(crate) fn is_word(s: &str) -> bool {
    matches!(Value::parse_one(s), Ok(Value::Word(w)) if w == s && !w.contains('/'))
}

/// The entity file of the tree of `root`, in the canonical form: the root as the header
/// section (its kind the data kind whose component it holds, else `scene`, and its [`AssetId`]
/// as `id=`), then the other entities in pre-order with their [`Name`]s or generated unique
/// names (`camera_1`, `entity_1`); components by full name and fields in descriptor order, short
/// names where unique, fields at their default left out; outputs, transient and managed
/// components, `Name`, `AssetId`, `Asset`, `PrefabInstance`, `Prefab` below the root and an
/// import's payload record left out;
/// references outside the tree as `@path#id`; blobs through their codec in `codecs`, else as
/// strings or `base64` bytes.
///
/// An entity whose [`PrefabInstance`] points at an asset or a part of one is written as an
/// instance: `from=` and what differs from the prefab. Its parts are matched with the prefab's
/// entities by `Name` path; a part that differs gets an `[entity inst/path]` section, a missing
/// one `[remove inst/path]` after the instance, a component or blob the prefab's entity holds
/// and the part does not `-name`, and an entity without a counterpart is written as an entity
/// of the file with `parent=`. The root as an instance makes the file a variant.
pub fn write_scene(registry: &Registry, root: Entity, codecs: &Codecs) -> Result<Document, String> {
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

    // Instances: each copies its prefab into `w`, and its entities are matched with the copy's.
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

    // Local names: kept where they are unique words, generated for the rest; a part's is its
    // instance's name and its path, and a prefab's entity is named as its counterpart.
    let mut local: BTreeMap<Entity, String> = BTreeMap::from([(root, "root".to_string())]);
    let mut taken: BTreeSet<String> = BTreeSet::from(["root".to_string()]);
    let name_of = |e: Entity| {
        w.get::<Name>(e)
            .and_then(|n| w.symbol_name(Symbol(n.name)))
            .filter(|n| is_word(n))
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
    // Removals follow the last entity of their instance's subtree, inner instances first.
    let mut closing: BTreeMap<usize, Vec<Section>> = BTreeMap::new();
    for (i, _, missing) in &instances {
        let e = tree[*i];
        let last = i + w.descendants(e).count();
        let removals = missing.iter().map(|path| Section {
            kind: "remove".into(),
            name: Some(format!("{}/{path}", local[&e])),
            ..Section::default()
        });
        closing.entry(last).or_default().splice(0..0, removals);
    }
    // Codecs run in a Registry of their own.
    let mut cw = Registry::new();
    let scratch = cw.spawn_empty();
    let mut blob_value = |full: &str, bytes: Vec<u8>| -> Result<Value, String> {
        let Some(codec) = codecs.get(full) else {
            return Ok(match String::from_utf8(bytes) {
                Ok(s) if s.chars().all(|c| !c.is_control() || c == '\n' || c == '\t') => {
                    if s.ends_with('\n') && s.len() > 1 {
                        Value::Text(s)
                    } else {
                        Value::Str(s)
                    }
                }
                Ok(s) => Value::Bytes(s.into_bytes()),
                Err(e) => Value::Bytes(e.into_bytes()),
            });
        };
        let id = cw.register_blob(full);
        cw.set_blob(scratch, id, bytes);
        run_codec(codec, ENCODE, &mut cw, scratch, full)?;
        let value = cw.register_blob(VALUE_BLOB);
        let text = cw
            .blob(scratch, value)
            .and_then(|t| std::str::from_utf8(t).ok())
            .ok_or_else(|| format!("the codec of blob `{full}` wrote no text"))?;
        Value::parse_one(text).map_err(|e| {
            format!("the codec of blob `{full}` wrote `{text}`, which is no value: {e}")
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
    let removal = |key: &str| Line {
        op: Op::Remove,
        ..Line::set(key, Value::None)
    };

    let mut sections = Vec::new();
    for (i, &e) in tree.iter().enumerate() {
        let b = base.get(&e).copied();
        let part = parts.contains_key(&e);
        let mut s = Section {
            kind: if e == root {
                kind.into()
            } else {
                "entity".into()
            },
            name: (e != root).then(|| local[&e].clone()),
            ..Section::default()
        };
        if e == root
            && let Some(id) = w.get::<AssetId>(e)
        {
            s.attrs.push(("id".into(), Value::Word(id.to_string())));
        }
        if let Some((_, from, _)) = instances.iter().find(|x| x.0 == i) {
            s.attrs.push(("from".into(), asset_value(from)));
        }
        if let Some(p) = w.parent(e).filter(|&p| p != root && !part) {
            s.attrs
                .push(("parent".into(), Value::Word(local[&p].clone())));
        }
        let refs = refs_of(w, e)?;
        let base_refs = match b {
            Some(b) => refs_of(w, b)?,
            None => Vec::new(),
        };
        for (id, desc) in &written {
            let theirs = b.filter(|&b| holds(b, *id, true));
            if !holds(e, *id, b.is_some()) {
                if theirs.is_some() {
                    s.lines.push(removal(components.display(&desc.name)));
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
            let name = components.display(&desc.name);
            let mut any = false;
            for f in &desc.fields {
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
                        let old = field_value(w, f, &row(t)[span.clone()], &local, &on(&base_refs));
                        v().to_text() == old.to_text()
                    }
                    None => row(e)[span.clone()] == default[span.clone()] && mine.is_empty(),
                };
                if same {
                    continue;
                }
                any = true;
                s.lines.push(Line::set(format!("{name}.{}", f.name), v()));
            }
            if !any && theirs.is_none() {
                s.lines.push(Line {
                    op: Op::Add,
                    ..Line::set(name, Value::None)
                });
            }
        }
        let mine = blobs(e);
        let theirs = b.map(blobs).unwrap_or_default();
        let all: BTreeSet<&String> = mine.keys().chain(theirs.keys()).collect();
        for full in all {
            let key = blob_names.display(full);
            match (mine.get(full), theirs.get(full)) {
                (Some(a), Some(t)) if a == t => {}
                (Some(a), _) => s.lines.push(Line::set(key, blob_value(full, a.clone())?)),
                (None, _) => s.lines.push(removal(key)),
            }
        }
        if !(part && s.lines.is_empty()) {
            sections.push(s);
        }
        sections.extend(closing.remove(&i).unwrap_or_default());
    }
    Ok(Document { sections })
}

/// `@path#id` or `@path#id:part`.
fn asset_value(r: &AssetRef) -> Value {
    Value::Asset {
        path: r.path.clone(),
        id: Some(AssetId { id: r.id }.to_string()),
        part: (!r.part.is_empty()).then(|| r.part.clone()),
    }
}

/// The text value of a field's bytes.
pub(crate) fn field_value(
    w: &Registry,
    f: &FieldDesc,
    bytes: &[u8],
    local: &BTreeMap<Entity, String>,
    refs: &[AssetRef],
) -> Value {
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
                return match &f.hint {
                    FieldHint::Unit(u) if f.count == 1 => Value::number(x, u.name()),
                    _ => Value::float(x),
                };
            }
            F64 => {
                let x = f64::from_ne_bytes(b.try_into().unwrap());
                return match &f.hint {
                    FieldHint::Unit(u) if f.count == 1 => Value::Number {
                        value: x,
                        unit: u.name().into(),
                    },
                    _ => float64(x),
                };
            }
            Entity => {
                if let Some(r) = refs.iter().find(|r| r.element == k as u32) {
                    return asset_value(r);
                }
                let target = luna_ecs::Entity::from_bits(u64::from_ne_bytes(b.try_into().unwrap()));
                return target
                    .and_then(|t| local.get(&t))
                    .map_or(Value::None, |n| Value::Local(n.clone()));
            }
        };
        match &f.hint {
            FieldHint::Values(names) => names
                .iter()
                .find(|n| n.1 as i64 == int)
                .map_or(Value::Int(int), |n| Value::Word(n.0.clone())),
            FieldHint::Flags(names) => {
                let mut left = int as u64;
                let mut out = Vec::new();
                for (n, bit) in names {
                    if left & bit != 0 {
                        out.push(Value::Word(n.clone()));
                        left &= !bit;
                    }
                }
                if left != 0 {
                    out.push(Value::Int(left as i64));
                }
                Value::List(out)
            }
            FieldHint::Symbol => match w.symbol_name(Symbol(int as u32)) {
                Some(n) if is_word(n) => Value::Word(n.into()),
                Some(n) => Value::Str(n.into()),
                None => Value::Int(int),
            },
            FieldHint::Unit(u) if f.count == 1 => Value::Number {
                value: int as f64,
                unit: u.name().into(),
            },
            _ => Value::Int(int),
        }
    };
    if let FieldHint::Color { linear } = f.hint
        && f.kind == ScalarKind::F32
    {
        let xs: Vec<f32> = (0..f.count as usize)
            .map(|k| f32::from_ne_bytes(scalar(k).try_into().unwrap()))
            .collect();
        let bytes: Option<Vec<u8>> = xs
            .iter()
            .enumerate()
            .map(|(k, &x)| channel_byte(x, linear && k < 3))
            .collect();
        if let Some(b) = bytes {
            let alpha = b.get(3).copied();
            return Value::Color(
                [b[0], b[1], b[2], alpha.unwrap_or(255)],
                alpha.is_some_and(|a| a != 255),
            );
        }
    }
    match f.count {
        1 => element(0),
        n => {
            let xs = (0..n as usize).map(element).collect();
            if f.kind == ScalarKind::Entity {
                Value::List(xs)
            } else {
                Value::Tuple(xs)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The section the extraction appends must read back as the record that replaces the part:
    /// the writer and the reader agree on the name prefix, the attribute and the quoting.
    #[test]
    fn a_part_section_written_by_the_format_reads_back_as_a_use_record() {
        let id = luna_format::AssetId::new_random(|_| false);
        let to = Value::Asset {
            path: "paint/red.luna".into(),
            id: Some(id.to_string()),
            part: None,
        };
        let text = part_use_section("lid", to.clone());
        assert_eq!(
            text,
            format!("[entity {PART_SECTION_ROOT}lid use={}]\n", to.to_text()),
            "one section, written the way the format writes one"
        );

        let doc = luna_format::parse(&text).expect("the text it wrote");
        let used = crate::import::used(&doc.sections);
        assert_eq!(used.len(), 1, "the reader takes it back: {text}");
        assert_eq!(used[0].0, "lid");
        assert!(matches!(used[0].1.part.as_str(), ""));
        assert_eq!(used[0].1.path, "paint/red.luna");
    }
}

//! Scene files: an entity tree as `.luna` text. The header section is the root (local name
//! `root`), `[entity name parent=…]` sections are the rest, and lines set component fields and
//! blobs, checked against the component descriptors of a World.

use std::collections::{BTreeMap, BTreeSet};

use luna_ecs::{
    ComponentDesc, ComponentFlags, ComponentId, Entity, FieldDesc, FieldHint, ScalarKind, Symbol,
    World,
};
use luna_format::{Document, Error, Line, Op, Section, Span, Value};

use crate::contract::Contracts;
use crate::scene::{
    ASSET_REFS_BLOB, AssetId, AssetRef, Codecs, DECODE, ENCODE, Name, PrefabInstance, VALUE_BLOB,
    read_refs, root_of, run_codec, save, write_refs,
};

/// Blob on the `luna.assets` singleton listing the data kinds: one `kind component` per line.
pub const KINDS_BLOB: &str = "luna-scene::kinds";

/// The data kinds registered in `world`: kind name and the full name of its root component.
pub(crate) fn kinds(world: &World) -> Vec<(String, String)> {
    let text = luna_app::state_blob(world, crate::ASSETS, KINDS_BLOB).unwrap_or_default();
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

/// Builds the binary scene ([`World::snapshot_tree`]) of an entity file: components and fields
/// by full or short name with descriptor defaults for the rest, blobs from strings, `base64`
/// bytes or their codec in `codecs`, `&name` references to the file's entities and `@path#id`
/// references kept by id ([`ASSET_REFS_BLOB`]). Every entity gets [`Name`], the root `root`, and
/// the header's `id=` becomes the root's [`AssetId`]. A data kind's root must hold the component
/// its kind names. Components, blobs and kinds the World does not know resolve against the
/// contract files `luna.assets` lists; a blob whose codec belongs to a module that is not loaded
/// is checked for syntax only and left out. Returns every error found, each at its line and
/// column.
pub fn read_scene(world: &World, doc: &Document, codecs: &Codecs) -> Result<Vec<u8>, Vec<Error>> {
    let mut r = Reader {
        world,
        contracts: Contracts::of(world),
        codecs,
        w: World::new(),
        comps: Vec::new(),
        resolved: BTreeMap::new(),
        errors: Vec::new(),
    };
    let root = r.read(doc);
    if !r.errors.is_empty() {
        return Err(r.errors);
    }
    r.w.snapshot_tree(root.unwrap())
        .map_err(|e| vec![error(Span::default(), 0, e.to_string())])
}

struct Reader<'a> {
    world: &'a World,
    /// What the contract files of modules list, for names the World does not know.
    contracts: Contracts<'a>,
    codecs: &'a Codecs,
    /// The scratch World the tree is built in.
    w: World,
    /// The components lines name: their ids in `w` and descriptors.
    comps: Vec<(ComponentId, ComponentDesc)>,
    /// Component names as written, to their place in `comps`.
    resolved: BTreeMap<String, usize>,
    errors: Vec<Error>,
}

impl Reader<'_> {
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
        let root = self.w.spawn_empty();
        let mut names = BTreeMap::from([("root".to_string(), root)]);
        let mut entities = vec![root];
        for s in &doc.sections[1..] {
            let e = self.w.spawn_empty();
            entities.push(e);
            if s.kind != "entity" {
                self.errors.push(error(
                    s.span,
                    0,
                    format!("a scene file holds `[entity]` sections, not `[{}]`", s.kind),
                ));
            }
            match s.name.as_deref() {
                Some(n) if n.contains('/') => self.errors.push(error(
                    s.span,
                    0,
                    format!("`{n}` addresses a part of an instance; scene files hold no instances"),
                )),
                Some(n) => {
                    if names.insert(n.to_string(), e).is_some() {
                        self.errors.push(error(
                            s.span,
                            0,
                            format!("the local name `{n}` is used twice"),
                        ));
                    }
                }
                None => self
                    .errors
                    .push(error(s.span, 0, "an `[entity]` section needs a name")),
            }
        }
        for (s, &e) in doc.sections.iter().zip(&entities) {
            let local = if e == root {
                "root"
            } else {
                s.name.as_deref().unwrap_or("")
            };
            let name = self.w.intern(local).0;
            self.w.insert(e, (Name { name },));
            self.attrs(s, e, root, &names);
        }
        for (s, &e) in doc.sections.iter().zip(&entities) {
            self.lines(s, e, &names);
        }
        if let Some((kind, component)) = kind {
            let held = self
                .comps
                .iter()
                .any(|(id, d)| d.name == component && self.w.get_raw(root, *id).is_some());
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

    /// The data kind of the header and its component; none for `scene`.
    fn kind(&mut self, header: &Section) -> Option<(String, String)> {
        if header.kind == "scene" {
            return None;
        }
        let mut kinds = kinds(self.world);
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

    fn attrs(&mut self, s: &Section, e: Entity, root: Entity, names: &BTreeMap<String, Entity>) {
        let mut parent = (e != root).then_some(root);
        for (key, value) in &s.attrs {
            let result = match (key.as_str(), value) {
                ("id", Value::Word(id)) if e == root => luna_format::AssetId::parse(id)
                    .map(|id| {
                        self.w.insert(e, (AssetId { id: id.bits() },));
                    })
                    .map_err(|err| err.message),
                ("format", _) if e == root => Ok(()),
                ("parent", Value::Word(p)) if e != root => match names.get(p) {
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
        let (world, contracts) = (self.world, &self.contracts);
        let all = || {
            let loaded = world.components().map(|(_, d)| d.name.as_str());
            loaded.chain(contracts.components())
        };
        let full = resolve(name, "component", all)?;
        let i = match self.comps.iter().position(|(_, d)| d.name == full) {
            Some(i) => i,
            None => {
                let desc = match self.world.component_id_by_name(full) {
                    Some(id) => self.world.component_desc(id).unwrap().clone(),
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

    fn lines(&mut self, s: &Section, e: Entity, names: &BTreeMap<String, Entity>) {
        let mut rows: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
        let mut refs = Vec::new();
        let mut blobs = Vec::new();
        for line in &s.lines {
            // `luna-scene::Transform.scale`: the component ends at the first `.` after `::`.
            let after = line.key.find("::").map_or(0, |i| i + 2);
            let (name, field) = match line.key[after..].find('.') {
                Some(i) => (&line.key[..after + i], Some(&line.key[after + i + 1..])),
                None => (line.key.as_str(), None),
            };
            let result = match (&line.op, field) {
                (Op::Remove, _) => Err(format!(
                    "`-{}` removes from an instance's part; scene files hold no instances",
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
                    let desc = &self.comps[i].1;
                    let row = rows.entry(i).or_insert_with(|| desc.default_bytes());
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
        if !refs.is_empty() {
            let blob = self.w.register_blob(ASSET_REFS_BLOB);
            self.w.set_blob(e, blob, write_refs(&refs));
        }
        for (line, v) in blobs {
            if let Err(m) = self.blob(&line.key, v, e) {
                self.errors.push(error(line.span, 0, m));
            }
        }
    }

    fn blob(&mut self, name: &str, v: &Value, e: Entity) -> Result<(), String> {
        let (world, codecs, contracts) = (self.world, self.codecs, &self.contracts);
        let all = || {
            let codecs = codecs.keys().map(String::as_str);
            let loaded = world.blob_names().map(|(_, n)| n).chain(codecs);
            loaded.chain(contracts.blobs())
        };
        let full = resolve(name, "blob", all)?.to_string();
        let bytes = match (self.codecs.get(&full), v) {
            (_, Value::Bytes(b)) => b.clone(),
            // The codec's module is not loaded: the value was only checked for syntax.
            (None, _) if world.blob_id(&full).is_none() && contracts.has_codec(&full) => {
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
    w: &mut World,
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

/// One scalar of field `f` from `v`; `Err(None)` for a value of the wrong form.
fn scalar(w: &mut World, f: &FieldDesc, v: &Value) -> Result<Scalar, Option<String>> {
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
/// components, `Name`, `AssetId`, `PrefabInstance` and `Prefab` below the root left out;
/// references outside the tree as `@path#id`; blobs through their codec in `codecs`, else as
/// strings or `base64` bytes.
pub fn write_scene(world: &World, root: Entity, codecs: &Codecs) -> Result<Document, String> {
    let scene = save(world, root).map_err(|e| e.to_string())?;
    let mut w = World::new();
    let loaded: Vec<Entity> = w
        .load_remapped(&scene)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|p| p.1)
        .collect();
    let root = root_of(&w, &loaded).map_err(|e| e.to_string())?;
    let w = &w;
    let tree: Vec<Entity> = std::iter::once(root).chain(w.descendants(root)).collect();
    // Short names must be unique among the contract files' names too.
    let contracts = Contracts::of(world);
    let components = world.components().map(|(_, d)| d.name.as_str());
    let components = Names::new(components.chain(contracts.components()).map(String::from));
    let blob_names = world.blob_names().map(|(_, n)| n).chain(contracts.blobs());
    let blob_names = Names::new(blob_names.map(String::from));
    let left_out = [
        w.component_id::<Name>(),
        w.component_id::<AssetId>(),
        w.component_id::<PrefabInstance>(),
    ];
    let prefab = w.component_id::<luna_ecs::Prefab>();
    let asset_refs = w.blob_id(ASSET_REFS_BLOB);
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
    let held = |e: Entity| {
        written.iter().filter(move |(id, _)| {
            w.get_raw(e, *id).is_some() && (e == root || Some(*id) != prefab)
        })
    };

    // Local names: kept where they are unique words, generated for the rest.
    let mut local: BTreeMap<Entity, String> = BTreeMap::from([(root, "root".to_string())]);
    let mut taken: BTreeSet<String> = BTreeSet::from(["root".to_string()]);
    let name_of = |e: Entity| {
        w.get::<Name>(e)
            .and_then(|n| w.symbol_name(Symbol(n.name)))
            .filter(|n| is_word(n))
    };
    for &e in &tree[1..] {
        if let Some(n) = name_of(e).filter(|n| !taken.contains(*n)) {
            taken.insert(n.to_string());
            local.insert(e, n.to_string());
        }
    }
    for &e in &tree[1..] {
        if local.contains_key(&e) {
            continue;
        }
        let base = name_of(e).map_or_else(
            || {
                held(e)
                    .next()
                    .map_or("entity".into(), |(_, d)| short(&d.name).to_lowercase())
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

    let kinds = kinds(world);
    let kind = kinds
        .iter()
        .find(|(_, c)| {
            w.component_id_by_name(c)
                .is_some_and(|id| w.get_raw(root, id).is_some())
        })
        .map_or("scene", |k| k.0.as_str());
    // Codecs run in a World of their own.
    let mut cw = World::new();
    let scratch = cw.spawn_empty();
    let mut sections = Vec::new();
    for &e in &tree {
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
        if let Some(p) = w.parent(e).filter(|&p| p != root) {
            s.attrs
                .push(("parent".into(), Value::Word(local[&p].clone())));
        }
        let refs = match asset_refs.and_then(|b| w.blob(e, b)) {
            Some(bytes) => read_refs(bytes).ok_or("bad asset references")?,
            None => Vec::new(),
        };
        for (id, desc) in held(e) {
            // SAFETY: the row holds `desc.size` bytes of this component.
            let row = unsafe {
                std::slice::from_raw_parts(w.get_raw(e, *id).unwrap(), desc.size as usize)
            };
            let default = desc.default_bytes();
            let name = components.display(&desc.name);
            let mut any = false;
            for f in &desc.fields {
                let span = f.offset as usize..(f.offset + f.kind.size() * f.count) as usize;
                let referenced: Vec<&AssetRef> = refs
                    .iter()
                    .filter(|r| r.component == desc.name && r.field == f.name)
                    .collect();
                if row[span.clone()] == default[span.clone()] && referenced.is_empty() {
                    continue;
                }
                any = true;
                let v = field_value(w, f, &row[span], &local, &referenced);
                s.lines.push(Line::set(format!("{name}.{}", f.name), v));
            }
            if !any {
                s.lines.push(Line {
                    op: Op::Add,
                    ..Line::set(name, Value::None)
                });
            }
        }
        let mut blobs: Vec<(String, Vec<u8>)> = w
            .blobs_of(e)
            .filter(|(id, _)| Some(*id) != asset_refs)
            .map(|(id, b)| (w.blob_name(id).unwrap().to_string(), b.to_vec()))
            .collect();
        blobs.sort();
        for (full, bytes) in blobs {
            let v = match codecs.get(&full) {
                Some(codec) => {
                    let id = cw.register_blob(&full);
                    cw.set_blob(scratch, id, bytes);
                    run_codec(codec, ENCODE, &mut cw, scratch, &full)?;
                    let value = cw.register_blob(VALUE_BLOB);
                    let text = cw
                        .blob(scratch, value)
                        .and_then(|t| std::str::from_utf8(t).ok())
                        .ok_or_else(|| format!("the codec of blob `{full}` wrote no text"))?;
                    Value::parse_one(text).map_err(|e| {
                        format!("the codec of blob `{full}` wrote `{text}`, which is no value: {e}")
                    })?
                }
                None => match String::from_utf8(bytes) {
                    Ok(s) if s.chars().all(|c| !c.is_control() || c == '\n' || c == '\t') => {
                        if s.ends_with('\n') && s.len() > 1 {
                            Value::Text(s)
                        } else {
                            Value::Str(s)
                        }
                    }
                    Ok(s) => Value::Bytes(s.into_bytes()),
                    Err(e) => Value::Bytes(e.into_bytes()),
                },
            };
            s.lines.push(Line::set(blob_names.display(&full), v));
        }
        sections.push(s);
    }
    Ok(Document { sections })
}

/// The text value of a field's bytes.
pub(crate) fn field_value(
    w: &World,
    f: &FieldDesc,
    bytes: &[u8],
    local: &BTreeMap<Entity, String>,
    refs: &[&AssetRef],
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
                    return Value::Asset {
                        path: r.path.clone(),
                        id: Some(AssetId { id: r.id }.to_string()),
                        part: (!r.part.is_empty()).then(|| r.part.clone()),
                    };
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

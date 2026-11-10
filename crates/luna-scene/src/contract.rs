//! Contract files: a module's data contract as a `contract` file, written by `luna.assets` to
//! `.luna-cache/contracts/<module>.luna` when the module loads, so files can be checked against
//! it while the module is not loaded. `luna.assets` lists what the files hold in blob
//! [`CONTRACTS_BLOB`] of its singleton, which the scene reader resolves names against after the
//! Registry's own descriptors.

use std::collections::BTreeMap;

use luna_app::ModuleExports;
use luna_ecs::{ComponentDesc, ComponentFlags, FieldHint, Registry};
use luna_format::{Document, Line, Op, Section, Value};
use serde_json::{Value as Json, json};

use crate::text::{field_value, is_word, kinds, read_field};

/// Blob on the `luna.assets` singleton listing what the contract files hold, one item per line:
/// `<module> component <full name> <descriptor map>`, `<module> blob <full name>`,
/// `<module> codec <blob full name>` and `<module> kind <kind> <component>`.
pub const CONTRACTS_BLOB: &str = "luna-scene::contracts";

/// Blob on the `luna.scene` singleton listing the blob codecs: one `blob codec` per line.
pub const CODECS_BLOB: &str = "luna-scene::codecs";

/// The registered codecs of `registry`: blob name and the codec's API table name.
pub(crate) fn codecs(registry: &Registry) -> Vec<(String, String)> {
    let text = luna_app::state_blob(registry, crate::SCENE, CODECS_BLOB).unwrap_or_default();
    String::from_utf8_lossy(text)
        .lines()
        .filter_map(|l| l.split_once(' '))
        .map(|(b, c)| (b.to_string(), c.to_string()))
        .collect()
}

fn name_value(s: &str) -> Value {
    if is_word(s) {
        Value::Word(s.into())
    } else {
        Value::Str(s.into())
    }
}

fn names(list: impl IntoIterator<Item = String>) -> Value {
    let mut list: Vec<String> = list.into_iter().collect();
    list.sort();
    Value::List(list.iter().map(|s| name_value(s)).collect())
}

fn hint_value(h: &FieldHint) -> Option<Value> {
    let pairs = |p: &[(String, u64)]| {
        let p = p.iter().map(|(n, v)| (n.clone(), Value::Int(*v as i64)));
        Value::Map(p.collect())
    };
    let (key, v) = match h {
        FieldHint::None => return None,
        FieldHint::Unit(u) => ("unit", Value::Word(u.name().into())),
        FieldHint::Values(p) => ("values", pairs(p)),
        FieldHint::Flags(p) => ("flags", pairs(p)),
        FieldHint::Color { linear } => (
            "color",
            Value::Word(["srgb", "linear"][*linear as usize].into()),
        ),
        FieldHint::Symbol => ("symbol", Value::Bool(true)),
    };
    Some(Value::Map(vec![(key.into(), v)]))
}

/// The `[component]` section of `desc`: size, alignment and flags as attributes, the fields as
/// `{name, kind, count, offset, default, hint}` maps.
fn component_section(registry: &Registry, desc: &ComponentDesc) -> Section {
    let default = desc.default_bytes();
    let fields = desc.fields.iter().map(|f| {
        let span = f.offset as usize..(f.offset + f.kind.size() * f.count) as usize;
        // A symbol's default is its number: names belong to the Registry that interned them.
        let mut plain = f.clone();
        if f.hint == FieldHint::Symbol {
            plain.hint = FieldHint::None;
        }
        let default = field_value(registry, &plain, &default[span], &BTreeMap::new(), &[]);
        let mut m = vec![
            ("name".to_string(), name_value(&f.name)),
            (
                "kind".into(),
                Value::Word(luna_app::reflect::kind_name(f.kind).into()),
            ),
            ("count".into(), Value::Int(f.count.into())),
            ("offset".into(), Value::Int(f.offset.into())),
            ("default".into(), default),
        ];
        m.extend(hint_value(&f.hint).map(|h| ("hint".to_string(), h)));
        Value::Map(m)
    });
    let mut attrs = vec![
        ("size".to_string(), Value::Int(desc.size.into())),
        ("align".into(), Value::Int(desc.align.into())),
    ];
    let flags: Vec<String> = ComponentFlags::NAMED
        .iter()
        .filter(|(f, _)| desc.flags.contains(*f))
        .map(|(_, n)| n.to_string())
        .collect();
    if !flags.is_empty() {
        attrs.push(("flags".into(), names(flags)));
    }
    Section {
        kind: "component".into(),
        name: Some(desc.name.clone()),
        attrs,
        lines: vec![Line::set("fields", Value::List(fields.collect()))],
        ..Section::default()
    }
}

/// The contract file of the module `exports` describes: its components, its blobs and which
/// of them have a codec, the data kinds whose component it owns, and the importers among the
/// API tables it provides, with their versions, extensions and settings components.
pub(crate) fn contract(
    registry: &Registry,
    exports: &ModuleExports,
    importers: &[crate::database::Importer],
) -> Document {
    let owned = &exports.owned;
    let mut header = Section {
        kind: "contract".into(),
        name: Some(exports.manifest.name.clone()),
        ..Section::default()
    };
    let codecs: Vec<String> = codecs(registry)
        .into_iter()
        .map(|(b, _)| b)
        .filter(|b| owned.blobs.contains(b))
        .collect();
    for (key, list) in [("blobs", owned.blobs.clone()), ("codecs", codecs)] {
        if !list.is_empty() {
            header.lines.push(Line::set(key, names(list)));
        }
    }
    let mut descs: Vec<&ComponentDesc> = owned
        .components
        .iter()
        .filter_map(|n| registry.component_desc(registry.component_id_by_name(n)?))
        .collect();
    descs.sort_by(|a, b| a.name.cmp(&b.name));
    let mut sections = vec![header];
    sections.extend(descs.into_iter().map(|d| component_section(registry, d)));
    for (kind, component) in kinds(registry) {
        if owned.components.contains(&component) {
            sections.push(Section {
                kind: "kind".into(),
                name: Some(kind),
                attrs: vec![("component".into(), name_value(&component))],
                ..Section::default()
            });
        }
    }
    let mut by_table: BTreeMap<(&str, u32, Option<&str>), Vec<String>> = BTreeMap::new();
    for i in importers {
        let apis = &exports.manifest.provides.apis;
        if apis.iter().any(|a| a.name == i.table) {
            by_table
                .entry((&i.table, i.version, i.settings.as_deref()))
                .or_default()
                .push(i.extension.clone());
        }
    }
    for ((table, version, settings), exts) in by_table {
        let mut attrs = vec![
            ("version".into(), Value::Int(version.into())),
            ("extensions".into(), names(exts)),
        ];
        if let Some(s) = settings {
            attrs.push(("settings".into(), name_value(s)));
        }
        sections.push(Section {
            kind: "importer".into(),
            name: Some(table.into()),
            attrs,
            ..Section::default()
        });
    }
    Document { sections }
}

fn to_json(v: &Value) -> Json {
    match v {
        Value::Bool(b) => json!(b),
        Value::Int(i) => json!(i),
        Value::Word(s) | Value::Str(s) => json!(s),
        Value::List(xs) | Value::Tuple(xs) => Json::Array(xs.iter().map(to_json).collect()),
        Value::Map(kv) => Json::Object(kv.iter().map(|(k, v)| (k.clone(), to_json(v))).collect()),
        v => json!(v.to_text()),
    }
}

/// The descriptor of component `name` from its contract map (`size`, `align`, `flags`,
/// `fields`); symbols in field defaults are interned in `w`.
pub(crate) fn descriptor(
    name: &str,
    map: &[(String, Value)],
    w: &mut Registry,
) -> Result<ComponentDesc, String> {
    let get = |k: &str| map.iter().find(|(key, _)| key == k).map(|(_, v)| v);
    let fields: &[Value] = match get("fields") {
        Some(Value::List(xs)) => xs,
        None => &[],
        Some(v) => return Err(format!("`fields` is a list of maps, not `{}`", v.to_text())),
    };
    let mut j = json!({ "name": name, "fields": [] });
    for (k, v) in map.iter().filter(|(k, _)| k != "fields") {
        j[k] = to_json(v);
    }
    let mut defaults = Vec::new();
    for f in fields {
        let Value::Map(kv) = f else {
            return Err(format!("a field is a map, not `{}`", f.to_text()));
        };
        let field: serde_json::Map<String, Json> = kv
            .iter()
            .filter(|(k, _)| k != "default")
            .map(|(k, v)| (k.clone(), to_json(v)))
            .collect();
        j["fields"]
            .as_array_mut()
            .unwrap()
            .push(Json::Object(field));
        defaults.push(kv.iter().find(|(k, _)| k == "default").map(|(_, v)| v));
    }
    let mut desc = luna_app::reflect::parse_descriptor(&j).map_err(|e| e.0)?;
    let mut row = vec![0; desc.size as usize];
    for (f, v) in desc.fields.iter().zip(defaults) {
        if f.offset + f.kind.size() * f.count > desc.size {
            return Err(format!("component `{name}` has a field outside its size"));
        }
        if let Some(v) = v {
            read_field(w, &desc, f, v, &mut row, &BTreeMap::new(), &mut Vec::new())?;
        }
    }
    desc.default = row;
    Ok(desc)
}

/// The module a contract file describes and its lines for [`CONTRACTS_BLOB`]; an error for a
/// file that is no valid contract.
pub(crate) fn index(doc: &Document) -> Result<(String, Vec<String>), String> {
    let header = doc
        .sections
        .first()
        .filter(|s| s.kind == "contract")
        .ok_or("a contract file starts with `[contract <module>]`")?;
    let module = header.name.clone().ok_or("`[contract]` names its module")?;
    let word = |v: &Value| match v {
        Value::Word(s) | Value::Str(s) => Ok(s.clone()),
        v => Err(format!("`{}` is no name", v.to_text())),
    };
    let set = |l: &Line| match &l.op {
        Op::Set(v) => Ok(v.clone()),
        _ => Err(format!("`{}` needs a value", l.key)),
    };
    let mut lines = Vec::new();
    for l in &header.lines {
        let what = match l.key.as_str() {
            "blobs" => "blob",
            "codecs" => "codec",
            k => return Err(format!("a contract has no field `{k}`")),
        };
        let Value::List(xs) = set(l)? else {
            return Err(format!("`{}` is a list of names", l.key));
        };
        for x in &xs {
            lines.push(format!("{module} {what} {}", word(x)?));
        }
    }
    let mut scratch = Registry::new();
    for s in &doc.sections[1..] {
        let name = s
            .name
            .clone()
            .ok_or(format!("`[{}]` needs a name", s.kind))?;
        match s.kind.as_str() {
            "component" => {
                let mut map = s.attrs.clone();
                for l in &s.lines {
                    map.push((l.key.clone(), set(l)?));
                }
                descriptor(&name, &map, &mut scratch)
                    .map_err(|e| format!("component `{name}`: {e}"))?;
                let map = Value::Map(map).to_text();
                lines.push(format!("{module} component {name} {map}"));
            }
            "kind" => {
                let component = s.attrs.iter().find(|(k, _)| k == "component");
                let component = component.ok_or(format!("kind `{name}` needs `component=`"))?;
                lines.push(format!("{module} kind {name} {}", word(&component.1)?));
            }
            "importer" => {}
            k => return Err(format!("a contract file has no `[{k}]` sections")),
        }
    }
    Ok((module, lines))
}

/// What the contract files list beyond the components and blobs of `registry`, from
/// [`CONTRACTS_BLOB`] of `registry`.
#[derive(Default)]
pub(crate) struct Contracts<'w> {
    /// Full name and descriptor map text.
    components: Vec<(&'w str, &'w str)>,
    blobs: Vec<&'w str>,
    codecs: Vec<&'w str>,
    kinds: Vec<(&'w str, &'w str)>,
}

impl<'w> Contracts<'w> {
    pub(crate) fn of(registry: &'w Registry) -> Contracts<'w> {
        let mut c = Contracts::default();
        let Some(text) = luna_app::state_blob(registry, crate::ASSETS, CONTRACTS_BLOB) else {
            return c;
        };
        for line in std::str::from_utf8(text).unwrap_or_default().lines() {
            let mut it = line.splitn(4, ' ').skip(1);
            match (it.next(), it.next(), it.next()) {
                // What the Registry knows it describes itself.
                (Some("component"), Some(name), Some(map))
                    if registry.component_id_by_name(name).is_none() =>
                {
                    c.components.push((name, map))
                }
                (Some("blob"), Some(name), None) if registry.blob_id(name).is_none() => {
                    c.blobs.push(name)
                }
                (Some("codec"), Some(name), None) => c.codecs.push(name),
                (Some("kind"), Some(kind), Some(component)) => c.kinds.push((kind, component)),
                _ => {}
            }
        }
        c
    }

    pub(crate) fn components(&self) -> impl Iterator<Item = &'w str> + '_ {
        self.components.iter().map(|c| c.0)
    }

    pub(crate) fn blobs(&self) -> impl Iterator<Item = &'w str> + '_ {
        self.blobs.iter().copied()
    }

    pub(crate) fn kinds(&self) -> impl Iterator<Item = (&'w str, &'w str)> + '_ {
        self.kinds.iter().copied()
    }

    pub(crate) fn has_codec(&self, blob: &str) -> bool {
        self.codecs.contains(&blob)
    }

    /// The descriptor of component `name` as its contract file gives it.
    pub(crate) fn descriptor(&self, name: &str, w: &mut Registry) -> Result<ComponentDesc, String> {
        let (_, map) = self
            .components
            .iter()
            .find(|c| c.0 == name)
            .ok_or_else(|| format!("no contract lists `{name}`"))?;
        match Value::parse_one(map) {
            Ok(Value::Map(map)) => descriptor(name, &map, w),
            _ => Err(format!("the contract of `{name}` is no map")),
        }
    }
}

/// Contract files below a project root.
pub(crate) mod files {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    fn dir(root: &str) -> PathBuf {
        Path::new(root).join(".luna-cache").join("contracts")
    }

    /// The index lines of every contract file below `root`; files that are no valid contract
    /// are skipped with a message, since the module's next load writes them again.
    pub(crate) fn read_all(root: &str) -> Vec<(String, Vec<String>)> {
        let Ok(entries) = std::fs::read_dir(dir(root)) else {
            return Vec::new();
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "luna"))
            .collect();
        paths.sort();
        let mut out = Vec::new();
        for p in paths {
            let read = std::fs::read_to_string(&p).map_err(|e| e.to_string());
            let doc = read.and_then(|t| luna_format::parse(&t).map_err(|e| e.to_string()));
            match doc.and_then(|d| super::index(&d)) {
                Ok(found) => out.push(found),
                Err(e) => eprintln!("skipping contract file {}: {e}", p.display()),
            }
        }
        out
    }

    /// Writes `text` as the contract file of `module` unless it already holds it. Nothing is
    /// written when `root` is not a directory. The file is written whole under a temporary
    /// name and renamed, so a reader never sees half of it.
    pub(crate) fn write(root: &str, module: &str, text: &str) -> std::io::Result<()> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        if !Path::new(root).is_dir() {
            return Ok(());
        }
        let path = dir(root).join(format!("{module}.luna"));
        if std::fs::read_to_string(&path).is_ok_and(|t| t == text) {
            return Ok(());
        }
        std::fs::create_dir_all(dir(root))?;
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let tmp = dir(root).join(format!(".{module}.{}.{n}.tmp", std::process::id()));
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &path)
    }
}

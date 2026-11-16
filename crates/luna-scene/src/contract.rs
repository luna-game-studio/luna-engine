//! Contract files: a module's data contract as JSON, written by `luna.assets` to
//! `.luna-cache/contracts/<module>.json` when the module loads, so files can be checked against
//! it while the module is not loaded. `luna.assets` lists what the files hold in blob
//! [`CONTRACTS_BLOB`] of its singleton, which the scene reader resolves names against after the
//! Registry's own descriptors.

use std::collections::BTreeMap;

use luna_app::{Build, CapabilityDesc, ModuleExports, NotLoadedDocs};
use luna_data::{Item, Table, Value};
use luna_ecs::{ComponentDesc, FieldHint, Registry};
use serde_json::{Value as Json, json};

use crate::text::{Targets, field_value, kinds, read_field};

/// Blob on the `luna.assets` singleton listing what the contract files hold, one item per line:
/// `<module> component <full name> <descriptor as compact JSON>`, `<module> blob <full name>`,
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

fn sorted(mut list: Vec<String>) -> Json {
    list.sort();
    json!(list)
}

/// The JSON of `desc` in a contract file: its descriptor ([`luna_app::reflect::describe`],
/// whose `default` a script's types take) with each field's default as a value of the data
/// model, as entity files write it.
fn component(registry: &Registry, desc: &ComponentDesc) -> Json {
    let mut j = luna_app::reflect::describe(desc);
    let default = desc.default_bytes();
    for (f, out) in desc.fields.iter().zip(j["fields"].as_array_mut().unwrap()) {
        let span = f.offset as usize..(f.offset + f.kind.size() * f.count) as usize;
        // A symbol's default is its number: names belong to the Registry that interned them.
        let mut plain = f.clone();
        if f.hint == FieldHint::Symbol {
            plain.hint = FieldHint::None;
        }
        let default = field_value(registry, &plain, &default[span], &BTreeMap::new(), &[]);
        out["default"] = default.to_json();
    }
    // A default that is not finite is null in the descriptor's default; it takes the value its
    // field writes ("nan", "inf" or "-inf") instead.
    let fields: Vec<(String, Json)> = (j["fields"].as_array().unwrap().iter())
        .map(|f| {
            (
                f["name"].as_str().unwrap().to_string(),
                f["default"].clone(),
            )
        })
        .collect();
    if let Some(Json::Object(d)) = j.get_mut("default") {
        for (name, field) in fields {
            let has_null =
                |v: &Json| v.is_null() || v.as_array().is_some_and(|a| a.iter().any(Json::is_null));
            if d.get(&name).is_some_and(has_null) {
                d.insert(name, field);
            }
        }
    }
    j
}

/// `d` as `luna_describe` gives it, without the keys it leaves null: the data model has no null.
fn described(d: &CapabilityDesc) -> Json {
    fn no_nulls(v: &mut Json) {
        match v {
            Json::Object(o) => {
                o.retain(|_, v| !v.is_null());
                o.values_mut().for_each(no_nulls);
            }
            Json::Array(a) => a.iter_mut().for_each(no_nulls),
            _ => {}
        }
    }
    let mut j = d.to_json();
    no_nulls(&mut j);
    j
}

/// The contract file of the module `exports` describes, as JSON: its components, its channels
/// (record, capacity and payload bound), its blobs and which of them have a codec, the data
/// kinds whose component it owns, the descriptions of the API tables it provides, and the
/// importers among them, with their versions, extensions and settings components. A script's
/// types come from the components, channels and tables of the modules it imports. Its docs are
/// found through `docs`, the directory its doc files were read from (a hot or script module's
/// relative to project root `root`), joined with these descriptors and `capabilities`, its
/// capabilities' descriptors; the file holds no doc text of its own.
pub(crate) fn contract(
    registry: &Registry,
    exports: &ModuleExports,
    importers: &[crate::database::Importer],
    root: &str,
) -> String {
    let owned = &exports.owned;
    let codecs: Vec<String> = codecs(registry)
        .into_iter()
        .map(|(b, _)| b)
        .filter(|b| owned.blobs.contains(b))
        .collect();
    let mut descs: Vec<&ComponentDesc> = owned
        .components
        .iter()
        .filter_map(|n| registry.component_desc(registry.component_id_by_name(n)?))
        .collect();
    descs.sort_by(|a, b| a.name.cmp(&b.name));
    let kinds: Vec<Json> = kinds(registry)
        .into_iter()
        .filter(|(_, c)| owned.components.contains(c))
        .map(|(kind, component)| json!({ "kind": kind, "component": component }))
        .collect();
    let mut by_table: BTreeMap<(&str, u32, Option<&str>), Vec<String>> = BTreeMap::new();
    for i in importers {
        let apis = &exports.manifest.provides.apis;
        if apis.contains_key(&i.table) {
            by_table
                .entry((&i.table, i.version, i.settings.as_deref()))
                .or_default()
                .push(i.extension.clone());
        }
    }
    let importers: Vec<Json> = by_table
        .into_iter()
        .map(|((table, version, settings), exts)| {
            let mut j = json!({ "table": table, "version": version, "extensions": sorted(exts) });
            if let Some(s) = settings {
                j["settings"] = json!(s);
            }
            j
        })
        .collect();
    let mut channels: Vec<Json> = (owned.channels.iter())
        .filter_map(|n| registry.channel_desc(registry.channel_id(n)?))
        .map(|d| {
            let mut j = luna_app::reflect::describe_channel(d);
            j["name"] = json!(d.record.name);
            j
        })
        .collect();
    channels.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    let mut apis = exports.apis.clone();
    apis.sort_by(|a, b| a["api"]["name"].as_str().cmp(&b["api"]["name"].as_str()));
    let mut capabilities = exports.capabilities.clone();
    capabilities.sort_by(|a, b| a.id.cmp(&b.id));
    let build = exports.manifest.build;
    let docs = exports.docs.as_deref().map(|d| match build {
        Build::Native | Build::Script => {
            let d = std::path::Path::new(d);
            d.strip_prefix(root).unwrap_or(d).display().to_string()
        }
        _ => d.to_string(),
    });
    let mut file = json!({
        "contract": exports.manifest.name,
        "components": descs.into_iter().map(|d| component(registry, d)).collect::<Vec<_>>(),
        "channels": channels,
        "apis": apis,
        "blobs": sorted(owned.blobs.clone()),
        "codecs": sorted(codecs),
        "kinds": kinds,
        "importers": importers,
        "build": build,
        "capabilities": capabilities.iter().map(described).collect::<Vec<_>>(),
    });
    if let Some(docs) = docs {
        file["docs"] = json!(docs);
    }
    let mut text = serde_json::to_string_pretty(&file).unwrap();
    text.push('\n');
    text
}

/// The descriptor of component `name` from its contract JSON (`size`, `align`, `flags`,
/// `fields` with their defaults as model values); symbols in field defaults are interned in
/// `w`.
pub(crate) fn descriptor(
    name: &str,
    item: &Item,
    w: &mut Registry,
) -> Result<ComponentDesc, String> {
    let mut j = item.to_json();
    j["name"] = json!(name);
    // The descriptor's own default is the script's; entity files take the fields'.
    j.as_object_mut().map(|o| o.remove("default"));
    let mut defaults = Vec::new();
    for f in j["fields"].as_array_mut().into_iter().flatten() {
        defaults.push(f.as_object_mut().and_then(|f| f.remove("default")));
    }
    let mut desc = luna_app::reflect::parse_descriptor(&j).map_err(|e| e.0)?;
    let mut row = vec![0; desc.size as usize];
    let names = BTreeMap::new();
    let mut refs = Vec::new();
    for (k, (f, v)) in desc.fields.iter().zip(defaults).enumerate() {
        if f.offset + f.kind.size() * f.count > desc.size {
            return Err(format!("component `{name}` has a field outside its size"));
        }
        let Some(v) = v else { continue };
        let v = luna_data::json::from_value(&v).map_err(|e| e[0].to_string())?;
        let mut targets = Targets {
            names: &names,
            refs: &mut refs,
            ids: &|_| None,
        };
        let ptr = format!("/fields/{k}/default");
        read_field(w, &desc, f, &v, &|| ptr.clone(), &mut row, &mut targets)
            .map_err(|e| e.to_string())?;
    }
    desc.default = row;
    Ok(desc)
}

/// The module contract file `file` describes and its lines for [`CONTRACTS_BLOB`]; an error for
/// a file that is no valid contract.
pub(crate) fn index(file: &Item) -> Result<(String, Vec<String>), String> {
    let top = file.as_table().ok_or("a contract file is a JSON object")?;
    let module = top
        .get("contract")
        .and_then(Item::as_str)
        .ok_or("a contract file names its module in `contract`")?
        .to_string();
    let list = |key: &str| -> Result<&[Item], String> {
        match top.get(key).map(|v| &v.value) {
            None => Ok(&[]),
            Some(Value::Array(a)) => Ok(a),
            Some(_) => Err(format!("`{key}` is an array")),
        }
    };
    let name = |v: &Item| {
        v.as_str()
            .map(str::to_string)
            .ok_or("a name is a string".to_string())
    };
    let mut lines = Vec::new();
    for (key, what) in [("blobs", "blob"), ("codecs", "codec")] {
        for x in list(key)? {
            lines.push(format!("{module} {what} {}", name(x)?));
        }
    }
    let mut scratch = Registry::new();
    for c in list("components")? {
        let t: &Table = c.as_table().ok_or("a component is an object")?;
        let full = t
            .get("name")
            .map(name)
            .ok_or("a component has a `name`")??;
        descriptor(&full, c, &mut scratch).map_err(|e| format!("component `{full}`: {e}"))?;
        lines.push(format!(
            "{module} component {full} {}",
            luna_data::json::write(c)
        ));
    }
    for k in list("kinds")? {
        let t = k.as_table().ok_or("a kind is an object")?;
        let (Some(kind), Some(component)) = (
            t.get("kind").and_then(Item::as_str),
            t.get("component").and_then(Item::as_str),
        ) else {
            return Err("a kind has `kind` and `component`".into());
        };
        lines.push(format!("{module} kind {kind} {component}"));
    }
    Ok((module, lines))
}

/// The docs of the module contract file `file` describes, for a docs store while the module is
/// not loaded: its docs directory (a hot or script module's below project root `root`, a
/// static module's under the docs root) and its descriptors. A directory that is not a relative
/// path staying inside its root is not read; descriptors that do not parse are left out.
pub(crate) fn docs(file: &Json, root: &str) -> NotLoadedDocs {
    let list = |key: &str| file[key].as_array().cloned().unwrap_or_default();
    // A field's own default is not the descriptor's; the docs need neither.
    let plain = |d: &Json| {
        let mut d = d.clone();
        d.as_object_mut().map(|o| o.remove("default"));
        luna_app::reflect::parse_descriptor(&d).ok()
    };
    let under_docs_root = !matches!(file["build"].as_str(), Some("native" | "script"));
    let inside = |d: &&str| {
        let mut parts = std::path::Path::new(d).components().peekable();
        parts.peek().is_some() && parts.all(|c| matches!(c, std::path::Component::Normal(_)))
    };
    let dir = file["docs"]
        .as_str()
        .filter(inside)
        .map(|d| match under_docs_root {
            true => d.into(),
            false => std::path::Path::new(root).join(d),
        });
    NotLoadedDocs {
        dir,
        under_docs_root,
        components: list("components").iter().filter_map(plain).collect(),
        channels: (list("channels").iter())
            .filter_map(|c| plain(&c["record"]))
            .collect(),
        apis: list("apis"),
        capabilities: (list("capabilities").iter())
            .filter_map(|c| CapabilityDesc::from_json(c).ok())
            .collect(),
    }
}

/// What the contract files list beyond the components and blobs of `registry`, from
/// [`CONTRACTS_BLOB`] of `registry`.
#[derive(Default)]
pub(crate) struct Contracts<'w> {
    /// Full name and descriptor JSON.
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
        match luna_data::json::parse(map) {
            Ok(item) => descriptor(name, &item, w),
            Err(_) => Err(format!("the contract of `{name}` is no JSON object")),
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

    /// One contract file as [`read_all`] reads it: its module, its index lines, its docs and
    /// the module's build (`static`, `native`, `script` or `linked`).
    pub(crate) type Read = (String, Vec<String>, luna_app::NotLoadedDocs, String);

    /// The index lines and docs of every contract file below `root`; files that are no valid
    /// contract are skipped with a message, since the module's next load writes them again.
    pub(crate) fn read_all(root: &str) -> Vec<Read> {
        let Ok(entries) = std::fs::read_dir(dir(root)) else {
            return Vec::new();
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        paths.sort();
        let mut out = Vec::new();
        for p in paths {
            let read = std::fs::read_to_string(&p).map_err(|e| e.to_string());
            let parsed =
                read.and_then(|t| luna_data::json::parse(&t).map_err(|e| e[0].to_string()));
            let found = parsed.and_then(|f| {
                let build = f.as_table().and_then(|t| t.get("build")?.as_str());
                let build = build.unwrap_or("static").to_string();
                Ok((super::index(&f)?, super::docs(&f.to_json(), root), build))
            });
            match found {
                Ok(((module, lines), docs, build)) => out.push((module, lines, docs, build)),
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
        let path = dir(root).join(format!("{module}.json"));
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

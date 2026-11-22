//! The import pipeline of `luna.assets`. A source and its description `<source>.import`
//! (its kind table `[import]` with `id`, `importer`, `preset` and the importer's settings
//! component, `when` tables for builds, then `[[entity]]` entries over the importer's output)
//! become an asset entity: the settings resolve in a fixed order, the importer's `scan` names the
//! dependencies, the importer's output is cached below `.luna-cache/imports/` under a key of
//! everything it depends on, the entries apply after every import or cache hit, and the watch
//! system imports again what changed.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use luna_app::{ApiRegistry, CapError};
use luna_data::{Diagnostic, Item, Pos, Table, Value as Model};
use luna_ecs::{Entity, Registry, SNAPSHOT_FORMAT};

use crate::asset_ref::AssetRef;
use crate::assets::{
    ASSETS, Asset, AssetSettings, DEPS_BLOB, IMPORT_ERROR_BLOB, Import, KEEP_CHARS_BLOB,
    SOURCE_BLOB,
};
use crate::database::{
    self, Database, Importer, Shared, Watched, find, held, load_asset, load_file, load_path, lock,
    normalize, read, stat_of,
};
use crate::index::{self, fnv1a_128};
use crate::scene::{AssetId, Name, load_into, resolve_refs, root_of, save, spawn_tree};
use crate::{Empty, cache};

/// The end of an import description's name: `<source>.import`.
pub(crate) const DESCRIPTION: &str = ".import";

/// The description of source `path`.
pub(crate) fn description_path(path: &str) -> String {
    format!("{path}{DESCRIPTION}")
}

/// What an import description says, its kind table's `when` tables resolved.
struct Description {
    id: Option<u64>,
    /// The importer's name: its table's without the `.v<n>` suffix.
    importer: Option<String>,
    /// The preset's id and path.
    preset: Option<(u64, String)>,
    /// The kind table's other keys: the importer's settings component.
    settings: Table,
    /// The entries over the importer's output.
    entries: Vec<Item>,
}

/// INVALID listing `errors` of `file`, one per line as `file:line:col: message`.
fn errors_in(file: &str, errors: &[Diagnostic]) -> CapError {
    let lines: Vec<String> = errors.iter().map(|e| format!("{file}:{e}")).collect();
    CapError::InvalidArgs(lines.join("\n"))
}

/// INVALID naming `file` and the position of what is wrong in it.
fn invalid(file: &str, at: Pos, message: impl Into<String>) -> CapError {
    errors_in(file, &[Diagnostic::new(at, message)])
}

/// TOML `text` of `file`, a file of kind `kind` (`import` or `preset`): its kind table with its
/// `when` tables resolved for `tags`, and its entries. An import description holds its kind
/// table and `[[entity]]` tables, a preset its kind table only.
fn kind_file(
    file: &str,
    text: &str,
    kind: &str,
    tags: &[String],
) -> Result<(Table, Vec<Item>), CapError> {
    let item = database::parse_toml(text).map_err(|e| errors_in(file, &e))?;
    index::check_kind(kind, &item).map_err(|e| errors_in(file, &[e]))?;
    let top = item.as_table().expect("a TOML file is a table");
    let mut entries = Vec::new();
    for (k, v) in top.iter() {
        match (k.name.as_str(), &v.value) {
            (name, _) if name == kind => {}
            ("entity", Model::Array(a)) if kind == "import" => entries = a.clone(),
            ("entity", _) if kind == "import" => {
                let m = "`entity` is an array of tables: write [[entity]]";
                return Err(invalid(file, k.at, m));
            }
            (other, _) => {
                let holds = match kind {
                    "import" => "[import] and [[entity]] tables",
                    _ => "[preset] only",
                };
                let m = format!("{file} holds {holds}; `{other}` is neither");
                return Err(invalid(file, k.at, m));
            }
        }
    }
    let table = top.get(kind).expect("checked to be there");
    let resolved = luna_data::when::resolve(table, tags).map_err(|e| errors_in(file, &e))?;
    match resolved.value {
        Model::Table(t) => Ok((t, entries)),
        _ => Err(invalid(file, table.at, format!("[{kind}] is a table"))),
    }
}

/// Import description `file`, its `when` tables resolved for `tags`; `ids` gives the id of a
/// path-only `preset` reference.
fn description(
    file: &str,
    text: &str,
    tags: &[String],
    ids: &dyn Fn(&str) -> Option<u64>,
) -> Result<Description, CapError> {
    let (mut t, entries) = kind_file(file, text, "import", tags)?;
    let id = match t.remove("id") {
        None => None,
        Some(v) => match v.as_str().map(luna_data::AssetId::parse) {
            Some(Ok(id)) => Some(id.bits()),
            Some(Err(e)) => return Err(invalid(file, v.at, e.message)),
            None => return Err(invalid(file, v.at, "`id` is a string of 10 characters")),
        },
    };
    let importer = match t.remove("importer") {
        None => None,
        Some(v) => match v.as_str() {
            Some(name) => Some(name.to_string()),
            None => {
                return Err(invalid(
                    file,
                    v.at,
                    "`importer` is the importer's name, a string",
                ));
            }
        },
    };
    let preset = match t.remove("preset") {
        None => None,
        Some(v) => {
            let r =
                crate::text::asset_ref(&v, "preset", ids).map_err(|m| invalid(file, v.at, m))?;
            Some((r.id, r.path))
        }
    };
    Ok(Description {
        id,
        importer,
        preset,
        settings: t,
        entries,
    })
}

/// `fields` with `more` written over it; the first table is taken whole, so its keys keep their
/// positions for messages.
fn merge(fields: &mut Option<Table>, more: &Table) {
    match fields {
        None => *fields = Some(more.clone()),
        Some(f) => {
            for (k, v) in more.iter() {
                f.insert(k.name.clone(), v.clone());
            }
        }
    }
}

/// The fields `table` (a kind table's settings) sets: the fields of `component`, by its full or
/// short name. Any other key is an error naming the component.
fn fields_of(component: &str, table: &Table, file: &str) -> Result<Table, CapError> {
    let short = component.rsplit("::").next().unwrap_or(component);
    let mut fields = None;
    for (k, v) in table.iter() {
        if k.name != component && k.name != short {
            let m = format!(
                "an import's settings are the fields of `{component}`; `{}` is none",
                k.name
            );
            return Err(invalid(file, k.at, m));
        }
        let Some(t) = v.as_table() else {
            let m = format!(
                "`{}` is a component: write it as a table, `{short} = {{ … }}`",
                k.name
            );
            return Err(invalid(file, v.at, m));
        };
        merge(&mut fields, t);
    }
    Ok(fields.unwrap_or_default())
}

/// A scratch entity holding the importer's settings component with `fields` written over its
/// default, and the component's bytes.
fn read_settings(
    registry: &mut Registry,
    component: &str,
    fields: &Table,
    file: &str,
) -> Result<(Entity, Vec<u8>), CapError> {
    let Some(id) = registry.component_id_by_name(component) else {
        return Err(CapError::NotFound(format!(
            "the settings component `{component}` is not registered"
        )));
    };
    let mut root = Table::new();
    root.insert(component, Item::new(Model::Table(fields.clone())));
    let mut model = Table::new();
    model.insert("scene", Item::new(Model::Table(root)));
    let model = Item::new(Model::Table(model));
    let codecs = crate::api::codecs(registry);
    let scene = crate::text::read_scene(registry, &model, &codecs, &|_| None)
        .map_err(|errors| errors_in(file, &errors))?;
    let loaded = spawn_tree(registry, &scene).map_err(|e| CapError::Failed(e.to_string()))?;
    let e = loaded[0];
    let desc = registry.component_desc(id).unwrap().clone();
    if !registry.has(e, id) {
        registry
            .insert_raw(e, &[(id, &desc.default_bytes())])
            .map_err(|err| CapError::Failed(err.to_string()))?;
    }
    // SAFETY: the row holds `desc.size` bytes of this component.
    let row =
        unsafe { std::slice::from_raw_parts(registry.get_raw(e, id).unwrap(), desc.size as usize) };
    Ok((e, row.to_vec()))
}

/// A scratch entity holding resolved settings, and the settings component's bytes.
type Settings = Option<(Entity, Vec<u8>)>;

/// The settings of the preset with id `id` (found by `hint` when the index lacks it) for
/// `importer`, its `when` tables resolved, read alone first so its errors name its file; and its
/// path. `file` names the file whose `preset` names it.
fn preset_settings(
    registry: &mut Registry,
    db: &Shared,
    importer: &Importer,
    (id, hint): (u64, String),
    file: &str,
) -> Result<(Table, String), CapError> {
    let path = lock(db).path_of(id).map_or(hint, str::to_string);
    let root = lock(db).root.clone();
    if index::kind_of_name(&path) != Some("preset") {
        return Err(CapError::InvalidArgs(format!(
            "{file}: `preset` names `{path}`, which is no preset (`<name>.preset`)"
        )));
    }
    let bytes = read(&root, &path)?;
    let text = String::from_utf8_lossy(&bytes);
    let (mut t, _) = kind_file(&path, &text, "preset", &luna_app::tags(registry))?;
    t.remove("id");
    if t.remove("importer").as_ref().and_then(Item::as_str) != Some(importer.name()) {
        return Err(CapError::InvalidArgs(format!(
            "{file}: `{path}` is no preset of the importer `{}`",
            importer.name()
        )));
    }
    check_alone(registry, importer, &t, &path)?;
    Ok((t, path))
}

/// Reads `settings`, a kind table's settings in `file`, as the importer's alone, so their
/// errors name `file`.
fn check_alone(
    registry: &mut Registry,
    importer: &Importer,
    settings: &Table,
    file: &str,
) -> Result<(), CapError> {
    let Some(component) = &importer.settings else {
        return match settings.iter().next() {
            Some((k, _)) => {
                let m = format!("the importer `{}` takes no settings", importer.name());
                Err(invalid(file, k.at, m))
            }
            None => Ok(()),
        };
    };
    let fields = fields_of(component, settings, file)?;
    let (e, _) = read_settings(registry, component, &fields, file)?;
    registry.despawn(e);
    Ok(())
}

/// The resolved settings of an import: the settings component's default, then the project's
/// (or the package's) `[importer."<name>"]` table (its preset's settings, then its own), then the
/// description's preset's, then the description's, each with the `when` tables of the active
/// tags resolved in its own file and each merging the component's fields over the ones before;
/// on a scratch entity, with their bytes; none for an importer without settings. Also the
/// description's preset's path.
fn settings(
    registry: &mut Registry,
    db: &Shared,
    importer: &Importer,
    desc: Option<&Description>,
    file: &str,
) -> Result<(Settings, Option<String>), CapError> {
    let mut layers = Vec::new();
    let (defaults, from) = importer_defaults(registry, db, importer.name())?;
    if let Some((preset, own)) = defaults {
        if let Some(p) = preset {
            layers.push(preset_settings(registry, db, importer, p, &from)?.0);
        }
        check_alone(registry, importer, &own, &from)?;
        layers.push(own);
    }
    let mut preset = None;
    if let Some(p) = desc.and_then(|d| d.preset.clone()) {
        let (found, path) = preset_settings(registry, db, importer, p, file)?;
        layers.push(found);
        preset = Some(path);
    }
    if let Some(d) = desc {
        check_alone(registry, importer, &d.settings, file)?;
        layers.push(d.settings.clone());
    }
    let Some(component) = &importer.settings else {
        return Ok((None, preset));
    };
    let mut fields = None;
    for layer in &layers {
        merge(&mut fields, &fields_of(component, layer, file)?);
    }
    let read = read_settings(registry, component, &fields.unwrap_or_default(), file)?;
    Ok((Some(read), preset))
}

/// The `[importer."<name>"]` table that gives an importer's defaults, with the preset its
/// `preset` names, `when` tables resolved for the App's tags; and the file it is in: the package
/// being cooked, else the project.
#[allow(clippy::type_complexity)]
fn importer_defaults(
    registry: &Registry,
    db: &Shared,
    name: &str,
) -> Result<(Option<(Option<(u64, String)>, Table)>, String), CapError> {
    let (package, project) = {
        let d = lock(db);
        (d.package.clone(), d.project.clone())
    };
    let (file, from) = match package {
        Some((from, file)) => (Some(file), from),
        None => (project, "luna.project".to_string()),
    };
    let tags = luna_app::tags(registry);
    let table = file.map(|f| crate::assets::table_of(&f, "importer", name, &tags));
    let Some(mut table) = table
        .transpose()
        .map_err(|e| errors_in(&from, &e))?
        .flatten()
    else {
        return Ok((None, from));
    };
    let preset = match table.remove("preset") {
        None => None,
        Some(v) => {
            let ids = |p: &str| database::id_by_path(registry, p);
            let r =
                crate::text::asset_ref(&v, "preset", &ids).map_err(|m| invalid(&from, v.at, m))?;
            Some((r.id, r.path))
        }
    };
    Ok((Some((preset, table)), from))
}

/// What one import holds while it runs: the source entity with its dependencies, the settings
/// entity and the assets it handed in as dependencies.
#[derive(Default)]
struct Scratch {
    source: Option<Entity>,
    settings: Option<Entity>,
    assets: Vec<Entity>,
}

impl Scratch {
    fn drop(self, registry: &mut Registry) {
        for e in self.assets {
            let _ = registry.detach(e);
        }
        for e in [self.source, self.settings].into_iter().flatten() {
            registry.despawn(e);
        }
    }
}

/// Runs the importer's `scan`, if it has one, and hands each dependency in as a child of the
/// source: a file read with `Name` = its path as written and its bytes as blob
/// [`SOURCE_BLOB`], or an asset imported or loaded first. Adds each to `deps` as the line the
/// scan wrote and what it named held (a file's hash, an asset's key), and to the files to
/// watch.
#[allow(clippy::too_many_arguments)]
fn dependencies(
    registry: &mut Registry,
    db: &Shared,
    api: &luna_app::Api,
    path: &str,
    scratch: &mut Scratch,
    deps: &mut Vec<(String, Vec<u8>)>,
    files: &mut Vec<String>,
) -> Result<(), CapError> {
    let entries = api.description()["functions"]
        .as_array()
        .map_or(0, Vec::len);
    if entries < 2 {
        return Ok(());
    }
    let source = scratch.source.unwrap();
    let input = Import {
        asset: None,
        source: Some(source),
        settings: scratch.settings,
    };
    api.call::<Import, Empty>(1, ApiRegistry::Exclusive(registry), &input)
        .map_err(|s| {
            CapError::from_status(
                s,
                format!("the scan of `{}` failed on `{path}`", api.name()),
            )
        })?;
    let blob = registry.register_blob(DEPS_BLOB);
    let text = registry
        .blob(source, blob)
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    registry.remove_blob(source, blob);
    let dir = path.rsplit_once('/').map_or("", |d| d.0);
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let bad = || {
            CapError::Failed(format!(
                "the scan of `{}` on `{path}` wrote `{line}`, not `file <path>` or `asset <path>`",
                api.name()
            ))
        };
        let (kind, rel) = line.split_once(' ').ok_or_else(bad)?;
        let dep = normalize(&if dir.is_empty() {
            rel.to_string()
        } else {
            format!("{dir}/{rel}")
        })?;
        let held = match kind {
            "file" => {
                let root = lock(db).root.clone();
                let bytes = read(&root, &dep)?;
                let hash = fnv1a_128(&bytes).to_le_bytes().to_vec();
                let name = registry.intern(rel).0;
                let child = registry.spawn((Name { name },));
                let blob = registry.register_blob(SOURCE_BLOB);
                registry.set_blob(child, blob, bytes);
                registry.attach(child, source, None).unwrap();
                hash
            }
            "asset" => {
                let is_source = lock(db).is_source(&dep);
                let e = match is_source {
                    true => import(registry, db, &dep, None, None, false)?.0,
                    false => load_path(registry, &dep).map_err(CapError::Failed)?,
                };
                let k = registry.get::<Asset>(e).map_or([0; 4], |a| a.key);
                registry.attach(e, source, None).unwrap();
                scratch.assets.push(e);
                k.iter().flat_map(|w| w.to_le_bytes()).collect()
            }
            _ => return Err(bad()),
        };
        deps.push((line.to_string(), held));
        files.push(dep);
    }
    Ok(())
}

/// Applies the entries of a description to an importer's output, as a variant whose root is
/// `root`, and returns the binary scene of the result. The assets `from` and `use` name are
/// loaded first.
fn apply_parts(
    registry: &mut Registry,
    id: u64,
    output: &[u8],
    entries: &[Item],
    file: &str,
) -> Result<Vec<u8>, CapError> {
    database::load_named(registry, entries);
    let loaded = spawn_tree(registry, output).map_err(|e| CapError::Failed(e.to_string()))?;
    let tmp = root_of(registry, &loaded).map_err(|e| CapError::Failed(e.to_string()))?;
    let resolved = resolve_refs(registry, &loaded, &mut |w, i, h| load_asset(w, i, h));
    let result = match resolved {
        Ok(()) => {
            let codecs = crate::api::codecs(registry);
            crate::text::read_parts(registry, entries, id, tmp, &codecs)
                .map_err(|errors| errors_in(file, &errors))
        }
        Err(e) => Err(CapError::Failed(e.to_string())),
    };
    registry.despawn(tmp);
    result
}

/// The parts the entries replace with `use`: part path below the root and the asset.
pub(crate) fn used(registry: &Registry, entries: &[Item]) -> Vec<(String, AssetRef)> {
    let ids = |p: &str| database::id_by_path(registry, p);
    let used = entries.iter().filter_map(|e| {
        let t = e.as_table()?;
        let part = t.get("name")?.as_str()?.strip_prefix("root/")?;
        let to = crate::text::asset_ref(t.get("use")?, "use", &ids).ok()?;
        Some((part.to_string(), to))
    });
    used.collect()
}

/// The lowercase extension of `path`.
pub(crate) fn extension(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.')
        .map_or(String::new(), |(_, e)| e.to_ascii_lowercase())
}

/// What a caller wants of an import: the asset in the Registry, or the binary scene a cook
/// would write.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wanted {
    Asset,
    Scene,
}

/// What planning an import produced: everything either tail needs, and nothing that says which
/// tail runs. `output` is the imported scene, from the Import Cache or from the importer; it
/// is empty when `current`, which says the Registry already holds this very import of the
/// asset, so nothing was read or run.
struct Planned {
    id: u64,
    file: String,
    entries: Vec<Item>,
    existing: Option<Entity>,
    asset: Asset,
    output: Result<Vec<u8>, CapError>,
    from_cache: bool,
    current: bool,
    /// The files the import reads: the source, its description, its preset and dependencies.
    files: Vec<String>,
}

/// The key an importer's output is cached under: the hash of everything that output depends
/// on. That is the source's bytes, the importer's table and version, its settings component
/// with the resolved settings' bytes, each dependency (the line the scan wrote, and what it
/// named held: a file's hash, an asset's key), the characters a cook cuts it to, and the binary
/// scene format.
fn cache_key(
    source: &[u8],
    importer: &Importer,
    settings: Option<&[u8]>,
    deps: &[(String, Vec<u8>)],
    keep: Option<&str>,
) -> u128 {
    let mut key = fnv1a_128(source).to_le_bytes().to_vec();
    key.extend_from_slice(importer.table.as_bytes());
    key.push(0);
    key.extend_from_slice(&importer.version.to_le_bytes());
    if let (Some(component), Some(row)) = (&importer.settings, settings) {
        key.extend_from_slice(component.as_bytes());
        key.push(0);
        key.extend_from_slice(row);
    }
    for (line, held) in deps {
        key.extend_from_slice(line.as_bytes());
        key.push(0);
        key.extend_from_slice(held);
    }
    if let Some(keep) = keep {
        key.extend_from_slice(KEEP_CHARS_BLOB.as_bytes());
        key.push(0);
        key.extend_from_slice(keep.as_bytes());
        key.push(0);
    }
    key.extend_from_slice(&SNAPSHOT_FORMAT.to_le_bytes());
    fnv1a_128(&key)
}

/// The key of the asset an import makes, most significant word first: its cache key hashed
/// again with the model's hash of the entries, so the asset is up to date when its parts are
/// too, and a comment or a layout change in the description changes nothing.
fn asset_key(key: u128, entries: &[Item]) -> [u32; 4] {
    let mut whole = key.to_le_bytes().to_vec();
    if !entries.is_empty() {
        let entries = Item::new(Model::Array(entries.to_vec()));
        whole.extend_from_slice(&entries.hash().to_le_bytes());
    }
    let whole = fnv1a_128(&whole);
    [96, 64, 32, 0].map(|s| (whole >> s) as u32)
}

/// Whether the asset the Registry holds is this very import, so that neither the cache nor
/// the importer is asked for it: the caller wants the asset, forces nothing, and what is held
/// is `planned` (the same importer, version and key, and `READY`).
fn is_current(held: Option<&Asset>, planned: &Asset, force: bool, wanted: Wanted) -> bool {
    wanted == Wanted::Asset && !force && held == Some(planned)
}

fn source_root(db: &Database, path: &str) -> Result<String, CapError> {
    if db.is_source(path) {
        Ok(db.root.clone())
    } else {
        Err(CapError::InvalidArgs(format!(
            "`{path}` is not an import source"
        )))
    }
}

/// Imports source `path` (relative to the project root) through its description: `bytes`, else
/// the file, are imported by the importer the description names, with its resolved settings and
/// the dependencies its scan names, unless the asset or the import cache already holds that
/// import (or `force`); then the description's entries apply, and the result goes into
/// the asset's entities in place. A source without a description gets one natively (with `id`,
/// else a new id, and the extension's importer). Returns the asset and whether no importer ran.
pub(crate) fn import(
    registry: &mut Registry,
    db: &Shared,
    path: &str,
    bytes: Option<Vec<u8>>,
    id: Option<u64>,
    force: bool,
) -> Result<(Entity, bool), CapError> {
    let planned = plan(registry, db, path, bytes, id, force, Wanted::Asset, None)?;
    let Planned {
        id,
        file,
        entries,
        existing,
        asset,
        output,
        from_cache,
        current,
        ..
    } = planned;
    if let (true, Some(e)) = (current, existing) {
        return Ok((e, true));
    }
    let target = existing.unwrap_or_else(|| registry.spawn((AssetId { id },)));
    lock(db).record_loaded(id, target);
    let replaced = used(registry, &entries);
    lock(db).used.insert(id, replaced);
    let loaded = output
        .and_then(|output| match entries.is_empty() {
            true => Ok(output),
            false => apply_parts(registry, id, &output, &entries, &file),
        })
        .and_then(|scene| {
            load_into(registry, target, &scene, &mut |w, i, h| load_asset(w, i, h))
                .map_err(|e| CapError::Failed(format!("{path}: {e}")))
        });
    let mut asset = asset;
    if loaded.is_err() {
        asset.state = Asset::FAILED;
    }
    registry.insert(target, (AssetId { id }, asset));
    let (_, brought) = loaded?;
    crate::residency::loaded(registry, db, target, &brought);
    lock(db).remapped.remove(&id);
    Ok((target, from_cache))
}

/// Writes the payload of stub `target`, the import `id` of source `path`, back into its
/// entities. While the files it loaded from all have the size and time they had then, that is
/// the import cache's entry under the key it loaded under with its entries applied, and
/// no source is read or hashed; otherwise it is imported again ([`import`]).
pub(crate) fn reload(
    registry: &mut Registry,
    db: &Shared,
    id: u64,
    path: &str,
    target: Entity,
) -> Result<(), CapError> {
    let (root, unchanged) = {
        let d = lock(db);
        let root = source_root(&d, path)?;
        let w = d.watched.get(&id);
        let same = w.is_some_and(|w| w.files.iter().all(|(f, s)| stat_of(&d.root, f) == *s));
        (root, w.and_then(|w| w.cached.clone()).filter(|_| same))
    };
    let cached =
        unchanged.and_then(|(key, parts)| Some((key, cache::read(&root, id, key, false)?, parts)));
    let Some((key, output, entries)) = cached else {
        return import(registry, db, path, None, None, false).map(drop);
    };
    let scene = match entries.is_empty() {
        true => output,
        false => apply_parts(registry, id, &output, &entries, &description_path(path))?,
    };
    let (_, brought) = load_into(registry, target, &scene, &mut |w, i, h| load_asset(w, i, h))
        .map_err(|e| CapError::Failed(format!("{path}: {e}")))?;
    if let Some(a) = registry.get_mut::<Asset>(target) {
        a.state = Asset::READY;
        // It may have held a remap's payload, under that import's key.
        a.key = asset_key(key, &entries);
    }
    crate::residency::loaded(registry, db, target, &brought);
    Ok(())
}

/// The binary scene of source `path` imported as [`import`] does with the App's tags (the
/// import cache's entry when it holds the key), its entries applied, without touching
/// its asset entity; and whether an importer ran. With `keep`, the importer is handed those
/// characters in blob [`KEEP_CHARS_BLOB`] on the settings entity, to cut a font to.
pub(crate) fn cook(
    registry: &mut Registry,
    db: &Shared,
    path: &str,
    keep: Option<&str>,
) -> Result<(Vec<u8>, bool), CapError> {
    scene(registry, db, path, keep).map(|(scene, _, ran, _)| (scene, ran))
}

/// The binary scene of source `path` as [`cook`] gives it, for another asset to load with (a
/// remap), the `Asset` record of that import, which the other asset takes, and the files it
/// was read from with their size and time, which the other asset is watched by.
pub(crate) fn remapped(
    registry: &mut Registry,
    db: &Shared,
    path: &str,
) -> Result<(Vec<u8>, Asset, Watched), CapError> {
    scene(registry, db, path, None).map(|(scene, asset, _, watched)| (scene, asset, watched))
}

/// [`cook`]'s scene, the import's `Asset` record, whether an importer ran, and the files read.
fn scene(
    registry: &mut Registry,
    db: &Shared,
    path: &str,
    keep: Option<&str>,
) -> Result<(Vec<u8>, Asset, bool, Watched), CapError> {
    let planned = plan(registry, db, path, None, None, false, Wanted::Scene, keep)?;
    let Planned {
        id,
        file,
        entries,
        asset,
        output,
        from_cache,
        files,
        ..
    } = planned;
    let replaced = used(registry, &entries);
    lock(db).used.insert(id, replaced);
    let scene = output.and_then(|output| match entries.is_empty() {
        true => Ok(output),
        false => apply_parts(registry, id, &output, &entries, &file),
    })?;
    let root = lock(db).root.clone();
    let watched = Watched {
        path: path.to_string(),
        files: files
            .into_iter()
            .map(|f| (f.clone(), stat_of(&root, &f)))
            .collect(),
        cached: None,
    };
    Ok((scene, asset, !from_cache, watched))
}

/// The importer named by a source's description or extension. Packs use the extension.
pub(crate) fn importer_name(registry: &Registry, db: &Shared, path: &str) -> Option<String> {
    let root = {
        let d = lock(db);
        if let Some(entry) = d.mounts.iter().rev().find_map(|p| p.get_path(path)) {
            return match entry.kind {
                "import" => Some(d.importer_of(&extension(path))?.name().to_string()),
                _ => None,
            };
        }
        source_root(&d, path).ok()?
    };
    let file = description_path(path);
    let named = read(&root, &file).ok().and_then(|bytes| {
        let ids = |p: &str| database::id_by_path(registry, p);
        let text = String::from_utf8_lossy(&bytes);
        description(&file, &text, &luna_app::tags(registry), &ids)
            .ok()?
            .importer
    });
    named.or_else(|| Some(lock(db).importer_of(&extension(path))?.name().to_string()))
}

/// Plans the import of `path` unless it is being imported already: `asset` dependencies that
/// form a cycle are an error naming its files.
#[allow(clippy::too_many_arguments)]
fn plan(
    registry: &mut Registry,
    db: &Shared,
    path: &str,
    bytes: Option<Vec<u8>>,
    id: Option<u64>,
    force: bool,
    wanted: Wanted,
    keep: Option<&str>,
) -> Result<Planned, CapError> {
    let _importing = database::enter_import(db, path)?;
    let file = description_path(path);
    let (root, has_files) = {
        let d = lock(db);
        (source_root(&d, path)?, d.has_files())
    };
    let mut description_hash = None;
    let mut description_stat = stat_of(&root, &file);
    let desc = match read(&root, &file) {
        Ok(b) => {
            description_hash = Some(fnv1a_128(&b));
            let registry: &Registry = registry;
            let ids = |p: &str| database::id_by_path(registry, p);
            let tags = luna_app::tags(registry);
            Some(description(
                &file,
                &String::from_utf8_lossy(&b),
                &tags,
                &ids,
            )?)
        }
        Err(_) => None,
    };
    let importer = {
        let d = lock(db);
        let named = desc.as_ref().and_then(|d| d.importer.as_deref());
        let found = match named {
            Some(name) => d.importer_named(name),
            None => d.importer_of(&extension(path)),
        };
        let Some(found) = found else {
            let mut known: Vec<&str> = match named {
                Some(_) => d.importers.iter().map(Importer::name).collect(),
                None => d.importers.iter().map(|i| i.extension.as_str()).collect(),
            };
            known.sort();
            known.dedup();
            return Err(CapError::NotFound(match named {
                Some(name) => format!(
                    "`{file}` names the importer `{name}`, which is not registered; importers: {}",
                    known.join(", ")
                ),
                None => format!(
                    "no importer for `{path}`; extensions with one: {}",
                    known.join(", ")
                ),
            }));
        };
        found.clone()
    };
    let described = desc.as_ref().and_then(|d| d.id);
    if let (Some(a), Some(b)) = (described, id)
        && a != b
    {
        return Err(CapError::Conflict(format!(
            "`{file}` gives `{path}` the id {}, not {}",
            AssetId { id: a },
            AssetId { id: b }
        )));
    }
    let bytes = match bytes {
        Some(b) => b,
        None => read(&root, path)?,
    };
    let id = {
        let mut d = lock(db);
        let id = described
            .or(id)
            .unwrap_or_else(|| luna_data::AssetId::new_random(|b| d.path_of(b).is_some()).bits());
        if desc.is_none() && has_files && wanted == Wanted::Asset {
            let string = |s: String| Item::new(Model::String(s));
            let mut kind = Table::new();
            kind.insert("id", string(AssetId { id }.to_string()));
            kind.insert("importer", string(importer.name().to_string()));
            let mut new = Table::new();
            new.insert("import", Item::new(Model::Table(kind)));
            let text = index::write_toml(None, &new).map_err(CapError::Failed)?;
            database::write(&root, &file, text.as_bytes())?;
            description_hash = Some(fnv1a_128(text.as_bytes()));
            description_stat = stat_of(&root, &file);
        }
        if has_files && d.index.id(path, &d.data_kinds) != Some(id) {
            d.refresh(&file);
            d.save_index();
        }
        if d.index.id(path, &d.data_kinds) != Some(id) {
            d.imported.insert(id, path.to_string());
            d.revision += 1;
        }
        id
    };
    let api = luna_app::provided_api(registry, &importer.table).ok_or_else(|| {
        CapError::NotFound(format!("the importer `{}` is not provided", importer.table))
    })?;
    let (settings, preset) = settings(registry, db, &importer, desc.as_ref(), &file)?;
    let source = registry.spawn_empty();
    let blob = registry.register_blob(SOURCE_BLOB);
    registry.set_blob(source, blob, bytes.clone());
    let mut scratch = Scratch {
        source: Some(source),
        settings: settings.as_ref().map(|s| s.0),
        assets: Vec::new(),
    };
    if let Some(keep) = keep {
        let on = *scratch
            .settings
            .get_or_insert_with(|| registry.spawn_empty());
        let blob = registry.register_blob(KEEP_CHARS_BLOB);
        registry.set_blob(on, blob, keep.as_bytes().to_vec());
    }
    let mut dep = Vec::new();
    let mut files = vec![path.to_string(), file.clone()];
    files.extend(preset);
    let entries = desc.map_or(Vec::new(), |d| d.entries);
    let result =
        dependencies(registry, db, &api, path, &mut scratch, &mut dep, &mut files).map(|()| {
            let row = settings.as_ref().map(|s| s.1.as_slice());
            let key = cache_key(&bytes, &importer, row, &dep, keep);
            // A cook leaves the record alone: the asset stays loaded under its own key.
            if wanted == Wanted::Asset {
                let files = files.iter().map(|f| {
                    let stat = if f == &file {
                        description_stat
                    } else {
                        stat_of(&root, f)
                    };
                    (f.clone(), stat)
                });
                let watched = Watched {
                    path: path.to_string(),
                    files: files.collect(),
                    cached: Some((key, entries.clone())),
                };
                let mut d = lock(db);
                d.watched.insert(id, watched);
                if let Some(hash) = description_hash {
                    d.remember_file(registry, &file, None, hash);
                }
            }
            let asset = Asset {
                kind: registry.intern("import").0,
                importer: registry.intern(&importer.table).0,
                version: importer.version,
                key: asset_key(key, &entries),
                state: Asset::READY,
            };
            let existing = find(registry, id).or_else(|| held(registry, id));
            let now = existing.and_then(|e| registry.get::<Asset>(e));
            let current = is_current(now, &asset, force, wanted);
            let cached = (!force && !current)
                .then(|| cache::read(&root, id, key, keep.is_some()))
                .flatten();
            let from_cache = cached.is_some();
            let output = match cached {
                Some(output) => Ok(output),
                None if current => Ok(Vec::new()),
                None => {
                    let fresh = registry.spawn_empty();
                    let input = Import {
                        asset: Some(fresh),
                        source: Some(source),
                        settings: scratch.settings,
                    };
                    let ran =
                        api.call::<Import, Empty>(0, ApiRegistry::Exclusive(registry), &input);
                    let output = match ran {
                        Ok(_) => save(registry, fresh).map_err(|e| CapError::Failed(e.to_string())),
                        Err(s) => {
                            let why = registry.blob_id(IMPORT_ERROR_BLOB);
                            let why = why.and_then(|b| registry.blob(fresh, b));
                            let message = match why {
                                Some(why) => format!("{path}: {}", String::from_utf8_lossy(why)),
                                None => {
                                    format!("the importer `{}` failed on `{path}`", importer.name())
                                }
                            };
                            Err(CapError::from_status(s, message))
                        }
                    };
                    registry.despawn(fresh);
                    if let Ok(o) = &output
                        && has_files
                    {
                        cache::write(&root, id, key, keep.is_some(), o);
                    }
                    output
                }
            };
            Planned {
                id,
                file: file.clone(),
                entries: entries.clone(),
                existing,
                asset,
                output,
                from_cache,
                current,
                files: files.clone(),
            }
        });
    scratch.drop(registry);
    result
}

/// The system `luna.assets.watch`: every `AssetSettings.watch_ms` milliseconds (natively; 0
/// turns it off), it looks at the size and time of the files behind the loaded assets and
/// imports again, or reads again in place, each asset whose files changed; a stub waits until
/// it loads again.
pub(crate) fn watch(registry: &mut Registry, db: &Shared) {
    let settings = registry.find_singleton(ASSETS);
    let ms = settings
        .and_then(|s| registry.get::<AssetSettings>(s))
        .map_or(0, |s| s.watch_ms);
    if ms == 0 || cfg!(target_arch = "wasm32") {
        return;
    }
    // Files change on the wall clock; nothing here runs in the simulation.
    #[allow(clippy::disallowed_methods)]
    let now = Instant::now();
    let (changed, mut scenes) = {
        let mut d = lock(db);
        if d.next_watch.is_some_and(|t| now < t) {
            return;
        }
        d.next_watch = Some(now + Duration::from_millis(ms.into()));
        let root = &d.root;
        let changed = d
            .watched
            .iter()
            .filter_map(|(&id, w)| {
                let files: BTreeMap<_, _> = w
                    .files
                    .iter()
                    .filter_map(|(file, loaded)| {
                        let observed = stat_of(root, file);
                        (observed != *loaded).then(|| (file.clone(), observed))
                    })
                    .collect();
                (!files.is_empty()).then(|| (id, w.path.clone(), files))
            })
            .collect::<Vec<_>>();
        (changed, d.scene_changes(registry))
    };
    for (id, path, files) in changed {
        // A stub's files are read when it loads again.
        let found = find(registry, id);
        let stub = found
            .and_then(|e| registry.get::<Asset>(e))
            .map(|a| a.state);
        if stub == Some(Asset::UNLOADED) {
            continue;
        }
        let (remapped, is_source) = {
            let d = lock(db);
            (d.remapped.contains_key(&id), d.is_source(&path))
        };
        let done = match (is_source, found) {
            // Its files are its remap's: it shows that payload again.
            (_, Some(e)) if remapped => database::reload_remap(registry, db, id, e),
            (_, None) if remapped => {
                lock(db).watched.remove(&id);
                Ok(())
            }
            (true, _) => import(registry, db, &path, None, None, false)
                .map(|_| ())
                .map_err(|e| e.to_string()),
            (false, Some(e)) => load_file(registry, db, &path, Some(e)).map(|_| ()),
            (false, None) => {
                lock(db).watched.remove(&id);
                Ok(())
            }
        };
        if let Err(e) = done {
            log::error!("luna.assets: `{path}` changed and did not load again: {e}");
            // Tried once per change, not every interval.
            if let Some(w) = lock(db).watched.get_mut(&id) {
                for (file, loaded) in &mut w.files {
                    if let Some(observed) = files.get(file) {
                        *loaded = *observed;
                    }
                }
            }
        } else if found.is_some() || (is_source && !remapped) {
            let mut d = lock(db);
            for (file, observed) in files {
                scenes.remove(&file);
                let loaded = d
                    .watched
                    .get(&id)
                    .and_then(|w| w.files.iter().find(|(candidate, _)| *candidate == file));
                let stamp = loaded.map_or(observed, |(_, stamp)| *stamp);
                if !d.was_saved(&file, stamp) {
                    luna_app::report_file_change(registry, &file, "disk", Some(&path));
                }
            }
        }
    }
    let mut d = lock(db);
    for (file, observed) in scenes {
        if !d.was_saved(&file, observed) {
            luna_app::report_file_change(registry, &file, "disk", None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The key is what cache entries on disk are held under, so its bytes stay as they are.
    #[test]
    fn the_cache_key_hashes_what_an_import_depends_on_in_a_fixed_order() {
        let importer = Importer {
            extension: "txt".into(),
            table: "test.text.v2".into(),
            version: 3,
            settings: Some("test::TextImport".into()),
        };
        let deps = [
            ("file a.png".to_string(), vec![1; 16]),
            ("asset b.txt".to_string(), vec![2; 16]),
        ];
        let mut bytes = fnv1a_128(b"source").to_le_bytes().to_vec();
        bytes.extend_from_slice(b"test.text.v2\0");
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(b"test::TextImport\0");
        bytes.extend_from_slice(&[7, 8]);
        bytes.extend_from_slice(b"file a.png\0");
        bytes.extend_from_slice(&[1; 16]);
        bytes.extend_from_slice(b"asset b.txt\0");
        bytes.extend_from_slice(&[2; 16]);
        bytes.extend_from_slice(&SNAPSHOT_FORMAT.to_le_bytes());
        let key = cache_key(b"source", &importer, Some(&[7, 8]), &deps, None);
        assert_eq!(key, fnv1a_128(&bytes));

        let plain = Importer {
            settings: None,
            ..importer
        };
        let mut bytes = fnv1a_128(b"source").to_le_bytes().to_vec();
        bytes.extend_from_slice(b"test.text.v2\0");
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&SNAPSHOT_FORMAT.to_le_bytes());
        let key = cache_key(b"source", &plain, None, &[], None);
        assert_eq!(key, fnv1a_128(&bytes), "no settings and no dependencies");

        let mut bytes = fnv1a_128(b"source").to_le_bytes().to_vec();
        bytes.extend_from_slice(b"test.text.v2\0");
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(b"luna-scene::keep_chars\0ab\0");
        bytes.extend_from_slice(&SNAPSHOT_FORMAT.to_le_bytes());
        let key = cache_key(b"source", &plain, None, &[], Some("ab"));
        assert_eq!(key, fnv1a_128(&bytes), "the characters a cook keeps");
    }

    #[test]
    fn the_asset_key_changes_with_the_entries_and_with_the_cache_key() {
        let part = |name: &str| {
            let mut t = Table::new();
            t.insert("name", Item::new(Model::String(name.into())));
            Item::new(Model::Table(t))
        };
        let key = asset_key(1, &[part("root/lid")]);
        assert_eq!(key, asset_key(1, &[part("root/lid")]), "nothing changed");
        assert_ne!(key, asset_key(1, &[part("root/base")]), "an entry");
        assert_ne!(key, asset_key(1, &[]), "no entries");
        assert_ne!(key, asset_key(2, &[part("root/lid")]), "the import");

        let whole = fnv1a_128(&7u128.to_le_bytes());
        let words = [96, 64, 32, 0].map(|s| (whole >> s) as u32);
        assert_eq!(asset_key(7, &[]), words, "most significant word first");
    }

    #[test]
    fn an_asset_the_registry_holds_is_current_for_an_import_and_never_for_a_cook() {
        let planned = Asset {
            kind: 1,
            importer: 2,
            version: 3,
            key: [4, 5, 6, 7],
            state: Asset::READY,
        };
        assert!(is_current(Some(&planned), &planned, false, Wanted::Asset));
        assert!(
            !is_current(Some(&planned), &planned, false, Wanted::Scene),
            "a cook wants the scene, which the asset entity does not give"
        );
        assert!(
            !is_current(Some(&planned), &planned, true, Wanted::Asset),
            "a forced import runs again"
        );
        assert!(
            !is_current(None, &planned, false, Wanted::Asset),
            "the Registry holds no such asset"
        );
        let other = Asset {
            key: [4, 5, 6, 8],
            ..planned
        };
        assert!(
            !is_current(Some(&other), &planned, false, Wanted::Asset),
            "what is held was made from something else"
        );
    }
}

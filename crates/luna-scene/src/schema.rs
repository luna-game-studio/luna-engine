//! JSON Schemas of luna's TOML files, one per kind, which `luna.assets` writes to
//! `.luna-cache/schemas/<kind>.schema.json` and editors attach by file pattern (the project's
//! `.taplo.toml`, [`taplo_config`]). Entity kinds (`scene` and each data kind), import
//! descriptions and presets come from the component descriptors the Registry and the contract
//! files know, each component under its full name and under its short name when that is unique,
//! described by its module's reference docs, with units; the project, packages and module
//! manifests come from the Rust types that read them. Only the keywords drafts 4 to 2020-12
//! share are written, so every editor's validator reads them alike.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use luna_ecs::{ComponentDesc, FieldDesc, FieldHint, Registry, ScalarKind};
use schemars::JsonSchema;
use schemars::generate::SchemaSettings;
use serde_json::{Map, Value as Json, json};

use crate::contract::Contracts;
use crate::database::{self, lock};

/// An asset id: ten digits of lower-case Crockford base 32.
const ID: &str = "^[0-9a-hjkmnp-tv-z]{10}$";
/// An asset, or a part of one: `@path`, `@path#id`, either followed by `:part`.
const ASSET: &str = "^@[^#:]+(#[0-9a-hjkmnp-tv-z]{10})?(:[^:#]+)?$";
/// What an entity field holds: an entity of the file (`&name`, `&crate/lid`), an asset, or `""`
/// for none.
const REFERENCE: &str = "^(&[^:#]+|@[^#:]+(#[0-9a-hjkmnp-tv-z]{10})?(:[^:#]+)?)?$";
/// An entity's name, or the name path of a part of an instance.
const NAME: &str = "^[^/:#&@][^:#]*$";

/// The keywords drafts 4 to 2020-12 share, and `definitions`, which holds what `$ref` names.
const COMMON: [&str; 13] = [
    "type",
    "properties",
    "additionalProperties",
    "required",
    "items",
    "minItems",
    "maxItems",
    "enum",
    "pattern",
    "description",
    "anyOf",
    "$ref",
    "definitions",
];

fn string(pattern: &str, description: &str) -> Json {
    json!({ "type": "string", "pattern": pattern, "description": description })
}

/// A blob's value: its codec's model, or text.
fn blob() -> Json {
    json!({
        "description": "A blob: the value its codec reads, or text.",
        "anyOf": [{ "type": "string" }, { "type": "object" }],
    })
}

fn without() -> Json {
    json!({
        "type": "array",
        "items": { "type": "string" },
        "description": "Components and blobs taken off the copy, by name.",
    })
}

/// The kind table of an entity file, the root entity, holding `components` (name to schema).
fn root_table(components: &Map<String, Json>) -> Json {
    let mut properties = components.clone();
    properties.insert("id".into(), string(ID, "The asset's id."));
    let from = "The asset this file is a variant of; its parts are `root/<part>`.";
    properties.insert("from".into(), string(ASSET, from));
    properties.insert("without".into(), without());
    json!({
        "type": "object",
        "description": "The root entity: the asset's id, and its components and blobs.",
        "properties": properties,
        "additionalProperties": blob(),
    })
}

/// An `[[entity]]` table holding `components`.
fn entity_table(components: &Map<String, Json>) -> Json {
    let mut properties = components.clone();
    let named = "The entity's name, unique in the file; a name path (`crate/lid`) changes that \
                 part of an instance.";
    properties.insert("name".into(), string(NAME, named));
    let parent = "The entity or part the entity is added under; the root when left out.";
    properties.insert("parent".into(), string(NAME, parent));
    let from = "The asset the entity is an instance of.";
    properties.insert("from".into(), string(ASSET, from));
    let used = "The asset that replaces this part of an instance.";
    properties.insert("use".into(), string(ASSET, used));
    properties.insert("without".into(), without());
    let removed = "Drops this part of an instance and its subtree.";
    properties.insert(
        "removed".into(),
        json!({ "type": "boolean", "description": removed }),
    );
    json!({
        "type": "object",
        "description": "An entity below the root, after its parent.",
        "properties": properties,
        "required": ["name"],
        "additionalProperties": blob(),
    })
}

/// The structural schema of an entity file as JSON, the input of `scene.load`, `asset.save` and
/// `asset.check`: its kind table (`scene`, or a data kind's) and `entity` array, names,
/// composition keys and references, and components as objects of any fields.
pub fn entity_file_schema() -> Json {
    let any = Map::new();
    // No description of its own: a capability's param describes it.
    json!({
        "type": "object",
        "properties": {
            "entity": { "type": "array", "items": entity_table(&any) },
        },
        "additionalProperties": root_table(&any),
    })
}

/// `schema` in the keywords of [`COMMON`]: `const` as a one-value `enum`, `oneOf` as `anyOf`,
/// `null` left out (the data model has none), every other keyword dropped.
fn common(schema: Json) -> Json {
    let Json::Object(mut o) = schema else {
        return schema;
    };
    if let Some(c) = o.remove("const") {
        o.insert("enum".into(), json!([c]));
    }
    if let Some(one) = o.remove("oneOf") {
        o.insert("anyOf".into(), one);
    }
    if let Some(Json::Array(types)) = o.get_mut("type") {
        types.retain(|t| t != "null");
        if types.len() == 1 {
            let t = types.remove(0);
            o.insert("type".into(), t);
        }
    }
    if let Some(Json::Array(any)) = o.get_mut("anyOf") {
        any.retain(|s| *s != json!({ "type": "null" }));
        if any.len() == 1 {
            let Json::Object(only) = common(any.remove(0)) else {
                unreachable!("a schema is an object");
            };
            o.remove("anyOf");
            for (k, v) in only {
                o.entry(k).or_insert(v);
            }
        }
    }
    o.retain(|k, _| COMMON.contains(&k.as_str()));
    let o: Map<String, Json> = o
        .into_iter()
        .map(|(k, v)| {
            let v = match (k.as_str(), v) {
                ("properties" | "definitions", Json::Object(m)) => {
                    Json::Object(m.into_iter().map(|(n, s)| (n, common(s))).collect())
                }
                ("anyOf", Json::Array(a)) => Json::Array(a.into_iter().map(common).collect()),
                ("additionalProperties" | "items", s) => common(s),
                (_, v) => v,
            };
            (k, v)
        })
        .collect();
    Json::Object(o)
}

/// The schema of `T` as serde reads it, in the keywords drafts 4 to 2020-12 share, its doc
/// comments as descriptions.
pub fn schema_of<T: JsonSchema>() -> Json {
    common(generator().into_root_schema_for::<T>().to_value())
}

fn generator() -> schemars::SchemaGenerator {
    let mut settings = SchemaSettings::draft07();
    settings.inline_subschemas = true;
    settings.into_generator()
}

/// `table` with a `when` table: per feature tag set (`web`, `web+debug`), the same keys, none
/// required, for builds with those tags.
fn with_when(mut table: Json) -> Json {
    let Some(properties) = table.get("properties").cloned() else {
        return table;
    };
    let rest = table
        .get("additionalProperties")
        .cloned()
        .unwrap_or(json!(true));
    table["properties"]["when"] = json!({
        "type": "object",
        "description": "Values for builds with the feature tags of each key (`web`, \
                        `web+debug`).",
        "additionalProperties": {
            "type": "object",
            "properties": properties,
            "additionalProperties": rest,
        },
    });
    table
}

/// Sets the schema of the project file's `[project]` table ([`schema_of`] the type that reads
/// it), which the project's schema is built around; without one no project schema is written.
pub fn set_project_schema(registry: &Registry, head: Json) {
    if let Some(db) = database::get(registry) {
        lock(&db).project_schema = Some(head);
        lock(&db).schemas_stale = true;
    }
}

/// What the schemas of a project are made of: every component's schema by full name, the names
/// files give each component (full, and short when unique), its importers' settings components
/// and the data kinds.
struct Parts {
    definitions: Map<String, Json>,
    names: Map<String, Json>,
    settings: Map<String, Json>,
    kinds: Vec<String>,
}

fn parts(
    registry: &Registry,
    docs: &BTreeMap<String, luna_app::DocEntry>,
    settings: &[String],
) -> Parts {
    let contracts = Contracts::of(registry);
    let mut scratch = Registry::new();
    let mut descs: Vec<ComponentDesc> = registry.components().map(|(_, d)| d.clone()).collect();
    descs.extend(
        (contracts.components()).filter_map(|n| contracts.descriptor(n, &mut scratch).ok()),
    );
    descs.sort_by(|a, b| a.name.cmp(&b.name));
    let short = |n: &str| n.rsplit_once("::").map_or(n, |(_, s)| s).to_string();
    let mut shorts: HashMap<String, usize> = HashMap::new();
    for d in &descs {
        *shorts.entry(short(&d.name)).or_default() += 1;
    }
    let mut parts = Parts {
        definitions: Map::new(),
        names: Map::new(),
        settings: Map::new(),
        kinds: (crate::text::kinds(registry).into_iter().map(|k| k.0))
            .chain(contracts.kinds().map(|k| k.0.to_string()))
            .collect(),
    };
    parts.kinds.sort();
    parts.kinds.dedup();
    for d in &descs {
        let r = json!({ "$ref": format!("#/definitions/{}", d.name) });
        let mut named = vec![d.name.clone()];
        if shorts[&short(&d.name)] == 1 {
            named.push(short(&d.name));
        }
        for n in named {
            if settings.contains(&d.name) {
                parts.settings.insert(n.clone(), r.clone());
            }
            parts.names.insert(n, r.clone());
        }
        (parts.definitions).insert(d.name.clone(), component(d, docs.get(&d.name)));
    }
    parts
}

/// The schema of component `d`, described by its reference doc `doc`.
fn component(d: &ComponentDesc, doc: Option<&luna_app::DocEntry>) -> Json {
    let fields: Map<String, Json> = (d.fields.iter())
        .map(|f| {
            let described = doc.and_then(|e| e.fields.iter().find(|x| x.name == f.name));
            (
                f.name.clone(),
                field(f, described.map_or("", |x| &x.summary)),
            )
        })
        .collect();
    let mut schema =
        json!({ "type": "object", "properties": fields, "additionalProperties": false });
    if let Some(summary) = doc.map(|e| &e.summary).filter(|s| !s.is_empty()) {
        schema["description"] = json!(summary);
    }
    schema
}

/// The schema of field `f`, described by `summary` and its unit.
fn field(f: &FieldDesc, summary: &str) -> Json {
    let names = |n: &[(String, u64)]| {
        let names: Vec<&String> = n.iter().map(|x| &x.0).collect();
        json!({ "enum": names })
    };
    let one = match (&f.hint, f.kind) {
        (_, ScalarKind::Bool) => json!({ "type": "boolean" }),
        (_, ScalarKind::Entity) => json!({ "type": "string", "pattern": REFERENCE }),
        (_, ScalarKind::F32 | ScalarKind::F64) => json!({ "type": "number" }),
        (FieldHint::Symbol, _) => json!({ "type": "string" }),
        (FieldHint::Values(n), _) => json!({ "anyOf": [names(n), { "type": "integer" }] }),
        (FieldHint::Flags(n), _) if f.count == 1 => json!({ "anyOf": [
            { "type": "array", "items": { "anyOf": [names(n), { "type": "integer" }] } },
            { "type": "integer" },
        ] }),
        _ => json!({ "type": "integer" }),
    };
    let mut schema = match f.count {
        1 => one,
        n => json!({ "type": "array", "items": one, "minItems": n, "maxItems": n }),
    };
    let unit = match f.hint {
        FieldHint::Unit(u) => format!("Unit: {}.", u.name()),
        _ => String::new(),
    };
    let description: Vec<&str> = [summary, &unit]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
    if !description.is_empty() {
        schema["description"] = json!(description.join(" "));
    }
    schema
}

/// The schema of an entity file whose kind table is `[kind]`.
fn entity_kind(kind: &str, parts: &Parts) -> Json {
    let mut definitions = parts.definitions.clone();
    definitions.insert("root".into(), root_table(&parts.names));
    definitions.insert("entity".into(), entity_table(&parts.names));
    json!({
        "description": format!("A {kind} file of luna (`<name>.{kind}.toml`): its root entity \
                                in `[{kind}]`, the other entities in `[[entity]]` tables."),
        "type": "object",
        "properties": {
            kind: { "$ref": "#/definitions/root" },
            "entity": { "type": "array", "items": { "$ref": "#/definitions/entity" } },
        },
        "required": [kind],
        "additionalProperties": false,
        "definitions": definitions,
    })
}

/// The kind table of an import description (`preset`: of a preset), holding the importer's
/// settings component, one of `parts.settings`.
fn settings_table(parts: &Parts, preset: bool) -> Json {
    let mut properties = parts.settings.clone();
    properties.insert("id".into(), string(ID, "The asset's id."));
    let importer = "The importer, by name (`luna.render_import.image`).";
    properties.insert(
        "importer".into(),
        json!({ "type": "string", "description": importer }),
    );
    if !preset {
        let p = "The preset whose settings come before this file's.";
        properties.insert("preset".into(), string(ASSET, p));
    }
    with_when(json!({
        "type": "object",
        "properties": properties,
        "additionalProperties": false,
    }))
}

/// The schema of import descriptions (`<source>.import.toml`) or, with `preset`, of presets.
fn import_kind(parts: &Parts, preset: bool) -> Json {
    // A preset holds settings alone; a description's entries take any component.
    let named = |n: &String| {
        let r = json!(format!("#/definitions/{n}"));
        !preset || parts.settings.values().any(|s| s["$ref"] == r)
    };
    let mut definitions: Map<String, Json> = (parts.definitions.iter())
        .filter(|(n, _)| named(n))
        .map(|(n, d)| (n.clone(), d.clone()))
        .collect();
    definitions.insert("root".into(), settings_table(parts, preset));
    let (kind, description) = match preset {
        false => (
            "import",
            "An import description of luna (`<source>.import.toml`): the asset's id, its \
             importer and settings in `[import]`, and entries over the importer's output in \
             `[[entity]]` tables.",
        ),
        true => (
            "preset",
            "An import preset of luna (`<name>.preset.toml`): settings of one importer that \
             descriptions name.",
        ),
    };
    let mut properties = json!({ kind: { "$ref": "#/definitions/root" } });
    if !preset {
        definitions.insert("entity".into(), entity_table(&parts.names));
        let entries = json!({ "type": "array", "items": { "$ref": "#/definitions/entity" } });
        properties["entity"] = entries;
    }
    json!({
        "description": description,
        "type": "object",
        "properties": properties,
        "required": [kind],
        "additionalProperties": false,
        "definitions": definitions,
    })
}

/// The tables a project and a package share: `[importer."…"]`, `[singleton."…"]` and `[fonts]`.
fn shared_tables(parts: &Parts) -> Map<String, Json> {
    let mut importer = parts.settings.clone();
    let p = "The preset whose settings come before this table's.";
    importer.insert("preset".into(), string(ASSET, p));
    let importer = with_when(json!({
        "type": "object",
        "properties": importer,
        "additionalProperties": false,
    }));
    let singleton = with_when(json!({
        "type": "object",
        "properties": parts.names,
        "additionalProperties": { "type": "object" },
    }));
    let fonts = json!({ "type": "array", "items": string(ASSET, "A font asset.") });
    let mut tables = Map::new();
    tables.insert(
        "importer".into(),
        json!({
            "type": "object",
            "description": "Default import settings, per importer (`luna.render_import.image`).",
            "additionalProperties": importer,
        }),
    );
    tables.insert(
        "singleton".into(),
        json!({
            "type": "object",
            "description": "Components written to a module's singleton each time it loads, per \
                            module.",
            "additionalProperties": singleton,
        }),
    );
    tables.insert(
        "fonts".into(),
        json!({
            "type": "object",
            "description": "Per language tag or ISO 15924 script (`Hani`), the fonts that draw its \
                            text.",
            "additionalProperties": { "anyOf": [fonts.clone(), {
                "type": "object",
                "properties": { "fonts": fonts, "full": { "type": "boolean" } },
                "additionalProperties": false,
            }] },
        }),
    );
    tables
}

/// A file of kind table `[kind]` whose content `head` gives, beside `tables`.
fn file(
    kind: &str,
    description: &str,
    head: Json,
    mut tables: Map<String, Json>,
    parts: &Parts,
) -> Json {
    tables.insert(kind.into(), with_when(head));
    json!({
        "description": description,
        "type": "object",
        "properties": tables,
        "required": [kind],
        "additionalProperties": false,
        "definitions": parts.definitions,
    })
}

/// The schema of every TOML kind of luna that `registry`'s App knows, by kind: `project` (once
/// [`set_project_schema`] gave its `[project]` table), `module`, `package`, `scene`, each data
/// kind, `import` and `preset`.
pub fn schemas(registry: &Registry) -> Vec<(String, Json)> {
    let (docs, settings, project) = match database::get(registry) {
        Some(db) => {
            let d = lock(&db);
            let settings: Vec<String> = (d.importers.iter())
                .filter_map(|i| i.settings.clone())
                .collect();
            (d.component_docs.clone(), settings, d.project_schema.clone())
        }
        None => Default::default(),
    };
    let parts = parts(registry, &docs, &settings);
    let mut out = Vec::new();
    if let Some(head) = project {
        let mut tables = shared_tables(&parts);
        let section = json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "The module's directory, holding \
                                                           its `module.toml`, from the project \
                                                           root." },
                "form": { "enum": ["compiled", "jit", "interpreted"], "description": "How the \
                          module runs in a release build." },
            },
            "required": ["path"],
            "additionalProperties": false,
        });
        tables.insert("module".into(), json!({
            "type": "object",
            "description": "The game's own modules, per module name: their directories and forms.",
            "additionalProperties": with_when(section),
        }));
        let description = "A luna project (`luna.toml`): its modules, first scene and settings.";
        out.push((
            "project".into(),
            file("project", description, head, tables, &parts),
        ));
    }
    let mut manifest = common(luna_app::ModuleManifest::file_schema(generator()).to_value());
    manifest["properties"]["module"] = with_when(manifest["properties"]["module"].take());
    manifest["description"] =
        json!("A module manifest of luna (`module.toml`), read before any of its code runs.");
    out.push(("module".into(), manifest));
    let description = "A package of luna (`<name>.package.toml`): one build of the project.";
    let package = file(
        "package",
        description,
        schema_of::<crate::Package>(),
        shared_tables(&parts),
        &parts,
    );
    out.push(("package".into(), package));
    out.push(("scene".into(), entity_kind("scene", &parts)));
    for kind in &parts.kinds {
        out.push((kind.clone(), entity_kind(kind, &parts)));
    }
    out.push(("import".into(), import_kind(&parts, false)));
    out.push(("preset".into(), import_kind(&parts, true)));
    out
}

/// Writes [`schemas`] to `.luna-cache/schemas/<kind>.schema.json` below the project root of
/// `luna.assets`, each file only when it changed, and returns the kinds. Nothing is written
/// without `luna.assets` or when its root is not a directory.
pub fn write_schemas(registry: &Registry) -> std::io::Result<Vec<String>> {
    let Some(db) = database::get(registry) else {
        return Ok(Vec::new());
    };
    let root = {
        let mut d = lock(&db);
        d.schemas_stale = false;
        d.root.clone()
    };
    if !Path::new(&root).is_dir() {
        return Ok(Vec::new());
    }
    let dir = Path::new(&root).join(".luna-cache").join("schemas");
    let mut kinds = Vec::new();
    for (kind, schema) in schemas(registry) {
        let mut text = serde_json::to_string_pretty(&schema).unwrap();
        text.push('\n');
        let path = dir.join(format!("{kind}.schema.json"));
        if std::fs::read_to_string(&path).is_ok_and(|t| t == text) {
            kinds.push(kind);
            continue;
        }
        std::fs::create_dir_all(&dir)?;
        // Written whole under another name and renamed, so an editor never reads half of it.
        let tmp = dir.join(format!(".{kind}.{}.tmp", std::process::id()));
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &path)?;
        kinds.push(kind);
    }
    Ok(kinds)
}

/// The `.taplo.toml` that attaches the schema of each of `kinds` (as [`write_schemas`] writes
/// them) to its files by name: `luna.toml` at the root, every `module.toml`, and every
/// `<name>.<kind>.toml`.
pub fn taplo_config(kinds: &[String]) -> String {
    let mut out = String::from(
        "# Schemas for luna's files, generated by `luna-asset schemas` from the project's \
         modules.\n",
    );
    for kind in kinds {
        let include = match kind.as_str() {
            "project" => "luna.toml".to_string(),
            "module" => "**/module.toml".to_string(),
            k => format!("**/*.{k}.toml"),
        };
        out.push_str(&format!(
            "\n[[rule]]\ninclude = [\"{include}\"]\n[rule.schema]\npath = \
             \".luna-cache/schemas/{kind}.schema.json\"\n"
        ));
    }
    out
}

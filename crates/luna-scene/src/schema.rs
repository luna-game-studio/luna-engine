//! JSON Schemas of luna's TOML files, one per kind, which `luna.assets` writes to
//! `.luna-cache/schemas/<kind>.schema.json` and editors attach by file pattern (the project's
//! `.taplo.toml`, [`taplo_config`]). Entity kinds (`scene` and each data kind), import
//! descriptions and presets come from the component descriptors the Registry and the contract
//! files know, each component under its full name and under its short name when that is unique,
//! described by its module's reference docs, with units; the project, packages and module
//! manifests come from the Rust types that read them. Only the keywords drafts 4 to 2020-12
//! share are written, so every editor's validator reads them alike.

use serde_json::{Map, Value as Json, json};

#[cfg(not(target_arch = "wasm32"))]
mod kinds;
#[cfg(not(target_arch = "wasm32"))]
pub use kinds::{schema_of, schemas, set_project_schema, taplo_config, write_schemas};

/// An asset id: ten digits of lower-case Crockford base 32.
const ID: &str = "^[0-9a-hjkmnp-tv-z]{10}$";
/// An asset, or a part of one: `@path`, `@path#id`, either followed by `:part`.
const ASSET: &str = "^@[^#:]+(#[0-9a-hjkmnp-tv-z]{10})?(:[^:#]+)?$";
/// An entity's name, or the name path of a part of an instance.
const NAME: &str = "^[^/:#&@][^:#]*$";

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

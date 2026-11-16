//! JSON Schemas of luna's TOML files, one per kind, for editors.

use luna_ecs::Registry;
use serde_json::{Value as Json, json};

/// The schema of every TOML kind `registry` knows, by kind.
pub fn schemas(_registry: &Registry) -> Vec<(String, Json)> {
    Vec::new()
}

/// Writes [`schemas`] to `.luna-cache/schemas/<kind>.schema.json` below the project root.
pub fn write_schemas(_registry: &Registry) -> std::io::Result<Vec<String>> {
    Ok(Vec::new())
}

/// The `.taplo.toml` attaching the schema of each of `kinds` by file pattern.
pub fn taplo_config(_kinds: &[String]) -> String {
    String::new()
}

/// The structural schema of an entity file as JSON.
pub fn entity_file_schema() -> Json {
    json!({})
}

/// The schema of `T` in the common keywords.
pub fn schema_of<T: schemars::JsonSchema>() -> Json {
    json!({})
}

/// Sets the schema of the project's `[project]` table.
pub fn set_project_schema(_registry: &Registry, _head: Json) {}

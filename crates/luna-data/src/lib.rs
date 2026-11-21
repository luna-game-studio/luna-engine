//! luna's data model: the tree of tables, arrays, strings, numbers and booleans that every luna
//! file holds and every tool sends. TOML is read with a position on every key and value and
//! written as new canonical text or as an edit that keeps a file's comments and layout; JSON is
//! read and written everywhere. The TOML parts are native only, so no TOML code reaches the web
//! module.

#[cfg(not(target_arch = "wasm32"))]
pub mod build;
mod de;
#[cfg(not(target_arch = "wasm32"))]
mod edit;
mod hash;
mod id;
pub mod json;
mod model;
mod reference;
pub mod when;

pub use de::from_item;
#[cfg(not(target_arch = "wasm32"))]
pub use edit::Edit;
pub use id::AssetId;
pub use model::{Diagnostic, Float, Item, Key, Pos, Table, Value, Where};
pub use reference::Reference;

#[cfg(not(target_arch = "wasm32"))]
pub mod toml;
#[cfg(not(target_arch = "wasm32"))]
mod write;

/// Resolves a path relative to a file's directory. Returns none if it is empty,
/// absolute, or leaves that directory.
pub fn within(path: &str) -> Option<String> {
    if path.starts_with(['/', '\\']) || path.contains(':') {
        return None;
    }
    let mut parts = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()?),
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

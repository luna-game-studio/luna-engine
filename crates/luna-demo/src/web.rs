//! The browser build's entry and its linked source modules.

use luna::LinkedModule;

/// The module crates the web build links in, dependencies first: the counter and jump example
/// modules, which natively load as shared libraries.
pub fn linked() -> [LinkedModule; 2] {
    [
        luna_example_hot_counter::linked(),
        luna_example_hot_jump::linked(),
    ]
}

#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() -> Result<(), wasm_bindgen::JsValue> {
    crate::run().map_err(|e| wasm_bindgen::JsValue::from_str(&e.to_string()))
}

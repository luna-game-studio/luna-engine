//! Installed fonts in the browser through the Local Font Access API.
#![cfg(target_arch = "wasm32")]

use luna_text::query_local_font;
use wasm_bindgen_test::wasm_bindgen_test;

#[wasm_bindgen_test]
async fn without_local_font_access_the_owner_keeps_its_bundled_fonts() {
    // The test runner has no `queryLocalFonts`, as a browser that denies the permission.
    assert_eq!(query_local_font(&["Arial"], 400, 100, false).await, None);
}

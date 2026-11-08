//! Local fonts in the browser through the Local Font Access API.

use js_sys::{Array, Function, Promise, Reflect, Uint8Array};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

use crate::FontDb;
use crate::fonts::{FontStyle, style_score};

/// Awaits the promise `target.method()` returns.
async fn call(target: &JsValue, method: &str) -> Option<JsValue> {
    let function: Function = Reflect::get(target, &method.into()).ok()?.dyn_into().ok()?;
    let promise: Promise = function.call0(target).ok()?.dyn_into().ok()?;
    JsFuture::from(promise).await.ok()
}

/// The file of the installed face that best matches, and the face's index in it, chosen as
/// `FontDb::load_system_font` chooses natively (CSS generic families are not listed by the
/// browser), read through `queryLocalFonts`. `None` when the browser lacks the API, the page
/// may not use it, or no name is installed: the owner then uses its bundled fonts. Load the
/// bytes with [`FontDb::load`].
pub async fn query_local_font(
    names: &[&str],
    weight: u16,
    stretch: u16,
    italic: bool,
) -> Option<(Vec<u8>, usize)> {
    let fonts: Array = call(&js_sys::global(), "queryLocalFonts")
        .await?
        .dyn_into()
        .ok()?;
    let wanted = FontStyle {
        weight,
        stretch,
        italic,
    };
    for name in names {
        let mut best: Option<(i32, Vec<u8>, usize)> = None;
        for font in fonts.iter() {
            let family = Reflect::get(&font, &"family".into()).ok();
            if !family
                .and_then(|f| f.as_string())
                .is_some_and(|f| f.eq_ignore_ascii_case(name))
            {
                continue;
            }
            let Some(blob) = call(&font, "blob").await else {
                continue;
            };
            let Some(buffer) = call(&blob, "arrayBuffer").await else {
                continue;
            };
            let bytes = Uint8Array::new(&buffer).to_vec();
            let mut db = FontDb::new();
            let Ok(ids) = db.load(bytes.clone()) else {
                continue;
            };
            for (index, id) in ids.into_iter().enumerate() {
                let info = db.info(id);
                let style = FontStyle {
                    weight: info.weight,
                    stretch: info.stretch,
                    italic: info.italic,
                };
                let score = style_score(true, style, wanted);
                if best.as_ref().is_none_or(|(b, ..)| score > *b) {
                    best = Some((score, bytes.clone(), index));
                }
            }
        }
        if let Some((_, bytes, index)) = best {
            return Some((bytes, index));
        }
    }
    None
}

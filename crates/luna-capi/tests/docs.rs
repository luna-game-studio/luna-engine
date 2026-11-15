use std::ffi::c_char;
use std::ptr;

use luna_capi::*;
use serde_json::Value;

struct App(*mut LunaApp);

impl Drop for App {
    fn drop(&mut self) {
        unsafe { luna_app_destroy(self.0) };
    }
}

fn app() -> App {
    let mut app = ptr::null_mut();
    assert_eq!(unsafe { luna_app_create(&mut app) }, LUNA_OK);
    App(app)
}

fn docs_get(app: &App, id: &str) -> Result<Value, LunaStatus> {
    let mut out = LunaBuf::default();
    let s = unsafe { luna_docs_get(app.0, id.as_ptr().cast::<c_char>(), id.len(), &mut out) };
    if s != LUNA_OK {
        return Err(s);
    }
    let bytes = unsafe { std::slice::from_raw_parts(out.ptr, out.len) };
    let v = serde_json::from_slice(bytes).unwrap();
    unsafe { luna_buf_free(&mut out) };
    Ok(v)
}

#[test]
fn c_reads_a_doc_entry_of_a_c_function() {
    let app = app();
    let got = docs_get(&app, "luna_docs_get").unwrap();
    assert_eq!(got["entry"]["kind"], "c_function");
    assert_eq!(got["module"], "luna.core");
    assert_eq!(
        docs_get(&app, "luna_no_such_thing"),
        Err(LUNA_ERR_NOT_FOUND)
    );
}

#[test]
fn luna_docs_get_serves_english() {
    let app = app();
    let got = docs_get(&app, "luna_docs_get").unwrap();
    assert_eq!(got["entry"]["lang"], "en");
    assert_eq!(got["entry"]["params"][2]["type"], "size_t");
    assert_eq!(
        got["entry"]["params"][2]["summary"],
        "Length of `id` in bytes."
    );
}

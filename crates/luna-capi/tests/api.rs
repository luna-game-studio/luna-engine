use std::ptr;

use luna_app::{ApiCall, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_capi::*;

const DOUBLE: &str = r#"{
  "api": {"name": "game.math.v1", "minor": 0},
  "functions": [
    {"name": "double", "since": 0, "thread": "exclusive",
     "input": {"name": "N", "size": 4, "align": 4,
               "fields": [{"name": "value", "offset": 0, "kind": "u32", "count": 1}]},
     "output": {"name": "N", "size": 4, "align": 4,
                "fields": [{"name": "value", "offset": 0, "kind": "u32", "count": 1}]}}
  ]
}"#;

/// Provides `game.math.v1`, whose one entry doubles a u32.
struct Math;

impl Module for Math {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.math", "1.0.0").provides_api("game.math.v1", 0)
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.provide_api(DOUBLE, |call: &mut ApiCall| {
            let v = u32::from_ne_bytes(call.input.try_into().unwrap());
            call.output.copy_from_slice(&(v * 2).to_ne_bytes());
            0
        })
    }
}

fn call(app: *mut LunaApp, api: &str, input: &[u8], output: &mut [u8]) -> LunaStatus {
    unsafe {
        luna_api_call(
            app,
            api.as_ptr().cast(),
            api.len(),
            0,
            input.as_ptr(),
            input.len(),
            output.as_mut_ptr(),
            output.len(),
        )
    }
}

#[test]
fn c_calls_an_api_entry_of_a_module_by_table_name() {
    let mut app = ptr::null_mut();
    assert_eq!(unsafe { luna_app_create(&mut app) }, LUNA_OK);
    let mut out = [0u8; 4];
    let input = 21u32.to_ne_bytes();
    assert_eq!(
        call(app, "game.math.v1", &input, &mut out),
        LUNA_ERR_NOT_FOUND
    );

    // SAFETY: a `LunaApp` is an `App`.
    let inner = unsafe { &mut *(app as *mut luna_app::App) };
    inner.add_module(Math).unwrap();
    assert_eq!(call(app, "game.math.v1", &input, &mut out), LUNA_OK);
    assert_eq!(u32::from_ne_bytes(out), 42);
    assert_eq!(
        call(app, "game.math.v1", &input[..2], &mut out),
        LUNA_ERR_INVALID
    );
    unsafe { luna_app_destroy(app) };
}

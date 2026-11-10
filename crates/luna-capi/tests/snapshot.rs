use std::ptr;

use luna_capi::*;

struct App(*mut LunaApp);

impl App {
    fn new() -> Self {
        let mut app = ptr::null_mut();
        assert_eq!(unsafe { luna_app_create(&mut app) }, LUNA_OK);
        App(app)
    }

    fn snapshot(&self) -> Vec<u8> {
        let mut buf = LunaBuf::default();
        assert_eq!(
            unsafe { luna_registry_snapshot(self.0, false, &mut buf) },
            LUNA_OK
        );
        // SAFETY: the library filled `buf` with `len` bytes.
        let bytes = unsafe { std::slice::from_raw_parts(buf.ptr, buf.len) }.to_vec();
        assert_eq!(unsafe { luna_buf_free(&mut buf) }, LUNA_OK);
        bytes
    }

    fn singleton(&self, name: &str) -> u64 {
        let mut e = 0;
        let s = unsafe { luna_singleton_get(self.0, name.as_ptr().cast(), name.len(), &mut e) };
        assert_eq!(s, LUNA_OK);
        e
    }
}

impl Drop for App {
    fn drop(&mut self) {
        unsafe { luna_app_destroy(self.0) };
    }
}

#[test]
fn a_registry_snapshot_from_c_restores_exactly_or_as_new_entities() {
    let app = App::new();
    let rules = app.singleton("game.rules");
    let bytes = app.snapshot();
    assert_eq!(unsafe { luna_entity_despawn(app.0, rules) }, LUNA_OK);

    let restore =
        |remap| unsafe { luna_registry_restore(app.0, bytes.as_ptr(), bytes.len(), remap) };
    assert_eq!(restore(false), LUNA_OK);
    assert_eq!(app.snapshot(), bytes);
    assert_eq!(app.singleton("game.rules"), rules);

    assert_eq!(restore(true), LUNA_OK);
    assert_eq!(
        app.singleton("game.rules"),
        rules,
        "a loaded singleton merges"
    );

    let junk = [1u8, 2, 3];
    let s = unsafe { luna_registry_restore(app.0, junk.as_ptr(), junk.len(), false) };
    assert_eq!(s, LUNA_ERR_INVALID);
    assert_eq!(app.snapshot(), bytes);
}

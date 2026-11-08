use std::ffi::c_char;
use std::ptr;

use luna_capi::*;

struct App(*mut LunaApp);

impl App {
    fn new() -> Self {
        let mut app = ptr::null_mut();
        assert_eq!(unsafe { luna_app_create(&mut app) }, LUNA_OK);
        App(app)
    }
}

impl Drop for App {
    fn drop(&mut self) {
        unsafe { luna_app_destroy(self.0) };
    }
}

fn c(s: &str) -> *const c_char {
    s.as_ptr().cast()
}

fn intern(app: &App, name: &str) -> u32 {
    let mut id = u32::MAX;
    let s = unsafe { luna_symbol_intern(app.0, c(name), name.len(), &mut id) };
    assert_eq!(s, LUNA_OK);
    id
}

fn name(app: &App, id: u32) -> Result<String, LunaStatus> {
    let mut buf = LunaBuf::default();
    match unsafe { luna_symbol_name(app.0, id, &mut buf) } {
        LUNA_OK => {
            let v = unsafe { std::slice::from_raw_parts(buf.ptr, buf.len) }.to_vec();
            unsafe { luna_buf_free(&mut buf) };
            Ok(String::from_utf8(v).unwrap())
        }
        s => Err(s),
    }
}

#[test]
fn symbols_are_interned_in_order_and_read_back_by_id() {
    let app = App::new();
    let jump = intern(&app, "jump");
    let burning = intern(&app, "status.burning");
    assert_eq!(intern(&app, "jump"), jump);
    assert_eq!(intern(&app, "status"), burning - 1);
    assert_eq!(name(&app, jump).as_deref(), Ok("jump"));
    assert_eq!(name(&app, burning).as_deref(), Ok("status.burning"));
    assert_eq!(name(&app, 999), Err(LUNA_ERR_NOT_FOUND));
}

#[test]
fn a_singleton_is_created_once_and_found_by_name() {
    let app = App::new();
    let get = |n: &str| {
        let mut e = 0;
        assert_eq!(
            unsafe { luna_singleton_get(app.0, c(n), n.len(), &mut e) },
            LUNA_OK
        );
        e
    };
    let a = get("game.rules");
    assert_ne!(a, 0);
    assert_eq!(get("game.rules"), a);
    assert_ne!(get("luna.ui"), a);
    assert_eq!(unsafe { luna_entity_despawn(app.0, a) }, LUNA_OK);
}

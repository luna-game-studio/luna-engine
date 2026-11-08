//! C systems declared like Rust and hot ones, module manifests, faults and write protection.

use std::ffi::{c_char, c_void};
use std::ptr;

use luna_capi::*;
use serde_json::{Value, json};

fn take(mut buf: LunaBuf) -> String {
    let s = unsafe { std::str::from_utf8(std::slice::from_raw_parts(buf.ptr, buf.len)) }
        .unwrap()
        .to_string();
    unsafe { luna_buf_free(&mut buf) };
    s
}

fn last_error() -> String {
    let mut buf = LunaBuf::default();
    assert_eq!(unsafe { luna_last_error(&mut buf) }, LUNA_OK);
    take(buf)
}

struct App(*mut LunaApp);

impl App {
    fn new() -> Self {
        let mut app = ptr::null_mut();
        assert_eq!(unsafe { luna_app_create(&mut app) }, LUNA_OK);
        App(app)
    }

    fn update(&self) {
        assert_eq!(unsafe { luna_app_update(self.0) }, LUNA_OK);
    }

    fn module(&self, name: &str) -> Value {
        let mut buf = LunaBuf::default();
        assert_eq!(unsafe { luna_module_list(self.0, &mut buf) }, LUNA_OK);
        let list: Value = serde_json::from_str(&take(buf)).unwrap();
        let modules = list["modules"].as_array().unwrap();
        modules.iter().find(|m| m["name"] == name).unwrap().clone()
    }

    fn begin(&self, name: &str) {
        let status = unsafe { luna_module_begin(self.0, c(name), name.len()) };
        assert_eq!(status, LUNA_OK, "{}", last_error());
    }

    fn end(&self) {
        assert_eq!(unsafe { luna_module_end(self.0) }, LUNA_OK);
    }

    fn register(&self, desc: Value) -> u32 {
        let json = desc.to_string();
        let mut id = u32::MAX;
        let status = unsafe { luna_component_register(self.0, c(&json), json.len(), &mut id) };
        assert_eq!(status, LUNA_OK, "{}", last_error());
        id
    }

    /// `game::Score { v: u32 }`.
    fn score(&self) -> u32 {
        self.register(json!({"name": "game::Score", "size": 4, "align": 4,
            "fields": [{"name": "v", "offset": 0, "kind": "u32"}]}))
    }

    fn spawn(&self, id: u32, v: u32) -> u64 {
        let mut e = 0;
        let status = unsafe { luna_entity_spawn(self.0, &id, 1, v.to_ne_bytes().as_ptr(), 4, &mut e) };
        assert_eq!(status, LUNA_OK, "{}", last_error());
        e
    }

    fn get(&self, e: u64, id: u32) -> u32 {
        let (mut p, mut len) = (ptr::null(), 0);
        assert_eq!(
            unsafe { luna_entity_get(self.0, e, id, &mut p, &mut len) },
            LUNA_OK
        );
        unsafe { (p as *const u32).read_unaligned() }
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

/// Adds one to column 0 of every row; fails with the status in `user` (if not null) instead.
unsafe extern "C" fn add_one(
    user: *mut c_void,
    chunk: *const LunaChunk,
    _: *mut LunaCommands,
) -> LunaStatus {
    if !user.is_null() {
        return unsafe { *(user as *const LunaStatus) };
    }
    let chunk = unsafe { &*chunk };
    let col = unsafe { *chunk.columns } as *mut u32;
    for r in 0..chunk.len {
        unsafe { *col.add(r) += 1 };
    }
    LUNA_OK
}

fn add_system(app: &App, name: &str, score: u32, user: *mut c_void) -> LunaStatus {
    let terms = [LunaTerm {
        access: LUNA_ACCESS_WRITE,
        component: score,
    }];
    let desc = LunaQueryDesc {
        terms: terms.as_ptr(),
        term_count: 1,
        with: ptr::null(),
        with_count: 0,
        without: ptr::null(),
        without_count: 0,
        changed: ptr::null(),
        changed_count: 0,
    };
    let mut id = 0;
    unsafe {
        luna_system_add(
            app.0,
            c(name),
            name.len(),
            LUNA_STAGE_UPDATE,
            &desc,
            Some(add_one),
            user,
            false,
            &mut id,
        )
    }
}

#[test]
fn a_failing_c_system_faults_its_module_and_enabling_it_runs_it_again() {
    let app = App::new();
    let s = app.score();
    let e = app.spawn(s, 0);
    let failing: &'static mut LunaStatus = Box::leak(Box::new(LUNA_ERR_FAILED));
    app.begin("c.game");
    assert_eq!(add_system(&app, "fail", s, (failing as *mut LunaStatus).cast()), LUNA_OK);
    assert_eq!(add_system(&app, "after", s, ptr::null_mut()), LUNA_OK);
    app.end();
    app.update();
    assert_eq!(app.module("c.game")["state"], json!("faulted"));
    assert_eq!(app.get(e, s), 0, "the module's later system is skipped");
    app.update();
    assert_eq!(app.get(e, s), 0);

    *failing = LUNA_OK;
    let status = unsafe { luna_module_enable(app.0, c("c.game"), 6) };
    assert_eq!(status, LUNA_OK, "{}", last_error());
    app.update();
    assert_eq!(app.module("c.game")["state"], json!("enabled"));
    assert_eq!(app.get(e, s), 1);
}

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

fn json_of(buf: LunaBuf) -> Value {
    serde_json::from_str(&take(buf)).unwrap()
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
}

impl Drop for App {
    fn drop(&mut self) {
        unsafe { luna_app_destroy(self.0) };
    }
}

#[test]
fn module_list_names_the_core_module() {
    let app = App::new();
    let mut buf = LunaBuf::default();
    assert_eq!(unsafe { luna_module_list(app.0, &mut buf) }, LUNA_OK);
    let list = json_of(buf);
    assert_eq!(list["modules"][0]["name"], json!("luna.core"));
}

#[test]
fn a_failing_call_returns_an_error_status_and_sets_the_last_error() {
    let app = App::new();
    let name = "no.such";
    let status = unsafe { luna_module_disable(app.0, name.as_ptr().cast(), name.len()) };
    assert_eq!(status, LUNA_ERR_NOT_FOUND);
    assert!(last_error().contains("no.such"));
}

#[test]
fn null_handles_are_rejected_instead_of_crashing() {
    let mut buf = LunaBuf::default();
    assert_eq!(
        unsafe { luna_module_list(ptr::null_mut(), &mut buf) },
        LUNA_ERR_INVALID
    );
    assert_eq!(
        unsafe { luna_app_update(ptr::null_mut()) },
        LUNA_ERR_INVALID
    );
}

fn c(s: &str) -> *const c_char {
    s.as_ptr().cast()
}

fn register(app: &App, desc: Value) -> u32 {
    let json = desc.to_string();
    let mut id = u32::MAX;
    let status = unsafe { luna_component_register(app.0, c(&json), json.len(), &mut id) };
    assert_eq!(status, LUNA_OK, "{}", last_error());
    id
}

fn pos(app: &App) -> u32 {
    register(
        app,
        json!({"name": "c::Pos", "size": 8, "align": 4, "fields": [
            {"name": "x", "offset": 0, "kind": "f32"},
            {"name": "y", "offset": 4, "kind": "f32"}]}),
    )
}

fn score(app: &App) -> u32 {
    register(
        app,
        json!({"name": "c::Score", "size": 4, "align": 4, "fields": [{"name": "v", "offset": 0, "kind": "u32"}]}),
    )
}

fn spawn(app: &App, ids: &[u32], data: &[u8]) -> u64 {
    let mut e = 0;
    let status = unsafe {
        luna_entity_spawn(
            app.0,
            ids.as_ptr(),
            ids.len(),
            data.as_ptr(),
            data.len(),
            &mut e,
        )
    };
    assert_eq!(status, LUNA_OK, "{}", last_error());
    e
}

fn get_json(app: &App, e: u64, id: u32) -> Value {
    let mut buf = LunaBuf::default();
    assert_eq!(
        unsafe { luna_entity_get_json(app.0, e, id, &mut buf) },
        LUNA_OK
    );
    json_of(buf)
}

fn get_u32(app: &App, e: u64, id: u32) -> u32 {
    let (mut p, mut len) = (ptr::null(), 0);
    assert_eq!(
        unsafe { luna_entity_get(app.0, e, id, &mut p, &mut len) },
        LUNA_OK
    );
    assert_eq!(len, 4);
    unsafe { (p as *const u32).read_unaligned() }
}

#[test]
fn a_component_registered_from_json_can_be_found_and_described() {
    let app = App::new();
    let id = pos(&app);
    let mut found = u32::MAX;
    let name = "c::Pos";
    assert_eq!(
        unsafe { luna_component_id(app.0, c(name), name.len(), &mut found) },
        LUNA_OK
    );
    assert_eq!(found, id);
    assert_eq!(pos(&app), id, "same name and layout returns the same id");
    let mut buf = LunaBuf::default();
    assert_eq!(
        unsafe { luna_component_describe(app.0, id, &mut buf) },
        LUNA_OK
    );
    assert_eq!(
        json_of(buf),
        json!({"name": "c::Pos", "size": 8, "align": 4, "fields": [
            {"name": "x", "offset": 0, "kind": "f32", "count": 1},
            {"name": "y", "offset": 4, "kind": "f32", "count": 1}]})
    );
    let bad = r#"{"name": "c::Bad", "size": 4, "align": 4, "fields": [{"name": "v", "offset": 0, "kind": "string"}]}"#;
    let status = unsafe { luna_component_register(app.0, c(bad), bad.len(), &mut found) };
    assert_eq!(status, LUNA_ERR_INVALID);
    assert!(last_error().contains("string"));
}

#[test]
fn json_descriptors_carry_hints_both_ways() {
    let app = App::new();
    let fields = json!([
        {"name": "speed", "offset": 0, "kind": "f32", "count": 1, "hint": {"unit": "m/s"}},
        {"name": "mode", "offset": 4, "kind": "u32", "count": 1,
         "hint": {"values": {"walk": 0, "run": 1}}},
        {"name": "tag", "offset": 8, "kind": "u32", "count": 1, "hint": {"symbol": true}}]);
    let desc = json!({"name": "c::Mover", "size": 12, "align": 4, "fields": fields});
    let id = register(&app, desc.clone());
    let mut buf = LunaBuf::default();
    assert_eq!(
        unsafe { luna_component_describe(app.0, id, &mut buf) },
        LUNA_OK
    );
    assert_eq!(json_of(buf), desc);

    let set = r#"{"mode": "run", "tag": "hero"}"#;
    let e = spawn(&app, &[id], &[0; 12]);
    let status = unsafe { luna_entity_set_json(app.0, e, id, c(set), set.len()) };
    assert_eq!(status, LUNA_OK, "{}", last_error());
    assert_eq!(
        get_json(&app, e, id),
        json!({"speed": 0.0, "mode": "run", "tag": "hero"})
    );

    let mut found = u32::MAX;
    let mut other = desc.clone();
    other["fields"][0]["hint"] = json!({"unit": "km"});
    let other = other.to_string();
    let status = unsafe { luna_component_register(app.0, c(&other), other.len(), &mut found) };
    assert_eq!(status, LUNA_ERR_CONFLICT, "other hints are another layout");
    let unfit = r#"{"name": "c::Unfit", "size": 1, "align": 1,
        "fields": [{"name": "on", "offset": 0, "kind": "bool", "hint": {"unit": "m"}}]}"#;
    let status = unsafe { luna_component_register(app.0, c(unfit), unfit.len(), &mut found) };
    assert_eq!(status, LUNA_ERR_INVALID);
}

#[test]
fn entities_are_spawned_from_packed_bytes_and_read_as_bytes_or_json() {
    let app = App::new();
    let (p, s) = (pos(&app), score(&app));
    let mut data = Vec::new();
    data.extend(1.0f32.to_ne_bytes());
    data.extend(2.0f32.to_ne_bytes());
    data.extend(7u32.to_ne_bytes());
    let e = spawn(&app, &[p, s], &data);
    assert_eq!(get_json(&app, e, p), json!({"x": 1.0, "y": 2.0}));
    assert_eq!(get_u32(&app, e, s), 7);

    let patch = r#"{"y": 5}"#;
    assert_eq!(
        unsafe { luna_entity_set_json(app.0, e, p, c(patch), patch.len()) },
        LUNA_OK
    );
    assert_eq!(get_json(&app, e, p), json!({"x": 1.0, "y": 5.0}));

    let nine = 9u32.to_ne_bytes();
    assert_eq!(
        unsafe { luna_entity_insert(app.0, e, s, nine.as_ptr(), 4) },
        LUNA_OK
    );
    assert_eq!(get_u32(&app, e, s), 9);
    assert_eq!(unsafe { luna_entity_remove(app.0, e, s) }, LUNA_OK);
    assert_eq!(
        unsafe { luna_entity_remove(app.0, e, s) },
        LUNA_ERR_NOT_FOUND
    );
    assert_eq!(unsafe { luna_entity_despawn(app.0, e) }, LUNA_OK);
    let mut buf = LunaBuf::default();
    assert_eq!(
        unsafe { luna_entity_get_json(app.0, e, p, &mut buf) },
        LUNA_ERR_NOT_FOUND
    );
}

#[test]
fn spawn_rejects_bytes_that_do_not_match_the_component_sizes() {
    let app = App::new();
    let p = pos(&app);
    let mut e = 0;
    let short = [0u8; 4];
    let status = unsafe { luna_entity_spawn(app.0, &p, 1, short.as_ptr(), short.len(), &mut e) };
    assert_eq!(status, LUNA_ERR_INVALID);
    let unknown = 999;
    let status = unsafe { luna_entity_spawn(app.0, &unknown, 1, short.as_ptr(), 4, &mut e) };
    assert_eq!(status, LUNA_ERR_NOT_FOUND);
}

fn query(terms: &[LunaTerm]) -> LunaQueryDesc {
    LunaQueryDesc {
        terms: terms.as_ptr(),
        term_count: terms.len(),
        with: ptr::null(),
        with_count: 0,
        without: ptr::null(),
        without_count: 0,
        changed: ptr::null(),
        changed_count: 0,
    }
}

const ENTITY: LunaTerm = LunaTerm {
    access: LUNA_ACCESS_ENTITY,
    component: 0,
};

fn read(c: u32) -> LunaTerm {
    LunaTerm {
        access: LUNA_ACCESS_READ,
        component: c,
    }
}

fn write(c: u32) -> LunaTerm {
    LunaTerm {
        access: LUNA_ACCESS_WRITE,
        component: c,
    }
}

/// Doubles each score; where the result is 6, despawns the row and spawns a score of 1000.
unsafe extern "C" fn double_scores(
    user: *mut c_void,
    chunk: *const LunaChunk,
    cmds: *mut LunaCommands,
) -> LunaStatus {
    let chunk = unsafe { &*chunk };
    let score_id = unsafe { *(user as *const u32) };
    let entities = unsafe { std::slice::from_raw_parts(chunk.entities, chunk.len) };
    let col = unsafe { *chunk.columns.add(1) } as *mut u32;
    for (r, &e) in entities.iter().enumerate() {
        let v = unsafe { &mut *col.add(r) };
        *v *= 2;
        if *v == 6 {
            let bytes = 1000u32.to_ne_bytes();
            let mut spawned = 0;
            unsafe {
                luna_commands_despawn(cmds, e);
                luna_commands_spawn(cmds, &score_id, 1, bytes.as_ptr(), 4, &mut spawned);
            }
            assert_ne!(spawned, 0);
        }
    }
    LUNA_OK
}

fn create_query(app: &App, terms: &[LunaTerm]) -> *mut LunaQuery {
    let mut q = ptr::null_mut();
    let status = unsafe { luna_query_create(app.0, &query(terms), &mut q) };
    assert_eq!(status, LUNA_OK, "{}", last_error());
    q
}

fn scores(app: &App, s: u32) -> Vec<u32> {
    unsafe extern "C" fn collect(
        user: *mut c_void,
        chunk: *const LunaChunk,
        _: *mut LunaCommands,
    ) -> LunaStatus {
        let out = unsafe { &mut *(user as *mut Vec<u32>) };
        let chunk = unsafe { &*chunk };
        let col = unsafe { *chunk.columns } as *const u32;
        out.extend((0..chunk.len).map(|r| unsafe { *col.add(r) }));
        LUNA_OK
    }
    let q = create_query(app, &[read(s)]);
    let mut out = Vec::new();
    let user = &mut out as *mut Vec<u32> as *mut c_void;
    assert_eq!(
        unsafe { luna_query_for_each_chunk(app.0, q, Some(collect), user) },
        LUNA_OK
    );
    unsafe { luna_query_destroy(q) };
    out.sort();
    out
}

#[test]
fn a_query_hands_chunks_to_a_callback_and_applies_its_commands_afterwards() {
    let app = App::new();
    let mut s = score(&app);
    for v in 1..=4u32 {
        spawn(&app, &[s], &v.to_ne_bytes());
    }
    let q = create_query(&app, &[ENTITY, write(s)]);
    let user = &mut s as *mut u32 as *mut c_void;
    let status = unsafe { luna_query_for_each_chunk(app.0, q, Some(double_scores), user) };
    assert_eq!(status, LUNA_OK);
    unsafe { luna_query_destroy(q) };
    assert_eq!(scores(&app, s), vec![2, 4, 8, 1000]);
}

#[test]
fn a_parallel_query_visits_every_row_once_across_worker_threads() {
    let app = App::new();
    let mut s = score(&app);
    for v in 0..10_000u32 {
        spawn(&app, &[s], &(v % 4).to_ne_bytes());
    }
    let q = create_query(&app, &[ENTITY, write(s)]);
    let user = &mut s as *mut u32 as *mut c_void;
    let status = unsafe { luna_query_par_for_each_chunk(app.0, q, Some(double_scores), user) };
    assert_eq!(status, LUNA_OK);
    unsafe { luna_query_destroy(q) };
    let all = scores(&app, s);
    let count = |v| all.iter().filter(|&&x| x == v).count();
    assert_eq!(all.len(), 10_000);
    assert_eq!(
        (count(0), count(2), count(4), count(1000)),
        (2_500, 2_500, 2_500, 2_500)
    );
}

#[test]
fn a_failing_chunk_callback_makes_the_query_call_fail() {
    unsafe extern "C" fn fail(
        _: *mut c_void,
        _: *const LunaChunk,
        _: *mut LunaCommands,
    ) -> LunaStatus {
        -42
    }
    let app = App::new();
    let s = score(&app);
    spawn(&app, &[s], &1u32.to_ne_bytes());
    let q = create_query(&app, &[read(s)]);
    let status = unsafe { luna_query_for_each_chunk(app.0, q, Some(fail), ptr::null_mut()) };
    assert_eq!(status, -42);
    assert!(last_error().contains("-42"));
    unsafe { luna_query_destroy(q) };
}

/// `game.total`: sums every score through the C API, re-entering the App it was invoked on.
unsafe extern "C" fn total(
    user: *mut c_void,
    app: *mut LunaApp,
    _args: *const c_char,
    _len: usize,
    result: *mut LunaResult,
) -> LunaStatus {
    let s = unsafe { *(user as *const u32) };
    let app = std::mem::ManuallyDrop::new(App(app));
    let sum: u32 = scores(&app, s).iter().sum();
    let json = json!({ "total": sum }).to_string();
    unsafe { luna_result_set(result, c(&json), json.len()) }
}

unsafe extern "C" fn add_one(
    _: *mut c_void,
    chunk: *const LunaChunk,
    _: *mut LunaCommands,
) -> LunaStatus {
    let chunk = unsafe { &*chunk };
    let col = unsafe { *chunk.columns } as *mut u32;
    for r in 0..chunk.len {
        unsafe { *col.add(r) += 1 };
    }
    LUNA_OK
}

fn invoke(app: &App, id: &str) -> Result<Value, LunaStatus> {
    let mut buf = LunaBuf::default();
    match unsafe { luna_capability_invoke(app.0, c(id), id.len(), ptr::null(), 0, &mut buf) } {
        LUNA_OK => Ok(json_of(buf)),
        s => Err(s),
    }
}

fn begin(app: &App, module: &str) -> LunaStatus {
    unsafe { luna_module_begin(app.0, c(module), module.len()) }
}

fn add_system(app: &App, terms: &[LunaTerm], parallel: bool, out: &mut u64) -> LunaStatus {
    let name = "add_one";
    unsafe {
        luna_system_add(
            app.0,
            c(name),
            name.len(),
            LUNA_STAGE_UPDATE,
            &query(terms),
            Some(add_one),
            ptr::null_mut(),
            parallel,
            out,
        )
    }
}

fn update(app: &App) {
    assert_eq!(unsafe { luna_app_update(app.0) }, LUNA_OK);
}

#[test]
fn c_systems_and_capabilities_belong_to_the_open_module_and_go_away_with_it() {
    let app = App::new();
    let s: &'static mut u32 = Box::leak(Box::new(score(&app)));
    for _ in 0..1000 {
        spawn(&app, &[*s], &0u32.to_ne_bytes());
    }
    let module = "c.game";
    assert_eq!(begin(&app, module), LUNA_OK);
    let mut sys = 0;
    assert_eq!(
        add_system(&app, &[write(*s)], true, &mut sys),
        LUNA_OK,
        "{}",
        last_error()
    );
    let desc = r#"{"id": "game.total", "effects": "read_only", "summary": "Sums all scores.",
        "examples": [{"args": {}, "note": "sum"}]}"#;
    let user = s as *mut u32 as *mut c_void;
    let status = unsafe { luna_capability_register(app.0, c(desc), desc.len(), Some(total), user) };
    assert_eq!(status, LUNA_OK, "{}", last_error());
    assert_eq!(unsafe { luna_module_end(app.0) }, LUNA_OK);

    update(&app);
    update(&app);
    assert_eq!(invoke(&app, "game.total"), Ok(json!({"total": 2000})));
    let mut buf = LunaBuf::default();
    unsafe { luna_capability_catalog(app.0, &mut buf) };
    assert!(take(buf).contains("Sums all scores."));
    let mut buf = LunaBuf::default();
    unsafe { luna_module_list(app.0, &mut buf) };
    let list = json_of(buf);
    let modules = list["modules"].as_array().unwrap();
    let game = modules.iter().find(|m| m["name"] == module).unwrap();
    assert_eq!(game["systems"], json!(["add_one"]));
    assert_eq!(game["capabilities"], json!(["game.total"]));

    assert_eq!(
        unsafe { luna_module_disable(app.0, c(module), module.len()) },
        LUNA_OK
    );
    update(&app);
    assert_eq!(invoke(&app, "game.total"), Err(LUNA_ERR_NOT_FOUND));
    assert_eq!(
        unsafe { luna_module_enable(app.0, c(module), module.len()) },
        LUNA_OK
    );
    update(&app);
    assert_eq!(invoke(&app, "game.total"), Ok(json!({"total": 3000})));

    assert_eq!(unsafe { luna_system_remove(app.0, sys) }, LUNA_OK);
    update(&app);
    assert_eq!(invoke(&app, "game.total"), Ok(json!({"total": 3000})));
    assert_eq!(
        unsafe { luna_system_remove(app.0, sys) },
        LUNA_ERR_NOT_FOUND
    );
}

#[test]
fn a_system_added_to_a_disabled_module_runs_once_it_is_enabled() {
    let app = App::new();
    let s = score(&app);
    let e = spawn(&app, &[s], &0u32.to_ne_bytes());
    let module = "c.later";
    assert_eq!(begin(&app, module), LUNA_OK);
    assert_eq!(unsafe { luna_module_end(app.0) }, LUNA_OK);
    assert_eq!(
        unsafe { luna_module_disable(app.0, c(module), module.len()) },
        LUNA_OK
    );
    assert_eq!(begin(&app, module), LUNA_OK);
    let mut sys = 0;
    assert_eq!(add_system(&app, &[write(s)], false, &mut sys), LUNA_OK);
    assert_eq!(unsafe { luna_module_end(app.0) }, LUNA_OK);
    update(&app);
    assert_eq!(get_u32(&app, e, s), 0);
    assert_eq!(
        unsafe { luna_module_enable(app.0, c(module), module.len()) },
        LUNA_OK
    );
    update(&app);
    assert_eq!(get_u32(&app, e, s), 1);
}

#[test]
fn registrations_need_an_open_module_created_through_the_c_api() {
    let app = App::new();
    let s = score(&app);
    let mut sys = 0;
    assert_eq!(
        add_system(&app, &[read(s)], false, &mut sys),
        LUNA_ERR_FAILED
    );
    assert!(last_error().contains("luna_module_begin"));
    assert_eq!(begin(&app, "luna.core"), LUNA_ERR_FAILED);
    assert_eq!(begin(&app, "c.one"), LUNA_OK);
    assert_eq!(begin(&app, "c.two"), LUNA_ERR_FAILED);
}

#[test]
fn a_failing_capability_callback_reports_its_message() {
    unsafe extern "C" fn refuse(
        _: *mut c_void,
        _: *mut LunaApp,
        _: *const c_char,
        _: usize,
        r: *mut LunaResult,
    ) -> LunaStatus {
        let msg = "not today";
        unsafe { luna_result_set(r, c(msg), msg.len()) };
        LUNA_ERR_FAILED
    }
    let app = App::new();
    assert_eq!(begin(&app, "c.refuse"), LUNA_OK);
    let desc = r#"{"id": "game.refuse", "effects": "mutating"}"#;
    let status = unsafe {
        luna_capability_register(app.0, c(desc), desc.len(), Some(refuse), ptr::null_mut())
    };
    assert_eq!(status, LUNA_OK);
    assert_eq!(unsafe { luna_module_end(app.0) }, LUNA_OK);
    assert_eq!(invoke(&app, "game.refuse"), Err(LUNA_ERR_FAILED));
    assert!(last_error().contains("not today"));
}

#[test]
fn a_capability_callback_returning_invalid_reaches_agents_as_invalid_params() {
    unsafe extern "C" fn picky(
        _: *mut c_void,
        _: *mut LunaApp,
        _: *const c_char,
        _: usize,
        r: *mut LunaResult,
    ) -> LunaStatus {
        let msg = "`speed` must be a number";
        unsafe { luna_result_set(r, c(msg), msg.len()) };
        LUNA_ERR_INVALID
    }
    let app = App::new();
    assert_eq!(begin(&app, "c.picky"), LUNA_OK);
    let desc = r#"{"id": "game.picky.set", "effects": "mutating"}"#;
    let status = unsafe {
        luna_capability_register(app.0, c(desc), desc.len(), Some(picky), ptr::null_mut())
    };
    assert_eq!(status, LUNA_OK);
    assert_eq!(unsafe { luna_module_end(app.0) }, LUNA_OK);
    assert_eq!(invoke(&app, "game.picky.set"), Err(LUNA_ERR_INVALID));

    // SAFETY: a `LunaApp` is the library's `App`.
    let rust_app = unsafe { &mut *(app.0 as *mut luna_app::App) };
    let error = rust_app.invoke("game.picky.set", json!({})).unwrap_err();
    let error = luna_agent_link::protocol::rpc_error(&error);
    assert_eq!(error["code"], -32602);
    assert_eq!(error["message"], "`speed` must be a number");
    assert_eq!(error["data"]["status"], "INVALID");
}

#[test]
fn the_last_error_is_cleared_at_the_start_of_every_call() {
    let app = App::new();
    let name = "no.such";
    let status = unsafe { luna_module_disable(app.0, c(name), name.len()) };
    assert_eq!(status, LUNA_ERR_NOT_FOUND);
    assert_eq!(unsafe { luna_app_update(app.0) }, LUNA_OK);
    assert_eq!(last_error(), "");
}

#[test]
fn a_component_descriptor_with_a_bad_count_is_rejected() {
    let app = App::new();
    let desc = r#"{"name": "game::Bad", "size": 4, "align": 4,
                   "fields": [{"name": "v", "offset": 0, "kind": "u32", "count": "two"}]}"#;
    let mut id = 0;
    let status = unsafe { luna_component_register(app.0, c(desc), desc.len(), &mut id) };
    assert_eq!(status, LUNA_ERR_INVALID);
    assert!(last_error().contains("count"), "{}", last_error());
}

#[test]
fn hot_module_entry_points_report_missing_files_and_reload_static_modules() {
    let app = App::new();
    let path = "no/such/libcounter.so";
    let mut name = LunaBuf::default();
    let status =
        unsafe { luna_module_load_hot(app.0, path.as_ptr().cast(), path.len(), &mut name) };
    assert_eq!(status, LUNA_ERR_FAILED);
    assert!(last_error().contains(path), "{}", last_error());

    let core = "luna.core";
    let status = unsafe { luna_module_reload(app.0, core.as_ptr().cast(), core.len()) };
    assert_eq!(
        status, LUNA_ERR_FAILED,
        "the core module cannot be disabled, so not reloaded"
    );
    let unknown = "no.such.module";
    assert_eq!(
        unsafe { luna_module_unload(app.0, unknown.as_ptr().cast(), unknown.len()) },
        LUNA_ERR_NOT_FOUND
    );
}

#[test]
fn luna_module_begin_manifest_takes_requires_and_apis_as_tables() {
    let app = App::new();
    let begin = |manifest: Value| {
        let json = manifest.to_string();
        unsafe { luna_module_begin_manifest(app.0, c(&json), json.len()) }
    };
    // A list of `{name, version}` records is no `requires` table.
    let listed = json!({"module": {"name": "c.tables", "version": "0.1.0"},
        "requires": [{"name": "luna.core", "version": "*"}]});
    assert_eq!(begin(listed), LUNA_ERR_INVALID);
    assert!(last_error().contains("/requires"), "{}", last_error());
    let manifest = json!({
        "module": {"name": "c.tables", "version": "0.1.0", "provides": {"apis": {"c.tables.v1": 2}}},
        "requires": {"luna.core": "*"},
    });
    assert_eq!(begin(manifest), LUNA_OK, "{}", last_error());
    assert_eq!(unsafe { luna_module_end(app.0) }, LUNA_OK);
    let mut buf = LunaBuf::default();
    assert_eq!(unsafe { luna_module_list(app.0, &mut buf) }, LUNA_OK);
    let list = json_of(buf);
    let module = (list["modules"].as_array().unwrap().iter())
        .find(|m| m["name"] == "c.tables")
        .unwrap()
        .clone();
    assert_eq!(module["requires"], json!({"luna.core": "*"}));
    assert_eq!(module["provides"]["apis"], json!({"c.tables.v1": 2}));
}

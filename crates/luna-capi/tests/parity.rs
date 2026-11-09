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
        let status =
            unsafe { luna_entity_spawn(self.0, &id, 1, v.to_ne_bytes().as_ptr(), 4, &mut e) };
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
    assert_eq!(
        add_system(&app, "fail", s, (failing as *mut LunaStatus).cast()),
        LUNA_OK
    );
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

fn invoke(app: &App, id: &str, args: &str) -> Result<Value, LunaStatus> {
    let mut buf = LunaBuf::default();
    match unsafe { luna_capability_invoke(app.0, c(id), id.len(), c(args), args.len(), &mut buf) } {
        LUNA_OK => Ok(serde_json::from_str(&take(buf)).unwrap()),
        s => Err(s),
    }
}

fn register_system(app: &App, desc: Value, user: *mut c_void) -> LunaStatus {
    let json = desc.to_string();
    let mut id = 0;
    unsafe { luna_system_register(app.0, c(&json), json.len(), Some(add_one), user, &mut id) }
}

fn listed_system(app: &App, name: &str) -> (String, Value) {
    let list = invoke(app, "schedule.list", "").unwrap();
    for stage in list["stages"].as_array().unwrap() {
        for s in stage["systems"].as_array().unwrap() {
            if s["name"] == name {
                return (stage["stage"].as_str().unwrap().to_string(), s.clone());
            }
        }
    }
    panic!("system `{name}` is not scheduled")
}

#[test]
fn a_c_system_declared_as_json_runs_in_the_fixed_stage_with_its_labels() {
    let app = App::new();
    let s = app.score();
    let e = app.spawn(s, 0);
    assert_eq!(unsafe { luna_platform_add_module(app.0) }, LUNA_OK);
    app.begin("c.game");
    let desc = json!({"name": "tick", "stage": "fixed", "labels": ["game.tick"],
        "terms": [{"access": "write", "component": "game::Score"}]});
    assert_eq!(
        register_system(&app, desc, ptr::null_mut()),
        LUNA_OK,
        "{}",
        last_error()
    );
    app.end();
    let (stage, system) = listed_system(&app, "tick");
    assert_eq!(stage, "fixed");
    assert_eq!(system["module"], json!("c.game"));
    assert_eq!(system["labels"], json!(["game.tick"]));
    assert_eq!(system["exclusive"], json!(false));
    assert_eq!(unsafe { luna_platform_step(app.0, 0.05) }, LUNA_OK);
    assert!(app.get(e, s) >= 1, "the fixed stage ran the system");
}

#[test]
fn a_c_system_declaration_with_unknown_names_is_invalid() {
    let app = App::new();
    app.begin("c.game");
    let desc = json!({"name": "tick", "terms": [{"access": "write", "component": "game::None"}]});
    assert_eq!(
        register_system(&app, desc, ptr::null_mut()),
        LUNA_ERR_INVALID
    );
    assert!(last_error().contains("game::None"), "{}", last_error());
}

#[test]
fn a_parallel_c_system_over_few_rows_runs_on_the_calling_thread() {
    use std::collections::HashSet;
    use std::sync::Mutex;
    use std::thread::{self, ThreadId};

    unsafe extern "C" fn note_thread(
        user: *mut c_void,
        _: *const LunaChunk,
        _: *mut LunaCommands,
    ) -> LunaStatus {
        let seen = unsafe { &*(user as *const Mutex<HashSet<ThreadId>>) };
        seen.lock().unwrap().insert(thread::current().id());
        LUNA_OK
    }
    let app = App::new();
    let s = app.score();
    for v in 0..10_000 {
        app.spawn(s, v);
    }
    let seen: &'static Mutex<HashSet<ThreadId>> = Box::leak(Box::default());
    app.begin("c.game");
    let json = json!({"name": "count", "parallel": true,
        "terms": [{"access": "write", "component": "game::Score"}]})
    .to_string();
    let mut id = 0;
    let user = (seen as *const Mutex<HashSet<ThreadId>>).cast_mut().cast();
    let status = unsafe {
        luna_system_register(
            app.0,
            c(&json),
            json.len(),
            Some(note_thread),
            user,
            &mut id,
        )
    };
    assert_eq!(status, LUNA_OK, "{}", last_error());
    app.end();
    app.update();
    let seen = seen.lock().unwrap();
    assert_eq!(*seen, HashSet::from([thread::current().id()]));
}

#[test]
fn events_read2_hands_out_the_step_and_flags_of_each_event() {
    let app = App::new();
    let json = json!({"record": {"name": "game::Hit", "size": 4, "align": 4,
        "fields": [{"name": "damage", "offset": 0, "kind": "u32"}]}, "capacity": 8, "payload_bytes": 64})
    .to_string();
    let mut ch = 0;
    let status = unsafe { luna_events_register(app.0, c(&json), json.len(), &mut ch) };
    assert_eq!(status, LUNA_OK, "{}", last_error());
    let mut seq = 0;
    let record = 7u32.to_ne_bytes();
    let sent =
        unsafe { luna_events_send(app.0, ch, record.as_ptr(), 4, b"xy".as_ptr(), 2, &mut seq) };
    assert_eq!(sent, LUNA_OK);
    let (mut cursor, mut buf, mut count) = (0u64, LunaBuf::default(), 0usize);
    let read = unsafe { luna_events_read2(app.0, ch, &mut cursor, &mut buf, &mut count) };
    assert_eq!(read, LUNA_OK, "{}", last_error());
    assert_eq!((count, cursor), (1, seq + 1));
    let bytes = unsafe { std::slice::from_raw_parts(buf.ptr, buf.len) }.to_vec();
    unsafe { luna_buf_free(&mut buf) };
    assert_eq!(bytes.len(), 32 + 8);
    let header = unsafe { (bytes.as_ptr() as *const LunaEventHeader2).read_unaligned() };
    assert_eq!(
        (
            header.seq,
            header.step,
            header.record_len,
            header.payload_len,
            header.flags
        ),
        (seq, 0, 4, 2, 0)
    );
    assert_eq!(&bytes[32..38], &[7, 0, 0, 0, b'x', b'y']);
}

fn add_module(app: &App, name: &str) -> LunaStatus {
    unsafe { luna_app_add_module(app.0, c(name), name.len()) }
}

fn begin_manifest(app: &App, manifest: Value) -> LunaStatus {
    let json = manifest.to_string();
    unsafe { luna_module_begin_manifest(app.0, c(&json), json.len()) }
}

#[test]
fn modules_linked_into_the_library_are_added_by_name() {
    let app = App::new();
    assert_eq!(add_module(&app, "luna.nope"), LUNA_ERR_NOT_FOUND);
    assert!(last_error().contains("luna.logic"), "{}", last_error());
    assert_eq!(add_module(&app, "luna.logic"), LUNA_OK, "{}", last_error());
    assert_eq!(app.module("luna.logic")["state"], json!("enabled"));
    let name = "luna.logic";
    assert_eq!(
        unsafe { luna_module_disable(app.0, c(name), name.len()) },
        LUNA_OK
    );
    assert_eq!(add_module(&app, "luna.logic"), LUNA_OK, "{}", last_error());
    assert_eq!(app.module("luna.logic")["state"], json!("enabled"));
}

#[test]
fn a_c_module_begins_with_a_manifest_that_is_resolved_like_any_other() {
    let app = App::new();
    let manifest = json!({"name": "c.combat", "version": "0.3.1",
        "requires": [{"name": "luna.logic", "version": "*"}]});
    assert_eq!(begin_manifest(&app, manifest.clone()), LUNA_ERR_FAILED);
    assert!(last_error().contains("luna.logic"), "{}", last_error());
    assert_eq!(
        begin_manifest(
            &app,
            json!({"name": "c.x", "version": "1.0.0", "colour": 1})
        ),
        LUNA_ERR_INVALID
    );
    assert_eq!(add_module(&app, "luna.logic"), LUNA_OK);
    assert_eq!(begin_manifest(&app, manifest), LUNA_OK, "{}", last_error());
    app.end();
    let listed = app.module("c.combat");
    assert_eq!(listed["state"], json!("enabled"));
    assert_eq!(listed["version"], json!("0.3.1"));
    assert_eq!(listed["requires"][0]["name"], json!("luna.logic"));
}

impl App {
    fn id(&self, name: &str) -> u32 {
        let mut id = u32::MAX;
        let status = unsafe { luna_component_id(self.0, c(name), name.len(), &mut id) };
        assert_eq!(status, LUNA_OK, "{name}");
        id
    }

    fn insert(&self, e: u64, id: u32, len: usize) -> LunaStatus {
        let zeros = vec![0u8; len];
        unsafe { luna_entity_insert(self.0, e, id, zeros.as_ptr(), len) }
    }
}

#[test]
fn c_writes_to_managed_components_and_outputs_it_did_not_create_are_denied() {
    let app = App::new();
    let s = app.score();
    let [parent, child] = [0, 1].map(|v| app.spawn(s, v));
    assert_eq!(
        unsafe { luna_entity_attach(app.0, child, parent, 0) },
        LUNA_OK
    );
    let h = app.id("luna-ecs::Hierarchy");
    assert_eq!(app.insert(child, h, 40), LUNA_ERR_DENIED);
    assert!(last_error().contains("Hierarchy"), "{}", last_error());
    assert_eq!(
        unsafe { luna_entity_remove(app.0, child, h) },
        LUNA_ERR_DENIED
    );
    let json = r#"{"parent": 0}"#;
    let set = unsafe { luna_entity_set_json(app.0, child, h, c(json), json.len()) };
    assert_eq!(set, LUNA_ERR_DENIED);
    let mut e = 0;
    let zeros = [0u8; 40];
    let spawn = unsafe { luna_entity_spawn(app.0, &h, 1, zeros.as_ptr(), 40, &mut e) };
    assert_eq!(spawn, LUNA_ERR_DENIED);

    assert_eq!(unsafe { luna_physics_add_module(app.0) }, LUNA_OK);
    let global = app.id("luna-scene::GlobalTransform");
    assert_eq!(app.insert(child, global, 48), LUNA_ERR_DENIED);
    let own = app.register(json!({"name": "game::Out", "size": 4, "align": 4,
        "fields": [{"name": "v", "offset": 0, "kind": "u32"}], "flags": ["output"]}));
    assert_eq!(app.insert(child, own, 4), LUNA_OK, "{}", last_error());
}

/// Records inserting a zeroed `component` on every row; returns the first failing status.
struct Insert {
    component: u32,
    size: usize,
}

unsafe extern "C" fn insert_each(
    user: *mut c_void,
    chunk: *const LunaChunk,
    cmds: *mut LunaCommands,
) -> LunaStatus {
    let insert = unsafe { &*(user as *const Insert) };
    let chunk = unsafe { &*chunk };
    let zeros = vec![0u8; insert.size];
    for r in 0..chunk.len {
        let e = unsafe { *chunk.entities.add(r) };
        let (id, len) = (insert.component, insert.size);
        let s = unsafe { luna_commands_insert(cmds, e, id, zeros.as_ptr(), len) };
        if s != LUNA_OK {
            return s;
        }
    }
    LUNA_OK
}

#[test]
fn commands_of_a_c_query_may_not_write_managed_components() {
    let app = App::new();
    let s = app.score();
    app.spawn(s, 0);
    let terms = [
        LunaTerm {
            access: LUNA_ACCESS_ENTITY,
            component: 0,
        },
        LunaTerm {
            access: LUNA_ACCESS_READ,
            component: s,
        },
    ];
    let desc = LunaQueryDesc {
        terms: terms.as_ptr(),
        term_count: 2,
        with: ptr::null(),
        with_count: 0,
        without: ptr::null(),
        without_count: 0,
        changed: ptr::null(),
        changed_count: 0,
    };
    let mut q = ptr::null_mut();
    assert_eq!(unsafe { luna_query_create(app.0, &desc, &mut q) }, LUNA_OK);
    let mut insert = Insert {
        component: app.id("luna-ecs::Hierarchy"),
        size: 40,
    };
    let user = (&mut insert as *mut Insert).cast();
    let status = unsafe { luna_query_for_each_chunk(app.0, q, Some(insert_each), user) };
    assert_eq!(status, LUNA_ERR_DENIED);
    unsafe { luna_query_destroy(q) };
}

#[test]
fn a_declared_c_system_may_write_only_what_it_declares() {
    let app = App::new();
    let s = app.score();
    let other = app.register(json!({"name": "game::Other", "size": 4, "align": 4,
        "fields": [{"name": "v", "offset": 0, "kind": "u32"}]}));
    app.spawn(s, 0);
    app.begin("c.game");
    let managed = json!({"name": "links", "writes": ["luna-ecs::Hierarchy"]});
    assert_eq!(
        register_system(&app, managed, ptr::null_mut()),
        LUNA_ERR_DENIED
    );
    assert!(last_error().contains("Hierarchy"), "{}", last_error());

    let insert: &'static mut Insert = Box::leak(Box::new(Insert {
        component: other,
        size: 4,
    }));
    let json = json!({"name": "spill",
        "terms": [{"access": "entity"}, {"access": "read", "component": "game::Score"}]})
    .to_string();
    let mut id = 0;
    let user = (insert as *mut Insert).cast();
    let status = unsafe {
        luna_system_register(
            app.0,
            c(&json),
            json.len(),
            Some(insert_each),
            user,
            &mut id,
        )
    };
    assert_eq!(status, LUNA_OK, "{}", last_error());
    app.end();
    app.update();
    assert_eq!(app.module("c.game")["state"], json!("faulted"));
}

/// What `reach_out` reads and sends, and the statuses it saw.
struct Reach {
    source: u64,
    bonus: u32,
    score: u32,
    ping: u32,
    pong: u32,
    cursor: u64,
    statuses: [LunaStatus; 4],
}

/// Sets each score to the source's bonus plus the pings read, and sends one pong per row;
/// records the status of reading the bonus, reading the score, reading pings and sending.
unsafe extern "C" fn reach_out(
    user: *mut c_void,
    chunk: *const LunaChunk,
    cmds: *mut LunaCommands,
) -> LunaStatus {
    let r = unsafe { &mut *(user as *mut Reach) };
    let chunk = unsafe { &*chunk };
    let (mut p, mut len) = (ptr::null(), 0);
    r.statuses[0] = unsafe { luna_commands_get(cmds, r.source, r.bonus, &mut p, &mut len) };
    let bonus = if r.statuses[0] == LUNA_OK {
        unsafe { (p as *const u32).read_unaligned() }
    } else {
        0
    };
    let (mut q, mut qlen) = (ptr::null(), 0);
    let first = unsafe { *chunk.entities };
    r.statuses[1] = unsafe { luna_commands_get(cmds, first, r.score, &mut q, &mut qlen) };
    let (mut buf, mut count) = (LunaBuf::default(), 0);
    r.statuses[2] =
        unsafe { luna_commands_read_events(cmds, r.ping, &mut r.cursor, &mut buf, &mut count) };
    let mut pings = 0;
    if r.statuses[2] == LUNA_OK {
        let bytes = unsafe { std::slice::from_raw_parts(buf.ptr, buf.len) };
        for i in 0..count {
            // Each event: a 32-byte header and a 4-byte record padded to 40 bytes.
            pings += u32::from_ne_bytes(bytes[40 * i + 32..40 * i + 36].try_into().unwrap());
        }
        unsafe { luna_buf_free(&mut buf) };
    }
    let col = unsafe { *chunk.columns.add(1) } as *mut u32;
    for row in 0..chunk.len {
        unsafe { *col.add(row) = bonus + pings };
        let pong = 100u32.to_ne_bytes();
        r.statuses[3] =
            unsafe { luna_commands_send_event(cmds, r.pong, pong.as_ptr(), 4, ptr::null(), 0) };
    }
    LUNA_OK
}

/// A channel of `name` records `{v: u32}`.
fn u32_channel(app: &App, name: &str) -> u32 {
    let json = json!({"record": {"name": name, "size": 4, "align": 4,
        "fields": [{"name": "v", "offset": 0, "kind": "u32"}]}, "capacity": 8, "payload_bytes": 0})
    .to_string();
    let mut ch = 0;
    assert_eq!(
        unsafe { luna_events_register(app.0, c(&json), json.len(), &mut ch) },
        LUNA_OK
    );
    ch
}

/// Runs `reach_out` once in a system declared by `extra` over one score; returns what it saw,
/// the score and the pongs sent.
fn reach(extra: Value) -> (Box<Reach>, u32, usize) {
    let app = App::new();
    let score = app.score();
    let bonus = app.register(json!({"name": "game::Bonus", "size": 4, "align": 4,
        "fields": [{"name": "v", "offset": 0, "kind": "u32"}]}));
    let e = app.spawn(score, 0);
    let source = app.spawn(bonus, 5);
    let (ping, pong) = (
        u32_channel(&app, "game::Ping"),
        u32_channel(&app, "game::Pong"),
    );
    let seven = 7u32.to_ne_bytes();
    let sent = unsafe {
        luna_events_send(
            app.0,
            ping,
            seven.as_ptr(),
            4,
            ptr::null(),
            0,
            ptr::null_mut(),
        )
    };
    assert_eq!(sent, LUNA_OK);
    let mut r = Box::new(Reach {
        source,
        bonus,
        score,
        ping,
        pong,
        cursor: 0,
        statuses: [i32::MIN; 4],
    });
    app.begin("c.game");
    let mut desc = json!({"name": "reach",
        "terms": [{"access": "entity"}, {"access": "write", "component": "game::Score"}]});
    desc.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let json = desc.to_string();
    let mut id = 0;
    let user = (&mut *r as *mut Reach).cast();
    let status = unsafe {
        luna_system_register(app.0, c(&json), json.len(), Some(reach_out), user, &mut id)
    };
    assert_eq!(status, LUNA_OK, "{}", last_error());
    app.end();
    app.update();
    let (mut cursor, mut buf, mut pongs) = (0, LunaBuf::default(), 0);
    let read = unsafe { luna_events_read2(app.0, pong, &mut cursor, &mut buf, &mut pongs) };
    assert_eq!(read, LUNA_OK);
    unsafe { luna_buf_free(&mut buf) };
    let got = app.get(e, score);
    (r, got, pongs)
}

#[test]
fn a_declared_c_system_reads_other_entities_and_events_and_sends_events_it_declares() {
    let (r, score, pongs) = reach(json!({"reads": ["game::Bonus"],
        "reads_events": ["game::Ping"], "sends": ["game::Pong"]}));
    assert_eq!(r.statuses[0], LUNA_OK);
    assert_eq!(r.statuses[1], LUNA_ERR_DENIED, "the query writes the score");
    assert_eq!(&r.statuses[2..], &[LUNA_OK, LUNA_OK]);
    assert_eq!(score, 12);
    assert_eq!(pongs, 1);
}

#[test]
fn a_declared_c_system_may_not_read_or_send_what_it_does_not_declare() {
    let (r, score, pongs) = reach(json!({}));
    assert_eq!(r.statuses, [LUNA_ERR_DENIED; 4]);
    assert_eq!(score, 0);
    assert_eq!(pongs, 0);
}

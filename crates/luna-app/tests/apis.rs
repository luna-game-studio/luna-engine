//! API tables: a module provides a described table, another uses it through a typed facade,
//! and the host checks thread classes, sizes and that one module provides each name.

use luna_abi::status;
use luna_app::{
    ApiCall, ApiRegistry, App, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState,
};
use luna_app::{ApiDesc, testing::check_api_locks};
use luna_ecs::{Registry, Stage};
use serde_json::{Value, json};

luna_ecs::component! {
    #[derive(Default)]
    pub struct Number { pub value: u32 }
}

luna_app::api! {
    /// Typed calls into `game.math.v1`.
    pub mod math = "game.math.v1", minor 0 {
        /// Twice the number.
        0 => #[since(0)] #[thread(chunk)] #[status(OK, INVALID)]
            fn double(Number) -> Number;
        /// Adds the number to the `game.math` total and returns the new total.
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, INVALID, WRONG_PHASE)]
            fn add(Number) -> Number;
    }
}

thread_local! {
    static TOTAL: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static DOUBLED: std::cell::RefCell<Vec<Result<Number, i32>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Provides `game.math.v1` under the name `name`.
struct Math(&'static str);

fn math(call: &mut ApiCall) -> i32 {
    let Ok(n) = call.input::<Number>() else {
        return status::INVALID;
    };
    let value = match call.entry {
        0 => n.value * 2,
        _ => {
            let Some(registry) = call.registry.write() else {
                return status::WRONG_PHASE;
            };
            let _ = registry;
            TOTAL.set(TOTAL.get() + n.value);
            TOTAL.get()
        }
    };
    call.output(&Number { value })
}

impl Module for Math {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(self.0, "1.0.0").provides_api("game.math.v1", 0)
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        TOTAL.set(0);
        ctx.provide(math::table(), math)
    }
}

/// Calls `double` from a system each update and keeps the results.
struct User;

impl Module for User {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.user", "1.0.0").uses_api("game.math.v1", 0)
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let api = ctx.api("game.math.v1")?;
        ctx.add_system(Stage::Update, "user.double", move |w: &mut Registry| {
            let r = math::double(&api, &*w, &Number { value: 21 });
            DOUBLED.with_borrow_mut(|d| d.push(r));
        });
        Ok(())
    }
}

#[test]
fn a_module_calls_another_modules_api_through_its_typed_facade() {
    let mut app = App::new();
    app.add_module(Math("game.math")).unwrap();
    app.add_module(User).unwrap();
    app.update();
    assert_eq!(DOUBLED.take(), [Ok(Number { value: 42 })]);
}

#[test]
fn an_exclusive_entry_called_with_a_shared_registry_is_a_wrong_phase() {
    let mut app = App::new();
    app.add_module(Math("game.math")).unwrap();
    let api = app.api("game.math.v1").unwrap();
    let one = Number { value: 1 };
    assert_eq!(
        math::add(&api, &app.registry, &one),
        Err(status::WRONG_PHASE)
    );
    assert_eq!(
        math::add(&api, &mut app.registry, &one),
        Ok(Number { value: 1 })
    );
    assert_eq!(
        math::add(&api, &mut app.registry, &one),
        Ok(Number { value: 2 })
    );
    assert_eq!(
        math::double(&api, &mut app.registry, &one),
        Ok(Number { value: 2 }),
        "a chunk entry may also be called exclusively"
    );
}

#[test]
fn input_and_output_buffers_must_fit_the_described_layouts() {
    let mut app = App::new();
    app.add_module(Math("game.math")).unwrap();
    let api = app.api("game.math.v1").unwrap();
    let call = |entry, input: &[u8], out: &mut [u8]| {
        api.call_raw(entry, ApiRegistry::Chunk(&app.registry), input, out)
    };
    let mut out = [0u8; 8];
    assert_eq!(call(0, &[1, 0, 0], &mut out), status::INVALID);
    assert_eq!(call(0, &[3, 0, 0, 0], &mut out[..3]), status::INVALID);
    assert_eq!(call(9, &[], &mut out), status::NOT_FOUND);
    assert_eq!(call(0, &[3, 0, 0, 0], &mut out), status::OK);
    assert_eq!(out, [6, 0, 0, 0, 0, 0, 0, 0]);
}

#[test]
fn one_module_provides_a_name_at_a_time_and_another_can_take_over() {
    let mut app = App::new();
    app.add_module(Math("game.math")).unwrap();
    app.add_module(User).unwrap();
    assert_eq!(
        app.add_module(Math("game.math2")).unwrap_err(),
        ModuleError::DuplicateApi {
            api: "game.math.v1".into(),
            owner: "game.math".into(),
        }
    );
    app.disable_module("game.math").unwrap();
    assert_eq!(app.module_state("game.user"), Some(ModuleState::Suspended));
    assert!(app.api("game.math.v1").is_none());
    app.enable_module("game.math2").unwrap();
    assert!(app.api("game.math.v1").is_some());
}

/// Asks for `game.math.v1` without listing it in its manifest.
struct Unlisted;

impl Module for Unlisted {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.unlisted", "1.0.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.api("game.math.v1").map(|_| ())
    }
}

#[test]
fn a_module_gets_handles_only_to_apis_its_manifest_uses() {
    let mut app = App::new();
    app.add_module(Math("game.math")).unwrap();
    let err = app.add_module(Unlisted).unwrap_err();
    assert!(err.to_string().contains("does not list"), "{err}");
}

/// Provides `game.math.v1` with an implementation that panics.
struct Panics;

impl Module for Panics {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.panics", "1.0.0").provides_api("game.math.v1", 0)
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.provide(math::table(), |_| panic!("provider bug"))
    }
}

#[test]
fn a_panicking_provider_returns_panic_to_its_caller_and_faults() {
    let mut app = App::new();
    app.add_module(Panics).unwrap();
    let api = app.api("game.math.v1").unwrap();
    let r = math::double(&api, &app.registry, &Number { value: 1 });
    assert_eq!(r, Err(status::PANIC));
    let again = math::double(&api, &app.registry, &Number { value: 1 });
    assert_eq!(again, Err(status::FAILED));
    app.update();
    assert_eq!(app.module_state("game.panics"), Some(ModuleState::Faulted));
    assert!(app.api("game.math.v1").is_none());
}

luna_ecs::component! {
    /// A record the compiler pads: a byte, then a u64, then a u16.
    #[derive(Default)]
    pub struct Padded { pub flag: u8, pub wide: u64, pub small: u16 }
}

luna_app::api! {
    pub mod pad = "game.pad.v1", minor 0 {
        0 => #[since(0)] #[thread(chunk)] #[status(OK)]
            fn widen(Padded) -> Number;
    }
}

#[test]
fn api_macro_generates_the_facade_and_a_description_with_the_compiler_s_offsets() {
    assert_eq!(math::NAME, "game.math.v1");
    let table = pad::table();
    assert_eq!((table.name.as_str(), table.minor), ("game.pad.v1", 0));
    let field =
        |name, offset, kind| json!({"name": name, "offset": offset, "kind": kind, "count": 1});
    assert_eq!(
        table.description(),
        &json!({
            "api": {"name": "game.pad.v1", "minor": 0},
            "functions": [{
                "name": "widen", "since": 0, "thread": "chunk", "status": ["OK"],
                "input": {"name": "luna-app::Padded", "size": 24, "align": 8, "fields": [
                    field("flag", 0, "u8"), field("wide", 8, "u64"), field("small", 16, "u16"),
                ]},
                "output": {"name": "luna-app::Number", "size": 4, "align": 4,
                           "fields": [field("value", 0, "u32")]},
            }],
        })
    );
    let mut app = App::new();
    app.add_module(Math("game.math")).unwrap();
    let api = app.api(math::NAME).unwrap();
    assert_eq!(api.description(), math::table().description());
    assert_eq!(
        math::double(&api, &app.registry, &Number { value: 4 }),
        Ok(Number { value: 8 })
    );
}

luna_app::api! {
    /// The table's doc comment, for readers of the code.
    pub mod later = "game.later.v1", minor 2 {
        /// The entry's doc comment, for readers of the code.
        0 => #[since(0)] #[thread(chunk)] fn first(Number) -> Number;
        1 => #[since(2)] #[thread(any)] #[status(OK, NOT_FOUND)]
            #[deprecated(note = "use `first`")]
            fn second(Number) -> Number;
        2 => #[since(1)] #[thread(exclusive)] #[status(OK)] fn third(Number) -> Number;
    }
}

#[test]
fn since_thread_status_and_deprecated_attributes_reach_the_description() {
    let table = later::table();
    assert_eq!(table.minor, 2);
    let f = &table.description()["functions"];
    let head = |i: usize| {
        let mut e = f[i].clone();
        let e = e.as_object_mut().unwrap();
        e.remove("input");
        e.remove("output");
        Value::Object(e.clone())
    };
    assert_eq!(
        head(0),
        json!({"name": "first", "since": 0, "thread": "chunk"})
    );
    assert_eq!(
        head(1),
        json!({"name": "second", "since": 2, "thread": "any", "status": ["OK", "NOT_FOUND"],
               "deprecated": "use `first`"})
    );
    assert_eq!(
        head(2),
        json!({"name": "third", "since": 1, "thread": "exclusive", "status": ["OK"]})
    );
}

#[test]
fn an_entry_s_doc_comment_is_not_read_into_the_description() {
    let text = later::table().description().to_string();
    assert!(!text.contains("doc"), "{text}");
    assert!(!text.contains("readers of the code"), "{text}");
}

/// A fresh lock directory for test `name`.
fn lock_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("luna-locks-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn math_app() -> App {
    let mut app = App::new();
    app.add_module(Math("game.math")).unwrap();
    app
}

/// Writes `lock` as the lock of `game.math.v1` in `dir` and checks the math module against it.
fn check_math(dir: &std::path::Path, lock: &Value) -> Result<(), Vec<String>> {
    let text = serde_json::to_string_pretty(lock).unwrap();
    std::fs::write(dir.join("game.math.v1.lock.json"), text).unwrap();
    check_api_locks(math_app, "game.math", dir)
}

#[test]
fn a_provided_table_that_removes_or_changes_an_entry_fails_its_lock_check() {
    let dir = lock_dir("changed");
    let current = math::table().description().clone();
    check_math(&dir, &current).unwrap();

    let mut longer = current.clone();
    let mut halve = longer["functions"][0].clone();
    halve["name"] = json!("halve");
    longer["functions"].as_array_mut().unwrap().push(halve);
    let why = check_math(&dir, &longer).unwrap_err().join("\n");
    assert!(
        why.contains("game.math.v1") && why.contains("`halve` was removed"),
        "{why}"
    );

    let mut other = current.clone();
    other["functions"][0]["thread"] = json!("exclusive");
    let why = check_math(&dir, &other).unwrap_err().join("\n");
    assert!(why.contains("`double` changed"), "{why}");
}

#[test]
fn an_added_entry_without_a_new_minor_fails_its_lock_check() {
    let dir = lock_dir("added");
    let mut shorter = math::table().description().clone();
    shorter["functions"].as_array_mut().unwrap().pop();
    let why = check_math(&dir, &shorter).unwrap_err().join("\n");
    assert!(
        why.contains("`add` is new") && why.contains("since"),
        "{why}"
    );
}

/// Provides `game.math.v1` and `game.pad.v1`.
struct Both;

impl Module for Both {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.both", "1.0.0")
            .provides_api("game.math.v1", 0)
            .provides_api("game.pad.v1", 0)
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.provide(math::table(), math)?;
        ctx.provide(pad::table(), |_| status::OK)
    }
}

fn both() -> App {
    let mut app = App::new();
    app.add_module(Both).unwrap();
    app
}

/// Runs test `name` again in a process of its own with `LUNA_UPDATE_LOCKS=1` and locks in
/// `dir`, since the check reads the variable from the environment; whether that run passed.
fn update_locks(name: &str, dir: &std::path::Path) -> bool {
    let run = std::process::Command::new(std::env::current_exe().unwrap())
        .args([name, "--exact", "--test-threads=1"])
        .env("LUNA_UPDATE_LOCKS", "1")
        .env("LUNA_TEST_LOCK_DIR", dir)
        .output()
        .unwrap();
    run.status.success()
}

/// The lock directory of a test run by [`update_locks`], in that run.
fn updating() -> Option<std::path::PathBuf> {
    std::env::var("LUNA_TEST_LOCK_DIR").ok().map(Into::into)
}

#[test]
fn update_locks_writes_a_lock_json_for_every_provided_table() {
    if let Some(dir) = updating() {
        check_api_locks(both, "game.both", &dir).unwrap();
        return;
    }
    let dir = lock_dir("update");
    let missing = check_api_locks(both, "game.both", &dir)
        .unwrap_err()
        .join("\n");
    assert!(missing.contains("LUNA_UPDATE_LOCKS=1"), "{missing}");
    let name = "update_locks_writes_a_lock_json_for_every_provided_table";
    assert!(update_locks(name, &dir));
    for table in [math::table(), pad::table()] {
        let path = dir.join(format!("{}.lock.json", table.name));
        let lock: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(&lock, table.description(), "{}", path.display());
    }
    check_api_locks(both, "game.both", &dir).unwrap();
}

#[test]
fn update_locks_refuses_a_change_the_lock_does_not_allow_and_keeps_the_lock() {
    if let Some(dir) = updating() {
        check_api_locks(both, "game.both", &dir).unwrap();
        return;
    }
    let dir = lock_dir("refused");
    let mut reordered = pad::table().description().clone();
    reordered["functions"][0]["input"]["fields"]
        .as_array_mut()
        .unwrap()
        .swap(0, 2);
    let path = dir.join("game.pad.v1.lock.json");
    let text = serde_json::to_string_pretty(&reordered).unwrap();
    std::fs::write(&path, &text).unwrap();
    let name = "update_locks_refuses_a_change_the_lock_does_not_allow_and_keeps_the_lock";
    assert!(!update_locks(name, &dir), "the update fails");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        text,
        "the lock is kept"
    );
}

#[test]
fn api_desc_parse_reads_json_only() {
    let json = math::table().description().to_string();
    let parsed = ApiDesc::parse(&json).unwrap();
    assert_eq!(parsed.description(), math::table().description());
    let text = "[api game.doc.v1 minor=0]\n\n[function get since=0 thread=chunk]\n";
    let refused = ApiDesc::parse(text).unwrap_err();
    assert!(refused.contains("JSON"), "{refused}");
    let mut with_doc = math::table().description().clone();
    with_doc["functions"][0]["doc"] = json!("Twice the number.");
    let refused = ApiDesc::parse(&with_doc.to_string()).unwrap_err();
    assert!(refused.contains("doc"), "{refused}");
}

#[test]
fn a_record_field_outside_its_record_or_off_its_alignment_is_refused() {
    let field = |offset: u32| {
        let mut d = math::table().description().clone();
        d["functions"][0]["input"]["fields"][0]["offset"] = json!(offset);
        ApiDesc::parse(&d.to_string())
    };
    assert!(field(0).is_ok());
    let outside = field(4096).unwrap_err();
    assert!(outside.contains("outside"), "{outside}");
    let mut d = math::table().description().clone();
    d["functions"][0]["input"]["size"] = json!(8);
    d["functions"][0]["input"]["fields"][0]["offset"] = json!(2);
    let unaligned = ApiDesc::parse(&d.to_string()).unwrap_err();
    assert!(unaligned.contains("aligned"), "{unaligned}");
    // A count that reaches past the record is outside it too.
    let mut d = math::table().description().clone();
    d["functions"][0]["output"]["fields"][0]["count"] = json!(2);
    let counted = ApiDesc::parse(&d.to_string()).unwrap_err();
    assert!(counted.contains("outside"), "{counted}");
}

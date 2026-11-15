//! `game.armor`, one module of Rust and TypeScript in one crate: the parts call each other as
//! Rust functions, declare into one contract, fault and reload together, and the Rust part runs
//! in both forms of the TypeScript part.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use luna_app::{App, ModuleState};
use luna_example_armor::{Armor, ts};
use luna_script::testing::{compiled_calls, libraries_opened, trampolines};
use luna_script::{Form, Library, ScriptHost, ScriptSettings};
use serde_json::{Value, json};

const MODULE: &str = "game.armor";
const DAMAGE: &str = "armor.ts#load/system[game.armor.damage].run";
const MITIGATE: &str = "armor.ts#load/capability[armor.damage.get]";
const ABSORBED: &str = "armor.ts#absorbed";

/// The crate's directory: the module's manifest, files and docs.
fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The module's files copied to a directory of test `test`'s own, which it may edit.
fn copy(test: &str) -> PathBuf {
    let dir = crate_dir().join("../../../target/mixed-tests").join(test);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("docs/component")).unwrap();
    let files = ["armor.luna", "armor.ts", "armor.test.ts", "docs/armor.luna"];
    let components = ["Armor", "Health", "Hit"].map(|c| format!("docs/component/{c}.md"));
    for f in files
        .iter()
        .copied()
        .chain(components.iter().map(String::as_str))
    {
        std::fs::copy(crate_dir().join(f), dir.join(f)).unwrap();
    }
    dir
}

/// Replaces `from` with `to` in file `file` of `dir`.
fn edit(dir: &Path, file: &str, from: &str, to: &str) {
    let path = dir.join(file);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "{file} has no {from:?}");
    std::fs::write(&path, text.replacen(from, to, 1)).unwrap();
}

/// An App with `luna.script` and the module's library linked into the test, the module loaded
/// from `dir` in `form`; `before` runs first.
fn armor_in(dir: &Path, form: Form, before: impl FnOnce(&mut App)) -> Result<App, String> {
    let mut app = App::new();
    app.add_module(ScriptHost).unwrap();
    // The interpreted form is the script on its engine, not the typed tier a build may turn on.
    let host = app.registry.find_singleton(luna_script::MODULE).unwrap();
    app.registry.get_mut::<ScriptSettings>(host).unwrap().jit = luna_script::JIT_OFF;
    before(&mut app);
    let library = Library::Linked(luna_example_armor::linked());
    luna_script::add_library(&mut app, MODULE, library);
    luna_script::set_form(&mut app, MODULE, form);
    luna_script::load(&mut app, dir.join("armor.luna")).map_err(|e| e.to_string())?;
    Ok(app)
}

fn armor(form: Form) -> App {
    armor_in(&crate_dir(), form, |_| {}).unwrap()
}

fn id(app: &App, name: &str) -> luna_ecs::ComponentId {
    app.registry
        .component_id_by_name(name)
        .unwrap_or_else(|| panic!("no component `{name}`"))
}

/// The bytes of `v`.
fn bytes<T: Copy>(v: &T) -> &[u8] {
    // SAFETY: the structs are numbers laid out without padding.
    unsafe { luna_abi::bytes_of(v) }
}

/// Spawns an entity with armor of `reduction`, `health` and a hit of `hit`.
fn armored(app: &mut App, reduction: f32, health: f32, hit: f32) -> luna_ecs::Entity {
    let (a, h, x) = (
        Armor { reduction },
        ts::Health { current: health },
        ts::Hit { amount: hit },
    );
    let parts = [
        (id(app, Armor::NAME), bytes(&a)),
        (id(app, ts::Health::NAME), bytes(&h)),
        (id(app, ts::Hit::NAME), bytes(&x)),
    ];
    app.registry.spawn_raw(&parts).unwrap()
}

/// Entity `e`'s component of type `T`, named `name`.
fn read<T: Copy>(app: &App, e: luna_ecs::Entity, name: &str) -> T {
    let p = app
        .registry
        .get_raw(e, id(app, name))
        .expect("the component");
    // SAFETY: the row holds a `T`, which is the component's layout.
    unsafe { (p as *const T).read_unaligned() }
}

fn health(app: &App, e: luna_ecs::Entity) -> f32 {
    read::<ts::Health>(app, e, ts::Health::NAME).current
}

/// `script.describe`'s entry for function `key` of the module.
fn function(app: &mut App, key: &str) -> Value {
    let d = app
        .invoke("script.describe", json!({ "module": MODULE }))
        .unwrap();
    let all = d["functions"].as_array().cloned().unwrap_or_default();
    let found = all.into_iter().find(|f| f["key"] == key);
    found.unwrap_or_else(|| panic!("no function `{key}` in {d}"))
}

/// `script.list`'s entry of the module.
fn listed(app: &mut App) -> Value {
    let list = app.invoke("script.list", json!({})).unwrap();
    let scripts = list["scripts"].as_array().cloned().unwrap_or_default();
    let found = scripts.into_iter().find(|s| s["name"] == MODULE);
    found.unwrap_or_else(|| panic!("`{MODULE}` is not listed"))
}

fn error(app: &mut App) -> String {
    listed(app)["error"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// A hit of 10 through armor of 0.5, 2 and 0: what each entity's health is after an update,
/// and how many calls into the library and trampolines the update made.
fn three_hits(app: &mut App) -> (Vec<f32>, u64, u64) {
    let es = [0.5, 2.0, 0.0].map(|r| armored(app, r, 100.0, 10.0));
    let (calls, jumps) = (compiled_calls(), trampolines());
    app.update();
    let (calls, jumps) = (compiled_calls() - calls, trampolines() - jumps);
    (es.iter().map(|e| health(app, *e)).collect(), calls, jumps)
}

#[test]
fn typescript_calls_a_rust_function_directly_when_compiled_and_through_a_binding_when_interpreted()
{
    let mut compiled = armor(Form::Compiled);
    assert_eq!(function(&mut compiled, DAMAGE)["form"], "compiled");
    let (healths, calls, _) = three_hits(&mut compiled);
    // One call into the library for the chunk: `mitigate` is a Rust call inside it.
    assert_eq!(calls, 1);
    assert_eq!(healths[0], 95.0);
    assert_eq!(healths[2], 90.0);

    let mut interpreted = armor(Form::Interpreted);
    assert_eq!(function(&mut interpreted, DAMAGE)["form"], "interpreted");
    let (same, calls, _) = three_hits(&mut interpreted);
    // One call into the library per hit: the binding of `mitigate`.
    assert_eq!(calls, 3);
    assert_eq!(same, healths);
}

#[test]
fn rust_calls_an_exported_typescript_function_compiled_or_through_a_trampoline() {
    let mut compiled = armor(Form::Compiled);
    assert_eq!(function(&mut compiled, ABSORBED)["form"], "compiled");
    let (healths, _, jumps) = three_hits(&mut compiled);
    assert_eq!(jumps, 0, "`absorbed` runs its compiled body");

    let mut interpreted = armor(Form::Interpreted);
    let (same, _, jumps) = three_hits(&mut interpreted);
    assert_eq!(
        jumps, 3,
        "each `mitigate` calls `absorbed` through the trampoline"
    );
    assert_eq!(same, healths);
    // Armor of 2 takes off what `absorbed` allows, 0.9 of the hit.
    assert_eq!(healths[1], 100.0 - 10.0 * (1.0 - 0.9_f64 as f32));
}

#[test]
fn an_exported_function_that_returns_another_type_faults_at_its_return() {
    // Compiled, `absorbed` is proven to return a number.
    let mut app = armor(Form::Compiled);
    armored(&mut app, 2.0, 100.0, 10.0);
    app.update();
    assert_eq!(app.module_state(MODULE), Some(ModuleState::Enabled));

    let dir = copy("returns");
    let wrong = "  if (reduction > 1) return \"all\" as any;\n";
    edit(
        &dir,
        "armor.ts",
        "  return Math.min(",
        &format!("{wrong}  return Math.min("),
    );
    let text = std::fs::read_to_string(dir.join("armor.ts")).unwrap();
    let line = text.lines().position(|l| l == wrong.trim_end()).unwrap() + 1;
    for form in [Form::Compiled, Form::Interpreted] {
        let mut app = armor_in(&dir, form, |_| {}).unwrap();
        armored(&mut app, 2.0, 100.0, 10.0);
        app.update();
        assert_eq!(app.module_state(MODULE), Some(ModuleState::Faulted));
        let why = error(&mut app);
        assert!(why.contains("`absorbed` returns a number"), "{why}");
        assert!(why.contains(&format!("armor.ts:{line}:")), "{why}");
    }
}

#[test]
fn a_rust_layout_is_a_typescript_handle_and_a_typescript_component_a_rust_struct() {
    for form in [Form::Compiled, Form::Interpreted] {
        let mut app = armor(form);
        // The Rust part's layout, a handle the TypeScript reads entities' armor through.
        let desc = app.registry.component_desc(id(&app, Armor::NAME)).unwrap();
        let rust: Value = serde_json::from_str(&Armor::descriptor()).unwrap();
        assert_eq!(json!(desc.size), rust["size"]);
        let taken = app.invoke(
            "armor.damage.get",
            json!({ "reduction": 0.25, "amount": 8 }),
        );
        assert_eq!(taken, Ok(json!({ "taken": 6 })));
        // The TypeScript part's components, Rust structs of their layouts.
        for (name, size) in [
            (ts::Health::NAME, size_of::<ts::Health>()),
            (ts::Hit::NAME, size_of::<ts::Hit>()),
        ] {
            let desc = app.registry.component_desc(id(&app, name)).unwrap();
            assert_eq!(desc.size as usize, size, "{name}");
        }
        let e = armored(&mut app, 0.5, 40.0, 10.0);
        app.update();
        assert_eq!(
            read::<ts::Health>(&app, e, ts::Health::NAME),
            ts::Health { current: 35.0 }
        );
        assert_eq!(
            read::<ts::Hit>(&app, e, ts::Hit::NAME),
            ts::Hit { amount: 0.0 }
        );
    }
}

#[test]
fn a_component_declared_by_both_parts_with_different_layouts_is_a_conflict() {
    let dir = copy("conflict");
    let other =
        "export const Plate = component(\"game.armor::Armor\", { reduction: f32, worn: f32 });\n";
    edit(
        &dir,
        "armor.ts",
        "/** An entity's health",
        &format!("{other}/** An entity's health"),
    );
    // At build time.
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let src = crate_dir().join("src");
    let built = luna_tsc::build_at(&dir.join("armor.luna"), Some(&src), &out);
    let why = built.unwrap_err();
    assert!(
        why.starts_with("CONFLICT: component `game.armor::Armor`"),
        "{why}"
    );
    // At load: the Rust part registered `Armor` first.
    let why = armor_in(&dir, Form::Compiled, |_| {})
        .err()
        .unwrap_or_default();
    assert!(why.contains("component `game.armor::Armor`"), "{why}");
    assert!(why.contains("different layouts"), "{why}");
    // The same layout declared by both parts is one component.
    let same = copy("same-layout");
    let one = "export const Plate = component(\"game.armor::Armor\", { reduction: f32 });\n";
    edit(
        &same,
        "armor.ts",
        "/** An entity's health",
        &format!("{one}/** An entity's health"),
    );
    let mut app = armor_in(&same, Form::Compiled, |_| {}).unwrap();
    let e = armored(&mut app, 0.5, 100.0, 10.0);
    app.update();
    assert_eq!(health(&app, e), 95.0);
}

#[test]
fn typescript_to_rust_to_typescript_in_one_call_is_allowed() {
    // TypeScript's handler calls Rust's `mitigate`, which calls TypeScript's `absorbed`, in one
    // call into the module: interpreted, all three cross the boundary.
    for (form, how) in [
        (Form::Interpreted, "interpreted"),
        (Form::Compiled, "compiled"),
    ] {
        let mut app = armor(form);
        assert_eq!(function(&mut app, MITIGATE)["form"], how);
        let jumps = trampolines();
        let taken = app.invoke(
            "armor.damage.get",
            json!({ "reduction": 0.5, "amount": 10 }),
        );
        assert_eq!(taken, Ok(json!({ "taken": 5 })));
        let expected = if form == Form::Interpreted { 1 } else { 0 };
        assert_eq!(trampolines() - jumps, expected);
        assert_eq!(app.module_state(MODULE), Some(ModuleState::Enabled));
    }
}

/// A script module of the test, `t.caller`, whose capability `caller.armor.check` calls back
/// into `armor.damage.get`.
fn caller(app: &mut App) {
    let manifest = "[module t.caller]\nversion = \"0.1.0\"\ngrants.invoke = [\"armor\"]\n";
    let code = r#"import { capability } from "luna";
export function load() {
  capability({ id: "caller.armor.check", effects: "read_only", summary: "Calls back into the armor." },
    (cx) => cx.invoke("armor.damage.get", { reduction: 1, amount: 1 }));
}
"#;
    luna_script::load_files(app, manifest, "c.js", [("c.js", code)]).unwrap();
}

#[test]
fn a_call_back_from_another_module_is_wrong_phase() {
    // The armor's handler calls into `t.caller`, which calls back into the armor.
    let dir = copy("call-back");
    edit(
        &dir,
        "armor.luna",
        "docs = ",
        "grants.invoke = [\"caller\"]\ndocs = ",
    );
    let out = r#"  capability({ id: "armor.caller.check", effects: "read_only", summary: "Calls out." },
    (cx: CapabilityContext) => cx.invoke("caller.armor.check"));
}
"#;
    let text = std::fs::read_to_string(dir.join("armor.ts")).unwrap();
    let end = text.rfind("}\n").unwrap();
    std::fs::write(dir.join("armor.ts"), format!("{}{out}", &text[..end])).unwrap();
    for form in [Form::Compiled, Form::Interpreted] {
        let mut app = armor_in(&dir, form, caller).unwrap();
        let back = app.invoke("armor.caller.check", json!({})).unwrap_err();
        assert_eq!(back.status(), luna_abi::status::WRONG_PHASE, "{back:?}");
        assert!(
            back.message().contains("`game.armor` is in a call already"),
            "{back:?}"
        );
        assert_eq!(app.module_state(MODULE), Some(ModuleState::Enabled));
    }
}

#[test]
fn both_parts_register_into_one_contract_that_module_list_shows() {
    for form in [Form::Compiled, Form::Interpreted] {
        let mut app = armor(form);
        let list = app.invoke("module.list", json!({})).unwrap();
        let modules = list["modules"].as_array().unwrap();
        let m = modules.iter().find(|m| m["name"] == MODULE).unwrap();
        assert_eq!(m["state"], "enabled", "{m}");
        assert_eq!(m["systems"], json!(["game.armor.damage"]), "{m}");
        assert_eq!(m["capabilities"], json!(["armor.damage.get"]), "{m}");
        let exports = app.exports(MODULE).unwrap();
        let mut owned = exports.owned.components.clone();
        owned.sort();
        assert_eq!(
            owned,
            ["game.armor::Armor", "game.armor::Health", "game.armor::Hit"]
        );
    }
}

/// A script module of the test that requires the armor.
fn dependent(app: &mut App) {
    let manifest =
        "[module t.dependent]\nversion = \"0.1.0\"\n\n[requires game.armor version=\"^0.1\"]\n";
    let code = "export function load() {}\n";
    luna_script::load_files(app, manifest, "d.js", [("d.js", code)]).unwrap();
}

#[test]
fn a_fault_in_either_part_faults_the_module_and_suspends_its_dependents() {
    // The Rust part refuses a negative hit: `mitigate` returns INVALID, which the system throws.
    let mut faults = Vec::new();
    for form in [Form::Compiled, Form::Interpreted] {
        let mut app = armor(form);
        dependent(&mut app);
        armored(&mut app, 0.5, 100.0, -1.0);
        app.update();
        assert_eq!(app.module_state(MODULE), Some(ModuleState::Faulted));
        assert_eq!(
            app.module_state("t.dependent"),
            Some(ModuleState::Suspended)
        );
        let why = error(&mut app);
        assert!(
            why.starts_with("INVALID: `mitigate` of the module's Rust part returned INVALID"),
            "{why}"
        );
        faults.push(why.lines().next().unwrap_or_default().to_string());
    }
    assert_eq!(faults[0], faults[1]);
    // The TypeScript part throws.
    let dir = copy("throws");
    let throw = "if (amount > 50) throw new RangeError(\"too much\");\n        ";
    edit(
        &dir,
        "armor.ts",
        "if (amount === 0)",
        &format!("{throw}if (amount === 0)"),
    );
    let mut app = armor_in(&dir, Form::Compiled, |_| {}).unwrap();
    dependent(&mut app);
    armored(&mut app, 0.5, 100.0, 60.0);
    app.update();
    assert_eq!(app.module_state(MODULE), Some(ModuleState::Faulted));
    assert_eq!(
        app.module_state("t.dependent"),
        Some(ModuleState::Suspended)
    );
    assert!(error(&mut app).contains("too much"), "{}", error(&mut app));
}

/// The crate built as a shared library, as a project opens it natively, once per test run.
fn shared_library() -> PathBuf {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            let root = crate_dir().join("../../..");
            let target = root.join("target/compiled-modules/armor");
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
            let status = std::process::Command::new(cargo)
                .current_dir(&root)
                .args(["build", "-q", "-p", "luna-example-armor", "--target-dir"])
                .arg(&target)
                .status()
                .expect("cargo runs");
            assert!(status.success(), "building the armor's library failed");
            let (prefix, suffix) = (std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
            target.join(format!("debug/{prefix}luna_example_armor{suffix}"))
        })
        .clone()
}

#[test]
fn a_reload_reloads_both_parts_and_migrates_changed_layouts() {
    let dir = copy("reload");
    let mut app = App::new();
    app.add_module(ScriptHost).unwrap();
    luna_script::add_library(&mut app, MODULE, Library::File(shared_library()));
    luna_script::load(&mut app, dir.join("armor.luna")).unwrap();
    let e = armored(&mut app, 0.5, 100.0, 10.0);
    app.update();
    assert_eq!(health(&app, e), 95.0);
    let (opened, shadow) = (libraries_opened(), listed(&mut app)["shadow"].clone());
    // `Health` gains a field; the module reloads from the edited source and a fresh copy of
    // the library.
    edit(
        &dir,
        "armor.ts",
        "{ current: f32 }",
        "{ current: f32, max: f32 }",
    );
    app.reload_module(MODULE).unwrap();
    assert_eq!(app.module_state(MODULE), Some(ModuleState::Enabled));
    assert_eq!(libraries_opened(), opened + 1);
    assert_ne!(listed(&mut app)["shadow"], shadow);
    // The rows kept their values by field name.
    let size = app
        .registry
        .component_desc(id(&app, ts::Health::NAME))
        .unwrap()
        .size;
    assert_eq!(size, 8);
    assert_eq!(read::<[f32; 2]>(&app, e, ts::Health::NAME), [95.0, 0.0]);
    // Both parts run: the edited TypeScript interpreted, through the Rust part.
    assert_eq!(function(&mut app, DAMAGE)["form"], "stale");
    let hit = id(&app, ts::Hit::NAME);
    app.registry
        .insert_raw(e, &[(hit, bytes(&ts::Hit { amount: 10.0 }))])
        .unwrap();
    app.update();
    assert_eq!(read::<[f32; 2]>(&app, e, ts::Health::NAME), [90.0, 0.0]);
}

#[test]
fn the_interpreted_form_still_runs_the_rust_part() {
    let mut app = armor(Form::Interpreted);
    let l = listed(&mut app);
    assert_eq!(
        (l["form"].clone(), l["compiled"].clone()),
        (json!("interpreted"), json!(0)),
        "{l}"
    );
    assert_eq!(l["library_error"], Value::Null, "{l}");
    let e = armored(&mut app, 0.5, 100.0, 10.0);
    let calls = compiled_calls();
    app.update();
    assert_eq!(health(&app, e), 95.0);
    assert!(compiled_calls() > calls, "the Rust part's `mitigate` ran");
    // Without the library there is no Rust part, and the module does not load.
    let mut app = App::new();
    app.add_module(ScriptHost).unwrap();
    let why = luna_script::load(&mut app, crate_dir().join("armor.luna")).unwrap_err();
    assert!(why.to_string().contains("game.armor/rust"), "{why}");
}

#[test]
fn the_module_passes_its_tests_in_both_forms_with_equal_hashes() {
    // The check names the library and the form of each App.
    let make = || {
        let mut app = App::new();
        app.add_module(ScriptHost).unwrap();
        luna_script::load(&mut app, crate_dir().join("armor.luna")).unwrap();
        app
    };
    let checked =
        luna_script::testing::check_mixed_module(make, crate_dir(), luna_example_armor::linked());
    if let Err(problems) = checked {
        panic!("{}", problems.join("\n"));
    }
}

#[test]
fn the_declarations_of_game_armor_rust_are_written_for_editors() {
    let mut app = armor(Form::Compiled);
    let files = luna_script::declarations(&mut app);
    let (_, rust) = files
        .iter()
        .find(|(name, _)| name == "game.armor/rust.d.ts")
        .expect("game.armor/rust.d.ts");
    assert!(
        rust.contains("export declare const Armor: ComponentHandle<Armor, ArmorView>;"),
        "{rust}"
    );
    assert!(
        rust.contains("export interface Armor {\n  reduction: number;\n}"),
        "{rust}"
    );
    assert!(
        rust.contains("export declare function mitigate(armor: Armor, amount: number): number;"),
        "{rust}"
    );
    assert!(
        rust.contains("/** The damage a hit of `amount` does through `armor`"),
        "{rust}"
    );
    assert!(rust.contains("An entity's armor"), "{rust}");
}

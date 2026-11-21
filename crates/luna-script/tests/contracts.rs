//! Contract modules: what a script module imports of the modules it requires, and their
//! generated declarations.

mod common;

use common::*;
use luna_app::reflect::{parse_channel, parse_descriptor};
use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest, ModuleState};
use serde_json::json;

/// The API table `t.prov` provides.
const STATS: &str = r#"{
  "api": {"name": "t.prov.stats.v1", "minor": 0},
  "functions": [
    {"name": "heal", "since": 0, "thread": "exclusive",
     "input": {"name": "t-prov::Heal", "size": 16, "align": 8, "fields": [
       {"name": "who", "offset": 0, "kind": "entity", "count": 1},
       {"name": "amount", "offset": 8, "kind": "f32", "count": 1}]},
     "output": {"name": "t-prov::Healed", "size": 4, "align": 4, "fields": [
       {"name": "hp", "offset": 0, "kind": "f32", "count": 1}]}}
  ]
}"#;

/// A Rust module with a component, a channel and an API table.
struct Provider;

impl Module for Provider {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("t.prov", "1.0.0").provides_api("t.prov.stats.v1", 0)
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        let health = "+++\nid = \"t-prov::Health\"\n\
                      summary = \"Hit points and where they show.\"\n+++\n";
        let heal =
            "+++\nid = \"t.prov.stats.v1.heal\"\nsummary = \"Heals `who` by `amount`.\"\n+++\n";
        vec![
            ("crates/t-prov/docs/component/Health.md", health),
            ("crates/t-prov/docs/api/t.prov.stats.v1/heal.md", heal),
        ]
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let health = json!({ "name": "t-prov::Health", "size": 8, "align": 4, "fields": [
            { "name": "hp", "offset": 0, "kind": "f32", "count": 1 },
            { "name": "pos", "offset": 4, "kind": "u8", "count": 3 }] });
        let hurt = json!({ "record": { "name": "t-prov::Hurt", "size": 4, "align": 4, "fields": [
            { "name": "amount", "offset": 0, "kind": "f32", "count": 1 }] }, "capacity": 16, "payload_bytes": 0 });
        let registry = ctx.registry();
        registry
            .register_dynamic(parse_descriptor(&health).unwrap())
            .unwrap();
        registry
            .register_channel(parse_channel(&hurt).unwrap())
            .unwrap();
        ctx.provide(
            luna_app::ApiDesc::parse(STATS).map_err(ModuleError::Failed)?,
            |_| luna_abi::status::OK,
        )
    }
}

/// Imports `t.prov` and lists what it got.
const USER: &str = r#"
import { capability } from "luna";
import { Health, Hurt, stats } from "t.prov";
export function load() {
  capability({ id: "user.contract.get", effects: "read_only", summary: "Lists its imports." },
    () => ({
      health: Health.name, id: Health.id, fields: Health.fields.map((f) => f.name),
      hurt: Hurt.name, api: stats.name, entries: stats.description.functions.map((f) => f.name),
    }));
}
"#;

#[test]
fn a_script_imports_the_contract_of_a_module_it_requires() {
    let mut app = app();
    app.add_module(Provider).unwrap();
    let requires = "\n[requires]\n\"t.prov\" = \"*\"\n";
    script(&mut app, "t.user", requires, USER).unwrap();

    let got = app.invoke("user.contract.get", json!({})).unwrap();
    let health = id(&app, "t-prov::Health").0;
    assert_eq!(
        got,
        json!({
            "health": "t-prov::Health", "id": health, "fields": ["hp", "pos"],
            "hurt": "t-prov::Hurt", "api": "t.prov.stats.v1", "entries": ["heal"],
        })
    );

    // Using one of its API tables makes it a dependency too.
    let uses = "uses.apis = { \"t.prov.stats.v1\" = 0 }\n";
    let user = USER.replace("user.contract.get", "user2.contract.get");
    script(&mut app, "t.user2", uses, &user).unwrap();
}

#[test]
fn importing_the_contract_of_an_unrequired_module_fails_naming_it() {
    let mut app = app();
    app.add_module(Provider).unwrap();
    let why = script(&mut app, "t.user", "", USER)
        .unwrap_err()
        .to_string();
    assert!(
        why.contains("main.js imports `t.prov`") && why.contains("[requires]"),
        "{why}"
    );
    assert_eq!(state(&app, "t.user"), Some(ModuleState::Disabled));
}

#[test]
fn contract_views_read_another_modules_components() {
    let mut app = app();
    app.add_module(luna_scene::SceneModule).unwrap();
    let requires = "\n[requires]\n\"luna.scene\" = \"*\"\n";
    script(
        &mut app,
        "t.seen",
        requires,
        r#"
import { component, f32, system } from "luna";
import { Transform } from "luna.scene";
export const Seen = component("t.seen::Seen", { x: f32 });
export function load() {
  system({ name: "t.seen.read", query: { read: [Transform], write: [Seen] }, run(chunk) {
    const t = chunk.read(Transform), s = chunk.write(Seen);
    for (let i = 0; i < chunk.len; i++) s.setX(i, t.translation(i, 0) + t.scale(i, 1));
  }});
}
"#,
    )
    .unwrap();
    let t = luna_scene::Transform {
        translation: [3.0, 0.0, 0.0],
        scale: [1.0, 2.0, 1.0],
        ..luna_scene::Transform::IDENTITY
    };
    let e = app.registry.spawn((t,));
    let seen = id(&app, "t.seen::Seen");
    app.registry.insert_raw(e, &[(seen, &[0; 4][..])]).unwrap();

    app.update();

    let x = read(&app, e, "t.seen::Seen").unwrap();
    assert_eq!(f32::from_ne_bytes(x[..4].try_into().unwrap()), 5.0);
}

#[test]
fn declarations_of_a_contract_module_list_its_components_channels_and_apis() {
    let mut app = app();
    app.add_module(Provider).unwrap();
    let dts = luna_script::contract_declarations(&mut app, "t.prov").unwrap();
    for line in [
        "/** Hit points and where they show. */\nexport interface Health {",
        "  hp: number;\n  pos: [number, number, number];\n}",
        "export interface HealthView {\n  hp(i: number): number;\n  setHp(i: number, v: number): void;\n  pos(i: number, k: number): number;\n  setPos(i: number, k: number, v: number): void;\n}",
        "export declare const Health: ComponentHandle<Health, HealthView>;",
        "export interface Hurt {\n  amount: number;\n}\nexport interface HurtView {\n  amount(i: number): number;\n  setAmount(i: number, v: number): void;\n}\nexport declare const Hurt: ChannelHandle<Hurt, HurtView>;",
        "export interface StatsEntries {",
        "export declare const stats: ApiTable<StatsEntries>;",
        "  /** Heals `who` by `amount`. (exclusive) */\n  heal(input: { who: Entity; amount: number }): { hp: number };",
    ] {
        assert!(dts.contains(line), "missing\n{line}\nin\n{dts}");
    }
    let all = luna_script::declarations(&mut app);
    let files: Vec<&str> = all.iter().map(|(f, _)| f.as_str()).collect();
    assert!(
        files.contains(&"luna.d.ts") && files.contains(&"t.prov.d.ts"),
        "{files:?}"
    );
}

#[test]
fn json_descriptors_carry_hints_both_ways() {
    let mut app = app();
    script(
        &mut app,
        "t.hinted",
        "",
        r#"
import { array, component, f32, hint, u32 } from "luna";
export const Mover = component("t.hinted::Mover", {
  speed: hint(f32, { unit: "m/s" }),
  mode: hint(u32, { values: { walk: 0, run: 1 } }),
  tint: hint(array(f32, 3), { color: "linear" }),
  tag: hint(u32, { symbol: true }),
  plain: u32,
});
"#,
    )
    .unwrap();
    let list = app.invoke("ecs.component.list", json!({})).unwrap();
    let components = list["components"].as_array().unwrap();
    let mover = components.iter().find(|c| c["name"] == "t.hinted::Mover");
    let fields = mover.unwrap()["fields"].as_array().unwrap();
    let hints: Vec<_> = fields.iter().map(|f| f["hint"].clone()).collect();
    assert_eq!(
        hints,
        [
            json!({ "unit": "m/s" }),
            json!({ "values": { "walk": 0, "run": 1 } }),
            json!({ "color": "linear" }),
            json!({ "symbol": true }),
            serde_json::Value::Null,
        ]
    );
}

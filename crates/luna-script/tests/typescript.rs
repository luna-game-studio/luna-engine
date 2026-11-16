//! TypeScript script modules: transformation, source positions, contract modules and the
//! generated declarations.

mod common;

use common::*;
use luna_app::reflect::{parse_channel, parse_descriptor};
use luna_app::{CapError, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState};
use serde_json::json;

#[test]
fn an_enum_and_a_parameter_property_transform_and_run() {
    let mut app = app();
    ts(
        &mut app,
        "t.enum",
        "",
        r#"
import { capability } from "luna";
enum Mode { Idle = 1, Firing = 4 }
class Gun {
  constructor(public readonly shots: number, private mode: Mode = Mode.Firing) {}
  power(): number { return this.shots * this.mode; }
}
export function load(): void {
  capability({ id: "enum.power.get", effects: "read_only", summary: "Fires." },
    () => ({ power: new Gun(3).power(), idle: Mode.Idle, name: Mode[Mode.Firing] }));
}
"#,
    )
    .unwrap();
    let r = app.invoke("enum.power.get", json!({})).unwrap();
    assert_eq!(r, json!({ "power": 12, "idle": 1, "name": "Firing" }));
}

/// Throws on line 10; the type declarations above it vanish from the JavaScript.
const THROWS_ON_10: &str = r#"import { capability } from "luna";
interface A {
  x: number;
  y: string;
}
type B = A | null;
export function load(): void {
  capability({ id: "pos.fail.get", effects: "read_only", summary: "Fails." },
    (): B => {
      throw new Error("on line 10");
    });
}
"#;

#[test]
fn typescript_errors_report_source_positions() {
    let mut app = app();
    ts(&mut app, "t.pos", "", THROWS_ON_10).unwrap();
    let r = app.invoke("pos.fail.get", json!({}));
    let Err(CapError::Panic(why)) = r else {
        panic!("{r:?}")
    };
    assert!(why.contains("main.ts:10:"), "{why}");
    assert!(error(&mut app, "t.pos").contains("main.ts:10:"));

    let bad = "import { system } from \"luna\";\n\nexport function load(): void {\n  const x: number = ;\n}\n";
    let why = ts(&mut app, "t.syntax", "", bad).unwrap_err().to_string();
    assert!(
        why.contains("SyntaxError") && why.contains("main.ts:4:"),
        "{why}"
    );
}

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
export function load(): void {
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
    ts(&mut app, "t.user", requires, USER).unwrap();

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
    ts(&mut app, "t.user2", uses, &user).unwrap();
}

#[test]
fn importing_the_contract_of_an_unrequired_module_fails_naming_it() {
    let mut app = app();
    app.add_module(Provider).unwrap();
    let why = ts(&mut app, "t.user", "", USER).unwrap_err().to_string();
    assert!(
        why.contains("main.ts imports `t.prov`")
            && why.contains("add `\"t.prov\"` to its `[requires]` table"),
        "{why}"
    );
    assert_eq!(state(&app, "t.user"), Some(ModuleState::Disabled));
}

#[test]
fn contract_views_read_another_modules_components() {
    let mut app = app();
    app.add_module(luna_scene::SceneModule).unwrap();
    let requires = "\n[requires]\n\"luna.scene\" = \"*\"\n";
    ts(
        &mut app,
        "t.seen",
        requires,
        r#"
import { component, f32, system } from "luna";
import { Transform } from "luna.scene";
export const Seen = component("t.seen::Seen", { x: f32 });
export function load(): void {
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
fn ts_and_js_files_import_each_other() {
    let mut app = app();
    let files = [
        (
            "main.ts",
            r#"import { capability } from "luna";
import { twice } from "./lib/math.js";
import { label } from "./lib/label";
export function load(): void {
  capability({ id: "files.both.get", effects: "read_only", summary: "Both." },
    () => ({ four: twice(2), label }));
}"#,
        ),
        (
            "lib/math.ts",
            "export const twice = (x: number): number => 2 * x;",
        ),
        (
            "lib/label.js",
            "import { twice } from \"./math\"; export const label = `x${twice(3)}`;",
        ),
    ];
    let manifest = "[module]\nname = \"t.both\"\nversion = \"0.1.0\"\n";
    load_toml(&mut app, manifest, "main.ts", files).unwrap();
    let got = app.invoke("files.both.get", json!({})).unwrap();
    assert_eq!(got, json!({ "four": 4, "label": "x6" }));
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
    luna_script::transform("t.prov.d.ts", &dts).expect("the declarations parse");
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
    ts(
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

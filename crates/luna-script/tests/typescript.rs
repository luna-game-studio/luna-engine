//! TypeScript script modules: transformation, source positions, contract modules and the
//! generated declarations.

mod common;

use common::*;
use luna_app::CapError;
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

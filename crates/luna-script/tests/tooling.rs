//! A tooling module can observe the App and invoke capabilities. Its host denies direct writes.

mod common;

use luna_app::{App, CapError, Module, ModuleContext, ModuleError, ModuleManifest};
use serde_json::json;

#[test]
fn reloading_a_tooling_script_cannot_migrate_existing_component_rows() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("tooling-reload");
    std::fs::create_dir_all(&dir).unwrap();
    let manifest = common::write_manifest(
        &dir,
        "[module]\nname = \"tool.reload\"\nversion = \"0.1.0\"\ntooling = true\n",
        "main.js",
    );
    let script = dir.join("main.js");
    let source = r#"
        import { component, u32 } from "luna";
        component("tool.reload::Value", { value: u32 });
    "#;
    std::fs::write(&script, source).unwrap();
    let mut app = common::app();
    luna_script::load(&mut app, manifest).unwrap();
    let value = app
        .registry
        .component_id_by_name("tool.reload::Value")
        .unwrap();
    let row = app
        .registry
        .spawn_raw(&[(value, &7u32.to_ne_bytes())])
        .unwrap();
    let original = app.registry.snapshot_tree(row).unwrap();

    app.reload_module("tool.reload").unwrap();
    assert_eq!(app.registry.snapshot_tree(row).unwrap(), original);

    std::fs::write(&script, source.replace("u32", "f64")).unwrap();
    let reloaded = app.reload_module("tool.reload");
    assert_eq!(app.registry.snapshot_tree(row).unwrap(), original);
    assert!(reloaded.is_err());
}

#[test]
fn a_static_tooling_module_is_refused_before_its_load() {
    struct Tool;
    impl Module for Tool {
        fn manifest(&self) -> ModuleManifest {
            let mut manifest = ModuleManifest::new("tool.static", "0.1.0");
            manifest.tooling = true;
            manifest
        }

        fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
            panic!("the App must refuse a static tooling module before it runs");
        }
    }

    let mut app = App::new();
    let denied = app.add_module(Tool).unwrap_err();
    assert!(matches!(denied, ModuleError::Denied(_)), "{denied}");
    assert!(app.module("tool.static").is_none());
}

#[test]
fn a_tooling_system_cannot_declare_writes_to_its_own_component_blob_or_channel() {
    for declaration in [
        "query: { write: [Value] }",
        "writes: [Value]",
        "blobWrites: [Bytes]",
        "sends: [Notice]",
    ] {
        let source = format!(
            r#"
            import {{ blob, channel, component, system, u32 }} from "luna";
            export function load() {{
              const Value = component("tool.probe::Value", {{ value: u32 }});
              const Bytes = blob("tool.probe::bytes");
              const Notice = channel("tool.probe::Notice", {{ value: u32 }});
              system({{ name: "tool.probe.update", {declaration}, run() {{}} }});
            }}
            "#
        );
        let mut app = common::app();
        let denied =
            common::script(&mut app, "tool.probe", "tooling = true\n", &source).unwrap_err();
        assert!(denied.to_string().contains("tooling module"), "{denied}");
    }
}

#[test]
fn a_tooling_capability_can_invoke_eval_but_cannot_write_directly() {
    let mut app = common::eval_app();
    common::script(
        &mut app,
        "tool.probe",
        "tooling = true\n",
        r#"
        import { blob, capability, channel, component, singleton, u32 } from "luna";
        export function load() {
          const Value = component("tool.probe::Value", { value: u32 });
          const Bytes = blob("tool.probe::bytes");
          const Notice = channel("tool.probe::Notice", { value: u32 });
          capability({ id: "probe.write", effects: "mutating", summary: "Tests a write." },
            (cx, { kind, entity }) => {
              if (kind === "component") cx.commands.insert(entity, Value, { value: 8 });
              if (kind === "blob") cx.commands.setBlob(entity, Bytes, new Uint8Array([1]));
              if (kind === "channel") cx.send(Notice, { value: 8 });
              if (kind === "spawn") cx.commands.spawn([]);
              if (kind === "singleton") return singleton("tool.probe.missing");
            });
          capability({ id: "probe.eval", effects: "mutating", summary: "Writes through eval." },
            (cx, args) => cx.invoke("script.eval", { code: `
              const value = luna.registry.handle("tool.probe::Value");
              luna.registry.insert(args.entity, value, { value: 7 });
              return luna.registry.get(args.entity, value).value;
            `, args }));
        }
        "#,
    )
    .unwrap();

    let entity = app.registry.spawn_empty();
    let entity = entity.to_bits();
    for kind in ["component", "blob", "channel", "spawn", "singleton"] {
        let denied = app
            .invoke("probe.write", json!({ "kind": kind, "entity": entity }))
            .unwrap_err();
        assert!(
            matches!(denied, CapError::Denied(_) | CapError::NotFound(_)),
            "{kind}: {denied}"
        );
    }
    assert!(app.registry.find_singleton("tool.probe.missing").is_none());
    assert_eq!(
        app.invoke("probe.eval", json!({ "entity": entity }))
            .unwrap()["value"],
        7
    );
}

#[test]
fn a_tooling_chunk_cannot_despawn_even_without_a_component_write() {
    let mut app = common::app();
    let victim = app.registry.singleton("tool.probe.victim");
    common::script(
        &mut app,
        "tool.probe",
        "tooling = true\n",
        r#"
        import { singleton, system } from "luna";
        export function load() {
          const victim = singleton("tool.probe.victim");
          system({ name: "tool.probe.update", run(cx) { cx.commands.despawn(victim); } });
        }
        "#,
    )
    .unwrap();
    app.update();
    assert!(app.registry.contains(victim));
    assert!(matches!(
        app.module_state("tool.probe"),
        Some(luna_app::ModuleState::Faulted)
    ));
}

//! Hot module manifests, ownership checks, and the host access granted to trusted code.

mod common;
use common::install;

use luna_abi::status;
use luna_app::{
    App, Build, CapError, CapabilityDesc, Effects, Module, ModuleContext, ModuleError,
    ModuleManifest, ModuleState,
};
use luna_ecs::{ComponentDesc, ComponentFlags, Entity, FieldDesc, ScalarKind};
use serde_json::json;

#[test]
fn a_hot_module_reads_the_module_toml_beside_it() {
    let path = install("sidecar", "");
    common::write_manifest(
        &path,
        &(common::manifest_text("").replace(
            "name = \"counter\"\nversion = \"0.1.0\"",
            "name = \"game.counter\"\nversion = \"1.2.0\"",
        ) + "\n[requires]\n\"game.rules\" = \"^1\"\n"),
    );
    let mut app = App::new();
    let err = app.load_hot_module(&path).unwrap_err();
    assert!(
        matches!(&err, ModuleError::MissingDependency { dependency, .. } if dependency == "game.rules"),
        "{err}"
    );
    assert_eq!(app.module_state("game.counter"), None);
    assert!(
        app.registry
            .component_id_by_name("counter::Counter")
            .is_none()
    );

    app.add_module(Rules).unwrap();
    assert_eq!(app.load_hot_module(&path).unwrap(), "game.counter");
    let m = app.module("game.counter").unwrap().manifest;
    assert_eq!((m.version.as_str(), m.build), ("1.2.0", Build::Native));
    assert_eq!(m.provides.apis["counter.v1"], 0);
}

#[test]
fn a_hot_module_s_string_tables_are_the_strings_beside_its_manifest() {
    let path = install("strings", "");
    let strings = path.with_file_name("strings");
    // An earlier run's tables may still be there.
    let _ = std::fs::remove_dir_all(&strings);
    std::fs::create_dir_all(&strings).unwrap();
    for name in ["zh-CN.strings", "en.strings", "notes.txt"] {
        std::fs::write(strings.join(name), "").unwrap();
    }
    let mut app = App::new();
    let name = app.load_hot_module(&path).unwrap();
    assert_eq!(
        app.exports(&name).unwrap().strings,
        [
            luna_app::StringsFile::File(strings.join("en.strings")),
            luna_app::StringsFile::File(strings.join("zh-CN.strings")),
        ]
    );
}

/// The module `game.rules`, which the sidecar requires.
struct Rules;

impl Module for Rules {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.rules", "1.0.0")
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
}

#[test]
fn a_sidecar_needing_a_newer_host_abi_is_refused_before_the_code_loads() {
    let path = install("sidecar_abi", "");
    common::write_manifest(
        &path,
        &common::manifest_text("").replace("abi = \"2.4\"", "abi = \"2.999\""),
    );
    let mut app = App::new();
    let err = app.load_hot_module(&path).unwrap_err().to_string();
    assert!(err.contains("2.999"), "{err}");
    assert_eq!(app.module_state("counter"), None);
}

#[test]
fn a_hot_module_providing_an_api_its_manifest_does_not_list_fails_to_load() {
    let path = install("sidecar_provides", "");
    common::write_manifest(&path, "[module]\nname = \"counter\"\nversion = \"0.1.0\"\n");
    let mut app = App::new();
    let err = app.load_hot_module(&path).unwrap_err().to_string();
    assert!(err.contains("counter.v1"), "{err}");
    assert_eq!(app.module_state("counter"), None);
}

/// A static module owning a component the counter module also registers.
struct Owner {
    name: &'static str,
    component: &'static str,
    flags: ComponentFlags,
}

impl Module for Owner {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(self.name, "1.0.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let desc = ComponentDesc {
            name: self.component.into(),
            size: 4,
            align: 4,
            fields: vec![FieldDesc {
                name: "value".into(),
                offset: 0,
                kind: ScalarKind::U32,
                count: 1,
                hint: Default::default(),
            }],
            flags: self.flags,
            default: Vec::new(),
        };
        ctx.registry().register_dynamic(desc)?;
        Ok(())
    }
}

#[test]
fn a_native_hot_system_writes_another_modules_input() {
    let owner = || Owner {
        name: "counter.data",
        component: "counter::Counter",
        flags: ComponentFlags::NONE,
    };
    let path = install("hot_system_write", "");
    let mut app = App::new();
    app.add_module(owner()).unwrap();
    app.load_hot_module(&path).unwrap();
    let id = app
        .registry
        .component_id_by_name("counter::Counter")
        .unwrap();
    let e = app
        .registry
        .spawn_raw(&[(id, &1u32.to_ne_bytes())])
        .unwrap();
    app.update();
    // SAFETY: the counter is a single u32.
    let v = unsafe { (app.registry.get_raw(e, id).unwrap() as *const u32).read_unaligned() };
    assert_eq!(v, 2);

    // A chunk-class API entry reads only the provider's own components.
    let api = app.api("counter.v1").unwrap();
    let mut out = [0u8; 4];
    let s = api.call_raw(
        0,
        (&app.registry).into(),
        &e.to_bits().to_ne_bytes(),
        &mut out,
    );
    assert_eq!(s, status::DENIED);
}

#[test]
fn a_linked_hot_system_writes_another_modules_input() {
    let _serial = common::serial();
    let mut app = App::new();
    app.add_module(Owner {
        name: "counter.data",
        component: "counter::Counter",
        flags: ComponentFlags::NONE,
    })
    .unwrap();
    app.add_linked_module(luna_example_hot_counter::linked())
        .unwrap();
    assert_eq!(app.module("counter").unwrap().manifest.build, Build::Linked);
    let id = app
        .registry
        .component_id_by_name("counter::Counter")
        .unwrap();
    app.registry
        .spawn_raw(&[(id, &1u32.to_ne_bytes())])
        .unwrap();
    app.update();
    let result = app.invoke("counter.total.get", json!({})).unwrap();
    assert_eq!(result["total"], 2);
}

#[test]
fn a_hot_capability_writes_another_modules_input_and_queues_a_mutating_capability() {
    let path = install("hot_capability_write_and_invoke", "invoke_request");
    let mut app = App::new();
    app.add_module(Owner {
        name: "counter.input",
        component: "counter::Gain",
        flags: ComponentFlags::NONE,
    })
    .unwrap();
    app.load_hot_module(&path).unwrap();

    app.invoke("counter.gain.set", json!({ "gain": 3 }))
        .unwrap();
    let input: Entity = app.registry.singleton("counter.input");
    let id = app.registry.component_id_by_name("counter::Gain").unwrap();
    // SAFETY: the gain is a single u32.
    let value =
        unsafe { (app.registry.get_raw(input, id).unwrap() as *const u32).read_unaligned() };
    assert_eq!(value, 3);
    assert_eq!(
        app.module_state("counter.input"),
        Some(ModuleState::Enabled)
    );

    app.update();
    assert_eq!(
        app.module_state("counter.input"),
        Some(ModuleState::Disabled)
    );
}

#[test]
fn a_hot_capability_cannot_queue_an_invocation_for_a_sandboxed_caller() {
    struct Relay;

    impl Module for Relay {
        fn manifest(&self) -> ModuleManifest {
            ModuleManifest::new("test.relay", "1.0.0")
        }

        fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
            ctx.capability(
                CapabilityDesc::new("relay.gain.set", Effects::Mutating),
                |app, args| app.invoke("counter.gain.set", args),
            )
        }
    }

    let path = install(
        "sandbox_cannot_queue_through_hot_capability",
        "invoke_request",
    );
    let mut app = App::new();
    app.add_module(Owner {
        name: "counter.input",
        component: "counter::Gain",
        flags: ComponentFlags::NONE,
    })
    .unwrap();
    app.load_hot_module(&path).unwrap();
    app.add_module(Relay).unwrap();

    let denied = app
        .invoke_for_sandboxed_script(
            "relay.gain.set",
            json!({ "gain": 3 }),
            &["relay".into(), "counter".into()],
        )
        .unwrap_err();
    assert!(matches!(denied, CapError::Denied(_)), "{denied}");
    assert!(denied.message().contains("InvokeRequest"), "{denied}");
    app.update();
    assert_eq!(
        app.module_state("counter.input"),
        Some(ModuleState::Enabled)
    );

    app.invoke("relay.gain.set", json!({ "gain": 3 })).unwrap();
    app.update();
    assert_eq!(
        app.module_state("counter.input"),
        Some(ModuleState::Disabled)
    );
}

#[test]
fn a_hot_capability_cannot_write_another_modules_output() {
    let path = install("hot_capability_ownership", "");
    let mut app = App::new();
    app.add_module(Owner {
        name: "counter.input",
        component: "counter::Gain",
        flags: ComponentFlags::OUTPUT,
    })
    .unwrap();
    app.load_hot_module(&path).unwrap();
    let r = app.invoke("counter.gain.set", json!({ "gain": 3 }));
    assert!(matches!(r, Err(CapError::Denied(_))), "{r:?}");
    assert_eq!(app.module_state("counter"), Some(ModuleState::Enabled));
}

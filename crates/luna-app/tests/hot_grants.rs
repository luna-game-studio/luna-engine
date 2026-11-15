//! A hot module's sidecar manifest (`<stem>.luna` beside its file) is resolved before its code
//! loads, and its grants are checked at the host and API boundaries.

mod common;
use common::{install, manifest};

use luna_abi::status;
use luna_app::{
    App, Build, CapError, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState,
};
use luna_ecs::{ComponentDesc, ComponentFlags, Entity, FieldDesc, ScalarKind};
use serde_json::json;

#[test]
fn a_hot_module_reads_its_luna_sidecar() {
    let path = install("sidecar", "");
    std::fs::write(
        path.with_extension("luna"),
        common::manifest_text("").replace(
            "[module counter]\nversion = \"0.1.0\"",
            "[module game.counter]\nversion = \"1.2.0\"",
        ) + "\n\n[requires game.rules version=\"^1\"]\n",
    )
    .unwrap();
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
    assert_eq!(m.provides.apis[0].name, "counter.v1");
}

#[test]
fn a_hot_module_s_string_tables_are_the_strings_beside_its_manifest() {
    let path = install("strings", "");
    let strings = path.with_file_name("strings");
    // An earlier run's tables may still be there.
    let _ = std::fs::remove_dir_all(&strings);
    std::fs::create_dir_all(&strings).unwrap();
    for name in ["zh-CN.strings.toml", "en.strings.toml", "notes.txt"] {
        std::fs::write(strings.join(name), "").unwrap();
    }
    let mut app = App::new();
    let name = app.load_hot_module(&path).unwrap();
    assert_eq!(
        app.exports(&name).unwrap().strings,
        [
            luna_app::StringsFile::File(strings.join("en.strings.toml")),
            luna_app::StringsFile::File(strings.join("zh-CN.strings.toml")),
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
    std::fs::write(
        path.with_extension("luna"),
        common::manifest_text("").replace("abi = \"2.4\"", "abi = \"2.999\""),
    )
    .unwrap();
    let mut app = App::new();
    let err = app.load_hot_module(&path).unwrap_err().to_string();
    assert!(err.contains("2.999"), "{err}");
    assert_eq!(app.module_state("counter"), None);
}

#[test]
fn a_hot_module_providing_an_api_its_manifest_does_not_list_fails_to_load() {
    let path = install("sidecar_provides", "");
    std::fs::write(
        path.with_extension("luna"),
        "[module counter]\nversion = \"0.1.0\"\n",
    )
    .unwrap();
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
fn a_hot_system_writing_another_modules_component_needs_a_registry_write_grant() {
    let owner = || Owner {
        name: "counter.data",
        component: "counter::Counter",
        flags: ComponentFlags::NONE,
    };
    let path = install("grant_system_write", "");
    let mut app = App::new();
    app.add_module(owner()).unwrap();
    let err = app.load_hot_module(&path).unwrap_err().to_string();
    assert!(
        err.contains("counter.increment") && err.contains("counter.data"),
        "{err}"
    );
    assert_eq!(app.module_state("counter"), None);

    manifest(&path, "\ngrants.registry_write = [\"counter.data\"]\n");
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
fn a_linked_module_with_an_ungranted_write_is_denied() {
    let owner = || Owner {
        name: "counter.data",
        component: "counter::Counter",
        flags: ComponentFlags::NONE,
    };
    let _serial = common::serial();
    let mut app = App::new();
    app.add_module(owner()).unwrap();
    let err = app
        .add_linked_module(luna_example_hot_counter::linked())
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("counter.increment") && err.contains("counter.data"),
        "{err}"
    );
    assert_eq!(app.module_state("counter"), None);

    let granted = common::manifest_text("\ngrants.registry_write = [\"counter.data\"]\n");
    let linked = luna_app::LinkedModule {
        manifest: granted.leak(),
        ..luna_example_hot_counter::linked()
    };
    let mut app = App::new();
    app.add_module(owner()).unwrap();
    app.add_linked_module(linked).unwrap();
    assert_eq!(app.module("counter").unwrap().manifest.build, Build::Linked);
}

#[test]
fn an_invoke_writing_another_modules_component_needs_a_grant_and_never_writes_an_output() {
    let gain = |flags| Owner {
        name: "counter.input",
        component: "counter::Gain",
        flags,
    };
    let path = install("grant_invoke_write", "");
    let mut app = App::new();
    app.add_module(gain(ComponentFlags::NONE)).unwrap();
    app.load_hot_module(&path).unwrap();
    let r = app.invoke("counter.gain.set", json!({ "gain": 3 }));
    assert!(matches!(r, Err(CapError::Denied(_))), "{r:?}");
    assert_eq!(app.module_state("counter"), Some(ModuleState::Enabled));
    let input = app.registry.singleton("counter.input");
    let id = app.registry.component_id_by_name("counter::Gain").unwrap();
    assert!(app.registry.get_raw(input, id).is_none());

    manifest(&path, "\ngrants.registry_write = [\"counter.input\"]\n");
    let mut app = App::new();
    app.add_module(gain(ComponentFlags::NONE)).unwrap();
    app.load_hot_module(&path).unwrap();
    app.invoke("counter.gain.set", json!({ "gain": 3 }))
        .unwrap();
    let input: Entity = app.registry.singleton("counter.input");
    let id = app.registry.component_id_by_name("counter::Gain").unwrap();
    // SAFETY: the gain is a single u32.
    let v = unsafe { (app.registry.get_raw(input, id).unwrap() as *const u32).read_unaligned() };
    assert_eq!(v, 3);

    let mut app = App::new();
    app.add_module(gain(ComponentFlags::OUTPUT)).unwrap();
    app.load_hot_module(&path).unwrap();
    let r = app.invoke("counter.gain.set", json!({ "gain": 3 }));
    assert!(matches!(r, Err(CapError::Denied(_))), "{r:?}");
}

/// Owns `counter::Gain` and opens it to modules granted `gpu`, as the renderer does its GPU data.
struct GpuOwner;

impl Module for GpuOwner {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("counter.input", "1.0.0")
            .contract_components(&["counter::Gain"])
            .contract_gpu(&["counter::Gain"])
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let mut owner = Owner {
            name: "counter.input",
            component: "counter::Gain",
            flags: ComponentFlags::NONE,
        };
        owner.load(ctx)
    }
}

#[test]
fn the_gpu_grant_opens_the_components_their_owner_lists_for_it() {
    let path = install("grant_gpu", "");
    let mut app = App::new();
    app.add_module(GpuOwner).unwrap();
    app.load_hot_module(&path).unwrap();
    let r = app.invoke("counter.gain.set", json!({ "gain": 3 }));
    assert!(matches!(r, Err(CapError::Denied(_))), "{r:?}");

    manifest(&path, "\ngrants.gpu = true\n");
    let mut app = App::new();
    app.add_module(GpuOwner).unwrap();
    app.load_hot_module(&path).unwrap();
    app.invoke("counter.gain.set", json!({ "gain": 3 }))
        .unwrap();
    let input = app.registry.singleton("counter.input");
    let id = app.registry.component_id_by_name("counter::Gain").unwrap();
    // SAFETY: the gain is a single u32.
    let v = unsafe { (app.registry.get_raw(input, id).unwrap() as *const u32).read_unaligned() };
    assert_eq!(v, 3);
}

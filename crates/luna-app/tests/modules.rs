use luna_app::{
    App, CapabilityDesc, Effects, Module, ModuleContext, ModuleError, ModuleInfo, ModuleManifest,
    ModuleState, Plugin,
};
use luna_ecs::Stage;
use serde_json::json;

struct Count(u32);

/// Counts updates in a resource and exposes the count as `counter.get`.
struct Counter;

impl Module for Counter {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.counter", "0.1.0", &[])
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        if ctx.world().resource::<Count>().is_none() {
            ctx.world().insert_resource(Count(0));
        }
        ctx.add_system(Stage::Update, "count", |w| {
            w.resource_mut::<Count>().unwrap().0 += 1
        });
        ctx.capability(
            CapabilityDesc::new("counter.get", Effects::ReadOnly),
            |app, _| Ok(json!(app.world.resource::<Count>().unwrap().0)),
        )
    }
}

#[test]
fn a_static_module_runs_its_systems_and_serves_its_capabilities() {
    let mut app = App::new();
    app.add_module(Counter).unwrap();
    app.update();
    app.update();
    assert_eq!(app.invoke("counter.get", json!({})).unwrap(), json!(2));
}

#[test]
fn disabling_a_module_removes_its_systems_and_capabilities_but_keeps_world_data() {
    let mut app = App::new();
    app.add_module(Counter).unwrap();
    app.update();
    let v0 = app.catalog_version();

    app.disable_module("game.counter").unwrap();
    assert_eq!(
        app.module_state("game.counter"),
        Some(ModuleState::Disabled)
    );
    assert!(app.catalog_version() > v0);
    assert!(app.invoke("counter.get", json!({})).is_err());
    app.update();
    assert_eq!(app.world.resource::<Count>().unwrap().0, 1);

    let v1 = app.catalog_version();
    app.enable_module("game.counter").unwrap();
    assert_eq!(app.module_state("game.counter"), Some(ModuleState::Enabled));
    assert!(app.catalog_version() > v1);
    app.update();
    assert_eq!(app.invoke("counter.get", json!({})).unwrap(), json!(2));
}

#[derive(Default)]
struct Log(Vec<String>);

/// Logs its load and unload into a `Log` resource and registers `<name>.ping`.
struct Probe {
    name: &'static str,
    deps: &'static [&'static str],
}

fn probe(name: &'static str, deps: &'static [&'static str]) -> Probe {
    Probe { name, deps }
}

fn log(app: &mut App) -> Vec<String> {
    std::mem::take(&mut app.world.resource_mut::<Log>().unwrap().0)
}

impl Module for Probe {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(self.name, "1.0.0", self.deps)
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        if ctx.world().resource::<Log>().is_none() {
            ctx.world().insert_resource(Log::default());
        }
        ctx.world()
            .resource_mut::<Log>()
            .unwrap()
            .0
            .push(format!("load {}", self.name));
        ctx.capability(
            CapabilityDesc::new(format!("{}.ping", self.name), Effects::ReadOnly),
            |_, _| Ok(json!("pong")),
        )
    }
    fn unload(&mut self, world: &mut luna_ecs::World) {
        world
            .resource_mut::<Log>()
            .unwrap()
            .0
            .push(format!("unload {}", self.name));
    }
}

#[test]
fn plugin_modules_are_enabled_in_dependency_order() {
    let mut app = App::new();
    app.add_plugin(
        Plugin::new("game")
            .with(probe("c", &["b"]))
            .with(probe("b", &["a"]))
            .with(probe("a", &[])),
    )
    .unwrap();
    assert_eq!(log(&mut app), ["load a", "load b", "load c"]);
    assert_eq!(app.invoke("c.ping", json!({})).unwrap(), json!("pong"));
}

#[test]
fn a_module_whose_dependency_is_missing_is_rejected() {
    let mut app = App::new();
    let err = app.add_module(probe("b", &["a"])).unwrap_err();
    assert_eq!(
        err,
        ModuleError::MissingDependency {
            module: "b".into(),
            dependency: "a".into()
        }
    );
    assert_eq!(app.module_state("b"), None);

    let err = app
        .add_plugin(
            Plugin::new("game")
                .with(probe("a", &[]))
                .with(probe("c", &["x"])),
        )
        .unwrap_err();
    assert_eq!(
        err,
        ModuleError::MissingDependency {
            module: "c".into(),
            dependency: "x".into()
        }
    );
    assert_eq!(app.module_state("a"), None);
}

#[test]
fn modules_that_depend_on_each_other_in_a_cycle_are_rejected() {
    let mut app = App::new();
    let err = app
        .add_plugin(
            Plugin::new("game")
                .with(probe("a", &["b"]))
                .with(probe("b", &["a"])),
        )
        .unwrap_err();
    assert!(matches!(err, ModuleError::DependencyCycle(_)), "{err:?}");
    assert_eq!(app.module_state("a"), None);
}

#[test]
fn a_module_name_can_only_be_registered_once() {
    let mut app = App::new();
    app.add_module(probe("a", &[])).unwrap();
    assert_eq!(
        app.add_module(probe("a", &[])).unwrap_err(),
        ModuleError::Duplicate("a".into())
    );
    let err = app
        .add_plugin(
            Plugin::new("game")
                .with(probe("b", &[]))
                .with(probe("b", &[])),
        )
        .unwrap_err();
    assert_eq!(err, ModuleError::Duplicate("b".into()));
}

#[test]
fn a_module_cannot_be_disabled_while_an_enabled_module_depends_on_it() {
    let mut app = App::new();
    app.add_plugin(
        Plugin::new("game")
            .with(probe("a", &[]))
            .with(probe("b", &["a"])),
    )
    .unwrap();
    let err = app.disable_module("a").unwrap_err();
    assert_eq!(
        err,
        ModuleError::HasDependents {
            module: "a".into(),
            dependents: vec!["b".into()]
        }
    );
    assert_eq!(app.module_state("a"), Some(ModuleState::Enabled));

    app.disable_module("b").unwrap();
    app.disable_module("a").unwrap();
    let err = app.enable_module("b").unwrap_err();
    assert_eq!(
        err,
        ModuleError::MissingDependency {
            module: "b".into(),
            dependency: "a".into()
        }
    );
}

#[test]
fn disabling_a_plugin_disables_its_modules_in_reverse_dependency_order() {
    let mut app = App::new();
    app.add_plugin(
        Plugin::new("game")
            .with(probe("c", &["b"]))
            .with(probe("b", &["a"]))
            .with(probe("a", &[])),
    )
    .unwrap();
    log(&mut app);
    app.disable_plugin("game").unwrap();
    assert_eq!(log(&mut app), ["unload c", "unload b", "unload a"]);
    assert!(app.invoke("a.ping", json!({})).is_err());

    app.enable_plugin("game").unwrap();
    assert_eq!(log(&mut app), ["load a", "load b", "load c"]);
}

#[test]
fn a_plugin_cannot_be_disabled_while_a_module_outside_it_depends_on_it() {
    let mut app = App::new();
    app.add_plugin(Plugin::new("base").with(probe("a", &[])))
        .unwrap();
    app.add_module(probe("z", &["a"])).unwrap();
    log(&mut app);
    let err = app.disable_plugin("base").unwrap_err();
    assert_eq!(
        err,
        ModuleError::HasDependents {
            module: "a".into(),
            dependents: vec!["z".into()]
        }
    );
    assert!(log(&mut app).is_empty());
}

/// Registers a system and a capability, then fails.
struct Broken;

impl Module for Broken {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("broken", "0.1.0", &[])
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.add_system(Stage::Update, "never", |_| {
            panic!("system of a failed module ran")
        });
        ctx.capability(
            CapabilityDesc::new("broken.half", Effects::ReadOnly),
            |_, _| Ok(json!(null)),
        )?;
        Err(ModuleError::Failed("no GPU".into()))
    }
}

#[test]
fn a_module_whose_load_fails_stays_disabled_and_owns_nothing() {
    let mut app = App::new();
    assert_eq!(
        app.add_module(Broken).unwrap_err(),
        ModuleError::Failed("no GPU".into())
    );
    assert_eq!(app.module_state("broken"), Some(ModuleState::Disabled));
    assert!(app.capabilities().get("broken.half").is_none());
    app.update();
}

#[test]
fn module_list_reports_manifest_plugin_state_and_owned_registrations() {
    let mut app = App::new();
    app.add_plugin(Plugin::new("game").with(Counter)).unwrap();
    app.add_module(probe("a", &[])).unwrap();
    app.disable_module("a").unwrap();
    let counter = app
        .modules()
        .into_iter()
        .find(|m| m.manifest.name == "game.counter")
        .unwrap();
    assert_eq!(
        counter,
        ModuleInfo {
            manifest: ModuleManifest::new("game.counter", "0.1.0", &[]),
            plugin: Some("game".into()),
            state: ModuleState::Enabled,
            systems: vec!["count".into()],
            capabilities: vec!["counter.get".into()],
        }
    );
    let a = app
        .modules()
        .into_iter()
        .find(|m| m.manifest.name == "a")
        .unwrap();
    assert_eq!(
        (a.plugin, a.state, a.capabilities),
        (None, ModuleState::Disabled, vec![])
    );
}

#[test]
fn registrations_added_to_an_enabled_module_after_load_are_owned_by_it() {
    let mut app = App::new();
    app.add_module(Counter).unwrap();
    let sys = app
        .with_module("game.counter", |ctx| {
            ctx.capability(
                CapabilityDesc::new("counter.twice", Effects::ReadOnly),
                |app, _| Ok(json!(2 * app.world.resource::<Count>().unwrap().0)),
            )
            .unwrap();
            ctx.add_system(Stage::Update, "count_again", |w| {
                w.resource_mut::<Count>().unwrap().0 += 1
            })
        })
        .unwrap();
    app.update();
    assert_eq!(app.invoke("counter.twice", json!({})).unwrap(), json!(4));
    assert_eq!(
        app.module("game.counter").unwrap().systems,
        vec!["count", "count_again"]
    );

    assert!(app.remove_system(sys));
    assert!(!app.remove_system(sys));
    assert_eq!(app.module("game.counter").unwrap().systems, vec!["count"]);
    app.update();
    assert_eq!(app.invoke("counter.get", json!({})).unwrap(), json!(3));

    app.disable_module("game.counter").unwrap();
    assert!(app.invoke("counter.twice", json!({})).is_err());
    assert!(app.with_module("game.counter", |_| ()).is_err());
}

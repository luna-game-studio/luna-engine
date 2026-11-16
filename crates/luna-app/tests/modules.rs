use luna_app::{
    App, CapError, CapabilityDesc, Effects, Module, ModuleContext, ModuleError, ModuleInfo,
    ModuleManifest, ModuleState, Plugin,
};
use std::cell::{Cell, RefCell};

use luna_ecs::{Stage, component};
use serde_json::json;

component! { struct Count { n: u32 } }

/// Counts updates in a component on its singleton and exposes the count as `counter.get`.
struct Counter;

fn count(app: &App) -> u32 {
    let e = app.registry.find_singleton("game.counter").unwrap();
    app.registry.get::<Count>(e).unwrap().n
}

impl Module for Counter {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.counter", "0.1.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let e = ctx.singleton();
        if ctx.registry().get::<Count>(e).is_none() {
            ctx.registry().insert(e, (Count { n: 0 },));
        }
        ctx.add_system(Stage::Update, "count", move |w| {
            w.get_mut::<Count>(e).unwrap().n += 1
        });
        ctx.capability(
            CapabilityDesc::new("counter.get", Effects::ReadOnly),
            move |app, _| Ok(json!(app.registry.get::<Count>(e).unwrap().n)),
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
fn disabling_a_module_removes_its_systems_and_capabilities_but_keeps_registry_data() {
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
    assert_eq!(count(&app), 1);

    let v1 = app.catalog_version();
    app.enable_module("game.counter").unwrap();
    assert_eq!(app.module_state("game.counter"), Some(ModuleState::Enabled));
    assert!(app.catalog_version() > v1);
    app.update();
    assert_eq!(app.invoke("counter.get", json!({})).unwrap(), json!(2));
}

thread_local! {
    /// What the test's modules did, in order (each test runs on its own thread).
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Logs its load and unload into `LOG` and registers `<name>.ping`.
struct Probe {
    name: &'static str,
    deps: &'static [&'static str],
}

fn probe(name: &'static str, deps: &'static [&'static str]) -> Probe {
    Probe { name, deps }
}

fn log(_: &mut App) -> Vec<String> {
    LOG.take()
}

impl Module for Probe {
    fn manifest(&self) -> ModuleManifest {
        let m = ModuleManifest::new(self.name, "1.0.0");
        self.deps.iter().fold(m, |m, d| m.requires(*d, "^1"))
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        LOG.with_borrow_mut(|l| l.push(format!("load {}", self.name)));
        ctx.capability(
            CapabilityDesc::new(format!("{}.ping", self.name), Effects::ReadOnly),
            |_, _| Ok(json!("pong")),
        )
    }
    fn unload(&mut self, _: &mut luna_ecs::Registry) {
        LOG.with_borrow_mut(|l| l.push(format!("unload {}", self.name)));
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
fn disabling_a_module_suspends_its_dependents_until_it_is_enabled_again() {
    let mut app = App::new();
    app.add_plugin(
        Plugin::new("game")
            .with(probe("a", &[]))
            .with(probe("b", &["a"]))
            .with(probe("c", &["b"])),
    )
    .unwrap();
    log(&mut app);
    app.disable_module("a").unwrap();
    assert_eq!(log(&mut app), ["unload c", "unload b", "unload a"]);
    assert_eq!(app.module_state("b"), Some(ModuleState::Suspended));
    assert_eq!(app.module_state("c"), Some(ModuleState::Suspended));
    assert!(app.invoke("c.ping", json!({})).is_err());

    app.enable_module("a").unwrap();
    assert_eq!(log(&mut app), ["load a", "load b", "load c"]);
    assert_eq!(app.module_state("c"), Some(ModuleState::Enabled));

    app.disable_module("a").unwrap();
    app.disable_module("b").unwrap();
    assert_eq!(app.module_state("b"), Some(ModuleState::Disabled));
    app.enable_module("a").unwrap();
    assert_eq!(app.module_state("b"), Some(ModuleState::Disabled));
    assert_eq!(app.module_state("c"), Some(ModuleState::Suspended));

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
fn disabling_a_plugin_suspends_modules_outside_it_that_depend_on_it() {
    let mut app = App::new();
    app.add_plugin(Plugin::new("base").with(probe("a", &[])))
        .unwrap();
    app.add_module(probe("z", &["a"])).unwrap();
    log(&mut app);
    app.disable_plugin("base").unwrap();
    assert_eq!(log(&mut app), ["unload z", "unload a"]);
    assert_eq!(app.module_state("z"), Some(ModuleState::Suspended));
    app.enable_plugin("base").unwrap();
    assert_eq!(app.module_state("z"), Some(ModuleState::Enabled));
}

#[test]
fn a_module_whose_dependency_version_is_outside_the_range_is_rejected() {
    let mut app = App::new();
    app.add_module(probe("a", &[])).unwrap();
    let old = ModuleManifest::new("b", "1.0.0").requires("a", "^2.1");
    let err = app.add_module(Manifested(old)).unwrap_err();
    assert_eq!(
        err,
        ModuleError::Version {
            module: "b".into(),
            dependency: "a".into(),
            required: "^2.1".into(),
            found: "1.0.0".into(),
        }
    );
    assert_eq!(app.module_state("b"), None);
    let ok = ModuleManifest::new("b", "1.0.0").requires("a", ">=1.0, <2");
    app.add_module(Manifested(ok)).unwrap();
}

#[test]
fn a_module_using_an_api_no_module_provides_is_rejected_and_a_provider_is_a_dependency() {
    let mut app = App::new();
    let user = || ModuleManifest::new("game.ai", "0.1.0").uses_api("game.nav.v1", 2);
    let err = app.add_module(Manifested(user())).unwrap_err();
    assert_eq!(
        err,
        ModuleError::MissingApi {
            module: "game.ai".into(),
            api: "game.nav.v1".into(),
            minor: 2,
        }
    );
    let old = ModuleManifest::new("game.nav", "0.1.0").provides_api("game.nav.v1", 1);
    assert!(matches!(
        app.add_plugin(
            Plugin::new("game")
                .with(Manifested(user()))
                .with(Manifested(old))
        ),
        Err(ModuleError::MissingApi { .. })
    ));

    let nav = ModuleManifest::new("game.nav", "0.1.0").provides_api("game.nav.v1", 3);
    app.add_plugin(
        Plugin::new("game")
            .with(Manifested(user()))
            .with(Manifested(nav)),
    )
    .unwrap();
    let order: Vec<String> = app.modules().into_iter().map(|m| m.manifest.name).collect();
    assert_eq!(order, ["luna.core", "game.nav", "game.ai"]);
    app.disable_module("game.nav").unwrap();
    assert_eq!(app.module_state("game.ai"), Some(ModuleState::Suspended));
}

/// A module that is only its manifest.
struct Manifested(ModuleManifest);

impl Module for Manifested {
    fn manifest(&self) -> ModuleManifest {
        self.0.clone()
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
}

/// `game.base` panics in its `Update` system once `BOOM` is set; `game.top` requires it.
struct Fragile {
    name: &'static str,
    deps: &'static [&'static str],
}

thread_local! {
    static BOOM: Cell<bool> = const { Cell::new(false) };
    static RAN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

impl Module for Fragile {
    fn manifest(&self) -> ModuleManifest {
        let m = ModuleManifest::new(self.name, "1.0.0");
        self.deps.iter().fold(m, |m, d| m.requires(*d, "*"))
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let name = self.name;
        for (stage, step) in [(Stage::Update, "update"), (Stage::PostUpdate, "post")] {
            ctx.add_system(stage, format!("{name}.{step}"), move |_| {
                if name == "game.base" && stage == Stage::Update && BOOM.get() {
                    panic!("boom");
                }
                RAN.with_borrow_mut(|r| r.push(format!("{name}.{step}")));
            });
        }
        ctx.capability(
            CapabilityDesc::new(format!("{name}.ping"), Effects::ReadOnly),
            move |_, _| {
                if BOOM.get() {
                    panic!("boom");
                }
                Ok(json!("pong"))
            },
        )
    }
}

fn fragile_pair() -> App {
    let mut app = App::new();
    app.add_module(Fragile {
        name: "game.base",
        deps: &[],
    })
    .unwrap();
    app.add_module(Fragile {
        name: "game.top",
        deps: &["game.base"],
    })
    .unwrap();
    app.add_module(Fragile {
        name: "game.other",
        deps: &[],
    })
    .unwrap();
    app
}

fn ran(_: &mut App) -> Vec<String> {
    RAN.take()
}

#[test]
fn a_panicking_static_system_faults_its_module_and_the_frame_finishes() {
    let mut app = fragile_pair();
    BOOM.set(true);
    app.update();
    assert_eq!(
        ran(&mut app),
        [
            "game.top.update",
            "game.other.update",
            "game.top.post",
            "game.other.post"
        ],
        "the faulted module's later systems are skipped, everyone else's run"
    );
    assert_eq!(app.module_state("game.base"), Some(ModuleState::Faulted));
    assert!(app.module("game.base").unwrap().systems.is_empty());
    app.update();
    assert_eq!(ran(&mut app), ["game.other.update", "game.other.post"]);
}

#[test]
fn faulted_dependency_suspends_dependents() {
    let mut app = fragile_pair();
    BOOM.set(true);
    app.update();
    assert_eq!(app.module_state("game.top"), Some(ModuleState::Suspended));
    assert!(app.invoke("game.top.ping", json!({})).is_err());
    assert_eq!(app.module_state("game.other"), Some(ModuleState::Enabled));

    BOOM.set(false);
    app.enable_module("game.base").unwrap();
    assert_eq!(app.module_state("game.top"), Some(ModuleState::Enabled));
    ran(&mut app);
    app.update();
    assert_eq!(ran(&mut app).len(), 6);
}

#[test]
fn a_panicking_capability_faults_its_module_and_suspends_dependents() {
    let mut app = fragile_pair();
    BOOM.set(true);
    let err = app.invoke("game.base.ping", json!({})).unwrap_err();
    assert!(
        matches!(&err, CapError::Panic(m) if m.contains("boom")),
        "{err:?}"
    );
    assert_eq!(app.module_state("game.base"), Some(ModuleState::Faulted));
    assert_eq!(app.module_state("game.top"), Some(ModuleState::Suspended));
}

luna_ecs::component! { pub struct Spin { pub speed: f32 } }
luna_ecs::component! { pub struct Stray { pub v: u32 } }

/// Registers `Spin`, and `Stray` too when `stray` is set.
struct Spinner {
    stray: bool,
}

impl Module for Spinner {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.spin", "0.1.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.registry().register::<Spin>();
        if self.stray {
            ctx.registry().register::<Stray>();
        }
        Ok(())
    }
}

#[test]
fn a_load_that_registers_data_its_manifest_never_listed_succeeds() {
    let mut app = App::new();
    app.add_module(Spinner { stray: true }).unwrap();
    assert_eq!(app.module_state("game.spin"), Some(ModuleState::Enabled));
    let owned = app.module("game.spin").unwrap().owned.components;
    assert_eq!(owned, ["luna-app::Spin", "luna-app::Stray"]);
}

#[test]
fn module_list_shows_what_a_module_registered_as_owned() {
    let mut app = App::new();
    app.add_module(Spinner { stray: false }).unwrap();
    app.disable_module("game.spin").unwrap();
    let list = app.invoke("module.list", json!({})).unwrap();
    let spin = list["modules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "game.spin")
        .unwrap()
        .clone();
    // What a module registered stays its own while it is unloaded.
    assert_eq!(spin["state"], "disabled");
    assert_eq!(
        spin["owned"],
        json!({ "components": ["luna-app::Spin"], "channels": [], "blobs": [] })
    );
    assert_eq!(
        (&spin["build"], &spin["requires"]),
        (&json!("static"), &json!({}))
    );
    assert!(spin.get("contract").is_none(), "{spin}");
}

/// Counts updates in a cache it owns and leaves the count as a state blob on unload.
struct Resumable {
    count: std::sync::Arc<std::sync::Mutex<u32>>,
}

impl Module for Resumable {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.resume", "0.1.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let start = luna_app::state_blob(ctx.registry(), "game.resume", "game.resume::count")
            .map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
        *self.count.lock().unwrap() = start;
        let count = self.count.clone();
        ctx.add_system(Stage::Update, "game.resume.count", move |_| {
            *count.lock().unwrap() += 1
        });
        assert_eq!(ctx.singleton(), ctx.registry().singleton("game.resume"));
        Ok(())
    }
    fn unload(&mut self, registry: &mut luna_ecs::Registry) {
        let n = std::mem::take(&mut *self.count.lock().unwrap());
        luna_app::set_state_blob(
            registry,
            "game.resume",
            "game.resume::count",
            n.to_le_bytes(),
        );
    }
}

#[test]
fn a_module_continues_from_the_state_blob_it_left_on_its_singleton() {
    let count = std::sync::Arc::new(std::sync::Mutex::new(0));
    let mut app = App::new();
    app.add_module(Resumable {
        count: count.clone(),
    })
    .unwrap();
    app.update();
    app.update();
    app.reload_module("game.resume").unwrap();
    app.update();
    assert_eq!(*count.lock().unwrap(), 3);
    let singleton = app.registry.find_singleton("game.resume").unwrap();
    let blob = app.registry.blob_id("game.resume::count").unwrap();
    assert_eq!(
        app.registry.blob(singleton, blob),
        Some(&2u32.to_le_bytes()[..])
    );
}

/// Registers a system and a capability, then fails.
struct Broken;

impl Module for Broken {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("broken", "0.1.0")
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
            manifest: ModuleManifest::new("game.counter", "0.1.0"),
            plugin: Some("game".into()),
            state: ModuleState::Enabled,
            systems: vec!["count".into()],
            capabilities: vec!["counter.get".into()],
            owned: luna_app::Contract {
                components: vec!["luna-app::Count".into()],
                ..Default::default()
            },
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
            let e = ctx.singleton();
            ctx.capability(
                CapabilityDesc::new("counter.twice", Effects::ReadOnly),
                move |app, _| Ok(json!(2 * app.registry.get::<Count>(e).unwrap().n)),
            )
            .unwrap();
            ctx.add_system(Stage::Update, "count_again", move |w| {
                w.get_mut::<Count>(e).unwrap().n += 1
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

/// Logs the name of every module enabled while it is loaded.
struct Listener;

impl Module for Listener {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("listener", "1.0.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.on_module_enabled(|_, exports| {
            LOG.with_borrow_mut(|l| l.push(format!("enabled {}", exports.manifest.name)))
        });
        Ok(())
    }
}

#[test]
fn a_module_hears_of_every_module_enabled_while_it_is_loaded_and_of_those_before_it() {
    let mut app = App::new();
    app.add_module(probe("a", &[])).unwrap();
    log(&mut app);
    app.add_module(Listener).unwrap();
    assert_eq!(
        log(&mut app),
        ["enabled luna.core", "enabled a", "enabled listener"]
    );
    app.add_module(probe("b", &[])).unwrap();
    assert_eq!(log(&mut app), ["load b", "enabled b"]);

    app.disable_module("listener").unwrap();
    app.disable_module("b").unwrap();
    app.enable_module("b").unwrap();
    assert_eq!(log(&mut app), ["unload b", "load b"]);
}

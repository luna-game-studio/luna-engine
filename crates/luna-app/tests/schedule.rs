use luna_app::{App, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState};
use luna_ecs::{QueryState, Stage, SystemDesc, World, component};
use serde_json::{Value, json};

#[derive(Default)]
struct Log(Vec<String>);

/// A module whose systems log their names: `systems` are (name, before, labels) in `Update`.
struct Logger {
    name: &'static str,
    systems: Vec<(
        &'static str,
        &'static [&'static str],
        &'static [&'static str],
    )>,
}

fn logger(name: &'static str, systems: &[&'static str]) -> Logger {
    Logger {
        name,
        systems: systems.iter().map(|s| (*s, &[][..], &[][..])).collect(),
    }
}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

impl Module for Logger {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(self.name, "0.1.0", &[])
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        for &(name, before, labels) in &self.systems {
            let desc = SystemDesc {
                before: strings(before),
                labels: strings(labels),
                ..SystemDesc::new(name, Stage::Update)
            };
            ctx.system(desc, move |w, _: &mut QueryState| {
                if let Some(log) = w.resource_mut::<Log>() {
                    log.0.push(name.to_string());
                }
            })?;
        }
        Ok(())
    }
}

fn frame(app: &mut App) -> Vec<String> {
    app.world.insert_resource(Log::default());
    app.update();
    app.world.remove_resource::<Log>().unwrap().0
}

fn two_modules() -> App {
    let mut app = App::new();
    app.add_module(logger("game.a", &["game.a.one", "game.a.two"]))
        .unwrap();
    app.add_module(logger("game.b", &["game.b.one"])).unwrap();
    app
}

#[test]
fn reload_keeps_system_order() {
    let mut app = two_modules();
    let order = frame(&mut app);
    assert_eq!(order, ["game.a.one", "game.a.two", "game.b.one"]);
    app.reload_module("game.a").unwrap();
    assert_eq!(frame(&mut app), order);
}

#[test]
fn disable_enable_keeps_system_order() {
    let mut app = two_modules();
    let order = frame(&mut app);
    app.disable_module("game.a").unwrap();
    assert_eq!(frame(&mut app), ["game.b.one"]);
    app.enable_module("game.a").unwrap();
    assert_eq!(frame(&mut app), order);
}

#[test]
fn a_later_module_orders_itself_before_an_earlier_modules_label() {
    let mut app = App::new();
    app.add_module(Logger {
        name: "game.physics",
        systems: vec![("game.physics.step", &[], &["game.physics.step"])],
    })
    .unwrap();
    app.add_module(Logger {
        name: "game.input",
        systems: vec![("game.input.read", &["game.physics.step"], &[])],
    })
    .unwrap();
    assert_eq!(frame(&mut app), ["game.input.read", "game.physics.step"]);
}

#[test]
fn ordering_cycle_is_reported() {
    let mut app = App::new();
    let r = app.add_module(Logger {
        name: "game.loop",
        systems: vec![
            ("game.loop.a", &["game.loop.b"], &[]),
            ("game.loop.b", &["game.loop.a"], &[]),
        ],
    });
    let err = r.unwrap_err();
    assert_eq!(
        err.to_string(),
        "systems are ordered in a cycle: game.loop.a → game.loop.b → game.loop.a"
    );
    assert_eq!(
        luna_app::CapError::from(err).status(),
        luna_abi::status::CONFLICT
    );
    assert_eq!(app.module_state("game.loop"), Some(ModuleState::Disabled));
    assert_eq!(frame(&mut app), Vec::<String>::new());
}

component! { pub struct Hp { pub v: u32 } }

/// Reads `Hp` through its query and writes it through `get_mut` without declaring the write.
struct Sneaky;

impl Module for Sneaky {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.sneaky", "0.1.0", &[])
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let desc = SystemDesc::new("game.sneaky.heal", Stage::Update);
        ctx.system(
            desc,
            |w: &mut World, q: &mut QueryState<(luna_ecs::Entity, &Hp)>| {
                let mut hit = Vec::new();
                q.for_each(w, |(e, _)| hit.push(e));
                for e in hit {
                    w.get_mut::<Hp>(e).unwrap().v += 1;
                }
            },
        )?;
        Ok(())
    }
}

#[cfg(debug_assertions)]
#[test]
fn the_guard_faults_a_module_that_writes_what_it_did_not_declare() {
    let mut app = App::new();
    app.world.spawn((Hp { v: 1 },));
    app.add_module(Sneaky).unwrap();
    app.update();
    assert_eq!(app.module_state("game.sneaky"), Some(ModuleState::Faulted));
    assert!(app.module("game.sneaky").unwrap().systems.is_empty());
}

fn schedule_list(app: &mut App) -> Value {
    app.invoke("schedule.list", json!({})).unwrap()
}

#[test]
fn schedule_list_shows_the_resolved_order_with_modules_access_and_the_parallel_switch() {
    let mut app = App::new();
    app.add_module(logger("game.a", &["game.a.one"])).unwrap();
    app.with_module("game.a", |ctx| {
        let hp = ctx.world().register::<Hp>();
        let desc = SystemDesc {
            parallel: true,
            labels: strings(&["game.a.heal"]),
            before: strings(&["game.a.one"]),
            reads: vec![hp],
            ..SystemDesc::new("game.a.heal", Stage::FixedUpdate)
        };
        ctx.system(desc, |w, q: &mut QueryState<(&mut Hp,)>| {
            q.for_each_sys(w, |(mut hp,)| hp.v += 1)
        })
        .unwrap();
    })
    .unwrap();
    let list = schedule_list(&mut app);
    let stages: Vec<&str> = list["stages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["stage"].as_str().unwrap())
        .collect();
    assert_eq!(
        stages,
        [
            "startup",
            "first",
            "pre_update",
            "fixed_first",
            "fixed_update",
            "fixed_post_update",
            "update",
            "post_update",
            "render",
            "last"
        ]
    );
    let heal = &list["stages"][4]["systems"][0];
    assert_eq!(
        heal,
        &json!({
            "name": "game.a.heal",
            "module": "game.a",
            "labels": ["game.a.heal"],
            "before": ["game.a.one"],
            "after": [],
            "parallel": true,
            "exclusive": false,
            "access": {
                "terms": [{ "component": "luna-app::Hp", "access": "write" }],
                "with": [], "without": [], "changed": [],
                "reads": ["luna-app::Hp"], "writes": [],
                "blob_reads": [], "blob_writes": [],
                "sends": [], "reads_events": [],
            },
        })
    );
    let one = &list["stages"][6]["systems"][0];
    assert_eq!(
        (&one["name"], &one["module"], &one["parallel"]),
        (&json!("game.a.one"), &json!("game.a"), &json!(false))
    );
}

#[test]
fn the_fixed_stages_run_once_per_update_in_a_headless_app() {
    let mut app = App::new();
    app.add_module(Logger {
        name: "game.sim",
        systems: vec![],
    })
    .unwrap();
    app.with_module("game.sim", |ctx| {
        ctx.system(
            SystemDesc::new("game.sim.tick", Stage::FixedUpdate),
            |w, _: &mut QueryState| w.resource_mut::<Log>().unwrap().0.push("tick".into()),
        )
        .unwrap();
    })
    .unwrap();
    assert_eq!(frame(&mut app), ["tick"]);
    assert_eq!(frame(&mut app), ["tick"]);
    let core = app
        .invoke("ecs.singleton.get", json!({ "name": "luna.core" }))
        .unwrap();
    assert_eq!(core["components"]["luna-ecs::FixedTime"]["step"], 2);
}

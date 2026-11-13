use std::sync::{Arc, Mutex};

use luna_ecs::{
    CORE, ChannelDesc, Component, EcsError, Entity, EventCursor, FIXED_ANCHOR, FixedTime,
    QueryState, Registry, Schedule, Stage, SystemDesc, Time, component,
};

type Log = Arc<Mutex<Vec<&'static str>>>;

fn logger(log: &Log, name: &'static str) -> impl FnMut(&mut Registry) + Send + 'static {
    let log = log.clone();
    move |_: &mut Registry| log.lock().unwrap().push(name)
}

fn noop(_: &mut Registry, _: &mut QueryState) {}

fn names(s: &Schedule) -> Vec<&str> {
    s.systems().map(|(_, d)| d.name.as_str()).collect()
}

component! { pub struct Pos { pub x: f32 } }
component! { pub struct Vel { pub x: f32 } }

#[test]
fn systems_run_by_stage_then_insertion_order_and_startup_runs_once() {
    let mut registry = Registry::new();
    let log = Log::default();
    let mut s = Schedule::new();
    s.add_system(Stage::Update, "update-a", logger(&log, "update-a"));
    s.add_system(Stage::First, "first", logger(&log, "first"));
    s.add_system(Stage::Update, "update-b", logger(&log, "update-b"));
    s.add_system(Stage::Startup, "startup", logger(&log, "startup"));
    s.add_system(Stage::Last, "last", logger(&log, "last"));
    s.run(&mut registry);
    s.run(&mut registry);
    assert_eq!(
        *log.lock().unwrap(),
        vec![
            "startup", "first", "update-a", "update-b", "last", "first", "update-a", "update-b",
            "last"
        ]
    );
}

#[test]
fn removed_systems_stop_running() {
    let mut registry = Registry::new();
    let log = Log::default();
    let mut s = Schedule::new();
    let a = s.add_system(Stage::Update, "a", logger(&log, "a"));
    s.add_system(Stage::Update, "b", logger(&log, "b"));
    s.run(&mut registry);
    assert!(s.remove_system(a));
    assert!(!s.remove_system(a));
    s.run(&mut registry);
    assert_eq!(*log.lock().unwrap(), vec!["a", "b", "b"]);
    assert_eq!(
        s.system_names().collect::<Vec<_>>(),
        vec![(Stage::Update, "b")]
    );
}

#[test]
fn startup_systems_added_later_run_on_the_next_run() {
    let mut registry = Registry::new();
    let log = Log::default();
    let mut s = Schedule::new();
    s.run(&mut registry);
    s.add_system(Stage::Startup, "late-startup", logger(&log, "late-startup"));
    s.run(&mut registry);
    s.run(&mut registry);
    assert_eq!(*log.lock().unwrap(), vec!["late-startup"]);
}

#[test]
fn before_and_after_order_systems_by_name_and_label() {
    let mut registry = Registry::new();
    let mut s = Schedule::new();
    let update = |name: &str| SystemDesc::new(name, Stage::Update);
    let after_input = SystemDesc {
        after: vec!["input".into()],
        ..update("camera")
    };
    s.add(&mut registry, after_input, noop).unwrap();
    let keys = SystemDesc {
        labels: vec!["input".into()],
        ..update("keys")
    };
    s.add(&mut registry, keys, noop).unwrap();
    let movement = SystemDesc {
        before: vec!["camera".into()],
        after: vec!["missing.label".into()],
        ..update("movement")
    };
    s.add(&mut registry, movement, noop).unwrap();
    assert_eq!(names(&s), ["keys", "movement", "camera"]);
}

#[test]
fn ties_run_in_rank_then_registration_order() {
    let mut registry = Registry::new();
    let mut s = Schedule::new();
    let update = |name: &str| SystemDesc::new(name, Stage::Update);
    s.add_ranked(1, &mut registry, update("late.a"), noop)
        .unwrap();
    s.add_ranked(0, &mut registry, update("early.a"), noop)
        .unwrap();
    s.add_ranked(1, &mut registry, update("late.b"), noop)
        .unwrap();
    s.add_ranked(0, &mut registry, update("early.b"), noop)
        .unwrap();
    assert_eq!(names(&s), ["early.a", "early.b", "late.a", "late.b"]);
}

#[test]
fn a_constraint_on_another_ranks_system_name_is_ignored_but_labels_apply() {
    let mut registry = Registry::new();
    let mut s = Schedule::new();
    let update = |name: &str| SystemDesc::new(name, Stage::Update);
    s.add_ranked(0, &mut registry, update("a.private"), noop)
        .unwrap();
    let exported = SystemDesc {
        labels: vec!["a.step".into()],
        ..update("a.step_impl")
    };
    s.add_ranked(0, &mut registry, exported, noop).unwrap();
    let b = SystemDesc {
        before: vec!["a.private".into(), "a.step".into()],
        ..update("b.sys")
    };
    s.add_ranked(1, &mut registry, b, noop).unwrap();
    assert_eq!(names(&s), ["a.private", "b.sys", "a.step_impl"]);
}

#[test]
fn unconstrained_fixed_systems_sit_at_the_gameplay_anchor_between_its_before_and_after() {
    let mut registry = Registry::new();
    let mut s = Schedule::new();
    let fixed = |name: &str| SystemDesc::new(name, Stage::Fixed);
    let after_anchor = SystemDesc {
        after: vec![FIXED_ANCHOR.into()],
        labels: vec!["engine.physics.step".into()],
        ..fixed("engine.physics.step")
    };
    s.add_ranked(0, &mut registry, after_anchor, noop).unwrap();
    let before_anchor = SystemDesc {
        before: vec![FIXED_ANCHOR.into()],
        ..fixed("engine.timers.tick")
    };
    s.add_ranked(0, &mut registry, before_anchor, noop).unwrap();
    s.add_ranked(1, &mut registry, fixed("game.move"), noop)
        .unwrap();
    let on_results = SystemDesc {
        after: vec!["engine.physics.step".into()],
        ..fixed("game.react")
    };
    s.add_ranked(1, &mut registry, on_results, noop).unwrap();
    assert_eq!(
        names(&s),
        [
            "engine.timers.tick",
            "game.move",
            "engine.physics.step",
            "game.react"
        ]
    );

    let mut s = Schedule::new();
    let after_anchor = SystemDesc {
        after: vec![FIXED_ANCHOR.into()],
        ..fixed("late")
    };
    s.add(&mut registry, after_anchor, noop).unwrap();
    let before_anchor = SystemDesc {
        before: vec![FIXED_ANCHOR.into()],
        ..fixed("early")
    };
    s.add(&mut registry, before_anchor, noop).unwrap();
    assert_eq!(names(&s), ["early", "late"], "the anchor orders them alone");
}

#[test]
fn an_ordering_cycle_is_an_error_naming_the_cycle_and_adds_nothing() {
    let mut registry = Registry::new();
    let mut s = Schedule::new();
    let a = SystemDesc {
        before: vec!["b".into()],
        ..SystemDesc::new("a", Stage::Update)
    };
    s.add(&mut registry, a, noop).unwrap();
    let b = SystemDesc {
        before: vec!["a".into()],
        ..SystemDesc::new("b", Stage::Update)
    };
    let err = s.add(&mut registry, b, noop).unwrap_err();
    assert_eq!(err, EcsError::OrderCycle(vec!["a".into(), "b".into()]));
    assert_eq!(err.to_string(), "systems are ordered in a cycle: a → b → a");
    assert_eq!(names(&s), ["a"]);
}

fn fixed_counter(s: &mut Schedule) -> Log {
    let log = Log::default();
    s.add_system(Stage::Fixed, "fixed", logger(&log, "fixed"));
    s.add_system(Stage::Update, "update", logger(&log, "update"));
    log
}

fn fixed_runs(log: &Log) -> usize {
    log.lock()
        .unwrap()
        .iter()
        .filter(|n| **n == "fixed")
        .count()
}

fn fixed_time(registry: &Registry) -> FixedTime {
    *registry
        .get::<FixedTime>(registry.find_singleton(CORE).unwrap())
        .unwrap()
}

#[test]
fn fixed_group_runs_floor_acc_over_dt_capped() {
    let mut registry = Registry::new();
    let mut s = Schedule::new();
    let log = fixed_counter(&mut s);
    let core = registry.singleton(CORE);
    let fixed = FixedTime {
        dt: 0.25,
        max_steps_per_frame: 3,
        ..Default::default()
    };
    let time = Time {
        delta: 0.625,
        ..Default::default()
    };
    registry.insert(core, (fixed, time));

    s.run(&mut registry);
    let ft = fixed_time(&registry);
    assert_eq!(fixed_runs(&log), 2);
    assert_eq!(
        (ft.step, ft.accumulator, ft.alpha, ft.dropped),
        (2, 0.125, 0.5, 0)
    );

    registry.get_mut::<Time>(core).unwrap().delta = 2.0;
    s.run(&mut registry);
    let ft = fixed_time(&registry);
    assert_eq!(fixed_runs(&log), 5);
    assert_eq!((ft.step, ft.accumulator, ft.dropped), (5, 0.125, 5));

    registry.get_mut::<FixedTime>(core).unwrap().paused = true;
    s.run(&mut registry);
    assert_eq!(fixed_runs(&log), 5);
    assert_eq!(fixed_time(&registry).step, 5);
}

#[test]
fn run_fixed_runs_only_the_fixed_stage_the_given_times_even_when_paused() {
    let mut registry = Registry::new();
    let mut s = Schedule::new();
    let log = fixed_counter(&mut s);
    let core = registry.singleton(CORE);
    let paused = FixedTime {
        paused: true,
        ..Default::default()
    };
    registry.insert(core, (paused,));
    s.run_fixed(&mut registry, 3);
    assert_eq!(*log.lock().unwrap(), ["fixed"; 3]);
    assert_eq!(fixed_time(&registry).step, 3);
}

#[test]
fn without_a_time_component_the_fixed_group_runs_once_per_run() {
    let mut registry = Registry::new();
    let mut s = Schedule::new();
    let log = fixed_counter(&mut s);
    for _ in 0..3 {
        s.run(&mut registry);
    }
    assert_eq!(fixed_runs(&log), 3);
    let ft = fixed_time(&registry);
    assert_eq!((ft.step, ft.dt), (3, 1.0 / 60.0));
    assert_eq!(
        *log.lock().unwrap(),
        ["fixed", "update", "fixed", "update", "fixed", "update"]
    );
}

component! { pub struct Ping { pub n: u32 } }

#[test]
fn events_carry_the_fixed_step_and_the_resimulating_flag() {
    let mut registry = Registry::new();
    let ch = registry
        .register_channel(ChannelDesc {
            record: Ping::descriptor(),
            capacity: 64,
            payload_bytes: 0,
        })
        .unwrap();
    let mut s = Schedule::new();
    let send = move |n: u32| {
        move |w: &mut Registry| {
            w.send_event(ch, &n.to_ne_bytes(), b"").unwrap();
        }
    };
    s.add_system(Stage::Fixed, "fixed", send(1));
    s.add_system(Stage::Update, "update", send(2));
    s.run(&mut registry);
    s.run(&mut registry);
    let core = registry.find_singleton(CORE).unwrap();
    registry.get_mut::<FixedTime>(core).unwrap().resimulating = true;
    s.run(&mut registry);
    let mut cursor = EventCursor {
        channel: ch,
        next: 0,
    };
    let headers: Vec<(u64, bool)> = registry
        .read_events(&mut cursor)
        .unwrap()
        .map(|e| (e.step, e.resimulating))
        .collect();
    assert_eq!(
        headers,
        [
            (1, false),
            (1, false),
            (2, false),
            (2, false),
            (3, true),
            (3, true)
        ]
    );
}

#[cfg(debug_assertions)]
#[test]
fn the_guard_reports_undeclared_access_of_declared_systems_only() {
    let mut registry = Registry::new();
    let e = registry.spawn((Pos { x: 0.0 }, Vel { x: 1.0 }));
    let vel = registry.register::<Vel>();
    let mut s = Schedule::new();
    let update = |name: &str| SystemDesc::new(name, Stage::Update);
    let reader = s
        .add(
            &mut registry,
            update("reader"),
            move |w, q: &mut QueryState<(&Pos,)>| {
                q.for_each(w, |_| {});
                w.get_mut::<Vel>(e).unwrap().x += 1.0;
            },
        )
        .unwrap();
    let writer = SystemDesc {
        writes: vec![vel],
        ..update("writer")
    };
    s.add(&mut registry, writer, move |w, _: &mut QueryState| {
        w.get_mut::<Vel>(e).unwrap().x += 1.0;
    })
    .unwrap();
    s.add_system(Stage::Update, "exclusive", move |w| {
        w.get_mut::<Vel>(e).unwrap().x += 1.0;
    });
    s.run(&mut registry);
    let faults = s.take_faults();
    assert_eq!(faults.len(), 1, "{faults:?}");
    assert_eq!(faults[0].0, reader);
    assert_eq!(
        faults[0].1,
        "system `reader` wrote component `luna-ecs::Vel` without declaring it"
    );
    assert!(s.take_faults().is_empty());
}

#[cfg(debug_assertions)]
#[test]
fn declaring_a_send_does_not_let_a_system_read_the_channel() {
    let mut registry = Registry::new();
    let ch = registry
        .register_channel(ChannelDesc {
            record: Ping::descriptor(),
            capacity: 64,
            payload_bytes: 0,
        })
        .unwrap();
    let mut s = Schedule::new();
    let sender = SystemDesc {
        sends: vec![ch],
        ..SystemDesc::new("sender", Stage::Update)
    };
    s.add(&mut registry, sender, move |w, _: &mut QueryState| {
        w.send_event(ch, &1u32.to_ne_bytes(), b"").unwrap();
        let mut cursor = EventCursor {
            channel: ch,
            next: 0,
        };
        let _ = w.read_events(&mut cursor).map(Iterator::count);
    })
    .unwrap();
    s.run(&mut registry);
    let faults = s.take_faults();
    assert_eq!(faults.len(), 1, "{faults:?}");
    assert_eq!(
        faults[0].1,
        "system `sender` read events of channel `luna-ecs::Ping` without declaring it"
    );
}

#[test]
fn the_parallel_switch_gives_the_same_results_at_1_and_8_threads() {
    let run = |parallel: bool, threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            let mut registry = Registry::new();
            for i in 0..40_000 {
                registry.spawn((Pos { x: i as f32 }, Vel { x: (i % 7) as f32 }));
            }
            let pos = registry.register::<Pos>();
            let mut cursor = registry.track_changes(pos);
            let mut s = Schedule::new();
            let desc = SystemDesc {
                parallel,
                ..SystemDesc::new("move", Stage::Update)
            };
            s.add(
                &mut registry,
                desc,
                |w, q: &mut QueryState<(&mut Pos, &Vel)>| {
                    q.for_each_sys(w, |(mut p, v)| {
                        if v.x > 2.0 {
                            p.x += v.x * 0.5;
                        }
                    });
                },
            )
            .unwrap();
            s.run(&mut registry);
            let mut xs = Vec::new();
            registry
                .query::<(Entity, &Pos)>()
                .for_each(&mut registry, |(e, p)| xs.push((e, p.x)));
            let logged = registry.read_changes(&mut cursor).unwrap().to_vec();
            (xs, logged)
        })
    };
    let serial = run(false, 1);
    assert_eq!(serial.1.len(), (0..40_000).filter(|i| i % 7 > 2).count());
    for (parallel, threads) in [(true, 1), (false, 8), (true, 8)] {
        assert!(run(parallel, threads) == serial, "{parallel} {threads}");
    }
}

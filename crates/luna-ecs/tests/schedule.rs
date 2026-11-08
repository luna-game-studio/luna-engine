use luna_ecs::{
    CORE, ChannelDesc, Component, EcsError, Entity, EventCursor, FIXED_ANCHOR, FixedTime,
    QueryState, Schedule, Stage, SystemDesc, Time, World, component,
};

#[derive(Default)]
struct Log(Vec<&'static str>);

fn logger(name: &'static str) -> impl FnMut(&mut World) + Send + 'static {
    move |w: &mut World| w.resource_mut::<Log>().unwrap().0.push(name)
}

fn noop(_: &mut World, _: &mut QueryState) {}

fn names(s: &Schedule) -> Vec<&str> {
    s.systems().map(|(_, d)| d.name.as_str()).collect()
}

component! { pub struct Pos { pub x: f32 } }
component! { pub struct Vel { pub x: f32 } }

#[test]
fn systems_run_by_stage_then_insertion_order_and_startup_runs_once() {
    let mut world = World::new();
    world.insert_resource(Log::default());
    let mut s = Schedule::new();
    s.add_system(Stage::Update, "update-a", logger("update-a"));
    s.add_system(Stage::First, "first", logger("first"));
    s.add_system(Stage::Update, "update-b", logger("update-b"));
    s.add_system(Stage::Startup, "startup", logger("startup"));
    s.add_system(Stage::Last, "last", logger("last"));
    s.run(&mut world);
    s.run(&mut world);
    assert_eq!(
        world.resource::<Log>().unwrap().0,
        vec![
            "startup", "first", "update-a", "update-b", "last", "first", "update-a", "update-b",
            "last"
        ]
    );
}

#[test]
fn removed_systems_stop_running() {
    let mut world = World::new();
    world.insert_resource(Log::default());
    let mut s = Schedule::new();
    let a = s.add_system(Stage::Update, "a", logger("a"));
    s.add_system(Stage::Update, "b", logger("b"));
    s.run(&mut world);
    assert!(s.remove_system(a));
    assert!(!s.remove_system(a));
    s.run(&mut world);
    assert_eq!(world.resource::<Log>().unwrap().0, vec!["a", "b", "b"]);
    assert_eq!(
        s.system_names().collect::<Vec<_>>(),
        vec![(Stage::Update, "b")]
    );
}

#[test]
fn startup_systems_added_later_run_on_the_next_run() {
    let mut world = World::new();
    world.insert_resource(Log::default());
    let mut s = Schedule::new();
    s.run(&mut world);
    s.add_system(Stage::Startup, "late-startup", logger("late-startup"));
    s.run(&mut world);
    s.run(&mut world);
    assert_eq!(world.resource::<Log>().unwrap().0, vec!["late-startup"]);
}

#[test]
fn before_and_after_order_systems_by_name_and_label() {
    let mut world = World::new();
    let mut s = Schedule::new();
    let update = |name: &str| SystemDesc::new(name, Stage::Update);
    let after_input = SystemDesc {
        after: vec!["input".into()],
        ..update("camera")
    };
    s.add(&mut world, after_input, noop).unwrap();
    let keys = SystemDesc {
        labels: vec!["input".into()],
        ..update("keys")
    };
    s.add(&mut world, keys, noop).unwrap();
    let movement = SystemDesc {
        before: vec!["camera".into()],
        after: vec!["missing.label".into()],
        ..update("movement")
    };
    s.add(&mut world, movement, noop).unwrap();
    assert_eq!(names(&s), ["keys", "movement", "camera"]);
}

#[test]
fn ties_run_in_rank_then_registration_order() {
    let mut world = World::new();
    let mut s = Schedule::new();
    let update = |name: &str| SystemDesc::new(name, Stage::Update);
    s.add_ranked(1, &mut world, update("late.a"), noop).unwrap();
    s.add_ranked(0, &mut world, update("early.a"), noop)
        .unwrap();
    s.add_ranked(1, &mut world, update("late.b"), noop).unwrap();
    s.add_ranked(0, &mut world, update("early.b"), noop)
        .unwrap();
    assert_eq!(names(&s), ["early.a", "early.b", "late.a", "late.b"]);
}

#[test]
fn a_constraint_on_another_ranks_system_name_is_ignored_but_labels_apply() {
    let mut world = World::new();
    let mut s = Schedule::new();
    let update = |name: &str| SystemDesc::new(name, Stage::Update);
    s.add_ranked(0, &mut world, update("a.private"), noop)
        .unwrap();
    let exported = SystemDesc {
        labels: vec!["a.step".into()],
        ..update("a.step_impl")
    };
    s.add_ranked(0, &mut world, exported, noop).unwrap();
    let b = SystemDesc {
        before: vec!["a.private".into(), "a.step".into()],
        ..update("b.sys")
    };
    s.add_ranked(1, &mut world, b, noop).unwrap();
    assert_eq!(names(&s), ["a.private", "b.sys", "a.step_impl"]);
}

#[test]
fn unconstrained_fixed_systems_sit_at_the_gameplay_anchor_between_its_before_and_after() {
    let mut world = World::new();
    let mut s = Schedule::new();
    let fixed = |name: &str| SystemDesc::new(name, Stage::Fixed);
    let after_anchor = SystemDesc {
        after: vec![FIXED_ANCHOR.into()],
        labels: vec!["engine.physics.step".into()],
        ..fixed("engine.physics.step")
    };
    s.add_ranked(0, &mut world, after_anchor, noop).unwrap();
    let before_anchor = SystemDesc {
        before: vec![FIXED_ANCHOR.into()],
        ..fixed("engine.timers.tick")
    };
    s.add_ranked(0, &mut world, before_anchor, noop).unwrap();
    s.add_ranked(1, &mut world, fixed("game.move"), noop)
        .unwrap();
    let on_results = SystemDesc {
        after: vec!["engine.physics.step".into()],
        ..fixed("game.react")
    };
    s.add_ranked(1, &mut world, on_results, noop).unwrap();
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
    s.add(&mut world, after_anchor, noop).unwrap();
    let before_anchor = SystemDesc {
        before: vec![FIXED_ANCHOR.into()],
        ..fixed("early")
    };
    s.add(&mut world, before_anchor, noop).unwrap();
    assert_eq!(names(&s), ["early", "late"], "the anchor orders them alone");
}

#[test]
fn an_ordering_cycle_is_an_error_naming_the_cycle_and_adds_nothing() {
    let mut world = World::new();
    let mut s = Schedule::new();
    let a = SystemDesc {
        before: vec!["b".into()],
        ..SystemDesc::new("a", Stage::Update)
    };
    s.add(&mut world, a, noop).unwrap();
    let b = SystemDesc {
        before: vec!["a".into()],
        ..SystemDesc::new("b", Stage::Update)
    };
    let err = s.add(&mut world, b, noop).unwrap_err();
    assert_eq!(err, EcsError::OrderCycle(vec!["a".into(), "b".into()]));
    assert_eq!(err.to_string(), "systems are ordered in a cycle: a → b → a");
    assert_eq!(names(&s), ["a"]);
}

fn fixed_counter(world: &mut World, s: &mut Schedule) {
    world.insert_resource(Log::default());
    s.add_system(Stage::Fixed, "fixed", logger("fixed"));
    s.add_system(Stage::Update, "update", logger("update"));
}

fn fixed_runs(world: &World) -> usize {
    let log = &world.resource::<Log>().unwrap().0;
    log.iter().filter(|n| **n == "fixed").count()
}

fn fixed_time(world: &World) -> FixedTime {
    *world
        .get::<FixedTime>(world.find_singleton(CORE).unwrap())
        .unwrap()
}

#[test]
fn fixed_group_runs_floor_acc_over_dt_capped() {
    let mut world = World::new();
    let mut s = Schedule::new();
    fixed_counter(&mut world, &mut s);
    let core = world.singleton(CORE);
    let fixed = FixedTime {
        dt: 0.25,
        max_steps_per_frame: 3,
        ..Default::default()
    };
    let time = Time {
        delta: 0.625,
        ..Default::default()
    };
    world.insert(core, (fixed, time));

    s.run(&mut world);
    let ft = fixed_time(&world);
    assert_eq!(fixed_runs(&world), 2);
    assert_eq!(
        (ft.step, ft.accumulator, ft.alpha, ft.dropped),
        (2, 0.125, 0.5, 0)
    );

    world.get_mut::<Time>(core).unwrap().delta = 2.0;
    s.run(&mut world);
    let ft = fixed_time(&world);
    assert_eq!(fixed_runs(&world), 5);
    assert_eq!((ft.step, ft.accumulator, ft.dropped), (5, 0.125, 5));

    world.get_mut::<FixedTime>(core).unwrap().paused = true;
    s.run(&mut world);
    assert_eq!(fixed_runs(&world), 5);
    assert_eq!(fixed_time(&world).step, 5);
}

#[test]
fn run_fixed_runs_only_the_fixed_stage_the_given_times_even_when_paused() {
    let mut world = World::new();
    let mut s = Schedule::new();
    fixed_counter(&mut world, &mut s);
    let core = world.singleton(CORE);
    let paused = FixedTime {
        paused: true,
        ..Default::default()
    };
    world.insert(core, (paused,));
    s.run_fixed(&mut world, 3);
    assert_eq!(world.resource::<Log>().unwrap().0, ["fixed"; 3]);
    assert_eq!(fixed_time(&world).step, 3);
}

#[test]
fn without_a_time_component_the_fixed_group_runs_once_per_run() {
    let mut world = World::new();
    let mut s = Schedule::new();
    fixed_counter(&mut world, &mut s);
    for _ in 0..3 {
        s.run(&mut world);
    }
    assert_eq!(fixed_runs(&world), 3);
    let ft = fixed_time(&world);
    assert_eq!((ft.step, ft.dt), (3, 1.0 / 60.0));
    assert_eq!(
        world.resource::<Log>().unwrap().0,
        ["fixed", "update", "fixed", "update", "fixed", "update"]
    );
}

component! { pub struct Ping { pub n: u32 } }

#[test]
fn events_carry_the_fixed_step_and_the_resimulating_flag() {
    let mut world = World::new();
    let ch = world
        .register_channel(ChannelDesc {
            record: Ping::descriptor(),
            capacity: 64,
            payload_bytes: 0,
        })
        .unwrap();
    let mut s = Schedule::new();
    let send = move |n: u32| {
        move |w: &mut World| {
            w.send_event(ch, &n.to_ne_bytes(), b"").unwrap();
        }
    };
    s.add_system(Stage::Fixed, "fixed", send(1));
    s.add_system(Stage::Update, "update", send(2));
    s.run(&mut world);
    s.run(&mut world);
    let core = world.find_singleton(CORE).unwrap();
    world.get_mut::<FixedTime>(core).unwrap().resimulating = true;
    s.run(&mut world);
    let mut cursor = EventCursor {
        channel: ch,
        next: 0,
    };
    let headers: Vec<(u64, bool)> = world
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
    let mut world = World::new();
    let e = world.spawn((Pos { x: 0.0 }, Vel { x: 1.0 }));
    let vel = world.register::<Vel>();
    let mut s = Schedule::new();
    let update = |name: &str| SystemDesc::new(name, Stage::Update);
    let reader = s
        .add(
            &mut world,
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
    s.add(&mut world, writer, move |w, _: &mut QueryState| {
        w.get_mut::<Vel>(e).unwrap().x += 1.0;
    })
    .unwrap();
    s.add_system(Stage::Update, "exclusive", move |w| {
        w.get_mut::<Vel>(e).unwrap().x += 1.0;
    });
    s.run(&mut world);
    let faults = s.take_faults();
    assert_eq!(faults.len(), 1, "{faults:?}");
    assert_eq!(faults[0].0, reader);
    assert_eq!(
        faults[0].1,
        "system `reader` wrote component `luna-ecs::Vel` without declaring it"
    );
    assert!(s.take_faults().is_empty());
}

#[test]
fn the_parallel_switch_gives_the_same_results_at_1_and_8_threads() {
    let run = |parallel: bool, threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            let mut world = World::new();
            for i in 0..40_000 {
                world.spawn((Pos { x: i as f32 }, Vel { x: (i % 7) as f32 }));
            }
            let pos = world.register::<Pos>();
            let mut cursor = world.track_changes(pos);
            let mut s = Schedule::new();
            let desc = SystemDesc {
                parallel,
                ..SystemDesc::new("move", Stage::Update)
            };
            s.add(
                &mut world,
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
            s.run(&mut world);
            let mut xs = Vec::new();
            world
                .query::<(Entity, &Pos)>()
                .for_each(&mut world, |(e, p)| xs.push((e, p.x)));
            let logged = world.read_changes(&mut cursor).unwrap().to_vec();
            (xs, logged)
        })
    };
    let serial = run(false, 1);
    assert_eq!(serial.1.len(), (0..40_000).filter(|i| i % 7 > 2).count());
    for (parallel, threads) in [(true, 1), (false, 8), (true, 8)] {
        assert!(run(parallel, threads) == serial, "{parallel} {threads}");
    }
}

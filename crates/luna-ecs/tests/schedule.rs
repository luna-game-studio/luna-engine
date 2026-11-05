use luna_ecs::{Schedule, Stage, World};

#[derive(Default)]
struct Log(Vec<&'static str>);

fn logger(name: &'static str) -> impl FnMut(&mut World) + Send + 'static {
    move |w: &mut World| w.resource_mut::<Log>().unwrap().0.push(name)
}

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

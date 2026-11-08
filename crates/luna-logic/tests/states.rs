use luna_app::App;
use luna_ecs::{ChannelDesc, Component, Entity, EventCursor, World, component};
use luna_logic::*;

component! {
    struct Knock {
        target: Entity,
    }
}

fn app() -> App {
    let mut app = App::new();
    app.add_module(LogicModule).unwrap();
    app
}

/// (entity, from, to, step) of every `StateChanged` after the cursor, with state names.
fn changes(world: &World, cursor: &mut EventCursor) -> Vec<(Entity, String, String, u64)> {
    let name = |s: u32| {
        world
            .symbol_name(luna_ecs::Symbol(s))
            .unwrap_or("-")
            .to_string()
    };
    world
        .read_events(cursor)
        .unwrap()
        .map(|ev| {
            let r = StateChanged::from_bytes(ev.record);
            (r.entity, name(r.from), name(r.to), ev.step)
        })
        .collect()
}

#[test]
fn a_state_machine_is_driven_by_its_timer_and_by_an_event_aimed_at_it() {
    let mut app = app();
    let w = &mut app.world;
    let knocks = w
        .register_channel(ChannelDesc {
            record: Knock::descriptor(),
            capacity: 16,
            payload_bytes: 0,
        })
        .unwrap();
    let open = Transition::on_timer(w, "door.closed", "door.open");
    let close = Transition::on_event(w, "door.open", "door.closed", Knock::NAME);
    let def = StateMachineDef::spawn(w, "door.closed", &[open, close]);
    let timer = Timer {
        flags: luna_logic::TIMER_STEPS,
        ..Timer::once(3.0)
    };
    let door = w.spawn((StateMachine::new(def), timer));
    let other = w.spawn((StateMachine::new(def),));
    let mut cursor = w.channel_cursor(state_channel(w));

    for _ in 0..3 {
        app.update();
    }
    let knock = |target| Knock { target };
    for k in [knock(other), knock(door)] {
        let bytes = unsafe { std::slice::from_raw_parts(&k as *const Knock as *const u8, 8) };
        app.world.send_event(knocks, bytes, &[]).unwrap();
    }
    app.update();

    let s = |n: &str| n.to_string();
    assert_eq!(
        changes(&app.world, &mut cursor),
        [
            (other, s("-"), s("door.closed"), 1),
            (door, s("-"), s("door.closed"), 1),
            (door, s("door.closed"), s("door.open"), 3),
            (door, s("door.open"), s("door.closed"), 4),
        ]
    );
    let m = app.world.get::<StateMachine>(door).unwrap();
    assert_eq!(
        (m.entered_step, m.previous),
        (4, app.world.symbol("door.open").unwrap().0)
    );
}

#[test]
fn entities_scoped_to_an_app_state_despawn_with_their_subtree_when_it_is_left() {
    let mut app = app();
    let mut cursor = app.world.channel_cursor(state_channel(&app.world));
    set_app_state(&mut app.world, "menu");
    app.update();
    let w = &mut app.world;
    let (menu, playing) = (w.intern("menu"), w.intern("playing"));
    assert_eq!(app_state(w), Some(menu));
    let button = w.spawn((StateScoped { state: menu.0 },));
    let label = w.spawn_empty();
    w.attach(label, button, None).unwrap();
    let hud = w.spawn((StateScoped { state: playing.0 },));

    set_app_state(w, "playing");
    app.update();

    let w = &app.world;
    assert_eq!(app_state(w), Some(playing));
    assert!(!w.contains(button) && !w.contains(label) && w.contains(hud));
    let logic = w.find_singleton(LOGIC).unwrap();
    let s = |n: &str| n.to_string();
    assert_eq!(
        changes(w, &mut cursor),
        [
            (logic, s("-"), s("menu"), 0),
            (logic, s("menu"), s("playing"), 1)
        ]
    );
}

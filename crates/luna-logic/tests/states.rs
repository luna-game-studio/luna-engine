use luna_app::App;
use luna_ecs::{ChannelDesc, Component, Entity, EventCursor, Registry, component};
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
fn changes(registry: &Registry, cursor: &mut EventCursor) -> Vec<(Entity, String, String, u64)> {
    let name = |s: u32| {
        registry
            .symbol_name(luna_ecs::Symbol(s))
            .unwrap_or("-")
            .to_string()
    };
    registry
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
    let w = &mut app.registry;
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
        app.registry.send_event(knocks, bytes, &[]).unwrap();
    }
    app.update();

    let s = |n: &str| n.to_string();
    assert_eq!(
        changes(&app.registry, &mut cursor),
        [
            (other, s("-"), s("door.closed"), 1),
            (door, s("-"), s("door.closed"), 1),
            (door, s("door.closed"), s("door.open"), 3),
            (door, s("door.open"), s("door.closed"), 4),
        ]
    );
    let m = app.registry.get::<StateMachine>(door).unwrap();
    assert_eq!(
        (m.entered_step, m.previous),
        (4, app.registry.symbol("door.open").unwrap().0)
    );
}

fn knock(registry: &mut Registry, knocks: luna_ecs::ChannelId, target: Entity) {
    let k = Knock { target };
    let bytes = unsafe { std::slice::from_raw_parts(&k as *const Knock as *const u8, 8) };
    registry.send_event(knocks, bytes, &[]).unwrap();
}

fn knock_channel(registry: &mut Registry) -> luna_ecs::ChannelId {
    registry
        .register_channel(ChannelDesc {
            record: Knock::descriptor(),
            capacity: 16,
            payload_bytes: 0,
        })
        .unwrap()
}

/// (from, to) of every `StateChanged` after the cursor.
fn moves(registry: &Registry, cursor: &mut EventCursor) -> Vec<(String, String)> {
    changes(registry, cursor)
        .into_iter()
        .map(|(_, from, to, _)| (from, to))
        .collect()
}

fn pair(from: &str, to: &str) -> (String, String) {
    (from.to_string(), to.to_string())
}

#[test]
fn restoring_a_snapshot_rewinds_the_events_state_machines_have_read() {
    let mut app = app();
    let w = &mut app.registry;
    let knocks = knock_channel(w);
    let open = Transition::on_event(w, "door.closed", "door.open", Knock::NAME);
    let def = StateMachineDef::spawn(w, "door.closed", &[open]);
    let door = w.spawn((StateMachine::new(def),));
    let mut cursor = w.channel_cursor(state_channel(w));
    app.update();
    knock(&mut app.registry, knocks, door);
    let saved = app.registry.snapshot(false);
    app.update();
    app.registry.restore(&saved).unwrap();
    app.update();
    app.update();

    assert_eq!(
        moves(&app.registry, &mut cursor),
        [
            pair("-", "door.closed"),
            pair("door.closed", "door.open"),
            pair("door.closed", "door.open"),
        ]
    );
}

#[test]
fn a_transition_follows_a_tag_subtree_present_or_absent_spilled_tags_included() {
    let mut app = app();
    let w = &mut app.registry;
    let burn = Transition::on_tag(w, "fine", "burning", "status.burning", true);
    let heal = Transition::on_tag(w, "burning", "fine", "status.burning", false);
    let def = StateMachineDef::spawn(w, "fine", &[burn, heal]);
    let e = w.spawn((StateMachine::new(def),));
    for i in 0..TAGS_MAX {
        let filler = w.intern(&format!("filler.n{i}"));
        add_tag(w, e, filler);
    }
    let mut cursor = w.channel_cursor(state_channel(w));
    app.update();
    let hot = app.registry.intern("status.burning.hot");
    add_tag(&mut app.registry, e, hot);
    app.update();
    app.update();
    remove_tag(&mut app.registry, e, hot);
    app.update();

    assert_eq!(
        moves(&app.registry, &mut cursor),
        [
            pair("-", "fine"),
            pair("fine", "burning"),
            pair("burning", "fine")
        ]
    );
}

component! {
    struct Health {
        hp: f32,
        armor: u8,
    }
}

#[test]
fn a_transition_compares_a_numeric_field_of_the_machine_s_entity() {
    let mut app = app();
    let w = &mut app.registry;
    w.register::<Health>();
    let low = Transition::on_field(w, "ok", "low", Health::NAME, "hp", CMP_LT, 25.0);
    let missing = Transition {
        priority: 1,
        ..Transition::on_field(w, "ok", "broken", Health::NAME, "mana", CMP_LT, 1e9)
    };
    let mended = Transition::on_field(w, "low", "ok", Health::NAME, "armor", CMP_GE, 3.0);
    let def = StateMachineDef::spawn(w, "ok", &[low, missing, mended]);
    let hurt = w.spawn((
        StateMachine::new(def),
        Health {
            hp: 100.0,
            armor: 0,
        },
    ));
    let bare = w.spawn((StateMachine::new(def),));
    let mut cursor = w.channel_cursor(state_channel(w));
    app.update();
    app.registry.get_mut::<Health>(hurt).unwrap().hp = 20.0;
    app.update();
    app.update();
    app.registry.get_mut::<Health>(hurt).unwrap().armor = 3;
    app.update();

    let all = changes(&app.registry, &mut cursor);
    let of = |who: Entity| -> Vec<_> {
        (all.iter())
            .filter(|c| c.0 == who)
            .map(|(_, from, to, _)| (from.clone(), to.clone()))
            .collect()
    };
    assert_eq!(
        of(hurt),
        [pair("-", "ok"), pair("ok", "low"), pair("low", "ok")]
    );
    assert_eq!(of(bare), [pair("-", "ok")], "no component, no compare");
}

#[test]
fn edits_to_a_definition_apply_from_the_next_evaluation() {
    let mut app = app();
    let w = &mut app.registry;
    let def = StateMachineDef::spawn(w, "a", &[]);
    let every_step = Timer {
        flags: TIMER_STEPS | TIMER_REPEAT,
        ..Timer::repeating(1.0)
    };
    w.spawn((StateMachine::new(def), every_step));
    let mut cursor = w.channel_cursor(state_channel(w));
    app.update();
    app.update();

    let w = &mut app.registry;
    let a_to_b = Transition::on_timer(w, "a", "b");
    let child = w.spawn((a_to_b,));
    w.attach(child, def, None).unwrap();
    app.update();
    let w = &mut app.registry;
    let b_to_c = Transition::on_timer(w, "b", "c");
    let second = w.spawn((b_to_c,));
    w.attach(second, def, None).unwrap();
    app.update();
    let w = &mut app.registry;
    let c = w.intern("c").0;
    w.get_mut::<Transition>(child).unwrap().from = c;
    app.update();
    app.registry.despawn(child);
    app.update();
    app.update();

    assert_eq!(
        moves(&app.registry, &mut cursor),
        [
            pair("-", "a"),
            pair("a", "b"),
            pair("b", "c"),
            pair("c", "b"),
            pair("b", "c"),
        ]
    );
}

#[test]
fn a_transition_may_name_a_channel_registered_after_its_definition() {
    let mut app = app();
    let w = &mut app.registry;
    let open = Transition::on_event(w, "closed", "open", Knock::NAME);
    let def = StateMachineDef::spawn(w, "closed", &[open]);
    let door = w.spawn((StateMachine::new(def),));
    let mut cursor = w.channel_cursor(state_channel(w));
    app.update();
    let knocks = knock_channel(&mut app.registry);
    app.update();
    knock(&mut app.registry, knocks, door);
    app.update();

    assert_eq!(
        moves(&app.registry, &mut cursor),
        [pair("-", "closed"), pair("closed", "open")]
    );
}

#[test]
fn entities_scoped_to_an_app_state_despawn_with_their_subtree_when_it_is_left() {
    let mut app = app();
    let mut cursor = app.registry.channel_cursor(state_channel(&app.registry));
    set_app_state(&mut app.registry, "menu");
    app.update();
    let w = &mut app.registry;
    let (menu, playing) = (w.intern("menu"), w.intern("playing"));
    assert_eq!(app_state(w), Some(menu));
    let button = w.spawn((StateScoped { state: menu.0 },));
    let label = w.spawn_empty();
    w.attach(label, button, None).unwrap();
    let hud = w.spawn((StateScoped { state: playing.0 },));

    set_app_state(w, "playing");
    app.update();

    let w = &app.registry;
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

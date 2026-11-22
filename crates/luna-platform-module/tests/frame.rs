use std::time::Duration;

use luna_app::App;
use luna_ecs::{Component, Entity, FIXED_ANCHOR, FixedTime, QueryState, Stage, SystemDesc};
use luna_platform::{
    GamepadButton, InputEvent, Instant, KeyCode, KeyInput, MouseButton, Time, parse_key,
};
use luna_platform_module::{
    Action, ActionSet, GamepadState, INPUT_KEY, INPUT_PRESSED, INPUT_TEXT, KeyboardState, PLATFORM,
    PlatformFrame, PlatformModule, PointerState, StepInput, action, key_held, press_action,
    release_action,
};

fn app() -> App {
    let mut app = App::new();
    app.add_module(PlatformModule).unwrap();
    app
}

fn ticked(ms: u64) -> Time {
    let start = Instant::now();
    let mut time = Time::new(start);
    time.tick(start + Duration::from_millis(ms));
    time
}

fn key(code: KeyCode, name: &str, pressed: bool) -> InputEvent {
    InputEvent::Key(KeyInput {
        code: Some(code),
        key: parse_key(name).unwrap(),
        text: None,
        pressed,
        repeat: false,
        modifiers: Default::default(),
    })
}

/// Hands one frame of `ms` milliseconds with `events` and runs it.
fn frame(app: &mut App, events: Vec<InputEvent>, ms: u64) {
    luna_platform_module::hand(
        &app.registry,
        PlatformFrame {
            events,
            time: ticked(ms),
        },
    );
    app.update();
}

fn single<T: luna_ecs::Component>(app: &App) -> T {
    let platform = app.registry.find_singleton(PLATFORM).unwrap();
    *app.registry.get::<T>(platform).unwrap()
}

#[test]
fn a_handed_frame_publishes_held_keys_and_writes_the_frame_clock() {
    let mut app = app();
    frame(&mut app, vec![key(KeyCode::KeyW, "w", true)], 20);
    assert!(key_held(&app.registry, KeyCode::KeyW));
    assert!(!key_held(&app.registry, KeyCode::KeyS));
    assert_eq!(single::<KeyboardState>(&app).count, 1);
    let core = app.registry.find_singleton(luna_app::CORE).unwrap();
    let clock = *app.registry.get::<luna_ecs::Time>(core).unwrap();
    assert_eq!((clock.delta, clock.frame), (0.02, 1));
}

#[test]
fn the_frame_clock_drives_the_fixed_steps() {
    let mut app = app();
    app.with_module("luna.platform", |ctx| {
        ctx.add_system(Stage::Fixed, "luna.platform.test_fixed", |_| {});
    })
    .unwrap();
    frame(&mut app, vec![], 50);
    let core = app.registry.find_singleton(luna_app::CORE).unwrap();
    let fixed = app.registry.get::<FixedTime>(core).unwrap();
    assert_eq!(fixed.step, 3, "50 ms holds three 1/60 s steps");
}

#[test]
fn held_keys_stay_held_in_frames_without_events() {
    let mut app = app();
    frame(&mut app, vec![key(KeyCode::KeyW, "w", true)], 16);
    frame(&mut app, vec![], 16);
    assert!(key_held(&app.registry, KeyCode::KeyW));
    frame(&mut app, vec![key(KeyCode::KeyW, "w", false)], 16);
    assert!(!key_held(&app.registry, KeyCode::KeyW));
}

#[test]
fn the_pointer_singleton_has_position_movement_buttons_and_wheel() {
    let mut app = app();
    frame(
        &mut app,
        vec![
            InputEvent::PointerMoved { x: 10.0, y: 20.0 },
            InputEvent::MouseButton {
                button: MouseButton::Right,
                pressed: true,
            },
        ],
        16,
    );
    let p = single::<PointerState>(&app);
    assert_eq!((p.x, p.y, p.dx, p.dy, p.inside), (10.0, 20.0, 0.0, 0.0, 1));
    assert_eq!(p.buttons, 2, "the right button is bit 1");
    frame(
        &mut app,
        vec![
            InputEvent::PointerMoved { x: 14.0, y: 17.0 },
            InputEvent::Wheel { x: 0.0, y: 2.0 },
        ],
        16,
    );
    let p = single::<PointerState>(&app);
    assert_eq!((p.dx, p.dy, p.wheel_y, p.buttons), (4.0, -3.0, 2.0, 2));
    frame(&mut app, vec![], 16);
    let p = single::<PointerState>(&app);
    assert_eq!((p.dx, p.dy, p.wheel_y), (0.0, 0.0, 0.0), "a still frame");
    frame(&mut app, vec![InputEvent::PointerLeft], 16);
    assert_eq!(single::<PointerState>(&app).inside, 0);
}

#[test]
fn the_gamepad_singleton_has_buttons_and_axes_per_pad() {
    let mut app = app();
    frame(
        &mut app,
        vec![
            InputEvent::GamepadButton {
                gamepad: 1,
                button: GamepadButton::East,
                pressed: true,
            },
            InputEvent::GamepadAxis {
                gamepad: 1,
                axis: luna_platform::GamepadAxis::LeftY,
                value: -0.5,
            },
        ],
        16,
    );
    let g = single::<GamepadState>(&app);
    assert_eq!(g.connected, 0b10);
    assert_eq!(g.buttons[1], 1 << GamepadButton::East as u32);
    assert_eq!(g.axes[6 + 1], -0.5, "pad 1's left_y");
}

#[test]
fn handed_events_land_in_the_input_event_channel_with_text_payloads() {
    let mut app = app();
    let typed = InputEvent::Key(KeyInput {
        text: Some("q".into()),
        ..match key(KeyCode::KeyQ, "q", true) {
            InputEvent::Key(k) => k,
            _ => unreachable!(),
        }
    });
    let channel = app
        .registry
        .channel_id(luna_platform_module::InputEvent::NAME)
        .unwrap();
    let mut cursor = app.registry.channel_cursor(channel);
    let text = InputEvent::Text { text: "q".into() };
    frame(&mut app, vec![typed, text], 16);
    let got: Vec<_> = app
        .registry
        .read_events(&mut cursor)
        .unwrap()
        .map(|e| {
            let r = luna_platform_module::InputEvent::from_bytes(e.record);
            (r, String::from_utf8(e.payload.to_vec()).unwrap())
        })
        .collect();
    assert_eq!(got.len(), 2, "the key and the text it typed");
    let (k, text) = &got[0];
    assert_eq!(k.kind, INPUT_KEY);
    assert_eq!(
        app.registry.symbol_name(luna_ecs::Symbol(k.code)),
        Some("KeyQ")
    );
    assert_eq!(app.registry.symbol_name(luna_ecs::Symbol(k.key)), Some("q"));
    assert_ne!(k.flags & INPUT_PRESSED, 0);
    assert_eq!(text, "q");
    assert_eq!((got[1].0.kind, got[1].1.as_str()), (INPUT_TEXT, "q"));
}

fn state(app: &mut App, name: &str) -> Action {
    let e = action(&mut app.registry, name).unwrap();
    *app.registry.get::<Action>(e).unwrap()
}

#[test]
fn the_ui_and_gameplay_action_sets_are_entities_with_their_actions_as_children() {
    let mut app = app();
    let mut sets = Vec::new();
    app.registry
        .query::<(Entity, &ActionSet)>()
        .for_each(&mut app.registry, |(e, s)| sets.push((e, *s)));
    let names: Vec<_> = sets
        .iter()
        .map(|(_, s)| app.registry.symbol_name(luna_ecs::Symbol(s.name)).unwrap())
        .collect();
    assert_eq!(names, ["ui", "gameplay"]);
    let jump = action(&mut app.registry, "jump").unwrap();
    assert_eq!(app.registry.parent(jump), Some(sets[1].0));
    let accept = action(&mut app.registry, "ui_accept").unwrap();
    assert_eq!(app.registry.parent(accept), Some(sets[0].0));
    let blob = app
        .registry
        .blob_id(luna_platform_module::BINDINGS)
        .unwrap();
    assert_eq!(
        app.registry.blob(jump, blob).unwrap(),
        b"code:Space\npad:south"
    );
}

#[test]
fn actions_count_presses_and_releases_and_follow_their_bindings_blob() {
    let mut app = app();
    frame(&mut app, vec![key(KeyCode::Space, "Space", true)], 16);
    let jump = state(&mut app, "jump");
    assert_eq!((jump.pressed, jump.just_pressed, jump.presses), (1, 1, 1));
    frame(&mut app, vec![key(KeyCode::Space, "Space", false)], 16);
    let jump = state(&mut app, "jump");
    assert_eq!((jump.pressed, jump.just_released, jump.releases), (0, 1, 1));

    let e = action(&mut app.registry, "jump").unwrap();
    let blob = app
        .registry
        .blob_id(luna_platform_module::BINDINGS)
        .unwrap();
    app.registry.set_blob(e, blob, &b"code:KeyJ"[..]);
    frame(&mut app, vec![key(KeyCode::Space, "Space", true)], 16);
    assert_eq!(
        state(&mut app, "jump").pressed,
        0,
        "Space is no longer bound"
    );
    frame(&mut app, vec![key(KeyCode::KeyJ, "j", true)], 16);
    assert_eq!(state(&mut app, "jump").presses, 2);
}

#[test]
fn a_disabled_action_set_presses_none_of_its_actions() {
    let mut app = app();
    let mut gameplay = None;
    app.registry
        .query::<(Entity, &ActionSet)>()
        .for_each(&mut app.registry, |(e, s)| gameplay = Some((e, *s)));
    let (e, set) = gameplay.unwrap();
    app.registry.insert(e, (ActionSet { enabled: 0, ..set },));
    frame(&mut app, vec![key(KeyCode::Space, "Space", true)], 16);
    assert_eq!(state(&mut app, "jump").pressed, 0);
    assert_eq!(
        state(&mut app, "ui_accept").pressed,
        1,
        "the ui set still runs"
    );
}

#[test]
fn code_holds_an_action_pressed_across_frames_until_it_releases_it() {
    let mut app = app();
    let jump = action(&mut app.registry, "jump").unwrap();
    let owner = app.registry.spawn_empty();
    press_action(&mut app.registry, jump, 0.4, Some(owner));
    let a = state(&mut app, "jump");
    assert_eq!((a.pressed, a.just_pressed, a.presses), (1, 1, 1), "at once");
    assert_eq!(a.strength, 0.4);
    frame(&mut app, vec![], 16);
    let a = state(&mut app, "jump");
    assert_eq!(
        (a.pressed, a.just_pressed, a.presses),
        (1, 0, 1),
        "still held"
    );
    assert_eq!(a.strength, 0.4);
    frame(&mut app, vec![key(KeyCode::Space, "Space", true)], 16);
    assert_eq!(
        state(&mut app, "jump").strength,
        1.0,
        "the strongest input wins"
    );
    frame(&mut app, vec![key(KeyCode::Space, "Space", false)], 16);
    assert_eq!(state(&mut app, "jump").presses, 1, "one press throughout");

    release_action(&mut app.registry, jump, Some(owner));
    let a = state(&mut app, "jump");
    assert_eq!(
        (a.pressed, a.just_released, a.releases),
        (0, 1, 1),
        "at once"
    );
    frame(&mut app, vec![], 16);
    let a = state(&mut app, "jump");
    assert_eq!((a.pressed, a.just_released, a.releases), (0, 0, 1));
}

#[test]
fn a_hold_ends_with_its_owner_and_only_its_owner_releases_it() {
    let mut app = app();
    let jump = action(&mut app.registry, "jump").unwrap();
    let (a, b) = (app.registry.spawn_empty(), app.registry.spawn_empty());
    press_action(&mut app.registry, jump, 1.0, Some(a));
    release_action(&mut app.registry, jump, Some(b));
    frame(&mut app, vec![], 16);
    assert_eq!(state(&mut app, "jump").pressed, 1, "b holds nothing");
    app.registry.despawn(a);
    frame(&mut app, vec![], 16);
    let s = state(&mut app, "jump");
    assert_eq!((s.pressed, s.just_released), (0, 1));
}

/// The `StepInput` of `jump` seen by a gameplay system in each fixed step.
fn record_jump_steps(app: &mut App) -> std::sync::Arc<std::sync::Mutex<Vec<StepInput>>> {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    let jump = app.registry.intern("jump");
    app.with_module("luna.platform", move |ctx| {
        let desc = SystemDesc {
            after: vec![FIXED_ANCHOR.into()],
            ..SystemDesc::new("luna.platform.test_gameplay", Stage::Fixed)
        };
        ctx.system(desc, move |w, q: &mut QueryState<(&Action, &StepInput)>| {
            q.for_each_sys(w, |(a, s)| {
                if a.name == jump.0 {
                    log.lock().unwrap().push(*s);
                }
            });
        })
        .unwrap();
    })
    .unwrap();
    seen
}

#[test]
fn a_tap_is_one_press_in_the_first_of_two_fixed_steps_in_its_frame() {
    let mut app = app();
    let seen = record_jump_steps(&mut app);
    let tap = vec![
        key(KeyCode::Space, "Space", true),
        key(KeyCode::Space, "Space", false),
    ];
    frame(&mut app, tap, 34);
    let steps: Vec<_> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|s| (s.presses, s.releases))
        .collect();
    assert_eq!(steps, [(1, 1), (0, 0)]);
}

#[test]
fn a_press_in_a_frame_without_a_fixed_step_reaches_the_next_step() {
    let mut app = app();
    let seen = record_jump_steps(&mut app);
    frame(&mut app, vec![key(KeyCode::Space, "Space", true)], 5);
    assert!(seen.lock().unwrap().is_empty(), "5 ms holds no step");
    frame(&mut app, vec![], 16);
    let steps = seen.lock().unwrap().clone();
    assert_eq!(steps.len(), 1);
    assert_eq!((steps[0].presses, steps[0].pressed), (1, 1));
}

#[test]
fn a_disabled_platform_module_publishes_no_input() {
    let mut app = app();
    app.disable_module("luna.platform").unwrap();
    frame(&mut app, vec![key(KeyCode::KeyW, "w", true)], 16);
    let platform = app.registry.find_singleton(PLATFORM).unwrap();
    assert!(app.registry.get::<KeyboardState>(platform).is_none());
    let core = app.registry.find_singleton(luna_app::CORE).unwrap();
    assert!(app.registry.get::<luna_ecs::Time>(core).is_none());
}

#[test]
fn accessibility_actions_arrive_as_records_naming_the_node_and_action() {
    use luna_platform::A11yData;
    use luna_platform_module::INPUT_ACCESSIBILITY;
    let mut app = app();
    let channel = app
        .registry
        .channel_id(luna_platform_module::InputEvent::NAME)
        .unwrap();
    let mut cursor = app.registry.channel_cursor(channel);
    let set = InputEvent::Accessibility {
        node: 42,
        action: "set_value".into(),
        data: A11yData::Value {
            value: "7.5".into(),
        },
    };
    let select = InputEvent::Accessibility {
        node: 43,
        action: "set_text_selection".into(),
        data: A11yData::Selection {
            anchor: 1,
            focus: 4,
        },
    };
    frame(&mut app, vec![set, select], 16);
    let got: Vec<_> = app
        .registry
        .read_events(&mut cursor)
        .unwrap()
        .map(|e| {
            let r = luna_platform_module::InputEvent::from_bytes(e.record);
            (r, String::from_utf8(e.payload.to_vec()).unwrap())
        })
        .collect();
    let name = |s: u32| app.registry.symbol_name(luna_ecs::Symbol(s)).unwrap_or("");
    let (r, payload) = &got[0];
    assert_eq!(
        (r.kind, r.id, name(r.code)),
        (INPUT_ACCESSIBILITY, 42, "set_value")
    );
    assert_eq!((name(r.key), payload.as_str()), ("value", "7.5"));
    let (r, _) = &got[1];
    assert_eq!((name(r.key), r.x, r.y), ("selection", 1.0, 4.0));
}

#[test]
fn the_screen_reader_state_follows_the_services() {
    use luna_platform_module::ScreenReader;
    let mut app = app();
    let services = luna_platform_module::services(&app.registry).unwrap();
    frame(&mut app, vec![], 16);
    let reader = |app: &App| single::<ScreenReader>(app);
    assert_eq!((reader(&app).active, reader(&app).requests), (0, 0));
    services.activate_a11y();
    frame(&mut app, vec![], 16);
    assert_eq!((reader(&app).active, reader(&app).requests), (1, 1));
    services.deactivate_a11y();
    frame(&mut app, vec![], 16);
    assert_eq!(reader(&app).active, 0);
}

#[test]
fn relative_motion_keeps_its_delta_and_leaves_the_cursor_at_its_absolute_position() {
    use luna_platform_module::{INPUT_POINTER_MOTION, InputEvent as Record};

    let mut app = app();
    let channel = app.registry.channel_id(Record::NAME).unwrap();
    let mut cursor = app.registry.channel_cursor(channel);
    frame(
        &mut app,
        vec![
            InputEvent::PointerMoved { x: 48.0, y: 64.0 },
            InputEvent::PointerMotion {
                dx: 800.0,
                dy: -21.0,
            },
        ],
        17,
    );

    let pointer = single::<PointerState>(&app);
    assert_eq!((pointer.x, pointer.y), (48.0, 64.0));
    let motion = app
        .registry
        .read_events(&mut cursor)
        .unwrap()
        .map(|e| Record::from_bytes(e.record))
        .find(|e| e.kind == INPUT_POINTER_MOTION)
        .unwrap();
    assert_eq!((motion.dx, motion.dy), (800.0, -21.0));
}

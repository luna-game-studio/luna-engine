//! Native windows: input records name the OS window they came from, `NativeWindow` entities
//! become OS window requests, and the platform answers with each open window's `Window`.

use std::sync::Arc;

use luna_app::App;
use luna_ecs::{Component, Entity};
use luna_platform::{InputEvent, Instant, MouseButton, Services, Time};
use luna_platform_module::{
    INPUT_CAUSE_AGENT, INPUT_CLOSE_REQUESTED, INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED,
    INPUT_WINDOW, NATIVE_BORDERLESS, NATIVE_POPUP, NativeWindow, NativeWindows, PLATFORM,
    PlatformFrame, PlatformHost, PlatformModule, ScreenReader, Window,
};
use serde_json::json;

fn app() -> App {
    let mut app = App::new();
    app.add_module(PlatformModule).unwrap();
    app
}

fn frame(app: &mut App, events: Vec<InputEvent>) {
    let mut time = Time::new(Instant::now());
    time.tick(Instant::now());
    luna_platform_module::hand(&app.registry, PlatformFrame { events, time });
    app.update();
}

/// The kinds, ids and causes of the input records sent since `cursor`.
fn records(app: &mut App, cursor: &mut luna_ecs::EventCursor) -> Vec<(u32, u64, u32)> {
    app.registry
        .read_events(cursor)
        .unwrap()
        .map(|e| {
            let r = luna_platform_module::InputEvent::from_bytes(e.record);
            (r.kind, r.id, r.cause)
        })
        .collect()
}

fn input_cursor(app: &mut App) -> luna_ecs::EventCursor {
    let channel = app
        .registry
        .channel_id(luna_platform_module::InputEvent::NAME)
        .unwrap();
    app.registry.channel_cursor(channel)
}

#[test]
fn input_from_a_native_window_follows_a_record_naming_it() {
    let mut app = app();
    let mut cursor = input_cursor(&mut app);
    let press = InputEvent::MouseButton {
        button: MouseButton::Left,
        pressed: true,
    };
    let events = vec![
        InputEvent::Window { window: 7 },
        InputEvent::PointerMoved { x: 3.0, y: 4.0 },
        press,
        InputEvent::CloseRequested,
    ];
    frame(&mut app, events);
    assert_eq!(
        records(&mut app, &mut cursor),
        vec![
            (INPUT_WINDOW, 7, 0),
            (INPUT_POINTER_MOVED, 0, 0),
            (INPUT_MOUSE_BUTTON, 0, 0),
            (INPUT_CLOSE_REQUESTED, 0, 0),
        ]
    );
}

#[test]
fn simulated_input_starts_in_the_main_window() {
    let mut app = app();
    let mut cursor = input_cursor(&mut app);
    let args = json!({ "events": [{ "type": "pointer_moved", "x": 1.0, "y": 1.0 }] });
    app.invoke("platform.input.simulate", args).unwrap();
    let from_native = vec![
        InputEvent::Window { window: 7 },
        InputEvent::PointerMoved { x: 3.0, y: 4.0 },
    ];
    frame(&mut app, from_native);
    let got = records(&mut app, &mut cursor);
    assert_eq!(
        got[2..],
        [
            (INPUT_WINDOW, 0, INPUT_CAUSE_AGENT),
            (INPUT_POINTER_MOVED, 0, INPUT_CAUSE_AGENT)
        ]
    );
}

/// An App whose in-memory services open native windows at a scale factor of 2, and the host
/// that holds them (the App sees them while it lives).
fn with_windows() -> (App, Arc<PlatformHost>) {
    let app = app();
    let services = Services::default();
    services.emulate_native_windows(2.0);
    let host = PlatformHost::new(None, services);
    luna_platform_module::attach(&app.registry, &host);
    (app, host)
}

fn services(app: &App) -> Services {
    luna_platform_module::services(&app.registry).unwrap()
}

#[test]
fn a_native_window_entity_opens_an_os_window_that_answers_with_its_size() {
    let (mut app, _host) = with_windows();
    frame(&mut app, vec![]);
    let platform = app.registry.find_singleton(PLATFORM).unwrap();
    assert!(app.registry.get::<NativeWindows>(platform).is_some());
    let e: Entity = app.registry.spawn((NativeWindow {
        present: None,
        position: [10.0, 20.0],
        size: [100.0, 50.0],
        flags: NATIVE_BORDERLESS | NATIVE_POPUP,
    },));
    frame(&mut app, vec![]);
    let asked = services(&app).native_window_requests();
    let r = asked[&e.to_bits()];
    assert_eq!((r.position, r.size), ([10.0, 20.0], [100.0, 50.0]));
    assert_eq!(r.flags, NATIVE_BORDERLESS | NATIVE_POPUP);
    frame(&mut app, vec![]);
    let w = *app.registry.get::<Window>(e).unwrap();
    assert_eq!((w.width, w.height, w.scale), (100.0, 50.0, 2.0));

    app.registry.remove::<NativeWindow>(e);
    frame(&mut app, vec![]);
    assert!(services(&app).native_window_requests().is_empty());
    frame(&mut app, vec![]);
    assert!(app.registry.get::<Window>(e).is_none(), "closed");
}

#[test]
fn without_native_windows_the_platform_says_so() {
    let mut app = app();
    frame(&mut app, vec![]);
    let platform = app.registry.find_singleton(PLATFORM).unwrap();
    assert!(app.registry.get::<NativeWindows>(platform).is_none());
}

#[test]
fn a_native_windows_screen_reader_shows_on_its_entity() {
    let (mut app, _host) = with_windows();
    let e: Entity = app.registry.spawn((NativeWindow {
        present: None,
        position: [0.0; 2],
        size: [100.0, 50.0],
        flags: 0,
    },));
    frame(&mut app, vec![]);
    assert!(
        app.registry.get::<ScreenReader>(e).is_none(),
        "no reader yet"
    );
    services(&app).activate_a11y_in(e.to_bits());
    frame(&mut app, vec![]);
    let r = *app.registry.get::<ScreenReader>(e).unwrap();
    assert_eq!((r.active, r.requests), (1, 1));
    let platform = app.registry.find_singleton(PLATFORM).unwrap();
    let main = *app.registry.get::<ScreenReader>(platform).unwrap();
    assert_eq!(main.active, 0, "the main window's reader is apart");

    services(&app).deactivate_a11y_in(e.to_bits());
    frame(&mut app, vec![]);
    assert_eq!(app.registry.get::<ScreenReader>(e).unwrap().active, 0);
    services(&app).activate_a11y_in(e.to_bits());
    app.registry.remove::<NativeWindow>(e);
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    assert!(
        app.registry.get::<ScreenReader>(e).is_none(),
        "a closed window has no reader"
    );
}

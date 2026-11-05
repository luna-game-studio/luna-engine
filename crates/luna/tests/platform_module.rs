use luna::{App, AppExit, Input, KeyCode, PlatformModule, Time, step};
use luna_app::testing::check_capabilities;
use luna_platform::Instant;
use serde_json::json;

fn app() -> App {
    let mut app = App::new();
    app.add_module(PlatformModule).unwrap();
    app
}

#[test]
fn platform_capabilities_pass_the_capability_check() {
    check_capabilities(app, "luna.platform").unwrap();
}

#[test]
fn info_reports_frame_timing_and_no_window_when_headless() {
    let mut app = app();
    let start = Instant::now();
    let mut time = Time::new(start);
    time.tick(start + std::time::Duration::from_millis(20));
    step(&mut app, &Input::default(), &time);
    let info = app.invoke("platform.info", json!({})).unwrap();
    assert_eq!(info["frame"], json!(1));
    assert!((info["delta_ms"].as_f64().unwrap() - 20.0).abs() < 1e-3);
    assert_eq!(info["window"], json!(null));
}

#[test]
fn input_lists_held_keys() {
    let mut app = app();
    let mut input = Input::default();
    input.keys.press(KeyCode::KeyW);
    input.cursor = Some((10.0, 20.0));
    step(&mut app, &input, &Time::new(Instant::now()));
    let state = app.invoke("platform.input", json!({})).unwrap();
    assert_eq!(state["keys"], json!(["KeyW"]));
    assert_eq!(state["cursor"], json!([10.0, 20.0]));
}

#[test]
fn exit_capability_stops_the_loop() {
    let mut app = app();
    app.invoke("platform.exit", json!({})).unwrap();
    assert!(app.world.resource::<AppExit>().is_some());
    assert!(!step(
        &mut app,
        &Input::default(),
        &Time::new(Instant::now())
    ));
}

#[test]
fn set_title_renames_the_window_and_info_reports_it() {
    let mut app = app();
    assert_eq!(
        app.invoke("platform.info", json!({})).unwrap()["title"],
        "luna"
    );
    let set = app
        .invoke(
            "platform.set_title",
            json!({ "title": "luna demo: 58 bodies" }),
        )
        .unwrap();
    assert_eq!(set["title"], "luna demo: 58 bodies");
    let info = app.invoke("platform.info", json!({})).unwrap();
    assert_eq!(info["title"], "luna demo: 58 bodies");
    assert!(app.invoke("platform.set_title", json!({})).is_err());
    assert!(
        app.invoke("platform.set_title", json!({ "title": 3 }))
            .is_err()
    );
}

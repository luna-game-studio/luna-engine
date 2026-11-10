//! Virtual joystick scenarios: touch input, dead and clamp zones, the three modes, the
//! signal sequences and the actions it holds in `luna.platform`.

use luna_app::App;
use luna_ecs::Entity;
use luna_platform::TouchPhase::{self, Ended, Moved, Started};
use luna_platform_module::Action;
use luna_renderer::{Backend, PrimKind, RendererConfig, RendererModule, Target, UiDrawData};
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// A 200 × 200 joystick at the screen's origin, laid out.
fn joystick(setup: impl FnOnce(&mut UiJoystick)) -> (UiTestApp, Entity) {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let j = ui.spawn("virtual_joystick", root);
    set_size(ui.registry(), j, [200.0, 200.0], false).unwrap();
    setup(ui.get_mut::<UiJoystick>(j));
    ui.step();
    (ui, j)
}

fn touch(ui: &mut UiTestApp, phase: TouchPhase, at: [f32; 2]) {
    ui.touch(1, phase, at);
}

/// The joystick events since the last call: kind and `f0`, `f1`.
fn signals(ui: &mut UiTestApp) -> Vec<(String, [f64; 2])> {
    const KINDS: [&str; 5] = ["pressed", "released", "tapped", "flicked", "flick_canceled"];
    let evs = ui.events();
    evs.into_iter()
        .map(|(ev, _)| (ui.kind_name(ev.kind), [ev.f[0], ev.f[1]]))
        .filter(|(k, _)| KINDS.contains(&k.as_str()))
        .collect()
}

fn named(list: &[(&str, [f64; 2])]) -> Vec<(String, [f64; 2])> {
    list.iter().map(|(k, f)| (k.to_string(), *f)).collect()
}

/// `(pressed, strength)` of action `name`.
fn action(ui: &mut UiTestApp, name: &str) -> (u32, f32) {
    let e = luna_platform_module::action(ui.registry(), name).unwrap();
    let a = ui.get::<Action>(e);
    (a.pressed, a.strength)
}

fn near(got: [f32; 2], want: [f32; 2]) {
    let close = (got[0] - want[0]).abs() < 1e-5 && (got[1] - want[1]).abs() < 1e-5;
    assert!(close, "{got:?} is not {want:?}");
}

#[test]
fn dragging_the_stick_presses_the_actions_of_its_direction_with_analog_strength() {
    let (mut ui, j) = joystick(|_| {});
    touch(&mut ui, Started, [100.0, 100.0]);
    touch(&mut ui, Moved, [125.0, 80.0]);
    near(ui.get::<UiJoystickState>(j).input, [0.5, -0.4]);
    let (right, up) = (action(&mut ui, "ui_right"), action(&mut ui, "ui_up"));
    assert_eq!((right.0, up.0), (1, 1));
    near([right.1, up.1], [0.5, 0.4]);
    assert_eq!(action(&mut ui, "ui_left").0, 0);
    assert_eq!(action(&mut ui, "ui_down").0, 0);
}

#[test]
fn a_touch_without_moving_is_a_tap() {
    let (mut ui, _) = joystick(|_| {});
    touch(&mut ui, Started, [100.0, 100.0]);
    touch(&mut ui, Ended, [100.0, 100.0]);
    let want = [
        ("pressed", [0.0; 2]),
        ("released", [0.0; 2]),
        ("tapped", [0.0; 2]),
    ];
    assert_eq!(signals(&mut ui), named(&want));
}

#[test]
fn releasing_a_pushed_stick_is_a_flick_and_releases_its_actions() {
    let (mut ui, j) = joystick(|_| {});
    touch(&mut ui, Started, [100.0, 100.0]);
    touch(&mut ui, Moved, [100.0, 200.0]);
    touch(&mut ui, Ended, [100.0, 200.0]);
    let want = [
        ("pressed", [0.0; 2]),
        ("released", [0.0, 1.0]),
        ("flicked", [0.0, 1.0]),
    ];
    assert_eq!(signals(&mut ui), named(&want));
    let s = ui.get::<UiJoystickState>(j);
    assert!(!s.pressed);
    assert_eq!((s.base, s.tip, s.input), ([100.0; 2], [100.0; 2], [0.0; 2]));
    assert_eq!(action(&mut ui, "ui_down"), (0, 0.0));
}

#[test]
fn going_back_into_the_dead_zone_cancels_the_flick_once() {
    let (mut ui, _) = joystick(|j| j.deadzone_ratio = 0.2);
    touch(&mut ui, Started, [100.0, 100.0]);
    touch(&mut ui, Moved, [140.0, 100.0]);
    touch(&mut ui, Moved, [105.0, 100.0]);
    touch(&mut ui, Moved, [102.0, 100.0]);
    assert_eq!(
        action(&mut ui, "ui_right").0,
        0,
        "no input in the dead zone"
    );
    touch(&mut ui, Ended, [102.0, 100.0]);
    let want = [
        ("pressed", [0.0; 2]),
        ("flick_canceled", [0.0; 2]),
        ("released", [0.0; 2]),
    ];
    assert_eq!(signals(&mut ui), named(&want), "neither tapped nor flicked");
}

#[test]
fn input_is_scaled_past_the_dead_zone_and_the_tip_stays_in_the_clamp_zone() {
    let (mut ui, j) = joystick(|j| {
        j.deadzone_ratio = 0.2;
        j.clampzone_ratio = 0.8;
    });
    // Clamp radius 40, dead radius 8.
    touch(&mut ui, Started, [100.0, 100.0]);
    touch(&mut ui, Moved, [96.0, 100.0]);
    let s = ui.get::<UiJoystickState>(j);
    assert_eq!((s.input, s.has_input), ([0.0; 2], false));
    near(s.raw, [-0.1, 0.0]);
    touch(&mut ui, Moved, [76.0, 100.0]);
    near(ui.get::<UiJoystickState>(j).input, [-0.5, 0.0]);
    near([action(&mut ui, "ui_left").1, 0.0], [0.5, 0.0]);
    touch(&mut ui, Moved, [100.0, 0.0]);
    let s = ui.get::<UiJoystickState>(j);
    assert_eq!(
        (s.tip, s.input, s.raw),
        ([100.0, 60.0], [0.0, -1.0], [0.0, -1.0])
    );
    assert_eq!(
        action(&mut ui, "ui_left").0,
        0,
        "the other axis' action is released"
    );
    assert_eq!(action(&mut ui, "ui_up"), (1, 1.0));
}

#[test]
fn a_fixed_joystick_takes_touches_on_its_base_only_and_a_dynamic_one_anywhere() {
    let (mut ui, j) = joystick(|_| {});
    touch(&mut ui, Started, [20.0, 30.0]);
    assert!(signals(&mut ui).is_empty(), "outside the base's square");
    touch(&mut ui, Ended, [20.0, 30.0]);
    touch(&mut ui, Started, [50.0, 149.0]);
    assert_eq!(
        signals(&mut ui),
        named(&[("pressed", [0.0; 2])]),
        "its corner"
    );
    assert_eq!(ui.get::<UiJoystickState>(j).base, [100.0; 2]);

    let (mut ui, j) = joystick(|j| j.mode = JOYSTICK_DYNAMIC);
    touch(&mut ui, Started, [20.0, 30.0]);
    assert_eq!(signals(&mut ui), named(&[("pressed", [0.0; 2])]));
    let s = ui.get::<UiJoystickState>(j);
    assert_eq!(
        (s.base, s.tip, s.input),
        ([20.0, 30.0], [20.0, 30.0], [0.0; 2])
    );
    touch(&mut ui, Ended, [20.0, 30.0]);
    assert_eq!(
        ui.get::<UiJoystickState>(j).base,
        [100.0; 2],
        "back to rest"
    );
}

#[test]
fn a_following_joystick_drags_its_base_while_the_finger_is_inside() {
    let (mut ui, j) = joystick(|j| j.mode = JOYSTICK_FOLLOWING);
    touch(&mut ui, Started, [60.0, 100.0]);
    touch(&mut ui, Moved, [190.0, 100.0]);
    let s = ui.get::<UiJoystickState>(j);
    assert_eq!(
        (s.base, s.tip, s.input),
        ([140.0, 100.0], [190.0, 100.0], [1.0, 0.0])
    );
    touch(&mut ui, Moved, [300.0, 100.0]);
    let s = ui.get::<UiJoystickState>(j);
    assert_eq!(
        (s.base, s.tip),
        ([140.0, 100.0], [190.0, 100.0]),
        "outside it stays"
    );
}

#[test]
fn one_finger_drives_it_and_touches_outside_are_ignored() {
    let (mut ui, j) = joystick(|_| {});
    ui.touch(1, Started, [100.0, 100.0]);
    ui.touch(2, Started, [110.0, 100.0]);
    ui.touch(2, Moved, [150.0, 100.0]);
    assert_eq!(ui.get::<UiJoystickState>(j).input, [0.0; 2]);
    ui.touch(2, Ended, [150.0, 100.0]);
    assert!(
        ui.get::<UiJoystickState>(j).pressed,
        "the second finger does not end it"
    );
    assert_eq!(signals(&mut ui), named(&[("pressed", [0.0; 2])]));
    ui.touch(1, Ended, [100.0, 100.0]);
    ui.touch(3, Started, [300.0, 100.0]);
    assert!(!ui.get::<UiJoystickState>(j).pressed);
}

#[test]
fn resizing_hiding_or_despawning_a_pressed_joystick_releases_its_actions_silently() {
    let (mut ui, j) = joystick(|_| {});
    touch(&mut ui, Started, [100.0, 100.0]);
    touch(&mut ui, Moved, [140.0, 100.0]);
    signals(&mut ui);
    set_size(ui.registry(), j, [300.0, 300.0], false).unwrap();
    ui.step();
    let s = ui.get::<UiJoystickState>(j);
    assert_eq!((s.pressed, s.base), (false, [150.0; 2]));
    assert_eq!(action(&mut ui, "ui_right").0, 0);
    assert!(signals(&mut ui).is_empty());

    touch(&mut ui, Started, [150.0, 150.0]);
    touch(&mut ui, Moved, [190.0, 150.0]);
    ui.get_mut::<UiCanvas>(j).visible = false;
    ui.step();
    assert!(!ui.get::<UiJoystickState>(j).pressed);
    assert_eq!(action(&mut ui, "ui_right").0, 0);
    touch(&mut ui, Ended, [190.0, 150.0]);

    let (mut ui, j) = joystick(|_| {});
    touch(&mut ui, Started, [100.0, 100.0]);
    touch(&mut ui, Moved, [140.0, 100.0]);
    ui.registry().despawn(j);
    ui.input(vec![]);
    assert_eq!(action(&mut ui, "ui_right").0, 0);
}

#[test]
fn a_joystick_holds_the_actions_it_names() {
    let (mut ui, j) = joystick(|_| {});
    let right = ui.registry().intern("move_right").0;
    ui.get_mut::<UiJoystick>(j).action_right = right;
    touch(&mut ui, Started, [100.0, 100.0]);
    touch(&mut ui, Moved, [150.0, 100.0]);
    assert_eq!(action(&mut ui, "move_right"), (1, 1.0));
    assert_eq!(action(&mut ui, "ui_right").0, 0);
}

/// What a 200 × 200 joystick draws on the null backend: (primitive kind, rect) back to front.
fn drawn(setup: impl FnOnce(&mut UiJoystick)) -> Vec<(u32, [f32; 4])> {
    let mut app = App::new();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 256,
            height: 256,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    app.add_module(RendererModule::new(config)).unwrap();
    app.add_module(UiModule::default()).unwrap();
    set_screen_size(&mut app.registry, [256.0; 2], 1.0);
    let root = screen_root(&mut app.registry).unwrap();
    let j = spawn(&mut app.registry, "virtual_joystick", Some(root)).unwrap();
    set_size(&mut app.registry, j, [200.0; 2], false).unwrap();
    setup(app.registry.get_mut::<UiJoystick>(j).unwrap());
    app.update();
    app.update();
    let ui = UiDrawData::read(&app.registry, root);
    ui.order
        .iter()
        .map(|&i| ui.prims[i as usize])
        .map(|p| (p.kind_flags & 0xff, p.rect))
        .collect()
}

#[test]
fn the_base_and_the_tip_are_style_boxes_unless_hidden_until_touched() {
    let boxes = PrimKind::StyleBox as u32;
    let want = vec![
        (boxes, [50.0, 50.0, 100.0, 100.0]),
        (boxes, [75.0, 75.0, 50.0, 50.0]),
    ];
    assert_eq!(drawn(|_| {}), want);
    assert_eq!(drawn(|j| j.visibility = VISIBILITY_WHEN_TOUCHED), vec![]);
}

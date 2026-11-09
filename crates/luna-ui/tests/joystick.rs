//! Virtual joystick scenarios: touch input, dead and clamp zones, the three modes, the
//! signal sequences and the actions it holds in `luna.platform`.

use luna_ecs::Entity;
use luna_platform::TouchPhase::{self, Ended, Moved, Started};
use luna_platform_module::Action;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// A 200 × 200 joystick at the screen's origin, laid out.
fn joystick(setup: impl FnOnce(&mut UiJoystick)) -> (UiTestApp, Entity) {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let j = ui.spawn("virtual_joystick", root);
    set_size(ui.world(), j, [200.0, 200.0], false).unwrap();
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
    let e = luna_platform_module::action(ui.world(), name).unwrap();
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

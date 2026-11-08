use luna_platform::{Buttons, KeyCode};

#[test]
fn pressing_a_key_makes_it_pressed_and_just_pressed_until_frame_end() {
    let mut keys = Buttons::default();
    keys.press(KeyCode::KeyW);
    assert!(keys.pressed(KeyCode::KeyW));
    assert!(keys.just_pressed(KeyCode::KeyW));
    assert!(!keys.pressed(KeyCode::KeyS));

    keys.end_frame();
    assert!(keys.pressed(KeyCode::KeyW));
    assert!(!keys.just_pressed(KeyCode::KeyW));
}

#[test]
fn key_repeat_of_a_held_key_is_not_a_new_press() {
    let mut keys = Buttons::default();
    keys.press(KeyCode::Space);
    keys.end_frame();
    keys.press(KeyCode::Space);
    assert!(keys.pressed(KeyCode::Space));
    assert!(!keys.just_pressed(KeyCode::Space));
}

#[test]
fn releasing_a_held_key_makes_it_just_released_for_one_frame() {
    let mut keys = Buttons::default();
    keys.press(KeyCode::KeyA);
    keys.end_frame();
    keys.release(KeyCode::KeyA);
    assert!(!keys.pressed(KeyCode::KeyA));
    assert!(keys.just_released(KeyCode::KeyA));
    keys.end_frame();
    assert!(!keys.just_released(KeyCode::KeyA));
}

#[test]
fn a_tap_within_one_frame_reports_both_just_pressed_and_just_released() {
    let mut keys = Buttons::default();
    keys.press(KeyCode::KeyE);
    keys.release(KeyCode::KeyE);
    assert!(!keys.pressed(KeyCode::KeyE));
    assert!(keys.just_pressed(KeyCode::KeyE));
    assert!(keys.just_released(KeyCode::KeyE));
}

#[test]
fn releasing_a_key_that_is_not_held_is_ignored() {
    let mut keys = Buttons::default();
    keys.release(KeyCode::KeyQ);
    assert!(!keys.just_released(KeyCode::KeyQ));
}

#[test]
fn release_all_releases_every_held_key() {
    let mut keys = Buttons::default();
    keys.press(KeyCode::KeyW);
    keys.press(KeyCode::ShiftLeft);
    keys.end_frame();
    keys.release_all();
    assert!(!keys.pressed(KeyCode::KeyW));
    assert!(!keys.pressed(KeyCode::ShiftLeft));
    assert!(keys.just_released(KeyCode::KeyW));
    assert!(keys.just_released(KeyCode::ShiftLeft));
}

mod events {
    use luna_platform::{Input, KeyCode, MouseButton};
    use winit::dpi::PhysicalPosition;
    use winit::event::{DeviceId, ElementState, MouseScrollDelta, TouchPhase, WindowEvent};

    const DEVICE: DeviceId = DeviceId::dummy();

    fn wheel(delta: MouseScrollDelta) -> WindowEvent {
        WindowEvent::MouseWheel {
            device_id: DEVICE,
            delta,
            phase: TouchPhase::Moved,
        }
    }

    #[test]
    fn mouse_button_events_update_mouse_buttons() {
        let mut input = Input::default();
        input.handle_event(&WindowEvent::MouseInput {
            device_id: DEVICE,
            state: ElementState::Pressed,
            button: MouseButton::Left,
        });
        assert!(input.mouse_buttons.just_pressed(MouseButton::Left));
        input.handle_event(&WindowEvent::MouseInput {
            device_id: DEVICE,
            state: ElementState::Released,
            button: MouseButton::Left,
        });
        assert!(input.mouse_buttons.just_released(MouseButton::Left));
        assert!(!input.mouse_buttons.pressed(MouseButton::Left));
    }

    #[test]
    fn cursor_position_follows_moves_and_clears_when_the_cursor_leaves() {
        let mut input = Input::default();
        assert_eq!(input.cursor, None);
        input.handle_event(&WindowEvent::CursorMoved {
            device_id: DEVICE,
            position: PhysicalPosition::new(10.5, 20.0),
        });
        assert_eq!(input.cursor, Some((10.5, 20.0)));
        input.handle_event(&WindowEvent::CursorLeft { device_id: DEVICE });
        assert_eq!(input.cursor, None);
    }

    #[test]
    fn wheel_sums_lines_and_pixels_within_a_frame_and_resets_at_frame_end() {
        let mut input = Input::default();
        input.handle_event(&wheel(MouseScrollDelta::LineDelta(0.0, 1.0)));
        input.handle_event(&wheel(MouseScrollDelta::LineDelta(0.0, 2.0)));
        input.handle_event(&wheel(MouseScrollDelta::PixelDelta(PhysicalPosition::new(
            40.0, -20.0,
        ))));
        assert_eq!(input.wheel, (2.0, 2.0));
        input.end_frame();
        assert_eq!(input.wheel, (0.0, 0.0));
    }

    #[test]
    fn losing_focus_releases_held_keys_and_buttons() {
        let mut input = Input::default();
        input.keys.press(KeyCode::KeyW);
        input.mouse_buttons.press(MouseButton::Right);
        input.handle_event(&WindowEvent::Focused(false));
        assert!(!input.keys.pressed(KeyCode::KeyW));
        assert!(!input.mouse_buttons.pressed(MouseButton::Right));
    }

    #[test]
    fn input_end_frame_clears_just_pressed_but_keeps_held_keys() {
        let mut input = Input::default();
        input.keys.press(KeyCode::KeyD);
        input.mouse_buttons.press(MouseButton::Left);
        input.end_frame();
        assert!(input.keys.pressed(KeyCode::KeyD));
        assert!(!input.keys.just_pressed(KeyCode::KeyD));
        assert!(!input.mouse_buttons.just_pressed(MouseButton::Left));
    }
}

#[test]
fn recording_the_events_of_another_input_gives_its_state_and_events() {
    use luna_platform::{Input, InputEvent, KeyInput, TouchPhase};
    let typed = InputEvent::Key(KeyInput {
        code: Some(KeyCode::KeyA),
        key: luna_platform::parse_key("a").unwrap(),
        text: Some("a".into()),
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
    });
    let touch = |id, phase, x| InputEvent::Touch {
        id,
        phase,
        x,
        y: 0.0,
    };
    let mut source = Input::default();
    for e in [
        typed,
        touch(1, TouchPhase::Started, 0.0),
        touch(2, TouchPhase::Started, 10.0),
        touch(2, TouchPhase::Moved, 20.0),
    ] {
        source.apply(e);
    }
    let mut copy = Input::default();
    for e in source.events.clone() {
        copy.record(e);
    }
    assert_eq!(
        copy.events, source.events,
        "derived events are not derived twice"
    );
    assert!(copy.keys.pressed(KeyCode::KeyA));
    assert_eq!(copy.touches, source.touches);
}

//! Gamepads through gilrs: evdev, XInput/WGI and IOKit natively, the Gamepad API in the browser.

use gilrs::{Axis, Button, EventType};

use crate::{GamepadAxis, GamepadButton, InputEvent};

fn button(b: Button) -> Option<GamepadButton> {
    use GamepadButton as G;
    Some(match b {
        Button::South => G::South,
        Button::East => G::East,
        Button::West => G::West,
        Button::North => G::North,
        Button::Select => G::Back,
        Button::Mode => G::Guide,
        Button::Start => G::Start,
        Button::LeftThumb => G::LeftStick,
        Button::RightThumb => G::RightStick,
        Button::LeftTrigger => G::LeftShoulder,
        Button::RightTrigger => G::RightShoulder,
        Button::DPadUp => G::DpadUp,
        Button::DPadDown => G::DpadDown,
        Button::DPadLeft => G::DpadLeft,
        Button::DPadRight => G::DpadRight,
        _ => return None,
    })
}

/// gilrs sticks point Y up; luna's point down like the screen.
fn stick(axis: Axis, value: f32) -> Option<(GamepadAxis, f32)> {
    Some(match axis {
        Axis::LeftStickX => (GamepadAxis::LeftX, value),
        Axis::LeftStickY => (GamepadAxis::LeftY, -value),
        Axis::RightStickX => (GamepadAxis::RightX, value),
        Axis::RightStickY => (GamepadAxis::RightY, -value),
        _ => return None,
    })
}

/// Converts one gilrs event. Triggers become axes from 0 to 1, stick Y grows downwards.
pub(crate) fn convert(gamepad: u32, event: EventType) -> Option<InputEvent> {
    Some(match event {
        EventType::Connected => InputEvent::GamepadConnected { gamepad },
        EventType::Disconnected => InputEvent::GamepadDisconnected { gamepad },
        EventType::ButtonChanged(Button::LeftTrigger2, value, _) => InputEvent::GamepadAxis {
            gamepad,
            axis: GamepadAxis::TriggerLeft,
            value,
        },
        EventType::ButtonChanged(Button::RightTrigger2, value, _) => InputEvent::GamepadAxis {
            gamepad,
            axis: GamepadAxis::TriggerRight,
            value,
        },
        EventType::ButtonPressed(b, _) => InputEvent::GamepadButton {
            gamepad,
            button: button(b)?,
            pressed: true,
        },
        EventType::ButtonReleased(b, _) => InputEvent::GamepadButton {
            gamepad,
            button: button(b)?,
            pressed: false,
        },
        EventType::AxisChanged(axis, value, _) => {
            let (axis, value) = stick(axis, value)?;
            InputEvent::GamepadAxis {
                gamepad,
                axis,
                value,
            }
        }
        _ => return None,
    })
}

/// Drains gilrs' pending events into `input`.
pub(crate) fn poll(gilrs: &mut gilrs::Gilrs, input: &mut crate::Input) {
    while let Some(event) = gilrs.next_event() {
        if let Some(e) = convert(usize::from(event.id) as u32, event.event) {
            input.apply(e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gilrs_buttons_map_by_position_and_triggers_are_left_to_axes() {
        assert_eq!(button(Button::South), Some(GamepadButton::South));
        assert_eq!(
            button(Button::LeftTrigger),
            Some(GamepadButton::LeftShoulder)
        );
        assert_eq!(button(Button::Select), Some(GamepadButton::Back));
        assert_eq!(button(Button::LeftTrigger2), None);
    }

    #[test]
    fn pushing_a_stick_up_is_negative_y() {
        assert_eq!(
            stick(Axis::LeftStickY, 1.0),
            Some((GamepadAxis::LeftY, -1.0))
        );
        assert_eq!(
            stick(Axis::RightStickX, 0.5),
            Some((GamepadAxis::RightX, 0.5))
        );
        assert_eq!(stick(Axis::DPadX, 1.0), None);
    }
}

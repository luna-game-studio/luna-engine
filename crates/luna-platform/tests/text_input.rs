use luna_platform::{Ime, Input, InputEvent, Key, KeyCode, KeyInput, Modifiers, NamedKey, Preedit};
use winit::dpi::PhysicalPosition;
use winit::event::{DeviceId, Touch, TouchPhase, WindowEvent};

fn key(code: KeyCode, key: Key, text: Option<&str>, pressed: bool) -> KeyInput {
    KeyInput {
        code: Some(code),
        key,
        text: text.map(Into::into),
        pressed,
        repeat: false,
        modifiers: Modifiers::default(),
    }
}

fn ch(c: &str) -> Key {
    Key::Character(c.into())
}

fn texts(input: &Input) -> Vec<&str> {
    input
        .events
        .iter()
        .filter_map(|e| match e {
            InputEvent::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_printable_key_press_records_the_key_event_then_its_text() {
    let mut input = Input::default();
    input.apply(InputEvent::Key(key(
        KeyCode::KeyA,
        ch("a"),
        Some("a"),
        true,
    )));
    assert!(matches!(&input.events[0], InputEvent::Key(k) if k.pressed));
    assert_eq!(texts(&input), ["a"]);
    assert!(input.keys.pressed(KeyCode::KeyA));
    assert!(input.logical_keys.pressed(ch("a")));
}

#[test]
fn control_characters_from_keys_are_not_text() {
    let mut input = Input::default();
    let enter = Key::Named(NamedKey::Enter);
    input.apply(InputEvent::Key(key(
        KeyCode::Enter,
        enter,
        Some("\r"),
        true,
    )));
    let back = Key::Named(NamedKey::Backspace);
    input.apply(InputEvent::Key(key(
        KeyCode::Backspace,
        back,
        Some("\u{8}"),
        true,
    )));
    assert!(texts(&input).is_empty());
}

#[test]
fn shortcut_keys_are_not_text_but_alt_gr_characters_are() {
    let mut input = Input::default();
    let mut paste = key(KeyCode::KeyV, ch("v"), Some("v"), true);
    paste.modifiers.ctrl = true;
    input.apply(InputEvent::Key(paste));
    let mut command = key(KeyCode::KeyC, ch("c"), Some("c"), true);
    command.modifiers.meta = true;
    input.apply(InputEvent::Key(command));
    // AltGr arrives as Ctrl + Alt on Windows.
    let mut alt_gr = key(KeyCode::KeyQ, ch("@"), Some("@"), true);
    alt_gr.modifiers.ctrl = true;
    alt_gr.modifiers.alt = true;
    input.apply(InputEvent::Key(alt_gr));
    assert_eq!(texts(&input), ["@"]);
}

#[test]
fn releasing_and_repeating_keys_produce_no_text() {
    let mut input = Input::default();
    input.apply(InputEvent::Key(key(
        KeyCode::KeyA,
        ch("a"),
        Some("a"),
        false,
    )));
    assert!(texts(&input).is_empty());
    let mut repeat = key(KeyCode::KeyB, ch("b"), Some("b"), true);
    repeat.repeat = true;
    input.apply(InputEvent::Key(repeat));
    assert_eq!(texts(&input), ["b"], "a held key types again on repeat");
    input.end_frame();
    assert!(input.events.is_empty());
}

#[test]
fn a_logical_key_is_released_with_its_physical_key_even_if_shift_changed_it() {
    let mut input = Input::default();
    input.apply(InputEvent::Key(key(
        KeyCode::KeyZ,
        ch("Z"),
        Some("Z"),
        true,
    )));
    assert!(
        input.logical_keys.pressed(ch("z")),
        "letters are held in lower case"
    );
    input.apply(InputEvent::Key(key(KeyCode::KeyZ, ch("z"), None, false)));
    assert!(!input.logical_keys.pressed(ch("z")));
    assert!(input.logical_keys.just_released(ch("z")));
}

#[test]
fn key_events_carry_and_update_the_modifier_state() {
    let mut input = Input::default();
    let mods = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    input.apply(InputEvent::Modifiers(mods));
    assert!(input.modifiers.ctrl);
    let mut shifted = key(KeyCode::KeyA, ch("A"), Some("A"), true);
    shifted.modifiers.shift = true;
    input.apply(InputEvent::Key(shifted));
    assert!(input.modifiers.shift && !input.modifiers.ctrl);
}

#[test]
fn command_is_meta_on_apple_and_ctrl_elsewhere() {
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    let meta = Modifiers {
        meta: true,
        ..Modifiers::default()
    };
    assert!(ctrl.command_for(false) && !ctrl.command_for(true));
    assert!(meta.command_for(true) && !meta.command_for(false));
}

mod winit_events {
    use super::*;

    const DEVICE: DeviceId = DeviceId::dummy();

    fn ime(e: winit::event::Ime) -> WindowEvent {
        WindowEvent::Ime(e)
    }

    fn imes(input: &Input) -> Vec<Ime> {
        input
            .events
            .iter()
            .filter_map(|e| match e {
                InputEvent::Ime(i) => Some(i.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_composition_starts_updates_ends_and_commits() {
        use winit::event::Ime as W;
        let mut input = Input::default();
        input.handle_event(&ime(W::Enabled));
        input.handle_event(&ime(W::Preedit("n".into(), Some((1, 1)))));
        input.handle_event(&ime(W::Preedit("ni".into(), Some((2, 2)))));
        assert_eq!(
            input.preedit,
            Some(Preedit {
                text: "ni".into(),
                cursor: Some((2, 2))
            })
        );
        input.handle_event(&ime(W::Preedit(String::new(), None)));
        input.handle_event(&ime(W::Commit("你".into())));
        assert_eq!(input.preedit, None);
        assert_eq!(
            imes(&input),
            [
                Ime::Start,
                Ime::Preedit {
                    text: "n".into(),
                    cursor: Some((1, 1))
                },
                Ime::Preedit {
                    text: "ni".into(),
                    cursor: Some((2, 2))
                },
                Ime::End,
                Ime::Commit { text: "你".into() },
            ]
        );
    }

    #[test]
    fn a_commit_without_a_preedit_clear_still_ends_the_composition() {
        use winit::event::Ime as W;
        let mut input = Input::default();
        input.handle_event(&ime(W::Preedit("a".into(), None)));
        input.handle_event(&ime(W::Commit("a".into())));
        assert_eq!(
            imes(&input)[2..],
            [Ime::End, Ime::Commit { text: "a".into() }]
        );
    }

    #[test]
    fn disabling_the_ime_drops_an_open_composition() {
        use winit::event::Ime as W;
        let mut input = Input::default();
        input.handle_event(&ime(W::Preedit("a".into(), None)));
        input.handle_event(&ime(W::Disabled));
        assert_eq!(input.preedit, None);
        assert_eq!(imes(&input).last(), Some(&Ime::End));
    }

    #[test]
    fn touches_are_tracked_by_finger_until_they_end() {
        let mut input = Input::default();
        let touch = |phase, x| {
            WindowEvent::Touch(Touch {
                device_id: DEVICE,
                phase,
                location: PhysicalPosition::new(x, 5.0),
                force: None,
                id: 7,
            })
        };
        input.handle_event(&touch(TouchPhase::Started, 1.0));
        input.handle_event(&touch(TouchPhase::Moved, 3.0));
        assert_eq!(input.touches.get(&7), Some(&(3.0, 5.0)));
        input.handle_event(&touch(TouchPhase::Ended, 3.0));
        assert!(input.touches.is_empty());
        assert_eq!(input.events.len(), 3);
    }
}

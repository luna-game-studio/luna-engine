//! Decisions of the browser text bridge, kept free of browser types so they run in native tests.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

use winit::keyboard::{Key, KeyCode, NamedKey};

use crate::{InputEvent, KeyInput, Modifiers};

/// What the hidden text field does with a `keydown`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum KeyDown {
    /// Part of an IME composition or a mobile keyboard's unidentified key: leave it to the
    /// composition and `beforeinput` events.
    Ignore,
    /// Hand it to the canvas as ordinary key input; `prevent` stops the text field typing it.
    Forward { prevent: bool },
}

/// Ctrl/Cmd+C, V and X keep their browser default so `copy`, `paste` and `cut` events fire.
pub(crate) fn is_clipboard_shortcut(key: &str, ctrl: bool, meta: bool) -> bool {
    (ctrl || meta) && matches!(key, "c" | "C" | "v" | "V" | "x" | "X")
}

pub(crate) fn key_down(
    key: &str,
    key_code: u32,
    composing: bool,
    ctrl: bool,
    meta: bool,
) -> KeyDown {
    // 229 is "the IME is processing this key"; mobile keyboards send it for most keys.
    if composing || key_code == 229 {
        return KeyDown::Ignore;
    }
    KeyDown::Forward {
        prevent: !is_clipboard_shortcut(key, ctrl, meta),
    }
}

/// A press and release of a named key, for edits a mobile keyboard reports as input types.
fn tap(code: KeyCode, key: NamedKey) -> [InputEvent; 2] {
    let event = |pressed| {
        InputEvent::Key(KeyInput {
            code: Some(code),
            key: Key::Named(key),
            text: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::default(),
        })
    };
    [event(true), event(false)]
}

/// Input events for a `beforeinput` outside a composition. Typing that was forwarded as keys
/// never gets here (its `keydown` was prevented), so this is text from virtual keyboards,
/// autocorrect and dictation.
pub(crate) fn before_input(input_type: &str, data: Option<String>) -> Vec<InputEvent> {
    match input_type {
        "insertText" | "insertReplacementText" => data
            .filter(|t| !t.is_empty())
            .map(|text| vec![InputEvent::Text { text }])
            .unwrap_or_default(),
        "deleteContentBackward" => tap(KeyCode::Backspace, NamedKey::Backspace).into(),
        "deleteContentForward" => tap(KeyCode::Delete, NamedKey::Delete).into(),
        "insertLineBreak" | "insertParagraph" => tap(KeyCode::Enter, NamedKey::Enter).into(),
        _ => Vec::new(),
    }
}

/// Byte offset of a UTF-16 offset in `text` (browser selections count UTF-16 units).
pub(crate) fn utf16_to_byte(text: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (i, c) in text.char_indices() {
        if units >= utf16 {
            return i;
        }
        units += c.len_utf16();
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_is_forwarded_and_kept_out_of_the_text_field() {
        assert_eq!(
            key_down("a", 65, false, false, false),
            KeyDown::Forward { prevent: true }
        );
        assert_eq!(
            key_down("Tab", 9, false, false, false),
            KeyDown::Forward { prevent: true }
        );
    }

    #[test]
    fn clipboard_shortcuts_keep_their_default_so_paste_events_fire() {
        assert_eq!(
            key_down("v", 86, false, true, false),
            KeyDown::Forward { prevent: false }
        );
        assert_eq!(
            key_down("C", 67, false, false, true),
            KeyDown::Forward { prevent: false }
        );
        assert_eq!(
            key_down("v", 86, false, false, false),
            KeyDown::Forward { prevent: true }
        );
    }

    #[test]
    fn composition_keys_are_left_to_the_ime() {
        assert_eq!(key_down("n", 78, true, false, false), KeyDown::Ignore);
        assert_eq!(
            key_down("Unidentified", 229, false, false, false),
            KeyDown::Ignore
        );
    }

    #[test]
    fn virtual_keyboard_input_becomes_text_and_edit_keys() {
        assert_eq!(
            before_input("insertText", Some("é".into())),
            [InputEvent::Text { text: "é".into() }]
        );
        assert!(before_input("insertText", None).is_empty());
        let back = before_input("deleteContentBackward", None);
        assert!(matches!(&back[..], [InputEvent::Key(p), InputEvent::Key(r)]
            if p.pressed && !r.pressed && p.code == Some(KeyCode::Backspace)));
        assert!(matches!(&before_input("insertLineBreak", None)[0],
            InputEvent::Key(k) if k.key == Key::Named(NamedKey::Enter)));
        assert!(before_input("insertFromPaste", Some("x".into())).is_empty());
    }

    #[test]
    fn utf16_offsets_become_byte_offsets() {
        assert_eq!(utf16_to_byte("ab", 1), 1);
        assert_eq!(utf16_to_byte("你好", 1), 3);
        assert_eq!(utf16_to_byte("😀x", 2), 4);
        assert_eq!(utf16_to_byte("ab", 9), 2);
    }
}

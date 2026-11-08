//! Decisions of the browser text bridge, kept free of browser types so they run in native tests.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

use winit::keyboard::{Key, KeyCode, NamedKey};

use crate::{Ime, InputEvent, KeyInput, Modifiers};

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

/// UTF-16 offset of a byte offset in `text`.
pub(crate) fn byte_to_utf16(text: &str, byte: usize) -> usize {
    text[..text.floor_char_boundary(byte)]
        .chars()
        .map(char::len_utf16)
        .sum()
}

/// The text field's content and selection (byte offsets, start first).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Field {
    pub text: String,
    pub start: usize,
    pub end: usize,
}

/// A change to text around a selection: delete `before` bytes before it and `after` bytes after
/// it, then put `text` in its place.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Edit {
    pub before: usize,
    pub after: usize,
    pub text: String,
}

impl Edit {
    #[cfg(test)]
    fn insert(text: &str) -> Self {
        Edit {
            before: 0,
            after: 0,
            text: text.into(),
        }
    }

    /// The IME events that make this edit; `selected` says whether the selection it replaces is
    /// non-empty.
    pub(crate) fn events(self, selected: bool) -> Vec<InputEvent> {
        let mut events = Vec::new();
        if self.before > 0 || self.after > 0 {
            events.push(InputEvent::Ime(Ime::DeleteSurrounding {
                before_bytes: self.before,
                after_bytes: self.after,
            }));
        }
        if !self.text.is_empty() || selected {
            events.push(InputEvent::Ime(Ime::Commit { text: self.text }));
        }
        events
    }
}

/// How the field went from `old` to `new`, as an edit around `old`'s selection: the changed
/// span between the common prefix and suffix, widened to cover the selection.
pub(crate) fn field_edit(old: &Field, new: &str) -> Edit {
    let prefix: usize = old
        .text
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let room = old.text.len().min(new.len()) - prefix;
    let mut suffix = 0;
    for (a, b) in old.text.chars().rev().zip(new.chars().rev()) {
        if a != b || suffix + a.len_utf8() > room {
            break;
        }
        suffix += a.len_utf8();
    }
    let start = prefix.min(old.start);
    let suffix = suffix.min(old.text.len() - old.end);
    Edit {
        before: old.start - start,
        after: old.text.len() - suffix - old.end,
        text: new[start..new.len() - suffix].into(),
    }
}

/// Whether the field may make a `beforeinput` edit itself (to be read back as an [`Edit`]):
/// typing, corrections and deletions. Line breaks become Enter presses, and pastes, cuts, drops
/// and the field's own undo are the engine's.
pub(crate) fn field_keeps(input_type: &str) -> bool {
    matches!(
        input_type,
        "insertText" | "insertReplacementText" | "insertCompositionText"
    ) || (input_type.starts_with("delete") && !matches!(input_type, "deleteByCut" | "deleteByDrag"))
}

/// Zoom factor of a Ctrl + wheel event (how browsers report trackpad pinches); `delta_mode` is
/// the `WheelEvent` one (0 pixels, 1 lines, 2 pages).
pub(crate) fn wheel_magnify(delta_y: f64, delta_mode: u32) -> f32 {
    let pixels = delta_y
        * match delta_mode {
            0 => 1.0,
            1 => 20.0,
            _ => 400.0,
        };
    // Chromium sends a pinch to scale s as deltaY = -100 ln(s).
    (-pixels / 100.0).exp() as f32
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

    fn field(text: &str, start: usize, end: usize) -> Field {
        Field {
            text: text.into(),
            start,
            end,
        }
    }

    #[test]
    fn typing_at_the_caret_is_an_insertion_without_deletion() {
        let edit = field_edit(&field("helo", 3, 3), "hello");
        assert_eq!(edit, Edit::insert("l"));
        assert_eq!(
            edit.events(false),
            [InputEvent::Ime(Ime::Commit { text: "l".into() })]
        );
    }

    #[test]
    fn an_autocorrected_word_before_the_caret_deletes_it_and_commits_the_correction() {
        let edit = field_edit(&field("I tihnk", 7, 7), "I think");
        assert_eq!(
            edit,
            Edit {
                before: 4,
                after: 0,
                text: "hink".into()
            }
        );
        assert_eq!(
            edit.events(false),
            [
                InputEvent::Ime(Ime::DeleteSurrounding {
                    before_bytes: 4,
                    after_bytes: 0
                }),
                InputEvent::Ime(Ime::Commit {
                    text: "hink".into()
                })
            ]
        );
    }

    #[test]
    fn a_backspace_on_a_multibyte_character_deletes_its_bytes() {
        let edit = field_edit(&field("añ", 3, 3), "a");
        assert_eq!(
            edit.events(false),
            [InputEvent::Ime(Ime::DeleteSurrounding {
                before_bytes: 2,
                after_bytes: 0
            })]
        );
    }

    #[test]
    fn replacing_a_selection_commits_over_it() {
        let edit = field_edit(&field("one two", 0, 3), "1 two");
        assert_eq!(edit, Edit::insert("1"));
        let deleted = field_edit(&field("one two", 4, 7), "one ");
        assert_eq!(
            deleted.events(true),
            [InputEvent::Ime(Ime::Commit { text: "".into() })],
            "an empty commit removes the selection"
        );
        assert!(
            field_edit(&field("same", 4, 4), "same")
                .events(false)
                .is_empty()
        );
    }

    #[test]
    fn a_forward_delete_deletes_after_the_caret() {
        let edit = field_edit(&field("abc", 1, 1), "ac");
        assert_eq!(
            edit,
            Edit {
                before: 0,
                after: 1,
                text: "".into()
            }
        );
    }

    #[test]
    fn a_deleted_repeated_letter_is_taken_next_to_the_caret() {
        assert_eq!(
            field_edit(&field("aaa", 3, 3), "aa"),
            Edit {
                before: 1,
                after: 0,
                text: "".into()
            }
        );
    }

    #[test]
    fn byte_offsets_become_utf16_offsets_for_the_field() {
        assert_eq!(byte_to_utf16("añ😀x", 3), 2);
        assert_eq!(byte_to_utf16("añ😀x", 7), 4);
        assert_eq!(byte_to_utf16("ab", 9), 2);
    }

    #[test]
    fn the_field_keeps_typing_and_deleting_edits_and_cancels_the_rest() {
        for kept in [
            "insertText",
            "insertReplacementText",
            "deleteContentBackward",
            "deleteWordBackward",
            "deleteSoftLineForward",
        ] {
            assert!(field_keeps(kept), "{kept}");
        }
        for cancelled in [
            "insertLineBreak",
            "insertParagraph",
            "insertFromPaste",
            "insertFromDrop",
            "deleteByCut",
            "historyUndo",
            "formatBold",
        ] {
            assert!(!field_keeps(cancelled), "{cancelled}");
        }
    }

    #[test]
    fn ctrl_wheel_deltas_become_zoom_factors() {
        assert!((wheel_magnify(0.0, 0) - 1.0).abs() < 1e-6);
        // Chromium reports a pinch to scale s as deltaY = -100 ln(s).
        let pinch_out = wheel_magnify(-100.0 * 1.2f64.ln(), 0);
        assert!((pinch_out - 1.2).abs() < 1e-5, "{pinch_out}");
        assert!(wheel_magnify(3.0, 1) < 1.0, "a line scroll down zooms out");
    }
}

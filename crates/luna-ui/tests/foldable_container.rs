//! Godot's `test_foldable_container.cpp`: a panel that folds to its title bar, title-bar
//! controls, accordion groups, and the events folding sends.

use luna_ecs::Entity;
use luna_ui::testing::UiTestApp;
use luna_ui::text::{TEXT_DIR_AUTO, set_text};
use luna_ui::*;

/// A foldable container titled `title` under the screen root.
fn foldable(ui: &mut UiTestApp, title: &str) -> Entity {
    let f = ui.spawn("foldable", ui.root);
    set_text(ui.world(), f, title);
    f
}

#[test]
fn a_foldable_container_starts_expanded_untitled_focusable_and_stopping_the_mouse() {
    let mut ui = UiTestApp::new();
    let f = ui.spawn("foldable", ui.root);
    ui.step();
    let s = ui.get::<UiFoldable>(f);
    assert!(!s.folded);
    assert_eq!(text::text(ui.world(), f), "");
    assert_eq!(s.title_alignment, text::ALIGN_LEFT);
    assert_eq!(s.title_position, TITLE_TOP);
    assert_eq!(s.title_text_direction, TEXT_DIR_AUTO);
    assert_eq!(s.title_overrun, text::OVERRUN_NO_TRIMMING);
    assert_eq!(s.group, None);
    assert_eq!(ui.get::<UiFocus>(f).mode, FOCUS_ALL);
    assert_eq!(ui.get::<UiMouse>(f).filter, MOUSE_STOP);
}

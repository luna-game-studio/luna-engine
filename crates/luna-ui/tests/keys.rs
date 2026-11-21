//! Key, text and gamepad input: the focus owner, the stage order (game first, then the owner,
//! navigation and shortcuts, then the game's unhandled input) and shortcuts.

use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{Component, Entity, EventCursor, Stage};
use luna_platform_module::{INPUT_KEY, INPUT_TEXT, InputEvent};
use luna_ui::testing::UiTestApp;
use luna_ui::*;

fn control(ui: &mut UiTestApp, parent: Entity, mode: u8) -> Entity {
    let e = ui.spawn("control", parent);
    ui.get_mut::<UiFocus>(e).mode = mode;
    e
}

fn ready() -> UiTestApp {
    let mut ui = UiTestApp::new();
    ui.step();
    ui.events();
    ui
}

/// (source, `INPUT_*` kind) of the unread `input` events.
fn inputs(ui: &mut UiTestApp) -> Vec<(Entity, i64)> {
    let evs = ui.events();
    evs.into_iter()
        .filter(|(ev, _)| ui.kind_name(ev.kind) == "input")
        .map(|(ev, _)| (ev.source.unwrap(), ev.i[0]))
        .collect()
}

/// The kinds of the records the game was left, read from the start.
fn unhandled(ui: &mut UiTestApp) -> Vec<u32> {
    let channel = unhandled_channel(ui.registry());
    let mut cursor = EventCursor { channel, next: 0 };
    let read = ui.registry().read_events(&mut cursor).unwrap();
    read.map(|e| InputEvent::from_bytes(e.record).kind)
        .collect()
}

fn set_text_blob(ui: &mut UiTestApp, e: Entity, name: &str, text: &str) {
    let w = ui.registry();
    let blob = w.register_blob(name);
    w.set_blob(e, blob, text.as_bytes().to_vec());
}

#[test]
fn keys_and_text_go_to_the_focus_owner_alone() {
    let mut ui = ready();
    let root = ui.root;
    let parent = control(&mut ui, root, FOCUS_NONE);
    let child = control(&mut ui, parent, FOCUS_ALL);
    for e in [parent, child] {
        ui.registry().insert(e, (UiInputLog {},));
    }
    ui.key("a", true);
    assert_eq!(inputs(&mut ui), [], "no owner, no delivery");
    grab_focus(ui.registry(), child).unwrap();
    ui.key("a", true);
    ui.text("a");
    let (key, text) = (INPUT_KEY as i64, INPUT_TEXT as i64);
    assert_eq!(inputs(&mut ui), [(child, key), (child, text)]);
}

#[test]
fn what_the_owner_and_navigation_leave_goes_to_the_game() {
    let mut ui = ready();
    let root = ui.root;
    let a = control(&mut ui, root, FOCUS_ALL);
    let _b = control(&mut ui, root, FOCUS_ALL);
    grab_focus(ui.registry(), a).unwrap();
    set_text_blob(&mut ui, a, CONSUMES, "ui_accept");
    ui.key("Enter", true);
    ui.action("ui_focus_next");
    ui.key("x", true);
    assert_eq!(
        unhandled(&mut ui),
        [INPUT_KEY],
        "only the plain key is left"
    );
}

struct Shortcuts {
    ui: UiTestApp,
    save: Entity,
    a: Entity,
}

/// Node `a` triggered by a `ctrl+s` shortcut.
fn shortcuts() -> Shortcuts {
    let mut ui = ready();
    let root = ui.root;
    let save = ui.registry().spawn((UiShortcutDef {},));
    set_text_blob(&mut ui, save, SHORTCUT_EVENTS, "ctrl+s\naction:ui_cancel");
    let a = control(&mut ui, root, FOCUS_ALL);
    ui.registry().insert(
        a,
        (UiShortcut {
            shortcut: Some(save),
        },),
    );
    Shortcuts { ui, save, a }
}

fn fired(ui: &mut UiTestApp) -> Vec<(String, Entity)> {
    ui.take(&["shortcut"])
}

#[test]
fn a_shortcut_fires_its_node_on_an_exact_press() {
    let mut s = shortcuts();
    s.ui.key("ctrl+s", true);
    let ev = s.ui.events();
    let shortcut = ev
        .iter()
        .find(|(e, _)| s.ui.kind_name(e.kind) == "shortcut")
        .expect("the shortcut fired");
    assert_eq!(
        (shortcut.0.source, shortcut.0.item),
        (Some(s.a), Some(s.save))
    );
    assert!(
        unhandled(&mut s.ui).is_empty(),
        "the shortcut handled the press"
    );

    s.ui.key("ctrl+shift+s", true);
    s.ui.key("ctrl+s", false);
    s.ui.key("s", true);
    assert_eq!(fired(&mut s.ui), []);
    s.ui.key("Escape", true);
    assert_eq!(
        fired(&mut s.ui),
        [("shortcut".into(), s.a)],
        "an action input"
    );

    let a = s.a;
    s.ui.get_mut::<UiCanvas>(a).visible = false;
    s.ui.key("ctrl+s", true);
    assert_eq!(fired(&mut s.ui), [], "a hidden node does not fire");
}

#[test]
fn a_held_key_repeating_fires_no_shortcut() {
    let mut s = shortcuts();
    let repeat = luna_platform::InputEvent::Key(luna_platform::KeyInput {
        code: None,
        key: luna_platform::Key::Character("s".into()),
        text: None,
        pressed: true,
        repeat: true,
        modifiers: luna_platform::Modifiers {
            ctrl: true,
            ..Default::default()
        },
    });
    s.ui.input(vec![repeat]);
    assert_eq!(fired(&mut s.ui), []);
}

#[test]
fn context_shortcuts_fire_first_and_only_with_the_focus_inside() {
    let mut s = shortcuts();
    let root = s.ui.root;
    let panel = control(&mut s.ui, root, FOCUS_NONE);
    let field = control(&mut s.ui, panel, FOCUS_ALL);
    let b = control(&mut s.ui, panel, FOCUS_NONE);
    let save = s.save;
    s.ui.registry().insert(
        b,
        (UiShortcut {
            shortcut: Some(save),
        },),
    );
    s.ui.get_mut::<UiFocus>(b).shortcut_context = Some(panel);
    let a = s.a;

    s.ui.key("ctrl+s", true);
    assert_eq!(
        fired(&mut s.ui),
        [("shortcut".into(), a)],
        "focus outside the context"
    );
    grab_focus(s.ui.registry(), field).unwrap();
    s.ui.key("ctrl+s", true);
    assert_eq!(
        fired(&mut s.ui),
        [("shortcut".into(), b)],
        "focus inside the context"
    );
}

#[test]
fn among_nodes_without_a_context_the_later_one_fires() {
    let mut s = shortcuts();
    let root = s.ui.root;
    let save = s.save;
    let later = control(&mut s.ui, root, FOCUS_NONE);
    s.ui.registry().insert(
        later,
        (UiShortcut {
            shortcut: Some(save),
        },),
    );
    s.ui.key("ctrl+s", true);
    assert_eq!(fired(&mut s.ui), [("shortcut".into(), later)]);
}

#[test]
fn a_shortcut_comes_after_the_owner_and_navigation() {
    let mut s = shortcuts();
    let a = s.a;
    let tab = s.ui.registry().spawn((UiShortcutDef {},));
    set_text_blob(&mut s.ui, tab, SHORTCUT_EVENTS, "Tab");
    s.ui.registry().insert(
        a,
        (UiShortcut {
            shortcut: Some(tab),
        },),
    );
    grab_focus(s.ui.registry(), a).unwrap();
    let root = s.ui.root;
    let _b = control(&mut s.ui, root, FOCUS_ALL);
    s.ui.key("Tab", true);
    assert_eq!(fired(&mut s.ui), [], "Tab navigated");
    grab_focus(s.ui.registry(), a).unwrap();
    set_text_blob(&mut s.ui, a, CONSUMES, "ui_focus_next");
    s.ui.key("Tab", true);
    assert_eq!(fired(&mut s.ui), [], "the owner consumed Tab");
}

/// A game module that handles every key press before the UI, in `First`.
struct Game;

impl Module for Game {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.keys", "0.1.0")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let mut cursor: Option<EventCursor> = None;
        ctx.add_system(Stage::First, "game.keys.input", move |w| {
            let Some(ch) = w.channel_id(InputEvent::NAME) else {
                return;
            };
            let cursor = cursor.get_or_insert(EventCursor {
                channel: ch,
                next: 0,
            });
            let read: Vec<_> = w
                .read_events(cursor)
                .unwrap()
                .map(|e| (e.seq, InputEvent::from_bytes(e.record).kind))
                .collect();
            for (seq, kind) in read {
                if kind == INPUT_KEY {
                    set_input_as_handled(w, seq);
                }
            }
        });
        Ok(())
    }
}

#[test]
fn input_the_game_handled_first_never_reaches_the_ui() {
    let mut ui = ready();
    ui.app.add_module(Game).unwrap();
    let root = ui.root;
    let a = control(&mut ui, root, FOCUS_ALL);
    let b = control(&mut ui, root, FOCUS_ALL);
    ui.registry().insert(a, (UiInputLog {},));
    grab_focus(ui.registry(), a).unwrap();
    ui.action("ui_focus_next");
    ui.text("t");
    assert_eq!(focus_owner(ui.registry(), root), Some(a));
    assert_eq!(inputs(&mut ui), [(a, INPUT_TEXT as i64)]);
    assert_eq!(
        unhandled(&mut ui),
        [INPUT_TEXT],
        "handled input is not left to the game"
    );
    let _ = b;
}

#[test]
fn screen_roots_share_one_focus_owner() {
    let mut ui = ready();
    let root = ui.root;
    let second = spawn_root(ui.registry(), ROOT_SCREEN, [1920.0, 1080.0]);
    let a = control(&mut ui, root, FOCUS_ALL);
    let b = control(&mut ui, second, FOCUS_ALL);
    grab_focus(ui.registry(), a).unwrap();
    ui.events();
    grab_focus(ui.registry(), b).unwrap();
    assert_eq!(focus_owner(ui.registry(), root), None);
    assert_eq!(focus_owner(ui.registry(), second), Some(b));
    assert_events!(ui, [("focus_exited", a), ("focus_entered", b)]);
}

#[test]
fn routed_input_can_be_matched_against_the_enabled_action_bindings() {
    let mut ui = ready();
    let root = ui.root;
    let owner = control(&mut ui, root, FOCUS_ALL);
    ui.registry().insert(owner, (UiInputLog {},));
    grab_focus(ui.registry(), owner).unwrap();
    ui.key("ArrowLeft", true);
    let payload = ui
        .events()
        .into_iter()
        .find(|(event, _)| event.source == Some(owner) && ui.kind_name(event.kind) == "input")
        .unwrap()
        .1;
    let input = InputEvent::from_bytes(&payload);
    assert!(input_matches(ui.registry(), &input, "ui_left", true));
    assert!(!input_matches(ui.registry(), &input, "ui_right", true));
}

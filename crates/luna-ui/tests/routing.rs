//! Pointer delivery: bubbling through mouse filters, capture, touch, the cursor shape and the
//! input left for the game.

use luna_ecs::{Entity, EventCursor};
use luna_platform::MouseButton::{Left, Right};
use luna_platform::TouchPhase;
use luna_platform_module::{
    INPUT_CAUSE_AGENT, INPUT_MAGNIFY, INPUT_MOUSE_BUTTON, INPUT_PAN, INPUT_POINTER_MOVED,
    INPUT_TOUCH, INPUT_WHEEL, InputEvent, PLATFORM, PointerCursor,
};
use luna_ui::testing::UiTestApp;
use luna_ui::*;
use serde_json::json;

/// A parent (0, 0, 100 × 100) holding a child (10, 10, 20 × 20), both logging their input.
struct Pair {
    ui: UiTestApp,
    parent: Entity,
    child: Entity,
}

const ON_CHILD: [f32; 2] = [15.0, 15.0];
const ON_PARENT: [f32; 2] = [50.0, 50.0];
const AWAY: [f32; 2] = [500.0, 500.0];

fn pair() -> Pair {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let parent = ui.spawn("control", root);
    set_size(ui.registry(), parent, [100.0, 100.0], false).unwrap();
    let child = ui.spawn("control", parent);
    set_position(ui.registry(), child, [10.0, 10.0], false).unwrap();
    set_size(ui.registry(), child, [20.0, 20.0], false).unwrap();
    for e in [parent, child] {
        ui.registry().insert(e, (UiInputLog {},));
    }
    ui.step();
    ui.events();
    Pair { ui, parent, child }
}

impl Pair {
    fn filter(&mut self, e: Entity, filter: u8) {
        self.ui.get_mut::<UiMouse>(e).filter = filter;
    }

    /// The (node, input kind) of each `input` event since the last call.
    fn inputs(&mut self) -> Vec<(Entity, u32)> {
        let evs = self.ui.events();
        let evs = evs
            .into_iter()
            .filter(|(ev, _)| self.ui.kind_name(ev.kind) == "input");
        evs.map(|(ev, _)| (ev.source.unwrap(), ev.i[0] as u32))
            .collect()
    }
}

/// Reads the `UnhandledInput` channel from the start.
fn unhandled(ui: &mut UiTestApp, cursor: &mut Option<EventCursor>) -> Vec<u32> {
    let ch = unhandled_channel(ui.registry());
    let cursor = cursor.get_or_insert(EventCursor {
        channel: ch,
        next: 0,
    });
    let read = ui.registry().read_events(cursor).unwrap();
    read.map(|e| InputEvent::from_bytes(e.record).kind)
        .collect()
}

#[test]
fn a_stopping_node_takes_the_event_and_its_parent_never_sees_it() {
    let mut p = pair();
    p.ui.mouse_button(ON_CHILD, Left, true);
    assert_eq!(
        p.inputs(),
        [
            (p.child, INPUT_POINTER_MOVED),
            (p.child, INPUT_MOUSE_BUTTON)
        ]
    );
}

#[test]
fn a_passing_node_takes_the_event_and_hands_it_up() {
    let mut p = pair();
    p.filter(p.child, MOUSE_PASS);
    p.ui.mouse_button(ON_CHILD, Left, true);
    let (c, pa) = (p.child, p.parent);
    assert_eq!(
        p.inputs(),
        [
            (c, INPUT_POINTER_MOVED),
            (pa, INPUT_POINTER_MOVED),
            (c, INPUT_MOUSE_BUTTON),
            (pa, INPUT_MOUSE_BUTTON)
        ]
    );
}

#[test]
fn an_ignoring_node_is_skipped_and_its_parent_takes_the_event() {
    let mut p = pair();
    p.filter(p.child, MOUSE_IGNORE);
    p.ui.mouse_button(ON_CHILD, Left, true);
    let pa = p.parent;
    assert_eq!(
        p.inputs(),
        [(pa, INPUT_POINTER_MOVED), (pa, INPUT_MOUSE_BUTTON)]
    );
}

#[test]
fn the_wheel_passes_a_stopping_node_unless_it_stops_scroll_too() {
    let mut p = pair();
    p.ui.mouse_motion(ON_CHILD);
    p.inputs();
    p.ui.wheel(ON_CHILD, [0.0, 1.0]);
    assert_eq!(
        p.inputs(),
        [(p.child, INPUT_WHEEL), (p.parent, INPUT_WHEEL)]
    );
    p.ui.get_mut::<UiMouse>(p.child).force_pass_scroll = false;
    p.ui.wheel(ON_CHILD, [0.0, 1.0]);
    assert_eq!(p.inputs(), [(p.child, INPUT_WHEEL)]);
    p.ui.get_mut::<UiMouse>(p.child).force_pass_scroll = true;
    p.ui.mouse_button(ON_CHILD, Left, true);
    assert_eq!(
        p.inputs(),
        [(p.child, INPUT_MOUSE_BUTTON)],
        "only the wheel passes"
    );
}

#[test]
fn gestures_pass_a_stopping_node() {
    let mut p = pair();
    p.ui.get_mut::<UiMouse>(p.child).force_pass_scroll = false;
    let [x, y] = ON_CHILD;
    p.ui.input(vec![
        luna_platform::InputEvent::PanGesture {
            x,
            y,
            dx: 1.0,
            dy: 0.0,
        },
        luna_platform::InputEvent::MagnifyGesture { x, y, factor: 2.0 },
    ]);
    let (c, pa) = (p.child, p.parent);
    assert_eq!(
        p.inputs(),
        [
            (c, INPUT_PAN),
            (pa, INPUT_PAN),
            (c, INPUT_MAGNIFY),
            (pa, INPUT_MAGNIFY)
        ]
    );
}

#[test]
fn input_logs_carry_the_pointer_in_the_nodes_space() {
    let mut p = pair();
    p.filter(p.child, MOUSE_PASS);
    p.ui.mouse_motion(ON_CHILD);
    let at: Vec<_> =
        p.ui.events()
            .into_iter()
            .filter(|(ev, _)| p.ui.kind_name(ev.kind) == "input")
            .map(|(ev, _)| (ev.source.unwrap(), [ev.f[0], ev.f[1]]))
            .collect();
    assert_eq!(at, [(p.child, [5.0, 5.0]), (p.parent, [15.0, 15.0])]);
}

#[test]
fn the_pressed_node_captures_the_pointer_until_every_button_is_up() {
    let mut p = pair();
    p.ui.mouse_button(ON_CHILD, Left, true);
    p.inputs();
    // Motion away from the child still goes to it, and so does a second button.
    p.ui.mouse_motion(ON_PARENT);
    p.ui.mouse_button(AWAY, Right, true);
    p.ui.mouse_button(AWAY, Left, false);
    p.ui.mouse_button(AWAY, Right, false);
    let c = p.child;
    assert_eq!(
        p.inputs(),
        [
            (c, INPUT_POINTER_MOVED),
            (c, INPUT_POINTER_MOVED),
            (c, INPUT_MOUSE_BUTTON),
            (c, INPUT_MOUSE_BUTTON),
            (c, INPUT_MOUSE_BUTTON)
        ]
    );
    p.ui.mouse_motion(ON_PARENT);
    assert_eq!(
        p.inputs(),
        [(p.parent, INPUT_POINTER_MOVED)],
        "capture ended"
    );
}

#[test]
fn hover_follows_the_pointer_while_a_node_has_captured_it() {
    let mut p = pair();
    p.ui.mouse_button(ON_CHILD, Left, true);
    p.ui.mouse_motion(ON_PARENT);
    assert_eq!(p.ui.hovered(p.parent), (true, true));
    assert_eq!(p.ui.hovered(p.child), (false, false));
}

#[test]
fn input_no_node_handles_is_left_for_the_game() {
    let mut p = pair();
    let mut cursor = None;
    p.filter(p.parent, MOUSE_PASS);
    p.filter(p.child, MOUSE_PASS);
    p.ui.mouse_button(ON_CHILD, Left, true);
    p.ui.mouse_button(ON_CHILD, Left, false);
    p.ui.mouse_motion(AWAY);
    p.ui.input(vec![luna_platform::InputEvent::Text { text: "a".into() }]);
    let text = luna_platform_module::INPUT_TEXT;
    assert_eq!(
        unhandled(&mut p.ui, &mut cursor),
        [
            INPUT_POINTER_MOVED,
            INPUT_MOUSE_BUTTON,
            INPUT_MOUSE_BUTTON,
            INPUT_POINTER_MOVED,
            text
        ]
    );
    p.filter(p.child, MOUSE_STOP);
    p.ui.click(ON_CHILD);
    let none: [u32; 0] = [];
    assert_eq!(
        unhandled(&mut p.ui, &mut cursor),
        none,
        "the child stopped them"
    );
}

#[test]
fn the_cursor_is_the_hovered_nodes_or_the_first_ancestors_that_sets_one() {
    let mut p = pair();
    let platform = p.ui.registry().find_singleton(PLATFORM).unwrap();
    let cursor = |p: &mut Pair| -> u32 { p.ui.get::<PointerCursor>(platform).shape };
    const FORBIDDEN: u8 = 8;
    const HSIZE: u8 = 10;
    p.ui.get_mut::<UiMouse>(p.child).cursor = FORBIDDEN;
    p.ui.mouse_motion(ON_CHILD);
    assert_eq!(cursor(&mut p), FORBIDDEN as u32);
    p.ui.mouse_motion(AWAY);
    assert_eq!(cursor(&mut p), 0, "off every node: the arrow");

    // A passing child without a cursor shows its parent's.
    p.ui.get_mut::<UiMouse>(p.child).cursor = 0;
    p.ui.get_mut::<UiMouse>(p.parent).cursor = HSIZE;
    p.filter(p.child, MOUSE_PASS);
    p.ui.mouse_motion(ON_CHILD);
    assert_eq!(cursor(&mut p), HSIZE as u32);
    p.filter(p.child, MOUSE_STOP);
    p.ui.mouse_motion([16.0, 16.0]);
    assert_eq!(cursor(&mut p), 0, "a stopping child keeps its own arrow");
}

#[test]
fn a_touch_reaches_the_node_it_started_on_until_it_ends() {
    let mut p = pair();
    let settings = settings_entity(p.ui.registry()).unwrap();
    p.ui.get_mut::<UiSettings>(settings)
        .emulate_mouse_from_touch = false;
    p.ui.touch(0, TouchPhase::Started, ON_CHILD);
    p.ui.touch(0, TouchPhase::Moved, ON_PARENT);
    p.ui.touch(0, TouchPhase::Ended, ON_PARENT);
    p.ui.touch(1, TouchPhase::Moved, ON_PARENT);
    let c = p.child;
    assert_eq!(
        p.inputs(),
        [
            (c, INPUT_TOUCH),
            (c, INPUT_TOUCH),
            (c, INPUT_TOUCH),
            (p.parent, INPUT_TOUCH)
        ]
    );
}

#[test]
fn the_first_finger_drives_the_mouse_and_focuses_like_a_click() {
    let mut p = pair();
    p.ui.get_mut::<UiFocus>(p.child).mode = FOCUS_CLICK;
    p.ui.touch(0, TouchPhase::Started, ON_CHILD);
    let root = p.ui.root;
    assert_eq!(focus_owner(p.ui.registry(), root), Some(p.child));
    assert_eq!(p.ui.hovered(p.child), (true, true));
    let c = p.child;
    assert_eq!(p.inputs(), [(c, INPUT_MOUSE_BUTTON), (c, INPUT_TOUCH)]);
    p.ui.touch(1, TouchPhase::Started, ON_PARENT);
    assert_eq!(
        p.inputs(),
        [(p.parent, INPUT_TOUCH)],
        "a second finger is no mouse"
    );
    p.ui.touch(0, TouchPhase::Ended, ON_CHILD);
    assert_eq!(p.inputs(), [(c, INPUT_MOUSE_BUTTON), (c, INPUT_TOUCH)]);
}

#[test]
fn hiding_the_captured_node_ends_the_capture() {
    let mut p = pair();
    p.ui.mouse_button(ON_CHILD, Left, true);
    p.ui.get_mut::<UiCanvas>(p.child).visible = false;
    p.ui.step();
    p.inputs();
    p.ui.mouse_motion(ON_PARENT);
    assert_eq!(p.inputs(), [(p.parent, INPUT_POINTER_MOVED)]);
}

#[test]
fn simulated_input_takes_the_same_path_and_is_marked_as_the_agents() {
    let mut p = pair();
    p.ui.get_mut::<UiFocus>(p.child).mode = FOCUS_CLICK;
    let events = json!({ "events": [
        { "type": "pointer_moved", "x": 15, "y": 15 },
        { "type": "mouse_button", "button": "Left", "pressed": true },
        { "type": "mouse_button", "button": "Left", "pressed": false }
    ] });
    p.ui.app.invoke("platform.input.simulate", events).unwrap();
    p.ui.input(vec![]);
    let root = p.ui.root;
    assert_eq!(focus_owner(p.ui.registry(), root), Some(p.child));
    let got: Vec<_> =
        p.ui.events()
            .into_iter()
            .map(|(ev, payload)| {
                let kind = p.ui.kind_name(ev.kind);
                let input = (kind == "input").then(|| InputEvent::from_bytes(&payload).cause);
                (
                    kind,
                    ev.source.unwrap(),
                    events::CAUSES[ev.cause as usize],
                    input,
                )
            })
            .collect();
    let c = p.child;
    let agent = Some(INPUT_CAUSE_AGENT);
    assert_eq!(
        got,
        [
            ("mouse_entered".into(), c, "agent", None),
            ("input".into(), c, "agent", agent),
            ("focus_changed".into(), root, "agent", None),
            ("focus_entered".into(), c, "agent", None),
            ("input".into(), c, "agent", agent),
            ("input".into(), c, "agent", agent),
        ]
    );
}

#[test]
fn an_agent_clicks_a_node_at_its_centre() {
    let mut p = pair();
    p.ui.get_mut::<UiFocus>(p.child).mode = FOCUS_CLICK;
    let child = p.child.to_bits();
    let queued =
        p.ui.app
            .invoke("ui.input.click", json!({ "entity": child }))
            .unwrap();
    assert_eq!(queued["at"], json!([20.0, 20.0]));
    p.ui.input(vec![]);
    let root = p.ui.root;
    assert_eq!(focus_owner(p.ui.registry(), root), Some(p.child));
    p.ui.app
        .invoke(
            "ui.input.click",
            json!({ "at": [50, 50], "button": "Right" }),
        )
        .unwrap();
    p.ui.input(vec![]);
    let pa = p.parent;
    let got: Vec<_> = p.inputs().into_iter().filter(|i| i.0 == pa).collect();
    assert_eq!(
        got,
        [
            (pa, INPUT_POINTER_MOVED),
            (pa, INPUT_MOUSE_BUTTON),
            (pa, INPUT_MOUSE_BUTTON)
        ]
    );
}

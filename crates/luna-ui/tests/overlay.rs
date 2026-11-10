//! Overlays: window roots, the overlay manager (stacking, window focus, move / resize / close),
//! modality, popups and their close rules, popup placement, content scale and tooltips, with
//! Godot's expected results.

use luna_ecs::Entity;
use luna_platform::MouseButton::Left;
use luna_platform_module::{PLATFORM, PointerCursor};
use luna_ui::testing::UiTestApp;
use luna_ui::*;

fn add(ui: &mut UiTestApp, parent: Entity, at: [f32; 2], size: [f32; 2]) -> Entity {
    let e = ui.spawn("control", parent);
    set_position(ui.registry(), e, at, false).unwrap();
    set_size(ui.registry(), e, size, false).unwrap();
    e
}

/// A window root of `kind` at `at`, `size` big.
fn window(ui: &mut UiTestApp, kind: &str, at: [f32; 2], size: [f32; 2]) -> Entity {
    let w = spawn(ui.registry(), kind, None).unwrap();
    let win = ui.get_mut::<UiWindow>(w);
    win.position = at;
    win.size = size;
    w
}

#[test]
fn the_black_bars_of_a_letterboxed_window_hide_its_controls() {
    let mut ui = UiTestApp::new();
    ui.step();
    let w = window(&mut ui, "window", [0.0, 0.0], [400.0, 200.0]);
    ui.registry().insert(
        w,
        (UiContentScale {
            size: [200.0, 200.0],
            mode: CONTENT_SCALE_CANVAS_ITEMS,
            aspect: CONTENT_SCALE_ASPECT_KEEP,
            ..UiContentScale::default()
        },),
    );
    let c = add(&mut ui, w, [-50.0, -50.0], [100.0, 100.0]);
    ui.step();
    assert!(!ui.hovered(c).0);
    ui.mouse_motion([110.0, 10.0]);
    assert!(ui.hovered(c).0, "the content starts after the 100 px bar");
    ui.mouse_motion([90.0, 10.0]);
    assert!(!ui.hovered(c).0, "inside the control, but in the bar");
}

/// The screen with a popup holding a 50 × 50 control, shown at (100, 100) and focused.
struct Popup {
    ui: UiTestApp,
    popup: Entity,
    inside: Entity,
}

fn popped() -> Popup {
    let mut ui = UiTestApp::new();
    ui.step();
    let p = spawn(ui.registry(), "popup", None).unwrap();
    let inside = add(&mut ui, p, [0.0, 0.0], [50.0, 50.0]);
    ui.get_mut::<UiMouse>(inside).filter = MOUSE_STOP;
    popup(ui.registry(), p, [100.0, 100.0, 50.0, 50.0]).unwrap();
    ui.step();
    ui.events();
    Popup {
        ui,
        popup: p,
        inside,
    }
}

impl Popup {
    fn visible(&self) -> bool {
        self.ui.get::<UiCanvas>(self.popup).visible
    }

    fn reason(&self) -> u8 {
        self.ui.get::<UiWindowState>(self.popup).hide_reason
    }
}

#[test]
fn opening_a_popup_announces_it_then_focuses_and_shows_it() {
    let mut ui = UiTestApp::new();
    ui.step();
    let root = ui.root;
    let p = spawn(ui.registry(), "popup", None).unwrap();
    ui.step();
    assert!(!ui.get::<UiCanvas>(p).visible, "popups start hidden");
    ui.events();
    popup(ui.registry(), p, [100.0, 100.0, 50.0, 50.0]).unwrap();
    assert_events!(
        ui,
        [
            ("about_to_popup", p),
            ("window_focus_exited", root),
            ("window_focus_entered", p),
            ("visibility_changed", p)
        ]
    );
    assert_eq!(focused_window(ui.registry()), Some(p));
}

#[test]
fn an_outside_click_closes_a_popup_with_popup_hidden_before_visibility_changed() {
    let mut s = popped();
    let (p, root) = (s.popup, s.ui.root);
    s.ui.click([500.0, 500.0]);
    assert!(!s.visible());
    assert_eq!(s.reason(), HIDE_REASON_UNFOCUSED);
    assert_events!(
        s.ui,
        [
            ("window_focus_exited", p),
            ("window_focus_entered", root),
            ("popup_hidden", p),
            ("visibility_changed", p)
        ]
    );
    assert_eq!(focused_window(s.ui.registry()), None);
}

#[test]
fn a_click_inside_a_popup_keeps_it_open() {
    let mut s = popped();
    s.ui.click([110.0, 110.0]);
    assert!(s.visible());
    assert!(s.ui.hovered(s.inside).0);
}

#[test]
fn escape_closes_the_focused_popup_as_canceled() {
    let mut s = popped();
    s.ui.action("ui_cancel");
    assert!(!s.visible());
    assert_eq!(s.reason(), HIDE_REASON_CANCELED);
    let p = s.popup;
    assert_events!(s.ui, [("popup_hidden", p), ("visibility_changed", p)]);
}

#[test]
fn hiding_a_popup_from_code_reports_it_canceled_at_once() {
    let mut s = popped();
    let (p, root) = (s.popup, s.ui.root);
    hide_window(s.ui.registry(), p).unwrap();
    assert!(!s.visible());
    assert_eq!(s.reason(), HIDE_REASON_CANCELED);
    assert_events!(
        s.ui,
        [
            ("window_focus_exited", p),
            ("window_focus_entered", root),
            ("popup_hidden", p),
            ("visibility_changed", p)
        ]
    );
}

#[test]
fn a_popup_closes_when_its_parent_window_takes_the_focus() {
    let mut ui = UiTestApp::new();
    ui.step();
    let w = window(&mut ui, "window", [300.0, 300.0], [200.0, 200.0]);
    let opener = add(&mut ui, w, [0.0, 0.0], [10.0, 10.0]);
    let p = spawn(ui.registry(), "popup", None).unwrap();
    ui.get_mut::<UiWindow>(p).owner = Some(opener);
    ui.step();
    popup(ui.registry(), p, [10.0, 10.0, 50.0, 50.0]).unwrap();
    ui.step();
    assert_eq!(parent_window(ui.registry(), p), Some(w));
    ui.click([400.0, 400.0]);
    assert!(!ui.get::<UiCanvas>(p).visible);
    assert_eq!(focused_window(ui.registry()), Some(w));
}

#[test]
fn a_window_takes_the_theme_of_its_owner() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let theme = style::spawn_theme(ui.registry());
    let wide = style::ThemeValue::Constant(42);
    style::set_item(ui.registry(), theme, "separation", "BoxContainer", wide).unwrap();
    let opener = add(&mut ui, root, [0.0, 0.0], [10.0, 10.0]);
    ui.get_mut::<UiStyle>(opener).theme = Some(theme);
    let p = spawn(ui.registry(), "popup", None).unwrap();
    ui.get_mut::<UiWindow>(p).owner = Some(opener);
    let b = ui.spawn("vbox", p);
    ui.step();
    let sep = style::value(ui.registry(), b, style::DATA_CONSTANT, "separation");
    assert_eq!(sep.int(), 42);
}

#[test]
fn a_popup_moves_inside_the_screen() {
    let mut ui = UiTestApp::new();
    ui.step();
    let p = spawn(ui.registry(), "popup", None).unwrap();
    popup(ui.registry(), p, [1900.0, 1070.0, 100.0, 50.0]).unwrap();
    ui.step();
    let win = ui.get::<UiWindow>(p);
    assert_eq!((win.position, win.size), ([1820.0, 1030.0], [100.0, 50.0]));
    assert_eq!(ui.get::<UiRoot>(p).size, [100.0, 50.0]);
}

#[test]
fn a_window_wrapping_its_controls_grows_to_their_minimum() {
    let mut ui = UiTestApp::new();
    ui.step();
    let p = spawn(ui.registry(), "popup", None).unwrap();
    let c = add(&mut ui, p, [10.0, 20.0], [0.0, 0.0]);
    ui.place(c).min_size = [200.0, 100.0];
    popup(ui.registry(), p, [0.0, 0.0, 0.0, 0.0]).unwrap();
    ui.step();
    assert_eq!(ui.get::<UiWindow>(p).size, [210.0, 120.0]);
    assert_eq!(
        ui.size(p),
        [210.0, 120.0],
        "laid out in the frame it opened"
    );
}

#[test]
fn a_popup_panel_wraps_its_content_and_panel() {
    let mut ui = UiTestApp::new();
    ui.step();
    let p = spawn(ui.registry(), "popup_panel", None).unwrap();
    let c = ui.spawn("control", p);
    ui.place(c).min_size = [200.0, 100.0];
    popup(ui.registry(), p, [0.0, 0.0, 0.0, 0.0]).unwrap();
    ui.step();
    let size = ui.get::<UiWindow>(p).size;
    let panel = style::value(ui.registry(), p, style::DATA_STYLEBOX, "panel").entity();
    let min = style::StyleBox::get(ui.registry(), panel.unwrap())
        .unwrap()
        .min_size();
    assert_eq!(size, [200.0 + min[0], 100.0 + min[1]]);
    assert_eq!(ui.size(c), [200.0, 100.0]);
}

#[test]
fn centred_popups_follow_godots_sizes() {
    let mut ui = UiTestApp::new();
    ui.step();
    let p = spawn(ui.registry(), "popup", None).unwrap();
    let rect = |ui: &UiTestApp| {
        let w = ui.get::<UiWindow>(p);
        [w.position[0], w.position[1], w.size[0], w.size[1]]
    };
    popup_centered(ui.registry(), p, [300.0, 200.0]).unwrap();
    ui.step();
    assert_eq!(rect(&ui), [810.0, 440.0, 300.0, 200.0]);
    popup_centered_ratio(ui.registry(), p, 0.5).unwrap();
    ui.step();
    assert_eq!(rect(&ui), [480.0, 270.0, 960.0, 540.0]);
    popup_centered_clamped(ui.registry(), p, [2000.0, 300.0], 0.75).unwrap();
    ui.step();
    assert_eq!(rect(&ui), [240.0, 390.0, 1440.0, 300.0]);
    assert!(popup_centered_ratio(ui.registry(), p, 0.0).is_err());
}

#[test]
fn a_shown_window_stacks_above_and_a_click_raises_the_other() {
    let mut ui = UiTestApp::new();
    ui.step();
    let a = window(&mut ui, "window", [100.0, 100.0], [100.0, 100.0]);
    ui.step();
    let b = window(&mut ui, "window", [150.0, 150.0], [100.0, 100.0]);
    ui.step();
    let layer = |ui: &UiTestApp, w| ui.get::<UiRoot>(w).layer;
    assert!(layer(&ui, b) > layer(&ui, a));
    assert!(layer(&ui, a) >= WINDOW_LAYER);
    assert_eq!(focused_window(ui.registry()), Some(b));
    ui.events();
    ui.click([110.0, 110.0]);
    assert!(layer(&ui, a) > layer(&ui, b));
    assert_events!(
        ui,
        [("window_focus_exited", b), ("window_focus_entered", a)]
    );
}

#[test]
fn an_always_on_top_window_stays_above_a_raised_one() {
    let mut ui = UiTestApp::new();
    ui.step();
    let top = window(&mut ui, "window", [100.0, 100.0], [100.0, 100.0]);
    ui.get_mut::<UiWindow>(top).flags |= WINDOW_ALWAYS_ON_TOP;
    ui.step();
    let other = window(&mut ui, "window", [400.0, 400.0], [100.0, 100.0]);
    ui.step();
    assert!(ui.get::<UiRoot>(top).layer > ui.get::<UiRoot>(other).layer);
}

/// The screen with a focusable control and an exclusive window it owns.
struct Modal {
    ui: UiTestApp,
    behind: Entity,
    dialog: Entity,
}

fn modal() -> Modal {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let behind = add(&mut ui, root, [0.0, 0.0], [50.0, 50.0]);
    ui.get_mut::<UiFocus>(behind).mode = FOCUS_ALL;
    ui.registry().insert(behind, (UiInputLog {},));
    ui.step();
    let dialog = window(&mut ui, "window", [500.0, 500.0], [100.0, 100.0]);
    let win = ui.get_mut::<UiWindow>(dialog);
    win.exclusive = true;
    win.owner = Some(behind);
    ui.step();
    ui.events();
    Modal { ui, behind, dialog }
}

#[test]
fn an_exclusive_window_blocks_the_input_of_its_parent() {
    let mut m = modal();
    let root = m.ui.root;
    assert!(blocked(m.ui.registry(), root));
    m.ui.click([10.0, 10.0]);
    assert!(m.ui.take(&["input"]).is_empty(), "the screen gets no input");
    assert_eq!(focus_owner(m.ui.registry(), root), None);
    assert!(m.ui.hovered(m.behind).0, "hover still follows the pointer");
    hide_window(m.ui.registry(), m.dialog).unwrap();
    m.ui.click([10.0, 10.0]);
    assert!(!m.ui.take(&["input"]).is_empty());
}

#[test]
fn a_blocked_window_ignores_close_requests() {
    let mut ui = UiTestApp::new();
    ui.step();
    let parent = window(&mut ui, "window", [100.0, 100.0], [300.0, 300.0]);
    let opener = add(&mut ui, parent, [0.0, 0.0], [10.0, 10.0]);
    let child = window(&mut ui, "window", [150.0, 150.0], [100.0, 100.0]);
    ui.get_mut::<UiWindow>(child).owner = Some(opener);
    ui.get_mut::<UiWindow>(child).exclusive = true;
    ui.step();
    ui.events();
    request_close(ui.registry(), parent, events::CAUSE_API);
    assert_events!(ui, "close_requested", []);
    hide_window(ui.registry(), child).unwrap();
    request_close(ui.registry(), parent, events::CAUSE_API);
    assert_events!(ui, "close_requested", [parent]);
}

#[test]
fn an_exclusive_child_stacks_just_above_its_parent() {
    let mut ui = UiTestApp::new();
    ui.step();
    let parent = window(&mut ui, "window", [100.0, 100.0], [300.0, 300.0]);
    let opener = add(&mut ui, parent, [0.0, 0.0], [10.0, 10.0]);
    let child = window(&mut ui, "window", [150.0, 150.0], [100.0, 100.0]);
    ui.get_mut::<UiWindow>(child).owner = Some(opener);
    ui.get_mut::<UiWindow>(child).exclusive = true;
    let other = window(&mut ui, "window", [900.0, 100.0], [100.0, 100.0]);
    ui.step();
    raise(ui.registry(), parent);
    let layer = |ui: &UiTestApp, w| ui.get::<UiRoot>(w).layer;
    assert_eq!(layer(&ui, child), layer(&ui, parent) + 1);
    assert!(layer(&ui, parent) > layer(&ui, other));
}

/// A decorated window at (100, 100), 100 × 100: its title bar spans y 64 to 100.
fn decorated() -> (UiTestApp, Entity) {
    let mut ui = UiTestApp::new();
    ui.step();
    let w = window(&mut ui, "window", [100.0, 100.0], [100.0, 100.0]);
    ui.step();
    ui.events();
    (ui, w)
}

#[test]
fn dragging_the_title_bar_moves_the_window() {
    let (mut ui, w) = decorated();
    ui.mouse_button([130.0, 80.0], Left, true);
    ui.mouse_motion([180.0, 100.0]);
    ui.mouse_button([180.0, 100.0], Left, false);
    assert_eq!(ui.get::<UiWindow>(w).position, [150.0, 120.0]);
    assert_eq!(ui.get::<UiGlobal>(w).xform[4..], [150.0, 120.0]);
}

#[test]
fn releasing_on_the_close_button_requests_closing() {
    let (mut ui, w) = decorated();
    // The close icon's corner is (size − 18, −24) from the window's.
    let on_close = [100.0 + 100.0 - 18.0 + 2.0, 100.0 - 24.0 + 2.0];
    ui.mouse_button(on_close, Left, true);
    assert!(ui.get::<UiWindowState>(w).close_pressed);
    ui.mouse_motion([20.0, 20.0]);
    let pressed = ui.get::<UiWindowState>(w).close_pressed;
    assert!(!pressed, "the pointer left the button");
    ui.mouse_motion(on_close);
    ui.mouse_button(on_close, Left, false);
    assert_events!(ui, "close_requested", [w]);
    assert!(ui.get::<UiCanvas>(w).visible, "a window stays until hidden");
}

#[test]
fn dragging_a_resize_margin_resizes_the_window() {
    let (mut ui, w) = decorated();
    ui.mouse_motion([202.0, 150.0]);
    let platform = ui.registry().find_singleton(PLATFORM).unwrap();
    assert_eq!(
        ui.get::<PointerCursor>(platform).shape,
        10,
        "horizontal resize"
    );
    ui.mouse_button([202.0, 150.0], Left, true);
    ui.mouse_motion([232.0, 150.0]);
    ui.mouse_button([232.0, 150.0], Left, false);
    let win = ui.get::<UiWindow>(w);
    assert_eq!((win.position, win.size), ([100.0, 100.0], [130.0, 100.0]));
}

#[test]
fn the_safe_rect_of_a_window_is_dropped_when_it_hides() {
    let mut ui = UiTestApp::new();
    let w = spawn(ui.registry(), "window", None).unwrap();
    ui.step();
    set_popup_safe_rect(ui.registry(), w, [10.0, 10.0, 10.0, 10.0]).unwrap();
    assert_eq!(popup_safe_rect(ui.registry(), w), [10.0, 10.0, 10.0, 10.0]);
    hide_window(ui.registry(), w).unwrap();
    assert_eq!(popup_safe_rect(ui.registry(), w), [0.0; 4]);
    assert!(set_popup_safe_rect(ui.registry(), w, [1.0; 4]).is_err());
}

#[test]
fn a_window_reports_the_pointer_entering_and_leaving_its_content() {
    let (mut ui, w) = decorated();
    ui.mouse_motion([150.0, 150.0]);
    assert_events!(ui, "window_mouse_entered", [w]);
    assert_events!(ui, "window_mouse_exited", []);
    ui.mouse_motion([500.0, 500.0]);
    assert_events!(ui, "window_mouse_entered", []);
    assert_events!(ui, "window_mouse_exited", [w]);
}

/// Godot's drag scene with an embedded window: a source `a` (0, 0, 30 × 30) and a target `d`
/// (20, 20, 30 × 30) on the screen; a window at (50, 200), 100 × 100, holding a source at
/// (10, 10, 10 × 10) and a target at (30, 30, 20 × 20). Sources carry `item` payloads.
struct Embedded {
    ui: UiTestApp,
    a: Entity,
    d: Entity,
    window_source: Entity,
    window_target: Entity,
}

const ON_A: [f32; 2] = [5.0, 5.0];
const ON_D: [f32; 2] = [35.0, 35.0];
const ON_WINDOW_SOURCE: [f32; 2] = [65.0, 215.0];
const ON_WINDOW_TARGET: [f32; 2] = [85.0, 235.0];
const CAN_DROP: u32 = 7;

fn embedded() -> Embedded {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let item = ui.registry().intern("item").0;
    let source = |ui: &mut UiTestApp, e: Entity| {
        let preview = None;
        ui.registry().insert(
            e,
            (UiDragSource {
                kind: item,
                preview,
            },),
        );
        let blob = ui.registry().register_blob(DRAG_DATA);
        ui.registry().set_blob(e, blob, b"Drag Data".to_vec());
    };
    let target = |ui: &mut UiTestApp, e: Entity| {
        let kinds = [item, 0, 0, 0];
        let area = [0.0; 4];
        ui.registry().insert(e, (UiDropTarget { kinds, area },));
    };
    let a = add(&mut ui, root, [0.0, 0.0], [30.0, 30.0]);
    source(&mut ui, a);
    let d = add(&mut ui, root, [20.0, 20.0], [30.0, 30.0]);
    target(&mut ui, d);
    let w = window(&mut ui, "window", [50.0, 200.0], [100.0, 100.0]);
    let window_source = add(&mut ui, w, [10.0, 10.0], [10.0, 10.0]);
    source(&mut ui, window_source);
    let window_target = add(&mut ui, w, [30.0, 30.0], [20.0, 20.0]);
    target(&mut ui, window_target);
    ui.step();
    ui.events();
    Embedded {
        ui,
        a,
        d,
        window_source,
        window_target,
    }
}

impl Embedded {
    fn cursor(&mut self) -> u32 {
        let platform = self.ui.registry().find_singleton(PLATFORM).unwrap();
        self.ui.get::<PointerCursor>(platform).shape
    }

    /// Drags from `from` to `to` and drops there; returns the drops (target, source).
    fn drag(&mut self, from: [f32; 2], to: [f32; 2]) -> Vec<(Entity, Option<Entity>)> {
        self.ui.mouse_button(from, Left, true);
        self.ui.mouse_motion([from[0] + 11.0, from[1]]);
        assert!(dragging(self.ui.registry()));
        self.ui.mouse_motion(to);
        assert_eq!(self.cursor(), CAN_DROP);
        self.ui.mouse_button(to, Left, false);
        let evs = self.ui.events();
        let dropped = evs
            .into_iter()
            .filter(|(ev, _)| self.ui.kind_name(ev.kind) == "dropped");
        dropped
            .map(|(ev, _)| (ev.source.unwrap(), ev.other))
            .collect()
    }
}

#[test]
fn a_drag_drops_on_a_target_in_an_embedded_window() {
    let mut s = embedded();
    let (a, t) = (s.a, s.window_target);
    assert_eq!(s.drag(ON_A, ON_WINDOW_TARGET), [(t, Some(a))]);
}

#[test]
fn a_drag_from_an_embedded_window_drops_on_the_screen() {
    let mut s = embedded();
    let (from, d) = (s.window_source, s.d);
    assert_eq!(s.drag(ON_WINDOW_SOURCE, ON_D), [(d, Some(from))]);
}

#[test]
fn keys_go_to_the_focus_owner_of_the_focused_window() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let on_screen = add(&mut ui, root, [0.0, 0.0], [50.0, 50.0]);
    let w = window(&mut ui, "window", [300.0, 300.0], [100.0, 100.0]);
    let in_window = add(&mut ui, w, [0.0, 0.0], [50.0, 50.0]);
    for e in [on_screen, in_window] {
        ui.get_mut::<UiFocus>(e).mode = FOCUS_ALL;
        ui.registry().insert(e, (UiInputLog {},));
    }
    ui.step();
    grab_focus(ui.registry(), on_screen).unwrap();
    grab_focus(ui.registry(), in_window).unwrap();
    let owner = focus_owner(ui.registry(), root);
    assert_eq!(owner, Some(on_screen), "windows keep their own owner");
    ui.events();
    ui.key("a", true);
    assert_events!(ui, "input", [in_window]);
    ui.click([500.0, 10.0]);
    ui.events();
    ui.key("a", true);
    assert_events!(ui, "input", [on_screen]);
}

/// A screen node at `at`, 50 × 50, with the tooltip `Hello`; tooltips show at once.
fn tooltip_scene(at: [f32; 2]) -> (UiTestApp, Entity) {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let s = settings_entity(ui.registry()).unwrap();
    ui.get_mut::<UiSettings>(s).tooltip_delay = 0.0;
    let node = add(&mut ui, root, at, [50.0, 50.0]);
    let blob = ui.registry().register_blob(TOOLTIP_BLOB);
    ui.registry().set_blob(node, blob, b"  Hello ".to_vec());
    ui.step();
    (ui, node)
}

/// The shown tooltip window and its label's text.
fn tooltip(ui: &mut UiTestApp) -> Option<(Entity, String)> {
    let w = windows(ui.registry())
        .into_iter()
        .find(|&w| ui.get::<UiWindow>(w).flags & WINDOW_MOUSE_PASSTHROUGH != 0)?;
    let label = tree::children(ui.registry(), w)[0];
    let blob = ui.registry().register_blob(text::TEXT_BLOB);
    let text = ui.registry().blob(label, blob).unwrap().to_vec();
    Some((w, String::from_utf8(text).unwrap()))
}

#[test]
fn resting_on_a_node_shows_its_tooltip_at_the_pointer() {
    let (mut ui, _) = tooltip_scene([100.0, 100.0]);
    ui.mouse_motion([110.0, 110.0]);
    let (w, text) = tooltip(&mut ui).expect("a tooltip");
    assert_eq!(text, "Hello");
    let win = ui.get::<UiWindow>(w);
    assert_eq!(win.position, [120.0, 120.0]);
    assert!(win.size[0] > 1.0 && win.size[1] > 1.0, "sized to its label");
    assert_eq!(
        focused_window(ui.registry()),
        None,
        "a tooltip takes no focus"
    );
    let panel = ui.registry().intern("TooltipPanel").0;
    assert_eq!(ui.get::<UiStyle>(w).variation, panel);
}

#[test]
fn a_tooltip_at_the_right_edge_opens_left_of_the_pointer() {
    let (mut ui, _) = tooltip_scene([1880.0, 100.0]);
    ui.mouse_motion([1910.0, 110.0]);
    let (w, _) = tooltip(&mut ui).expect("a tooltip");
    let win = ui.get::<UiWindow>(w);
    assert_eq!(win.position[0], 1910.0 - win.size[0] - 10.0);
}

#[test]
fn a_press_closes_a_tooltip_and_a_node_without_text_shows_none() {
    let (mut ui, _) = tooltip_scene([100.0, 100.0]);
    ui.mouse_motion([110.0, 110.0]);
    assert!(tooltip(&mut ui).is_some());
    ui.mouse_button([110.0, 110.0], Left, true);
    assert!(tooltip(&mut ui).is_none());
    ui.mouse_button([110.0, 110.0], Left, false);
    ui.mouse_motion([500.0, 500.0]);
    assert!(tooltip(&mut ui).is_none());
}

#[test]
fn escape_closes_a_tooltip_and_goes_no_further() {
    let (mut ui, node) = tooltip_scene([100.0, 100.0]);
    ui.get_mut::<UiFocus>(node).mode = FOCUS_ALL;
    ui.registry().insert(node, (UiInputLog {},));
    grab_focus(ui.registry(), node).unwrap();
    ui.mouse_motion([110.0, 110.0]);
    assert!(tooltip(&mut ui).is_some());
    ui.events();
    ui.action("ui_cancel");
    assert!(tooltip(&mut ui).is_none());
    assert_events!(ui, "input", []);
}

#[test]
fn any_module_opens_and_hides_windows_through_the_window_table() {
    let mut ui = UiTestApp::new();
    ui.step();
    let p = spawn(ui.registry(), "popup", None).unwrap();
    let api = ui.app.api(window_api::NAME).unwrap();
    let w = &mut ui.app.registry;
    let rect = PopupRect {
        window: Some(p),
        rect: [10.0, 20.0, 30.0, 40.0],
    };
    window_api::popup(&api, &mut *w, &rect).unwrap();
    assert_eq!(focused_window(w), Some(p));
    let bad = PopupCentered {
        window: Some(p),
        size: [0.0; 2],
        ratio: 2.0,
    };
    let err = window_api::popup_centered_ratio(&api, &mut *w, &bad).err();
    assert_eq!(err, Some(luna_abi::status::INVALID));
    ui.step();
    let win = ui.get::<UiWindow>(p);
    assert_eq!((win.position, win.size), ([10.0, 20.0], [30.0, 40.0]));
    let w = &mut ui.app.registry;
    let node = WindowNode { window: Some(p) };
    window_api::hide(&api, &mut *w, &node).unwrap();
    assert!(!w.get::<UiCanvas>(p).unwrap().visible);
    let stray = WindowNode {
        window: Some(w.spawn_empty()),
    };
    let missing = window_api::grab_focus(&api, &mut *w, &stray).err();
    assert_eq!(missing, Some(luna_abi::status::NOT_FOUND));
}

#[test]
fn a_decorated_window_draws_its_border_and_close_button() {
    let (mut ui, w) = decorated();
    let p = spawn(ui.registry(), "popup", None).unwrap();
    popup(ui.registry(), p, [400.0, 400.0, 50.0, 50.0]).unwrap();
    ui.step();
    let blob = ui.registry().register_blob(draw::DRAW_BLOB);
    let decor = ui.registry().blob(w, blob).map(<[u8]>::to_vec);
    assert!(decor.is_some_and(|b| !b.is_empty()));
    assert!(
        ui.registry().blob(p, blob).is_none(),
        "popups are borderless"
    );
}

#[test]
fn content_scale_follows_godots_stretch_modes() {
    let keep = UiContentScale {
        size: [200.0, 200.0],
        mode: CONTENT_SCALE_VIEWPORT,
        aspect: CONTENT_SCALE_ASPECT_KEEP,
        ..UiContentScale::default()
    };
    // A wide surface letterboxes the content in the middle.
    let scaled = content_scale(&keep, [400.0, 200.0]);
    assert_eq!(scaled, ([200.0, 200.0], [1.0, 0.0, 0.0, 1.0, 100.0, 0.0]));
    // Expand widens the content instead.
    let expand = UiContentScale {
        aspect: CONTENT_SCALE_ASPECT_EXPAND,
        mode: CONTENT_SCALE_CANVAS_ITEMS,
        ..keep
    };
    let scaled = content_scale(&expand, [800.0, 400.0]);
    assert_eq!(scaled, ([400.0, 200.0], [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]));
    // Integer stretch scales by whole steps and centres the rest.
    let integer = UiContentScale {
        stretch: CONTENT_SCALE_STRETCH_INTEGER,
        ..keep
    };
    let scaled = content_scale(&integer, [500.0, 500.0]);
    assert_eq!(scaled, ([200.0, 200.0], [2.0, 0.0, 0.0, 2.0, 50.0, 50.0]));
    // Without a content size the factor alone scales.
    let factor = UiContentScale {
        factor: 2.0,
        ..UiContentScale::default()
    };
    let scaled = content_scale(&factor, [400.0, 200.0]);
    assert_eq!(scaled, ([200.0, 100.0], [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]));
}

#[test]
fn a_letterboxed_screen_maps_the_pointer_into_its_content() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    ui.registry().insert(
        root,
        (UiContentScale {
            size: [960.0, 960.0],
            mode: CONTENT_SCALE_CANVAS_ITEMS,
            aspect: CONTENT_SCALE_ASPECT_KEEP,
            ..UiContentScale::default()
        },),
    );
    let c = add(&mut ui, root, [0.0, 0.0], [100.0, 100.0]);
    ui.step();
    assert_eq!(ui.size(root), [960.0, 960.0]);
    // The content is 1080 wide from x 420, at 1080 / 960 = 1.125 per unit.
    ui.mouse_motion([420.0 + 112.0, 10.0]);
    assert!(ui.hovered(c).0);
    ui.mouse_motion([410.0, 10.0]);
    assert!(!ui.hovered(c).0, "the bar holds no node");
}

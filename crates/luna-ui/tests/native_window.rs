//! Native windows: a window root shown as its own OS window where the platform opens them
//! (`force_native`, or every window with `embed_subwindows` off), drawn into its own texture,
//! receiving the input of that OS window; embedded where the platform opens none (the web).

use luna_ecs::Entity;
use luna_platform::InputEvent;
use luna_platform::MouseButton::Left;
use luna_platform_module::{
    NATIVE_BORDERLESS, NATIVE_POPUP, NATIVE_RESIZABLE, NativeWindow, Window,
};
use luna_renderer::{
    Backend, GpuTexture, RendererConfig, RendererModule, Target, UiDrawData, UiDrawList,
};
use luna_ui::draw::{DrawList, set_draw};
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// The harness with a platform that opens native windows.
fn native_ui() -> UiTestApp {
    let mut ui = UiTestApp::new();
    let services = luna_platform_module::services(ui.registry()).unwrap();
    services.emulate_native_windows(1.0);
    ui.input(vec![]);
    ui
}

fn add(ui: &mut UiTestApp, parent: Entity, at: [f32; 2], size: [f32; 2]) -> Entity {
    let e = ui.spawn("control", parent);
    set_position(ui.registry(), e, at, false).unwrap();
    set_size(ui.registry(), e, size, false).unwrap();
    e
}

/// A forced-native popup holding a 50 × 50 control at (10, 10) that logs its input, popped up
/// at (100, 100), 80 × 60.
struct Popup {
    ui: UiTestApp,
    popup: Entity,
    inside: Entity,
}

fn popped(mut ui: UiTestApp) -> Popup {
    let p = spawn(ui.registry(), "popup", None).unwrap();
    ui.get_mut::<UiWindow>(p).force_native = true;
    let inside = add(&mut ui, p, [10.0, 10.0], [50.0, 50.0]);
    ui.get_mut::<UiMouse>(inside).filter = MOUSE_STOP;
    ui.registry().insert(inside, (UiInputLog {},));
    popup(ui.registry(), p, [100.0, 100.0, 80.0, 60.0]).unwrap();
    ui.input(vec![]);
    ui.events();
    Popup {
        ui,
        popup: p,
        inside,
    }
}

/// `events` as the native window `w` sends them.
fn from(w: Entity, events: Vec<InputEvent>) -> Vec<InputEvent> {
    let mut all = vec![InputEvent::Window {
        window: w.to_bits(),
    }];
    all.extend(events);
    all
}

fn press(x: f32, y: f32) -> Vec<InputEvent> {
    vec![
        InputEvent::PointerMoved { x, y },
        InputEvent::MouseButton {
            button: Left,
            pressed: true,
        },
    ]
}

fn inputs(ui: &mut UiTestApp, e: Entity) -> usize {
    ui.take(&["input"]).iter().filter(|(_, s)| *s == e).count()
}

#[test]
fn a_forced_native_popup_opens_an_os_window_and_draws_into_its_own_texture() {
    let Popup {
        mut ui, popup: p, ..
    } = popped(native_ui());
    let n = ui.get::<NativeWindow>(p);
    assert_eq!((n.position, n.size), ([100.0, 100.0], [80.0, 60.0]));
    assert_eq!(
        n.flags & (NATIVE_POPUP | NATIVE_BORDERLESS | NATIVE_RESIZABLE),
        NATIVE_POPUP | NATIVE_BORDERLESS
    );
    let root = ui.get::<UiRoot>(p);
    assert_eq!(root.target, n.present);
    let t = ui.get::<GpuTexture>(root.target.unwrap());
    assert_eq!((t.width, t.height), (80, 60));
    ui.input(vec![]);
    let w = ui.get::<Window>(p);
    assert_eq!([w.width, w.height], [80.0, 60.0], "the platform opened it");
}

#[test]
fn a_native_window_draws_in_its_own_pixels_into_its_texture() {
    let mut ui = native_ui();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 64,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    ui.app.add_module(RendererModule::new(config)).unwrap();
    let Popup {
        mut ui,
        popup: p,
        inside,
    } = popped(ui);
    let mut l = DrawList::new();
    l.rect([0.0, 0.0, 4.0, 4.0], [1.0; 4], true, -1.0, false);
    set_draw(ui.registry(), inside, &l);
    ui.input(vec![]);
    let list = ui.get::<UiDrawList>(p);
    assert_eq!(list.target, ui.get::<UiRoot>(p).target);
    let data = UiDrawData::read(&ui.app.registry, p);
    let prim = data.prims[data.order[0] as usize];
    let origin = data.xforms[prim.xform as usize].origin;
    assert_eq!(origin, [10.0, 10.0], "from the window's top-left corner");
}

#[test]
fn without_native_windows_a_forced_native_popup_stays_embedded() {
    let Popup {
        ui,
        popup: p,
        inside,
    } = popped(UiTestApp::new());
    assert!(ui.app.registry.get::<NativeWindow>(p).is_none());
    assert!(ui.get::<UiRoot>(p).target.is_none());
    let origin = ui.get::<UiGlobal>(inside).xform;
    assert_eq!([origin[4], origin[5]], [110.0, 110.0]);
}

#[test]
fn input_from_the_native_window_reaches_its_nodes_and_none_from_the_main_window() {
    let Popup {
        mut ui,
        popup: p,
        inside,
    } = popped(native_ui());
    ui.input(from(p, press(20.0, 20.0)));
    assert_eq!(inputs(&mut ui, inside), 2, "the move and the press");
    assert!(ui.get::<UiCanvas>(p).visible);
    ui.input(from(
        p,
        vec![InputEvent::MouseButton {
            button: Left,
            pressed: false,
        }],
    ));
    ui.events();
    // The popup's rect on the screen is no part of it: a press there is outside the popup.
    ui.input(press(120.0, 120.0));
    assert_eq!(inputs(&mut ui, inside), 0);
    ui.input(vec![]);
    assert!(!ui.get::<UiCanvas>(p).visible, "an outside press closes it");
    assert_eq!(
        ui.get::<UiWindowState>(p).hide_reason,
        HIDE_REASON_UNFOCUSED
    );
}

#[test]
fn hiding_a_native_window_closes_its_os_window() {
    let Popup {
        mut ui, popup: p, ..
    } = popped(native_ui());
    let texture = ui.get::<UiRoot>(p).target.unwrap();
    hide_window(ui.registry(), p).unwrap();
    ui.input(vec![]);
    assert!(ui.app.registry.get::<NativeWindow>(p).is_none());
    assert!(ui.get::<UiRoot>(p).target.is_none());
    assert!(!ui.app.registry.contains(texture));
}

#[test]
fn keys_from_a_native_window_go_to_its_focus_owner() {
    let mut ui = native_ui();
    let w = spawn(ui.registry(), "window", None).unwrap();
    ui.get_mut::<UiWindow>(w).force_native = true;
    let field = add(&mut ui, w, [0.0, 0.0], [50.0, 20.0]);
    ui.get_mut::<UiFocus>(field).mode = FOCUS_ALL;
    ui.registry().insert(field, (UiInputLog {},));
    ui.input(vec![]);
    grab_focus(ui.registry(), field).unwrap();
    // An embedded window shown later holds the window focus.
    let other = spawn(ui.registry(), "window", None).unwrap();
    ui.input(vec![]);
    assert_eq!(focused_window(&ui.app.registry), Some(other));
    ui.events();
    let key = InputEvent::Text { text: "a".into() };
    ui.input(from(w, vec![key]));
    assert_eq!(inputs(&mut ui, field), 1);
}

#[test]
fn the_os_close_button_requests_the_close() {
    let mut ui = native_ui();
    let w = spawn(ui.registry(), "window", None).unwrap();
    ui.get_mut::<UiWindow>(w).force_native = true;
    ui.input(vec![]);
    assert!(ui.get::<NativeWindow>(w).flags & NATIVE_RESIZABLE != 0);
    ui.events();
    ui.input(from(w, vec![InputEvent::CloseRequested]));
    assert_eq!(
        ui.take(&["close_requested"]),
        vec![("close_requested".into(), w)]
    );
}

#[test]
fn losing_the_app_focus_closes_a_native_popup() {
    let Popup {
        mut ui, popup: p, ..
    } = popped(native_ui());
    ui.input(from(p, vec![InputEvent::FocusLost]));
    ui.input(vec![]);
    assert!(!ui.get::<UiCanvas>(p).visible);
}

#[test]
fn with_embedding_off_every_window_but_a_pass_through_one_is_native() {
    let mut ui = native_ui();
    let s = settings_entity(ui.registry()).unwrap();
    ui.get_mut::<UiSettings>(s).embed_subwindows = false;
    let w = spawn(ui.registry(), "window", None).unwrap();
    let through = spawn(ui.registry(), "window", None).unwrap();
    ui.get_mut::<UiWindow>(through).flags |= WINDOW_MOUSE_PASSTHROUGH;
    ui.input(vec![]);
    assert!(ui.app.registry.get::<NativeWindow>(w).is_some());
    assert!(ui.app.registry.get::<NativeWindow>(through).is_none());
}

#[test]
fn a_native_window_the_os_resized_takes_the_new_size() {
    let mut ui = native_ui();
    let w = spawn(ui.registry(), "window", None).unwrap();
    ui.get_mut::<UiWindow>(w).force_native = true;
    ui.input(vec![]);
    ui.input(vec![]);
    let resized = Window {
        width: 300.0,
        height: 200.0,
        scale: 1.0,
    };
    // As `luna.platform` writes it when the user drags the OS window's border.
    ui.registry().insert(w, (resized,));
    ui.step();
    assert_eq!(ui.get::<UiWindow>(w).size, [300.0, 200.0]);
    assert_eq!(ui.get::<NativeWindow>(w).size, [300.0, 200.0]);
}

#[test]
fn an_os_resize_before_the_first_frame_after_loading_is_not_lost() {
    let mut ui = native_ui();
    let w = spawn(ui.registry(), "window", None).unwrap();
    ui.get_mut::<UiWindow>(w).force_native = true;
    ui.input(vec![]);
    ui.input(vec![]);
    ui.app.reload_module(UI).unwrap();
    let resized = Window {
        width: 300.0,
        height: 200.0,
        scale: 1.0,
    };
    ui.registry().insert(w, (resized,));
    ui.step();
    assert_eq!(ui.get::<UiWindow>(w).size, [300.0, 200.0]);
}

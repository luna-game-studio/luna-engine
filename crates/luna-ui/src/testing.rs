//! `UiTestApp`: a headless App with `luna.ui`, `luna.platform` and a 1920 × 1080 screen at
//! scale 1, the harness UI tests (and Godot's ported tests) run in, and
//! [`assert_events!`](crate::assert_events).

use luna_app::App;
use luna_ecs::{Component, Entity, EventCursor, Registry};
use luna_platform::winit::keyboard::NativeKey;
use luna_platform::{
    Binding, InputEvent, Instant, Key, KeyCode, KeyInput, KeyMods, Modifiers, MouseButton, Time,
    TouchPhase,
};
use luna_platform_module::{PlatformFrame, PlatformModule};

use crate::*;

#[doc(hidden)]
pub use luna_ecs::Entity as __Entity;

/// How long a frame of input lasts on the harness's clock, in seconds: a frame at 60 Hz.
pub const FRAME_SECS: f64 = 1.0 / 60.0;

pub struct UiTestApp {
    pub app: App,
    /// The screen root.
    pub root: Entity,
    cursor: EventCursor,
    /// Events read from the channel and not yet taken by a check.
    unread: Vec<events::Received>,
    time: Time,
    /// Where the last pointer event put the pointer, in physical pixels.
    pointer: Option<[f32; 2]>,
}

impl Default for UiTestApp {
    fn default() -> Self {
        Self::new()
    }
}

impl UiTestApp {
    pub fn new() -> Self {
        Self::with(UiModule::default())
    }

    /// The harness with `module` as `luna.ui`.
    pub fn with(module: UiModule) -> Self {
        let mut app = App::new();
        app.add_module(module).expect("luna.ui loads");
        app.add_module(PlatformModule).expect("luna.platform loads");
        set_screen_size(&mut app.registry, [1920.0, 1080.0], 1.0);
        let root = screen_root(&mut app.registry).unwrap();
        let cursor = events::cursor(&mut app.registry);
        UiTestApp {
            app,
            root,
            cursor,
            unread: Vec::new(),
            time: Time::new(Instant::now()),
            pointer: None,
        }
    }

    /// Hands the platform one frame of device input, as the window does, and runs it. The frame
    /// comes [`FRAME_SECS`] after the last one on the harness's clock, however long the machine
    /// took: what a test sees never depends on the machine's load.
    pub fn input(&mut self, events: Vec<InputEvent>) {
        self.frame(events, FRAME_SECS);
    }

    /// Runs one frame holding `events`, `secs` seconds after the last one.
    fn frame(&mut self, events: Vec<InputEvent>, secs: f64) {
        let d = std::time::Duration::from_secs_f64(secs);
        self.time.delta = d;
        self.time.elapsed += d;
        self.time.frame += 1;
        let frame = PlatformFrame {
            events,
            time: self.time,
        };
        luna_platform_module::hand(&self.app.registry, frame);
        self.app.update();
    }

    /// The pointer moves to `at` (physical pixels) unless it is there already.
    fn move_to(&mut self, at: [f32; 2]) -> Option<InputEvent> {
        let moved = self.pointer != Some(at);
        self.pointer = Some(at);
        let [x, y] = at;
        moved.then_some(InputEvent::PointerMoved { x, y })
    }

    /// The pointer moves to `at` (Godot's `SEND_GUI_MOUSE_MOTION_EVENT`).
    pub fn mouse_motion(&mut self, at: [f32; 2]) {
        self.pointer = None;
        let moved = self.move_to(at);
        self.input(moved.into_iter().collect());
    }

    /// `button` is pressed or released at `at`, after the pointer moved there (Godot's
    /// `SEND_GUI_MOUSE_BUTTON_EVENT` and `SEND_GUI_MOUSE_BUTTON_RELEASED_EVENT`).
    pub fn mouse_button(&mut self, at: [f32; 2], button: MouseButton, pressed: bool) {
        let mut events: Vec<_> = self.move_to(at).into_iter().collect();
        events.push(InputEvent::MouseButton { button, pressed });
        self.input(events);
    }

    /// The left button goes down and up at `at`, one frame each.
    pub fn click(&mut self, at: [f32; 2]) {
        self.mouse_button(at, MouseButton::Left, true);
        self.mouse_button(at, MouseButton::Left, false);
    }

    /// The wheel scrolls `lines` (x, y) at `at`.
    pub fn wheel(&mut self, at: [f32; 2], lines: [f32; 2]) {
        let mut events: Vec<_> = self.move_to(at).into_iter().collect();
        let [x, y] = lines;
        events.push(InputEvent::Wheel { x, y });
        self.input(events);
    }

    /// Finger `id` in `phase` at `at` (Godot's `SEND_GUI_TOUCH_EVENT`).
    pub fn touch(&mut self, id: u64, phase: TouchPhase, at: [f32; 2]) {
        let [x, y] = at;
        self.input(vec![InputEvent::Touch { id, phase, x, y }]);
    }

    /// The input written as `binding` (an action binding: `shift+Tab`, `code:KeyW`, `pad:south`,
    /// `pad:left_x-`) is pressed or released (Godot's `SEND_GUI_KEY_EVENT` and
    /// `SEND_GUI_KEY_UP_EVENT`); an axis goes to its end, or back to 0.
    pub fn key(&mut self, binding: &str, pressed: bool) {
        let b: Binding = binding.parse().expect("a binding");
        let apple = luna_platform::command_is_meta();
        let ev = match b {
            Binding::Key { key, mods } => key_event(None, key, mods, pressed, apple),
            Binding::Code { code, mods } => {
                let key = Key::Unidentified(NativeKey::Unidentified);
                key_event(Some(code), key, mods, pressed, apple)
            }
            Binding::Mouse(button) => InputEvent::MouseButton { button, pressed },
            Binding::Button(button) => InputEvent::GamepadButton {
                gamepad: 0,
                button,
                pressed,
            },
            Binding::Axis { axis, positive } => InputEvent::GamepadAxis {
                gamepad: 0,
                axis,
                value: match (pressed, positive) {
                    (false, _) => 0.0,
                    (true, true) => 1.0,
                    (true, false) => -1.0,
                },
            },
        };
        self.input(vec![ev]);
    }

    /// The first input bound to action `name` is pressed (Godot's `SEND_GUI_ACTION`).
    pub fn action(&mut self, name: &str) {
        let w = &mut self.app.registry;
        let e = luna_platform_module::action(w, name).expect("the action exists");
        let blob = w.register_blob(luna_platform_module::BINDINGS);
        let text = String::from_utf8_lossy(w.blob(e, blob).unwrap_or_default()).into_owned();
        let first = text.lines().next().expect("the action has a binding");
        self.key(first, true);
    }

    /// `text` is typed.
    pub fn text(&mut self, text: &str) {
        let text = text.to_string();
        self.input(vec![InputEvent::Text { text }]);
    }

    /// The pointer leaves the window.
    pub fn pointer_left(&mut self) {
        self.pointer = None;
        self.input(vec![InputEvent::PointerLeft]);
    }

    /// The `UiState` flags of `e`.
    pub fn state(&self, e: Entity) -> u32 {
        self.get::<UiState>(e).flags
    }

    /// Whether `e` is in the hover chain (Godot's `mouse_over`) and whether it is the hovered
    /// node itself (`mouse_over_self`).
    pub fn hovered(&self, e: Entity) -> (bool, bool) {
        let f = self.state(e);
        (f & STATE_HOVERED != 0, f & STATE_HOVERED_SELF != 0)
    }

    pub fn registry(&mut self) -> &mut Registry {
        &mut self.app.registry
    }

    /// The UI as a screen reader would get it now (`a11y::tree`).
    pub fn a11y_tree(&mut self) -> a11y::A11yTree {
        a11y::tree(&mut self.app.registry)
    }

    /// Spawns a node of `kind` last under `parent`.
    pub fn spawn(&mut self, kind: &str, parent: Entity) -> Entity {
        spawn(&mut self.app.registry, kind, Some(parent)).unwrap()
    }

    /// Runs one frame (Godot's `process(0)`).
    pub fn step(&mut self) {
        self.app.update();
    }

    /// Runs one frame `secs` seconds after the last one (its `Time::delta`), without input.
    pub fn advance(&mut self, secs: f64) {
        self.frame(vec![], secs);
    }

    /// A copy of a component of `e`; panics if it has none.
    pub fn get<T: Component>(&self, e: Entity) -> T {
        *self
            .app
            .registry
            .get::<T>(e)
            .unwrap_or_else(|| panic!("entity {} has no {}", e.to_bits(), T::NAME))
    }

    pub fn get_mut<T: Component>(&mut self, e: Entity) -> &mut T {
        self.app.registry.get_mut::<T>(e).unwrap()
    }

    pub fn place(&mut self, e: Entity) -> &mut UiPlace {
        self.get_mut::<UiPlace>(e)
    }

    pub fn position(&self, e: Entity) -> [f32; 2] {
        self.get::<UiRect>(e).position
    }

    pub fn size(&self, e: Entity) -> [f32; 2] {
        self.get::<UiRect>(e).size
    }

    fn pull(&mut self) {
        let read = events::read(&self.app.registry, &mut self.cursor);
        self.unread
            .extend(read.expect("the test read the event log before it overflowed"));
    }

    /// Every event not yet taken, oldest first; they count as taken.
    pub fn events(&mut self) -> Vec<events::Received> {
        self.pull();
        std::mem::take(&mut self.unread)
    }

    /// The name of an interned event kind.
    pub fn kind_name(&self, kind: u32) -> String {
        let name = self.app.registry.symbol_name(luna_ecs::Symbol(kind));
        name.unwrap_or("").to_string()
    }

    /// Takes the unread events whose kind is one of `kinds` and returns (kind, source) in order;
    /// other events stay unread.
    pub fn take(&mut self, kinds: &[&str]) -> Vec<(String, Entity)> {
        self.pull();
        let mut out = Vec::new();
        let mut keep = Vec::new();
        for ev in std::mem::take(&mut self.unread) {
            let name = self.kind_name(ev.0.kind);
            if kinds.contains(&name.as_str()) {
                out.push((name, ev.0.source.unwrap()));
            } else {
                keep.push(ev);
            }
        }
        self.unread = keep;
        out
    }
}

fn key_event(
    code: Option<KeyCode>,
    key: Key,
    m: KeyMods,
    pressed: bool,
    apple: bool,
) -> InputEvent {
    InputEvent::Key(KeyInput {
        code,
        key,
        text: None,
        pressed,
        repeat: false,
        modifiers: Modifiers {
            shift: m.shift,
            ctrl: m.ctrl || m.command && !apple,
            alt: m.alt,
            meta: m.meta || m.command && apple,
        },
    })
}

/// Checks the unread events of the listed kinds, in order, and takes them (Godot's
/// `SIGNAL_CHECK`). `assert_events!(ui, "resized", [a, b])` expects exactly two `resized` from
/// `a` then `b` (`[]` expects none); `assert_events!(ui, [("resized", a), ("sort_children", b)])`
/// checks the order across kinds.
#[macro_export]
macro_rules! assert_events {
    ($ui:expr, $kind:literal, [$($src:expr),* $(,)?]) => {{
        let got = $ui.take(&[$kind]);
        let want: Vec<(String, $crate::testing::__Entity)> = vec![$(($kind.to_string(), $src)),*];
        assert_eq!(got, want, "`{}` events", $kind);
    }};
    ($ui:expr, [$(($kind:literal, $src:expr)),* $(,)?]) => {{
        let got = $ui.take(&[$($kind),*]);
        let want: Vec<(String, $crate::testing::__Entity)> = vec![$(($kind.to_string(), $src)),*];
        assert_eq!(got, want);
    }};
}

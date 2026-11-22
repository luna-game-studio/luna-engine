use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::Hash;

use serde::{Deserialize, Serialize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent};
use winit::keyboard::{Key, KeyCode, ModifiersState, PhysicalKey};

/// Converts touchpad/pixel scrolling into the line units mouse wheels report.
const PIXELS_PER_LINE: f64 = 20.0;

/// Held / just pressed / just released state of one kind of button.
#[derive(Debug, Clone)]
pub struct Buttons<T> {
    pressed: HashSet<T>,
    just_pressed: HashSet<T>,
    just_released: HashSet<T>,
}

impl<T: Clone + Eq + Hash> Buttons<T> {
    pub fn pressed(&self, t: T) -> bool {
        self.pressed.contains(&t)
    }

    pub fn just_pressed(&self, t: T) -> bool {
        self.just_pressed.contains(&t)
    }

    pub fn just_released(&self, t: T) -> bool {
        self.just_released.contains(&t)
    }

    /// Every button currently held, in no particular order.
    pub fn iter_pressed(&self) -> impl Iterator<Item = T> + '_ {
        self.pressed.iter().cloned()
    }

    pub fn press(&mut self, t: T) {
        if self.pressed.insert(t.clone()) {
            self.just_pressed.insert(t);
        }
    }

    pub fn release(&mut self, t: T) {
        if self.pressed.remove(&t) {
            self.just_released.insert(t);
        }
    }

    pub fn release_all(&mut self) {
        self.just_released.extend(self.pressed.drain());
    }

    pub fn end_frame(&mut self) {
        self.just_pressed.clear();
        self.just_released.clear();
    }
}

impl<T> Default for Buttons<T> {
    fn default() -> Self {
        Self {
            pressed: HashSet::new(),
            just_pressed: HashSet::new(),
            just_released: HashSet::new(),
        }
    }
}

/// Modifier keys held at the time of an event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// The Windows / Command / Super key.
    pub meta: bool,
}

impl Modifiers {
    /// The platform's shortcut modifier: Meta (Command) on Apple systems, Ctrl elsewhere.
    pub fn command(&self) -> bool {
        self.command_for(crate::command_is_meta())
    }

    /// [`Self::command`] for an explicit platform.
    pub fn command_for(&self, apple: bool) -> bool {
        if apple { self.meta } else { self.ctrl }
    }
}

impl From<ModifiersState> for Modifiers {
    fn from(m: ModifiersState) -> Self {
        Self {
            shift: m.shift_key(),
            ctrl: m.control_key(),
            alt: m.alt_key(),
            meta: m.super_key(),
        }
    }
}

/// One key press, repeat or release.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyInput {
    /// Physical key (layout-independent); `None` when the platform could not identify it, as
    /// for some mobile virtual keyboard keys.
    #[serde(default)]
    pub code: Option<KeyCode>,
    /// Logical key under the current layout and modifiers, e.g. `"a"`, `"A"`, `"Enter"`.
    #[serde(with = "crate::keys::key_serde")]
    pub key: Key,
    /// Text the key types, if any; control characters such as `"\r"` included.
    #[serde(default)]
    pub text: Option<String>,
    pub pressed: bool,
    /// The OS repeats a held key.
    #[serde(default)]
    pub repeat: bool,
    #[serde(default)]
    pub modifiers: Modifiers,
}

/// An input method (IME) composition event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ime", rename_all = "snake_case")]
pub enum Ime {
    /// A composition began; `Preedit` events follow.
    Start,
    /// The composition text changed. `cursor` is the selected byte range inside `text` (equal
    /// ends for a caret); `None` hides the caret.
    Preedit {
        text: String,
        #[serde(default)]
        cursor: Option<(usize, usize)>,
    },
    /// The composition ended; the preedit text is gone. A `Commit` may follow.
    End,
    /// Text to insert at the caret, replacing the selection.
    Commit { text: String },
    /// Delete `before_bytes` before and `after_bytes` after the caret or selection (not the
    /// selection itself), as an IME correcting text it was given as surrounding text.
    DeleteSurrounding {
        before_bytes: usize,
        after_bytes: usize,
    },
}

/// The open composition, as text fields draw it at the caret.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Preedit {
    pub text: String,
    pub cursor: Option<(usize, usize)>,
}

/// Gamepad buttons, named by position (`South` is A on Xbox, Cross on PlayStation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GamepadButton {
    South,
    East,
    West,
    North,
    Back,
    Guide,
    Start,
    LeftStick,
    RightStick,
    LeftShoulder,
    RightShoulder,
    DpadUp,
    DpadDown,
    DpadLeft,
    DpadRight,
}

/// Gamepad axes. Sticks go from -1 to 1 with +Y down; triggers from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GamepadAxis {
    LeftX,
    LeftY,
    RightX,
    RightY,
    TriggerLeft,
    TriggerRight,
}

/// One connected gamepad's state.
#[derive(Debug, Clone, Default)]
pub struct Gamepad {
    pub buttons: Buttons<GamepadButton>,
    /// Indexed by `GamepadAxis as usize`.
    pub axes: [f32; 6],
}

impl Gamepad {
    pub fn axis(&self, axis: GamepadAxis) -> f32 {
        self.axes[axis as usize]
    }
}

/// Everything `Input` reacts to, in the order it happened. Window events are converted into
/// these; tests and agents feed them directly through [`Input::apply`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InputEvent {
    Key(KeyInput),
    /// Typed text, separate from the key that produced it.
    Text {
        text: String,
    },
    Ime(Ime),
    Modifiers(Modifiers),
    /// Physical pixels from the window's top-left corner.
    PointerMoved {
        x: f32,
        y: f32,
    },
    /// Relative device motion, independent of the cursor position and confinement.
    PointerMotion {
        dx: f32,
        dy: f32,
    },
    PointerLeft,
    MouseButton {
        button: MouseButton,
        pressed: bool,
    },
    /// Scroll in lines.
    Wheel {
        x: f32,
        y: f32,
    },
    Touch {
        id: u64,
        phase: TouchPhase,
        x: f32,
        y: f32,
    },
    GamepadConnected {
        gamepad: u32,
    },
    GamepadDisconnected {
        gamepad: u32,
    },
    GamepadButton {
        gamepad: u32,
        button: GamepadButton,
        pressed: bool,
    },
    GamepadAxis {
        gamepad: u32,
        axis: GamepadAxis,
        value: f32,
    },
    /// Pinch to zoom: scale the content by `factor` around `(x, y)` (physical pixels); above 1
    /// zooms in. From trackpads, two fingers on a touch screen and Ctrl + wheel in the browser.
    MagnifyGesture {
        x: f32,
        y: f32,
        factor: f32,
    },
    /// Two fingers moved by `(dx, dy)` physical pixels; `(x, y)` is their midpoint.
    PanGesture {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
    },
    /// Files dropped onto the window: paths on disk natively, names in the browser (read them
    /// with `Services::dropped_file`).
    FilesDropped {
        paths: Vec<String>,
    },
    /// The window lost focus; everything held is released.
    FocusLost,
    /// A screen reader (or an agent) asks accessibility node `node` to perform `action`:
    /// AccessKit's action in snake case (`click`, `focus`, `set_value`, `scroll_into_view`, ...).
    Accessibility {
        node: u64,
        action: String,
        #[serde(default)]
        data: A11yData,
    },
    /// The events after this come from native window `window` (0: the main window), until the
    /// next `Window`; each frame's events start in the main window.
    Window {
        window: u64,
    },
    /// The user asked to close the window (its title bar's close button); only native windows
    /// report it, the main window closes the App.
    CloseRequested,
}

/// What an accessibility action carries.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum A11yData {
    #[default]
    None,
    /// A value to set (numbers as text), or `item` / `page` for a scroll.
    Value { value: String },
    /// A point to scroll to or a scroll offset.
    Point { x: f64, y: f64 },
    /// A text selection, as character indices in the node's text.
    Selection { anchor: usize, focus: usize },
    /// The id of a custom action.
    Custom { id: i32 },
}

/// The input event an AccessKit action request becomes.
pub fn a11y_event(request: accesskit::ActionRequest) -> InputEvent {
    use accesskit::{ActionData as D, ScrollUnit};
    // `ScrollIntoView` → `scroll_into_view`.
    let mut action = String::new();
    for c in format!("{:?}", request.action).chars() {
        if c.is_uppercase() && !action.is_empty() {
            action.push('_');
        }
        action.push(c.to_ascii_lowercase());
    }
    let value = |v: String| A11yData::Value { value: v };
    let data = match request.data {
        None | Some(D::ScrollHint(_)) => A11yData::None,
        Some(D::CustomAction(id)) => A11yData::Custom { id },
        Some(D::Value(v)) => value(v.into()),
        Some(D::NumericValue(n)) => value(n.to_string()),
        Some(D::ScrollUnit(ScrollUnit::Item)) => value("item".into()),
        Some(D::ScrollUnit(ScrollUnit::Page)) => value("page".into()),
        Some(D::ScrollToPoint(p) | D::SetScrollOffset(p)) => A11yData::Point { x: p.x, y: p.y },
        Some(D::SetTextSelection(s)) => A11yData::Selection {
            anchor: s.anchor.character_index,
            focus: s.focus.character_index,
        },
    };
    InputEvent::Accessibility {
        node: request.target_node.0,
        action,
        data,
    }
}

/// Keyboard, mouse, touch and gamepad state for the current frame, plus the frame's events.
#[derive(Debug, Clone, Default)]
pub struct Input {
    /// Physical keys.
    pub keys: Buttons<KeyCode>,
    /// Logical keys; letters in lower case.
    pub logical_keys: Buttons<Key>,
    pub modifiers: Modifiers,
    pub mouse_buttons: Buttons<MouseButton>,
    /// Physical pixels from the window's top-left corner; `None` while the cursor is outside.
    pub cursor: Option<(f32, f32)>,
    /// Scroll this frame in lines, `(x, y)`.
    pub wheel: (f32, f32),
    /// Fingers on the screen by id, in physical pixels.
    pub touches: BTreeMap<u64, (f32, f32)>,
    pub gamepads: BTreeMap<u32, Gamepad>,
    /// The open IME composition.
    pub preedit: Option<Preedit>,
    /// This frame's events in order; cleared by `end_frame`.
    pub events: Vec<InputEvent>,
    /// Logical key each held physical key pressed, so it is released even if the layout or
    /// modifiers changed in between.
    pub held_logical: HashMap<KeyCode, Key>,
}

/// Lower-cases letters so `Shift` does not change which logical key is held.
pub(crate) fn normalize_key(key: &Key) -> Key {
    match key {
        Key::Character(c) => Key::Character(c.to_lowercase().into()),
        k => k.clone(),
    }
}

/// Magnify and pan of two fingers moving from `a` to `b`, around their new midpoint.
fn two_finger_gestures(a: [(f32, f32); 2], b: [(f32, f32); 2]) -> Vec<InputEvent> {
    let mid = |[p, q]: [(f32, f32); 2]| ((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0);
    let span = |[p, q]: [(f32, f32); 2]| (q.0 - p.0).hypot(q.1 - p.1);
    let ((x0, y0), (x, y)) = (mid(a), mid(b));
    let mut events = Vec::new();
    if span(a) > 0.0 && span(a) != span(b) {
        let factor = span(b) / span(a);
        events.push(InputEvent::MagnifyGesture { x, y, factor });
    }
    if (x, y) != (x0, y0) {
        let (dx, dy) = (x - x0, y - y0);
        events.push(InputEvent::PanGesture { x, y, dx, dy });
    }
    events
}

fn is_printable(text: &str) -> bool {
    !text.is_empty() && !text.chars().any(char::is_control)
}

impl Input {
    /// Updates the state from one event and records it in `events`, followed by the events it
    /// implies (typed text, touch gestures).
    pub fn apply(&mut self, event: InputEvent) {
        let derived = self.track(&event);
        self.events.push(event);
        self.events.extend(derived);
    }

    /// Updates the state from one event of another `Input`'s `events` and records it; the events
    /// it implies are already among those, so none are derived.
    pub fn record(&mut self, event: InputEvent) {
        self.track(&event);
        self.events.push(event);
    }

    /// Updates the state from one event and returns the events that follow from it.
    fn track(&mut self, event: &InputEvent) -> Vec<InputEvent> {
        let mut derived = Vec::new();
        match event {
            InputEvent::Key(k) => {
                self.modifiers = k.modifiers;
                let logical = normalize_key(&k.key);
                if k.pressed {
                    if let Some(code) = k.code {
                        self.keys.press(code);
                        self.held_logical.insert(code, logical.clone());
                    }
                    self.logical_keys.press(logical);
                } else {
                    let held = k.code.and_then(|code| {
                        self.keys.release(code);
                        self.held_logical.remove(&code)
                    });
                    self.logical_keys.release(held.unwrap_or(logical));
                }
            }
            InputEvent::Modifiers(m) => self.modifiers = *m,
            InputEvent::Ime(ime) => match ime {
                Ime::Start => self.preedit = Some(Preedit::default()),
                Ime::Preedit { text, cursor } => {
                    self.preedit = Some(Preedit {
                        text: text.clone(),
                        cursor: *cursor,
                    })
                }
                Ime::End => self.preedit = None,
                Ime::Commit { .. } | Ime::DeleteSurrounding { .. } => {}
            },
            InputEvent::Text { .. } => {}
            InputEvent::PointerMoved { x, y } => self.cursor = Some((*x, *y)),
            InputEvent::PointerLeft => self.cursor = None,
            InputEvent::MouseButton { button, pressed } => match pressed {
                true => self.mouse_buttons.press(*button),
                false => self.mouse_buttons.release(*button),
            },
            InputEvent::Wheel { x, y } => {
                self.wheel.0 += x;
                self.wheel.1 += y;
            }
            InputEvent::Touch { id, phase, x, y } => match phase {
                TouchPhase::Started | TouchPhase::Moved => {
                    let before = self.two_fingers();
                    self.touches.insert(*id, (*x, *y));
                    if *phase == TouchPhase::Moved
                        && let (Some(a), Some(b)) = (before, self.two_fingers())
                    {
                        derived.extend(two_finger_gestures(a, b));
                    }
                }
                TouchPhase::Ended | TouchPhase::Cancelled => {
                    self.touches.remove(id);
                }
            },
            InputEvent::PointerMotion { .. }
            | InputEvent::MagnifyGesture { .. }
            | InputEvent::PanGesture { .. }
            | InputEvent::FilesDropped { .. }
            | InputEvent::Accessibility { .. }
            | InputEvent::Window { .. }
            | InputEvent::CloseRequested => {}
            InputEvent::GamepadConnected { gamepad } => {
                self.gamepads.entry(*gamepad).or_default();
            }
            InputEvent::GamepadDisconnected { gamepad } => {
                self.gamepads.remove(gamepad);
            }
            InputEvent::GamepadButton {
                gamepad,
                button,
                pressed,
            } => {
                let pad = self.gamepads.entry(*gamepad).or_default();
                match pressed {
                    true => pad.buttons.press(*button),
                    false => pad.buttons.release(*button),
                }
            }
            InputEvent::GamepadAxis {
                gamepad,
                axis,
                value,
            } => self.gamepads.entry(*gamepad).or_default().axes[*axis as usize] = *value,
            // Keys released while unfocused never reach us; drop them so nothing sticks.
            InputEvent::FocusLost => {
                self.keys.release_all();
                self.logical_keys.release_all();
                self.held_logical.clear();
                self.mouse_buttons.release_all();
                self.modifiers = Modifiers::default();
            }
        }
        // Ctrl or Meta make a shortcut, not text (browsers still report the letter); Ctrl + Alt
        // is AltGr on Windows and types.
        if let InputEvent::Key(KeyInput {
            pressed: true,
            text: Some(t),
            modifiers: m,
            ..
        }) = event
            && is_printable(t)
            && !((m.ctrl && !m.alt) || m.meta)
        {
            derived.push(InputEvent::Text { text: t.clone() });
        }
        derived
    }

    /// The two finger positions when exactly two touch the screen.
    fn two_fingers(&self) -> Option<[(f32, f32); 2]> {
        let mut it = self.touches.values();
        match (it.next(), it.next(), it.next()) {
            (Some(a), Some(b), None) => Some([*a, *b]),
            _ => None,
        }
    }

    /// Converts a window event into input events and applies them.
    pub fn handle_event(&mut self, event: &WindowEvent) {
        let converted = match event {
            WindowEvent::KeyboardInput { event, .. } => InputEvent::Key(KeyInput {
                code: match event.physical_key {
                    PhysicalKey::Code(code) => Some(code),
                    PhysicalKey::Unidentified(_) => None,
                },
                key: event.logical_key.clone(),
                text: event.text.as_ref().map(|t| t.to_string()),
                pressed: event.state == ElementState::Pressed,
                repeat: event.repeat,
                modifiers: self.modifiers,
            }),
            WindowEvent::ModifiersChanged(m) => InputEvent::Modifiers(m.state().into()),
            WindowEvent::Ime(ime) => return self.handle_ime(ime),
            WindowEvent::MouseInput { state, button, .. } => InputEvent::MouseButton {
                button: *button,
                pressed: *state == ElementState::Pressed,
            },
            WindowEvent::CursorMoved { position, .. } => InputEvent::PointerMoved {
                x: position.x as f32,
                y: position.y as f32,
            },
            WindowEvent::CursorLeft { .. } => InputEvent::PointerLeft,
            WindowEvent::MouseWheel { delta, .. } => {
                let (x, y) = match *delta {
                    MouseScrollDelta::LineDelta(x, y) => (x, y),
                    MouseScrollDelta::PixelDelta(p) => (
                        (p.x / PIXELS_PER_LINE) as f32,
                        (p.y / PIXELS_PER_LINE) as f32,
                    ),
                };
                InputEvent::Wheel { x, y }
            }
            WindowEvent::Touch(t) => InputEvent::Touch {
                id: t.id,
                phase: t.phase,
                x: t.location.x as f32,
                y: t.location.y as f32,
            },
            WindowEvent::PinchGesture { delta, .. } if delta.is_finite() => {
                let (x, y) = self.cursor.unwrap_or_default();
                InputEvent::MagnifyGesture {
                    x,
                    y,
                    factor: 1.0 + *delta as f32,
                }
            }
            WindowEvent::PanGesture { delta, .. } => {
                let (x, y) = self.cursor.unwrap_or_default();
                InputEvent::PanGesture {
                    x,
                    y,
                    dx: delta.x,
                    dy: delta.y,
                }
            }
            // winit reports each file of a drop separately; they arrive back to back.
            WindowEvent::DroppedFile(path) => {
                let path = path.to_string_lossy().into_owned();
                if let Some(InputEvent::FilesDropped { paths }) = self.events.last_mut() {
                    paths.push(path);
                    return;
                }
                InputEvent::FilesDropped { paths: vec![path] }
            }
            WindowEvent::Focused(false) => InputEvent::FocusLost,
            _ => return,
        };
        self.apply(converted);
    }

    /// winit reports compositions as preedit changes; this adds the start and end around them.
    fn handle_ime(&mut self, ime: &winit::event::Ime) {
        use winit::event::Ime as W;
        let composing = self.preedit.is_some();
        match ime {
            W::Preedit(text, cursor) if !text.is_empty() => {
                if !composing {
                    self.apply(InputEvent::Ime(Ime::Start));
                }
                self.apply(InputEvent::Ime(Ime::Preedit {
                    text: text.clone(),
                    cursor: *cursor,
                }));
            }
            W::Preedit(..) | W::Disabled if composing => self.apply(InputEvent::Ime(Ime::End)),
            W::Commit(text) => {
                if composing {
                    self.apply(InputEvent::Ime(Ime::End));
                }
                self.apply(InputEvent::Ime(Ime::Commit { text: text.clone() }));
            }
            _ => {}
        }
    }

    pub fn end_frame(&mut self) {
        self.keys.end_frame();
        self.logical_keys.end_frame();
        self.mouse_buttons.end_frame();
        for pad in self.gamepads.values_mut() {
            pad.buttons.end_frame();
        }
        self.wheel = (0.0, 0.0);
        self.events.clear();
    }
}

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::str::FromStr;

use serde::de::IntoDeserializer;
use serde::de::value::Error as ValueError;
use serde::{Deserialize, Serialize};
use winit::event::MouseButton;
use winit::keyboard::{Key, KeyCode};

use crate::input::normalize_key;
use crate::keys::{key_name, parse_key, parse_key_code};
use crate::{GamepadAxis, GamepadButton, Input, InputEvent, Modifiers};

/// Deadzone of actions that do not set one.
pub const DEFAULT_DEADZONE: f32 = 0.2;
/// Deadzone of the built-in `ui_*` actions, so a stick push is a clear press.
pub const UI_DEADZONE: f32 = 0.5;

/// Modifiers a key binding needs. `command` is Meta on Apple systems and Ctrl elsewhere.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyMods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
    pub command: bool,
}

impl KeyMods {
    fn resolve(self, apple: bool) -> Modifiers {
        Modifiers {
            shift: self.shift,
            ctrl: self.ctrl || (self.command && !apple),
            alt: self.alt,
            meta: self.meta || (self.command && apple),
        }
    }
}

/// One input that drives an action. Written as text: `cmd+shift+z` (a logical key with
/// modifiers `shift`, `ctrl`, `alt`, `meta`, `cmd`), `code:KeyW` (a physical key), `mouse:Left`,
/// `pad:south` (a gamepad button) or `pad:left_x-` (a gamepad axis direction).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Binding {
    Key { key: Key, mods: KeyMods },
    Code { code: KeyCode, mods: KeyMods },
    Mouse(MouseButton),
    Button(GamepadButton),
    Axis { axis: GamepadAxis, positive: bool },
}

fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}

fn parse_enum<'de, T: Deserialize<'de>>(name: &'de str) -> Option<T> {
    T::deserialize(IntoDeserializer::<ValueError>::into_deserializer(name)).ok()
}

impl FromStr for Binding {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let bad = || format!("`{s}` is not a binding");
        if let Some(name) = s.strip_prefix("mouse:") {
            let button = match name {
                "Left" => MouseButton::Left,
                "Right" => MouseButton::Right,
                "Middle" => MouseButton::Middle,
                "Back" => MouseButton::Back,
                "Forward" => MouseButton::Forward,
                n => MouseButton::Other(n.parse().map_err(|_| bad())?),
            };
            return Ok(Binding::Mouse(button));
        }
        if let Some(name) = s.strip_prefix("pad:") {
            if let Some(button) = parse_enum(name) {
                return Ok(Binding::Button(button));
            }
            let (axis, positive) = match name.split_at(name.len().saturating_sub(1)) {
                (axis, "+") => (axis, true),
                (axis, "-") => (axis, false),
                _ => return Err(bad()),
            };
            let axis = parse_enum(axis).ok_or_else(bad)?;
            return Ok(Binding::Axis { axis, positive });
        }
        let mut mods = KeyMods::default();
        let mut rest = s;
        loop {
            let lower = rest.to_ascii_lowercase();
            let flag = match lower.split_once('+') {
                Some(("shift", _)) => &mut mods.shift,
                Some(("ctrl", _)) => &mut mods.ctrl,
                Some(("alt", _)) => &mut mods.alt,
                Some(("meta", _)) => &mut mods.meta,
                Some(("cmd", _)) => &mut mods.command,
                _ => break,
            };
            *flag = true;
            rest = &rest[rest.find('+').unwrap() + 1..];
        }
        if let Some(code) = rest.strip_prefix("code:") {
            let code = parse_key_code(code).ok_or_else(bad)?;
            return Ok(Binding::Code { code, mods });
        }
        let key = parse_key(rest).ok_or_else(bad)?;
        Ok(Binding::Key {
            key: normalize_key(&key),
            mods,
        })
    }
}

impl fmt::Display for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let write_mods = |f: &mut fmt::Formatter<'_>, m: &KeyMods| {
            for (on, name) in [
                (m.command, "cmd+"),
                (m.ctrl, "ctrl+"),
                (m.meta, "meta+"),
                (m.alt, "alt+"),
                (m.shift, "shift+"),
            ] {
                if on {
                    f.write_str(name)?;
                }
            }
            Ok(())
        };
        match self {
            Binding::Key { key, mods } => {
                write_mods(f, mods)?;
                f.write_str(&key_name(key))
            }
            Binding::Code { code, mods } => {
                write_mods(f, mods)?;
                write!(f, "code:{code:?}")
            }
            Binding::Mouse(MouseButton::Other(n)) => write!(f, "mouse:{n}"),
            Binding::Mouse(b) => write!(f, "mouse:{b:?}"),
            Binding::Button(b) => write!(f, "pad:{}", snake(&format!("{b:?}"))),
            Binding::Axis { axis, positive } => {
                let sign = if *positive { '+' } else { '-' };
                write!(f, "pad:{}{sign}", snake(&format!("{axis:?}")))
            }
        }
    }
}

impl TryFrom<String> for Binding {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        s.parse()
    }
}

impl From<Binding> for String {
    fn from(b: Binding) -> String {
        b.to_string()
    }
}

/// A named action and the inputs that drive it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Action {
    pub bindings: Vec<Binding>,
    /// How far an axis must move before the action is pressed; strength rises from 0 there.
    #[serde(default = "default_deadzone")]
    pub deadzone: f32,
}

fn default_deadzone() -> f32 {
    DEFAULT_DEADZONE
}

impl Action {
    /// The action's state this frame from `input`, given whether it was pressed last frame;
    /// `apple` makes `cmd` bindings need Meta instead of Ctrl.
    pub fn state(&self, input: &Input, apple: bool, was: bool) -> ActionState {
        let (mut held, mut tapped, mut strength) = (false, false, 0.0f32);
        for binding in &self.bindings {
            let (h, t, s) = binding_state(binding, input, self.deadzone, apple);
            held |= h;
            tapped |= t;
            strength = strength.max(s);
        }
        ActionState {
            pressed: held,
            just_pressed: (held || tapped) && !was,
            just_released: was && !held || tapped && !held && !was,
            strength,
        }
    }
}

/// What an action did this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ActionState {
    pub pressed: bool,
    pub just_pressed: bool,
    pub just_released: bool,
    /// 0 to 1: 1 for keys and buttons, the scaled axis value past the deadzone for axes.
    pub strength: f32,
}

/// Named actions (bindings plus deadzone) and their state, updated once per frame from
/// [`Input`]. Actions are pressed while any binding is held with at least its modifiers.
#[derive(Debug, Clone)]
pub struct Actions {
    actions: BTreeMap<String, Action>,
    apple: bool,
    state: HashMap<String, ActionState>,
}

impl Default for Actions {
    /// No actions, with the command modifier of this platform.
    fn default() -> Self {
        Self {
            actions: BTreeMap::new(),
            apple: crate::command_is_meta(),
            state: HashMap::new(),
        }
    }
}

/// `axis_value` scaled past `deadzone` in the binding's direction, or `None` below it.
fn axis_strength(value: f32, positive: bool, deadzone: f32) -> Option<f32> {
    let v = if positive { value } else { -value };
    if v <= 0.0 || v < deadzone {
        return None;
    }
    Some(if deadzone >= 1.0 {
        1.0
    } else {
        ((v - deadzone) / (1.0 - deadzone)).clamp(0.0, 1.0)
    })
}

impl Actions {
    /// The built-in `ui_*` actions with this platform's command modifier.
    pub fn ui() -> Self {
        Self::ui_for(crate::command_is_meta())
    }

    /// The built-in `ui_*` actions; `apple` picks the macOS bindings and Meta as command.
    pub fn ui_for(apple: bool) -> Self {
        let mut actions = Self {
            apple,
            ..Self::default()
        };
        for (name, pc, mac) in UI_ACTIONS {
            let list = match mac {
                Some(mac) if apple => mac,
                _ => pc,
            };
            let bindings = list.iter().map(|b| b.parse().unwrap()).collect();
            actions.set(
                *name,
                Action {
                    bindings,
                    deadzone: UI_DEADZONE,
                },
            );
        }
        actions
    }

    /// Adds or replaces an action.
    pub fn set(&mut self, name: impl Into<String>, action: Action) {
        self.actions.insert(name.into(), action);
    }

    pub fn remove(&mut self, name: &str) -> Option<Action> {
        self.state.remove(name);
        self.actions.remove(name)
    }

    pub fn get(&self, name: &str) -> Option<&Action> {
        self.actions.get(name)
    }

    /// Every action, sorted by name.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Action)> {
        self.actions.iter().map(|(n, a)| (n.as_str(), a))
    }

    /// Recomputes every action's state from this frame's input.
    pub fn update(&mut self, input: &Input) {
        for (name, action) in &self.actions {
            let state = self.state.entry(name.clone()).or_default();
            *state = action.state(input, self.apple, state.pressed);
        }
    }

    /// The action's state this frame; all false for unknown actions.
    pub fn state(&self, name: &str) -> ActionState {
        self.state.get(name).copied().unwrap_or_default()
    }

    pub fn pressed(&self, name: &str) -> bool {
        self.state(name).pressed
    }

    pub fn just_pressed(&self, name: &str) -> bool {
        self.state(name).just_pressed
    }

    pub fn just_released(&self, name: &str) -> bool {
        self.state(name).just_released
    }

    pub fn strength(&self, name: &str) -> f32 {
        self.state(name).strength
    }

    /// Whether `event` is one of the action's inputs. A key press must hold the binding's
    /// modifiers (exactly them when `exact`); releases match whatever is held. An axis event
    /// matches when it is past the deadzone in the binding's direction.
    pub fn matches(&self, name: &str, event: &InputEvent, exact: bool) -> bool {
        self.actions
            .get(name)
            .is_some_and(|a| a.matches(event, exact, self.apple))
    }
}

impl Action {
    /// Whether `event` is one of the action's inputs, as [`Actions::matches`] says; `apple`
    /// makes `cmd` bindings need Meta instead of Ctrl.
    pub fn matches(&self, event: &InputEvent, exact: bool, apple: bool) -> bool {
        self.bindings.iter().any(|b| match (b, event) {
            (Binding::Key { key, mods }, InputEvent::Key(k)) => {
                normalize_key(&k.key) == *key && mods_match(*mods, k, exact, apple)
            }
            (Binding::Code { code, mods }, InputEvent::Key(k)) => {
                k.code == Some(*code) && mods_match(*mods, k, exact, apple)
            }
            (Binding::Mouse(m), InputEvent::MouseButton { button, .. }) => m == button,
            (Binding::Button(b), InputEvent::GamepadButton { button, .. }) => b == button,
            (Binding::Axis { axis, positive }, InputEvent::GamepadAxis { axis: a, value, .. }) => {
                axis == a && axis_strength(*value, *positive, self.deadzone).is_some()
            }
            _ => false,
        })
    }
}

fn mods_match(mods: KeyMods, k: &crate::KeyInput, exact: bool, apple: bool) -> bool {
    let need = mods.resolve(apple);
    if exact {
        return k.modifiers == need;
    }
    !k.pressed || holds(k.modifiers, need)
}

fn holds(have: Modifiers, need: Modifiers) -> bool {
    (!need.shift || have.shift)
        && (!need.ctrl || have.ctrl)
        && (!need.alt || have.alt)
        && (!need.meta || have.meta)
}

/// `(held, tapped this frame, strength)` of one binding.
fn binding_state(b: &Binding, input: &Input, deadzone: f32, apple: bool) -> (bool, bool, f32) {
    let mods_ok = |mods: KeyMods| holds(input.modifiers, mods.resolve(apple));
    let (held, tapped) = match b {
        Binding::Key { key, mods } => (
            input.logical_keys.pressed(key.clone()) && mods_ok(*mods),
            input.logical_keys.just_pressed(key.clone()) && mods_ok(*mods),
        ),
        Binding::Code { code, mods } => (
            input.keys.pressed(*code) && mods_ok(*mods),
            input.keys.just_pressed(*code) && mods_ok(*mods),
        ),
        Binding::Mouse(m) => (
            input.mouse_buttons.pressed(*m),
            input.mouse_buttons.just_pressed(*m),
        ),
        Binding::Button(button) => input.gamepads.values().fold((false, false), |(h, t), pad| {
            (
                h || pad.buttons.pressed(*button),
                t || pad.buttons.just_pressed(*button),
            )
        }),
        Binding::Axis { axis, positive } => {
            let strength = input
                .gamepads
                .values()
                .filter_map(|pad| axis_strength(pad.axis(*axis), *positive, deadzone))
                .fold(None, |a: Option<f32>, s| Some(a.map_or(s, |a| a.max(s))));
            return (strength.is_some(), false, strength.unwrap_or(0.0));
        }
    };
    (held, tapped, if held { 1.0 } else { 0.0 })
}

type UiAction = (
    &'static str,
    &'static [&'static str],
    Option<&'static [&'static str]>,
);

/// Godot 4.7's built-in UI actions; the third column replaces the second on Apple systems.
/// Godot binds Enter and keypad Enter separately; the logical `Enter` covers both.
const UI_ACTIONS: &[UiAction] = &[
    ("ui_accept", &["Enter", "Space"], None),
    ("ui_select", &["pad:north", "Space"], None),
    ("ui_cancel", &["Escape"], None),
    ("ui_close_dialog", &["Escape"], Some(&["meta+w", "Escape"])),
    ("ui_focus_next", &["Tab"], None),
    ("ui_focus_prev", &["shift+Tab"], None),
    (
        "ui_left",
        &["ArrowLeft", "pad:dpad_left", "pad:left_x-"],
        None,
    ),
    (
        "ui_right",
        &["ArrowRight", "pad:dpad_right", "pad:left_x+"],
        None,
    ),
    ("ui_up", &["ArrowUp", "pad:dpad_up", "pad:left_y-"], None),
    (
        "ui_down",
        &["ArrowDown", "pad:dpad_down", "pad:left_y+"],
        None,
    ),
    ("ui_page_up", &["PageUp"], None),
    ("ui_page_down", &["PageDown"], None),
    ("ui_home", &["Home"], None),
    ("ui_end", &["End"], None),
    ("ui_accessibility_drag_and_drop", &[], None),
    ("ui_cut", &["cmd+x", "shift+Delete"], None),
    ("ui_copy", &["cmd+c", "cmd+Insert"], None),
    ("ui_focus_mode", &["ctrl+m"], None),
    ("ui_paste", &["cmd+v", "shift+Insert"], None),
    ("ui_undo", &["cmd+z"], None),
    ("ui_redo", &["cmd+shift+z", "cmd+y"], None),
    ("ui_text_completion_query", &["ctrl+Space"], None),
    ("ui_text_completion_accept", &["Tab", "Enter"], None),
    (
        "ui_text_completion_replace",
        &["shift+Tab", "shift+Enter"],
        None,
    ),
    ("ui_text_newline", &["Enter", "shift+Enter"], None),
    ("ui_text_newline_blank", &["cmd+Enter"], None),
    ("ui_text_newline_above", &["cmd+shift+Enter"], None),
    ("ui_text_indent", &["Tab"], None),
    ("ui_text_dedent", &["shift+Tab"], None),
    ("ui_text_backspace", &["Backspace", "shift+Backspace"], None),
    (
        "ui_text_backspace_word",
        &["cmd+Backspace"],
        Some(&["alt+Backspace"]),
    ),
    (
        "ui_text_backspace_all_to_left",
        &[],
        Some(&["cmd+Backspace"]),
    ),
    ("ui_text_delete", &["Delete"], None),
    (
        "ui_text_delete_word",
        &["cmd+Delete"],
        Some(&["alt+Delete"]),
    ),
    ("ui_text_delete_all_to_right", &[], Some(&["cmd+Delete"])),
    ("ui_text_caret_left", &["ArrowLeft"], None),
    (
        "ui_text_caret_word_left",
        &["cmd+ArrowLeft"],
        Some(&["alt+ArrowLeft"]),
    ),
    ("ui_text_caret_right", &["ArrowRight"], None),
    (
        "ui_text_caret_word_right",
        &["cmd+ArrowRight"],
        Some(&["alt+ArrowRight"]),
    ),
    ("ui_text_caret_up", &["ArrowUp"], None),
    ("ui_text_caret_down", &["ArrowDown"], None),
    (
        "ui_text_caret_line_start",
        &["Home"],
        Some(&["ctrl+a", "cmd+ArrowLeft", "Home"]),
    ),
    (
        "ui_text_caret_line_end",
        &["End"],
        Some(&["ctrl+e", "cmd+ArrowRight", "End"]),
    ),
    ("ui_text_caret_page_up", &["PageUp"], None),
    ("ui_text_caret_page_down", &["PageDown"], None),
    (
        "ui_text_caret_document_start",
        &["cmd+Home"],
        Some(&["cmd+ArrowUp", "cmd+Home"]),
    ),
    (
        "ui_text_caret_document_end",
        &["cmd+End"],
        Some(&["cmd+ArrowDown", "cmd+End"]),
    ),
    (
        "ui_text_caret_add_below",
        &["cmd+shift+ArrowDown"],
        Some(&["cmd+shift+l"]),
    ),
    (
        "ui_text_caret_add_above",
        &["cmd+shift+ArrowUp"],
        Some(&["cmd+shift+o"]),
    ),
    (
        "ui_text_scroll_up",
        &["cmd+ArrowUp"],
        Some(&["cmd+alt+ArrowUp"]),
    ),
    (
        "ui_text_scroll_down",
        &["cmd+ArrowDown"],
        Some(&["cmd+alt+ArrowDown"]),
    ),
    ("ui_text_select_all", &["cmd+a"], None),
    (
        "ui_text_select_word_under_caret",
        &["alt+g"],
        Some(&["ctrl+meta+g"]),
    ),
    (
        "ui_text_add_selection_for_next_occurrence",
        &["cmd+d"],
        None,
    ),
    (
        "ui_text_skip_selection_for_next_occurrence",
        &["cmd+alt+d"],
        None,
    ),
    ("ui_text_clear_carets_and_selection", &["Escape"], None),
    ("ui_text_toggle_insert_mode", &["Insert"], None),
    ("ui_menu", &["ContextMenu"], None),
    ("ui_text_submit", &["Enter"], None),
    ("ui_unicode_start", &["ctrl+shift+u"], None),
    ("ui_graph_duplicate", &["cmd+d"], None),
    ("ui_graph_delete", &["Delete"], None),
    (
        "ui_graph_follow_left",
        &["cmd+ArrowLeft"],
        Some(&["alt+ArrowLeft"]),
    ),
    (
        "ui_graph_follow_right",
        &["cmd+ArrowRight"],
        Some(&["alt+ArrowRight"]),
    ),
    ("ui_filedialog_delete", &["Delete"], None),
    ("ui_filedialog_up_one_level", &["Backspace"], None),
    ("ui_filedialog_refresh", &["F5"], None),
    ("ui_filedialog_show_hidden", &["h"], None),
    ("ui_filedialog_find", &["cmd+f"], None),
    (
        "ui_filedialog_focus_path",
        &["cmd+l"],
        Some(&["cmd+g", "cmd+l"]),
    ),
    ("ui_swap_input_direction", &["cmd+`"], None),
    (
        "ui_colorpicker_delete_preset",
        &["pad:west", "Delete"],
        None,
    ),
];

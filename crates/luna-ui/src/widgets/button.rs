//! Buttons (Godot's BaseButton and ButtonGroup): one press and toggle state machine for every
//! node with `UiPressable`, fed by `input::deliver` (pointer and touch), key delivery to the focus
//! owner (`ui_accept`), the shortcut stage and focus loss, and the events it emits.
//!
//! Event order per press (immediate events, source the button unless said otherwise):
//! a press emits `button_down`; the press or release that acts (by `action_mode`) emits, in
//! toggle mode, `toggled(false)` from each other member of its group that was on, the group's
//! `pressed` (source the group, `item` the button), `toggled` (`i0` the new state), then
//! `pressed`; the release emits `button_up` last. A shortcut acts without `button_down` and
//! `button_up`; `set_pressed` emits only the group's events and `toggled`.

use luna_ecs::{Entity, Registry, component};
use luna_platform_module::{INPUT_CAUSE_AGENT, INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED};
use luna_platform_module::{INPUT_PRESSED, INPUT_REPEAT, INPUT_TOUCH, InputEvent};

pub use super::button_look::{
    CHECK_BOX, CHECK_SWITCH, UNDERLINE_ALWAYS, UNDERLINE_NEVER, UNDERLINE_ON_HOVER, URI_BLOB,
    UiButton, UiCheck, UiLink, set_link_uri,
};
pub use super::texture_button::{BITS_BLOB, UiBitMap, UiTextureButton, spawn_bitmap};
use crate::text::{self, UiLabel};
use crate::*;

/// `UiPressable::action_mode` values: the button acts when pressed or when released.
pub const ACTION_MODE_BUTTON_PRESS: u8 = 0;
pub const ACTION_MODE_BUTTON_RELEASE: u8 = 1;

/// `UiPressable::button_mask` bits (Godot's mouse button masks).
pub const MOUSE_MASK_LEFT: u32 = 1;
pub const MOUSE_MASK_RIGHT: u32 = 2;
pub const MOUSE_MASK_MIDDLE: u32 = 4;

/// [`draw_mode`] values.
pub const DRAW_NORMAL: u8 = 0;
pub const DRAW_PRESSED: u8 = 1;
pub const DRAW_HOVER: u8 = 2;
pub const DRAW_DISABLED: u8 = 3;
pub const DRAW_HOVER_PRESSED: u8 = 4;

component! {
    /// Press and toggle behaviour (Godot's BaseButton). `pressed` is the toggle state;
    /// `group` a `UiButtonGroup` entity whose toggle members are exclusive. Written by
    /// `luna.ui`: `press_attempt` (a press is held), `pressing_inside` (the pointer is over the
    /// button while held), `down` (a `button_down` awaits its `button_up`), `touch` (the finger
    /// holding the press, its id + 1; 0 none) and `feedback_until` (`Time::elapsed` until which
    /// a shortcut press shows; 0 none).
    pub struct UiPressable {
        pub group: Option<Entity>,
        pub feedback_until: f64,
        pub touch: u64,
        pub button_mask: u32,
        pub action_mode: u8,
        pub toggle_mode: bool,
        pub pressed: bool,
        pub disabled: bool,
        pub keep_pressed_outside: bool,
        pub shortcut_feedback: bool,
        pub press_attempt: bool,
        pub pressing_inside: bool,
        pub down: bool,
    }
}

impl Default for UiPressable {
    fn default() -> Self {
        UiPressable {
            group: None,
            feedback_until: 0.0,
            touch: 0,
            button_mask: MOUSE_MASK_LEFT,
            action_mode: ACTION_MODE_BUTTON_RELEASE,
            toggle_mode: false,
            pressed: false,
            disabled: false,
            keep_pressed_outside: false,
            shortcut_feedback: true,
            press_attempt: false,
            pressing_inside: false,
            down: false,
        }
    }
}

component! {
    /// A button group (Godot's ButtonGroup): at most one of the toggle buttons naming it in
    /// `UiPressable::group` is on; with `allow_unpress` that one may be turned off.
    #[derive(Default)]
    pub struct UiButtonGroup { pub allow_unpress: bool }
}

/// Godot's pointing-hand cursor shape (`UiMouse::cursor`), a link button's.
pub const CURSOR_POINTING_HAND: u8 = 2;

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiPressable>();
    registry.register::<UiButtonGroup>();
    super::button_look::register(registry);
    super::texture_button::register(registry);
}

/// Defines the button kinds when they are missing.
pub(crate) fn define_kinds(registry: &mut Registry) {
    let focus = |mode| UiFocus {
        mode,
        ..UiFocus::default()
    };
    // Godot's Button centres its text and trims only the spaces ending a wrapped line.
    let text = |h_align| UiLabel {
        h_align,
        trim_flags: 128,
        ..UiLabel::default()
    };
    if let Some(e) = kinds::define(registry, "button", "Button") {
        registry.insert(e, (UiPressable::default(), UiButton::default()));
        registry.insert(e, (text(text::ALIGN_H_CENTER), focus(FOCUS_ALL)));
    }
    let toggle = UiPressable {
        toggle_mode: true,
        ..UiPressable::default()
    };
    for (name, class, style) in [
        ("check_box", "CheckBox", CHECK_BOX),
        ("check_button", "CheckButton", CHECK_SWITCH),
    ] {
        if let Some(e) = kinds::define(registry, name, class) {
            registry.insert(e, (toggle, UiButton::default(), UiCheck { style }));
            registry.insert(e, (text(text::ALIGN_LEFT), focus(FOCUS_ALL)));
        }
    }
    if let Some(e) = kinds::define(registry, "link_button", "LinkButton") {
        let mouse = UiMouse {
            cursor: CURSOR_POINTING_HAND,
            ..UiMouse::default()
        };
        registry.insert(e, (UiPressable::default(), UiLink::default(), mouse));
        registry.insert(e, (UiLabel::default(), focus(FOCUS_ACCESSIBILITY)));
    }
    if let Some(e) = kinds::define(registry, "texture_button", "TextureButton") {
        let b = (UiPressable::default(), UiTextureButton::default());
        registry.insert(e, b);
        registry.insert(e, (focus(FOCUS_ALL),));
    }
}

/// How long a shortcut press shows, in seconds (Godot's
/// `gui/timers/button_shortcut_feedback_highlight_time`).
const FEEDBACK_SECONDS: f64 = 0.2;

fn pressable(registry: &Registry, e: Entity) -> Option<UiPressable> {
    registry.get::<UiPressable>(e).copied()
}

/// Changes `e`'s `UiPressable` with `f`; writes only when something changed.
fn edit(registry: &mut Registry, e: Entity, f: impl FnOnce(&mut UiPressable)) {
    if let Some(mut p) = pressable(registry, e) {
        f(&mut p);
        if registry.get::<UiPressable>(e) != Some(&p) {
            *registry.get_mut::<UiPressable>(e).unwrap() = p;
        }
    }
}

fn signal(registry: &mut Registry, kind: &str, cause: u32, e: Entity) {
    let ev = events::event(registry, kind, cause, e);
    events::emit(registry, ev, &[]);
}

fn emit_toggled(registry: &mut Registry, e: Entity, on: bool, cause: u32) {
    let mut ev = events::event(registry, "toggled", cause, e);
    ev.i[0] = on as i64;
    events::emit(registry, ev, &[]);
}

/// The buttons of group `g` (Godot's `ButtonGroup::get_buttons`), in Registry order.
pub fn group_buttons(registry: &mut Registry, g: Entity) -> Vec<Entity> {
    let all = all::<UiPressable>(registry).into_iter();
    all.filter(|(_, p)| p.group == Some(g))
        .map(|(e, _)| e)
        .collect()
}

/// The first button of group `g` that reads pressed (Godot's `get_pressed_button`).
pub fn group_pressed_button(registry: &mut Registry, g: Entity) -> Option<Entity> {
    let buttons = group_buttons(registry, g);
    buttons.into_iter().find(|&b| is_pressed(registry, b))
}

/// Whether button `e` reads pressed: its toggle state in toggle mode, else whether it is held
/// (Godot's `is_pressed`).
pub fn is_pressed(registry: &Registry, e: Entity) -> bool {
    pressable(registry, e).is_some_and(|p| {
        if p.toggle_mode {
            p.pressed
        } else {
            p.press_attempt
        }
    })
}

/// Sets toggle button `e` on or off; when it changes, emits `toggled`, and when it turns on
/// first unpresses the rest of its group and emits the group's `pressed` (Godot's
/// `set_pressed`). Does nothing outside toggle mode.
pub fn set_pressed(registry: &mut Registry, e: Entity, on: bool) {
    set_pressed_by(registry, e, on, events::CAUSE_API);
}

/// Sets toggle button `e` on or off without emitting or touching its group (Godot's
/// `set_pressed_no_signal`).
pub fn set_pressed_silent(registry: &mut Registry, e: Entity, on: bool) {
    edit(registry, e, |p| {
        if p.toggle_mode {
            p.pressed = on;
        }
    });
}

fn set_pressed_by(registry: &mut Registry, e: Entity, on: bool, cause: u32) {
    let Some(before) = pressable(registry, e) else {
        return;
    };
    set_pressed_silent(registry, e, on);
    if !before.toggle_mode || before.pressed == on {
        return;
    }
    if on {
        unpress_group(registry, e, cause);
        group_pressed(registry, e, cause);
    }
    let now = pressable(registry, e).is_some_and(|p| p.pressed);
    emit_toggled(registry, e, now, cause);
}

/// Turns toggle mode of `e` on or off; a button on turns off first, with `toggled` (Godot's
/// `set_toggle_mode`).
pub fn set_toggle_mode(registry: &mut Registry, e: Entity, on: bool) {
    if !on {
        set_pressed(registry, e, false);
    }
    edit(registry, e, |p| p.toggle_mode = on);
}

/// Enables or disables button `e`; disabling it while held ends the press with `button_up`
/// (Godot's `set_disabled`).
pub fn set_disabled(registry: &mut Registry, e: Entity, disabled: bool) {
    edit(registry, e, |p| p.disabled = disabled);
    if disabled {
        cancel(registry, e, events::CAUSE_API);
    }
}

/// Ends a press of `e` without acting; a pending `button_down` gets its `button_up`.
fn cancel(registry: &mut Registry, e: Entity, cause: u32) {
    let mut up = false;
    edit(registry, e, |p| {
        p.press_attempt = false;
        p.pressing_inside = false;
        p.touch = 0;
        up = std::mem::take(&mut p.down);
    });
    if up {
        signal(registry, "button_up", cause, e);
    }
}

/// Button `e` lost the focus or the pointer (a drag started from it): a press in progress
/// ends without acting, with `button_up` when one is pending.
pub(crate) fn end_press(registry: &mut Registry, e: Entity, cause: u32) {
    if pressable(registry, e).is_some() {
        cancel(registry, e, cause);
    }
}

fn now(registry: &Registry) -> f64 {
    let core = registry.find_singleton(luna_ecs::CORE);
    core.and_then(|c| registry.get::<luna_ecs::Time>(c))
        .map_or(0.0, |t| t.elapsed)
}

/// Before each routing pass: ends shortcut feedback whose time is up, and ends the presses of
/// buttons that were disabled, hidden or taken out of their root's tree (with `button_up`).
pub(crate) fn sync(registry: &mut Registry) {
    // shortcut: every button is visited each pass; keep a list of held buttons and feedback
    // timers when buttons are many.
    let t = now(registry);
    for (e, p) in all::<UiPressable>(registry) {
        if p.feedback_until > 0.0 && t >= p.feedback_until {
            edit(registry, e, |p| p.feedback_until = 0.0);
        }
        let held = p.press_attempt || p.down || p.touch != 0;
        if held && (p.disabled || input::shown_in(registry, e).is_none()) {
            cancel(registry, e, events::CAUSE_API);
        }
    }
}

/// The other members of `e`'s group turn off; a toggle button in a group without
/// `allow_unpress` stays on (Godot's `_unpress_group`).
fn unpress_group(registry: &mut Registry, e: Entity, cause: u32) {
    let Some(g) = pressable(registry, e).and_then(|p| p.group) else {
        return;
    };
    let allow = registry
        .get::<UiButtonGroup>(g)
        .is_some_and(|g| g.allow_unpress);
    if !allow {
        edit(registry, e, |p| {
            if p.toggle_mode {
                p.pressed = true;
            }
        });
    }
    for other in group_buttons(registry, g) {
        if other != e {
            set_pressed_by(registry, other, false, cause);
        }
    }
}

/// The group of `e` emits `pressed` for it.
fn group_pressed(registry: &mut Registry, e: Entity, cause: u32) {
    if let Some(g) = pressable(registry, e).and_then(|p| p.group) {
        let mut ev = events::event(registry, "pressed", cause, g);
        ev.item = Some(e);
        events::emit(registry, ev, &[]);
    }
}

/// The button acts: a toggle button flips (its group first) and emits `toggled`, then any
/// button emits `pressed`. Returns whether a dialog took the press.
fn act(registry: &mut Registry, e: Entity, cause: u32) -> bool {
    let Some(p) = pressable(registry, e) else {
        return false;
    };
    if p.toggle_mode {
        edit(registry, e, |p| p.pressed = !p.pressed);
        unpress_group(registry, e, cause);
        group_pressed(registry, e, cause);
        let on = pressable(registry, e).is_some_and(|p| p.pressed);
        emit_toggled(registry, e, on, cause);
    }
    pressed(registry, e, cause)
}

/// `e` emits `pressed`; a link button opens its URI first, a dialog's button then acts for its
/// dialog. Returns whether the dialog confirmed or canceled.
fn pressed(registry: &mut Registry, e: Entity, cause: u32) -> bool {
    super::button_look::open_link(registry, e);
    super::menu_button::pressed(registry, e, cause);
    signal(registry, "pressed", cause, e);
    super::graph::pressed(registry, e, cause);
    super::dialog::pressed(registry, e, cause)
}

/// What drives a press.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    Mouse,
    Touch,
    /// `ui_accept` from the focus owner's keys.
    Accept,
}

/// A press or release of `source` on button `e` (Godot's `on_action_event`). Returns whether a
/// dialog took the press.
fn on_action(
    registry: &mut Registry,
    e: Entity,
    pressed: bool,
    source: Source,
    cause: u32,
) -> bool {
    let Some(p) = pressable(registry, e) else {
        return false;
    };
    let touch_inside = source == Source::Touch && pressed && p.pressing_inside;
    if pressed && (source == Source::Accept || hovered(registry, e) || touch_inside) {
        let mut down = false;
        edit(registry, e, |p| {
            p.press_attempt = true;
            p.pressing_inside = true;
            down = !std::mem::replace(&mut p.down, true);
        });
        if down {
            signal(registry, "button_down", cause, e);
        }
    }
    let p = pressable(registry, e).unwrap();
    let mode = if pressed {
        ACTION_MODE_BUTTON_PRESS
    } else {
        ACTION_MODE_BUTTON_RELEASE
    };
    let mut taken = false;
    if p.press_attempt && p.pressing_inside && p.action_mode == mode {
        if p.toggle_mode && mode == ACTION_MODE_BUTTON_PRESS {
            edit(registry, e, |p| {
                p.press_attempt = false;
                p.pressing_inside = false;
                p.touch = 0;
            });
        }
        taken = act(registry, e, cause);
    }
    if !pressed {
        let mut up = false;
        edit(registry, e, |p| {
            p.press_attempt = false;
            p.pressing_inside = false;
            up = std::mem::take(&mut p.down);
        });
        if up {
            signal(registry, "button_up", cause, e);
        }
    }
    taken
}

/// Pointer input delivered to node `e` (Godot's `BaseButton::gui_input`): a button of its
/// mask presses and releases it, a finger holds it, motion while held tracks whether the
/// pointer is over it. Consumes nothing: the button's mouse filter does.
pub(crate) fn pointer(registry: &mut Registry, e: Entity, r: &InputEvent, at: [f32; 2]) -> bool {
    let Some(p) = pressable(registry, e).filter(|p| !p.disabled) else {
        return false;
    };
    let cause = if r.cause == INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_POINTER
    };
    let pressed = r.flags & INPUT_PRESSED != 0;
    match r.kind {
        INPUT_MOUSE_BUTTON if p.button_mask & input::button_bit(registry, r.code) != 0 => {
            on_action(registry, e, pressed, Source::Mouse, cause);
        }
        INPUT_POINTER_MOVED if p.press_attempt => {
            let inside = input::has_point(registry, e, at);
            edit(registry, e, |p| p.pressing_inside = inside);
        }
        INPUT_TOUCH => {
            let (start, end) = input::touch_phase(registry, r);
            let finger = r.id + 1;
            if p.touch == 0 && start {
                let inside = input::has_point(registry, e, at);
                edit(registry, e, |p| {
                    p.touch = finger;
                    p.press_attempt = true;
                    p.pressing_inside = inside;
                });
                on_action(registry, e, true, Source::Touch, cause);
            } else if p.touch == finger && end {
                edit(registry, e, |p| p.touch = 0);
                on_action(registry, e, false, Source::Touch, cause);
            } else if p.touch == finger && p.press_attempt {
                let inside = input::has_point(registry, e, at);
                edit(registry, e, |p| p.pressing_inside = inside);
            }
        }
        _ => {}
    }
    false
}

/// A key or gamepad record delivered to focus owner `e`: `ui_accept` (matched exactly, repeats
/// ignored) presses and releases it like the mouse. Consumes nothing, as Godot's button, unless
/// the press confirmed or canceled a dialog.
pub(crate) fn key(registry: &mut Registry, e: Entity, r: &InputEvent, accept: bool) -> bool {
    let active = pressable(registry, e).is_some_and(|p| !p.disabled);
    if active && accept && r.flags & INPUT_REPEAT == 0 {
        let cause = input::key_cause(r);
        let pressed = r.flags & INPUT_PRESSED != 0;
        return on_action(registry, e, pressed, Source::Accept, cause);
    }
    false
}

/// Whether node `e` may take a shortcut: anything but a disabled button.
pub(crate) fn takes_shortcut(registry: &Registry, e: Entity) -> bool {
    pressable(registry, e).is_none_or(|p| !p.disabled)
}

/// Presses button `e` as an accessibility click does (Godot's `_accessibility_action_click`):
/// a toggle button flips (turning on, it unpresses its group and the group emits `pressed`)
/// and emits `toggled`, then `pressed`; no `button_down` or `button_up`. Fails for a disabled
/// button or a non-button.
pub fn press(registry: &mut Registry, e: Entity) -> Result<(), String> {
    press_with(registry, e, events::CAUSE_API)
}

/// [`press`] with the events' cause.
pub(crate) fn press_with(registry: &mut Registry, e: Entity, cause: u32) -> Result<(), String> {
    match pressable(registry, e) {
        Some(p) if !p.disabled => {
            if p.toggle_mode {
                edit(registry, e, |p| p.pressed = !p.pressed);
                if !p.pressed {
                    unpress_group(registry, e, cause);
                    group_pressed(registry, e, cause);
                }
                emit_toggled(registry, e, !p.pressed, cause);
            }
            pressed(registry, e, cause);
            Ok(())
        }
        Some(_) => Err(format!("button {} is disabled", e.to_bits())),
        None => Err(format!("entity {} is no button", e.to_bits())),
    }
}

/// Shortcut of button `e` fired: it acts without `button_down` and `button_up` and, with
/// `shortcut_feedback`, shows pressed for a moment (Godot's `shortcut_input`).
pub(crate) fn shortcut(registry: &mut Registry, e: Entity, cause: u32) {
    let Some(p) = pressable(registry, e) else {
        return;
    };
    act(registry, e, cause);
    if p.shortcut_feedback {
        let until = now(registry) + FEEDBACK_SECONDS;
        edit(registry, e, |p| p.feedback_until = until);
    }
}

fn hovered(registry: &Registry, e: Entity) -> bool {
    registry
        .get::<UiState>(e)
        .is_some_and(|s| s.flags & STATE_HOVERED != 0)
}

pub(crate) use super::button_look::{TextBox, is_text_button, shift, text_color, text_draws};
pub(crate) use super::texture_button::mask_hit;

/// What button `e` draws behind its text.
pub(crate) fn drawing(registry: &Registry, e: Entity) -> Vec<u8> {
    let mut out = super::button_look::drawing(registry, e);
    out.extend(super::texture_button::drawing(registry, e));
    out
}

/// The content minimum of a button kind.
pub(crate) fn measure_fn(registry: &Registry, e: Entity) -> Option<layout::MeasureFn> {
    let min = if is_text_button(registry, e) {
        super::button_look::measure
    } else if registry.get::<UiTextureButton>(e).is_some() {
        super::texture_button::measure
    } else {
        return None;
    };
    // A text button's minimum follows its width only when its text wraps.
    let wraps = registry
        .get::<crate::text::UiLabel>(e)
        .is_some_and(|l| l.autowrap != crate::text::AUTOWRAP_OFF);
    Some(layout::MeasureFn {
        min,
        height_for_width: wraps || registry.get::<UiTextureButton>(e).is_some(),
    })
}

/// The theme items a button reads.
pub(crate) fn theme_items(registry: &Registry, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    super::button_look::theme_items(registry, e)
}

/// Whether node `e` draws as a button.
pub(crate) fn draws(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiPressable>(e).is_some()
}

/// How button `e` shows (`DRAW_*`, Godot's `get_draw_mode`).
pub fn draw_mode(registry: &Registry, e: Entity) -> u8 {
    let Some(p) = registry.get::<UiPressable>(e) else {
        return DRAW_NORMAL;
    };
    if p.disabled {
        DRAW_DISABLED
    } else if p.feedback_until > 0.0 {
        DRAW_HOVER_PRESSED
    } else if !p.press_attempt && hovered(registry, e) {
        if p.pressed {
            DRAW_HOVER_PRESSED
        } else {
            DRAW_HOVER
        }
    } else if p.press_attempt {
        // Held: a toggled-on button previews its release.
        let inside = p.pressing_inside || p.keep_pressed_outside;
        if inside != p.pressed {
            DRAW_PRESSED
        } else {
            DRAW_NORMAL
        }
    } else if p.pressed {
        DRAW_PRESSED
    } else {
        DRAW_NORMAL
    }
}

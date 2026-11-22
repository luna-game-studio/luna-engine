//! Input as Registry data: device singletons, the `InputEvent` channel, actions and action sets,
//! and the per-step `StepInput`.

use std::collections::{HashMap, VecDeque};

use luna_ecs::{
    ChannelDesc, ChannelId, Component, Entity, QueryState, Registry, Symbol, component,
};
use luna_platform::{ActionState, Actions, Ime, Input, MouseButton, Services, key_name, log};
use serde::Serialize;

use crate::PLATFORM;

type PlatformEvent = luna_platform::InputEvent;

/// `InputEvent::kind`: a key press, repeat or release; `code` the physical key, `key` the
/// logical one, the payload the text it types.
pub const INPUT_KEY: u32 = 1;
/// Typed text in the payload.
pub const INPUT_TEXT: u32 = 2;
/// An IME composition began.
pub const INPUT_IME_START: u32 = 3;
/// The composition text (payload) changed; with `INPUT_CARET`, `x` and `y` are the selected
/// byte range.
pub const INPUT_IME_PREEDIT: u32 = 4;
/// The composition ended.
pub const INPUT_IME_END: u32 = 5;
/// Text (payload) to insert at the caret.
pub const INPUT_IME_COMMIT: u32 = 6;
/// Delete `x` bytes before and `y` bytes after the caret or selection.
pub const INPUT_IME_DELETE_SURROUNDING: u32 = 7;
/// The modifiers in `flags` changed.
pub const INPUT_MODIFIERS: u32 = 8;
/// The pointer moved to `x`, `y` (physical pixels).
pub const INPUT_POINTER_MOVED: u32 = 9;
/// The pointer left the window.
pub const INPUT_POINTER_LEFT: u32 = 10;
/// A mouse button (`code`) was pressed or released.
pub const INPUT_MOUSE_BUTTON: u32 = 11;
/// Scroll of `dx`, `dy` lines.
pub const INPUT_WHEEL: u32 = 12;
/// Finger `id` in phase `code` at `x`, `y`.
pub const INPUT_TOUCH: u32 = 13;
/// Gamepad `id` connected.
pub const INPUT_GAMEPAD_CONNECTED: u32 = 14;
/// Gamepad `id` disconnected.
pub const INPUT_GAMEPAD_DISCONNECTED: u32 = 15;
/// Button `code` of gamepad `id` was pressed or released.
pub const INPUT_GAMEPAD_BUTTON: u32 = 16;
/// Axis `code` of gamepad `id` moved to `x`.
pub const INPUT_GAMEPAD_AXIS: u32 = 17;
/// Pinch: scale by `dx` around `x`, `y`.
pub const INPUT_MAGNIFY: u32 = 18;
/// Two fingers at `x`, `y` moved by `dx`, `dy`.
pub const INPUT_PAN: u32 = 19;
/// Files dropped onto the window; the payload is their paths, one per line.
pub const INPUT_FILES_DROPPED: u32 = 20;
/// The window lost focus; everything held was released.
pub const INPUT_FOCUS_LOST: u32 = 21;
/// The records after this come from native window `id` (entity bits of its `NativeWindow`; 0
/// the main window), until the next `INPUT_WINDOW`; each frame's records start in the main
/// window.
pub const INPUT_WINDOW: u32 = 22;
/// The user asked to close the native window the record came from.
pub const INPUT_CLOSE_REQUESTED: u32 = 23;
/// A screen reader (or an agent) asks accessibility node `id` for action `code` (a symbol:
/// `click`, `set_value`, ...). `key` names what it carries (`NONE`, `value`: the payload,
/// `point`: `x`, `y`, `selection`: anchor `x` and focus `y` characters, `custom`: id `x`).
pub const INPUT_ACCESSIBILITY: u32 = 24;
/// Unbounded device movement of `dx`, `dy`, independent of pointer position.
pub const INPUT_POINTER_MOTION: u32 = 25;

/// Modifier bits of `KeyboardState::modifiers` and `InputEvent::flags`.
pub const MOD_SHIFT: u32 = 1;
pub const MOD_CTRL: u32 = 2;
pub const MOD_ALT: u32 = 4;
/// The Windows / Command / Super key.
pub const MOD_META: u32 = 8;
/// `InputEvent::flags`: a press (key and button events).
pub const INPUT_PRESSED: u32 = 16;
/// `InputEvent::flags`: the OS repeats a held key.
pub const INPUT_REPEAT: u32 = 32;
/// `InputEvent::flags`: a preedit with a caret.
pub const INPUT_CARET: u32 = 64;

/// `InputEvent::cause`: input from a device, through the window.
pub const INPUT_CAUSE_DEVICE: u32 = 0;
/// `InputEvent::cause`: input an agent simulated (`platform.input.simulate`).
pub const INPUT_CAUSE_AGENT: u32 = 1;

/// Value of symbol fields that name nothing.
pub const NONE: u32 = u32::MAX;
/// Blob of an `Action`: its bindings as text, one per line (`code:Space`, `pad:south`).
pub const BINDINGS: &str = "luna-platform-module::bindings";
/// Gamepads `GamepadState` holds, by id.
pub const GAMEPADS: usize = 4;

/// Records the `InputEvent` channel keeps.
const CHANNEL_CAPACITY: u32 = 4096;
/// Payload bytes the `InputEvent` channel keeps.
const CHANNEL_PAYLOAD: u32 = 1 << 16;
/// How many input events `platform.input.get` keeps for agents that poll after the frame passed.
const RECENT_INPUT: usize = 64;

component! {
    /// Held physical keys on the `luna.platform` singleton: `keys[..count]` are key code
    /// symbols (`KeyW`, `Space`) in symbol order; `modifiers` the `MOD_*` bits.
    pub struct KeyboardState {
        pub modifiers: u32,
        pub count: u32,
        pub keys: [u32; 14],
    }
}

component! {
    /// The pointer on the `luna.platform` singleton, in physical pixels: position, movement and
    /// scroll (lines) this frame, held mouse buttons (bit 0 left, 1 right, 2 middle, 3 back,
    /// 4 forward) and whether it is over the window.
    pub struct PointerState {
        pub x: f32,
        pub y: f32,
        pub dx: f32,
        pub dy: f32,
        pub wheel_x: f32,
        pub wheel_y: f32,
        pub buttons: u32,
        pub inside: u32,
    }
}

component! {
    /// The cursor shape to show over the window, on the `luna.platform` singleton: an index into
    /// `CursorShape::ALL` (0 arrow, 8 forbidden; Godot's `CursorShape` values). Shown at the
    /// start of the next frame when it changed; `luna.ui` writes it from the hovered node.
    #[derive(Default)]
    pub struct PointerCursor {
        pub shape: u32,
    }
}

component! {
    /// Gamepads 0 to 3 on the `luna.platform` singleton: `connected` bit per pad, held buttons
    /// per pad (bit `GamepadButton as u32`), and six axes per pad at `pad * 6 + axis`.
    pub struct GamepadState {
        pub connected: u32,
        pub buttons: [u32; 4],
        pub axes: [f32; 24],
    }
}

component! {
    /// A record of the `luna-platform-module::InputEvent` channel, sent in `First` in the order
    /// the input happened. `kind` is an `INPUT_*` value; the other fields as each kind says.
    /// `code` and `key` are symbols (`NONE` when unused). `cause` is an `INPUT_CAUSE_*` value;
    /// `buttons` the mouse buttons held after the event (`PointerState::buttons` bits).
    pub struct InputEvent {
        pub kind: u32,
        pub code: u32,
        pub key: u32,
        pub flags: u32,
        pub cause: u32,
        pub buttons: u32,
        pub id: u64,
        pub x: f32,
        pub y: f32,
        pub dx: f32,
        pub dy: f32,
    }
}

component! {
    /// The screen reader on the `luna.platform` singleton (the main window's) or on a
    /// `NativeWindow` entity (that window's, once one asked): `active` 1 while one is attached and
    /// reads the window's accessibility tree; `requests` counts its requests for the whole tree.
    pub struct ScreenReader {
        pub active: u32,
        pub requests: u32,
    }
}

component! {
    /// A group of actions, its children. Actions of a disabled set are never pressed.
    pub struct ActionSet {
        pub name: u32,
        pub enabled: u32,
    }
}

component! {
    /// While any active entity holds this tag, blocks action sets other than `ui`.
    #[derive(Default)]
    pub struct GameplayInputBlocked {}
}

component! {
    /// A named input action, driven by the bindings in its `BINDINGS` blob and updated in
    /// `First`. `presses` and `releases` count every press and release so far.
    pub struct Action {
        pub name: u32,
        pub deadzone: f32,
        pub pressed: u32,
        pub just_pressed: u32,
        pub just_released: u32,
        pub strength: f32,
        pub presses: u32,
        pub releases: u32,
    }
}

component! {
    /// On an action: code holds it pressed with `strength` (0 to 1) for `owner` (Godot's
    /// `Input.action_press`), until the component is removed or `owner` is despawned. The
    /// action's strength is the strongest of the hold and its bindings. See [`press_action`].
    pub struct ActionHold {
        pub owner: Option<Entity>,
        pub strength: f32,
    }
}

component! {
    /// An action's input for the current fixed step, written in `Fixed` before
    /// `fixed.gameplay`: held state, and the presses and releases since the last step, so each
    /// one reaches exactly one step however many steps a frame runs. `seen_*` are the action's
    /// counters already handed to a step.
    pub struct StepInput {
        pub pressed: u32,
        pub strength: f32,
        pub presses: u32,
        pub releases: u32,
        pub seen_presses: u32,
        pub seen_releases: u32,
    }
    flags: ROLLBACK
}

impl Default for ActionSet {
    fn default() -> Self {
        ActionSet {
            name: NONE,
            enabled: 1,
        }
    }
}

impl Default for Action {
    fn default() -> Self {
        Action {
            name: NONE,
            deadzone: luna_platform::DEFAULT_DEADZONE,
            pressed: 0,
            just_pressed: 0,
            just_released: 0,
            strength: 0.0,
            presses: 0,
            releases: 0,
        }
    }
}

impl InputEvent {
    /// A record read back from its channel bytes.
    pub fn from_bytes(b: &[u8]) -> InputEvent {
        assert_eq!(b.len(), size_of::<InputEvent>(), "InputEvent record size");
        // SAFETY: `InputEvent` is plain data valid for any bytes of its size.
        unsafe { (b.as_ptr() as *const InputEvent).read_unaligned() }
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: `InputEvent` is plain `repr(C)` data without padding.
        unsafe { std::slice::from_raw_parts(self as *const Self as *const u8, size_of::<Self>()) }
    }
}

impl KeyboardState {
    pub fn holds(&self, key: luna_ecs::Symbol) -> bool {
        self.keys[..self.count as usize].contains(&key.0)
    }
}

/// Whether the physical key is held, from the `KeyboardState` singleton.
pub fn key_held(registry: &Registry, code: luna_platform::KeyCode) -> bool {
    let held = registry
        .find_singleton(PLATFORM)
        .and_then(|p| registry.get::<KeyboardState>(p));
    let key = registry.symbol(&format!("{code:?}"));
    matches!((held, key), (Some(h), Some(k)) if h.holds(k))
}

/// The first action named `name`.
pub fn action(registry: &mut Registry, name: &str) -> Option<Entity> {
    let name = registry.symbol(name)?.0;
    let mut found = None;
    registry
        .query::<(Entity, &Action)>()
        .for_each(registry, |(e, a)| {
            if a.name == name && found.is_none() {
                found = Some(e);
            }
        });
    found
}

fn gameplay_blocked(registry: &Registry) -> bool {
    registry
        .component_id::<GameplayInputBlocked>()
        .is_some_and(|id| {
            registry
                .entities_with(vec![id])
                .is_ok_and(|mut rows| rows.next().is_some())
        })
}

fn set_enabled(registry: &Registry, e: Entity, gameplay_blocked: bool) -> bool {
    registry
        .parent(e)
        .and_then(|p| registry.get::<ActionSet>(p))
        .is_none_or(|s| {
            s.enabled != 0
                && (!gameplay_blocked || registry.symbol_name(Symbol(s.name)) == Some("ui"))
        })
}

/// Holds action `e` pressed with `strength` (clamped to 0..1) for `owner` until
/// [`release_action`] or until `owner` is despawned (Godot's `Input.action_press`). The action
/// shows it at once, so systems later in the frame see the press.
pub fn press_action(registry: &mut Registry, e: Entity, strength: f32, owner: Option<Entity>) {
    let strength = strength.clamp(0.0, 1.0);
    registry.insert(e, (ActionHold { owner, strength },));
    let Some(&a) = registry
        .get::<Action>(e)
        .filter(|_| set_enabled(registry, e, gameplay_blocked(registry)))
    else {
        return;
    };
    let new = (a.pressed == 0) as u32;
    // shortcut: until the next frame the hold's strength stands alone, even when a binding is
    // stronger.
    let next = Action {
        pressed: 1,
        just_pressed: a.just_pressed | new,
        presses: a.presses.wrapping_add(new),
        strength,
        ..a
    };
    if next != a {
        *registry.get_mut::<Action>(e).unwrap() = next;
    }
}

/// Ends `owner`'s hold on action `e` (Godot's `Input.action_release`); the action is released
/// at once. Holds of other owners stay. A binding that is still held presses it again at the
/// next frame.
pub fn release_action(registry: &mut Registry, e: Entity, owner: Option<Entity>) {
    if registry
        .get::<ActionHold>(e)
        .is_none_or(|h| h.owner != owner)
    {
        return;
    }
    registry.remove::<ActionHold>(e);
    let Some(&a) = registry.get::<Action>(e).filter(|a| a.pressed != 0) else {
        return;
    };
    *registry.get_mut::<Action>(e).unwrap() = Action {
        pressed: 0,
        just_released: 1,
        releases: a.releases.wrapping_add(1),
        strength: 0.0,
        ..a
    };
}

/// The default gameplay set, bound like most PC and console games.
const GAMEPLAY: &[(&str, &[&str])] = &[
    ("move_forward", &["code:KeyW", "pad:left_y-"]),
    ("move_back", &["code:KeyS", "pad:left_y+"]),
    ("move_left", &["code:KeyA", "pad:left_x-"]),
    ("move_right", &["code:KeyD", "pad:left_x+"]),
    ("look_up", &["pad:right_y-"]),
    ("look_down", &["pad:right_y+"]),
    ("look_left", &["pad:right_x-"]),
    ("look_right", &["pad:right_x+"]),
    ("jump", &["code:Space", "pad:south"]),
    ("fire", &["mouse:Left", "pad:trigger_right+"]),
];

/// Spawns an action under `set`.
pub(crate) fn spawn_action(
    registry: &mut Registry,
    set: Entity,
    name: &str,
    a: &luna_platform::Action,
) {
    let action = Action {
        name: registry.intern(name).0,
        deadzone: a.deadzone,
        ..Action::default()
    };
    let e = registry.spawn((action,));
    write_bindings(registry, e, a);
    registry
        .attach(e, set, None)
        .expect("a new action attaches");
}

pub(crate) fn write_bindings(registry: &mut Registry, e: Entity, a: &luna_platform::Action) {
    let text: Vec<String> = a.bindings.iter().map(|b| b.to_string()).collect();
    let blob = registry.register_blob(BINDINGS);
    registry.set_blob(e, blob, text.join("\n").into_bytes());
}

/// Spawns an empty enabled action set.
pub(crate) fn spawn_set(registry: &mut Registry, name: &str) -> Entity {
    let set = ActionSet {
        name: registry.intern(name).0,
        enabled: 1,
    };
    registry.spawn((set,))
}

/// Spawns the `ui` set (Godot's `ui_*` actions) and the `gameplay` set.
pub(crate) fn spawn_default_sets(registry: &mut Registry, apple: bool) {
    let ui = spawn_set(registry, "ui");
    for (name, a) in Actions::ui_for(apple).iter() {
        spawn_action(registry, ui, name, a);
    }
    let gameplay = spawn_set(registry, "gameplay");
    for (name, bindings) in GAMEPLAY {
        let a = luna_platform::Action {
            bindings: bindings.iter().map(|b| b.parse().unwrap()).collect(),
            deadzone: luna_platform::DEFAULT_DEADZONE,
        };
        spawn_action(registry, gameplay, name, &a);
    }
}

pub(crate) fn register(registry: &mut Registry) -> ChannelId {
    registry.register::<KeyboardState>();
    registry.register::<PointerState>();
    registry.register::<GamepadState>();
    registry.register::<PointerCursor>();
    registry.register::<ScreenReader>();
    registry.register::<ActionSet>();
    registry.register::<GameplayInputBlocked>();
    registry.register::<Action>();
    registry.register::<StepInput>();
    registry.register::<ActionHold>();
    registry.register_blob(BINDINGS);
    registry
        .register_channel(ChannelDesc {
            record: InputEvent::descriptor(),
            capacity: CHANNEL_CAPACITY,
            payload_bytes: CHANNEL_PAYLOAD,
        })
        .expect("the InputEvent channel registers")
}

/// What `luna.platform` keeps between frames: the input state rebuilt from the handed events,
/// the recent events, and each action's parsed bindings.
pub(crate) struct Cache {
    pub input: Input,
    pub recent: VecDeque<PlatformEvent>,
    /// Simulated input waiting for the next frame.
    pub agent: Vec<PlatformEvent>,
    /// Mouse buttons held after the last sent event.
    buttons: u32,
    /// The `PointerCursor` shape last shown.
    cursor: u32,
    pub apple: bool,
    channel: ChannelId,
    last_cursor: Option<(f32, f32)>,
    actions: QueryState<(Entity, &'static Action)>,
    /// Parsed bindings by action, with the blob bytes they came from.
    bindings: HashMap<Entity, (Box<[u8]>, luna_platform::Action)>,
}

impl Cache {
    pub fn new(registry: &mut Registry, channel: ChannelId) -> Self {
        Cache {
            input: Input::default(),
            recent: VecDeque::new(),
            agent: Vec::new(),
            buttons: 0,
            cursor: 0,
            apple: luna_platform::command_is_meta(),
            channel,
            last_cursor: None,
            actions: registry.query(),
            bindings: HashMap::new(),
        }
    }

    /// Replays the frame's events, applies queued and simulated ones and publishes the result.
    pub fn ingest(
        &mut self,
        registry: &mut Registry,
        events: Vec<PlatformEvent>,
        services: &Services,
    ) {
        self.input.end_frame();
        for e in events {
            self.input.record(e);
        }
        for e in services.take_input() {
            self.input.apply(e);
        }
        let agent = self.input.events.len();
        for e in std::mem::take(&mut self.agent) {
            self.input.apply(e);
        }
        self.recent.extend(self.input.events.iter().cloned());
        let excess = self.recent.len().saturating_sub(RECENT_INPUT);
        self.recent.drain(..excess);
        self.publish_devices(registry, services);
        self.send_events(registry, agent);
        self.update_actions(registry);
        self.show_cursor(registry, services);
    }

    fn show_cursor(&mut self, registry: &mut Registry, services: &Services) {
        let platform = registry.singleton(PLATFORM);
        let shape = registry
            .get::<PointerCursor>(platform)
            .map_or(0, |c| c.shape);
        let Some(&s) = luna_platform::CursorShape::ALL.get(shape as usize) else {
            return;
        };
        if shape != self.cursor {
            self.cursor = shape;
            let shown = services.set_cursor(luna_platform::Cursor::Shape(s));
            shown.expect("a cursor shape is always valid");
        }
    }

    fn publish_devices(&mut self, registry: &mut Registry, services: &Services) {
        let input = &self.input;
        let mut keys: Vec<u32> = input
            .keys
            .iter_pressed()
            .map(|k| registry.intern(&format!("{k:?}")).0)
            .collect();
        keys.sort_unstable();
        // shortcut: more than 14 held keys are dropped; widen `keys` if a game needs more.
        keys.truncate(14);
        let mut keyboard = KeyboardState {
            modifiers: modifier_bits(input.modifiers),
            count: keys.len() as u32,
            keys: [0; 14],
        };
        keyboard.keys[..keys.len()].copy_from_slice(&keys);

        let (x, y) = input.cursor.unwrap_or_default();
        let (dx, dy) = match (self.last_cursor, input.cursor) {
            (Some((x0, y0)), Some((x1, y1))) => (x1 - x0, y1 - y0),
            _ => (0.0, 0.0),
        };
        self.last_cursor = input.cursor;
        let pointer = PointerState {
            x,
            y,
            dx,
            dy,
            wheel_x: input.wheel.0,
            wheel_y: input.wheel.1,
            buttons: input.mouse_buttons.iter_pressed().map(button_bit).sum(),
            inside: input.cursor.is_some() as u32,
        };

        let mut pads = GamepadState {
            connected: 0,
            buttons: [0; 4],
            axes: [0.0; 24],
        };
        // shortcut: gamepads with ids from 4 on are left out; widen `GamepadState` for more.
        for (&id, pad) in input
            .gamepads
            .iter()
            .filter(|(id, _)| (**id as usize) < GAMEPADS)
        {
            let i = id as usize;
            pads.connected |= 1 << id;
            pads.buttons[i] = pad.buttons.iter_pressed().map(|b| 1 << b as u32).sum();
            pads.axes[i * 6..i * 6 + 6].copy_from_slice(&pad.axes);
        }

        let reader = ScreenReader {
            active: services.a11y_active() as u32,
            requests: services.a11y_requests(),
        };
        let platform = registry.singleton(PLATFORM);
        set_if_changed(registry, platform, reader);
        set_if_changed(registry, platform, keyboard);
        set_if_changed(registry, platform, pointer);
        set_if_changed(registry, platform, pads);
    }

    /// Sends the frame's events; those from index `agent` on were simulated, and start in the
    /// main window.
    fn send_events(&mut self, registry: &mut Registry, agent: usize) {
        let mut window = 0;
        for (i, e) in self.input.events.iter().enumerate() {
            if i == agent && window != 0 {
                let (mut main, _) = record(registry, &PlatformEvent::Window { window: 0 });
                (main.buttons, main.cause) = (self.buttons, INPUT_CAUSE_AGENT);
                if let Err(err) = registry.send_event(self.channel, main.bytes(), &[]) {
                    log::warn!("input event not sent: {err}");
                }
            }
            if let PlatformEvent::Window { window: w } = e {
                window = *w;
            }
            self.buttons = match e {
                PlatformEvent::MouseButton { button, pressed } if *pressed => {
                    self.buttons | button_bit(*button)
                }
                PlatformEvent::MouseButton { button, .. } => self.buttons & !button_bit(*button),
                PlatformEvent::FocusLost => 0,
                _ => self.buttons,
            };
            let (mut record, payload) = record(registry, e);
            record.buttons = self.buttons;
            if i >= agent {
                record.cause = INPUT_CAUSE_AGENT;
            }
            if let Err(err) = registry.send_event(self.channel, record.bytes(), payload.as_bytes())
            {
                log::warn!("input event not sent: {err}");
            }
        }
    }

    fn update_actions(&mut self, registry: &mut Registry) {
        let mut rows = Vec::new();
        self.actions.for_each(registry, |(e, a)| rows.push((e, *a)));
        let blob = registry.register_blob(BINDINGS);
        let mut missing = Vec::new();
        let gameplay_blocked = gameplay_blocked(registry);
        for &(e, a) in &rows {
            let enabled = set_enabled(registry, e, gameplay_blocked);
            let was = a.pressed != 0;
            let hold = registry.get::<ActionHold>(e).copied();
            if hold.is_some_and(|h| h.owner.is_some_and(|o| !registry.contains(o))) {
                registry.remove::<ActionHold>(e);
            }
            let hold = hold.filter(|h| h.owner.is_none_or(|o| registry.contains(o)));
            let s = if enabled {
                let bytes = registry.blob(e, blob).unwrap_or_default();
                let action = bindings_of(&mut self.bindings, e, bytes);
                action.deadzone = a.deadzone;
                let mut s = action.state(&self.input, self.apple, was);
                if let Some(h) = hold {
                    s = ActionState {
                        pressed: true,
                        just_pressed: !was,
                        just_released: false,
                        strength: s.strength.max(h.strength),
                    };
                }
                s
            } else {
                ActionState {
                    just_released: was,
                    ..ActionState::default()
                }
            };
            let next = Action {
                pressed: s.pressed as u32,
                just_pressed: s.just_pressed as u32,
                just_released: s.just_released as u32,
                strength: s.strength,
                presses: a.presses.wrapping_add(s.just_pressed as u32),
                releases: a.releases.wrapping_add(s.just_released as u32),
                ..a
            };
            if registry.get::<StepInput>(e).is_none() {
                missing.push((e, a));
            }
            if next != a {
                *registry.get_mut::<Action>(e).unwrap() = next;
            }
        }
        // A new action's earlier counts belong to no step.
        for (e, a) in missing {
            let step = StepInput {
                pressed: 0,
                strength: 0.0,
                presses: 0,
                releases: 0,
                seen_presses: a.presses,
                seen_releases: a.releases,
            };
            registry.insert(e, (step,));
        }
        self.bindings
            .retain(|e, _| rows.iter().any(|(r, _)| r == e));
    }
}

/// The parsed bindings of action `e`, parsed again when its blob changed.
fn bindings_of<'a>(
    cache: &'a mut HashMap<Entity, (Box<[u8]>, luna_platform::Action)>,
    e: Entity,
    bytes: &[u8],
) -> &'a mut luna_platform::Action {
    let stale = cache.get(&e).is_none_or(|(b, _)| **b != *bytes);
    if stale {
        let text = String::from_utf8_lossy(bytes);
        let bindings = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .filter_map(|l| {
                l.trim()
                    .parse()
                    .inspect_err(|err| log::warn!("action bindings: {err}"))
                    .ok()
            })
            .collect();
        let action = luna_platform::Action {
            bindings,
            deadzone: luna_platform::DEFAULT_DEADZONE,
        };
        cache.insert(e, (bytes.into(), action));
    }
    &mut cache.get_mut(&e).unwrap().1
}

/// Copies each action's state and its presses and releases since the last step into its
/// `StepInput`.
pub(crate) fn step_input(registry: &mut Registry, q: &mut QueryState<(&Action, &mut StepInput)>) {
    q.for_each_sys(registry, |(a, mut s)| {
        let next = StepInput {
            pressed: a.pressed,
            strength: a.strength,
            presses: a.presses.wrapping_sub(s.seen_presses),
            releases: a.releases.wrapping_sub(s.seen_releases),
            seen_presses: a.presses,
            seen_releases: a.releases,
        };
        if *s != next {
            *s = next;
        }
    });
}

fn set_if_changed<T: Component + PartialEq>(registry: &mut Registry, e: Entity, v: T) {
    if registry.get::<T>(e) != Some(&v) {
        registry.insert(e, (v,));
    }
}

fn bit(on: bool, b: u32) -> u32 {
    if on { b } else { 0 }
}

fn modifier_bits(m: luna_platform::Modifiers) -> u32 {
    bit(m.shift, MOD_SHIFT) | bit(m.ctrl, MOD_CTRL) | bit(m.alt, MOD_ALT) | bit(m.meta, MOD_META)
}

fn button_bit(b: MouseButton) -> u32 {
    match b {
        MouseButton::Left => 1,
        MouseButton::Right => 2,
        MouseButton::Middle => 4,
        MouseButton::Back => 8,
        MouseButton::Forward => 16,
        MouseButton::Other(_) => 0,
    }
}

/// The name an enum serializes to (`south`, `left_x`).
fn serde_name(v: &impl Serialize) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// The channel record of one event, and its payload.
fn record(registry: &mut Registry, e: &PlatformEvent) -> (InputEvent, String) {
    let mut r = InputEvent {
        kind: 0,
        code: NONE,
        key: NONE,
        flags: 0,
        cause: INPUT_CAUSE_DEVICE,
        buttons: 0,
        id: 0,
        x: 0.0,
        y: 0.0,
        dx: 0.0,
        dy: 0.0,
    };
    let mut payload = String::new();
    let pressed = |p: bool| bit(p, INPUT_PRESSED);
    match e {
        PlatformEvent::Key(k) => {
            r.kind = INPUT_KEY;
            r.code = k
                .code
                .map_or(NONE, |c| registry.intern(&format!("{c:?}")).0);
            r.key = registry.intern(&key_name(&k.key)).0;
            r.flags = modifier_bits(k.modifiers) | pressed(k.pressed) | bit(k.repeat, INPUT_REPEAT);
            payload = k.text.clone().unwrap_or_default();
        }
        PlatformEvent::Text { text } => {
            r.kind = INPUT_TEXT;
            payload = text.clone();
        }
        PlatformEvent::Ime(ime) => match ime {
            Ime::Start => r.kind = INPUT_IME_START,
            Ime::Preedit { text, cursor } => {
                r.kind = INPUT_IME_PREEDIT;
                if let Some((a, b)) = cursor {
                    (r.flags, r.x, r.y) = (INPUT_CARET, *a as f32, *b as f32);
                }
                payload = text.clone();
            }
            Ime::End => r.kind = INPUT_IME_END,
            Ime::Commit { text } => {
                r.kind = INPUT_IME_COMMIT;
                payload = text.clone();
            }
            Ime::DeleteSurrounding {
                before_bytes,
                after_bytes,
            } => {
                r.kind = INPUT_IME_DELETE_SURROUNDING;
                (r.x, r.y) = (*before_bytes as f32, *after_bytes as f32);
            }
        },
        PlatformEvent::Modifiers(m) => {
            r.kind = INPUT_MODIFIERS;
            r.flags = modifier_bits(*m);
        }
        PlatformEvent::PointerMoved { x, y } => {
            (r.kind, r.x, r.y) = (INPUT_POINTER_MOVED, *x, *y);
        }
        PlatformEvent::PointerMotion { dx, dy } => {
            (r.kind, r.dx, r.dy) = (INPUT_POINTER_MOTION, *dx, *dy);
        }
        PlatformEvent::PointerLeft => r.kind = INPUT_POINTER_LEFT,
        PlatformEvent::MouseButton { button, pressed: p } => {
            r.kind = INPUT_MOUSE_BUTTON;
            r.code = registry.intern(&format!("{button:?}")).0;
            r.flags = pressed(*p);
        }
        PlatformEvent::Wheel { x, y } => (r.kind, r.dx, r.dy) = (INPUT_WHEEL, *x, *y),
        PlatformEvent::Touch { id, phase, x, y } => {
            (r.kind, r.id, r.x, r.y) = (INPUT_TOUCH, *id, *x, *y);
            r.code = registry.intern(&format!("{phase:?}")).0;
        }
        PlatformEvent::GamepadConnected { gamepad } => {
            (r.kind, r.id) = (INPUT_GAMEPAD_CONNECTED, *gamepad as u64);
        }
        PlatformEvent::GamepadDisconnected { gamepad } => {
            (r.kind, r.id) = (INPUT_GAMEPAD_DISCONNECTED, *gamepad as u64);
        }
        PlatformEvent::GamepadButton {
            gamepad,
            button,
            pressed: p,
        } => {
            (r.kind, r.id, r.flags) = (INPUT_GAMEPAD_BUTTON, *gamepad as u64, pressed(*p));
            r.code = registry.intern(&serde_name(button)).0;
        }
        PlatformEvent::GamepadAxis {
            gamepad,
            axis,
            value,
        } => {
            (r.kind, r.id, r.x) = (INPUT_GAMEPAD_AXIS, *gamepad as u64, *value);
            r.code = registry.intern(&serde_name(axis)).0;
        }
        PlatformEvent::MagnifyGesture { x, y, factor } => {
            (r.kind, r.x, r.y, r.dx) = (INPUT_MAGNIFY, *x, *y, *factor);
        }
        PlatformEvent::PanGesture { x, y, dx, dy } => {
            (r.kind, r.x, r.y, r.dx, r.dy) = (INPUT_PAN, *x, *y, *dx, *dy);
        }
        PlatformEvent::FilesDropped { paths } => {
            r.kind = INPUT_FILES_DROPPED;
            payload = paths.join("\n");
        }
        PlatformEvent::FocusLost => r.kind = INPUT_FOCUS_LOST,
        PlatformEvent::Accessibility { node, action, data } => {
            use luna_platform::A11yData as D;
            (r.kind, r.id) = (INPUT_ACCESSIBILITY, *node);
            r.code = registry.intern(action).0;
            let kind = match data {
                D::None => None,
                D::Value { value } => {
                    payload = value.clone();
                    Some("value")
                }
                D::Point { x, y } => {
                    (r.x, r.y) = (*x as f32, *y as f32);
                    Some("point")
                }
                D::Selection { anchor, focus } => {
                    (r.x, r.y) = (*anchor as f32, *focus as f32);
                    Some("selection")
                }
                D::Custom { id } => {
                    r.x = *id as f32;
                    Some("custom")
                }
            };
            r.key = kind.map_or(NONE, |k| registry.intern(k).0);
        }
        PlatformEvent::Window { window } => (r.kind, r.id) = (INPUT_WINDOW, *window),
        PlatformEvent::CloseRequested => r.kind = INPUT_CLOSE_REQUESTED,
    }
    (r, payload)
}

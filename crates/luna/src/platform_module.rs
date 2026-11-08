use std::collections::BTreeMap;

use luna_app::{
    App, CapError, CapabilityDesc, Effects, Example, Module, ModuleContext, ModuleError,
    ModuleManifest,
};
use luna_platform::{
    Action, Actions, Cursor, CursorShape, Ime, ImeArea, ImeRequest, Input, InputEvent, Services,
    TextPurpose, Time,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::{AppExit, MainWindow};

/// Exposes the platform layer (window, frame timing, input, input actions, clipboard, cursor,
/// IME, virtual keyboard, simulated input, exit) as agent capabilities.
pub struct PlatformModule;

/// The main window's title as last set, kept while headless too.
struct WindowTitle(String);

fn no_args() -> Value {
    json!({ "type": "object", "properties": {} })
}

fn invalid(e: impl std::fmt::Display) -> CapError {
    CapError::InvalidArgs(e.to_string())
}

fn parse<T: DeserializeOwned>(v: Value) -> Result<T, CapError> {
    serde_json::from_value(v).map_err(invalid)
}

/// The services of the window, or the in-memory ones when headless.
fn services(app: &mut App) -> Services {
    if app.world.resource::<Services>().is_none() {
        app.world.insert_resource(Services::default());
    }
    app.world.resource::<Services>().unwrap().clone()
}

fn actions(app: &mut App) -> &mut Actions {
    if app.world.resource::<Actions>().is_none() {
        app.world.insert_resource(Actions::ui());
    }
    app.world.resource_mut::<Actions>().unwrap()
}

fn info(app: &mut App, _: Value) -> Result<Value, CapError> {
    let cursor = serde_json::to_value(services(app).cursor()).unwrap_or_default();
    let w = &app.world;
    let time = w.resource::<Time>();
    let window = w.resource::<MainWindow>().map(|MainWindow(win)| {
        let size = win.inner_size();
        json!({ "width": size.width, "height": size.height, "scale_factor": win.scale_factor() })
    });
    let title = w.resource::<WindowTitle>().map(|t| t.0.clone());
    Ok(json!({
        "title": title,
        "frame": time.map_or(0, |t| t.frame),
        "delta_ms": time.map_or(0.0, |t| t.delta.as_secs_f64() * 1000.0),
        "elapsed_s": time.map_or(0.0, |t| t.elapsed.as_secs_f64()),
        "window": window,
        "cursor": cursor,
    }))
}

fn set_title(app: &mut App, args: Value) -> Result<Value, CapError> {
    let title = args
        .get("title")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("`title` must be a string"))?;
    if let Some(MainWindow(window)) = app.world.resource::<MainWindow>() {
        luna_platform::set_title(window, title);
    }
    app.world.insert_resource(WindowTitle(title.into()));
    Ok(json!({ "title": title }))
}

fn sorted(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut v: Vec<String> = names.collect();
    v.sort();
    v
}

fn input(app: &mut App, _: Value) -> Result<Value, CapError> {
    let default = Input::default();
    let input = app.world.resource::<Input>().unwrap_or(&default);
    let mut text = String::new();
    for event in &input.events {
        match event {
            InputEvent::Text { text: t } | InputEvent::Ime(Ime::Commit { text: t }) => {
                text.push_str(t)
            }
            _ => {}
        }
    }
    let gamepads: BTreeMap<String, Value> = input
        .gamepads
        .iter()
        .map(|(id, pad)| {
            let mut buttons: Vec<_> = pad.buttons.iter_pressed().collect();
            buttons.sort();
            (
                id.to_string(),
                json!({ "buttons": buttons, "axes": pad.axes }),
            )
        })
        .collect();
    let touches: Vec<Value> = input
        .touches
        .iter()
        .map(|(id, (x, y))| json!({ "id": id, "x": x, "y": y }))
        .collect();
    let held = app.world.resource::<Actions>().map(|a| {
        sorted(
            a.iter()
                .filter(|(n, _)| a.pressed(n))
                .map(|(n, _)| n.to_string()),
        )
    });
    Ok(json!({
        "keys": sorted(input.keys.iter_pressed().map(|k| format!("{k:?}"))),
        "mouse_buttons": sorted(input.mouse_buttons.iter_pressed().map(|b| format!("{b:?}"))),
        "modifiers": input.modifiers,
        "cursor": input.cursor.map(|(x, y)| json!([x, y])),
        "wheel": [input.wheel.0, input.wheel.1],
        "text": text,
        "touches": touches,
        "gamepads": gamepads,
        "actions": held.unwrap_or_default(),
    }))
}

fn clipboard_get(app: &mut App, args: Value) -> Result<Value, CapError> {
    let services = services(app);
    let primary = args.get("primary").and_then(Value::as_bool) == Some(true);
    let text = if primary {
        services.primary()
    } else {
        services.clipboard()
    };
    Ok(json!({ "text": text }))
}

fn clipboard_set(app: &mut App, args: Value) -> Result<Value, CapError> {
    let text = args
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("`text` must be a string"))?;
    let services = services(app);
    if args.get("primary").and_then(Value::as_bool) == Some(true) {
        services.set_primary(text);
    } else {
        services.set_clipboard(text);
    }
    Ok(json!({ "text": text }))
}

fn set_cursor(app: &mut App, args: Value) -> Result<Value, CapError> {
    let cursor: Cursor = parse(args)?;
    services(app).set_cursor(cursor.clone()).map_err(invalid)?;
    Ok(json!({ "cursor": cursor }))
}

fn area_json(a: ImeArea) -> Value {
    json!([a.x, a.y, a.width, a.height])
}

fn ime_get(app: &mut App, _: Value) -> Result<Value, CapError> {
    let services = services(app);
    let ime = services.ime();
    let preedit = app
        .world
        .resource::<Input>()
        .and_then(|i| i.preedit.clone())
        .map(|p| json!({ "text": p.text, "cursor": p.cursor }));
    Ok(json!({
        "enabled": ime.is_some(),
        "purpose": ime.map(|i| i.purpose),
        "area": ime.map(|i| area_json(i.area)),
        "preedit": preedit,
        "virtual_keyboard": services.virtual_keyboard(),
    }))
}

fn ime_set(app: &mut App, args: Value) -> Result<Value, CapError> {
    let enabled = args
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| invalid("`enabled` must be a boolean"))?;
    let services = services(app);
    let request = if enabled {
        let current = services.ime();
        let purpose = match args.get("purpose") {
            Some(p) => parse::<TextPurpose>(p.clone())?,
            None => current.map_or(TextPurpose::Text, |c| c.purpose),
        };
        let area = match args.get("area") {
            Some(a) => {
                let [x, y, width, height] = parse::<[f32; 4]>(a.clone())?;
                ImeArea {
                    x,
                    y,
                    width,
                    height,
                }
            }
            None => current.map_or(ImeArea::default(), |c| c.area),
        };
        ImeRequest::Enable { purpose, area }
    } else {
        ImeRequest::Disable
    };
    services.request_ime(request);
    ime_get(app, Value::Null)
}

fn virtual_keyboard_set(app: &mut App, args: Value) -> Result<Value, CapError> {
    let visible = args
        .get("visible")
        .and_then(Value::as_bool)
        .ok_or_else(|| invalid("`visible` must be a boolean"))?;
    let services = services(app);
    if visible {
        let purpose = match args.get("purpose") {
            Some(p) => parse(p.clone())?,
            None => TextPurpose::Text,
        };
        services.show_virtual_keyboard(purpose);
    } else {
        services.hide_virtual_keyboard();
    }
    Ok(json!({ "virtual_keyboard": services.virtual_keyboard() }))
}

fn actions_list(app: &mut App, args: Value) -> Result<Value, CapError> {
    let name = args.get("name").and_then(Value::as_str);
    let actions = actions(app);
    let list: serde_json::Map<String, Value> = actions
        .iter()
        .filter(|(n, _)| name.is_none_or(|name| name == *n))
        .map(|(n, a)| {
            let mut v = json!(a);
            v["pressed"] = json!(actions.pressed(n));
            v["strength"] = json!(actions.strength(n));
            (n.to_string(), v)
        })
        .collect();
    Ok(json!({ "actions": list }))
}

fn actions_set(app: &mut App, args: Value) -> Result<Value, CapError> {
    let changes: BTreeMap<String, Option<Action>> = match args.get("actions") {
        Some(a) => parse(a.clone())?,
        None => BTreeMap::new(),
    };
    let actions = actions(app);
    if args.get("reset").and_then(Value::as_bool) == Some(true) {
        *actions = Actions::ui();
    }
    for (name, action) in changes {
        match action {
            Some(a) => actions.set(name, a),
            None => {
                actions.remove(&name);
            }
        }
    }
    Ok(json!({ "count": actions.iter().count() }))
}

fn simulate(app: &mut App, args: Value) -> Result<Value, CapError> {
    let Some(list) = args.get("events").and_then(Value::as_array) else {
        return Err(invalid("`events` must be an array"));
    };
    let mut events = Vec::new();
    for e in list {
        let tap = e["type"] == "key" && e.get("pressed").is_none();
        if tap {
            for pressed in [true, false] {
                let mut e = e.clone();
                e["pressed"] = json!(pressed);
                events.push(parse::<InputEvent>(e)?);
            }
        } else {
            events.push(parse::<InputEvent>(e.clone())?);
        }
    }
    let services = services(app);
    let queued = events.len();
    for e in events {
        services.queue_input(e);
    }
    Ok(json!({ "queued": queued }))
}

fn shape_names() -> Vec<Value> {
    CursorShape::ALL.iter().map(|s| json!(s)).collect()
}

fn purpose_names() -> Vec<Value> {
    TextPurpose::ALL.iter().map(|p| json!(p)).collect()
}

impl Module for PlatformModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("luna.platform", env!("CARGO_PKG_VERSION"), &[])
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        if ctx.world().resource::<WindowTitle>().is_none() {
            let title = WindowTitle(luna_platform::DEFAULT_TITLE.into());
            ctx.world().insert_resource(title);
        }
        if ctx.world().resource::<Services>().is_none() {
            ctx.world().insert_resource(Services::default());
        }
        if ctx.world().resource::<Actions>().is_none() {
            ctx.world().insert_resource(Actions::ui());
        }
        ctx.capability(
            CapabilityDesc {
                title: "Platform info".into(),
                summary:
                    "Frame counter, last frame time, the main window's title, size and cursor."
                        .into(),
                description: "`window` is null when the App runs headless (no platform loop)."
                    .into(),
                keywords: vec![
                    "window".into(),
                    "frame time".into(),
                    "fps".into(),
                    "resolution".into(),
                ],
                input_schema: no_args(),
                idempotent: true,
                examples: vec![Example::new(json!({}), "read frame timing")],
                ..CapabilityDesc::new("platform.info", Effects::ReadOnly)
            },
            info,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Input state".into(),
                summary: "Held keys, buttons and actions, modifiers, cursor, wheel, typed text, touches, gamepads."
                    .into(),
                description: "Key names are physical key codes such as `KeyW`, `Space`, `ArrowLeft`. \
                    `text` is what was typed this frame (keys and IME commits); `actions` lists the \
                    input actions held."
                    .into(),
                keywords: vec![
                    "keyboard".into(),
                    "mouse".into(),
                    "input".into(),
                    "cursor".into(),
                    "gamepad".into(),
                    "touch".into(),
                ],
                input_schema: no_args(),
                idempotent: true,
                examples: vec![Example::new(json!({}), "see what the player is pressing")],
                ..CapabilityDesc::new("platform.input", Effects::ReadOnly)
            },
            input,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Simulate input".into(),
                summary: "Queues key, text, IME, pointer, touch and gamepad events for the next frame."
                    .into(),
                description: "Each event has a `type`: `key` (`key` logical name like `a` or \
                    `Enter`, optional `code` physical name like `KeyA`, `pressed`, `repeat`, \
                    `text`, `modifiers` {shift, ctrl, alt, meta}; without `pressed` it is a press \
                    and a release), `text` (`text`), `ime` (`ime`: `start`, `preedit` with `text` \
                    and `cursor` [start, end] bytes, `end`, `commit` with `text`), \
                    `pointer_moved` (`x`, `y` physical pixels), `pointer_left`, `mouse_button` \
                    (`button` `Left`/`Right`/`Middle`, `pressed`), `wheel` (`x`, `y` lines), \
                    `touch` (`id`, `phase` Started/Moved/Ended/Cancelled, `x`, `y`), \
                    `gamepad_button` (`gamepad`, `button` such as `south`, `pressed`), \
                    `gamepad_axis` (`gamepad`, `axis` such as `left_x`, `value`), `focus_lost`. \
                    They are applied in order at the start of the next frame, as if the user made them."
                    .into(),
                keywords: vec![
                    "type text".into(),
                    "press key".into(),
                    "click".into(),
                    "ime".into(),
                    "drive ui".into(),
                    "inject".into(),
                ],
                input_schema: json!({
                    "type": "object",
                    "properties": { "events": { "type": "array", "items": { "type": "object" } } },
                    "required": ["events"]
                }),
                examples: vec![
                    Example::new(
                        json!({ "events": [{ "type": "key", "key": "Enter", "code": "Enter" }] }),
                        "tap Enter",
                    ),
                    Example::new(
                        json!({ "events": [
                            { "type": "pointer_moved", "x": 100, "y": 50 },
                            { "type": "mouse_button", "button": "Left", "pressed": true },
                            { "type": "mouse_button", "button": "Left", "pressed": false },
                            { "type": "text", "text": "hello" }
                        ] }),
                        "click at a point and type",
                    ),
                ],
                ..CapabilityDesc::new("platform.input.simulate", Effects::Mutating)
            },
            simulate,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "List input actions".into(),
                summary: "Named input actions with bindings, deadzone and current state.".into(),
                description: "Bindings read like `cmd+shift+z` (logical key; modifiers shift, \
                    ctrl, alt, meta, cmd = Ctrl or Command on Apple), `code:KeyW` (physical key), \
                    `mouse:Left`, `pad:south` (gamepad button), `pad:left_x-` (axis direction). The \
                    built-in `ui_*` set matches Godot's."
                    .into(),
                keywords: vec!["input map".into(), "bindings".into(), "keymap".into(), "ui_accept".into()],
                input_schema: json!({
                    "type": "object",
                    "properties": { "name": { "type": "string", "description": "Only this action." } }
                }),
                idempotent: true,
                examples: vec![
                    Example::new(json!({}), "every action"),
                    Example::new(json!({ "name": "ui_accept" }), "one action"),
                ],
                ..CapabilityDesc::new("platform.actions.list", Effects::ReadOnly)
            },
            actions_list,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Set input actions".into(),
                summary: "Adds, replaces or removes input actions, or resets to the ui_* defaults."
                    .into(),
                description: "`actions` maps names to `{bindings, deadzone}` (deadzone defaults \
                    to 0.2) or to null to remove the action. `reset: true` first restores the \
                    built-in `ui_*` set."
                    .into(),
                keywords: vec!["rebind".into(), "input map".into(), "keymap".into()],
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "actions": { "type": "object" },
                        "reset": { "type": "boolean" }
                    }
                }),
                examples: vec![
                    Example::new(
                        json!({ "actions": { "jump": { "bindings": ["Space", "pad:south"] } } }),
                        "bind jump to Space and the bottom face button",
                    ),
                    Example::new(json!({ "reset": true }), "restore the defaults"),
                ],
                ..CapabilityDesc::new("platform.actions.set", Effects::Mutating)
            },
            actions_set,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Read clipboard".into(),
                summary: "The clipboard's text, or the Linux primary selection.".into(),
                description: "In the browser this is the last text pasted into or copied from \
                    the page."
                    .into(),
                keywords: vec!["paste".into(), "clipboard".into()],
                input_schema: json!({
                    "type": "object",
                    "properties": { "primary": { "type": "boolean" } }
                }),
                idempotent: true,
                examples: vec![Example::new(json!({}), "read the clipboard")],
                ..CapabilityDesc::new("platform.clipboard.get", Effects::ReadOnly)
            },
            clipboard_get,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Write clipboard".into(),
                summary: "Puts text on the clipboard, or the Linux primary selection.".into(),
                keywords: vec!["copy".into(), "clipboard".into()],
                input_schema: json!({
                    "type": "object",
                    "properties": { "text": { "type": "string" }, "primary": { "type": "boolean" } },
                    "required": ["text"]
                }),
                idempotent: true,
                examples: vec![Example::new(json!({ "text": "hello" }), "copy a word")],
                ..CapabilityDesc::new("platform.clipboard.set", Effects::Mutating)
            },
            clipboard_set,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Set cursor".into(),
                summary: "Shows a cursor shape or an RGBA picture over the window.".into(),
                description: "Either `shape` or `image` {width, height, rgba: [bytes], \
                    hotspot: [x, y]}."
                    .into(),
                keywords: vec!["mouse cursor".into(), "pointer".into(), "ibeam".into()],
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "shape": { "enum": shape_names() },
                        "image": { "type": "object" }
                    }
                }),
                idempotent: true,
                examples: vec![
                    Example::new(json!({ "shape": "pointing_hand" }), "a hand over a link"),
                    Example::new(
                        json!({ "image": { "width": 1, "height": 1, "rgba": [255, 0, 0, 255], "hotspot": [0, 0] } }),
                        "a one-pixel red cursor",
                    ),
                ],
                ..CapabilityDesc::new("platform.set_cursor", Effects::Mutating)
            },
            set_cursor,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Text input state".into(),
                summary: "Whether the IME is on, its purpose and caret area, the open composition, the virtual keyboard."
                    .into(),
                keywords: vec!["ime".into(), "composition".into(), "preedit".into()],
                input_schema: no_args(),
                idempotent: true,
                examples: vec![Example::new(json!({}), "see the IME state")],
                ..CapabilityDesc::new("platform.ime.get", Effects::ReadOnly)
            },
            ime_get,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Set text input".into(),
                summary: "Turns the IME on (with purpose and caret area) or off, as a text field does on focus."
                    .into(),
                description: "`area` is [x, y, width, height] of the caret in physical pixels; \
                    the candidate window opens next to it. Omitted fields keep their values."
                    .into(),
                keywords: vec!["ime".into(), "input method".into(), "text field".into()],
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "enabled": { "type": "boolean" },
                        "purpose": { "enum": purpose_names() },
                        "area": { "type": "array", "items": { "type": "number" } }
                    },
                    "required": ["enabled"]
                }),
                idempotent: true,
                examples: vec![
                    Example::new(
                        json!({ "enabled": true, "purpose": "text", "area": [100, 40, 2, 18] }),
                        "focus a text field",
                    ),
                    Example::new(json!({ "enabled": false }), "leave the text field"),
                ],
                ..CapabilityDesc::new("platform.ime.set", Effects::Mutating)
            },
            ime_set,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Virtual keyboard".into(),
                summary:
                    "Shows the on-screen keyboard for a purpose (number, email, ...) or hides it."
                        .into(),
                description: "Has an effect in mobile browsers; desktop has none.".into(),
                keywords: vec![
                    "on-screen keyboard".into(),
                    "mobile".into(),
                    "soft keyboard".into(),
                ],
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "visible": { "type": "boolean" },
                        "purpose": { "enum": purpose_names() }
                    },
                    "required": ["visible"]
                }),
                idempotent: true,
                examples: vec![
                    Example::new(
                        json!({ "visible": true, "purpose": "number" }),
                        "a number pad",
                    ),
                    Example::new(json!({ "visible": false }), "hide it"),
                ],
                ..CapabilityDesc::new("platform.virtual_keyboard.set", Effects::Mutating)
            },
            virtual_keyboard_set,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Set window title".into(),
                summary: "Renames the main window (the page title in the browser).".into(),
                keywords: vec!["window".into(), "title".into(), "caption".into()],
                input_schema: json!({
                    "type": "object",
                    "properties": { "title": { "type": "string" } },
                    "required": ["title"]
                }),
                idempotent: true,
                examples: vec![Example::new(
                    json!({ "title": "luna demo" }),
                    "show the scene name in the title bar",
                )],
                ..CapabilityDesc::new("platform.set_title", Effects::Mutating)
            },
            set_title,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Exit".into(),
                summary: "Stops the platform loop after the current frame.".into(),
                keywords: vec!["quit".into(), "close".into(), "shutdown".into()],
                input_schema: no_args(),
                idempotent: true,
                examples: vec![Example::new(json!({}), "close the game")],
                ..CapabilityDesc::new("platform.exit", Effects::Destructive)
            },
            |app, _| {
                app.world.insert_resource(AppExit);
                Ok(json!({ "exiting": true }))
            },
        )?;
        Ok(())
    }
}

//! The `luna.platform` module: publishes the frame the runner hands over (input, time, window)
//! as Registry data in `First`, and exposes the platform layer as capabilities.

// Without `module`, code only the module runs is unused.
#![cfg_attr(not(feature = "module"), allow(dead_code, unused_imports))]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use luna_app::{
    App, CapError, CapabilityDesc, Effects, Example, Module, ModuleCache, ModuleContext,
    ModuleError, ModuleManifest,
};
use luna_ecs::{Component, Entity, FIXED_ANCHOR, Registry, Stage, SystemDesc};
use luna_platform::{
    Cursor, CursorImage, CursorShape, Ime, ImeArea, ImeRequest, ImeSurrounding,
    InputEvent as Event, RgbaImage, Services, TextPurpose, Time,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

mod input;
mod windows;
use input::Cache;
pub use input::*;
pub use windows::*;

/// The module's name and the name of its singleton entity.
pub const PLATFORM: &str = "luna.platform";

/// Exposes the platform layer (window, frame timing, input, input actions, clipboard, cursor,
/// IME, virtual keyboard, simulated input and file drops, opening URIs, exit) as agent
/// capabilities, and publishes each frame the runner hands over.
pub struct PlatformModule;

/// What the runner gives the App: the main window and the platform services, plus the frame it
/// hands over and the exit request. The runner owns it and [`attach`]es it to the Registry; until
/// then `luna.platform` serves a headless one (no window, in-memory services) it owns itself.
pub struct PlatformHost {
    window: Option<Arc<luna_platform::Window>>,
    services: Services,
    frame: Mutex<Option<PlatformFrame>>,
    exit: AtomicBool,
    /// The main window's title as shown, kept while headless too.
    title: Mutex<String>,
    /// The message the title shows, resolved again when its text in the active language changes.
    title_message: Mutex<Option<luna_i18n::Message>>,
    /// Whether `set_title` gave this host its title, which `attach` then carries over.
    titled: AtomicBool,
}

impl PlatformHost {
    pub fn new(window: Option<Arc<luna_platform::Window>>, services: Services) -> Arc<Self> {
        Arc::new(PlatformHost {
            window,
            services,
            frame: Mutex::new(None),
            exit: AtomicBool::new(false),
            title: Mutex::new(luna_platform::DEFAULT_TITLE.into()),
            title_message: Mutex::new(None),
            titled: AtomicBool::new(false),
        })
    }
}

static HOST: ModuleCache<PlatformHost> = ModuleCache::new();

/// Makes `host` the one `registry`'s modules see; the caller keeps it alive. A title set on the
/// host it replaces (while modules loaded, before the window opened) carries over and shows; a
/// host replaced before any title was set leaves the new one's (the page's own) as it is.
pub fn attach(registry: &Registry, host: &Arc<PlatformHost>) {
    let old = self::host(registry).filter(|old| !Arc::ptr_eq(old, host));
    if let Some(old) = old.filter(|old| old.titled.load(Ordering::Relaxed)) {
        *host.title_message.lock().unwrap() = old.title_message.lock().unwrap().clone();
        let title = old.title.lock().unwrap().clone();
        show_title(host, &title);
        host.titled.store(true, Ordering::Relaxed);
    }
    HOST.set(registry, host);
}

fn host(registry: &Registry) -> Option<Arc<PlatformHost>> {
    HOST.get(registry)
}

/// Hands `frame` to `luna.platform`, which publishes it in `First`. Without a host (the module
/// was never loaded) the frame is dropped.
pub fn hand(registry: &Registry, frame: PlatformFrame) {
    if let Some(h) = host(registry) {
        *h.frame.lock().unwrap() = Some(frame);
    }
}

/// Asks the runner to stop the platform loop after the current frame.
pub fn request_exit(registry: &Registry) {
    if let Some(h) = host(registry) {
        h.exit.store(true, Ordering::Relaxed);
    }
}

/// Whether something asked to stop the platform loop.
pub fn exit_requested(registry: &Registry) -> bool {
    host(registry).is_some_and(|h| h.exit.load(Ordering::Relaxed))
}

/// The platform services (clipboard, cursor, IME, file dialogs, simulated input), while
/// `luna.platform` or the runner provides them.
pub fn services(registry: &Registry) -> Option<Services> {
    host(registry).map(|h| h.services.clone())
}

/// The window the App renders to; `None` while headless.
pub fn main_window(registry: &Registry) -> Option<Arc<luna_platform::Window>> {
    host(registry)?.window.clone()
}

/// What the runner hands to `luna.platform` before each update. The module's `First` system
/// takes it, applies the events and simulated input and publishes input, actions and time.
pub struct PlatformFrame {
    /// The platform's input events of this frame, in order.
    pub events: Vec<Event>,
    pub time: Time,
}

luna_ecs::component! {
    /// The main window on the `luna.platform` singleton: logical size and scale factor
    /// (physical pixels per logical one). Absent while the App runs headless.
    pub struct Window {
        pub width: f32,
        pub height: f32,
        pub scale: f32,
    }
}

type Shared = Arc<Mutex<Cache>>;

type Natives = luna_ecs::QueryState<(Entity, &'static NativeWindow)>;

/// Publishes the handed frame; without one it does nothing.
fn ingest(registry: &mut Registry, cache: &mut Cache, natives: &mut Natives) {
    let Some(host) = host(registry) else { return };
    let Some(frame) = host.frame.lock().unwrap().take() else {
        return;
    };
    let time = frame.time;
    let core = registry.singleton(luna_app::CORE);
    let clock = luna_ecs::Time {
        delta: time.delta.as_secs_f64(),
        elapsed: time.elapsed.as_secs_f64(),
        frame: time.frame,
    };
    registry.insert(core, (clock,));
    if let Some(win) = &host.window {
        let (size, scale) = (win.inner_size(), win.scale_factor() as f32);
        let window = Window {
            width: size.width as f32 / scale,
            height: size.height as f32 / scale,
            scale,
        };
        let platform = registry.singleton(PLATFORM);
        if registry.get::<Window>(platform) != Some(&window) {
            registry.insert(platform, (window,));
        }
    }
    cache.ingest(registry, frame.events, &host.services);
    windows::answer(registry, natives);
}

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
fn app_services(app: &mut App) -> Services {
    services(&app.registry).expect("luna.platform's capabilities run while it serves a host")
}

/// Every action with its entity, name and component, in name order.
fn all_actions(registry: &mut Registry) -> Vec<(Entity, String, Action)> {
    let mut rows = Vec::new();
    registry
        .query::<(Entity, &Action)>()
        .for_each(registry, |(e, a)| rows.push((e, *a)));
    let mut named: Vec<_> = rows
        .into_iter()
        .map(|(e, a)| {
            let name = registry.symbol_name(luna_ecs::Symbol(a.name)).unwrap_or("");
            (e, name.to_owned(), a)
        })
        .collect();
    named.sort_by(|a, b| a.1.cmp(&b.1));
    named
}

fn info(app: &mut App, _: Value) -> Result<Value, CapError> {
    let services = app_services(app);
    let cursor = serde_json::to_value(services.cursor()).unwrap_or_default();
    let shown_cursor = serde_json::to_value(services.shown_cursor()).unwrap_or_default();
    let custom_cursors: Vec<_> = CursorShape::ALL
        .into_iter()
        .filter(|s| services.cursor_image(*s).is_some())
        .collect();
    let w = &app.registry;
    let time = w
        .find_singleton(luna_app::CORE)
        .and_then(|core| w.get::<luna_ecs::Time>(core).copied())
        .unwrap_or_default();
    let window = main_window(w).map(|win| {
        let size = win.inner_size();
        json!({ "width": size.width, "height": size.height, "scale_factor": win.scale_factor() })
    });
    let title = host(w).map(|h| h.title.lock().unwrap().clone());
    Ok(json!({
        "title": title,
        "frame": time.frame,
        "delta_ms": time.delta * 1000.0,
        "elapsed_s": time.elapsed,
        "window": window,
        "cursor": cursor,
        "shown_cursor": shown_cursor,
        "custom_cursors": custom_cursors,
    }))
}

/// Shows `title` on the main window (and as the page title in the browser): plain text as
/// written, or a message in the active language, shown again in each language it switches to.
pub fn set_title(registry: &Registry, title: impl Into<luna_i18n::Text>) {
    let Some(h) = host(registry) else { return };
    let title = title.into();
    h.titled.store(true, Ordering::Relaxed);
    *h.title_message.lock().unwrap() = match &title {
        luna_i18n::Text::Message(m) => Some(m.clone()),
        luna_i18n::Text::Plain(_) => None,
    };
    show_title(&h, &luna_i18n::resolve(registry, &title));
}

fn show_title(h: &PlatformHost, title: &str) {
    if let Some(window) = &h.window {
        luna_platform::set_title(window, title);
    }
    *h.title.lock().unwrap() = title.into();
}

/// Shows a message title again after a `LanguageChanged` (a switch, or the active language's
/// tables read again). `switches` is where the channel was read to, once `luna.i18n` registered it.
fn retitle(registry: &mut Registry, switches: &mut Option<luna_ecs::EventCursor>) {
    use luna_ecs::Component;
    let changed = match switches {
        Some(c) => registry
            .read_events(c)
            .map_or(true, |mut e| e.next().is_some()),
        None => {
            let id = registry.channel_id(luna_i18n::LanguageChanged::NAME);
            *switches = id.map(|id| registry.channel_cursor(id));
            switches.is_some()
        }
    };
    let Some(h) = host(registry).filter(|_| changed) else {
        return;
    };
    let Some(m) = h.title_message.lock().unwrap().clone() else {
        return;
    };
    let text = luna_i18n::resolve(registry, &luna_i18n::Text::Message(m));
    if *h.title.lock().unwrap() != text {
        show_title(&h, &text);
    }
}

/// The message keys the window title binds, its arguments' included, for `i18n.check`.
fn title_key(registry: &mut Registry) -> Vec<(String, String)> {
    let Some(m) = host(registry).and_then(|h| h.title_message.lock().unwrap().clone()) else {
        return Vec::new();
    };
    let args = m.args.iter().filter_map(|(_, a)| match a {
        luna_i18n::Arg::Message(k) => Some(k.clone()),
        _ => None,
    });
    let keys = std::iter::once(m.key.clone()).chain(args);
    keys.map(|k| ("window title".to_string(), k)).collect()
}

fn set_title_capability(app: &mut App, args: Value) -> Result<Value, CapError> {
    let title: luna_i18n::Text = match (args.get("title"), args.get("key"), args.get("args")) {
        (Some(Value::String(t)), None, None) => t.as_str().into(),
        (None, Some(Value::String(k)), message_args) => {
            let message_args = match message_args {
                None => luna_i18n::Args::default(),
                Some(a) => luna_i18n::Args::try_from_json(a).map_err(invalid)?,
            };
            luna_i18n::msg(k).with(message_args).into()
        }
        _ => {
            return Err(invalid(
                "give `title`, a string, or `key`, a message id, with its `args`",
            ));
        }
    };
    set_title(&app.registry, title);
    let shown = host(&app.registry).map(|h| h.title.lock().unwrap().clone());
    Ok(json!({ "title": shown }))
}

fn sorted(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut v: Vec<String> = names.collect();
    v.sort();
    v
}

fn input(app: &mut App, args: Value, cache: &Cache) -> Result<Value, CapError> {
    let input = &cache.input;
    let (mut text, mut magnify, mut pan, mut dropped) = (String::new(), 1.0, [0.0; 2], vec![]);
    for event in &input.events {
        match event {
            Event::Text { text: t } | Event::Ime(Ime::Commit { text: t }) => text.push_str(t),
            Event::MagnifyGesture { factor, .. } => magnify *= factor,
            Event::PanGesture { dx, dy, .. } => {
                pan[0] += dx;
                pan[1] += dy;
            }
            Event::FilesDropped { paths } => dropped.extend(paths.iter().cloned()),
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
    let held: Vec<String> = all_actions(&mut app.registry)
        .into_iter()
        .filter(|(_, _, a)| a.pressed != 0)
        .map(|(_, n, _)| n)
        .collect();
    let mut state = json!({
        "keys": sorted(input.keys.iter_pressed().map(|k| format!("{k:?}"))),
        "mouse_buttons": sorted(input.mouse_buttons.iter_pressed().map(|b| format!("{b:?}"))),
        "modifiers": input.modifiers,
        "cursor": input.cursor.map(|(x, y)| json!([x, y])),
        "wheel": [input.wheel.0, input.wheel.1],
        "text": text,
        "magnify": magnify,
        "pan": pan,
        "files_dropped": dropped,
        "touches": touches,
        "gamepads": gamepads,
        "actions": held,
    });
    if args.get("recent").and_then(Value::as_bool) == Some(true) {
        state["recent"] = json!(cache.recent);
    }
    Ok(state)
}

fn clipboard_get(app: &mut App, args: Value) -> Result<Value, CapError> {
    let services = app_services(app);
    let primary = args.get("primary").and_then(Value::as_bool) == Some(true);
    let text = if primary {
        services.primary()
    } else {
        services.clipboard()
    };
    if args.get("image").and_then(Value::as_bool) == Some(true) {
        return Ok(json!({ "text": text, "image": services.clipboard_image() }));
    }
    Ok(json!({ "text": text }))
}

fn clipboard_set(app: &mut App, args: Value) -> Result<Value, CapError> {
    if let Some(image) = args.get("image") {
        let image: RgbaImage = parse(image.clone())?;
        let size = json!({ "width": image.width, "height": image.height });
        app_services(app)
            .set_clipboard_image(image)
            .map_err(invalid)?;
        return Ok(json!({ "image": size }));
    }
    let text = args
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("`text` must be a string"))?;
    let services = app_services(app);
    if args.get("primary").and_then(Value::as_bool) == Some(true) {
        services.set_primary(text);
    } else {
        services.set_clipboard(text);
    }
    Ok(json!({ "text": text }))
}

fn set_cursor(app: &mut App, args: Value) -> Result<Value, CapError> {
    let cursor: Cursor = parse(args)?;
    app_services(app)
        .set_cursor(cursor.clone())
        .map_err(invalid)?;
    Ok(json!({ "cursor": cursor }))
}

fn set_cursor_image(app: &mut App, args: Value) -> Result<Value, CapError> {
    let shape: CursorShape = parse(args.get("shape").cloned().unwrap_or_default())?;
    let Some(image) = args.get("image") else {
        return Err(invalid("`image` must be a picture or null"));
    };
    let image: Option<CursorImage> = parse(image.clone())?;
    let services = app_services(app);
    services.set_cursor_image(shape, image).map_err(invalid)?;
    Ok(json!({ "shape": shape, "shown_cursor": services.shown_cursor() }))
}

fn copy_text_set(app: &mut App, args: Value) -> Result<Value, CapError> {
    let text = match args.get("text") {
        Some(Value::Null) => None,
        Some(Value::String(t)) => Some(t.clone()),
        _ => return Err(invalid("`text` must be a string or null")),
    };
    app_services(app).set_copy_text(text.clone());
    Ok(json!({ "copy_text": text }))
}

fn open_uri(app: &mut App, args: Value) -> Result<Value, CapError> {
    let uri = args
        .get("uri")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("`uri` must be a string"))?;
    app_services(app).open_uri(uri).map_err(invalid)?;
    Ok(json!({ "opened": uri }))
}

fn drop_files(app: &mut App, args: Value) -> Result<Value, CapError> {
    let Some(list) = args.get("files").and_then(Value::as_array) else {
        return Err(invalid("`files` must be an array"));
    };
    let mut files = Vec::new();
    for f in list {
        let name = f.get("name").and_then(Value::as_str);
        let bytes = match (f.get("text").and_then(Value::as_str), f.get("bytes")) {
            (Some(text), None) => text.as_bytes().to_vec(),
            (None, Some(bytes)) => parse::<Vec<u8>>(bytes.clone())?,
            _ => {
                return Err(invalid(
                    "each file needs `name` and one of `text` or `bytes`",
                ));
            }
        };
        let name = name.ok_or_else(|| invalid("each file needs a `name`"))?;
        files.push((name.to_owned(), bytes));
    }
    let names: Vec<String> = files.iter().map(|(n, _)| n.clone()).collect();
    app_services(app).drop_files(files);
    Ok(json!({ "dropped": names }))
}

fn area_json(a: ImeArea) -> Value {
    json!([a.x, a.y, a.width, a.height])
}

fn ime_get(app: &mut App, cache: &Cache) -> Result<Value, CapError> {
    let services = app_services(app);
    let ime = services.ime();
    let preedit = cache
        .input
        .preedit
        .clone()
        .map(|p| json!({ "text": p.text, "cursor": p.cursor }));
    Ok(json!({
        "enabled": ime.is_some(),
        "purpose": ime.map(|i| i.purpose),
        "area": ime.map(|i| area_json(i.area)),
        "preedit": preedit,
        "surrounding": services.ime_surrounding(),
        "virtual_keyboard": services.virtual_keyboard(),
    }))
}

fn ime_set(app: &mut App, args: Value, cache: &Cache) -> Result<Value, CapError> {
    let enabled = args
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| invalid("`enabled` must be a boolean"))?;
    let services = app_services(app);
    let surrounding = match args.get("surrounding") {
        Some(s) => parse::<Option<ImeSurrounding>>(s.clone())?,
        None => services.ime_surrounding(),
    };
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
    if let Some(surrounding) = surrounding.filter(|_| enabled) {
        services.set_ime_surrounding(surrounding).map_err(invalid)?;
    }
    ime_get(app, cache)
}

fn virtual_keyboard_set(app: &mut App, args: Value) -> Result<Value, CapError> {
    let visible = args
        .get("visible")
        .and_then(Value::as_bool)
        .ok_or_else(|| invalid("`visible` must be a boolean"))?;
    let services = app_services(app);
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

/// The action set named `name`, spawned when there is none.
fn find_or_spawn_set(registry: &mut Registry, name: &str) -> Entity {
    let sym = registry.intern(name).0;
    let mut found = None;
    registry
        .query::<(Entity, &ActionSet)>()
        .for_each(registry, |(e, s)| {
            if s.name == sym && found.is_none() {
                found = Some(e);
            }
        });
    found.unwrap_or_else(|| input::spawn_set(registry, name))
}

/// Adds, replaces or removes input actions, as C's `luna_platform_actions_set` asks: `actions`
/// maps names to `{bindings, deadzone}` (deadzone defaults to 0.2) or to null to remove the
/// action; new actions join the action set `set` (default `gameplay`). `reset: true` first
/// restores the built-in `ui` and `gameplay` sets. Returns how many actions there are.
pub fn set_actions(registry: &mut Registry, args: &Value) -> Result<usize, CapError> {
    let changes: BTreeMap<String, Option<luna_platform::Action>> = match args.get("actions") {
        Some(a) => parse(a.clone())?,
        None => BTreeMap::new(),
    };
    let set = match args.get("set") {
        None => "gameplay",
        Some(s) => s
            .as_str()
            .ok_or_else(|| invalid("`set` must be a string"))?,
    };
    if args.get("reset").and_then(Value::as_bool) == Some(true) {
        let mut sets = Vec::new();
        registry
            .query::<(Entity, &ActionSet)>()
            .for_each(registry, |(e, _)| sets.push(e));
        for e in sets {
            registry.despawn(e);
        }
        input::spawn_default_sets(registry, luna_platform::command_is_meta());
    }
    for (name, change) in changes {
        match (action(registry, &name), change) {
            (Some(e), Some(a)) => {
                registry.get_mut::<Action>(e).unwrap().deadzone = a.deadzone;
                input::write_bindings(registry, e, &a);
            }
            (None, Some(a)) => {
                let parent = find_or_spawn_set(registry, set);
                input::spawn_action(registry, parent, &name, &a);
            }
            (Some(e), None) => {
                registry.despawn(e);
            }
            (None, None) => {}
        }
    }
    Ok(all_actions(registry).len())
}

fn simulate(args: Value, cache: &mut Cache) -> Result<Value, CapError> {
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
                events.push(parse::<Event>(e)?);
            }
        } else {
            events.push(parse::<Event>(e.clone())?);
        }
    }
    let queued = events.len();
    cache.agent.extend(events);
    Ok(json!({ "queued": queued }))
}

fn shape_names() -> Vec<Value> {
    CursorShape::ALL.iter().map(|s| json!(s)).collect()
}

fn purpose_names() -> Vec<Value> {
    TextPurpose::ALL.iter().map(|p| json!(p)).collect()
}

#[cfg(feature = "module")]
impl Module for PlatformModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(PLATFORM, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-platform-module/docs")
            .provides_label("luna.platform.step_input")
            .contract_components(&[
                Window::NAME,
                KeyboardState::NAME,
                PointerState::NAME,
                GamepadState::NAME,
                PointerCursor::NAME,
                ScreenReader::NAME,
                ActionSet::NAME,
                Action::NAME,
                StepInput::NAME,
                ActionHold::NAME,
                NativeWindow::NAME,
                NativeWindows::NAME,
            ])
            .contract_channels(&[InputEvent::NAME])
            .contract_blobs(&[BINDINGS])
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        luna_app::doc_files!("crates/luna-platform-module/docs")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let w = ctx.registry();
        // A headless App gets a host of its own, which lives as long as the module's systems.
        let own = host(w).is_none().then(|| {
            let h = PlatformHost::new(None, Services::default());
            attach(w, &h);
            h
        });
        luna_scene::register_kind(w, "input", ActionSet::NAME)
            .map_err(|_| ModuleError::Failed("registering the `input` kind".into()))?;
        w.register::<Window>();
        let channel = input::register(w);
        if w.query::<&ActionSet>().count(w) == 0 {
            input::spawn_default_sets(w, luna_platform::command_is_meta());
        }
        windows::register(w);
        let cache: Shared = Arc::new(Mutex::new(Cache::new(w, channel)));
        let (mut natives, mut asked): (Natives, Natives) = (w.query(), w.query());
        ctx.singleton();

        let ingesting = cache.clone();
        ctx.add_system(Stage::First, "luna.platform.ingest", move |w| {
            let _owner = &own;
            ingest(w, &mut ingesting.lock().unwrap(), &mut natives)
        });
        // Held by the system, so the title's keys leave the check when the module unloads.
        let title_keys = luna_i18n::check_bound_keys(ctx.registry(), PLATFORM, title_key);
        let mut switches = None;
        ctx.add_system(Stage::Last, "luna.platform.windows", move |w| {
            let _held = &title_keys;
            windows::request(w, &mut asked);
            retitle(w, &mut switches);
        });
        let step = SystemDesc {
            labels: vec!["luna.platform.step_input".into()],
            before: vec![FIXED_ANCHOR.into()],
            ..SystemDesc::new("luna.platform.step_input", Stage::Fixed)
        };
        ctx.system(step, input::step_input)?;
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
                ..CapabilityDesc::new("platform.get", Effects::ReadOnly)
            },
            info,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Input state".into(),
                summary: "Held keys, buttons and actions, modifiers, cursor, wheel, typed text, gestures, dropped files, touches, gamepads."
                    .into(),
                description: "Key names are physical key codes such as `KeyW`, `Space`, `ArrowLeft`. \
                    `text` is what was typed this frame (keys and IME commits), `magnify` the \
                    frame's zoom factor and `pan` its two-finger pan, `files_dropped` the files \
                    dropped this frame; `actions` lists the input actions held. `recent: true` \
                    adds `recent`, the last 64 input events of any frame, oldest first."
                    .into(),
                keywords: vec![
                    "keyboard".into(),
                    "mouse".into(),
                    "input".into(),
                    "cursor".into(),
                    "gamepad".into(),
                    "touch".into(),
                ],
                input_schema: json!({
                    "type": "object",
                    "properties": { "recent": { "type": "boolean" } }
                }),
                idempotent: true,
                examples: vec![
                    Example::new(json!({}), "see what the player is pressing"),
                    Example::new(json!({ "recent": true }), "check simulated events arrived"),
                ],
                ..CapabilityDesc::new("platform.input.get", Effects::ReadOnly)
            },
            {
                let cache = cache.clone();
                move |app, args| input(app, args, &cache.lock().unwrap())
            },
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Simulate input".into(),
                summary:
                    "Queues key, text, IME, pointer, touch and gamepad events for the next frame."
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
                    `gamepad_axis` (`gamepad`, `axis` such as `left_x`, `value`), \
                    `magnify_gesture` (`x`, `y`, `factor`, above 1 zooms in), `pan_gesture` \
                    (`x`, `y`, `dx`, `dy`), `files_dropped` (`paths`), `focus_lost`, \
                    `accessibility` (a screen reader's action: `node` the accessibility node \
                    id, which for UI nodes is the entity's bits, `action` such as `click`, \
                    `focus`, `increment`, `set_value`, optional `data`: `{\"kind\": \"value\", \
                    \"value\": \"3\"}`, `point` (`x`, `y`), `selection` (`anchor`, `focus`), \
                    `custom` (`id`)); IME \
                    `delete_surrounding` has `before_bytes` and `after_bytes`. \
                    They are applied in order at the start of the next frame, after the frame's \
                    own input, as if the user made them; their `InputEvent` records have \
                    `cause` 1 (agent)."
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
            {
                let cache = cache.clone();
                move |_, args| simulate(args, &mut cache.lock().unwrap())
            },
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Read clipboard".into(),
                summary: "The clipboard's text (or the Linux primary selection), and its picture."
                    .into(),
                description: "In the browser this is the last text pasted into or copied from \
                    the page. `image: true` adds `image` {width, height, rgba} or null."
                    .into(),
                keywords: vec!["paste".into(), "clipboard".into()],
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "primary": { "type": "boolean" },
                        "image": { "type": "boolean" }
                    }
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
                summary: "Puts text (or a picture) on the clipboard, or text on the Linux primary selection."
                    .into(),
                description: "Either `text` or `image` {width, height, rgba: [bytes]}; a picture \
                    replaces the clipboard's text."
                    .into(),
                keywords: vec!["copy".into(), "clipboard".into()],
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "text": { "type": "string" },
                        "image": { "type": "object" },
                        "primary": { "type": "boolean" }
                    }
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
                ..CapabilityDesc::new("platform.cursor.set", Effects::Mutating)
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
            {
                let cache = cache.clone();
                move |app, _| ime_get(app, &cache.lock().unwrap())
            },
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Set text input".into(),
                summary: "Turns the IME on (with purpose, caret area and surrounding text) or off, as a text field does on focus."
                    .into(),
                description: "`area` is [x, y, width, height] of the caret in physical pixels; \
                    the candidate window opens next to it. `surrounding` {text, cursor, anchor} \
                    is the text around the caret with byte offsets of the selection (null \
                    clears it). Omitted fields keep their values."
                    .into(),
                keywords: vec!["ime".into(), "input method".into(), "text field".into()],
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "enabled": { "type": "boolean" },
                        "purpose": { "enum": purpose_names() },
                        "area": { "type": "array", "items": { "type": "number" } },
                        "surrounding": { "type": ["object", "null"] }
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
            move |app, args| ime_set(app, args, &cache.lock().unwrap()),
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
                title: "Set a cursor shape's picture".into(),
                summary: "Shows an RGBA picture wherever a cursor shape is asked for, or restores the system one."
                    .into(),
                description: "`image` is {width, height, rgba: [bytes], hotspot: [x, y]} or null \
                    to restore the system cursor of `shape`. `platform.get` lists the shapes \
                    with pictures and the cursor shown."
                    .into(),
                keywords: vec!["custom cursor".into(), "mouse cursor".into(), "theme".into()],
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "shape": { "enum": shape_names() },
                        "image": { "type": ["object", "null"] }
                    },
                    "required": ["shape", "image"]
                }),
                idempotent: true,
                examples: vec![Example::new(
                    json!({ "shape": "arrow", "image": { "width": 1, "height": 1, "rgba": [255, 255, 255, 255], "hotspot": [0, 0] } }),
                    "a one-pixel white arrow",
                )],
                ..CapabilityDesc::new("platform.cursor_image.set", Effects::Mutating)
            },
            set_cursor_image,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Offer copy text".into(),
                summary: "Sets the text the next Copy or Cut takes (the focused selection), or null for none."
                    .into(),
                description: "A text widget sets it whenever its selection changes; the browser's \
                    `copy` and `cut` events write it to the clipboard, which is the only way \
                    Safari lets a page copy."
                    .into(),
                keywords: vec!["copy".into(), "selection".into(), "clipboard".into(), "safari".into()],
                input_schema: json!({
                    "type": "object",
                    "properties": { "text": { "type": ["string", "null"] } },
                    "required": ["text"]
                }),
                idempotent: true,
                examples: vec![Example::new(json!({ "text": "selected words" }), "offer a selection")],
                ..CapabilityDesc::new("platform.copy_text.set", Effects::Mutating)
            },
            copy_text_set,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Open URI".into(),
                summary: "Opens a link with the system's handler (a new tab in the browser)."
                    .into(),
                description: "The URI needs a scheme such as `https:` or `mailto:`; links and \
                    rich-text meta use this."
                    .into(),
                keywords: vec![
                    "open link".into(),
                    "url".into(),
                    "browser".into(),
                    "shell open".into(),
                ],
                input_schema: json!({
                    "type": "object",
                    "properties": { "uri": { "type": "string" } },
                    "required": ["uri"]
                }),
                examples: vec![Example::new(
                    json!({ "uri": "https://godotengine.org" }),
                    "open a web page",
                )],
                ..CapabilityDesc::new("platform.uri.open", Effects::Mutating)
            },
            open_uri,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Drop files".into(),
                summary:
                    "Drops files with given contents onto the window, as a user dragging them in."
                        .into(),
                description: "`files` is a list of {name, text} or {name, bytes: [..]}. The next \
                    frame has one `files_dropped` event with the names; \
                    `Services::dropped_file` reads the contents."
                    .into(),
                keywords: vec!["drag and drop".into(), "file drop".into(), "import".into()],
                input_schema: json!({
                    "type": "object",
                    "properties": { "files": { "type": "array", "items": { "type": "object" } } },
                    "required": ["files"]
                }),
                examples: vec![Example::new(
                    json!({ "files": [{ "name": "level.json", "text": "{}" }] }),
                    "drop a level file",
                )],
                ..CapabilityDesc::new("platform.drop.simulate", Effects::Mutating)
            },
            drop_files,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Set window title".into(),
                summary: "Renames the main window (the page title in the browser): plain text, \
                          or a message key with arguments that follows the language."
                    .into(),
                description: "Give `title`, shown as written, or `key`, a message id with its \
                              `args`, shown in the active language and again after each switch. \
                              Returns the title shown."
                    .into(),
                keywords: vec!["window".into(), "title".into(), "caption".into()],
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "title": { "type": "string", "description": "The title as written." },
                        "key": { "type": "string", "description": "A message id: the title in the active language." },
                        "args": { "type": "object", "description": "The message's arguments: numbers, strings and `{ \"key\": id }`." }
                    }
                }),
                idempotent: true,
                examples: vec![
                    Example::new(json!({ "title": "luna demo" }), "show the scene name in the title bar"),
                    Example::new(json!({ "key": "ui.dialog.ok" }), "title the window with a message"),
                ],
                ..CapabilityDesc::new("platform.title.set", Effects::Mutating)
            },
            set_title_capability,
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
                request_exit(&app.registry);
                Ok(json!({ "exiting": true }))
            },
        )?;
        Ok(())
    }
}

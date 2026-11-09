# Cross-platform API (`luna-platform`)

Resolves the map tickets "Cross-platform API", "UI U0: platform services" and "UI U0b: platform services II". Evidence: `docs/research/rhi-vulkan-webgpu.md` §3.11, `docs/research/godot-ui-inventory.md` §2.5, §2.6, §6.13, `docs/research/self-rendered-ui.md` §5. Requirements R1.3, R10.2 (IME, clipboard), R6, R7.

> **Paradigm (R11).** Under `docs/design/paradigm.md` `luna.platform` moves into its own module crate, input becomes singleton components and an event channel, actions become entities, services an API table, and the frame loop runs inside the schedule (§9.7, §16.5). Tickets R11-23, 27.

Engine and game code reach the OS or browser only through `luna-platform`. The crate builds for native and `wasm32-unknown-unknown` with the same public API. It does not depend on `luna-ecs`. The `luna-platform-module` crate connects it to an App: its `PlatformModule` (`luna.platform`) publishes each frame's input, actions, time and window as World data and exposes the platform as capabilities. The `luna` facade only drives the loop: `luna::run` opens the window and `luna::step` hands each frame to the module, then runs `App::update`.

## Dependencies

| Crate | Version | Why |
|---|---|---|
| `winit` | 0.30.13 | window + event loop on both targets (0.31 is beta) |
| `web-time` | 1.1 | `Instant` that works on wasm32 (`std::time::Instant::now` panics there); re-exports std natively |
| `log` | 0.4 | logging facade |
| `env_logger` | 0.11 | native log output |
| `rayon` | workspace | native task pool, shared with `luna-ecs` |
| `console_log`, `console_error_panic_hook` | 1.1, 0.1 | web log output and panic messages |
| `web-sys`, `js-sys`, `wasm-bindgen`, `wasm-bindgen-futures` | 0.3, 0.3, 0.2, 0.4 | web `fetch`, canvas lookup, the text bridge, clipboard events and the async Clipboard API (text and PNG `ClipboardItem`s, decoded and encoded on an `OffscreenCanvas`), file drops, Ctrl + wheel, `window.open` |
| `serde` | 1 | JSON form of input events, bindings, actions, cursors (winit's `serde` feature for key codes, named keys, mouse buttons, touch phases) |
| `arboard` | 3.7.0, no default features, `image-data`, `wayland-data-control` | native clipboard (text and pictures) and Linux primary selection (X11, Wayland data-control, macOS, Windows) |
| `smithay-clipboard` | 0.7.3 (Linux) | text clipboard and primary selection through the window's own Wayland connection on compositors without data-control (GNOME) |
| `wl-clipboard-rs` | 0.9.5 (Linux, already under arboard) | tells whether the compositor has a data-control protocol |
| `gilrs` | 0.11.2 | gamepads: always on wasm32 (Gamepad API), natively behind the `gamepad` feature because Linux needs libudev (`libudev-dev`) to build it |

`raw-window-handle` 0.6 comes through winit (`rwh_06`, on by default) and is re-exported as `luna_platform::raw_window_handle`, so the RHI and winit always agree on the version.

## Window and event loop

```rust
pub trait PlatformApp: 'static {
    fn window_attributes(&self) -> WindowAttributes { /* title "luna", 1280x720 */ }
    fn init(&mut self, platform: &mut Platform) {}
    fn window_event(&mut self, platform: &mut Platform, event: &WindowEvent) {}
    fn frame(&mut self, platform: &mut Platform);
}
pub fn run(app: impl PlatformApp) -> Result<(), PlatformError>;
```

- `run` builds a winit `EventLoop` and an `ApplicationHandler`. The window is created on the first `resumed` (winit requires that on web and Android), then `init` runs once.
- Each `RedrawRequested`: `time.tick(now)`, `frame`, `input.end_frame()`, then `request_redraw()` again. `ControlFlow::Wait` plus continuous redraw requests gives one frame per `requestAnimationFrame` on web. Natively the swapchain present (FIFO/vsync) paces frames; with nothing presenting, the loop runs as fast as it can.
- `CloseRequested` exits. `platform.exit()` exits from game code.
- `set_title(&Window, title)` renames the window: the title bar natively, `document.title` on the web (winit only sets the canvas `alt` there). Windows open with `DEFAULT_TITLE` (`"luna"`). The `luna.platform` module exposes it as `platform.title.set { title }`, and `platform.get` reports the current `title`, headless too.
- Native uses `EventLoop::run_app` (blocks). Web uses `EventLoopExtWebSys::spawn_app` (returns to the browser; no exception-based control flow).
- Web canvas: if the page has `<canvas id="luna-canvas">` (`CANVAS_ID`), the window binds to it (`with_canvas`); otherwise winit creates one and appends it to `<body>` (`with_append`).
- Web sizes: the page's CSS sets the canvas's displayed size (the demo: `100vw` x `100vh`, `!important` over the inline 1280 x 720 px winit writes from `WindowAttributes::inner_size`). winit's `ResizeObserver` reports its device-pixel content box, which is `Window::inner_size` and comes as `Resized`; the renderer configures the surface at `inner_size`, and wgpu sets the canvas's backing `width` / `height` to it then; the camera's aspect is the same width over height. Checked in headless Chrome: backing and client size agree at 1280 x 577, 600 x 800, after a resize to 900 x 900 and with an emulated device pixel ratio of 2; `browser_smoke.py` checks that a ball straight ahead is round on screen.
- Every `WindowEvent` is forwarded to `window_event` after `Input` is updated from it, so games can react to resize, focus, drops, etc. without a wrapper type.
- A window creation failure ends the loop; natively `run` returns it as `PlatformError::Window`, on web it is logged.

`Platform` is what the app sees:

- `window() -> &Arc<Window>`: `Arc<Window>` implements `HasWindowHandle + HasDisplayHandle` (raw-window-handle 0.6) on both targets. The RHI takes it as is. `Arc` lets the RHI keep the window alive inside its surface.
- `canvas() -> Option<HtmlCanvasElement>` on wasm32 only, for code that needs the element itself.
- `input() -> &Input`, `time() -> &Time`, `exit()`.

- `input_mut() -> &mut Input` and `services() -> &Services`.

Re-exports, so engine and game code never name winit for the common cases: `KeyCode`, `Key`, `NamedKey`, `MouseButton`, `TouchPhase`, `WindowEvent`, `Window`, `WindowAttributes`, `raw_window_handle`, `log`, `Instant`, and `winit` itself for the rest.

## Input

`Input` is plain state plus the frame's events, updated from window events and readable by game code.

- `InputEvent` is everything `Input` reacts to, in order: `Key(KeyInput)`, `Text { text }`, `Ime(Ime)`, `Modifiers`, `PointerMoved { x, y }`, `PointerLeft`, `MouseButton { button, pressed }`, `Wheel { x, y }`, `Touch { id, phase, x, y }`, `GamepadConnected` / `GamepadDisconnected { gamepad }`, `GamepadButton { gamepad, button, pressed }`, `GamepadAxis { gamepad, axis, value }`, `MagnifyGesture { x, y, factor }`, `PanGesture { x, y, dx, dy }`, `FilesDropped { paths }`, `FocusLost`. `Input::apply(event)` updates the state and appends the event to `events`, followed by the events it implies (typed text, touch gestures); `Input::record(event)` replays an event taken from another `Input`'s `events` without deriving those again; `handle_event(&WindowEvent)` converts winit's events and applies them. Tests, agents and the browser text bridge call `apply` directly. Events are serde types; their JSON (`{"type": "key", "key": "a", "code": "KeyA", "pressed": true}`) is what `platform.input.simulate` takes.
- `KeyInput { code: Option<KeyCode>, key: Key, text, pressed, repeat, modifiers }`: `code` is the physical key (layout-independent, good for WASD; `None` for keys the platform cannot identify, as mobile keyboards send), `key` the logical key (`a`, `A`, `Enter`), `repeat` marks OS key repeat, `modifiers` the `Modifiers { shift, ctrl, alt, meta }` held at the time. In JSON, logical keys are names: a `NamedKey` variant or one character (`parse_key`, `key_name`, `parse_key_code`).
- Text is separate from keys: a key press with printable `text` (no control characters) is followed by `Text { text }`, repeats included; IME commits arrive as `Ime::Commit`. `Modifiers::command()` is the Command Modifier: Meta on Apple systems (`command_is_meta()`: macOS and iOS natively, an Apple user agent in the browser), Ctrl elsewhere; `command_for(apple)` picks explicitly.
- `Ime` events: `Start`, `Preedit { text, cursor }` (byte range in `text`; `None` hides the caret), `End`, `Commit { text }`. winit 0.30 reports only preedit changes and commits; `Input` adds `Start` before the first non-empty preedit and `End` when the preedit empties, before a `Commit`, or when the IME is disabled mid-composition, so both backends give the same sequence `Start, Preedit…, End, Commit`. `Input::preedit` holds the open composition. `DeleteSurrounding { before_bytes, after_bytes }` (winit 0.31's) asks the text field to delete bytes before and after its caret or selection, not the selection itself; a `Commit` then replaces the selection. Only the browser bridge sends it (winit 0.30 has none).
- Gestures (Godot's `InputEventMagnifyGesture` / `InputEventPanGesture`): `MagnifyGesture` scales by `factor` around `(x, y)` (above 1 zooms in), `PanGesture` moves by `(dx, dy)` with `(x, y)` the midpoint, all in physical pixels. Natively winit's `PinchGesture` (macOS trackpads; `factor = 1 + delta` at the cursor, as Godot) and `PanGesture` (iOS); in the browser Ctrl + wheel, which is how browsers report trackpad pinches (`factor = exp(-deltaY / 100)`, Chromium's encoding of a pinch to scale s as `deltaY = -100 ln s`). On every target `Input::apply` derives both from two fingers on a touch screen: when exactly two touch and one moves, `factor` is the new over the old distance and the pan is the midpoint's move, each pushed after the `Touch` only when non-trivial. Trackpad two-finger scrolling stays `Wheel` (Godot turns it into a pan gesture on macOS and Wayland; luna keeps one scroll path).
- `FilesDropped { paths }` (Godot's `Window.files_dropped`): natively winit reports each file of a drop as its own `DroppedFile`; `handle_event` appends back-to-back ones to one event. Paths are files on disk natively and names in the browser; `Services::dropped_file(path)` reads either. File hovering is not reported (Godot has none).
- State: `keys: Buttons<KeyCode>` (physical), `logical_keys: Buttons<Key>` (letters lower-cased so Shift does not change which key is held; a logical key is released with the physical key that pressed it, tracked in `held_logical`), `modifiers`, `mouse_buttons`, `cursor: Option<(f32, f32)>` (physical pixels relative to the window, `None` after the cursor leaves), `wheel: (f32, f32)` (the frame's scroll in lines; pixel deltas are divided by 20), `touches` (finger id → position, removed when it ends or is cancelled), `gamepads` (id → `Gamepad { buttons: Buttons<GamepadButton>, axes: [f32; 6] }`), `preedit`, `events`.
- `Buttons<T>` tracks one device: `pressed(t)`, `just_pressed(t)`, `just_released(t)`, `press(t)`, `release(t)`, `release_all()`.
  - Press of an already held button (OS key repeat) is not a new `just_pressed`.
  - Release of a button that is not held is ignored.
  - Press and release in the same frame: both `just_*` are true, `pressed` is false, so short taps are never lost.
- `end_frame()` clears `just_*`, `wheel` and `events`; held state persists.
- Focus lost (`FocusLost`) releases keys, logical keys and mouse buttons and clears the modifiers, so nothing sticks when the window loses focus while a key is held.
- Gamepads: `GamepadButton` is named by position (`South`, `East`, `West`, `North`, `Back`, `Guide`, `Start`, `LeftStick`, `RightStick`, `LeftShoulder`, `RightShoulder`, `DpadUp/Down/Left/Right`); `GamepadAxis` is `LeftX`, `LeftY`, `RightX`, `RightY` (-1 to 1, +Y down as on screen) and `TriggerLeft/Right` (0 to 1). The platform loop polls gilrs before every window event and frame; gilrs triggers become the trigger axes and stick Y is flipped. Touch comes from winit (`WindowEvent::Touch`; pointer events on the web).

## Input actions

`Action { bindings: Vec<Binding>, deadzone }` (deadzone default `DEFAULT_DEADZONE` 0.2) is the library's form of an action; `Action::state(&input, apple, was_pressed)` computes its per-frame `ActionState { pressed, just_pressed, just_released, strength }`. `Actions` is a named map of them with their state, updated with `update(&input)`; `luna.platform` keeps actions as entities instead (see "Capabilities") and uses `Action::state` on each.

- `Binding` is written as text, parsed with `FromStr` and read and written by serde in the same form: `cmd+shift+z` (a logical key; modifiers `shift`, `ctrl`, `alt`, `meta`, `cmd` = Command Modifier; letters case-insensitive), `code:KeyW` (a physical key, also with modifiers), `mouse:Left` (`Right`, `Middle`, `Back`, `Forward` or a number), `pad:south` (a gamepad button, snake case), `pad:left_x-` / `pad:trigger_left+` (an axis direction). An action is JSON `{"bindings": ["Space", "pad:south"], "deadzone": 0.5}`, so maps load from files or agents and override one action at a time (`set`, `remove`, `get`, `iter`).
- State from held input: a key binding is held while its key is held with at least its modifiers (extra modifiers allowed, as in Godot's `Input`: Ctrl+Shift+Z presses `ui_undo` and `ui_redo`); a mouse or gamepad button binding while the button is held (on any gamepad); an axis binding while the axis is at least `deadzone` in its direction on any gamepad, with strength `(|v| - deadzone) / (1 - deadzone)` (1 when the deadzone is 1; Godot's case: 0.8 with deadzone 0.5 is 0.6). Keys and buttons have strength 1; the action takes the largest. `just_pressed` / `just_released` follow `Buttons`' rules, so a tap inside one frame reports both.
- Event matching for widgets: `matches(name, &event, exact)`. Key presses must carry the binding's modifiers (exactly them with `exact`, as Godot's `exact_match`); releases match whatever is held; logical bindings compare lower-cased keys, physical ones `code`; axis events match past the deadzone in the binding's direction. Key repeat is the event's `repeat` flag, so navigation can repeat while shortcuts ignore echoes. A Godot `Shortcut` is an action matched with `exact`.
- `Actions::ui()` (`ui_for(apple)` to pick the platform) is Godot 4.7's built-in `ui_*` set: all 72 actions of `InputMap::get_builtins`, each at deadzone `UI_DEADZONE` 0.5, with the `.macos` overrides on Apple systems and `CMD_OR_CTRL` as `cmd`. The logical `Enter` covers keypad Enter; Godot's Menu key is `ContextMenu`. Godot binds no gamepad button to `ui_accept` or `ui_cancel`, so neither does luna. `PlatformModule` spawns this set as the `ui` action set when it loads.

## Platform services

`Services` (Platform Services) is a cheap clonable handle; clones share state. `Services::default()` keeps everything in memory: the headless mock that tests and capabilities use. The platform loop creates one backed by the OS (`Platform::services()`), and `luna::run` puts it in the World as a resource. Requests are recorded at once and shown on the window after the frame, only what changed.

| Service | API | Native | Browser |
|---|---|---|---|
| Clipboard | `clipboard()`, `set_clipboard(text)`, `refresh_clipboard()` | arboard, one long-lived instance (X11 and Wayland serve pastes from it); reads are live; smithay-clipboard instead on Wayland without data-control | a cache: `paste` events replace it without prompts; `set_clipboard` updates it and writes with `navigator.clipboard.writeText` in the background (allowed shortly after the key press that asked), unless a `copy` event just wrote the same text; on page focus the cache is re-read with `read()` only if the `clipboard-read` permission is already granted; `refresh_clipboard()` reads even if that prompts, for menu pastes |
| Clipboard picture | `clipboard_image() -> Option<RgbaImage>`, `set_clipboard_image(RgbaImage { width, height, rgba })` | arboard `get_image` / `set_image` (PNG on X11 and Wayland) | a cache: a pasted image file is decoded (`createImageBitmap`, `OffscreenCanvas`) a moment after the paste; `refresh_clipboard()` reads an `image/png` item; `set_clipboard_image` encodes PNG and writes a `ClipboardItem` in the background (Chrome; Safari would need it inside the gesture) |
| Copy text | `set_copy_text(Option<String>)`, `copy_text()` | kept only (the engine copies on its own key handling) | `copy` and `cut` events put it on the clipboard (`clipboardData.setData`, default prevented): the only writes Safari allows |
| Primary selection | `primary()`, `set_primary(text)` | arboard's `LinuxClipboardKind::Primary` on Linux; memory elsewhere | memory |
| Cursor | `cursor()`, `set_cursor(Cursor::Shape(_) or Cursor::Image(CursorImage { width, height, rgba, hotspot }))`; `set_cursor_image(shape, Option<CursorImage>)`, `cursor_image(shape)`, `shown_cursor()` | winit `CursorIcon`; pictures through `CustomCursor::from_rgba` | the CSS `cursor` winit sets on the canvas; pictures as winit's image cursors |
| Open URI | `open_uri(uri)`, `opened_uris()` | `xdg-open` (Linux, BSD), `open` (macOS), `rundll32 url.dll,FileProtocolHandler` (Windows), spawned without a shell and reaped on a thread | `window.open(uri, "_blank", "noopener")` |
| File drops | `drop_files(Vec<(name, bytes)>)`, `dropped_file(path)` | winit `DroppedFile` events; `dropped_file` reads the path from disk | `dragover` / `drop` on the page: the files are read (`arrayBuffer`) and handed to `drop_files` |
| IME | `request_ime(ImeRequest::Enable { purpose, area } / Update { area } / Disable)`, `ime() -> Option<ImeState>` | `set_ime_allowed`, `set_ime_purpose` (Password or Normal), `set_ime_cursor_area` | the text bridge takes focus and moves to `area` |
| Virtual keyboard | `show_virtual_keyboard(TextPurpose)`, `hide_virtual_keyboard()`, `virtual_keyboard()` | nothing (desktop has none; winit 0.30 has no API) | the text bridge's `inputmode` |
| Injected input | `queue_input(InputEvent)`, `take_input()` | applied in order before the next window event or frame | same; the text bridge queues its events here too |

- `CursorShape` has Godot's 17 shapes in Godot's order (`arrow`, `ibeam`, `pointing_hand`, `cross`, `wait`, `busy`, `drag`, `can_drop`, `forbidden`, `vsize`, `hsize`, `bdiagsize`, `fdiagsize`, `move`, `vsplit`, `hsplit`, `help`), mapped to the CSS names Godot's web build uses (`default`, `text`, `pointer`, `crosshair`, `wait`, `progress`, `grab`, `grabbing`, `no-drop`, `ns-resize`, `ew-resize`, `nesw-resize`, `nwse-resize`, `move`, `row-resize`, `col-resize`, `help`): `css_name()`, `icon()`. A picture whose byte count is not `width * height * 4`, or whose hotspot lies outside it, is rejected.
- `TextPurpose` (`text`, `multiline`, `number`, `decimal`, `phone`, `email`, `password`, `url`: Godot's virtual keyboard types) picks the IME purpose and the keyboard; `input_mode()` is the HTML `inputmode` (`text`, `text`, `numeric`, `decimal`, `tel`, `email`, `text`, `url`).
- `ImeRequest` has the shape of winit 0.31's `ImeRequest` (enable with purpose and caret area, update, disable), so moving to 0.31 changes only the backend. `Update` while disabled does nothing and returns false. `ImeArea { x, y, width, height }` is the caret in physical pixels.
- On Wayland compositors without a data-control protocol (GNOME), arboard would fall back to X11 through XWayland, which Wayland apps do not reliably see. `Platform` asks wl-clipboard-rs once whether data-control is there (`is_primary_selection_supported` reports `MissingProtocol`); if not, text and the primary selection go through smithay-clipboard on the window's own `wl_display` (it needs the window focused, as any Wayland client does), pictures stay with arboard. The platform drops it before the window closes (`Platform`'s `Drop`). Only X11 was available to check here.
- `set_cursor_image(shape, image)` is Godot's `Input.set_custom_mouse_cursor(image, shape, hotspot)`: wherever `shape` is asked for, the window shows the picture; `None` restores the system cursor. `cursor()` stays what was asked, `shown_cursor()` is what the window shows.
- `open_uri` (Godot's `OS.shell_open`, for link buttons and rich-text meta) takes a URI with a scheme (`[A-Za-z][A-Za-z0-9+.-]*:`) and no control characters, which also keeps it from being read as an option of the opener; anything else is rejected. In memory it is only recorded (`opened_uris()`). Browsers open the tab only shortly after a click or key press.
- `set_ime_surrounding(ImeSurrounding { text, cursor, anchor })` (winit 0.31's `ImeSurroundingText`: byte offsets, at most `MAX_TEXT_BYTES` 4000, on character boundaries, else rejected) passes the text around the caret while the IME is enabled; `ime_surrounding()` reads it, `Enable` and `Disable` clear it. winit 0.30 cannot pass it on natively; the browser bridge holds it (below).

### Browser text bridge

winit's web backend has no IME, composition, `input` or clipboard handling, and a canvas is not editable, so mobile browsers show no keyboard for it. `luna-platform` owns a hidden `<textarea id="luna-text-input">` (opacity 0, 1 px, fixed, `pointer-events: none`, 16 px font so iOS does not zoom, autocorrect, capitalization and spellcheck off), after eframe's text agent:

- It has focus while the IME is enabled or a virtual keyboard is requested, sits at the caret area (canvas rectangle + area / `devicePixelRatio`) so the candidate window opens there, and has `inputmode` set to the keyboard's purpose (`none` while only the IME is on) and `enterkeyhint` `enter` for multiline, else `done`. When neither is wanted it hands focus back to the canvas. A click on the canvas while text is wanted gives the focus straight back.
- `keydown` / `keyup` on it are dispatched again on the canvas, where winit turns them into ordinary key input, so keys, actions and key text work as when the canvas has focus. Typing keys are cancelled on the field, so it stays empty and text comes once, from winit's key text. Keys of a composition (`isComposing`, keyCode 229) are left to the IME. Ctrl/Cmd+C/V/X keep their default so `copy` / `paste` / `cut` fire.
- `compositionstart` → `Ime::Start`; each `input` during a composition → `Preedit` with the field's text and selection (UTF-16 offsets converted to bytes); `compositionend` → `End`, then `Commit` with the composed text, and the field is emptied.
- `beforeinput` outside a composition (virtual keyboards, autocorrect, dictation): `insertText` / `insertReplacementText` → `Text`; `deleteContentBackward` / `deleteContentForward` / `insertLineBreak` / `insertParagraph` → a press and release of Backspace / Delete / Enter. All are cancelled so the field stays empty.
- winit cancels every key press on the canvas, which would also cancel copy and paste; a capture-phase `keydown` listener on the document lets Ctrl/Cmd+C/V/X through (`set_prevent_default(false)` for those keys only).
- The bridge's events go through the services queue, which the loop drains before each window event, so composition, text and key events keep their order.
- With surrounding text the field holds it, with the selection (`setSelectionRange`, backward when the anchor is after the cursor), so mobile keyboards autocorrect and recompose the words around the caret. It is rewritten only when the text or selection changed and never during a composition. Typing (`insertText`, `insertReplacementText`) and deleting (`delete*` but cut and drag) `beforeinput`s then keep their default; on `input` the bridge compares the field with what it last held (common prefix and suffix, widened to cover the old selection) and queues `DeleteSurrounding { before, after }` for what went around the selection and `Commit` for what replaced it. A composition's preedit is what changed since `compositionstart`; at `compositionend` the same comparison gives the deletion and the commit, so a keyboard recomposing a word before the caret deletes it and commits the new one. Line breaks still become Enter, pastes, cuts, drops and the field's own undo stay cancelled. Without surrounding text the field stays empty as above.
- `copy` and `cut` on the page write `Services::copy_text` with `clipboardData.setData` and prevent the default; the engine still sees Ctrl/Cmd+C and copies as usual, and the `writeText` that follows is skipped.
- A `paste` with an image file decodes it into the clipboard picture cache; pastes keep the text path as before.
- A capture-phase `wheel` listener on the canvas turns Ctrl + wheel into `MagnifyGesture` at the pointer (page pixels times `devicePixelRatio`) and stops it before winit's wheel listener and the page's zoom. The canvas gets `touch-action: none` so two-finger touches reach the game instead of scrolling or zooming the page.
- `dragover` / `drop` on the document accept files anywhere on the page (no navigation to the file).

## Time

`Time { delta, elapsed, frame }` with `Duration`s, plus `delta_secs() -> f32`. `Time::new(start)` then `tick(now)` per frame: `delta = now - last`, `elapsed += delta`, `frame += 1`. Instants come from `luna_platform::Instant` (`web_time::Instant`). Tests drive `tick` with constructed instants. No delta clamping or fixed-step here: `luna.platform` writes it to `luna-ecs::Time` on `luna.core`, which drives the `Fixed` stage.

## Capabilities

`luna_platform_module::PlatformModule` (re-exported as `luna::PlatformModule`) registers as `luna.platform`. Loading it inserts in-memory `Services` when the World has none and spawns the default action sets when there is no `ActionSet`, so every capability works headless. Agents drive a UI with `platform.input.simulate` (keys, text, IME compositions, pointer, touch, gamepad), read the result with `platform.input.get` / `platform.ime.get` and rebind with `platform.actions.set`.

**The frame (as built, R11-23, R11-27).** The runner hands the module a `PlatformFrame { events: Vec<InputEvent>, time }` resource before each `App::update` (`luna::step(app, frame)`; `luna::run` moves the platform input's `events` out of it, so nothing is cloned; `luna_platform_step` hands none). The exclusive `First` system `luna.platform.ingest` takes it, publishes `Time` (still a resource, read by `platform.get`, `luna_platform_step` and `luna.physics`), writes `luna-ecs::Time` on `luna.core` (which drives the `Fixed` steps) and, while a `MainWindow` resource exists, the singleton component `luna-platform-module::Window { width, height, scale }` (logical size, scale factor) on `luna.platform`, written only when it changed. Then it replays the events into the module's own `Input` (a cache in the module, shared with its capabilities; with `record`, since the platform derived text and gestures already), applies the `Services` queue (the browser text bridge; with a window the platform loop drained it already) and then the input agents simulated (`platform.input.simulate` queues it in the module's cache, so it always lands after the frame's own input, with or without a window; as built, U9), keeps the last 64 events for `platform.input.get`, and publishes the input as World data. Without a handed frame the system does nothing; disabled, the module publishes nothing, and the frame resource is replaced by the next one. `AppExit`, `MainWindow` and `PlatformFrame` live in the module crate; the facade re-exports them. Not built yet: services as an API table.

**Input as World data (as built, R11-27).** Every component is `luna-platform-module::<Type>`; symbols are `u32` fields (`NONE` = `u32::MAX` names nothing).

- **Device singletons** on `luna.platform`, written only when they changed: `KeyboardState { modifiers, count, keys: [u32; 14] }` (held physical keys as key code symbols such as `KeyW`, in symbol order; more than 14 are dropped; `modifiers` the `MOD_SHIFT`, `MOD_CTRL`, `MOD_ALT`, `MOD_META` bits), `PointerState { x, y, dx, dy, wheel_x, wheel_y, buttons, inside }` (physical pixels; `dx`, `dy` the movement since the last frame, 0 while entering or outside; wheel in lines this frame; `buttons` bit 0 left, 1 right, 2 middle, 3 back, 4 forward) and `GamepadState { connected, buttons: [u32; 4], axes: [f32; 24] }` (pads 0 to 3: a `connected` bit per pad, button bits `1 << GamepadButton as u32`, axes at `pad * 6 + GamepadAxis as usize`; pads with higher ids are left out). `key_held(world, KeyCode)` reads the keyboard singleton. Touches stay in the cache (`platform.input.get`).
- **The `InputEvent` channel** (4096 records, 64 KiB of payload): one record per event, in input order, sent in `First`: `InputEvent { kind, code, key, flags, cause, buttons, id: u64, x, y, dx, dy }` with `kind` an `INPUT_*` constant, `cause` `INPUT_CAUSE_DEVICE` (0) or `INPUT_CAUSE_AGENT` (1, simulated) and `buttons` the mouse buttons held after the event (`PointerState::buttons` bits) (U9). Keys: `code` the physical key symbol, `key` the logical key symbol (`a`, `Enter`), `flags` modifier bits plus `INPUT_PRESSED` and `INPUT_REPEAT`, payload the typed text. Text and IME commits carry the text as payload; a preedit its text, and with `INPUT_CARET` the selected byte range in `x`, `y`; `delete_surrounding` the byte counts in `x`, `y`. Pointer moves and touches carry `x`, `y` (touch `id`, phase symbol in `code`), mouse buttons the button symbol (`Left`) and `INPUT_PRESSED`, wheel `dx`, `dy`; gamepad events the pad in `id`, button or axis symbols (`south`, `left_x`) in `code`, the axis value in `x`; magnify `x`, `y` and the factor in `dx`; pan `x`, `y`, `dx`, `dy`; dropped files their paths, one per line, as payload. `InputEvent::from_bytes` reads a record back; agents read the channel with `ecs.event.read`.
- **`PointerCursor { shape }`** on `luna.platform` (U9): the cursor shape to show, an index into `CursorShape::ALL` (Godot's `CursorShape` values: 0 arrow, 8 forbidden). `luna.ui` writes it from the hovered node; `ingest` hands it to `Services::set_cursor` when it changed, so it shows a frame later. `platform.cursor.set` still sets the cursor directly.
- **Actions and action sets** are entities: `ActionSet { name, enabled }` with its `Action { name, deadzone, pressed, just_pressed, just_released, strength, presses, releases }` children, each action's bindings in its `BINDINGS` blob (`luna-platform-module::bindings`, one binding per line in the notation above). At load the module spawns the `ui` set (`Actions::ui()`) and the `gameplay` set: `move_forward` / `_back` / `_left` / `_right` (WASD by physical key, left stick), `look_up` / `_down` / `_left` / `_right` (right stick), `jump` (`code:Space`, `pad:south`) and `fire` (`mouse:Left`, `pad:trigger_right+`), all at deadzone 0.2. `luna.platform.ingest` updates every action each frame from the cache's `Input` with `Action::state` (bindings parsed again only when the blob's bytes changed); `presses` and `releases` count every press and release so far (a tap within a frame counts one of each); actions of a disabled set are released. Games add sets and actions by spawning them (`ecs.spawn`, `ecs.attach`, a blob write) or with `platform.actions.set`; `action(world, name)` finds the first action with a name.
- **Holds from code** (Godot's `Input.action_press` / `action_release`, U26): `ActionHold { owner, strength }` on an action keeps it pressed, its strength the strongest of the hold and its bindings, until the component is removed or `owner` (an entity, or none) is despawned; a disabled set still releases it. `press_action(world, action, strength, owner)` inserts the hold (strength clamped to 0..1) and shows the press on the `Action` at once (`pressed`, `just_pressed`, `presses`, the hold's strength), so systems later in the frame and the frame's fixed steps see it; `release_action(world, action, owner)` ends that owner's hold (another owner's stays) and shows the release at once. A binding still held presses the action again at the next frame. Anyone can insert or remove `ActionHold` as data (`ecs.insert`, C, hot modules); `ingest` applies it at the next frame. `luna.ui`'s virtual joystick holds its four actions this way.
- **`StepInput`** (flag `rollback`) on each action: `{ pressed, strength, presses, releases, seen_presses, seen_releases }`. `luna.platform.step_input` runs in `Fixed` with label `luna.platform.step_input` and `before("fixed.gameplay")`, declared over `(&Action, &mut StepInput)`, and copies the action's state and the presses and releases since the previous step (`seen_*` are the counters already handed out), so each press reaches exactly one fixed step: the first step of its frame, or the next step when its frame ran none. The step input lives on each action rather than in one record on the singleton, so hot modules and C read it with a query or `read_component`; `ingest` inserts it on actions that lack it, starting from their current counters. The example hot module `luna-example-hot-jump` counts `jump` presses from it in `Fixed`.

| Id | Effects | Args | Returns |
|---|---|---|---|
| `platform.get` | read-only | — | `title`, `frame`, `delta_ms`, `elapsed_s`, `window` (`width`, `height`, `scale_factor`; null headless), `cursor`, `shown_cursor`, `custom_cursors` (shapes with pictures) |
| `platform.input.get` | read-only | `recent`? | `keys` and `mouse_buttons` held (key code names such as `KeyW`), `modifiers`, `cursor` (`[x, y]` or null), `wheel`, `text` (typed this frame: key text and IME commits), `magnify` (the frame's zoom factor), `pan` (`[dx, dy]`), `files_dropped`, `touches`, `gamepads` (`buttons`, `axes`), `actions` (held); `recent: true` adds `recent`, the last 64 input events of any frame (oldest first), so an agent that polls frames later still sees one-frame events |
| `platform.input.simulate` | mutating | `events`: input events as JSON; a `key` without `pressed` is a press and a release | `queued`; applied in order at the start of the next frame |
| `platform.actions.list` | read-only | `name`? | `actions`: name → `bindings`, `deadzone`, `set` (its action set's name), `pressed`, `strength` |
| `platform.actions.set` | mutating | `actions`: name → `{bindings, deadzone}` or null (remove); new actions go to the set named `set` (default `gameplay`, spawned if missing); `reset`: replace every action set with the default `ui` and `gameplay` sets first | `count` |
| `platform.clipboard.get` | read-only | `primary`?, `image`? | `text`; with `image: true` also `image` (`width`, `height`, `rgba`) or null |
| `platform.clipboard.set` | mutating | `text` (and `primary`?) or `image` (`width`, `height`, `rgba`) | `text` or `image` (`width`, `height`) |
| `platform.copy_text.set` | mutating | `text` (string or null) | `copy_text` |
| `platform.cursor.set` | mutating | `shape` or `image` (`width`, `height`, `rgba`, `hotspot`) | `cursor` |
| `platform.cursor_image.set` | mutating | `shape`, `image` (as above, or null to restore) | `shape`, `shown_cursor` |
| `platform.ime.get` | read-only | — | `enabled`, `purpose`, `area` (`[x, y, w, h]`), `preedit` (`text`, `cursor`), `surrounding` (`text`, `cursor`, `anchor`), `virtual_keyboard` |
| `platform.ime.set` | mutating | `enabled`, `purpose`?, `area`?, `surrounding`? (null clears; omitted fields keep their values) | as `platform.ime.get` |
| `platform.uri.open` | mutating | `uri` | `opened` |
| `platform.drop.simulate` | mutating | `files`: `{name, text}` or `{name, bytes}` | `dropped` (the names); one `files_dropped` event next frame |
| `platform.virtual_keyboard.set` | mutating | `visible`, `purpose`? | `virtual_keyboard` |
| `platform.title.set` | mutating | `title` | `title` |
| `platform.exit` | destructive | — | `exiting`; inserts `AppExit`, the loop stops after the frame |

The C API (`docs/design/c-api.md`) has the same services as functions: `luna_platform_add_module`, `luna_platform_step(app, dt)` (a frame without a window: hands `luna.platform` the advanced clock and no input, then runs the schedule), `luna_clipboard_get` / `luna_clipboard_set` (`primary` 0 or 1), `luna_cursor_set_shape` (`LUNA_CURSOR_*` in Godot's order) / `luna_cursor_set_image`, `luna_ime_enable(purpose, const LunaRect*)` / `luna_ime_update` / `luna_ime_disable`, `luna_virtual_keyboard_show(purpose)` / `luna_virtual_keyboard_hide` (`LUNA_TEXT_PURPOSE_*`), `luna_input_simulate` (the `platform.input.simulate` JSON), `luna_actions_set` (the `platform.actions.set` JSON) and `luna_action_state` (→ `LunaActionState`, read from the action's entity); U0b adds `luna_ime_set_surrounding(text, len, cursor, anchor)` (fails while the IME is off), `luna_clipboard_get_image(out, &width, &height)` (0 x 0 without a picture) / `luna_clipboard_set_image(rgba, width, height)`, `luna_cursor_set_shape_image(shape, rgba or null, width, height, hotspot)`, `luna_open_uri` and `luna_dropped_file_read(path)` (`LUNA_ERR_NOT_FOUND` when unknown). Gestures and drops are simulated through `luna_input_simulate`.

## Asset IO

Reading on web is asynchronous (`fetch`), so the API is asynchronous on both targets, but poll-based so a game loop needs no executor:

```rust
let assets = Assets::new("assets");          // native: directory, web: URL prefix
let req: AssetRequest = assets.read_bytes("textures/brick.png");
// later, once per frame:
if let Some(result) = req.poll() { /* Result<Vec<u8>, AssetError> */ }
```

- `Assets` is a plain value the game owns; it is not part of `Platform`.
- Asset paths are `/`-separated and relative to the asset root. `resolve` rejects empty paths, absolute paths (`/x`), `\`, `:` (drive letters, URL schemes) and `..` segments with `AssetError::InvalidPath`; it drops `.` and empty segments. Game data is a trust boundary: a path from a level file must not escape the asset root.
- Native: the root is a directory; the read happens synchronously in `read_bytes` with `std::fs::read`, so the request is ready at once. Errors map to `AssetError::NotFound` or `AssetError::Io`.
- Web: the root is a URL prefix relative to the page; `read_bytes` spawns a `fetch` with `wasm_bindgen_futures::spawn_local`. A non-2xx status is `AssetError::Http(status)` (404 → `NotFound`).
- `poll` takes the result: it returns `Some` exactly once.
- `Assets::default()` uses root `"assets"`.

## Logging

`init_logging()` installs the logger once (later calls are no-ops). Native: `env_logger`, default filter `info`, overridable with `RUST_LOG`. Web: `console_log` at `Info` plus `console_error_panic_hook`. `run` calls it, so apps usually do not. Engine code logs with the `log` macros (re-exported as `luna_platform::log`).

## Threads

- `thread_count() -> usize`: rayon's pool size natively, `1` on wasm32.
- `spawn_task(f)`: runs `f: FnOnce() + Send + 'static` on rayon's pool natively. On wasm32 (no threads) it runs `f` immediately on the caller.

`luna-ecs` uses rayon directly for its row-range iteration; both share the global pool.

## Errors

`PlatformError` wraps winit's `EventLoopError` and `OsError`. `AssetError { InvalidPath(String), NotFound(String), Io(String), Http(u16) }`.

## Tests

Headless tests cover `Buttons`/`Input` transitions, key/text/IME/touch event conversion, binding notation, action state and matching (Godot's deadzone and modifier cases), the `ui_*` table against Godot's action names with key spot checks, the mock services, the browser bridge's decisions (`web_text.rs`: key forwarding, `beforeinput` mapping, UTF-16 offsets both ways, the field edit comparison with autocorrections, multi-byte deletions and selections, which `beforeinput`s the field keeps, Ctrl + wheel factors), two-finger gestures, pinch conversion and drop coalescing, the gilrs mapping (with `--features gamepad`), `Time` stepping, asset path resolution, native file reads (fixtures under `tests/assets/`) and `spawn_task`. `luna` tests every capability headless and `luna-capi` the C functions plus a C program. The event loop is glue around those; `mcp_smoke.py` checks the system clipboard (text and a picture), primary selection, cursors and a shape's picture, IME with surrounding text, simulated gestures and drops, the URI opener and simulated keys on a real window and `browser_smoke.py` the text bridge in headless Chrome, including an autocorrection in surrounding text, Ctrl + wheel zoom, a dropped file, a pasted picture, a `copy` event, `window.open` and a shape's picture as the CSS cursor (`docs/demo.md`).

## Out of v1

Multiple windows, screen DPI queries beyond `scale_factor`, virtual keyboards on native mobile targets, passing surrounding text to native IMEs and native `DeleteSurrounding` (both need winit 0.31), clipboard picture writes on Safari (only inside the gesture), file hover events, gamepad rumble, async native IO on a thread pool, hot asset reload, file writes and save data, web workers / wasm threads.

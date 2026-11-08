# Cross-platform API (`luna-platform`)

Resolves the map tickets "Cross-platform API" and "UI U0: platform services". Evidence: `docs/research/rhi-vulkan-webgpu.md` §3.11, `docs/research/godot-ui-inventory.md` §2.5, §2.6, §6.13, `docs/research/self-rendered-ui.md` §5. Requirements R1.3, R10.2 (IME, clipboard), R6, R7.

Engine and game code reach the OS or browser only through `luna-platform`. The crate builds for native and `wasm32-unknown-unknown` with the same public API. It does not depend on `luna-ecs`. The `luna` facade connects it to an App: `luna::run` drives the loop and `luna::step` inserts `Input` and `Time` as World resources each frame; `luna::PlatformModule` (`luna.platform`) exposes the platform as capabilities.

## Dependencies

| Crate | Version | Why |
|---|---|---|
| `winit` | 0.30.13 | window + event loop on both targets (0.31 is beta) |
| `web-time` | 1.1 | `Instant` that works on wasm32 (`std::time::Instant::now` panics there); re-exports std natively |
| `log` | 0.4 | logging facade |
| `env_logger` | 0.11 | native log output |
| `rayon` | workspace | native task pool, shared with `luna-ecs` |
| `console_log`, `console_error_panic_hook` | 1.1, 0.1 | web log output and panic messages |
| `web-sys`, `js-sys`, `wasm-bindgen`, `wasm-bindgen-futures` | 0.3, 0.3, 0.2, 0.4 | web `fetch`, canvas lookup, the text bridge, clipboard events and the async Clipboard API |
| `serde` | 1 | JSON form of input events, bindings, actions, cursors (winit's `serde` feature for key codes, named keys, mouse buttons, touch phases) |
| `arboard` | 3.7.0, no default features, `wayland-data-control` | native clipboard and Linux primary selection (X11, Wayland data-control, macOS, Windows) |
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
- `set_title(&Window, title)` renames the window: the title bar natively, `document.title` on the web (winit only sets the canvas `alt` there). Windows open with `DEFAULT_TITLE` (`"luna"`). The `luna.platform` module exposes it as `platform.set_title { title }`, and `platform.info` reports the current `title`, headless too.
- Native uses `EventLoop::run_app` (blocks). Web uses `EventLoopExtWebSys::spawn_app` (returns to the browser; no exception-based control flow).
- Web canvas: if the page has `<canvas id="luna-canvas">` (`CANVAS_ID`), the window binds to it (`with_canvas`); otherwise winit creates one and appends it to `<body>` (`with_append`).
- Web sizes: the page's CSS sets the canvas's displayed size (the demo: `100vw` x `100vh`, `!important` over the inline 1280 x 720 px winit writes from `WindowAttributes::inner_size`). winit's `ResizeObserver` reports its device-pixel content box, which is `Window::inner_size` and comes as `Resized`; the renderer configures the surface at `inner_size`, and wgpu sets the canvas's backing `width` / `height` to it then; the camera's aspect is the same width over height. Checked in headless Chrome: backing and client size agree at 1280 x 577, 600 x 800, after a resize to 900 x 900 and with an emulated device pixel ratio of 2; `browser_smoke.py` checks that a ball straight ahead is round on screen.
- Every `WindowEvent` is forwarded to `window_event` after `Input` is updated from it, so games can react to resize, focus, drops, etc. without a wrapper type.
- A window creation failure ends the loop; natively `run` returns it as `PlatformError::Window`, on web it is logged.

`Platform` is what the app sees:

- `window() -> &Arc<Window>`: `Arc<Window>` implements `HasWindowHandle + HasDisplayHandle` (raw-window-handle 0.6) on both targets. The RHI takes it as is. `Arc` lets the RHI keep the window alive inside its surface.
- `canvas() -> Option<HtmlCanvasElement>` on wasm32 only, for code that needs the element itself.
- `input() -> &Input`, `time() -> &Time`, `exit()`.

- `input_mut() -> &mut Input` (what `luna::step` hands its frame) and `services() -> &Services`.

Re-exports, so engine and game code never name winit for the common cases: `KeyCode`, `Key`, `NamedKey`, `MouseButton`, `TouchPhase`, `WindowEvent`, `Window`, `WindowAttributes`, `raw_window_handle`, `log`, `Instant`, and `winit` itself for the rest.

## Input

`Input` is plain state plus the frame's events, updated from window events and readable by game code.

- `InputEvent` is everything `Input` reacts to, in order: `Key(KeyInput)`, `Text { text }`, `Ime(Ime)`, `Modifiers`, `PointerMoved { x, y }`, `PointerLeft`, `MouseButton { button, pressed }`, `Wheel { x, y }`, `Touch { id, phase, x, y }`, `GamepadConnected` / `GamepadDisconnected { gamepad }`, `GamepadButton { gamepad, button, pressed }`, `GamepadAxis { gamepad, axis, value }`, `FocusLost`. `Input::apply(event)` updates the state and appends the event to `events`; `handle_event(&WindowEvent)` converts winit's events and applies them. Tests, agents and the browser text bridge call `apply` directly. Events are serde types; their JSON (`{"type": "key", "key": "a", "code": "KeyA", "pressed": true}`) is what `platform.input.simulate` takes.
- `KeyInput { code: Option<KeyCode>, key: Key, text, pressed, repeat, modifiers }`: `code` is the physical key (layout-independent, good for WASD; `None` for keys the platform cannot identify, as mobile keyboards send), `key` the logical key (`a`, `A`, `Enter`), `repeat` marks OS key repeat, `modifiers` the `Modifiers { shift, ctrl, alt, meta }` held at the time. In JSON, logical keys are names: a `NamedKey` variant or one character (`parse_key`, `key_name`, `parse_key_code`).
- Text is separate from keys: a key press with printable `text` (no control characters) is followed by `Text { text }`, repeats included; IME commits arrive as `Ime::Commit`. `Modifiers::command()` is the Command Modifier: Meta on Apple systems (`command_is_meta()`: macOS and iOS natively, an Apple user agent in the browser), Ctrl elsewhere; `command_for(apple)` picks explicitly.
- `Ime` events: `Start`, `Preedit { text, cursor }` (byte range in `text`; `None` hides the caret), `End`, `Commit { text }`. winit 0.30 reports only preedit changes and commits; `Input` adds `Start` before the first non-empty preedit and `End` when the preedit empties, before a `Commit`, or when the IME is disabled mid-composition, so both backends give the same sequence `Start, Preedit…, End, Commit`. `Input::preedit` holds the open composition.
- State: `keys: Buttons<KeyCode>` (physical), `logical_keys: Buttons<Key>` (letters lower-cased so Shift does not change which key is held; a logical key is released with the physical key that pressed it, tracked in `held_logical`), `modifiers`, `mouse_buttons`, `cursor: Option<(f32, f32)>` (physical pixels relative to the window, `None` after the cursor leaves), `wheel: (f32, f32)` (the frame's scroll in lines; pixel deltas are divided by 20), `touches` (finger id → position, removed when it ends or is cancelled), `gamepads` (id → `Gamepad { buttons: Buttons<GamepadButton>, axes: [f32; 6] }`), `preedit`, `events`.
- `Buttons<T>` tracks one device: `pressed(t)`, `just_pressed(t)`, `just_released(t)`, `press(t)`, `release(t)`, `release_all()`.
  - Press of an already held button (OS key repeat) is not a new `just_pressed`.
  - Release of a button that is not held is ignored.
  - Press and release in the same frame: both `just_*` are true, `pressed` is false, so short taps are never lost.
- `end_frame()` clears `just_*`, `wheel` and `events`; held state persists.
- Focus lost (`FocusLost`) releases keys, logical keys and mouse buttons and clears the modifiers, so nothing sticks when the window loses focus while a key is held.
- Gamepads: `GamepadButton` is named by position (`South`, `East`, `West`, `North`, `Back`, `Guide`, `Start`, `LeftStick`, `RightStick`, `LeftShoulder`, `RightShoulder`, `DpadUp/Down/Left/Right`); `GamepadAxis` is `LeftX`, `LeftY`, `RightX`, `RightY` (-1 to 1, +Y down as on screen) and `TriggerLeft/Right` (0 to 1). The platform loop polls gilrs before every window event and frame; gilrs triggers become the trigger axes and stick Y is flipped. Touch comes from winit (`WindowEvent::Touch`; pointer events on the web).

## Input actions

`Actions` holds named `Action { bindings: Vec<Binding>, deadzone }` (deadzone default `DEFAULT_DEADZONE` 0.2) and their per-frame `ActionState { pressed, just_pressed, just_released, strength }`. `luna::step` calls `update(&input)` every frame on the `Actions` World resource.

- `Binding` is written as text, parsed with `FromStr` and read and written by serde in the same form: `cmd+shift+z` (a logical key; modifiers `shift`, `ctrl`, `alt`, `meta`, `cmd` = Command Modifier; letters case-insensitive), `code:KeyW` (a physical key, also with modifiers), `mouse:Left` (`Right`, `Middle`, `Back`, `Forward` or a number), `pad:south` (a gamepad button, snake case), `pad:left_x-` / `pad:trigger_left+` (an axis direction). An action is JSON `{"bindings": ["Space", "pad:south"], "deadzone": 0.5}`, so maps load from files or agents and override one action at a time (`set`, `remove`, `get`, `iter`).
- State from held input: a key binding is held while its key is held with at least its modifiers (extra modifiers allowed, as in Godot's `Input`: Ctrl+Shift+Z presses `ui_undo` and `ui_redo`); a mouse or gamepad button binding while the button is held (on any gamepad); an axis binding while the axis is at least `deadzone` in its direction on any gamepad, with strength `(|v| - deadzone) / (1 - deadzone)` (1 when the deadzone is 1; Godot's case: 0.8 with deadzone 0.5 is 0.6). Keys and buttons have strength 1; the action takes the largest. `just_pressed` / `just_released` follow `Buttons`' rules, so a tap inside one frame reports both.
- Event matching for widgets: `matches(name, &event, exact)`. Key presses must carry the binding's modifiers (exactly them with `exact`, as Godot's `exact_match`); releases match whatever is held; logical bindings compare lower-cased keys, physical ones `code`; axis events match past the deadzone in the binding's direction. Key repeat is the event's `repeat` flag, so navigation can repeat while shortcuts ignore echoes. A Godot `Shortcut` is an action matched with `exact`.
- `Actions::ui()` (`ui_for(apple)` to pick the platform) is Godot 4.7's built-in `ui_*` set: all 72 actions of `InputMap::get_builtins`, each at deadzone `UI_DEADZONE` 0.5, with the `.macos` overrides on Apple systems and `CMD_OR_CTRL` as `cmd`. The logical `Enter` covers keypad Enter; Godot's Menu key is `ContextMenu`. Godot binds no gamepad button to `ui_accept` or `ui_cancel`, so neither does luna. `PlatformModule` inserts this set when it loads.

## Platform services

`Services` (Platform Services) is a cheap clonable handle; clones share state. `Services::default()` keeps everything in memory: the headless mock that tests and capabilities use. The platform loop creates one backed by the OS (`Platform::services()`), and `luna::run` puts it in the World as a resource. Requests are recorded at once and shown on the window after the frame, only what changed.

| Service | API | Native | Browser |
|---|---|---|---|
| Clipboard | `clipboard()`, `set_clipboard(text)`, `refresh_clipboard()` | arboard, one long-lived instance (X11 and Wayland serve pastes from it); reads are live | a cache: `paste` events replace it without prompts; `set_clipboard` updates it and writes with `navigator.clipboard.writeText` in the background (allowed shortly after the key press that asked); on page focus the cache is re-read with `readText` only if the `clipboard-read` permission is already granted; `refresh_clipboard()` reads even if that prompts, for menu pastes |
| Primary selection | `primary()`, `set_primary(text)` | arboard's `LinuxClipboardKind::Primary` on Linux; memory elsewhere | memory |
| Cursor | `cursor()`, `set_cursor(Cursor::Shape(_) or Cursor::Image(CursorImage { width, height, rgba, hotspot }))` | winit `CursorIcon`; pictures through `CustomCursor::from_rgba` | the CSS `cursor` winit sets on the canvas; pictures as winit's image cursors |
| IME | `request_ime(ImeRequest::Enable { purpose, area } / Update { area } / Disable)`, `ime() -> Option<ImeState>` | `set_ime_allowed`, `set_ime_purpose` (Password or Normal), `set_ime_cursor_area` | the text bridge takes focus and moves to `area` |
| Virtual keyboard | `show_virtual_keyboard(TextPurpose)`, `hide_virtual_keyboard()`, `virtual_keyboard()` | nothing (desktop has none; winit 0.30 has no API) | the text bridge's `inputmode` |
| Injected input | `queue_input(InputEvent)`, `take_input()` | applied in order before the next window event or frame | same; the text bridge queues its events here too |

- `CursorShape` has Godot's 17 shapes in Godot's order (`arrow`, `ibeam`, `pointing_hand`, `cross`, `wait`, `busy`, `drag`, `can_drop`, `forbidden`, `vsize`, `hsize`, `bdiagsize`, `fdiagsize`, `move`, `vsplit`, `hsplit`, `help`), mapped to the CSS names Godot's web build uses (`default`, `text`, `pointer`, `crosshair`, `wait`, `progress`, `grab`, `grabbing`, `no-drop`, `ns-resize`, `ew-resize`, `nesw-resize`, `nwse-resize`, `move`, `row-resize`, `col-resize`, `help`): `css_name()`, `icon()`. A picture whose byte count is not `width * height * 4`, or whose hotspot lies outside it, is rejected.
- `TextPurpose` (`text`, `multiline`, `number`, `decimal`, `phone`, `email`, `password`, `url`: Godot's virtual keyboard types) picks the IME purpose and the keyboard; `input_mode()` is the HTML `inputmode` (`text`, `text`, `numeric`, `decimal`, `tel`, `email`, `text`, `url`).
- `ImeRequest` has the shape of winit 0.31's `ImeRequest` (enable with purpose and caret area, update, disable), so moving to 0.31 changes only the backend. `Update` while disabled does nothing and returns false. `ImeArea { x, y, width, height }` is the caret in physical pixels.
- On Wayland compositors without a data-control protocol (GNOME) arboard falls back to X11 through XWayland.

### Browser text bridge

winit's web backend has no IME, composition, `input` or clipboard handling, and a canvas is not editable, so mobile browsers show no keyboard for it. `luna-platform` owns a hidden `<textarea id="luna-text-input">` (opacity 0, 1 px, fixed, `pointer-events: none`, 16 px font so iOS does not zoom, autocorrect, capitalization and spellcheck off), after eframe's text agent:

- It has focus while the IME is enabled or a virtual keyboard is requested, sits at the caret area (canvas rectangle + area / `devicePixelRatio`) so the candidate window opens there, and has `inputmode` set to the keyboard's purpose (`none` while only the IME is on) and `enterkeyhint` `enter` for multiline, else `done`. When neither is wanted it hands focus back to the canvas. A click on the canvas while text is wanted gives the focus straight back.
- `keydown` / `keyup` on it are dispatched again on the canvas, where winit turns them into ordinary key input, so keys, actions and key text work as when the canvas has focus. Typing keys are cancelled on the field, so it stays empty and text comes once, from winit's key text. Keys of a composition (`isComposing`, keyCode 229) are left to the IME. Ctrl/Cmd+C/V/X keep their default so `copy` / `paste` / `cut` fire.
- `compositionstart` → `Ime::Start`; each `input` during a composition → `Preedit` with the field's text and selection (UTF-16 offsets converted to bytes); `compositionend` → `End`, then `Commit` with the composed text, and the field is emptied.
- `beforeinput` outside a composition (virtual keyboards, autocorrect, dictation): `insertText` / `insertReplacementText` → `Text`; `deleteContentBackward` / `deleteContentForward` / `insertLineBreak` / `insertParagraph` → a press and release of Backspace / Delete / Enter. All are cancelled so the field stays empty.
- winit cancels every key press on the canvas, which would also cancel copy and paste; a capture-phase `keydown` listener on the document lets Ctrl/Cmd+C/V/X through (`set_prevent_default(false)` for those keys only).
- The bridge's events go through the services queue, which the loop drains before each window event, so composition, text and key events keep their order.

## Time

`Time { delta, elapsed, frame }` with `Duration`s, plus `delta_secs() -> f32`. `Time::new(start)` then `tick(now)` per frame: `delta = now - last`, `elapsed += delta`, `frame += 1`. Instants come from `luna_platform::Instant` (`web_time::Instant`). Tests drive `tick` with constructed instants. No delta clamping or fixed-step here; the physics module (`luna.physics`) runs its own fixed steps from `Time::delta`.

## Capabilities

`luna::PlatformModule` registers as `luna.platform`. Loading it inserts in-memory `Services` and `Actions::ui()` when the World has none, so every capability works headless. `luna::step(app, &mut input, time)` drains the `Services` queue into `input`, updates `Actions`, then publishes `Input` and `Time`; with a window the platform loop drains the queue first. Agents drive a UI with `platform.input.simulate` (keys, text, IME compositions, pointer, touch, gamepad), read the result with `platform.input` / `platform.ime.get` and rebind with `platform.actions.set`.

| Id | Effects | Args | Returns |
|---|---|---|---|
| `platform.info` | read-only | — | `title`, `frame`, `delta_ms`, `elapsed_s`, `window` (`width`, `height`, `scale_factor`; null headless), `cursor` |
| `platform.input` | read-only | — | `keys` and `mouse_buttons` held (key code names such as `KeyW`), `modifiers`, `cursor` (`[x, y]` or null), `wheel`, `text` (typed this frame: key text and IME commits), `touches`, `gamepads` (`buttons`, `axes`), `actions` (held) |
| `platform.input.simulate` | mutating | `events`: input events as JSON; a `key` without `pressed` is a press and a release | `queued`; applied in order at the start of the next frame |
| `platform.actions.list` | read-only | `name`? | `actions`: name → `bindings`, `deadzone`, `pressed`, `strength` |
| `platform.actions.set` | mutating | `actions`: name → `{bindings, deadzone}` or null (remove); `reset`: restore the `ui_*` set first | `count` |
| `platform.clipboard.get` | read-only | `primary`? | `text` |
| `platform.clipboard.set` | mutating | `text`, `primary`? | `text` |
| `platform.set_cursor` | mutating | `shape` or `image` (`width`, `height`, `rgba`, `hotspot`) | `cursor` |
| `platform.ime.get` | read-only | — | `enabled`, `purpose`, `area` (`[x, y, w, h]`), `preedit` (`text`, `cursor`), `virtual_keyboard` |
| `platform.ime.set` | mutating | `enabled`, `purpose`?, `area`? (omitted fields keep their values) | as `platform.ime.get` |
| `platform.virtual_keyboard.set` | mutating | `visible`, `purpose`? | `virtual_keyboard` |
| `platform.set_title` | mutating | `title` | `title` |
| `platform.exit` | destructive | — | `exiting`; inserts `AppExit`, the loop stops after the frame |

The C API (`docs/design/c-api.md`) has the same services as functions: `luna_platform_add_module`, `luna_platform_step(app, dt)` (a frame without a window: queued input, actions, clock, schedule), `luna_clipboard_get` / `luna_clipboard_set` (`primary` 0 or 1), `luna_cursor_set_shape` (`LUNA_CURSOR_*` in Godot's order) / `luna_cursor_set_image`, `luna_ime_enable(purpose, const LunaRect*)` / `luna_ime_update` / `luna_ime_disable`, `luna_virtual_keyboard_show(purpose)` / `luna_virtual_keyboard_hide` (`LUNA_TEXT_PURPOSE_*`), `luna_input_simulate` (the `platform.input.simulate` JSON), `luna_actions_set` (the `platform.actions.set` JSON) and `luna_action_state` (→ `LunaActionState`).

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

Headless tests cover `Buttons`/`Input` transitions, key/text/IME/touch event conversion, binding notation, action state and matching (Godot's deadzone and modifier cases), the `ui_*` table against Godot's action names with key spot checks, the mock services, the browser bridge's decisions (`web_text.rs`: key forwarding, `beforeinput` mapping, UTF-16 offsets), the gilrs mapping (with `--features gamepad`), `Time` stepping, asset path resolution, native file reads (fixtures under `tests/assets/`) and `spawn_task`. `luna` tests every capability headless and `luna-capi` the C functions plus a C program. The event loop is glue around those; `mcp_smoke.py` checks the system clipboard, primary selection, cursors, IME and simulated keys on a real window and `browser_smoke.py` the text bridge in headless Chrome (`docs/demo.md`).

## Out of v1

Multiple windows, clipboard images, open-URI, screen DPI queries beyond `scale_factor`, virtual keyboards on native mobile targets, `DeleteSurrounding` (winit 0.31), custom pictures per cursor shape, smithay-clipboard for Wayland compositors without data-control, gamepad rumble, async native IO on a thread pool, hot asset reload, file writes and save data, web workers / wasm threads.

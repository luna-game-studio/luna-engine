# Cross-platform API (`luna-platform`)

Resolves the map ticket "Cross-platform API". Evidence: `docs/research/rhi-vulkan-webgpu.md` §3.11. Requirement R1.3.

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
| `web-sys`, `js-sys`, `wasm-bindgen`, `wasm-bindgen-futures` | 0.3, 0.3, 0.2, 0.4 | web `fetch` and canvas lookup |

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

Re-exports, so engine and game code never name winit for the common cases: `KeyCode`, `MouseButton`, `WindowEvent`, `Window`, `WindowAttributes`, `raw_window_handle`, `log`, `Instant`, and `winit` itself for the rest.

## Input

`Input` is plain state, updated from window events and readable by game code.

- Keys are `winit::keyboard::KeyCode` (physical keys, layout-independent; good for WASD), mouse buttons are `winit::event::MouseButton`. Both are re-exported (`luna_platform::{KeyCode, MouseButton}`), so games never name winit.
- `Buttons<T>` tracks one device: `pressed(t)`, `just_pressed(t)`, `just_released(t)`, `press(t)`, `release(t)`, `release_all()`.
  - Press of an already held button (OS key repeat) is not a new `just_pressed`.
  - Release of a button that is not held is ignored.
  - Press and release in the same frame: both `just_*` are true, `pressed` is false, so short taps are never lost.
- `Input { keys, mouse_buttons, cursor: Option<(f32, f32)>, wheel: (f32, f32) }`. `cursor` is in physical pixels relative to the window, `None` after the cursor leaves. `wheel` sums the frame's scroll in lines (pixel deltas are divided by 20).
- `end_frame()` clears `just_*` and `wheel`; `pressed` persists.
- Focus lost releases everything, so keys do not stick when the window loses focus while a key is held.

## Time

`Time { delta, elapsed, frame }` with `Duration`s, plus `delta_secs() -> f32`. `Time::new(start)` then `tick(now)` per frame: `delta = now - last`, `elapsed += delta`, `frame += 1`. Instants come from `luna_platform::Instant` (`web_time::Instant`). Tests drive `tick` with constructed instants. No delta clamping or fixed-step here; the physics module (`luna.physics`) runs its own fixed steps from `Time::delta`.

## Capabilities

`luna::PlatformModule` registers as `luna.platform`:

| Id | Effects | Args | Returns |
|---|---|---|---|
| `platform.info` | read-only | — | `title`, `frame`, `delta_ms`, `elapsed_s`, `window` (`width`, `height`, `scale_factor`; null headless) |
| `platform.input` | read-only | — | `keys` and `mouse_buttons` held (key code names such as `KeyW`), `cursor` (`[x, y]` or null), `wheel` |
| `platform.set_title` | mutating | `title` | `title` |
| `platform.exit` | destructive | — | `exiting`; inserts `AppExit`, the loop stops after the frame |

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

Headless tests cover `Buttons`/`Input` transitions, `Time` stepping, asset path resolution, native file reads (fixtures under `tests/assets/`) and `spawn_task`. The event loop is glue around those and is exercised by `examples/window.rs` by hand.

## Out of v1

Gamepads, touch, IME/text input events beyond `window_event` passthrough, multiple windows, async native IO on a thread pool, hot asset reload, file writes and save data, web workers / wasm threads.

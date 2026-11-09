# Demo (`luna-demo`)

A field of 25 high-poly spheres (196,608 triangles each, cluster LODs) on a ground slab next to a pyramid of 28 boxes, all rigid bodies of `luna.physics`; two heavy balls are thrown into the pyramid at the start. A sun and four colored point lights light it, a fly camera looks at it. The same App runs as a native binary and in the browser (physics on one thread there), and both open the agent link, so an agent can drive either through `luna-mcp`, for example by dropping bodies with a few lines of `script.eval`.

## What it contains

The demo is a game on the paradigm: engine modules, the `demo` plugin of two modules, and a scene file. Nothing of it runs outside a module.

- Engine modules: `luna.platform` (`PlatformModule`), `luna.scene`, `luna.assets` (`AssetsModule`), `luna.renderer` (`Target::Window`, `Backend::Auto`), `luna.render_import` (`RenderImportModule`), `luna.physics` (`PhysicsModule`), `luna.physics_hair` (`PhysicsHairModule`, GPU hair as `simulate` render passes), `luna.agent_link` (`AgentLink`) and natively `luna.docs_http` (`DocsHttp::from_env()`), both added by `run`.
- **Assets.** `build.rs` runs the `luna-vgeo` builder on `cube_sphere(128)` and a cube with 8 x 8 quads per face and writes `sphere.lvgm` and `cube.lvgm` to `OUT_DIR`; `assets/checker.png` is the 256 x 256 checker texture. The crate embeds all three and imports them with `asset.import` under those paths, passing the bytes as blob `luna-scene::source` of an entity (`source`) rather than as a JSON byte array. The `lvgm` importer of `luna.render_import` takes cooked meshes as they are, so the browser, which has no mesh builder, imports the same assets. Each asset's GUID is the hash of its path, so the scene names the meshes and the texture by GUID.
- **The scene file.** `assets/scene.json` is a JSON scene (`docs/design/paradigm.md` §11.1) of 100 entities: a root without `Transform` holding `luna-demo::Looks`, and under it the materials, the four shape entities (shape blobs written as primitives through the physics codec), the 25 spheres, the slab, the 28 pyramid boxes, the two thrown balls with their `Velocity`, the sun, four point lights and the camera. `luna_demo::app` loads it with `scene.load`, the same call an agent makes. Bodies under the root are simulated, since a parent without a `Transform` leaves a body's local pose its global one.
- **`demo.camera`** (`CameraModule`): `demo.camera.fly` (`Update`) flies the active camera on the gameplay actions `move_forward`, `move_back`, `move_left`, `move_right` (8 m/s at full strength) and `look_up`, `look_down`, `look_left`, `look_right` (2.5 rad/s), so rebinding them (the `luna-platform-module::bindings` blob of the `luna.platform` singleton) rebinds the camera; dragging with the left or right mouse button turns it and the wheel moves along the view (the pointer is not an action). It reads yaw and pitch back from the camera's `Transform` each frame, so a camera an agent moved stays where the agent put it. The system is exclusive because `luna-ecs::Time` is registered after the module loads.
- **`demo.bodies`** (`BodiesModule`, data contract `luna-demo::Looks`): `demo.bodies.draw` (`PostUpdate`, before `luna.scene.propagate`) reads the change logs of `RigidBody`, `Character`, `RagdollPart` and `VehicleWheel` and gives each newly inserted object without a `MeshInstance` (bodies an agent spawns, characters, ragdoll parts, vehicle chassis and wheels, the hair head) a child entity with a `MeshInstance` and a `Transform` scaled to its shape: a cube or sphere in one of the scene's five body materials, or for a wheel a flattened sphere in the tire material. The mesh is a child so the chassis keeps scale 1 and its wheels, which are its children, do not inherit it; ragdoll parts whose body does not exist yet are retried the next frame. It also reads the change log of the soft-body vertices blob and rewrites the `DynamicMesh` of each soft body whose vertices moved (`soft_body_mesh`: faces with smooth normals, a rope as a 3 cm tube), so a sleeping cloth costs nothing. Nothing looks at every body each frame. The meshes and materials come from `Looks` on the scene root.
- Advanced scene: `scripts/advanced_scene.ts` is one `script.eval` (granted `{"invoke": ["physics"]}` for the preset builders) that adds a 5-link chain on a hinge, a walking character, a pinned cloth, a rope pinned at one end, a pressurized soft sphere, a soft cube, a car driving in circles, a tipped human ragdoll and a head with 128 hair strands in front of the start camera, and returns the entities by name. The smoke tests run it; an agent can send the same code.
- `luna_demo::app(RendererConfig)` builds the App without the agent link or a window, so tests run it headless on the null backend.
- **Determinism.** `tests/determinism.rs` builds the demo and the advanced scene, runs 600 fixed steps on a pool of 1 and of 8 threads and requires the same World snapshot hash.

## Controls

| Input | Effect |
|---|---|
| `W` `A` `S` `D` (actions `move_*`; the left stick) | fly forward / left / back / right along the view (8 m/s) |
| the right stick (actions `look_*`) | turn (2.5 rad/s) |
| drag with the left or right mouse button | turn (pitch stops at ±86°) |
| mouse wheel | move along the view, 1 m per line |

## Native

```sh
cargo run -p luna-demo --release                    # wgpu (Vulkan through wgpu)
cargo run -p luna-demo --release --features vulkan  # the engine's own Vulkan backend
```

Debug builds also serve the docs of the loaded modules at `http://127.0.0.1:<port>/` (`luna.docs_http`; the URL is in the log, the port is the OS's pick unless `LUNA_DOCS_PORT=<port>`, which also turns the server on in release builds; `LUNA_DOCS_PORT=off` turns it off).

`Backend::Auto` picks the Vulkan backend when built with `vulkan` and a device exists, then wgpu, then the null backend. `render.stats` reports which one runs. The agent link connects to `ws://127.0.0.1:7710`; set `LUNA_MCP_PORT=<port>` to use another bridge port. The demo keeps running without a bridge and reconnects when one appears.

## Web

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version <the wasm-bindgen version in Cargo.lock>
crates/luna-demo/scripts/build_web.sh               # writes crates/luna-demo/web/pkg (gitignored)
python3 -m http.server 8080 -d crates/luna-demo/web
```

Open `http://localhost:8080/` in a browser with WebGPU. The page has `<canvas id="luna-canvas">`, which the platform window binds to; CSS sizes it to the page and the renderer follows the canvas size. Windows wider than 16:9 (headless Chrome's page is 1280 x 577) keep the horizontal field of view of 16:9 and see less vertically, instead of a wider, more stretched view. `?luna_mcp=<port>` picks the bridge port (default 7710). Serve from `localhost` or `127.0.0.1`: the bridge only accepts those origins by default, and WebGPU needs a secure context.

A page cannot listen on a socket, so the browser build has no docs server; `tools/docs_export.sh` writes the same pages for the demo's modules to `crates/luna-demo/web/docs` (gitignored), served at `http://localhost:8080/docs/`, and agents read the docs through the agent link.

`render.stats` reads the GPU cull counts (`visible_clusters`, `visible_triangles`, ...) back without waiting on every target, so the browser reports them as natively, `null` until the first read arrives. In the browser `render.screenshot` fails (native only); everything else works as natively.

Headless Chrome gets the hardware GPU (Intel Arc, Vulkan) with `agent-browser --args "--no-sandbox,--enable-unsafe-webgpu,--enable-features=Vulkan,--use-vulkan=native,--use-angle=vulkan,--use-webgpu-adapter=default,--ignore-gpu-blocklist" open <url>`. With agent-browser's SwiftShader preset (`--webgpu`) the device exists and frames render, but headless Chrome composites a blank page, so screenshots show nothing.

When the browser never answers the WebGPU adapter request, the renderer gives up after 10 s: the console shows `renderer: no GPU device after 10 s: ...`, `render.stats` reports it as `error` with `backend: null`, and the rest of the demo (physics, the agent link) keeps running.

## Agents: connecting through `luna-mcp`

`luna-mcp` is the MCP server (stdio) the agent talks to; the running demo connects to it as a WebSocket client. Start order does not matter. For Claude Code, put this in `.mcp.json` at the repository root:

```json
{
  "mcpServers": {
    "luna": {
      "command": "cargo",
      "args": ["run", "-q", "--release", "-p", "luna-mcp"]
    }
  }
}
```

Then run the demo (native or web). The agent sees four tools: `luna_search`, `luna_describe`, `luna_invoke`, `luna_read_doc`. A typical session:

1. `luna_search {"query": "render stats"}` → `render.stats`.
2. `luna_invoke {"id": "render.stats", "args": {}}` → backend, frame time, visible instances, clusters, triangles.
3. `luna_invoke {"id": "script.eval", "args": {"code": "import { RenderSettings } from \"luna.renderer\";\nluna.world.set(luna.world.singleton(\"luna.renderer\"), RenderSettings, { debug_view: 4 });"}}` to see the LOD cut (`debug_view` 4); `lod_threshold_px` in the same component changes it.
4. `luna_search {"query": "drop a rigid body"}` → `op.physics.drop_body`, whose steps are `script.eval` code: spawn a shape entity and a `RigidBody` with `luna.world`, step with `physics.step`, read `Transform` back (also `"hinge"`, `"walking character"`, `"cloth"`, `"car"`, `"ragdoll"`, `"hair"` find the joint, `Character`, soft body, vehicle, ragdoll and `PhysicsHair` entries). `physics.stats` counts bodies, awake bodies, islands and contacts; raycasts and impulses are entries of the `luna.physics.query.v1` API table (`luna.api(query).raycast({...})`, `apply_impulse`); gravity, pause and the solver settings are the `PhysicsSettings` component and debug drawing the `PhysicsDebugSettings` component of the `luna.physics` singleton (`{ enabled: true, contacts: true }` draws the body wireframes, constraints and contacts over the scene).
5. `luna_invoke {"id": "render.screenshot", "args": {"path": "/abs/path/shot.png"}}` (native) and look at the file.
6. `luna_invoke {"id": "platform.title.set", "args": {"title": "..."}}` renames the window (the page title in the browser).
   `platform.input.simulate` types and clicks for the agent (`{"events": [{"type": "key", "key": "Enter"}, {"type": "text", "text": "hi"}]}`), the `luna-platform-module::bindings` blob of the `luna.platform` singleton holds the input actions, `platform.clipboard.get` / `.set` (text or a picture), `platform.cursor.set` / `.set_cursor_image`, `platform.ime.set` (with surrounding text), `platform.virtual_keyboard.set`, `platform.copy_text.set` and `platform.uri.open` reach the OS services; `platform.drop.simulate` drops files with contents, and `platform.input.get` with `recent: true` shows the last input events of any frame.
7. `luna_invoke {"id": "platform.exit", "args": {}}` closes the demo.

## Smoke test

`crates/luna-demo/scripts/mcp_smoke.py [--features vulkan]` does the above end to end: it builds both binaries in release, starts `luna-mcp --port 0`, starts the demo pointed at it, drops a box and a ball with `script.eval`, then calls `physics.stats`, `render.stats`, `render.screenshot` (into `target/demo-smoke/`), turns on `PhysicsDebugSettings` with a second screenshot (`<label>-debug-draw.png`, after `render.stats` reports overlay lines and batch draws) and `platform.exit` over MCP stdio, and fails unless frames render without error, the scene has 58 bodies, the screenshot is more than sky and the demo exits with 0. After the debug draw screenshot it puts a static ball in the sky far from the scene, looks straight at it and fails unless its bounding box on screen is round within 3% (`<label>-sphere.png`). It needs a display and Pillow. Checked on Linux with an Intel Arc B580 (wgpu and `--features vulkan`): 58 bodies, about 0.3 ms per frame of physics. After the first screenshot it builds the advanced scene (`advanced_scene.ts`, one eval), lets it run, checks that the chain swung down, the character walked on the ground, the cloth sags, the rope hangs, the car drives on its wheels, the ragdoll fell and the hair is simulated on the GPU and hangs, and the renderer draws strands (`render.stats` `strand_draws`), then moves the camera (one eval despawns the camera and spawns one with a new `Transform`) for `<label>-advanced.png` and a hair close-up `<label>-hair.png`, and turns on debug drawing there for `<label>-hair-debug-draw.png` (the hair's rods and render strands). Before `platform.exit` it writes and reads back the system clipboard and the primary selection, sets the text, picture and arrow cursors and the IME on the window, and holds a simulated key until a simulated release (checked on Linux X11: both selections round-trip through arboard). With U0b it also round-trips a 2 x 1 picture through the system clipboard, shows and clears an ibeam picture, keeps surrounding text on the IME, sees a simulated magnify, pan and `platform.drop.simulate` drop in the recent input, and launches the URI opener with a scheme nothing handles (so nothing opens) while a non-URI is rejected. Checked on the same machine with wgpu and Vulkan: chain tip at 2.2 m, character on ground, cloth down to 2.4 m, car at 6 m/s on 4 wheels, ragdoll below 0.2 m, hair simulated with its lowest tip 0.2 m below the head's center. With the hair state ticket (same machine, wgpu and Vulkan bindless): the ball straight ahead covers 168 x 168 pixels, the hair draws as one strand set of 1536 segments, and the hair debug screenshot shows the rods over the ribbons. With the soft body mesh ticket it also checks the rope hangs and `render.stats` reports the 4 soft bodies as dynamic meshes, and takes a close-up of them from above (`<label>-soft.png`); checked on the same machine with wgpu and Vulkan bindless: 4 dynamic meshes of 1282 triangles, rope down to 2.6 m, the cloth a lit cream surface sagging between its pins (its underside, seen from below, gets only ambient light), the sphere, cube and rope tube smoothly lit.

`crates/luna-demo/scripts/browser_smoke.py [--skip-build]` does the same in the browser, headless: it runs `build_web.sh`, builds `luna-mcp`, serves `crates/luna-demo/web` on a free localhost port, starts the bridge and opens the page in headless Chrome through `agent-browser` with the hardware-WebGPU flags above. Over MCP it waits for frames on the `WebGpu` backend, drops a box with `script.eval` and follows it down with `luna.physics.query.v1` raycasts until it rests on the ground, checks `physics.stats` (57 bodies, steps advancing) and `render.stats` (no error), renames the page with `platform.title.set` and reads `document.title` back, drives the text bridge (`platform.ime.set` focuses the hidden `#luna-text-input`, `platform.virtual_keyboard.set` sets its `inputmode`, a dispatched composition shows as `platform.ime.get` preedit and ends, a dispatched `paste` event fills `platform.clipboard.get`, a `keydown` on the field holds the key in `platform.input.get` until its `keyup`, `platform.cursor.set` sets the canvas's CSS cursor, and disabling the IME gives focus back to the canvas; with U0b, surrounding text fills the field with its caret and an autocorrection there arrives as `delete_surrounding` 4 bytes and `commit` "hink", a Ctrl + wheel event becomes a 1.25 magnify gesture, a dropped file arrives as `files_dropped`, a pasted PNG decodes into the clipboard picture, a `copy` event writes the offered copy text, `platform.uri.open` calls `window.open`, and a shape's picture becomes a `url(...)` CSS cursor), and saves a browser screenshot to `target/browser-smoke/chrome-webgpu.png` that must show more than sky, then turns on debug drawing and saves `chrome-webgpu-debug-draw.png` once `render.stats` reports the overlay, and checks the ball straight ahead is round (`chrome-webgpu-sphere.png`). Then it opens the page again with an init script whose `navigator.gpu.requestAdapter()` never resolves and waits for `render.stats` to report the 10 s device timeout while physics keeps stepping. It prints a JSON report and exits non-zero on any failure. Needs `agent-browser`, the wasm32 target, the matching `wasm-bindgen` CLI, a Vulkan driver and Pillow. Checked on Linux with an Intel Arc B580: the box falls from a top at 12.6 m to 1.16 m, 57 bodies, about 120 frames in the first seconds, 65% of the screenshot is scene. Between the screenshot and the no-GPU run it builds the advanced scene, runs the same checks as `mcp_smoke.py` (the hair runs on the browser's WebGPU device, read back asynchronously) and saves `chrome-webgpu-advanced.png`, `chrome-webgpu-hair.png` and `chrome-webgpu-hair-debug-draw.png`; checked on the same machine: chain tip at 2.7 m, cloth down to 2.6 m, car at 6 m/s on 4 wheels, hair simulated for 247 frames with its lowest tip at 1.39 m. With the hair state ticket: the ball straight ahead covers 168 x 167 pixels of the 1280 x 577 page (the same size as natively, since the page keeps the 16:9 horizontal field of view) and the hair draws as 1536 strand segments. With the soft body mesh ticket it runs the soft body checks too and saves `chrome-webgpu-soft.png`: 4 dynamic meshes of 1282 triangles, rope down to 2.3 m, the soft bodies lit as natively.

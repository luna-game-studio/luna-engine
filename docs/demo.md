# Demo (`luna-demo`)

A field of 25 high-poly spheres (196,608 triangles each, cluster LODs) on a ground slab next to a pyramid of 28 boxes, all rigid bodies of `luna.physics`; two heavy balls are thrown into the pyramid at the start. A sun and four colored point lights light it, a fly camera looks at it. The same App runs as a native binary and in the browser (physics on one thread there), and both open the agent link, so an agent can drive either through `luna-mcp`, for example by dropping bodies with `physics.body.create`.

## What it contains

- Modules: `luna.platform` (`PlatformModule`), `luna.renderer` (`Target::Window`, `Backend::Auto`), `luna.physics` (`PhysicsModule`), `luna.physics_hair` (`PhysicsHairModule`, GPU hair as `simulate` render passes), `luna.agent_link` (`AgentLink`), natively `luna.docs_http` (`DocsHttp::from_env()`).
- Meshes are cooked at build time: `build.rs` runs the `luna-vgeo` builder on `cube_sphere(128)` and a cube with 8 x 8 quads per face and writes LVGM files to `OUT_DIR`; the crate embeds them with `include_bytes!`. The browser build has no mesh builder, so both targets load the same embedded assets with `VgMesh::from_bytes`.
- Physics: every scene object has a `RigidBody` (the slab static, the rest dynamic); the physics module writes their `Transform`s, `luna.scene` propagates them to `GlobalTransform`, which the renderer draws. The system `luna_demo.draw_bodies` gives rigid bodies without a mesh (what `physics.body.create` spawns), ragdoll parts and characters a cube or sphere mesh scaled to their shape (a sphere or box over the bounds of other shapes, such as the convex hull head). `luna_demo.draw_extras` hands the renderer every soft body as a dynamic mesh (`RenderDynamicMeshes`): the cloth, the soft sphere and the soft cube as their faces with smooth normals, a rope as a 3 cm tube, lit on both sides in the G-buffer like the rest of the scene; vehicle wheels are flattened spheres from a pool of entities. Hair is drawn by the renderer as lit ribbons straight from the buffer the GPU simulation writes (`RenderStrands`), in the same frame and with no read back.
- Advanced scene: `scripts/advanced_scene.json` lists capability calls that add a 5-link chain on a hinge, a walking character, a pinned cloth, a rope pinned at one end, a pressurized soft sphere, a soft cube, a car driving in circles, a tipped human ragdoll and a head with 128 hair strands in front of the start camera. The smoke tests and `tests/demo.rs` run it; an agent can send the same calls.
- `luna_demo::app(RendererConfig)` builds the App without the agent link or a window, so tests run it headless on the null backend.

## Controls

| Input | Effect |
|---|---|
| `W` `A` `S` `D` | fly forward / left / back / right along the view (8 m/s) |
| drag with the left or right mouse button | turn (pitch stops at ±86°) |
| mouse wheel | move along the view, 1 m per line |

The camera's yaw and pitch are read back from its `Transform` every frame, so a camera moved by an agent stays where the agent put it.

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

In the browser `render.stats` returns `null` for `visible_clusters` and `visible_triangles` (no blocking GPU readback), and `render.screenshot` fails; everything else works as natively.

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
3. `luna_invoke {"id": "render.set_debug_view", "args": {"view": "lod"}}` to see the LOD cut, `render.set_lod_threshold` to change it.
4. `luna_search {"query": "drop a rigid body"}` → `physics.body.create` (also `"hinge"`, `"walking character"`, `"cloth"`, `"car"`, `"ragdoll"`, `"hair"` find the `physics.constraint.*`, `.character.*`, `.soft.*`, `.vehicle.*`, `.ragdoll.*` and `.hair.*` groups); `luna_invoke {"id": "physics.body.create", "args": {"shape": {"kind": "box", "half_extents": [0.6, 0.6, 0.6]}, "position": [0, 6, 0]}}` drops a box, `physics.stats` counts bodies, awake bodies, islands and contacts, `physics.ray.cast`, `physics.impulse.apply`, `physics.gravity.set`, `physics.pause` / `physics.step` do what they say. `luna_invoke {"id": "physics.debug_draw.set", "args": {"enabled": true, "contacts": true}}` draws the body wireframes, constraints and contacts over the scene (`{"enabled": false}` turns it off).
5. `luna_invoke {"id": "render.screenshot", "args": {"path": "/abs/path/shot.png"}}` (native) and look at the file.
6. `luna_invoke {"id": "platform.set_title", "args": {"title": "..."}}` renames the window (the page title in the browser).
   `platform.input.simulate` types and clicks for the agent (`{"events": [{"type": "key", "key": "Enter"}, {"type": "text", "text": "hi"}]}`), `platform.actions.list` / `.set` show and rebind the input actions, `platform.clipboard.get` / `.set` (text or a picture), `platform.set_cursor` / `.set_cursor_image`, `platform.ime.set` (with surrounding text), `platform.virtual_keyboard.set`, `platform.copy_text.set` and `platform.open_uri` reach the OS services; `platform.drop_files` drops files with contents, and `platform.input` with `recent: true` shows the last input events of any frame.
7. `luna_invoke {"id": "platform.exit", "args": {}}` closes the demo.

## Smoke test

`crates/luna-demo/scripts/mcp_smoke.py [--features vulkan]` does the above end to end: it builds both binaries in release, starts `luna-mcp --port 0`, starts the demo pointed at it, searches for `physics.body.create` and drops a box and a ball with it, then calls `physics.stats`, `render.stats`, `render.screenshot` (into `target/demo-smoke/`), `physics.debug_draw.set` with a second screenshot (`<label>-debug-draw.png`, after `render.stats` reports overlay lines and batch draws) and `platform.exit` over MCP stdio, and fails unless frames render without error, the scene has 58 bodies, the screenshot is more than sky and the demo exits with 0. After the debug draw screenshot it puts a static ball in the sky far from the scene, looks straight at it and fails unless its bounding box on screen is round within 3% (`<label>-sphere.png`). It needs a display and Pillow. Checked on Linux with an Intel Arc B580 (wgpu and `--features vulkan`): 58 bodies, about 0.3 ms per frame of physics. After the first screenshot it builds the advanced scene (`advanced_scene.json`), lets it run, checks that the chain swung down, the character walked on the ground, the cloth sags, the rope hangs, the car drives on its wheels, the ragdoll fell and the hair is simulated on the GPU and hangs, and the renderer draws strands (`render.stats` `strand_draws`), then moves the camera (despawn the camera, `ecs.spawn` one with a new `Transform`) for `<label>-advanced.png` and a hair close-up `<label>-hair.png`, and turns on `physics.debug_draw.set` there for `<label>-hair-debug-draw.png` (the hair's rods and render strands). Before `platform.exit` it writes and reads back the system clipboard and the primary selection, sets the text, picture and arrow cursors and the IME on the window, and holds a simulated key until a simulated release (checked on Linux X11: both selections round-trip through arboard). With U0b it also round-trips a 2 x 1 picture through the system clipboard, shows and clears an ibeam picture, keeps surrounding text on the IME, sees a simulated magnify, pan and `platform.drop_files` drop in the recent input, and launches the URI opener with a scheme nothing handles (so nothing opens) while a non-URI is rejected. Checked on the same machine with wgpu and Vulkan: chain tip at 2.2 m, character on ground, cloth down to 2.4 m, car at 6 m/s on 4 wheels, ragdoll below 0.2 m, hair simulated with its lowest tip 0.2 m below the head's center. With the hair state ticket (same machine, wgpu and Vulkan bindless): the ball straight ahead covers 168 x 168 pixels, the hair draws as one strand set of 1536 segments, and the hair debug screenshot shows the rods over the ribbons. With the soft body mesh ticket it also checks the rope hangs and `render.stats` reports the 4 soft bodies as dynamic meshes, and takes a close-up of them from above (`<label>-soft.png`); checked on the same machine with wgpu and Vulkan bindless: 4 dynamic meshes of 1282 triangles, rope down to 2.6 m, the cloth a lit cream surface sagging between its pins (its underside, seen from below, gets only ambient light), the sphere, cube and rope tube smoothly lit.

`crates/luna-demo/scripts/browser_smoke.py [--skip-build]` does the same in the browser, headless: it runs `build_web.sh`, builds `luna-mcp`, serves `crates/luna-demo/web` on a free localhost port, starts the bridge and opens the page in headless Chrome through `agent-browser` with the hardware-WebGPU flags above. Over MCP it waits for frames on the `WebGpu` backend, drops a box with `physics.body.create` and follows it down with `physics.ray.cast` until it rests on the ground, checks `physics.stats` (57 bodies, steps advancing) and `render.stats` (no error), renames the page with `platform.set_title` and reads `document.title` back, drives the text bridge (`platform.ime.set` focuses the hidden `#luna-text-input`, `platform.virtual_keyboard.set` sets its `inputmode`, a dispatched composition shows as `platform.ime.get` preedit and ends, a dispatched `paste` event fills `platform.clipboard.get`, a `keydown` on the field holds the key in `platform.input` until its `keyup`, `platform.set_cursor` sets the canvas's CSS cursor, and disabling the IME gives focus back to the canvas; with U0b, surrounding text fills the field with its caret and an autocorrection there arrives as `delete_surrounding` 4 bytes and `commit` "hink", a Ctrl + wheel event becomes a 1.25 magnify gesture, a dropped file arrives as `files_dropped`, a pasted PNG decodes into the clipboard picture, a `copy` event writes the offered copy text, `platform.open_uri` calls `window.open`, and a shape's picture becomes a `url(...)` CSS cursor), and saves a browser screenshot to `target/browser-smoke/chrome-webgpu.png` that must show more than sky, then turns on `physics.debug_draw.set` and saves `chrome-webgpu-debug-draw.png` once `render.stats` reports the overlay, and checks the ball straight ahead is round (`chrome-webgpu-sphere.png`). Then it opens the page again with an init script whose `navigator.gpu.requestAdapter()` never resolves and waits for `render.stats` to report the 10 s device timeout while physics keeps stepping. It prints a JSON report and exits non-zero on any failure. Needs `agent-browser`, the wasm32 target, the matching `wasm-bindgen` CLI, a Vulkan driver and Pillow. Checked on Linux with an Intel Arc B580: the box falls from a top at 12.6 m to 1.16 m, 57 bodies, about 120 frames in the first seconds, 65% of the screenshot is scene. Between the screenshot and the no-GPU run it builds the advanced scene, runs the same checks as `mcp_smoke.py` (the hair runs on the browser's WebGPU device, read back asynchronously) and saves `chrome-webgpu-advanced.png`, `chrome-webgpu-hair.png` and `chrome-webgpu-hair-debug-draw.png`; checked on the same machine: chain tip at 2.7 m, cloth down to 2.6 m, car at 6 m/s on 4 wheels, hair simulated for 247 frames with its lowest tip at 1.39 m. With the hair state ticket: the ball straight ahead covers 168 x 167 pixels of the 1280 x 577 page (the same size as natively, since the page keeps the 16:9 horizontal field of view) and the hair draws as 1536 strand segments. With the soft body mesh ticket it runs the soft body checks too and saves `chrome-webgpu-soft.png`: 4 dynamic meshes of 1282 triangles, rope down to 2.3 m, the soft bodies lit as natively.

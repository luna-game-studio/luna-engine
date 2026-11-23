# FPS and Replay

FPS and Replay is Luna's native and WebGPU game example. Deploy into Relay 09, a 72 × 56 m coolant station on a harbour pier at dusk, built around a reactor tower. Fight across the yard and raised gantries, or climb the west coolant gallery and east cargo mezzanine for sightlines over the station. Sentinels fire short bursts, Skimmers flank, and Lancers telegraph their aimed shots. Clear the twelve drones and engage the Warden at the north vault. It switches to a faster pattern at half health. Its ground ring marks the pulse radius.

## Play

```sh
cargo run -p fps-and-replay --features vulkan
```

Omit `--features vulkan` to use the wgpu backend. `-- --editor` opens the engine editor in the same project.

| Input | While deployed | In the killcam |
|---|---|---|
| WASD | Move | |
| Mouse or arrow keys | Aim | Left and right seek half a second |
| Left mouse or F | Fire | |
| Shift | Sprint | |
| Space | Jump | Play or pause |
| R | Recharge the emitter | Return to briefing |
| Tab | | Select the next recorded player or drone |
| Enter | Deploy or resume from the briefing | Return to briefing |
| Esc | Pause or resume | |

In the briefing and pause menus, Tab moves between buttons and Enter, keypad Enter or Space activates the focused button. With no button focused, those keys activate the primary action. The player deploys with 300 shield. Deployment captures the pointer. The game releases it on pause, focus loss or elimination. With a controller, the left stick moves, the right stick aims, the right trigger fires, the south button jumps and the west button reloads.

After a short view of the aftermath, the killcam starts from the opponent who delivered the final hit. It plays up to six seconds leading into the elimination and one second afterward. The marker shows the final hit on the timeline. The timeline and perspective buttons also work by mouse. Switching among the 14 views preserves playback position and the play or pause state. A destroyed pilot's view remains available at the position where it went down.

## Browser

```sh
examples/fps-and-replay/scripts/build_web.sh
python3 -m http.server 8080 -d examples/fps-and-replay/web
```

Open [FPS and Replay on localhost](http://localhost:8080) in a WebGPU browser. Use the matching `wasm-bindgen` CLI version from `Cargo.lock`. The browser starts from `fps-and-replay.lpk`, cooked using the same project as the native game. The engine accepts `?luna_mcp=<port>` for the local agent bridge.

## Engine features in the example

| Area | Where to see it |
|---|---|
| ECS and fixed steps | The `relay` module steers virtual characters before physics sync-in and resolves line of sight, damage and the recording after sync-out. `RelayStatus` and `Combatant` expose the round and live actor state through the Registry. |
| Scene, assets, and rendering | Blender GLBs become prefab parts and virtual geometry. The main scene pairs the station prefab with authored collision shapes. A low evening sun casts cascaded shadows; station lamps, height fog, screen-space reflections, bloom, colour grading and additive shot effects run through the Vulkan or WebGPU render graph. |
| Physics and video | The battlefield has character collisions, steps, cover and crates that move when hit. The **Systems** button visits the adjacent deck with constrained rigid bodies, cloth and rope, a vehicle, a ragdoll, GPU strands and an Ogg Theora monitor. |
| UI and localization | Luna UI draws the briefing, station map, segmented shield and magazine gauges, and the killcam timeline with a final-hit marker and one-second ticks. The project supplies English and Simplified Chinese window titles, with packed fonts. |
| Scripting and tooling | The JavaScript director applies damage and shield recovery settings at deployment. Save changes to the director in a debug run and redeploy to see new values. Open the editor with `--editor` or inspect the running game with `luna-mcp`. |
| Replay | The bounded fixed-step recording contains every actor's historical position, aim, health and presentation state, plus beams, impacts and cargo poses. Presentation entities show the selected frame while the physics simulation is paused. |

Art sources are under [examples/fps-and-replay/art](../examples/fps-and-replay/art). Open `relay.blend` to inspect the station, the five pilot models and their first-person emitters. The Blender generator rebuilds the blend file, textured GLBs, import descriptions and the collision scene together, byte for byte the same on every run. `relay_kit.py` holds the modelling helpers and procedural PBR textures, `relay_palette.py` the materials, `relay_station.py` the station layout and its collision boxes, and `relay_pilots.py` the pilots, emitters and effects.

```sh
blender --background --factory-startup --python-exit-code 1 --python examples/fps-and-replay/art/build_relay.py
```

## Verification

```sh
cargo test -p fps-and-replay --test relay
cargo test -p fps-and-replay --features vulkan --test gpu relay_draws_the_station_and_the_killcam
python3 examples/fps-and-replay/scripts/browser_smoke.py --relay --headless
```

The test fixture mode still drives the previous physics and UI contracts through MCP. It is used by `mcp_smoke.py` and `browser_smoke.py` under [examples/fps-and-replay/scripts](../examples/fps-and-replay/scripts). The shell and browser builds share the game runner. Native shared libraries, mixed-language modules, the C API, and the smaller scripted projects have dedicated coverage in [fixtures](../fixtures) and the engine crates.

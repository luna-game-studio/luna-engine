#!/usr/bin/env python3
"""Runs the native demo in a window and drives it through the MCP bridge like an agent would.

Starts `luna-mcp` on a free port, starts `luna-demo` pointed at it, then speaks MCP over the
bridge's stdio like an agent: `luna_search` for the body-dropping guide, then `script.eval` for
everything that reads or writes the Registry (a box and a ball dropped into the scene, a body whose
fall a second eval reads, the camera, debug drawing, the UI panel), `render.stats`,
`physics.stats`, `render.screenshot` and a second screenshot with physics debug drawing on, then
builds the advanced physics scene with one eval (`advanced_scene.ts`: a jointed chain, a walking
character, a cloth, a car, a ragdoll and GPU hair), checks each object moves and screenshots it
and the hair, round-trips the system clipboard
(text and a picture) and primary selection, sets cursors, a shape's picture and the IME with surrounding text, sees
simulated gestures and a file drop arrive, launches the URI opener and holds a simulated key,
clicks the UI panel's button with `ui.input.click` and waits for its `pressed` event, then `platform.exit`. Fails unless the demo connects, renders frames without error, the dropped bodies
exist, the screenshot shows more than sky, the debug overlay draws, the advanced objects behave,
and the demo exits when asked.

    python3 crates/luna-demo/scripts/mcp_smoke.py [--features vulkan] [--out target/demo-smoke]

Needs a display (DISPLAY or WAYLAND_DISPLAY) and Pillow.
"""

import argparse
import json
import os
import queue
import re
import subprocess
import sys
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]


def reader(stream, sink):
    for line in stream:
        sink.put(line)


class Bridge:
    def __init__(self, exe):
        self.proc = subprocess.Popen(
            [exe, "--port", "0"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        self.out, self.err = queue.Queue(), queue.Queue()
        threading.Thread(target=reader, args=(self.proc.stdout, self.out), daemon=True).start()
        threading.Thread(target=reader, args=(self.proc.stderr, self.err), daemon=True).start()
        self.next_id = 0

    def port(self):
        deadline = time.time() + 30
        while time.time() < deadline:
            line = self.err.get(timeout=30)
            sys.stderr.write(f"[bridge] {line}")
            m = re.search(r"engine link on ws://127\.0\.0\.1:(\d+)", line)
            if m:
                return int(m.group(1))
        raise RuntimeError("the bridge never reported its port")

    def send(self, msg):
        self.proc.stdin.write(json.dumps(msg) + "\n")
        self.proc.stdin.flush()

    def request(self, method, params):
        self.next_id += 1
        self.send({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params})
        while True:
            msg = json.loads(self.out.get(timeout=60))
            if msg.get("id") == self.next_id:
                if "error" in msg:
                    raise RuntimeError(f"{method}: {msg['error']}")
                return msg["result"]

    def invoke(self, capability, args=None):
        """Calls `luna_invoke`; returns (is_error, structured content or text)."""
        result = self.request(
            "tools/call",
            {"name": "luna_invoke", "arguments": {"id": capability, "args": args or {}}},
        )
        body = result.get("structuredContent")
        if body is None:
            body = "".join(c.get("text", "") for c in result.get("content", []))
        return result.get("isError", False), body

    def close(self):
        self.proc.kill()
        self.proc.wait()


def run_eval(bridge, code, grants=None):
    """Runs TypeScript through `script.eval`; returns its value."""
    args = {"code": code}
    if grants:
        args["grants"] = grants
    err, out = bridge.invoke("script.eval", args)
    if err:
        raise RuntimeError(f"script.eval: {out}\n{code}")
    return out["value"]


# Spawns a rigid body from a shape's value text (`{kind = box, half_extents = (1, 1, 1)}`), made
# into a shape entity by the codec scene files use; `%s` is the JSON of `{shape, at, motion,
# angular}`.
BODY = """import { blob, utf8 } from "luna";
import { codec, RigidBody, Velocity } from "luna.physics";
import { Transform } from "luna.scene";
const { shape, at, motion, angular } = %s;
const text = (v) => Array.isArray(v) ? `(${v.join(", ")})`
  : typeof v === "object" ? `{${Object.entries(v).map(([k, x]) => `${k} = ${text(x)}`).join(", ")}}`
  : String(v);
const s = luna.registry.spawn([]);
luna.registry.setBlob(s, blob("luna-scene::value"), utf8(text(shape)));
luna.api(codec).decode({ entity: s, blob: blob("luna-physics-module::shape").id });
const e = luna.registry.spawn([
  [Transform, { translation: at }],
  // Static bodies go on the non-moving layer (0), the rest on the moving one (1).
  [RigidBody, { shape: s, motion_type: motion, layer: motion === 0 ? 0 : 1 }],
  [Velocity, { angular }],
]);
luna.registry.attach(s, e);
return e;"""


def spawn_body(bridge, shape, at, motion=2, angular=(0.0, 0.0, 0.0)):
    """Spawns a rigid body (motion 0 static, 2 dynamic) through `script.eval`; returns it."""
    args = {"shape": shape, "at": list(at), "motion": motion, "angular": list(angular)}
    return run_eval(bridge, BODY % json.dumps(args))


def despawn(bridge, entity):
    run_eval(bridge, f"luna.registry.despawn({entity});")


def non_sky_fraction(path):
    """Share of pixels that differ clearly from the image's top-left (sky) color."""
    from PIL import Image

    img = Image.open(path).convert("RGB")
    sky = img.getpixel((0, 0))
    pixels = list(img.get_flattened_data() if hasattr(img, "get_flattened_data") else img.getdata())
    off = sum(1 for p in pixels if sum(abs(a - b) for a, b in zip(p, sky)) > 24)
    return off / len(pixels)


def sphere_roundness(bridge, shot, screenshot=None):
    """Puts a static ball in the sky far from the scene, looks straight at it, saves a screenshot
    to `shot` (through `render.screenshot` unless a `screenshot(path)` is given) and returns the
    width / height of its bounding box on screen, which is 1 when pixels are square. Removes the
    ball and leaves the camera looking at it."""
    from PIL import Image

    at = [500.0, 44.0, 0.0]
    ball = spawn_body(bridge, {"kind": "sphere", "radius": 1.0}, at, motion=0)
    # Looking up at the ball keeps the far away ground out of the picture.
    look_at(bridge, [500.0, 40.0, 8.0], at)
    # The UI panel would count as ball on a narrow window.
    show_panel(bridge, False)
    time.sleep(1)
    shot = Path(shot).resolve()
    if screenshot:
        screenshot(shot)
    else:
        err, out = bridge.invoke("render.screenshot", {"path": str(shot)})
        if err:
            raise RuntimeError(f"render.screenshot: {out}")
    show_panel(bridge, True)
    despawn(bridge, ball)
    img = Image.open(shot).convert("RGB")
    w, h = img.size
    sky = img.getpixel((0, 0))
    xs, ys = [], []
    # The middle of the image only: the page's help text sits in a corner.
    r = int(0.4 * min(w, h))
    for y in range(h // 2 - r, h // 2 + r):
        for x in range(w // 2 - r, w // 2 + r):
            if sum(abs(a - b) for a, b in zip(img.getpixel((x, y)), sky)) > 24:
                xs.append(x)
                ys.append(y)
    if not xs:
        raise RuntimeError(f"the ball is not on screen: {shot}")
    width, height = max(xs) - min(xs) + 1, max(ys) - min(ys) + 1
    return {"image": [w, h], "ball": [width, height], "roundness": round(width / height, 3), "screenshot": str(shot)}


SCENE = Path(__file__).resolve().parent / "advanced_scene.ts"


def build_advanced_scene(bridge):
    """Builds the scene of advanced_scene.ts with one `script.eval`; returns the named entities.
    Its preset builders change the engine, so the eval asks for the physics area by name."""
    return run_eval(bridge, SCENE.read_text(), {"registry_write": ["*"], "invoke": ["physics"]})


# Reads every object of the advanced scene; `%s` is the JSON of the named entities.
ADVANCED = """import { blob } from "luna";
import { CharacterState, HingeJoint, RagdollPart, VehicleState } from "luna.physics";
import { GlobalTransform } from "luna.scene";
import { Hierarchy } from "luna.core";
const n = %s;
const at = (e) => luna.registry.get(e, GlobalTransform).translation;
const vertices = blob("luna-physics-module::vertices");
const lowest = (e) => {
  const bytes = luna.registry.blob(e, vertices);
  const f = new Float32Array(bytes.buffer, bytes.byteOffset, bytes.length / 4);
  let low = Infinity;
  for (let i = 1; i < f.length; i += 3) low = Math.min(low, f[i]);
  return at(e)[1] + low;
};
let ragdollTop = -Infinity;
for (let c = luna.registry.get(n.ragdoll, Hierarchy).first_child; c; c = luna.registry.get(c, Hierarchy).next_sibling) {
  if (luna.registry.get(c, RagdollPart)) ragdollTop = Math.max(ragdollTop, at(c)[1]);
}
return {
  chain_tip_y: at(n.link4)[1],
  hinge: luna.registry.get(n.pivot, HingeJoint) !== undefined,
  walker: { ground_state: luna.registry.get(n.walker, CharacterState).ground_state, z: at(n.walker)[2] },
  cloth_lowest: lowest(n.cloth),
  rope_lowest: lowest(n.rope),
  car: luna.registry.get(n.car, VehicleState),
  ragdoll_top: ragdollTop,
};"""


def check_advanced_scene(bridge, named, gpu_hair=True):
    """Reads back every object of the advanced scene; fails unless each moves as it should."""
    got = run_eval(bridge, ADVANCED % json.dumps(named))
    found = {
        "chain_tip_y": round(got["chain_tip_y"], 2),
        "walker": {"ground": got["walker"]["ground_state"], "z": round(got["walker"]["z"], 2)},
        "cloth_lowest": round(got["cloth_lowest"], 2),
        "rope_lowest": round(got["rope_lowest"], 2),
        "car": {"speed": round(got["car"]["speed"], 2), "wheels": got["car"]["wheels_in_contact"]},
        "ragdoll_top": round(got["ragdoll_top"], 2),
    }
    if got["chain_tip_y"] > 3.5:
        raise RuntimeError(f"the chain did not swing down: {got}")
    if not got["hinge"]:
        raise RuntimeError(f"the pivot is no hinge: {got}")
    # Ground state 0 is on the ground.
    if got["walker"]["z"] > 9.3 or got["walker"]["ground_state"] != 0:
        raise RuntimeError(f"the character did not walk: {got}")
    if got["cloth_lowest"] > 2.95:
        raise RuntimeError(f"the cloth does not sag: {got}")
    if got["rope_lowest"] > 3.0:
        raise RuntimeError(f"the rope does not hang: {got}")
    if got["car"]["wheels_in_contact"] < 3 or abs(got["car"]["speed"]) < 0.5:
        raise RuntimeError(f"the car is not driving: {got}")
    # The parts' centers; a standing ragdoll's chest is well above a meter.
    if got["ragdoll_top"] > 1.0:
        raise RuntimeError(f"the ragdoll is still standing: {got}")
    # The first ask starts reading the strands back from the GPU; they arrive frames later.
    bridge.invoke("physics_hair.get", {"entity": named["head"]})
    time.sleep(1)
    err, hair = bridge.invoke("physics_hair.get", {"entity": named["head"]})
    found["hair"] = {k: hair.get(k) for k in ("simulated", "frames", "lowest_tip", "reason")}
    if err or (gpu_hair and not (hair.get("simulated") and hair.get("lowest_tip", 9) < 1.6)):
        raise RuntimeError(f"the hair does not hang: {hair}")
    # The renderer draws the strands straight from the simulation's GPU buffer.
    err, stats = bridge.invoke("render.stats")
    found["strands"] = {k: stats.get(k) for k in ("strand_draws", "strand_segments")}
    if err or (gpu_hair and not stats.get("strand_draws")):
        raise RuntimeError(f"the renderer draws no strands: {stats}")
    # The cloth, rope, soft sphere and soft cube are dynamic meshes in the G-buffer.
    found["dynamic"] = {k: stats.get(k) for k in ("dynamic_meshes", "dynamic_triangles")}
    if stats.get("dynamic_meshes") != 4:
        raise RuntimeError(f"the renderer does not draw the 4 soft bodies as meshes: {stats}")
    return found


def look_at(bridge, eye, target):
    """Replaces the active camera with one at `eye` looking at `target`."""
    import math

    d = [t - e for t, e in zip(target, eye)]
    n = math.sqrt(sum(c * c for c in d))
    d = [c / n for c in d]
    yaw, pitch = math.atan2(-d[0], -d[2]), math.asin(d[1])
    sy, cy, sx, cx = math.sin(yaw / 2), math.cos(yaw / 2), math.sin(pitch / 2), math.cos(pitch / 2)
    pose = {"translation": eye, "rotation": [cy * sx, sy * cx, -sy * sx, cy * cx], "scale": [1, 1, 1]}
    run_eval(bridge, LOOK % json.dumps(pose))


# Replaces every camera with an active one; `%s` is the JSON of its Transform.
LOOK = """import { Camera } from "luna.renderer";
import { Transform } from "luna.scene";
for (const e of luna.registry.query(Camera)) luna.registry.despawn(e);
return luna.registry.spawn([[Transform, %s], [Camera, { fov_y: 0.9, near: 0.05, active: 1 }]]);"""


# Debug drawing for the hair close-up: body wireframes and the hair's rods and render strands,
# without the contacts, velocities and vehicle meters that crowd a close view.
HAIR_DEBUG = {"enabled": True, "contacts": False, "velocity": False, "constraints": False, "constraint_limits": False}


# Sets the given fields of the physics debug drawing settings on the `luna.physics` singleton and
# returns them all; `%s` is the JSON of the fields.
DEBUG = """import { PhysicsDebugSettings } from "luna.physics";
const physics = luna.registry.singleton("luna.physics");
luna.registry.set(physics, PhysicsDebugSettings, %s);
return luna.registry.get(physics, PhysicsDebugSettings);"""


def debug_draw(bridge, shot, screenshot=None, settings=None):
    """Turns physics debug drawing on (wireframe bodies, constraints, contacts), checks that the
    overlay drew batches and lines, saves a screenshot to `shot` (through `render.screenshot`
    unless a `screenshot(path)` is given) and turns it off again. `settings` replaces what is
    turned on."""
    settings = settings or {"enabled": True, "contacts": True, "velocity": True}
    body = run_eval(bridge, DEBUG % json.dumps(settings))
    if not body.get("enabled"):
        raise RuntimeError(f"PhysicsDebugSettings: {body}")
    deadline = time.time() + 20
    while True:
        err, stats = bridge.invoke("render.stats")
        drawn = {k: stats.get(k, 0) for k in ("debug_lines", "debug_batches", "debug_batch_draws")}
        if not err and drawn["debug_batch_draws"] > 0 and drawn["debug_lines"] > 0:
            break
        if err or stats.get("error") or time.time() > deadline:
            raise RuntimeError(f"no physics debug drawing in render.stats: {stats}")
        time.sleep(0.25)
    shot = Path(shot).resolve()
    if screenshot:
        screenshot(shot)
    else:
        err, body = bridge.invoke("render.screenshot", {"path": str(shot)})
        if err:
            raise RuntimeError(f"render.screenshot: {body}")
    run_eval(bridge, DEBUG % json.dumps({"enabled": False}))
    return {**drawn, "screenshot": str(shot)}


EVAL_READ = """import { Transform } from "luna.scene";
return luna.registry.get(%d, Transform).translation;"""


def check_eval(bridge):
    """One step through `script.eval`, as an agent scripts the engine: spawn a body, let the
    engine step, read its position back."""
    body = spawn_body(bridge, {"kind": "sphere", "radius": 0.4}, [-6.0, 10.0, -2.0])

    def fallen():
        err, out = bridge.invoke("script.eval", {"code": EVAL_READ % body})
        if err:
            raise RuntimeError(f"script.eval: {out}")
        return out["value"][1] < 9.0, out["value"]

    position = wait_until("the body script.eval spawned falling", 10, fallen)
    return {"entity": body, "position": position}


def wait_until(what, timeout, probe):
    """Calls `probe` until it returns `(True, value)`; returns the value."""
    deadline = time.time() + timeout
    last = None
    while time.time() < deadline:
        last = probe()
        if last and last[0]:
            return last[1]
        time.sleep(0.1)
    raise RuntimeError(f"{what} within {timeout} s; last: {last}")


def panel_widgets(bridge):
    """The UI panel's widgets by name, from the `demo.ui` singleton."""
    code = 'import { DemoUi } from "demo.ui";\nreturn luna.registry.get(luna.registry.singleton("demo.ui"), DemoUi);'
    return run_eval(bridge, code)


def show_panel(bridge, visible):
    """Shows or hides the UI panel through its `UiCanvas`."""
    panel = panel_widgets(bridge)["panel"]
    code = f'import {{ UiCanvas }} from "luna.ui";\nluna.registry.set({panel}, UiCanvas, {{ visible: {str(visible).lower()} }});'
    run_eval(bridge, code)


def check_panel_click(bridge, widgets):
    """Clicks the panel's button with `ui.input.click` and waits for its `pressed` event."""
    button = widgets["button"]
    err, body = bridge.invoke("ui.input.click", {"entity": button})
    if err:
        raise RuntimeError(f"ui.input.click: {body}")

    def pressed():
        events = run_eval(bridge, PRESSED % button)
        return bool(events), events

    events = wait_until("the button's pressed event", 10, pressed)
    if events[-1]["cause"] != "agent":
        raise RuntimeError(f"the press was not the agent's: {events}")
    return {"button": button, "pressed": len(events), "at": body["at"]}


# The `pressed` events of node `%d`, with their cause's name.
PRESSED = """import { UiEvent } from "luna.ui";
const events = luna.registry.events(UiEvent, 0);
const causes = ["pointer", "key", "text", "api", "accessibility", "agent"];
const out = [];
for (let i = 0; i < events.len; i++) {
  if (events.source(i) === %d && luna.registry.symbolName(events.kind(i)) === "pressed") {
    out.push({ frame: events.frame(i), cause: causes[events.cause(i)] });
  }
}
return out;"""


def check_platform_services(bridge):
    """Round-trips the system clipboard (text and a picture) and primary selection, sets
    cursors, a shape's picture and the IME with surrounding text on the real window, sees
    simulated gestures and a file drop arrive, launches the URI opener, and holds a simulated key
    until it is released."""

    def invoke(capability, args=None):
        err, body = bridge.invoke(capability, args)
        if err:
            raise RuntimeError(f"{capability}: {body}")
        return body

    report = {}
    for primary in (False, True):
        text = f"luna smoke {'primary' if primary else 'clipboard'} {os.getpid()}"
        invoke("platform.clipboard.set", {"text": text, "primary": primary})
        got = invoke("platform.clipboard.get", {"primary": primary})["text"]
        if got != text:
            raise RuntimeError(f"clipboard (primary={primary}) read back {got!r}, wrote {text!r}")
        report["primary" if primary else "clipboard"] = got
    image = {"width": 2, "height": 2, "rgba": [255, 0, 0, 255] * 4, "hotspot": [0, 0]}
    for cursor in ({"shape": "ibeam"}, {"image": image}, {"shape": "arrow"}):
        invoke("platform.cursor.set", cursor)
        time.sleep(0.1)
    # A shape's own picture on the window.
    invoke("platform.cursor_image.set", {"shape": "ibeam", "image": image})
    invoke("platform.cursor.set", {"shape": "ibeam"})
    time.sleep(0.1)
    shown = invoke("platform.get")["shown_cursor"]
    if "image" not in shown:
        raise RuntimeError(f"the ibeam's picture is not shown: {shown}")
    invoke("platform.cursor_image.set", {"shape": "ibeam", "image": None})
    invoke("platform.cursor.set", {"shape": "arrow"})
    report["shape_picture"] = "shown and cleared"

    picture = {"width": 2, "height": 1, "rgba": [255, 0, 0, 255, 0, 0, 255, 255]}
    invoke("platform.clipboard.set", {"image": picture})
    got = invoke("platform.clipboard.get", {"image": True})
    if got["image"] != picture or got["text"]:
        raise RuntimeError(f"the clipboard picture read back as {got}")
    report["clipboard_image"] = [picture["width"], picture["height"]]

    surrounding = {"text": "I tihnk", "cursor": 7, "anchor": 7}
    ime = {"enabled": True, "purpose": "text", "area": [200, 120, 2, 18], "surrounding": surrounding}
    invoke("platform.ime.set", ime)
    time.sleep(0.1)
    report["ime"] = invoke("platform.ime.get")
    if report["ime"]["surrounding"] != surrounding:
        raise RuntimeError(f"surrounding text not kept: {report['ime']}")
    invoke("platform.ime.set", {"enabled": False})

    # Gestures and a drop land in the input; agents read them from the recent events.
    invoke("platform.input.simulate", {"events": [
        {"type": "magnify_gesture", "x": 10, "y": 10, "factor": 1.25},
        {"type": "pan_gesture", "x": 10, "y": 10, "dx": 4, "dy": 0},
    ]})
    invoke("platform.drop.simulate", {"files": [{"name": "smoke.txt", "text": "dropped"}]})

    def arrived():
        kinds = {e["type"] for e in invoke("platform.input.get", {"recent": True})["recent"]}
        want = {"magnify_gesture", "pan_gesture", "files_dropped"}
        return want <= kinds, kinds

    report["recent_input"] = sorted(wait_until("gestures and the drop in the recent input", 5, arrived))

    # A scheme nothing handles: the opener runs and opens nothing.
    invoke("platform.uri.open", {"uri": "luna-smoke-no-handler:check"})
    err, body = bridge.invoke("platform.uri.open", {"uri": "not a uri"})
    if not err:
        raise RuntimeError(f"platform.uri.open took text that is no URI: {body}")
    report["open_uri"] = "launched; non-URIs rejected"

    def held():
        return "KeyQ" in invoke("platform.input.get")["keys"]

    invoke("platform.input.simulate", {"events": [{"type": "key", "key": "q", "code": "KeyQ", "pressed": True}]})
    deadline = time.time() + 5
    while not held() and time.time() < deadline:
        time.sleep(0.05)
    if not held():
        raise RuntimeError("a simulated key press never showed as held")
    invoke("platform.input.simulate", {"events": [{"type": "key", "key": "q", "code": "KeyQ", "pressed": False}]})
    time.sleep(0.2)
    if held():
        raise RuntimeError("a simulated key release did not release the key")
    report["simulated_key"] = "held and released"
    return report


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--features", default="", help="luna-demo features, e.g. vulkan")
    ap.add_argument("--out", default=str(ROOT / "target" / "demo-smoke"))
    ap.add_argument("--seconds", type=float, default=3.0, help="how long to let it render")
    args = ap.parse_args()

    build = ["cargo", "build", "--release", "-p", "luna-mcp", "-p", "luna-demo"]
    if args.features:
        build += ["--features", ",".join(f"luna-demo/{f}" for f in args.features.split(","))]
    subprocess.run(build, cwd=ROOT, check=True)
    release = ROOT / "target" / "release"
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    label = args.features.replace(",", "+") or "default"
    shot = (out / f"{label}.png").resolve()

    bridge = Bridge(str(release / "luna-mcp"))
    demo = None
    report = {"features": args.features or None}
    try:
        port = bridge.port()
        init = bridge.request(
            "initialize",
            {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "luna-demo-smoke", "version": "0"},
            },
        )
        bridge.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        report["server"] = init["serverInfo"]["name"]

        log = open(out / f"{label}.log", "w")
        env = dict(os.environ, LUNA_MCP_PORT=str(port))
        demo = subprocess.Popen(
            [str(release / "luna-demo")], env=env, stdout=log, stderr=subprocess.STDOUT
        )

        deadline = time.time() + 60
        while True:
            if demo.poll() is not None:
                raise RuntimeError(f"the demo exited early with {demo.returncode}")
            err, body = bridge.invoke("render.stats")
            if not err and body.get("frames", 0) > 0:
                break
            if time.time() > deadline:
                raise RuntimeError(f"no rendered frame through the bridge: {body}")
            time.sleep(0.25)
        found = bridge.request(
            "tools/call",
            {"name": "luna_search", "arguments": {"query": "drop a rigid body"}},
        )
        hits = [h["id"] for h in found["structuredContent"]["hits"]]
        report["search"] = hits[:3]
        if "doc:op.physics.drop_body" not in hits[:3]:
            raise RuntimeError(f"luna_search did not find the guide op.physics.drop_body: {hits}")
        drops = [
            {"shape": {"kind": "box", "half_extents": [0.6, 0.6, 0.6]}, "position": [0.0, 6.0, 0.0],
             "angular_velocity": [1.0, 2.0, 0.5]},
            {"shape": {"kind": "sphere", "radius": 0.7}, "position": [3.0, 8.0, 0.2]},
        ]
        for drop in drops:
            spawn_body(bridge, drop["shape"], drop["position"], angular=drop.get("angular_velocity", [0.0] * 3))
        time.sleep(args.seconds)

        err, physics = bridge.invoke("physics.stats")
        report["physics"] = physics
        if err or physics.get("bodies", 0) < 58:
            raise RuntimeError(f"physics.stats: {physics}")
        report["eval"] = check_eval(bridge)
        err, stats = bridge.invoke("render.stats")
        report["stats"] = stats
        if err or stats.get("error"):
            raise RuntimeError(f"render.stats: {stats}")
        err, body = bridge.invoke("render.screenshot", {"path": str(shot)})
        report["screenshot"] = body
        if err:
            raise RuntimeError(f"render.screenshot: {body}")
        report["non_sky_fraction"] = round(non_sky_fraction(shot), 3)
        if report["non_sky_fraction"] < 0.05:
            raise RuntimeError(f"the screenshot is (almost) only sky: {shot}")

        report["debug_draw"] = debug_draw(bridge, out / f"{label}-debug-draw.png")
        report["sphere"] = sphere_roundness(bridge, out / f"{label}-sphere.png")
        if abs(report["sphere"]["roundness"] - 1) > 0.03:
            raise RuntimeError(f"a ball straight ahead is not round on screen: {report['sphere']}")

        # The chain, character, soft bodies, car, ragdoll and hair, seen from the start, then the
        # soft bodies and the hair.
        named = build_advanced_scene(bridge)
        time.sleep(args.seconds)
        report["advanced"] = check_advanced_scene(bridge, named)
        for name, eye, target in [
            ("advanced", [0.0, 4.0, 17.0], [0.5, 1.5, 8.5]),
            ("soft", [-1.0, 3.8, 12.5], [-1.0, 1.6, 9.0]),
            ("hair", [1.5, 1.75, 11.6], [1.5, 1.5, 10.5]),
        ]:
            look_at(bridge, eye, target)
            time.sleep(0.5)
            path = (out / f"{label}-{name}.png").resolve()
            err, body = bridge.invoke("render.screenshot", {"path": str(path)})
            if err:
                raise RuntimeError(f"render.screenshot: {body}")
            report[f"{name}_screenshot"] = str(path)
        # Debug drawing of the hair: its simulated rods and render strands over it.
        report["hair_debug_draw"] = debug_draw(bridge, out / f"{label}-hair-debug-draw.png", settings=HAIR_DEBUG)

        report["platform_services"] = check_platform_services(bridge)
        report["ui_panel"] = check_panel_click(bridge, panel_widgets(bridge))

        err, body = bridge.invoke("platform.exit")
        report["exit"] = body
        report["exit_code"] = demo.wait(timeout=20)
        if report["exit_code"] != 0:
            raise RuntimeError(f"the demo exited with {report['exit_code']}")
        report["ok"] = True
    except Exception as e:  # noqa: BLE001 - every failure is reported the same way
        report["ok"] = False
        report["failure"] = str(e)
    finally:
        if demo and demo.poll() is None:
            demo.kill()
        bridge.close()
    print(json.dumps(report, indent=2))
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())

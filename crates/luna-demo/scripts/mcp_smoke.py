#!/usr/bin/env python3
"""Runs the native demo in a window and drives it through the MCP bridge like an agent would.

Starts `luna-mcp` on a free port, starts `luna-demo` pointed at it, then speaks MCP over the
bridge's stdio: `luna_search` for the body-dropping capability, `luna_invoke` of
`physics.body.create` (a box and a ball dropped into the scene), `render.stats`, `physics.stats`,
one step through `script.eval` (it spawns a body, the engine steps, a second eval reads the
body's position), `render.screenshot`, `physics.debug_draw.set` with a second screenshot, then builds the advanced
physics scene (`advanced_scene.json`: a jointed chain, a walking character, a cloth, a car, a
ragdoll and GPU hair), checks each object moves and screenshots it and the hair, round-trips the system clipboard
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

    ball = {"shape": {"kind": "sphere", "radius": 1.0}, "motion_type": "static", "position": [500.0, 44.0, 0.0]}
    err, body = bridge.invoke("physics.body.create", ball)
    if err:
        raise RuntimeError(f"physics.body.create: {body}")
    # Looking up at the ball keeps the far away ground out of the picture.
    look_at(bridge, [500.0, 40.0, 8.0], ball["position"])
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
    bridge.invoke("physics.body.remove", {"entity": body["entity"]})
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


SCENE = Path(__file__).resolve().parent / "advanced_scene.json"


def build_advanced_scene(bridge):
    """Runs the steps of advanced_scene.json through `luna_invoke`; returns the named entities."""
    named = {}
    for step in json.loads(SCENE.read_text())["steps"]:
        args = json.dumps(step["args"])
        for name, entity in named.items():
            args = args.replace(f'"${name}"', str(entity))
        err, body = bridge.invoke(step["call"], json.loads(args))
        if err:
            raise RuntimeError(f"{step['call']}: {body}")
        if "as" in step:
            named[step["as"]] = body["entity"]
    return named


def check_advanced_scene(bridge, named, gpu_hair=True):
    """Reads back every object of the advanced scene; fails unless each moves as it should."""
    found = {}
    err, link = bridge.invoke("physics.body.get", {"entity": named["link4"]})
    found["chain_tip_y"] = round(link["position"][1], 2)
    if err or link["position"][1] > 3.5:
        raise RuntimeError(f"the chain did not swing down: {link}")
    err, pivot = bridge.invoke("physics.constraint.get", {"entity": named["pivot"]})
    if err or pivot.get("type") != "hinge":
        raise RuntimeError(f"physics.constraint.get: {pivot}")
    err, walker = bridge.invoke("physics.character.get", {"entity": named["walker"]})
    found["walker"] = {"ground": walker.get("ground_state"), "z": round(walker["position"][2], 2)}
    if err or walker["position"][2] > 9.3 or walker.get("ground_state") != "on_ground":
        raise RuntimeError(f"the character did not walk: {walker}")
    err, cloth = bridge.invoke("physics.soft.get", {"entity": named["cloth"]})
    found["cloth_lowest"] = round(cloth["lowest"], 2)
    if err or cloth["lowest"] > 2.95:
        raise RuntimeError(f"the cloth does not sag: {cloth}")
    err, rope = bridge.invoke("physics.soft.get", {"entity": named["rope"]})
    found["rope_lowest"] = round(rope["lowest"], 2)
    if err or rope["lowest"] > 3.0:
        raise RuntimeError(f"the rope does not hang: {rope}")
    err, car = bridge.invoke("physics.vehicle.get", {"entity": named["car"]})
    found["car"] = {"speed": round(car["speed"], 2), "wheels": car["wheels_in_contact"]}
    if err or car["wheels_in_contact"] < 3 or abs(car["speed"]) < 0.5:
        raise RuntimeError(f"the car is not driving: {car}")
    err, doll = bridge.invoke("physics.ragdoll.get", {"entity": named["ragdoll"]})
    found["ragdoll_top"] = round(doll["bounds_max"][1], 2)
    if err or doll["bounds_max"][1] > 1.2:
        raise RuntimeError(f"the ragdoll is still standing: {doll}")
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

    err, cams = bridge.invoke("ecs.query", {"components": ["luna-renderer::Camera"]})
    for e in cams.get("entities", []):
        bridge.invoke("ecs.despawn", {"entity": e})
    d = [t - e for t, e in zip(target, eye)]
    n = math.sqrt(sum(c * c for c in d))
    d = [c / n for c in d]
    yaw, pitch = math.atan2(-d[0], -d[2]), math.asin(d[1])
    sy, cy, sx, cx = math.sin(yaw / 2), math.cos(yaw / 2), math.sin(pitch / 2), math.cos(pitch / 2)
    camera = {
        "luna-scene::Transform": {"translation": eye, "rotation": [cy * sx, sy * cx, -sy * sx, cy * cx], "scale": [1, 1, 1]},
        "luna-renderer::Camera": {"fov_y": 0.9, "near": 0.05, "active": 1},
    }
    err, body = bridge.invoke("ecs.spawn", {"components": camera})
    if err:
        raise RuntimeError(f"ecs.spawn camera: {body}")


# Debug drawing for the hair close-up: body wireframes and the hair's rods and render strands,
# without the contacts, velocities and vehicle meters that crowd a close view.
HAIR_DEBUG = {"enabled": True, "contacts": False, "velocity": False, "constraints": False, "constraint_limits": False}


def debug_draw(bridge, shot, screenshot=None, settings=None):
    """Turns physics debug drawing on (wireframe bodies, constraints, contacts), checks that the
    overlay drew batches and lines, saves a screenshot to `shot` (through `render.screenshot`
    unless a `screenshot(path)` is given) and turns it off again. `settings` replaces what is
    turned on."""
    settings = settings or {"enabled": True, "contacts": True, "velocity": True}
    err, body = bridge.invoke("physics.debug_draw.set", settings)
    if err or not body.get("enabled"):
        raise RuntimeError(f"physics.debug_draw.set: {body}")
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
    err, body = bridge.invoke("physics.debug_draw.set", {"enabled": False})
    if err:
        raise RuntimeError(f"physics.debug_draw.set: {body}")
    return {**drawn, "screenshot": str(shot)}


EVAL_SPAWN = """const { entity } = luna.invoke("physics.body.create",
  { shape: { kind: "sphere", radius: 0.4 }, position: [-6, 10, -2] });
console.log("spawned", entity);
return entity;"""

EVAL_READ = """import { Transform } from "luna.scene";
return luna.world.get(%d, Transform).translation;"""


def check_eval(bridge):
    """One step through `script.eval`, as an agent scripts the engine: spawn a body, let the
    engine step, read its position back."""
    # Creating a body changes the engine: the eval asks for the physics area by name.
    err, out = bridge.invoke("script.eval", {"code": EVAL_SPAWN, "grants": {"invoke": ["physics"]}})
    if err:
        raise RuntimeError(f"script.eval: {out}")
    body = out["value"]
    if out["logs"] != [f"spawned {body}"]:
        raise RuntimeError(f"script.eval logs: {out}")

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
    err, body = bridge.invoke("ecs.singleton.get", {"name": "demo.ui"})
    if err:
        raise RuntimeError(f"ecs.singleton.get demo.ui: {body}")
    return body["components"]["luna-demo::DemoUi"]


def show_panel(bridge, visible):
    """Shows or hides the UI panel with `ui.set`."""
    change = {"entity": panel_widgets(bridge)["panel"], "components": {"UiCanvas": {"visible": visible}}}
    err, body = bridge.invoke("ui.set", change)
    if err:
        raise RuntimeError(f"ui.set: {body}")


def check_panel_click(bridge, widgets):
    """Clicks the panel's button with `ui.input.click` and waits for its `pressed` event."""
    button = widgets["button"]
    err, body = bridge.invoke("ui.input.click", {"entity": button})
    if err:
        raise RuntimeError(f"ui.input.click: {body}")

    def pressed():
        err, read = bridge.invoke("ui.event.read", {"kinds": ["pressed"], "source": button})
        events = [] if err else read["events"]
        return bool(events), events

    events = wait_until("the button's pressed event", 10, pressed)
    if events[-1]["cause"] != "agent":
        raise RuntimeError(f"the press was not the agent's: {events}")
    return {"button": button, "pressed": len(events), "at": body["at"]}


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
            {"name": "luna_search", "arguments": {"query": "drop a rigid body", "kind": "capability"}},
        )
        hits = [h["id"] for h in found["structuredContent"]["hits"]]
        report["search"] = hits[:3]
        if "physics.body.create" not in hits[:3]:
            raise RuntimeError(f"luna_search did not find physics.body.create: {hits}")
        drops = [
            {"shape": {"kind": "box", "half_extents": [0.6, 0.6, 0.6]}, "position": [0.0, 6.0, 0.0],
             "angular_velocity": [1.0, 2.0, 0.5]},
            {"shape": {"kind": "sphere", "radius": 0.7}, "position": [3.0, 8.0, 0.2]},
        ]
        for drop in drops:
            err, body = bridge.invoke("physics.body.create", drop)
            if err:
                raise RuntimeError(f"physics.body.create: {body}")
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

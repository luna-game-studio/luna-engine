#!/usr/bin/env python3
"""Runs the web demo in headless Chrome with hardware WebGPU and drives it through the MCP bridge.

Builds the wasm demo (`build_web.sh`) and `luna-mcp`, serves `crates/luna-demo/web` on a free
localhost port, starts the bridge, opens the page in headless Chrome through `agent-browser`
(hardware Vulkan, not SwiftShader), then speaks MCP over the bridge's stdio: waits for frames on
the WebGPU backend, drops a box with `physics.body.create` and follows it down with
`physics.ray.cast`, reads `physics.stats` and `render.stats`, searches the page's own docs
(`luna_search` through `docs.search`, `docs.get`), renames the page with
`platform.title.set`, drives the hidden text field (IME focus, inputmode, a composition, a paste, a
forwarded key, the CSS cursor, surrounding text with an autocorrection, Ctrl + wheel zoom, a dropped file, a
pasted picture, a copy event, `window.open`, a shape's picture as cursor), saves a browser screenshot (into `target/browser-smoke/`) and a second one
with `physics.debug_draw.set` on, then opens the
page again with a WebGPU adapter request that never finishes and waits for `render.stats` to report
that the renderer gave up on the device while physics keeps stepping. Fails unless all of that
worked and the screenshot shows more than sky. In between it builds the advanced physics scene
(`advanced_scene.json`: chain, character, cloth, car, ragdoll, GPU hair), checks each object
moves and screenshots it and the hair.

    python3 crates/luna-demo/scripts/browser_smoke.py [--skip-build] [--out target/browser-smoke]

Needs `agent-browser` (with its Chrome), the wasm32 target, a matching `wasm-bindgen` CLI, a
Vulkan driver and Pillow.
"""

import argparse
import functools
import http.server
import json
import os
import subprocess
import sys
import threading
import time
from pathlib import Path

from mcp_smoke import (
    ROOT,
    Bridge,
    build_advanced_scene,
    check_advanced_scene,
    HAIR_DEBUG,
    debug_draw,
    look_at,
    non_sky_fraction,
    sphere_roundness,
)

WEB = ROOT / "crates" / "luna-demo" / "web"
# Hardware WebGPU in headless Chrome on Linux: Vulkan through ANGLE and Dawn, no GPU blocklist.
CHROME_ARGS = ",".join(
    [
        "--no-sandbox",
        "--enable-unsafe-webgpu",
        "--enable-features=Vulkan",
        "--use-vulkan=native",
        "--use-angle=vulkan",
        "--use-webgpu-adapter=default",
        "--ignore-gpu-blocklist",
    ]
)
TITLE = "luna browser smoke"


class QuietHandler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


def serve(directory):
    """Serves `directory` on a free localhost port from a thread; returns the server."""
    handler = functools.partial(QuietHandler, directory=str(directory))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


class Browser:
    def __init__(self, name, args, init_script=None):
        self.session = f"luna-browser-smoke-{name}-{os.getpid()}"
        self.options = ["--session", self.session, "--args", args]
        if init_script:
            self.options += ["--init-script", str(init_script)]

    def run(self, *command, timeout=60):
        out = subprocess.run(
            ["agent-browser", *self.options, *command],
            capture_output=True,
            text=True,
            timeout=timeout,
        )
        if out.returncode != 0:
            raise RuntimeError(f"agent-browser {command[0]}: {out.stderr.strip() or out.stdout.strip()}")
        return out.stdout.strip()

    def close(self):
        subprocess.run(["agent-browser", "--session", self.session, "close"], capture_output=True)


def wait_for(what, timeout, probe):
    """Calls `probe` until it returns `(True, value)`; returns the value."""
    deadline = time.time() + timeout
    last = None
    while time.time() < deadline:
        last = probe()
        if last and last[0]:
            return last[1]
        time.sleep(0.25)
    raise RuntimeError(f"{what} within {timeout} s; last: {last}")


def check_text_bridge(bridge, browser):
    """Drives the hidden text field the way an IME, a paste and a key press would, and checks the
    engine sees it: focus follows `platform.ime.set`, the virtual keyboard sets `inputmode`, a
    composition shows as preedit, a paste fills the clipboard, a key on the field is held, and
    `platform.cursor.set` sets the canvas's CSS cursor."""

    def js(code):
        return browser.run("eval", code).strip().strip('"')

    def invoke(capability, args=None):
        err, body = bridge.invoke(capability, args)
        if err:
            raise RuntimeError(f"{capability}: {body}")
        return body

    field = "document.getElementById('luna-text-input')"
    invoke("platform.ime.set", {"enabled": True, "purpose": "email", "area": [200, 120, 2, 18]})
    wait_for(
        "the text field focused by platform.ime.set",
        5,
        lambda: (js("document.activeElement && document.activeElement.id") == "luna-text-input", None),
    )
    invoke("platform.virtual_keyboard.set", {"visible": True, "purpose": "email"})
    mode = wait_for(
        "inputmode email",
        5,
        lambda: (lambda m: (m == "email", m))(js(f"{field}.getAttribute('inputmode')")),
    )

    js(
        f"(() => {{ const f = {field};"
        " f.dispatchEvent(new CompositionEvent('compositionstart', {data: ''}));"
        " f.value = 'ni'; f.setSelectionRange(2, 2);"
        " f.dispatchEvent(new InputEvent('input', {data: 'ni', isComposing: true}));"
        " return 1; })()"
    )
    preedit = wait_for(
        "the composition as preedit",
        5,
        lambda: (lambda p: (p == {"text": "ni", "cursor": [2, 2]}, p))(invoke("platform.ime.get")["preedit"]),
    )
    js(f"{field}.dispatchEvent(new CompositionEvent('compositionend', {{data: '你'}})) && 1")
    wait_for("the composition ending", 5, lambda: (invoke("platform.ime.get")["preedit"] is None, None))

    js(
        "(() => { const d = new DataTransfer(); d.setData('text/plain', 'pasted in chrome');"
        f" {field}.dispatchEvent(new ClipboardEvent('paste', {{clipboardData: d, bubbles: true}}));"
        " return 1; })()"
    )
    pasted = invoke("platform.clipboard.get")["text"]
    if pasted != "pasted in chrome":
        raise RuntimeError(f"a paste event did not reach the clipboard: {pasted!r}")

    key = "{key: 'w', code: 'KeyW', bubbles: true, cancelable: true}"
    js(f"{field}.dispatchEvent(new KeyboardEvent('keydown', {key})) || 1")
    wait_for("W held through the text field", 5, lambda: ("KeyW" in invoke("platform.input.get")["keys"], None))
    js(f"{field}.dispatchEvent(new KeyboardEvent('keyup', {key})) || 1")
    wait_for("W released", 5, lambda: ("KeyW" not in invoke("platform.input.get")["keys"], None))

    invoke("platform.cursor.set", {"shape": "ibeam"})
    css = wait_for(
        "the text cursor on the canvas",
        5,
        lambda: (lambda c: (c == "text", c))(js("getComputedStyle(document.getElementById('luna-canvas')).cursor")),
    )

    report = {"inputmode": mode, "preedit": preedit, "pasted": pasted, "cursor": css}
    report.update(check_bridge_ii(bridge, browser, js, invoke, field))

    invoke("platform.virtual_keyboard.set", {"visible": False})
    invoke("platform.ime.set", {"enabled": False})
    wait_for(
        "focus back on the canvas",
        5,
        lambda: (js("document.activeElement && document.activeElement.id") == "luna-canvas", None),
    )
    invoke("platform.cursor.set", {"shape": "arrow"})
    return report


def check_bridge_ii(bridge, browser, js, invoke, field):
    """Surrounding text in the field and an autocorrection in it, Ctrl + wheel zoom, a dropped
    file, a pasted picture, a copy event writing the offered copy text, open-URI through
    `window.open` and a shape's own picture as the canvas cursor. Expects the IME enabled."""

    def recent(match):
        return [e for e in invoke("platform.input.get", {"recent": True})["recent"] if match(e)]

    surrounding = {"text": "I tihnk", "cursor": 7, "anchor": 7}
    invoke("platform.ime.set", {"enabled": True, "surrounding": surrounding})
    wait_for(
        "the surrounding text in the field",
        5,
        lambda: (lambda v: (v == "I tihnk 7", v))(js(f"{field}.value + ' ' + {field}.selectionStart")),
    )
    js(
        f"(() => {{ const f = {field}; f.value = 'I think'; f.setSelectionRange(7, 7);"
        " f.dispatchEvent(new InputEvent('input', {inputType: 'insertReplacementText', data: 'think'}));"
        " return 1; })()"
    )
    edit = {"type": "ime", "ime": "delete_surrounding", "before_bytes": 4, "after_bytes": 0}
    commit = {"type": "ime", "ime": "commit", "text": "hink"}
    wait_for(
        "the autocorrection as delete-surrounding and commit",
        5,
        lambda: (lambda r: (r[-2:] == [edit, commit], r))(recent(lambda e: e["type"] == "ime")),
    )
    invoke("platform.ime.set", {"enabled": True, "surrounding": None})

    canvas = "document.getElementById('luna-canvas')"
    js(
        f"{canvas}.dispatchEvent(new WheelEvent('wheel', {{deltaY: -100 * Math.log(1.25), ctrlKey: true,"
        " clientX: 100, clientY: 100, bubbles: true, cancelable: true})) || 1"
    )
    zoom = wait_for(
        "Ctrl + wheel as a magnify gesture",
        5,
        lambda: (lambda r: (bool(r), r))(recent(lambda e: e["type"] == "magnify_gesture")),
    )[-1]
    if abs(zoom["factor"] - 1.25) > 1e-3:
        raise RuntimeError(f"Ctrl + wheel zoomed by {zoom}")

    js(
        "(() => { const d = new DataTransfer();"
        " d.items.add(new File(['dropped in chrome'], 'smoke.txt', {type: 'text/plain'}));"
        f" {canvas}.dispatchEvent(new DragEvent('drop', {{dataTransfer: d, bubbles: true, cancelable: true}}));"
        " return 1; })()"
    )
    wait_for(
        "the dropped file",
        5,
        lambda: (lambda r: (bool(r), r))(
            recent(lambda e: e["type"] == "files_dropped" and e["paths"] == ["smoke.txt"])
        ),
    )

    js(
        "(async () => { const c = new OffscreenCanvas(2, 1); const g = c.getContext('2d');"
        " g.fillStyle = 'rgb(255, 0, 0)'; g.fillRect(0, 0, 2, 1);"
        " const png = await c.convertToBlob(); const d = new DataTransfer();"
        " d.items.add(new File([png], 'pixel.png', {type: 'image/png'}));"
        f" {field}.dispatchEvent(new ClipboardEvent('paste', {{clipboardData: d, bubbles: true}}));"
        " return 1; })()"
    )
    picture = wait_for(
        "the pasted picture on the clipboard",
        5,
        lambda: (lambda i: (bool(i), i))(invoke("platform.clipboard.get", {"image": True})["image"]),
    )
    if (picture["width"], picture["height"], picture["rgba"][:4]) != (2, 1, [255, 0, 0, 255]):
        raise RuntimeError(f"the pasted picture decoded as {picture}")

    invoke("platform.copy_text.set", {"text": "copied in the event"})
    written = js(
        "(() => { const d = new DataTransfer();"
        " document.dispatchEvent(new ClipboardEvent('copy', {clipboardData: d, bubbles: true, cancelable: true}));"
        " return d.getData('text/plain'); })()"
    )
    if written != "copied in the event":
        raise RuntimeError(f"the copy event wrote {written!r}")
    if invoke("platform.clipboard.get")["text"] != written:
        raise RuntimeError("the copy event did not update the clipboard")
    invoke("platform.copy_text.set", {"text": None})

    js("(() => { window.lunaOpened = []; window.open = (u) => { window.lunaOpened.push(u); return null; }; return 1; })()")
    invoke("platform.uri.open", {"uri": "https://example.com/luna"})
    opened = js("window.lunaOpened.join(' ')")
    if opened != "https://example.com/luna":
        raise RuntimeError(f"window.open got {opened!r}")

    pixel = {"width": 2, "height": 2, "rgba": [0, 0, 255, 255] * 4, "hotspot": [0, 0]}
    invoke("platform.cursor_image.set", {"shape": "ibeam", "image": pixel})
    invoke("platform.cursor.set", {"shape": "ibeam"})
    shape_css = wait_for(
        "the ibeam's picture as the canvas cursor",
        5,
        lambda: (lambda c: (c.startswith("url("), c))(js(f"getComputedStyle({canvas}).cursor")),
    )
    invoke("platform.cursor_image.set", {"shape": "ibeam", "image": None})
    return {
        "autocorrection": [edit, commit],
        "zoom": round(zoom["factor"], 3),
        "dropped": "smoke.txt",
        "pasted_picture": [picture["width"], picture["height"]],
        "copied": written,
        "opened": opened,
        "shape_cursor": shape_css[:40],
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(ROOT / "target" / "browser-smoke"))
    ap.add_argument("--skip-build", action="store_true", help="use the existing web/pkg and luna-mcp")
    ap.add_argument("--chrome-args", default=CHROME_ARGS, help="comma-separated Chrome flags")
    args = ap.parse_args()

    if not args.skip_build:
        subprocess.run([str(ROOT / "crates/luna-demo/scripts/build_web.sh")], cwd=ROOT, check=True)
        subprocess.run(["cargo", "build", "--release", "-p", "luna-mcp"], cwd=ROOT, check=True)
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    shot = (out / "chrome-webgpu.png").resolve()

    server = serve(WEB)
    bridge = Bridge(str(ROOT / "target" / "release" / "luna-mcp"))
    browser = Browser("webgpu", args.chrome_args)
    # A page whose WebGPU adapter request never finishes, as on browsers that never yield a GPU.
    hang = out / "hang-request-adapter.js"
    hang.write_text("if (navigator.gpu) navigator.gpu.requestAdapter = () => new Promise(() => {});\n")
    no_gpu = Browser("no-gpu", args.chrome_args, hang)
    report = {}
    try:
        port = bridge.port()
        bridge.request(
            "initialize",
            {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "luna-browser-smoke", "version": "0"},
            },
        )
        bridge.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        url = f"http://127.0.0.1:{server.server_address[1]}/?luna_mcp={port}"
        report["url"] = url
        browser.run("open", url)

        def rendering():
            err, stats = bridge.invoke("render.stats")
            ok = not err and stats.get("backend") == "WebGpu" and stats.get("frames", 0) > 10
            return ok, stats

        stats = wait_for("frames on the WebGPU backend through the bridge", 60, rendering)
        report["adapter"] = stats.get("adapter")

        drop = {"shape": {"kind": "box", "half_extents": [0.6, 0.6, 0.6]}, "position": [30.0, 12.0, 30.0]}
        err, body = bridge.invoke("physics.body.create", drop)
        if err:
            raise RuntimeError(f"physics.body.create: {body}")
        dropped = body["entity"]
        ray = {"origin": [30.0, 40.0, 30.0], "direction": [0.0, -1.0, 0.0]}

        def box_top():
            """Height of the dropped box's top under the ray, or None."""
            err, hit = bridge.invoke("physics.ray.cast", ray)
            if err or not hit.get("hit") or hit.get("entity") != dropped:
                return None
            return hit["point"][1]

        def under_ray():
            y = box_top()
            return y is not None, y

        def landed():
            # The ground's top is at y = 0, so the resting box's top is at 1.2.
            y = box_top()
            return y is not None and y < 1.5, y

        start_y = wait_for("the dropped box under the ray", 10, under_ray)
        landed_y = wait_for("the box falling onto the ground", 15, landed)
        report["box_top_y"] = [round(start_y, 2), round(landed_y, 2)]

        # The scene's 56 bodies and the dropped box.
        err, physics = bridge.invoke("physics.stats")
        report["physics"] = physics
        if err or physics.get("bodies", 0) != 57 or physics.get("steps", 0) == 0:
            raise RuntimeError(f"physics.stats: {physics}")

        # The page's engine answers doc questions itself: luna_search runs its docs.search.
        found = bridge.request(
            "tools/call",
            {"name": "luna_search", "arguments": {"query": "drop a rigid body", "kind": "capability"}},
        )
        hits = [h["id"] for h in found["structuredContent"]["hits"]]
        report["docs_search"] = hits[:3]
        if "physics.body.create" not in hits[:3]:
            raise RuntimeError(f"docs.search in the page did not find physics.body.create: {hits}")
        err, doc = bridge.invoke("docs.get", {"id": "op.render.deferred"})
        if err or doc.get("module") != "luna.renderer":
            raise RuntimeError(f"docs.get in the page: {doc}")

        err, stats = bridge.invoke("render.stats")
        report["render"] = {k: stats.get(k) for k in ("backend", "adapter", "bindless", "frames", "frame_ms", "width", "height", "instances", "error")}
        if err or stats.get("error") or stats.get("backend") != "WebGpu":
            raise RuntimeError(f"render.stats: {stats}")

        err, body = bridge.invoke("platform.title.set", {"title": TITLE})
        title = browser.run("get", "title")
        report["title"] = title
        if err or title != TITLE:
            raise RuntimeError(f"platform.title.set: {body}; document.title is {title!r}")
        report["text_bridge"] = check_text_bridge(bridge, browser)

        browser.run("screenshot", str(shot))
        report["screenshot"] = str(shot)
        report["non_sky_fraction"] = round(non_sky_fraction(shot), 3)
        if report["non_sky_fraction"] < 0.05:
            raise RuntimeError(f"the screenshot is (almost) only sky: {shot}")
        report["debug_draw"] = debug_draw(
            bridge,
            shot.with_name(shot.stem + "-debug-draw.png"),
            lambda path: browser.run("screenshot", str(path)),
        )

        # Square pixels: canvas, surface and camera agree on the aspect ratio.
        report["sphere"] = sphere_roundness(
            bridge, out / "chrome-webgpu-sphere.png", lambda path: browser.run("screenshot", str(path))
        )
        if abs(report["sphere"]["roundness"] - 1) > 0.03:
            raise RuntimeError(f"a ball straight ahead is not round on screen: {report['sphere']}")

        # The chain, character, soft bodies, car, ragdoll and GPU hair (read back
        # asynchronously).
        named = build_advanced_scene(bridge)
        time.sleep(4)
        report["advanced"] = check_advanced_scene(bridge, named)
        for name, eye, target in [
            ("advanced", [0.0, 4.0, 17.0], [0.5, 1.5, 8.5]),
            ("soft", [-1.0, 3.8, 12.5], [-1.0, 1.6, 9.0]),
            ("hair", [1.5, 1.75, 11.6], [1.5, 1.5, 10.5]),
        ]:
            look_at(bridge, eye, target)
            time.sleep(1)
            path = (out / f"chrome-webgpu-{name}.png").resolve()
            browser.run("screenshot", str(path))
            report[f"{name}_screenshot"] = str(path)
        report["hair_debug_draw"] = debug_draw(
            bridge,
            out / "chrome-webgpu-hair-debug-draw.png",
            lambda path: browser.run("screenshot", str(path)),
            HAIR_DEBUG,
        )
        browser.close()

        # Without a GPU the renderer gives up waiting with an error; the rest keeps running.
        no_gpu.run("open", url)

        def gave_up():
            err, stats = bridge.invoke("render.stats")
            return not err and "no GPU device" in (stats.get("error") or ""), stats

        stats = wait_for("the renderer giving up on the device", 30, gave_up)
        report["no_gpu"] = {"backend": stats.get("backend"), "error": stats.get("error")}
        err, physics = bridge.invoke("physics.stats")
        if err or physics.get("steps", 0) == 0:
            raise RuntimeError(f"physics without a GPU: {physics}")
        report["no_gpu"]["physics_steps"] = physics["steps"]
        report["ok"] = True
    except Exception as e:  # noqa: BLE001 - every failure is reported the same way
        report["ok"] = False
        report["failure"] = str(e)
        try:
            report["console"] = browser.run("console")[-2000:]
        except Exception:  # noqa: BLE001
            pass
    finally:
        browser.close()
        no_gpu.close()
        bridge.close()
        server.shutdown()
    print(json.dumps(report, indent=2))
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())

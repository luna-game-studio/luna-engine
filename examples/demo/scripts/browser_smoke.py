#!/usr/bin/env python3
"""Runs the web demo in Chrome with hardware WebGPU and drives it through the MCP bridge.

Builds the wasm demo (`build_web.sh`) and `luna-mcp`, serves `examples/demo/web` on a free
localhost port, starts the bridge, opens the page in Chrome through `agent-browser` (hardware
Vulkan, not SwiftShader; in a window when there is a display, since headless Chrome draws no
WebGPU canvas into a screenshot; `--headless` forces it, and runs every check before the first
screenshot) and reports the page's WebGPU adapter, then speaks MCP
over the bridge's stdio: waits for frames on
the WebGPU backend, drops a box and follows it down with raycasts (`script.eval` spawning a
`RigidBody` and calling `luna.physics.query.v1`), reads `physics.stats` and `render.stats`
(failing on its `error`, where the browser's WebGPU validation errors land),
checks the page runs from its web pack (`asset.list`: the main scene and its assets are the
pack's and loaded),
searches the page's own docs
(`luna_search` through `docs.search`, `docs.get`), checks the linked counter and jump modules
are listed with `build: linked` and run, checks the example counter script module runs on
the browser backend in its script realm, compiled from the library linked in (pruned globals,
reload, a fault at its TypeScript line,
the 100k-row timing gate, `i18n.text` in a script module giving the Rust result), checks the typed tier (the typed functions of the counter, the orbit,
`game.combat`, the gate and the heap fixture compiled by the page as WebAssembly: their tests, the
orbit's snapshot hash and the heap fixture's rows against the interpreted run and the library
linked into the module, and the 100k-row system and the heap fixture within 1.5 times that
library's; and a page that refuses the WebAssembly, which runs them interpreted and says
why), performs one step through `script.eval` (spawns a body, lets the page
step, reads the body's position), renames the page with
`platform.title.set`, drives the hidden text field (IME focus, inputmode, a composition, a paste, a
forwarded key, the CSS cursor, surrounding text with an autocorrection, Ctrl + wheel zoom, a dropped file, a
pasted picture, a copy event, `window.open`, a shape's picture as cursor), checks the demo's UI
panel (its button's pixels, a `ui.input.click` press, real CDP keys, an `Input.imeSetComposition`
composition and a Ctrl+V paste into its line edit), saves a browser screenshot (into `target/browser-smoke/`) and a second one
with physics debug drawing on, then opens the
page again with a WebGPU adapter request that never finishes and waits for `render.stats` to report
that the renderer gave up on the device while physics keeps stepping. Fails unless all of that
worked and the screenshot shows more than sky. In between it builds the advanced physics scene
(`advanced_scene.ts`: chain, character, cloth, car, ragdoll, GPU hair), checks each object
moves and screenshots it and the hair, then reads `render.stats` again for an error the advanced
scene's pipelines raised.

    python3 examples/demo/scripts/browser_smoke.py [--skip-build] [--out target/browser-smoke]

`--script-only` runs the script checks alone and waits for no rendered frame, so with `--headless`
it needs no window and no GPU.

Needs `agent-browser` (with its Chrome), the wasm32 target, a matching `wasm-bindgen` CLI, a
Vulkan driver and Pillow.
"""

import argparse
import base64
import functools
import http.server
import json
import os
import re
import socket
import subprocess
import sys
import threading
import time
import urllib.parse
from pathlib import Path

from mcp_smoke import (
    ROOT,
    Bridge,
    build_advanced_scene,
    check_advanced_scene,
    check_panel_click,
    HAIR_DEBUG,
    debug_draw,
    look_at,
    non_sky_fraction,
    panel_widgets,
    run_eval,
    show_panel,
    spawn_body,
    sphere_roundness,
)

WEB = ROOT / "examples" / "demo" / "web"
# Hardware WebGPU in Chrome on Linux: Vulkan through ANGLE and Dawn, no GPU blocklist. Without
# VulkanFromANGLE a headed window composites the WebGPU canvas as black. agent-browser splits its
# --args at commas, so each feature has a flag of its own; it merges them into one list.
CHROME_ARGS = ",".join(
    [
        "--no-sandbox",
        "--enable-unsafe-webgpu",
        "--enable-features=Vulkan",
        "--enable-features=VulkanFromANGLE",
        "--enable-features=DefaultANGLEVulkan",
        "--use-vulkan=native",
        "--use-angle=vulkan",
        "--use-webgpu-adapter=default",
        "--ignore-gpu-blocklist",
        # A browser window behind others keeps drawing frames (the engine answers in frames).
        "--disable-background-timer-throttling",
        "--disable-renderer-backgrounding",
        "--disable-backgrounding-occluded-windows",
        # Chrome's own log goes to a stderr pipe agent-browser never reads: once 64 KiB of WebGPU
        # errors fill it, the page's main thread blocks writing the next line and the page freezes.
        "--log-level=3",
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
    def __init__(self, name, args, headed, init_script=None):
        # agent-browser splits `args` at commas and newlines. Whatever a flag's own comma cuts off
        # reaches Chrome as a page to open: a second tab, in front, which hides the page and
        # stops its frames.
        stray = [a for a in re.split(r"[,\n]", args) if a and not a.startswith("-")]
        if stray:
            raise ValueError(f"Chrome flags with a comma inside: {stray} would open as pages; give each value a flag of its own")
        self.session = f"luna-browser-smoke-{name}-{os.getpid()}"
        self._cdp = None
        self.options = ["--session", self.session, "--args", args]
        if headed:
            self.options.append("--headed")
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
        if command[0] == "open":
            self.page = command[1].split("?")[0]
        return out.stdout.strip()

    def cdp(self):
        """A CDP client on the opened page, kept until `close`. It emulates focus: a screenshot
        leaves a headed window's page hidden otherwise, which stops its frames (and the engine
        answers in frames)."""
        if self._cdp is None:
            self._cdp = Cdp(self.run("get", "cdp-url"), self.page)
            self._cdp.call("Emulation.setFocusEmulationEnabled", {"enabled": True})
        return self._cdp

    def screenshot(self, path):
        """Saves the page as a PNG at `path`."""
        png = self.cdp().call("Page.captureScreenshot", {"format": "png"})["data"]
        Path(path).write_bytes(base64.b64decode(png))

    def close(self):
        if self._cdp is not None:
            self._cdp.close()
            self._cdp = None
        subprocess.run(["agent-browser", "--session", self.session, "close"], capture_output=True)


class Cdp:
    """A Chrome DevTools Protocol client over the browser's WebSocket (the standard library has
    no WebSocket client), attached to the page at `url_prefix`."""

    def __init__(self, ws_url, url_prefix):
        u = urllib.parse.urlparse(ws_url)
        self.sock = socket.create_connection((u.hostname, u.port), timeout=10)
        key = base64.b64encode(os.urandom(16)).decode()
        self.sock.sendall(
            (
                f"GET {u.path} HTTP/1.1\r\nHost: {u.hostname}:{u.port}\r\nUpgrade: websocket\r\n"
                f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
            ).encode()
        )
        head = b""
        while b"\r\n\r\n" not in head:
            head += self.sock.recv(4096)
        head, self.buf = head.split(b"\r\n\r\n", 1)
        if b" 101 " not in head.split(b"\r\n")[0]:
            raise RuntimeError(f"CDP handshake: {head[:200]!r}")
        self.next_id = 0
        self.session = None
        pages = [t for t in self.call("Target.getTargets")["targetInfos"] if t["url"].startswith(url_prefix)]
        if not pages:
            raise RuntimeError(f"no page at {url_prefix}")
        attached = self.call("Target.attachToTarget", {"targetId": pages[0]["targetId"], "flatten": True})
        self.session = attached["sessionId"]

    def _recv(self, n):
        while len(self.buf) < n:
            chunk = self.sock.recv(65536)
            if not chunk:
                raise RuntimeError("CDP connection closed")
            self.buf += chunk
        out, self.buf = self.buf[:n], self.buf[n:]
        return out

    def _frame(self):
        """The next message: (opcode, payload); fragments are joined."""
        data, opcode = b"", None
        while True:
            b0, b1 = self._recv(2)
            n = b1 & 0x7F
            if n == 126:
                n = int.from_bytes(self._recv(2), "big")
            elif n == 127:
                n = int.from_bytes(self._recv(8), "big")
            data += self._recv(n)
            opcode = opcode or b0 & 0x0F
            if b0 & 0x80:
                return opcode, data

    def call(self, method, params=None):
        self.next_id += 1
        msg = {"id": self.next_id, "method": method, "params": params or {}}
        if self.session:
            msg["sessionId"] = self.session
        data = json.dumps(msg).encode()
        n = len(data)
        size = bytes([0x80 | n]) if n < 126 else bytes([0x80 | 126]) + n.to_bytes(2, "big")
        if n >= 65536:
            size = bytes([0x80 | 127]) + n.to_bytes(8, "big")
        mask = os.urandom(4)
        self.sock.sendall(b"\x81" + size + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(data)))
        while True:
            opcode, payload = self._frame()
            if opcode == 8:
                raise RuntimeError("CDP connection closed")
            if opcode != 1:
                continue
            reply = json.loads(payload)
            if reply.get("id") == self.next_id:
                if "error" in reply:
                    raise RuntimeError(f"{method}: {reply['error']}")
                return reply.get("result", {})

    def close(self):
        self.sock.close()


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


def mean_rgb(path, box):
    """The mean colour of `box` (x0, y0, x1, y1 in pixels) of the image at `path`."""
    from PIL import Image

    region = Image.open(path).convert("RGB").crop(tuple(int(round(v)) for v in box))
    pixels = list(region.get_flattened_data() if hasattr(region, "get_flattened_data") else region.getdata())
    return [sum(p[k] for p in pixels) / len(pixels) for k in range(3)]


def check_ui(bridge, browser, out):
    """The demo's UI panel in the browser: its button is drawn (the button's pixels change when
    the panel hides), `ui.input.click` presses it, real key events typed through CDP and an IME
    composition through CDP `Input.imeSetComposition` reach its line edit, and a paste event
    pastes into it."""
    from PIL import Image

    def invoke(capability, args=None):
        err, body = bridge.invoke(capability, args)
        if err:
            raise RuntimeError(f"{capability}: {body}")
        return body

    def js(code):
        return browser.run("eval", code).strip().strip('"')

    widgets = panel_widgets(bridge)
    report = {}

    code = 'import { UiGlobal, UiRect } from "luna.ui";\nconst e = %d;\nreturn [luna.registry.get(e, UiGlobal), luna.registry.get(e, UiRect)];'
    placed, rect = run_eval(bridge, code % widgets["button"])
    x, y = placed["xform"][4:6]
    w, h = rect["size"]
    shown = (out / "chrome-webgpu-ui.png").resolve()
    hidden = (out / "chrome-webgpu-ui-hidden.png").resolve()
    browser.screenshot(shown)
    # Logical units are CSS pixels; the screenshot has the device's pixels.
    scale = Image.open(shown).width / float(js("window.innerWidth"))
    box = [(x + 3) * scale, (y + 3) * scale, (x + w - 3) * scale, (y + h - 3) * scale]
    show_panel(bridge, False)
    time.sleep(1)
    browser.screenshot(hidden)
    show_panel(bridge, True)
    with_ui, without = mean_rgb(shown, box), mean_rgb(hidden, box)
    report["button_pixels"] = {
        "box": [round(v) for v in box],
        "shown": [round(v) for v in with_ui],
        "hidden": [round(v) for v in without],
        "screenshot": str(shown),
    }
    if sum(abs(a - b) for a, b in zip(with_ui, without)) < 30:
        raise RuntimeError(f"the button is not drawn: {report['button_pixels']}")

    report["click"] = check_panel_click(bridge, widgets)

    field = widgets["line_edit"]

    def text():
        code = 'import { blob, fromUtf8 } from "luna";\nconst b = luna.registry.blob(%d, blob("luna-ui::text"));\nreturn b ? fromUtf8(b) : "";'
        return run_eval(bridge, code % field)

    def typed(want):
        return lambda: (lambda t: (t == want, t))(text())

    invoke("ui.input.click", {"entity": field})
    wait_for(
        "the text field focused by the line edit",
        10,
        lambda: (js("document.activeElement && document.activeElement.id") == "luna-text-input", None),
    )
    browser.run("keyboard", "type", "luna")
    report["typed"] = wait_for("the typed keys in the line edit", 10, typed("luna"))

    cdp = browser.cdp()
    cdp.call("Input.imeSetComposition", {"text": "yue", "selectionStart": 3, "selectionEnd": 3})
    wait_for(
        "the composition as preedit",
        10,
        lambda: (lambda p: (bool(p) and p["text"] == "yue", p))(invoke("platform.ime.get")["preedit"]),
    )
    cdp.call("Input.insertText", {"text": "月"})
    report["composed"] = wait_for("the committed composition in the line edit", 10, typed("luna月"))

    # A real Ctrl+V: the browser's paste event brings the system clipboard, the key pastes it.
    js("navigator.clipboard.writeText('!').then(() => 1)")
    ctrl = {"key": "Control", "code": "ControlLeft", "windowsVirtualKeyCode": 17, "modifiers": 2}
    v = {"key": "v", "code": "KeyV", "windowsVirtualKeyCode": 86, "modifiers": 2}
    cdp.call("Input.dispatchKeyEvent", {"type": "rawKeyDown", **ctrl})
    cdp.call("Input.dispatchKeyEvent", {"type": "rawKeyDown", "commands": ["paste"], **v})
    cdp.call("Input.dispatchKeyEvent", {"type": "keyUp", **v})
    cdp.call("Input.dispatchKeyEvent", {"type": "keyUp", **ctrl, "modifiers": 0})
    report["pasted"] = wait_for("the paste in the line edit", 10, typed("luna月!"))
    return report


def adapter_info(browser):
    """The browser's WebGPU adapter as the page sees it: vendor and architecture."""
    code = (
        "(async () => { const a = navigator.gpu && await navigator.gpu.requestAdapter();"
        " return a ? a.info.vendor + ' ' + a.info.architecture : 'none'; })()"
    )
    return browser.run("eval", code).strip().strip('"')


def check_linked(bridge):
    """The modules the web build links in are listed with `build: linked` and run: the counter
    module steps a counter it spawned, the jump module counts fixed steps of the `jump` action."""

    def invoke(capability, args=None):
        err, body = bridge.invoke(capability, args)
        if err:
            raise RuntimeError(f"{capability}: {body}")
        return body

    listed = {m["name"]: m for m in invoke("module.list")["modules"]}
    for name in ("counter", "jump"):
        m = listed.get(name) or {}
        if m.get("build") != "linked" or m.get("state") != "enabled":
            raise RuntimeError(f"linked module {name} in module.list: {m}")
    invoke("counter.spawn")
    total = wait_for(
        "the linked counter module stepping its counter",
        10,
        lambda: (lambda t: (t > 0, t))(invoke("counter.total.get")["total"]),
    )
    jumps = wait_for(
        "the linked jump module seeing fixed steps",
        10,
        lambda: (lambda j: (j["steps"] > 0, j))(invoke("jump.count")),
    )
    return {"counter_total": total, "jump": jumps}


COUNTER_TS = ROOT / "examples" / "demo" / "assets" / "modules" / "counter" / "counter.ts"

REALM_GLOBALS = """(() => {
  const f = document.querySelector('iframe[data-luna-script="example.counter_js"]');
  if (!f) return "no script realm";
  const w = f.contentWindow;
  const gone = (read) => { try { read(); return false; } catch (e) { return e instanceof w.ReferenceError; } };
  return JSON.stringify({
    realm: { random: gone(() => w.Math.random), date: gone(() => w.Date) },
    page: { random: typeof Math.random, date: typeof Date },
  });
})()"""

# 100k rows, two columns, in Chrome: twice the 0.40 ms median measured on an Intel Core i5-14490F
# (headless Chrome 155; 21 runs gave 0.39 to 0.43 ms).
GATE_MS = 0.8
GATE = "import('./pkg/luna_demo.js').then((m) => m.script_gate())"
GROWTH = "import('./pkg/luna_demo.js').then((m) => m.script_memory_growth())"
PATHS = "import('./pkg/luna_demo.js').then((m) => m.script_paths())"
TESTS = "import('./pkg/luna_demo.js').then((m) => m.script_tests())"
EVALS = "import('./pkg/luna_demo.js').then((m) => m.script_eval_on_luna_js())"
# A date in Chinese through `script.eval`, and what native luna-js writes for it.
INTL_EVAL = 'return new Intl.DateTimeFormat("zh-CN", { dateStyle: "long", timeZone: "UTC" }).format(0);'
INTL_TEXT = "1970年1月1日"
# The status of a call that ran out of a limit (`luna_abi::status::LIMIT`).
LIMIT = -6
# The orbit's snapshot hash after 200 fixed steps of 300 bodies, as native luna-js gives it
# (`a_platform_module_gives_the_same_snapshot_on_luna_js_natively_and_on_the_web`).
ORBIT_SNAPSHOT = "a3a1ebf4e222f6d8"
I18N = "import('./pkg/luna_demo.js').then((m) => m.script_i18n())"
# The example counter's, orbit's and TypeScript gameplay module's two tests each and the mixed
# module's in two forms, on the browser backend and on luna-js.
SCRIPT_TESTS = 20
# The mixed module's capability, by form: what its handler runs as, and what it returns.
ARMOR = {form: {"handler": form, "taken": {"taken": 5}} for form in ("compiled", "interpreted")}


def page_json(text):
    """The JSON a page script returned as a string, as `agent-browser` prints it (quoted)."""
    try:
        value = json.loads(text)
    except ValueError:
        return json.loads(text.strip('"'))
    return json.loads(value) if isinstance(value, str) else value


def check_script(bridge, browser):
    """The example counter script module, TypeScript that the page's App loads from its text and
    transforms with oxc, runs on the browser backend in its script realm, its typed functions
    compiled from the library the project's modules link into the engine's module: it spawns a counter,
    steps it and scales it by the gain; the realm has no `Math.random` and `Date` while the
    page keeps them; a reload keeps the counter; a scaled value past u32 faults the module with
    the position of its `throw` in `counter.ts`; and it loads again. Then the 100k-row timing
    gate runs in the page, beside the same system sandboxed on luna-js in the engine module;
    a chunk's host calls and the engine's memory growing mid-chunk work on both; evals run on
    luna-js, whose Intl formats from the pack's data as native luna-js does; `script.list` gives the
    module's interpreted time per frame; and the example script modules' tests (the TypeScript gameplay module
    `game.combat`'s damage zone among them) run on the browser backend and on luna-js in the
    engine module, where the `platform` orbit example's snapshot hash is the same on both and
    the one native luna-js gives."""

    def invoke(capability, args=None):
        err, body = bridge.invoke(capability, args)
        if err:
            raise RuntimeError(f"{capability}: {body}")
        return body

    def js(code):
        return browser.run("eval", code).strip()

    def state():
        listed = {m["name"]: m for m in invoke("module.list")["modules"]}
        return listed.get(name) or {}

    def listed():
        return ([s for s in invoke("script.list")["scripts"] if s["name"] == name] or [{}])[0]

    name = "example.counter_js"
    m = state()
    if m.get("build") != "script" or m.get("state") != "enabled":
        raise RuntimeError(f"script module {name} in module.list: {m}")
    entity = invoke("counter_js.spawn", {"count": 1})["entities"][0]
    invoke("counter_js.gain.set", {"gain": 2})
    report = {}
    report["value"] = wait_for(
        "the script module stepping and scaling its counter",
        10,
        lambda: (lambda c: (c["scaled"] > 0 and c["scaled"] % 2 == 0, c))(counter_js(bridge, entity)),
    )
    script = listed()
    if script.get("error") or script.get("backend") != "browser":
        raise RuntimeError(f"script.list: {script}")
    # The project lists the module compiled: its library is linked into the engine's module.
    report["form"] = {k: script.get(k) for k in ("form", "library", "compiled", "interpreted")}
    if script.get("form") != "compiled" or script.get("library") != name or not script.get("compiled", 0) > 0:
        raise RuntimeError(f"{name} does not run compiled from the library linked in: {script}")
    # The browser realm's interpreted time per frame, timed with the page's clock.
    report["interpreted_ms"] = script.get("interpreted_ms")
    if not isinstance(script.get("interpreted_ms"), (int, float)) or script["interpreted_ms"] < 0:
        raise RuntimeError(f"{name}'s interpreted_ms: {script}")

    globals_ = page_json(js(REALM_GLOBALS))
    report["globals"] = globals_
    if globals_ != {"realm": {"random": True, "date": True}, "page": {"random": "function", "date": "function"}}:
        raise RuntimeError(f"the script realm's globals: {globals_}")

    before = counter_js(bridge, entity)["counter"]
    invoke("module.reload", {"name": name})
    after = wait_for(
        "the reloaded module counting on from the Registry's counter",
        10,
        lambda: (lambda c: (c > before, c))(counter_js(bridge, entity)["counter"]),
    )
    report["reload"] = {"before": before, "after": after}

    # Past u32 the scale system throws: the module faults with the throw's TypeScript position.
    singleton = invoke("script.eval", {"code": f'return luna.registry.singleton("{name}");'})["value"]
    invoke("counter_js.gain.set", {"gain": 2**31})
    wait_for("the module faulting", 10, lambda: (state().get("state") == "faulted", state()))
    line = next(i for i, l in enumerate(COUNTER_TS.read_text().splitlines(), 1) if "throw new RangeError" in l)
    error = listed().get("error") or ""
    report["fault"] = error.splitlines()[:2]
    if "overflows u32" not in error or f"counter.ts:{line}:" not in error:
        raise RuntimeError(f"the fault does not name counter.ts:{line}: {error}")

    run_eval(bridge, f'import {{ Gain }} from "{name}";\nluna.registry.set({singleton}, Gain, {{ value: 1 }});')
    invoke("module.enable", {"name": name})
    wait_for(
        "the module enabled again and counting",
        10,
        lambda: (lambda c: (c > after, c))(counter_js(bridge, entity)["counter"]),
    )

    gate = page_json(js(GATE))
    report["gate"] = gate
    if gate.get("backend") != "browser" or not gate.get("x", 0) > 0 or gate["ms"] > GATE_MS:
        raise RuntimeError(f"100k-row script system in Chrome (gate {GATE_MS} ms): {gate}")
    # The same system sandboxed on luna-js in the engine module: recorded, not gated.
    luna = gate.get("luna") or {}
    if luna.get("backend") != "luna" or not luna.get("x", 0) > 0:
        raise RuntimeError(f"100k-row script system on luna-js in Chrome: {luna}")

    # A host call that grows the engine's memory mid-chunk: the rows written after it land too,
    # on the browser backend and sandboxed on luna-js.
    grown = page_json(js(GROWTH))
    report["memory_growth"] = grown
    if grown != {b: {"grew": True, "written": 1000} for b in ("browser", "luna")}:
        raise RuntimeError(f"a chunk's writes after the engine's memory grew: {grown}")

    # Another script module's API entry from a chunk, events, a blob and a symbol's name, on the
    # browser backend and sandboxed on luna-js.
    paths = page_json(js(PATHS))
    report["paths"] = paths
    want = {"doubled": 42, "blob": 5, "named": 1}
    for backend in ("browser", "luna"):
        got = paths.get(backend) or {}
        if any(got.get(k) != v for k, v in want.items()) or not got.get("events", 0) > 0 or got["events"] % 7:
            raise RuntimeError(f"host calls on {backend}: {paths}")

    # Evals on luna-js give their values, and an eval out of fuel is LIMIT.
    evals = page_json(js(EVALS))
    report["evals"] = evals
    limit = evals[2] if len(evals) == 3 and isinstance(evals[2], dict) else {}
    out_of_fuel = limit.get("status") == LIMIT and limit.get("error", "").startswith("ran out of fuel")
    if evals[:2] != [1, [1, 2, 3]] or not out_of_fuel:
        raise RuntimeError(f"script.eval on luna-js: {evals}")

    # Intl on luna-js in the engine module, from the data the pack holds for its languages: the
    # text native luna-js gives (`a_blob_provider_serves_every_constructor_for_its_languages`).
    intl = invoke("script.eval", {"code": INTL_EVAL, "lang": "js"})["value"]
    report["intl"] = intl
    if intl != INTL_TEXT:
        raise RuntimeError(f"Intl on luna-js in the engine module: {intl!r}, natively {INTL_TEXT!r}")

    # The example modules' own tests on the browser backend and on luna-js in the engine
    # module (the gameplay module's damage zone, the mixed module `game.armor` compiled and
    # interpreted; the orbit's checks the hash its bodies reach
    # natively), and the `platform` orbit's snapshot hash the same on both.
    # A script module's `i18n.text` on the browser backend: the Rust result, in English and in
    # Chinese, as on luna-js.
    i18n = page_json(js(I18N))
    report["i18n"] = i18n
    want = [("en", "12,345 keys"), ("zh-CN", "12,345 把钥匙")]
    for backend in ("browser", "luna"):
        got = [(a.get("language"), a.get("text")) for a in i18n.get(backend, [])]
        same = all(a.get("text") == a.get("rust") and a.get("languages") == ["en", "zh-CN"] for a in i18n[backend])
        if got != want or not same or i18n[backend][0].get("backend") != backend:
            raise RuntimeError(f"i18n.text in a script module on {backend}: {i18n}")

    tests = page_json(js(TESTS))
    report["tests"] = tests
    orbit = tests.get("orbit") or {}
    hashes = {orbit.get(b) for b in ("browser", "luna")}
    if tests.get("problems") or tests.get("ran") != SCRIPT_TESTS or hashes != {ORBIT_SNAPSHOT}:
        raise RuntimeError(f"the example script modules' tests in Chrome: {tests}")
    # The mixed module: compiled, its TypeScript calls its Rust part in the library; interpreted,
    # through the binding, and the Rust part calls back through the trampoline.
    if tests.get("armor") != ARMOR:
        raise RuntimeError(f"the mixed module game.armor in Chrome: {tests.get('armor')}")
    return report


EVAL_READ = """import { Transform } from "luna.scene";
return luna.registry.get(%d, Transform).translation;"""


# The typed tier's page checks: started, polled while the browser compiles the WebAssembly, read.
JIT_START = "import('./pkg/luna_demo.js').then((m) => m.script_jit_start(%d))"
JIT_POLL = "import('./pkg/luna_demo.js').then((m) => m.script_jit_poll())"
JIT_FINISH = "import('./pkg/luna_demo.js').then((m) => m.script_jit_finish())"
# The 100k-row system and the heap fixture through the typed tier in Chrome take at most this
# many times what the same system compiled and linked into the module takes (Intel Core
# i5-14490F).
JIT_GATE = 1.5
# The counter's, the orbit's and `game.combat`'s two tests each, on the browser backend and on
# luna-js.
JIT_TESTS = 12
# The loads whose code is linked: the gate, the orbit, three Apps per example module and
# backend for the tests, and the heap fixture.
JIT_COMPILES = 1 + 1 + 3 * 3 * 2 + 1
# A page whose `WebAssembly.compile` rejects, as under a content security policy without
# 'wasm-unsafe-eval' (which would not let the engine module itself start, so the policy cannot
# be the page's): the engine module loads by `instantiateStreaming`, the typed tier compiles.
REFUSE = """WebAssembly.compile = () =>
  Promise.reject(new WebAssembly.CompileError("refused by the page's content security policy"));
"""


def script_jit(browser):
    """Runs the typed tier's page checks in `browser`'s page: what `script_jit_finish` gives."""

    def js(code):
        return browser.run("eval", code, timeout=120).strip()

    # The gate (the page's first compile), the orbit (a later one), the Apps of the tests, the
    # heap fixture.
    for stage in range(4):
        js(JIT_START % stage)
        wait_for("the page compiling the typed tier's WebAssembly", 60, lambda: (js(JIT_POLL) == "true", None))
    return page_json(js(JIT_FINISH))


def check_script_jit(browser):
    """The typed tier on the web: the page compiles the typed functions of the counter, the
    orbit, `game.combat`, the gate and the heap fixture as WebAssembly (`script.list` counts
    them `jit`); the counter's, the orbit's and `game.combat`'s tests pass with that code
    linked; the orbit's snapshot hash and the hash of the heap fixture's rows (objects, an
    array, a map, captures, a module cell and `try`) are the same through the typed tier, from
    the library linked into the module and interpreted; and the 100k-row system and the heap
    fixture through the typed tier take at most `JIT_GATE` times what the linked library
    takes."""
    r = script_jit(browser)
    for name, l in r["lists"].items():
        if not l or not l.get("jit", 0) > 0 or l.get("jit_error"):
            raise RuntimeError(f"script.list of {name} with the typed tier: {l}")
    tests = r["tests"]
    if tests["problems"] or tests["ran"] != JIT_TESTS or not tests["calls"] > 0 or len(r["compile_ms"]) != JIT_COMPILES:
        raise RuntimeError(f"the example modules' tests through the typed tier: {tests}; compiles linked: {r['compile_ms']}")
    if len(set(r["orbit"].values())) != 1:
        raise RuntimeError(f"the orbit's snapshot hash by form: {r['orbit']}")
    jit, compiled = r["gate"]["jit"], r["gate"]["compiled"]
    forms = (jit["listed"].get("form"), compiled["listed"].get("form"))
    ratio = jit["ms"] / compiled["ms"]
    if forms != ("jit", "compiled") or not jit["x"] > 0 or ratio > JIT_GATE:
        raise RuntimeError(f"script_jit_gate: the typed tier {jit['ms']} ms, compiled {compiled['ms']} ms ({forms}); the gate is {JIT_GATE}x")
    heap = r["heap"]
    forms = tuple(heap[f]["listed"].get("form") for f in ("jit", "compiled", "interpreted"))
    hashes = {f: heap[f]["hash"] for f in heap}
    heap_ratio = heap["jit"]["ms"] / heap["compiled"]["ms"]
    if forms != ("jit", "compiled", "interpreted") or len(set(hashes.values())) != 1 or heap_ratio > JIT_GATE:
        raise RuntimeError(f"the heap fixture by form: {forms}, hashes {hashes}, the typed tier {heap['jit']['ms']} ms, compiled {heap['compiled']['ms']} ms; the gate is {JIT_GATE}x")
    return {
        # The page's first compile (the gate's) and a later one (the orbit's); the tests' Apps
        # are 18 loads in one call, whose compiles wait for it to return.
        "compile_ms": {"first": round(r["compile_ms"][0], 1), "later": round(r["compile_ms"][1], 1)},
        "jit": {name: l["jit"] for name, l in r["lists"].items()},
        "tests": tests,
        "orbit": r["orbit"],
        "gate": {"jit_ms": jit["ms"], "compiled_ms": compiled["ms"], "ratio": round(ratio, 3)},
        "heap": {
            "hash": hashes["jit"], "jit_ms": heap["jit"]["ms"], "compiled_ms": heap["compiled"]["ms"],
            "interpreted_ms": heap["interpreted"]["ms"], "ratio": round(heap_ratio, 3),
        },
    }


def check_script_jit_refused(browser):
    """A page that refuses the typed tier's WebAssembly runs the same modules interpreted: the
    load whose compile it refused says why in `script.list`'s `jit_error`, once: the modules
    loaded after it are not given to the tier. The tests pass without compiled code and the
    orbit's snapshot hash is the other forms'."""
    r = script_jit(browser)
    first = r["lists"]["gate"]
    if first.get("jit") != 0 or first.get("form") != "interpreted" or "refused" not in (first.get("jit_error") or ""):
        raise RuntimeError(f"script.list of the module whose WebAssembly the page refused: {first}")
    later = {"orbit": r["lists"]["orbit"], "counter": r["lists"]["counter"], "after": r["after"]}
    for name, l in later.items():
        if not l or l.get("jit") is not None or l.get("jit_error") or l.get("error") or l.get("form") != "interpreted":
            raise RuntimeError(f"script.list of {name}, loaded after the page refused the typed tier: {l}")
    tests = r["tests"]
    if tests["problems"] or tests["ran"] != JIT_TESTS or tests["calls"] != 0:
        raise RuntimeError(f"the counter's and the orbit's tests in a page that refuses WebAssembly: {tests}")
    if len(set(r["orbit"].values())) != 1:
        raise RuntimeError(f"the orbit's snapshot hash by form: {r['orbit']}")
    return {"jit_error": first["jit_error"], "later": {name: l.get("form") for name, l in later.items()}}


def check_eval(bridge):
    """One step through `script.eval` on luna-js in the engine module, as an agent scripts
    the engine: spawn a body, let the page step, read its position back."""
    body = spawn_body(bridge, {"kind": "sphere", "radius": 0.4}, [-6.0, 10.0, -2.0])

    def fallen():
        err, out = bridge.invoke("script.eval", {"code": EVAL_READ % body})
        if err:
            raise RuntimeError(f"script.eval: {out}")
        return out["value"][1] < 9.0, out["value"]

    position = wait_for("the body script.eval spawned falling", 10, fallen)
    return {"entity": body, "position": position}


def check_pack(bridge):
    """The page runs from its web pack (`web/pkg/demo.lpk`): the browser reads no project files
    and imports nothing, so the main scene and the assets it shows are the pack's, and the
    meshes, the texture, the font and the clip were loaded from it: each has an entity, `ready`
    or, once nothing used it for the idle time, `warm` or `unloaded`. Returns the pack's assets'
    states by path."""
    err, body = bridge.invoke("asset.list")
    if err:
        raise RuntimeError(f"asset.list: {body}")
    assets = {a["path"]: a for a in (json.loads(body) if isinstance(body, str) else body)}
    expected = {
        "demo.scene.toml": "scene",
        "sphere.lvgm": "import",
        "cube.lvgm": "import",
        "checker.png": "import",
        "fonts/Inter_Regular.woff2": "import",
        "video/clip.ogv": "import",
    }
    for path, kind in expected.items():
        if assets.get(path, {}).get("kind") != kind:
            raise RuntimeError(f"the pack has no {kind} `{path}`: {assets}")
    for path in ("sphere.lvgm", "cube.lvgm", "checker.png", "fonts/Inter_Regular.woff2", "video/clip.ogv"):
        if assets[path]["state"] not in ("ready", "warm", "unloaded"):
            raise RuntimeError(f"`{path}` did not load from the pack: {assets[path]}")
    return {p: assets[p]["state"] for p in expected}


def counter_js(bridge, entity):
    code = 'import { Counter, Scaled } from "example.counter_js";\nconst e = %d;\nreturn { counter: luna.registry.get(e, Counter).value, scaled: luna.registry.get(e, Scaled).value };'
    return run_eval(bridge, code % entity)


class Done(Exception):
    """The checks asked for are done."""


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(ROOT / "target" / "browser-smoke"))
    ap.add_argument("--skip-build", action="store_true", help="use the existing web/pkg and luna-mcp")
    ap.add_argument("--chrome-args", default=CHROME_ARGS, help="comma-separated Chrome flags")
    ap.add_argument("--headless", action="store_true", help="no browser window even with a display")
    ap.add_argument("--script-only", action="store_true", help="the script checks alone, without waiting for rendered frames")
    args = ap.parse_args()

    if not args.skip_build:
        subprocess.run([str(ROOT / "examples/demo/scripts/build_web.sh")], cwd=ROOT, check=True)
        subprocess.run(["cargo", "build", "--release", "-p", "luna-mcp"], cwd=ROOT, check=True)
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    shot = (out / "chrome-webgpu.png").resolve()

    server = serve(WEB)
    bridge = Bridge(str(ROOT / "target" / "release" / "luna-mcp"))
    # Headless Chrome hands this page no hardware adapter on some Linux desktops (none, or
    # SwiftShader whose device request fails), and draws no WebGPU canvas into a screenshot; a
    # window on the session display gets the GPU's adapter and shows the canvas.
    headed = not args.headless and bool(os.environ.get("DISPLAY") or os.environ.get("WAYLAND_DISPLAY"))
    if not headed:
        # Without a Vulkan surface headless Chrome finds the GPU's adapter, and every check up
        # to the screenshots runs; a screenshot of the WebGPU canvas is black there.
        args.chrome_args += ",--disable-vulkan-surface"
    browser = Browser("webgpu", args.chrome_args, headed)
    # A page whose WebGPU adapter request never finishes, as on browsers that never yield a GPU.
    hang = out / "hang-request-adapter.js"
    hang.write_text("if (navigator.gpu) navigator.gpu.requestAdapter = () => new Promise(() => {});\n")
    no_gpu = Browser("no-gpu", args.chrome_args, headed, hang)
    refuse = out / "refuse-wasm-compile.js"
    refuse.write_text(REFUSE)
    refused = Browser("refused", args.chrome_args, headed, refuse)

    def script_checks():
        report["script"] = check_script(bridge, browser)
        report["script_jit"] = check_script_jit(browser)
        # A page of its own, which the bridge does not speak to.
        refused.run("open", url.split("?")[0])
        report["script_jit_refused"] = check_script_jit_refused(refused)
        refused.close()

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
        if args.script_only:
            wait_for("the page's engine answering through the bridge", 60, lambda: (not bridge.invoke("module.list")[0], None))
            script_checks()
            report["ok"] = True
            raise Done

        def rendering():
            err, stats = bridge.invoke("render.stats")
            ok = not err and stats.get("backend") == "WebGpu" and stats.get("frames", 0) > 10
            return ok, stats

        stats = wait_for("frames on the WebGPU backend through the bridge", 60, rendering)
        report["adapter"] = stats.get("adapter")
        report["webgpu_adapter"] = adapter_info(browser)
        report["headed"] = headed

        box = {"kind": "box", "half_extents": [0.6, 0.6, 0.6]}
        dropped = spawn_body(bridge, box, [30.0, 12.0, 30.0])
        ray = 'import { query } from "luna.physics";\nreturn luna.api(query).raycast({ origin: [30, 40, 30], direction: [0, -1, 0], max_distance: 1000, layers: 0xffffffff });'

        def box_top():
            """Height of the dropped box's top under the ray, or None."""
            hit = run_eval(bridge, ray)
            if hit.get("entity") != dropped:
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

        report["pack"] = check_pack(bridge)

        # The page's engine answers doc questions itself: luna_search runs its docs.search.
        found = bridge.request(
            "tools/call",
            {"name": "luna_search", "arguments": {"query": "drop a rigid body"}},
        )
        hits = [h["id"] for h in found["structuredContent"]["hits"]]
        report["docs_search"] = hits[:3]
        if "doc:op.physics.drop_body" not in hits[:3]:
            raise RuntimeError(f"docs.search in the page did not find the guide op.physics.drop_body: {hits}")
        err, doc = bridge.invoke("docs.get", {"id": "op.render.deferred"})
        if err or doc.get("module") != "luna.renderer":
            raise RuntimeError(f"docs.get in the page: {doc}")
        report["linked"] = check_linked(bridge)
        script_checks()
        report["eval"] = check_eval(bridge)

        err, stats = bridge.invoke("render.stats")
        report["render"] = {k: stats.get(k) for k in ("backend", "adapter", "bindless", "frames", "frame_ms", "width", "height", "instances", "error")}
        if err or stats.get("error") or stats.get("backend") != "WebGpu":
            raise RuntimeError(f"render.stats: {stats.get('error') or stats}")

        err, body = bridge.invoke("platform.title.set", {"title": TITLE})
        title = browser.run("get", "title")
        report["title"] = title
        if err or title != TITLE:
            raise RuntimeError(f"platform.title.set: {body}; document.title is {title!r}")
        report["text_bridge"] = check_text_bridge(bridge, browser)
        report["ui"] = check_ui(bridge, browser, out)

        browser.screenshot(shot)
        report["screenshot"] = str(shot)
        report["non_sky_fraction"] = round(non_sky_fraction(shot), 3)
        if report["non_sky_fraction"] < 0.05:
            raise RuntimeError(f"the screenshot is (almost) only sky: {shot}")
        report["debug_draw"] = debug_draw(
            bridge,
            shot.with_name(shot.stem + "-debug-draw.png"),
            browser.screenshot,
        )

        # Square pixels: canvas, surface and camera agree on the aspect ratio.
        report["sphere"] = sphere_roundness(
            bridge, out / "chrome-webgpu-sphere.png", browser.screenshot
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
            browser.screenshot(path)
            report[f"{name}_screenshot"] = str(path)
        report["hair_debug_draw"] = debug_draw(
            bridge,
            out / "chrome-webgpu-hair-debug-draw.png",
            browser.screenshot,
            HAIR_DEBUG,
        )
        err, stats = bridge.invoke("render.stats")
        if err or stats.get("error"):
            raise RuntimeError(f"render.stats after the advanced scene: {err or stats['error']}")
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
    except Done:
        pass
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
        refused.close()
        bridge.close()
        server.shutdown()
    print(json.dumps(report, indent=2))
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())

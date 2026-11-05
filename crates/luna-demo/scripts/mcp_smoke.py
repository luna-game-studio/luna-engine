#!/usr/bin/env python3
"""Runs the native demo in a window and drives it through the MCP bridge like an agent would.

Starts `luna-mcp` on a free port, starts `luna-demo` pointed at it, then speaks MCP over the
bridge's stdio: `luna_search` for the body-dropping capability, `luna_invoke` of
`physics.create_body` (a box and a ball dropped into the scene), `render.stats`, `physics.stats`,
`render.screenshot`, `physics.debug_draw` with a second screenshot, and `platform.exit`. Fails
unless the demo connects, renders frames without error, the dropped bodies exist, the screenshot
shows more than sky, the debug overlay draws, and the demo exits when asked.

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


def debug_draw(bridge, shot, screenshot=None):
    """Turns physics debug drawing on (wireframe bodies, constraints, contacts), checks that the
    overlay drew batches and lines, saves a screenshot to `shot` (through `render.screenshot`
    unless a `screenshot(path)` is given) and turns it off again."""
    settings = {"enabled": True, "contacts": True, "velocity": True}
    err, body = bridge.invoke("physics.debug_draw", settings)
    if err or not body.get("enabled"):
        raise RuntimeError(f"physics.debug_draw: {body}")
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
    err, body = bridge.invoke("physics.debug_draw", {"enabled": False})
    if err:
        raise RuntimeError(f"physics.debug_draw: {body}")
    return {**drawn, "screenshot": str(shot)}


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
        if "physics.create_body" not in hits[:3]:
            raise RuntimeError(f"luna_search did not find physics.create_body: {hits}")
        drops = [
            {"shape": {"kind": "box", "half_extents": [0.6, 0.6, 0.6]}, "position": [0.0, 6.0, 0.0],
             "angular_velocity": [1.0, 2.0, 0.5]},
            {"shape": {"kind": "sphere", "radius": 0.7}, "position": [3.0, 8.0, 0.2]},
        ]
        for drop in drops:
            err, body = bridge.invoke("physics.create_body", drop)
            if err:
                raise RuntimeError(f"physics.create_body: {body}")
        time.sleep(args.seconds)

        err, physics = bridge.invoke("physics.stats")
        report["physics"] = physics
        if err or physics.get("bodies", 0) < 58:
            raise RuntimeError(f"physics.stats: {physics}")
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

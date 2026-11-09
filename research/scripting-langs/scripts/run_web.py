#!/usr/bin/env python3
"""Runs the browser side (`web/www`, built by `build_web.sh`) in Chrome through `agent-browser`,
one page load per path, scenario, scale and repetition, and appends the records to
`target/langs/web.jsonl`. The scenario `calls` measures the bridge's call costs once per path. A scale that fails (out of memory) is recorded
as an error and the larger scales of that path and scenario are skipped.

The page is served cross-origin isolated (COOP/COEP), which gives `performance.now()` 5 us
resolution. Chrome runs headed when there is a display, with background throttling off and
precise `performance.memory`.

Usage: run_web.py [--reps N] [--paths P,...] [--scenarios S,...] [--scales N,...] [--headless]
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

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
WWW = HERE.parent / "web" / "www"
PATHS = ["web-rust", "web-js", "web-haxe-js", "web-rust-shared", "web-rust-copy", "web-as-shared",
         "web-as-copy", "web-moonbit-shared", "web-moonbit-copy"]
SCENARIOS = ["integrate", "frame", "random10", "random100", "events1", "events10", "calls"]
SCALES = "100000,1000000"
CHROME_ARGS = ",".join([
    "--no-sandbox",
    "--disable-background-timer-throttling",
    "--disable-renderer-backgrounding",
    "--disable-backgrounding-occluded-windows",
    "--enable-precise-memory-info",
])


class Handler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map,
                      ".wasm": "application/wasm", ".js": "text/javascript"}

    def end_headers(self):
        self.send_header("Cross-Origin-Opener-Policy", "same-origin")
        self.send_header("Cross-Origin-Embedder-Policy", "require-corp")
        self.send_header("Cache-Control", "no-store")
        super().end_headers()

    def log_message(self, *args):
        pass


class Browser:
    def __init__(self, headed):
        self.options = ["--session", f"langs-{os.getpid()}", "--args", CHROME_ARGS]
        if headed:
            self.options.append("--headed")

    def run(self, *command, timeout=120):
        out = subprocess.run(["agent-browser", *self.options, *command],
                             capture_output=True, text=True, timeout=timeout)
        if out.returncode != 0:
            raise RuntimeError(f"agent-browser {command[0]}: {out.stderr.strip() or out.stdout.strip()}")
        return out.stdout.strip()

    def eval_json(self, code):
        v = json.loads(self.run("eval", f"JSON.stringify({code})", timeout=300))
        return json.loads(v) if isinstance(v, str) else v

    def close(self):
        subprocess.run(["agent-browser", *self.options[:2], "close"], capture_output=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--reps", type=int, default=3)
    ap.add_argument("--paths", default=",".join(PATHS))
    ap.add_argument("--scenarios", default=",".join(SCENARIOS))
    ap.add_argument("--scales", default=SCALES)
    ap.add_argument("--headless", action="store_true")
    ap.add_argument("--timeout", type=float, default=3600)
    ap.add_argument("--out", default=str(ROOT / "target" / "langs" / "web.jsonl"))
    args = ap.parse_args()
    headed = not args.headless and bool(os.environ.get("DISPLAY") or os.environ.get("WAYLAND_DISPLAY"))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Handler, directory=str(WWW)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{server.server_address[1]}/index.html"
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    browser = Browser(headed)
    try:
        browser.run("open", "about:blank")
        meta = {"bench": "browser", "user_agent": browser.eval_json("navigator.userAgent"), "headed": headed}
        print(meta, file=sys.stderr)
        with out.open("a") as f:
            f.write(json.dumps(meta) + "\n")
            for rep in range(args.reps):
                for scen in args.scenarios.split(","):
                    for path in args.paths.split(","):
                        if scen == "calls" and path == "web-rust":
                            continue
                        scales = ["0"] if scen == "calls" else args.scales.split(",")
                        for n in scales:
                            print(f"== {path} {scen} n={n} rep {rep}", file=sys.stderr, flush=True)
                            browser.run("open", f"{base}?path={path}&scen={scen}&n={n}")
                            start, title = time.time(), ""
                            while time.time() - start < args.timeout:
                                title = browser.run("get", "title").strip('"')
                                if title in ("done", "error"):
                                    break
                                time.sleep(1)
                            if title != "done":
                                try:
                                    err = browser.eval_json("globalThis.__error || document.getElementById('log').textContent")
                                except Exception as e:  # noqa: BLE001 - a crashed page has no state
                                    err = f"page gone: {e}"
                                f.write(json.dumps({"path": path, "scenario": scen, "n": int(n), "rep": rep,
                                                    "error": str(err)[-3000:], "title": title}) + "\n")
                                f.flush()
                                print(f"   failed: {title} {str(err)[-800:]}", file=sys.stderr, flush=True)
                                if scen == "calls":
                                    continue
                                break
                            r = browser.eval_json("globalThis.__result")
                            r["rep"] = rep
                            r["isolated"] = browser.eval_json("crossOriginIsolated")
                            f.write(json.dumps(r) + "\n")
                            f.flush()
                            # Also on stdout, so the caller's log keeps every record.
                            print(json.dumps(r), flush=True)
                            if "samples" in r:
                                s = sorted(r["samples"])
                                print(f"   ok={r['ok']} err={r['err']:.2e} median={s[len(s) // 2]:.4g} ms "
                                      f"frames={r['frames']} copy={r['copy_ms_per_frame']:.3g} ms/frame",
                                      file=sys.stderr, flush=True)
                            else:
                                print(f"   {r}", file=sys.stderr, flush=True)
    finally:
        browser.close()
        server.shutdown()


if __name__ == "__main__":
    main()

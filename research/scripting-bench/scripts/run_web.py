#!/usr/bin/env python3
"""Runs the browser harness (`web/www`, built by `build_web.sh`) in Chrome through `agent-browser`,
one page load per runtime path and repetition, and writes the records to
`target/scripting-bench/results/web.jsonl`.

The page is served cross-origin isolated (COOP/COEP), which gives `performance.now()` 5 us
resolution instead of 100 us. Chrome runs in a window when there is a display (as the engine's
browser smoke test does), with background throttling off.

Usage: run_web.py [--reps N] [--rt PATH,...] [--only BENCH,...] [--headless]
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

BENCH = Path(__file__).resolve().parent.parent
ROOT = BENCH.parent.parent
WWW = BENCH / "web" / "www"
# A path may name the engine package after `@` (pkg-tc: built with wasm tail calls).
PATHS = ["engine-rust", "js", "wasm-jit", "wasm-jit-fuel", "wasmi", "luau-web", "quickjs", "rhai", "boa",
         "ts", "mathbits"]
CHROME_ARGS = ",".join([
    "--no-sandbox",
    "--disable-background-timer-throttling",
    "--disable-renderer-backgrounding",
    "--disable-backgrounding-occluded-windows",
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


def serve():
    handler = functools.partial(Handler, directory=str(WWW))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


class Browser:
    def __init__(self, name, headed):
        self.options = ["--session", f"scripting-bench-{name}-{os.getpid()}", "--args", CHROME_ARGS]
        if headed:
            self.options.append("--headed")

    def run(self, *command, timeout=120):
        out = subprocess.run(["agent-browser", *self.options, *command],
                             capture_output=True, text=True, timeout=timeout)
        if out.returncode != 0:
            raise RuntimeError(f"agent-browser {command[0]}: {out.stderr.strip() or out.stdout.strip()}")
        return out.stdout.strip()

    def eval_json(self, code):
        raw = self.run("eval", f"JSON.stringify({code})", timeout=300)
        v = json.loads(raw)
        return json.loads(v) if isinstance(v, str) else v

    def close(self):
        subprocess.run(["agent-browser", *self.options[:2], "close"], capture_output=True)


def versions(browser):
    """The browser's full version list (Chrome reports only the major version in its UA)."""
    try:
        raw = browser.run("eval", "(async () => JSON.stringify((await navigator.userAgentData"
                          ".getHighEntropyValues(['fullVersionList'])).fullVersionList))()")
        v = json.loads(raw)
        return json.loads(v) if isinstance(v, str) else v
    except Exception as e:  # noqa: BLE001 - the version is informative only
        return f"unavailable: {e}"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--reps", type=int, default=3)
    ap.add_argument("--rt", default=",".join(PATHS))
    ap.add_argument("--only")
    ap.add_argument("--headless", action="store_true")
    ap.add_argument("--timeout", type=float, default=1200)
    ap.add_argument("--out", default=str(ROOT / "target" / "scripting-bench" / "results" / "web.jsonl"))
    args = ap.parse_args()
    headed = not args.headless and bool(os.environ.get("DISPLAY") or os.environ.get("WAYLAND_DISPLAY"))
    server = serve()
    base = f"http://127.0.0.1:{server.server_address[1]}/index.html"
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    browser = Browser("run", headed)
    try:
        browser.run("open", "about:blank")
        meta = {"bench": "browser", "agent_browser": subprocess.run(
            ["agent-browser", "--version"], capture_output=True, text=True).stdout.strip(),
            "user_agent": browser.eval_json("navigator.userAgent"),
            "headed": headed}
        print(meta, file=sys.stderr)
        with out.open("a") as f:
            f.write(json.dumps(meta) + "\n")
            for rep in range(args.reps):
                for rt in args.rt.split(","):
                    path, _, pkg = rt.partition("@")
                    url = f"{base}?rt={path}" + (f"&pkg={pkg}" if pkg else "") + \
                        (f"&only={args.only}" if args.only else "")
                    print(f"== {rt} rep {rep}", file=sys.stderr, flush=True)
                    browser.run("open", url)
                    start = time.time()
                    title = ""
                    while time.time() - start < args.timeout:
                        title = browser.run("get", "title")
                        if title.strip('"') in ("done", "error"):
                            break
                        time.sleep(1)
                    title = title.strip('"')
                    if title != "done":
                        err = browser.eval_json("globalThis.__error || document.getElementById('log').textContent")
                        f.write(json.dumps({"config": rt, "rep": rep, "error": str(err)[-3000:],
                                            "title": title}) + "\n")
                        print(f"   failed: {title} {str(err)[-1500:]}", file=sys.stderr)
                        continue
                    isolated = browser.eval_json("crossOriginIsolated")
                    if rep == 0 and "versions" not in meta:
                        meta["versions"] = versions(browser)
                        f.write(json.dumps({"bench": "browser_versions", "versions": meta["versions"]}) + "\n")
                        print(meta["versions"], file=sys.stderr)
                    for r in browser.eval_json("globalThis.__results"):
                        r["config"] = r["runtime"]
                        r["rep"] = rep
                        r["isolated"] = isolated
                        f.write(json.dumps(r) + "\n")
                        s = sorted(r["samples"])
                        print(f"   {r['runtime']} {r['bench']}: ok={r['ok']} median={s[len(s) // 2]:.4g} {r['unit']}",
                              file=sys.stderr, flush=True)
                    f.flush()
    finally:
        browser.close()
        server.shutdown()


if __name__ == "__main__":
    main()

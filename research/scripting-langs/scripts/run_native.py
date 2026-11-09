#!/usr/bin/env python3
"""Runs the native measurements: every path on every scenario and scale, each repetition as its
own process pinned with `taskset -c 0-11`, then the call-cost and reload probes. Records go to
target/langs/native.jsonl (appended; one JSON object per line, with `rep`).

Usage: run_native.py [--reps N] [--paths P,...] [--scenarios S,...] [--scales N,...] [--probes]
"""

import argparse
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
BIN = ROOT / "target" / "release" / "langs"
LIB = ROOT / "target" / "langs" / "lib"
PATHS = {
    "rust": "rust",
    "rust-so": "librust.so",
    "nim": "libnim.so",
    "v": "libv.so",
    "haxe-hlc": "libhaxe.so",
    "moonbit": "libmoonbit.so",
    "moonbit-lto": "libmoonbit-lto.so",
}
SCENARIOS = ["integrate", "frame", "random10", "random100", "events1", "events10"]


def run(cmd, out, rep=None, timeout=3600):
    print("==", " ".join(cmd), file=sys.stderr, flush=True)
    p = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
    if p.returncode != 0:
        rec = {"cmd": cmd[1:], "error": (p.stderr or p.stdout)[-2000:], "rep": rep}
        out.write(json.dumps(rec) + "\n")
        print("   failed:", rec["error"][-500:], file=sys.stderr, flush=True)
        return
    for line in p.stdout.splitlines():
        r = json.loads(line)
        r["rep"] = rep
        out.write(json.dumps(r) + "\n")
        # Also on stdout, so the caller's log keeps every record.
        print(json.dumps(r), flush=True)
        s = sorted(r.get("samples") or [0])
        print("  ", {k: v for k, v in r.items() if k != "samples"} | {"median": s[len(s) // 2]},
              file=sys.stderr, flush=True)
    out.flush()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--reps", type=int, default=3)
    ap.add_argument("--paths", default=",".join(PATHS))
    ap.add_argument("--scenarios", default=",".join(SCENARIOS))
    ap.add_argument("--scales", default="100000,1000000")
    ap.add_argument("--probes", action="store_true", help="also run the call-cost and reload probes")
    ap.add_argument("--no-scenarios", action="store_true")
    ap.add_argument("--out", default=str(ROOT / "target" / "langs" / "native.jsonl"))
    args = ap.parse_args()
    paths = args.paths.split(",")
    with open(args.out, "a") as out:
        if not args.no_scenarios:
            for rep in range(args.reps):
                for scen in args.scenarios.split(","):
                    for path in paths:
                        lib = PATHS[path] if PATHS[path] == "rust" else str(LIB / PATHS[path])
                        run(["taskset", "-c", "0-11", str(BIN), "run", path, lib, scen, args.scales], out, rep)
        if args.probes:
            for rep in range(args.reps):
                for path in paths:
                    if PATHS[path] == "rust":
                        continue
                    lib = str(LIB / PATHS[path])
                    run(["taskset", "-c", "0-11", str(BIN), "calls", path, lib], out, rep)
                    run(["taskset", "-c", "0-11", str(BIN), "reload", path, lib, "50"], out, rep)


if __name__ == "__main__":
    main()

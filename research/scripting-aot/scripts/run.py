#!/usr/bin/env python3
"""Runs each path's binary on each scenario, `--reps` times, each run a process pinned with
`taskset -c 0-11` that goes through all scales; appends the records, tagged with the
repetition, to `--out` (default `target/scripting-aot/results.jsonl`).

Usage: run.py [--reps N] [--paths P,...] [--scenarios S,...] [--scales N,...] [--out FILE]
"""

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
REL = ROOT / "target" / "release"
PATHS = ["rust", "aot-ts", "aot-bc", "aot-bc-fuel", "v8", "quickjs"]
# Paths that are a binary run with extra environment.
VARIANTS = {"aot-bc-fuel": ("aot-bc", {"FUEL": "1"})}
SCENARIOS = ["integrate", "frame", "random10", "events10"]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--reps", type=int, default=3)
    ap.add_argument("--paths", default=",".join(PATHS))
    ap.add_argument("--scenarios", default=",".join(SCENARIOS))
    ap.add_argument("--scales", default="100000,1000000")
    ap.add_argument("--out", default=str(ROOT / "target" / "scripting-aot" / "results.jsonl"))
    args = ap.parse_args()
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    failed = False
    with out.open("a") as f:
        for rep in range(args.reps):
            for scen in args.scenarios.split(","):
                for path in args.paths.split(","):
                    binary, env = VARIANTS.get(path, (path, {}))
                    p = subprocess.run(["taskset", "-c", "0-11", str(REL / binary), scen, args.scales],
                                       env=dict(os.environ, **env),
                                       capture_output=True, text=True, timeout=7200)
                    for line in p.stdout.splitlines():
                        if line.startswith("{"):
                            r = json.loads(line)
                            r["rep"] = rep
                            f.write(json.dumps(r) + "\n")
                            print(f"{path:8} {scen:9} n={r['n']:>8} rep {rep}: ok={r['ok']} err={r['err']:.1e} "
                                  f"hash={r['hash']} median={r['median']:.4g} ms frames={r['frames']}", flush=True)
                    if p.returncode != 0:
                        failed = True
                        print(f"{path} {scen} failed:\n{p.stderr[-3000:]}", flush=True)
                    f.flush()
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()

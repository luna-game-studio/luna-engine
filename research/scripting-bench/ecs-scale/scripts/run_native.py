#!/usr/bin/env python3
"""Runs every native path on every scenario, `--reps` times, each run a process pinned with
`taskset -c 0-11` that goes through all scales; writes the records, tagged with the repetition,
to `target/scripting-bench/ecs-scale/native.jsonl`.

Usage: run_native.py [--reps N] [--paths P,...] [--scenarios S,...] [--scales N,...] [--out FILE]
"""

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent.parent
REL = ROOT / "target" / "release"

# (path, binary, extra environment)
PATHS = [
    ("rust", "ecs-rt-native", {}),
    ("rust-par", "ecs-rt-native", {"PAR": "1"}),
    ("v8", "ecs-rt-v8", {}),
    ("v8-par", "ecs-rt-v8", {"PAR": "1"}),
    ("quickjs", "ecs-rt-quickjs", {}),
    ("quickjs-par", "ecs-rt-quickjs", {"PAR": "1"}),
    ("luau-codegen", "ecs-rt-luau", {"LUAU_JIT": "1"}),
    ("luau-interp", "ecs-rt-luau", {"LUAU_JIT": "0"}),
]
SCENARIOS = ["integrate", "frame", "frag1", "frag16", "frag256", "frag4096", "random10",
             "random100", "events1", "events10", "spawn", "gc"]
# The parallel paths run what has a parallel form: integrate and the frame.
PAR_SCENARIOS = {"integrate", "frame", "gc"}
SCALES = "10000,100000,1000000,10000000"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--reps", type=int, default=3)
    ap.add_argument("--paths")
    ap.add_argument("--scenarios")
    ap.add_argument("--scales", default=SCALES)
    ap.add_argument("--out", default=str(ROOT / "target" / "scripting-bench" / "ecs-scale" / "native.jsonl"))
    args = ap.parse_args()
    paths = set(args.paths.split(",")) if args.paths else None
    scens = args.scenarios.split(",") if args.scenarios else SCENARIOS
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    with out.open("a") as f:
        for rep in range(args.reps):
            for scen in scens:
                for name, binary, env in PATHS:
                    if paths and name not in paths:
                        continue
                    if name.endswith("-par") and scen not in PAR_SCENARIOS:
                        continue
                    scales = "1000000" if scen == "gc" else args.scales
                    print(f"== {name} {scen} rep {rep}", file=sys.stderr, flush=True)
                    p = subprocess.run(["taskset", "-c", "0-11", str(REL / binary), scen, scales],
                                       env=dict(os.environ, **env), capture_output=True, text=True,
                                       timeout=7200)
                    for line in p.stdout.splitlines():
                        if line.startswith("{"):
                            r = json.loads(line)
                            r["rep"] = rep
                            f.write(json.dumps(r) + "\n")
                            s = sorted(r["samples"])
                            print(f"   n={r['n']}: ok={r['ok']} err={r['err']:.2e} median={s[len(s) // 2]:.4g} ms "
                                  f"frames={r['frames']} rss={r['rss_kib'] // 1024} MiB", file=sys.stderr, flush=True)
                    if p.returncode != 0:
                        f.write(json.dumps({"path": name, "scenario": scen, "rep": rep,
                                            "error": p.stderr[-2000:]}) + "\n")
                        print(f"   failed: {p.stderr[-2000:]}", file=sys.stderr, flush=True)
                    f.flush()


if __name__ == "__main__":
    main()

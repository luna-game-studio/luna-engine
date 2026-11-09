#!/usr/bin/env python3
"""Runs every native runtime configuration `--reps` times pinned with `taskset -c 0-11` and
writes the records, tagged with the configuration and repetition, to
`target/scripting-bench/results/native.jsonl`. Also records each binary's stripped size.

Usage: run_native.py [--reps N] [--only CONFIG,...] [--out FILE]
"""

import argparse
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

BENCH = Path(__file__).resolve().parent.parent
ROOT = BENCH.parent.parent
REL = ROOT / "target" / "release"
ENGINE = ROOT / "target" / "x86_64-unknown-linux-gnu" / "engine"
# The guest rewritten by `fuel-inject` to meter itself (`scripts/design_run.sh` writes it).
METERED = ROOT / "target" / "scripting-bench" / "design" / "guest-metered.wasm"

# (configuration name, binary, extra environment)
CONFIGS = [
    ("native-rust", REL / "rt-native", {}),
    ("lua-5.4", REL / "rt-lua54", {}),
    ("lua-5.5", REL / "rt-lua55", {}),
    ("luajit-tables", REL / "rt-luajit", {}),
    ("luajit-ffi", REL / "rt-luajit", {"LUAJIT_FFI": "1"}),
    ("luau-interp", REL / "rt-luau", {"LUAU_JIT": "0"}),
    ("luau-codegen", REL / "rt-luau", {"LUAU_JIT": "1"}),
    ("quickjs-ng", REL / "rt-quickjs", {}),
    ("boa", REL / "rt-boa", {}),
    ("v8", REL / "rt-v8", {}),
    ("v8-jitless", REL / "rt-v8", {"V8_JITLESS": "1"}),
    ("rhai", REL / "rt-rhai", {}),
    ("rhai-grain", REL / "rt-rhai-grain", {}),
    ("rune", REL / "rt-rune", {}),
    ("koto", REL / "rt-koto", {}),
    ("wasmtime-cranelift-fuel", REL / "rt-wasmtime", {"WASMTIME": "cranelift", "WASM_LIMIT": "fuel"}),
    ("wasmtime-cranelift-epoch", REL / "rt-wasmtime", {"WASMTIME": "cranelift", "WASM_LIMIT": "epoch"}),
    ("wasmtime-cranelift-none", REL / "rt-wasmtime", {"WASMTIME": "cranelift", "WASM_LIMIT": "none"}),
    ("wasmtime-cranelift-metered", REL / "rt-wasmtime",
     {"WASMTIME": "cranelift", "WASM_LIMIT": "none", "GUEST_WASM": str(METERED)}),
    ("wasmtime-winch-fuel", REL / "rt-wasmtime", {"WASMTIME": "winch", "WASM_LIMIT": "fuel"}),
    ("wasmtime-pulley-fuel", REL / "rt-wasmtime", {"WASMTIME": "pulley", "WASM_LIMIT": "fuel"}),
    ("wasmer-cranelift", REL / "rt-wasmer", {"WASMER": "cranelift"}),
    ("wasmer-singlepass", REL / "rt-wasmer", {"WASMER": "singlepass"}),
    ("wasmi-fuel-release", REL / "rt-wasmi", {"WASM_LIMIT": "fuel"}),
    ("wasmi-none-release", REL / "rt-wasmi", {"WASM_LIMIT": "none"}),
    ("wasmi-fuel-engine", ENGINE / "rt-wasmi", {"WASM_LIMIT": "fuel", "BENCH_PROFILE": "engine"}),
]


def stripped_size(binary, out_dir):
    if not shutil.which("strip"):
        return None
    out_dir.mkdir(parents=True, exist_ok=True)
    dst = out_dir / binary.name
    subprocess.run(["strip", "-o", str(dst), str(binary)], check=True)
    return dst.stat().st_size


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--reps", type=int, default=3)
    ap.add_argument("--only")
    ap.add_argument("--out", default=str(ROOT / "target" / "scripting-bench" / "results" / "native.jsonl"))
    args = ap.parse_args()
    only = set(args.only.split(",")) if args.only else None
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    sizes = {}
    with out.open("a") as f:
        for name, binary, env in CONFIGS:
            if only and name not in only:
                continue
            if not binary.exists():
                print(f"skip {name}: {binary} not built", file=sys.stderr)
                continue
            if binary not in sizes:
                sizes[binary] = stripped_size(binary, ROOT / "target" / "scripting-bench" / "stripped")
                f.write(json.dumps({"config": name, "bench": "binary_size", "binary": binary.name,
                                    "bytes": binary.stat().st_size, "stripped": sizes[binary]}) + "\n")
            for rep in range(args.reps):
                e = dict(os.environ, **env)
                print(f"== {name} rep {rep}", file=sys.stderr, flush=True)
                p = subprocess.run(["taskset", "-c", "0-11", str(binary)], env=e,
                                   capture_output=True, text=True, timeout=1800, cwd=BENCH)
                if p.returncode != 0:
                    f.write(json.dumps({"config": name, "rep": rep, "error": p.stderr[-2000:]}) + "\n")
                    print(p.stderr[-2000:], file=sys.stderr)
                    continue
                for line in p.stdout.splitlines():
                    if line.startswith("{"):
                        r = json.loads(line)
                        r["config"] = name
                        r["rep"] = rep
                        f.write(json.dumps(r) + "\n")
                        print(f"   {r['bench']}: ok={r['ok']} median="
                              f"{sorted(r['samples'])[len(r['samples']) // 2]:.4g} {r['unit']}",
                              file=sys.stderr, flush=True)
                f.flush()


if __name__ == "__main__":
    main()

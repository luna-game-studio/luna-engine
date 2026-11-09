#!/usr/bin/env python3
"""Turns run.py's output (the JSON records, or its printed lines) into Markdown tables: per
scenario and scale, each path's median frame time (the median over repetitions of each run's
median), its range over repetitions, and its ratio to Rust and to V8.

Usage: report.py FILE
"""

import json
import re
import statistics
import sys

LINE = re.compile(r"^(\S+)\s+(\S+)\s+n=\s*(\d+) rep (\d+): ok=(\w+) .* median=([\d.e+-]+) ms")
ORDER = ["rust", "aot-ts", "aot-bc", "aot-bc-fuel", "v8", "quickjs"]


def records(path):
    for line in open(path):
        line = line.strip()
        if line.startswith("{"):
            r = json.loads(line)
            if "median" in r:
                yield r["path"], r["scenario"].lower(), r["n"], r["median"], r["ok"]
        elif m := LINE.match(line):
            yield m[1], m[2], int(m[3]), float(m[6]), m[5] == "True"


def main():
    runs = {}
    for path, scen, n, median, ok in records(sys.argv[1]):
        assert ok, f"{path} {scen} {n} differs from Rust"
        runs.setdefault((scen, n), {}).setdefault(path, []).append(median)
    for (scen, n), paths in runs.items():
        med = {p: statistics.median(v) for p, v in paths.items()}
        print(f"\n**{scen}, {n:,} entities** (ms per frame)\n")
        print("| path | median | range | × Rust | × V8 |")
        print("|---|---:|---:|---:|---:|")
        for p in sorted(med, key=lambda p: ORDER.index(p) if p in ORDER else 99):
            v = paths[p]
            print(f"| {p} | {med[p]:.4g} | {min(v):.4g}–{max(v):.4g} | "
                  f"{med[p] / med['rust']:.2f} | {med[p] / med['v8']:.3f} |")


if __name__ == "__main__":
    main()

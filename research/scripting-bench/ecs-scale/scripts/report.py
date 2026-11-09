#!/usr/bin/env python3
"""Turns `native.jsonl` and `web.jsonl` (in `target/scripting-bench/ecs-scale/`) into Markdown.

Per path, scenario and scale it takes the median frame time of each repetition and prints the
median of those with their range (min-max). The ratio is to the Rust floor on the same target
(`rust` natively, `rust-par` for the parallel paths, `web-rust` in the browser). A cell whose
result check failed in any repetition is marked `!`; a scale that did not run is `–`.

Usage: report.py [results dir]
"""

import json
import statistics
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[4]
NATIVE = ["rust", "v8", "quickjs", "luau-codegen", "luau-interp", "rust-par", "v8-par", "quickjs-par"]
WEB = ["web-rust", "web-js", "web-quickjs"]
SCENARIOS = ["integrate", "frame", "frag1", "frag16", "frag256", "frag4096", "random10", "random100",
             "events1", "events10", "spawn"]
SCALES = [10_000, 100_000, 1_000_000, 10_000_000]
# Bytes integrate moves per entity: Pos read and written, Vel read, Pos's change tick read and written.
INTEGRATE_BYTES = 12 + 12 + 12 + 4 + 4


def fmt(v):
    if v >= 100:
        return f"{v:.0f}"
    if v >= 10:
        return f"{v:.1f}"
    if v >= 1:
        return f"{v:.2f}"
    return f"{v:.3f}"


def pct(xs, p):
    xs = sorted(xs)
    k = (len(xs) - 1) * p
    lo, hi = int(k), min(int(k) + 1, len(xs) - 1)
    return xs[lo] + (xs[hi] - xs[lo]) * (k - lo)


def load(d):
    by = defaultdict(list)  # (path, scenario, n) -> records
    errors = defaultdict(list)
    for name in ("native.jsonl", "web.jsonl"):
        p = d / name
        if not p.exists():
            continue
        for line in p.read_text().splitlines():
            if not line.strip():
                continue
            r = json.loads(line)
            if "error" in r:
                errors[(r.get("path"), r.get("scenario"))].append(r)
            elif "path" in r:
                by[(r["path"], r["scenario"], r["n"])].append(r)
    return by, errors


def floor_of(path):
    if path.startswith("web-"):
        return "web-rust"
    return "rust-par" if path.endswith("-par") else "rust"


def med(recs):
    """Median of the repetitions' median frame times, their min and max, and whether all passed."""
    ms = [statistics.median(r["samples"]) for r in recs]
    return statistics.median(ms), min(ms), max(ms), all(r["ok"] for r in recs)


def cell(by, path, scen, n, ratio=True):
    recs = by.get((path, scen, n))
    if not recs:
        return "–"
    m, lo, hi, ok = med(recs)
    s = f"{fmt(m)} ({fmt(lo)}–{fmt(hi)})" if len(recs) > 1 else fmt(m)
    f = by.get((floor_of(path), scen, n))
    if ratio and f and path != floor_of(path):
        s += f", **{m / med(f)[0]:.1f}×**"
    return s + ("" if ok else " !")


def scenario_table(by, scen, paths):
    out = [f"| path | " + " | ".join(f"{n:,}" for n in SCALES) + " |",
           "|---" * (len(SCALES) + 1) + "|"]
    for p in paths:
        if any((p, scen, n) in by for n in SCALES):
            out.append(f"| {p} | " + " | ".join(cell(by, p, scen, n) for n in SCALES) + " |")
    return "\n".join(out)


def per_entity_table(by, paths):
    out = ["| path | " + " | ".join(f"{n:,}" for n in SCALES) + " |", "|---" * (len(SCALES) + 1) + "|"]
    for p in paths:
        row = []
        for n in SCALES:
            recs = by.get((p, "integrate", n))
            if not recs:
                row.append("–")
                continue
            m = med(recs)[0]
            row.append(f"{m * 1e6 / n:.2f} ns, {INTEGRATE_BYTES * n / (m * 1e-3) / 1e9:.1f} GB/s")
        if any(c != "–" for c in row):
            out.append(f"| {p} | " + " | ".join(row) + " |")
    return "\n".join(out)


def fits(by, paths, budget=16.6):
    out = ["| path | largest scale under 16.6 ms | frame there | next scale |", "|---|---|---|---|"]
    for p in paths:
        ok = [(n, med(by[(p, "frame", n)])[0]) for n in SCALES if (p, "frame", n) in by]
        if not ok:
            continue
        under = [x for x in ok if x[1] <= budget]
        over = [x for x in ok if x[1] > budget]
        a = f"{under[-1][0]:,}" if under else "none (10,000 is over)"
        b = f"{fmt(under[-1][1])} ms" if under else "–"
        c = f"{over[0][0]:,}: {fmt(over[0][1])} ms" if over else "all fit"
        out.append(f"| {p} | {a} | {b} | {c} |")
    return "\n".join(out)


def gc_table(by, paths):
    out = ["| path | p50 ms | p99 ms | max ms | memory |", "|---|---|---|---|---|"]
    for p in paths:
        recs = by.get((p, "gc", 1_000_000))
        if not recs:
            continue
        cols = []
        for q in (0.5, 0.99, 1.0):
            v = [pct(r["samples"], q) for r in recs]
            cols.append(f"{fmt(statistics.median(v))} ({fmt(min(v))}–{fmt(max(v))})")
        if p.startswith("web-"):
            w = statistics.median(r["wasm_bytes"] for r in recs) / 2**20
            t = statistics.median((r.get("ua_memory_bytes") or 0) for r in recs) / 2**20
            mem = f"engine memory {w:.0f} MiB; page total {t:.0f} MiB"
        else:
            mem = f"peak RSS {statistics.median(r['hwm_kib'] for r in recs) / 1024:.0f} MiB"
        ok = "" if all(r["ok"] for r in recs) else " !"
        out.append(f"| {p} | " + " | ".join(cols) + f" | {mem}{ok} |")
    return "\n".join(out)


def main():
    d = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "target" / "scripting-bench" / "ecs-scale"
    by, errors = load(d)
    paths = NATIVE + WEB
    for scen in SCENARIOS:
        print(f"### {scen}\n\nms per frame, median of 3 runs (range), ratio to the Rust floor on the same target\n")
        print(scenario_table(by, scen, paths) + "\n")
    print("### integrate: time per entity and bandwidth\n")
    print(per_entity_table(by, paths) + "\n")
    print("### frame: 16.6 ms budget\n")
    print(fits(by, paths) + "\n")
    print("### gc: frame scenario at 1M entities, 300 frames\n")
    print(gc_table(by, paths) + "\n")
    print("### build and memory per scale (frame scenario)\n")
    print("| path | " + " | ".join(f"{n:,}" for n in SCALES) + " |\n" + "|---" * (len(SCALES) + 1) + "|")
    for p in paths:
        row = []
        for n in SCALES:
            recs = by.get((p, "frame", n))
            if not recs:
                row.append("–")
            elif p.startswith("web-"):
                row.append(f"{recs[0]['wasm_bytes'] / 2**20:.0f} MiB wasm")
            else:
                row.append(f"{statistics.median(r['rss_kib'] for r in recs) / 1024:.0f} MiB RSS")
        if any(c != "–" for c in row):
            print(f"| {p} | " + " | ".join(row) + " |")
    if errors:
        print("\n### failures\n")
        for (p, s), rs in sorted(errors.items(), key=str):
            r = rs[0]
            print(f"- {p} {s} n={r.get('n', '?')} ({len(rs)}×): {r['error'].strip().splitlines()[-1][:300] if r['error'].strip() else r.get('title')}")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Turns target/langs/native.jsonl and web.jsonl into the Markdown tables of the research doc.

A cell is the median over repetitions of each run's median frame time, with the range of the
per-run medians. Ratios are to the Rust floor of the same run (native: Rust systems compiled
into the host; web: Rust systems in the engine module) and to the JavaScript reference: V8 from
the large-scale ECS run (`--v8 <its native.jsonl>`) natively, the browser's JS engine on the web.
Records that failed their check against the Rust systems are marked.

Usage: report.py [--native F] [--web F] [--v8 F]
"""

import argparse
import json
import statistics
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SCEN = ["integrate", "frame", "random10", "random100", "events1", "events10"]
SCALES = [100000, 1000000]


def load(path):
    runs = defaultdict(list)
    probes = defaultdict(list)
    bad = set()
    if not path or not Path(path).exists():
        return runs, probes, bad
    for line in open(path):
        r = json.loads(line)
        if "samples" in r:
            key = (r["path"], r["scenario"], r["n"])
            runs[key].append(r)
            if not r["ok"]:
                bad.add(key)
        elif "bench" in r and "path" in r:
            probes[(r["path"], r["bench"])].append(r)
    return runs, probes, bad


def med(recs):
    per = [statistics.median(r["samples"]) for r in recs]
    return statistics.median(per), min(per), max(per)


def fmt(v):
    return f"{v:.3g}" if v < 100 else f"{v:.0f}"


def table(runs, bad, paths, floor, ref, ref_name, ref_runs=None, scales=SCALES):
    ref_runs = ref_runs if ref_runs is not None else runs
    out = []
    head = "| Path | " + " | ".join(f"{s} {n // 1000}k" if n < 10**6 else f"{s} {n // 10**6}M"
                                    for s in SCEN for n in scales) + " |"
    out.append(head)
    out.append("|" + "---|" * (1 + len(SCEN) * len(scales)))
    for p in paths:
        cells = []
        for s in SCEN:
            for n in scales:
                recs = runs.get((p, s, n))
                if not recs:
                    cells.append("–")
                    continue
                m, lo, hi = med(recs)
                cell = f"{fmt(m)} ({fmt(lo)}–{fmt(hi)})"
                fr = runs.get((floor, s, n))
                if fr and p != floor:
                    cell += f"<br>{m / med(fr)[0]:.2f}× R"
                rr = ref_runs.get((ref, s, n))
                if rr and p != ref:
                    cell += f"<br>{m / med(rr)[0]:.2f}× {ref_name}"
                if (p, s, n) in bad:
                    cell += " **check failed**"
                cells.append(cell)
        out.append(f"| {p} | " + " | ".join(cells) + " |")
    return "\n".join(out)


def probes_table(probes, paths, keys):
    out = ["| Path | " + " | ".join(keys) + " |", "|" + "---|" * (1 + len(keys))]
    for p in paths:
        cells = []
        for k in keys:
            bench, field = k.split(".")
            recs = probes.get((p, bench))
            if not recs:
                cells.append("–")
                continue
            vals = [r[field] for r in recs]
            cells.append(f"{fmt(statistics.median(vals))} ({fmt(min(vals))}–{fmt(max(vals))})")
        out.append(f"| {p} | " + " | ".join(cells) + " |")
    return "\n".join(out)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--native", default=str(ROOT / "target" / "langs" / "native.jsonl"))
    ap.add_argument("--web", default=str(ROOT / "target" / "langs" / "web.jsonl"))
    ap.add_argument("--v8", default=str(ROOT / "target" / "langs" / "ref-ecs-scale-native.jsonl"))
    args = ap.parse_args()

    runs, probes, bad = load(args.native)
    vruns, _, _ = load(args.v8)
    paths = [p for p in ["rust", "rust-so", "nim", "v", "haxe-hlc", "moonbit", "moonbit-lto"]
             if any(k[0] == p for k in runs)]
    for n in SCALES:
        print(f"\n## Native, ms per frame, {n} entities\n")
        print(table(runs, bad, paths, "rust", "v8", "V8", vruns, [n]))
    print("\nReference rows from the large-scale ECS run (same harness and scenarios):\n")
    print(table(vruns, set(), ["rust", "v8", "quickjs", "luau-codegen"], "rust", "v8", "V8"))
    print("\n## Native call cost and reload\n")
    print(probes_table(probes, [p for p in paths if p != "rust"],
                       ["calls.echo_ns", "calls.host_call_ns", "reload.load_ms", "reload.unload_ms",
                        "reload.still_mapped", "reload.rss_growth_kib"]))

    wruns, wprobes, wbad = load(args.web)
    if wruns:
        wpaths = [p for p in ["web-rust", "web-js", "web-haxe-js", "web-rust-shared", "web-rust-copy",
                              "web-as-shared", "web-as-copy", "web-moonbit-shared", "web-moonbit-copy"]
                  if any(k[0] == p for k in wruns)]
        for n in SCALES:
            print(f"\n## Web, ms per frame, {n} entities\n")
            print(table(wruns, wbad, wpaths, "web-rust", "web-js", "JS", None, [n]))
        print("\n## Web bridge: copy time per frame (ms) and bytes copied per frame\n")
        out = ["| Path | " + " | ".join(f"{s} {n // 1000}k" for s in SCEN for n in SCALES) + " |",
               "|" + "---|" * (1 + len(SCEN) * len(SCALES))]
        for p in wpaths:
            if not p.endswith("-copy"):
                continue
            cells = []
            for s in SCEN:
                for n in SCALES:
                    recs = wruns.get((p, s, n))
                    if not recs:
                        cells.append("–")
                        continue
                    c = statistics.median(r["copy_ms_per_frame"] for r in recs)
                    b = statistics.median(r["copied_bytes_per_frame"] for r in recs)
                    cells.append(f"{fmt(c)} ms, {b / 2**20:.1f} MiB")
            out.append(f"| {p} | " + " | ".join(cells) + " |")
        print("\n".join(out))
        print("\n## Web call cost (ns per call)\n")
        print(probes_table(wprobes, [p for p in wpaths if p != "web-rust"], ["calls.echo_ns", "calls.host_call_ns"]))


if __name__ == "__main__":
    main()

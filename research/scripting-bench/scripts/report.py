#!/usr/bin/env python3
"""Turns `native.jsonl` and `web.jsonl` into Markdown tables.

For each configuration and benchmark it takes the median of every repetition (a process run
natively, a page load in the browser) and prints the median of those medians with their range
(min-max across repetitions). For `gc` it prints p50, p99 and max frame times the same way.
Records whose result check failed are marked with `!`.

Usage: report.py [results dir]
"""

import json
import statistics
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent.parent
BENCHES = ["integrate", "integrate_nocopy", "mandel", "host_call", "callback"]


def pct(xs, p):
    xs = sorted(xs)
    k = (len(xs) - 1) * p
    lo, hi = int(k), min(int(k) + 1, len(xs) - 1)
    return xs[lo] + (xs[hi] - xs[lo]) * (k - lo)


def fmt(v):
    if v >= 100:
        return f"{v:.0f}"
    if v >= 10:
        return f"{v:.1f}"
    if v >= 1:
        return f"{v:.2f}"
    return f"{v:.3f}"


def cell(vals, ok=True):
    if not vals:
        return "–"
    m = statistics.median(vals)
    s = fmt(m)
    if len(vals) > 1:
        s += f" ({fmt(min(vals))}–{fmt(max(vals))})"
    return s + ("" if ok else " !")


def load(path):
    recs = []
    if path.exists():
        for line in path.read_text().splitlines():
            if line.strip():
                recs.append(json.loads(line))
    return recs


def table(recs, title):
    by = defaultdict(lambda: defaultdict(list))
    ok = defaultdict(lambda: True)
    order = []
    errors = []
    sizes = []
    for r in recs:
        if "error" in r:
            errors.append(r)
            continue
        if r.get("bench") == "binary_size":
            sizes.append(r)
            continue
        if "samples" not in r:
            continue
        c = r["config"]
        if c not in order:
            order.append(c)
        by[c][r["bench"]].append(r["samples"])
        ok[(c, r["bench"])] &= r.get("ok", True)
    print(f"### {title}\n")
    print("| runtime | startup ms | integrate ms/frame | integrate, no copy | mandel ms | host call ns | callback ns |")
    print("|---|---|---|---|---|---|---|")
    for c in order:
        row = [c, cell([s[0] for s in by[c]["startup"]])]
        for b in BENCHES:
            row.append(cell([statistics.median(s) for s in by[c][b]], ok[(c, b)]))
        print("| " + " | ".join(row) + " |")
    print("\n| runtime | gc p50 ms | gc p99 ms | gc max ms |")
    print("|---|---|---|---|")
    for c in order:
        g = by[c]["gc"]
        if not g:
            continue
        print(f"| {c} | {cell([pct(s, .5) for s in g], ok[(c, 'gc')])} | "
              f"{cell([pct(s, .99) for s in g])} | {cell([max(s) for s in g])} |")
    if sizes:
        print("\n| binary | bytes | stripped |")
        print("|---|---|---|")
        for s in sizes:
            print(f"| {s['binary']} | {s['bytes']} | {s['stripped']} |")
    for e in errors:
        print(f"\nerror in {e.get('config')} rep {e.get('rep')}: {e.get('error', '')[-400:]}")
    print()


def main():
    d = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "target" / "scripting-bench" / "results"
    table(load(d / "native.jsonl"), "Native")
    web = load(d / "web.jsonl")
    for r in web:
        if r.get("bench") == "browser":
            print(f"Browser: {r['user_agent']} (agent-browser {r['agent_browser']}, headed={r['headed']})\n")
    table([r for r in web if r.get("bench") != "browser"], "Browser")


if __name__ == "__main__":
    main()

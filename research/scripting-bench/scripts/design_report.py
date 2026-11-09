#!/usr/bin/env python3
"""Summarises target/scripting-bench/design/ (written by design_run.sh): per configuration and
benchmark the median of the per-run medians with the range across runs, the TypeScript strip
times, the web sizes, and which operations the JS engines agree on bit for bit."""

import json
import statistics
from collections import defaultdict
from pathlib import Path

D = Path(__file__).resolve().parent.parent.parent.parent / "target" / "scripting-bench" / "design"


def load(name):
    p = D / name
    if not p.exists():
        return []
    return [json.loads(line) for line in p.read_text().splitlines() if line.startswith("{")]


def med(xs):
    return statistics.median(xs)


def table(records, title):
    cells = defaultdict(list)
    for r in records:
        if "samples" not in r or not r.get("samples") or r.get("bench") == "mathbits":
            continue
        cells[(r.get("config", r["runtime"]), r["bench"], r["unit"])].append(med(r["samples"]))
    print(f"## {title}\n")
    print("| config | bench | median | range | unit |\n|---|---|---|---|---|")
    for (c, b, u), v in sorted(cells.items()):
        print(f"| {c} | {b} | {med(v):.4g} | {min(v):.4g}–{max(v):.4g} | {u} |")
    print()


def mathbits():
    engines = {}
    for r in load("math-native.jsonl"):
        engines[r["engine"]] = r["bits"]
    seen = set()
    for r in load("web.jsonl"):
        if r.get("bench") == "mathbits" and r["runtime"] not in seen:
            seen.add(r["runtime"])
            engines[r["runtime"]] = json.loads(r["note"])
    if not engines:
        return
    names = list(engines)
    ref = names[0]
    print("## Bit agreement (blocks of 1,000 results differing from " + ref + ")\n")
    print("| op | " + " | ".join(names[1:]) + " |\n|---|" + "---|" * (len(names) - 1))
    for op in engines[ref]:
        row = []
        for n in names[1:]:
            a, b = engines[ref][op]["blocks"], engines[n][op]["blocks"]
            row.append(str(sum(x != y for x, y in zip(a, b))))
        print(f"| {op} | " + " | ".join(row) + " |")
    print()
    # Pairwise agreement among the non-reference engines too.
    print("Engines agreeing on every block, per op:\n")
    for op in engines[ref]:
        groups = defaultdict(list)
        for n in names:
            groups[engines[n][op]["all"]].append(n)
        print(f"- {op}: " + " / ".join(", ".join(g) for g in groups.values()))
    print()


def main():
    table(load("web.jsonl"), "Browser")
    table(load("ts-native.jsonl"), "TypeScript stripping, native")
    mathbits()
    sizes = D / "sizes.txt"
    if sizes.exists():
        print("## Sizes\n\n```\n" + sizes.read_text() + "```")


if __name__ == "__main__":
    main()

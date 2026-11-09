#!/usr/bin/env python3
"""Replaces configurations in the main results with reruns and writes `results/final/`.

Usage: merge.py TAG CONFIG,...   (records of those configs come from native-TAG.jsonl and
web-TAG.jsonl instead of native.jsonl and web.jsonl)
"""

import json
import sys
from pathlib import Path

R = Path(__file__).resolve().parent.parent.parent.parent / "target" / "scripting-bench" / "results"


def merge(base, extra, drop):
    out = [l for l in base.read_text().splitlines()
           if l.strip() and json.loads(l).get("config") not in drop]
    if extra.exists():
        out += [l for l in extra.read_text().splitlines()
                if l.strip() and json.loads(l).get("bench") not in ("browser", "browser_versions")]
    return "\n".join(out) + "\n"


def main():
    tag, drop = sys.argv[1], set(sys.argv[2].split(","))
    final = R / "final"
    final.mkdir(exist_ok=True)
    src_n = final / "native.jsonl" if (final / "native.jsonl").exists() else R / "native.jsonl"
    src_w = final / "web.jsonl" if (final / "web.jsonl").exists() else R / "web.jsonl"
    n = merge(src_n, R / f"native-{tag}.jsonl", drop)
    w = merge(src_w, R / f"web-{tag}.jsonl", drop)
    (final / "native.jsonl").write_text(n)
    (final / "web.jsonl").write_text(w)


if __name__ == "__main__":
    main()

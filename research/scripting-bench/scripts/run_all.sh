#!/bin/bash
# Builds everything, then runs the native suite, the browser suite and the size measurements
# one after another (never in parallel, so runs do not disturb each other's timings). Results go
# to target/scripting-bench/results/ (replaced).
set -u
cd "$(dirname "$0")/.."
r=../../target/scripting-bench/results
mkdir -p "$r"
bash scripts/build.sh
bash scripts/build_web.sh
rm -f "$r/native.jsonl" "$r/web.jsonl" "$r/sizes.txt"
python3 scripts/run_native.py --reps 3
python3 scripts/run_web.py --reps 3
bash scripts/web_sizes.sh > "$r/sizes.txt"
bash scripts/build_web.sh > /dev/null
python3 scripts/report.py > "$r/report.md"
echo "run_all done"

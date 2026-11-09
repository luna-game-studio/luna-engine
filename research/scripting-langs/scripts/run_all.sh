#!/bin/bash
# Builds everything and runs the native and browser measurements one after another (so they do
# not disturb each other). Records go to target/langs/{native,web}.jsonl (replaced) and to stdout.
set -u
cd "$(dirname "$0")/.."
bash scripts/build.sh || exit 1
bash scripts/build_web.sh > /dev/null || exit 1
rm -f ../../target/langs/native.jsonl ../../target/langs/web.jsonl
python3 scripts/run_native.py --reps 3 --probes || exit 1
python3 scripts/run_web.py --reps 3 || exit 1
echo "run_all done"

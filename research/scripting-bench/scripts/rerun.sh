#!/bin/bash
# Rebuilds and reruns some configurations into their own result files, natively and in the
# browser. Usage: rerun.sh <tag> <native configs,...> <browser paths,...> [packages...]
set -u
cd "$(dirname "$0")/.."
tag=$1 native=$2 web=$3
shift 3
r=../../target/scripting-bench/results
bash scripts/build.sh "$@"
[ -n "$web" ] && bash scripts/build_web.sh > /dev/null
[ -n "$native" ] && python3 scripts/run_native.py --reps 3 --only "$native" --out "$r/native-$tag.jsonl"
[ -n "$web" ] && python3 scripts/run_web.py --reps 3 --rt "$web" --out "$r/web-$tag.jsonl"
echo "rerun done"

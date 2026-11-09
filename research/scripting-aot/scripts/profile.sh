#!/bin/bash
# Builds, then prints each system's time per frame: profile.sh <scenario> <scale> <path>...
cd "$(dirname "$0")/.." || exit 1
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
cargo build --release 2>&1 | grep -E '^error|-->' | head -40
scen=$1 n=$2
shift 2
for p in "$@"; do
  PROFILE=1 FRAMES=${FRAMES:-50} taskset -c 0-11 ../../target/release/"$p" "$scen" "$n" 2>&1 | grep -v '^{'
done

#!/bin/bash
# Builds the benchmark with V8 and runs it pinned to cores 0-11 (on the build machine, through
# slot.sh); the table goes to stdout and to target/script-authoring/bench.md.
cd "$(dirname "$0")/.." || exit 1
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
cargo build --release --features v8 --bin bench || exit 1
mkdir -p ../../target/script-authoring
taskset -c 0-11 ../../target/release/bench "$@" | tee ../../target/script-authoring/bench.md

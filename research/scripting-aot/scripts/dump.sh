#!/bin/bash
# Prints the bytecode of the bench script's systems (on the build machine, through slot.sh).
cd "$(dirname "$0")/.." || exit 1
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
cargo build --release -q -p bc2rs 2>&1 | grep -E '^(error|warning)|-->|^\s+\|' | head -60
mkdir -p ../../target/scripting-aot
../../target/release/bc2rs dump "$@" > ../../target/scripting-aot/bytecode.txt
echo "exit $?"

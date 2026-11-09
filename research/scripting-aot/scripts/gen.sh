#!/bin/bash
# Runs the translators: writes the generated Rust modules and prints each translator's time and
# output size (on the build machine, through slot.sh).
cd "$(dirname "$0")/.." || exit 1
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
set -e
cargo build --release -q -p ts2rs -p bc2rs
../../target/release/ts2rs rt-aot-ts/src/gen.rs
../../target/release/bc2rs gen rt-aot-bc/src/gen.rs

#!/bin/bash
# The prototype's tests, then its benchmark (run it through slot.sh).
cd "$(dirname "$0")/.." || exit 1
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
cargo fmt --check || exit 1
cargo test -q 2>&1 | grep -v '^\s*Compiling' || exit 1
exec scripts/bench.sh

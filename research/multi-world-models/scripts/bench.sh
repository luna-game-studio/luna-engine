#!/bin/bash
# The release benchmark of child Worlds, pinned to cores 0-11 (run it through slot.sh).
cd "$(dirname "$0")/.." || exit 1
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
cargo build -q --release --bin bench || exit 1
exec taskset -c 0-11 ../../target/release/bench "$@"

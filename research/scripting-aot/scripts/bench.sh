#!/bin/bash
# Builds every path in release and runs `run.py` with the given arguments (on the build
# machine, through slot.sh).
cd "$(dirname "$0")/.." || exit 1
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
cargo build --release 2>&1 | grep -E '^(error|warning)|-->|Finished' | head -60
[ "${PIPESTATUS[0]}" -eq 0 ] || exit 1
exec python3 scripts/run.py "$@"

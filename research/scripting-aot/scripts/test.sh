#!/bin/bash
# Regenerates both modules, then runs the translators' and prototype A's tests (on the build
# machine, through slot.sh).
cd "$(dirname "$0")/.." || exit 1
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
scripts/gen.sh || exit 1
cargo test --release -p ts2rs -p bc2rs -p rt-aot-bc 2>&1 | grep -E '^(error|warning: unused)|-->|^test |test result|panicked|assert' | head -80
exit "${PIPESTATUS[0]}"

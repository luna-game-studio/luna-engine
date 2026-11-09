#!/bin/bash
# Runs prototype B's translator on luna's example script modules (on the build machine, through
# slot.sh).
cd "$(dirname "$0")/.." || exit 1
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
cargo build --release -q -p ts2rs || exit 1
for f in ../../crates/luna-script/examples/*/*.ts; do
  echo "== $f"
  ../../target/release/ts2rs /dev/null "$f"
done
exit 0

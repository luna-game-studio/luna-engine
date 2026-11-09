#!/bin/bash
# Runs cargo in this workspace with the given arguments (on the build machine, through slot.sh).
cd "$(dirname "$0")/.." || exit 1
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
exec cargo "$@"

#!/bin/bash
# Builds the native runtime binaries in release, one package at a time.
# Usage: build.sh [package...]
set -u
cd "$(dirname "$0")/../.."
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
pkgs=("$@")
[ ${#pkgs[@]} = 0 ] && pkgs=(ecs-rt-native ecs-rt-v8 ecs-rt-quickjs ecs-rt-luau)
fail=()
for p in "${pkgs[@]}"; do
  echo "=== $p"
  cargo build --release -p "$p" || fail+=("$p")
done
echo "failed: ${fail[*]:-none}"
[ ${#fail[@]} = 0 ]

#!/bin/bash
# Builds the wasm guest and every runtime binary in release, one package at a time (the Lua
# crates enable mutually exclusive mlua features). `build.sh check` only type-checks.
# Usage: build.sh [check] [package...]
set -u
cd "$(dirname "$0")/.."
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
mode=build
if [ "${1:-}" = check ]; then mode=check; shift; fi
pkgs=("$@")
if [ ${#pkgs[@]} = 0 ]; then
  pkgs=(rt-native rt-lua54 rt-lua55 rt-luajit rt-luau rt-quickjs rt-boa rt-v8 rt-rhai rt-rhai-grain rt-rune rt-koto rt-wasmtime rt-wasmer rt-wasmi)
fi
fail=()
cargo $mode --release -p bench-guest --target wasm32-unknown-unknown || fail+=(bench-guest)
for p in "${pkgs[@]}"; do
  echo "=== $p"
  cargo $mode --release -p "$p" || fail+=("$p")
done
if [ "$mode" = build ]; then
  # wasmi built with the engine's release profile (cargo defaults), into a target-triple dir.
  cargo build --profile engine --target x86_64-unknown-linux-gnu -p rt-wasmi || fail+=(rt-wasmi-engine-profile)
fi
echo "failed: ${fail[*]:-none}"
[ ${#fail[@]} = 0 ]

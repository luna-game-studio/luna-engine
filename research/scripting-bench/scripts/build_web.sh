#!/bin/bash
# Builds the browser harness into web/www: the engine module (wasm-bindgen), the guest module and
# the JS script. Needs the wasm32 target and a wasm-bindgen CLI matching the crate (0.2.130).
set -eu
cd "$(dirname "$0")/.."
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
t=../../target/wasm32-unknown-unknown/release
cargo build --release -p bench-guest --target wasm32-unknown-unknown
RUSTFLAGS='--cfg getrandom_backend="wasm_js" -C link-arg=--export-table' \
  cargo build --release -p bench-web --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir web/www/pkg "$t/bench_web.wasm"
# The same module with wasm tail calls, which lets wasmi use its tail-call dispatch. Its own
# target dir (named to match the build machine's sync exclusions) keeps the two builds cached.
RUSTFLAGS='--cfg getrandom_backend="wasm_js" -C target-feature=+tail-call' \
  cargo build --release -p bench-web --target wasm32-unknown-unknown \
  --no-default-features --features wasmi --target-dir ../../target/tc-unknown-build
wasm-bindgen --target web --out-dir web/www/pkg-tc \
  ../../target/tc-unknown-build/wasm32-unknown-unknown/release/bench_web.wasm
cp "$t/bench_guest.wasm" web/www/guest.wasm
cp scripts/bench.js scripts/bench.luau scripts/web_driver.luau scripts/mathbits.js scripts/turret.ts web/www/
# The official Luau web build, downloaded once into web/www/vendor (not committed).
[ -f web/www/vendor/Luau.Web.js ] || { mkdir -p web/www/vendor && curl -sfL -o web/www/vendor/Luau.Web.js https://github.com/luau-lang/luau/releases/download/0.746/Luau.Web.js; }
ls -l web/www web/www/pkg "$t/bench_guest.wasm" "$t/bench_web.wasm"

#!/bin/bash
# Size of the browser engine module with no embedded runtime and with each one alone, after
# wasm-bindgen (no wasm-opt), raw and gzipped. Rebuilds the full module last.
set -eu
cd "$(dirname "$0")/.."
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
export RUSTFLAGS='--cfg getrandom_backend="wasm_js" -C link-arg=--export-table'
t=../../target/wasm32-unknown-unknown/release
out=../../target/scripting-bench/sizes
mkdir -p "$out"
for f in none wasmi quickjs rhai boa default; do
  case $f in
    none) args=(--no-default-features) ;;
    default) args=() ;;
    *) args=(--no-default-features --features "$f") ;;
  esac
  cargo build --release -p bench-web --target wasm32-unknown-unknown "${args[@]}" >/dev/null 2>&1
  wasm-bindgen --target web --out-dir "$out/$f" "$t/bench_web.wasm"
  w="$out/$f/bench_web_bg.wasm"
  echo "web-size $f $(stat -c %s "$w") $(gzip -9 -c "$w" | wc -c)"
done
g="$t/bench_guest.wasm"
echo "web-size guest $(stat -c %s "$g") $(gzip -9 -c "$g" | wc -c)"

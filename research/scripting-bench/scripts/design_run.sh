#!/bin/bash
# The measurements behind the scripting design's open questions, one after another:
# 1. fuel for wasm modules on an engine without fuel: the guest rewritten to meter itself, run
#    by wasmtime natively (against wasmtime's own fuel) and by Chrome's WebAssembly engine;
# 2. TypeScript stripping with oxc and swc: time natively and in the browser, size in the web
#    module;
# 3. whether QuickJS-NG, V8 and Chrome's JS agree bit for bit on arithmetic and `Math`.
# Results go to target/scripting-bench/design/ (replaced). Usage: design_run.sh [step...]
set -u
cd "$(dirname "$0")/.."
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
d=../../target/scripting-bench/design
rel=../../target/release
mkdir -p "$d"
steps=("$@")
[ ${#steps[@]} = 0 ] && steps=(build fuel ts math web sizes)
want() { [[ " ${steps[*]} " == *" $1 "* ]]; }

if want build; then
  cargo build --release -p bench-guest --target wasm32-unknown-unknown || exit 1
  cargo build --release -p bench-fuel -p bench-ts -p rt-quickjs -p rt-v8 -p rt-wasmtime || exit 1
fi
if want fuel; then
  "$rel/fuel-inject" ../../target/wasm32-unknown-unknown/release/bench_guest.wasm "$d/guest-metered.wasm" > "$d/fuel-inject.jsonl" || exit 1
  rm -f "$d/native.jsonl"
  python3 scripts/run_native.py --reps 3 --out "$d/native.jsonl" \
    --only wasmtime-cranelift-none,wasmtime-cranelift-fuel,wasmtime-cranelift-epoch,wasmtime-cranelift-metered || exit 1
fi
if want ts; then
  rm -f "$d/ts-native.jsonl"
  for rep in 1 2 3; do taskset -c 0-11 "$rel/ts-strip" "$d/ts-out" >> "$d/ts-native.jsonl" || exit 1; done
fi
if want math; then
  { "$rel/mathbits-quickjs"; "$rel/mathbits-v8"; V8_JITLESS=1 "$rel/mathbits-v8"; } > "$d/math-native.jsonl" || exit 1
fi
if want web; then
  bash scripts/build_web.sh > "$d/build_web.log" 2>&1 || { tail -30 "$d/build_web.log"; exit 1; }
  rm -f "$d/web.jsonl"
  python3 scripts/run_web.py --reps 3 --rt wasm-jit,wasm-jit-fuel,ts,mathbits --out "$d/web.jsonl" || exit 1
fi
if want sizes; then
  export RUSTFLAGS='--cfg getrandom_backend="wasm_js" -C link-arg=--export-table'
  t=../../target/wasm32-unknown-unknown/release
  rm -f "$d/sizes.txt"
  for f in none ts-oxc ts-swc fuel quickjs; do
    case $f in
      none) args=(--no-default-features) ;;
      *) args=(--no-default-features --features "$f") ;;
    esac
    cargo build --release -p bench-web --target wasm32-unknown-unknown "${args[@]}" > /dev/null 2>&1 || { echo "web-size $f failed" >> "$d/sizes.txt"; continue; }
    wasm-bindgen --target web --out-dir "$d/sizes/$f" "$t/bench_web.wasm"
    w="$d/sizes/$f/bench_web_bg.wasm"
    echo "web-size $f $(stat -c %s "$w") $(gzip -9 -c "$w" | wc -c)" >> "$d/sizes.txt"
    if command -v wasm-opt > /dev/null; then
      wasm-opt -Oz --all-features "$w" -o "$w.opt" &&
      echo "web-size-opt $f $(stat -c %s "$w.opt") $(gzip -9 -c "$w.opt" | wc -c)" >> "$d/sizes.txt"
    fi
  done
  for b in fuel-inject ts-strip; do
    strip -o "$d/$b.stripped" "$rel/$b" && echo "native-size $b $(stat -c %s "$d/$b.stripped")" >> "$d/sizes.txt"
  done
  cat "$d/sizes.txt"
fi
echo "design_run done: ${steps[*]}"

#!/bin/bash
# Everything but the timings (run.py): translator time and output, the generated functions'
# machine code size, binary sizes, the generated crates' rebuild time, checkpoint counts, and
# whether prototype B's module builds for wasm32. Writes target/scripting-aot/measure.txt (on
# the build machine, through slot.sh).
cd "$(dirname "$0")/.." || exit 1
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
REL=../../target/release
mkdir -p ../../target/scripting-aot
exec > >(tee ../../target/scripting-aot/measure.txt) 2>&1

echo "== translators, 3 runs each"
for _ in 1 2 3; do scripts/gen.sh | grep translator; done
cargo build --release -q 2>&1 | grep -E '^error'

echo "== machine code of the generated system functions (nm, bytes)"
for b in aot-ts aot-bc; do
  nm -S -C --size-sort "$REL/$b" | grep -E ' (rt_aot_[a-z]+::generated::)?sys_[0-9]+' | awk -v b="$b" '{ s += strtonum("0x" $2); print b, $2, $4 } END { print b, "total", s }'
done

echo "== stripped binaries (bytes)"
for b in rust aot-ts aot-bc quickjs v8; do
  strip -o "$REL/stripped-$b" "$REL/$b" && stat -c "%n %s" "$REL/stripped-$b"
done

echo "== rebuild after the generated module changes, release profile of the bench (fat LTO, 1 codegen unit)"
for c in rt-aot-ts rt-aot-bc; do
  touch "$c/src/gen.rs"
  /usr/bin/time -f "$c %e s" cargo build --release -q -p "$c"
done

echo "== the same, cargo's default release profile (no LTO, 16 codegen units)"
T=(--release --target x86_64-unknown-linux-gnu --config profile.release.lto=false --config profile.release.codegen-units=16)
cargo build -q "${T[@]}" -p rt-aot-ts -p rt-aot-bc
for c in rt-aot-ts rt-aot-bc; do
  touch "$c/src/gen.rs"
  /usr/bin/time -f "$c %e s" cargo build -q "${T[@]}" -p "$c"
done

echo "== checkpoints over 20 frames at 100k (interpreted from the interrupt handler, x10,000)"
for s in integrate frame random10 events10; do taskset -c 0-11 "$REL/aot-bc" fuel "$s" 100000; done

echo "== prototype B's module for wasm32-unknown-unknown"
rustup target list --installed
cargo build --release -q --target wasm32-unknown-unknown -p rt-aot-ts 2>&1 | tail -5
ls -l ../../target/wasm32-unknown-unknown/release/aot-ts.wasm 2>&1

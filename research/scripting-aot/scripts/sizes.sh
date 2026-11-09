#!/bin/bash
# The generated system functions' machine code (nm) and the generated crates' rebuild times
# (on the build machine, through slot.sh). Appends to target/scripting-aot/measure.txt.
cd "$(dirname "$0")/.." || exit 1
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
REL=../../target/release
exec > >(tee -a ../../target/scripting-aot/measure.txt) 2>&1
TIMEFORMAT=%R

echo "== machine code of the generated system functions (nm, bytes)"
for b in aot-ts aot-bc; do
  nm -S -C --size-sort "$REL/$b" | grep -E 'sys_[0-9]+' | awk -v b="$b" '{ s += strtonum("0x" $2); print b, strtonum("0x" $2), $4 } END { print b, "total", s }'
done

echo "== rebuild after the generated module changes, s (fat LTO, 1 codegen unit)"
for c in rt-aot-ts rt-aot-bc; do
  for _ in 1 2 3; do
    touch "$c/src/gen.rs"
    echo -n "$c "
    { time cargo build --release -q -p "$c" 2>/dev/null; } 2>&1
  done
done

echo "== the same, cargo's default release profile (no LTO, 16 codegen units), s"
T=(--release --target x86_64-unknown-linux-gnu --config profile.release.lto=false --config profile.release.codegen-units=16)
cargo build -q "${T[@]}" -p rt-aot-ts -p rt-aot-bc 2>/dev/null
for c in rt-aot-ts rt-aot-bc; do
  for _ in 1 2 3; do
    touch "$c/src/gen.rs"
    echo -n "$c "
    { time cargo build -q "${T[@]}" -p "$c" 2>/dev/null; } 2>&1
  done
done

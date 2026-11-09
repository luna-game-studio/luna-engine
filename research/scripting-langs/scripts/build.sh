#!/bin/bash
# Builds the native side: the host binary, the Rust script library and each language's script
# library, into target/langs/lib/. Usage: build.sh [step...] (default: all). The toolchains come
# from install.sh, under $HOME/tools.
set -u
cd "$(dirname "$0")/.."
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
HERE=$PWD
T=$HOME/tools
OUT=$HERE/../../target/langs/lib
GEN=$HERE/../../target/langs/gen
mkdir -p "$OUT" "$GEN"
steps=("$@")
[ ${#steps[@]} = 0 ] && steps=(rust nim v haxe moonbit)
want() { [[ " ${steps[*]} " == *" $1 "* ]]; }
fail=0
step() { echo "== $1"; }
ok() { echo "-- $1: $(stat -c %s "$2") bytes"; }

if want rust; then
  step rust
  cargo build --release -p langs-native -p rust-script || exit 1
  cp ../../target/release/librust_script.so "$OUT/librust.so" && ok rust "$OUT/librust.so"
fi

if want nim; then
  step nim
  N=$T/nim-2.4.0/bin/nim
  # ARC memory management, release checks off (-d:danger), gcc -O3 at the baseline x86-64 target as Rust.
  if $N c --app:lib --noMain:on --mm:arc -d:danger --opt:speed --threads:off \
      --nimcache:"$GEN/nim" -o:"$OUT/libnim.so" langs/nim/systems.nim; then
    ok nim "$OUT/libnim.so"
  else
    echo "nim failed"; fail=1
  fi
fi

if want v; then
  step v
  export VMODULES=$T/v-0.5.2/.vmodules VCACHE=$HOME/.cache/vcache
  if $T/v-0.5.2/v -prod -shared -gc none -enable-globals -cc gcc \
      -o "$OUT/libv" langs/v/systems.v; then
    ok v "$OUT/libv.so"
  else
    echo "v failed"; fail=1
  fi
fi

HAXE=$T/haxe-4.3.7
HL=$T/hashlink-9033670
if want haxe; then
  # Haxe to C through HashLink's HL/C, compiled with gcc against libhl (its GC and runtime).
  step haxe
  rm -rf "$GEN/hl" && mkdir -p "$GEN/hl"
  mkdir -p "$HAXE/lib"
  PATH=$HAXE:$PATH HAXELIB_PATH=$HAXE/lib HAXE_STD_PATH=$HAXE/std \
    $HAXE/haxe -cp langs/haxe -main Systems -D hl-ver=1.15.0 -hl "$GEN/hl/systems.c"
  echo "haxe exit $?"
  if [ -s "$GEN/hl/systems.c" ] &&
      gcc -O3 -fPIC -shared -std=gnu11 -I"$GEN/hl" -I"$HL/include" langs/haxe/glue.c \
        -L"$HL" -lhl -Wl,-rpath,"$HL" -lm -o "$OUT/libhaxe.so"; then
    ok haxe "$OUT/libhaxe.so"
  else
    echo "haxe failed"; fail=1
  fi
fi

MB=$T/moonbit-0.10.20+65efd5b93
if want moonbit; then
  # moon builds the C (and a static archive); the shared library is linked here from moon's C
  # output, the stubs and the runtime: once as moon compiles it (stubs in their own object, so
  # every column access is a call through the PLT) and once with link-time optimisation and no
  # semantic interposition, so the stubs can be inlined.
  step moonbit
  if ( cd langs/moonbit && PATH=$MB/bin:$PATH MOON_HOME=$MB moon build --target native --release --target-dir "$GEN/moon" ); then
    C=$GEN/moon/native/release/build/systems/systems.c
    RT="$MB/lib/runtime/runtime.c $MB/lib/runtime/env.c $MB/lib/runtime/utf.c $MB/lib/libmoonbitrun.o langs/moonbit/panic.c"
    if gcc -O3 -fPIC -shared -I"$MB/include" "$C" langs/moonbit/systems/stub.c $RT -lm -Wl,--no-undefined -o "$OUT/libmoonbit.so"; then
      ok moonbit "$OUT/libmoonbit.so"
    else
      echo "moonbit failed"; fail=1
    fi
    if gcc -O3 -flto -fno-semantic-interposition -fPIC -shared -I"$MB/include" "$C" langs/moonbit/systems/stub.c $RT -lm -Wl,--no-undefined -o "$OUT/libmoonbit-lto.so"; then
      ok moonbit-lto "$OUT/libmoonbit-lto.so"
    else
      echo "moonbit-lto failed"; fail=1
    fi
  else
    echo "moonbit failed"; fail=1
  fi
fi

exit $fail

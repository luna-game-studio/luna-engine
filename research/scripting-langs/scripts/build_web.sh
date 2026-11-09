#!/bin/bash
# Builds the browser side into web/www: the engine module (wasm-bindgen), the JavaScript systems,
# the Haxe systems compiled to JavaScript, and each language's script module twice, as
# `<lang>-shared.wasm` (imports the engine's memory; static data and stack at SCRIPT_BASE, 32 MiB)
# and `<lang>-copy.wasm` (its own memory). Usage: build_web.sh [step...] (default: all).
set -u
cd "$(dirname "$0")/.."
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
HERE=$PWD
T=$HOME/tools
WWW=$HERE/web/www
GEN=$HERE/../../target/langs/gen
W=../../target/wasm32-unknown-unknown/release
BASE=33554432
mkdir -p "$GEN"
steps=("$@")
[ ${#steps[@]} = 0 ] && steps=(engine js haxe rust as moonbit)
want() { [[ " ${steps[*]} " == *" $1 "* ]]; }
fail=0
size() { echo "-- $1: $(stat -c %s "$2") bytes, $(gzip -9 -c "$2" | wc -c) gzipped"; }

if want engine; then
  echo "== engine"
  cargo build --release -p langs-web --target wasm32-unknown-unknown || exit 1
  wasm-bindgen --target web --out-dir "$WWW/pkg" "$W/langs_web.wasm" || exit 1
  size engine "$WWW/pkg/langs_web_bg.wasm"
fi

if want js; then
  echo "== js"
  size js "$WWW/systems.js"
fi

if want haxe; then
  echo "== haxe"
  HAXE=$T/haxe-4.3.7
  if HAXE_STD_PATH=$HAXE/std $HAXE/haxe -cp langs/haxe -main Systems -D analyzer-optimize -js "$WWW/systems_hx.js"; then
    size haxe-js "$WWW/systems_hx.js"
  else
    echo "haxe failed"; fail=1
  fi
fi

if want rust; then
  echo "== rust"
  if cargo build --release -p rust-script --target wasm32-unknown-unknown; then
    cp "$W/rust_script.wasm" "$WWW/rust-copy.wasm" && size rust-copy "$WWW/rust-copy.wasm"
  else
    echo "rust copy failed"; fail=1
  fi
  if RUSTFLAGS="-C link-arg=--import-memory -C link-arg=--no-stack-first -C link-arg=--global-base=$BASE -C link-arg=-zstack-size=65536" \
      cargo build --release -p rust-script --target wasm32-unknown-unknown --target-dir ../../target/rust-shared; then
    cp ../../target/rust-shared/wasm32-unknown-unknown/release/rust_script.wasm "$WWW/rust-shared.wasm" &&
      size rust-shared "$WWW/rust-shared.wasm"
  else
    echo "rust shared failed"; fail=1
  fi
fi

if want as; then
  echo "== as"
  ASC=$T/assemblyscript-0.28.20/node_modules/.bin/asc
  common=(langs/as/systems.ts -O3 --runtime stub --noAssert --use abort=)
  if $ASC "${common[@]}" -o "$WWW/as-copy.wasm" &&
      $ASC "${common[@]}" --importMemory --memoryBase $BASE -o "$WWW/as-shared.wasm"; then
    size as-copy "$WWW/as-copy.wasm"
    size as-shared "$WWW/as-shared.wasm"
  else
    echo "as failed"; fail=1
  fi
fi

if want moonbit; then
  echo "== moonbit"
  MB=$T/moonbit-0.10.20+65efd5b93
  for mode in copy shared; do
    src=$GEN/moonsrc-$mode
    rm -rf "$src" && mkdir -p "$src"
    cp -r langs/moonbit/moon.mod langs/moonbit/systems "$src/"
    if [ $mode = shared ]; then
      extra="\"import-memory\": {\"module\": \"env\", \"name\": \"memory\"}, \"heap-start-address\": $BASE,"
    else
      extra="\"export-memory-name\": \"memory\","
    fi
    sed -i "s#\"exports\": \[#$extra \"exports\": [#" "$src/systems/moon.pkg"
    if ( cd "$src" && PATH=$MB/bin:$PATH MOON_HOME=$MB moon build --target wasm --release --target-dir "$GEN/moon-$mode" ); then
      cp "$GEN/moon-$mode/wasm/release/build/systems/systems.wasm" "$WWW/moonbit-$mode.wasm" &&
        size "moonbit-$mode" "$WWW/moonbit-$mode.wasm"
    else
      echo "moonbit $mode failed"; fail=1
    fi
  done
fi

ls -l "$WWW"
exit $fail

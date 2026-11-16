#!/usr/bin/env bash
# Builds the browser demo into examples/demo/web/pkg: the wasm module, with the project's compiled
# modules (`luna-demo module build --web --release`), and the demo's web pack
# (`assets/packages/web.luna` cooked by the asset tool with the demo's modules into
# `web/pkg/demo.lpk`), which the page fetches. Needs the wasm32-unknown-unknown target and a
# wasm-bindgen CLI of the same version as the wasm-bindgen crate in Cargo.lock.
set -euo pipefail
root="$(cd "$(dirname "$0")/../../.." && pwd)"
cd "$root"
# The crate the web build links the project's compiled modules from.
cargo run -q -p luna-demo -- module build --web --release
cargo build --release -p luna-demo --lib --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir examples/demo/web/pkg \
  target/wasm32-unknown-unknown/release/luna_demo.wasm
cargo run -q -p luna-demo -- asset pack web
echo "built examples/demo/web/pkg; serve with: python3 -m http.server 8080 -d examples/demo/web"

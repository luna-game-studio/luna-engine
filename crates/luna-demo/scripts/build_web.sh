#!/usr/bin/env bash
# Builds the browser demo into crates/luna-demo/web/pkg: the wasm module and the demo's web pack
# (`assets/packages/web.luna` cooked by the asset tool with the demo's modules into
# `web/pkg/demo.lpk`), which the page fetches. Needs the wasm32-unknown-unknown target and a
# wasm-bindgen CLI of the same version as the wasm-bindgen crate in Cargo.lock.
set -euo pipefail
root="$(cd "$(dirname "$0")/../../.." && pwd)"
cd "$root"
cargo build --release -p luna-demo --lib --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir crates/luna-demo/web/pkg \
  target/wasm32-unknown-unknown/release/luna_demo.wasm
cargo run -q -p luna-demo -- asset pack web
echo "built crates/luna-demo/web/pkg; serve with: python3 -m http.server 8080 -d crates/luna-demo/web"

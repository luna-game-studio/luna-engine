#!/usr/bin/env bash
# Builds the browser demo into crates/luna-demo/web/pkg. Needs the wasm32-unknown-unknown target
# and a wasm-bindgen CLI of the same version as the wasm-bindgen crate in Cargo.lock.
set -euo pipefail
root="$(cd "$(dirname "$0")/../../.." && pwd)"
cd "$root"
cargo build --release -p luna-demo --lib --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir crates/luna-demo/web/pkg \
  target/wasm32-unknown-unknown/release/luna_demo.wasm
echo "built crates/luna-demo/web/pkg; serve with: python3 -m http.server 8080 -d crates/luna-demo/web"

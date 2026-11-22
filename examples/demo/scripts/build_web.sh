#!/usr/bin/env bash
# Builds the browser demo into examples/demo/web/pkg: the wasm module, which links the project's
# compiled modules (its build script compiles them), and the demo's web pack
# cooked by the asset tool into `web/pkg/relay.lpk`, which the page fetches. Needs the wasm32-unknown-unknown target and a
# wasm-bindgen CLI of the same version as the wasm-bindgen crate in Cargo.lock.
set -euo pipefail
root="$(cd "$(dirname "$0")/../../.." && pwd)"
cd "$root"
cargo build --release -p luna-demo --lib --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir examples/demo/web/pkg \
  target/wasm32-unknown-unknown/release/luna_demo.wasm
cargo run -q -p luna-demo -- asset pack relay
if [[ "${1:-}" == "--fixture" ]]; then
  cargo run -q -p luna-demo -- asset pack web
fi
echo "built examples/demo/web/pkg; serve with: python3 -m http.server 8080 -d examples/demo/web"

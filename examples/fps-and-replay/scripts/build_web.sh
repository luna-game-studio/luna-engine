#!/usr/bin/env bash
# Builds the browser demo into examples/fps-and-replay/web/pkg: the wasm module, which links the project's
# compiled modules (its build script compiles them), and the demo's web pack
# cooked by the asset tool into `web/pkg/fps-and-replay.lpk`, which the page fetches. Needs the wasm32-unknown-unknown target and a
# wasm-bindgen CLI of the same version as the wasm-bindgen crate in Cargo.lock.
set -euo pipefail
root="$(cd "$(dirname "$0")/../../.." && pwd)"
cd "$root"
cargo build --release -p fps-and-replay --lib --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir examples/fps-and-replay/web/pkg \
  target/wasm32-unknown-unknown/release/fps_and_replay.wasm
cargo run -q -p fps-and-replay -- asset pack fps-and-replay
if [[ "${1:-}" == "--fixture" ]]; then
  cargo run -q -p fps-and-replay -- asset pack web
fi
echo "built examples/fps-and-replay/web/pkg; serve with: python3 -m http.server 8080 -d examples/fps-and-replay/web"

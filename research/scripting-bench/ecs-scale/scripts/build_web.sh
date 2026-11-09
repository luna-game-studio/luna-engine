#!/bin/bash
# Builds the browser side into ecs-scale/web/www: the engine module (wasm-bindgen) and the JS
# systems. Needs the wasm32 target and a wasm-bindgen CLI matching the crate (0.2.130).
set -eu
cd "$(dirname "$0")/../.."
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
RUSTFLAGS='--cfg getrandom_backend="wasm_js"' \
  cargo build --release -p ecs-web --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir ecs-scale/web/www/pkg ../../target/wasm32-unknown-unknown/release/ecs_web.wasm
# The module runs in a worker, where import maps do not apply: point QuickJS's `env` at its file.
sed -i 's#from "env"#from "../env.js"#' ecs-scale/web/www/pkg/ecs_web.js
cp ecs-scale/scripts/systems.js ecs-scale/web/www/
ls -l ecs-scale/web/www ecs-scale/web/www/pkg

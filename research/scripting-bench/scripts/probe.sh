#!/bin/bash
# Prints the build machine's toolchain, CPU and browser.
which wasm-bindgen agent-browser cc clang gcc python3 node cmake
wasm-bindgen --version
rustc -V; cargo -V
rustup target list --installed
nproc
lscpu | grep -E "Model name|Thread|Core|Socket|MHz|NUMA node"
df -h /var/tmp
agent-browser --version
ls "$HOME" "$HOME/.agent-browser" 2>/dev/null
ls /var/tmp/luna-remote/cargo-home/bin /var/tmp/luna-remote/npm/bin
find /var/tmp/luna-remote/home -maxdepth 6 -iname "*chrom*" 2>/dev/null | head

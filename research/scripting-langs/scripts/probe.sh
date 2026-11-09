#!/bin/bash
# Prints the build machine's toolchains and the libraries the language toolchains need.
echo "HOME=$HOME"
uname -a
for t in gcc g++ clang clang++ cc tcc node npm cmake make curl wget xz unzip git python3 chromium chromium-browser google-chrome agent-browser wasm-ld wasm-opt wasm-bindgen emcc lld ld.lld; do
  printf "%s: " "$t"; command -v "$t" || echo -
done
gcc --version | head -1
clang --version | head -1
node --version
clang -print-targets 2>/dev/null | grep -i wasm
ls "$HOME"; ls "$HOME/tools" 2>/dev/null
df -h /var/tmp | tail -1
nproc
ldconfig -p | grep -E "libgc\.|libSDL2|libGL\.|libpng|libvorbis|libuv|libmbedtls|libopenal|libturbojpeg|libsqlite3|libatomic|libneko" | head -20
ls /usr/include/SDL2 2>&1 | head -2
# A C library for wasm32 (Nim and V reach the web through C).
ls -d /usr/share/wasi-sysroot /usr/lib/wasi-libc /opt/wasi-sdk 2>&1
echo '#include <string.h>' | clang --target=wasm32-wasi -x c -c - -o /dev/null 2>&1 | head -2
lscpu | grep "Model name"
for c in $(find "$HOME/.cache" "$HOME/.agent-browser" -maxdepth 6 -name chrome -type f 2>/dev/null | head -3); do "$c" --version 2>/dev/null; done

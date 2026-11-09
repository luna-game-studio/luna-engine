#!/bin/bash
# Installs the language toolchains on the build machine, each under $HOME/tools/<name>-<version>/,
# from official release archives or the language's own package channel, at pinned versions.
# Downloads are cached in $HOME/.cache/langs-dl. Nothing is written elsewhere: no sudo, no system
# package manager, no shell profile edits. Usage: install.sh [name...] (default: all).
set -eu
T=$HOME/tools
DL=$HOME/.cache/langs-dl
mkdir -p "$T" "$DL"
want=("$@")
[ ${#want[@]} = 0 ] && want=(nim v haxe hashlink moonbit lobster assemblyscript)
on() { [[ " ${want[*]} " == *" $1 "* ]]; }

# dl <url> <file>: downloads once into the cache, prints the cached path.
dl() {
  local out="$DL/$2"
  if [ ! -s "$out" ]; then
    curl -fsSL --retry 3 -o "$out.part" "$1"
    mv "$out.part" "$out"
  fi
  echo "$out"
}

NIM=2.4.0
NIM_URL=https://nim-lang.org/download/nim-$NIM-linux_x64.tar.xz
NIM_SHA=23c1c83d9031c498a2b3ad0bce153b8905710d04eb5922cf8ebd8f9d12125743
V=0.5.2
V_URL=https://github.com/vlang/v/releases/download/$V/v_linux.zip
HAXE=4.3.7
HAXE_URL=https://github.com/HaxeFoundation/haxe/releases/download/$HAXE/haxe-$HAXE-linux64.tar.gz
HL=9033670
HL_URL=https://github.com/HaxeFoundation/hashlink/releases/download/latest/hashlink-$HL-linux-amd64.tar.gz
MOON=0.10.20+65efd5b93
MOON_ENC=0.10.20%2B65efd5b93
MOON_URL=https://cli.moonbitlang.com/binaries/$MOON_ENC/moonbit-linux-x86_64.tar.gz
MOON_CORE_URL=https://cli.moonbitlang.com/cores/core-$MOON_ENC.tar.gz
LOBSTER=2026.8
LOBSTER_URL=https://github.com/aardappel/lobster/releases/download/v$LOBSTER/lobster_linux_release.zip
AS=0.28.20

if on nim && [ ! -x "$T/nim-$NIM/bin/nim" ]; then
  f=$(dl "$NIM_URL" nim-$NIM-linux_x64.tar.xz)
  echo "$NIM_SHA  $f" | sha256sum -c -
  tar -xJf "$f" -C "$T"
fi

if on v && [ ! -x "$T/v-$V/v" ]; then
  f=$(dl "$V_URL" v-$V-linux.zip)
  rm -rf "$T/v-$V.tmp" && mkdir "$T/v-$V.tmp"
  unzip -q "$f" -d "$T/v-$V.tmp"
  mv "$T/v-$V.tmp/v" "$T/v-$V" && rmdir "$T/v-$V.tmp"
fi

if on haxe && [ ! -x "$T/haxe-$HAXE/haxe" ]; then
  f=$(dl "$HAXE_URL" haxe-$HAXE-linux64.tar.gz)
  rm -rf "$T/haxe-$HAXE.tmp" && mkdir "$T/haxe-$HAXE.tmp"
  tar -xzf "$f" -C "$T/haxe-$HAXE.tmp"
  mv "$T/haxe-$HAXE.tmp"/haxe_* "$T/haxe-$HAXE" && rmdir "$T/haxe-$HAXE.tmp"
fi

if on hashlink && [ ! -d "$T/hashlink-$HL" ]; then
  f=$(dl "$HL_URL" hashlink-$HL-linux-amd64.tar.gz)
  rm -rf "$T/hashlink-$HL.tmp" && mkdir "$T/hashlink-$HL.tmp"
  tar -xzf "$f" -C "$T/hashlink-$HL.tmp"
  d=$(ls -d "$T/hashlink-$HL.tmp"/*)
  mv "$d" "$T/hashlink-$HL" && rmdir "$T/hashlink-$HL.tmp"
fi

if on moonbit && [ ! -x "$T/moonbit-$MOON/bin/moon" ]; then
  # What the official installer (cli.moonbitlang.com/install/unix.sh) does, with MOON_HOME in
  # $HOME/tools and without its shell-profile edits.
  f=$(dl "$MOON_URL" moonbit-$MOON-linux-x86_64.tar.gz)
  c=$(dl "$MOON_CORE_URL" moonbit-core-$MOON.tar.gz)
  M=$T/moonbit-$MOON
  rm -rf "$M" && mkdir -p "$M/lib"
  tar -xf "$f" -C "$M"
  ln -sfn moon "$M/bin/moonx"
  chmod +x "$M"/bin/* "$M/bin/internal/tcc"
  tar -xf "$c" -C "$M/lib"
  PATH=$M/bin:$PATH MOON_HOME=$M "$M/bin/moon" -C "$M/lib/core" bundle --warn-list -a --all
  PATH=$M/bin:$PATH MOON_HOME=$M "$M/bin/moon" -C "$M/lib/core" bundle --warn-list -a --target wasm-gc --quiet
fi

if on lobster && [ ! -d "$T/lobster-$LOBSTER" ]; then
  f=$(dl "$LOBSTER_URL" lobster-$LOBSTER-linux.zip)
  rm -rf "$T/lobster-$LOBSTER.tmp" && mkdir "$T/lobster-$LOBSTER.tmp"
  unzip -q "$f" -d "$T/lobster-$LOBSTER.tmp"
  mv "$T/lobster-$LOBSTER.tmp" "$T/lobster-$LOBSTER"
fi

if on assemblyscript && [ ! -x "$T/assemblyscript-$AS/node_modules/.bin/asc" ]; then
  npm install --prefix "$T/assemblyscript-$AS" --cache "$HOME/.cache/npm" --no-audit --no-fund \
    --no-update-notifier "assemblyscript@$AS"
fi

echo "== installed"
ls "$T"
for d in "$T"/*; do du -sh "$d"; done

#!/usr/bin/env bash
# Fetches the TypeScript compiler used by engine tests into $LUNA_JS_SOURCES or
# ~/.cache/luna. A compiler already at its pin is left alone.
set -euo pipefail

pins="$(dirname "$0")/js-test-sources.toml"
root="${LUNA_JS_SOURCES:-$HOME/.cache/luna}"

# The value of `key` in the table `[name]` of the pins.
pin() {
    awk -v table="[$1]" -v key="$2" '
        /^\[/ { inside = ($0 == table) }
        inside && $1 == key { gsub(/"/, "", $3); print $3 }
    ' "$pins"
}

version="$(pin tsc version)"
directory="$root/tsc/$version"
if [ -x "$directory/tsc" ]; then
    echo "tsc $version is in $directory"
else
    # shortcut: the Linux x86-64 build only, the one machine tests run on; pin another
    # platform's package beside it when tests run elsewhere.
    tarball="$root/tsc/$version.tgz"
    mkdir -p "$directory"
    curl --fail --silent --show-error --location --output "$tarball" "$(pin tsc tarball)"
    echo "$(pin tsc sha256)  $tarball" | sha256sum --check --quiet
    tar -xzf "$tarball" -C "$directory" --strip-components=2 package/lib
    rm "$tarball"
    echo "tsc $version fetched into $directory"
fi

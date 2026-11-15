#!/usr/bin/env bash
# Fetches what luna-js is checked against, test262 and official QuickJS, each at the commit
# crates/luna-js/sources.toml pins, into $LUNA_JS_SOURCES or ~/.cache/luna:
#
#     ~/.cache/luna/test262    ~/.cache/luna/quickjs
#
# A directory already at its pin is left alone, so the script is cheap to run again.
set -euo pipefail

pins="$(dirname "$0")/../crates/luna-js/sources.toml"
root="${LUNA_JS_SOURCES:-$HOME/.cache/luna}"

# The value of `key` in the table `[name]` of the pins.
pin() {
    awk -v table="[$1]" -v key="$2" '
        /^\[/ { inside = ($0 == table) }
        inside && $1 == key { gsub(/"/, "", $3); print $3 }
    ' "$pins"
}

for name in test262 quickjs; do
    repository="$(pin "$name" repository)"
    commit="$(pin "$name" commit)"
    directory="$root/$name"
    if [ "$(git -C "$directory" rev-parse HEAD 2>/dev/null || true)" = "$commit" ]; then
        echo "$name is at $commit"
        continue
    fi
    mkdir -p "$directory"
    git -C "$directory" init --quiet
    git -C "$directory" remote remove origin 2>/dev/null || true
    git -C "$directory" remote add origin "$repository"
    git -C "$directory" fetch --quiet --depth 1 origin "$commit"
    git -C "$directory" checkout --quiet --detach FETCH_HEAD
    echo "$name fetched at $commit into $directory"
done

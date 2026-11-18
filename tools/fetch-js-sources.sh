#!/usr/bin/env bash
# Fetches what luna-js is checked against, test262 and official QuickJS, each at the commit
# crates/luna-js/sources.toml pins, the files of the Unicode Character Database its tables
# are generated from, the V8 Benchmark Suite v7 and the test-only TypeScript compiler, each at
# the version it pins, into $LUNA_JS_SOURCES or ~/.cache/luna:
#
#     ~/.cache/luna/test262    ~/.cache/luna/quickjs    ~/.cache/luna/unicode/<version>
#     ~/.cache/luna/v8-v7      ~/.cache/luna/tsc/<version>/tsc
#
# A directory already at its pin, and a file already fetched, are left alone, so the script
# is cheap to run again.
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

version="$(pin unicode version)"
directory="$root/unicode/$version"
mkdir -p "$directory"
for file in CaseFolding.txt CompositionExclusions.txt DerivedCoreProperties.txt \
    DerivedNormalizationProps.txt NormalizationTest.txt PropList.txt PropertyValueAliases.txt \
    ScriptExtensions.txt Scripts.txt SpecialCasing.txt UnicodeData.txt emoji/emoji-data.txt \
    emoji-sequences.txt emoji-zwj-sequences.txt; do
    case "$file" in
        emoji-*sequences.txt) url="$(pin unicode emoji)/$file" ;;
        *) url="$(pin unicode ucd)/$file" ;;
    esac
    target="$directory/$(basename "$file")"
    if [ ! -s "$target" ]; then
        curl --fail --silent --show-error --location --output "$target.part" "$url"
        mv "$target.part" "$target"
        echo "fetched $url"
    fi
done
echo "the Unicode $version files are in $directory"

directory="$root/v8-v7"
mkdir -p "$directory"
for file in LICENSE base.js richards.js deltablue.js crypto.js raytrace.js earley-boyer.js \
    regexp.js splay.js navier-stokes.js; do
    case "$file" in
        LICENSE) url="$(pin v8-v7 files)/../$file" ;;
        *) url="$(pin v8-v7 files)/$file" ;;
    esac
    target="$directory/$file"
    if [ ! -s "$target" ]; then
        curl --fail --silent --show-error --location --output "$target.part" "$url"
        mv "$target.part" "$target"
        echo "fetched $url"
    fi
done
echo "the V8 Benchmark Suite v7 is in $directory"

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

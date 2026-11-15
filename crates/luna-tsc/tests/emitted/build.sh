#!/bin/sh
# Builds the corpus again, as `emitted.toml` records it. Run from the repository's root with
# the directory that holds `tsc` and `esbuild` (a `node_modules/.bin`) as the first argument.
set -e
T="$1"
OUT=crates/luna-tsc/tests/emitted
tsc() {
  target="$1"; name="$2"; shift 2
  "$T/tsc" --noCheck --target "$target" --module es2020 --sourceMap --outDir "$OUT/tsc-$target/$name" "$@"
}
esbuild() {
  target="$1"; name="$2"; shift 2
  "$T/esbuild" "$@" --format=esm --target="$target" --sourcemap --outdir="$OUT/esbuild-$target/$name" --log-level=warning
}
examples() {
  name="$1"; shift
  tsc es2020 "$name" "$@"
  tsc es2022 "$name" "$@"
  esbuild es2020 "$name" "$@"
}
examples counter examples/demo/assets/modules/counter/counter.ts examples/demo/assets/modules/counter/counter.test.ts
examples orbit crates/luna-script/examples/orbit/orbit.ts crates/luna-script/examples/orbit/orbit.test.ts
examples spin crates/luna-script/examples/guide/spin.ts crates/luna-script/examples/guide/spin.test.ts
examples turret crates/luna-script/examples/turret/turret.ts crates/luna-script/examples/turret/turret.test.ts
examples game.combat examples/gameplay/scripts/combat/combat.ts examples/gameplay/scripts/combat/combat.test.ts
# Below ES2020 the tools write `?.`, `??` and enums out.
for build in tsc esbuild; do
  $build es2019 counter examples/demo/assets/modules/counter/counter.ts examples/demo/assets/modules/counter/counter.test.ts
  $build es2019 ops "$OUT/src/ops/main.ts"
  $build es2019 enums "$OUT/src/enums/main.ts" "$OUT/src/enums/mode.ts"
  $build es2019 computed "$OUT/src/computed/main.ts" "$OUT/src/computed/mode.ts"
done
"$T/esbuild" "$OUT/src/bundle/main.ts" --bundle --format=esm --target=es2020 --external:luna --sourcemap --outdir="$OUT/esbuild-bundle/bundle" --log-level=warning

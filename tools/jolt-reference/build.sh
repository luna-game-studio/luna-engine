#!/bin/bash
# Builds the probes against the Jolt checkout in $JOLT_DIR in three variants and runs them,
# writing what they print to $OUT (default ./out, which git ignores):
#   fma     Jolt's default x86-64 build (AVX2 with fused multiply-adds)
#   nofma   USE_FMADD=OFF, which also passes -ffp-contract=off (as luna computes)
#   double  DOUBLE_PRECISION=ON (object stream files of the double precision build)
# Usage: JOLT_DIR=/path/to/JoltPhysics tools/jolt-reference/build.sh [variant...]
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
: "${JOLT_DIR:?set JOLT_DIR to a Jolt Physics checkout}"
out="${OUT:-$here/out}"
variants=("$@")
[ ${#variants[@]} -eq 0 ] && variants=(fma nofma double)

for v in "${variants[@]}"; do
	case "$v" in
		fma) flags=() ;;
		nofma) flags=(-DUSE_FMADD=OFF) ;;
		double) flags=(-DDOUBLE_PRECISION=ON -DUSE_FMADD=OFF) ;;
		*) echo "unknown variant $v" >&2; exit 1 ;;
	esac
	build="$out/build-$v"
	mkdir -p "$out"
	cmake -S "$here" -B "$build" -G Ninja -DCMAKE_BUILD_TYPE=Release -DJOLT_DIR="$JOLT_DIR" \
		-DJPH_USE_VK=OFF -DJPH_USE_DX12=OFF -DJPH_USE_MTL=OFF -DJPH_USE_CPU_COMPUTE=ON \
		-DENABLE_OBJECT_STREAM=ON "${flags[@]}" > "$build.cmake.log"
	ninja -C "$build" > "$build.ninja.log"
	results="$out/$v"
	mkdir -p "$results"
	if [ "$v" = double ]; then
		probes=(object_stream user_classes)
	else
		probes=(mesh_stats stack_lean stack_sleep internal_edges joints vehicle_crosscheck
			vehicle_samples soft_body_scenes buoyancy soft_body_settings ragdoll character hair
			hair_preload scale_shape object_stream user_classes)
	fi
	for p in "${probes[@]}"; do
		case "$p" in
			object_stream)
				mkdir -p "$results/object_stream"
				"$build/$p" write "$results/object_stream" > "$results/$p.txt" ;;
			user_classes)
				mkdir -p "$results/object_stream"
				"$build/$p" "$results/object_stream" ;;
			ragdoll)
				"$build/$p" > "$results/$p.txt"
				for mode in fixed point cone; do "$build/$p" 0.5 "$mode" > "$results/$p-$mode.txt"; done ;;
			*) "$build/$p" > "$results/$p.txt" ;;
		esac
	done
	echo "$v: $results"
done

# Jolt reference probes

Small C++ programs that run scenes in Jolt Physics and print the values luna-physics and
luna-physics-hair pin in their tests. Rebuild them to regenerate or check a pinned value.

## Build

```sh
git clone https://github.com/jrouwe/JoltPhysics.git
git -C JoltPhysics checkout 0f69a6b8f0bd562f23a29b27a665d2dab1524917
JOLT_DIR=$PWD/JoltPhysics tools/jolt-reference/build.sh            # all variants
JOLT_DIR=$PWD/JoltPhysics tools/jolt-reference/build.sh nofma      # one variant
```

Needs CMake 3.20+, Ninja and a C++17 compiler (the pins were made with GCC 15.2 on x86-64).
`build.sh` builds Jolt and every probe in `probes/` in three variants and writes what each
probe prints to `out/<variant>/<probe>.txt` (`OUT` moves it; `out/` is ignored by git):

| Variant | Jolt CMake options (besides Release, no Vulkan/DX12/Metal, CPU compute on) |
|---|---|
| `fma` | defaults: SSE4.2, AVX2, F16C, LZCNT, TZCNT and `USE_FMADD=ON` (`-mfma`) |
| `nofma` | `USE_FMADD=OFF` (adds `-ffp-contract=off`); `CROSS_PLATFORM_DETERMINISTIC=ON` prints the same |
| `double` | `DOUBLE_PRECISION=ON`, `USE_FMADD=OFF`; only `object_stream` and `user_classes` run |

Jolt commit: `0f69a6b8f0bd562f23a29b27a665d2dab1524917` (master, 2026-11-04). The mesh and
height field sizes were first taken from v5.6.0 (`e77f175595e64cb44218cc9d9d56fc365ad0e36a`),
whose packed formats are the same.

luna never fuses multiply-adds, so `nofma` is the like-for-like build. Most simulation pins
were taken from `fma` and hold with tolerances that cover the difference. Running `build.sh` on
the commit above reproduces the pinned files byte for byte: `vehicle_crosscheck` (nofma),
`hair`, `soft_body_settings`, `ragdoll` (fma) and every object stream reference file.

## Which test pins come from which probe

Paths are relative to `crates/luna-physics/src` unless they start with `luna-physics-hair/`.

| Probe | Variant | Prints | Pinned by |
|---|---|---|---|
| `mesh_stats` | fma | bytes, triangles and id bits of mesh grids and height fields | `shape/mesh/tests.rs` `packed_grids_take_the_same_bytes_and_id_bits_as_jolt`; `shape/height_field/tests.rs` `packed_fields_take_the_same_bytes_as_jolt` (bytes minus the struct size) |
| `stack_lean` | fma | lean of a ten box stack, sleeping off | `step/tests/scenarios.rs` `a_stack_of_ten_boxes_comes_to_rest_without_drifting` (k = 0) |
| `stack_sleep` | fma | the step a ten box stack falls asleep | `step/tests/islands.rs` `a_stack_of_ten_boxes_falls_asleep_when_the_reference_engine_does` |
| `internal_edges` | fma | a box sliding over an all-active-edges mesh | `step/tests/ccd.rs` `enhanced_internal_edge_removal_lets_a_box_slide_over_a_mesh_whose_edges_are_all_active` (quoted in a comment) |
| `joints` | fma | three-link chains of each joint type, a gear pair | `constraints/tests/scenarios.rs` `jointed_scenes_match_the_reference_implementation` |
| `vehicle_crosscheck` | **nofma** | the test car every step: body, wheels, contacts, lambdas | `vehicle/tests/crosscheck.rs` `car_drives_brakes_and_turns_like_the_reference_build` (steps 60, 300, 420, 540); its ignored `print_driving_scene` prints luna's run in the same form |
| `vehicle_samples` | fma | car, motorcycle, tank and six-DOF car samples | `vehicle/tests/samples.rs` (car rest, gears, speed at 55 s, braking, turning; motorcycle; tank; six-DOF car) |
| `soft_body_scenes` | fma | cloth drape, box on a soft cube, restitution, skinned cape | `soft_body/tests/scenes.rs` `a_box_dropped_on_a_soft_cube_follows_the_reference_engine`; `soft_body/tests/acceptance.rs` restitution and skinned cape tests (the drape test only bounds penetration) |
| `buoyancy` | fma | submerged volumes, a box tumbling in a current | `body/buoyancy/tests.rs` `submerged_volumes_match_reference_values`, `a_tumbling_box_in_a_current_follows_the_reference_trajectory` |
| `soft_body_settings` | fma | built edge, dihedral and LRA lists; three scenes | `soft_body/tests/scenes.rs` `constraint_building_and_grouping_match_the_reference_engine`, `scenes_follow_the_reference_engine` |
| `ragdoll` | fma | the samples' human ragdoll falling: masses, inertias, poses | `ragdoll/tests/samples.rs` `a_falling_human_matches_the_reference_engine`; `ragdoll-fixed.txt`: `a_rigid_human_sinks_into_the_floor_as_deep_as_in_the_reference_engine`; `ragdoll-point.txt`, `ragdoll-cone.txt`: `every_constraint_type_falls_and_comes_to_rest_without_exploding` |
| `character` | fma | a character climbing stairs and pushing a box | `character/tests/scenarios.rs` `walks_up_stairs_like_the_reference_engine`, `pushes_a_box_like_the_reference_engine` |
| `hair` | fma | hair vertex positions on the CPU compute backend | `luna-physics-hair/tests/reference.rs` (the output is `luna-physics-hair/tests/reference_positions.txt`) |
| `hair_preload` | fma | sag of hanging strands with and without gravity preload | `luna-physics-hair/tests/scenarios.rs` `gravity_preloading_keeps_hanging_zig_zags_and_helices_closer_to_their_modeled_shape` |
| `scale_shape` | fma | `Shape::ScaleShape` of invalid scales | `shape/tests.rs` `scaling_a_shape_rebuilds_children_whose_scale_is_invalid`; `scene/tests.rs` `invalid_scales_are_fixed` |
| `object_stream` | **nofma**, double | `.tof` / `.bof` files of every streamed type (`write <dir>`); `rewrite <kind> <in> <out>` reads a file and writes it back as text | `object_stream/tests.rs` reference file tests (files in `crates/luna-physics/tests/assets/jolt/reference/`, `*.double.*` from `double` where the precisions differ; the `fma` build fuses the probe's own arithmetic, so four scene files differ there in the last digit); `luna-physics-hair/tests/object_stream.rs` (`hair_settings.*` in `crates/luna-physics-hair/tests/assets/jolt/`) |
| `user_classes` | **nofma**, double | `user_classes.tof` / `.bof` (`<dir>`): a scene with an application's own constraint settings (`TetherSettings`) and group filter (`TeamFilter`) classes, registered with the factory | `luna-physics/tests/object_stream_registry.rs` `application_classes_read_and_write_like_the_reference_engine` (files in `crates/luna-physics/tests/assets/jolt/reference/`, `*.double.*` from `double`) |

To check luna's streams against Jolt, write them with the ignored test
`objects_written_for_the_reference_engine` (`LUNA_OBJECT_STREAM_DUMP=<dir>`), then run
`object_stream rewrite <kind> <file> <out>` on each and compare.

Several probes rebuild scenes from Jolt's samples and unit tests. Jolt Physics is MIT licensed,
Copyright (c) 2021 Jorrit Rouwe; its license is in the Jolt checkout.

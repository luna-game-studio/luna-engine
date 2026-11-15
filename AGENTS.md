# luna-engine

## Communication

Chat replies use Chinese (简体中文).

## Ponytail

All coding tasks load the ponytail skill.

## TDD

All coding tasks follow TDD.

## Conventions

@docs/conventions.md

## Build and test

The user decides which machine builds and tests run on, and can move them at any time: the
build machine (the default) or this one. Use the machine the user last named until they name
another. Tests run on that one machine's GPU; another GPU or vendor is tested only when the user
asks for it, and timing gates are calibrated to that machine, with its CPU or GPU named beside
the number.

On this machine: plain `cargo` in each checkout with `CARGO_NET_OFFLINE=true` and that checkout's
own `target/`, and `LUNA_VK_REQUIRE` (below) set in the environment.

On the build machine:

    host  192.168.50.202, user loki
    tree  ~/luna-build/luna-engine

`tools/remote.sh` copies the code there, uncommitted changes included, and runs one command:

    tools/remote.sh cargo test-all     # every test on every backend, about eight minutes
    tools/remote.sh cargo clippy-all
    tools/remote.sh cargo test -p luna-ecs
    tools/remote.sh                    # a shell on the build machine

`test-all` and `clippy-all` are aliases in `.cargo/config.toml`: the workspace with every crate's
`vulkan` feature on. A plain `cargo test --workspace` leaves the Vulkan backend out and runs the
WebGPU paths only. Most of the time is the renderer's GPU tests (`crates/luna-renderer/tests/gpu.rs`),
which run one at a time: about five and a half minutes; filter them by name while iterating.

A second checkout (a worktree) builds in its own directory there, so the two never mix:

    LUNA_BUILD_DIR=luna-build/<name> tools/remote.sh cargo test -p luna-ecs

The script copies the checkout it lives in from whatever directory it is started in, and two
runs into one directory take turns: the second prints that it waits, and waits until the first
ends (a shell left open there counts as a run).

Login is by SSH key, so no password is kept in this repository. The copy goes one way only:
`target/` is excluded and stays on the build machine, never copied back. Settings that belong
to that machine's drivers live in `~/luna-build/env.sh` there, sourced before every command.

`LUNA_VK_REQUIRE`, set in that file (or in the environment on this machine), names what the
machine's Vulkan must have, separated by commas. Unset, nothing is required and a test that
finds less runs quietly with less.

- `validation`: the Khronos validation layer. Without the layer a Vulkan device fails to open,
  so no test passes unvalidated.
- `bindless`, `draw_indirect_count`, `int64_atomics`, `shared_int64_atomics`,
  `image_int64_atomics`, `mesh_shader`: capabilities the device must report, checked by
  `crates/luna-rhi/tests/vulkan.rs`. With any word set, that file's tests also fail when there
  is no Vulkan device, where they otherwise skip.

## What to test when

Work moves slice → integration branch → `dev` → `main`, and testing widens on the way, so a change
pays only for the tests it can break:

- **A slice** (one ticket's branch in its worktree) tests its own part: the crates it touches and
  the crates that use them, clippy, fmt, and the wasm32 build when the change reaches the web.
- **An integration branch** (`map-<issue>`, one per map) collects its map's slices. A slice merges
  into it on its own tests; the branch is tested once the work that belongs together is all there,
  and then merges into `dev`.
- **`dev`** is where the maps' finished work meets. Before an integration branch merges into it,
  the workspace's suites that the merged changes can affect are run on the two together: the
  changed crates and every crate that depends on them, clippy, fmt and the wasm32 build. Suites of
  unrelated crates are left out.
- **`main`** takes a merge of `dev` only when `main` itself is needed, and that merge runs
  everything, related or not: `cargo test-all`, `cargo clippy-all`, fmt and the wasm32 build of
  the demo.

Software rendering and race or memory detection (Miri, sanitizers) are occasional checks: they run
when a change touches what they check.

Merging slices and integration branches, and the lessons behind these rules: `docs/agents/testing.md`.

## Agent skills

### Issue tracker

Issues live in GitHub Issues for `luna-game-studio/luna-engine`, used via the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

Uses the five default labels: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.

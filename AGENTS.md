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

Builds and tests run on the build machine, never on this one: it has the GPU and the cores.

    host  192.168.50.202, user loki
    tree  ~/luna-build/luna-engine

`tools/remote.sh` copies the code there, uncommitted changes included, and runs one command:

    tools/remote.sh cargo test --workspace
    tools/remote.sh cargo clippy --workspace --all-targets
    tools/remote.sh                    # a shell on the build machine

The Vulkan backend's tests are behind a feature; `cargo test --workspace` runs the WebGPU paths only:

    tools/remote.sh cargo test -p luna-renderer --features vulkan

With the feature, the renderer's GPU test file (`tests/gpu.rs`) takes about ten minutes.

A second checkout (a worktree) builds in its own directory there, so the two never mix:

    LUNA_BUILD_DIR=luna-build/<name> tools/remote.sh cargo test -p luna-ecs

The script copies the checkout it lives in from whatever directory it is started in, and two
runs into one directory take turns.

Login is by SSH key, so no password is kept in this repository. The copy goes one way only:
`target/` is excluded and stays on the build machine, never copied back. Settings that belong
to that machine's drivers live in `~/luna-build/env.sh` there, sourced before every command.

## Agent skills

### Issue tracker

Issues live in GitHub Issues for `luna-game-studio/luna-engine`, used via the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

Uses the five default labels: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.

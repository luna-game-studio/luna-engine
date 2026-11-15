# Testing and merging

How much is tested at each stage of a change, how slices reach `main`, and what has gone wrong before. `AGENTS.md` states the stages; this file is for whoever merges.

## The stages

Work moves slice → integration branch → `dev` → `main`. A change pays only for the tests it can break, so testing widens on the way.

| Stage | What runs | When |
|---|---|---|
| **Slice**: one ticket's branch in its worktree | the tests of the crates it touches and of the crates that use them; `cargo clippy-all -- -D warnings`; `cargo fmt --all --check`; the wasm32 build when the change reaches the web; the timing gates it owns, in release | while the slice is built, by whoever builds it |
| **Integration branch**: `map-<issue>`, one per map | the tests of everything its slices touched, together | once the work that belongs together is all merged in: a phase, or a group of slices that only make sense together |
| **`dev`** | the workspace's suites that the merged changes can affect: the tests of the changed crates and of every crate that depends on them, `cargo clippy-all -- -D warnings`, `cargo fmt --all --check`, the release wasm32 build of the demo. Suites of unrelated crates are left out: the renderer's GPU tests, for example, when nothing they depend on changed | before an integration branch merges into `dev`: merge `dev` into it, run this on the result, then merge it into `dev` |
| **`main`** | everything, related or not: `cargo test-all` (the renderer's GPU tests included), `cargo clippy-all -- -D warnings`, `cargo fmt --all --check`, the release wasm32 build of the demo | only when `main` itself is needed: `dev` merges into it after this run passes on `dev` |

A slice merges into its integration branch on its own tests and its review. Nothing is run on the integration branch at that moment.

The run for `dev` differs from the integration branch's own test in what it is for: the integration branch's test checks its map's slices against each other; the run for `dev` checks them against what the other maps have already put on `dev`, across every crate the changes reach. Its report names the suites it left out and why.

**Occasional checks** are outside these stages: software rendering, and race or memory detection (Miri, sanitizers). They run when a change touches what they check, such as rendering code, `unsafe` code or threading, and then at the stage where that change is: a slice that adds `unsafe` runs Miri on it itself.

## Branches

- **`dev`** is the trunk work is built on. Integration branches start from it and merge back into it; `main` moves only by a merge of `dev`.
- **Integration branches**: one per map, named `map-<map's issue number>`. A slice's branch starts from its map's integration branch and merges back into it with `--no-ff`. Check the integration branch out only for the merge, then start the next slice's branch, so another worktree of the same map can merge too.
- When an integration branch lands on `dev`, merge `dev` into the other integration branches so they stay close.
- A slice's issue is closed when the slice is merged into its integration branch, and its closing comment names that branch. The map's issue records each time the integration branch lands on `dev`, and when `dev` lands on `main`.
- Integration branches stay local. `main` is pushed after its run passes.

## Before a slice merges

- **Review it with a fresh reader.** A read-only reviewer that is given the diff, the slice and the design, and is not told what the author or the lead thinks, has found real defects in every slice so far: a guide example that did not work as written, a join path no test covered, a font cut that broke variable fonts. Its findings go back to the slice's author and are fixed test-first.
- **Merge the integration branch into the slice first**, so the slice's tests ran on what will be merged. If only docs changed since the slice was tested, its tests stand.

## Lessons

Each of these cost time once.

- **Check `main` before blaming a branch.** A timing gate or a GPU threshold that fails on a branch may fail on `main` on the same machine: the gate was set on another machine, or nobody has run it for a while. Measure `main` first; if it fails there too, set the gate on the test machine (twice the measured median, the machine named beside the number) in its own commit.
- **A check nobody can run hides regressions.** `browser_smoke.py` pointed at a directory that had moved, so it failed before it measured anything, and its timing gate went red unseen. When files move, search the scripts for the old path, and treat a check that cannot start as a failure of the change that broke it.
- **One cargo command per worktree at a time.** A second build in a worktree whose `target/` a test run is using makes that run's doctests fail with `can't find crate`. A reviewer of a branch under test reads; it builds nothing.
- **Start long runs as tracked background tasks.** A run detached with `&` ends unseen, and killing it by a pattern can kill the shell that typed the pattern. Stop a run by its process group.
- **Watch the disk.** A reused worktree's `target/` grows to 60–85 GB as branches change, because nothing collects stale artifacts. Keep at most three worktrees that build, reuse them for the next ticket, and `cargo clean` an idle one when free space nears 30 GB: a rebuild from scratch costs less than an agent that stops on a full disk.
- **Browser runs are headless.** A browser window opened on the desktop interrupts the person at the machine. If a page cannot run headless, report the check as not run.

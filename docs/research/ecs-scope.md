# Research: should the Registry cover the whole engine, or only gameplay?

The question: luna set out to be an ECS engine end to end, and that has brought problems. Should the ECS be taken out of the engine itself and kept only under gameplay?

Notes:

- Measured at commit `7f7caeca`. Every claim cites `path:line`; paths are relative to `crates/` unless they start with `docs/`.
- Measurement numbers come from throwaway probes against `luna-ecs` (release build, Linux, 16 hardware threads), run the way `luna-ecs/tests/cost.rs` runs. The probes are not committed; §12 lists what they do so they can be rebuilt.
- "Derived" marks a conclusion drawn from the cited facts rather than stated by them.
- This note assumes the paradigm already decided in ADRs 0010, 0011, 0012, 0013, 0014, 0016, 0018 and 0021 (`docs/adr/`). It uses the engine survey in [engine-paradigms.md](engine-paradigms.md) instead of repeating it.

## 1. Summary

**Recommendation: keep the Registry under the whole engine. Do not split into "engine owns native data, gameplay owns the ECS".** But the instinct behind the question is right about something narrower, and that part should be acted on: engine-internal hot data must not be components, and the engine's per-frame passes should not walk the Registry by id.

The four findings that decide it:

1. **luna's engine code does not use the ECS as an ECS.** Across 12 crates and ~120,000 lines that touch the Registry, the engine makes 2,109 by-id `get`/`get_mut` calls and runs 73 query sites in all, 4 of them in `luna-ui`, 23 in `luna-renderer` and 13 in `luna-physics-module`. It is a reflected per-entity component dictionary with change logs, not a system-and-query engine. §2.
2. **"Remove the ECS from the engine" therefore means removing the store, not the machinery** — and the store is the half the engine cannot lose. Agents, C, scripts, `.luna` scene authoring, contract files, doc entries, snapshots and prefabs all read it. The machinery (archetype tables, queries, schedule, commands) is 24.8 % of `luna-ecs`. §3.
3. **The measured cost sits in the access shape and in the archetype lookup, not in the idea of one store.** Bulk iteration through a query costs 3.5 ns per entity against 1.6 ns for a plain `Vec` loop; the per-id `get`/`get_mut` calls the engine actually makes cost 18.0 / 25.7 ns, and §11 shows that 13-18 ns of that is the archetype lookup itself: the same data in a per-component dense array with a sparse index answers a by-id `get` in 1.4 ns and a `get_mut` in 2.1 ns. Blob reads with the per-call name lookup that `luna-ui` does cost 48.1 ns against 10.4 ns with a cached id. So the felt slowness is real, but it is fixable inside the Registry; what removing the ECS costs is the observation layer, not speed (§5, §11). §4, §11.
4. **The pattern the question wants already exists** in all three big engine modules: Jolt's dense body array inside `luna-physics-module`, the renderer's `HashMap<Entity, u32>` slots over a dense GPU instance array (`luna-renderer/src/instances.rs:32-41`), and the UI's dense pre-order tree of `Vec<Entity>`/`Vec<u32>` arrays (`luna-ui/src/layout/mod.rs:30-72`) are the private caches ADR 0011 allows. What is left in the Registry is description, authoring and observation — exactly what must stay.

So: keep the shape, fix the access. §7 lists what to change and §8 what to change in the requirements and ADRs, of which the important one is the literal wording of R2.1 ("整个引擎建立在 ECS 架构上"), which is what pushes engine internals into components.

One finding arrived late and changed the ranking: **the archetype table is what makes a by-id `get` cost 18 ns, and a per-component dense array with a sparse index makes it 1.4 ns** (§11). That 13× is reachable without removing the Registry — by replacing table storage with sparse sets — so the strongest available lever against the felt cost is a storage change inside `luna-ecs`, not a split of the engine. §6 rates it as deferred work rather than as a rejected option.

## 2. What the engine actually does with the Registry

Counted over `src/` of every crate (`grep` for `add_system`/`SystemDesc`, for `query`/`query::<`, for `get::<`/`registry.get`, for `get_mut`, and for blob access). The system column counts `SystemDesc` mentions, so it over-counts declarations by one per file that only names the type:

| crate | lines touching the Registry | systems | query sites | by-id `get` | by-id `get_mut` | blob ops |
|---|---|---|---|---|---|---|
| `luna-ui` | 70 617 of 72 731 | 3 | 4 | 1 561 | 228 | 249 |
| `luna-physics-module` | 12 468 of 12 989 | 8 | 13 | 125 | 19 | 40 |
| `luna-renderer` | 10 157 of 13 636 | 1 | 23 | 22 | 0 | 44 |
| `luna-scene` | 6 430 of 7 142 | 3 | 6 | 30 | 1 | 21 |
| `luna-script` | 3 321 of 6 833 | 4 | 5 | 18 | 0 | 12 |
| `luna-platform-module` | 2 040 of 2 040 | 3 | 10 | 15 | 4 | 2 |
| `fps-and-replay` | 1 528 of 1 547 | 6 | 3 | 11 | 40 | 5 |
| `luna-logic` | 1 150 of 1 209 | 7 | 3 | 10 | 4 | 5 |
| `luna-video` | 434 of 2 010 | 5 | 2 | 2 | 2 | 5 |
| `luna-app` | 7 040 of 7 040 | 14 | 2 | 7 | 0 | 6 |
| `luna-capi` | 4 144 of 4 703 | 8 | 2 | 10 | 0 | 2 |
| `luna-abi` | 933 of 1 144 | — | — | — | — | 1 |
| **total** | **~120 000** | **62** | **73** | **1 811** | **298** | **392** |

What that says:

- **The engine's access shape is "one entity at a time, by id".** `luna-ui` alone has 892 free functions taking `&mut Registry` and 852 taking `&Registry`; those are its method set, and each of them reaches for components by entity.
- **Queries are not how the engine works.** 73 query sites total, half of them in the renderer's extraction and the physics sync — the two places ADR 0011/0018 already describe as "a cache fed by change logs".
- **The reflection surface is large and mostly UI.** Registered descriptors: `luna-ui` 133, `luna-renderer` 29, `luna-physics-module` 25, `luna-scene` 13, `luna-platform-module` 11, the rest ≤ 3 — 226 components and ~111 blob names in all. The generated contract file for `luna.ui` alone is 1 567 lines (`.luna-cache/contracts/luna.ui.luna`, regenerated from descriptors).
- **Behaviour cannot live with data.** `component!` emits a `#[repr(C)]` struct with a descriptor and no items (`luna-ecs/src/component.rs:319-356`), so behaviour is free functions over `&mut Registry`. That is the shape the user feels as "many problems": no `self`, no private state, no invariants, no navigation by type.

Derived: the phrase "the engine is built on an ECS" describes the *storage decision*, not the code. The code is a data-oriented object dictionary. Any judgement about removing the ECS has to be a judgement about that dictionary, because that is the only thing the engine really uses.

## 3. What "the ECS" is made of, and what is removable

`luna-ecs` is 9 008 lines. Split by what each part is for:

| part | lines | removable with "ECS only in gameplay"? |
|---|---|---|
| `registry.rs` (identity, tables, insertion, blobs, change logs, ticks, events) | 1 087 | no — the store stays |
| `snapshot.rs` (descriptor-driven save/restore) | 984 | no — scenes, prefabs, save, rollback |
| `query.rs` (terms, table matching, row/span iteration, parallelism) | 1 036 | yes — the query engine |
| `schedule.rs` (stages, labels, topological order, fixed step) | 639 | partly — gameplay needs it; engine modules barely use it |
| `commands.rs` (deferred structural changes) | 384 | yes |
| `component.rs` (descriptors, field kinds, hints) | 378 | no — this is the reflection layer |
| `hierarchy.rs` (managed parent/child links) | 243 | no — UI and scene need it |
| `entity.rs` (generational ids) | 220 | no |
| `event.rs` (channels, cursors) | 177 | no |
| `table.rs` (archetype columns) | 172 | yes |
| `symbol.rs` | 88 | no |
| `lib.rs` | 119 | — |

Machinery (query + schedule + commands + table) = 2 231 lines, **24.8 %**. The other 75 % is identity, reflection, storage, change tracking, blobs, events, hierarchy and snapshots — the parts every surveyed engine rebuilds in some form, in its own way, per subsystem (`docs/research/engine-paradigms.md` §3, §7).

The important consequence: **moving the ECS out of the engine would not delete this crate's cost centre.** It would keep ~75 % of `luna-ecs` (a reflected store still has to exist for gameplay data, which crosses C, scripts, agents and files) and push the reflection burden for engine data into each engine module separately, which is the state the audit measured before R11 (`docs/research/luna-architecture-audit.md` §10: three ways to talk between modules, five handle shapes, opaque Rust resources invisible to C, hot modules and MCP).

## 4. What the engine pays today (measured)

Release build, 2 000 entities each holding five components plus one text blob, median of 41 runs. "Native" is the same fields in a plain struct reached through a `Vec`.

| operation | ns per entity | note |
|---|---|---|
| `Registry::get::<P>` | 18.0 | TypeId hash + row lookup + column binary search |
| `Registry::get_mut::<P>` (marks the write) | 25.7 | what every engine pass does |
| plain field write (native) | 3.2 | baseline |
| `Registry::contains` | 4.2 | |
| blob read, cached `BlobId` | 10.4 | `luna-ecs/src/registry.rs:910-915` |
| blob read, name lookup per call | 48.1 | `register_blob(name)` then `blob`, as `luna-ui` does |
| blob read + `String` (what `luna-ui`'s `text()` returns) | 35.6 | `luna-ui/src/text.rs:307-310` |
| `&String` read (native) | 0.5 | |
| query `for_each(&P, &mut V)` | 3.5 | `luna-ecs/src/query.rs:781` |
| same loop over a `Vec` (native) | 1.6 | |

A whole UI-shaped frame (layout, style, text, hit test over every node) costs:

| nodes | Registry | native | ratio |
|---|---|---|---|
| 1 000 | 153 µs | 9.2 µs | 16.7× |
| 5 000 | 283 µs | 18.6 µs | 15.2× |

Structural changes are cheap and are not the problem: inserting one component (an archetype move) is 14 ns, removing one 5 ns.

What the numbers say:

- **Bulk work through a query is within 2.2× of native.** The ECS pays for itself when a pass visits many rows of the same shape. The renderer's extraction and the physics sync already work this way.
- **The 15-17× cost comes entirely from using the Registry as a dictionary**: one `get` per attribute per node, each copying the value out because the store has a single mutable borrow. The shape `registry.get::<T>(e).copied().unwrap_or_default()` recurs: 342 `.copied()` calls in the four biggest engine crates (the value has to be read out of the borrow before the next call), and 222 `unwrap_or_default()` in `luna-ui` alone (`luna-ui/src/layout/mod.rs:1157-1159`, `:895`).
- **Blob access is the worst offender, and it is a caller mistake, not a design cost.** `luna-ui`'s public text helpers re-register the blob name on every access and allocate a `String` per read (`luna-ui/src/text.rs:300-310`), although the same crate already builds a `Blobs { text: BlobId, … }` struct at load for its own internal use (`luna-ui/src/text.rs:580-611`). Caching the id is 4.6× faster per read; reading in place without a `String` is ~70× faster than the current call.
- A native engine that agents and scripts address by `Entity` could replace the 18 ns `get` with a slot-indexed `index[slot]` plus a generation check: measured at 1.4 ns (§11). Derived: **removal would fix the access cost for data a module owns**, and would not fix the blob/String problem or the observation surface, which is where the loss is (§5). The same 1.4 ns is available inside the Registry by changing its storage (option E).

## 5. Why the split does not deliver what it promises

The proposal, made concrete, is the Godot shape: `RenderingServer`/`PhysicsServer` behind RIDs, gameplay in a tree or ECS on top. The survey found that shape everywhere (`docs/research/engine-paradigms.md` §7: servers, proxies, feature processors, component worlds) — and every one of those engines also keeps a second, data-oriented layer for hot paths. luna already has both halves; the question is which half the Registry is.

If the Registry becomes gameplay-only, each engine subsystem must answer five questions on its own that descriptors answer once today:

| the engine needs | today | after the split |
|---|---|---|
| agents read and write engine state (`R6.1` eval over Registry data, `ecs.get`/`ecs.set`) | generic over descriptors | one bespoke capability set per subsystem |
| C reads and writes it (`luna-capi/src/ecs.rs` generic component/blob calls) | generic | one C function family per subsystem, or JSON capability calls |
| scripts import typed bindings | contract modules and `.d.ts` generated from descriptors (`luna-script/src/dts.rs:2-8`, `:101-103`) | hand-written bindings per subsystem |
| `.luna` files author it (ADR 0021/0025, contract files) | components by name with field hints, checked against the module's contract file | a second authoring format for UI, physics and scene data |
| it is saved, snapshotted, prefabbed, rolled back (ADR 0019) | descriptor-driven, generic | per-subsystem save code, or "engine state is not saved" |
| hot modules touch it | data they can name | an API table per subsystem, per call |

Three of those are already load-bearing in code, not plans:

- **Hot modules define UI widgets as data.** `luna-example-hot-ui` spawns a `luna-ui::UiKindDef` entity whose other components are the kind's defaults, and `badge.spawn` gives a new entity only `luna-ui::UiKind` (`luna-example-hot-ui/src/lib.rs:1-10`). ADR 0004's "widgets are component bundles" only works because UI state is Registry data. With a native UI, a third-party hot module could not add a widget kind at all.
- **The UI is authored in `.luna` files.** The `luna.ui` contract file is generated and consumed like any other module's (`.luna-cache/contracts/luna.ui.luna`, 1 567 lines); the same descriptors feed `luna-scene`'s loader and field hints.
- **Script and agent access is descriptor-generated.** Removing descriptors from a subsystem means writing those bindings by hand and keeping them in step with the structs.

And the split would make access to module-owned data fast (1.4 ns by slot index, §11), but every access that comes from outside the module — an agent's `ecs.get`, a script, a C caller, another module's gameplay code — still has to cross a bespoke boundary: resolve the `Entity`, then walk a hand-written field path or call a per-field function. That is the surface option B deletes and rebuilds, and it is the part the engine's product depends on.

## 6. Options considered

| option | what changes | verdict |
|---|---|---|
| **A. Status quo** | engine state as components, per-id access everywhere | keeps the store, keeps the pain from §4 |
| **B. ECS only in gameplay** (the question) | engine modules own native data and expose API tables; the Registry serves gameplay | **rejected** — access to module-owned data would get faster (1.4 ns, §11), but it deletes the observation layer the engine's product depends on, costs ~120 000 lines, and option E buys the same access speed without that price |
| **C. One store, explicit roles, fixed access shapes** | the Registry stays the one store; a written rule decides what earns a component; per-frame passes become columnar; blob ids cached; copies replaced by multi-entity accessors | **recommended** (§7) |
| **D. Non-reflected per-entity slots** (`Box<dyn Any>` beside components) | engine-internal data gets entity lifetime without a descriptor | deferred — becomes a dumping ground, re-opens ADR 0011's rejected middle, and module caches already give entity-keyed private state |
| **E. Sparse-set storage instead of archetypes** | per-component dense arrays with a sparse index replace `table.rs` and the table half of `registry.rs`; descriptors, blobs, logs, hierarchy, snapshots and the query API stay | **deferred, now the strongest candidate for the felt cost** — measured 18.0 → 1.4 ns on by-id `get` and 14.4 → 2.1 ns on `get_mut` (§11), cheaper structural changes, no table fragmentation; costs slower multi-component joins and a rewrite of ~1 200 lines of `luna-ecs` |
| **F. A separate Registry per subsystem** | UI and renderer get their own `Registry`, mapped by `Entity` | rejected — `Entity` is the one handle across modules (ADR 0012); a mapping per boundary is a per-frame copy of everything |

The legitimate kernel of B, which C keeps: **hot, derived, internal data does not belong in components.** ADR 0011 and 0018 already say this (module caches; Jolt's body array). The engine violates it in spirit where a module stores its own hot data as components *and* reads it by id every frame — `luna-ui`'s per-node attribute reads are the main case.

## 7. What to do instead (option C), with the numbers it targets

1. **Write the boundary rule and enforce it.** A datum earns a component (or a blob) when it is observable, authorable in a `.luna` file, savable, or part of deterministic simulation. Everything else is a module cache with `Entity` keys, rebuilt or followed by change logs (ADR 0011/0013). Add the rule to `docs/guides/module-authoring.md` and the checklist, and check it in review: "who reads this, and through which surface?"
2. **Stop looking up blob names per access.** Cache `BlobId`s in a per-module struct built at `load` and resolve names only there. `luna-ui` already has such a struct for its internal path (`luna-ui/src/text.rs:580-611`); the public helpers at `:300-310` bypass it, and `luna-physics-module/src/soft.rs:679` calls `register_blob` on every soft-body sync-out. 48.1 ns → 10.4 ns per read, and it removes a string hash from every UI text access.
3. **Stop allocating on read.** `luna-ui`'s `text()` returns a fresh `String` (`luna-ui/src/text.rs:307-310`); give it a borrowed form (`with_text(registry, e, |&str| …)`) or a `&str` accessor plus a copy-on-write helper. 35.6 ns + one allocation → ~10 ns.
4. **Engine per-frame passes become columnar.** `luna-ui`'s layout already walks a dense `PreOrder` (`luna-ui/src/layout/mod.rs:30-72`) but fetches every node's attributes by id inside `par_map` (`:859-878`). One query pass per component into a scratch `Vec` indexed by pre-order index, then the existing loops, moves that work from 18 ns to 3.5 ns per attribute. The same applies to the renderer's extraction of cameras and lights and to `fps-and-replay`'s per-frame `MeshInstance` inserts.
5. **Add multi-entity accessors to `luna-ecs`.** `get2::<A, B>(a, b) -> Option<(&A, &B)>` (disjoint rows of one table) and `get_one_mut::<A, B>(a, b) -> Option<(&mut A, &B)>` remove the bulk of the 342 `.copied()` calls in the engine without giving up the single store.
6. **Make by-id access cheap for the entry points that need it.** Most capabilities and script calls touch one entity repeatedly. A `Registry::row(e)` view that caches table and row until the next structural change turns N `get`s into N pointer steps. This is the same guarantee Bevy's safety system gives; it needs the documented invalidation rule "not across a spawn, despawn, insert or remove".
7. **Extension traits so call sites read like methods.** `trait UiNodeExt { fn place(&self, e: Entity) -> UiPlace; fn set_place(&mut self, e: Entity, p: UiPlace); }` over the free functions costs nothing at runtime and removes most of the "no `self`" friction that 892 free functions create.
8. **Cost gates per subsystem.** `luna-ecs/tests/cost.rs` already asserts the core's numbers. Add one gate per engine module on its per-frame pass (UI layout of N nodes, renderer extraction, physics sync) so the access shape cannot silently regress, and so a future decision to split is made on data.

Ordered by payoff: 4 and 2 first (largest, local), then 3 and 5, then 6, then 1 and 7 as the written rules. If the by-id cost still hurts after those, option E (§11) is the next lever, and it is a change inside `luna-ecs` rather than a change to the engine's shape.

## 8. What this implies for the requirements and ADRs

- **R2.1** ("整个引擎建立在 ECS 架构上") is what puts engine internals into components. Reword it to what the engine actually needs and already does: the Registry is the one container for observable engine and gameplay state, read by Rust, C, hot modules, scripts and agents; ECS iteration and systems are how bulk work and gameplay are written. This is the one requirement-level change the question calls for.
- **ADR 0011** should gain the boundary test from §7.1 as its positive rule (today it states what a cache may not hold, not what earns a component).
- **A new ADR** should record the shapes §7.2-7.6 settles: blob ids resolved at load, per-frame passes columnar, multi-entity accessors, `row()` validity across structural changes. Record why "ECS only in gameplay" was rejected, so the question is answered once.
- **`docs/guides/module-authoring.md`** should say that a module's per-frame work is a pass over columns, not a loop of `get` calls, and give the UI layout pass as the example.

## 9. What would have to be true for option B to win

Stated so the decision can be revisited on evidence rather than re-argued:

- Agents, C and scripts stop needing generic access to engine state — that is, R6.1's "eval reaches everything through Registry data" is dropped and per-subsystem capabilities are accepted as the only surface.
- UI authoring leaves `.luna` scenes (R13) or gets its own format.
- Third-party hot modules no longer need to add widget kinds or render passes as data (ADR 0004/0017 reversed).
- A measured per-frame budget shows the UI or renderer hot path is dominated by by-id access *after* §7.2-7.6 are done.

None of those hold today.

## 10. Open questions

- Should `luna-ui`'s per-node attributes move into a module cache wholesale (Registry as authoring and observation surface only), or is a columnar pass over components enough? The measured 16.7× → ~2× gap suggests the pass is enough; a full cache duplicates state and needs its own write-back.
- Does the debug access guard (`luna-ecs/src/registry.rs:316-322`) need a release-mode cost, or is a per-subsystem cost gate cheaper than a checked access path?
- Which engine components are actually save-worthy? `transient` and `rollback` flags exist (ADR 0019), but no module's descriptor set has been audited against them yet; that audit is what turns §7.1 from a guideline into a list.
- Does the physics sync's change-log path still cost 100 ns per idle body (the audit's number), or did ADR 0013's write marking fix it? Unmeasured since the refactor.

## 11. If option B were taken: how id-and-range parallelism would work

The question that decides feasibility: with the ECS gone, how does an engine module still use threads the way a query does?

### What the ECS's parallelism actually is

Four parts, none of them ECS-specific (`luna-ecs/src/query.rs`):

1. **Work unit = a row range of a dense column** (`par_run`, `Range<u32>`).
2. **Disjoint handout of pointers** into those columns, done once for every component combination by `unsafe` code (`query.rs:908-919`, "SAFETY: ranges are disjoint").
3. **Ordered merge** of per-range results: command buffers are applied in row order, so the outcome does not depend on the thread count (`Commands::apply_all`, `query.rs:921-931`).
4. **A threshold**, so small matches run serially (`PAR_MIN_ROWS`, `for_each_auto`).

Nothing here needs the Registry. `luna-physics` already does the same thing with no ECS at all: a dense `Vec<Body>`, `DisjointSlice` for the unsafe handout (`luna-physics/src/disjoint.rs:1-60`), islands split into fixed batches (`island/splitter.rs:10`, `SPLIT_BATCH_SIZE = 16`), results combined in batch order (`step/mod.rs:1-5`).

### What each module would have to build

A slot store per component, and a range split per pass:

```rust
struct Col<T> {
    index: Vec<u32>,   // entity slot -> dense row (u32::MAX = absent)
    gens: Vec<u32>,    // entity slot -> generation that row belongs to
    rows: Vec<u32>,    // dense row -> entity slot
    dirty: Vec<u32>,   // dense rows written since the last sync
    data: Vec<T>,
}
```

- **By-id access** is `index[slot]` plus a generation check: no hash, no binary search. Measured below.
- **Parallel iteration** is `data.par_chunks_mut(n)` — rayon hands out disjoint `&mut [T]`, so the handout is safe and needs no `unsafe`, unlike the Registry's.
- **Multi-component passes** need struct-of-arrays: `positions.par_chunks_mut(n).zip(velocities.par_chunks_mut(n))`.
- **Determinism** needs one output buffer per chunk, merged in chunk order — the same rule `Commands::apply_all` enforces today, written per module.
- **Structural changes** cannot run inside a pass: queue them per chunk and apply in order.
- **The boundary** resolves `Entity` → slot once at sync-in, and stores `Entity` in blobs and event records as today.

That is one to two hundred lines per module for the store, plus a written merge rule per parallel pass, plus — the expensive part — the observation layer that descriptors give once today (§5).

### Where the parallelism would come from, and whether it is worth having

Measured, dense array versus Registry query, per-row work either one multiply or a 32-step dependent chain (`heavy`), median of 21 runs. `par` is `par_chunks(1024)` for the dense array and `QueryState::par_for_each` for the Registry; 16 hardware threads:

| rows | work | dense serial | dense par | query serial | query par |
|---|---|---|---|---|---|
| 1 000 | light | 1.6 µs | 1.7 µs | 3.3 µs | 18.8 µs |
| 1 000 | heavy | 26.9 µs | 21.6 µs | 22.9 µs | 29.1 µs |
| 10 000 | light | 14.4 µs | 14.2 µs | 16.8 µs | 51.9 µs |
| 10 000 | heavy | 273.5 µs | 126.1 µs | 202.4 µs | 36.5 µs |
| 100 000 | light | 102.8 µs | 25.0 µs | 128.6 µs | 46.1 µs |
| 400 000 | light | 401.6 µs | 54.8 µs | 510.2 µs | 69.6 µs |
| 400 000 | heavy | 5 824 µs | 684.7 µs | 6 030 µs | 693.4 µs |

What it shows:

- **At 1 000 to 10 000 rows, threads do not pay.** A dense pass is neutral (0.95-1.01×) and a Registry query is 5.7× *slower* in parallel than serial at 1 000 rows, because rayon's fixed cost per task (roughly 10-15 ns per item at these sizes) exceeds the work. Whatever replaces the ECS has the same problem, so **engine-scale passes should stay serial with a row-and-work threshold**, which is what `PAR_MIN_ROWS` and `for_each_auto` already do.
- **At 100 000 rows and up, both shapes scale by 4-9×.** The dense array and the query scale the same way, because both split a dense range; the ECS contributes the split, not the speed.
- **The heavy-work rows are noisy**: the two shapes vectorize differently because the Registry hands out separate columns and the dense probe hands out `Vec` pairs, so 10 000 heavy reads as 5.55× for the query and 2.17× for the dense array. Ordering, not the individual cells, is what to read.

### What a removal would actually buy on access

The per-id cost is where the engine's 2 109 calls live, so it decides the question. Archetype Registry versus a sparse-set `Col<P>` holding the same values, 2 000 entities:

| operation | archetype Registry | sparse set |
|---|---|---|
| get by id | 18.0 ns | 1.4 ns |
| get_mut by id (marking the write) | 14.4 ns | 2.1 ns |

Derived: the archetype lookup — TypeId hash, then the entity's location, then a binary search of the table's columns (`luna-ecs/src/registry.rs:731-737`, `table.rs:97-100`) — is what costs 13-18 ns. A per-component dense array makes it 1.4 ns. **That 13× is available without leaving the Registry**, by replacing table storage with per-component sparse sets (option E), which keeps descriptors, blobs, change logs, hierarchy, snapshots and the query API and only changes where a component's bytes live. It also makes structural change cheaper than today's archetype move and removes table fragmentation, at the cost of joins over several components instead of one table scan — for the 1-2 component passes the engine actually runs, a join over the smallest set is what EnTT does.

So the honest ordering of levers for "make engine access fast and parallel":

1. **Columnar passes over bulk data** (§7.4): 18 ns → 3.5 ns, no architectural change.
2. **Sparse-set storage** (option E): 18 ns → ~1.4 ns on every by-id call, keeps every other surface.
3. **Removal (option B)**: same ~1.4 ns inside each module, plus a second observation layer to write and keep in step.

Option B is dominated by option E on cost and by option A-plus-fixes on risk. Its parallelism is not better than option E's: both split dense ranges, and only the module that owns a dense array can also split *safely*.

## 12. The probe

Throwaway crate depending on `luna-ecs` by path, one `component!` per shape, median of 41 runs after 5 warm-ups, `black_box` on every result:

1. **Access table (§4, first table)**: 2 000 entities, five components plus one blob each; measure `get`, `get_mut`, `contains`, blob read with a cached `BlobId`, blob read with `register_blob(name)` per call, blob read plus `String::from_utf8_lossy(..).into_owned()`, a `QueryState::<(&P, &mut V)>::for_each`, and the matching native loops.
2. **UI frame (§4, second table)**: 1 000 and 5 000 entities; four passes per frame (layout reads `UiNode` and writes `UiPlace`; style reads `UiStyle` and writes `UiModulate`; text reads the text blob with a name lookup; hit test reads `UiPlace` and `UiNode`); the same four passes over `Vec<Node>`.
3. **Structural churn**: insert and remove one component on 1 000 entities holding three, and two in-place writes per entity per frame.
4. **Parallel crossover (§11)**: for 1 000 to 400 000 entities, a light per-row transform and a 32-step dependent one; serial and `par_chunks(1024)` over two `Vec`s, and serial and `par_for_each` over a `QueryState::<(&P, &mut V)>`.
5. **Sparse set versus archetype (§11)**: a `Col<T>` with `index: Vec<u32>`, `gens: Vec<u32>`, `rows: Vec<u32>`, `data: Vec<T>`, compared with `Registry::get`/`get_mut` over 2 000 entities.

To rebuild: `cargo new --bin probe`, add `luna-ecs = { path = "../luna-engine/crates/luna-ecs" }`, and copy the three loops above. Run with `cargo run --release`.

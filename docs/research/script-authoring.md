# Script module authoring: a module registry, `each`/`run` systems, queries and observers

Research ticket of the map "simpler script module authoring" (#204, ticket #205). It follows `docs/design/scripting.md` (§5 the authoring API, §5.10 static declarations, §6 the backends), `docs/guides/scripting.md`, the paradigm (`docs/design/paradigm.md` §2–§10, §14) and ADRs 0005, 0013, 0014, 0016 and 0022.

**Question.** How should a TypeScript script module register and write its components, singletons, channels, systems, observers, API tables and capabilities, with little ceremony, without giving up explicit registration on a registry, static analysability or speed?

**What the human has said.** Today's authoring is too complex. A class-and-decorator module, global free functions such as `system(...)` and registration implied by export names are rejected. Wanted: "2 and 3 combined", meaning data and functions, explicit registration at the top level, per-entity callbacks whose parameters come from the query, and forms that are not per entity. Flecs is the reference to study.

**Notes.** Researched 2026-11-09 on the branch `worktree-agent-aa96aa7944934a605`. Every external claim cites its primary source: official documentation or source code, at a tag or commit given in §11. Claims about luna cite files in this repository. "Derived" marks a conclusion drawn from cited facts or from measurements, not stated by a source. Every number was measured with the prototype in `research/script-authoring/` (§8), on the build machine (Ryzen 9 9950X), natively in release, pinned with `taskset -c 0-11`.

---

## TL;DR

- **The registry is the module.** A file gets it at top level, `const m = module("example.counter_js")`. Everything is registered on it: `m.component`, `m.channel`, `m.system`, `m.capability`, `m.provide`, `m.use`. There is one registry per module. Names are scoped by it, so `"Counter"` becomes `example.counter_js::Counter`, as a Flecs module scopes what its import function registers. The stage is a property of the system, not a registry of its own. This keeps every registration explicit and greppable, gives the static analyser one anchor per file, and needs no free `system()` (§4).
- **A system is a builder chain whose terms type its callback**: `m.system("move").read(Vel).write(Pos).each((v, p, it) => { p.x += v.x * it.dt; })`. This is Flecs's `world.system<Position, const Velocity>().each(...)`. It also matches EnTT's `view.each` and Koota's `updateEach`. TypeScript infers each parameter from the term that adds it, so a read term's fields are read-only in the editor. There are four forms (§5.3):
  - `each`, per entity;
  - `run`, once per run, which iterates the query itself, aggregates or does lookups;
  - `chunks`, today's per-chunk callback;
  - observers, `m.system(...).on(Channel)` or `.on(changed(C))`, which run on the records or entities logged since their last run.
  Observers keep luna's pull model. They run at their own stage and order, never at the time of the write. Flecs's and Bevy's synchronous observers and hooks are what ADR 0005 rejects.
- **`each` is compiled, not called.** luna's transform turns an `each` into the chunk loop a person writes today, and the S13 inliner then turns its field accesses into typed-array indexing. The prototype does this in about 1,000 lines of Rust over oxc. It produces exactly today's indexing (§7.2), and its runs match the hand-written loops (§8.3):

  | Workload (1M entities) | Per-entity callback compiled at load | Same callback run per row at run time |
  |---|---|---|
  | integrate | 0.97× hand-written on V8, 1.02× on QuickJS-NG | 16× on V8, 2.5–3× on QuickJS-NG |
  | eight-system frame | 1.03× on V8, 1.00× on QuickJS-NG | 6.4–6.9× on V8, 1.26–1.35× on QuickJS-NG |

  Every variant ends with the same World bytes.
- **What is written by hand today is derived from the registration code** (§5.7):
  - component and system names, from the module;
  - the manifest's contract lists, from the registrations;
  - a system's `reads`, `writes` and `sends`, from what its callback touches;
  - capability ids, summaries and argument types;
  - API table descriptions, from typed entries;
  - docs, from JSDoc comments.
  The manifest keeps only policy: version, requirements, grants, limits and determinism.
- **What counts as a compile error** is listed in §7.3. Examples: writing a read term, a field the layout lacks, a row used as a value, an `async` callback, a callback that is not written in place.
- **Engine work** is listed in §9. It covers the transform step, a `module()` registry in the runtime, `run` and observer support in the host, change logs reachable from scripts, and generating the contract and docs at load. Today's API goes away, with no compatibility layer.

---

## 1. Today's ceremony

The counter (`examples/fps-and-replay/assets/modules/counter/`) is the smallest complete example. What it writes by hand, and where it writes it again:

| Item | Written in `counter.ts` | Written again |
|---|---|---|
| component and channel names | `component("example.counter_js::Counter", …)` with the full name | `contract.components` / `contract.channels` in `counter.luna`; a `[entry … kind=component]` with its fields in `docs/counter.luna` |
| a system's name | `name: "example.counter_js.increment"` with the full name | — |
| the query | `query: { write: [Counter] }` | the views again in `run`: `const c = chunk.write(Counter)` |
| per-entity work | `for (let i = 0; i < chunk.len; i++) { const v = c.value(i) + 1; c.setValue(i, v); … }` | the row index passed to every accessor |
| extra access | `sends: [Stepped]`, `reads: [Gain]` | the same handles in the body (`chunk.send(Stepped, …)`, `chunk.get(input, Gain)`) |
| a singleton | `const input = singleton("example.counter_js")` in `load` | its absence handled at each read (`?.value ?? 1`) |
| a capability | `id: "counter_js.spawn"`, `summary: "…"`, `args: { count: "integer" }` | the handler's parameter type `{ count }: { count: number }`; the summary again in `docs/counter.luna` |
| registration phase | everything inside `export function load()` | — |

Across the five examples (§6), the hand-written files total 556 lines: TypeScript, manifests, docs and the turret's API description and lock. The sketch writes 281 lines by hand for the same modules: 251 of TypeScript and 30 of manifest. The turret's lock adds 32 lines, written by a tool (§6.6).

The rules this must keep are set by luna's design:
- a script module is a full module with a manifest (paradigm §2.3, ADR 0022);
- every system declares its stage, labels and access (ADR 0014);
- events are records pulled from channels, never callbacks (ADR 0005, paradigm §8);
- caches follow change logs (ADR 0013);
- the hierarchy is core data, and there are no general relationships (ADR 0016, paradigm §6);
- the module's shape is readable from its source without running it (scripting design §5.10).

---

## 2. Prior art

### 2.1 Flecs v4

Facts are from Flecs v4.2.0 (master `6879066`, 2026-11-05) unless marked otherwise. v4.2 changed several APIs that v4.0 and v4.1 documented ([fl-v42]).

**Modules are registries scoped by an entity.**
- A C++ module is a class whose constructor registers components and systems. `world.import<T>()` runs it ([fl-modules]):
  ```cpp
  struct vehicles { vehicles(flecs::world& world) {
      world.component<Car>();
      world.system<Car, Moving>("Move").each([](flecs::entity e, Car& car, Moving) {}); } };
  world.import<vehicles>();
  ```
- The import sets the scope to the module's entity (`ecs_set_scope`) before the constructor runs. Everything it creates becomes a `ChildOf` the module and is named under it: "the Position component will be created as simple::module::Position" ([fl-module-impl], [fl-simple-module]).
- In C, `ECS_MODULE(world, Vehicles)` inside `VehiclesImport()` does the same, and `ECS_IMPORT(world, Vehicles)` imports it ([fl-modules-c], [fl-module-h]).
- "Importing a module twice has no penalties in Flecs, it will not define your systems and components twice" ([fl-design-import]).
- Disabling a module's entity disables its systems and observers ([fl-sys-disable]).
- No primary source documents unloading or reloading a C/C++ module. Modules can only be loaded from a library ([fl-module-c]).

**Systems take their query from their signature and come in two forms.**
- `world.system<Position, const Velocity>("Move").each([](Position& p, const Velocity& v){...})` ([fl-sys-basic]).
- The template arguments are the query's terms, in order. `const T` makes a term `In`, and `T*` makes it optional ([fl-q-sig]). Owned terms default to `InOut`; terms with another source (`up`, a fixed entity, a singleton) default to `In` ([fl-q-inout]).
- `each` may take a leading `flecs::entity`, or `(flecs::iter&, size_t)`, before the terms ([fl-q-each], [fl-delegate]).
- "The `run()` function can be invoked multiple times per frame, once for each matched table. The `each` function is called once per matched entity" ([fl-sys-run]):
  ```cpp
  .run([](flecs::iter& it){ while (it.next()) { auto p = it.field<Position>(0); for (auto i : it) p[i].x++; } });
  ```
- v4 removed v3's `iter()` callback in favour of `run` with `it.next()` ([fl-migration]).
- In v4.2, a system builder without template arguments infers its terms from the `each` lambda's parameter types. Only the source says so; the docs do not ([fl-sys-impl-infer]).
- The Rust binding (`flecs_ecs` 0.2.2) has the same two forms ([fl-rust]):
  ```rust
  world.system::<(&mut Position, &Velocity)>().each(|(p, v)| { p.x += v.x; });
  world.system::<(&Tag, &Position)>().run(move |mut it| {
      while it.next() { let pos = it.field::<Position>(1); for i in it.iter() { /* pos[i] */ } } });
  ```

**Phases, order and threads.**
- `kind(phase)` puts a system in a phase. The built-in phases are `OnStart`, `OnLoad`, `PostLoad`, `PreUpdate`, `OnUpdate`, `OnValidate`, `PostUpdate`, `PreStore` and `OnStore`. Custom phases are entities with a `DependsOn` pair ([fl-sys-phases]).
- Custom pipelines are queries over systems ([fl-sys-pipeline]).
- Within a phase, systems run in entity-id order, which "generally means that systems will be ran in the order they are declared". It is not guaranteed once ids are recycled ([fl-sys-order]).
- The design guide asks for control "at the module level, _never_ at the individual system level… modules may reimplement their features with different systems" ([fl-design-order]). ADR 0014 adopted this point as cross-module ordering by labels.
- `interval`, `rate` and `tick_source` throttle a system ([fl-sys-timers]).
- `multi_threaded()` splits each table across N threads ([fl-sys-mt]).
- `immediate()` runs a system outside readonly mode: "Operations passed the iterator's world execute immediately; operations passed its stage remain queued" ([fl-sys-immediate]).
- v4.2 removed the world's implicit deferred mode. Queued operations go through an explicit stage ([fl-manual-stage], [fl-v42]).
- A pipeline inserts a merge of queued commands before a system that reads a component another system may have written through its stage. A system declares such writes with `.write<T>()` ([fl-sys-sync]).

**The query language.**
- Access: `[in]`, `[out]`, `[inout]`, `[none]` ([fl-q-access]).
- Operators: `,`, `||`, `!` and `?`, for and, or, not and optional ([fl-q-ops]).
- Sources: a fixed entity, as `SimTime(Game)` ([fl-q-src]).
- Traversal: `up`, `self|up` and `cascade` over traversable relationships, `ChildOf` by default ([fl-q-up]).
- Variables: `$Location` ([fl-q-vars]).
- Change detection: one counter per table and component, so a cached query skips tables whose terms did not change (`q.changed()`, `it.changed()`, `it.skip()`) ([fl-q-changes]).
- Query caching: `QueryCacheDefault`, `Auto`, `All` and `None`. System queries are cached ([fl-q-cache]).
- Singletons in v4.2 are a component trait. A query term on a `Singleton` component matches it on the component's own entity, and "the old `.singleton()` method and `TimeOfDay($)` notation are no longer supported" ([fl-singleton]).

**Observers and hooks are synchronous.**
- Observers are written `world.observer<Position>().event(flecs::OnSet).each(...)` ([fl-obs]).
- Custom events are emitted with `world.event<E>().id<T>().entity(e).emit()`, or queued with `enqueue` ([fl-obs-custom]).
- `Monitor` reports entities that start or stop matching a query ([fl-obs-monitor]).
- `yield_existing` reports existing matches when the observer is created ([fl-obs-yield]).
- Observers run with the operation that triggers them. When the operation is queued, they run when the queue merges ([fl-obs-timing]).
- Order between observers is undefined, except that OnSet and custom events keep emit order ([fl-obs-order]).
- Hooks (`on_add`, `on_set`, `on_replace`, `on_validate`, `on_remove`) are limited to one per component and kind. They may modify the component, while observers should not ([fl-obs-hooks], [fl-hooks]).

**Flecs Script is data, not systems.** It is a runtime DSL for entities, prefabs, templates and component values. Its syntax declares no systems or observers ([fl-script]). Its functions are expression-only ([fl-script-fn]).

**Bindings.** The C core and its C++ API are official. Every other binding (C#, Rust, Zig, Lua, Java) is a community project, and there is no official JavaScript or TypeScript binding ([fl-bindings], [fl-polyglot]).

### 2.2 Bevy 0.20.1

**Registry and plugins.**
- `App` holds `SubApp`s. A sub-app is "a secondary application with its own World", such as the render app, fed by an extract function and the `ExtractSchedule` ([bv-app], [bv-subapp], [bv-extract]).
- A `Plugin` is `build(&self, app: &mut App)` plus `finish` and `cleanup`. Any `fn(&mut App)` is a plugin ([bv-plugin]).
- Registration is explicit and goes through the `App`: `app.add_systems(Update, (a, b).run_if(c))` ([bv-add-systems]).

**Systems take their access from their signature.**
- Systems are functions whose parameters are `SystemParam`s: `Query<(&Player, &mut Score)>`, `Res`, `ResMut`, `Commands`, `Local`, `MessageReader` ([bv-sys]).
- The function is turned into a system by trait impls over every arity from 0 to 16 (`all_tuples!`). Each parameter's `init_access` registers what it reads and writes ([bv-fnsys], [bv-param]).
- `Single<D, F>` skips the system when zero or several entities match ([bv-single]).
- `par_iter_mut().for_each` runs the rows in parallel ([bv-par]).
- `&mut World` makes a system exclusive ([bv-world-param]).
- Systems run in parallel and in no fixed order unless they are ordered ([bv-sys-order]). ADR 0014 rejected this for luna.

**Observers and hooks run inside the change.**
- Observers are written `app.add_observer(|event: On<Party>, …| …)`, or `On<Add<Name>>` for lifecycle events ([bv-observer], [bv-lifecycle-add]).
- `World::trigger` runs observers immediately, and `Commands::trigger` runs them at the next sync point ([bv-obs-timing]).
- Component hooks (`on_add`, `on_insert`, `on_discard`, `on_remove`, `on_despawn`) are `fn(DeferredWorld, HookContext)` and run inside the structural change. A component has one hook per kind ([bv-hooks]).

### 2.3 Unity Entities 1.4

**World and systems.**
- A `World` owns entities and systems. By default every system is added to one world ([un-worlds]).
- `ISystem` is a struct with `OnCreate`/`OnUpdate(ref SystemState)` ([un-isystem]).
- Order is set by attributes: `[UpdateInGroup]` and `[UpdateBefore/After]` within one group ([un-order]).

**Queries are rewritten at compile time.**
- `foreach (var (t, s) in SystemAPI.Query<RefRW<LocalTransform>, RefRO<RotationSpeed>>())` is rewritten by a source generator. It caches an `EntityQuery` in the system and replaces the `foreach` with an enumerator, with cached type handles updated before each loop. "The query cannot be stored in a variable": its types must be known at compile time ([un-query], [un-query-impl], [un-query-reuse]).
- `SystemAPI` methods are stubs that throw unless generated code replaces them ([un-systemapi]).

**The per-entity job becomes a chunk job.**
- `IJobEntity` takes its query from `Execute(ref A a, in B b)`: `ref` means read-write, `in` means read-only, and `[WithAll]`, `[WithNone]` and `[WithChangeFilter]` narrow the query. "Source generation creates a struct that implements IJobChunk" ([un-ijobentity]).
- The chunk form, `IJobChunk.Execute(in ArchetypeChunk chunk, …)`, is what it compiles to ([un-ijobchunk]).
- A system or job that is not `partial` is a compile error ([un-errors]).
- The change filter is per chunk. It only checks whether a system with write access ran ([un-change]).
- `Entities.ForEach`, a lambda form, is deprecated in favour of `IJobEntity` and `SystemAPI.Query` ([un-foreach]).

### 2.4 Unreal Mass (UE 5.5–5.9)

Unreal's source needs a linked account, so these facts come from the API reference only.

**Processors and their queries.**
- A `UMassProcessor` registers its queries in `ConfigureQueries`, "called internally during processor's initialization", before the dependency solver runs ([ue-configure]).
- A query lists requirements: `AddRequirement<T>(EMassFragmentAccess::ReadOnly|ReadWrite, EMassFragmentPresence::All|Any|Optional|None)`, tags, shared fragments and subsystems ([ue-req], [ue-query]).
- `ForEachEntityChunk(Context, fn)` runs `fn` once per chunk. Inside it, `Context.GetMutableFragmentView<T>()` returns a `TArrayView` over the column ([ue-query], [ue-ctx]).
- UE 5.9 adds `FQueryExecutor` with `FQueryDefinition<FMutableFragmentAccess<FA>, …>`, which declares the query as a type list ([ue-simple]).

**Order, registration and observers.**
- A processor is ordered by `ExecutionOrder { ExecuteInGroup, ExecuteBefore, ExecuteAfter }` within a `ProcessingPhase` ([ue-order], [ue-processor]).
- Processors register through their class default objects (`UMassEntitySettings::ProcessorCDOs`, "all the processors available in the given binary") when `bAutoRegisterWithProcessingPhases` is set ([ue-settings], [ue-processor]).
- Observers are processors that observe one fragment type for `Add` or `Remove` ([ue-observer]).
- Composition changes are batched in a command buffer at the end of the processing batch ([ue-overview]).

### 2.5 EnTT v4.0.0

- `entt::registry` holds entities and components, and components need no declaration. There is no system concept: the library "does not attempt … to control its main loop or process scheduling" ([en-no-systems]).
- `registry.view<position, velocity>(entt::exclude<renderable>).each([](auto entity, auto &pos, auto &vel){})` takes its callback parameters from the view's types, with the entity optional ([en-view]).
- Signals `on_construct`, `on_update` and `on_destroy` call listeners synchronously ([en-signals]).
- `ctx()` holds context variables, which serve as singletons ([en-ctx]).
- `entt::organizer` derives a function's reads and writes from its parameter types (constness decides) and builds a task graph it does not run ([en-organizer]).

### 2.6 Godot GDExtension (Godot 4.7.2, godot-cpp 10.0.0, gdext 0.5.5)

**An explicit registry handed to an entry point.**
- An extension exports one entry symbol, named in its `.gdextension` file. It returns `initialize` and `deinitialize` callbacks, which Godot calls once per initialization level: core, servers, scene, editor ([gd-iface], [gd-cpp-entry]).
- In godot-cpp, registration is explicit calls inside `initialize`: `GDREGISTER_CLASS(T)`, then `ClassDB::bind_method(D_METHOD("set_id", "id"), &T::set_id)`, `ADD_PROPERTY`, `ADD_SIGNAL` in the class's static `_bind_methods` ([gd-cpp-entry], [gd-classdb], [gd-bind]).
- Every call passes the library token the entry point received ([gd-classdb-token]).

**gdext registers through macros instead.** It uses `#[derive(GodotClass)]`, `#[godot_api]` and `#[func]`, and registers every class "without needing to mention them in a central list" ([gd-rust-init], [gd-rust-macros]). That is the implicit registration the human rejected.

### 2.7 Luau: Jecs 0.11.0 and Matter 0.8.5

**Jecs.**
- `world:component()` makes a component, and `for e, a, b in world:query(A, B):with(C):without(D) do` iterates; `:cached()` keeps the matched archetypes ([jc-query], [jc-ops], [jc-cache]).
- Hooks (`OnAdd`, `OnChange`, `OnRemove`) are component traits, and `world:added/changed/removed` are multi-listener signals. Both run synchronously on mutation ([jc-hooks], [jc-signals]).
- No primary source shows a scheduler in Jecs's core.

**Matter.**
- Systems are module scripts returning a function, or `{ system, priority, after }`, and `Loop:scheduleSystems` orders them ([mt-loop], [mt-start]).
- `world:queryChanged(C)` yields changes since the system's last run ([mt-changed]).
- Its hooks (`useEvent`, `useThrottle`) keep per-system state keyed by the call site's file and line ([mt-hooks]).

### 2.8 TypeScript and JavaScript ECS libraries

| Library (version) | Components | Queries | Systems and registry | Per-entity callback | Build-time step |
|---|---|---|---|---|---|
| bitECS 0.4.0 | any user object, e.g. SoA `{ x: Float32Array }` ([bx-components]) | `query(world, [A, B])`, `Not`, `Or`, `Hierarchy` ([bx-query]) | "No formal concept of systems, only queries" ([bx-intro]) | none: loops index `Position.x[eid]` ([bx-readme]) | none |
| Becsy 0.16.1 | `@component` classes with `@field` decorators, SoA buffers ([bc-components]) | `this.query(q => q.current.with(A).write)`; `added`, `removed`, `changed` lists computed before `execute` ([bc-queries]) | `@system` classes registered by the decorator; `schedule(s => s.before(...))` ([bc-systems]) | none: `for (const e of q.current) e.write(A)` | only on the library itself, removing checks for a perf build ([bc-rollup]) |
| Koota 0.6.6 | `trait({ x: 0 })`, SoA of plain arrays ([ko-traits]) | `world.query(A, B)`, `Not`, `Or`, `Added`, `Removed`, `Changed` ([ko-query]) | none: functions called from the frame loop ([ko-app]) | `updateEach(([a, b], entity) => …)`, typed from the query ([ko-types]) | none |
| Miniplex 2.0.0 | properties of plain objects ([mp-entities]) | `world.with("a").without("b")` ([mp-query]) | none: "does not have any built-in notion of systems" ([mp-systems]) | `for (const { a, b } of query)` | none |
| Thyseus 0.18.0 | class instances in object columns ([th-table]) | `Query<[A, B], With<C>>` as a parameter type ([th-filters]) | `world.addSystems(Schedule, [fns])`, run in insertion order ([th-world]) | `for (const [pos, vel] of query)` | TS transformer: appends `fn.getSystemArguments = (w) => [Query.intoArgument(w, [A, B])]` from the parameter types ([th-transform]) |

**How Koota's `updateEach` works.** It builds a fresh object per entity and trait from the SoA columns, calls the callback, then writes every field back. Traits that are tracked are compared field by field first ([ko-update], [ko-accessors]). Its own guidance is to hoist the callback to module scope rather than create "a new function for every entity being updated" ([ko-perf]).

**Thyseus's transformer.**
- It reads only parameter types. The loop-body rewrite it once had (inserting `deserialize()`/`serialize()` around `for…of` bodies) is disabled: commented out, with its tests ([th-iterators]).
- Its `@struct` binary components were removed in 0.14 ([th-changelog]).

**Others.**
- ecsy declares `static queries = { moving: { components: [...] } }` on a system class ([ecsy]).
- Javelin offers a chunk form and a function form, and its docs give the only quantified primary-source cost of a per-entity callback found: "if you don't mind a **5x iteration performance hit**, consider using the function form" ([jv-systems]).
- noctjs/ecs-benchmark measures iteration, but its cases use each library's loop form, and its README does not compare callbacks with loops ([ecs-bench]).

### 2.9 What the prior art agrees on

| Concept | Flecs | Bevy | Unity | Mass | EnTT | Godot | Koota/Thyseus | Fit for luna |
|---|---|---|---|---|---|---|---|---|
| Registry | the module's entity, scope set during its import function | the `App` (`Plugin::build`) | the `World` (bootstrap) | processor CDOs | the `registry` | the library token at each init level | none / the `World` | the module (§4) |
| Query declared by | template args, builder or DSL | parameter types | generic args, rewritten by codegen | `ConfigureQueries` calls | view template args | — | call args / parameter types | builder terms |
| Per-entity form | `each` | `for … in &mut query` | `IJobEntity.Execute`, compiled to a chunk job | `ForEachEntityInChunk` | `view.each` | — | `updateEach` / `for…of` | `each`, compiled to a chunk loop |
| Not-per-entity form | `run` + `it.next()` | `Query` methods, exclusive `&mut World` | `IJobChunk`, `SystemAPI` | `ForEachEntityChunk` | iterate the view | — | the query object | `run`, `chunks` |
| Observers | synchronous, at the operation or merge | synchronous, at trigger or sync point | — | processors on Add/Remove | synchronous signals | signals | synchronous callbacks | pulled systems (ADR 0005) |

Derived:
- Every engine with systems puts the query beside the callback and derives the callback's parameters from it. That is Flecs's templates, Bevy's signature traits, Unity's source generator and EnTT's views.
- Engines that need speed from a per-entity form compile it into a chunk loop: Unity's `IJobEntity` becomes an `IJobChunk`, and Flecs's C++ `each` is a template the compiler inlines into the table loop ([fl-delegate]).
- The JavaScript libraries without a compile step either expose loops (bitECS, Miniplex, Thyseus) or pay per entity (Koota's object per trait, Javelin's "5x").

---

## 3. What fits luna and what does not

| Concept | Fits? | Why |
|---|---|---|
| Module as the registry, names scoped by it (Flecs modules, Godot's library token) | yes | A script module is a module with its own name; names follow `<module>::<Type>` and `<module>.<system>` (paradigm §2.3, §17). |
| Registering inside an import function versus at top level | top level | luna evaluates each load in a fresh context and runs `load` again on reload (scripting design §7.1), so the top level of the file runs exactly once per load, as an import function would; handles must be top-level `const`s for other files, tests and the static analyser (§5.10). |
| Importing a module twice is a no-op (Flecs) | not needed | Dependencies are manifest `[requires]` sections resolved by the App (paradigm §10.1). |
| Phases with `DependsOn`, custom pipelines (Flecs), schedules as labels (Bevy) | no | luna has a fixed set of stages and orders inside them by labels (ADR 0014, paradigm §9.1). A system names its stage; there is nothing to register per stage. |
| Order by declaration (Flecs) | partly | luna already breaks ties by registration order within a module (paradigm §9.3), so declaration order is the default order of unconstrained systems; labels cross modules. |
| Parallel and order inferred from access (Bevy) | no | Sequential schedule (ADR 0014); parallelism is row ranges inside a system (`parallel`, paradigm §9.5), as Flecs's `multi_threaded`. |
| `each` with parameters from the query | yes | TypeScript can type a callback's parameters from a builder's accumulated terms (§5.2, checked with `tsc` in §8). |
| `run` once per run with the iteration in the callback (Flecs) | yes, with host work | luna's host pushes chunk calls of up to 4,096 rows into `run(chunk)` (scripting design §6.7); a callback that iterates itself needs the host to hand chunks on request (§9). |
| In/out access per term | yes | `read`, `write`, `writeMarked` exist (paradigm §9.4, ADR 0013). |
| `with`, `without`, `changed` terms | yes | luna-ecs query filters (paradigm §9.4). |
| Optional terms, `or` terms, query variables | no (not in luna-ecs) | luna's queries have none of them (paradigm §9.4 lists every term kind). A lookup goes through `it.get` instead. |
| `up`, `cascade`, relationship traversal | no | The hierarchy is core data without query traversal, and general relationships are deferred (ADR 0016, paradigm §6). `it.get(parent, C)` covers the lookup. |
| Singleton source (Flecs `Singleton` trait, Bevy `Single`, Unity `GetSingleton`) | yes | Singletons are entities named after their module (paradigm §5.1). `.single(C)` reads `C` from its owner's singleton once per run. |
| Change detection per table (Flecs) or per chunk (Unity) | partly | luna has per-row ticks (`changed` terms) and change logs (paradigm §7); ADR 0013 rejected per-chunk versions. |
| Observers and hooks run inside the operation (Flecs, Bevy, EnTT, Jecs, Koota) | no | Callbacks into module code at mutation time break parallel queries and hot unload and leave nothing to observe (ADR 0005, ADR 0013, paradigm §8). The authoring shape survives as a system that reads a channel or a change log at its own stage (§5.4), as Matter's `queryChanged` reads changes since the system last ran. |
| Exclusive and immediate systems (Bevy `&mut World`, Flecs `immediate`) | later | luna caps exclusive systems and hot or script systems cannot be exclusive yet (paradigm §9.4 "As built (R11-15)"); capabilities are the exclusive class today. |
| `interval` / `rate` (Flecs) | no | Simulation runs in the fixed step; timers are `luna.logic` data (paradigm §9.2, §12.2). |
| A scripting DSL for data (Flecs Script) | no | Scenes and prefabs are `.luna` data (paradigm §11). |
| Code generation from declarations (Unity's generators, Thyseus's transformer) | yes | luna already transforms every file with oxc and rewrites accessor calls (S13 inliner, scripting design §6.9). |
| Call-site keyed state (Matter's hooks) | no | Module variables are a cache; persistent state is World data (paradigm §3.3, scripting design §5.9). |
| Per-entity objects with write-back (Koota) | no | An object per entity and trait is the allocation S13 removed from sends and gets; compiling `each` avoids it. |
| Sub-apps and worlds as registries (Bevy, Unity) | no | One App, one World; a module registers into the App through its `ModuleContext`. |

---

## 4. What "registry" should mean

The registry is the object a script registers on. Five candidates:

| Option | Shape | For | Against |
|---|---|---|---|
| **A. The module: one registry per module, at top level** | `const m = module("example.counter_js"); m.component(…); m.system(…)` | Matches what a luna module is (one manifest, one contract, one owner of its names). Names scope by it. One anchor per file for the analyser. Top-level `const` handles stay importable. Flecs modules and Godot's library token are this. | The name repeats the manifest's (checked at load, §10 Q1). |
| B. A registry handed to an entry function | `export default (m: Registry) => { … }` or `export function load(m)` | Bevy's `Plugin::build(&mut App)`, Godot's `initialize`. Nothing global. | Handles made inside a function cannot be `export const`, so tests, other files and contract modules lose them; one more indentation level; the human asked for top-level registration. |
| C. Registries per kind | `components.add(…)`, `systems.add(…)`, `capabilities.add(…)` | Each list is easy to find. | Several imports for one module; nothing gains from the split; no prior art. |
| D. A registry per stage or schedule | `const fixed = m.stage("fixed"); fixed.system(…)` | Bevy's `add_systems(Update, …)`. | A stage is one property of a system in luna (ADR 0014); observers and capabilities have no stage. As builder sugar, `.fixed()` reads the same. |
| E. A caller-supplied registry targeting a World or sub-App | `register(app.subApp("render"), …)` | Bevy sub-apps, Unity worlds. | luna has one App and one World; a module registers through the `ModuleContext` the App hands it (paradigm §2.3). |

**Recommendation: A.**

**How it behaves.**
- `module(name)` is the only free function that registers anything. It returns the registry of the module being loaded, and fails with `INVALID` if `name` is not the manifest's name.
- Every other registration is a method of the registry: components, channels, blobs, symbols, systems, observers, API tables used and provided, and capabilities.
- Registration stays valid only while the module loads (`WRONG_PHASE` after). The file's top level runs during the load.
- `load()` is no longer needed. An `unload()` export can stay for modules that must leave a state blob.

**Multi-file modules.** Other files of the module import the registry from the entry file (`import { m } from "./main"`), or call `module(name)` again, which returns the same registry.

**What it gives.** Names become relative: `m.component("Counter")` is `example.counter_js::Counter`, `m.system("increment")` is `example.counter_js.increment`, and `m.capability("spawn")` is `counter_js.spawn`, since a capability's area is the module's short name (paradigm §15.2). A name with `::` keeps its owner, so `game.combat` can register the Rust module's `luna-example-gameplay::Health`.

---

## 5. The API sketch

The declarations are `research/script-authoring/sketch/luna.d.ts`, with stand-ins for contract modules in `sketch/contracts.d.ts`. `tsc` 5.9 in strict mode checks the five rewritten examples against them, plus `examples/errors.ts`, whose every `@ts-expect-error` line must be a type error (§8). The parts:

### 5.1 The module and its data

```ts
import { module, entity, u32 } from "luna";

const m = module("example.counter_js");                 // the registry: this module

/** A counter the increment system adds 1 to every update. */  // → its docs entry
export const Counter = m.component("Counter", { value: u32 });   // example.counter_js::Counter
export const Gain = m.component("Gain", { value: u32 }, { default: { value: 1 } });
export const Stepped = m.channel("Stepped", { counter: entity, value: u32 }, { capacity: 1024 });
const Snapshot = m.blob("snapshot");
const damageable = m.symbol("combat.damageable");
m.singleton;                                            // the module's singleton entity
```

Field types, layouts, `default` and `flags` are today's (scripting design §5.3).

### 5.2 Systems and `each`

```ts
m.system("scale")                 // example.counter_js.scale
  .fixed()                        // or .stage("post_update"); default "update"
  .after("luna.physics.events")   // .before(…), .labels(…), .parallel()
  .read(Counter)                  // terms, in parameter order
  .writeMarked(Scaled)            // .write(C): stamps every row; .writeMarked(C): rows it sets
  .single(Gain)                   // Gain on its owner's singleton, once per run
  .with(Tag).without(Dead).changed(Counter)  // filters: no parameter
  .each((c, s, gain, it) => {     // one parameter per term, then `it`
    const v = c.value * gain.value;
    if (s.value !== v) s.value = v;          // sets and marks this row
  });
```

**Rows.**
- Each term adds one parameter to `each`. `read` gives a row whose fields are read-only (`ReadRow<F>`). `write` and `writeMarked` give a row whose fields can be set (`Row<F>`). `single` gives the singleton's values, read-only.
- An array field is indexed: `t.rotation[0]`, `t.rotation[0] = v`.
- A row is not a value. It cannot be stored, passed or returned, because it only exists as the loop's index (§7.3).

**`it`, the last parameter.** It is optional, and holds:
- `it.entity`;
- `it.dt` and `it.step`, which are `FixedTime` in `fixed` and `Time` otherwise;
- `it.get(e, C)`, a lookup of another entity, returning a record or `undefined`;
- `it.blob(e, b)`, `it.send(ch, record)` and `it.commands`.

**`return` ends the row**, like `continue`.

**Access a system does not need to declare.** The analyser adds to the system's declaration (§5.7):
- a `get` of `C` adds `C` to `reads`;
- a `send` to `ch` adds `ch` to `sends`;
- `commands.insert/remove/spawn` of `C` adds `C` to `writes`.

`.reads(…)`, `.writes(…)` and `.sends(…)` remain for what a helper function the callback calls touches, since the analyser reads only the callback.

### 5.3 Forms that are not per entity

| Need | Form |
|---|---|
| Per entity | `.each((a, b, it) => …)` |
| Once per run, iterating the query itself: setup before the rows, a result after them | `.run((q, cx) => { setup; q.each((a, b, it) => …); after; })`; `q.each` compiles like `each` |
| Whole-query aggregation | `.run((q, cx) => { let n = 0; q.each((h, f) => { if (f.visible && h.hp < h.max / 2) n++; }); report(n); })` |
| Once per run with no query (a step's bookkeeping) | `m.system("tick").fixed().run((_, cx) => …)`: runs once per stage run. Today this needs a query on a core singleton (`query: { read: [FixedTime] }`, `combat.ts`) |
| Lookups of other entities | `it.get(e, C)` / `cx.get(e, C)`, declared from use; `.single(C)` for singletons |
| Today's chunk callback, for code that must see chunk boundaries (setup per chunk, row indices) | `.chunks((chunk) => …)`, the current `run(chunk)` unchanged |
| Exclusive (whole-World access) | not offered: script systems cannot be exclusive (paradigm §9.4); maintenance that needs it is a capability or a Rust module. If a need appears: `.exclusive((world) => …)` with eval's `luna.world` |

`run` is Flecs's `run` with `it.next()`, without the iterator ([fl-sys-run]). `q.each` iterates every matched chunk, so the setup runs once per system run, not once per chunk. A `parallel` system's `run` would run once per row range, each on its replica. It needs the host change in §9 (2).

### 5.4 Observers: channels and change logs

An observer is a system whose rows are the records a channel received, or the entities a change log recorded, since it last ran. It is ordered and declared like any system and runs at its stage. Nothing runs at the time of the send or the write (ADR 0005, ADR 0013).

```ts
// Per record: `ev` is the record's fields, read-only; `it.event` its header (seq, step, resimulating).
m.system("log_hits").on(HitEvent).each((ev, it) => { … });

// Once per run, if records came: aggregate, then write.
m.system("track").on(TriggerEvent).fixed().after("luna.physics.events").run((events, cx) => {
  const changed = new Map<Entity, ValuesOf<typeof Inside>>();
  events.each((ev) => { … changed.set(ev.sensor, …); });
  for (const [zone, set] of changed) cx.commands.insert(zone, Inside, set);
});

// Change logs: entities that got, changed or lost a component since the last run.
m.system("on_spawn").on(added(Health)).each((e, it) => { … it.get(e, Health) … });
```

**What the runtime keeps.** The cursor is kept per observer, in the module's cache.
- The first run after a load reads only the current step's records. That is what `combat.ts` does today by hand: its cursor is a module variable, and it filters on `ev.step(i) !== chunk.step` so that a cursor lost to a reload reads nothing twice.
- A reader that fell behind sees the gap in `it.event.seq`, as `chunk.events` shows it today (scripting design §5.12).

**Change-log observers need engine work.** The World keeps per-component change logs with cursors (`track_changes` / `read_changes`, paradigm §7), but scripts cannot reach them today: `raw.rs` has no change-log function. See §9 (4).

**How this differs from Flecs and Bevy.** Their observers fire inside the operation or at the merge ([fl-obs-timing], [bv-obs-timing]). luna's are systems: they see a record in the same step when ordered after the sender, otherwise in the next (paradigm §8 "Latency").

### 5.5 API tables

```ts
const physics = m.use(query);            // a contract module's table; manifest `uses.apis`

m.provide("game.turret.v1", {
  /** The turret's last target (0 for none), the shots it fired, the seconds until it fires again. */
  state: chunkEntry({ turret: entity }, { target: entity, shots: u32, cooldown: f32 },
    (cx, { turret }) => { … }, { status: ["NOT_FOUND"] }),
  reload: exclusiveEntry({ turret: entity, cooldown: f32 }, { shots: u32 },
    (cx, { turret, cooldown }) => { … }, { status: ["NOT_FOUND"] }),
});
```

**What is derived from a typed entry.**
- The input and output layouts, the thread class (`chunkEntry` or `exclusiveEntry`) and the status list are literal declarations. JSDoc above an entry is its `doc`.
- So the table's description, `api/game.turret.v1.luna`, is derived and no longer written.
- Layout struct names are derived as `<table>::<Entry>In` and `<table>::<Entry>Out`, which changes today's hand-picked names. That is allowed, since there are no compatibility constraints (§10 Q4).

**The lock file stays a checked-in file.** It is the append-only history `crates/luna-abi/tests/abi_append_only.rs` checks. A tool writes it from the derived description, and the test fails when the description is not an append to the lock (§10 Q4).

### 5.6 Capabilities

```ts
/** Spawns `count` counters starting at 0; returns their entities. */   // → summary
m.capability("spawn", {                                                // → id counter_js.spawn
  effects: "mutating", args: { count: "integer" },
  examples: [{ args: { count: 2 }, note: "spawn two counters" }],
}, (cx, { count }) => { … });                                         // `count: number`, inferred
```

The id is the module's area and the name (paradigm §15.2). The summary is the JSDoc comment. The handler's argument types are inferred from `args`, so the hand-written parameter type `{ count }: { count: number }` goes away. Schema refinements such as a range (`integer({ min: 1, max: 10000 })`) would let the host validate arguments too. That is not in the sketch, since today's short form has no ranges.

### 5.7 What is derived, and what stays in the manifest

| Today, by hand | In the sketch, derived from | Where it is produced |
|---|---|---|
| full component, channel and system names | `m.component("Counter")`, `m.system("increment")` + the module name | the runtime |
| `contract.components`, `contract.channels` in the manifest | the `m.component` / `m.channel` calls | the host, from the static declarations, before the code runs |
| `provides.labels` | `.labels(…)` of the module's systems | the host, likewise |
| `provides.apis`, `uses.apis` | `m.provide(name, …)`, `m.use(table)` | the host, likewise |
| `[requires X]` for an imported contract module | the file's imports | could be derived; the version range is policy, so it stays written (§10 Q3) |
| a system's `query` and the views in its body | the builder's terms | the transform (§7.2) |
| `reads`, `writes`, `sends` | `it.get` / `cx.get`, `commands.insert/remove/spawn`, `it.send` / `cx.send` in the callback | the transform |
| `readsEvents` | `.on(Channel)` | the runtime |
| capability id, summary, the handler's parameter type | name + area, JSDoc, `args` | the transform (summary), the runtime (id), TypeScript (type) |
| `api/<table>.luna` | typed entries | the host; the lock file is written by a tool and checked in |
| `docs/<module>.luna` entries for components, channels, singletons, capabilities, API entries | JSDoc above each registration; fields from the layout | the host, from the static declarations (`check_docs` then has nothing to miss); eval examples from `@example` |

**What stays in the manifest is policy**: the name, version, `determinism`, `[requires …]` with version ranges, `grants.*` and `limits.*`. The counter's manifest goes from 14 lines to 4.

**Why the host can derive the contract.** The manifest is read before any code runs (scripting design §4.3). Contract lists are compared with what the load registered: anything unlisted fails the load, and anything missing fails `check_module` (`crates/luna-app/src/app.rs`, `testing.rs`). The §5.10 rule already makes registrations literal, so the host can read them from oxc's parse before evaluating, and the duplicate list goes away.

---

## 6. The five examples, before and after

Each rewrite is in `research/script-authoring/examples/`.
- The counter, orbit and spin rewrites desugar with the prototype. They pass today's own test files (`counter.test.ts`, `orbit.test.ts` with its bit-exact hash, `spin.test.ts`) on QuickJS-NG and V8 (§8).
- The turret and combat use `m.use`, `m.provide`, `run` and observers, which the prototype does not desugar. They are type-checked only.

### 6.1 Counter

Today: `counter.ts`, 80 lines (`examples/fps-and-replay/assets/modules/counter/counter.ts`). The registrations:

```ts
export const Counter = component("example.counter_js::Counter", { value: u32 });
export const Scaled = component("example.counter_js::Scaled", { value: u32 });
export const Gain = component("example.counter_js::Gain", { value: u32 }, { default: { value: 1 } });
export const Stepped = channel("example.counter_js::Stepped", { counter: entity, value: u32 }, { capacity: 1024 });

export function load(): void {
  const input: Entity = singleton("example.counter_js");

  system({
    name: "example.counter_js.increment",
    query: { write: [Counter] },
    sends: [Stepped],
    run(chunk: Chunk) {
      const c = chunk.write(Counter);
      for (let i = 0; i < chunk.len; i++) {
        const v = c.value(i) + 1;
        c.setValue(i, v);
        chunk.send(Stepped, { counter: chunk.entity(i), value: v });
      }
    },
  });

  system({
    name: "example.counter_js.scale",
    stage: "fixed",
    query: { read: [Counter], writeMarked: [Scaled] },
    reads: [Gain],
    run(chunk: Chunk) {
      const gain = chunk.get(input, Gain)?.value ?? 1;
      const c = chunk.read(Counter), s = chunk.write(Scaled);
      for (let i = 0; i < chunk.len; i++) {
        const v = c.value(i) * gain;
        if (v > 0xffffffff) throw new RangeError(`counter ${chunk.entity(i)} times ${gain} overflows u32`);
        if (s.value(i) !== v) s.setValue(i, v);
      }
    },
  });

  capability({
    id: "counter_js.spawn", effects: "mutating",
    summary: "Spawns `count` counters starting at 0; returns their entities.",
    args: { count: "integer" },
    examples: [{ args: { count: 2 }, note: "spawn two counters" }],
  }, (cx: CapabilityContext, { count }: { count: number }) => { … });
  // gain.set, gain.get likewise
}
```

plus `counter.luna` (14 lines, of which 7 are the contract) and `docs/counter.luna` (30 lines). The sketch, `examples/counter.ts` (52 lines, everything):

```ts
import { module, entity, u32, Status } from "luna";
import type { Entity } from "luna";

const m = module("example.counter_js");

/** A counter the increment system adds 1 to every update. */
export const Counter = m.component("Counter", { value: u32 });
/** The counter times the gain, kept by the fixed-step scale system, marked only when it changes. */
export const Scaled = m.component("Scaled", { value: u32 });
/** The factor the scale system multiplies by, on the module's singleton; 1 by default. */
export const Gain = m.component("Gain", { value: u32 }, { default: { value: 1 } });
/** Sent for every counter the increment system steps, with its new value. */
export const Stepped = m.channel("Stepped", { counter: entity, value: u32 }, { capacity: 1024 });

m.system("increment").write(Counter).each((c, it) => {
  c.value += 1;
  it.send(Stepped, { counter: it.entity, value: c.value });
});

m.system("scale").fixed().read(Counter).writeMarked(Scaled).single(Gain).each((c, s, gain, it) => {
  const v = c.value * gain.value;
  if (v > 0xffffffff) throw new RangeError(`counter ${it.entity} times ${gain.value} overflows u32`);
  if (s.value !== v) s.value = v;
});

/** Spawns `count` counters starting at 0; returns their entities. */
m.capability("spawn", {
  effects: "mutating", args: { count: "integer" },
  examples: [{ args: { count: 2 }, note: "spawn two counters" }],
}, (cx, { count }) => {
  if (!(count >= 1 && count <= 10000)) throw new Status("INVALID", "`count` must be 1 to 10000");
  const entities: Entity[] = [];
  for (let i = 0; i < count; i++) {
    entities.push(cx.commands.spawn([[Counter, { value: 0 }], [Scaled, { value: 0 }]]));
  }
  return { entities };
});

/** Sets the gain on the `example.counter_js` singleton that the scale system multiplies by. */
m.capability("gain.set", {
  effects: "mutating", args: { gain: "integer" },
  examples: [{ args: { gain: 3 }, note: "triple the scaled values" }],
}, (cx, { gain }) => {
  cx.commands.insert(m.singleton, Gain, { value: gain });
  return { gain };
});

/** Reads the gain on the `example.counter_js` singleton (1 until it is set). */
m.capability("gain.get", {
  effects: "read_only", examples: [{ args: {}, note: "read the gain" }],
}, (cx) => ({ gain: cx.world.get(m.singleton, Gain)?.value ?? 1 }));
```

with the manifest

```text
[module example.counter_js]
version = "0.1.0"
limits.fuel_per_frame = 10000000
limits.memory_mb = 16
```

and no docs file. Line for line:
- `system({ name, query, sends, run(chunk) { const c = chunk.write(Counter); for (…) { … c.value(i) … c.setValue(i, v) … } } })` becomes `m.system("increment").write(Counter).each((c, it) => { c.value += 1; … })`.
- `chunk.get(input, Gain)?.value ?? 1` becomes the `single(Gain)` term, whose default is 1.
- `chunk.entity(i)` becomes `it.entity`.
- The capability's `id`, `summary` and parameter type disappear.

### 6.2 Turret

Today (`crates/luna-script/examples/turret/turret.ts`), the system:

```ts
  system({
    name: "game.turret.aim", stage: "fixed", after: ["luna.physics.events"],
    query: { read: [Transform], write: [Turret] }, sends: [Fired],
    run(chunk: Chunk) {
      const t = chunk.read(Transform), tu = chunk.write(Turret);
      for (let i = 0; i < chunk.len; i++) {
        const cd = tu.cooldown(i);
        if (cd > 0) {
          tu.setCooldown(i, Math.max(0, cd - chunk.dt));
          continue;
        }
        const hit = physics.raycast({
          origin: [t.translation(i, 0), t.translation(i, 1), t.translation(i, 2)],
          direction: [0, 0, 1], max_distance: tu.range(i),
        });
        tu.setTarget(i, hit.entity);
        if (hit.entity) {
          chunk.send(Fired, { turret: chunk.entity(i), target: hit.entity });
          tu.setShots(i, tu.shots(i) + 1);
          tu.setCooldown(i, COOLDOWN);
        }
      }
    },
  });

  api.provide("game.turret.v1", {
    state(cx: ApiContext, { turret: e }: { turret: Entity }) { … },
    reload(cx: ApiContext, { turret: e, cooldown }: { turret: Entity; cooldown: number }) { … },
  });
```

plus `api/game.turret.v1.luna` (32 lines of layouts with offsets), its lock (32), `docs/turret.luna` (27) and `turret.luna` (14). The sketch (`examples/turret.ts`):

```ts
const m = module("game.turret");

/** A turret: looks along +Z for a body in `range`, fires at it and cools down for a second. */
export const Turret = m.component("Turret", {
  range: f32, cooldown: f32, target: entity, shots: u32,
}, { default: { range: 20 } });

/** Sent when a turret fires at the first body in range. */
export const Fired = m.channel("Fired", { turret: entity, target: entity }, { capacity: 256 });

/** Seconds between shots. */
const COOLDOWN = 1;
const physics = m.use(query);

m.system("aim").fixed().after("luna.physics.events").read(Transform).write(Turret).each((t, tu, it) => {
  if (tu.cooldown > 0) {
    tu.cooldown = Math.max(0, tu.cooldown - it.dt);
    return;
  }
  const hit = physics.raycast({
    origin: [t.translation[0], t.translation[1], t.translation[2]],
    direction: [0, 0, 1], max_distance: tu.range,
  });
  tu.target = hit.entity;
  if (hit.entity) {
    it.send(Fired, { turret: it.entity, target: hit.entity });
    tu.shots += 1;
    tu.cooldown = COOLDOWN;
  }
});

function turret(cx: ChunkEntryContext, e: Entity) {
  const t = cx.world.get(e, Turret);
  if (!t) throw new Status("NOT_FOUND", `entity ${e} is not a turret`);
  return t;
}

m.provide("game.turret.v1", {
  /** The turret's last target (0 for none), the shots it fired and the seconds until it fires again. */
  state: chunkEntry({ turret: entity }, { target: entity, shots: u32, cooldown: f32 },
    (cx, { turret: e }) => {
      const t = turret(cx, e);
      return { target: t.target, shots: t.shots, cooldown: t.cooldown };
    }, { status: ["NOT_FOUND"] }),
  /** Sets the seconds until the turret fires again, when the call returns; returns its shots. */
  reload: exclusiveEntry({ turret: entity, cooldown: f32 }, { shots: u32 },
    (cx, { turret: e, cooldown }) => {
      const t = turret(cx, e);
      cx.commands.insert(e, Turret, { ...t, cooldown });
      return { shots: t.shots };
    }, { status: ["NOT_FOUND"] }),
});
```

Line for line:
- `t.translation(i, 0)` becomes `t.translation[0]`, and `tu.setShots(i, tu.shots(i) + 1)` becomes `tu.shots += 1`.
- `continue` becomes `return`.
- `sends: [Fired]` is derived.
- The API table's layouts move from `api/game.turret.v1.luna` into the entries. The lock stays a file written by the tool.
- The manifest loses `contract.*`, `provides.apis`, `uses.apis` and `docs`, and keeps `[requires luna.scene]` and the limits.

### 6.3 Orbit

Today (`crates/luna-script/examples/orbit/orbit.ts`):

```ts
  system({
    name: "example.orbit.step",
    stage: "fixed",
    query: { write: [Body] },
    run(chunk: Chunk) {
      const b = chunk.write(Body);
      for (let i = 0; i < chunk.len; i++) {
        const r = b.radius(i);
        const a = b.angle(i) + (b.speed(i) / Math.pow(r, 1.5)) * chunk.dt;
        const x = r * Math.cos(a), y = r * Math.sin(a);
        b.setAngle(i, Math.atan2(y, x));
        b.setX(i, x);
        b.setY(i, y);
        b.setRadius(i, Math.hypot(x, y) * (1 + 0.001 * Math.sin(3 * a)));
        const e = b.energy(i) * Math.exp(-0.01 * chunk.dt);
        b.setEnergy(i, e + Math.log1p(Math.abs(Math.tanh(x))) * 0.01 + Math.cbrt(y) * 0.001);
      }
    },
  });
```

The sketch (`examples/orbit.ts`; the capability is the counter's pattern, with `cx.commands.attach(e, m.singleton)`):

```ts
m.system("step").fixed().write(Body).each((b, it) => {
  const r = b.radius;
  const a = b.angle + (b.speed / Math.pow(r, 1.5)) * it.dt;
  const x = r * Math.cos(a), y = r * Math.sin(a);
  b.angle = Math.atan2(y, x);
  b.x = x;
  b.y = y;
  b.radius = Math.hypot(x, y) * (1 + 0.001 * Math.sin(3 * a));
  const e = b.energy * Math.exp(-0.01 * it.dt);
  b.energy = e + Math.log1p(Math.abs(Math.tanh(x))) * 0.01 + Math.cbrt(y) * 0.001;
});
```

The rewrite passes `orbit.test.ts`. The FNV-1a hash of every body's bits after 240 fixed steps is `f6f07fed` on QuickJS-NG and on V8, as today. So the compiled `each` computes bit for bit what the hand-written loop computes, `platform` determinism included.

### 6.4 Guide spin

Today (`crates/luna-script/examples/guide/spin.ts`):

```ts
  system({
    name: "game.spin.rotate", stage: "fixed", labels: ["game.spin.rotate"],
    query: { read: [Spin], writeMarked: [Transform] },
    parallel: true,
    run(chunk: Chunk) {
      const s = chunk.read(Spin), t = chunk.write(Transform);
      for (let i = 0; i < chunk.len; i++) {
        const speed = s.speed(i);
        // A row whose setter does not run stays unmarked, so a spin of 0 wakes no change log.
        if (speed === 0) continue;
        const half = speed * chunk.dt * 0.5, sin = Math.sin(half), cos = Math.cos(half);
        const x = t.rotation(i, 0), y = t.rotation(i, 1), z = t.rotation(i, 2), w = t.rotation(i, 3);
        t.setRotation(i, 0, x * cos - z * sin);
        t.setRotation(i, 1, y * cos + w * sin);
        t.setRotation(i, 2, z * cos + x * sin);
        t.setRotation(i, 3, w * cos - y * sin);
      }
    },
  });
```

The sketch (`examples/spin.ts`, the whole module):

```ts
const m = module("game.spin");

/**
 * Radians per second about the entity's Y axis.
 * @example Spin an entity half a turn per second
 * import { Transform } from "luna.scene";
 * import { Spin } from "game.spin";
 * return luna.world.spawn([[Transform, {}], [Spin, { speed: Math.PI }]]);
 */
export const Spin = m.component("Spin", { speed: f32 });

m.system("rotate").fixed().labels("game.spin.rotate").parallel()
  .read(Spin).writeMarked(Transform).each((s, t, it) => {
    // A row whose fields are not set stays unmarked, so a spin of 0 wakes no change log.
    if (s.speed === 0) return;
    const half = s.speed * it.dt * 0.5, sin = Math.sin(half), cos = Math.cos(half);
    const x = t.rotation[0], y = t.rotation[1], z = t.rotation[2], w = t.rotation[3];
    t.rotation[0] = x * cos - z * sin;
    t.rotation[1] = y * cos + w * sin;
    t.rotation[2] = z * cos + x * sin;
    t.rotation[3] = w * cos - y * sin;
  });
```

The rewrite passes `spin.test.ts` in an App with `luna.scene`. `Transform` comes from a contract module, so its layout is not in the file. The rewrite still works, because `t.rotation[0]` maps to the accessor call `t.rotation(i, 0)` whatever the layout. Only the inliner skips it, as it does for today's code (scripting design §6.9 "Where it differs").

### 6.5 Gameplay combat

Today (`examples/gameplay/scripts/combat/combat.ts`), the first system:

```ts
export function load(): void {
  const damageable = symbol("combat.damageable");
  let triggers = 0, fired = 0;

  // Membership follows trigger edges, never a scan of all entities.
  system({
    name: "game.combat.track", stage: "fixed", after: ["luna.physics.events"],
    query: { read: [FixedTime] },
    reads: [Tags, DamageZone, Inside], writes: [Inside], readsEvents: [TriggerEvent],
    run(chunk: Chunk) {
      const ev = chunk.events(TriggerEvent, triggers);
      triggers = ev.next;
      // Each zone changed this step, as it will be written when the system ends.
      const changed = new Map<Entity, { count: number; missed: number; entities: Entity[] }>();
      for (let i = 0; i < ev.len; i++) {
        if (ev.step(i) !== chunk.step) continue;
        const other = ev.other(i), zone = ev.sensor(i);
        const tags = chunk.get(other, Tags);
        if (!tags || !tags.ids.slice(0, tags.count).includes(damageable)) continue;
        if (!chunk.get(zone, DamageZone)) continue;
        // A zone without an `Inside` gets one.
        const set = changed.get(zone) ?? chunk.get(zone, Inside)
          ?? { count: 0, missed: 0, entities: new Array(8).fill(0) };
        changed.set(zone, set);
        const at = set.entities.slice(0, set.count).indexOf(other);
        if (ev.kind(i) === ENTERED) {
          if (at >= 0) continue;
          if (set.count < set.entities.length) set.entities[set.count++] = other;
          else set.missed++;
        } else if (at >= 0) {
          set.entities.splice(at, 1);
          set.entities.push(0);
          set.count--;
        }
      }
      for (const [zone, set] of changed) chunk.commands.insert(zone, Inside, set);
    },
  });
  // game.combat.apply_damage likewise, on TimerFired
}
```

The sketch (`examples/combat.ts`):

```ts
const m = module("game.combat");
// Health, DamageZone, Inside, HitEvent: m.component / m.channel with the Rust names, as today.

/** `TriggerEvent.kind` of a body entering a sensor. */
const ENTERED = 0;
const damageable = m.symbol("combat.damageable");

// Membership follows trigger edges, never a scan of all entities.
m.system("track").on(TriggerEvent).fixed().after("luna.physics.events").run((events, cx) => {
  // Each zone changed this step, as it will be written when the run ends.
  const changed = new Map<Entity, ValuesOf<typeof Inside>>();
  events.each((ev) => {
    const other = ev.other, zone = ev.sensor;
    const tags = cx.get(other, Tags);
    if (!tags || !tags.ids.slice(0, tags.count).includes(damageable)) return;
    if (!cx.get(zone, DamageZone)) return;
    // A zone without an `Inside` gets one.
    const set = changed.get(zone) ?? cx.get(zone, Inside)
      ?? { count: 0, missed: 0, entities: new Array(8).fill(0) };
    changed.set(zone, set);
    const at = set.entities.slice(0, set.count).indexOf(other);
    if (ev.kind === ENTERED) {
      if (at >= 0) return;
      if (set.count < set.entities.length) set.entities[set.count++] = other;
      else set.missed++;
    } else if (at >= 0) {
      set.entities.splice(at, 1);
      set.entities.push(0);
      set.count--;
    }
  });
  for (const [zone, set] of changed) cx.commands.insert(zone, Inside, set);
});

// Damage on the zone's timer; hits are intents, the applied damage is data.
m.system("apply_damage").on(TimerFired).fixed().run((events, cx) => {
  // Each target hit this step, as it will be written when the run ends.
  const hurt = new Map<Entity, ValuesOf<typeof Health>>();
  events.each((ev) => {
    const source = ev.entity;
    const zone = cx.get(source, DamageZone), set = cx.get(source, Inside);
    if (!zone || !set) return;
    // f32 arithmetic, as the Rust module's.
    const amount = Math.fround(zone.damage * ev.count);
    for (const target of set.entities.slice(0, set.count)) {
      const h = hurt.get(target) ?? cx.get(target, Health);
      if (!h) continue;
      hurt.set(target, h);
      h.current = Math.max(0, Math.fround(h.current - amount));
      cx.send(HitEvent, { target, source, amount, health: h.current });
    }
  });
  for (const [target, h] of hurt) cx.commands.insert(target, Health, h);
});
```

Line for line, what disappears from each system:
- the `FixedTime` query, which existed only to run once per step;
- the cursor variables and the step filter, which the observer's runtime cursor replaces;
- `reads`, `writes` and `readsEvents`, which are derived from `cx.get`, `cx.commands.insert`, `cx.send` and `.on(...)`;
- the hand-written record type of `changed`, replaced by `ValuesOf<typeof Inside>`.

The manifest keeps its three `[requires]` sections and `docs` (the Rust module's docs), and loses `contract.*`. The `luna.core` requirement goes, since nothing imports `FixedTime`.

### 6.6 Line counts

| Example | Today: `.ts` + manifest + docs + API description and lock | Sketch: `.ts` + manifest |
|---|---|---|
| counter | 80 + 14 + 30 = 124 | 52 + 4 = 56 |
| turret | 67 + 14 + 27 + 32 + 32 = 172 | 58 + 7 + 32 (the lock, tool-written) = 97 |
| orbit | 55 + 7 + 19 = 81 | 39 + 3 = 42 |
| spin | 33 + 14 + 13 = 60 | 26 + 8 = 34 |
| combat | 101 + 18 = 119 (its docs are the Rust module's) | 76 + 8 = 84 |
| **total** | **556** | **313**, of which 281 are written by hand |

The sketch's manifests keep their policy lines and the comments that explain them: name, version, determinism, `[requires]`, grants, limits, and combat's pointer to the Rust module's docs. The spin keeps its eval example as a JSDoc `@example`, which is counted in its `.ts`.

---

## 7. Static analysis and the compile step

### 7.1 What the analyser reads

The §5.10 rule ("declarations are literals") carries over, with a narrower anchor.

**What the analyser reads.**
- The registry is the `const` initialised by `module("…")` from `luna`.
- A registration is a top-level statement whose callee chain starts at the registry: `m.component(…)`, or `m.system("…")…each(…)`.
- Names are string literals. Terms are identifiers of top-level handle `const`s, either made by `m.component` / `m.channel` in the file or imported from a contract module. Builder methods are literal calls.
- The terminal callback (`each`, `run`, `chunks`, an observer's) is written in place, as an arrow or function expression.

**What follows from this.** A tool reading oxc's parse can list:
- the module's components with their layouts, its channels, systems and observers with their terms, stages, labels and derived access;
- the API tables it uses and provides, with their entry layouts;
- its capabilities with their argument schemas;
- every JSDoc comment attached to a registration.

That is the input for the contract, the docs and the API description (§5.7). Since every registration is a statement of its own, a JSDoc comment attaches to it the way TypeScript attaches it to a declaration.

### 7.2 How `each` becomes a column loop

The transform rewrites the registration into today's call and leaves the rest to S13's inliner. For `m.system("integrate").write(P).read(V).each((p, v) => { p.x += v.x * DT; … })` the prototype emits

```ts
$system({ name: "t.gate.integrate", query: { read: [V], write: [P] }, run($chunk) {
const p = $chunk.write(P), v = $chunk.read(V);
for (let $i = 0; $i < $chunk.len; $i++) {
  p.setX($i, p.x($i) + (v.x($i) * DT));
  …
} } });
```

**What the transform maps.**

| In the `each` body | Becomes |
|---|---|
| a row parameter | a view declared from its term |
| `p.x` (read) | `p.x($i)` |
| `p.x = e` (statement) | `p.setX($i, e)` |
| `p.x op= e` | `p.setX($i, p.x($i) op (e))` |
| `p.x++` | `p.setX($i, p.x($i) + 1)` |
| `t.rotation[k]` | `t.rotation($i, k)` |
| `t.rotation[k] = e` | `t.setRotation($i, k, e)` |
| `it.entity` | `$chunk.entity($i)` |
| `it.dt`, `it.get`, `it.send`, … | `$chunk.dt`, `$chunk.get`, `$chunk.send`, … |
| `return;` in the callback itself | `continue $row;` (the loop is labelled only when needed) |
| a `single` term | `const gain = $chunk.get($single0, Gain) ?? $default0;`, declared once per chunk call, with the singleton and the default record made once at load |

luna's transform then inlines the views exactly as it inlines hand-written ones. The final code of the `each` version is the same as the hand-written version's apart from names (`bench dump`, §8.1):

```js
run($chunk) {
  const p = $chunk.write(P), v = $chunk.read(V);
  const __luna_col1 = p.__luna_column(6, true), __luna_col2 = v.__luna_column(6, false);
  for (let $i = 0; $i < $chunk.len; $i++) {
    const __luna_at3 = $i * 3, __luna_at4 = $i * 3 + 1, __luna_at5 = $i * 3 + 2;
    __luna_col1[__luna_at3] = __luna_col1[__luna_at3] + __luna_col2[__luna_at3] * DT;
    …
```

**Doing it in two steps keeps the semantics.** Every rewrite is a call of the accessor the hand-written loop would call: the same conversions, the same denials and marks, and the same `TypeError` from a view used after its call. The inliner's guarantees then apply unchanged.

**Two layers for the editor and the runtime.**
- In the editor, the rows are typed objects whose fields read and write like properties.
- At run time they do not exist. There is no object per row, no closure call per row and no write-back.

### 7.3 What must be a compile error

The prototype reports these with their line and column; `tests/desugar.rs` checks ten of them. Rows marked † are part of the design but not of the prototype. The TypeScript types catch the first four in the editor too (`examples/errors.ts`):

| Code | Error | Why |
|---|---|---|
| `v.x = 1` where `v` is a `read` term | "`v` is a read term: write it with .write() or .writeMarked()" | Today the setter denies at run time (`DENIED`); the term says it statically. |
| `p.z` where `P` has no `z` | "`t.x::P` has no field `z`" | The layout is a literal (contract handles: from the contract module's descriptor, §9). |
| † `p.y = "up"`, `count.toUpperCase()` | type errors in the editor | Field and argument types come from the layout and `args`; the engine does not type-check (scripting design §5.1). |
| more parameters than terms + `it` | "each() gets one parameter per term (n) and then the row's `it`" | Parameters are positional. |
| `keep(p)`, `const q = p`, `return p` | "`p` is a row, not a value: read or set its fields" | A row is a loop index, not an object. |
| `const y = (p.x = 1)`, `f(p.x++)` | "set a row's field as a statement of its own" | A setter call has no value. |
| `t.rotation` without an index; `p.x[0]` on a scalar | "`rotation` is an array: index it" / "`x` is not an array" | Array fields are read per element. |
| `p.x ||= 1`, `p.x ??= 1` | "a field takes `=` or an arithmetic assignment" | A logical assignment sets only conditionally, and its value is used. |
| `t.rotation[f()] += 1` | "a compound assignment indexes with a name or a number" | The index would run twice. |
| `return 1` in the callback | "an each callback returns nothing" | A row has no result. |
| `async` or generator callback | "an each callback runs within the chunk: no async or generator" | Columns are valid only within the call (scripting design §5.9). |
| `.each(step)`, a callback not written in place | "each() takes a function written in place" | Its body must be visible to the transform. |
| `it.later` | "a row's `it` has no `later`" | `it` exists only in its rewritten form. |
| a chain without `.each`/`.run`/`.chunks`, or a method after it | "a system ends with .each(…) or .chunks(…)" | Registration is the terminal call. |
| a name that is not a literal, a term that is not a handle | "…takes a literal name", "a term is a handle's name" | §5.10. |
| † a registration that is not a top-level statement; a handle from a contract module with an unknown field | "registrations are top-level statements"; "`luna-scene::Transform` has no field `rot`" | The prototype leaves the first to fail at run time and does not check the second (§7.4). |

**What stays checked at run time, as today.**
- An undeclared access by a helper function: `DENIED` faults the module.
- Out-of-range values that typed arrays convert.
- Exceptions thrown by the body.
- Closures created in the callback that use a row after the call: views are detached, so they throw, as a kept view does today.

### 7.4 Where it runs

The desugaring belongs in `luna_script::transform`, before oxc's TypeScript transformer. It must run there, because the transform needs the source positions and the JSDoc comments. It runs on `.ts` and `.js` files alike. A file that does not call `module()` is unchanged, as the inliner leaves files alone.

**Mapping positions back.** Error positions map back through the same source map S2 added (scripting design §5.11). The prototype only emits text for luna's transform to parse again; in the engine, the rewrite would edit oxc's AST as `inline.rs` does, and the source map would follow.

**Contract handles.** For handles imported from contract modules (`Transform`), the transform needs their descriptors, to check field names and to inline. The host has them when it generates the contract module (scripting design §5.6). S13 left inlining them for later ("the contract module's descriptors could be handed to the transform if a gameplay system needs it", §6.9). The sketch needs it.

**Cost.** The prototype desugars the eight-system frame module in 0.049 ms, beside 0.089 ms for luna's transform of the result (§8.3). It parses the file a second time; as an AST pass inside the transform it would not.

---

## 8. The prototype and its measurements

### 8.1 What was built

`research/script-authoring/` is a standalone Cargo workspace. It depends on `luna-script`, `luna-app` and `luna-ecs` by path, unchanged, and on oxc 0.158 as `luna-script` does.

**The desugaring** is `src/lib.rs`, `script_authoring::desugar(source) -> Result<String, Vec<Error>>`. It parses and resolves the file with oxc, then rewrites the registry, components, channels, systems with `each` or `chunks`, `single` terms, `m.singleton` and capabilities into today's calls, recording text edits by span.

**The tests** are `tests/desugar.rs`:
- the desugared text;
- every compile error of §7.3 that the prototype implements, with its position;
- the counter, orbit and spin rewrites passing today's test files through `luna_script::testing::run_script_tests` on every built backend.

**The benchmark** is `src/bin/bench.rs` with the modules in `bench/`. It compares three variants of the same systems:
- **`hand`**, today's chunk callbacks: the engine's gate systems in `crates/luna-script/tests/gate.rs`, made serial;
- **`each`**, the sketch, desugared;
- **`closure`**, per-entity callbacks run at run time with no compile step. `bench/rows.ts` makes one object per term with a getter and a setter per field over today's views, and calls the callback once per row with a fixed arity. This is what a runtime-only `each` costs.

**The workloads.**
- **integrate**: `P += V * dt` over 3 × f32, one archetype. It is the engine's 100k-row gate system.
- **frame**: the large-scale study's frame of eight systems (research `scripting.md` §10). Its systems are steer (a `get` per tenth entity), flock, move, bounds, cull, regen, cooldown and count. The flock reads its anchors once per chunk before its loop, which `each` cannot express, so it is the same `chunks` callback in all three variants.
- Both workloads run at 10k and 1M entities.

**Scripts.**
- `scripts/bench.sh` builds with `--features v8` and runs pinned.
- `scripts/typecheck.sh` runs `tsc` 5.9 strict over `examples/`.
- `cargo run --release --bin bench -- dump` prints what luna's transform makes of each integrate variant.

### 8.2 Method

Each cell is the median of 3 runs. Each run uses a fresh App with the script host and the variant's module, and builds the World as the engine's gates do.

**Frames per run.**

| Backend and scale | Warm-up frames | Timed frames |
|---|---|---|
| V8, 10k | 50 | 200 |
| V8, 1M | 5 | 20 |
| QuickJS-NG, 10k | 2 | 20 |
| QuickJS-NG, 1M | 1 | 3 |

A run's value is its median timed frame.

**The check.** After each run, an FNV-1a hash of every component's bytes over every entity must be the same for all 9 runs of a workload, backend and size, that is all three variants. It was, in every cell. The frame is serial: no system is `parallel`, so replicas play no part.

### 8.3 Results

ms per frame, median of 3 runs (range), and the ratio to `hand` of the same table. `hand`, `each` and `closure` ran together. `columns` ran later, with its own `hand` baseline (whose medians were within 2% of the first).

| Workload | Backend | Entities | `hand` | `each` | `closure` | `columns` |
|---|---|---|---|---|---|---|
| integrate | QuickJS-NG | 10k | 1.685 (1.680–1.691) | 1.680 (1.667–1.761), **1.00×** | 5.074 (4.988–5.088), 3.01× | 4.233 (4.178–4.437), 2.49× |
| integrate | QuickJS-NG | 1M | 166.5 (166.1–166.6) | 169.5 (169.1–170.7), **1.02×** | 506.7 (504.7–510.4), 3.04× | 421.4 (419.6–421.7), 2.52× |
| integrate | V8 | 10k | 0.016 (0.016–0.016) | 0.016 (0.016–0.016), **1.00×** | 0.237 (0.237–0.239), 14.7× | 0.230 (0.229–0.231), 14.3× |
| integrate | V8 | 1M | 1.522 (1.522–1.575) | 1.476 (1.456–1.481), **0.97×** | 23.87 (23.72–24.08), 15.7× | 23.71 (22.79–23.77), 16.0× |
| frame (8 systems) | QuickJS-NG | 10k | 22.62 (22.50–22.63) | 22.75 (22.62–22.82), **1.01×** | 30.59 (30.49–30.77), 1.35× | 28.63 (28.58–28.75), 1.26× |
| frame (8 systems) | QuickJS-NG | 1M | 2271 (2266–2274) | 2272 (2270–2277), **1.00×** | 3073 (3065–3077), 1.35× | 2877 (2868–2895), 1.26× |
| frame (8 systems) | V8 | 10k | 0.339 (0.337–0.352) | 0.345 (0.340–0.349), **1.02×** | 3.058 (3.057–3.124), 9.0× | 2.888 (2.876–2.954), 8.4× |
| frame (8 systems) | V8 | 1M | 46.08 (44.77–46.85) | 47.34 (47.13–48.51), **1.03×** | 317.3 (314.5–320.3), 6.9× | 296.8 (294.5–298.6), 6.4× |

**An earlier run of `closure`** called the callback with a spread, `fn(...rows, it)`. Against `hand` it measured:

| Workload | V8 | QuickJS-NG |
|---|---|---|
| integrate | 25.4× at 10k, 27.5× at 1M | 3.8× at both sizes |
| frame | 11.7× at 10k, 9.1× at 1M | 1.7× at both sizes |

The fixed arity above is the better of the two.

**Every run of every cell ended with the same World bytes as the other variants'.**

**Transform cost.** `bench dump` times the desugaring of `bench/frame.each.ts` (eight systems) at 0.049 ms. luna's own transform of its output takes 0.089 ms. Both are medians of 200, in release.

### 8.4 Reading

- **Compiled `each` costs nothing.** It is within 0.97–1.03× of the hand-written loops in all eight cells, inside the run-to-run spread. This is expected: after the inliner, the code of the two variants is the same apart from names (`bench dump`, §7.2). The measurement confirms that nothing else the desugaring adds changes what the engines do: the `$` names, the parentheses around a compound assignment's right side, the loop label, top-level registration.
- **Per-entity callbacks run at run time cost what the prior art says.**
  - On V8 they cost 6–16×. V8 runs the hand loop at about 2× Rust (research `scripting.md` §10), but it does not inline a per-row call into accessor-property rows down to the same loads and stores. Indexing the columns directly (`columns`) barely helps, so the cost is in the call and the accessors, not in the views.
  - On QuickJS-NG they cost 2.5–3× on integrate. The interpreter already pays per operation, so the relative cost is lower.
  - The frame's ratios are lower than integrate's because a third of its time is the flock's chunk callback, which is the same code in every variant.
  - This matches Javelin's "5x iteration performance hit" for its function form ([jv-systems]), and Koota's advice against a callback per entity ([ko-perf]).
- **So the transform is required.** Making `each` the API's easiest form is only safe if it compiles to the loop. Without the compile step, the form the guide teaches first would be the slow one, and authors would be pushed back to `chunks` for speed. With it, S13's numbers stand: V8 at 1.5–2.5× Rust at 1M entities.

---

## 9. What the engine needs

These are the slices the sketch implies, in dependency order. None needs a change to luna-ecs's queries.

1. **The registry in the runtime.** This is `module(name)` with its methods over today's registration functions: the name scoping, `m.singleton`, `single` terms with defaults, and capability ids from the area. Registration at top level is already allowed, since the entry file is evaluated during the load. Today's `system()`, `component()`, `channel()`, `capability()`, `api.*` exports and the `load()` requirement go away, with no compatibility layer.
2. **`run` once per system run.** The host feeds a system's chunk calls into the engine (scripting design §6.7). A `run` callback that iterates itself needs a pull instead: a raw `next_chunk()` that binds the next chunk call's columns to the views and returns its row count, with the host's batching of small chunks unchanged. `q.each` compiles like `each` inside it. A system without a query runs once per stage run. Today the host would match every entity for an empty query, so the host needs a "no query" case; combat works around it with a `FixedTime` term.
3. **Channel observers.** These are runtime cursors per observer, kept in the module cache, with the first run reading the current step (§5.4). `.on(ch)` sets `reads_events`, and `events.each` compiles like `each` over the events view `chunk.events` returns today.
4. **Change-log observers.** Scripts cannot read change logs today. This needs a raw `read_changes(component, cursor)` over `World::read_change_kinds`, a `SystemDesc` entry declaring the logs a system reads (the debug guard checks it), and `added` / `changed` / `removed` filters on the kinds.
5. **The transform step.** The desugaring of §7.2 moves into `luna_script::transform` as an AST pass before `inline.rs`, with source-map positions, the compile errors of §7.3, JSDoc extraction, and the derived access lists. Contract modules' descriptors are handed to it, so contract handles are checked and inlined.
6. **Derived manifest and docs.**
   - The host reads the static declarations from the parse before evaluating, and fills the manifest's contract, `provides.labels`, `provides.apis` and `uses.apis`.
   - It builds the docs entries from JSDoc and layouts.
   - It derives API table descriptions from typed entries. The lock files are written by a tool and checked append-only as today.
   - `script.describe` and `luna-script-types` read the same declarations, so the generated `.d.ts` carries the JSDoc.
7. **The guide and examples.** The five examples, `docs/guides/scripting.md` and the module-authoring and gameplay guides move to the new API. Every guide block stays an excerpt of an example, as `every_code_block_of_the_scripting_guide_is_an_excerpt_of_the_examples` requires.

---

## 10. Questions for the human

1. **How a file names its module.**
   - `module("example.counter_js")` repeats the manifest's name, and the host checks that the two match. A bare `module()` would return the registry of whichever module is loading.
   - *Recommendation:* the name. A file read alone then says which module it registers into. The check catches a file copied between modules. The name is also where component names start.
2. **Access derived from the callback, or always declared.**
   - Deriving `reads`, `writes` and `sends` from `get`, `commands.*` and `send` in the callback removes most declaration lines (§5.7). The declaration is still static and still shown by `schedule.list`. A helper function's accesses must still be declared with `.reads(…)`.
   - Declaring everything keeps one rule.
   - *Recommendation:* derive, with the explicit methods for helpers. A missed one is `DENIED` at its first run, as today.
3. **Where derived data lives.**
   - The host could derive the contract lists, docs and API descriptions at load from the static declarations, with no files.
   - Or a tool could write them into the manifest, `docs/` and `api/`, checked in, with a test failing when they are stale.
   - *Recommendation:* derive at load. Keep checked-in files only where history matters: the API lock files, and `[requires]` version ranges, which are policy. Agents and `script.describe` read the same derived data.
4. **API layout names.** Deriving descriptions renames today's hand-picked layout structs (`game.turret.v1::TurretRef`) to derived ones (`game.turret.v1::StateIn`).
   - *Recommendation:* derived names, plus an optional `name` on an entry for a table that wants a specific one. There is nothing to stay compatible with.
5. **What `single(C)` gives when the singleton lacks `C`.**
   - The component's default values. This is settings semantics (paradigm §3.4), and the counter's gain is 1 until set.
   - Or skip the run, as Bevy's `Single` and a Flecs singleton term that does not match do.
   - *Recommendation:* defaults. Settings are the common use, and `cx.get` covers the "is it there" case.
6. **Which forms ship first.**
   - `each`, `chunks`, capabilities and channel observers need no host change beyond the transform and the runtime.
   - `run` with a query needs pull iteration in the host (§9 (2)), and change-log observers need a new raw function and declaration (§9 (4)).
   - *Recommendation:* ship 1, 3, 5 and 6 of §9 together with `run` for systems without a query; then `run` over a query; then change-log observers, when a module needs them. Combat needs only the first step.

---

## 11. Sources

Versions: Flecs master `6879066` (v4.2.0, 2026-11-05); Bevy v0.20.1; Unity Entities 1.4 manual (1.4.8); Unreal Engine 5.5/5.6 API reference and 5.9 guides; EnTT v4.0.0; Godot 4.7.2-stable, godot-cpp 10.0.0-stable, gdext v0.5.5; Jecs v0.11.0; Matter v0.8.5; bitECS 0.4.0 (`1585cdb4ae9a`); Becsy 0.16.1 (`c92f00be4666`); Koota 0.6.6 (`cb1d015e3bbd`); Miniplex 2.0.0 (`7d1ff8fd499a`); Thyseus 0.18.0 (`d4911c77f8fb`); TypeScript 5.9.3.

[fl-v42]: https://github.com/SanderMertens/flecs/releases/tag/v4.2.0
[fl-modules]: https://github.com/SanderMertens/flecs/blob/master/docs/Manual.md#L289-L317
[fl-modules-c]: https://github.com/SanderMertens/flecs/blob/master/docs/Manual.md#L214-L287
[fl-module-impl]: https://github.com/SanderMertens/flecs/blob/master/include/flecs/addons/cpp/mixins/module/impl.hpp#L19-L146
[fl-simple-module]: https://github.com/SanderMertens/flecs/blob/master/examples/cpp/modules/simple_module/src/simple_module.cpp
[fl-module-h]: https://github.com/SanderMertens/flecs/blob/master/include/flecs/addons/module.h#L104-L125
[fl-module-c]: https://github.com/SanderMertens/flecs/blob/master/src/addons/module.c#L42-L188
[fl-design-import]: https://github.com/SanderMertens/flecs/blob/master/docs/DesignWithFlecs.md#L178
[fl-design-order]: https://github.com/SanderMertens/flecs/blob/master/docs/DesignWithFlecs.md#L180-L185
[fl-sys-disable]: https://github.com/SanderMertens/flecs/blob/master/docs/Systems.md#L1335
[fl-sys-basic]: https://github.com/SanderMertens/flecs/blob/master/docs/Systems.md#L10-L52
[fl-sys-run]: https://github.com/SanderMertens/flecs/blob/master/docs/Systems.md#L262-L299
[fl-q-sig]: https://github.com/SanderMertens/flecs/blob/master/docs/Queries.md#L1638-L1653
[fl-q-inout]: https://github.com/SanderMertens/flecs/blob/master/docs/Queries.md#L1597-L1601
[fl-q-each]: https://github.com/SanderMertens/flecs/blob/master/docs/Queries.md#L441-L503
[fl-delegate]: https://github.com/SanderMertens/flecs/blob/master/include/flecs/addons/cpp/delegate.hpp#L231-L248
[fl-migration]: https://github.com/SanderMertens/flecs/blob/master/docs/MigrationGuide.md#L184-L210
[fl-sys-impl-infer]: https://github.com/SanderMertens/flecs/blob/master/include/flecs/addons/cpp/mixins/system/impl.hpp#L198-L247
[fl-rust]: https://github.com/Indra-db/Flecs-Rust/blob/main/flecs_ecs/src/core/utility/traits/system_api.rs#L400-L460
[fl-sys-phases]: https://github.com/SanderMertens/flecs/blob/master/docs/Systems.md#L916-L998
[fl-sys-pipeline]: https://github.com/SanderMertens/flecs/blob/master/docs/Systems.md#L1077-L1123
[fl-sys-order]: https://github.com/SanderMertens/flecs/blob/master/docs/Systems.md#L837
[fl-sys-timers]: https://github.com/SanderMertens/flecs/blob/master/docs/Systems.md#L1732-L2145
[fl-sys-mt]: https://github.com/SanderMertens/flecs/blob/master/docs/Systems.md#L1590-L1684
[fl-sys-immediate]: https://github.com/SanderMertens/flecs/blob/master/docs/Systems.md#L1500-L1588
[fl-manual-stage]: https://github.com/SanderMertens/flecs/blob/master/docs/Manual.md#L319-L333
[fl-sys-sync]: https://github.com/SanderMertens/flecs/blob/master/docs/Systems.md#L1337-L1485
[fl-q-access]: https://github.com/SanderMertens/flecs/blob/master/docs/Queries.md#L1583-L1680
[fl-q-ops]: https://github.com/SanderMertens/flecs/blob/master/docs/Queries.md#L1822-L1830
[fl-q-src]: https://github.com/SanderMertens/flecs/blob/master/docs/Queries.md#L2839-L3123
[fl-q-up]: https://github.com/SanderMertens/flecs/blob/master/docs/Queries.md#L3221-L3365
[fl-q-vars]: https://github.com/SanderMertens/flecs/blob/master/docs/Queries.md#L3757-L3830
[fl-q-changes]: https://github.com/SanderMertens/flecs/blob/master/docs/Queries.md#L4170-L4296
[fl-q-cache]: https://github.com/SanderMertens/flecs/blob/master/docs/Queries.md#L93-L134
[fl-singleton]: https://github.com/SanderMertens/flecs/blob/master/docs/ComponentTraits.md#L1993-L2164
[fl-obs]: https://github.com/SanderMertens/flecs/blob/master/docs/ObserversManual.md#L37-L47
[fl-obs-custom]: https://github.com/SanderMertens/flecs/blob/master/docs/ObserversManual.md#L2199-L2274
[fl-obs-monitor]: https://github.com/SanderMertens/flecs/blob/master/docs/ObserversManual.md#L1478-L1556
[fl-obs-yield]: https://github.com/SanderMertens/flecs/blob/master/docs/ObserversManual.md#L1673-L1719
[fl-obs-timing]: https://github.com/SanderMertens/flecs/blob/master/docs/ObserversManual.md#L2597-L2638
[fl-obs-order]: https://github.com/SanderMertens/flecs/blob/master/docs/ObserversManual.md#L2698-L2726
[fl-obs-hooks]: https://github.com/SanderMertens/flecs/blob/master/docs/ObserversManual.md#L128-L146
[fl-hooks]: https://github.com/SanderMertens/flecs/blob/master/docs/EntitiesComponents.md#L1228-L1460
[fl-script]: https://github.com/SanderMertens/flecs/blob/master/docs/FlecsScript.md#L1-L30
[fl-script-fn]: https://github.com/SanderMertens/flecs/blob/master/docs/FlecsScript.md#L902-L1004
[fl-bindings]: https://github.com/SanderMertens/flecs/blob/master/README.md#L177-L192
[fl-polyglot]: https://github.com/flecs-hub/flecs-polyglot
[bv-app]: https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_app/src/app.rs#L58-L63
[bv-subapp]: https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_app/src/sub_app.rs#L21-L66
[bv-extract]: https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_extract/src/extract_plugin.rs#L16-L127
[bv-plugin]: https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_app/src/plugin.rs#L16-L90
[bv-add-systems]: https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_app/src/app.rs#L304-L328
[bv-sys]: https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_ecs/src/system/mod.rs#L11-L111
[bv-sys-order]: https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_ecs/src/system/mod.rs#L37-L80
[bv-fnsys]: https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_ecs/src/system/function_system.rs#L919-L995
[bv-param]: https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_ecs/src/system/system_param.rs#L219-L290
[bv-world-param]: https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_ecs/src/system/system_param.rs#L822-L838
[bv-single]: https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_ecs/src/system/query.rs#L2953-L3037
[bv-par]: https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_ecs/src/system/query.rs#L1305-L1336
[bv-observer]: https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_app/src/app.rs#L1424-L1462
[bv-lifecycle-add]: https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_ecs/src/lifecycle.rs#L344-L352
[bv-obs-timing]: https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_ecs/src/observer/distributed_storage.rs#L144-L192
[bv-hooks]: https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_ecs/src/lifecycle.rs#L84-L250
[un-worlds]: https://docs.unity3d.com/Packages/com.unity.entities@1.4/manual/concepts-worlds.html#initialization
[un-isystem]: https://docs.unity3d.com/Packages/com.unity.entities@1.4/manual/systems-isystem.html#implement-abstract-methods
[un-order]: https://docs.unity3d.com/Packages/com.unity.entities@1.4/manual/systems-update-order.html#system-ordering-attributes
[un-query]: https://docs.unity3d.com/Packages/com.unity.entities@1.4/manual/systems-systemapi-query.html#query-data
[un-query-impl]: https://docs.unity3d.com/Packages/com.unity.entities@1.4/manual/systems-systemapi-query.html#systemapiquery-implementation
[un-query-reuse]: https://docs.unity3d.com/Packages/com.unity.entities@1.4/manual/systems-systemapi-query.html#reusing-systemapiquery
[un-systemapi]: https://docs.unity3d.com/Packages/com.unity.entities@1.4/manual/systems-systemapi.html#systemapi-overview
[un-ijobentity]: https://docs.unity3d.com/Packages/com.unity.entities@1.4/manual/iterating-data-ijobentity.html#create-an-ijobentity-job
[un-ijobchunk]: https://docs.unity3d.com/Packages/com.unity.entities@1.4/manual/iterating-data-ijobchunk-implement.html#write-the-execute-method
[un-errors]: https://docs.unity3d.com/Packages/com.unity.entities@1.4/manual/common-errors.html#errors-related-to-system-type-definitions
[un-change]: https://docs.unity3d.com/Packages/com.unity.entities@1.4/manual/systems-entityquery-filters.html#use-a-change-filter
[un-foreach]: https://docs.unity3d.com/Packages/com.unity.entities@1.4/manual/iterating-data-entities-foreach.html
[ue-configure]: https://dev.epicgames.com/documentation/en-us/unreal-engine/API/Runtime/MassEntity/UMassProcessor/ConfigureQueries?application_version=5.6
[ue-processor]: https://dev.epicgames.com/documentation/en-us/unreal-engine/API/Runtime/MassEntity/UMassProcessor?application_version=5.5
[ue-order]: https://dev.epicgames.com/documentation/en-us/unreal-engine/API/Runtime/MassEntity/FMassProcessorExecutionOrder?application_version=5.6
[ue-req]: https://dev.epicgames.com/documentation/en-us/unreal-engine/API/Runtime/MassEntity/FMassFragmentRequirements?application_version=5.6
[ue-query]: https://dev.epicgames.com/documentation/en-us/unreal-engine/API/Runtime/MassEntity/FMassEntityQuery?application_version=5.6
[ue-ctx]: https://dev.epicgames.com/documentation/en-us/unreal-engine/API/Runtime/MassEntity/FMassExecutionContext?application_version=5.6
[ue-observer]: https://dev.epicgames.com/documentation/en-us/unreal-engine/API/Runtime/MassEntity/UMassObserverProcessor?application_version=5.5
[ue-settings]: https://dev.epicgames.com/documentation/en-us/unreal-engine/API/Runtime/MassEntity/UMassEntitySettings?application_version=5.5
[ue-overview]: https://dev.epicgames.com/documentation/en-us/unreal-engine/overview-of-mass-entity-in-unreal-engine
[ue-simple]: https://dev.epicgames.com/documentation/en-us/unreal-engine/simplified-mass-processor
[en-no-systems]: https://github.com/skypjack/entt/blob/v4.0.0/docs/md/entity.md#L77-L106
[en-view]: https://github.com/skypjack/entt/blob/v4.0.0/docs/md/entity.md#L1729-L1772
[en-signals]: https://github.com/skypjack/entt/blob/v4.0.0/docs/md/entity.md#L339-L411
[en-ctx]: https://github.com/skypjack/entt/blob/v4.0.0/docs/md/entity.md#L1003-L1052
[en-organizer]: https://github.com/skypjack/entt/blob/v4.0.0/docs/md/entity.md#L881-L1001
[gd-iface]: https://github.com/godotengine/godot/blob/4.7.2-stable/core/extension/gdextension_interface.json#L3375-L3510
[gd-cpp-entry]: https://github.com/godotengine/godot-cpp/blob/10.0.0-stable/test/src/register_types.cpp#L18-L54
[gd-classdb]: https://github.com/godotengine/godot-cpp/blob/10.0.0-stable/include/godot_cpp/core/class_db.hpp#L386-L390
[gd-classdb-token]: https://github.com/godotengine/godot-cpp/blob/10.0.0-stable/include/godot_cpp/core/class_db.hpp#L295
[gd-bind]: https://github.com/godotengine/godot-cpp/blob/10.0.0-stable/test/src/my_test.cpp#L79-L85
[gd-rust-init]: https://github.com/godot-rust/gdext/blob/v0.5.5/godot-core/src/init/mod.rs#L440-L582
[gd-rust-macros]: https://github.com/godot-rust/gdext/blob/v0.5.5/godot-macros/src/lib.rs#L97-L160
[jc-query]: https://github.com/Ukendio/jecs/blob/v0.11.0/how_to/020_queries.luau#L20-L28
[jc-ops]: https://github.com/Ukendio/jecs/blob/v0.11.0/how_to/021_query_operators.luau#L1-L36
[jc-cache]: https://github.com/Ukendio/jecs/blob/v0.11.0/how_to/022_query_caching.luau#L53-L80
[jc-hooks]: https://github.com/Ukendio/jecs/blob/v0.11.0/how_to/110_hooks.luau#L1-L29
[jc-signals]: https://github.com/Ukendio/jecs/blob/v0.11.0/how_to/111_signals.luau#L1-L60
[mt-start]: https://github.com/matter-ecs/matter/blob/v0.8.5/docs/GettingStarted.md#L20-L91
[mt-loop]: https://github.com/matter-ecs/matter/blob/v0.8.5/lib/Loop.luau#L66-L124
[mt-changed]: https://github.com/matter-ecs/matter/blob/v0.8.5/lib/World.luau#L870-L924
[mt-hooks]: https://github.com/matter-ecs/matter/blob/v0.8.5/lib/topoRuntime.luau#L55-L150
[bx-components]: https://github.com/NateTheGreatt/bitECS/blob/1585cdb4ae9a/docs/MIGRATION_GUIDE_0.4.0.md#L34-L63
[bx-query]: https://github.com/NateTheGreatt/bitECS/blob/1585cdb4ae9a/src/core/Query.ts#L102-L107
[bx-intro]: https://github.com/NateTheGreatt/bitECS/blob/1585cdb4ae9a/docs/Intro.md#L1-L11
[bx-readme]: https://github.com/NateTheGreatt/bitECS/blob/1585cdb4ae9a/README.md#L101-L108
[bc-components]: https://github.com/LastOliveGames/becsy/blob/c92f00be4666/docs/guide/architecture/components.md#L20-L44
[bc-queries]: https://github.com/LastOliveGames/becsy/blob/c92f00be4666/docs/guide/architecture/queries.md#L101-L183
[bc-systems]: https://github.com/LastOliveGames/becsy/blob/c92f00be4666/docs/guide/architecture/systems.md#L111-L222
[bc-rollup]: https://github.com/LastOliveGames/becsy/blob/c92f00be4666/rollup.config.mjs#L5-L58
[ko-traits]: https://github.com/pmndrs/koota/blob/cb1d015e3bbd/README.md#L819-L898
[ko-query]: https://github.com/pmndrs/koota/blob/cb1d015e3bbd/README.md#L426-L526
[ko-app]: https://github.com/pmndrs/koota/blob/cb1d015e3bbd/docs/guides/building-an-app.md#L22-L33
[ko-types]: https://github.com/pmndrs/koota/blob/cb1d015e3bbd/packages/core/src/query/types.ts#L22-L71
[ko-update]: https://github.com/pmndrs/koota/blob/cb1d015e3bbd/packages/core/src/query/query-result.ts#L50-L172
[ko-accessors]: https://github.com/pmndrs/koota/blob/cb1d015e3bbd/packages/core/src/storage/accessors.ts#L44-L89
[ko-perf]: https://github.com/pmndrs/koota/blob/cb1d015e3bbd/docs/advanced/performance.md#L12-L61
[mp-entities]: https://github.com/hmans/miniplex/blob/7d1ff8fd499a/packages/core/README.md#L130-L191
[mp-query]: https://github.com/hmans/miniplex/blob/7d1ff8fd499a/packages/core/README.md#L223-L238
[mp-systems]: https://github.com/hmans/miniplex/blob/7d1ff8fd499a/packages/core/README.md#L136-L140
[th-table]: https://github.com/JaimeGensler/thyseus/blob/d4911c77f8fb/packages/thyseus/src/components/Table.ts#L11-L25
[th-filters]: https://github.com/JaimeGensler/thyseus/blob/d4911c77f8fb/packages/thyseus/src/queries/filters.ts#L9-L95
[th-world]: https://github.com/JaimeGensler/thyseus/blob/d4911c77f8fb/packages/thyseus/src/world/World.ts#L74-L117
[th-transform]: https://github.com/JaimeGensler/thyseus/blob/d4911c77f8fb/packages/typescript-transformer/src/__tests__/systems/handles_query_filters/out/index.ts
[th-iterators]: https://github.com/JaimeGensler/thyseus/blob/d4911c77f8fb/packages/typescript-transformer/src/getTransformer.ts#L7-L10
[th-changelog]: https://github.com/JaimeGensler/thyseus/blob/d4911c77f8fb/packages/thyseus/CHANGELOG.md#L69-L85
[ecsy]: https://github.com/ecsyjs/ecsy/blob/c62506f1883b/README.md#L88-L150
[jv-systems]: https://github.com/3mcd/javelin/blob/2b64cfa78e01/docs-src/content/ecs/systems.md#L83-L101
[ecs-bench]: https://github.com/noctjs/ecs-benchmark/blob/7b53a3660611/README.md#L5-L97

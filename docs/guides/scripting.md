# Scripting guide

Write a script module in JavaScript, or use your own tool to build JavaScript from TypeScript (§17). Script modules use the same lifecycle, data contracts and API tables as Rust modules. [Module authoring](module-authoring.md)

The guide shows the tested `game.spin`, `game.turret`, `example.orbit`, `example.counter_js`, and `game.combat` examples.

## 1. Where scripts fit

luna has three ways to add a module (ADR 0023): a Rust crate built as a native shared library, the same crate linked into the web build, and a script module. Scripts are the flexible path on every target, and on the web the only way to add code the build did not include. The static module `luna.script` (crate `luna-script`) is the script host: it adds each script module as a child module of its own (`build = "script"`), which requires `luna.script`, so disabling the host suspends every script module.

A game can load a module from its directory with `luna_script::load`. For modules loaded from memory, such as on the web, call `luna_script::load_files` with the JSON manifest and the module's files keyed by their relative paths. A pack supplies reference docs separately.

```rust
    luna_script::load(&mut app, "examples/guide/luna.module").unwrap();
```

Agents and tools add a module with `script.load { path }`. `script.list` reports its execution engine, trust, entry file and the last error with its source position.

## 2. Files and manifest

A module is one directory:

```text
crates/luna-script/examples/guide/
  luna.module             the manifest, read before any code runs
  spin.js                 the entry module: exports load (and optionally unload)
  spin.test.js            its tests (§13)
  docs/component/Spin.md  the Spin component's docs; its fields come from component()
  docs/<name>.md          operations, as for any module
  docs/api/<table>/<e>.md an API entry's docs; its fields and statuses come from the table
  api/<table>.lock.json   the lock of each API table it provides (§7)
```

The manifest is `luna.module`, with the same fields as a hot module's: a `[module]` table and a `[requires]` table from module name to semver range. It holds only what is read before any code runs and is not said by code: what the module registers is what its `load` registers, which the host records as the module's `owned` data (`module.list`). `script` names the entry file, relative to the manifest. `limits` applies only when the module runs sandboxed (§10):

```toml
# The example spin script module's manifest, read before any of its code runs.
[module]
name = "game.spin"
version = "0.1.0"
script = "spin.js"
# Applied when luna.script sandboxes its script modules.
limits.timeout_ms = 30_000
limits.memory_mb = 16
docs = "docs"

[requires]
"luna.scene" = "^0.1"
```

Ship JavaScript ES modules. Point `script` at the emitted JavaScript when you use `tsc`, esbuild, swc or a bundler. Generate a source map to report errors at positions in the original source (§9).

```text
tsc --module es2020 --target es2020 --sourceMap --outDir <module directory> <files>
esbuild <files> --format=esm --target=es2020 --sourcemap --outdir=<module directory>
```

The map is the file that the `//# sourceMappingURL=` comment at the end of a `.js` file names, by a path from that file inside the module's directory, or an inline `data:` URL (`--inlineSourceMap`, `--sourcemap=inline`). The map names the author's files by paths from itself.

Import the `luna` runtime, JavaScript files within the module's directory by relative path, and **contract modules** by name. List a dependency in `[requires]` or name one of its API tables in `uses.apis`. The runtime generates each contract module from the running provider and exposes handles for components and channels and a constant for each API table it provides.

```js
import { component, f32, system } from "luna";
import { Transform } from "luna.scene";
```

## 3. The module

The entry module exports `load()`. Registration (`component`, `channel`, `system`, `api.provide`, `api.use`, `capability`, `singleton`, `symbol`) is valid at its top level and in `load`; called later it throws `luna.Status("WRONG_PHASE")`. The whole of `game.spin`:

```js
/** Radians per second about the entity's Y axis. */
export const Spin = component("game.spin::Spin", { speed: f32 });

export function load() {
  system({
    name: "game.spin.rotate", stage: "fixed", labels: ["game.spin.rotate"],
    query: { read: [Spin], writeMarked: [Transform] },
    parallel: true,
    run(chunk) {
      const s = chunk.read(Spin), t = chunk.write(Transform);
      for (let i = 0; i < chunk.len; i++) {
        const speed = s.speed(i);
        // Skip the write when the entity does not move.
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
}
```

The declared `writeMarked` term lets the system write `Transform`, an input of `luna.scene`. The game's trusted script modules can write other modules' inputs without manifest grants.

## 4. Data: components, channels, singletons, symbols

`component(name, fields, opts)` registers a POD component: fields in declaration order, laid out with C alignment, of the descriptor kinds `u8 u16 u32 i8 i16 i32 f32 f64 bool entity u64 i64`, or `array(kind, n)`. Numbers are JS numbers; `u64` and `i64` are `BigInt`; a `bool` is a JS boolean; an `entity` is a number, exact because entity ids stay below 2^53. `opts` gives `default` values and `flags` (`output`, `transient`, `rollback`). `channel(name, fields, { capacity, payloadBytes })` registers an event channel whose record is that layout. Each returns a **handle**: the name, the id and the layout, which the module exports so tests, eval and other scripts import it through the contract module:

```js
export const Counter = component("example.counter_js::Counter", { value: u32 });
export const Scaled = component("example.counter_js::Scaled", { value: u32 });
export const Gain = component("example.counter_js::Gain", { value: u32 }, { default: { value: 1 } });
export const Stepped = channel("example.counter_js::Stepped", { counter: entity, value: u32 }, { capacity: 1024 });
```

Names follow `<module>::<Type>`; no file lists them again. A script can register the contract of a module written in another language under that module's names, as `game.combat` does with `luna-example-gameplay::Health`, so the two are swappable implementations of one contract. Reloading with a changed layout of the module's own component migrates its rows by field name; registering another module's component with a different layout is `CONFLICT`.

`singleton(name)` creates or finds the module's singleton entity (created in `load` and in capabilities, found in a chunk). `blob(name)` names a blob. `utf8` and `fromUtf8` turn text into blob bytes and back.

Fields declared with `hint(u32, { symbol: true })` use strings in component records and events. A new name is interned with the write. An unset or unresolved Symbol reads as an empty string. Chunk columns and numeric API records use IDs. Use `symbol(name)` during load to intern an ID for a column, and `symbolName(id)` to read its name. A Symbol field's stored default is an ID, where 0 is the empty name.

## 5. Systems and chunks

`system(desc)` takes every field of a declared system: `name`, `stage` (`startup`, `first`, `pre_update`, `fixed`, `update`, `post_update`, `render`, `last`), `labels`, `before`, `after`, `query: { read, write, writeMarked, with, without, changed }`, `reads` and `writes` (components touched beyond the query, singleton components included), `blobReads`, `blobWrites`, `sends`, `readsEvents`, `parallel` and `run`. The host checks ownership and checks grants for sandboxed modules. The scheduler uses the declaration and `schedule.list` shows it. The debug access guard catches undeclared access. Order against other modules uses their labels (`after: ["luna.physics.events"]`), never their system names.

`run(chunk)` gets one chunk of rows at a time. It has `len`, `entity(i)`, `dt` and `step` (`FixedTime` in the fixed stage, else `Time` and the frame count), `read(C)` and `write(C)` for the query's terms, and `blob(e, b)` for blobs.

Use the same Registry operations on `chunk`, a capability or API's `cx`, eval's `luna.registry` and a script test's `t.registry`. `get(e, C)` reads a component, `set(e, C, fields)` updates fields on an existing component, and `insert(e, C, fields)` adds or replaces a component using its defaults. `spawn`, `despawn`, `remove`, `attach`, `detach` and `setBlob` also act directly on the Registry interface. `send` writes an event and `events` reads from a cursor.

Script eval and test writes apply one at a time. Systems apply writes after their last chunk, and capabilities and exclusive API entries apply writes when they succeed. A deferred `set` updates the component present when the command runs. If the component is missing then, the command has no effect. A `set` in eval or a test reports `NOT_FOUND` when the component is missing.

`hasTag(e, "combat.damageable")` checks for an exact tag, including tags beyond the inline slots. `addTag` and `removeTag` edit it. `children(e)` returns the direct children in sibling order and `parent(e)` returns the parent or `undefined`. Chunk systems declare `Tags` in `reads` or `writes` for the tag methods and `Hierarchy` in `reads` for the hierarchy methods. `events` and `send` follow `readsEvents` and `sends`. Access outside the system's declarations is `DENIED` and faults the module, including when the script catches the status.

Declare `readsAll: true` for a system that runs once at its stage with the whole Registry
available to read. Its `run(cx)` uses `cx.registry` with the same reads as `script.eval`.
For example, `cx.registry.handle("luna-scene::Transform")` looks up the component by its full
name even when the module has no dependency on `luna.scene`. `schedule.list` reports these reads
under `access.reads_all`.

A trusted sequential system can queue a capability with `cx.invoke(id, args)`. The returned `bigint` is
its tag. The capability runs after `Last` and posts the tag, status and result payload to
`luna-app::InvokeResult`. Read results in a later frame and match `events.tag(i)` to the tag.

**Views.** `chunk.read(C)` and `chunk.write(C)` return a view over the column, read in place: `field(i)` and `setField(i, v)` per field, `field(i, k)` and `setField(i, k, v)` for array fields. A `write` term marks every row, a `writeMarked` term only the rows whose setter ran. A view is valid until `run` returns; one kept past it throws. Views of a component the file declares are turned into plain typed-array indexing by the transform (`s.speed(i)` becomes an indexed load), so a loop over them runs at typed-array speed.

A system that sends one event per row:

```js
  system({
    name: "example.counter_js.increment",
    query: { write: [Counter] },
    sends: [Stepped],
    run(chunk) {
      const c = chunk.write(Counter);
      for (let i = 0; i < chunk.len; i++) {
        const v = c.value(i) + 1;
        c.setValue(i, v);
        chunk.send(Stepped, { counter: chunk.entity(i), value: v });
      }
    },
  });
```

A system that runs once per fixed step, on the one row of the `luna-ecs::FixedTime` query (the `luna.core` singleton), and follows a channel: `chunk.events(ch, since)` returns the records from cursor `since` on, with the record's accessors, `seq(i)`, `step(i)` (the fixed step it was sent in) and `next`, the cursor to read from next. `chunk.get` returns a plain object of the fields (array fields as arrays) or `undefined`, and writes beyond the query are commands:

```js
  // Membership follows trigger edges, never a scan of all entities.
  system({
    name: "game.combat.track", stage: "fixed", after: ["luna.physics.events"],
    query: { read: [FixedTime] },
    reads: [Tags, DamageZone, Inside], writes: [Inside], readsEvents: [TriggerEvent],
    run(chunk) {
      const ev = chunk.events(TriggerEvent, triggers);
      triggers = ev.next;
```

**Parallel systems.** Natively a system with `parallel: true` runs its rows on the job pool, each worker thread on its own **replica** of the module: another context that ran `load` again with its own module-level variables. So a parallel `run` writes nothing at module level, and `load` must register the same things in the same order every time (a replica that registers differently faults the module). On the web parallel systems run serially.

## 6. State and reload

Store persistent state in the Registry's components, blobs and singletons. Use module-level variables and variables captured by `load` for state that the next `load` can rebuild. `module.reload` replaces the module's contexts, reads and evaluates its files again, and migrates changed layouts by field name. On native builds, set `ScriptSettings.watch_ms` to reload a trusted module automatically once its files settle after a save.

`game.combat`'s channel cursors are such a cache: they only skip records already read, and a record counts only in the fixed step it was sent in, so a cursor lost to a reload reads nothing twice. A long-running behaviour stores its step in a component (a `luna-logic::Timer` or `StateMachine`), never in a suspended function: a generator or `async` function may be used within one call, but nothing suspended survives it.

## 7. API tables

A module declares each table it provides in its code: `record(name, fields)` lays out an entry's input or output as `component()` lays out a component's fields, and `api(name, { minor }, entries)` lists the entries in order (their ids are 0, 1, …), each with the minor that added it (`since`), its `thread` (`chunk`, `exclusive` or `any`), the `status` codes it returns, an optional `deprecated` note, and its `input` and `output` records. The runtime builds the table's description from the call, in the shape a Rust table's has; doc comments are for readers of the code, and the entries' prose is in `docs/api/<table>/<entry>.md`. The manifest lists what the module provides and uses, each table by name with its minor version:

```js
export const TurretRef = record("game.turret.v1::TurretRef", { turret: entity });
export const TurretState = record("game.turret.v1::TurretState", {
  target: entity, shots: u32, cooldown: f32,
});
export const Reload = record("game.turret.v1::Reload", { turret: entity, cooldown: f32 });
export const Shots = record("game.turret.v1::Shots", { shots: u32 });

export const TurretV1 = api("game.turret.v1", { minor: 0 }, {
  state: { since: 0, thread: "chunk", status: ["OK", "NOT_FOUND"], input: TurretRef, output: TurretState },
  reload: { since: 0, thread: "exclusive", status: ["OK", "NOT_FOUND"], input: Reload, output: Shots },
});
```

```toml
provides.apis = { "game.turret.v1" = 0 }
uses.apis = { "luna.physics.query.v1" = 0 }
```

**Use.** `api.use(table)` in `load` takes the contract module's constant (or the table's name) and returns a wrapper whose entries take the input record and return the output record (reused by the next call of the same entry); a negative status throws `luna.Status`. The host knows the call in progress, so the wrapper takes no chunk. An `exclusive` entry called from a chunk throws `WRONG_PHASE`; a chunk calls `chunk` entries:

```js
        const hit = physics.raycast({
          origin: [t.translation(i, 0), t.translation(i, 1), t.translation(i, 2)],
          direction: [0, 0, 1], max_distance: tu.range(i),
        });
```

**Provide.** `api.provide(table, impl)` registers a table declared with `api()` and listed in the manifest's `provides.apis`. `impl[entry](cx, input)` returns the output record or fills `cx.out`. A thrown `luna.Status` is returned to the caller. When the caller shares the Registry with a chunk, `cx` may read the module's own components and read events. Exclusive entries can also write through `cx` and call `cx.api`.

```js
  api.provide(TurretV1, {
    state(cx, { turret: e }) {
      const t = turret(cx, e);
      return { target: t.target, shots: t.shots, cooldown: t.cooldown };
    },
    reload(cx, { turret: e, cooldown }) {
      const t = turret(cx, e);
      cx.set(e, Turret, { cooldown });
      return { shots: t.shots };
    },
  });
```

Rust modules call a script's table through a `luna_app::api!` declaration of it exactly as any other provider's. Entries are append-only: a test calls `luna_app::testing::check_api_locks(make_app, module, dir)` with the module's `api/` directory, which compares each table with its lock `api/<table>.lock.json` and, run with `LUNA_UPDATE_LOCKS=1` at a release, writes the locks (module-authoring §6).

## 8. Capabilities

Agents reach components through `luna.registry` and API entries through `luna.api(name)` in `script.eval`. Register a capability for operations that need an invoke boundary (module-authoring §7). `capability(desc, handler)` takes the descriptor (`id`, `summary`, `effects`, `args` as a JSON schema or the short form `{ name: type }`, `examples`) and a handler of `cx` and the arguments. Registry operations on `cx` follow the module's access rules. `cx.api(table)` returns a wrapper made during `load`, and `cx.invoke(id, args)` runs another capability. For sandboxed modules, `grants.invoke` opens every capability area they reach, including through nested calls. The handler returns the result or throws a `luna.Status` error.

```js
  capability({
    id: "counter_js.spawn", effects: "mutating",
    summary: "Spawns `count` counters starting at 0; returns their entities.",
    args: { count: "integer" },
    examples: [{ args: { count: 2 }, note: "spawn two counters" }],
  }, (cx, { count }) => {
    if (!(count >= 1 && count <= 10000)) throw new Status("INVALID", "`count` must be 1 to 10000");
    const entities = [];
    for (let i = 0; i < count; i++) {
      entities.push(cx.spawn([[Counter, { value: 0 }], [Scaled, { value: 0 }]]));
    }
    return { entities };
  });
```

## 9. Faults and errors

| Event | Result |
|---|---|
| a syntax error or an import outside the rules | The load reports the source file, line and column. The module stays registered and disabled. |
| an exception from `run`, an API entry or a capability | The module faults with `PANIC` and its dependents are suspended. `script.list` keeps the message and stack at source positions. |
| `throw new Status("INVALID", "…")` from a capability or API entry | that status to the caller; no fault |
| an access outside the declaration, a write the grants do not allow | `DENIED`; a system faults, a capability fails |
| native sandbox deadline, heap or stack limit reached | The module faults with `LIMIT` and the frame finishes. |

A position in a `.js` file that a tool built is given in the file the tool built it from, through the file's source map: `../src/combat.ts:42:7` for a module whose directory is the tool's output directory beside `src`. A map that cannot be read or does not parse is ignored: positions are then the JavaScript's, and `script.list` gives the reason as the module's `source_map_error`.

Check types in the editor or through your own TypeScript build (§14, §17).

## 10. Trust, sandboxing and backends

Trust is the App's policy, never something a module declares. `luna-script::ScriptSettings` on the `luna.script` singleton has `trust`, read when a module is added: `TRUST_OWN` (0, the default: the game's own scripts) or `TRUST_NONE` (1: every script module is sandboxed, for an App that loads third-party modules).

| | trusted | sandboxed |
|---|---|---|
| grants | omitted | the manifest's grants, with `modules` and `io_write` cleared |
| checks | declared access and ownership | declared access, ownership and grants |
| limits | The game controls its frame budget. | The manifest sets `limits.timeout_ms` per V8 call (30,000 ms by default) and `limits.memory_mb` per isolate (64 MiB by default). The host also limits stack use and gives each module 1 MiB for new Registry names. |
| execution engine | V8 natively and the browser's JavaScript engine on the web | native V8 |

Sandboxed modules cannot send to `luna-app::InvokeRequest` or invoke `script.eval`.

`ScriptSettings.eval` defaults to 0. Set it to 1 to enable full host access for debug
evaluation. Eval can edit inputs and outputs, send to any channel and invoke every
capability area. Native V8 defaults to a 60,000 ms deadline and a 64 MiB heap limit.
Web eval runs synchronously within the browser's execution limits. Use
`ScriptSettings.trust = 0` for web projects that load script modules.

Script systems with substantial per-frame work can ship as compiled libraries (§16).
Batch per-frame work into systems over many rows. A host call per row (`chunk.get` or an API
entry) costs more than reading a column view.

## 11. Determinism

Every backend removes the globals that read time, randomness or the collector before any module code runs: `Math.random`, `Date`, `performance`, `WeakRef`, `FinalizationRegistry`, `setTimeout`, `setInterval`, `SharedArrayBuffer`, `Atomics`, `eval` and `Function`. Using one throws a `ReferenceError` naming the replacement: `luna-ecs::FixedTime` and `Time` for time, `luna-logic::Rng` for randomness. Arithmetic, `Math.sqrt`, `Math.fround`, `Math.abs`, `floor`, `ceil`, `round`, `trunc`, `sign`, `min`, `max`, `imul`, `clz32`, typed-array conversions, `JSON`, strings and `Array.prototype.sort` give the same bits on every engine and target, so f32 component math written with them (`Math.fround` after each operation, as `game.combat` does) matches a Rust module's.

By default, script modules use `luna.math` for transcendental functions such as `Math.sin`, `Math.exp` and `Math.pow`. Those functions port Rust's `libm` to JavaScript arithmetic, so the results agree across engines and targets. Use `Math.pow` for exponentiation. The default rejects `**` and `**=` at load with their source position. It also stores the NaN literal's bits when a component field is NaN.

An interpreted module with an explicit `determinism = "none"` or `"threads"` uses the engine's own functions and preserves its NaN sign and payload. A module that ships compiled uses `luna.math` and canonical NaNs in both forms (§16).

V8 runs microtasks during the call. The browser runs them after the frame. Use plain functions
that return synchronously for web callbacks and debug eval.

## 12. Static declarations

The compiler uses static declarations to translate a typed subset of the module to Rust.

1. **Declarations are literals.** Use literal component and channel layouts, blob names, system and capability descriptors, and API record fields. Declare provided API tables and their named records with top-level `const` bindings. Use the runtime's field types, string-literal names, and literal arrays of imported or top-level handles.
2. **Callbacks touch data through typed views and wrappers.** A `run`, API entry or capability reads and writes data through the Registry methods and `chunk.read` or `chunk.write` for query columns. It calls other modules through `api.use` wrappers. A view stays valid for the duration of the call.

The runtime enforces what is cheap (registration outside `load` is `WRONG_PHASE`, views are detached after their call, the raw host functions are unreachable); review keeps the rest. Every example module and `game.combat` follow it.

## 13. Tests

A module's tests are `*.test.js` files beside its manifest or its entry file. Each `test_*` export runs in a fresh App and gets `t`, with `t.registry` (reads and immediate writes), `t.api(table)`, `t.invoke(id, args)`, `t.update(n)` (frames), `t.fixed(n)` (fixed steps), `t.assert(ok, message?)` and `t.equal(actual, expected, message?)`. Import the module through its contract module by name.

```js
import { Transform } from "luna.scene";
import { Spin } from "game.spin";

export function test_a_half_turn_per_second_turns_half_way_in_a_second(t) {
  const e = t.registry.spawn([[Transform, {}], [Spin, { speed: Math.PI }]]);
  t.fixed(60);
  const [x, y, z, w] = t.registry.get(e, Transform).rotation;
  t.assert(Math.abs(x) + Math.abs(z) + Math.abs(w) < 1e-4 && Math.abs(Math.abs(y) - 1) < 1e-4,
    `rotation ${[x, y, z, w]}`);
}
```

The helper `luna_script::testing::check_script_module(make_app, dir)` runs `check_module`,
`check_docs`, `check_capabilities` if the module has capabilities, and every script test. A
failure reports the engine, test and source position. The `make_app` function loads the module
and its dependencies.

```rust
fn spin_app() -> App {
    let mut app = eval_app();
    app.add_module(luna_scene::SceneModule).unwrap();
    luna_script::load(&mut app, "examples/guide/luna.module").unwrap();
    app
}

#[test]
fn the_guide_module_keeps_the_module_contract_and_passes_its_tests() {
    check_script_module(spin_app, "examples/guide").unwrap();
}
```

Test files have full host access. `cargo test --workspace` covers V8. The web demo's
`script_tests` export runs the examples' tests in the browser through `browser_smoke.py`.
The tests compare snapshot hashes at one and eight threads for parallel systems and across
JavaScript engines for a `platform` module.

## 14. Editor setup

The engine generates `luna.d.ts` for the runtime and a `<module>.d.ts` per contract module from
the running App. The example program writes those declarations and a `tsconfig.json` under
`types/`. It also writes a `jsconfig.json` for editor completion, with `checkJs` off and
`noEmit` enabled.

```text
cargo run -p luna-script --example luna-script-types -- crates/luna-script/examples
```

A game writes the same files from its own App with `luna_script::declarations(&mut app)`. Agents read one module's, table's or component's declarations with `script.describe`.

## 15. Gameplay in JavaScript

The gameplay guide's damage zone is written as a script module too: `fixtures/gameplay/scripts/combat/` registers the Rust module's contract under the same names and runs the same two fixed-stage systems, and the gameplay behaviour test passes with it on every built backend, as it does with the Rust module, the hot module, the C program and an agent ([gameplay.md](gameplay.md) §6).

## 16. Compiled modules

The project chooses a form per build. In **interpreted** form the source runs on V8 or the browser's
JavaScript engine. In **compiled** form `luna-js2rs` translates functions it can type to Rust at build
time. The platform's JavaScript engine still runs module registration and other functions.

Systems, capability handlers, API entries and helpers compile function by function. The compiler
infers types from layouts, channels, API declarations, capability `args` and how code uses them.
The script engine runs `load` and top-level code once per load. For compiled API entries, the
runtime compares the declared input and output layouts with the library's layouts. An entry with
a different layout runs interpreted and `script.describe` reports the reason.

When you build with `tsc` or esbuild, the compiler reads the emitted JavaScript. It supports a
`var` used after its declaration and inside the declaring block, `void 0`, and the temporaries
tools write for `?.` and `??` below ES2020. It can also compile a top-level TypeScript `enum`
whose emitted members are numeric literals and whose uses read members by name, as well as a
bundle's renamed bindings, directives and export list.

**What runs interpreted, and why.** Every fallback is reported with its reason and position: as a warning when the library builds, in `.luna-cache/modules/<module>/report.json` (`luna-module report <module>` prints it), and by `script.describe` (each function's `form` and `reason`) and `script.list` (counts per module):

```text
shop.js:90:1 'describe' runs interpreted: builds a string with + (strings compile later)
```

A function stays compiled where it compiled; the others run at interpreter speed. Two habits keep systems compiled: write `f32` arithmetic with `Math.fround` (it compiles to `f32` with the same bits), and keep per-row work on views and records rather than strings.

**Math.** A module that ships compiled gets `luna.math`'s transcendental functions and the NaN literal's bits in both forms. Compiled modules that opt out of the default determinism (§11) rewrite `**` to `Math.pow`.

In `luna.project`, give each module a `[module."<name>"]` table. Its `path` names the directory
that holds `luna.module`. Choose `compiled` or `interpreted` for `form`. Debug builds default
to `interpreted` unless a matching `when` table sets the form. Existing `form = "jit"` entries
load as `interpreted`. A project can also discover modules through `module_dirs`.

```text
[module."game.combat"]
path = "scripts/combat"
form = "compiled"

[module."game.combat".when.web]
form = "interpreted"
```

`luna-module build --release` builds shared libraries. A game with modules of its own can
run the same tool from its binary through `luna::module_tool`, as in `fps-and-replay module build`.
The tool loads the project headless, writes JSON contract files and builds providers before
modules that import them. A script-only module builds from a generated crate under
`.luna-cache/modules/`. A mixed module builds from its own crate. Libraries go to
`.luna-cache/libraries/<profile>/`. Build reports show functions that stayed interpreted.
Set `cpu = "x86-64-v3"` in `[project]` or `[project.when.release]` to build for that CPU level.
`script.list` shows why a module library is missing, stale or incompatible with the current CPU.
A script-only module falls back to its source. A mixed module needs its library to load its Rust
part.

Link modules into a native game binary with `luna-module build --linked --release` or into its
WebAssembly binary with `luna-module build --web --release`. Both write the generated
`luna-project-modules` crate in `linked-modules/` beside `luna.project`. Add it to the game's Cargo
dependencies and pass `luna_project_modules::linked()` to `Project::run` or `Project::app_with`.
Set `linked_modules = true` in a native package file to ship the linked form. For shared libraries,
`asset.pack` verifies library fingerprints and ships the libraries in `modules/` beside the pack.

Build for a package with `luna-module build --package packages/game.package`. The package
selects the platform, profile, custom feature tags and whether to link the modules. Native
packages build on their target OS. The package's custom tags replace the project's development
tags during the build, the cook and the packaged game's startup. Native package builds keep their
contracts and libraries under `.luna-cache/packages/`. Before a shared-library package build, the
cook can use ordinary module libraries if the package and project use the same custom tags. For a
linked package, pass the generated Cargo config to the game's build so mixed modules use the same
tags and contract files.
For example, a native release package uses `cargo --config linked-modules/cargo-config.toml build
--release`. A web package also passes the game's WebAssembly target to Cargo.

The demo also shows how to generate a linked library in `build.rs` with `luna_js2rs` and convert
`luna.module` to JSON with `luna_data::build::json`. The web entry includes the generated code and
manifest in `luna_module!(…, manifest_json = …, compiled = COMPILED)`.

A mixed module can share a crate between Rust and JavaScript. Its parts call each other through a
module such as `game.armor/rust` and through exports declared by Rust. [Mixed module example](module-authoring.md#51-rust-and-javascript-in-one-module)

In development, `ScriptSettings.watch_ms` enables automatic native reloads at a frame boundary
after the files settle. When a library becomes stale, its script functions run on V8 until a
library built from the current source is available.

## 17. Writing a module in TypeScript

Use your TypeScript build to emit JavaScript and source maps. Set `script` in `luna.module`
to the emitted entry, such as `js/turret.js`. The module compiler and script runtime both
read the emitted JavaScript. A mixed module declares the functions its Rust part calls with
`luna_abi::script_exports!`.

Run `luna-module new <js|ts> <name>` to create a module in `modules/`, or pass `--addon` for
`addons/`. The tool writes an entry, test, docs and `luna.module` and registers the module
in `luna.project`. TypeScript modules each have their own `tsconfig.json`, with `ts/` as the
source and `js/` as the output. The root `tsconfig.json` references them and they share
settings from `tsconfig.base.json`. JavaScript modules have a `jsconfig.json` for completion.

`luna-module build` writes editor and compiler declarations to `.luna-cache/types/`. They include
`lib.luna.d.ts` for available globals and `capabilities.d.ts` for the installed capabilities'
inputs and outputs and the UI's kind names. Write an eval snippet as a TypeScript arrow function
`(luna: EvalLuna, args: MyArgs) => …`. After compiling it, send `fn.toString()` as `code`
along with its `args` to `script.eval`.

Run `tsc -b` or `tsc -b --watch` from the project root to build its TypeScript modules. Packs
carry the JavaScript and its source maps.
A module needed only by tools can set `tooling = true` in `luna.module`. The pack excludes it
and refuses a shipped module that requires it.

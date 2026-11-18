# Scripting guide

How to write a module in JavaScript, or in TypeScript compiled by one's own tool (§17). A script module is a full module ([module-authoring.md](module-authoring.md)): a manifest, a data contract, systems over declared queries, API tables it provides and uses, capabilities, grants, faults and reload, with the same rules and checks as a Rust or hot module. The design is [design/scripting.md](../design/scripting.md); this guide is how to use it.

Sections marked with a slice id (T1–T9) describe the compiled form of [design/compiled-scripts.md](../design/compiled-scripts.md), which those slices build; until then they are the plan, not the engine. Every code block below is an excerpt of a module that is built and tested: the guide's own module `game.spin` (`crates/luna-script/examples/guide/`), the examples `turret` and `orbit` beside it, the demo's `counter` (`examples/demo/assets/modules/counter/`), and the gameplay module `game.combat` (`examples/gameplay/scripts/combat/`). `every_code_block_of_the_scripting_guide_is_an_excerpt_of_the_examples` (`crates/luna-script/tests/guide.rs`) fails when one no longer is.

## 1. Where scripts fit

luna has three ways to add a module (ADR 0023): a Rust crate built as a native shared library, the same crate linked into the web build, and a script module. Scripts are the flexible path on every target, and on the web the only way to add code the build did not include. The static module `luna.script` (crate `luna-script`) is the script host: it adds each script module as a child module of its own (`build = "script"`), which requires `luna.script`, so disabling the host suspends every script module.

A game adds its script modules at startup, natively from their directory, in the web build from their text (`luna_script::load_files`, without docs):

```rust
    luna_script::load(&mut app, "examples/guide/spin.luna").unwrap();
```

Agents and tools add one with the capability `script.load { path }` and list them with `script.list` (backend, trust, entry file and the last error with its source position).

## 2. Files and manifest

A module is one directory:

```text
crates/luna-script/examples/guide/
  spin.luna               the manifest, read before any code runs
  spin.js                 the entry module: exports load (and optionally unload)
  spin.test.js            its tests (§13)
  docs/component/Spin.md  the Spin component's docs; its fields come from component()
  docs/<name>.md          operations, as for any module
  docs/api/<table>/<e>.md an API entry's docs; its fields and statuses come from the table
  api/<table>.luna        API tables it provides, with their .lock.luna (§7)
```

The manifest is the module manifest in the text format (kind `module`), the same fields as a hot module's: a `[module <name>]` header, the fields as lines, and a `[requires <module> version=…]` section per requirement. The entry file is its stem with `.js`. `limits` applies only when the module runs sandboxed (§10):

```luna
// The example spin script module's manifest, read before any of its code runs. Its entry file is
// `spin.js` beside it.
[module game.spin]
version = "0.1.0"
provides.labels = [game.spin.rotate]
contract.components = [game.spin::Spin]
// Transform is an input of luna.scene.
grants.registry_write = [luna.scene]
// Applied when luna.script sandboxes its script modules.
limits.fuel_per_frame = 10000000
limits.memory_mb = 16
docs = "docs"

[requires luna.scene version="^0.1"]
```

**The source** is JavaScript, as ES modules, and runs as written: written by hand, or built from TypeScript (or another language) by `tsc`, esbuild, swc or a bundler (§17). luna reads no TypeScript: a `.ts` file in a module's directory fails its load, which says to compile it with one's tool and load the `.js` it writes. Such a tool must emit ES modules, and should leave a source map, so that errors name the file the author wrote (§9):

```text
tsc --module es2020 --target es2020 --sourceMap --outDir <module directory> <files>
esbuild <files> --format=esm --target=es2020 --sourcemap --outdir=<module directory>
```

The map is the file that the `//# sourceMappingURL=` comment at the end of a `.js` file names, by a path from that file inside the module's directory, or an inline `data:` URL (`--inlineSourceMap`, `--sourcemap=inline`). The map names the author's files by paths from itself. A module built this way compiles as the same JavaScript written by hand does (§16).

Imports reach only three places, checked before any code runs: `luna` (the runtime), relative paths to the `.js` files inside the module's directory, and the **contract module** of a module it depends on (a `[requires]` section, or the provider of a table in `uses.apis`), named after that module. A contract module is generated when the importing module loads, from the running provider: a handle per component and channel of its data contract, named after the part after `::`, and a constant per API table it provides. Importing any other module fails the load and names the missing requirement, so dependencies stay declared:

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
}
```

It writes `luna-scene::Transform`, another module's input, so its manifest asks for `registry_write = ["luna.scene"]`; without it the system's declaration is `DENIED` when it registers.

## 4. Data: components, channels, singletons, symbols

`component(name, fields, opts)` registers a POD component: fields in declaration order, laid out with C alignment, of the descriptor kinds `u8 u16 u32 i8 i16 i32 f32 f64 bool entity u64 i64`, or `array(kind, n)`. Numbers are JS numbers; `u64` and `i64` are `BigInt`; a `bool` is a JS boolean; an `entity` is a number, exact because entity ids stay below 2^53. `opts` gives `default` values and `flags` (`output`, `transient`, `rollback`). `channel(name, fields, { capacity, payloadBytes })` registers an event channel whose record is that layout. Each returns a **handle**: the name, the id and the layout, which the module exports so tests, eval and other scripts import it through the contract module:

```js
export const Counter = component("example.counter_js::Counter", { value: u32 });
export const Scaled = component("example.counter_js::Scaled", { value: u32 });
export const Gain = component("example.counter_js::Gain", { value: u32 }, { default: { value: 1 } });
export const Stepped = channel("example.counter_js::Stepped", { counter: entity, value: u32 }, { capacity: 1024 });
```

Names follow `<module>::<Type>` and the manifest's `contract.*` lines list them; `check_module` compares the list with what `load` registered. A script can register the contract of a module written in another language under that module's names, as `game.combat` does with `luna-example-gameplay::Health`, so the two are swappable implementations of one contract. Reloading with a changed layout of the module's own component migrates its rows by field name; registering another module's component with a different layout is `CONFLICT`.

`singleton(name)` creates or finds the module's singleton entity (created in `load` and in capabilities, found in a chunk), `symbol(name)` interns a symbol and `symbolName(id)` reads it back, `blob(name)` names a blob. `utf8` and `fromUtf8` turn text into blob bytes and back.

## 5. Systems and chunks

`system(desc)` takes every field of a declared system: `name`, `stage` (`startup`, `first`, `pre_update`, `fixed`, `update`, `post_update`, `render`, `last`), `labels`, `before`, `after`, `query: { read, write, writeMarked, with, without, changed }`, `reads` and `writes` (components touched beyond the query, singleton components included), `blobReads`, `blobWrites`, `sends`, `readsEvents`, `parallel` and `run`. It is checked against the module's grants and registered like any declared system, so `schedule.list` shows it and the access guard checks it. Order against other modules uses their labels (`after: ["luna.physics.events"]`), never their system names.

`run(chunk)` is called once per chunk of rows, never per entity. A chunk has `len`, `entity(i)`, `dt` and `step` (`FixedTime` in the fixed stage, else `Time` and the frame count), `read(C)` and `write(C)` for the query's terms, `get(e, C)` for a component in `reads`, `events(ch, since)` for a channel in `readsEvents`, `blob(e, b)`, `send(ch, record)` for a channel in `sends`, and `commands` (`spawn`, `insert`, `remove`, `despawn`, `attach`, `detach`, `setBlob`), applied after the system's last chunk. Anything the declaration does not list is `DENIED` and faults the module, even if the script catches the thrown status.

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

Everything that must persist is in the Registry: components, blobs, singletons. Module-level variables, and variables `load` closes over, are a **cache** rebuilt by `load`: `module.reload` drops the module's contexts, transforms and evaluates the files again, runs `load` and migrates changed layouts by field name; `module.disable` and `module.enable` work as for any module. `luna.script` does not watch files; an editor or agent calls `module.reload`.

`game.combat`'s channel cursors are such a cache: they only skip records already read, and a record counts only in the fixed step it was sent in, so a cursor lost to a reload reads nothing twice. A long-running behaviour stores its step in a component (a `luna-logic::Timer` or `StateMachine`), never in a suspended function: a generator or `async` function may be used within one call, but nothing suspended survives it.

## 7. API tables

A table's description lives beside the manifest in `api/<name>.luna` with its lock file `api/<name>.lock.luna`, the format every module uses (`[api <name> minor=<n>]` and a `[function]` section per entry), and `crates/luna-abi/tests/abi_append_only.rs` checks it append-only. The manifest lists what it provides and uses:

```luna
provides.apis = [{name = game.turret.v1, minor = 0}]
uses.apis = [{name = luna.physics.query.v1, minor = 0}]
```

**Use.** `api.use(table)` in `load` takes the contract module's constant (or the table's name) and returns a wrapper whose entries take the input record and return the output record (reused by the next call of the same entry); a negative status throws `luna.Status`. The host knows the call in progress, so the wrapper takes no chunk. An `exclusive` entry called from a chunk throws `WRONG_PHASE`; a chunk calls `chunk` entries:

```js
        const hit = physics.raycast({
          origin: [t.translation(i, 0), t.translation(i, 1), t.translation(i, 2)],
          direction: [0, 0, 1], max_distance: tu.range(i),
        });
```

**Provide.** `api.provide(name, impl)` registers the table described by `api/<name>.luna`: `impl[entry](cx, input)` returns the output record or fills `cx.out`, and a thrown `luna.Status` is the caller's status, without a fault. A `chunk` entry's `cx.registry.get` reads only the module's own components (a parallel caller may be writing any other column); an `exclusive` entry also gets `cx.commands`, `cx.send` and `cx.api`, with its commands applied when it returns:

```js
  api.provide("game.turret.v1", {
    state(cx, { turret: e }) {
      const t = turret(cx, e);
      return { target: t.target, shots: t.shots, cooldown: t.cooldown };
    },
    reload(cx, { turret: e, cooldown }) {
      const t = turret(cx, e);
      cx.commands.insert(e, Turret, { ...t, cooldown });
      return { shots: t.shots };
    },
  });
```

Rust modules call a script's table through `api_facade!` exactly as any other provider's.

## 8. Capabilities

Plain data edits and API entries need no capability: agents reach every component through `luna.registry` and every entry through `luna.api(name)` in `script.eval`. Register one only for what eval cannot do from inside the invoke boundary (module-authoring §7). `capability(desc, handler)` takes the descriptor (`id`, `summary`, `effects`, `args` as a JSON schema or the short form `{ name: type }`, `examples`) and a handler of `cx` and the arguments; `cx.registry.get` reads, `cx.commands` and `cx.send` are checked against the module's grants, `cx.api(table)` returns a wrapper `load` made, and `cx.invoke(id, args)` runs another capability whose area the manifest's `grants.invoke` names. The returned value is the result; a thrown `luna.Status` is the error:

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
      entities.push(cx.commands.spawn([[Counter, { value: 0 }], [Scaled, { value: 0 }]]));
    }
    return { entities };
  });
```

## 9. Faults and errors

| Event | Result |
|---|---|
| a syntax error, an import outside the rules | the load fails with the file, line and column; the module stays registered and disabled |
| an exception from `run`, an API entry or a capability | `PANIC`: the module faults, its dependents are suspended, `script.list` keeps the message and stack at source positions |
| `throw new Status("INVALID", "…")` from a capability or API entry | that status to the caller; no fault |
| an access outside the declaration, a write the grants do not allow | `DENIED`; a system faults, a capability fails |
| fuel, memory or stack exhausted (sandboxed) | `LIMIT`; the module faults while the frame finishes |

A position in a `.js` file that a tool built is given in the file the tool built it from, through the file's source map: `../src/combat.ts:42:7` for a module whose directory is the tool's output directory beside `src`. A map that cannot be read or does not parse is ignored: positions are then the JavaScript's, and `script.list` gives the reason as the module's `source_map_error`.

The engine never type-checks: type checking is the editor's (§14) and, for TypeScript, the author's own `tsc` (§17).

## 10. Trust, sandboxing and backends

Trust is the App's policy, never something a module declares. `luna-script::ScriptSettings` on the `luna.script` singleton has `trust`, read when a module is added: `TRUST_OWN` (0, the default: the game's own scripts) or `TRUST_NONE` (1: every script module is sandboxed, for an App that loads third-party modules).

| | trusted | sandboxed |
|---|---|---|
| grants | what the manifest asks for | the same, except `modules` and `io_write` |
| checks | every call against the declaration, grants and ownership | the same |
| limits | none: a module that loops hangs the frame, as native code would | the manifest's `limits`: `fuel_per_frame` units of fuel per frame (a loop's turn or a call is one), `memory_mb`, the interpreter's stack (256 Ki slots, 256 calls back in from native code); out of any is `LIMIT` |
| backend | the browser's JS engine on the web, `luna-js` natively | `luna-js`, natively and in the web build |

`script.eval` always runs sandboxed on `luna-js`, luna's own JavaScript engine. A sandboxed module compiles no code from strings (the `Function` constructor) unless `ScriptSettings.eval` is 1. The same source runs on every backend, and a module's tests run it on each one built (§13).

**Performance per backend** (release; the 100k-row two-column system of `crates/luna-script/tests/gate.rs`, against 0.072 ms for the same system in Rust):

| Backend | 100k rows per frame | other costs |
|---|---|---|
| the browser's engine (web) | 0.19 ms in Chrome | text and bytes crossing into the engine are copied, which `chunk.get` and API calls pay |
| `luna-js` (native default, sandbox, eval) | 108 ms natively, 146 ms in Chrome (Intel Core i5-14490F) | an API call 6.2 µs; `script.eval` about 0.45 ms |

Natively every interpreted module runs on `luna-js`, which gives every build the whole feature set. Its interpreter is about five times slower than the engine it replaced until its performance work lands; a game whose script systems carry real per-frame work ships them compiled (§16) or runs them through the typed tier, the fast native paths. Per-frame work belongs in a few systems over many rows: a host call per row (`chunk.get`, an API entry) costs far more than a view's indexed load.

## 11. Determinism

Every backend removes the globals that read time, randomness or the collector before any module code runs: `Math.random`, `Date`, `performance`, `WeakRef`, `FinalizationRegistry`, `setTimeout`, `setInterval`, `SharedArrayBuffer`, `Atomics`, `eval` and `Function`. Using one throws a `ReferenceError` naming the replacement: `luna-ecs::FixedTime` and `Time` for time, `luna-logic::Rng` for randomness. Arithmetic, `Math.sqrt`, `Math.fround`, `Math.abs`, `floor`, `ceil`, `round`, `trunc`, `sign`, `min`, `max`, `imul`, `clz32`, typed-array conversions, `JSON`, strings and `Array.prototype.sort` give the same bits on every engine and target, so f32 component math written with them (`Math.fround` after each operation, as `game.combat` does) matches a Rust module's.

The transcendental `Math` functions (`sin`, `cos`, `exp`, `pow`, …) differ between engines: `luna-js`'s are the Rust `libm`'s natively and in the web build, the browser's engine's are its own. A module that must give the same bits everywhere says so in its manifest:

```luna
[module example.orbit]
version = "0.1.0"
determinism = platform
```

Its `Math` functions are then `luna.math`'s (importable as `math` from `luna` by any module): the Rust `libm` the physics module uses, ported to JavaScript arithmetic, so they agree on every engine and with Rust. `**` and `**=` fail the load of a `platform` module with their position, since they are the engine's own `pow`; write `Math.pow`. A module without `platform` is at most `threads`-deterministic. A NaN a `platform` module stores in a component is always the NaN literal's bits; in a module without `platform` it keeps the sign and payload the engine left, unless the module ships compiled.

**No async callbacks on the web.** `luna-js` settles a promise a callback returns within the call, but the browser runs promises only after the whole frame, so on the browser backend a `load`, `run`, capability or API entry that returns a promise faults (`PANIC: a promise was still pending…`). Write callbacks as plain functions; `async` code does not finish within a call there.

## 12. Static declarations

A script module's shape must be readable from its source without running it, so that a tool could one day translate a typed subset of it into a Rust module:

1. **Declarations are literals.** Component and channel layouts, blob names, system descriptors (name, stage, labels, order, the query and every access list, `parallel`), the tables provided and used and capability descriptors are literal values at module top level or directly in `load`, with string-literal names, the runtime's field types, and literal arrays of imported or top-level handles. No layouts built in loops, no spread or conditional fields, no descriptors returned from functions, no registration that depends on Registry data or on another call's result.
2. **Callbacks touch data only through typed views and wrappers.** A `run`, API entry or capability reads and writes components through `chunk.read`, `write`, `get` and `cx.registry`, events and blobs through `chunk.events` and `blob`, structural changes through `commands` and `send`, other modules through `api.use` wrappers; it does not reach the column buffers or a view's internals and does not pass a view out of the call.

The runtime enforces what is cheap (registration outside `load` is `WRONG_PHASE`, views are detached after their call, the raw host functions are unreachable); review keeps the rest. Every example module and `game.combat` follow it.

## 13. Tests

A module's tests are `*.test.js` files in its directory. Each `test_*` export runs in a fresh App and gets `t`: `t.registry` (reads, and writes applied at once, as `luna.registry` in `script.eval`), `t.api(table)`, `t.invoke(id, args)`, `t.update(n)` (frames), `t.fixed(n)` (fixed steps), `t.assert(ok, message?)` and `t.equal(actual, expected, message?)`. A test imports the module through its contract module, by the module's name:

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

The Rust side runs them with `luna_script::testing::check_script_module(make_app, dir)`: on every backend this build has (`luna-js`, and the browser's engine in the web build) it runs `check_module`, `check_docs`, `check_capabilities` when the module has capabilities, and every test; a failure names the backend, file and test, with the source position of the throw. `make_app` builds an App with what the module requires and adds it:

```rust
fn spin_app() -> App {
    let mut app = eval_app();
    app.add_module(luna_scene::SceneModule).unwrap();
    luna_script::load(&mut app, "examples/guide/spin.luna").unwrap();
    app
}

#[test]
fn the_guide_module_keeps_the_module_contract_and_passes_its_tests() {
    check_script_module(spin_app, "examples/guide").unwrap();
}
```

Test files themselves run on `luna-js` with every grant; the module under test runs on each backend in turn. `cargo test --workspace` covers `luna-js`; the web demo's `script_tests` export runs the examples' tests on the browser backend in `browser_smoke.py`. A parallel system is checked at 1 and 8 threads by comparing snapshot hashes, a `platform` module by comparing them across backends.

## 14. Editor setup

The engine generates the TypeScript declarations editors need: `luna.d.ts` for the runtime and a `<module>.d.ts` per contract module (component interfaces and views, channel records, API entries with their summaries), from the running App, so they always match the providers. The example program writes them to `types/`, with a `tsconfig.json` there mapping each module name to its declarations, and a `jsconfig.json` beside the script modules under a directory, for completion (`checkJs` off, `noEmit`):

```text
cargo run -p luna-script --example luna-script-types -- crates/luna-script/examples
```

A game writes the same files from its own App with `luna_script::declarations(&mut app)`. Agents read one module's, table's or component's declarations with `script.describe`.

## 15. Gameplay in a script module

The gameplay guide's damage zone is written as a script module too: `examples/gameplay/scripts/combat/` registers the Rust module's contract under the same names and runs the same two fixed-stage systems, and the gameplay behaviour test passes with it on every built backend, as it does with the Rust module, the hot module, the C program and an agent ([gameplay.md](gameplay.md) §6).

## 16. Compiled modules (T1–T9)

A script module runs in one of two forms, chosen per build by the project. **Interpreted** is everything above: the source on `luna-js` or the browser's engine. **Compiled** is the same source plus a module library: at build time `luna-tsc` compiles each function it can type completely to Rust, and the rest of the module keeps running on the interpreter. Nothing about the module changes: manifest, contract, tests and faults are the same, and its tests pass in both forms with equal snapshot hashes (design §11).

**What compiles.** Systems, capability handlers, API entries and helpers, function by function: numbers, views, chunk and registry reads, commands, events, sends, API calls, `Math`, and thrown messages first (T2); then records, arrays, `Map`, closures and `try` (T4). `load` and top-level code always run interpreted: they register the module once per load. Types come from luna (layouts, channels, API descriptions, capability `args`) and from what the code does with them; JavaScript has no annotations to take them from. `eval` of a string and `new Function` fail the load in every form. Write what the module means; the compiler takes what it can type.

**JavaScript from other tools** (K1). The compiler reads the JavaScript the runtime loads, so a module built by `tsc` or esbuild compiles as the same module written in JavaScript by hand: the same functions, the same reasons for the rest. It takes what those tools write for the constructs it admits: a `var` that is read only after its declaration and inside the block that declares it, `void 0`, `?.` and `??` written out with temporaries for targets below ES2020, a TypeScript `enum` declared at the top level of a file (its members' numbers, where every member is a number literal and every other use of the enum, in any file, reads a member by name), and a bundle's renamed bindings, directives and export list.

**What runs interpreted, and why.** Every fallback is reported with its reason and position: as a warning when the library builds, in `.luna-cache/modules/<module>/report.json` (`luna-module report <module>` prints it), and by `script.describe` (each function's `form` and `reason`) and `script.list` (counts per module):

```text
shop.js:90:1 'describe' runs interpreted: builds a string with + (strings compile later)
```

A function stays compiled where it compiled; the others run at interpreter speed. Two habits keep systems compiled: write `f32` arithmetic with `Math.fround` (it compiles to `f32` with the same bits), and keep per-row work on views and records rather than strings.

**Math.** A module that ships compiled gets `luna.math`'s transcendental functions in every interpreted run, as a `platform` module does, so its two forms agree; its `**` is `Math.pow`, and a NaN it stores is the NaN literal in both forms.

**The project** names each of the game's own modules with a `[module <name>]` section: `path`, its manifest, and `form`, what a release build runs: `compiled` (its library), `jit` (the typed tier compiles it as it loads) or `interpreted` (the default). A debug build runs every listed module as `jit` unless a `[when]` section after it names the form. `module_dirs` still loads the modules dropped in there, without a library.

```text
[module game.combat]
path = "scripts/combat/combat.luna"
form = compiled

[when web]
form = interpreted
```

`luna-module build --release` builds the libraries; a game with modules of its own runs the same tool from its binary (`luna::module_tool`, as `luna-demo module build`). It loads the project headless, so each module writes its contract file, and builds the module crates in the order they import each other, loading the project again after each (`.luna-cache/contracts/<module>.json`, now with its channels and API tables), and the scripts are typed from those files alone. Each compiled module becomes its own shared library: a script-only one from a crate generated in `.luna-cache/modules/<module>/`, a module crate of Rust and JavaScript from its own crate, rebuilt whenever its JavaScript or its Rust changes; a module crate all of Rust is built and loaded from its library the same way. The libraries land in `.luna-cache/libraries/<profile>/` under the module's name, where the project's App opens them; a compiled module whose library is missing or stale runs in the typed tier where the build has it, else interpreted, and `script.list` says why. A module that imports one that did not load is not built: the tool says which. The tool also writes the declarations editors read to `.luna-cache/types/`, with a `tsconfig.json` that sets `"noLib": true` and lists `lib.luna.d.ts`, ECMAScript's library without `Date`, `Math.random`, `eval` and the other globals scripts lack: the game's `tsconfig.base.json` extends it, and through it every TypeScript module's project, as a JavaScript module's `jsconfig.json` does (§17). `cpu = "x86-64-v3"` in `[project]` (or in a `[when release]` after it) builds native libraries for x86-64-v3 CPUs (AVX2, FMA, BMI2), about 1.7 times as fast in float-heavy systems; the default is the x86-64 baseline. A CPU without them refuses such a library at load, before any of its code runs: a script-only module then runs without it, in the typed tier or interpreted, while a module crate, whose Rust part runs only from its library, fails to load and says why. For the web, the game's web crate links its compiled modules in: generate them in its `build.rs` as the demo does (`examples/demo/build.rs` compiles `example.counter_js` with `luna_tsc` into `OUT_DIR`, and `src/web.rs` includes it in a module with `luna_module!(…, compiled = COMPILED)` and passes its `linked()` to `Project::run`, which names each library to `luna.script` before any `[module]` section loads), so the workspace of a fresh clone loads. `luna-module build --web --release` writes the same list as a crate, `luna-project-modules`, to `linked-modules/` beside the project file, for a game that runs it before its web build; a manifest that depends on that crate does not load until it is written. `asset.pack` ships a native package's libraries in `modules/` beside the pack, and refuses a compiled module's library that is stale: run `luna-module build --release` again first.

**Rust in the same module.** A module may hold Rust beside its JavaScript in one crate, and the parts call each other (`import { mitigate } from "game.armor/rust"`); see the module-authoring guide (T5).

**The edit loop.** With `ScriptSettings.watch_ms` set (the example projects set 250 under `[when debug]`), a saved file runs at the next frame; in a build that carries the typed tier (development and editor builds by default), the module's typed functions are compiled again in the background and run as machine code once they land, with no rustc involved (J2). On the web the browser's engine runs the source, and the typed tier emits WebAssembly (J4).

## 17. Writing a module in TypeScript

luna reads JavaScript only; a module written in TypeScript is compiled by the author's own `tsc` (or esbuild, swc, a bundler) into the `.js` files luna loads, with source maps, so faults and reports name the TypeScript (§2, §9). luna never runs that tool and ships no TypeScript compiler. The declarations of §14 are what `tsc` checks the module against: `luna.d.ts`, a `<module>.d.ts` per contract module it imports, and `lib.luna.d.ts`, the ECMAScript library without the globals scripts lack. Enums, `?.` and `??` written out for older targets, and a bundle's renamed bindings compile as the JavaScript they stand for (§16). A module crate's Rust part declares the exported functions it calls with `luna_abi::script_exports!` (module-authoring guide §5.1), not with annotations.

**A game of several modules.** Each module is one directory: the game's own in `modules/`, those from outside in `addons/` (only a directory: such a module is listed, loaded, packed and documented like any other). `luna-module new <js|ts> <name> [--addon]` writes one and lists it in the project; it writes no file that exists, and runs no tool. A TypeScript module is a TypeScript project of its own, `ts/` built into `js/`, and its manifest's `script` names the entry there; the game's root holds the solution that references each one and the settings they share:

```text
project.luna             lists every module, [module game.turret] path = "modules/turret/turret.luna"
tsconfig.json            the solution: "files": [], a reference per TypeScript module
tsconfig.base.json       extends .luna-cache/types/tsconfig.json; composite, ts/ into js/ through ${configDir}
modules/combat/          a JavaScript module: combat.luna, combat.js, jsconfig.json (completion only, checkJs off)
modules/turret/          a TypeScript module: turret.luna (script = "js/turret.js"), ts/, tsconfig.json, .gitignore (js/)
modules/regen/           a module crate of Rust: Cargo.toml, regen.luna, src/
addons/tween/            a module from outside, laid out the same way
```

A module's `tsconfig.json` maps in `paths` only the declarations of `luna` and the modules it requires, so `tsc` refuses an import that the load would refuse too; the module's own name maps to its own source, for its tests. `luna-module build` writes the declarations to `.luna-cache/types/` from the modules that load; then `tsc -b` (or `tsc -b --watch`) at the root builds every TypeScript module, and the game runs. `.luna-cache/` and each `js/` are not committed. The scan of the project skips `node_modules/`, and `build/` in the project root and in a module's directory; a pack carries a module's `.js` files, never its `.ts` or `.d.ts`. A module only tools use (an editor's, a build's) says `tooling = true` in its manifest: packs leave it out, and refuse a module they carry that requires it. `crates/luna/tests/sample-game/` is such a game, built with the pinned `tsc` by `crates/luna/tests/game_layout.rs`.

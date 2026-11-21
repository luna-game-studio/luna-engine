# Compiled scripts: TypeScript modules compiled to Rust per function, and modules of Rust and TypeScript

> **Current compiled form (ADR 0057).** `luna-js2rs` accepts JavaScript as tools emit it and generates Rust that links `luna-js-rt`. Games can link eligible functions compiled to Rust into the binary or use shared module libraries on native targets. Registration and fallback use V8 natively and the browser's engine on the web. Sections 18.3–18.7 record earlier designs. [ADR 0057](../adr/0057-extract-luna-js-and-restore-native-v8.md) · [Current K2](js-engine-slices/K2.md)

Resolves the design ticket #401 of map #396 (requirement R12, with R1.2, R3, R6 and R8.3). The nine decisions it turns into a design are those of #400; the evidence is the research of #397 ([engine contract](../research/script-language-engine-contract.md), "contract §n"), #398 ([prior art](../research/script-language-prior-art.md), "prior art §n") and #399 ([backends](../research/script-language-backends.md), "backends §n"), and the earlier [AOT research](../research/scripting-aot.md) ("AOT §n") whose prototype B (`research/scripting-aot/ts2rs`) the compiler grows from. Written against [`scripting.md`](scripting.md) as built (S1–S13), [`modules.md`](modules.md) (ABI 2.5), [`paradigm.md`](paradigm.md) §2, §3.4, §9, §12 and ADRs 0022, 0023, 0024 and 0028. Decision records: ADR 0042, ADR 0043, ADR 0044. Slices: [`compiled-scripts-slices/`](compiled-scripts-slices/) (T1–T9, §17).

Today a script module is TypeScript that luna transforms with oxc and runs on QuickJS-NG, on V8 natively with the feature `v8`, or on the browser's engine. This document adds a second form of the same module: its TypeScript compiled to Rust at build time, function by function, linked into one crate with any Rust the module holds, and run beside the interpreter that keeps running whatever did not compile. V8 goes.

Files are shown in today's Luna File syntax (the project's `[module]` sections, the build report, the hot update). Map #406 replaces that syntax with a well-known format; these files take whatever it settles, with the same fields.

*Superseded by ADR 0045 and ADR 0046* ([`luna-files.md`](luna-files.md)): the project's `[module <name>]` sections are `[module."<name>"]` tables of `luna.toml` whose `path` names the module's directory (§6 there); a manifest is `module.toml`, with `script = "<entry>.ts"` for a script or mixed module, read by `luna_js2rs::build("module.toml")` (§7); provided tables are declared with `api()` in TypeScript and `luna_abi::api!` in Rust instead of `api/<table>.luna` (§9); the build report is `report.json`, the hot update and contract files JSON (§10); module docs are Markdown operations and declaration docs (§8). The fields are those shown here.

*Revised by ADR 0050–0053* ([`js-engine.md`](js-engine.md), #461): the compiler reads JavaScript as tools emit it, of which TypeScript stripped by luna's transform is one source, so "TypeScript" below means the JavaScript the runtime loads; the interpreter is `luna-js`, luna's own engine, natively and for sandboxed code on the web, where this document says QuickJS-NG, from the switch on; V8 is removed by that design's first slice; compile on save (§8) gives way to the typed tier, and the signed hot update (§10) is not built. §18 holds the revision and what happens to T4–T9. *As built by its Q2* (#495), QuickJS-NG is removed: what this document says of it is history.

## 0. The design in ten points

1. **One module, two forms.** A script module (`build = "script"`, hosted by `luna.script`) runs **interpreted** (its source on QuickJS-NG or the browser's engine, as today) or **compiled** (the same source plus a **module library**: one Rust crate built from it). Manifest, contract, tests, faults and reload are the same; the project says which form each build uses (§7).
2. **The unit is the function.** The compiler `luna-js2rs` compiles every function it can type completely; every other function of the module stays interpreted, in the module's own interpreter context. Registration code (top level and `load`) is always interpreted. At load, `luna.script` links a module's library only when the loaded module has the **fingerprint** of the module the library was built from; any edit of any file leaves the whole library stale until it is built again, and the typed tier covers the gap while developing (§2, §4.1, §18.8).
3. **Types come from luna.** Component layouts, channel records, API descriptions, capability argument schemas and `luna.d.ts`, plus proofs (literals; integers below 2^53; int32 from bit operators; `f32` from `Math.fround`). Annotations are never trusted: `any`, `as`, `!` and unchecked indexing keep a function interpreted unless luna's declarations prove them. `eval` of a string, `new Function` and `with` are rejected with a position in every form (§2.2).
4. **Every fallback is reported** with its reason and position: in the build report, as a cargo warning per function, and in `script.describe` and `script.list` (§2.4, §12).
5. **Typed IR to Rust with JavaScript's meaning.** Every operator Rust spells differently goes through the runtime crate `luna-js-rt` (ToInt32, `Math.round`, `min`/`max`, Number-to-string, an insertion-ordered map); every transcendental is `libm`; operands are evaluated in source order; every fallible site returns `Result<_, Fault>` and names `file:line:column`; nothing panics (§3).
6. **Boundaries copy, by type.** Interpreted code enters a compiled function through its **checked entry** (arguments that are not the compiled types run the interpreted body instead); compiled code calls compiled code directly (**typed entry**) and interpreted code through a **trampoline**. Records, arrays and maps live in a per-call arena; a captured `let` that compiled code writes is a luna-owned **module cell**. Compiled code holds no reference into QuickJS-NG's heap (§4).
7. **One host table.** A module library speaks the C ABI (2.6) through the table every hot module gets; `luna-app` serves it for its own hot modules and for `luna.script`'s calls through one trait, so a binary that links many modules has one table (§5).
8. **A mixed module is one crate.** Hand-written Rust and the Rust generated from TypeScript under one `luna_module!`: one manifest, one contract (either part declares into it, from one layout description), calls both ways, re-entry inside the module, one fault scope, one reload (§6).
9. **Projects list their modules.** `project.luna` names each of the game's modules with its form per build; `luna-module build` builds each compiled module as its own shared library natively and links them into the one wasm module on the web, registered before the scripts that need them; types come from contract files at build time. In development, **compile on save**: the new source runs interpreted at once and the rebuilt library is linked when it lands; V8 is removed. A shipped compiled module takes a signed **hot update** of its source: changed functions run interpreted (§7–§10).
10. **Equal, and checked.** Every module test runs interpreted and compiled with equal snapshot hashes, events and faults; every interpreted run of a module that ships compiled uses `luna.math`; a differential fuzzer and a test262 subset cover the admitted constructs; gates are calibrated on the test machine (Intel Core i5-14490F, Intel Arc B580) (§11, §14).

## 1. Concepts

| Concept | Meaning | Where |
|---|---|---|
| Interpreted form | The module's source alone, run by its interpreter context | QuickJS-NG; the browser's engine on the web |
| Compiled form | The source plus its module library; linked functions run as Rust | `luna.script` |
| Module library | The module's one Rust crate (`cdylib` natively, `rlib` linked on the web): Rust generated from its TypeScript, and its hand-written Rust if any | `luna_module!` |
| Mixed module | A module whose crate also holds hand-written Rust | §6 |
| Function key | A function's stable name: `combat.ts#load/system[game.combat.track].run`, `turret.ts#turret` | `luna-js2rs::front` |
| Fingerprint | One per module: 64-bit FNV-1a of the compiler's version, the module's name, every byte of its files (paths and texts, in the order of the paths) and the contract modules it is typed against | `luna_js2rs::fingerprint`, in the library's description |
| Link | At load: every function of the library runs compiled when the loaded module's fingerprint is the library's; else none does | `luna.script` |
| Fallback | A function that runs interpreted in the compiled form, with its reason | build report, `script.describe` |
| Checked entry | How interpreted code calls a linked function: the arguments are converted and checked, and on a mismatch the interpreted body runs | load-time transform |
| Typed entry | A compiled function called from compiled code: a Rust call | emitted code |
| Trampoline | A compiled call into an interpreted function, nested in the current call | host function `call_script` |
| Capture record | The `load` locals and handles a compiled callback reads, encoded by type when it is registered | `luna.script` |
| Module cell | A captured binding that compiled code reads and anything writes after it is initialised: a typed slot in a luna-owned block, reset by reload | §4.5 |
| Build id | Hash of a library's description and Rust; a hot update names it | the library's description |
| Hot update | A signed set of changed sources for one build of a module | §10 |

## 2. The compiled subset, typing and fallbacks

### 2.1 What compiles, by slice

Anything not listed runs interpreted, reported. The subset grows by slice; nothing in it changes what a module means.

| Construct | Compiles from | Notes |
|---|---|---|
| numbers, booleans, `const`/`let` locals, `if`, `for`, `while`, `do`, `break`, `continue`, `return`, `?:`, `&&`, `\|\|`, `??`, optional chaining on luna results | T2 | numbers are f64 with refinements (§2.2) |
| views (`chunk.read`/`write`), `chunk.len`/`dt`/`step`/`entity`, `chunk.get`, `cx.registry.get`, `chunk.events` and its accessors, `chunk.blob` | T2 | columns as typed slices; rows in range by construction |
| `commands.*`, `chunk.send`, `cx.send` with record literals | T2 | encoded by the layout |
| API calls through `api.use` wrappers; API entries and capability handlers whose input and output are records of scalars | T2 | typed by the API description and the capability's `args` |
| `Math.*` (all of it, transcendentals through `libm`), `Number.isInteger` and the Number constants | T2 | §3.2 |
| helpers: module functions called with scalars and records that are not mutated | T2 | monomorphic; §2.2 |
| message strings: string and template literals whose only use is a `throw new Status(…)`, `Error`, `RangeError`, `TypeError` or a log | T2 | Number-to-string from the runtime crate |
| records that are mutated or aliased, object spread of a known shape, arrays of one element type (`[]`, `new Array(n).fill(x)`, index, `length`, `push`, `pop`, `slice`, `splice`, `indexOf`, `includes`, `for … of`), `Map` (`get`, `set`, `has`, `delete`, `size`, `for … of`, insertion order) | T4 | per-call arena (§4.4) |
| closures over `load` locals and handles (by value); captured `let`s as module cells; `try`/`catch` whose binding is unused or only rethrown, `finally` | T4 | §4.5, §3.4 |
| strings as values (UTF-16), `catch (e)` reading `e`, `Set`, `JSON`, classes, generators, `async`, `sort` with a comparator, checks emitted in both forms for `as`, `!` and indexing | later | each a ticket of its own (§15) |
| `eval` of a string, `new Function`, `with` | never | rejected with a position in every form (§2.3) |

With T4, every callback and helper of luna's example modules (`counter`, `orbit`, `spin`, `turret`, `game.combat`) compiles; their registration code stays interpreted by rule (§16, precision 3).

### 2.2 Typing

**Sources of types** (decision 2; never annotations alone):

| Source | Gives |
|---|---|
| `luna.d.ts` (the runtime's API) | `Chunk`, views, `Events`, `Commands`, contexts, `Math`, `Status` |
| the module's literals (`component(…)`, `channel(…)`, system descriptors) | layouts, access lists, which views a `run` gets |
| contract files of the modules it requires (§7.3) | their components, channels and API descriptions |
| `api/<table>.luna` beside the manifest (after ADR 0046, the module's `api()` declarations, [`luna-files.md`](luna-files.md) §9.3) | the provided entries' input and output records, `chunk` or `exclusive` |
| a capability's `args` | the handler's argument record (the host has checked it against the schema before the call) |
| proofs | refinements below |

**The lattice.** Every JavaScript number is an `f64`; the typer proves refinements, and the emitter may use a narrower Rust type wherever the refinement makes the results bit-identical:

| Type | Proof | Rust |
|---|---|---|
| `num` | any number | `f64` |
| `int53` | integer literal; `+ - *` of `int53` with a bound below 2^53; loop indices from 0 by 1 below a length; `Math.floor`/`ceil`/`trunc`/`round` of a finite value; a `u32`/`i32`/`u16`/… field | `i64` or `usize`, else `f64` |
| `int32`, `uint32` | `\| & ^ << >>` and `>>>`, `Math.imul`, `Math.clz32` | `i32`, `u32` with `wrapping_*` |
| `f32` | `Math.fround(x)`; an `f32` field | `f32` where every use rounds again (Roux's double-rounding result, backends §2.2), else `f64` |
| `bool`, `entity`, `symbol` | luna's declarations; an entity is its number, a symbol its id | `bool`, `f64`, `u32` |
| handle | a top-level or `load` constant from `component`, `channel`, `blob`, `api.use` | `u32` id in the capture record |
| view, events, chunk, context | luna's declarations | slices and the call |
| record of shape S | layout values, literals, spreads of known shapes | a struct; by value or in the arena (§4.4) |
| `T \| undefined` | `chunk.get`, `Map.get`, optional fields | `Option<T>` |

**Helpers and exports.** A module function's parameter types come from its callers: when every caller passes the same types it is compiled for them (one instance); when callers disagree it is interpreted (reason `polymorphic`). A function exported to the module's Rust part is typed by its annotations, which become a contract checked at that boundary in both forms (§6.2). *Amended by ADR 0055:* by the Rust part's declaration of it (§18.9).

**What annotations do.** They are erased, as today. An annotation that disagrees with luna's type is a warning (`shop.ts:47:13: 'h' is annotated string, luna says Health | undefined`), since it is almost always a bug; it never changes the type. *Amended by ADR 0055:* the compiler reads JavaScript only, so there are no annotations and no such warning (§18.9).

**Unsound constructs.** *Amended by ADR 0055:* `any`, `as` and `!` are TypeScript's and never reach the compiler; an index the typer cannot prove stays. `any`, `as`, `!` and an index the typer cannot prove keep the function interpreted, unless luna's declarations prove the claim: `cx.commands!` in an entry its API description marks `exclusive`, where `commands` always exists (turret's `reload`), compiles with no check.

### 2.3 Rejected in every form

`eval` called with a string, `new Function(…)` and `Function(…)` fail the load of the module, interpreted or compiled, with their position (`shop.ts:31:9: eval of a string is not allowed in a script module`); the same check runs in the compiler. `with` is a syntax error already: script files are ES modules, so strict. Today `eval` and `Function` are pruned globals that throw only when the line runs; a module that names them in a dead branch now fails to load.

### 2.4 Fallbacks and reports

Each function of a compiled module is `compiled`, `interpreted` (with a reason) or, at run time, `stale` (compiled by a library whose fingerprint is not the loaded module's: every function of such a library is stale). Reasons are a closed list, each with a detail:

| Reason | Example detail |
|---|---|
| `construct` | `uses a class` / `builds a string with +` / `is a generator` (named per construct, until its slice) |
| `unsound` | `casts with 'as' at shop.ts:52:20` |
| `polymorphic` | `called with number at :40 and string at :71` |
| `untyped_result` | `uses the result of 'format', which runs interpreted` |
| `capture` | `captures 'names', a string[]` |
| `parallel_cell` | `a parallel system writes module cell 'count'` |

- **The build report** is a Luna File, `report.luna`, written by `luna-js2rs` into `OUT_DIR` and copied by `luna-module build` to `.luna-cache/modules/<module>/report.luna`:

```luna
[report game.combat]
build = "9f3c2a71d04e5b18"
compiled = 0
interpreted = 2

[function "load/system[game.combat.track].run"]
at = "combat.ts:42:5"
form = interpreted
reason = construct
detail = "uses Map, which does not compile yet"

[function "load/system[game.combat.apply_damage].run"]
at = "combat.ts:78:5"
form = interpreted
reason = construct
detail = "uses Map, which does not compile yet"
```

(`game.combat` as T2 builds it; from T4 both are `compiled`).

- **Warnings.** `build.rs` prints one `cargo:warning=` per fallback: `shop.ts:90:1 'describe' runs interpreted: builds a string with + (strings compile later)`.
- **At run time** `script.describe` of a module lists every function with key, position, form and reason; `script.list` gives per module `form`, `compiled`, `interpreted`, `stale`, `build` and the last build error (§12).

## 3. The compiler, the emitter and the runtime crate

### 3.1 Pipeline

`luna-js2rs` (build time only; nothing of it ships except `front`):

1. **front** (`luna_js2rs::front`, also used by `luna.script` at load): oxc parse and semantic analysis of the module's files in `Program::build`'s order, and function keys. The module's fingerprint is `luna_js2rs::fingerprint`.
2. **declarations**: `luna.d.ts`'s built-ins, the module's literals, the contract files of its requirements (§7.3), its `api/` descriptions and, for a mixed module, its Rust part's `layout!`s and `src/script.rs` (§6).
3. **checker and typer**: the subset of §2.1, the lattice of §2.2, reasons for every function that does not type.
4. **typed IR**: per function, typed locals and blocks; every value carries its type, every fallible operation its site (file, offset from the function's start); calls are host operations, API entries, typed entries or trampolines; evaluation order is explicit.
5. **emitter**: one Rust function per compiled TypeScript function, the generated layout structs, the dispatch tables, the site table and the library's description (§5.3), written to `OUT_DIR/luna_compiled.rs`.
6. **report** (§2.4).

`luna_js2rs::build("combat.luna")` in a crate's `build.rs` runs it and prints `cargo:rerun-if-changed` for every file it read.

### 3.2 JavaScript semantics in Rust

From backends §3.2, each row checked there against node and rustc; the emitted form is what `luna-js-rt` provides:

| Construct | JavaScript | Rust's own meaning | Emitted |
|---|---|---|---|
| `x \| 0`, `>>`, `Int32Array` store | ToInt32: modulo 2^32, NaN and ±∞ to 0 | `as i32` saturates | `rt::to_int32(x)`, `rt::to_uint32(x)`, then `wrapping_*`; shift counts `& 31` |
| `Math.round` | ties toward +∞; `Math.round(-0.5)` is −0 | `f64::round` ties away from zero | `rt::js_round(x)` |
| `Math.min`, `Math.max` | NaN if any is NaN; +0 > −0 | `f64::min(NaN, 1.0)` is 1 | `rt::min(a, b)`, `rt::max(a, b)` (n-ary as a fold in source order) |
| `Math.sin`, `exp`, `pow`, `**`, … | implementation-approximated | the platform's libm natively, `libm` on wasm32 | `libm::sin(x)` everywhere (§3.3) |
| `+ - * /`, `%`, `Math.sqrt`, comparisons | binary64, never fused | the same | plain operators on `f64`; never `mul_add`; `%` is `f64 %` (fmod), never integer `/` or `%` |
| `f32` element store | roundTiesToEven | `as f32`, the same | `x as f32`; in `platform` modules NaN canonicalised on store, on both sides |
| `String(n)`, template literals | Number::toString: `"1e+21"` | `Display`: `1000000000000000000000` | `rt::num_to_string(x)` (shortest round-trip digits in ECMA-262's layout) |
| `a[i] += f()` | `a[i]` read first, then `f()` | the right side first for primitives | temporaries in source order |
| typed-array or array index out of range | read `undefined`, write ignored (arrays grow) | panic | rows of a chunk loop proven in range; else `get`/`get_mut` and JavaScript's result |
| integer arithmetic | never overflows (f64) | panics in debug | refinements only where proven; `wrapping_*` for int32 |
| `Map` iteration | insertion order | `HashMap` unordered | `rt::JsMap` (insertion-ordered; deleted entries skipped by live iterators, as ECMA-262's `Map` iterators do) |
| `[3, 10].sort()` | compares as strings | numeric | `sort` without a comparator stays interpreted until strings |
| strings | UTF-16 code units | UTF-8 | messages only until strings compile (later); then `rt::JsString` over `u16` |

### 3.3 Transcendentals: `libm` and `luna.math`

Generated Rust calls `libm` 0.2.16 for every transcendental, natively and in wasm32 (one implementation, backends §3.3). Every interpreted run of a module that also ships compiled uses `luna.math` for `Math`'s transcendentals, a line-by-line port of the same `libm` (`crates/luna-script/src/runtime/math.js`), not only `platform` modules: in tests, in development, in fallbacks and in hot updates. **"Ships compiled"** is: the project gives the module `form = compiled` in any build (§7.1), or the module is loaded with a library. In such a module `**` and `**=` are rewritten by the transform to `Math.pow` (luna.math's), where a `platform` module still refuses them with a position (scripting §6.10), since the rewrite changes no result in a module whose `Math.pow` is `libm`'s.

### 3.4 Faults and errors

- **Sites.** The emitter numbers every fallible site and writes `SITES: [(file, offset)]`, the offset from the start of the function's text. At a fault the host adds the function's start in the loaded file and names `file:line:column` from that file's line table, so a function that moved keeps correct positions without a rebuild.
- **Compiled code returns `Result<T, rt::Fault>`.** `throw new Status("INVALID", msg)` becomes `Err(cx.status(site, INVALID, msg))`; any other `throw`, a failing host call or a failed entity check becomes `Err(cx.throw(site, kind, msg))`. Before returning, the entry calls the host function `fail(run, status, site, msg)` (§5.2), and the host makes the same fault or caller status as the interpreted runtime, with the same message and position. The JavaScript stack, which an interpreted fault adds, is the one difference (§11.1).
- **`try`/`catch`** (T4) compiles to a `match` on the `Result` of the block; `finally` runs on both paths. A `catch` whose binding is read stays interpreted until strings compile (it would read `e.message`).
- **Panics.** The emitter is panic-free by construction (no `unwrap`, no unchecked index, no integer division, no `as` that saturates), and the fuzzer checks it (§11.2). A panic left in the runtime crate is caught by `rt::guard` at the entry point natively and faults the module with `PANIC`; on wasm32, which aborts, it ends the instance (backends §2.6).
- **Debugging.** Emitted Rust carries each TypeScript line as a comment above its statements; a native debugger shows both. Stepping through TypeScript is the interpreted form's.

### 3.5 What the emitter writes

`counter.ts`'s fixed-stage system (`examples/demo/assets/modules/counter/counter.ts`):

```ts
run(chunk: Chunk) {
  const gain = chunk.get(input, Gain)?.value ?? 1;
  const c = chunk.read(Counter), s = chunk.write(Scaled);
  for (let i = 0; i < chunk.len; i++) {
    const v = c.value(i) * gain;
    if (v > 0xffffffff) throw new RangeError(`counter ${chunk.entity(i)} times ${gain} overflows u32`);
    if (s.value(i) !== v) s.setValue(i, v);
  }
},
```

becomes (in `OUT_DIR/luna_compiled.rs`; `Counter`, `Scaled` and `Gain` are the `#[repr(C)]` structs generated from the `component(…)` literals):

```rust
/// counter.ts:40 `load/system[example.counter_js.scale].run`
fn f2(cx: &mut rt::Call, chunk: &rt::Chunk, cap: &Captures2) -> Result<(), rt::Fault> {
    // const gain = chunk.get(input, Gain)?.value ?? 1;
    let gain = match cx.read::<Gain>(0, cap.input, cap.gain)? {
        Some(r) => r.value as f64,
        None => 1.0,
    };
    // const c = chunk.read(Counter), s = chunk.write(Scaled);
    let c = chunk.column::<Counter>(0);
    let s = chunk.column_mut::<Scaled>(1);
    for i in 0..chunk.len() {
        // const v = c.value(i) * gain;
        let v = c[i].value as f64 * gain;
        // if (v > 0xffffffff) throw new RangeError(`counter ${chunk.entity(i)} times ${gain} overflows u32`);
        if v > 4294967295.0 {
            let m = format!("counter {} times {} overflows u32",
                rt::num_to_string(chunk.entity(i)), rt::num_to_string(gain));
            return Err(cx.throw(1, rt::Throw::RangeError, m));
        }
        // if (s.value(i) !== v) s.setValue(i, v);
        if s[i].value as f64 != v {
            s[i].value = rt::to_uint32(v);
            chunk.mark(i);
        }
    }
    Ok(())
}
```

`v` stays `f64`: `u32 * u32` is not proven below 2^53, and JavaScript rounds it there. The store goes through `to_uint32` as a typed-array store does; the typer drops it where it proves the range. `chunk.mark` is the `writeMarked` term's mark, as the setter makes it.

### 3.6 As built (T2)

- **The report is `report.json`** (ADR 0045), not `report.luna`: `{module, build, compiled, interpreted, functions: [{key, at, form, reason?, detail?}]}`, written beside the generated crate by `luna_js2rs::testing::build` and beside `luna_compiled.rs` by `luna_js2rs::build`. A function that runs interpreted warns once, `file:line:column 'path' runs interpreted: detail` (`load`, which always does, does not); a disagreeing annotation warns `file:line:column: 'name' is annotated T, luna says U`.
- **Builds.** `luna_js2rs::build(manifest)` in `build.rs` reads the manifest's `[module <name>]`, its entry (the `.ts` or `.js` file of the manifest's stem) and every file reached by relative imports, and types them against their own declarations only: contract modules and `api/` descriptions come with T6's contract files, so code using them runs interpreted there. `luna_js2rs::testing::build(module, manifest)` takes the `luna_js2rs::Module` (files in the program's order, contract modules, provided tables' descriptions), not a directory: `luna_script::testing::build_library(make_app, dir)` gathers it from the running App (the contract modules the files import, the tables the module provides) and calls it. The crate is `luna-compiled-<module>` under `target/compiled-modules/<module>/` with the workspace's lock file and dev profile, built in release by a release test build.
- **The emitted file** is `#[allow(…)] mod luna_compiled { … }` followed by `pub const COMPILED`, so a crate can `include!` it (an included file may not hold inner attributes). The allowed lints are those TypeScript that compiles can trigger (names, unused bindings and labels, unreachable code after a `throw`); `rustc` warns on anything else, and a test builds the emitted crate warning-free. Layouts are `repr(C)` structs with their padding as byte-array fields, `rt::Plain` (every byte a value), size-checked at compile time; a record literal starts from the layout's defaults (sends, spawns, inserts) or zeros (API inputs and outputs). Literals are written in the type they convert to (`1_i32`).
- **Numbers.** `int53` carries a bound; `+`, `-` and `*` of bounded integers stay `int53` while the bound stays below 2^53, `/` and `%` give `num`. A loop index is `usize` only in `for (let i = 0; i < chunk.len; i++)` (or `i += 1`) whose body never assigns `i`; any other row is `unsound`. `f32` arithmetic is emitted only for `Math.fround(a op b)` of `f32` operands, where one rounding gives the same bits; any other `Math.fround` rounds the `f64` result. Stores convert as typed arrays do (`rt::to_uint8` … `to_uint32`, `as f32`), never by `as` to an integer.
- **Names.** A local is `l_` and its name escaped (`_` as `__`, `$` as `_S`); a field or capture is its escaped name, with `_` after a Rust keyword. Escaping keeps distinct names distinct (`v$` and `vS` are `l_v_S` and `l_vS`), and no name the emitted code makes up starts with `l_`, so a TypeScript local named `t0`, `f0_clamp`, `Some` or `cap` shadows nothing.
- **Narrowing.** `if (x === undefined) <leaves>` and `x == null` narrow an optional value to defined after the `if`. `if (!x) <leaves>` does so for an optional record; for an optional number or boolean it also tests that the value is truthy (`x.filter(…)` in Rust), since `!0`, `!NaN` and `!false` hold.
- **The context's borrows.** Every host call and helper call takes `cx` mutably, so a call whose operand calls one too (`lerp(a, b, clamp(t, 0, 1))`, `chunk.send(Hit, { at: clamp(s, 0, 1) })`, `f(chunk.get(e, P)?.x ?? 0)`) binds each of its operands to a temporary first, in source order, which keeps the evaluation order.
- **Entity arguments** of host calls (`chunk.get`, `cx.registry.get`, `insert`, `remove`, `despawn`, `attach`, `detach`) are checked as the interpreted call checks them, a whole number above 0 and below 2^53, and anything else fails the call with `INVALID "<x> is not an entity"` (`e + 0.5`, `NaN`, `-1`, `0`); only a store into an entity field wraps the number as a typed array does.
- **Records as results.** A handler that returns a component or an API record (`return cx.registry.get(e, Pose)` after narrowing) writes it field by field as the description's `record` describes it: an entity as its number, `f32` widened, as the interpreter reads them. One with an array or a 64-bit field runs interpreted (`construct`): the boundary has no arrays, and the interpreter's BigInt does not become JSON.
- **Recursion.** The compiler follows calls through bindings it can prove stable. Recursive helpers compile when the return types and captures settle and the compiler checks every call and return again. The generated code bounds its recursion and calls into JavaScript and reports exhaustion at a source position. JavaScript in V8 and in the browser uses that engine's own stack limit.
- **Not compiled yet** (reason `construct`, each a later slice): `chunk.events` and `chunk.blob` (no example module uses them; T4 with arrays), strings outside a `throw`'s message (so a `console` log keeps its function interpreted), `switch`, `try`, `for … of`, closures, arrays and spread. An API call's output is a copy in compiled code where the wrapper hands every call of an entry the same object, so a function calls each entry at most once and calls no module function besides; inputs are object literals. Optional chaining reads one field of an optional record.
- **API entries compile.** The description gains the kind `api_entry` (`params: ["cx"]`, `result: "void"`): the host passes the context's slot and the input record's bytes and takes the output record's bytes. The transform tags them as methods (`__luna_methods`); `api.provide` hands the tags to `raw.provide_api`, and `Host::serve` runs a linked entry from the library. `api.use`'s wrappers are captured by their handle, which `luna.js` keeps per wrapper. `HostScope` gains `api_call`, `attach` and `detach` for compiled calls.
- **Helpers** are typed by every call luna typed, from a compiled caller or not (a caller interpreted for another reason still passes the types luna gave its arguments), joined: numbers to `num`, an `exclusive` entry's context with a `chunk` entry's to the `chunk` one. A helper no typed call reaches runs interpreted (`construct`). A helper that takes or returns a record has no checked entry (records do not cross T1's entries) and is reached from compiled code only. A trampoline target is called with one signature: the description names an interpreted function once, so a second call with other argument types keeps its caller interpreted.
- **`as` and `!`.** `as any` and `as unknown` are `unsound`; `as T` that agrees with luna's type, and `as const`, change nothing. `!` is `unsound` unless luna proves it: `cx.commands!` in an `exclusive` entry, or a value luna knows is never undefined.
- **`eval` and `Function`** of the globals (a module's own binding of that name is not) fail the build and the load with `file:line:column`, in every program `Program::build` reads: modules, test files and `script.eval`'s code, compiled or not. That is acceptable because the runtime prunes both globals on every backend before any module code runs, so such a call could never succeed in any program: the refusal only moves the error from the call to the load, with the call's position, before a `script.eval` snippet has run half its effects. The one program that loaded before and does not now names them only on a path that never runs.
- **Ships compiled** is "a library is named for the module" (`add_library`, or the check below) until the project's `form` (§7.1). `**=` becomes `Math.pow` for a variable or a property of one; any other target is a load error in such a module.
- **`check_script_module`** runs every interpreted check and test with `luna.math` (on every backend), builds the library, runs `check_module`, `check_docs` and `check_capabilities` with it on QuickJS-NG, and runs each test on QuickJS-NG in both forms, comparing its result (the message and the first position), the hash of the Registry's snapshot with its channels (the events) without the host's own blobs, and the module's state. The library is linked through a thread-local the check sets, not the `LIBRARIES` blob, since `make_app` loads the module. `turret` gained `turret.test.ts` (its `aim`, `state` and `reload` through the API), so its comparison compares something.
- **Tests.** `operands_are_evaluated_in_source_order` checks `a += f(a)` on a local and `p.setY(i, p.y(i) + g(a) - f(a))` on a view, since `a[i] += f()` needs arrays (T4). `a_module_that_ships_compiled_uses_luna_math_in_its_interpreted_runs` checks `Math.sin === math.sin` in a fixture module with a library named and without one, besides `spin`'s equal hashes. Declarations name each table's entries `<Name>Entries` and extend `ApiTables` with `declare module "luna" { interface ApiTables { "<table>": <Name>Entries } }`.

## 4. Entries, trampolines, cells and the boundary

### 4.1 Loading a compiled module

`ScriptModule::load` (scripting §4.2) gains steps 2–4 and 6:

1. Read and transform the files (`Program::build`), and compute the functions' keys with `luna_js2rs::front` and the module's fingerprint with `luna_js2rs::fingerprint`.
2. Open the module's library: natively a shadow copy of the file the project names (§7.4) through `luna-app`'s loader; on the web the `LinkedModule` registered under the module's name (§7.5). Read its description (`luna_module_compiled`, §5.3). A sandboxed module (`TRUST_NONE`) never opens one: compiled code is trusted native code (ADR 0028); it runs interpreted with a warning.
3. **Link**: when the module's fingerprint is the library's, every function of the library is linked by its key; when it is not, none is, and every function the library compiled is `stale`. A library built by another `luna-js2rs` major, or for another module, or typed against other layouts, links nothing either (`script.list` says why).
4. Rewrite the transformed JavaScript: a checked entry in every linked function that interpreted code may call (§4.2), the module's cells (§4.5), and a tag on every linked callback literal.
5. For a mixed module, the Rust part's `load` (§6.4).
6. Evaluate the files and run `load()` on the interpreter. `system()`, `capability()` and `api.provide()` find the tag of a linked callback and register its compiled body with its capture record; the rest register as today.

The tag, as the transform writes it for `counter.ts`'s system:

```js
run: __luna_compiled("counter.ts#load/system[example.counter_js.scale].run",
  function run(chunk) { /* the interpreted body, unchanged */ }, () => [input, Gain]),
```

The thunk lists the free bindings the compiled body reads; `system()` calls it once and the host encodes the values by type into the capture record (`input` as an entity, `Gain` as its component id). An unlinked tag is the function itself.

### 4.2 Checked entries

A linked function that interpreted code may call (a helper, an export, an API entry or handler called directly) gets a checked entry:

```js
function turret(cx, e) {
  const r = __luna_enter(4, cx, e);   // the compiled body, or __luna_miss
  if (r !== __luna_miss) return r;
  const t = cx.registry.get(e, Turret);
  if (!t) throw new Status("NOT_FOUND", `entity ${e} is not a turret`);
  return t;
}
```

`__luna_enter` is a raw function: it encodes the arguments by the compiled signature (§4.3), calls `luna_module_call` and decodes the result. When an argument is not of the compiled type (a string where an entity is compiled, a record without a field) it returns `__luna_miss` and the interpreted body runs, which gives exactly the reference behaviour, coercion or throw (§16, correction 1). A function that mutates or returns a record, array or map it received has no checked entry: a copy would hide the mutation from the caller; interpreted callers run its interpreted body, compiled callers its typed entry.

Contexts, chunks and views cross from interpreted to compiled code as the slot of the current call's object, never back.

### 4.3 The boundary encoding

Arguments and results cross as bytes laid out by the callee's luna signature, little-endian, in parameter order:

| luna type | Bytes | Decoded on the interpreted side as |
|---|---|---|
| number (every refinement), entity, symbol | `f64` | number |
| boolean | `u8` 0 or 1 | boolean |
| handle | `u32` id | the module's handle object |
| `T \| undefined` | `u8` presence, then `T` | `undefined` or `T` |
| record of shape S | its fields in shape order, each by its type | a fresh object |
| array of T | `u32` length, then the elements | a fresh array |
| `Map<K, V>` | `u32` count, then pairs in insertion order | a fresh `Map` |
| message string | `u32` length, then UTF-8 | a string |
| context, chunk, view | `u32` slot of the current call | only interpreted to compiled |

Capability handlers take their arguments as JSON from the invoke; the host decodes them by the handler's argument record into this encoding, and turns a compiled result back into the `serde_json::Value` that `JSON.stringify` of the same object would have parsed to (an integral `f64` below 2^53 as an integer), so agents see one result in both forms. API entries keep their input and output layouts (`api/<table>.luna`).

### 4.4 Memory in compiled code

- **Scalars** are values. **Records that are never mutated or compared by identity** are plain structs by value (T2).
- **Records, arrays and maps that are mutated or aliased** live in a per-call arena (`rt::Heap`) and are referenced by index (`rt::Ref<T>`), because a JavaScript object is a reference: `combat.ts` stores `h` in `hurt` and then writes `h.current`, which must reach the map's copy. The arena is reset when the outermost call returns; a value that must outlive the call goes to the Registry (insert, send, a blob) or to a module cell (§4.5). No collector is needed.
- **Nothing points into the interpreter.** Every crossing copies (§4.3); compiled code never holds a QuickJS-NG `JSValue` or reads its structures (prior art §7.2.2). On the web, values cross between the script realm and the wasm module the same way.

`combat.ts`'s `apply_damage`, the inner loop, as T4 emits it:

```rust
// const h = hurt.get(target) ?? chunk.get(target, Health);
let h = match cx.heap.map(hurt).get(target) {
    Some(h) => Some(h),
    None => cx.read_rec::<Health>(7, target, cap.health)?,  // a fresh record in the arena
};
// if (!h) continue;
let Some(h) = h else { continue };
// hurt.set(target, h);
cx.heap.map_mut(hurt).set(target, h);
// h.current = Math.max(0, Math.fround(h.current - amount));
let cur = ((cx.heap[h].current as f32) - amount) as f64;   // f32 arithmetic, the bits of fround
cx.heap[h].current = rt::max(0.0, cur);
// chunk.send(HitEvent, { target, source, amount, health: h.current });
cx.send(8, cap.hit_event, &HitEvent {
    target: rt::entity(8, target)?, source: rt::entity(8, source)?,
    amount, health: cx.heap[h].current as f32,
})?;
```

### 4.5 Captures and module cells

- **Captures are by value.** A compiled callback may read `load` locals and module constants of luna types: numbers, booleans, entities, symbols, handles, records of those. Their values are taken once, when the callback is registered (§4.1); a callback that captures anything else is interpreted (`capture`).
- **A module cell** is a captured binding that compiled code reads and that anything writes after its initialisation: `combat.ts`'s channel cursors `triggers` and `fired`. Cells are typed scalars (records later) in one luna-owned block per load of the module: compiled code reaches it through the host function `cells`, the interpreter through a typed array over the same bytes (an external `ArrayBuffer` on QuickJS-NG, a view over wasm memory rebuilt on growth in the browser). The transform rewrites the binding and its uses:

```js
// load(), with `track` linked
const __cells = __luna_cells();        // Float64Array over the module's cell block
__cells[0] = 0; __cells[1] = 0;        // let triggers = 0, fired = 0;
// …in the interpreted body of `track`, if it runs:
const ev = chunk.events(TriggerEvent, __cells[0]);
__cells[0] = ev.next;
```

```rust
// const ev = chunk.events(TriggerEvent, triggers); triggers = ev.next;
let cells = cx.cells::<Cells>();       // #[repr(C)] struct Cells { triggers: f64, fired: f64 }
let ev = cx.events::<TriggerEvent>(2, cap.trigger_event, cells.triggers)?;
cells.triggers = ev.next() as f64;
```

  The block is new on every load, so a reload resets cells as it resets module-level variables (scripting §5.9). A parallel system that writes a cell is interpreted (`parallel_cell`): each replica has its own module variables, which compiled code cannot reproduce, and the guide already forbids the write.

### 4.6 Trampolines, re-entry and threads

- **Trampoline.** Compiled code calls an interpreted function through the host function `call_script(run, function, args, out)`, nested in the current call: arguments by type, the result decoded only when the caller uses it. When the result is used the caller is interpreted (`untyped_result`), until checks are emitted in both forms (§15).
- **Re-entry.** One outermost call into a module takes the host's call lock and its scope; everything nested inside it (interpreted → compiled → interpreted, TypeScript → Rust → TypeScript) uses that scope. A call into another module that calls back into this one is `WRONG_PHASE`, as today.
- **Threads.** A compiled parallel system runs on the pool directly: the library has no state, captures are read-only, and each part gets its own scope and command buffer, merged in chunk order as the hot host does. Only interpreted parallel systems need replicas.

### 4.7 As built (T4)

- **The call heap holds references, not indices.** `rt::Heap` is the arena of one outermost call into the library: every dispatch entry makes one and drops it when it returns, and nothing is freed before. A value in it is a shared reference `&'h T` (`rt::Ref<'h, T>`), where §4.4 sketched an index into `cx.heap`: every host call and helper call takes `cx` mutably, so an index would borrow `cx` at each field read and each element, while a reference with interior mutability borrows nothing, and the lifetime `'h` every emitted function carries keeps it from outliving the heap. An object is a generated struct with a `Cell` per field, an array an `rt::JsArray<T>`, a map an `rt::JsMap<K, V>`. Each allocation has an address of its own, a value without a size too (it is boxed with a byte): `[{}, a, b].indexOf(b)` is 2. **What bounds it.** A call's heap lives until the outermost call ends, and nothing in it is freed before, reachable or not: it is bounded by what the call makes, not by bytes. Each array and map holds at most 2^24 elements (`LIMIT`), but the number of objects, arrays and maps is not counted, so a loop that makes an object per iteration keeps every one until the call returns, where QuickJS-NG's collector frees those nothing reaches; a call that makes more than the process can hold ends it as any Rust allocation failure does, where the interpreter would throw `out of memory`. No example module makes more than a few objects per row, and a system's call ends each step. Reading an element or the length of a record's array field (`t.v[i]`, `t.v.length`, where `t` is held by value) reads the record and makes no array; any other use of `t.v` makes one in the heap.
- **Identity analysis.** A record (a component read, an API output, an object literal) stays a struct by value unless a syntactic scan of its local's uses finds one that needs the object: a field written through it, an array field changed or kept, the record stored (`map.set`, `push`, an array or object literal), given another name, or passed to a module function whose parameter needs it (followed eight calls deep). Then it is made an object of the heap once, where it is declared. A container's elements and an object's fields are numbers as `f64`, booleans, objects, arrays and maps; a record put in one becomes an object.
- **Types without annotations.** `[]` and `new Map()` take their element, key and value types from their first use (`push`, `set`, an index write); a container never used so that its types are known keeps its function interpreted. No annotation is read, so the input may be JavaScript.
- **Arrays** are dense. `push`, `pop`, `slice`, `splice`, `fill`, `indexOf`, `includes`, `length`, `a[i]` (a value or `undefined`) and `for (const x of a)` compile; `includes` and `Map` keys use SameValueZero, `indexOf` `===`. A write `a[i] = v` compiles as the first statement of `if (i < a.length)` (`a` and `i` names or fields of names, `v` without a call; `a[i++] = v` too), where it cannot make a hole; any other index write is `unsound`. An array of `T | undefined` may be written past its end and reads `undefined` between. A key that is no index (`a[-1]`, `a[1.5]`) is kept beside the elements, as a property is. `new Array(n).fill(x)` is the one form of `new Array`; a length that is no array length throws the interpreter's `RangeError: invalid array length`, and both forms name the start of the `new` expression (the transform snaps the interpreter's position to it). The text is QuickJS-NG's, with the `at Array (native)` frame its stack starts with, natively and on the web alike, as every value compiled code prints is the reference interpreter's (§11.4, item 8). A trusted module interpreted on the web throws the browser's own: V8 says `RangeError: Invalid array length` at the same `new`, with no native frame. Nothing compares the two, as nothing compares the digits of item 8; the two texts become one when the reference is `luna-js` (§18.3). An array or map holds at most 2^24 elements; a longer one faults with `LIMIT`, where the interpreter would go on until its memory ends.
- **Map.** Keys are numbers and booleans (an entity is a number); `get`, `has`, `set`, `delete`, `size` and `for (const [k, v] of m)` compile, walking in insertion order and skipping an entry deleted on the way. `keys`, `values`, `entries`, `forEach` and `clear` run interpreted.
- **Records to the Registry.** `insert`, `spawn`, `send` and an API input take a record by value, an object of the heap, or an object literal with spreads of either. Only the fields the layout has are written. An array field takes the array's first elements; an element that is `undefined` is stored as the runtime's encoder stores it (an entity or boolean array field gets the element's index in its first place, floats a NaN, integers 0), which the tests of both forms hold equal.
- **Results.** A handler returns numbers, booleans, records of them and arrays of them. An array crosses as its length and its elements. A result longer than the host's buffer is kept by `rt::Writer`, which returns the length it needs; the host calls the library's function id `u32::MAX` with a buffer of that length. The ABI is unchanged.
- **Events.** `const ev = chunk.events(Channel, cursor)` reads once into `rt::Events<T>`. `ev.len`, `ev.next`, `ev.seq(i)`, `ev.step(i)`, `ev.resimulating(i)` and the record's field accessors compile where `i` is the variable of `for (let i = 0; i < ev.len; i++)` over the same `ev`, which its body never assigns; any other index is `unsound` (the number of one read's events proves nothing about another's, nor about the chunk's rows). The cursor is checked as the interpreted call checks it, after the system's declaration. `ev.payload` runs interpreted, as `chunk.blob` does; so does a call of a record field named `len`, `next` or `payload`, which the events' own property of that name hides in the interpreter.
- **Module cells reach the interpreter through two raw functions**, not a typed array over the block (§4.5): `__luna_cells` is a proxy whose reads and writes call `raw.cell_get` and `raw.cell_set`. An external `ArrayBuffer` over luna's block could be detached by script code while compiled code holds its address, and a view over wasm memory must be rebuilt at every growth; two host functions have neither problem and are the same on both backends. The block belongs to the module's host, so each load and each replica has its own, as each has the module's variables. The cost is a host call where interpreted code touches a cell: `load`'s initialiser, and functions that run interpreted. A write of a value that is no number throws `TypeError` there, where a `Float64Array` would store `NaN`; a variable would have kept the value, so neither is the interpreted form, and the throw is the one that shows.
- **Which bindings are cells.** A `let` of one name initialised to a number literal and assigned somewhere, declared at a file's top level (and not exported) or directly in `load` before every registration and every `return` of `load` (a callback registered before a `return` that skips the declaration reads an uninitialised binding, which throws `ReferenceError` interpreted, where a cell would read 0), every use of which is inside a keyed function and none of which is `({ name } = …)`. A cell holds numbers only, so every assignment to it, in compiled and interpreted functions alike, must store what luna's typer types as a number: the compiler types the right-hand side where the function around it compiled, and otherwise alone in that function, where a cell reads as a number and the function's own parameters and locals are unknown; an increment stores a number whatever it held. A binding assigned anything else (`last = (s.length > 5) as any` in a handler left interpreted, `[count] = a`) is no cell, and the functions that read it run interpreted (`capture`), as they did before cells: the interpreted write would otherwise throw where the variable keeps the value, and the module that ran without its library would fault with it. `luna_js2rs::front::cells` finds the bindings of the syntactic part of this rule, and the typer drops those something assigns another value. Whether a library's cells are still cells is no question at the link: a library links only to the module it was built from (§18.8), and the link takes from `front::cells` of that source only where each cell the library names is declared and used. So an edit that gives a captured `let` read by value a writer, or that declares a cell's name again in `load`, leaves the library stale like any other edit, and the module runs as its source now says until the library is built again (`a_captured_let_that_an_edit_gives_a_writer_is_read_as_the_edit_writes_it`, `a_cell_whose_name_an_edit_declares_again_in_load_is_read_as_the_edit_declares_it`). The transform rewrites the initialiser to `__luna_cells[k] = v` and each use to `__luna_cells[k]`, and fails the load if a use is left. Compiled code uses a cell only in a registered callback (a system, a handler, an API entry): a helper may run before the declaration does, where the interpreter throws for the uninitialised binding, so a helper that uses one runs interpreted (`capture`). A parallel system that reads or writes a cell runs interpreted (`parallel_cell`): a replica's cell is its own. A cell keeps the bits of a NaN, as a variable does.
- **Captures.** `symbol("…")` is captured as its number. A capture that does not cross names what it holds (`captures 'names', an array`). Not built: captured records of scalars, since anything that holds the object may write it and by-value capture needs the proof that nothing does; functions declared inside a compiled function and closures over its locals (`declares a function inside it`). No example module uses either.
- **`try`.** A `try` block and a `catch` clause are emitted as closures: a fault or a `return` inside leaves the closure, `catch` takes the fault, `finally` runs on every way out, and what is left pending (a result or a fault) continues after it. The binding of `catch` may be absent, unused, or thrown again from its own clause (`throw e`, the same fault with its first position); reading it, keeping it in a variable, or throwing it from an inner `catch` keeps the function interpreted, as does a `break` or `continue` that leaves a `try` block or a `catch` clause. A `catch` takes every fault compiled code raises, a failed host call's status too, as the interpreter's does.
- **Narrowing.** `if (a || b) <leaves>` narrows what `a` tests for `b` and for what follows (`combat.ts`'s `if (!tags || !tags.ids…) continue`). An object of the heap is always truthy. `a ?? b` of two optional values is optional. Narrowing in the consequent (`if (x) x.f = 1`) and in an `else` are not built: `const x = m.get(k) ?? y` and `if (!x) continue` are.
- **Reports.** The description lists every function the build left interpreted as `[key, reason, detail]` and the module's cells as `{name, file, function}`, and each function names the cells it uses. `script.describe`'s `functions` carry `reason` and `detail`: the build's for an interpreted function, a null reason and a detail that says so for a stale one (every compiled function of a library built from another module) and for one the library does not know. `script.list`'s counts are T1's.
- **The example modules.** Every callback and helper compiles; only `load` runs interpreted, by rule: `counter` 5 compiled, `orbit` 2, `spin` 1, `turret` 4, `game.combat` 2 (`track` and `apply_damage`). `the_gameplay_behaviour_test_passes_with_game_combat_compiled` runs the damage-zone behaviour on the compiled module, and the module's own tests pass in both forms with equal hashes. `every_callback_and_helper_of_the_example_modules_compiles` covers the four modules `luna-script`'s tests can load; `game.combat`'s report is checked beside its behaviour, in `examples/gameplay/tests/behaviour.rs`, where its contract modules are.
- **Still interpreted**, each with its reason in the report: `a[i] op= v` and an index write outside its guard, an assignment or update inside an expression other than `a[i++] = v`, `indexOf` and `includes` of a value that may be `undefined`, an object literal with a field that may be `undefined`, `===` between objects, array methods beyond those above (`map`, `filter`, `forEach`, `sort`, …), Map keys that are no number or boolean, strings outside a message, `switch`, `var` (the JavaScript forms are K1's). A helper that takes or returns a record, an array or a map has no checked entry and is entered from compiled code only (`a_function_that_mutates_a_record_it_received_has_no_checked_entry`).
- **Equivalence.** The fuzzer's generator writes arrays with every admitted method, maps walked while entries are deleted, records that share an object through a second name, a map and an array, object spread, `new Array(n).fill(x)`, the events a system's own channel holds, module cells and `try` with `catch`, `finally` and a fault thrown again; what they leave is gathered into a number each function stores or returns, since a value nothing reads is compared by nothing (a deliberately wrong `includes` passed the twenty seeds until then). The twenty seeds agree. test262 gained the tests of `Array.prototype`'s `fill`, `includes`, `indexOf`, `pop`, `push`, `slice` and `splice` and of `Map`, and `assert.compareArray` of arrays of numbers in the harness: 984 tests vendored, 147 admitted (114 of 471 before), of the new ones 27 of `indexOf`, 3 of `includes`, 2 of `fill` and 1 of `Map`. The rest test property descriptors, `Array.prototype.x.call(object)`, `assert.throws` and iterables, which are outside the subset; the edge indices of `slice`, `splice`, `fill`, `push` and `pop` are compared with QuickJS-NG in `luna-js-rt`'s tests and in both forms in `array_methods_match_the_interpreter_at_edge_indices`. test262 found one difference, fixed: two objects without fields were one object in the heap.
- **The typed tier** (§18.7) lowers every construct T4 admits since J3 natively and J5 on the web (`js-engine.md` §16.7, §16.9): objects, arrays, maps, a channel's events, module cells and `try` are calls of `luna-js-rt`'s functions, the same `JsArray`, `JsMap`, `Events`, cell and `Writer` code this section describes, so a module without its library runs every function T4 compiles through the tier, `game.combat` included. A function the typer leaves interpreted carries the typer's reason and detail under the tier as from a library.
- **The gate** is in `examples/gameplay/tests/gate.rs`, beside the contract modules `game.combat` needs. A Rust system sends each step what physics and timers would (per zone one creature leaving and entering, and two firings of its timer); the two systems' time is the step's less the step without the module (§14).

## 5. The host side: one table, ABI 2.6

### 5.1 One table for every library

`luna-abi`'s SDK keeps the host table it receives at `luna_module_load` in one static (`HOST_TABLE`), and a binary has one copy of the SDK: on the web every linked module shares it. So a module library cannot be served by a second table of `luna.script`'s. `luna-app` makes its table serve any host: its functions decode the C arguments once and call the trait object the `ctx`/`run` handle names:

```rust
/// What a host call reaches; the hot host's scope and luna.script's implement it.
pub trait HostScope {
    fn register_component(&mut self, desc: &serde_json::Value) -> Result<u32, Failure>;
    fn read_component(&mut self, entity: Entity, component: ComponentId, dst: &mut [u8]) -> Result<(), Failure>;
    fn call_script(&mut self, function: u32, args: &[u8], out: &mut [u8]) -> Result<usize, Failure>;
    // … one method per host function
}
```

The handle is the address of a `&mut dyn HostScope` on the caller's stack. `luna.script`'s scope applies the checks it applies to interpreted calls (scripting §4.5), so grants, declared access and ownership hold for both forms.

### 5.2 ABI 2.6

Appended, `since: 6`:

| Host function | Valid during | Purpose |
|---|---|---|
| `spawn_entity(run, ids, count, data, data_len, out_entity: *mut u64)` | run_chunk / invoke | deferred spawn that returns the reserved entity, as `commands.spawn` does; `data_len` other than the components' sizes is `INVALID` |
| `chunk_time(run, out_dt: *mut f64, out_step: *mut u64)` | run_chunk | `chunk.dt` and `chunk.step`: `FixedTime` in the fixed stage, else `Time` and the frame count |
| `closure(run, out_ptr: *mut *const u8, out_len: *mut u32)` | run_chunk / invoke | the capture record of the callback this call runs |
| `cells(run, out_ptr: *mut *mut u8)` | run_chunk / invoke | the module's cell block |
| `call_script(run, function, args, args_len, out, out_cap) -> i32` | run_chunk / invoke | the trampoline: calls the interpreted function `function` nested in this call |
| `fail(run, status, site, msg, len)` | run_chunk / invoke | the status, site and message of the error this call is about to return |

A native hot module gets `NOT_FOUND` from `closure`, `cells` and `call_script`; `spawn_entity` and `chunk_time` serve it too.

| Module export (optional) | Signature | Purpose |
|---|---|---|
| `luna_module_compiled` | `(out_len: *mut u32) -> *const u8` | the library's description (§5.3) |
| `luna_module_call` | `(function: u32, run: u64, args: *const u8, args_len: u32, out: *mut u8, out_cap: u32) -> i32` | runs compiled function `function` with arguments encoded by §4.3 |

`ModuleEntries` gains `compiled` and `call` as `Option`s. Compiled systems use `luna_module_run_chunk` and compiled API entries `luna_module_api_call`, with ids from `0x8000_0000` up; the `luna_module!` dispatch sends those to the generated tables and the rest to the hand-written `HotModule`.

### 5.3 The library's description

JSON, as every descriptor of the ABI: `luna_js2rs` version, `build` (the build id), `module`, its `fingerprint`, and per function its key, kind (`system`, `handler`, `api_entry`, `helper`, `export`, `rust`), id, signature (§4.3), captures (name and type) and sites; the cells (name and type); and every layout it was typed against (component, channel and API descriptors). The link (§4.1) compares the fingerprint and the layouts; `script.describe` reads keys, forms and reasons from it and from the report.

### 5.4 As built (T1)

- **The test module.** The tests run over `crates/luna-script/tests/library/counter/`, not `examples/demo/assets/modules/counter`: the demo counter has no helper, no trampoline target, no `chunk.dt` and no parallel system. The fixture is the demo counter plus helpers (`scaled`, `spawnCounter`, `relayed`, and `times`, declared inside a capability's handler), interpreted functions the library calls (`remember`, in `lib/memory.ts`, and `relay`, which enters `scaled` again), a clock system in each stage, `parallel` on `increment`, a system whose captures are -0, -Infinity and NaN and whose `run` reads `super`, and capabilities that call the helpers (`counter_js.scaled`, `counter_js.scaled_sum`, `counter_js.relayed`, `counter_js.times`). Its library, the crate `luna-test-counter-library` beside it (§6.1's layout), is written by hand in the emitter's shape, with one deliberate difference: `increment` adds in `u32` and panics past it where the TypeScript wraps, so a test can panic in the library.
- **The description.** `{luna_js2rs: 0, build, module, fingerprint (16 hex digits), contracts, functions, sites, cells, layouts, enums}`. A function is `{key, kind, id, captures: [[name, type]], params: [type], result: type, enums: [index]}`; `kind` is `system`, `handler`, `helper` or `script`, the last an interpreted function the library calls through the trampoline (the transform registers it by id). `contracts` names the contract modules the fingerprint holds, and `enums` lists the enums the functions were compiled against (§18.8). Types are `num`, `entity`, `bool`, `handle`, `cx`, `void` and `{record: [[name, type]]}`. `sites` is a list of `[key, offset from the function's start]`, which `fail` names by index; `layouts` holds `components` and `channels` as their descriptors without hints. Reasons are T2's report: `script.describe` gives `reason: null` until then, except the layout difference below.
- **The fingerprint** was one per function when this slice was built (its text, the declarations it read and its callees'); it is one per module since K1, which says why (§18.8).
- **Layouts are compared at the first compiled registration**, not at the link: the module's own components are registered by its top level, after the link. A difference leaves the whole library unused: `script.list` gives it as `library_error`, and `script.describe` lists every function that would have been compiled as interpreted, with it as the reason.
- **Checked entries are written per signature.** The transform writes the type test of each argument, the arguments into the runtime's buffer (a `Float64Array` where a number is 8-aligned, a `DataView` otherwise) and `__luna_enter(id, len, captures)`, instead of the generic raw `__luna_enter(id, cx, e)` of §4.2: a generic encoder (rest arguments, a switch on the signature, `DataView` calls) cost 1.20 µs a call from QuickJS-NG, the written entry 0.51 µs, and 0.59 µs once the host copies the buffers (§14). The host copies the arguments in before the compiled call and the result out after it: a trampoline in the call can enter other checked entries, which write the same two buffers. Captures cross as JSON with each number as its IEEE 754 bits in 16 hex digits, which keeps -0, the infinities and NaN, and each handle as its id. A top-level helper's captures are encoded at its first entry, a helper declared inside another function's at every entry (each call of the function around it makes a closure of its own), a callback's when it registers. A tagged method stays a method (its interpreted body keeps `super` and the bindings its name would shadow): the object around it becomes `__luna_methods([[name, key, captures], …], object)`.
- **A throw's site is where QuickJS-NG puts the error it constructs**: the last operand evaluated before the construction (in ``throw new RangeError(`counter ${e} times ${gain} overflows u32`)``, the `gain`), not the `throw` or the `new`. So a compiled fault names the `file:line:column` the interpreted fault names. T2's emitter places sites the same way. A position compiled code reports is kept out of the source-map remap (a `\0` before its `:line:column`, removed after it).
- **Trampolines.** QuickJS-NG's runtime lock is not reentrant: a trampoline from compiled code entered from a raw function runs in the context already entered (a thread-local names it); from a compiled system or handler it enters the context; from a parallel part it takes the module's call lock with the part's scope. The browser realm takes `call_script` with the bytes in hex. V8 refuses it (`WRONG_PHASE`) until T8 removes V8.
- **The SDK.** `Host::closure` and `luna-js-rt`'s `Call::closure` borrow the capture record from the call, not `'static`. The `luna_module!` dispatch sends ids from `0x8000_0000` up to the compiled table only when the module has one; a module without one runs every id itself.
- **`HostScope`** methods take decoded arguments and return the value or a status (`Result<_, i32>`, `i32`), not the `Failure` of §5.1's sketch; the reason stays with the scope, which hands it to `fail` with an empty message. A hot system that calls `chunk_time` must declare reading `Time` or `FixedTime`; script systems declare both at registration, as before.
- **Naming a library.** `luna_script::add_library(app, module, Library::File(path) | Library::Linked(linked))` writes the blob `luna-script::libraries` (`{module: {"file": path} | {"linked": n}}`, `n` an index into a process-wide list of linked libraries) before the module loads: the web path, which tests take natively too. A file is opened from a fresh shadow copy at every load. A sandboxing App refuses the library before opening it, since opening runs its initialisers. The library's `luna_module_load` runs with a scope that refuses every host call. An interpreted function the library calls is registered for the trampoline where it is declared at the top level of its file, in a subdirectory too. `cells` returns `NOT_FOUND` until module cells (T4).
- **`script.list`** gives `form`, `library` (the path, or the module name of a linked library), `shadow`, `build`, `compiled`, `interpreted`, `stale` and `library_error`, which for a stale library says so with both fingerprints; `build_error` comes with T7. K1 adds `capture_mismatches` and `enum_errors` (§18.8). `script.describe` of a module gives `functions` when it was loaded with a library.

## 6. Mixed modules

### 6.1 One crate

```text
examples/mixed/armor/
  Cargo.toml   crate luna-example-armor: cdylib + rlib, feature linked, build-dependency luna-js2rs
  armor.luna   the manifest, [module game.armor]
  armor.ts     the TypeScript part (entry file)
  build.rs     luna_js2rs::build("armor.luna")
  src/lib.rs   the Rust part and luna_module!
  src/script.rs  Rust functions TypeScript calls
```

```rust
// src/lib.rs
luna_abi::layout! {
    /// Damage taken is multiplied by `1 - reduction`.
    pub struct Armor = "game.armor::Armor" { reduction: f32 }
}
pub mod script;
luna_abi::luna_module!(ArmorRust, manifest = "armor.luna", script = "armor.ts");
```

`script = "armor.ts"` includes `OUT_DIR/luna_compiled.rs` and wires `luna_module_compiled`, `luna_module_call` and the compiled id range. A TypeScript-only module that is compiled gets the same crate generated in `.luna-cache/modules/<module>/` with an empty Rust part (§7.2).

### 6.2 Calls both ways

- **Rust to TypeScript.** The public functions of the crate's `script` module are exposed: `luna-js2rs` reads them with `syn` and generates their declarations and bindings. Parameters and results are luna types: `f64`, `f32`, `i32`, `u32`, `bool`, `luna_js_rt::Entity`, `layout!` structs, slices of them in, `Vec`s out; an optional first `luna_abi::Host` is the current call; `Result<T, luna_abi::Status>` throws on the TypeScript side.

```rust
// src/script.rs
pub fn mitigate(armor: Armor, amount: f32) -> f32 {
    amount * (1.0 - armor.reduction.clamp(0.0, 0.9))
}
```

  The script imports them, and the Rust part's components, from `"<module>/rust"`:

```js
import { Armor, mitigate } from "game.armor/rust";
```

  Compiled TypeScript calls `crate::script::mitigate` directly; interpreted TypeScript through a binding to `luna_module_call`.
- **TypeScript to Rust.** *Amended by ADR 0055:* the Rust part declares the exports it calls (`luna_abi::script_exports!`, §18.9), and those declarations, not annotations, are the contract below. Every function the entry file exports has a Rust symbol in `crate::ts`: its compiled body, or a trampoline when it runs interpreted. Its annotated parameter and result types are its contract, checked at that boundary: a Rust caller passes typed values; an interpreted body's result that does not match is a fault at its `return` (both forms agree: a compiled body is proven to match).
- **Components.** A component declared in TypeScript gets a generated `#[repr(C)]` struct with its `NAME` in `crate::ts`; one declared in Rust with `layout!` gets a TypeScript handle and declaration in `"<module>/rust"`. Both come from the layout descriptor the registration sends (`component_json`); a component registered by both parts with different layouts is `CONFLICT` at build time and at load.
- **No inheritance across the languages.** The parts compose through components, channels, functions and API tables (decision 7).

### 6.3 One contract, one fault scope

Either part registers into the module's one `ModuleContext`: components, channels, systems, API tables and capabilities, owned by the module and listed by `module.list`. The manifest's `contract.*` lists both parts' declarations. A fault in either part faults the module; dependents are suspended as for any module (paradigm §10.6).

### 6.4 Load, unload and reload

Load: the Rust part's `load(host)` (through `luna.script`'s scope), then the TypeScript files and `load()` (§4.1), so TypeScript can use what Rust registered. Unload: TypeScript's `unload()`, then Rust's. Reload of either part reloads the module: the source is read again and the library's newest build opened from a fresh shadow copy; layouts migrate by field name, as for every module.

### 6.5 As built (T5)

- **The example.** `examples/mixed/armor` (crate `luna-example-armor`, module `game.armor`): the Rust part declares `Armor` and `Regen` with `layout!`, runs the system `game.armor.regen` over the TypeScript part's `Health`, and has `mitigate` in `src/script.rs`; the TypeScript part declares `Health` and `Hit`, runs the system `game.armor.damage` and the capability `armor.damage.get`, and exports `absorbed`, which `mitigate` calls back. The workspace lists `examples/mixed/*` as members. The slice draft's thirteen tests keep their names: ten in `examples/mixed/armor/tests/armor.rs`, and in `tests/edges.rs` the three that need a library built from a source of their own (`an_exported_function_that_returns_another_type_faults_at_its_return`, `a_call_back_from_another_module_is_wrong_phase`, `a_fault_in_either_part_faults_the_module_and_suspends_its_dependents`). Those run `t.edges`, a second module crate of Rust and TypeScript in `tests/edges` that the tests link, so its compiled form is a current library and not a stale one; each test asserts the form of each run. `tests/edges.rs` also holds the tests of the edges below.
- **What the Rust part registers.** Its `HotModule::load` runs through `luna.script`'s scope before the TypeScript loads, and registers what a hot module registers: components, channels, systems, capabilities and API tables, all owned by the module and listed by `module.list` under it. Its systems run from the library like compiled TypeScript systems, in both forms; its capabilities and API entries run through the library's `invoke` and `api_call` in the module's call, so they may call the TypeScript part. A Rust system that writes a TypeScript component registers it first by `ts::<Name>::descriptor()`, the layout the library was built with: the TypeScript's registration of the same layout is the same component, and an edit of that layout in the TypeScript conflicts at load until the crate is built again, since the Rust code writes the rows as built.
- **Types that cross.** Parameters and results of the Rust part's functions are `f64`, `f32`, `i32`, `u32`, `bool` and `layout!` structs; an optional first `luna_abi::Host`; `Result<T, i32>` for a status, since statuses are `i32` across luna-abi (`HotModule`'s methods return the same). `Entity`, slices in and `Vec`s out are not built; `luna-js2rs` refuses a function that takes or returns one, naming it, and one named by a reserved word of JavaScript. Raw names lose their `r#`. `luna-js2rs` reads the `#[cfg]` and `#[cfg_attr]` of a `layout!` or a function as the build script sees the build: features from `CARGO_FEATURE_*`, everything else from `CARGO_CFG_*`, with `all`, `any` and `not`; a condition it cannot read there (`test`, a `--cfg` the build does not pass) is a build error naming the item, and so is a condition on a field inside `layout!`, which the macro does not take. Exported TypeScript functions take and return numbers (`f64` in Rust), booleans and entities (`u64`); `crate::ts::<name>(host, …)` returns `Result<T, i32>`, and its handle parameter is `__host`, so a TypeScript parameter may be named `host`.
- **Soundness of the records.** `luna_abi::Scalar` is an `unsafe` trait (every bit pattern a value, no padding), and `layout!` implements the marker `luna_abi::Layout` for each struct it declares. Compiled code builds a `layout!` record from bytes only after `luna_abi::is_layout::<T>()` checks the marker at compile time, not on the strength of the build script having read a `layout!` in the source.
- **The interpreted binding.** Interpreted TypeScript imports `"<module>/rust"` from a module luna-script generates from the library's description: a handle per `layout!` component (registered there if the Rust part did not) and a function per Rust function that writes its arguments into the call's buffer (numbers as `f64`, booleans as a byte, records at their layout's offsets, a 64-bit field from a number or a BigInt as a view's setter takes it) and calls the library. Its glue is imported as `__luna_*` and its parameters are `p0`, `p1`, …, so no Rust name shadows them. A mixed module whose library does not run fails to load and says why: the App names none (`luna_script::add_library`), the App sandboxes script modules, or the file does not open.
- **Forms.** The library's TypeScript and its Rust part link together: the fingerprint is of the script sources only, so an edit to the Rust part alone does not leave the TypeScript stale. A stale library, or an App that sets `luna_script::set_form(app, module, Form::Interpreted)`, runs the TypeScript interpreted (or through the typed tier, when it is on) and the Rust part still from the library. `set_form` needs the library named first and is an error otherwise, so it never names a form for a module without one. The form is an App setting here; T6's `[module]` section names it per build. `Host::script_compiled()` (the library's function id `SCRIPT_COMPILED`, `u32::MAX`) tells the compiled `crate::ts` wrappers whether the compiled bodies are the ones linked; when not, they call the trampoline. The typed tier does not lower calls of the Rust part yet: it types the script without the Rust part's contract, so a function that calls it keeps its interpreted body under the tier with the typer's reason (`` imports `game.armor/rust`, whose contract luna does not have ``), and the rest of the module runs through the tier.
- **Return checks.** An exported function's every `return` is wrapped, interpreted, in a check of its annotated result type (`` `absorbed` returns a number to the module's Rust part, and returned "x" ``), at the position of the `return`; one that can end without returning is checked at its closing brace. An entity is an integer from 0 to 2^64; anything else is refused, interpreted by the check and compiled by the `crate::ts` wrapper, where `as u64` would have saturated. The check is in the function's body, so a TypeScript caller in the module meets it too; a compiled body is typed and needs none but the entity's.
- **Nesting.** Calls between the parts may nest, on one thread, at most 64 deep (`luna_js_rt::MAX_NESTED`), and only while the thread has `luna_js_rt::STACK_MARGIN` (640 KiB: QuickJS's 512 KiB, which each entry into the interpreter may take from where it starts, and the host's frames) of its stack left; past either the module faults with `LIMIT`. Both are checked in the `crate::ts` wrappers, on every call from Rust into the TypeScript, not by the host: compiled, the wrapper calls the compiled body directly and the host sees no call to count. The stack left is the stack pointer's distance from the thread's stack end (`pthread_getattr_np` on Linux and Android, `pthread_get_stackaddr_np` on Apple's systems); elsewhere, and on the web, only the count bounds it. A level of interpreted calls took about 15 KiB in a debug build and a compiled one under 1 KiB (Intel Core i5-14490F), so 64 levels fit a 2 MiB thread in both forms, while on a 1 MiB thread the interpreted form stops at the stack's bound first; 60 levels of 100 interpreted calls each, which aborted the process on an 8 MiB thread, fault on 8 and 1 MiB threads alike (tested).
- **Faults.** A status a Rust function returns throws on the TypeScript side; uncaught, it faults the module with the function named (`` INVALID: `mitigate` of the module's Rust part returned INVALID ``). A status from the Rust part carries the site `RUST_SITE` (`u32::MAX`), not a script position. It keeps the reason of what failed under it with the same status: compiled code's fault (a compiled export that threw), or a call of an exported function through the trampoline, whose text is cut to its first line and its innermost frame in the module's files, the frame compiled code names; a host call the Rust part handled earlier is not blamed. Both forms give the same text.
- **Conflicts.** At build time `luna-js2rs` compares the layouts both parts declare; at load the scope compares what the TypeScript registers with what the Rust part did. The load error names the component and both parts; the status is `CONFLICT`. A component the module owns migrates its rows to a new layout only once both parts declared theirs (the Rust part's `load` and the TypeScript's top level), so a load that fails on a conflict, such as a reload with a library built before the TypeScript changed a layout, leaves the rows as they were.
- **Call-backs.** A call into the module from another module while the module is in a call is `WRONG_PHASE`, whether it reaches a capability, the TypeScript part's API table (an interpreted or a compiled entry) or the Rust part's: every entry from outside goes through the host's one way in, which refuses it before either part runs. Systems' chunks cannot call back: a chunk calls only the tables of modules its module uses, which never use it back, and invokes no capability.
- **API tables of the TypeScript part.** `luna-js2rs` reads the descriptions of the tables the manifest provides (`api/<name>.luna` beside it) at build time, so their entries compile as the host's own build of a script module compiles them.
- **Statuses.** A status the Rust part returns keeps the reason of the call under it that failed with that status (compiled code's fault, or an exported function's throw) only when the Rust part returned right after it; once the Rust part goes on, with a host call or another call into the TypeScript, a status it returns later is its own.
- **Reload and unload.** A watched module whose library is a file (`Library::File`) watches the file too: a rebuild reloads the module, both parts, its layouts migrating by field name. The Rust part's `unload` runs only after its `load` succeeded.
- **Declarations.** `luna_script::declarations` writes `<module>/rust.d.ts` for each loaded mixed module: the Rust components' records, views and handles with their doc summaries, and the functions with their Rust doc comments.
- **The web.** The demo links `luna-example-armor` into its web build and runs the module's tests in both forms on the browser backend and on QuickJS-NG; the browser smoke checks that the capability's handler runs compiled and interpreted and returns the same.

## 7. Projects

### 7.1 The module list

`project.luna` gains a `[module <name>]` section per module of the game's own, after `[project]`, beside `[singleton]` and `[importer]`:

```luna
[project]
name = "Gameplay"
version = "0.1.0"
modules = [luna.core, luna.physics, luna.logic, luna.script, game.combat, game.armor]
module_dirs = ["mods"]

[module game.combat]
path = "scripts/combat/combat.luna"
form = compiled

[when debug]
form = interpreted

[module game.armor]
path = "modules/armor/armor.luna"
form = compiled
```

- `path` is the manifest, relative to the project root. `form` is `interpreted` (the default) or `compiled`; `[when web|native|debug|release|<tag>]` overrides it per build with the feature tags the project already has.
- A Rust-only module (`build = native`) is listed the same way, without `form`.
- `module_dirs` is still scanned, for modules dropped in (mods); a module in a `[module]` section is not looked for there.
- Dependencies stay `requires` and `uses.apis` in each manifest. Modules load in dependency order, as `load_module_dirs` already retries them.

### 7.2 Building: `luna-module`

A tool beside `luna-asset`, run the same way (from a game binary with its own modules as `luna::module_tool`, or as the `luna-module` binary for projects of engine modules only):

```text
luna-module build [--web] [--release] [<module>…]
luna-module report <module>
luna-module update <module> --base <build> --key <file>
```

`build`:

1. Loads the project's App headless, as `luna-asset` does, so every loaded module writes its contract file (§7.3).
2. For each module whose form is `compiled` for this build: a mixed module is built from its own crate (a member of the game's workspace); a TypeScript-only one gets a crate generated in `.luna-cache/modules/<module>/` (members of the workspace `.luna-cache/modules/Cargo.toml`, one target directory for all of them).
3. `cargo build -p <crate>` per module, natively at the build's profile (each its own `cdylib`), or for the web the generated crate `luna-project-modules` (`linked-modules/` beside the project file), which depends on every compiled module and exports `linked() -> Vec<LinkedModule>`.
4. Copies each report to `.luna-cache/modules/<module>/report.luna` and prints per module `compiled` and `interpreted` counts and every fallback.

Natively one crate per module keeps an edit's rebuild at the size of the module (backends §2.3); a module's types come from contract files, so modules build in any order and in parallel.

### 7.3 Contract files at build time

Contract files (`.luna-cache/contracts/<module>.luna`, written by `luna.assets` when a module loads) hold components, blobs, codecs, kinds and importers today (`crates/luna-scene/src/contract.rs`). A script's types also need its requirements' **channels** (`combat.ts` reads `TriggerEvent` and `TimerFired`) and **API descriptions** (`turret.ts` uses `luna.physics`' `query`), so contract files gain `[channel]` sections (record layout, capacity, payload bound) and `[api]` sections (the description text), written the same way. `luna-js2rs` reads only contract files and the module's own files: it never runs an App.

### 7.4 Native

- **Development and packaged builds** open each compiled module's `cdylib` by its module name from `.luna-cache/modules/target/<profile>/` (generated crates) or the workspace's target directory (mixed modules), or, in a packaged build, from `modules/` beside the pack, where `cook` puts it with the module's files. `luna.script` opens it through `luna-app`'s shadow-copy loader (made public), and reloads it alone.
- A module whose library is missing or does not link runs interpreted, reported by `script.list`; nothing else fails.

### 7.5 Web

- Every compiled module is linked into the engine's one wasm module: the game's web entry passes `luna_project_modules::linked()` to `luna::run_web`. `Project::run` registers each with `luna.script` by module name (`luna_script::add_library`) and adds the linked Rust-only modules **before** loading the `[module]` sections and scanning `module_dirs` (today it adds them after, contract §4), so a script module that requires a linked module finds it.
- Interpreted functions run in the module's script realm on the browser's engine; compiled ones in the wasm module. Checked entries and trampolines cross the realm boundary as raw functions and numeric imports do today (2–8 ns per call, scripting §11.4).

### 7.6 Declarations for editors and the checker

- `luna-module build` and `luna_script::declarations` write `<module>.d.ts` from contract files as well as from a running App, and `game.armor/rust.d.ts` for each mixed module, with the `tsconfig.json` mapping each name to its file.
- `luna.d.ts` closes the gaps contract §7.2–§7.4 found: `CapabilityContext.api(name)` and `api.use(name)` take a table name typed through `interface ApiTables`, which each contract module's declarations extend (`"luna.physics.query.v1": QueryEntries`), so a name gives the entries' types; `channel()`'s options gain `default`.
- **The `lib` setting.** The declarations ship `lib.luna.d.ts`, ECMAScript 2022's library declarations without the globals luna prunes (`Date`, `performance`, `setTimeout`, `setInterval`, `WeakRef`, `FinalizationRegistry`, `SharedArrayBuffer`, `Atomics`, `eval`, `Function`'s constructor, `Math.random`), and the `tsconfig.json` sets `"noLib": true` and lists it, so `tsc --noEmit` reports their use where an agent runs it.
- **No `each` form.** A per-entity callback (`each(chunk, i => …)`) adds a call per row on QuickJS-NG and nothing in compiled code, which compiles the index loop to the same Rust; the library keeps the loop (decision 5 left it to this design).

### 7.7 As built (T6)

Files keep the Luna File syntax the branch has (`project.luna`, `.luna` manifests); map #406 respells them with the same fields. Tests: `crates/luna/tests/project_modules.rs`, `crates/luna-scene/tests/contract.rs`, `crates/luna-js2rs/tests/typing.rs`, `crates/luna-script/tests/declarations.rs`.

- **The sections** (`luna_scene::module_sections`, read by `luna::Project` and by `cook`). `[module <name>]` takes `path` (the manifest, from the project root) and `form`: `compiled`, `jit` (the typed tier compiles the module as it loads, as `ScriptSettings.jit` does for every module) or `interpreted`, the default. `form` is what a release build runs; a debug build runs every listed module as `jit` unless one of the section's matching `[when]` sections names the form, so a debug build needs no build step and `[when debug] form = compiled` asks for the library. Anything else in the section, a missing `path` or another form is an error at its line, also in a debug build. A section's manifest must name its module.
- **Loading** (`Project::app_with(&linked, natives)`; `app` is it without natives and `run` calls it). After the engine's modules: the natives without compiled functions are added (`App::add_linked_modules`); each native with compiled functions is named to `luna.script` as the library of the module its manifest names (`luna_script::add_library`); then every section's form is set, and the `[module]` manifests load, then those below `module_dirs` that no section names (by module name), all in the retry loop that lets one require another. So a script module may require a module the web build links in. Per section: natively the library of a `compiled` module is `luna_scene::library_file(<module>)` (`lib<module>.so`) in `.luna-cache/libraries/<profile>/` (the build's profile), or in `modules/` beside the pack of a packaged build (`Project::pack_dir`); it is named whether or not the file is there, so `script.list` gives the path and `library_error` of a missing or stale one. On the web, or for a pack read from memory, a compiled module that no linked library names is named `Library::Missing("the library is not linked into this build")`, which `script.list` shows as its `library_error`. A module crate of Rust and TypeScript (a `Cargo.toml` beside the manifest; in a packaged build, a library beside the pack) has its library named in every form, since its Rust part runs from it, with `luna_script::set_form(Interpreted)` when the form is not `compiled`. A module crate all of Rust (no `<stem>.ts` or `.js` beside its manifest) is no script module: it loads with `App::load_hot_module_with` from the same library directory, its manifest read from its section's path. Every section sets `luna_script::set_jit(module, form != interpreted)`, an entry of the `LIBRARIES` blob that wins over `ScriptSettings.jit` for that module: a `compiled` module whose library does not link runs in the typed tier where the build has it (§0), with the library's `library_error` still listed; a module of `module_dirs` follows `ScriptSettings.jit` and has no library.
- **Contract files** gain `channels` (each `{name, record, capacity, payload_bytes}`, the record as `reflect::describe` gives it) and `apis` (each provided table's description), and a component keeps its descriptor's `default` beside its fields' (the scene reader ignores it). Contract modules list their components and channels by full name and their tables by name, as the files do, and `luna_js2rs::fingerprint` takes the contracts in the order of their modules, so a module typed from contract files has the fingerprint of the module the App loads. `luna-js2rs` reads their numbers with serde_json's `float_roundtrip` (feature unification turns it on for the workspace): without it a contract's `f32::MAX` read back one digit off and changed the fingerprint.
- **`luna-js2rs` without an App.** `Contract::from_file` reads a contract file into the contract module a script imports (export names as the host gives them: `luna_js2rs::data_name` and `api_name`, which `luna-script` now uses too). `build_at(manifest, src, out, contracts)` types the module against the contract files in `contracts` of every module its files import by name (not `luna`, not its own Rust part); a missing one is an error naming the file. Without a directory it takes `.luna-cache/contracts/` beside the nearest `project.luna` above the manifest (a project nested in another uses its own), so a module crate's build script types its TypeScript the same whatever builds it (`luna-module`, a web build, plain cargo); it then reruns when the project file or that directory changes, or, with no project, when the manifest's directory does; a project whose contract files are not written yet (a fresh clone) types the module without them, with a cargo warning to run `luna-module build`, instead of failing the workspace's build; `build(manifest)` takes the directory from `LUNA_CONTRACTS` when it is set (`cargo:rerun-if-env-changed`). `luna_js2rs::sources(manifest)` gives the files `luna.script` reads of a module and the modules they import, and `fingerprint_at(manifest, contracts)` the fingerprint a library of it built now would hold. Outputs are written only when they change. The test types `game.combat` from the files that `luna.core`, `luna.logic` and `luna.physics` wrote and gets the Rust, description and fingerprint included, of typing it in the running App.
- **`luna-module`** (`luna::module_tool`, the `luna-module` binary, `luna-demo module`): `build [--web] [--release] [<module>…]` and `report <module>`. `build` reads the sections and `cpu` for the build's tags (`native` and the OS, or `web`; `debug` or `release`; the project's), whatever the tool's own build is. It loads the project headless as `luna-asset` does (a module that does not load is reported and left out), so the engine's modules and every module that loads write their contract files; builds the module crates (natively all asked for; for the web only those a compiled script imports, and those they import) one at a time in the order they import each other, each once the modules it imports have loaded (else it is refused, as below), loading the project again after each so the next is typed against it; writes `luna_script::declarations` to `.luna-cache/types/`; and types each compiled TypeScript-only module, refusing one that imports a module that did not load (its contract file, if any, is of what it was before). One run builds a clean project. It builds every `compiled` module and every module crate:
  - A TypeScript-only module: `luna-module` itself runs `luna_js2rs::build_at` against `.luna-cache/contracts/` into `.luna-cache/modules/<module>/` (`luna_compiled.rs`, `report.json`), and writes there the crate `luna-module-<module>` (`Cargo.toml`, `lib.rs`: the compiled Rust, an empty Rust part and `luna_module!(…, compiled = COMPILED)`), a member of the workspace `.luna-cache/modules/Cargo.toml`. The crates depend on `luna-abi` and `luna-js-rt` by relative path to the engine the tool was built from, and need no `luna-js2rs` of their own.
  - A module crate: its own `Cargo.toml`, whose build script runs `luna_js2rs::build` with `LUNA_CONTRACTS` set; cargo rebuilds it when its TypeScript (the build script's `rerun-if-changed`) or its Rust changes (tested: a function added to `src/script.rs` alone gives a new library). A crate all of Rust (tested with the hot-counter example) is built the same, has no report, and ships.
  - One cargo run per library (`-p luna-module-<module>` in the generated workspace, or the module crate's manifest), all into `.luna-cache/modules/target`, with `--message-format=json`: the `cdylib` of each comes from cargo's artifact messages and a module crate's report from its build script's `out_dir`. Each library is copied, under a temporary name and renamed, to `.luna-cache/libraries/<profile>/lib<module>.so`, the file the App names and watches; each report to `.luna-cache/modules/<module>/report.json`, and printed: `game.combat: 2 compiled, 1 interpreted` and each fallback with its position and reason.
  - `--web` builds no library: it writes the crate `luna-project-modules` to `linked-modules/` beside the project file (no cache: a manifest that depends on it must find it), one module per compiled TypeScript-only module (its Rust in `src/<module>.rs`), each module crate as a dependency with feature `linked`, and `linked()`, their libraries; `build --web <module>` keeps the others in the list. The game's web build compiles it; it is generated before that build and not kept under version control. The demo needs none: its build script compiles `example.counter_js` for the web as it does the page checks' modules, and its web entry links that library.
  - `cpu = "x86-64-v3"` in `[project]` (`baseline`, the default, or `x86-64-v3`, refused on a machine that is not x86-64) builds native libraries with `cargo rustc … -- -C target-cpu=x86-64-v3`: the library's own crate alone, so the flags cargo is configured with stay and build scripts run on the machine that builds (tested with a cargo that records what it is given). No load-time choice between two builds: such a library runs only on an x86-64-v3 CPU. The emitted description records the level from the crate's own target features (`"cpu": "x86-64-v3"` or `"baseline"`), and `luna.script` refuses a library built for a level the running CPU lacks (`luna_app::cpu::runs`: `is_x86_feature_detected!` of AVX2, FMA, BMI1, BMI2, LZCNT and MOVBE) before any of its code runs, with a `library_error`, instead of faulting on an illegal instruction. A module crate all of Rust has no description, so `luna-module` writes the level beside every library (`lib<module>.so.cpu`, `luna_scene::library_cpu_file`), `asset.pack` ships it beside the library, and `Project` refuses such a crate before it opens the library (`library_cpu_refused`). A module crate whose library is refused fails to load: its Rust part has no other form. The loop it speeds up, measured by #518 on the i5-14490F (§11.5): 0.201 ms on baseline x86-64 against 0.119 ms on x86-64-v3 with plain stores, and 0.257 against 0.126 ms with the NaN literal stored by an integer select, which costs 6% there instead of 26%.
- **Packaged builds** (`cook`). The pack's `project.luna` keeps the `[module]` sections with their `[when]` sections, and the files of each section's manifest directory ship as those of `module_dirs` do; a section whose manifest is at the project root ships its manifest and the files its script reaches, not the root's other files. A native package carries the library of each module `compiled` for its tags and of each module crate: `Cooked::libraries`, which `asset.pack` writes to `modules/` beside the pack and returns as `libraries`; one not built is an error naming `luna-module build --release`, and so is a compiled script module's library that is not of the module as it is (it does not open, is another module's, or its fingerprint is not `fingerprint_at` of the module's files and contract files). A web package carries none.
- **The compiler's part of the fingerprint** is `luna_js2rs::COMPILER`, not its version: the hash, at its build (`build.rs`, `src/compiler_hash.rs`), of the sources of `luna-js2rs`, of `luna-js-rt` and `luna-abi`, which the emitted code calls and whose layouts the host writes, and of `luna-format`, and of the locked versions of the parser (`oxc_*`, `syn`). Any change to them makes every library stale. The hand-written test library computes its fingerprint in its build script.
- **Cache compatibility.** `build --linked` and `build --web` regenerate cached Rust from another compiler, including for modules outside a partial build's selection. A partial shared-library build includes generated peers whose manifests use the current runtime crate. `report <module>` reads the module's last build report.
- **Library descriptions.** Packaging a native script library checks its description version. A module shipping compiled also needs a matching fingerprint. An interpreted mixed module can ship the Rust part of a compatible library after the script changes.
- **Declarations.** `luna_script::declarations` also returns, natively, `lib.luna.d.ts` (`LIB_LUNA_D_TS`: TypeScript 7.0.2's ES2022 library without `SharedArrayBuffer`, `Atomics`, `WeakRef`, `FinalizationRegistry`, the values `eval`, `Function` and `Date`, `Function`'s constructor signatures and `Math.random`; written by `runtime/lib.luna.py` from TypeScript's lib directory, 410 KB, licence header kept), and `tsconfig.json` with `"noLib": true`, `files: ["lib.luna.d.ts"]` and `paths` from each module name to its file. A project's own `tsconfig.json` extends it and names its scripts; the example program `luna-script-types` writes one that does. With TypeScript 7.0.2, `tsc -p` over a script that uses `Math.random`, `new Date()`, `eval`, `new Function` and `WeakRef` reports each, and nothing else (checked by hand; no test runs Node). `<module>.d.ts` comes from the App `luna-module` loads, which also wrote the contract files, not from the files.
- **Open: contracts by tags.** The contract files are written by the tool's App, under its own tags, while a package cooks and a game runs under theirs; a contract that differed by tag (a component registered only in release, say) would type a library against one layout and check it against another, and `cook` and the game could disagree on a fingerprint. No engine contract differs by profile or platform today, so it is latent; contract files per tag set are not built.
- **The projects.** `examples/gameplay/project.luna` (new) lists `game.combat` compiled; `examples/demo/assets/project.luna` lists `example.counter_js` compiled. The demo's web entry passes the library its build script compiles of `example.counter_js` (after the counter and jump modules) to `Project::run`; the browser smoke checks that `example.counter_js` runs compiled from the library linked in.
- **Sizes**, built on the i5-14490F (load average 6.9) by `luna-module build --release`; a size does not vary between runs. Stripped `cdylib`s, x86_64 Linux: `game.combat` 407,488 bytes (534,280 unstripped), `example.counter_js` 393,616 (508,712), `game.armor` 347,080 (459,920), each under the 1 MB gate. The web module: the demo's release `luna_demo.wasm` with `example.counter_js` linked is 11,046,388 bytes gzipped (`gzip -9`) against 11,044,355 without it, 2,033 bytes (11,564 raw) for the compiled counter, under the 64 KB gate. `game.armor` was linked into the demo by T5 and `game.combat` is not linked on the web; neither was measured alone.

## 8. The edit loop: compile on save

*Not built* (ADR 0051): the typed tier compiles an edited module's typed functions at load, without rustc (`js-engine.md` §16.4, slice J2), and T7 is closed. What follows is the plan it replaces.

Native development of a compiled module:

| Step | When | Cost (i5-14490F) |
|---|---|---|
| the file is written | t = 0 | |
| `luna.script.watch` sees its size or time change | the next poll (`watch_ms`, 250 ms in the example projects) | a `stat` per file |
| the module reloads from the new source with the old library | the next frame boundary | context and `load()`; the module's fingerprint is no longer the library's, so every function runs interpreted |
| `cargo build -p <crate>` at luna's dev profile, in the background | at once, one build per module at a time; a newer save queues one more | 0.27 s for a one-line edit of a 40-system crate, 1.89 s for 400 systems (backends §2.3) |
| the new library is linked: shadow copy, `dlopen`, reload | the frame boundary after the build ends | copy and `dlopen` 0.09–1.07 ms (backends §2.5) plus the reload |

- `ScriptSettings` gains `watch_ms` (0, off, by default; the example projects set it under `[when debug]`). Watching is native only. On the web the browser's engine runs the source and serves development, as today.
- A build error leaves the module running (the old library is stale: every function interpreted) and shows in `script.list` as `build_error` with cargo's first error.
- Reload happens only at a frame boundary with no script frame on any stack (decision 6); nothing suspended survives it.
- No Cranelift JIT (decision 3): reconsidered when real modules' one-line rebuilds pass about 1 s on the test machine. The typed IR is what it would read.

## 9. V8 removed

*Done by slice E0 of [`js-engine.md`](js-engine.md)* (§19.1 there), with these contents, before `luna-js` exists; T8 is closed. Natively, interpreted scripts then run on QuickJS-NG until the switch to `luna-js` (Q1).

V8's role, fast trusted scripts natively, is the compiled form's. T8 removes the feature `v8` and the `v8` dependency, `crates/luna-script/src/v8.rs`, `Backend::V8` and its arm in `choose`, its tests and gates (`tests/backends.rs`, `tests/gate.rs`), the V8 runs of `check_script_module` and of `examples/orbit`, and every mention in the docs (scripting §6.3, §6.5, §11.2, §9; ADR 0023; paradigm; the guides; the README; the glossary). Natively every interpreted script runs on QuickJS-NG. `LUNA_SCRIPT_BACKEND` keeps `quickjs` for tests. The research harnesses (`research/`) stay as evidence.

## 10. Hot update of a compiled module

*Not built* (map #396, 2026-11-14): a hot update ships source that runs interpreted, as before; T9 is closed. What follows is the plan that was dropped.

A shipped compiled module takes new source without a new library: the changed functions run interpreted against the shipped build.

```luna
// A hot update of `game.combat` for one build of it.
[update game.combat]
build = "9f3c2a71d04e5b18"
key = "studio-2026"
signature = base64"…"

[file combat.ts]
text = """
    …the whole new file…
    """
```

- **Made** by `luna-module update game.combat --base <build> --key <file>` from the project's current sources: the files that differ from the build's, its build id, an Ed25519 signature (`ed25519-dalek`) over the canonical text without the `signature` line.
- **Applied** by `luna_script::apply_update(app, bytes)` (the game decides where updates come from): the key is one the project lists (`[project] update_keys`), the signature verifies, the build id is the loaded library's, and the update changes no component or channel layout, no provided or used API table, and nothing in the manifest but `version`; else it is refused with the reason. The module then reloads at a frame boundary from the update's sources: the update's sources are not the ones the library was built from, so the library is stale and every function runs interpreted (with `luna.math`, §3.3) or through the typed tier, until a build of the new sources ships. Systems, capabilities and their declarations may change, since registration is interpreted code.
- **Persisted** by the game: the next start applies the same update again before the first frame.
- **Platforms.** Tested on desktop. On iOS (not a luna target, R1.2) the same path is what App Review allows: interpreted code changing reviewed features, no new native code (backends §7).

## 11. Equivalence

### 11.1 Every module test, both forms

`luna_script::testing::check_script_module(make_app, dir)` gains the compiled form: it builds the module's library (`luna_js2rs::testing::build(dir)`, cargo into `target/compiled-modules/`, as the hot-module tests build theirs) and runs `check_module`, `check_docs`, `check_capabilities` and every `*.test.ts` interpreted and compiled, comparing after each test the Registry snapshot hash, the events sent and the faults and statuses (status, message, `file:line:column`; the JavaScript stack is left out). A module with a fallback runs mixed in its compiled run, which is the point. Both runs use `luna.math` (§3.3).

### 11.2 The differential fuzzer

`luna-js2rs`'s fuzzer generates functions inside the admitted subset (from a seed: expressions over typed locals, views over generated layouts, control flow, and per slice its constructs), with edge values (NaN, ±0, ±∞, 2^31 ± 1, 2^32, 2^53 ± 1, −2^53, `f32` boundaries; lone surrogates once strings compile), runs each interpreted (QuickJS-NG with `luna.math`) and compiled, and compares the bits of every column, event and fault. It also checks that no compiled run panics. A bounded run (a fixed set of seeds) is a normal test; a long run is an `#[ignore]` test for slices that grow the subset. wasmtime's `differential` target and `cranelift-fuzzgen` keep their executors equal the same way (backends §3.4).

### 11.3 test262

The test262 tests of the built-ins the subset admits (`Math`, Number conversions and `Number.prototype.toString`, typed-array stores, then `Array.prototype` methods and `Map` with T4), vendored at a pinned commit under `crates/luna-js2rs/tests/test262/` (BSD licence), each run interpreted and compiled; a test outside the subset is counted as skipped with its reason, and the count may only fall.

### 11.4 As built (T3)

- **The generator** is `luna_js2rs::fuzz`, with its own SplitMix64. A seed gives a module of 100 systems and capabilities, with their helpers and the functions they call: about 220 functions. Systems run over generated layouts, with fields of every kind but the 64-bit ones, arrays of two, and names that are Rust keywords or look like the emitter's own (`t0`, `_pad0`, `x$`, `crate`). They read, compute, store, send, `get` and narrow, queue commands and throw. Helpers are what they call. Capabilities take `a`, `b` and an entity and return a record or the narrowed component. The generator also calls recursive helpers with typed results and compares them in both forms. Locals take names like `Some`, `rt`, `cap`, `v$` and `vS`. The rows hold edge values and bits no arithmetic makes: NaNs with payloads, bool bytes 2 and 255, entities of every generation.
- **Edge values reach every operator.** Every operator of `fuzz::OPERATORS` takes every value of `fuzz::EDGES`. Within a module, an operator takes the edge values it has not taken yet, counting from the module's first edge; twenty consecutive seeds start evenly apart. A last system tops up any operator that took fewer than two, using a layout with one field of each kind.
- **The harness** (`tests/differential.rs`) builds each module on a second thread while the previous one runs. Two module names alternate, so a build never replaces the library that is running. Each module runs interpreted and compiled. The interpreted run uses QuickJS-NG with `luna.math`: a library is named for the module, but it does not open. The two runs compare:
  - each spawned entity's components;
  - the Registry's snapshot with its channels, without the host's blobs;
  - the capability results;
  - the module's state and its error (the message and the first position).
- **Faults.** A faulting function is left out of the next run. It is the function whose line the fault names. For a fault with no position, or one inside a helper, the harness halves the functions that call it until one alone faults the same way. A function left out keeps entities without components in its rows' place, so entity numbers, and the messages that name them, are the same in every run. A difference is reported for the one function whose run alone differs, with its seed and its source.
- **Speed.** 20 seeds (2,000 systems and capabilities) took 48 s in debug on the i5-14490F with the machine otherwise idle (load average 1.8), and 68 s while another worktree built. Most of that is the 20 cargo builds, about 2 s each.
- **What it found, each fixed with a regression test:**
  1. **`run` calls.** The interpreted form batches chunks of up to 256 rows into calls of up to 4,096 rows; compiled systems ran once per chunk. An early `return`, `chunk.len`, or a send outside the rows loop therefore differed. The compiled path now takes the same calls (`a_compiled_system_gets_the_calls_of_run_the_interpreter_gets`).
  2. **Throw positions.** QuickJS-NG names the last position its bytecode records before the constructor call: a literal, an operator's right side, a callee, or an inlined accessor's template, each at another column. Compiled code named the message's last operand. Both now name the start of the value thrown: `luna.script` maps any position inside a `throw` statement there, and so does `luna-js2rs`'s site (`a_thrown_error_names_the_position_of_what_is_thrown_in_both_forms`).
  3. **Handler results.** A compiled handler's result was a JSON value written out and parsed again. Integers came out as integers only below 2^53, and a reader without exact float parsing reads some shortest digits one ULP off (`3.4028234663852886e38`). It is now the text `JSON.stringify` writes, `Number::toString` per number (`a_handler_result_parses_to_the_same_json_in_both_forms`).
  4. **NaN bits.** A NaN's sign and payload are whatever the last operation left. `Math.max` passes on `luna.math`'s negative NaN, where `rt::max` gives a positive one, and an `f32` store copies the payload. Every float store now leaves the NaN literal's bits, and a NaN that is not stored keeps its own:
     - **Compiled code** writes the literal at each store (`rt::store_f64`, `rt::store_f32`).
     - **A record** (a send, a command, an API call's input) is written by setters that check in JavaScript (`v === v ? v : NaN`).
     - **A chunk's columns** are made right by the host, in Rust. The script stores floats as they are: the inlined setters are plain indexed stores. Nothing but the script reads those rows before the call of `run` returns, and a script cannot tell one NaN from another. When the call returns, `luna.script` makes every NaN in the columns the system writes the literal (`storing_nan_literals` in `host.rs`). *Amended by §11.5:* only for a module that is `platform` or ships compiled.
     - **A column that holds another NaN before the call** (only Rust code can have put it there) is left alone by the host, which could not tell that NaN from one the script stored. The host passes `nans` to `run_chunk` instead, and the runtime binds that call's float arrays behind a `Proxy` whose stores write the literal.
     - **Why not a check in JavaScript at every store.** The inlined check (`(t = v) === t ? t : NaN`) cost QuickJS-NG 3.8 ms of the 100k-row gate's frame, 13 ns a store (§14). The host looks through the columns once before the call and once after, which costs QuickJS-NG's frame 0.2 ms (§11.5 has what the passes cost on each target).
     - **Why not overwrite every NaN after the call.** The fuzzer's rows hold NaNs with payloads in fields a system does not store. Compiled code keeps them, so the forms differed at seed 0.
     - Tests: `a_stored_nan_is_the_nan_literal_in_both_forms` and `a_nan_a_system_does_not_store_keeps_its_bits_in_both_forms` in `compiled.rs`; `a_nan_a_platform_module_stores_is_the_nan_literal_whatever_sign_and_payload_it_had` and `a_nan_a_platform_module_does_not_store_keeps_its_sign_and_payload` in `chunks.rs`, on every built backend, for a call of rows copied together and a call over a chunk; `a_nan_a_platform_module_stores_in_a_parallel_chunk_is_the_nan_literal` in `parallel.rs`; `a_float_store_keeps_every_number_and_makes_every_nan_the_nan_literal` in `numbers.rs`.
  5. **A miscompile: `Math.hypot(Infinity, -0)` gave 0 compiled.**
     - Cause: libm's `hypot` is small enough to be copied into the caller's crate. There it is built at the module's opt-level 1. In a codegen unit where every call passes −0 as `y`, rustc 1.99.1 compiled the copy to `return -y`. The optimized IR is right (`umax` of the two magnitudes' bits); machine code generation gets it wrong.
     - Fix: `rt::hypot` is never inlined, so libm's code is built once, in `luna-js-rt`, for any arguments.
     - Tests: `math_hypot_is_the_runtime_s_hypot_compiled_in_its_own_crate` in `typing.rs`, `hypot_of_a_zero_an_infinity_or_nan_follows_ecma_262` in `numbers.rs`. The other transcendentals are built in libm's own crate.
  6. **Number::toString of a tie.** `Math.fround(78.793)` is 78.792999267578125, halfway between 78.79299926757812 and 78.79299926757813, both shortest. QuickJS-NG takes the even one; Rust's shortest formatting took the other, so a thrown message differed (the long run found it). Test: `num_to_string_of_a_tie_between_shortest_digits_takes_the_even_one`, which also compares 600,000 numbers with QuickJS-NG's `String`.
  7. **A NaN folded through.** LLVM may take the NaN an operation gives to be the literal's, and fold `if x.is_nan() { NAN } else { x }` to `x`; the CPU's square root of a negative number gives a NaN with its sign set, so `Math.sqrt` of a negative `f32` was stored as `0xffc00000` compiled (the long run found it). `rt::store_f64` and `rt::store_f32` take the literal through `black_box`, on the NaN path only (`a_stored_nan_is_the_nan_literal_in_both_forms` stores such a NaN in a record).
  8. **Number::toString of a power of two.** QuickJS-NG rounds a number (ties to even) to 17, 16, … digits and stops at the first that does not read back. For 54 of the 2,098 powers of two that stops a digit early: 2^149 is `7.1362384635297994e+44`, where `7.1362384635298e+44` reads back too and ECMA-262 asks for the fewest digits. A handler returned 1 / 2^−149 (the long run found it). `rt::num_to_string` now finds its digits the same way, which also gives the tie of item 6 (`num_to_string_of_a_power_of_two_has_as_many_digits_as_the_interpreter_gives`, every power of two of both signs). A browser's engine writes the fewest digits, so the web's interpreted form and QuickJS-NG differ there already.
- **The long run** (`a_long_run_finds_no_difference`, an hour under `nice -n 19` on the i5-14490F) found items 6, 7 and 8, each fixed and the run restarted. The last run, of seeds 117618194120704 to 117618194121760, ran 1,057 modules (227,480 functions; 7,198 faults compared and left out) in 3,603 s and found no difference. Other worktrees built and tested the whole time: the load average was 7.3 on 16 threads (1.9 to 20.6).
- **Panics.** No compiled run panicked (`no_compiled_run_panics`, and every compiled run of the tests above).
- **test262** (`tests/test262.rs`): test262 at `2e58f87d` (2026-11-11), 473 tests:
  - **What is vendored:** Math's functions and constants, Number's constants and `isInteger`, the Number conversions (`S9.3*`), `Number.prototype.toString`, and the typed-array store conversions.
  - **How a test runs:** each test is the body of a capability, with the harness in the subset's form:
    - `assert.sameValue` becomes `sameValue` for numbers, or `sameBool` when an argument is a boolean by its form;
    - `assert.notSameValue` becomes `notSameValue`, and `assert` becomes `ok`;
    - `Test262Error` becomes a `FAILED` status;
    - messages are dropped, since strings outside a `throw` do not compile;
    - `var` becomes `let`.
  - **116 tests compile and pass in both forms**, with the same results. A last capability that must fail checks that the harness fails.
  - **357 are skipped, listed in `skipped.lock` with their reasons:**

    | Tests | Reason |
    |---|---|
    | 166 | include other harness files (`propertyHelper.js` for property descriptors, `isConstructor.js`, `testTypedArray.js` and `byteConversionValues.js` for the typed-array conversions) |
    | 37 | read `Number.prototype` |
    | 37 | call `toString` |
    | 33 | call `Number` |
    | 30 | construct `Array` |
    | 10 | use `typeof` |
    | 8 | use `try` |
    | 9 | use a string |
    | 26 | other constructs that compile later (closures, objects, `assert.throws`, `null`, `for … in`, `isFinite`, `Math.hypot` of other than two arguments) |
    | 1 | does not load once `var` is `let` (below) |

    Every test of `Number.prototype.toString` is among them: compiled code formats a number only in a thrown message, which the fuzzer compares.
  - **No difference.**
- **Not checked.** `S15.8.2.10_A3` declares `var x` twice, so with `let` QuickJS-NG refuses the module at load. `luna-js2rs`'s front does not run oxc's syntax checks and compiles such a module. That is not a difference between the forms, since a module that does not load never runs; the runner skips the test.

### 11.5 As built (#518): which modules store the NaN literal, and what it costs

Measured on the i5-14490F, release, pinned to cores 0–11. Chrome is headless Chrome 155 on the same machine, running `script_gate`: a trusted module on the browser's engine, the host's passes in the engine's WebAssembly. The web build sets no `simd128`.

- **The cause of the Chrome number.** The 100k-row two-column system took 0.40 ms per frame at the commit before T3 (`18c0b904`) and 0.85–0.87 ms with T3's two host passes. With the pass before the call switched off it took 0.62 ms, with the pass after switched off 0.64 ms, with both off 0.40 ms. Each pass cost 0.23 ms, 0.77 ns a float: WebAssembly without `simd128` compares one float at a time. The pass alone, over the same rows: 0.229 ms under node's V8, 0.051 ms with `+simd128`, 0.027 ms natively, where four are compared at a time.
- **Which modules: a changed promise.** The host's passes run only for a module whose bits must be the same somewhere else:
  - a module whose manifest says `determinism = "platform"`;
  - a module that ships compiled: a library is named for it, whether a function runs from it or interpreted, so a development run stores what the shipped library stores.

  A module that is neither already gets its engine's bits from `Math`'s transcendentals and is at most `threads`-deterministic (scripting §6.6). A NaN it stores in a column keeps the sign and payload its engine left: QuickJS-NG copies a NaN with its payload and flips its sign on negation. Its records still hold the literal, since a record's setters check in every module. `ScriptSystem` keeps no float offsets for such a module, so its chunk calls look at nothing.
- **The pass looks at exponents first** (`exponents_set` in `host.rs`). A NaN has every exponent bit set, as only an infinity has besides. For a word of one `f64` or two `f32`s, `(word & exponent) + the exponent's lowest bit` carries into the sign's place when they are all set: an and, an add and an or per word, and no compare. Only a column that holds such a float is compared float by float, as before. Rows that are not runs of floats are read at their offsets, the same three operations per float.

  | One pass over 100k rows | T3 | now |
  |---|---|---|
  | three `f32`s a row, native | 0.027 ms | 0.020 ms |
  | three `f32`s a row, WebAssembly (node 24) | 0.229 ms | 0.040 ms |
  | three `f32`s a row, WebAssembly with `+simd128` | 0.051 ms | 0.051 ms |
  | two `f32`s and four other bytes a row, native | 0.201 ms | 0.106 ms |
  | two `f32`s and four other bytes a row, WebAssembly | 0.248 ms | 0.122 ms |

- **Frames after.**

  | 100k-row two-column system, per frame | before T3 | T3 | neither `platform` nor compiled | `platform` |
  |---|---|---|---|---|
  | Chrome | 0.40 ms | 0.85–0.87 ms | 0.39–0.41 ms | 0.48–0.52 ms |
  | QuickJS-NG | 21.9–22.0 ms | 22.1–22.3 ms | 21.9–22.0 ms | 22.2–22.3 ms |

  On QuickJS-NG the two passes still add 0.2 ms to the frame, though alone they take 0.04 ms; a `platform` module's frame without them is 22.0 ms. Why is not known.
- **Compiled stores are as T3 left them**, and the compiled frame is still 0.290–0.293 ms against T2's 0.230 ms. No store that keeps what is promised came within 10% of T2 on baseline x86-64. The system's loop alone (100k rows in calls of 4,096; the gate's frame adds 0.03 ms), in a bench outside the tree:

  | The loop, with each `f32` store written as | x86-64 baseline (SSE2) | x86-64-v3 (AVX2) | wasm32 (node 24) | Every stored NaN the literal |
  |---|---|---|---|---|
  | the value as it is (T2) | 0.201 ms | 0.119 ms | 0.241 ms | no |
  | a branch, the literal through `black_box` (T3, kept) | 0.250 ms | 0.251 ms | 0.263 ms | yes |
  | a select on the bits, by an integer compare | 0.257 ms | 0.126 ms | 0.288 ms | yes |
  | a select on the bits, by `is_nan` | 0.235 ms | 0.144 ms | 0.283 ms | no: LLVM makes it a float select and folds it away for a square root (item 7 of §11.4), at opt-levels 1 to 3 |
  | the value as it is, `is_nan` or-ed into a flag | 0.209 ms | — | 0.271 ms | the flag says only that the call stored a NaN |
  | the flag, and the host's pass before the call | 0.235 ms | — | — | yes, with a second copy of each system that stores the literal |
  | the value as it is, and the host's passes before and after | 0.247 ms | — | 0.323 ms | yes, with the same second copy |

  - The branch stops the loop from being vectorized (0.232 ms unvectorized with plain stores). The integer select is vectorized, but on SSE2 it is five operations for each four floats and LLVM lays the loop out four rows wide with more shuffles: no faster. In the gate it measured 0.287 ms.
  - A pass over the column costs 10% of the loop by itself and the flag 4%. Making a stored NaN the literal while a NaN the call does not store keeps its bits takes two facts: whether the column held another NaN before, and whether the call stored one. So no exact arrangement of passes and flags fits in 10% either.
  - What would: module libraries built for x86-64-v3, or with a second version of each function chosen at load, where the integer select costs 6% and the loop is 1.7 times as fast; or a narrower promise for a NaN the call does not store. Neither is decided here.
- **Tests.** `a_nan_stored_in_a_column_has_the_engine_s_bits_in_a_module_neither_platform_nor_compiled` and `a_nan_a_platform_module_stores_among_numbers_and_infinities_is_the_only_float_changed` (rows of three `f32`s, of two `f64`s, and of an `f32`, a `u32` holding a NaN's bits and an `f64`; one row and 301) in `chunks.rs`. The both-forms tests of `compiled.rs` now run their interpreted form as a module that ships compiled, with a library named that does not open, as the fuzzer does. The fuzzer's 20 seeds agree.

## 12. Agents

- **`script.describe`** of a module adds `functions`: `[{ key, at, form, reason }]` (`form` is `compiled`, `interpreted` or `stale`), so an agent sees which functions run at interpreter speed and why. Declarations are unchanged by the form.
- **`script.list`** adds per module `form`, `library` (path, or the linked name), `build`, `compiled`, `interpreted`, `stale`, `library_error`, `capture_mismatches`, `enum_errors` and `build_error`.
- **`script.eval`** is unchanged: sandboxed, on QuickJS-NG, interpreted, with the eval's grants. It can call a compiled module's API entries like any module's.
- **Docs.** `crates/luna-script/docs/script.luna` gains the operations "compile a script module" (the `[module]` section, `luna-module build`, reading the report) and "find what runs interpreted" (`script.describe`), and the new `functions` fields.

## 13. Where the code goes

| Crate | Change | Slices |
|---|---|---|
| `luna-abi` | ABI 2.6 (§5.2), `layout!`, `luna_module!(…, script = …)`, `ModuleEntries` gains `compiled` and `call` | T1, T5 |
| `luna-app` | `HostScope` and the table over it, the shadow-copy loader made public | T1 |
| `luna-js-rt` (new) | the JavaScript-semantics helpers, `JsMap`, the arena, faults and sites, the boundary encoding, cells and captures, `Entity` | T1, T2, T4 |
| `luna-js2rs` (new) | `front` (keys), the module's fingerprint, declarations, checker, typer, IR, emitter, report, `build()`, `testing`, fuzzer, test262 harness | T1–T4 |
| `luna-script` | libraries: opening, linking, checked entries, trampolines, captures, cells, the compiled scope; `luna.math` for modules that ship compiled; `functions` in describe; `script.list` fields; watch and background builds; `apply_update`; V8 removed | T1, T2, T4, T5, T7, T8, T9 |
| `luna-scene` | contract files with channels and API descriptions; `cook` ships compiled modules' libraries and `[module]` files | T6 |
| `luna` | `[module]` sections, `Project::run`'s order, `luna::module_tool` and `luna-module`, `run_web` with project modules | T6 |
| examples | the example modules built compiled in tests; `examples/mixed/armor`; the demo and gameplay projects list their modules | T2, T4, T5, T6 |

## 14. Measurements and gates

Gates are calibrated on the test machine, an Intel Core i5-14490F with an Intel Arc B580 (release builds; Chrome on the same machine for the web rows); each known number names its machine. Gates are `#[ignore]` tests run by the slices that own them, which record their medians here, with the machine, and lower each absolute gate to twice its median, as residency did.

| What | Known now | Gate, owned by |
|---|---|---|
| per-row kernel, 100k rows, emitted Rust | 0.209 ms on the i5-14490F (QuickJS-NG 16.3 ms, V8's JIT 0.261 ms, Rust in `f32` 0.137 ms; backends §4.1) | — |
| `gate.rs`'s 100k-row two-column system, compiled | T2: 0.230 ms per frame against the same system in Rust 0.153 ms in the same run (1.50×); the frame's median of 50, the same in three runs; i5-14490F, release, pinned to cores 0–11, no other test running. T3, whose float stores write the NaN literal: 0.280–0.298 ms against 0.153–0.157 ms (1.82–1.93×) in eighteen runs, at a load average of 8 to 11 while other worktrees built. Unchanged by #518 (0.290–0.293 ms against 0.153–0.154 ms): no exact store came within 10% of T2 on baseline x86-64 (§11.5). Unchanged by T4, whose dispatch makes a heap per call and whose loop is the same: 0.290–0.296 ms (median 0.2925) against 0.285–0.296 ms (median 0.2925) for the binary of `map-396` before T4, eight runs of each taken in turn, Rust 0.153–0.158 ms, at a load average of 6.6 to 9.0 | ≤ 2× the same system in Rust in the same run, and ≤ 0.3 ms — T2 (`a_compiled_100k_row_two_column_system_takes_at_most_twice_rust_and_0_3_ms`) |
| `gate.rs`'s 100k-row two-column system, interpreted on QuickJS-NG | 22.1–22.3 ms per frame with T3 (fourteen runs; the frame's median of 20), against 21.9–22.0 ms before it and 25.8–26.1 ms while every float store checked for a NaN in JavaScript (§11.4, item 4); i5-14490F, release, at a load average of 8 to 14 while other worktrees built, the same pinned to cores 0–11 and not. Since #518 the gate's module, neither `platform` nor shipped compiled, has no host pass: 21.9–22.0 ms in four runs; as a `platform` module 22.2–22.3 ms in three (§11.5) | ≤ 25 ms on the i5-14490F, set with T3: above the 22.1–22.3 ms measured and below the 25.8 ms of a NaN check per store. It was ≤ 20 ms on the Ryzen 9 9950X, where the system took 17.1 ms (scripting §6.9), which the i5-14490F never met — scripting S13 (`a_100k_row_two_column_system_takes_at_most_25_ms_per_frame_on_quickjs`) |
| `script_gate`'s 100k-row two-column system in Chrome, a trusted module on the browser's engine | 0.39–0.41 ms per frame (median of 20 batches of 10 frames; 21 runs of the page alone, and in the smoke) for a module that is neither `platform` nor shipped compiled, as at the commit before T3; 0.85–0.87 ms with T3's two host passes; 0.48–0.52 ms for a `platform` module since #518 (§11.5). Headless Chrome 155, i5-14490F. While other worktrees' builds load the machine past a load average of 12 the smoke's page measures 0.70–0.77 ms, and a `platform` module's page 0.91–0.95 ms | ≤ 0.8 ms, twice the median on the i5-14490F — #518 (`GATE_MS` in `browser_smoke.py`). It was ≤ 0.4 ms, twice the 0.195 ms of the Ryzen 9 9950X (scripting §11.4) |
| `counter`'s `scale` over 100k counters, compiled against interpreted | compiled 0.115 ms per frame, QuickJS-NG 8.62 ms (75×), the system alone in the update stage; the frame's median of 20, three runs; i5-14490F, release, pinned to cores 0–11, no other test running | compiled ≥ 20× faster than QuickJS-NG — T2 (`the_counters_scale_over_100k_counters_runs_at_least_20x_faster_compiled_than_on_quickjs`) |
| `game.combat`'s two systems, 1,000 zones and 10,000 hits a step, compiled | the two systems 3.19–3.28 ms a step compiled against 102.8–105.5 ms on QuickJS-NG (32.2–32.6×) in three runs: the step's median of 30 with the module compiled (3.24–3.33 ms) and interpreted (102.9–105.6 ms), each less the step without the module (0.05–0.06 ms: physics and logic over the same Registry, and the Rust system that sends each step's 2,000 trigger events and 2,000 timer events); 1,000 zones of five creatures, 10,000 hits on 5,000 creatures and 1,000 `Inside`s written a step; i5-14490F, release, pinned to cores 0–11, at a load average of 9 to 16 while other worktrees built | ≥ 10× faster than QuickJS-NG — T4 (`game_combat_s_two_systems_with_1000_zones_and_10000_hits_a_step_run_at_least_10x_faster_compiled_than_on_quickjs`) |
| a checked entry from QuickJS-NG, scalar arguments | 0.59 µs for `scaled(e, value, gain)` of the test library's `counter.ts`, three numbers in and one out, buffers copied in and out (median of 5 × 1M calls; the interpreted call 0.09 µs), i5-14490F | ≤ 1 µs — T1 (`a_checked_entry_with_scalar_arguments_costs_at_most_1_us`) |
| a checked entry from V8, scalar arguments | 0.271 µs before K2 and 0.236 µs with V8 encoding the arguments, for `scaled` (each the median of 5 × 1M calls), i5-14490F, release pinned to logical CPUs 8–11 | ≤ 1 µs — K2 |
| the differential fuzzer, debug build | 20 seeds (2,000 systems and capabilities, built and run in both forms) in 48 s at a load average of 1.8; the long run, 1,057 modules (227,480 functions) in an hour, 17.6 modules a minute under `nice -n 19` at a load average of 7.3 (1.9–20.6, 16 threads), other worktrees building and testing; i5-14490F | recorded, not gated — T3 |
| a one-line edit, save to the compiled library running, luna's dev profile | rustc 0.27 s for 40 systems, 1.89 s for 400, i5-14490F (backends §2.3) | ≤ 1 s for `game.combat` — T7 |
| library swap: shadow copy and `dlopen` | 0.09–1.07 ms, i5-14490F (backends §2.5) | ≤ 5 ms with the reload of `game.combat` — T7 |
| size of a compiled TypeScript-only module, stripped `cdylib` | 452 KB for 40 systems, of which 19.3 KB is the systems, x86_64 Linux (backends §2.4). T6, built by `luna-module build --release` on the i5-14490F: `game.combat` 407,488 bytes, `example.counter_js` 393,616, the mixed `game.armor` 347,080 (§7.7) | ≤ 1 MB for each example module — T6 |
| the web module, per compiled example module | T6: `example.counter_js` adds 2,033 bytes gzipped (11,564 raw) to the demo's release wasm (11,044,355 bytes gzipped without it), i5-14490F (§7.7) | recorded; ≤ 64 KB gzipped each — T6 |
| native module libraries built for x86-64-v3 (`cpu`, T6) | #518's 100k-row loop (§11.5): plain `f32` stores 0.201 ms baseline, 0.119 ms x86-64-v3; the NaN literal by an integer select 0.257 ms baseline, 0.126 ms x86-64-v3 (6% over plain stores there, 26% on baseline); i5-14490F | recorded |
| interpreted reload of a module (context and `load`) | context creation about 0.7 ms on the Ryzen 9 9950X (scripting §11.3) | recorded — T7 |

Equality is a count, so it holds on every machine: snapshot hashes, events and faults equal in both forms for every example module and every fuzzer seed (§11).

## 15. What this design does not do

- **No compiled registration code.** Top level and `load` run interpreted in every form; they run once per load and their declarations are literals.
- **No compiled strings, classes, generators, `async`, `Set`, `JSON` or comparator sorts yet**, and no checks emitted in both forms for `as`, `!` and indexing: each is a later ticket that grows the subset; until then they fall back, reported.
- **No run-time JIT** (no V8, no Cranelift) and **no custom interpreter**: a typed register interpreter measured 14× faster than QuickJS-NG (backends §6) stays the answer if a game needs faster fallbacks. *Superseded by ADR 0050 and ADR 0051*: luna's own interpreter is `luna-js`, and the typed tier is a Cranelift and WebAssembly JIT of the typed IR (§18).
- **No sandboxed compiled code.** `TRUST_NONE` runs every module interpreted; `script.eval` is unchanged.
- **No suspended stacks** across frames or reloads in any form.
- **No module library for a dropped-in mod** found by scanning `module_dirs` alone: compiling needs the project to list it.
- **No iOS target**: hot updates are designed for it and tested on desktop.

## 16. Corrections and precisions to the decisions of #400

Corrections (a decision wrong in fact as worded):

1. **Decision 2, the checked entry: "a wrong one throws what the interpreted body would throw".** JavaScript converts most wrongly typed arguments instead of throwing: `"5" * 2` is 10, `undefined + 1` is NaN, `null` reads as 0, so a function may return a value where a throw was promised, and the conversions differ per operator. The checked entry therefore runs the interpreted body on a mismatch (§4.2): that is exactly the reference behaviour, throw or coercion, by construction.
2. **Decision 5, "declarations generated at build time from contract files (the import cache writes `.luna-cache/contracts/<module>.luna` already)".** Contract files hold components, blobs, codecs, kinds and importers (`crates/luna-scene/src/contract.rs`, `contract`), not channels or API descriptions, which the examples' types need (`combat.ts` reads `TriggerEvent` and `TimerFired`; `turret.ts` uses `query`). They are written by `luna.assets` when a module loads, so a checkout has none until the project's App has run. Contract files gain channels and APIs, and `luna-module build` loads the App headless first (§7.2, §7.3).

Precisions (the decision stands; what it means against the code):

1. **Decision 7, "one `luna_module!`" for a module `luna.script` hosts.** The SDK keeps the host table in one static per binary (`HOST_TABLE`, `crates/luna-abi/src/lib.rs`), so on the web every linked module shares one table; `luna.script` cannot hand a library a table of its own. `luna-app`'s table serves both hosts through `HostScope` (§5.1).
2. **Decision 4, "records of known shape (Rust structs)".** A JavaScript object is a reference: `combat.ts` puts `h` into `hurt` and then writes `h.current`, which a struct copied by value would lose. Mutated or aliased records, arrays and maps live in a per-call arena and are referenced by index; only records never mutated or compared are plain values (§4.4).
3. **Decision 9, step 2, "luna's example modules compile entirely".** Registration code (top level and `load`) runs on the interpreter in every form by rule: it runs once per load, replicas and hot updates replay it, and its declarations are literals. "Entirely" is every callback and helper (§2.1).
4. **Decision 9, step 1, "the example modules' systems compiled".** `game.combat`'s two systems use `Map`, mutated records and array methods (`slice`, `includes`, `splice`), so they compile with step 2 (T4); step 1 compiles the systems of `counter`, `orbit`, `spin` and `turret` (T2).
5. **Decision 3, "0.1–0.3 s per edit at module scale".** At luna's dev profile (opt-level 1) a one-line edit cost 0.27 s for 40 systems but 1.89 s for 400 (backends §2.3): the range holds for modules of tens of systems, and one of hundreds is already past the "about 1 s" at which decision 3 reconsiders Cranelift. T7 measures `opt-level` 0 against 1 for the module crate (0.32 s at opt-level 0 for 400 systems) and the speed of the code each gives, and picks.
6. **Decision 3, "reloaded (under 1 ms)".** The library swap (copy and `dlopen`) measured 0.09–1.07 ms for 452 KB to 6.5 MB (backends §2.5); the module's reload also creates its interpreter context (about 0.7 ms) and runs `load()`. §14 gates the whole reload at 5 ms.
7. **Decision 2, "`with`" rejected.** Script files are ES modules, so strict, and `with` is already a syntax error there; the new rejection is of `eval` and `Function`, which today throw only when called (§2.3).

## 17. Slices

Drafts in [`compiled-scripts-slices/`](compiled-scripts-slices/), in decision 9's order (1: T1–T3; 2: T4; 3: T5; 4: T6; 5: T7, T8; 6: T9). *Revised* (§18.7): T4–T6 go on; T7, T8 and T9 are closed, replaced by J2 and E0 of [`js-engine.md`](js-engine.md) or dropped; K1, K2 and J1–J5 there continue the list.

| Slice | Contents | Depends on |
|---|---|---|
| T1 | Host side: ABI 2.6 and `HostScope`; `luna-js-rt`'s numerics and faults; `luna-js2rs::front`; `luna.script` opens, links and runs a module library (written by hand in the emitter's shape in tests): compiled systems, checked entries, trampolines, captures, faults, parallel parts, the web by name | — |
| T2 | The compiler core: `luna-js2rs` types, lowers and emits the T2 subset; `build()` and the report; `luna.math` for modules that ship compiled; `check_script_module` runs both forms; the systems and helpers of `counter`, `orbit`, `spin`, `turret` compiled with equal hashes; `luna.d.ts` gaps | T1 |
| T3 | The differential fuzzer and the test262 subset for T2's constructs | T2 |
| T4 | Records in the arena, spread, arrays, `Map`, closures and module cells, `try`; every example callback and helper compiled; fallbacks reported in describe, list, warnings and report | T2, T3 |
| T5 | Mixed modules: `layout!`, `script = …`, `src/script.rs`, `"<module>/rust"`, calls both ways, re-entry, one contract and fault scope, reload of both parts; `examples/mixed/armor` | T4 |
| T6 | Projects: `[module]` sections and forms, contract files with channels and APIs, `luna-module build`, generated crates, the `lib` setting, `Project::run`'s order, packaged libraries, the web demo running a compiled module | T5 |
| T7 | Compile on save: `watch_ms`, background builds, linking when they land, build errors; the edit-loop gates | T6 |
| T8 | V8 removed, code and docs | T4, T7 |
| T9 | Signed differential hot update | T6 |

## 18. Revision: JavaScript input, `luna-js` and the typed tier

The decisions of 2026-11-14 on map #396 and ADRs 0050–0053 change four things here: the input, the interpreter the compiled form is compared with, how a compiled module develops, and the slices after T3. The engine and the typed tier are designed in [`js-engine.md`](js-engine.md); this section says what they mean for the compiled form.

### 18.1 The input is JavaScript

- **What luna compiles** is the JavaScript the runtime loads: each file of `Program::build` after luna's transform, a `.ts` file stripped by oxc as today, a `.js` file as written. *Amended by ADR 0055:* luna loads no `.ts` file; every file is the author's JavaScript (§18.9). The `.js` may come from the author's tool: `tsc`, esbuild, swc, a bundler, another language's compiler to JavaScript. `luna.script` loads ES modules with static imports inside the module's directory (scripting §4.3), so the tool emits ES modules (`"module": "es2020"` or later, esbuild's `--format=esm`). The fingerprint is taken over the module's files as they are written (§4.1).
- **Types do not change** (§2.2): luna's declarations and proofs. A `.js` file has no annotations, so the warning for a disagreeing annotation exists only for `.ts` files luna transforms. *Amended by ADR 0055:* that warning goes with the `.ts` files.
- **What tools emit** (K1): the subset admits each construct it has in the forms `tsc` (targets ES2020 and ES2022) and esbuild (target es2020, ESM) write for it.

| Emitted | From | Admitted as |
|---|---|---|
| `var x = …` in a function | `let` or `const` in the source, or written so | a local, where no use precedes the declaration and no closure reads it before; else interpreted (`construct`, "reads `x` before its `var`") |
| `void 0` | `undefined` | `undefined` |
| `(_a = e) === null \|\| _a === void 0 ? void 0 : _a.f` | `e?.f` below ES2020 | optional chaining |
| `(_a = e) !== null && _a !== void 0 ? _a : d` | `e ?? d` below ES2020 | nullish coalescing |
| `var E; (function (E) { E[E["A"] = 0] = "A"; … })(E \|\| (E = {}));` | a TypeScript `enum`, as `tsc` writes it | a record of numeric constants, where every member is a literal and nothing else writes `E` |
| `var E = /* @__PURE__ */ ((E) => { … })(E \|\| {});` | the same `enum`, as esbuild writes it | the same |
| `Object.assign({}, a, { f })` | object spread below ES2018 | spread of a known shape (with T4) |
| renamed bindings (`count2`), `"use strict"`, `/* @__PURE__ */`, export lists at the end of a file | bundlers | nothing to type; positions through the map (§18.2) |

- **A corpus**: luna's example modules (`counter`, `orbit`, `spin`, `turret`, `game.combat`) built once by `tsc` and by esbuild at recorded versions and commands, checked in under `crates/luna-js2rs/tests/emitted/`. Each compiles to the same report (the same functions compiled, the same reasons) as its TypeScript through luna's transform, and runs with equal hashes. Builds and tests run no Node toolchain.

### 18.2 Positions through the tool's source map

A `.js` file with a `//# sourceMappingURL=` comment (a file beside it, or an inline `data:` URL) has its map read at load and composed with luna's own (the transform's, and the inlined accessors' of scripting §6.9), so faults, `script.list`'s errors and compiled code's sites name the author's `file:line:column`. A map that does not parse is ignored, and `script.list` says so once.

### 18.3 The reference is `luna-js`

From the switch (Q1) the interpreted form natively runs on `luna-js`: `check_script_module`'s interpreted runs, the differential fuzzer's and the test262 subset's. The browser smoke keeps running trusted modules on the browser's engine and sandboxed modules, evals and the script tests' driver on `luna-js` in the wasm module (ADR 0052). Until then the reference is QuickJS-NG, and T4 is measured against it.

### 18.4 The boundary still copies

Arguments and results still cross by type (§4.3) and compiled code holds no reference into an interpreter's heap (§4.4): on the web a trusted module's interpreted part runs on the browser's engine, so no other boundary could serve both. This is why T4 does not wait for `luna-js`. On `luna-js`, a checked entry becomes a native function that encodes `luna-js`'s values by the compiled signature itself, instead of the per-signature JavaScript of §5.4 (K2; gate 0.2 µs against 0.59 µs).

### 18.5 One implementation of the numbers

From K2, `luna-js-rt`'s conversions are `luna-js-num`'s, the functions `luna-js`'s operators and built-ins call (`js-engine.md` §7). `num_to_string` then prints ECMA-262's fewest digits, which `luna-js` and the browser's engine print too: T3's change for QuickJS-NG's extra digit on 54 powers of two (§11.4, item 8) is undone with QuickJS-NG. *As built by js-engine A1* (#463), the conversions already are `luna-js-num`'s: `to_int32`, `to_uint32`, the 8- and 16-bit ones, `truthy`, `sign`, `is_integer`, `js_round`, `min`, `max` and `pow` moved there with their tests, and `luna-js-rt` re-exports them under the same names. `num_to_string`, `store_f32`, `store_f64` and `hypot` are still `luna-js-rt`'s own. *As built by Q2* (#495), `num_to_string` is `luna-js-num`'s Number-to-string: its tests compare it with `luna-js`, which writes the fewest digits for a power of two (2^149 is `7.1362384635298e+44`), so T3's extra digit is undone (`num_to_string_of_a_power_of_two_has_the_fewest_digits_that_read_back`).

### 18.6 Recursion compiles

T2 kept recursion interpreted because compiled code's native stack has no limit that matches QuickJS-NG's bytes of C stack (§3.6). `luna-js` counts its stack in slots (`js-engine.md` §12.3), so from K2 a compiled call charges the slots `luna-js` charges for the same function's frame, read from the engine at link time, and a recursion fails at the same depth in both forms natively. K2 bounds the native stack a compiled frame takes and checks that the script threads' stacks hold the limit.

### 18.7 The typed tier and what happens to the slices

- **The typed tier** is a third form of the same IR (ADR 0051, `js-engine.md` §16): module tests, the fuzzer and the test262 subset run interpreted, compiled and through it; `script.describe` gives a function's form as `jit`, and `script.list` counts them. It replaces compile on save.
- **T4** goes on now, on QuickJS-NG; each construct it admits is admitted in its tool-emitted forms too (§18.1). Its gate compares with the interpreted reference of the day.
- **T5** is unchanged; a mixed module's script part may be `.js`.
- **T6** gains the `jit` setting per build in the project's module sections (`js-engine.md` §16.1); `form` is unchanged.
- **T7** (compile on save) is closed, replaced by J2; **T8** (V8 removed) is closed, replaced by E0; **T9** (signed hot update) is closed, dropped.

| Slice | Contents | Depends on |
|---|---|---|
| [K1](js-engine-slices/K1.md) | JavaScript input: the emitted forms of §18.1, the corpus, composed source maps | T3 |
| [K2](js-engine-slices/K2.md) | The compiled form on `luna-js`: `luna-js-num` shared, native checked entries, recursion compiled, the digits of §18.5 | Q2, T4 |
| [J1](js-engine-slices/J1.md)–[J5](js-engine-slices/J5.md) | The typed tier natively and on the web (`js-engine.md` §19.4) | T3, T4 |

### 18.8 As built (K1)

- **The emitted forms** (`luna-js2rs`'s `check.rs`, `decl.rs`; tests in `tests/emitted.rs`):
  - **`var`.** A `var` is a local, as a `let` in its place would be, when it is declared once, in a block (a function's body, a block statement, or the head of a `for`), and every read and write of it comes after the declaration and inside that block. A statement of a block runs only after the ones before it, so such a variable holds the declaration's value wherever it is used. Anything else keeps the function interpreted (`construct`): "reads `x` before its `var`", "reads `x` outside the block its `var` is in", "declares `x` with `var` more than once", "declares `x` with `var` outside a block". `for (var i = 0; i < chunk.len; i++)` is the rows loop when `i` is such a local. Closures do not compile yet; the slice that admits them must keep one captured `var` shared by every turn of a loop, where a `let` is one per turn.
  - **`void 0`** is `undefined` wherever `undefined` is: as a value, in `x === void 0`, and in the test of an `if` that narrows.
  - **`?.` and `??` written out.** `x == null ? void 0 : x.f` is `x?.f` and `x != null ? x : d` is `x ?? d`, with `tsc`'s test `x === null || x === void 0` (and `!== … &&`) or esbuild's `== null`, where `x` is a variable or a temporary the test assigns, `(_a = e)`. As with the operators, a chain reads one field. A temporary is a variable declared without a value (`var _a;`, `var _a, _b;`): it is no local, and holds a value only inside the conditional that assigns it, so a tool may use one temporary for several operators, and any other use of it keeps the function interpreted ("uses `_a`, which is declared without a value"). That is also what a hand-written `let x;` now gets, at its first use, where it was "declares a variable without a value" at the declaration.
  - **Enums.** An enum is its members' numbers where it is read, in exactly two shapes; anything else is an ordinary variable or object, and its readers run interpreted (`capture`).
    - **The shapes.** `var E;` and, as a statement of the file, `(function (E) { … })(E || (E = {}));` (`tsc`, also behind `export var E;`); or `var E = /* @__PURE__ */ ((E2) => { …; return E2; })(E || {});` (esbuild; swc's `function` form too), whose function returns its parameter as its last statement. Either way the variable is a `var` declared once, by a statement of the file itself (not in a function, a block or a loop), the function takes one parameter, and every statement of it is `E[E["Name"] = number] = "Name";`, the outer string being the member's name and the number a literal that is finite (a minus sign included). A member may not be named `__proto__`.
    - **What falls back, and its reason.** `var E;` filled by a call with `E || {}`, or `var E = call` with `E || (E = {})`, with no `return` of the parameter, or with an expression body: no enum, so "captures 'E', which has no value", "which luna cannot type" or "which is assigned after it is initialised". A second declaration of `E` (`var E = {…}`, `for (var E of …)`), a `let`, a declaration or a call inside a function, a block or an `if`: the same reasons, or "which is declared with `var` more than once" or "inside a block or a loop". Two calls that fill one variable (a merged enum): "an enum that is written or handed on after its declaration". A string member or a computed value, in either shape: "an enum with a member that is not a number literal". Any other statement in the function (a namespace as `tsc` writes it, a member whose slot is assigned something else than its name, `__proto__`, a value that is not finite): "a namespace or another object that a function fills, not an enum".
    - **Every other use, in every file, reads a member where a value is read.** The rule is stricter than §18.1's "nothing else writes `E`", since an enum is an object any code may change, and it allows by a list: a use counts only when it is `E.Name`, `Name` a member, in a place known to read a value (an operand, a condition, an argument, an initialiser or a default, the right of an assignment, an element or a property of a literal, a `case`, a `return` or `throw`, a statement of its own, the object or the index of a member access), seen through parentheses and what only tells TypeScript a type (`!`, `as`, `<T>`, `satisfies`). Every other use is taken to write the enum or hand it on, whether it is known to (an assignment to `E` or to a member, `(E.Name as number) = 9`, an update, a `delete`, a destructuring into a member, the head of a `for…of`) or not known at all (`E` passed to a function, `E[x]`, a tagged template, a read of a name that is no member, `export default E`): "an enum that is written or handed on after its declaration". The file that declares the enum may export it, by any names. A file, the enum's own among them, may import it by one of those names, `default` among them, and read members; a file that imports it and exports it again, a namespace import or a re-export of its file (`export … from`, in the enum's own file too), and a dynamic `import()` anywhere in the module, hand it on. So a reverse lookup (`E[value]`) anywhere costs the module its compiled readers of `E`; admit it when a module needs it.
    - **A reader captures nothing of its enum**: the members' numbers are in its Rust, and a helper that calls a reader of another file's enum compiles. What keeps the numbers true is the rule above and the two rules below on when compiled code runs and what is checked before it does.
    - esbuild writes a member read in the enum's own file as the number (`4 /* Run */`), so member reads come from `tsc`, and from esbuild across files it does not bundle.
  - **Captured `var`.** A function captures a `var` of the file's top level or of `load` only when it is declared once, by a statement of the file or of a function's body: a second declaration assigns it again ("which is declared with `var` more than once"), and one inside a block, an `if` or a loop may never run ("which is declared with `var` inside a block or a loop"). As before, nothing may assign it after its declaration. A callback registered by a function declaration inside `load` captures no local of `load`, `const` or `let` included: the declaration is hoisted, so `load` may call it above the local's declaration ("which `load` declares, from a function that `load` may call before the declaration"). An arrow or a function expression runs only after its own line, so the position of the registration is enough for it.
  - **Imports.** A named import resolves to a binding the other file declares and exports itself. A name the other file passes on from a third (`export * from`, `export { x } from`) is not followed, whatever the file declares under that name: the importer runs interpreted ("imports `x`, which `mode.js` does not export from its own top level"). A read of a member an enum does not have is a reason too ("reads `.Name`, which its enum does not have").
- **When a library is used, and when its code runs** (`luna_js2rs::fingerprint`, `luna-script`'s `library.rs`, `raw.rs`, `runtime/luna.js`; tests in `tests/javascript.rs`, `tests/library.rs`, `luna-js2rs`'s `tests/front.rs`). Rules over single functions kept having holes: what a function's code is depends, in the end, on the whole module (a declaration added to `load` hides the variable a helper captures by name; a statement moved below a registration; a caller's arguments type its callee). Four rules replace them.
  - **A library is built from a module as a whole and used only for exactly that module.** The fingerprint is one 64-bit FNV-1a per module, over the compiler's version (the crate's), the module's name, every file of the module (path and bytes, in the order of the paths; the files are the entry and what it reaches by imports, as `Program::build` reads them) and each contract module it is typed against (its components, channels and API tables as the host describes them), every part with its length. The description holds the fingerprint and the contracts' names; at the link the host computes the same hash from the files it loaded and the contracts of the modules it requires. Equal: every function of the library is linked. Different: none is, every function the library compiled is `stale`, the module runs interpreted (or through the typed tier, which compiles afresh), and `script.list` gives the reason as `library_error` with both fingerprints. The hash is of bytes: a comment or a space is an edit like any other, as is an edit of another file, a file more or less, an import of another path. **The cost**: any edit makes the whole library stale until it is built again; the typed tier covers the gap while developing, and a hot update of a compiled module's sources runs interpreted until a build of them ships. What the fingerprint does not hold: the API tables the module itself provides, which its own files register and so stand for; the layouts the library was typed against are compared with the Registry's at the first compiled registration, as before (§5.4); and a change of the compiler that keeps the crate's version is not seen, so a change of what `luna-js2rs` emits for the same input comes with a new version.
  - **Compiled bodies run only once the module's top-level code has finished.** The runtime knows when: the host evaluates the entry, which evaluates every file, and then calls `load`. Until that call a checked entry (§4.2) runs the interpreted body, whatever it captures; callbacks are registered by `load`, after it. So a helper that a file's top level calls reads what the interpreter reads there (a `var` still `undefined`, an enum not filled yet, a `const` before its declaration) and throws what it throws. Each context of the module, a replica too, knows it for itself.
  - **Enums are checked once, when the top-level code has finished.** The description lists the enums its functions were compiled against (`enums`: file, variable and each member's number) and, per function, the ones it or a function it calls reads. The enum's file hands the runtime a way to read the variable (`__luna_enum(id, () => E, members)` after the file's code), and before `load` runs the runtime looks at each: the variable holds an object, and every member is a data property of the object's own whose value is the compiled number (`Object.is`, which is strict equality that also tells `-0` from `0`). A function with an enum that fails is not linked, in any context of the module: it and its callers run interpreted, `script.describe` gives them as interpreted with the reason, and `script.list` gives `enum_errors`, each naming the enum, its file and what differs. This holds what no rule over the source sees: an accessor on `Object.prototype` named like a member, a write at the top level through a path the rule above does not follow.
  - **A capture that cannot be read is a mismatch, not an error.** A helper's captures are read by name at its first entry (at every entry for a helper declared inside a function). When reading them throws (a `const` or `let` before its declaration) or gives a value of another type than the helper was compiled for, that call runs the interpreted body, which may never read the capture, and the next call tries again. `script.list` gives `capture_mismatches`: per such helper its `key`, how many `calls` ran interpreted for it and the last `reason`. A callback's captures are taken once, when `load` registers it; a value of another type there fails the load, as before.
  - **Outside these rules:** a write to an enum's member after loading, from a function body, through a path the allow-list does not see, is the one thing only the static rule guards.
  - **Bundles.** Renamed bindings, top-level `const` as `var`, `"use strict"`, `/* @__PURE__ */` and an export list needed no change (the test compiles an esbuild bundle of two files). A minified bundle renames the imports (`system as s`) and `load`; the front names a module's functions by `system(`, `capability(`, `api.provide(` and `load` as written, in TypeScript too, so such a module runs interpreted.
  - **swc** was not run (it is not installed, and K1 fetched only `typescript` and esbuild). Its shapes for these constructs, as far as they are known here, are `tsc`'s test with other temporary names and `var E = /*#__PURE__*/ function(E) { …; return E; }(E || {});`; the tests hold one case of each, written by hand and said to be, and both type. Nothing in the tests or the corpus is swc's own output.
  - **Not built:** `Object.assign({}, a, { f })`, the form tools write a spread in below ES2018, which no target of the corpus is: T4 compiles the spread, and a function with `Object.assign` runs interpreted ("calls `.assign` of `Object`").
- **The corpus** is `crates/luna-js2rs/tests/emitted/<tool>/<module>/`, built by TypeScript 7.0.2 and esbuild 0.28.2: each module's files as the tool wrote them, with their `.js.map`.
  - **The examples**: `counter`, `orbit`, `spin`, `turret` and `game.combat`, each module's file and its test file, in `tsc-es2020`, `tsc-es2022` and `esbuild-es2020`; and `counter`, which uses `?.` and `??`, also in `tsc-es2019` and `esbuild-es2019`, where the tools write the operators out. A test runs a module from a copy of the example's directory with the tool's files in place of the TypeScript.
  - **The forms the examples do not hold**, four small modules whose TypeScript is in the corpus's `src/`: `ops` (the operators written out), `enums` (an enum of the reader's file, one it exports and one imported from another file) and `computed` (an enum with a computed member and one with a string member, read from another file: both readers run interpreted with the same reason in either tool's shape) in `tsc-es2019` and `esbuild-es2019`, and `bundle` (two files that each declare a `count`) in `esbuild-bundle`. The tests of the forms read these files, not transcriptions: `ops` compiles to the same Rust as its TypeScript through luna's transform, `enums` to the same Rust as with the members' numbers written out, and it runs with the same result in both forms.
  - **The record.** `emitted.toml` lists each tool's version, command and modules, and each module's source directory and files; `build.sh` beside it runs the commands from the repository's root, and reproduced the ES2020 and ES2022 files byte for byte. A test holds the record to the corpus: every directory has exactly the files the record says a tool wrote, and each source map names the TypeScript it was built from. The versions and commands themselves are what no test can check. `tsc` takes `--noCheck`, since luna's declarations are not on its path and the check changes nothing it emits.
  - Every example compiles to the same report as its TypeScript, per tool: `counter` 4 functions compiled and 2 interpreted, `orbit` 1 and 2, `spin` 1 and 1, `turret` 3 and 2, `game.combat` 0 and 3, with the same reasons. Each passes `check_script_module` (its contract, docs and capabilities, and its tests in both forms with equal hashes).
  - With T4 every callback and helper of the examples compiles, in the TypeScript and in each tool's output alike: `counter` 5 functions compiled and 1 interpreted, `orbit` 2 and 1, `spin` 1 and 1, `turret` 4 and 1, `game.combat` 2 and 1, the one interpreted being `load` by rule; `the_example_modules_built_by_tsc_and_esbuild_compile_as_their_typescript_does` checks it. At ES2019, ES2020 and ES2022 the tools keep T4's constructs as written (object spread, `for…of`, `try`, `new Map`), so what they change is `var`, `void 0` and the operators written out, which the fuzzer writes over T4's constructs too and the 20 seeds compare.
  - At ES2020 and ES2022 the tools write none of the forms above for the examples: they strip the types, and esbuild also gathers the exports in a list and writes numbers its own way (`4294967295`, `1e4`). TypeScript 7 has no ES5 target.
- **The fuzzer** writes a `var` for one declaration in three whose name the function declares once, `void 0` for every other `undefined`, and each `?.` and `??` in turn as the author writes it, as `tsc` writes it out and as esbuild does, over the temporaries `_a` and `_b` that the function's first line declares. The form is chosen by a count, not by the generator's random numbers, so a seed gives the functions it gave before. The 20 seeds write each form at least 100 times and find no difference (62 s in debug on the i5-14490F while other worktrees built). A ten-minute long run, of seeds 117620193165312 to 117620193165540, ran 228 modules (48,878 functions; 1,465 faults compared and left out) and found none either; the hour's run was not repeated.
- **Source maps** (`luna-script`'s `source.rs`, `transform.rs`; tests in `tests/javascript.rs`). A `.js` file's source map comment names its map: a file, by a path from the `.js` file that stays inside the module's directory (percent escapes decoded), or a `data:application/json;…base64,` URL. The comment is the last `//# sourceMappingURL=` comment after the file's last statement, taken from the parse: the same text inside a string, or above code, names no map. A position goes through luna's own map of the file (the inlined accessors and a library's rewrites), then to the thrown value's inside a `throw`, then through the tool's map; a compiled site goes through the tool's map when the library is linked. The author's file is named by its path from the module's directory: `sourceRoot`, put before the map's source as it is written (`webpack:///` keeps its slashes), and the result taken from the directory of the map, as the source-map specification has it, or of the `.js` file for an inline map. So it is `../src/main.ts` for a module that is a tool's output directory beside `src`, whether the map is beside the `.js` file or in a directory of its own; an absolute path or a URL is kept. A position on a line the map has nothing for stays the JavaScript's.
  - A map that cannot be had (it does not parse, its file is missing or outside the module's directory, an inline one is not base64 JSON) is ignored, and `script.list` gives the first such file and reason as the module's `source_map_error`, set at each load. An index map (`sections`) does not parse.
  - `script.describe`'s `at`, the build report and the build's warnings stay positions in the `.js` file, as the function keys are: `luna-js2rs` reads no map.
  - Not verified here: the browser backend. It maps a position to the module's JavaScript and then takes the same path through `Program::remap`; the browser smoke was not run.
- **Annotations.** Nothing to build: `luna-js2rs` warns of a disagreeing annotation where it reads one, and a `.js` file has none.
- **Tests.** The Apps of `spin`, `turret` and `game.combat` need `luna.scene`, `luna.physics` and `luna.logic`, so `luna-js2rs` and `luna-script` take those crates as dev-dependencies, and `luna_script::testing::module(make_app, dir)` gives a module as the compiler takes it (its files, the contract modules it imports, the tables it provides). T3's test262 runner still turns `var` into `let`.
- **Docs.** `luna.script`'s docs had no operation for compiling a module; `op.script.compile` (`crates/luna-script/docs/compile.md`) is new, and `script.list`'s entry describes `source_map_error`.

### 18.9 Revision: JavaScript only (ADR 0055)

The user's decisions of 2026-11-16 (ADR 0055, design [`js-syntax.md`](js-syntax.md)) change the input once more: luna reads JavaScript only, through the parser of `luna-js` (`luna_js::syntax`), which the compiler and `luna-script` share, and TypeScript is compiled by the author's tool. For the compiled form (slice Y2):

- **The input** is the `.js` files of the module as the author or the author's tool wrote them; a `.ts` file is a load error (`js-syntax.md` §15.1). The fingerprint is over those files, as §18.8 has it.
- **Annotations are gone from the compiler**: the warnings of §2.2 for a disagreeing annotation and for a callback's parameter annotated other than `Chunk`, `CapabilityContext` or `ApiContext`, and the reasons `as`, `<T>`, `!` and `satisfies` gave. Type checking a TypeScript source is `tsc`'s, against luna's generated declarations (§7.6).
- **Exports the Rust part calls are declared in Rust** (§6.2, §6.5): in `src/script.rs`, `luna_abi::script_exports! { fn absorbed(reduction: f64) -> f64; }`, with parameter and result types `f64`, `bool` and `luna_js_rt::Entity`, and `()` for no result. The build script reads it with `syn`; a declared function the entry file does not export, or exports with another number of parameters, is a build error naming both; an export without a declaration has no Rust symbol. The run-time check of each `return` takes its type from the declaration.
- **Enums from plain JavaScript** (§18.8's rule otherwise unchanged): a `const` declared at a file's top level whose value is an object literal of number literals, or `Object.freeze` of one, is an enum like the emitted shapes, held to the same allow-list of uses and checked by `__luna_enum` when the top-level code has finished.
- **The corpus** keeps its tool output; the five examples' TypeScript it was built from moves to `crates/luna-js2rs/tests/emitted/src/<example>/`, and the examples themselves become JavaScript, so `the_example_modules_built_by_tsc_and_esbuild_compile_as_the_example_s_javascript_does` compares the tools' output with the JavaScript an author writes (Y3).
- **The differential fuzzer** writes JavaScript, and a mixed module's exports with their Rust declarations.

**As built (Y2).** `luna-js2rs` parses with `luna_js::syntax` (luna-js without `intl`) and reads scopes from its `Analysis` through a small adapter (`sema.rs`); the compiler's fingerprint hashes `luna-js`'s `src/syntax` with its own sources, and its lock part `syn` alone. A declaration of `script_exports!` takes `f64`, `bool`, `Entity` or `()` and may carry doc comments; `rust.d.ts` lists the declared exports in a comment. A function a module exports without a declaration still compiles, or runs interpreted with its reason, as any function; it gets no Rust symbol and no warning. Plain enums are found by a pass over the top-level `const`s; a spread, a method, an accessor, a computed or shorthand key, `__proto__` or a value that is not a finite number literal makes the object an ordinary one, whose readers capture it with the usual reason. Not built: the fuzzer does not write mixed modules; their exports are covered by `crates/luna-js2rs/tests/mixed.rs` and the `armor` example's edges.

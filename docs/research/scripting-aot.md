# Compiling script modules to Rust ahead of time

Research for the scripting map (#166), following `docs/research/scripting.md`, `docs/design/scripting.md` §5.10 (a script module's shape is statically analysable) and ADR 0023 "Future options" (compile script modules to Rust source modules).

Question: can luna translate a script module's systems into Rust source ahead of time, so that a script ships as compiled code (a shared library natively, linked into the engine's wasm on the web)? Two inputs were tried: **A**, QuickJS-NG bytecode, read from the live closures and run against the same runtime objects with fallbacks to the interpreter; **B**, the typed TypeScript source, read from oxc's syntax tree into plain Rust with no JavaScript engine at run time.

Notes: researched 2026-11-09 on the branch `worktree-agent-a0650dea356daeee3`. Every number was measured with the harness in `research/scripting-aot/` (§3), on the build machine (Ryzen 9 9950X), natively in release, pinned with `taskset -c 0-11`. Facts about QuickJS-NG cite its source: **V** is the copy luna links (vendored by `rquickjs-sys` 0.14.0), **M** a full clone of `quickjs-ng/quickjs` (master `d4187c7`, 2026-11-08). "Derived" marks a conclusion drawn from cited facts or measurements rather than stated by a source.

---

## TL;DR

- **Both work, and both run luna's systems at about Rust speed.** On real `luna-ecs` with luna's own `luna.js` runtime and view accessors, the translated systems run integrate and the 8-system frame at 1.15–1.26× hand-written Rust (V8: 2.0–3.9×), random `get` at 1.4–1.5× (V8: 59–72×) and events at 6.6–7.8× (V8: 76–81×), at 100k and 1M entities. That is 1.6–50× faster than V8 and 45–400× faster than interpreted QuickJS-NG (§4). Every run leaves the World bit for bit as the interpreter does.
- **V8's large gaps are luna's runtime, not the JIT.** `get` and `send` allocate a buffer and an object per call in `luna.js`; V8 runs plain view loops at 2–4× Rust. Making those two calls allocation-free is a cheaper win than any translator (§4.1).
- **The script-side work is translatable because luna's API makes it so.** A system is a loop over typed views; every access is a call of a known accessor; numbers can be typed statically (integer or double) without changing a single result bit. Both translators use the same type lattice and get the same code quality; the input matters less than expected.
- **A (bytecode) is the better runtime story, B (TypeScript) the better build story.** A keeps QuickJS as the source of truth: a system that does not translate, a call whose entry check fails, or a script that changed since the build runs interpreted, with the same closure state, and fuel can be counted as QuickJS counts it. But it reads QuickJS-NG's private structures and a bytecode whose format changes every minor release (§1.8), and on the web it needs QuickJS in the build and a second set of struct offsets. B needs nothing at run time and links into wasm32 as plain Rust, but it is all-or-nothing per module, owns the module's state in Rust, and cannot match QuickJS's fuel count.
- **Recommendation: pursue neither now; keep B as the option to build first if a need appears** (§9). The measured gain is real but the need is not there yet: V8 already runs view loops at 2–4× Rust natively and the browser's engine does the same on the web, its large gaps on `get` and `send` are fixed more cheaply in `luna.js`, Rust modules cover hot code that must be fast everywhere, and both translators would add a subset language, a second backend to keep equal to the interpreter, and (for A) a hard coupling to QuickJS-NG internals. If one is built, B is the one: its coupling is to luna's own API, which luna controls, and it fits the linked-module path (S12) unchanged. §9.2 sketches the slice.

---

## 1. The bytecode as an input

### 1.1 Which QuickJS-NG luna runs

V reports itself as 0.16.2 but uses `BC_VERSION 28` (`quickjs.c:38478`); the tag `v0.16.2` has 27. Its `quickjs.c` and `quickjs.h` are byte-identical to M commit `3a50dc5` (2026-09-13), between `v0.16.2` and `v0.17.0`; rquickjs applies no patches. A translator therefore pins a commit, not a version number.

### 1.2 Opcodes

`quickjs-opcode.h` declares 252 final opcodes (`DEF`), 19 temporaries (`def`, only during compilation) and 30 operand formats (`quickjs-opcode.h:26-57,275-299`). 0…184 are the ordinary opcodes, 185…251 the 67 short forms (`push_0`, `get_loc0`, `goto8`, `call1` …), always on in NG. Operands are native-endian and fixed-size per format: local, argument and var-ref indices (u16 or implied), atoms (u32, remapped by the serializer), constant-pool indices, and jump targets relative to the operand. Arithmetic handlers inline int32 and float64 fast paths before `js_*_slow` (`OP_add` widens int32 overflow to float64, `quickjs.c:20100-20135`).

Groups: constants; stack shuffles; locals, arguments and var refs (with TDZ-checked forms); globals by atom; property access (`get_field`, `get_field2` for method calls, `get_array_el`, private fields, `super`); calls (`call`, `call_method`, `tail_call*`, which are not frame-reusing); control flow (`if_false`, `if_true`, `goto`, `return`); exceptions (`catch`, `gosub`, `ret`, `nip_catch`); iterators; generators and async (`yield`, `await`, `initial_yield`, `return_async`); `with`/eval; arithmetic and comparison; explicit resource management (`using_*`).

### 1.3 The stack machine

`JS_CallInternal` (`quickjs.c:18034-20942`) allocates one frame per call (`alloca` of arguments, locals and the operand stack), polls interrupts at entry and dispatches by computed goto. **Stack depth is static:** `compute_stack_size` (`quickjs.c:36698-36885`) walks the control-flow graph and rejects any function where two paths reach a pc with different depths or different active `catch` (`quickjs.c:36657-36695`). So "slot k at pc p" is a static name, and every operand-stack slot can become a Rust local (derived). The only dynamic jump is `ret` (the end of a `finally`), whose targets are the finite set of `gosub` return sites, so it compiles to a `match` (derived).

### 1.4 Closures and var refs

A closure (`JSObject` of class `JS_CLASS_BYTECODE_FUNCTION`) holds its `JSFunctionBytecode` and an array of `JSVarRef*`, one per closure variable (`quickjs.c:17562-17608`). A var ref's `pvalue` points into the creating frame while it is open and at its own `value` once the frame returns, so `*var_refs[i]->pvalue` reads a captured variable in both states (`quickjs.c:469-497,17788-17811`). Module top-level bindings are closure variables of the module function (`quickjs.c:36907`), so a system's `run` reaches the module's handles, constants and state through `get_var_ref` by index. Layouts on x86_64 (derived from the field types, confirmed by the prototype reading them): `JSObject.u.func.function_bytecode` at 48 and `var_refs` at 56; in `JSFunctionBytecode`, `byte_code_buf` at 24, `byte_code_len` at 32, `closure_var` at 48, `arg_count`/`var_count`/`stack_size`/`closure_var_count` at 56/58/62/66, `cpool` at 80; `JSVarRef.pvalue` at 24; `JSClosureVar` is 8 bytes with `closure_type:3, is_lexical, is_const` in byte 0 and the name atom at 4. Since M `9de2921` (v0.16.0) the reference count sits in an 8-byte arena header before every allocation (`quickjs.c:286-298`), so a Rust mirror cannot even inline `JS_DupValue`. These structures changed 2–5 times a year (`git log -L` over `v0.10.0..master`); on wasm32 `JS_NAN_BOXING` makes `JSValue` 8 bytes and pointers 4, so every offset differs.

### 1.5 Exceptions

`try` emits `catch L`, which pushes a catch-offset value; `finally` bodies are subroutines entered with `gosub` and left with `ret`; unwinding pops the operand stack down to the nearest catch offset and jumps there (`quickjs.c:19246-19359,20894-20927`). Because the active handler is static per pc (§1.3), each fallible operation can become "on error, release slots k…depth and jump to the handler" with no runtime scan (derived). Interrupts and out-of-memory are uncatchable (`quickjs.c:8642-8646`) and must bypass handlers. Exceptions live in `rt->current_exception`, not in return values, so compiled code that interoperates with C builtins must use the same convention.

### 1.6 Generators and async

A coroutine's frame lives on the heap from the start (`async_func_init`, `quickjs.c:21123-21165`); `yield` and `await` only store `pc` and `sp`, and resumption re-enters `JS_CallInternal` at that pc (`quickjs.c:18076-18097,20828-20842`). Compiled code would be a resumable state machine with a heap frame of fixed shape (derived), and would have to reproduce the private `JSAsyncFunctionState` plumbing to interoperate with QuickJS's generator objects.

### 1.7 `with` and `eval`

Every binding is resolved at compile time to a local, an argument, a var ref or a global by atom (`resolve_variables`, `quickjs.c:33852-34289`). Dynamic lookups exist only inside a `with` block or below a sloppy-mode direct `eval` (`with_*`, `make_*_ref`, `eval`, `apply_eval` opcodes, `quickjs.c:34515-34570`). luna's script modules are ES modules (strict mode), so `with` cannot appear; a function containing any of those opcodes can simply stay interpreted.

### 1.8 Format stability

The serialized form (`JS_WriteObject`, `quickjs.c:39255-39305`) is a version byte, a checksum, an atom table and the tagged object tree; bytecode atoms are remapped in place, predefined atoms by number. It is endian-dependent and unchecked: "the bytecode format is linked to a given QuickJS version. Moreover, no security check is done before its execution" (M `docs/docs/developer-guide/intro.md:62-65`). **`BC_VERSION` changed in every minor release since v0.10.0** (20 → 29 between 2025-03 and 2026-10), and the reader rejects any mismatch (`quickjs.c:40483-40487`). The opcode table itself has not changed since v0.15.0 (2026-05), but emitted sequences still move without a version bump (M `03f4950`, peephole for negation plus branch, 2026-09-17). Bellard's QuickJS numbers its 250 opcodes differently. Verdict (derived): the bytecode is a private per-commit ABI. A translator must read bytecode produced by the same `quickjs.c` that is linked, assert the commit, and expect work on every QuickJS-NG minor release (about every 1–2 months in 2026).

### 1.9 Fuel

`ctx->interrupt_counter` is decremented at every `JS_CallInternal` entry and at **every** `goto`, `if_true` and `if_false` (taken or not, all widths), and the interrupt handler runs every 10,000 (`quickjs.c:556,18074,19151-19245`). Some builtins (`Array.prototype.forEach` …) poll too. The counter is a private field with no accessor. Matching QuickJS's fuel exactly is possible from bytecode, not from the source: the count depends on the final instruction sequence after peephole passes (derived).

### 1.10 The subset luna systems use

The bench module's 11 systems (§3.2) compile to 1,061 instructions using **38 distinct opcodes** of 252:

| count | opcodes |
|---:|---|
| 258 | `get_loc_check` (NG keeps TDZ checks on `const`/`let` locals) |
| 97 + 97 | `get_field2` + `call_method` (every view accessor and `chunk.*` call) |
| 66 + 66 | `set_loc_uninitialized`, `put_loc` |
| 53 | `get_var_ref_check` (component handles, constants, module state) |
| 48, 47, 40 | `push_i32`, `drop`, `get_arg` |
| 31, 30, 20, 10, 4, 1, 1, 2 | `mul`, `add`, `lt`, `sub`, `gt`, `lte`, `div`, `mod` |
| 27, 19, 5 | `if_false`, `goto`, `if_true` |
| 27 | `get_field` (`chunk.len`, row fields) |
| 18, 18, 14, 12, 11, 8 | `swap`, `put_loc_check`, `post_inc`, `neg`, `return`, `dup` |
| 6, 6, 3, 3 | `to_propkey`, `get_array_el`, `put_array_el`, `is_undefined_or_null` |
| 4, 3, 1 | `get_var` (`Math`, `Infinity`, `undefined`), `strict_eq`, `strict_neq` |
| 2, 1, 1, 1 | `define_field`, `object`, `push_const`, `put_var_ref_check` |

No exceptions, iterators, closures created inside a system, generators, strings or `with`. The hot paths are accessor calls (`get_field2` + `call_method`), TDZ-checked locals and number arithmetic: exactly what a typed translation removes. luna's example modules add optional chaining and `??` (`chunk.get(...)?.value ?? 1`), systems with no `return`, `Math.max`, API calls with object and array literals (`physics.raycast({ origin: [...] })`), `throw new Status(...)` in capability handlers and template strings (§6.6).

### 1.11 Prior art

- **ChowJS** (MP2 Games, closed; https://mp2.dk/techblog/chowjs/): QuickJS bytecode to SSA, function-local type inference, C, native; falls back to the interpreter for `eval` and similar. 11.1 ms per frame against 35.8 ms for V8 without JIT and 43.4 ms for its own interpreter on console hardware. The closest precedent to A.
- **quickjs-jit** (Longbridge, a fork of rquickjs 0.14 on quickjs-ng `0fdea21`, 2026-11; https://docs.rs/crate/quickjs-jit/latest): a tiered JIT with checked int32 arithmetic and deopt counters. It states that "the JIT ABI depends on internal QuickJS structure layouts" and rejects mismatched versions at startup: the coupling of §1.4 and §1.8, accepted by a team shipping it. 27–49× over QuickJS on scalar code, about 1× on collections, strings, closures, exceptions and async.
- **QuickJIT** (bnoordhuis, https://github.com/bnoordhuis/quickjit): bytecode to C at run time, compiled with tcc. Stale since 2023.
- **Static Hermes** (https://github.com/facebook/hermes/blob/static_h/README.md): JS/TS to C. Untyped code compiles to generic helper calls and ran *slower* than the interpreter in its author's example (2388 ms vs 2086 ms); with a type hint 278 ms, then 6 ms after inlining (https://tmikov.blogspot.com/2023/09/how-to-speed-up-micro-benchmark-300x.html). The closest precedent to B, with sound types that change semantics (out-of-bounds reads throw).
- **Porffor** (https://github.com/CanadaHonk/porffor): JS to Wasm and C, alpha; ~50% of test262 in 2024.
- **AssemblyScript** (https://www.assemblyscript.org/status.html): a TS-like language to Wasm with explicit `i32`/`f64`, no `any`, unions, closures or exceptions, and no dynamic fallback.

Takeaway (derived): every published win comes from typing numbers, inlining and removing dispatch; translating untyped operations one by one into runtime calls buys nothing. Both prototypes therefore type everything they translate and reject or fall back on the rest.

---

## 2. The prototypes

### 2.1 What both share

The **type lattice**: `Nat` (an integer known to be ≥ 0 and below 2^53, an `i64`), `Int` (an integer below 2^53 in magnitude), `Num` (any number, an `f64`), `Bool`, and luna's runtime objects as compile-time types: the chunk, a view of a query term, a row from `chunk.get`, the events of `chunk.events`, a module-level `Float64Array`. A variable's type is the join of what is assigned to it. Integer types never hold −0, so operations that can produce it (negation, a product with a possibly negative factor, `%` by a non-constant) give `Num`. With that rule every result is bit for bit JavaScript's, without guards: an integer is only used where the double would have held the same integer.

**View access** becomes a load or store at `base + row * stride + offset` with typed-array semantics kept exactly (`bench/src/aot.rs`): a row outside the view reads `undefined` (NaN in arithmetic) and a store there does nothing; `f32` stores round as `Float32Array` does; `u32` stores apply `ToUint32`; a row that is not an integer indexes elements as the accessor's typed array would. `chunk.get` is the same host function the interpreter calls (`read_component`), returning a row or `undefined`; `chunk.send` writes the record's bytes and calls `events_send`; `chunk.events` reads `read_events`. `Math.sqrt/abs/floor/ceil/trunc/fround/min/max` are inlined (the functions whose results ECMA-262 fixes). Generated systems are `#[inline(never)]` functions, so their code size can be read with `nm`.

### 2.2 Prototype A: QuickJS-NG bytecode to Rust (`bc2rs`, `rt-aot-bc`)

1. **Input.** `bc2rs` loads the script module on QuickJS-NG exactly as the interpreted path does (luna's `luna.js` runtime, the transformed TypeScript, `load()`), then reads each system's `run` closure from the engine's private structures (`qjs.rs`: the class id through `JS_GetClassID`, then the offsets of §1.4). It decodes the bytecode with an opcode table parsed from the vendored `quickjs-opcode.h` (`ops.rs`, `decode.rs`).
2. **What the closure holds.** Each captured variable is classified from its live value: a luna component or channel handle (its layout is known), a number in a `const` (folded into the code), a number in a `let` (read and written in place through the closure's `JSVarRef`, so interpreted and compiled code share it), a `Float64Array` in a `const` (its elements are accessed in place), or anything else (the system is not translated).
3. **Typing.** A forward data-flow pass over the basic blocks gives each operand-stack slot a static type at each pc and each local one type for the whole function (`translate.rs`). The 38 opcodes of §1.10 plus their neighbours are handled; every other opcode, an object other than a `send` record, a string, a call of a JavaScript function, `try`, a generator or an `async` function rejects the system with its reason, and it stays interpreted.
4. **Control flow.** The basic blocks are put back into nested labeled blocks and loops (Ramsey's "Beyond Relooper" method: merge points become labeled blocks, loop headers labeled loops). A first version that dispatched with `loop { match block { … } }` ran `flock` at 3.73 ms instead of 1.93 ms: LLVM did not thread the dispatch.
5. **Linking.** The generated module lists, per system, an FNV fingerprint of the bytecode (atoms by name, so atom numbering does not matter) and what each captured variable must hold. When the module loads, `link` checks both against the live closure; a changed script (hot reload) or a changed binding keeps that system interpreted.
6. **Entry checks.** Each call first checks what can change between calls: every captured `let` still holds a number, and the global `Math` and its functions are still the built-ins. On failure the call returns `Exit::Fallback` and runs interpreted.
7. **Faults.** A `TypeError` the interpreter would throw at the same point (reading a field of `undefined` from a missed `get`) returns `Exit::Throw` with the message; writes before it are those the interpreter would have made.
8. **Fuel.** The generated function is generic over `FUEL`. With fuel on, it counts a checkpoint at entry and at every branch instruction of the original bytecode, as QuickJS-NG does (§1.9), and returns `Exit::Limit` when the budget runs out.

Tests (`bc2rs/tests/subset.rs`, `rt-aot-bc/src/main.rs`): all 11 bench systems translate; a call of a script function, `try`/`catch` and a string each keep the system interpreted with the reason; compiled systems leave the World bit for bit as the interpreter does (frame, random, events); a changed constant or body keeps the system interpreted; replacing `Math.sqrt` sends every call of `steer` to the interpreter, with the patched result.

### 2.3 Prototype B: typed TypeScript to Rust (`ts2rs`, `rt-aot-ts`)

1. **Input.** The `.ts` source, parsed with oxc 0.158 (the parser luna's transformer already uses). No JavaScript engine is involved at build or run time.
2. **The module's shape from its literals** (design §5.10): `component(name, { field: type })` and `channel(...)` give layouts, laid out as `luna.js` lays them out; top-level `const`s with constant initializers are folded; `new Float64Array(n)` and `let x = <number>` at top level become the module's state (a Rust struct); each `system({ name, query, sends, readsEvents, run })` inside `load()` gives a system descriptor and its body.
3. **Typing.** A `run` body is translated statement by statement with the lattice of §2.1; when a variable widens, the body is translated again until nothing widens. TypeScript annotations are not needed: luna's API gives every value its type (a view's accessor is an `f32` field, `chunk.len` a `Nat` …).
4. **Output.** Plain Rust over the chunk's columns: `for`, `if`, `continue` and `break` become labeled loops and blocks, a system is a function of the module struct and the chunk, and the module provides `systems()` (the descriptors) and `run(index, chunk)`.
5. **The subset.** Accepted: `component`, `channel`, `system` with literal descriptors; top-level numeric `const`s, numeric `let`s and `Float64Array`s; in `run`: `const`/`let` of numbers and luna objects, `for`, `if`/`else`, `continue`, `break`, `return <number>`, arithmetic, comparisons, `&&`/`||`/`!`, `?:`, `++`/`--` and compound assignment on locals and module state, `Math` functions with fixed results, `chunk.read/write/get/entity/send/events/len/dt/step`, view accessors and setters, row fields, `!`-assertions and `=== undefined` on rows. Rejected, with the construct and its line and column: any other call, a closure, a string, an object or array other than a `send` record, `??`, a compound assignment to an array element, `async` and generator functions, writing a read term, a system the module does not declare in `load()`.

Tests (`ts2rs/tests/subset.rs`): the bench module translates; a loop counter stays an integer; a variable given an integer and a fraction becomes a double; negating an integer gives a double, so −0 survives; a closure, a string and a write to a read term are rejected with their position.

### 2.4 What each covers

| | A (bytecode) | B (TypeScript) |
|---|---|---|
| bench systems translated | 11 of 11 | 11 of 11 |
| unit of fallback | per system (link) and per call (entry checks) | none: the whole module translates or is rejected |
| state shared with the interpreter | yes, through the closure's var refs | no, the module struct owns it |
| run time needs | QuickJS-NG with the module loaded | nothing |
| fuel | QuickJS-NG's checkpoints | not implemented (its own units at best, §5.3) |
| couples to | QuickJS-NG's private structs and bytecode, per commit | luna's script API (`luna.js`, `luna.d.ts`) |
| translator | 0.89 ms, 27 KB of Rust (1,317 lines) | 0.23 ms, 14 KB of Rust (432 lines) |

---

## 3. Method

### 3.1 Harness

`research/scripting-aot/` is a standalone cargo workspace with a path dependency on `crates/luna-ecs` (unchanged); engine code is untouched. `bench/` builds the Worlds, runs the systems, times them and checks the results; one binary per path implements a two-method trait (`systems()`, `chunk(index, chunk)`):

| path | what runs a system's chunk |
|---|---|
| **rust** | the systems written in Rust over typed queries: the floor and the reference |
| **aot-ts** (B) | the Rust module `ts2rs` generated, no JavaScript engine |
| **aot-bc** (A) | QuickJS-NG with the script loaded; each system's call goes to the Rust function `bc2rs` generated (after its entry checks), else to the interpreter |
| **aot-bc-fuel** (A) | as aot-bc, counting QuickJS-NG's checkpoints with an unreachable limit |
| **v8** | V8 152.2 (rusty_v8), the same JavaScript, ES modules |
| **quickjs** | QuickJS-NG through rquickjs 0.14.0, interpreted |

The JavaScript paths run luna's own runtime: `crates/luna-script/src/runtime/luna.js` with one added line (a hook that hands the harness each system's `run`), the bench module transformed from TypeScript by oxc as luna transforms it, `luna.js`'s `run_chunk` with its view accessors, and host functions with luna's raw-function signatures (`read_component`, `events_send`, `read_events`), on the World. Each chunk call hands the column pointers as external `ArrayBuffer`s detached after the call. So the script paths pay what a luna script pays today, which the ecs-scale harness of `scripting.md` §10 does not: its JavaScript indexes typed arrays directly instead of going through view accessors, which is why its V8 and QuickJS-NG numbers are lower than the ones here.

### 3.2 Scenarios

The same as `scripting.md` §10, scenarios 1, 2, 4 (10%) and 5 (10%), at 100k and 1M entities: **integrate** (`pos += vel * dt`); **frame**, 8 systems over 90% `Pos, Vel, Health, Cooldown, Flags` and 10% also `Target`: steer (`get` of the target's `Pos`), flock (8 anchors through `get` once per chunk into a module-level `Float64Array`, nearest anchor per entity), integrate, bounds, cull, regen, cooldown, count; **random10** (10% of entities `acc += get(target, Pos)`); **events10** (10% of entities send `Hit` through the command buffer, a second system reads every new event, its cursor a module-level `let`). Systems run on dynamic queries from their registered descriptors with `for_each_chunk_raw`, cut into calls of at most 4,096 rows as luna's script host does.

### 3.3 Timing and checks

Per run: 3 warm-up frames, then frames until 2 s have passed (at least 5, at most 200); a run's value is its median frame. Every path ran 3 times as separate processes; a cell is the median of the three run medians. After each run the World is rebuilt and the Rust systems run for the same number of frames; sums over every component and the systems' results must agree within 1e-4 relative error (largest seen: 7.0e-7; the scripts compute in doubles and store `f32`). The harness also prints an FNV hash of every component's bytes and the systems' results: **quickjs, v8, aot-bc and aot-ts give the same hash** for the same number of frames on every scenario (checked with 20-frame runs of all four, and in the timing runs wherever two paths ran the same number of frames), so the translated systems are bit-identical to the interpreter, not merely close.

---

## 4. Results

### 4.1 Time

Milliseconds per frame, the median of 3 runs (each run's value is its median frame). Every run passed its check against Rust. Ranges over the 3 runs are in `research/scripting-aot/scripts/report.py`'s output; the widest was 9% (aot-ts on the frame at 1M), most were under 2%.

| scenario | entities | rust | aot-ts (B) | aot-bc (A) | aot-bc-fuel (A) | v8 | quickjs |
|---|---:|---:|---:|---:|---:|---:|---:|
| integrate | 100k | 0.0707 | 0.0889 | 0.0885 | 0.123 | 0.144 | 35.9 |
| integrate | 1M | 0.713 | 0.886 | 0.894 | 1.24 | 1.47 | 352 |
| frame (8 systems) | 100k | 2.21 | 2.62 | 2.67 | 2.17 | 8.67 | 283 |
| frame (8 systems) | 1M | 24.3 | 29.0 | 27.9 | 23.6 | 88.5 | 2814 |
| random10 (`get`) | 100k | 0.0658 | 0.0934 | 0.0964 | 0.106 | 4.73 | 23.6 |
| random10 (`get`) | 1M | 0.751 | 1.08 | 1.13 | 1.20 | 44.1 | 240 |
| events10 | 100k | 0.120 | 0.822 | 0.933 | 1.07 | 9.69 | 39.9 |
| events10 | 1M | 1.28 | 8.82 | 8.40 | 9.79 | 97.1 | 401 |

Ratios, time ÷ Rust's / time ÷ V8's (below 1 is faster):

| scenario | entities | aot-ts (B) | aot-bc (A) | aot-bc-fuel (A) | v8 | quickjs |
|---|---:|---:|---:|---:|---:|---:|
| integrate | 100k | 1.26 / 0.62 | 1.25 / 0.61 | 1.74 / 0.85 | 2.04 / 1 | 508 / 249 |
| integrate | 1M | 1.24 / 0.60 | 1.25 / 0.61 | 1.73 / 0.84 | 2.05 / 1 | 493 / 240 |
| frame | 100k | 1.19 / 0.30 | 1.21 / 0.31 | 0.98 / 0.25 | 3.93 / 1 | 128 / 32.6 |
| frame | 1M | 1.19 / 0.33 | 1.15 / 0.32 | 0.97 / 0.27 | 3.64 / 1 | 116 / 31.8 |
| random10 | 100k | 1.42 / 0.020 | 1.47 / 0.020 | 1.62 / 0.022 | 72.0 / 1 | 359 / 4.99 |
| random10 | 1M | 1.44 / 0.025 | 1.51 / 0.026 | 1.60 / 0.027 | 58.7 / 1 | 319 / 5.43 |
| events10 | 100k | 6.87 / 0.085 | 7.79 / 0.096 | 8.97 / 0.111 | 81.0 / 1 | 333 / 4.11 |
| events10 | 1M | 6.90 / 0.091 | 6.57 / 0.087 | 7.66 / 0.101 | 75.9 / 1 | 313 / 4.13 |

Per system on the frame at 100k (ms per frame, 50 frames, `scripts/profile.sh`):

| system | aot-ts (B) | aot-bc (A) | aot-bc-fuel (A) | v8 |
|---|---:|---:|---:|---:|
| integrate | 0.090 | 0.090 | 0.125 | 0.301 |
| steer (10k `get`s) | 0.162 | 0.163 | 0.172 | 7.93 |
| flock | 1.77 | 1.89 | 0.918 | 2.52 |
| bounds | 0.101 | 0.108 | 0.181 | 0.232 |
| cull | 0.089 | 0.090 | 0.364 | 0.286 |
| regen | 0.098 | 0.053 | 0.115 | 0.210 |
| cooldown | 0.069 | 0.066 | 0.086 | 0.126 |
| count | 0.126 | 0.141 | 0.149 | 0.253 |

What the numbers say:

- **Loops over views run close to Rust in both prototypes**: integrate at 1.24–1.26×, the frame at 1.15–1.21× (the Rust floor has no per-system timing). The likely remaining cost, not verified: the typed-array semantics (a bounds check per access that turns a miss into NaN, instead of Rust's slice iteration) and arithmetic in `f64` where the Rust floor computes in `f32`.
- **A and B generate code of the same speed.** They differ by less than 10% per system except where LLVM made different choices. The clearest case is `flock`: with A's fuel counter in its inner loop it runs in 0.92 ms, half of A or B without fuel and faster than the Rust floor. The likely cause is that the counter keeps the nearest-anchor `if` a branch instead of a chain of selects; the assembly was not checked.
- **Fuel costs A 10–40% per scenario** (integrate +39%, random +10%, events +15%). Per system it ranges from +5% (steer) to +300% (cull), and on the frame it made `flock` twice as fast, so the whole frame got faster.
- **`get` and `send` are where V8 loses most, and that is luna's runtime, not the JIT.** `read_component` returns a fresh `ArrayBuffer` that `luna.js` decodes into an object, and `send` encodes an object into a new buffer, so every call allocates on the JS heap and crosses into Rust: about 790 ns per `get` on V8 (steer: 7.9 ms for 10k) and 2.4 µs on QuickJS-NG. Compiled code calls the same host function and reads the bytes in place. A cheaper `get` and `send` in `luna.js` (a reused scratch view, as the ecs-scale harness does) would shrink V8's gap without any translator.
- **events10 stays 7× Rust in both prototypes**, all of it in `send` (0.74–0.80 ms of 0.82–0.93 at 100k; `read` is 0.10–0.14). The likely cause, not verified: `chunk.entity(i)` is typed `Num` because neither translator proves the row inside the view, so `(e % GEN1 + step) % EVERY` is computed on doubles for every row, where the Rust floor does integer arithmetic on the entity index. A fact "`i` is below `chunk.len` in this loop" would make it an integer and remove the bounds checks of the first point too.
- **QuickJS-NG through luna's runtime is 116–508× Rust**, more than the 94–224× of `scripting.md` §10, whose JavaScript indexes typed arrays directly instead of calling view accessors (§3.1). The translators win 45–400× over it.

### 4.2 Code size and compile time

| | A (aot-bc) | B (aot-ts) |
|---|---|---|
| translator run time (bench module, median of 3) | 0.89 ms | 0.23 ms |
| generated Rust | 27,079 bytes, 1,317 lines | 14,450 bytes, 432 lines |
| machine code of the 11 system functions (`nm`) | 9,712 bytes without fuel; 19,465 with both variants | 5,778 bytes |
| largest system (`flock`) | 4,181 bytes | 1,934 bytes |
| stripped binary | 4,572,888 bytes (QuickJS-NG included) | 593,704 bytes |
| rebuild after the generated module changes, release with fat LTO and 1 codegen unit (the bench's profile) | 12.3 s | 2.7 s |
| the same, cargo's default release profile (no LTO, 16 codegen units) | 0.28 s | 0.12 s |

For comparison: the Rust floor's stripped binary is 557,904 bytes, interpreted QuickJS-NG's 4,461,976 and V8's 50,863,488. A's generated code adds 111 KB to the QuickJS binary (the struct mirror, the linker and both fuel variants); B's adds 36 KB to the Rust binary. A's machine code is about 1.7× B's for the same systems (A resolves TDZ checks statically, so they are not the cause; the difference was not analysed further). The fat-LTO rebuild times are dominated by re-optimizing the whole binary (luna-ecs, QuickJS-NG's bindings, the harness), not by the generated code; with the default profile both rebuild in well under a second. B's module also builds for `wasm32-unknown-unknown` unchanged (the `aot-ts` binary: 22,402 bytes).

---

## 5. Semantics

### 5.1 Numbers

Both translators produce JavaScript's results bit for bit (§3.3): integers are only used where the double holds the same integer (§2.1), so int32 overflow, −0 and NaN behave as in the interpreter. QuickJS-NG's own int32 fast path widens to a double on overflow (§1.2); the translators use `i64` below 2^53 instead, which never overflows for counters and indices. **Gap:** a sum or product of two `Nat`s is not checked against 2^53; a production translator needs a range fact (a loop counter below `chunk.len`) or a checked operation that falls back to `f64` (one `checked_mul` plus a compare). `%` by a non-constant is a double operation; `aot::rem` takes an integer path when both sides are integers below 2^53, because the `fmod` call cost the `send` system 2×. Typed-array conversions (`f32` rounding, `ToUint32`) and out-of-range rows are kept exactly (§2.1). `Math` functions without fixed results (`sin`, `exp` …) are not inlined: their results may differ between libm and QuickJS-NG's own implementation, which would break bit-identity.

### 5.2 Exceptions and faults

The only exception the bench systems can raise is a `TypeError` (a field of a missed `get`). A returns it as `Exit::Throw` at the same point with the interpreter's writes made so far; the host turns it into the module's fault as it does for an interpreted throw. B returns `Err` with the same message (without a position yet; it has the span at translation time). Functions with `try`/`catch` are rejected by both; a production A would translate them with static handlers (§1.5). Neither can panic on script input: rows outside a view and non-integer rows follow typed-array semantics instead of indexing out of bounds.

### 5.3 Determinism and the sandbox

**Determinism.** Compiled code does what the interpreter does, bit for bit, on the same machine. Across targets, B's generated code uses only IEEE operations with fixed results (`+ - * /`, `sqrt`, comparisons, conversions), so it computes the same bits natively and in wasm32 (derived; the web was not run).

**Fuel.** A counts QuickJS-NG's checkpoints in compiled code. Over 20 frames at 100k entities:

| scenario | interpreted (from the interrupt handler, × 10,000) | compiled (A) | World identical |
|---|---:|---:|---|
| integrate | 28,050,000 | 4,001,000 | yes |
| frame | 201,180,000 | 101,084,914 | yes |
| random10 | 16,800,000 | 600,120 | yes |
| events10 | 25,630,000 | 6,401,040 | yes |

The compiled count is lower because the interpreted run also counts the entries and branches of `luna.js`'s view accessors, which compiled code inlines. Charging each inlined accessor its fixed count (it has no loop, so the count is a constant) would make the two equal (derived; not done). Fuel costs A 10–40% (`aot-bc-fuel` in §4.1). B could only count its own units (per loop iteration or branch), since QuickJS's count depends on the final bytecode (§1.9); a budget would then mean different amounts of work interpreted and compiled.

**Memory and stack.** Compiled systems allocate nothing on the JS heap (A lowers the `send` record `{ e, amount }` into bytes instead of an object; B has no heap at all), so QuickJS-NG's memory limit is unaffected and B needs none. Neither translates recursion or calls of script functions, so the stack is the generated function's fixed frame.

**Trust.** A compiled module is native code built into the binary; it is as trusted as a Rust module. Untrusted code (`script.eval`, modules loaded at run time) keeps running on QuickJS-NG with its limits. So the sandbox question for compiled scripts is mainly fuel as a deterministic hang guard, not isolation (derived).

---

## 6. Fit

### 6.1 Hot reload: interpreted in development, compiled in release

The design reloads a script module by reloading its source (design §7.1). With **A** this keeps working in a release build: the reloaded closures have new bytecode, `link` sees a different fingerprint and the system runs interpreted until the next build; unchanged systems stay compiled. Interpreted and compiled code share the closure's state (`since` in the bench), so a system may switch between them at any call, and the entry checks do exactly that. With **B** the compiled module replaces the script: a release build that reloads the source must drop the compiled module and load the script on QuickJS-NG, which starts with fresh module-level state (allowed: module-level variables are a cache rebuilt by `load`, design §5.9, but the bench's event cursor shows such caches exist); a hash of the source in the generated module detects that the source has changed.

"Both behave the same" is checked the way luna already checks its backends against each other (design §11.3): run each module test interpreted and compiled and compare the World's snapshot hash. The harness does this per run (§3.3).

### 6.2 The web

**B** generates plain Rust: a module crate linked into the engine's wasm32 build through the S12 path (`LinkedModule`, `run_web`) with no JavaScript engine for it; runtime-loaded scripts stay on the browser's engine or QuickJS-NG. **A** needs QuickJS-NG in the web build (it is there already for the sandboxed path, design §6.2) and its struct offsets for wasm32, where `JSValue` is NaN-boxed and pointers are 4 bytes (§1.4); that variant was not built.

### 6.3 Which scripts compile, and the rest

| script code | A | B |
|---|---|---|
| loops over views, `get`, `send`, `events`, numbers, `Math` with fixed results, module-level numbers and `Float64Array`s | compiled | compiled |
| optional chaining and `??` on a row, systems without `return` | not yet (`return_undef` and the `?.` sequence are a few more opcodes) | not yet (`??` rejected) |
| a call of an API wrapper (`physics.raycast({...})`), `chunk.commands`, objects, arrays, strings | the system stays interpreted | the module is rejected |
| capability handlers, API entries, `throw new Status`, template strings | stay interpreted (only systems are translated) | rejected |
| closures, `try`, generators, `async` | stay interpreted | rejected |

luna's two example modules: in `counter.ts`, `increment` is a view loop with `send` (both would compile it once systems without `return` are handled) and `scale` uses `?.` and `??` (a small addition to both); the capabilities stay interpreted under A and make B reject the module. In `turret.ts`, `aim` calls `physics.raycast` with object and array arguments per entity, so A keeps it interpreted and B rejects the module; `api.provide` entries and the `throw` stay interpreted under A. Run on them (`scripts/examples.sh`), B rejects `counter.ts` at 18:3 (`const input = singleton(...)` in `load()`: "load() may only register systems") and `turret.ts` at 22:1 (the top-level helper `function turret(...)`). A was not run on them: the harness has no `singleton`, `capability` or `luna.physics`; the rows above for A follow from the opcodes each construct emits.

So A compiles exactly the hot systems and leaves everything else to QuickJS-NG; B, as built, needs a module written entirely in the subset. A production B would either translate a module's systems only and keep the rest on QuickJS-NG (giving up the "no engine at run time" property for such modules and sharing no state between the two halves), or require compiled modules to be written in the subset.

---

## 7. Effort to production

Estimates in engineer-weeks for one person who knows the code, derived from the prototypes' size and the gaps listed above.

**A, bytecode to Rust** (about 11–17 weeks, plus upkeep):

| work | weeks |
|---|---:|
| replace the struct mirror with a small C accessor compiled with `quickjs.c` (rquickjs-sys build), pin the commit, assert `BC_VERSION` and `JS_ATOM_END` at build time | 1–2 |
| the opcodes real systems use beyond the bench (`return_undef`, `?.`/`??` sequences, `chunk.commands`, local arrays, integer range facts, checked integer arithmetic) | 3–4 |
| calls into the interpreter from compiled code (API wrappers, script functions), with the entry checks repeated after each call since a call can change captured `let`s | 2–3 |
| build integration: load the module at build time with a stub host, write a crate per script module, link it (shared library natively, `LinkedModule` on the web), match systems by fingerprint at load | 2–3 |
| wasm32 offsets; fuel parity including inlined accessors; fault positions from `pc2line` | 2 |
| differential tests (every module test interpreted and compiled) and a fuzzer over the subset | 1–3 |
| **upkeep:** every QuickJS-NG minor release (every 1–2 months in 2026) can change bytecode, atoms or layouts; re-verify the opcode semantics and offsets | 2–5 days each |

A generic path for untyped values (each operation a call into QuickJS's C API with reference counting and exception propagation) would add 4–6 weeks and, by Static Hermes' numbers (§1.11), buy little; function-level fallback is the better design.

**B, typed TypeScript to Rust** (about 10–15 weeks):

| work | weeks |
|---|---:|
| the subset as a specification, checked with diagnostics in the editor (an oxc pass over the declarations in `luna.d.ts`; oxc has no type checker, so types come from luna's API and literals as in the prototype) | 2–3 |
| the API surface real modules use: systems without `return`, `?.`/`??` on rows, entities, `writeMarked`, `chunk.commands`, blobs, singletons, `api.use` wrappers as calls of the Rust API facade, checked integer arithmetic | 4–6 |
| emit a module crate with the manifest from the literal declarations, through `luna_module!` (shared library natively, `LinkedModule` on the web); a source hash for staleness | 2–3 |
| differential tests against QuickJS-NG, its own fuel units, fault positions in `.ts` | 2–3 |
| **upkeep:** every new script API feature needs a translator rule; no coupling to QuickJS-NG | ongoing, small |

---

## 8. What was not done

- **A on wasm32**: the offsets differ (§1.4); not built. **B on the web** was built for wasm32 but not run in the browser.
- **A generic untyped path**: values the translators cannot type reject the function (A: it stays interpreted); there is no per-operation fallback inside a compiled function.
- **Parallel runs** (`parallel` systems on worker threads): A would need one QuickJS runtime per thread, as the interpreted path does; B's systems are plain functions over chunks and would parallelize as Rust does (derived).
- **Exact fuel parity** (§5.3): compiled counts are deterministic but lower than the interpreter's.
- **Capability handlers and API entries** were not translated; only systems.

---

## 9. Recommendation

### 9.1 Neither now; B first if ever

The prototypes answer the feasibility question: luna's API makes a script system's hot loop translatable without changing a result bit, and the translated systems run at 1.2–1.5× Rust (7× on events, probably fixable in the translators, §4.1). They also show what production would take, and the need does not justify it yet:

1. **Most of the speed is available without a translator.** Natively, trusted scripts run view loops on V8 at 2–4× Rust (through luna's accessors), and the browser's engine is comparable (`scripting.md` §10). V8's 60–80× on `get` and `send` comes from `luna.js` allocating per call (§4.1), which is fixed in the runtime, for every backend, at a fraction of a translator's cost; that should be done first. Code that must run at Rust speed everywhere can be a Rust module today (ADR 0023). What remains for a translator is the last 2–4× over V8, plus QuickJS-NG's 100–500× where QuickJS-NG is the only engine. That last case is the sandbox, where compiled native code does not belong.
2. **A's coupling is the wrong kind.** It reads private structures and a per-commit bytecode format of a dependency that changes them every one to two months (§1.4, §1.8); quickjs-jit, the one project shipping compiled QuickJS-NG code, rejects mismatched versions at startup. Its upside (graceful per-system fallback, shared state, exact fuel) matters most for untrusted code, which should not become native code anyway.
3. **B's coupling is to luna itself.** Its input is luna's literal declarations and typed views (design §5.10), which luna controls; its output is an ordinary Rust module on the existing shared-library and linked paths. Its cost is a subset language and a second backend to keep equal to the interpreter.

Revisit when a real game has script systems that are hot on a target where neither V8 nor the browser's engine is available, or when authors want a module that is compiled in release without rewriting it in Rust.

### 9.2 If B is built: the slice

**`luna-script-aot`: compile a script module's systems to a Rust source module.**

- A tool crate (`crates/luna-script-aot`) with `translate(module_dir) -> Result<Crate, Diagnostics>`: the manifest from the module's `<stem>.toml`; components, channels, blobs and singletons from the literal declarations; each `system({...})` in `load()` as a `SystemDesc` and a Rust function over the chunk's columns; module-level numbers and typed arrays as a module struct. Everything outside the subset is a diagnostic with the construct and its `.ts` position, through the same reporting as the transformer's.
- The output is a module crate using `luna_module!`, built as a shared library natively and listed in the app's linked modules on the web (S12), with the script's manifest and docs; capabilities and API entries outside the subset make the module ineligible in the first slice.
- The script host picks the compiled module for a script module whose source hash matches, else loads the script as today; `script.list` shows which.
- Tests: the example modules (with the counter's capabilities moved out, or the slice restricted to systems), each module test run interpreted and compiled with equal snapshot hashes, the subset's rejections with positions, a source change falling back to the script.

---

## 10. Sources

- QuickJS-NG, the copy luna links: `rquickjs-sys` 0.14.0's `quickjs/` (`quickjs.c`, `quickjs.h`, `quickjs-opcode.h`, `cutils.h`), identical to https://github.com/quickjs-ng/quickjs commit `3a50dc5`.
- QuickJS-NG history and docs: https://github.com/quickjs-ng/quickjs (master `d4187c7`), `docs/docs/developer-guide/intro.md`, `docs/docs/developer-guide/internals.md`, `docs/docs/building.md`.
- Bellard's QuickJS: https://github.com/bellard/quickjs.
- Prior art: https://mp2.dk/techblog/chowjs/; https://docs.rs/crate/quickjs-jit/latest; https://github.com/bnoordhuis/quickjit; https://github.com/facebook/hermes/blob/static_h/README.md; https://tmikov.blogspot.com/2023/09/how-to-speed-up-micro-benchmark-300x.html; https://github.com/CanadaHonk/porffor; https://www.assemblyscript.org/status.html.
- Structuring control flow: N. Ramsey, "Beyond Relooper: recursive translation of unstructured control flow to structured control flow", Proc. ACM Program. Lang. 6 (ICFP 2022).
- luna: `crates/luna-script/src/runtime/luna.js`, `crates/luna-script/examples/`, `crates/luna-ecs`, `docs/design/scripting.md`, `docs/research/scripting.md` §10.
- The harness and prototypes: `research/scripting-aot/` (`scripts/bench.sh`, `scripts/run.py`, `scripts/report.py`, `scripts/measure.sh`, `scripts/sizes.sh`, `scripts/test.sh`).

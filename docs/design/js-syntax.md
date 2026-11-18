# luna reads JavaScript: `luna_js::syntax`, and JavaScript only

Turns the user's decisions of 2026-11-16 on map #396 into a design (ADR 0055): oxc leaves luna; one parser of luna's own reads JavaScript for the engine, the compiler and the script host; luna reads no TypeScript, and its TypeScript support is the declarations it generates. Written against [`js-engine.md`](js-engine.md) as built through package 8 and #521, [`compiled-scripts.md`](compiled-scripts.md) as built through K1 and T4–T6, and [`scripting.md`](scripting.md). Decision record: [ADR 0055](../adr/0055-luna-reads-only-javascript-with-a-parser-of-its-own.md), which supersedes the oxc parts of [ADR 0050](../adr/0050-luna-runs-javascript-on-its-own-engine-modeled-on-official-quickjs.md) and [ADR 0053](../adr/0053-the-compiler-reads-javascript-as-tools-emit-it.md). Slices: [`js-engine-slices/`](js-engine-slices/) X1–X3 and Y1–Y3 (§19).

Crates are named here as they are today (`luna-js`, `luna-js-num`, `luna-js-oracle`, `luna-tsc`, `luna-jit`, `luna-script-rt`). They are merged and renamed last (§3.1, §19.3): `luna-js` keeps its name and holds the parser as its module `syntax` from the start; `luna-tsc` and `luna-jit` become `luna-js2rs`; `luna-js-num` and `luna-script-rt` become `luna-js-rt`; the oracle moves to `tools/js-oracle/`.

## 0. The design in twelve points

1. **JavaScript first.** Every luna feature works from plain JavaScript; TypeScript is the author's choice, compiled by the author's tool, and nothing in luna depends on its syntax or annotations. luna's TypeScript support is the declarations it generates (§16, §17).
2. **One parser reads JavaScript**: `luna_js::syntax`, a module of the engine: a lexer, a parser, a syntax tree, scope analysis, early errors and module records, for ECMAScript 2025 with Annex B. `luna-js`, `luna-tsc` and `luna-script` all read through it; the compiler depends on `luna-js` for it (§3).
3. **The parser follows official QuickJS's** (its lexer, its recursive descent, its scopes made while parsing and resolved after), but builds a tree, as the compiler and the script host's rewrites need one (§5, §6).
4. **The tree keeps oxc's node names** for JavaScript's nodes, so the code that walks it today moves by its imports; what JavaScript lacks (TypeScript, JSX) is not in it, and parentheses are (§6.2).
5. **Input is WTF-8.** Any JavaScript string is source, lone surrogates included, without the escape scheme `luna-js` has today; positions are UTF-16 columns (§4).
6. **No input overflows the stack.** Every recursive production counts against one depth bound inside the parser; the scan before the parse and the walk after it go (§7).
7. **Memory and work are luna's.** The tree lives in an arena whose chunks take room from the embedder's budget (`luna-js`'s `Room`) at their real capacity, and the parse charges fuel as it reads (§8).
8. **Scope analysis is ECMA-262's**: separate parameter and body environments, a class's own binding of its name, `catch` parameters, Annex B's block functions; `luna-js`'s patches over oxc's analysis go (§9).
9. **Every early error test262 tests**, and Annex B's run-time `ReferenceError` for an assignment to a call in sloppy code: the 7 tests `luna-js` fails today pass (§10, §11).
10. **The script host loads `.js` only.** Its rewrites become edits of the source text with a source map of luna's own, composed with the tool's; `.ts` is a load error (§15).
11. **`script.eval` takes JavaScript**; `lang` goes (§18).
12. **Two packages**: 14 (X1–X3, the parser and the engine on it, before package 11) and 15 (Y1–Y3, the compiler and the script host on it, JavaScript only, oxc out of the workspace, before K2) (§19).

## 1. What oxc does today

| Where | What it uses | What replaces it |
|---|---|---|
| `luna-js` `front/` (`mod.rs`, `annex_b.rs`, `depth.rs`, `nesting.rs`) | `oxc_parser` (no regular expressions, no parentheses kept), `oxc_semantic` with its syntax checks, `Visit`; the scan before the parse, the walk after it, the rewrite of block functions, oxc's messages matched to allow what an eval's context permits | `luna_js::syntax`'s parse and analysis with the eval's context as input (§6.4, §9); all four files shrink to the glue of §14 |
| `luna-js` `compile/` (about 7,500 lines) | oxc's tree and `Scoping` (`scope_flags`, `symbol_flags`, `get_bindings`, `scope_parent_id`, `symbol_name`, `root_scope_id`, the ids in the nodes) | the same names in `luna_js::syntax` (§6.2, §9.3) |
| `luna-js` `eval.rs`, `Source`, `front::Text` | UTF-8 only: lone surrogates escaped as `\uXXXX`, mapped back by `Source::units` | WTF-8 (§4) |
| `luna-tsc` `front.rs`, `check.rs`, `decl.rs`, `rust.rs`, `lib.rs` | oxc's tree with TypeScript's nodes, `Semantic` with its node table (`AstKind`, `parent_kind`, `ancestor_kinds`), the module record | the tree and the node table of §9.4; TypeScript's nodes go (§16) |
| `luna-tsc` `tests/test262.rs` | oxc to turn `var` into `let` in T3's subset | `luna_js::syntax`, with edits (§15.2) |
| `luna-script` `transform.rs` | `oxc_transformer` (TypeScript to ES2022), `oxc_codegen` with a source map, `AstBuilder` and `VisitMut` for the `Math.pow` and library rewrites, `oxc_semantic` for imports and scopes | the parse of §6, edits of the text and luna's own maps (§15) |
| `luna-script` `inline.rs` | `AstBuilder`, `VisitMut`, `Scoping` | the parse of §6 and edits (§15.2) |
| `luna-script` `esm.rs` | `oxc_parser`, the node table (`parent_kind` for shorthand properties) | the parse and the node table; it already writes edits |
| `luna-script` `source.rs`, `eval.rs` | the source map type, a parse of `script.eval`'s code with `return` at top level | luna's own maps; the parse with the `return` context (§18) |
| `luna-script` `oxc_sourcemap` 9 | reading, writing and looking up source maps | `luna-script`'s `sourcemap.rs` (§15.3) |
| test files (`crates/luna-tsc/tests/front.rs`, `crates/luna-script/tests/declarations.rs`, `crates/luna-js/tests/front.rs`) | oxc directly | `luna_js::syntax`; the generated declarations' check of §17.3 |

The research crates under `research/` keep oxc: they are not workspace members.

## 2. Concepts

| Concept | Meaning | Where |
|---|---|---|
| `luna_js::syntax` | luna's JavaScript front end: lexer, parser, tree, analysis, early errors, module records | module `syntax` of `luna-js` |
| Source | a text in WTF-8 with its name and its line table | `luna_js::syntax::Source` |
| Goal | what the text is parsed as: a script, a module, an eval's code, a function's parameters or body from text, script code with `return` at top level | `Goal` |
| Context | what the code around an eval or a function from text allows: `new.target`, `super`, private names, being in parameters or a field initialiser | `Context` |
| Budget | what the embedder lends a parse: room for its memory and fuel for its work | `trait Budget` |
| Analysis | scopes, symbols and references of a program, built while parsing and resolved after | `Analysis` |
| Node table | every node with its parent, built on request for the tools that walk upwards | `Nodes` |
| Edits | changes to a source's text by span, which produce the new text and a source map of luna's own | `luna_script::edit` |
| Generated declarations | the TypeScript declarations luna writes for its runtime and every module's contract: luna's whole TypeScript support | `luna-script`'s `dts.rs` |

## 3. The module

The parser is the module `syntax` of `luna-js`, public, beside `front` (which becomes the engine's glue to it, §14). It uses nothing of the engine outside itself but `luna-js-num` (numeric literals' values, so the engine and the compiler read `0x1p3` the same way): no heap, no `Runtime`. A test reads the module's sources and fails on a `use crate::` that leaves `syntax`, so the compiler's use of the parser never reaches the engine's state. It has no `unsafe` and builds for every target the engine does, wasm32 included. The compiler and the script host take `luna-js` with `default-features = false` where they need only the parser, which leaves Intl's ICU4X data out of their builds.

| Module | Holds | Lines |
|---|---|---:|
| `source` | `Source`, WTF-8 checks and conversions, the line table, `line:column` in UTF-16 code units, slices for `toString` | 0.6k |
| `arena` | the arena (`Box<'a, T>`, `Vec<'a, T>`, interned names) over a `Budget` | 0.6k |
| `lexer` | tokens, identifiers with escapes, numbers, strings and templates cooked on demand, regular-expression bodies, comments, the line-break flag | 2.0k |
| `ast` | the tree (§6.2) | 2.0k |
| `visit` | `Visit` and `walk_*`, read-only | 1.2k |
| `parser` | statements, expressions, functions, classes, patterns, modules, the cover grammars, the depth bound | 5.0k |
| `scope` | scopes and bindings made while parsing, references resolved after; Annex B's functions | 2.2k |
| `early` | the early errors the analysis finds (redeclarations, labels, private names, exports) | 0.8k |
| `module` | the module record: requests with their attributes, import and export entries | 0.4k |
| `nodes` | the node table on request | 0.3k |
| tests | per production, per early error, per bound; test262's parse phase | 4.5k |

About 19,500 lines with tests; the code alone about 15,000 (estimates for slicing, as js-engine §3's are).

### 3.1 The crates around it

The user asked for fewer JavaScript crates (2026-11-16). The layout after the rename of #520, which is done last:

| Crate | Holds | From today's | Depends on |
|---|---|---|---|
| `luna-js-rt` | the number semantics (ToInt32 and its kin, `dtoa`, `libm`) and the host calls compiled module libraries make; small, since every compiled library links it | `luna-js-num`, `luna-script-rt` | `luna-abi` |
| `luna-js` | the engine, and the parser as its module `syntax` | `luna-js` | `luna-js-rt` |
| `luna-js2rs` | front, checker, typer, IR, emitter; the typed tier's Cranelift and WebAssembly lowerings behind the feature `jit` | `luna-tsc`, `luna-jit` | `luna-js`, `luna-js-rt`, `luna-abi`, `luna-format`; Cranelift only with `jit` |
| `luna-script` | the host `luna.script` | `luna-script` | `luna-js`, `luna-js2rs` (with `jit` where the build carries the typed tier), `luna-js-rt` |
| `luna-js-oracle`, in `tools/js-oracle/` | official QuickJS built for tests, run in-process as today | `crates/luna-js-oracle` | nothing of luna's; a dev-dependency of `luna-js`'s tests only, never shipped |

Dependencies point one way, `luna-js-rt` ← `luna-js` ← `luna-js2rs` ← `luna-script`, with `luna-js-rt` also reached directly by the two outer ones, so no cycle arises. The engine never depends on Cranelift. The compiler's tests keep `luna-script` as a dev-dependency, as `luna-tsc`'s do today, which Cargo allows. A compiled module library links `luna-js-rt` alone, as it links `luna-script-rt` today.

## 4. Input: WTF-8

- **The text is WTF-8**: UTF-8 in which a lone surrogate is the three bytes UTF-8 would give its code point. A file is UTF-8 and so WTF-8 as it is. A JavaScript string given to `eval` or to a function's constructor is converted once: an 8-bit (Latin-1) string to at most twice its length, a 16-bit string to at most three bytes a code unit. Official QuickJS takes the same route: it parses UTF-8 text, and the string it evaluates is converted to that text with a lone surrogate written as the three bytes of its code point (X1 confirms this against the pinned source).
- **Why not UTF-16**: script modules are files of mostly ASCII, read on every load; a UTF-16 copy of each would double their memory and cost a conversion on the common path to save one on `eval`'s. The tools (`luna-tsc`, `luna-script`) want `&str` for names, and identifiers are always UTF-8: an escape in an identifier that names a lone surrogate is an early error.
- **What goes**: `front::Text` and its escapes, `Source::units` and its record of where escapes start, the four bytes of room an escape's place took, and the rule that a position counts a lone surrogate once its whole escape is before it.
- **Spans** are byte offsets into the text, `u32`; a text longer than 4 GiB is refused before it parses. A `line:column` counts UTF-16 code units, as `luna-js`'s exceptions and every engine's do: a four-byte sequence is two units, a three-byte surrogate one. The line table is made as the lexer passes each line terminator (LF, CR, CRLF, LS, PS), so it costs nothing extra.
- **Cooked values**: a string literal, a template's cooked strings and an identifier with escapes are cooked when asked, into UTF-8 (`Cow<str>`) when the result has no lone surrogate and into code units otherwise; `luna-js` interns the code units as an atom.
- **`Function.prototype.toString`** returns the function's slice of the `Source`, converted to a string; nothing is mapped back.

## 5. The lexer

Modeled on QuickJS's `next_token` and its helpers:

- **The parser drives it.** A `/` or `/=` where the parser expects an operand is read again as a regular expression (QuickJS's `js_parse_regexp`), and the text after a template's `}` is read again as the template's next part (`js_parse_template_part`); nothing guesses from the previous token.
- **Line breaks** set a flag on the next token (QuickJS's `got_lf`), which automatic semicolon insertion and the restricted productions (`return`, `throw`, postfix `++`, `async`, arrows, `yield`) read.
- **Numbers** keep their raw text and their kind (decimal, hex, octal, binary, legacy octal, BigInt); their value is `luna-js-num`'s parse of the text, so `luna-js` and the compiler agree with `Number("…")` bit for bit.
- **Regular expressions** are a body and flags, checked only for the flags' letters and duplicates. Their body's syntax is the engine's: `luna-js` compiles each with the ported `libregexp` when it compiles the code around it, as it does today (js-engine §8.2), so a bad pattern is still a `SyntaxError` before the code runs. `luna-tsc` and `luna-script` never compile a pattern: a file they read is also compiled by `luna-js` when it loads.
- **Annex B in scripts**: HTML-like comments (`<!--`, `-->` at a line's start) outside modules, legacy octal literals and escapes outside strict code, `\8` and `\9`.
- A hashbang comment at the start of a script or module.

## 6. The parser

### 6.1 Its shape

Recursive descent, as QuickJS's `js_parse_*` functions: statements, then expressions by precedence (`js_parse_assign_expr`, `js_parse_cond_expr`, the binary levels by a loop over operators of one level and a call for the next, `js_parse_unary`, `js_parse_postfix_expr`). Member and call chains are a loop, not a recursion. Where QuickJS emits bytecode, this parser returns a node.

Departures from QuickJS's parser, each for a reason:

| Departure | Why |
|---|---|
| a tree, not bytecode | the compiler types functions from it, and the script host rewrites it (§15) |
| arrows by a cover grammar: `(…)` is parsed once as a parenthesized expression or a list, and turned into parameters when `=>` follows | QuickJS scans to the matching `)` first (`js_parse_skip_parens_token`), which reads nested parentheses again at every level; the cover grammar reads each token once |
| destructuring assignment by turning an object or array literal into a pattern when `=` follows | the same cover, in a tree; QuickJS rewrites emitted bytecode |
| one depth counter for every recursion | QuickJS checks the C stack's address, which a target without threads cannot size (§7) |
| early errors of the analysis after the parse (§10) | they need the whole scope, as QuickJS's `resolve_variables` does |

### 6.2 The tree

The tree keeps oxc's ESTree-like shape and its names for every node JavaScript has, so `compile/` (about 7,500 lines) and `luna-tsc`'s `check.rs` (about 5,000) change by their imports and the few places listed below, and a reviewer reads familiar code. A leaner shape of luna's own was weighed: it would save memory per node, but it would rewrite every match in both compilers in the same change as the parser, which is the riskier half of the work. The tree's memory per byte of source is measured and gated instead (§20).

- **Kept**: `Program`, `Statement`, `Declaration`, `Expression`, `BindingPattern`, `AssignmentTarget`, `SimpleAssignmentTarget`, `Function`, `ArrowFunctionExpression`, `Class`, `ClassElement`, `ObjectProperty`, `TemplateLiteral`, the module declarations, `Span`, the operators of `oxc_syntax::operator` under the same names, and in nodes that declare or refer the ids the analysis fills (`scope_id`, `symbol_id`, `reference_id`), set while parsing (§9.1).
- **Dropped**: TypeScript's nodes (`TS*`), JSX's, decorators, and the fields that only they use (`type_annotation`, `return_type`, `type_parameters`, `declare`, `definite`, `accessibility`).
- **Added**:
  - `Expression::ParenthesizedExpression` is always kept, with `Expression::without_parentheses()`. The compiler needs to know where an expression was parenthesized: `(f) = function () {}` does not name the function, `(a?.b)()` keeps `a` as `this` and ends the chain, `(a, b)` versus a list. Today it reconstructs this from spans because oxc's parse with `preserve_parens` off drops the node.
  - `SimpleAssignmentTarget::CallExpression` for Annex B's assignment to a call (§11).
  - Each string literal and template part keeps its raw span; its cooked value is computed on demand (§4).
- **Allocation**: nodes live in the arena of §8 as oxc's do (`Box<'a, T>`, `Vec<'a, T>`); names are `&'a str` interned per parse.

### 6.3 Goals

`Goal::Script`, `Goal::Module`, `Goal::Eval { strict }` (direct or indirect), `Goal::FunctionParameters { kind }` and `Goal::FunctionBody { kind }` (a function from text: ECMA-262's CreateDynamicFunction parses the parameters and the body alone and then together, as M2 does today), and `Goal::Script` with `return` at top level for `script.eval` (§18).

### 6.4 Contexts

An eval's code may use what the code around it may: `new.target` in a function, `super.x` in a method, `super()` in a derived constructor, a private name of a class around it, and not `arguments` in a field initialiser. Today `front::Context::allows` lets these through by matching oxc's error messages. Here the parser takes a `Context` with those facts and decides as it parses: no message is matched anywhere. The `Context` also says whether the eval is in parameters, which decides where its `var`s go (§9.2).

### 6.5 Strictness

A directive prologue's `"use strict"` makes the function strict from its start: the parameters and the function's name, parsed before the directive, are checked again (QuickJS's `js_parse_function_check_names`), and a legacy octal escape in an earlier directive is an error. A non-simple parameter list with `"use strict"` is an error. Classes and modules are strict.

## 7. Bounded nesting

- **One counter of the tree's depth**: every parser function that can recurse increments `depth` on entry and decrements it on exit, and a loop that wraps the node it built in a new one (a member or call chain `a.b.c`, `f()()`, a chain of one binary level `a + b + c`, `else if`) counts each wrap as a recursion would, for as long as the chain is open. So `depth` is the depth of the tree being built, and past `MAX_DEPTH` the parse fails with `SyntaxError: the source is nested too deeply` at the token where it went too deep. The productions that recurse: a parenthesized expression or argument list, array and object literals, a template's substitution, every prefix operator (`!`, `~`, `+`, `-`, `typeof`, `void`, `delete`, `await`, `++`, `--`), each binary level, `?:`, assignment (right to left), `**` (right to left), arrows and their bodies, `yield`, spread, `new`, function and class bodies, `extends`, computed keys, patterns and their defaults, and the statements that contain statements (a block, `if`/`else`, the loops, a label, `with`, `try`, `switch`). Member and call chains, binary levels and `else if` are loops in the parser that count as above; comma lists and statement lists are siblings in the tree and count nothing.
- **A function costs more**: entering a function, an arrow or a class adds `FUNCTION_UNITS` = 3, as the bound on the tree does today (js-engine §12.4), since the compiler's frame per function is larger.
- **`MAX_DEPTH` = 1,024 units**, today's bound on the tree, so what compiles today at the bound (a sum of 1,022 terms, 511 `else if`s; js-engine §12.4) compiles here. The analysis, `Visit` and both compilers recurse along the tree, whose depth the counter bounds, so they are bounded by construction.
- **What goes**: `front::nesting` (the scan before the parse, 860 lines, `MAX_NESTING`), `front::depth` (the walk after it, `MAX_DEPTH` moves to the parser), the scan's rule refusing `/` after `yield`, `await` or `of` when its two readings differ, and the compiler's own count of 4,096.
- **Tests** (`crates/luna-js/tests/syntax_depth.rs`, and `luna-js`'s `a_source_nested_past_the_bound_fails_with_a_syntax_error_instead_of_overflowing` kept by name): for each recursive production above, a source nested exactly to the bound parses, a source one deeper fails with the error at its position, and a source 100,000 deep fails without overflowing; in `luna-js`, every source at the bound compiles and runs on a thread of `NATIVE_STACK`. `random_nests_of_every_construct_compile_or_are_refused_on_the_published_stack` stays, over the new parser. The deepest parse and compile is measured in the dev and release profiles natively and in wasm32, and `NATIVE_STACK` (1.75 MiB) holds it with 256 re-entries, as today.
- **No departure for valid programs**: what the scan refused that was not deep (a `/` after `yield` in an ambiguous place) parses.

## 8. Memory and work

```rust
pub trait Budget {
    /// Takes room for `bytes` more of the parse's memory; an error ends the parse.
    fn take(&mut self, bytes: usize) -> Result<(), Exhausted>;
    /// Charges `units` of work; an error ends the parse.
    fn charge(&mut self, units: u64) -> Result<(), Exhausted>;
}
```

- **The arena** takes room for each chunk at its real capacity before it allocates it (4 KiB first, doubling to 1 MiB, then 1 MiB at a time). Everything a parse and its analysis hold lives there or in tables that take room before they grow (the scopes' maps, the references, the line table); nothing else is allocated. A parse that finds no room ends with `Exhausted::Memory`, which `luna-js` turns into `Terminated::Memory`, and frees what it took.
- **`luna-js`'s budget** is its `Room` and its fuel. Today a compile takes room for 320 bytes a byte of text before it parses, an estimate from measurements (js-engine §11.1); that estimate goes, and the room a compile holds is what its arena and tables hold. The bytecode the compiler then emits takes room as it does today.
- **Work**: the lexer charges a unit a byte of text as it passes each token, so a parse out of fuel stops where it got to rather than before it starts; the analysis charges a unit a scope a reference's resolution walks and a unit a binding declared. The total for a text that parses is about today's unit a byte, with the analysis on top.
- **The tools** (`luna-tsc`, `luna-script`) pass `Unbounded`; `luna-script`'s loader passes a budget sized from the module's memory cap when the module is sandboxed, so a hostile file cannot make the host allocate past it before `luna-js` sees the file (§17.4).
- **Tests** (`luna-js`): a compile under a cap ends out of memory exactly when its arena's next chunk does not fit, and raises the process's peak by at most the room it held and one chunk (`a_compile_holds_only_the_room_its_arena_took`); the tests of §11.1 that held compiles to a tenth of the cap keep their names and gate on the real room; a parse out of fuel ends inside the text (`a_parse_out_of_fuel_ends_where_it_got_to`).

### 8.1 As built (X1)

What X1 built differs from §3–§8 in these points; each was checked against official QuickJS at the pin (e585640) where QuickJS has the same question.

- **WTF-8 is QuickJS's** (§4): `JS_ToCStringLen2` writes a lone surrogate as the three bytes of its code point, and `JS_Eval` parses that text, as §4 assumed.
- **`Source`** holds the text only. The line table is made by the lexer as it passes each line terminator and lives on the tree's `Program` (`Program::lines`, `Program::position`), so it is in the arena and takes room there; `Source::position` scans the text, for a position without a tree.
- **Names are not interned**: a name is a slice of the text, or for an identifier spelled with escapes its cooked name in the arena (cooked in a second pass after the lexer checked it, no longer than its text). Comparing two names compares their bytes.
- **The tree**: where oxc's enums inherit another enum's variants by a macro and a transmute, luna's nest it (`Argument::Expression`, `PropertyKey::Expression`, `ForStatementInit::Expression`, `ForStatementLeft::AssignmentTarget`, `ArrowFunctionBody::Expression`, `ExportDefaultDeclarationKind::Expression`, `ArrayExpressionElement::Expression`, `AssignmentTargetMaybeDefault::AssignmentTarget`), since the module has no `unsafe`; `MemberExpression` is a view of the three member nodes, made from an `Expression` or a target. `ParenthesizedExpression` is kept in expressions; an assignment target written in parentheses (`(a) = 1`, `[(a.b)] = c`) is the target itself, its parentheses visible by its span, since no target of ECMA-262 is parenthesized. A class field's `PropertyDefinition` carries the `scope_id` of its initialiser's scope. `VariableDeclarator` carries its declaration's kind.
- **`parse` returns `Parsed`**: the program, the scope tables made while parsing, and `stack_used`, the bytes of native stack the parse took at most, which the depth tests measure.
- **Errors** pass up the recursion boxed, so every result on the stack is two words; with the recursion's cold tails moved out of its frames, a unit of depth takes at most 896 bytes of stack in dev and 864 in release.
- **Labels and jumps** (`break`, `continue`, duplicate labels) are checked as the parser reads them, as QuickJS does, not by `early`. A label is a loop's when a loop follows it through other labels, decided when the loop is reached, so a chain of labels is read once.
- **The depth bound**: `else if` is a recursion in the parser, counted a unit an `else`, so 1,023 `else if`s parse (§7's 511 was the bound of today's count of two units each); a spread in an array literal counts a unit, as in arguments; prefix `++` and `--` count a unit but cannot nest, so their test nests `++a[` (two units a level).
- **Regular expressions**: the lexer checks the flags' letters and duplicates; the bodies are the engine's to compile, and the test262 test of the parser compiles each with `luna_js::regexp` as `luna-js` will.
- **`await`** in the body of a non-async arrow inside an async function is an identifier where QuickJS lets it be one (not in the arrow's parameters).
- **Memory**: bumpalo rounds a chunk's size and adds its footer, so before it lets the allocator make a chunk the arena takes the larger of its step (4 KiB first, doubling to 1 MiB) and twice the bytes the allocation needs with 8 KiB more, and caps the allocator at the room taken; its first take is so at least 8 KiB. The tables beside the arena (the names of the scopes; the parser's records of literals whose spread is followed by a comma, of identifiers assigned in parentheses, of each class's private names) take the room of their next table, with its control bytes and alignment, before they grow. Nothing else is allocated while parsing but an error's message. Measured (`syntax_budget.rs`, Intel Core i5-14490F): 207,974 bytes of mixed text take 8.95 MB of room and allocate at most 7.40 MB; a `var` of 100,000 names (788,893 bytes) takes 56.8 MB and allocates at most 39.7 MB.

## 9. Scope analysis

### 9.1 Made while parsing, resolved after

As QuickJS's parser does (`push_scope`, `add_scope_var`, `define_var`): each scope is made when the parser enters it, each binding is declared where its declaration is parsed, and each identifier reference is recorded with its scope. After the parse, a pass resolves every reference by walking its scopes outwards (QuickJS's `resolve_variables`), marks the bindings closures capture and the scopes that contain a direct `eval` or are inside a `with`, and checks the early errors that need whole scopes (§10). The ids are written into the nodes as they are made.

### 9.2 Environments as ECMA-262 has them

These are what `luna-js` patches over oxc's analysis today; here they are the analysis.

- **Parameters and body**: when a function's parameters are not plain (a default, a pattern, a rest), its body's `var`s are an environment of their own (FunctionDeclarationInstantiation step 28). A `var` or a function of the body named as a parameter is a symbol of its own, marked as starting with the parameter's value; the closures of the parameters see the parameter's symbol. The evals of the parameters and of the body are told apart by the `Context` (§6.4).
- **A class's own binding**: a class declaration has two symbols, the outer binding and an immutable inner one in the class scope, initialised after the class is made and before its static elements run.
- **`catch (e) { var e }`** (B.3.4): the parameter's symbol in the catch scope, and the `var` a symbol of the function's scope, so inside the block the name is the parameter and outside it the `var`.
- **Block-level functions** (B.3.2, and B.3.3 for a function that is the body of an `if`): a function declared in a block of sloppy code is a binding of the block, and also a `var` of the function's scope when that would not conflict with a lexical binding between them, as ECMA-262's web-compatibility semantics say; the analysis marks the two so the compiler copies the value at the declaration's evaluation. This is `front::annex_b`'s rewrite made the analysis's own.
- **`for (var x = e in o)`** (B.3.5) in sloppy code.
- **Labelled function declarations** (B.3.1) in sloppy code.
- **Global code**: top-level `var`s and functions are marked global (properties of the global object), top-level lexical bindings the realm's declarative record's.

### 9.3 What it answers

The API keeps `oxc_semantic`'s names where `compile/` uses them, so that code does not change: `root_scope_id`, `scope_parent_id`, `scope_flags` (strict, function, arrow, class static block, top), `get_bindings`, `symbol_name`, `symbol_flags` (var, lexical, const, function, class, catch parameter, import), `symbol_scope_id`, `get_reference` (`symbol_id`, read/write). Added, for what `front` computes today:

| Today | Here |
|---|---|
| `front::captured` (a symbol a function other than its own refers to) | `Analysis::captured(symbol)` |
| `front::eval_calls` (each direct `eval`'s scope) | `Analysis::eval_calls()` |
| `front::function_scope` | `Analysis::function_scope(scope)` |
| `front::block_functions` | the two symbols of §9.2 |
| the class's own binding, the parameter/body split, the catch parameter, patched in `compile/` | the symbols of §9.2 |
| `with` and eval scopes found by walking | `scope_flags` `CONTAINS_EVAL`, `IN_WITH` |

### 9.4 The node table

`luna-tsc` and `luna-script` walk upwards (`parent_kind`, `ancestor_kinds`, a reference's node). `Nodes::build(&program, &analysis)` gives each node an id, its parent and its kind (an enum of references to the nodes, as oxc's `AstKind` is), and each reference its node, in one walk. `luna-js` never builds it.

## 10. Early errors

ECMA-262's early errors for ES2025 with Annex B, each where it can first be known: in the lexer (bad escapes, numeric separators, legacy octal in strict code and in templates' cooked parts, unterminated literals), in the parser (the grammar, reserved words and `yield`/`await` by context, `arguments` and `eval` as binding names in strict code, `delete` of a name in strict code, `with` in strict code, `new.target` and `super` by context, duplicate `__proto__`, invalid assignment targets, a lexical declaration where only a statement may stand, `let` named `let`, a class's special methods, `#constructor`, regular-expression flags, duplicate parameters where they are not allowed, `"use strict"` with non-simple parameters, `import.meta` outside modules, import and export outside a module's top level, duplicate keys of import attributes), and in the analysis (redeclarations, undefined and duplicate labels, `break` and `continue` targets, private names a class does not declare and duplicate ones except a getter and setter pair, duplicate exports and exports of names the module does not declare, and an eval's `var` against the lexical bindings around it, which stays a run-time `SyntaxError` of EvalDeclarationInstantiation).

- **Messages** are luna's own, following official QuickJS's wording where it has one (`unexpected token in expression: …`, `invalid assignment left-hand side`), and show at most 64 characters of a word of the source, as today. The oracle compares kinds of errors, not messages (js-engine §20.4).
- **Gate**: every test262 test in the ES2025 scope with `negative: phase: parse` or `phase: resolution` passes, and every other test in scope parses.

## 11. Assignment to a call (Annex B)

In sloppy code, a call may stand where Annex B's run-time errors for function-call assignment targets allow it: the left of `=` and of the compound assignments other than `&&=`, `||=` and `??=`, the operand of `++` and `--`, and the target of `for…in` and `for…of`. The parser makes it a `SimpleAssignmentTarget::CallExpression`. In strict code each is an early `SyntaxError`, as the logical assignments are everywhere. `luna-js` compiles it as the call, then a `ReferenceError` (`invalid assignment left-hand side`), in the order the tests at the pin check: the callee and its arguments are evaluated and the call made, and nothing of the right side runs. These are the 7 tests of the ES2025 scope that fail today (js-engine §11.1); with them the scope passes whole.

## 12. Modules

Every import and export form of ES2025: default, named, namespace, string names (`export { x as "a-b" }`), `export * as ns`, re-exports, `import.meta`, dynamic `import()` with its optional second argument, and import attributes (`with { type: "json" }`). `ModuleRecord` gives the requests in source order with their attributes and spans, the import entries, and the local, indirect and star export entries, as ECMA-262's Source Text Module Record has them; `luna-js`'s `module.rs` builds its records from it and `luna-script` checks imports from it, as both do from oxc's record today. Source phase imports (`import source`, ES2026) and `import defer` are outside the scope and fail to parse.

### 12.1 As built (X2)

What X2 built differs from §9–§12 in these points, each checked against official QuickJS at the pin (e585640) where QuickJS has the same question.

- **Redeclarations are found where a declaration is parsed**, as QuickJS's `define_var` finds them, not in a pass after: a `var` walks out to its function's scope past each block, refused by a lexical binding of its name there (a catch parameter that is a name excepted, a catch parameter that is a pattern not); a lexical binding is refused by a binding of its scope, by a parameter of its function's body, by a catch parameter of its block and by a `var` that crossed its scope (each scope keeps the innermost scope a `var` of each name came from). The message is QuickJS's: `invalid redefinition of lexical identifier '…'`. Only resolution, Annex B's block functions and the module's exports wait for the end of the parse.
- **`catch (e) { for (var e of …) }`** parses: ES2025 dropped B.3.4's rule against it (test262's `catch-redeclared-for-of-var.js`), as QuickJS at the pin does.
- **`with`, eval and capture**: `ContainsEval` marks the scope of each direct `eval` (a call of the name `eval`, parenthesized or not, not optional), and `eval_calls()` lists those scopes in source order; resolution charges a unit a scope it walks, and marks a symbol `Captured` when the walk crossed a function's scope. `for (var e = x in o)` inside a catch is plain `var` scoping here; X3 marks what its compile needs.
- **The module record** keeps names as the text has them (a string export name as its UTF-16 units in the arena, read with `Name::name` as text where it is well formed), requests deduplicated by specifier and attributes in any order (ECMA-262's ModuleRequestsEqual), and a namespace imported and exported again (`import * as ns …; export { ns }`) an indirect export of all, as QuickJS makes it after its parse; ECMA-262's ParseModule keeps it a local export, which resolves to the same namespace, and an indirect one lets a resolution compare it with another module's `export * as` without a binding of its own. The exports' early errors (`export '…' is not defined`, `duplicate exported name '…'`, QuickJS's wording) are checked with the record's names after the parse.
- **`Visit`** is generated from `ast.rs` by a script kept out of the tree: one `visit_<node>` a node and its `walk_<node>`, each taking `&'a` the node, with `enter_node` and `leave_node` given an `AstKind`, as oxc's are. `Nodes::build(arena, budget, &program, &analysis)` takes its room as everything else does.
- **The test of test262's parse phase** resolves the module graph of a `phase: resolution` test (ResolveExport over the records of the files it imports, the JSON ones read as JSON) in the test itself; the engine's own resolution stays `luna-js`'s.
- **The oracle** compiles without running in official QuickJS through `luna-js-oracle`'s `compile`, a module's imports loaded as empty modules; QuickJS's own stack overflow, a `SyntaxError` with the message `stack overflow`, leaves the input out. Ten-minute runs found QuickJS at the pin departing from ECMA-262 in these readings, each checked in its source; the oracle leaves out an input that differs only by one, as luna's reading of the input itself shows (each has a test of what it leaves out):
  - it reads an array literal's elements without commas once past a hole or its 32nd element (`js_parse_array_literal`'s second loop: `[, 1 2]`);
  - it reads on after an exported variable declaration without the semicolon or line break that ends it (`export var x = 1 2;`: `js_parse_export` returns without `js_parse_expect_semi`);
  - it reads the token after a class's closing brace in the class's strict mode, so it refuses a word strict code reserves there in sloppy code (`class A {} let = 1;`);
  - it refuses a field named `prototype` that is not static (`class C { prototype }`), an assignment to a call of `eval` or of `async` with a spread argument (`eval(x) = 1`, `async(...x) = 1`, which sloppy code allows as it allows `f() = 1`), an arrow whose one parameter is named `async` (`async => 1`), and a relational operator after `#x in o` (`#x in o < p`);
  - it lets a lexical declaration of a catch block redeclare a name the catch's pattern binds (`catch ({ f }) { let f; }`), does not check private names after a `return` (`return\n this.#x`), reads a number alone in an object pattern (`({3, a} = o)`), takes a parenthesized assignment to a call as a target (`(f() = x) = 1`), and leaves the clash of a script's top-level function with a lexical binding to the script's instantiation (`let f; function f() {}`);
  - its regular expressions read a property escape with an empty value as one without (`\p{ASCII=}`), allow a group name twice in one alternative (`(?<x>a)(?<x>b)`), and in a `v` pattern read any class atom in `\q{…}` (`[\q{{a}]`), allow strings in a negated class (`[^\q{ab}]`, `[^\p{RGI_Emoji}]`) and refuse an escaped punctuator (`[\&]`).

## 13. Positions and errors

A `SyntaxError` is a message and a span. `luna-js` turns the span into the source's `line:column` for the exception's `at`; `luna-script` and `luna-tsc` into the file's `file:line:column`, through the tool's source map where there is one (§15.3). Every node has a span; `luna-js`'s position tables keep span offsets as today.

## 14. What `luna-js` takes (X3)

- `front` becomes glue: a parse with `luna-js`'s `Budget` and `Context`, and the conversion of a `SyntaxError` into an exception. `front::nesting`, `front::depth`, `front::annex_b`, `front::Text` and `Context::allows` are deleted.
- `compile/` changes its imports to `luna_js::syntax`'s, reads `ParenthesizedExpression` where it reconstructed parentheses from spans, reads the symbols of §9.2 where it patched oxc's (`eval.rs`'s parameter and body scopes, `class.rs`'s inner binding, the catch parameter in `stmt.rs`, the block functions), and compiles §11.
- `eval.rs` converts the text to WTF-8 instead of escaping it; the room for a function's constructor's text is the text's.
- `Cargo.toml` loses the eight oxc crates.
- A test (`the_parser_uses_nothing_of_the_engine`) holds §3's rule.
- The test262 runner's `known_failures.toml` loses its last entries of the ES2025 scope: **42,344 of 42,344**.

### 14.1 As built (X3)

What X3 built differs from §14 and §7–§11 in these points.

- **The compiler sees through parentheses**: `expr` and the places that ask what an expression is (a callee, the operand of `typeof` and `delete`, a tag, the value a name or key names, a tail call) read `without_parentheses()`; IsAnonymousFunctionDefinition does too, so `x = (function () {})` names the function, while a parenthesized target (`(f) = function () {}`) names nothing, as its span shows.
- **The catch clause's scope** holds its parameter, and the block its own declarations; a `var` named as a catch parameter that is a name is the function's binding, but its declaration and a `for (var e of …)` head assign the parameter, which the compiler redirects while it compiles the block (B.3.4). Annex B's twin is still the function's `var`.
- **The parameters and the body**: the body's scope is entered after the parameters are bound; each `var` of it named as a parameter starts with the parameter's value, and every other one in a register starts undefined.
- **Three readings of the analysis corrected**, each with its test in `syntax_scope.rs`: a direct `eval` in an arrow's parameters is in the arrow's scope (the cover grammar read it in the scope around, and `move_into` now moves it); `arguments` in a function that does not declare it is that function's object, whatever the functions around declare; a block function named `arguments` has no twin in a function (B.3.2.1).
- **A pattern's nesting is the tree's**: the parser counts a regular expression's groups, a unit each, and its classes, two each (their recursion takes about twice a group's stack), with the pattern's own disjunction, in the tree's depth, and reports the bracket that goes past it; `luna-js`'s parser of patterns has the same bound (`MAX_DEPTH`, 1,024 units, from 256), so `new RegExp` nests as deep as a literal.
- **The compile's stack**: `front::depth_for_stack` turns the native stack the host has left into the parse's `Context::max_depth`, past which the parse ends with `Exhausted::Stack` and the compile with a `RangeError`; `DEEPEST_COMPILE_STACK` stays 64 KiB and 1 KiB a unit, measured below (§20). `expr_inner`'s arms are out of line, so a link of a call chain takes about 540 bytes of the compile's stack instead of 1,360. A link of an optional chain (`?.`) takes `OPTIONAL_UNITS` = 2 and `async(…)` `ASYNC_CALL_UNITS` = 2, since the compiler takes about twice a call's stack for each; the compiler builds a direct `eval`'s chain of scopes in a loop, so a direct `eval` at the bottom of a nest takes no more stack than the nest.
- **`luna-script`'s check before its own parse**: a `.js` module is parsed with luna's parser under the same bound, and any error of the source refuses it; a `.ts` module and the code of `script.eval` are scanned for their brackets and prefixes first (the scan `front::nesting` was, moved to `luna-script`), refused deeper than the stack left holds, until package 15 parses them with luna's parser. Open: the check parses with an unbounded budget, and a module is parsed three times (the check, oxc, `luna-js`); package 15 (Y1) parses once, under the budget of the load.
- **The compile's memory**: the arena's room is held until the compile ends, and each code the compile makes is checked against the cap before it is made; the compiler's own tables are not counted. A compile takes at least the arena's first step (§8.1), so a call under a cap needs at least 8 KiB of room for its compile where the estimate asked 320 bytes a byte of its text (two tests of the cap give it 16 KiB, where they gave 2 KiB). `Function(…)`'s text takes its room until the code's source takes it over, so the text is counted once.
- **Fuel**: a unit a byte of WTF-8 text, so the text of a JavaScript string costs a unit for each ASCII character, two or three for any other (a lone surrogate three, a code point past U+FFFF four for its two code units), where each code unit cost one.
- **The compiler's lookups by name are maps**: a class's private names, a module's requests, its imported bindings and its bindings' slots, what a function captures, and the functions a script or an eval's code declares at its top level, so a compile of many names takes time in proportion to its fuel (`a_compile_of_many_names_takes_about_the_time_its_fuel_buys`, `limits.rs`: 20,000 and 80,000 functions declared by a script and by an eval's code (run), a function reading 10,000 and 40,000 variables of the one around it, as many private names declared and read, imports from as many modules, 25,000 and 100,000 re-exports; a unit of the large source takes 0.99 to 1.28 times as long as one of the small, so the test holds the growth under 2; with any of these a list, 2.3 to 3.3 times, and 40,000 private methods took 1.3 s to compile in dev, 91 ms after).
- **Positions**: a regular expression's flag that is unknown or repeated is an error at the flags, and a flag that cannot follow another (`uv`) at that flag.
- **`delete` of an optional chain** compiles (`delete a?.b`, `delete a?.[k]`, `delete a?.b.c`), `true` where the chain short-circuits; nothing is left that the compiler refuses as not supported, and the test262 runner's mark for it is gone.

## 15. The script host reads JavaScript (Y1)

### 15.1 Loading

- A script module's files are `.js`. The entry is `<stem>.js` beside the manifest; an import resolves as today without the TypeScript steps: the path as written, then with `.js` added. Script tests are `*.test.js`.
- **A `.ts` file is a load error**, wherever it is named (the entry, an import, `luna_module!`'s `script`): `` main.ts is TypeScript, which luna does not load: compile it to JavaScript with your tool (tsc, esbuild, swc, …) and point the module at the `.js` it writes ``, with the importing file's position. An import that finds only `aim.ts` beside the importer says the same of `aim.ts`. Nothing else about TypeScript is checked: a `.js` file holding TypeScript syntax is a `SyntaxError` at its first TypeScript token.
- Each file is parsed once by `luna_js::syntax` for its imports, its `throw`s, its first `**`, code built from strings and its source map comment, as `transform` reads them from oxc's parse today, and compiled by `luna-js` from its text after the rewrites.

### 15.2 Rewrites are edits

Today `transform` changes oxc's tree (`AstBuilder`, `VisitMut`) and prints it again with `oxc_codegen`. Without TypeScript there is nothing to print: every rewrite luna makes replaces or inserts text at a span, which `esm.rs` already does with its own list of edits.

- `luna_script::edit::Edits` holds replacements and insertions by span, applies them in one pass, and gives the new text and a source map from the new text to the old: each unchanged run maps to itself, each replacement to the start of what it replaced.
- The rewrites as edits: the inlined accessors (`inline.rs`: a call `p.x(i)` replaced by its indexing, the column declarations inserted after the view's declaration); a module library's `Rewrite::Tag`, `Entry`, `Script`, `Cell`, `Returns` and `Enum`, and the glue import; `**` as `Math.pow` in a module that ships compiled; the browser backend's function form (`esm.rs`); `script.eval`'s wrapper (§18); T3's test262 subset's `var` to `let` in `luna-tsc`'s tests.
- Byte-exact output means a file without rewrites runs as written, as a `.js` file does today, and one with rewrites keeps every untouched character, comments included.

### 15.3 Source maps

- `luna-script`'s `sourcemap.rs` replaces `oxc_sourcemap`: it reads a version 3 map (JSON, base64 VLQ mappings, `sources`, `sourceRoot`, `names`; `sourcesContent` is allowed and not read), writes the maps of §15.2, looks a position up, and composes two maps. Index maps (`sections`) do not parse, as today.
- A position goes through luna's map of the edits, then to the thrown value's inside a `throw`, then through the tool's map, as K1 built it (compiled-scripts §18.8). The difference: luna's own map is now the edits', where it was oxc's printer's.
- A file without a map (none written, or the comment missing) runs with positions in its JavaScript; that is no error. A map that cannot be read is ignored and `script.list` gives `source_map_error`, as today.
- Open: a map's columns are in UTF-16 code units, as `tsc` and the source map format count them, while luna's columns count characters. On a line with a character outside the Basic Multilingual Plane (an emoji, say) before the position, the column luna looks up, and the TypeScript column it reports, are off by one for each such character. Left as it is until a line like that matters.

### 15.4 Hot reload

The watcher reloads a module when one of its `.js` files or their maps changes, as it reloads on a source file today. An author's tool in watch mode (`tsc --watch`, `esbuild --watch`) writes the JavaScript and the map of a file one after the other; the watcher's debounce takes both, and a reload that read a stale map gives stale positions until the next change, never a failure. luna watches no TypeScript.

## 16. What the compiler takes (Y2)

`luna-tsc` reads JavaScript only, through `luna_js::syntax`, with the node table of §9.4. Its typing never came from annotations (ADR 0042), so what goes is what read them:

| Today | Here |
|---|---|
| `rust.rs`'s `exports` and `letter`: an export's Rust signature from its TypeScript annotations (`number`, `boolean`, `void`, `Entity`), a warning for an export without them | the Rust part declares the exports it calls (below); an export without a declaration has no Rust symbol, silently |
| `check.rs`'s `annotation`: a warning when a callback's parameter is annotated other than `Chunk`, `CapabilityContext` or `ApiContext` | gone |
| `check.rs`'s `check_annotation` and `agrees`: a warning for an annotation that disagrees with the type luna proves | gone; `tsc` checks annotations against the generated declarations |
| `check.rs`'s `cast` and `non_null`: `as`, `<T>` and `!` keep a function interpreted unless luna proves them; `as const`; `satisfies` read through | gone; the JavaScript has none |
| `TSTypeAliasDeclaration`, `TSInterfaceDeclaration` skipped as statements; `import type` left out of imports | gone |
| `lib.rs`: the entry `<stem>.ts` else `.js`, a `.js` import resolving to its `.ts` | `.js` only, as §15.1 |
| `fuzz.rs` writes TypeScript (annotated parameters, `new Map<…>()`) | writes JavaScript, and for a mixed module's exports their Rust declarations |

- **Export declarations in the Rust part.** A mixed module's Rust part declares, in `src/script.rs` beside the functions the script calls, the functions of the entry file it calls back:

  ```rust
  luna_abi::script_exports! {
      /// The share of a hit armor of `reduction` takes off.
      fn absorbed(reduction: f64) -> f64;
  }
  ```

  Parameter and result types are `f64` (a number), `bool` and `luna_script_rt::Entity`, and the result may be `()`. The macro expands to nothing; the build script reads it with `syn`, as it reads `script.rs`'s public functions today, and generates `crate::ts::absorbed(host, reduction) -> Result<f64, i32>` as today. A declared function the entry file does not export by a function declaration, or exports with another number of parameters, is a build error naming both. The run-time check of each `return` (`Rewrite::Returns`, `__luna_returns`) takes its type from the declaration. `<module>/rust.d.ts` lists the declared exports in a comment block, so a TypeScript author sees what the Rust part expects.
- **Enums from plain JavaScript.** Besides the shapes `tsc` and esbuild emit (compiled-scripts §18.8), an enum is a `const` the file declares at its top level, exported or not, whose value is an object literal or `Object.freeze` of one, with every property a plain name or string key and a finite number literal: `const Mode = Object.freeze({ Idle: 0, Run: 1 });`. Every other use of it is held to the same allow-list as the emitted shapes, and `__luna_enum` checks the object when the top-level code has finished, as it does for them. A property that is not a number literal, a computed key, a method, a spread, a getter or `__proto__` makes it an ordinary object, and its readers interpreted with the reasons §18.8 gives.
- **The fingerprint** is unchanged: over the files as luna loads them, which are now always the author's JavaScript.

## 17. TypeScript is the author's

### 17.1 What luna gives a TypeScript author

- **The generated declarations**, as built (scripting §5.11, compiled-scripts §7.7): `luna.d.ts` and `lib.luna.d.ts` (TypeScript 7.0.2's ES2022 library without the globals luna removes), one `<module>.d.ts` per contract module, `<module>/rust.d.ts` per mixed module, and a `tsconfig.json` with `paths`, `"noLib": true` and `noEmit`. `script.describe` returns them, and `luna-script-types` writes them. luna does not fetch, pin, ship or run any TypeScript tool for an author, in the editor, in builds, in packs or at run time: the author compiles with `tsc`, esbuild or another tool, and type-checks with it against these declarations.
- **The story for a TypeScript author** (Y3 writes it in the guides): write the generated declarations into the project; compile the TypeScript with one's tool in watch mode to ES modules with source maps where the module's manifest names its `.js`; luna loads the JavaScript, reloads it when the tool writes it again (§15.4) and names the TypeScript's `file:line:column` through the map (§15.3). A JavaScript author may run `tsc --checkJs` against the same declarations; luna neither configures nor runs it.
- **A game project's layout, modules imported from outside the project, a TypeScript project luna may create for a module, and declarations of a module's own**: decided by the game-project research (to come).
- TypeScript 7.0.2 and esbuild 0.28.2 are recorded as what the compiler's corpus was built with (compiled-scripts §18.8): evidence that what common tools emit is what luna reads, not a dependency. A pinned `tsc` serves luna's own tests only (§17.3).

### 17.2 The repository goes JavaScript-first (Y3)

The repository has 27 tracked `.ts` files outside `research/` (two of them luna's declarations), and about 150 names of `.ts` files in some 30 Rust files, most of them TypeScript sources written inline in tests (`crates/luna/tests/project_modules.rs`, `examples/demo/src/web.rs`, `crates/luna-scene/tests/contract.rs`, `luna-tsc`'s and `luna-script`'s tests, the `armor` example's).

| Files | Become |
|---|---|
| the examples: `examples/demo/assets/modules/counter`, `examples/demo/scripts/advanced_scene.ts`, `examples/gameplay/scripts/combat`, `examples/mixed/armor` (and `tests/edges`), `crates/luna-script/examples/{guide,orbit,turret}` | JavaScript, each with its `.test.js`; the types they had go, with JSDoc only where a doc comment said something |
| fixtures: `crates/luna-script/tests/fixtures/mathbits`, `crates/luna-script/tests/library/counter` | JavaScript |
| inline sources in Rust tests | JavaScript; a test about TypeScript becomes a test of §15.1's error |
| `crates/luna-tsc/tests/emitted/src/{ops,enums,computed,bundle}` | stay TypeScript: they are the sources of tool output the tests read |
| the five examples' TypeScript as the corpus was built from it | moved to `crates/luna-tsc/tests/emitted/src/<example>/`, so `build.sh` still rebuilds the corpus byte for byte; the test `the_example_modules_built_by_tsc_and_esbuild_compile_as_their_typescript_does` becomes `…_compile_as_the_example_s_javascript_does` |
| `crates/luna-script/tests/fixtures/emitted/src/main.ts` | stays: the source its map names |
| `luna.d.ts`, `lib.luna.d.ts` | stay: they are luna's declarations |
| `research/**` | untouched |

`crates/luna-script/tests/declarations.rs` parses the generated declarations with oxc's TypeScript parser today. It becomes a comparison with checked-in expected files, and the tests of §17.3 compile them with `tsc`.

The guides (`docs/guides/scripting.md`, `gameplay.md` §6, `module-authoring.md`), `luna-script`'s operations (`op.script.agent`, `op.script.compile`, `op.script.develop`) with their `zh-CN.docs.toml` entries, and the design docs' examples show JavaScript, with one section on writing a module in TypeScript (§17.1).

### 17.3 A pinned `tsc` for luna's own tests

A test-only tool, as test262 and official QuickJS are (js-engine §20.3): `tools/fetch-js-sources.sh` also fetches TypeScript's native compiler at a pinned version (7.0.2, the corpus's, recorded in `crates/luna-js/sources.toml` with each platform's URL and SHA-256) into the shared cache (`~/.cache/luna/tsc/<version>/`). No build, pack or shipped binary uses it, and luna never runs it for an author. Tests that need it fail naming the script when it is missing, as the test262 tests do:

- `the_generated_declarations_compile_with_tsc` (`luna-script`): the declarations of an App with every engine module and the examples, under the generated `tsconfig.json`, with no error; and a script that uses a pruned global (`Math.random`, `Date`) reported, as compiled-scripts §7.7 checked by hand.
- `the_corpus_rebuilds_byte_for_byte` (`luna-tsc`): `build.sh` with the pinned `tsc` reproduces `tests/emitted/tsc-*` (esbuild's part stays by hand: no esbuild is fetched).

### 17.4 Sandboxed modules

A sandboxed module is JavaScript only, like every module. Its files are parsed by `luna-script`'s loader with the depth bound and with a budget sized from the module's memory cap, then compiled by `luna-js` under the module's own limits; no part of a sandboxed module is read by a parser luna does not bound.

## 18. `script.eval`

- `script.eval { code, fuel?, memory_mb?, grants? }`: `code` is JavaScript, the body of an async function, as today; `lang` is gone from the descriptor's arguments and, like any argument the capability does not list, is not read. Code with TypeScript syntax fails as a `SyntaxError` at its first TypeScript token.
- The wrapper parses the code with `Goal::Script` and `return` allowed, moves its import declarations after the function and blanks them in place, as today, by edits, so its source map maps every position exactly: the columns of line 1 no longer carry the function header's length. The file is `eval.js`.
- `luna-mcp` forwards the arguments as given. Its instructions say: "luna_invoke `script.describe` for the TypeScript declarations of a module, component or API table, then `script.eval` with JavaScript code". The operation `op.script.agent` and the agent guides say the same: an agent reads TypeScript declarations as the reference for names and types and writes JavaScript.

## 19. Packages, slices and order

### 19.1 Packages

| Package | Slices | Issue | Lines | Starts after |
|---|---|---|---:|---|
| 14. The syntax | X1, X2, X3 | to be opened | 19.5k written, 1.5k deleted | X1 and X2 at once (a new module nothing uses yet); X3 after package 9 merges |
| 15. JavaScript only | Y1, Y2, Y3 | to be opened | 6.5k written, 6k converted, oxc's code removed | package 14 and package 9 |

| Slice | Title | Depends on | Lines |
|---|---|---|---:|
| [X1](js-engine-slices/X1.md) | `luna_js::syntax` I: source, arena and budget, lexer, tree, parser, the depth bound | — | 11k |
| [X2](js-engine-slices/X2.md) | `luna_js::syntax` II: scope analysis, early errors, module records, the node table; test262's parse phase whole | X1 | 6k |
| [X3](js-engine-slices/X3.md) | `luna-js`'s compiler on its parser: oxc, the scan and the escapes out; the 7 tests; gates | X2, package 9 | 2.5k (−1.5k) |
| [Y1](js-engine-slices/Y1.md) | `luna-script` reads JavaScript: `.js` only, rewrites as edits, luna's source maps, `script.eval` and MCP in JavaScript | X3 | 3k |
| [Y2](js-engine-slices/Y2.md) | The compiler reads JavaScript through `luna_js::syntax`: TypeScript's uses out, exports declared in Rust, enums from plain objects | X3 | 2.5k |
| [Y3](js-engine-slices/Y3.md) | The repository goes JavaScript-first; guides; oxc leaves the workspace | Y1, Y2 | 1k written, 6k converted |

### 19.2 Why two packages

The user prefers few, large packages. These two cannot be one: package 14 must land before package 11 (#507), which rewrites the compiler's and interpreter's hot paths in `luna-js` and would otherwise do it over oxc's tree, while package 15 changes `luna-script` and must follow package 9 (#495), which is still changing it (H3, H4, Q1, Q2). Inside each package the slices are in order, built on one branch and reviewed once.

### 19.3 Order with the open work

1. **Package 9** (#495, being fixed) merges. X1 and X2 build meanwhile: a new module of `luna-js` that nothing uses yet, so no conflict.
2. **X3**, then **package 11** (#507) on the new front end.
3. **Package 15** after package 9 and X3. It may run beside package 11 (different crates) and beside **I6** (#500), whose `luna.script` change is small: whichever merges second merges the other in.
4. **K2** (#515, package 13) after package 15: both change `luna-tsc`'s checker and `luna-script`'s `library.rs` and `transform.rs`, and K2's are the smaller.
5. **The rename and merge**, last (#520, whose scope ADR 0055 replaces): `luna-tsc` and `luna-jit` into `luna-js2rs` with the feature `jit` (where #520 proposed renaming `luna-tsc` alone to `luna-script-compiler`), `luna-js-num` and `luna-script-rt` into `luna-js-rt`, `luna-js-oracle` moved to `tools/js-oracle/`; `luna-js` and `luna-script` keep their names (§3.1).

## 20. Gates

Calibrated on the Intel Core i5-14490F (release, pinned, no other test running), each recorded by the slice that owns it, an absolute gate lowered to twice its median, as js-engine §18 does. Official QuickJS runs through the oracle crate in the same process run, so the relative gates hold on any machine.

| What | Gate, owned by |
|---|---|
| test262, the ES2025 scope (`language`, `built-ins`, `annexB`) | 42,344 of 42,344 — X3 |
| test262's parse phase: every test in scope with `negative: phase: parse` or `resolution` fails as it expects, every other test parses | all — X2 (with the parser alone) and X3 (through `luna-js`) |
| the syntax oracle: test262's files in scope, and mutations of each (tokens dropped, doubled and swapped, by a seeded generator in the test), parsed by `luna_js::syntax` and compiled without running by official QuickJS (`JS_EVAL_FLAG_COMPILE_ONLY`) | the same accept or reject for every input under the depth bound, inputs QuickJS refuses for its own stack left out; no panic, no overflow; a 10-minute run finds no difference — X2, X3 |
| the program generator's long run (js-engine §14.3) | no difference over 120 s — X3 |
| parse speed: `luna-js`'s compile of a corpus (test262's `harness/` and `language/` files in scope, the oracle's corpus, the example modules) against official QuickJS's compile without running, in the same run | ≤ 1.5× — X3 |
| parse speed, the parser alone (parse and analysis, MB/s over the same corpus) | recorded with oxc 0.158's parse and semantic on the same corpus, then gated at half the median's throughput once oxc is gone — X2 |
| size: the `syntax` module's share of `luna-js`'s stripped native library | ≤ 0.5 MB (oxc's share: about 0.93 MB) — X3 |
| size: the demo's web module, default release profile | recorded before and after; the module shrinks by oxc's parser and transformer — Y1 |
| memory: room a compile holds per byte of source, over the corpus | recorded (median and maximum); a compile under a cap never raises the peak past the room it held and one chunk — X3 |
| stack: the deepest parse and compile at `MAX_DEPTH`, natively (dev and release) and in wasm32 | fits `NATIVE_STACK` with 256 re-entries — X1 measures, X3 checks |
| `script.eval` of `return 1`, end to end | no regression against package 9's median — Y1 |

Recorded by X1 (Intel Core i5-14490F):

- **Stack**, the deepest parse at `MAX_DEPTH` (`syntax_depth.rs`, `cross_target.rs`): a template's substitutions nested 1,024 deep is the deepest, 918,112 bytes in dev (896 a unit) and 884,783 in release (864 a unit), of the 1,310,720 `NATIVE_STACK` leaves beside 256 re-entries of 2 KiB; in wasm32 under Node, 409,319 bytes of the stack in linear memory (399 a unit), of the 778,240 Rust's 1 MiB default leaves beside 256 re-entries of 1,060 bytes there.
- **Throughput**, the parser alone (`syntax_speed.rs`, release, test262's `harness/` and its `language/` files in scope that parse, the oracle's corpus and the demo's scripts: 18,937 files, 38.3 MB; seven runs alternating with oxc in one process, load average 3.2 from another build): `luna_js::syntax` 160.6 MB/s (156.8 to 160.9), oxc 0.158's parse and semantic 306.2 MB/s (298.7 to 306.7). luna's number is without the resolution and early errors X2 adds; X2 records both again before it gates.

Recorded by X2 (Intel Core i5-14490F):

- **test262's parse phase** (`syntax_test262.rs`, the parser alone): every test in the ES2025 scope with `negative: phase: parse` or `phase: resolution` is refused, the resolution ones by ResolveExport over the module graph the test loads, and every other test parses and resolves.
- **The syntax oracle** (`syntax_oracle.rs`, `SYNTAX_ORACLE_SECONDS=600`, debug): 30,228,924 inputs in 373 rounds, no difference, load average 8.0 at the start and 11.3 at the end from another agent's builds. The runs before it found one bug of luna's, fixed with its test (a label let a bare `break` stand in the statement it labels when that is no loop: `l: { break; }`), and the readings of QuickJS's §12.1 lists.
- **Throughput**, the parser alone with the analysis (`syntax_speed.rs`, release, the corpus of X1: 18,937 files, 38.3 MB; seven runs alternating with oxc, two runs of the test, load average 4.6): `luna_js::syntax` 149.8 MB/s (149.7 to 149.9) and 149.9 MB/s (149.8 to 150.1), oxc 0.158's parse and semantic 309.0 MB/s and 307.7 MB/s. The gate, half luna's median: `the_parser_reads_at_least_half_its_measured_throughput` holds it at 74.9 MB/s or more.

Recorded by X3 (Intel Core i5-14490F):

- **test262** (full run, 16 threads, 180 s): **the ES2025 scope 42,344 of 42,344**, `language` 23,110, `built-ins` 18,209, `annexB` 1,025; `intl402` 1,131 of 1,178 as before, the same 43 failing. The parse phase (`syntax_test262.rs`) stays whole through `luna-js`.
- **The syntax oracle** (`SYNTAX_ORACLE_SECONDS=600`, debug, load average 7.0 to 10.7): 34,674,354 inputs in 428 rounds, no difference. **The program generator** (`a_long_run_matches_the_oracle`, `LUNA_JS_FUZZ_SECONDS=120`): seeds 50,000,000 to 50,091,042, 91,043 programs on 8 threads, none differs.
- **Compile against official QuickJS** (`compiling_the_corpus_takes_at_most_1_5_times_official_quickjs_s_compile`, release, the corpus of X1: 18,937 files, each compiled without running in one runtime and in one QuickJS realm, a module's imports loaded as empty modules by QuickJS; medians of five runs alternating, load average 3 to 8): `luna-js` 2.376 s, official QuickJS 3.122 s, **0.76×**; each compiled 18,934 files.
- **Size** (`luna_js_syntax_s_share_of_the_stripped_library_is_at_most_0_5_mb`, release, `examples/limits_probe`'s native library): the symbols of `luna_js::syntax`, code and data, **315,936 bytes**, of 7,955,113 bytes of named symbols in a 23,207,272-byte stripped library (Intl's data is most of the rest).
- **Memory**: over the corpus a compile's arena holds a median of 13 bytes of room a byte for the 285 files of 4 KiB or more, at most 104, and 14 over the whole corpus (`the_room_a_compile_holds_a_byte_of_the_corpus`). The text that takes the most, arrow functions in an array, holds 231 bytes of room a byte (160 allocated) and makes 77 bytes of code a byte; under a 32 MiB cap the process's peak grew 296 to 344 bytes a byte for the texts that compiled, none within a tenth of the cap (`a_compile_the_cap_lets_through_stays_a_tenth_under_the_cap`), and `a_compile_holds_only_the_room_its_arena_took` holds a compile to its arena's room, its code and one chunk.
- **Stack**, the deepest compile at the bound (a child process per size, 4 KiB steps): a pattern's groups 1,022 deep take 974 KiB in dev and 1,006 KiB in release, the deepest; then templates' substitutions (926 and 894 KiB, the parse's), calls nested in calls (894 and 830 KiB), arrow bodies (874 KiB in dev); a call chain of 1,024 links 558 KiB in dev, 1,373 KiB before `expr_inner`'s arms went out of line. A pattern compiled alone (`luna_js::regexp`): 1,023 groups 970 and 1,002 KiB, 511 classes in classes 778 and 546 KiB (1,023 classes took 1,545 KiB in dev, which made a class two units). All within `DEEPEST_COMPILE_STACK`, 1,088 KiB (64 KiB and 1 KiB a unit), which with 256 re-entries of 2 KiB takes 1,600 KiB of `NATIVE_STACK`'s 1,792. `the_longest_chains_and_the_deepest_pattern_compile_on_the_stack_the_deepest_compile_takes` compiles a 1,020-link call chain, a 1,020-term `&&` chain and 1,020 nested groups on a thread of exactly that. After the review (thread size found by halving, 4 KiB precision, every shape of `syntax_depth.rs` and the eight below at its deepest admitted depth, script and module): the deepest is still a pattern's 1,022 groups, 976 KiB in dev and 1,008 KiB in release, 80 KiB under the budget; templates 928 and 880 KiB, calls 896 and 832 KiB. The shapes the review found: 512 optional calls (`a?.(`, also of `eval`) 673 and 494 KiB, 512 optional elements 474 and 454 KiB, 512 `async(` 577 and 462 KiB, 1,023 blocks around a direct `eval` 657 and 573 KiB, 1,023 `with`s around one 494 KiB (script only), 341 functions around one 693 and 581 KiB, 341 arrows around one 884 and 765 KiB; before, 1,023 optional calls and 1,023 `async(` and the blocks and `with`s around an `eval` overflowed 1,088 KiB. `every_nest_at_the_bound_compiles_on_the_stack_the_deepest_compile_takes` (`front.rs`, a child process) compiles all of them on a thread of exactly `DEEPEST_COMPILE_STACK`, in dev and release; it fails with `OPTIONAL_UNITS` or `ASYNC_CALL_UNITS` at 1 or with the scopes of a direct `eval` built recursively. In wasm32 the deepest parse takes 409,335 bytes (399 a unit) of the 778,240 left beside the re-entries (`cross_target.rs`).

## 21. Decided with this design

The user's decisions of 2026-11-16 are ADR 0055's. The design's own choices:

1. **WTF-8, not UTF-16** (§4): files stay as they are read, as official QuickJS does.
2. **oxc's node names, not a new shape** (§6.2): the switch moves imports, not logic; memory per node is gated instead.
3. **Parentheses are nodes** (§6.2).
4. **A cover grammar for arrows**, not QuickJS's scan ahead (§6.1): each token is read once.
5. **`MAX_DEPTH` stays 1,024 units**, counted in the parser (§7).
6. **Rewrites as text edits with luna's own maps** (§15.2), not a printer: luna has nothing left to print.
7. **Export declarations live in `src/script.rs`** through `luna_abi::script_exports!` (§16).
8. **A plain-object enum is a `const` of number literals**, frozen or not (§16).
9. **The generated declarations' test compares with checked-in files**, and a pinned `tsc`, a test-only tool, compiles them (§17.3).
10. **The game project's layout, imported modules, a TypeScript project for a module, and declarations of a module's own**: decided by the game-project research (to come).

## 22. Answered questions

The two questions this design first left to the user were answered on 2026-11-16: a pinned `tsc` in luna's own tests is allowed, as a test-only tool (§17.3); whether modules ship declarations of their own, with the layout of a game project and the TypeScript project luna may create for a module, goes to the game-project research (to come).

## 23. What this design does not do

- No TypeScript reader in luna, at run time or in builds, and no tool luna runs for an author.
- No new syntax beyond ECMAScript 2025 with Annex B: ES2026's and later proposals' syntax (source phase imports, `import defer`, decorators) fails to parse until the baseline moves.
- No printer from the tree to text.
- No lazy compile of function bodies (js-engine §4 leaves it to a gate that asks).
- No change to what the compiler types or to the boundary between the forms.

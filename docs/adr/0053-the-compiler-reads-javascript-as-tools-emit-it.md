# The compiler reads JavaScript, as tools emit it

`luna-tsc` compiles JavaScript ES modules, whatever produced them: `tsc`, esbuild, swc, another language's compiler to JavaScript, or luna's own oxc transform of a `.ts` file. Fingerprints are taken over the JavaScript the runtime loads. Types still come from luna's declarations and proofs, never from annotations, so nothing in the typing depends on TypeScript. The compiled subset covers the code tools emit for common targets (ES2020 and later): `var`, `void 0`, downleveled optional chaining and nullish coalescing, spread and assign helpers, TypeScript enums as `tsc` and esbuild write them, a bundler's renamed bindings. Positions reach the author's file through the tool's source map composed with luna's own.

We chose this because the user asked for a JavaScript-to-Rust compiler, since code usually reaches luna as JavaScript compiled by other tools (#396, 2026-11-14), and because the typer never trusted annotations (ADR 0042), so JavaScript input costs coverage of emitted patterns, not a new type system.

## Considered options

- **TypeScript source only**: rejected. It ties the option to one tool chain, while every runtime already runs JavaScript.
- **Run TypeScript's checker to type JavaScript from `.d.ts` files**: rejected. Annotations are unsound by design, and luna's declarations already type what compiles.

## Consequences

- A disagreeing annotation can only be reported for files luna transforms itself.
- `luna-tsc` keeps its name.
- Each construct a slice admits is admitted in the forms tools emit for it, with a corpus of the example modules as `tsc` and esbuild build them.

## Status

Accepted 2026-11-14 (map #396). Amends ADR 0042: script modules are JavaScript, of which TypeScript is one source; complete TypeScript remains supported through luna's transform. Design: `docs/design/compiled-scripts.md` §18.

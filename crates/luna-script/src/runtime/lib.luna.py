#!/usr/bin/env python3
"""Writes `lib.luna.d.ts` beside this script: TypeScript's ECMAScript 2022 library declarations
without the globals luna prunes from script modules, for a `tsconfig.json` with `"noLib": true`.

    python3 crates/luna-script/src/runtime/lib.luna.py <TypeScript's lib directory>

The directory holds `lib.es2022.d.ts` and the files it references (`node_modules/typescript/lib`,
or `node_modules/@typescript/typescript-linux-x64/lib` for TypeScript 7). `lib.luna.d.ts` was
written from TypeScript 7.0.2's. The files are concatenated in the order their
`/// <reference lib>` lines take them, each once, without those lines and with one copy of
their licence header. Left out: the files that declare only `SharedArrayBuffer`, `Atomics`,
`WeakRef` and `FinalizationRegistry`; the values `eval`, `Function` (and its constructor's
signatures) and `Date` (its types stay, since `Intl` takes dates); and `Math.random`.
`setTimeout`, `setInterval` and `performance` are no part of ECMAScript.
"""

import re
import sys
from pathlib import Path

PRUNED_FILES = {"es2017.sharedmemory", "es2020.sharedmemory", "es2021.weakref"}

# Each cut once from `lib.es5.d.ts`, with the doc comment above it.
CUTS = [
    "/**\n * Evaluates JavaScript code and executes it.\n * @param x A String value that contains valid JavaScript code.\n */\ndeclare function eval(x: string): any;\n\n",
    "    /**\n     * Creates a new function.\n     * @param args A list of arguments the function accepts.\n     */\n    new (...args: string[]): Function;\n    (...args: string[]): Function;\n",
    "declare var Function: FunctionConstructor;\n\n",
    "    /** Returns a pseudorandom number between 0 and 1. */\n    random(): number;\n",
    "declare var Date: DateConstructor;\n\n",
]

HEADER = re.compile(r"\A/\*!.*?\*/\n*", re.S)
REFERENCE = re.compile(r'^/// <reference lib="([^"]+)" />\n', re.M)


def main():
    lib = Path(sys.argv[1])
    seen = set()
    parts = []

    def visit(name):
        if name in seen or name in PRUNED_FILES:
            return
        seen.add(name)
        text = (lib / f"lib.{name}.d.ts").read_text()
        header = HEADER.match(text)
        if not parts:
            parts.append(header.group(0))
        body = text[header.end():]
        for referenced in REFERENCE.findall(body):
            visit(referenced)
        body = REFERENCE.sub("", body).strip("\n")
        if name == "es5":
            for cut in CUTS:
                assert body.count(cut) == 1, cut
                body = body.replace(cut, "")
        if body:
            parts.append(f"// lib.{name}.d.ts\n\n{body}\n")

    visit("es2022")
    intro = (
        "// TypeScript's ECMAScript 2022 library declarations without the globals luna prunes from\n"
        "// script modules (Date, Math.random, eval, Function's constructor, SharedArrayBuffer,\n"
        "// Atomics, WeakRef, FinalizationRegistry): written by lib.luna.py beside this file.\n\n"
    )
    out = Path(__file__).with_name("lib.luna.d.ts")
    out.write_text(parts[0] + intro + "\n".join(parts[1:]))


main()

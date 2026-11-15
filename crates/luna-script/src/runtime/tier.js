// The page side of the typed tier: a script module's typed functions arrive as one WebAssembly
// module, which the browser compiles off the frame. Its functions go into the engine module's
// function table, where the engine calls them as it calls its own; what they call of the engine
// (the runtime functions) is taken from the same table.

// Compiles by ticket; 0 is never one.
const compiles = [null];

/** Starts compiling `bytes`, a module of `count` functions. `rt` is the JSON of each runtime
 *  function the module imports with its index in `table`, the engine module's function table;
 *  `memory` is the engine module's. Returns the compile's ticket. */
export function luna_tier_compile(bytes, count, rt, table, memory) {
  const c = { base: -1, count, error: null, refused: 0, dropped: false, table, ms: 0 };
  const started = performance.now();
  const indices = JSON.parse(rt);
  compiles.push(c);
  // The bytes are a view on the engine's memory: the compile takes a copy.
  new Promise((done) => done(WebAssembly.compile(bytes.slice()))).then((module) => {
    if (c.dropped) return undefined;
    const imports = { rt: {}, env: { memory, table } };
    for (const [name, index] of Object.entries(indices)) imports.rt[name] = table.get(index);
    const base = table.length;
    table.grow(count);
    imports.env.base = new WebAssembly.Global({ value: "i32", mutable: false }, base);
    return WebAssembly.instantiate(module, imports).then(() => {
      c.base = base;
      c.ms = performance.now() - started;
      if (c.dropped) clear(c);
    });
  }).catch((e) => {
    c.error = String(e);
    // Whether the page refuses this module or WebAssembly itself: an empty module tells.
    return WebAssembly.compile(EMPTY).then(() => { c.refused = -2; }, () => { c.refused = -3; });
  });
  return compiles.length - 1;
}

const EMPTY = new Uint8Array([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0]);

/** Where a compile is: the table index of the module's first function once its functions are
 *  in the table, -1 while it compiles, -2 when the page refused this module, -3 when it
 *  refuses WebAssembly. */
export function luna_tier_state(ticket) {
  const c = compiles[ticket];
  return c.refused || c.base;
}

/** Why the page refused a compile. */
export function luna_tier_error(ticket) {
  return compiles[ticket].error ?? "";
}

/** How long a compile took from its start until its functions were in the table, in
 *  milliseconds. */
export function luna_tier_ms(ticket) {
  return compiles[ticket].ms;
}

/** Forgets a compile and takes its functions out of the table. */
export function luna_tier_drop(ticket) {
  const c = compiles[ticket];
  if (!c) return;
  c.dropped = true;
  clear(c);
  compiles[ticket] = null;
}

// shortcut: the slots stay in the table, empty; a table that grows by a module's functions at
// each load is small beside the module's code, and nothing is reused until that shows.
function clear(c) {
  for (let k = 0; c.base >= 0 && k < c.count; k++) c.table.set(c.base + k, null);
}

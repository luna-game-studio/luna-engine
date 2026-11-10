// `each` done at run time instead of compile time, for comparison: one call of the callback per
// row, whose rows are objects with a getter and a setter per field, over today's views (`each`)
// or over the columns themselves (`eachColumns`).
import { system } from "luna";

function rowOf(view, fields, cur) {
  const row = {};
  for (const f of fields) {
    const get = view[f], set = view["set" + f[0].toUpperCase() + f.slice(1)];
    Object.defineProperty(row, f, { get() { return get(cur.i); }, set(v) { set(cur.i, v); } });
  }
  return row;
}

// Typed-array slot and element size per numeric kind, as the runtime's views index them.
const SLOT = { u8: 0, i8: 1, u16: 2, i16: 3, u32: 4, i32: 5, f32: 6, f64: 7 };
const ELEM = [1, 1, 2, 2, 4, 4, 4, 8];

/** A row whose numeric fields index the column directly, as a runtime-only `each` built into
 *  the runtime could; `binds` gets a function that takes the chunk's columns again. */
function columnRowOf(view, h, write, fields, cur, binds) {
  const row = {};
  for (const name of fields) {
    const d = h.desc.fields.find((x) => x.name === name);
    const K = SLOT[d.kind];
    if (K === undefined) {
      const get = view[name], set = view["set" + name[0].toUpperCase() + name.slice(1)];
      Object.defineProperty(row, name, { get() { return get(cur.i); }, set(v) { set(cur.i, v); } });
      continue;
    }
    const stride = h.desc.size / ELEM[K], at = d.offset / ELEM[K];
    let a = null;
    binds.push(() => { a = view.__luna_column(K, write); });
    Object.defineProperty(row, name, {
      get() { return a[cur.i * stride + at]; },
      set(v) { a[cur.i * stride + at] = v; },
    });
  }
  return row;
}

/** `each` with rows over the columns (`columnRowOf`). */
export function eachColumns(desc, terms, fn) {
  const binds = [];
  each(desc, terms, fn, (chunk, cur) => terms.map(([h, w, f]) =>
    columnRowOf(w ? chunk.write(h) : chunk.read(h), h, w, f, cur, binds)), binds);
}

/** Registers system `desc` whose `fn` runs per row over `terms` ([handle, writes, fields]). */
export function each(desc, terms, fn, make = null, binds = []) {
  const cur = { i: 0 };
  let rows = null;
  system({
    ...desc,
    run(chunk) {
      rows ??= make ? make(chunk, cur)
        : terms.map(([h, w, f]) => rowOf(w ? chunk.write(h) : chunk.read(h), f, cur));
      for (const b of binds) b();
      // A fixed arity, so the engine can inline the call (a spread call it does not).
      const [a, b, c] = rows, it = { get: chunk.get };
      const args = rows.length;
      for (let i = 0; i < chunk.len; i++) {
        cur.i = i;
        if (args === 1) fn(a, it);
        else if (args === 2) fn(a, b, it);
        else fn(a, b, c, it);
      }
    },
  });
}

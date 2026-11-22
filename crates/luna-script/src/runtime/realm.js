// The page side of the browser backend: one script realm per module load or debugging eval, a
// hidden same-origin iframe whose globals are pruned without touching the page's. The engine module
// defines the module's files in it as functions (`esm.rs`), calls the runtime's entry points
// through the functions exported here (numbers only on the per-frame paths), and the runtime's
// raw functions call the engine module's exports with their arguments copied into its memory.
// Columns are views on the engine module's memory, in place.

const encoder = new TextEncoder();
const decoder = new TextDecoder();
// Stack frames from here on are the host's, not the script's.
const HERE = import.meta.url;
// Realms by id; 0 is never one.
const realms = [null];

/** Makes the realm of script module `name`: runs `prelude` (the pruning and `luna.math`) as
 *  its global code, binds the raw
 *  functions of `table` (`[name, kinds]`, kinds one letter per argument: `n` number, `t` text,
 *  `b` bytes, `i` ids) to the engine module's `exports`, and hands them to the runtime through
 *  `__luna_raw`. `shared` is what the engine's raw export acts on. */
export function luna_realm_new(name, shared, exports, memory, table, statuses, prelude) {
  const frame = document.createElement("iframe");
  frame.hidden = true;
  frame.dataset.lunaScript = name;
  (document.body || document.documentElement).appendChild(frame);
  const w = frame.contentWindow;
  // Indirect: code runs as the realm's global code. Kept before the pruning removes `eval`.
  const evaluate = w.eval;
  evaluate(prelude);
  const r = {
    frame, w, evaluate, shared, exports, memory,
    code: new Map(), modules: new Map(), ns: null, out: "",
    // The chunk call in progress: its pointers, and the views made over `seen`.
    call: null, seen: null, entities: null, columns: null, marks: null,
  };
  const raw = evaluate("({})");
  raw.statuses = w.JSON.parse(statuses);
  JSON.parse(table).forEach(([f, kinds], index) => { raw[f] = shim(r, index, kinds); });
  r.raw = raw;
  w.__luna_raw = raw;
  realms.push(r);
  return realms.length - 1;
}

/** Defines module `name` as `code`, a function form, evaluated when first imported. */
export function luna_realm_define(id, name, code) {
  realms[id].code.set(name, code);
}

function require(r, name) {
  let ns = r.modules.get(name);
  if (ns) return ns;
  const code = r.code.get(name);
  if (code === undefined) throw new r.w.Error(`the realm has no module \`${name}\``);
  ns = r.w.Object.create(null);
  r.modules.set(name, ns);
  r.evaluate(`${code}\n//# sourceURL=${name}`)((n) => require(r, n), ns);
  return ns;
}

/** Runs entry `what` of the realm: `start` (the runtime, then contract runtime `text`),
 *  `evaluate` (module `text`, registration allowed), `load`, `unload`, `invoke` (capability
 *  `index` with the JSON `text`), `call_script` (interpreted function `index` for the module's
 *  library, with the arguments in hex; the result is in hex too). Returns 0, its result's JSON kept for `luna_realm_take`, or 1
 *  with the exception's. */
export function luna_realm_call(id, what, index, text) {
  const r = realms[id], raw = r.raw;
  try {
    let v;
    switch (what) {
      case "start":
        require(r, "luna");
        r.w.__luna_handle = raw.handle;
        require(r, text);
        break;
      case "evaluate":
        raw.begin_eval();
        try {
          r.ns = require(r, text);
        } finally {
          raw.end_eval();
        }
        break;
      case "load": if (r.ns) v = raw.load(r.ns); break;
      case "unload": if (r.ns) v = raw.unload(r.ns); break;
      case "run_reader": v = raw.run_reader(index, ...r.w.JSON.parse(text)); break;
      case "invoke": v = raw.invoke(index, text); break;
      case "call_script": {
        // The library's call of interpreted function `index`: arguments and result in hex.
        const b = new r.w.Uint8Array(text.length / 2);
        for (let k = 0; k < b.length; k++) b[k] = parseInt(text.substr(2 * k, 2), 16);
        const out = new Uint8Array(raw.call_script(index, b.buffer));
        v = Array.from(out, (x) => x.toString(16).padStart(2, "0")).join("");
        break;
      }
      default: throw new Error(`no realm entry \`${what}\``);
    }
    if (thenable(v)) return pending(r);
    r.out = v === undefined ? "null" : (JSON.stringify(v) ?? "null");
    return 0;
  } catch (e) {
    return fail(r, e);
  }
}

/** Runs a debugging eval or a script module test; keeps its JSON result or exception. */
export function luna_realm_eval(id, entry, test, args) {
  const r = realms[id];
  try {
    const ns = require(r, entry);
    const out = test === undefined
      ? r.raw.script_eval(ns.default, args, true)
      : r.raw.script_test(ns, test, true);
    if (typeof out !== "string") {
      if (out instanceof r.w.Promise) out.catch(() => {});
      return pending(r);
    }
    r.out = out;
    return 0;
  } catch (e) {
    return fail(r, e);
  }
}

/** What the last call left: its result's JSON, or its exception's. */
export function luna_realm_take(id) {
  const r = realms[id], out = r.out;
  r.out = "";
  return out;
}

/** Runs system `system`'s `run` over a chunk call: `rows` entities at `entities`, `count` columns
 *  described as (pointer, length) pairs of u32s at `columns`, the marks at `marks` (0: none);
 *  with `nans`, its float stores write a NaN as the NaN literal. */
export function luna_realm_run(id, system, rows, entities, columns, count, marks, dt, step, nans) {
  const r = realms[id];
  const d = new Uint32Array(r.memory.buffer, columns, 2 * count);
  r.call = { rows, entities, marks, columns: Array.from(d) };
  views(r);
  try {
    const v = r.raw.run_chunk(system, rows, r.entities, r.columns, r.marks, dt, step, nans);
    return thenable(v) ? pending(r) : 0;
  } catch (e) {
    return fail(r, e);
  } finally {
    r.call = r.entities = r.columns = r.marks = null;
  }
}

/** Serves entry `entry` of provided table `table`: the input record is copied in, the output
 *  record copied back to the engine's memory. */
export function luna_realm_serve(id, table, entry, input, inputLen, output, outputLen, exclusive) {
  const r = realms[id], w = r.w;
  const i = new w.ArrayBuffer(inputLen), o = new w.ArrayBuffer(outputLen);
  new w.Uint8Array(i).set(new Uint8Array(r.memory.buffer, input, inputLen));
  try {
    const v = r.raw.serve(table, entry, i, o, exclusive !== 0);
    if (thenable(v)) return pending(r);
    new Uint8Array(r.memory.buffer, output, outputLen).set(new w.Uint8Array(o));
    return 0;
  } catch (e) {
    return fail(r, e);
  }
}

/** Removes the realm. */
export function luna_realm_drop(id) {
  const r = realms[id];
  if (!r) return;
  r.exports = null;
  r.frame.remove();
  realms[id] = null;
}

const thenable = (v) => v !== null && typeof v === "object" && typeof v.then === "function";

function pending(r) {
  r.out = JSON.stringify({ pending: true });
  return 1;
}

function fail(r, e) {
  if (e !== null && (typeof e === "object" || typeof e === "function")) {
    // Diagnostic properties can run script while the bridge is reporting a failure.
    const read = (get, fallback) => {
      try { return get(); } catch { return fallback; }
    };
    const name = read(() => String(e.name ?? "Error"), "Error");
    const message = read(() => String(e.message ?? ""), "could not read the exception's message");
    const lines = read(() => String(e.stack ?? ""), "").split("\n");
    const host = lines.findIndex((l) => l.includes(HERE));
    const status = read(() => e.status, null);
    r.out = JSON.stringify({
      name,
      message,
      stack: (host < 0 ? lines : lines.slice(0, host)).join("\n"),
      status: typeof status === "number" ? status : null,
    });
  } else {
    let text;
    try { text = JSON.stringify(e); } catch { text = undefined; }
    r.out = JSON.stringify({ threw: text ?? String(e) });
  }
  return 1;
}

/** Views on the engine module's memory over the chunk call in progress. */
function views(r) {
  const c = r.call, mem = r.memory.buffer, U8 = r.w.Uint8Array;
  r.seen = mem;
  r.entities = new U8(mem, c.entities, c.rows * 8);
  r.columns = [];
  for (let k = 0; k < c.columns.length; k += 2) r.columns.push(new U8(mem, c.columns[k], c.columns[k + 1]));
  r.marks = c.marks ? new U8(mem, c.marks, c.rows) : null;
}

/** The raw function `index` of the engine's table: numbers pass as they are; text, bytes and
 *  ids are copied into memory the engine allocates, and bytes copied back after the call (the
 *  engine writes some, such as `read_component`'s record). A NaN result means a text, bytes or
 *  events result waits in the engine. */
function shim(r, index, kinds) {
  return function (...args) {
    const ex = r.exports;
    // A callback that returned a promise may resume after the realm's host was dropped.
    if (!ex) throw new r.w.Error("the script realm was closed");
    const a = [0, 0, 0, 0], n = [0, 0, 0, 0];
    for (let k = 0; k < kinds.length; k++) {
      const v = args[k];
      let bytes;
      switch (kinds[k]) {
        case "n": a[k] = typeof v === "number" ? v : NaN; continue;
        case "t": bytes = encoder.encode(String(v)); break;
        case "b": bytes = v ? new Uint8Array(v) : new Uint8Array(0); break;
        default: bytes = new Uint8Array(Uint32Array.from(v || []).buffer);
      }
      n[k] = bytes.length;
      if (!n[k]) continue;
      a[k] = ex.luna_script_alloc(n[k]) >>> 0;
      new Uint8Array(r.memory.buffer, a[k], n[k]).set(bytes);
    }
    let ret = ex.luna_script_raw(r.shared, index, a[0], a[1], a[2], a[3], n[0], n[1], n[2], n[3]);
    for (let k = 0; k < kinds.length; k++) {
      if (kinds[k] === "n" || !n[k]) continue;
      if (kinds[k] === "b") new Uint8Array(args[k]).set(new Uint8Array(r.memory.buffer, a[k], n[k]));
      ex.luna_script_free(a[k], n[k]);
    }
    if (Number.isNaN(ret)) ret = result(r);
    if (r.call && r.memory.buffer !== r.seen) {
      // The call grew the engine's memory, which replaced its buffer: the chunk's views over the
      // old one are empty now.
      views(r);
      r.raw.rebind(r.entities, r.columns, r.marks);
    }
    return ret;
  };
}

/** The text, bytes or events result the engine kept for the raw call that just returned. */
function result(r) {
  const ex = r.exports, w = r.w;
  const part = (k) => new Uint8Array(r.memory.buffer, ex.luna_script_ret_ptr(k) >>> 0, ex.luna_script_ret_len(k));
  const buffer = (k) => {
    const p = part(k), b = new w.ArrayBuffer(p.length);
    new w.Uint8Array(b).set(p);
    return b;
  };
  switch (ex.luna_script_ret_kind()) {
    case 1: return decoder.decode(part(0));
    case 2: return buffer(0);
    case 3: return w.Array.of(ex.luna_script_ret_num(0), ex.luna_script_ret_num(1), buffer(0), buffer(1), buffer(2), buffer(3));
    default: return undefined;
  }
}

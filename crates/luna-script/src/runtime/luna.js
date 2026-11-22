// The `luna` module: what script modules import. It is the only code that calls the raw
// functions, which the host hands it once and removes from the globals before any script runs.

const raw = globalThis.__luna_raw;
delete globalThis.__luna_raw;
// `Function`, kept by the pruning before it removed the global, for generated readers.
const compile = globalThis.__luna_function;
delete globalThis.__luna_function;

/** `sin`, `cos`, `pow` and the other transcendental `Math` functions computed from basic
 *  arithmetic: the same bits on every engine and target, and as luna's Rust modules compute
 *  them. Script modules use these functions for `Math` by default. */
export const math = {};
{
  const platform = globalThis.__luna_platform === true;
  delete globalThis.__luna_platform;
  const names = ["sin", "cos", "tan", "asin", "acos", "atan", "atan2", "exp", "expm1", "log",
    "log1p", "log2", "log10", "pow", "cbrt", "hypot", "sinh", "cosh", "tanh", "asinh", "acosh",
    "atanh"];
  // Compiled on first use: until then each name is a getter that compiles them and puts them
  // in its place.
  const fill = () => {
    const f = compile(raw.math_source())();
    for (const k of names) Object.defineProperty(math, k, { value: f[k], enumerable: true });
    Object.freeze(math);
    return f;
  };
  for (const k of names) {
    Object.defineProperty(math, k, { get() { return fill()[k]; }, enumerable: true, configurable: true });
  }
  Object.preventExtensions(math);
  if (platform) {
    const f = fill();
    for (const k of names) Object.defineProperty(Math, k, { value: f[k], writable: false, configurable: false });
  }
}

/** The game's text in the active language, resolved by the engine's Rust on every target, so a
 *  script gets the plurals and numbers Rust code gets. */
export const i18n = Object.freeze({
  /** Message `key` with `args`: numbers, strings and `{ key }` (another message); the key when
   *  no language has it. */
  text(key, args) {
    if (typeof key !== "string") throw new Status("INVALID", "i18n.text(key, args) takes a string key");
    if (args === undefined) args = {};
    if (args === null || typeof args !== "object" || Array.isArray(args)) {
      throw new Status("INVALID", "a message's arguments are an object");
    }
    const out = {};
    for (const name of Object.keys(args)) {
      const v = args[name];
      const t = typeof v;
      // JSON holds no NaN, Infinity or -0: they go tagged, and the host reads them as numbers.
      // What JSON would drop goes as null, which the host refuses naming the argument.
      out[name] = t === "number" && (!Number.isFinite(v) || Object.is(v, -0))
        ? { "#number": Object.is(v, -0) ? "-0" : String(v) }
        : v === undefined || t === "function" || t === "symbol" || t === "bigint" ? null : v;
    }
    return check(raw.i18n_text(key, JSON.stringify(out)));
  },
  /** The active language. */
  language() {
    return check(raw.i18n_language());
  },
  /** The languages the game lists, English first. */
  languages() {
    return JSON.parse(check(raw.i18n_languages()));
  },
  /** Asks for language `tag`, any BCP 47 form (empty for the player's), from the next frame,
   *  and returns the language it reaches; throws `INVALID` for a tag that is not BCP 47
   *  (`zh_CN`). A write of `luna.i18n`'s settings: in a system it is deferred to the stage's end. */
  setLanguage(tag) {
    if (typeof tag !== "string") throw new Status("INVALID", "i18n.setLanguage(tag) takes a string");
    return check(raw.i18n_set_language(tag));
  },
});

const CODES = raw.statuses;
const NAMES = {};
for (const k in CODES) NAMES[CODES[k]] = k;

/** A status code with a message; thrown from a capability, it is the call's error. */
export class Status extends Error {
  constructor(code, message) {
    const status = typeof code === "number" ? code : CODES[code];
    if (NAMES[status] === undefined || status >= 0) {
      throw new TypeError(`unknown status ${code}; use one of ${Object.keys(CODES).join(", ")}`);
    }
    super(message ?? NAMES[status]);
    this.name = "Status";
    this.status = status;
    this.code = NAMES[status];
  }
}

/** A raw function's result: negative numbers are statuses, thrown with the host's reason. */
function check(r) {
  if (typeof r === "number" && r < 0) throw new Status(r, raw.error() || NAMES[r]);
  return r;
}

let loading = false;
function registering(what) {
  if (!loading) throw new Status("WRONG_PHASE", `${what} is valid only while the module loads`);
}

// ---- field types and layouts ----

function type(kind, size) {
  return Object.freeze({ kind, size, count: 1 });
}
export const u8 = type("u8", 1), i8 = type("i8", 1), bool = type("bool", 1);
export const u16 = type("u16", 2), i16 = type("i16", 2);
export const u32 = type("u32", 4), i32 = type("i32", 4), f32 = type("f32", 4);
export const f64 = type("f64", 8), u64 = type("u64", 8), i64 = type("i64", 8);
export const entity = type("entity", 8);

/** `count` values of `t` in one field. */
export function array(t, count) {
  if (!t || t.count !== 1 || !(count >= 1)) throw new Status("INVALID", "array(type, count >= 1)");
  return Object.freeze({ kind: t.kind, size: t.size, count });
}

/** `t` with a hint saying what its values mean: `{unit: "kg"}`, `{values: {name: n}}`,
 *  `{flags: {name: bit}}`, `{color: "linear" | "srgb"}` or `{symbol: true}`. */
export function hint(t, h) {
  if (!t || typeof t.kind !== "string" || !h || typeof h !== "object") {
    throw new Status("INVALID", "hint(type, { unit | values | flags | color | symbol })");
  }
  return Object.freeze({ ...t, hint: h });
}

/** Lays `fields` out in declaration order with C alignment. */
function layout(name, fields, opts) {
  if (typeof name !== "string") throw new Status("INVALID", "a component, channel or record needs a string name");
  let offset = 0, align = 1;
  const out = [];
  for (const field in fields) {
    const t = fields[field];
    if (!t || typeof t.kind !== "string") {
      throw new Status("INVALID", `${name}: field \`${field}\` needs a type such as f32 or array(f32, 3)`);
    }
    offset = Math.ceil(offset / t.size) * t.size;
    align = Math.max(align, t.size);
    const f = { name: field, offset, kind: t.kind, count: t.count };
    if (t.hint) f.hint = t.hint;
    out.push(f);
    offset += t.size * t.count;
  }
  const desc = { name, size: Math.ceil(offset / align) * align, align, fields: out };
  if (opts && opts.default) desc.default = opts.default;
  if (opts && opts.flags) desc.flags = opts.flags;
  return desc;
}

// ---- views ----

// Typed arrays by element type; `entity` reads two u32s, `bool` one u8.
const SLOT = { u8: 0, bool: 0, i8: 1, u16: 2, i16: 3, u32: 4, entity: 4, i32: 5, f32: 6, f64: 7, u64: 8, i64: 9 };
const ELEM = [1, 1, 2, 2, 4, 4, 4, 8, 8, 8];
const ARRAY = [Uint8Array, Int8Array, Uint16Array, Int16Array, Uint32Array, Int32Array, Float32Array,
  Float64Array, BigUint64Array, BigInt64Array];
const READ = 0, WRITE = 1, MARKED = 2;
const HI = 4294967296;

const setter = (name) => "set" + name[0].toUpperCase() + name.slice(1);

/** A typed array `T` over a column: an `ArrayBuffer`, or the bytes a typed array spans (the
 *  browser backend hands columns as views on the engine module's memory). */
const over = (T, b) =>
  ArrayBuffer.isView(b) ? new T(b.buffer, b.byteOffset, b.byteLength / T.BYTES_PER_ELEMENT) : new T(b);

/** The handler of a float array whose stores write a NaN as the NaN literal. */
const LITERAL = { set(a, k, v) { a[k] = v === v ? v : NaN; return true; } };

/** A view of a layout's rows in `mode`: `field(i)` and `setField(i, v)` per field (`(i, k)` and
 *  `(i, k, v)` for arrays), each one indexed load or store of a typed array over the column.
 *  Returns `[view, bind]`; `bind(buffer, marks, nans)` points it at a column, `bind(null)` makes
 *  every accessor throw. The accessors are closures over the bound arrays: an interpreter
 *  calls them faster than methods reading the arrays from `this`. The typed arrays over the
 *  last buffer are kept, so binding the same buffer again makes no new ones.
 *
 *  A float store writes a NaN as the NaN literal in a `record`'s view and in a column bound
 *  with `nans`. The stores of a chunk's rows, which the transform inlines, take no check: the
 *  host makes those NaNs the literal when the call returns, in a module that is `platform` or
 *  shipped compiled; in any other they keep the bits the engine gave them. */
function makeView(desc, mode, what, record) {
  const view = {};
  const binders = [];
  let marks = null, live = null, rebinds = [], fixed = false;
  // The typed array of element slot `K` the transform's inlined accessors index: null while
  // the view is not bound, and for writing unless the view is a plain write term (a read
  // term's setters deny, a marked term's mark). `rebind(array)` gets the column again when
  // the view is bound to other memory within the call, and null when it is unbound; a column
  // taken without it cannot follow, so binding the view elsewhere within the call throws. Set
  // first, so a field of that name wins.
  view.__luna_column = (K, write, rebind) => {
    if (live === null || (write && mode !== WRITE)) return null;
    if (rebind) rebinds.push(K, rebind);
    else fixed = true;
    return live[K];
  };
  const deny = () => {
    throw new Status("DENIED", `${what} is a read term; write it through chunk.write`);
  };
  for (const f of desc.fields) {
    const K = SLOT[f.kind], e = ELEM[K];
    const s = desc.size / e, o = f.offset / e;
    let a = null;
    binders.push([K, (x) => { a = x; }]);
    let get, set;
    if (f.kind === "entity") {
      get = (i, k) => { const j = i * s + o + 2 * (k | 0); return a[j] + a[j + 1] * HI; };
      set = (i, k, v) => {
        if (v === undefined) { v = k; k = 0; }
        const j = i * s + o + 2 * k;
        // The u32 store keeps the low 32 bits, as `v % HI` would, without a float modulo.
        a[j] = v; a[j + 1] = Math.floor(v / HI);
        if (marks) marks[i] = 1;
      };
    } else if (f.kind === "bool") {
      get = (i, k) => a[i * s + o + (k | 0)] !== 0;
      set = (i, k, v) => {
        if (v === undefined) { v = k; k = 0; }
        a[i * s + o + k] = v ? 1 : 0;
        if (marks) marks[i] = 1;
      };
    } else if (record && K >= 6 && K <= 7) {
      // A record's float stores a NaN as the literal: its sign and payload are whatever the
      // last operation left, which differs between engines and compilers.
      if (f.count === 1) {
        get = (i) => a[i * s + o];
        set = (i, v) => { a[i * s + o] = v === v ? v : NaN; };
      } else {
        get = (i, k) => a[i * s + o + k];
        set = (i, k, v) => { a[i * s + o + k] = v === v ? v : NaN; };
      }
    } else if (f.count === 1) {
      get = (i) => a[i * s + o];
      set = mode === MARKED ? (i, v) => { a[i * s + o] = v; marks[i] = 1; } : (i, v) => { a[i * s + o] = v; };
    } else {
      get = (i, k) => a[i * s + o + k];
      set = mode === MARKED
        ? (i, k, v) => { a[i * s + o + k] = v; marks[i] = 1; }
        : (i, k, v) => { a[i * s + o + k] = v; };
    }
    if (f.kind === "u64" || f.kind === "i64") {
      // 64-bit fields hold BigInts; a number (a JSON default, a record field) is converted.
      const store = set, big = (v) => (typeof v === "bigint" ? v : BigInt(v));
      set = f.count === 1 ? (i, v) => store(i, big(v)) : (i, k, v) => store(i, k, big(v));
    }
    view[f.name] = get;
    view[setter(f.name)] = mode === READ ? deny : set;
  }
  let held = null, arrays = [], literal = false;
  const bind = (buffer, m, nans) => {
    if (fixed && buffer && live !== null && buffer !== held) {
      throw new Error(`a host call moved the columns of \`${what}\` under accessors inlined in a function the transform found could not reach the host`);
    }
    if (!buffer) fixed = false;
    if (buffer && (buffer !== held || literal !== !!nans)) {
      held = buffer;
      literal = !!nans;
      arrays = [];
      for (const [K] of binders) {
        const floats = literal && mode !== READ && K >= 6 && K <= 7;
        arrays[K] ??= floats ? new Proxy(over(ARRAY[K], buffer), LITERAL) : over(ARRAY[K], buffer);
      }
    }
    for (const [K, to] of binders) to(buffer ? arrays[K] : null);
    live = buffer ? arrays : null;
    marks = m || null;
    for (let j = 0; j < rebinds.length; j += 2) rebinds[j + 1](buffer ? arrays[rebinds[j]] : null);
    if (!buffer) rebinds = [];
  };
  return [Object.freeze(view), bind];
}

/** `f(buffer)` for `buffer`, made again only when the buffer changes. */
function cached(f) {
  let held = null, made = null;
  return (buffer) => {
    if (buffer !== held) { held = buffer; made = buffer ? f(buffer) : null; }
    return made;
  };
}

/** A handle for a component or channel record: its descriptor, id, and scratch views for
 *  one-row records. */
function handle(desc, id) {
  const h = { name: desc.name, id, desc, fields: desc.fields.map((f) => ({ ...f, set: setter(f.name) })) };
  // The record `get` reads into: the host copies the row in, no buffer is made per call.
  h.scratch = slot(desc, true);
  // The record sends, spawns and inserts write into, from the defaults on.
  h.encode = encoder(desc, 1);
  // A chunk's sends to it without payload, batched: `rows` records in `encode.buffer`.
  h.sends = { rows: 0, encode: null };
  return Object.freeze(h);
}

/** `encode(values, row)`: row `row` (0 if not given) of `rows` records of layout `desc` set to
 *  the defaults and the fields `values` has; returns the buffer, `encode.buffer`, which every
 *  call reuses: the host copies the records before the call that hands them over returns. */
function encoder(desc, rows) {
  const n = desc.size;
  const buffer = new ArrayBuffer(n * rows), template = new ArrayBuffer(n);
  const [w, bind] = makeView(desc, WRITE, desc.name, true);
  bind(buffer);
  // Generated per layout, as `fresh` is: the defaults copied back word by word (a record has a
  // few words; a typed array's `set` costs more), then the fields `values` has, in declaration
  // order.
  const words = n % 4 === 0 && n <= 256;
  const reset = words
    ? Array.from({ length: n / 4 }, (_, j) => `W[b + ${j}] = T[${j}];`).join(" ")
    : "W.set(T, b);";
  const field = (f, k) => {
    const key = JSON.stringify(f.name);
    const raw = f.hint?.symbol ? ", stored" : "";
    const set = f.count === 1 ? `s${k}(i, v[${key}]${raw});`
      : `{ const a = v[${key}]; ` + Array.from({ length: f.count }, (_, j) => `s${k}(i, ${j}, a[${j}]${raw});`).join(" ") + " }";
    return `if (${key} in v) ${set}`;
  };
  const body = `return (v, r, stored) => { const i = r | 0, b = i * ${words ? n / 4 : n}; ${reset} `
    + `if (v) { ${desc.fields.map(field).join(" ")} } return B; };`;
  const Words = words ? Uint32Array : Uint8Array;
  const names = ["W", "T", "B", ...desc.fields.map((_, k) => "s" + k)];
  const stores = desc.fields.map((f) => {
    const store = w[setter(f.name)];
    if (!f.hint?.symbol) return store;
    return f.count === 1 ? (row, value, stored) => store(row, stored ? value : recordSymbol(value))
      : (row, index, value, stored) => store(row, index, stored ? value : recordSymbol(value));
  });
  const encode = compile(...names, body)(new Words(buffer), new Words(template), buffer, ...stores);
  if (desc.default) new Uint8Array(template).set(new Uint8Array(encode(desc.default, 0, true), 0, n));
  encode.buffer = buffer;
  return encode;
}

/** One record of layout `desc` in a buffer of its own, for API calls: `put(values)` zeroes it
 *  and writes the given fields, `take(into)` reads every field into `into` (array fields into
 *  the arrays already there). */
function slot(desc, symbolNames = false) {
  const buffer = new ArrayBuffer(desc.size), bytes = new Uint8Array(buffer);
  const [w, bindW] = makeView(desc, WRITE, desc.name, true);
  const [r, bindR] = makeView(desc, READ, desc.name);
  bindW(buffer);
  bindR(buffer);
  const fields = desc.fields.map((f) => ({
    name: f.name, count: f.count,
    get: symbolNames && f.hint?.symbol ? readSymbol(r[f.name]) : r[f.name],
    set: w[setter(f.name)],
  }));
  const put = (values) => {
    bytes.fill(0);
    if (!values) return;
    for (const f of fields) {
      const v = values[f.name];
      if (v === undefined) continue;
      if (f.count === 1) f.set(0, v);
      else for (let k = 0; k < f.count; k++) f.set(0, k, v[k]);
    }
  };
  const take = (into) => {
    for (const f of fields) {
      if (f.count === 1) { into[f.name] = f.get(0); continue; }
      const a = (into[f.name] ??= new Array(f.count));
      for (let k = 0; k < f.count; k++) a[k] = f.get(0, k);
    }
    return into;
  };
  // `fresh()` reads every field into a new object through a function generated for the layout:
  // a literal of fixed shape costs a fraction of filling an object key by key.
  const value = (f, k) => f.count === 1 ? `g${k}(0)`
    : "[" + Array.from({ length: f.count }, (_, j) => `g${k}(0, ${j})`).join(", ") + "]";
  const body = "return () => ({ " + fields.map((f, k) => `${JSON.stringify(f.name)}: ${value(f, k)}`).join(", ") + " });";
  const fresh = compile(...fields.map((_, k) => "g" + k), body)(...fields.map((f) => f.get));
  return { buffer, bytes, put, take, fresh };
}

function isHandle(h, what) {
  if (!h || typeof h.id !== "number" || !h.desc) throw new Status("INVALID", `${what} needs a component or channel handle`);
  return h;
}

// ---- registration ----

/** Registers component `name` with `fields` (`{x: f32}`); opts: `default`, `flags`. */
export function component(name, fields, opts) {
  registering("component()");
  const desc = layout(name, fields, opts);
  return handle(desc, check(raw.register_component(JSON.stringify(desc))));
}

/** Registers the event channel whose record is `name` with `fields`; opts: `capacity`, `payloadBytes`. */
export function channel(name, fields, opts) {
  registering("channel()");
  const record = layout(name, fields, opts);
  const json = { record, capacity: (opts && opts.capacity) || 1024, payload_bytes: (opts && opts.payloadBytes) || 0 };
  return handle(record, check(raw.register_channel(JSON.stringify(json))));
}

/** The blob name `name`, registered if new. */
export function blob(name) {
  return Object.freeze({ name, id: check(raw.blob_id(name)) });
}

/** The singleton entity `name`: created during load and in capabilities, found in a chunk. */
export function singleton(name) {
  return check(raw.singleton(name));
}

/** The symbol id of `name`, interned if new. */
export function symbol(name) {
  return check(raw.symbol_intern(name));
}

export function symbolName(id) {
  return check(raw.symbol_name(id));
}

function recordSymbol(name) {
  if (typeof name !== "string") throw new Status("INVALID", "a symbol field takes a string");
  return check(raw.record_symbol(name));
}

const readSymbol = (get) => (row, index) => {
  const text = raw.symbol_name(get(row, index));
  return text === CODES.NOT_FOUND ? "" : check(text);
};

/** The UTF-8 bytes of `text`, for a blob (the engine has no `TextEncoder`). */
export function utf8(text) {
  const out = [];
  for (const ch of String(text)) {
    const c = ch.codePointAt(0);
    if (c < 0x80) out.push(c);
    else if (c < 0x800) out.push(0xc0 | (c >> 6), 0x80 | (c & 63));
    else if (c < 0x10000) out.push(0xe0 | (c >> 12), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
    else out.push(0xf0 | (c >> 18), 0x80 | ((c >> 12) & 63), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
  }
  return Uint8Array.from(out);
}

/** The text of UTF-8 `bytes`, from a blob (the engine has no `TextDecoder`). */
export function fromUtf8(bytes) {
  let text = "";
  for (let i = 0; i < bytes.length; ) {
    const b = bytes[i++];
    const more = b < 0x80 ? 0 : b < 0xe0 ? 1 : b < 0xf0 ? 2 : 3;
    let c = more === 0 ? b : b & (0x3f >> more);
    for (let k = 0; k < more; k++) c = (c << 6) | (bytes[i++] & 63);
    text += String.fromCodePoint(c);
  }
  return text;
}

const systems = [];
const capabilities = [];

const names = (list, what) => (list || []).map((h) => isHandle(h, what).name);

/** Registers a system: `name`, `stage`, `query: {read, write, writeMarked, with, without, changed}`,
 *  `reads`, `writes`, `sends`, `labels`, `before`, `after`, `parallel` and `run(chunk)`. */
export function system(d) {
  registering("system()");
  if (typeof d.run !== "function") throw new Status("INVALID", `system \`${d.name}\` needs a run(chunk) function`);
  const q = d.query || {};
  const terms = [];
  const views = new Map();
  const term = (list, access, mode) => {
    for (const h of list || []) {
      isHandle(h, "a query term");
      const [view, bind] = makeView(h.desc, mode, h.name);
      views.set(h, { view, bind, mode, column: terms.length });
      terms.push({ access, component: h.name });
    }
  };
  term(q.read, "read", READ);
  term(q.write, "write", WRITE);
  term(q.writeMarked, "write_marked", MARKED);
  const json = {
    name: d.name, stage: d.stage, labels: d.labels, before: d.before, after: d.after, terms,
    with: names(q.with, "with"), without: names(q.without, "without"), changed: names(q.changed, "changed"),
    reads: names(d.reads, "reads"), writes: names(d.writes, "writes"),
    blob_reads: (d.blobReads || []).map((b) => b.name), blob_writes: (d.blobWrites || []).map((b) => b.name),
    sends: names(d.sends, "sends"), reads_events: names(d.readsEvents, "readsEvents"),
    parallel: !!d.parallel, reads_all: d.readsAll === true,
  };
  if (!json.reads_all) tagged(json, d.run);
  const index = systems.length;
  check(raw.register_system(JSON.stringify(json), index));
  const sends = new Set((d.sends || []).map((h) => h.id));
  // `sending`: the channel the last send went to, checked against `sends` already.
  const sys = { name: d.name, run: d.run, views, sends, sending: null, chunk: null };
  sys.chunk = makeChunk(sys);
  systems.push(sys);
}

function argsSchema(args) {
  if (!args) return { type: "object", properties: {} };
  if (args.type === "object") return args;
  const properties = {};
  for (const k in args) {
    const t = args[k];
    properties[k] = t === "entity" ? { type: "integer", description: "entity" } : { type: t };
  }
  return { type: "object", properties, required: Object.keys(args) };
}

/** Registers capability `desc` (`id`, `summary`, `effects`, `args`, `examples`, ...) with `handler(cx, args)`. */
export function capability(desc, handler) {
  registering("capability()");
  if (typeof handler !== "function") throw new Status("INVALID", `capability \`${desc.id}\` needs a handler`);
  const json = { ...desc, input_schema: desc.input_schema || argsSchema(desc.args) };
  delete json.args;
  tagged(json, handler);
  check(raw.register_capability(JSON.stringify(json), capabilities.length));
  capabilities.push(handler);
}

// ---- API tables ----

const used = new Map();
const provided = [];
/** The handle of each wrapper `api.use` made, which a compiled callback captures. */
const wrapperHandles = new WeakMap();

function tableName(table, what) {
  const name = typeof table === "string" ? table : table && table.name;
  if (typeof name !== "string") throw new Status("INVALID", `${what} takes an API table of a contract module or its name`);
  return name;
}

/** A wrapper over table `name`, which the host hands out: one function per entry taking the
 *  input record and returning the output record, which the next call of that entry overwrites. */
function wrap(name) {
  const { handle: h, description } = JSON.parse(check(raw.use_api(name)));
  const wrapper = {};
  description.functions.forEach((f, entry) => {
    const input = slot(f.input), output = slot(f.output), out = {};
    wrapper[f.name] = (values) => {
      input.put(values);
      check(raw.api_call(h, entry, input.buffer, output.buffer));
      return output.take(out);
    };
  });
  Object.freeze(wrapper);
  wrapperHandles.set(wrapper, h);
  return wrapper;
}

/** The record `name` with `fields` (`{x: f32}`), laid out as `component()` lays out its fields:
 *  an API entry's input or output. */
export function record(name, fields) {
  const desc = layout(name, fields);
  const out = desc.fields.map(({ name, offset, kind, count }) => ({ name, offset, kind, count }));
  return sealed({ ...desc, fields: out });
}

/** A frozen copy of `v`, all the way down: a declaration nobody can change after it is made. */
const sealed = (v) => Object.freeze(Array.isArray(v) ? v.map(sealed)
  : v && typeof v === "object" ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, sealed(x)])) : v);

const ENTRY = ["since", "thread", "status", "deprecated"];

/** API tables: `api(name, { minor }, entries)` declares one, `use` takes the tables the
 *  manifest's `uses.apis` lists, `provide` serves those its `provides.apis` lists. */
export const api = Object.freeze(Object.assign(
  /** Declares table `name` at `minor` with `entries` in order (ids 0, 1, …), each `{ since,
   *  thread, status?, deprecated?, input, output }` over `record()`s: its description. */
  function api(name, opts, entries) {
    if (typeof name !== "string" || !opts || !entries) throw new Status("INVALID", "api(name, { minor }, entries)");
    const functions = Object.keys(entries).map((entry) => {
      const e = entries[entry], f = { name: entry };
      for (const k of ENTRY) if (e[k] !== undefined) f[k] = e[k];
      for (const k of ["input", "output"]) {
        if (!e[k] || !Array.isArray(e[k].fields)) throw new Status("INVALID", `${name}: \`${entry}\` needs an ${k} record()`);
        f[k] = e[k];
      }
      return f;
    });
    const minor = opts.minor ?? 0;
    return sealed({ name, minor, description: { api: { name, minor }, functions } });
  },
  {
    /** A wrapper over `table` (a contract module's constant, or the table's name): one function
     *  per entry taking the input record and returning the output record, which the next call of
     *  the same entry overwrites. A negative status throws `Status`. Valid only while the module
     *  loads; the wrapper works in its chunks, capabilities and API entries. */
    use(table) {
      registering("api.use()");
      const name = tableName(table, "api.use()");
      if (!used.has(name)) used.set(name, wrap(name));
      return used.get(name);
    },
    /** Provides `table`, declared with `api()` and listed in the manifest's `provides.apis`, with
     *  one function per entry in `impl`: `entry(cx, input)` returns the output record or fills
     *  `cx.out`. A thrown `Status` is the caller's status. Valid only while the module loads. */
    provide(table, impl) {
      registering("api.provide()");
      if (!table || !table.description) throw new Status("INVALID", "api.provide() takes a table declared with api()");
      const name = table.name;
      if (!impl || typeof impl !== "object") throw new Status("INVALID", `api.provide(\`${name}\`) needs an object of entry functions`);
      const index = provided.length;
      // The entries the module's library compiled, with what they capture.
      const linked = {};
      for (const k of Object.keys(impl)) {
        const tag = typeof impl[k] === "function" ? tags.get(impl[k]) : undefined;
        if (tag) linked[k] = { compiled: tag.key, captures: captureValues(tag.caps) };
      }
      const description = JSON.parse(check(raw.provide_api(JSON.stringify(table.description), index, JSON.stringify(linked))));
      provided.push(description.functions.map((f) => {
        const fn = impl[f.name];
        if (typeof fn !== "function") throw new Status("INVALID", `api.provide(\`${name}\`) has no function for entry \`${f.name}\``);
        return { fn, input: slot(f.input), output: slot(f.output) };
      }));
    },
  },
));

function usedTable(table) {
  const name = tableName(table, "cx.api()");
  const w = used.get(name);
  if (!w) throw new Status("NOT_FOUND", `\`${name}\` is not used; call api.use() on it in load`);
  return w;
}

function invoke(id, args) {
  const { value, refused } = JSON.parse(check(raw.invoke_capability(id, JSON.stringify(args ?? {}))));
  if (refused) {
    const error = new Status(refused.status, refused.message);
    error.invocationRefused = true;
    throw error;
  }
  return value;
}

function queueInvoke(id, args) {
  if (typeof id !== "string") throw new Status("INVALID", "cx.invoke() needs a capability id");
  flushSends();
  return BigInt(check(raw.queue_invoke(JSON.stringify({ id, args: args ?? {} }))));
}

// ---- chunks, commands and calls ----

const registryReads = {
  get,
  events,
  restoreRevision() { return BigInt(check(raw.restore_revision())); },
  hasTag(e, tag) { return !!check(raw.has_tag(e, tagName(tag))); },
  children(e) { return Array.from(new Float64Array(check(raw.children(e)))); },
  parent(e) { return check(raw.parent(e)) || undefined; },
};

function tagName(tag) {
  if (typeof tag !== "string") throw new Status("INVALID", "a tag name is a string");
  return tag;
}

const registry = Object.freeze({
  ...registryReads,
  send,
  /** Spawns an entity with `[[handle, values], ...]`; returns its id. */
  spawn(parts) {
    flushSends();
    parts = parts || [];
    const ids = [];
    let size = 0;
    for (const [h] of parts) {
      ids.push(isHandle(h, "spawn").id);
      size += h.desc.size;
    }
    const all = new Uint8Array(size);
    let at = 0;
    for (const [h, values] of parts) {
      all.set(new Uint8Array(h.encode(values)), at);
      at += h.desc.size;
    }
    return check(raw.spawn(ids, all.buffer));
  },
  set(e, h, values) {
    flushSends();
    isHandle(h, "set");
    const fields = [];
    if (values) {
      for (let i = 0; i < h.fields.length; i++) {
        if (h.fields[i].name in values) fields.push(i);
      }
    }
    check(raw.set(e, h.id, fields, h.encode(values)));
  },
  insert(e, h, values) { flushSends(); check(raw.insert(e, isHandle(h, "insert").id, h.encode(values))); },
  remove(e, h) { flushSends(); check(raw.remove(e, isHandle(h, "remove").id)); },
  despawn(e) { flushSends(); check(raw.despawn(e)); },
  attach(child, parent, before) { flushSends(); check(raw.attach(child, parent, before || 0)); },
  detach(e) { flushSends(); check(raw.detach(e)); },
  addTag(e, tag) { flushSends(); check(raw.add_tag(e, tagName(tag))); },
  removeTag(e, tag) { flushSends(); check(raw.remove_tag(e, tagName(tag))); },
  setBlob(e, b, bytes) { flushSends(); check(raw.set_blob(e, b.id, toBuffer(bytes))); },
});

// No bytes: one buffer for every call that passes none.
const EMPTY = new ArrayBuffer(0);

function toBuffer(bytes) {
  if (bytes === undefined) return EMPTY;
  if (bytes instanceof ArrayBuffer) return bytes;
  if (ArrayBuffer.isView(bytes)) return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  throw new Status("INVALID", "bytes must be an ArrayBuffer or a typed array");
}

function send(ch, record, payload) {
  isHandle(ch, "send");
  check(raw.events_send(ch.id, ch.encode(record), payload === undefined ? EMPTY : toBuffer(payload)));
}

// A chunk's sends without payload are batched per channel and handed to the host in one call
// per channel: when the call of `run` returns, when a channel's batch is full, and before any
// other command or a send with payload, so the commands keep their order.
const BATCH = 256;
/** The channels with batched sends. */
const pending = [];

function flushSends() {
  if (pending.length === 0) return;
  let failed = 0;
  for (const ch of pending) {
    const s = ch.sends, rows = s.rows;
    s.rows = 0;
    const r = rows ? raw.send_events(ch.id, s.encode.buffer, rows) : 0;
    if (r < 0 && failed === 0) failed = r;
  }
  pending.length = 0;
  check(failed);
}

/** Drops the batched sends of a call that failed. */
function dropSends() {
  for (const ch of pending) ch.sends.rows = 0;
  pending.length = 0;
}

/** A chunk's `send`: checked against the system's `sends`, then batched. */
function chunkSend(sys, ch, record, payload) {
  if (ch !== sys.sending) {
    isHandle(ch, "send");
    if (!sys.sends.has(ch.id)) {
      const why = `system \`${sys.name}\` does not declare sending to \`${ch.name}\` in its sends`;
      raw.violation(why);
      throw new Status("DENIED", why);
    }
    sys.sending = ch;
  }
  if (payload !== undefined) {
    flushSends();
    return send(ch, record, payload);
  }
  const s = ch.sends;
  if (s.rows === 0) {
    s.encode ??= encoder(ch.desc, BATCH);
    pending.push(ch);
  }
  s.encode(record, s.rows);
  if (++s.rows === BATCH) flushSends();
}

/** Component `h` of entity `e` as an object of its fields, or undefined if it has none. */
function get(e, h) {
  const s = isHandle(h, "get").scratch;
  const r = raw.read_component(e, h.id, s.buffer);
  if (r === CODES.NOT_FOUND) return undefined;
  check(r);
  return s.fresh();
}

/** The events of channel `ch` from cursor `since` on: `len`, `next` (the cursor to read from
 *  next), per event `seq(i)`, `step(i)`, `resimulating(i)`, `payload(i)` and the record's field
 *  accessors. */
function events(ch, since) {
  if (typeof ch === "string") ch = reflectedHandle(ch, true);
  isHandle(ch, "events");
  const restore = since === "restore";
  const r = raw.read_events(ch.id, restore ? 0 : since ?? 0, restore ? 1 : 0);
  check(r);
  const [next, size, headers, records, payloads, offsets] = r;
  const head = new Float64Array(headers), at = new Uint32Array(offsets);
  const [view, bind] = makeView(ch.desc, READ, ch.name);
  bind(records);
  const fields = { ...view };
  for (const f of ch.fields) {
    if (f.hint?.symbol) fields[f.name] = readSymbol(view[f.name]);
  }
  return Object.freeze({
    ...fields,
    len: size ? records.byteLength / size : at.length - 1,
    next,
    seq: (i) => head[3 * i],
    step: (i) => head[3 * i + 1],
    resimulating: (i) => head[3 * i + 2] !== 0,
    payload: (i) => new Uint8Array(payloads, at[i], at[i + 1] - at[i]),
  });
}

/** Entity `e`'s blob `b` as bytes, or undefined if it has none. */
function blobOf(e, b) {
  if (typeof b === "string") {
    const id = raw.find_blob(b);
    if (id === CODES.NOT_FOUND) return undefined;
    b = { id: check(id) };
  }
  if (!b || typeof b.id !== "number") throw new Status("INVALID", "blob needs a blob handle");
  const r = raw.read_blob(e, b.id);
  if (r === CODES.NOT_FOUND) return undefined;
  return new Uint8Array(check(r));
}

function chunkTerm(sys, h, write) {
  const t = sys.views.get(h);
  if (!t || (write && t.mode === READ)) {
    const what = write ? "write" : "read";
    const why = `system \`${sys.name}\` does not ${what} \`${h && h.name}\` in its query`;
    raw.violation(why);
    throw new Status("DENIED", why);
  }
  return t.view;
}

function makeChunk(sys) {
  let ents = null;
  const entities = cached((b) => over(Uint32Array, b));
  return {
    ...registry,
    len: 0, dt: 0, step: 0,
    entity(i) { return ents[2 * i] + ents[2 * i + 1] * HI; },
    read(h) { return chunkTerm(sys, h, false); },
    write(h) { return chunkTerm(sys, h, true); },
    blob: blobOf,
    send(ch, record, payload) { chunkSend(sys, ch, record, payload); },
    invoke: queueInvoke,
    _bind(buffer) { ents = buffer ? entities(buffer) : null; },
  };
}

const marksOf = cached((b) => over(Uint8Array, b));

// ---- module libraries ----

/** The callbacks the module's library compiled: their keys and capture thunks. */
const tags = new WeakMap();
/** The interpreted functions the library calls, by id: their signatures and functions. */
const scripts = new Map();
/** The compiled helpers whose captures the host has. */
const captured = new Set();
/** Whether every file of the module has run its top level: the host then calls `load`. */
let evaluated = false;
/** The enums the module's library was compiled against: each one's number, how to read its
 *  variable, and its members' compiled values, `[name, value]` each. */
const enums = [];

/** Keeps enum `id` of the library for the check when the module's top level has run. */
function enumOf(id, get, members) {
  enums.push({ id, get, members });
}

/** Why an enum's object is not the constants compiled code holds for it; null when it is:
 *  every member is a data property of the object's own, of exactly the compiled value. */
function enumDiffers({ get, members }) {
  let object;
  try { object = get(); } catch (e) { return `its variable cannot be read: ${e}`; }
  if (object === null || typeof object !== "object") return `its variable holds ${object === null ? "null" : typeof object}`;
  for (const [name, value] of members) {
    const own = Object.getOwnPropertyDescriptor(object, name);
    if (!own) return `it has no member \`${name}\` of its own`;
    if (!("value" in own)) return `its member \`${name}\` is an accessor`;
    if (!Object.is(own.value, value)) return `its member \`${name}\` is ${String(own.value)}, compiled as ${value}`;
  }
  return null;
}
// The arguments and result of a checked entry, by the boundary encoding (little-endian): the
// transform writes them in place.
const ARGS = new ArrayBuffer(4096), OUT = new ArrayBuffer(4096);
const argsView = new DataView(ARGS), outView = new DataView(OUT);
const argsF64 = new Float64Array(ARGS), outF64 = new Float64Array(OUT);

const BITS = new DataView(new ArrayBuffer(8));

/** The values a capture thunk lists for JSON: handles by their ids, numbers by their IEEE 754
 *  bits in 16 hex digits, which JSON keeps for every number (-0, the infinities, NaN too). */
function captureValues(caps) {
  return (caps ? caps() : []).map((v) => {
    if (v !== null && typeof v === "object" && typeof v.id === "number") return v.id;
    if (wrapperHandles.has(v)) return wrapperHandles.get(v);
    if (typeof v !== "number") return v;
    BITS.setFloat64(0, v);
    const word = (at) => BITS.getUint32(at).toString(16).padStart(8, "0");
    return word(0) + word(4);
  });
}

/** Tags `fn`, the callback the library compiled as `key`, whose compiled body reads what `caps`
 *  returns. */
function compiled(key, fn, caps) {
  tags.set(fn, { key, caps });
  return fn;
}

/** Tags the methods of `obj` the library compiled, `[name, key, caps]` each, as `compiled`
 *  tags a function; returns `obj`. */
function methods(list, obj) {
  for (const [name, key, caps] of list) compiled(key, obj[name], caps);
  return obj;
}

/** Names the compiled body of `fn` in a registration's JSON, with the values it captures. */
function tagged(json, fn) {
  const tag = typeof fn === "function" ? tags.get(fn) : undefined;
  if (tag) {
    json.compiled = tag.key;
    json.captures = captureValues(tag.caps);
  }
}

/** Writes `v` as type `code` at `at`; the next offset, or -1 if `v` is not of the type. */
function put(view, at, code, v) {
  switch (code) {
    case "n": case "e":
      if (typeof v !== "number") return -1;
      view.setFloat64(at, v, true);
      return at + 8;
    case "b":
      if (typeof v !== "boolean") return -1;
      view.setUint8(at, v ? 1 : 0);
      return at + 1;
    default: return -1;
  }
}

const SIZE = { n: 8, e: 8, b: 1, c: 4, v: 0 };

/** The value of type `code` at `at`. */
function take(view, at, code) {
  switch (code) {
    case "n": case "e": return view.getFloat64(at, true);
    case "b": return view.getUint8(at) !== 0;
    case "c": return cx;
    case "v": return undefined;
    default: throw new Status("INVALID", `the library passes a value of type ${code}`);
  }
}

/** The error a compiled call failed with: a status, or a throw with its TypeScript position. */
function failure(code, text) {
  if (code !== CODES.PANIC) return new Status(code, text || NAMES[code]);
  const nl = text.indexOf("\n"), head = nl < 0 ? text : text.slice(0, nl);
  const m = /^(Error|RangeError|TypeError): /.exec(head);
  const Kind = m ? { Error, RangeError, TypeError }[m[1]] : Error;
  const e = new Kind(m ? head.slice(m[0].length) : head);
  e.stack = nl < 0 ? "" : text.slice(nl + 1) + "\n";
  return e;
}

/** A checked entry's call of compiled function `id` with the first `len` bytes of the argument
 *  buffer, reading what `caps` returns (at its first entry, or at every entry when `fresh`):
 *  its result's length in the result buffer, or -1 when the interpreted body runs: it is not
 *  linked, the module's top level has not finished, or its captures cannot be read or are not
 *  what it was compiled for. A failure throws as the interpreted body would. */
function enter(id, len, caps, fresh) {
  // While a file's top level still runs, what a compiled body reads may not be there yet.
  if (!evaluated) return -1;
  if (caps && (fresh || !captured.has(id))) {
    // A capture still in its temporal dead zone throws; the host takes what was thrown as a
    // capture that is not what the body was compiled for.
    let values;
    try { values = captureValues(caps); } catch (e) { values = String(e); }
    const r = raw.capture(id, JSON.stringify(values));
    if (r === undefined) return -1;
    check(r);
    captured.add(id);
  }
  const r = raw.call_compiled(id, len, ARGS, OUT);
  if (r === undefined) return -1;
  if (r < 0) throw failure(r, raw.error());
  return r;
}

if (raw.call_scalar) {
  const apply = Reflect.apply;
  enter.scalar = function (...args) {
    if (!evaluated) return null;
    const r = apply(raw.call_scalar, raw, args);
    if (r !== null && typeof r === "object") throw failure(r[0], r[1]);
    return r;
  };
}

/** The module's cells: the captured numbers its compiled callbacks write, which the host
 *  keeps for this load. A file its library links reads and writes cell `k` as `cells[k]`. */
const cells = new Proxy({}, {
  get(_, k) { return raw.cell_get(+k); },
  set(_, k, v) {
    if (typeof v !== "number") throw new TypeError("a module cell holds a number");
    raw.cell_set(+k, v);
    return true;
  },
});

/** Calls function `id` of the module's Rust part with the first `len` bytes of the argument
 *  buffer: its result's length in the result buffer. A status it returns throws. */
function rust(id, len) {
  const r = raw.call_compiled(id, len, ARGS, OUT);
  if (r === undefined) throw new Status("NOT_FOUND", `the module's Rust part has no function ${id}`);
  if (r < 0) throw failure(r, raw.error());
  return r;
}

const TYPES = { n: "a number", e: "an entity", b: "a boolean", v: "nothing" };

/** `v`, which function `name` returns, when it is of type `code`: the module's Rust part calls
 *  the function as its annotations say. An entity is the bits of one: an integer from 0 to
 *  2^64. */
function returns(v, code, name) {
  const ok = code === "b" ? typeof v === "boolean"
    : code === "v" ? v === undefined
    : code === "e" ? Number.isInteger(v) && v >= 0 && v < 18446744073709551616
    : typeof v === "number";
  if (!ok) throw new TypeError(`\`${name}\` returns ${TYPES[code]} to the module's Rust part, and returned ${shown(v)}`);
  return v;
}

/** The handle of a component of the module's Rust part, registered if the Rust part did not. */
function registered(desc) {
  return handle(desc, check(raw.register_component(JSON.stringify(desc))));
}

/** Registers `fn`, which the library calls as `id` through the trampoline. */
function script(id, sig, fn) {
  scripts.set(id, { sig, fn });
}

// The trampoline: the library calls interpreted function `id` with `args` encoded by its
// parameters; its result comes back encoded.
raw.call_script = function (id, args) {
  const s = scripts.get(id);
  if (!s) throw new Status("NOT_FOUND", `the library calls interpreted function ${id}, which the module does not have`);
  const view = new DataView(args), a = [];
  let at = 0;
  for (let k = 0; s.sig[k] !== ":"; k++) {
    a.push(take(view, at, s.sig[k]));
    at += SIZE[s.sig[k]];
  }
  const r = s.fn(...a);
  const code = s.sig[s.sig.length - 1];
  if (code === "v") return EMPTY;
  const out = new DataView(new ArrayBuffer(8));
  const n = put(out, 0, code, r);
  if (n < 0) throw new TypeError(`interpreted function ${id} returned a value not of type ${code}`);
  return out.buffer.slice(0, n);
};

// Entry points the host calls. `handle` makes the handles of contract modules.
raw.handle = handle;
raw.load = function (ns) {
  evaluated = true;
  // Before any compiled reader runs: what the module's top level made of each enum.
  if (enums.length) raw.enums(JSON.stringify(enums.map((e) => [e.id, enumDiffers(e)])));
  loading = true;
  try {
    return typeof ns.load === "function" ? ns.load() : undefined;
  } finally {
    loading = false;
  }
};
raw.begin_eval = function () { loading = true; };
raw.end_eval = function () { loading = false; };

raw.unload = function (ns) {
  if (typeof ns.unload === "function") {
    return ns.unload(Object.freeze({ invoke(id, args) { queueInvoke(id, args); } }));
  }
};

// The system whose chunk call is in progress, and whether its float stores write a NaN as the
// NaN literal.
let running = null, literal = false;
function bindChunk(sys, entities, columns, marks) {
  sys.chunk._bind(entities);
  const m = marks ? marksOf(marks) : null;
  for (const t of sys.views.values()) t.bind(columns[t.column], t.mode === MARKED ? m : null, literal);
}

// `nans`: a column the call writes holds a NaN that is not the literal, which the host keeps
// as it is, so the call's float stores write the literal themselves.
raw.run_chunk = function (index, len, entities, columns, marks, dt, step, nans) {
  const sys = systems[index];
  const chunk = sys.chunk;
  chunk.len = len; chunk.dt = dt; chunk.step = step;
  literal = !!nans;
  bindChunk(sys, entities, columns, marks);
  running = sys;
  let done = false;
  try {
    const r = sys.run(chunk);
    done = true;
    // An async `run` sends until its promise settles, within the call.
    if (r && typeof r.then === "function") {
      return r.then((v) => { flushSends(); return v; }, (e) => { dropSends(); throw e; });
    }
    flushSends();
    return r;
  } finally {
    if (!done) dropSends();
    running = null;
    chunk._bind(null);
    for (const t of sys.views.values()) t.bind(null);
  }
};
// Binds the chunk call in progress to its columns again: the browser backend's columns are
// views on the engine module's memory, whose buffer a host call that grows it replaces.
raw.rebind = function (entities, columns, marks) {
  if (running) bindChunk(running, entities, columns, marks);
};

const cx = Object.freeze({
  ...registry, api: usedTable, invoke,
  get invocationOrigin() { return raw.invocation_origin() ?? null; },
  invocationResultFits(result) {
    return !!check(raw.invocation_result_fits(JSON.stringify(result, bigints) ?? "null"));
  },
});
// What the files a module library links import through `luna:contract`.
handle.glue = Object.freeze({
  compiled, methods, enter, script, enumOf, cx, f64: argsF64, view: argsView, out: outF64, outView,
  cells, returns, rust, registered,
});
raw.invoke = function (index, args) {
  return capabilities[index](cx, JSON.parse(args));
};

raw.serve = function (index, entry, input, output, exclusive) {
  const e = provided[index][entry];
  e.input.bytes.set(new Uint8Array(input));
  const out = {};
  const cx = exclusive ? { ...registry, api: usedTable, out } : { ...registry, out };
  const done = (ret) => {
    e.output.put(ret !== null && typeof ret === "object" ? ret : out);
    new Uint8Array(output).set(e.output.bytes);
  };
  const ret = e.fn(Object.freeze(cx), e.input.take({}));
  if (ret && typeof ret.then === "function") return ret.then(done);
  done(ret);
};

// JSON with BigInts as strings.
const bigints = (_, v) => (typeof v === "bigint" ? String(v) : v);
const line = (a) => a.map((x) => (typeof x === "string" ? x : JSON.stringify(x, bigints))).join(" ");

const console = {};
for (const [level, name] of [[0, "error"], [1, "warn"], [2, "log"], [2, "info"], [3, "debug"]]) {
  console[name] = (...a) => raw.log(level, line(a));
}
globalThis.console = Object.freeze(console);

// ---- script.eval ----

/** Registry reads for eval and systems that declare `readsAll`. */
const registryReader = Object.freeze({
  ...registryReads,
  /** The entities that have every component of `handles`. */
  query(...handles) {
    const r = raw.query(handles.map((h) => isHandle(h, "query").id));
    return Array.from(new Float64Array(check(r)));
  },
  blob: blobOf,
  singleton,
  components(e) { return JSON.parse(check(raw.components(e))); },
  handle(name) { return reflectedHandle(name, false); },
  symbolName,
});

function reflectedHandle(name, channel) {
  const [id, desc] = JSON.parse(check(raw.describe_handle(name, channel ? 1 : 0)));
  return handle(desc, id);
}

raw.run_reader = function (index, dt, step) {
  const value = systems[index].run(Object.freeze({ registry: registryReader, dt, step, invoke: queueInvoke }));
  // The host accepts settled promises and discards the callback's return value.
  if (value && typeof value.then === "function") return value.then(() => undefined);
};

/** The Registry as `script.eval` code sees it: reads, and writes applied at once. */
const evalRegistry = Object.freeze({
  ...registry,
  ...registryReader,
  symbol,
});

const MAX_LOGS = 1000;

/** Gives the browser any pending result to report; native calls can await it. */
function scriptResult(value, finish, sync) {
  if (sync) return value && typeof value.then === "function" ? value : finish(value);
  return (async () => finish(await value))();
}

/** Runs `fn`, the eval's code, with `luna` and `args`; returns the JSON of `{ value, logs }`. */
raw.script_eval = function (fn, args, sync) {
  const logs = [];
  const log = (prefix) => (...a) => { if (logs.length < MAX_LOGS) logs.push(prefix + line(a)); };
  globalThis.console = Object.freeze({
    log: log(""), info: log(""), debug: log(""), warn: log("warn: "), error: log("error: "),
  });
  const value = fn(Object.freeze({ registry: evalRegistry, api: anyApi(), invoke, Status }), JSON.parse(args));
  const finish = (value) => JSON.stringify({ value: value === undefined ? null : value, logs }, bigints);
  return scriptResult(value, finish, sync);
};

/** `luna.api` of eval code and tests: a wrapper over any table, exclusive entries too. */
function anyApi() {
  const tables = new Map();
  return (table) => {
    const name = tableName(table, "luna.api()");
    if (!tables.has(name)) tables.set(name, wrap(name));
    return tables.get(name);
  };
}

// ---- script module tests ----

const shown = (v) => JSON.stringify(v, bigints) ?? String(v);

/** Runs export `name` of test file `tests` with `t`; for "", lists its `test_*` exports.
 *  Returns JSON. */
raw.script_test = function (tests, name, sync) {
  if (name === "") {
    const names = Object.keys(tests).filter((k) => k.startsWith("test_") && typeof tests[k] === "function");
    return JSON.stringify(names);
  }
  const t = Object.freeze({
    registry: evalRegistry,
    api: anyApi(),
    invoke,
    /** Runs `n` frames of the App. */
    update(n = 1) { check(raw.step(0, n)); },
    /** Runs `n` fixed steps of the App. */
    fixed(n = 1) { check(raw.step(1, n)); },
    assert(ok, message) {
      if (!ok) throw new Error(message ?? "assertion failed");
    },
    /** `actual` is `expected`: the same value, or the same JSON. */
    equal(actual, expected, message) {
      if (Object.is(actual, expected) || shown(actual) === shown(expected)) return;
      throw new Error(`${message ? message + ": " : ""}${shown(actual)}, expected ${shown(expected)}`);
    },
  });
  return scriptResult(tests[name](t), () => "null", sync);
};

// The `luna` module: what script modules import. It is the only code that calls the raw
// functions, which the host hands it once and removes from the globals before any script runs.

const raw = globalThis.__luna_raw;
delete globalThis.__luna_raw;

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

/** Lays `fields` out in declaration order with C alignment. */
function layout(name, fields, opts) {
  if (typeof name !== "string") throw new Status("INVALID", "a component or channel needs a string name");
  let offset = 0, align = 1;
  const out = [];
  for (const field in fields) {
    const t = fields[field];
    if (!t || typeof t.kind !== "string") {
      throw new Status("INVALID", `${name}: field \`${field}\` needs a type such as f32 or array(f32, 3)`);
    }
    offset = Math.ceil(offset / t.size) * t.size;
    align = Math.max(align, t.size);
    out.push({ name: field, offset, kind: t.kind, count: t.count });
    offset += t.size * t.count;
  }
  const desc = { name, size: Math.ceil(offset / align) * align, align, fields: out };
  if (opts && opts.default) desc.default = opts.default;
  if (opts && opts.flags) desc.flags = opts.flags;
  return desc;
}

// ---- views ----

// Each view keeps one typed array per element type at these slots, and the row marks at MARKS.
const SLOT = { u8: 0, bool: 0, i8: 1, u16: 2, i16: 3, u32: 4, entity: 4, i32: 5, f32: 6, f64: 7, u64: 8, i64: 9 };
const ELEM = [1, 1, 2, 2, 4, 4, 4, 8, 8, 8];
const ARRAY = [Uint8Array, Int8Array, Uint16Array, Int16Array, Uint32Array, Int32Array, Float32Array,
  Float64Array, BigUint64Array, BigInt64Array];
const MARKS = 10;
const READ = 0, WRITE = 1, MARKED = 2;
const HI = 4294967296;

function denied(what) {
  return function () {
    throw new Status("DENIED", `${what} is a read term; write it through chunk.write`);
  };
}

/** The accessors of one field: `[get, set]`, indexed by row (and element for arrays). */
function accessors(f, size, mode, name) {
  const K = SLOT[f.kind], e = ELEM[K];
  const s = size / e, o = f.offset / e;
  let get, set;
  if (f.kind === "entity") {
    get = function (i, k) { const j = i * s + o + 2 * (k | 0); return this[4][j] + this[4][j + 1] * HI; };
    set = function (i, k, v) {
      if (v === undefined) { v = k; k = 0; }
      const j = i * s + o + 2 * k;
      this[4][j] = v % HI; this[4][j + 1] = Math.floor(v / HI);
      if (this[MARKS]) this[MARKS][i] = 1;
    };
  } else if (f.kind === "bool") {
    get = function (i, k) { return this[0][i * s + o + (k | 0)] !== 0; };
    set = function (i, k, v) {
      if (v === undefined) { v = k; k = 0; }
      this[0][i * s + o + k] = v ? 1 : 0;
      if (this[MARKS]) this[MARKS][i] = 1;
    };
  } else if (f.count === 1) {
    get = function (i) { return this[K][i * s + o]; };
    set = mode === MARKED
      ? function (i, v) { this[K][i * s + o] = v; this[MARKS][i] = 1; }
      : function (i, v) { this[K][i * s + o] = v; };
  } else {
    get = function (i, k) { return this[K][i * s + o + k]; };
    set = mode === MARKED
      ? function (i, k, v) { this[K][i * s + o + k] = v; this[MARKS][i] = 1; }
      : function (i, k, v) { this[K][i * s + o + k] = v; };
  }
  if (mode === READ) set = denied(name);
  return [get, set];
}

/** The view prototype of a layout in `mode`: `field(i)` and `setField(i, v)` per field. */
function viewProto(desc, mode) {
  const proto = {};
  for (const f of desc.fields) {
    const [get, set] = accessors(f, desc.size, mode, desc.name);
    proto[f.name] = get;
    proto["set" + f.name[0].toUpperCase() + f.name.slice(1)] = set;
  }
  return proto;
}

/** Points `view` at `buffer` (and `marks`); `null` makes every accessor throw. */
function bind(view, slots, buffer, marks) {
  for (const k of slots) view[k] = buffer && new ARRAY[k](buffer);
  view[MARKS] = marks || null;
}

function slotsOf(desc) {
  return [...new Set(desc.fields.map((f) => SLOT[f.kind]))];
}

/** A handle for a component or channel record: its descriptor, id and views. */
function handle(desc, id) {
  const h = { name: desc.name, id, desc, slots: slotsOf(desc), protos: [READ, WRITE, MARKED].map((m) => viewProto(desc, m)) };
  // One-row records for sends, spawns and inserts start from the defaults.
  const template = new ArrayBuffer(desc.size);
  if (desc.default) write(h, template, desc.default);
  h.template = template;
  return Object.freeze(h);
}

function write(h, buffer, values) {
  const v = Object.create(h.protos[WRITE]);
  bind(v, h.slots, buffer, null);
  for (const f of h.desc.fields) {
    if (!(f.name in values)) continue;
    const val = values[f.name], set = v["set" + f.name[0].toUpperCase() + f.name.slice(1)];
    if (f.count === 1) set.call(v, 0, val);
    else for (let k = 0; k < f.count; k++) set.call(v, 0, k, val[k]);
  }
}

function encode(h, values) {
  const buffer = h.template.slice(0);
  if (values) write(h, buffer, values);
  return buffer;
}

function decode(h, buffer) {
  const v = Object.create(h.protos[READ]);
  bind(v, h.slots, buffer, null);
  const out = {};
  for (const f of h.desc.fields) {
    const get = v[f.name];
    if (f.count === 1) out[f.name] = get.call(v, 0);
    else out[f.name] = Array.from({ length: f.count }, (_, k) => get.call(v, 0, k));
  }
  return out;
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
      const view = Object.create(h.protos[mode]);
      views.set(h, { view, mode, slots: h.slots, column: terms.length });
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
    sends: names(d.sends, "sends"), reads_events: names(d.readsEvents, "readsEvents"), parallel: !!d.parallel,
  };
  const index = systems.length;
  check(raw.register_system(JSON.stringify(json), index));
  const sys = { name: d.name, run: d.run, views, chunk: null };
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
  check(raw.register_capability(JSON.stringify(json), capabilities.length));
  capabilities.push(handler);
}

// ---- chunks, commands and calls ----

const commands = Object.freeze({
  /** Spawns an entity with `[[handle, values], ...]`; returns its id. */
  spawn(parts) {
    const ids = [], bufs = [];
    for (const [h, values] of parts || []) {
      ids.push(isHandle(h, "spawn").id);
      bufs.push(new Uint8Array(encode(h, values)));
    }
    const all = new Uint8Array(bufs.reduce((n, b) => n + b.length, 0));
    let at = 0;
    for (const b of bufs) { all.set(b, at); at += b.length; }
    return check(raw.spawn(ids, all.buffer));
  },
  insert(e, h, values) { check(raw.insert(e, isHandle(h, "insert").id, encode(h, values))); },
  remove(e, h) { check(raw.remove(e, isHandle(h, "remove").id)); },
  despawn(e) { check(raw.despawn(e)); },
  attach(child, parent, before) { check(raw.attach(child, parent, before || 0)); },
  detach(e) { check(raw.detach(e)); },
  setBlob(e, b, bytes) { check(raw.set_blob(e, b.id, toBuffer(bytes))); },
});

function toBuffer(bytes) {
  if (bytes === undefined) return new ArrayBuffer(0);
  if (bytes instanceof ArrayBuffer) return bytes;
  if (ArrayBuffer.isView(bytes)) return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  throw new Status("INVALID", "bytes must be an ArrayBuffer or a typed array");
}

function send(ch, record, payload) {
  isHandle(ch, "send");
  check(raw.events_send(ch.id, encode(ch, record), toBuffer(payload)));
}

/** Component `h` of entity `e` as an object of its fields, or undefined if it has none. */
function get(e, h) {
  const r = raw.read_component(e, isHandle(h, "get").id);
  if (r === CODES.NOT_FOUND) return undefined;
  return decode(h, check(r));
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
  return {
    len: 0, dt: 0, step: 0,
    entity(i) { return ents[2 * i] + ents[2 * i + 1] * HI; },
    read(h) { return chunkTerm(sys, h, false); },
    write(h) { return chunkTerm(sys, h, true); },
    get,
    send,
    commands,
    _bind(entities) { ents = entities && new Uint32Array(entities); },
  };
}

// Entry points the host calls.
raw.load = function (ns) {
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
  return typeof ns.unload === "function" ? ns.unload() : undefined;
};

raw.run_chunk = function (index, len, entities, columns, marks, dt, step) {
  const sys = systems[index];
  const chunk = sys.chunk;
  chunk.len = len; chunk.dt = dt; chunk.step = step;
  chunk._bind(entities);
  for (const t of sys.views.values()) bind(t.view, t.slots, columns[t.column], t.mode === MARKED ? new Uint8Array(marks) : null);
  try {
    return sys.run(chunk);
  } finally {
    chunk._bind(null);
    for (const t of sys.views.values()) bind(t.view, t.slots, null, null);
  }
};

const cx = Object.freeze({ world: Object.freeze({ get }), commands, send });
raw.invoke = function (index, args) {
  return capabilities[index](cx, JSON.parse(args));
};

const console = {};
for (const [level, name] of [[0, "error"], [1, "warn"], [2, "log"], [2, "info"], [3, "debug"]]) {
  console[name] = (...a) => raw.log(level, a.map((x) => (typeof x === "string" ? x : JSON.stringify(x))).join(" "));
}
globalThis.console = Object.freeze(console);

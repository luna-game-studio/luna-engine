// Declarations of the `luna` module that script modules import, for editors that type-check
// scripts. The engine never type-checks. A test keeps them and `luna.js` exporting the same
// values.

declare global {
  interface Console {
    error(...args: unknown[]): void;
    warn(...args: unknown[]): void;
    log(...args: unknown[]): void;
    info(...args: unknown[]): void;
    debug(...args: unknown[]): void;
  }
  var console: Console;
}

/** An entity id: exact as a number, since entity bits stay below 2^53. */
export type Entity = number;

/** A status name of the host ABI. */
export type StatusName =
  | "INVALID" | "NOT_FOUND" | "WRONG_PHASE" | "DENIED" | "CONFLICT" | "LIMIT" | "FAILED" | "PANIC";

/** A status code with a message; thrown from a capability, it is the call's error. */
export declare class Status extends Error {
  constructor(code: StatusName | number, message?: string);
  readonly status: number;
  readonly code: StatusName;
  /** Set when invoke refuses to enter the target capability handler. */
  readonly invocationRefused?: boolean;
}

/** The transcendental `Math` functions computed from basic arithmetic: the same bits on every
 *  engine and target, and as luna's Rust modules compute them (the Rust `libm`). Script
 *  modules use these functions for `Math` by default. */
export declare const math: {
  readonly sin: (x: number) => number;
  readonly cos: (x: number) => number;
  readonly tan: (x: number) => number;
  readonly asin: (x: number) => number;
  readonly acos: (x: number) => number;
  readonly atan: (x: number) => number;
  readonly atan2: (y: number, x: number) => number;
  readonly exp: (x: number) => number;
  readonly expm1: (x: number) => number;
  readonly log: (x: number) => number;
  readonly log1p: (x: number) => number;
  readonly log2: (x: number) => number;
  readonly log10: (x: number) => number;
  readonly pow: (x: number, y: number) => number;
  readonly cbrt: (x: number) => number;
  readonly hypot: (...values: number[]) => number;
  readonly sinh: (x: number) => number;
  readonly cosh: (x: number) => number;
  readonly tanh: (x: number) => number;
  readonly asinh: (x: number) => number;
  readonly acosh: (x: number) => number;
  readonly atanh: (x: number) => number;
};

/** A message argument: a number (formatted for the language), a string (inserted as given) or
 *  another message, resolved in the same language without arguments. */
export type MessageArg = number | string | { key: string };

/** The game's text in the active language, resolved by the engine's Rust on every target, so a
 *  script gets the plurals and numbers Rust code gets. Code that builds text with it builds it
 *  again when `LanguageChanged` (from the `luna.i18n` contract module) has a new event. */
export declare const i18n: {
  /** Message `key` with `args`; the key when no language has it. Any other argument throws
   *  `INVALID`. */
  readonly text: (key: string, args?: Record<string, MessageArg>) => string;
  /** The active language (`"zh-CN"`). */
  readonly language: () => string;
  /** The languages the game lists, English first (`["en", "zh-CN"]`). */
  readonly languages: () => string[];
  /** Asks for language `tag`, any BCP 47 form (`"zh-Hans"` reaches `zh-CN`), empty for the
   *  player's, and returns the listed language it reaches (`"zh-CN"`), shown from the next
   *  frame. A sandboxed module needs `luna.i18n` in `grants.registry_write`. A system declares
   *  `I18nSettings` in `writes` and the write applies at the end of its stage. Throws
   *  `INVALID` at once for a tag that is not BCP 47 (`"zh_CN"`), naming the form to write. */
  readonly setLanguage: (tag: string) => string;
};

/** A field type: one scalar of `kind`, or `count` of them. */
export interface FieldType<K extends string = string, N extends number = number> {
  readonly kind: K;
  readonly size: number;
  readonly count: N;
}

export declare const u8: FieldType<"u8", 1>;
export declare const i8: FieldType<"i8", 1>;
export declare const bool: FieldType<"bool", 1>;
export declare const u16: FieldType<"u16", 1>;
export declare const i16: FieldType<"i16", 1>;
export declare const u32: FieldType<"u32", 1>;
export declare const i32: FieldType<"i32", 1>;
export declare const f32: FieldType<"f32", 1>;
export declare const f64: FieldType<"f64", 1>;
export declare const u64: FieldType<"u64", 1>;
export declare const i64: FieldType<"i64", 1>;
export declare const entity: FieldType<"entity", 1>;

/** What a field's values mean: the text format and agents read and write them by it. */
export type FieldHint =
  | { unit: "mm" | "cm" | "m" | "km" | "g" | "kg" | "ms" | "s" | "min" | "rad" | "deg" | "turn"
      | "px" | "m/s" | "rad/s" | "deg/s" | "%" }
  | { values: Record<string, number> }
  | { flags: Record<string, number> }
  | { color: "linear" | "srgb" }
  | { symbol: true };

/** `t` with a hint saying what its values mean. */
export declare function hint<K extends string, N extends number, H extends FieldHint>(
  t: FieldType<K, N>,
  hint: H,
): FieldType<K, N> & { readonly hint: H };

/** `count` values of `t` in one field. */
export declare function array<K extends string, N extends number>(
  t: FieldType<K, 1>,
  count: N,
): FieldType<K, N>;

/** The JS type of one scalar of `kind`. */
export type Scalar<K> = K extends "u64" | "i64" ? bigint : K extends "bool" ? boolean : number;

/** The value of a field of type `T`, optionally using Symbol names. */
export type FieldValue<T, Names extends boolean = true> = T extends FieldType<infer K, infer N>
  ? FieldElements<N, Names extends true
    ? T extends { readonly hint: { readonly symbol: true } } ? string : Scalar<K>
    : Scalar<K>>
  : never;

type FieldElements<N, V> = N extends 1 ? V : V[];

/** Field values by name, as one-row records (`get`, `send`, `spawn`) read and write them. */
export type Values<F> = { [P in keyof F]: FieldValue<F[P]> };
type StoredValues<F> = { [P in keyof F]: FieldValue<F[P], false> };

/** A view of a column: `field(i)` and `setField(i, v)` per field, `field(i, k)` and
 *  `setField(i, k, v)` for array fields. Valid until the call that handed it out returns. */
export type View<F> = {
  [P in keyof F & string]: F[P] extends FieldType<infer K, infer N>
    ? N extends 1 ? (i: number) => Scalar<K> : (i: number, k: number) => Scalar<K>
    : never;
} & {
  [P in keyof F & string as `set${Capitalize<P>}`]: F[P] extends FieldType<infer K, infer N>
    ? N extends 1 ? (i: number, v: Scalar<K>) => void : (i: number, k: number, v: Scalar<K>) => void
    : never;
};

/** A field of a descriptor. */
export interface FieldDesc {
  readonly name: string;
  readonly offset: number;
  readonly kind: string;
  readonly count: number;
  readonly hint?: FieldHint;
}

/** A component's or channel record's layout. */
export interface LayoutDesc {
  readonly name: string;
  readonly size: number;
  readonly align: number;
  readonly fields: readonly FieldDesc[];
  readonly default?: object;
  readonly flags?: readonly string[];
}

/** A registered component: its name, id and layout; `V` is its records, `W` its view. */
export interface ComponentHandle<V = any, W = any> {
  readonly name: string;
  readonly id: number;
  readonly desc: LayoutDesc;
  readonly fields: readonly (FieldDesc & { readonly set: string })[];
  /** Types only: the component's records and view. */
  readonly __values?: V;
  readonly __view?: W;
}

/** A registered event channel; `V` is its record, `W` its view. */
export interface ChannelHandle<V = any, W = any> extends ComponentHandle<V, W> {}

/** Events read from a channel: the record's accessors by event index (`value(i)`), and each
 *  event's header. */
export type Events<V> = {
  [P in keyof V & string]: string extends keyof V
    ? (i: number, k?: number) => V[P]
    : V[P] extends readonly (infer T)[]
    ? (i: number, k: number) => T
    : (i: number) => V[P];
} & {
  /** Events read. */
  readonly len: number;
  /** The cursor after the last event read. */
  readonly next: number;
  /** The event's sequence number in its channel; a gap means the reader fell behind. */
  seq(i: number): number;
  /** The fixed step it was sent in. */
  step(i: number): number;
  /** Whether it was sent while a rollback re-ran steps. */
  resimulating(i: number): boolean;
  payload(i: number): Uint8Array;
};

/** An API table of a contract module or declared with `api()`: its name, minor version and
 *  description. `E` is its entries' signatures. */
export interface ApiTable<E = any> {
  readonly name: string;
  readonly minor: number;
  readonly description: { readonly functions: readonly { readonly name: string }[] };
  /** Types only: the entries. */
  readonly __entries?: E;
}

/** API tables by name: each contract module's declarations add its tables' entries, so
 *  `api.use("luna.physics.query.v1")` and `cx.api(name)` are typed by the table. */
export interface ApiTables {}

export interface ComponentOptions<F> {
  /** Stored values of fields that are not given (spawn, insert). Symbol defaults are ids. */
  default?: Partial<StoredValues<F>>;
  /** `output`, `transient`, `rollback`. */
  flags?: readonly ("output" | "transient" | "rollback")[];
}

/** Registers component `name` (`<module>::<Type>`) with `fields` in declaration order. Valid
 *  only while the module loads. */
export declare function component<F extends Record<string, FieldType>>(
  name: string,
  fields: F,
  opts?: ComponentOptions<F>,
): ComponentHandle<Values<F>, View<F>>;

/** Registers the event channel whose record is `name` with `fields`. Valid only while the
 *  module loads. */
export declare function channel<F extends Record<string, FieldType>>(
  name: string,
  fields: F,
  opts?: { capacity?: number; payloadBytes?: number; default?: Partial<StoredValues<F>> },
): ChannelHandle<Values<F>, View<F>>;

/** An API entry's input or output record, laid out as `component()` lays out its fields; `V`
 *  is its values. */
export interface RecordDesc<V = any> extends LayoutDesc {
  /** Types only: the record's values. */
  readonly __values?: V;
}

/** The record `name` (`<table>::<Type>`) with `fields` in declaration order. */
export declare function record<F extends Record<string, FieldType>>(
  name: string,
  fields: F,
): RecordDesc<StoredValues<F>>;

/** An entry of a table `api()` declares. */
export interface ApiEntryDecl {
  /** The table's minor version that added it. */
  since: number;
  /** Where callers may call it: `chunk` from any chunk, `exclusive` from exclusive code. */
  thread: "chunk" | "exclusive" | "any";
  /** The statuses it returns. */
  status?: readonly ("OK" | StatusName)[];
  /** Why it is deprecated, and what to call instead. */
  deprecated?: string;
  input: RecordDesc;
  output: RecordDesc;
}

/** The wrappers' signatures of the entries `D` declares. */
export type DeclaredEntries<D> = {
  [K in keyof D]: D[K] extends { input: RecordDesc<infer I>; output: RecordDesc<infer O> }
    ? (input: Partial<I>) => O
    : never;
};

/** A blob name. */
export interface BlobHandle {
  readonly name: string;
  readonly id: number;
}

/** The blob name `name`, registered if new. */
export declare function blob(name: string): BlobHandle;

/** The singleton entity `name`: found or created during load and in capabilities, found in a
 *  chunk or a tooling module. */
export declare function singleton(name: string): Entity;

/** The symbol id of `name`, interned if new. */
export declare function symbol(name: string): number;

/** The name of symbol `id`. */
export declare function symbolName(id: number): string;

/** The UTF-8 bytes of `text`, for a blob (the engine has no `TextEncoder`). */
export declare function utf8(text: string): Uint8Array;

/** The text of UTF-8 `bytes`, from a blob (the engine has no `TextDecoder`). */
export declare function fromUtf8(bytes: Uint8Array): string;

/** Entity and event operations shared by scripts. Registry writes apply after a system's last
 *  chunk, after a successful capability or exclusive API call, or at once in eval and tests.
 *  Record fields marked as Symbols use names. An unset or unresolved Symbol reads as "".
 */
export interface Registry {
  /** Component `h` of entity `e`, or undefined if it has none. */
  get<V>(e: Entity, h: ComponentHandle<V>): V | undefined;
  /** Updates the given fields of an existing component. Deferred writes apply only if the
   *  component still exists. Eval and tests report `NOT_FOUND` if it is missing. */
  set<V>(e: Entity, h: ComponentHandle<V>, values: Partial<V>): void;
  /** Spawns an entity with `[[handle, values], ...]`; returns its id. */
  spawn(parts: readonly [ComponentHandle, object?][]): Entity;
  /** Adds or replaces a component, starting from its defaults. */
  insert<V>(e: Entity, h: ComponentHandle<V>, values?: Partial<V>): void;
  remove(e: Entity, h: ComponentHandle): void;
  despawn(e: Entity): void;
  /** Sends a record to a channel. A system's sends are merged in chunk order. */
  send<V>(ch: ChannelHandle<V>, record: Partial<V>, payload?: ArrayBuffer | ArrayBufferView): void;
  /** Events from cursor `since` (0 by default), with `next` as the cursor for the next read.
   *  Pass "restore" to read events sent after the last exact snapshot restore. */
  events<V>(ch: ChannelHandle<V>, since?: number | "restore"): Events<V>;
  events(ch: string, since?: number | "restore"): Events<any>;
  /** Counts successful exact snapshot restores since the Registry was created. */
  restoreRevision(): bigint;
  /** Whether the entity holds this exact tag, including tags stored outside its inline slots. */
  hasTag(e: Entity, tag: string): boolean;
  /** Adds this tag to the entity. */
  addTag(e: Entity, tag: string): void;
  /** Removes this tag from the entity. */
  removeTag(e: Entity, tag: string): void;
  /** Direct children in sibling order. */
  children(e: Entity): Entity[];
  /** The parent, or undefined for a root. */
  parent(e: Entity): Entity | undefined;
  attach(child: Entity, parent: Entity, before?: Entity): void;
  detach(e: Entity): void;
  setBlob(e: Entity, b: BlobHandle, bytes?: ArrayBuffer | ArrayBufferView): void;
}

/** One call's rows of a system's query. Registry operations follow the system's declarations. */
export interface Chunk extends Registry {
  /** Rows. */
  readonly len: number;
  /** `FixedTime.dt` in the fixed stage, else `Time.delta`. */
  readonly dt: number;
  /** `FixedTime.step` in the fixed stage, else the frame count. */
  readonly step: number;
  /** The entity of row `i`. */
  entity(i: number): Entity;
  /** The view of a read, write or writeMarked term. */
  read<W>(h: ComponentHandle<any, W>): W;
  /** The view of a write or writeMarked term; `writeMarked` marks each row it sets. */
  write<W>(h: ComponentHandle<any, W>): W;
  /** Entity `e`'s blob `b` from `blobReads`, or undefined if it has none. */
  blob(e: Entity, b: BlobHandle): Uint8Array | undefined;
  /** Queues an invocation after this frame's Last and returns its tag in a trusted sequential system. */
  invoke<K extends string>(id: K, ...args: InvokeArgs<K>): bigint;
}

export type Stage =
  | "startup" | "first" | "pre_update" | "fixed" | "update" | "post_update" | "render" | "last";

interface SystemOrder {
  name: string;
  stage?: Stage;
  labels?: string[];
  before?: string[];
  after?: string[];
}

/** A system's declaration: its query, what else it reads, writes and sends, its order, and
 *  `run`, called once per chunk. */
export interface ChunkSystemDesc extends SystemOrder {
  readsAll?: false;
  query?: {
    read?: ComponentHandle[];
    write?: ComponentHandle[];
    writeMarked?: ComponentHandle[];
    with?: ComponentHandle[];
    without?: ComponentHandle[];
    changed?: ComponentHandle[];
  };
  reads?: ComponentHandle[];
  writes?: ComponentHandle[];
  blobReads?: BlobHandle[];
  blobWrites?: BlobHandle[];
  sends?: ChannelHandle[];
  readsEvents?: ChannelHandle[];
  /** Natively, chunks run on the job pool when there are enough rows, each worker thread on its
   *  own replica of the module, with its own module-level variables: a parallel `run` writes
   *  nothing at module level. Serial on the web. */
  parallel?: boolean;
  run(chunk: Chunk): void;
}

/** A system that runs once at its stage with read access to the entire Registry. */
export interface ReadAllSystemDesc extends SystemOrder {
  readsAll: true;
  run(cx: ReadAllContext): void;
}

export type SystemDesc = ChunkSystemDesc | ReadAllSystemDesc;

export interface ReadAllContext {
  readonly registry: RegistryReader;
  readonly dt: number;
  readonly step: number;
  /** Queues an invocation after this frame's Last and returns its tag. Trusted modules only. */
  invoke<K extends string>(id: K, ...args: InvokeArgs<K>): bigint;
}

/** Registers a system. Valid only while the module loads. */
export declare function system(desc: SystemDesc): void;

/** Context passed to a script module's optional `unload(cx)`. */
export interface UnloadContext {
  /** Submits a cleanup call to run before dependencies unload. Trusted modules only. */
  invoke<K extends string>(id: K, ...args: InvokeArgs<K>): void;
}

/** What a capability's handler may do: read the Registry, queue commands, send, call the API
 *  tables the module uses (exclusive entries too) and invoke capabilities. */
export interface CapabilityContext extends Registry {
  /** The queued invocation's origin, shared by its nested calls. Null without an origin. */
  readonly invocationOrigin: string | null;
  /** Whether this result's JSON fits the App's queued invocation result channel. */
  invocationResultFits(result: unknown): boolean;
  /** The wrapper `api.use` made for `table` during load. */
  api<N extends keyof ApiTables>(table: N): ApiTables[N];
  api<E>(table: ApiTable<E> | string): E;
  /** Runs capability `id` now and returns its result. Every capability reached by Sandbox
   *  code needs its area in `grants.invoke`. */
  invoke<K extends string>(id: K, ...args: InvokeArgs<K>): InvokeOutput<K>;
}

/** What an entry of a provided table may do: read the module's own components (`chunk`), and
 *  in an `exclusive` entry also queue commands, send and call used tables. `out` is the output
 *  record the entry fills when it returns nothing. */
export interface ApiContext extends Registry {
  api?<N extends keyof ApiTables>(table: N): ApiTables[N];
  api?<E>(table: ApiTable<E> | string): E;
  readonly out: any;
}

/** API tables: `api(name, { minor }, entries)` declares one, `use` takes one, `provide` serves
 *  one. */
export declare const api: {
  /** Declares table `name` at `minor` with `entries` in order (ids 0, 1, …): its description,
   *  which `api.provide` serves. Doc comments are for readers of the code; the entries' prose is
   *  in their doc files. */
  <D extends Record<string, ApiEntryDecl>>(
    name: string,
    opts: { minor: number },
    entries: D,
  ): ApiTable<DeclaredEntries<D>>;
  /** A wrapper over `table` (a contract module's constant, or the table's name) whose entries
   *  take the input record and return the output record, which the next call of the same
   *  entry overwrites; a negative status throws `Status`. The table must be in `uses.apis`.
   *  Valid only while the module loads. */
  use<N extends keyof ApiTables>(table: N): ApiTables[N];
  use<E>(table: ApiTable<E>): E;
  use(table: string): any;
  /** Provides `table`, declared with `api()` and listed in `provides.apis`:
   *  `impl[entry](cx, input)` returns the output record or fills `cx.out`; a thrown `Status`
   *  is the caller's status. Valid only while the module loads. */
  provide<E>(
    table: ApiTable<E>,
    impl: {
      [K in keyof E]: E[K] extends (input: Partial<infer I>) => infer O
        ? (cx: ApiContext, input: I) => O | void | Promise<O | void>
        : never;
    },
  ): void;
};

/** A capability's descriptor. `args` is a JSON schema or the short form `{name: type}`, every
 *  key required. */
export interface CapabilityDesc {
  id: string;
  summary: string;
  effects: "read_only" | "mutating" | "destructive";
  title?: string;
  description?: string;
  keywords?: string[];
  idempotent?: boolean;
  args?: Record<string, string> | object;
  examples?: { args: object; note: string }[];
}

/** Registers capability `desc`; `handler`'s return value is the JSON result, a thrown
 *  `Status` the error. Valid only while the module loads. */
export declare function capability(
  desc: CapabilityDesc,
  handler: (cx: CapabilityContext, args: any) => unknown,
): void;

/** The shared read surface of eval and `readsAll` systems. */
export interface RegistryReader extends Pick<Registry, "get" | "events" | "restoreRevision" | "hasTag" | "children" | "parent"> {
  /** The entities that have every component of `handles`; none given, every entity. */
  query(...handles: ComponentHandle[]): Entity[];
  /** Entity `e`'s blob `b`, or undefined if it has none. */
  blob(e: Entity, b: BlobHandle | string): Uint8Array | undefined;
  /** The singleton entity `name`. Eval creates it if new. */
  singleton(name: string): Entity;
  symbolName(id: number): string;
  /** Full component names of entity `e`. */
  components(e: Entity): string[];
  /** The component registered under this full name. */
  handle(name: string): ComponentHandle;
}

/** The Registry as `script.eval` code sees it: reads, and writes applied at once. */
export interface EvalRegistry extends RegistryReader, Registry {
  symbol(name: string): number;
}

/** Registered capabilities. Augmented by the declarations generated from the App. */
export interface Capabilities {}

type CapabilityType<K extends string, Part extends "input" | "output", Default> =
  K extends keyof Capabilities
    ? Capabilities[K] extends Record<Part, infer T> ? T : Default
    : Default;
type InvokeInput<K extends string> = CapabilityType<K, "input", object>;
type InvokeOutput<K extends string> = CapabilityType<K, "output", any>;
type InvokeArgs<K extends string> = {} extends InvokeInput<K>
  ? [args?: InvokeInput<K>]
  : [args: InvokeInput<K>];

/** What `script.eval` code gets as `luna`. It may import `luna` and the contract modules of
 *  the App's enabled, disabled and faulted modules. */
export interface EvalLuna {
  readonly registry: EvalRegistry;
  /** A wrapper over any API table an enabled module provides, exclusive entries included. */
  api<E>(table: ApiTable<E>): E;
  api(table: string): any;
  /** Runs capability `id` now and returns its result. Recursive debug eval returns `DENIED`. */
  invoke<K extends string>(id: K, ...args: InvokeArgs<K>): InvokeOutput<K>;
  readonly Status: typeof Status;
}

/** What each `test_*` export of a script module's `*.test.js` file gets: the test's App, which
 *  has the module. Writes to `registry` apply at once. */
export interface Test {
  readonly registry: EvalRegistry;
  api<E>(table: ApiTable<E>): E;
  api(table: string): any;
  invoke<K extends string>(id: K, ...args: InvokeArgs<K>): InvokeOutput<K>;
  /** Runs `n` (1) frames of the App. */
  update(n?: number): void;
  /** Runs `n` (1) fixed steps of the App. */
  fixed(n?: number): void;
  /** Throws `message` unless `ok`. */
  assert(ok: unknown, message?: string): void;
  /** Throws unless `actual` is `expected`: the same value, or the same JSON. */
  equal<T>(actual: T, expected: T, message?: string): void;
}

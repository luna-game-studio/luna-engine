// Declarations of the `luna` module that script modules import, for editors that type-check
// scripts. The engine never type-checks. A test keeps them and `luna.js` exporting the same
// values.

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
}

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

/** `count` values of `t` in one field. */
export declare function array<K extends string, N extends number>(
  t: FieldType<K, 1>,
  count: N,
): FieldType<K, N>;

/** The JS type of one scalar of `kind`. */
export type Scalar<K> = K extends "u64" | "i64" ? bigint : K extends "bool" ? boolean : number;

/** The value of a field of type `T`: a scalar, or an array of them. */
export type FieldValue<T> = T extends FieldType<infer K, infer N>
  ? N extends 1 ? Scalar<K> : Scalar<K>[]
  : never;

/** Field values by name, as one-row records (`get`, `send`, `spawn`) read and write them. */
export type Values<F> = { [P in keyof F]: FieldValue<F[P]> };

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

/** A registered event channel; `V` is its record. */
export interface ChannelHandle<V = any> extends ComponentHandle<V> {}

/** An API table of a contract module: its name, minor version and description. `E` is its
 *  entries' signatures. */
export interface ApiTable<E = any> {
  readonly name: string;
  readonly minor: number;
  readonly description: { readonly functions: readonly { readonly name: string }[] };
  /** Types only: the entries. */
  readonly __entries?: E;
}

export interface ComponentOptions<F> {
  /** Values of fields that are not given (spawn, insert). */
  default?: Partial<Values<F>>;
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
  opts?: { capacity?: number; payloadBytes?: number },
): ChannelHandle<Values<F>>;

/** A blob name. */
export interface BlobHandle {
  readonly name: string;
  readonly id: number;
}

/** The blob name `name`, registered if new. */
export declare function blob(name: string): BlobHandle;

/** The singleton entity `name`: created during load and in capabilities, found in a chunk. */
export declare function singleton(name: string): Entity;

/** The symbol id of `name`, interned if new. */
export declare function symbol(name: string): number;

/** The name of symbol `id`. */
export declare function symbolName(id: number): string;

/** Deferred structural changes, within the declaration; applied after the system's last
 *  chunk or when the capability returns. */
export interface Commands {
  /** Spawns an entity with `[[handle, values], ...]`; returns its id. */
  spawn(parts: readonly [ComponentHandle, object?][]): Entity;
  insert<V>(e: Entity, h: ComponentHandle<V>, values?: Partial<V>): void;
  remove(e: Entity, h: ComponentHandle): void;
  despawn(e: Entity): void;
  attach(child: Entity, parent: Entity, before?: Entity): void;
  detach(e: Entity): void;
  setBlob(e: Entity, b: BlobHandle, bytes?: ArrayBuffer | ArrayBufferView): void;
}

/** One call's rows of a system's query. */
export interface Chunk {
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
  /** Component `h` of entity `e` from the system's `reads`, or undefined if it has none. */
  get<V>(e: Entity, h: ComponentHandle<V>): V | undefined;
  /** Sends a record to a channel in `sends`, merged in chunk order. */
  send<V>(ch: ChannelHandle<V>, record: Partial<V>, payload?: ArrayBuffer | ArrayBufferView): void;
  readonly commands: Commands;
}

export type Stage =
  | "startup" | "first" | "pre_update" | "fixed" | "update" | "post_update" | "render" | "last";

/** A system's declaration: its query, what else it reads, writes and sends, its order, and
 *  `run`, called once per chunk. */
export interface SystemDesc {
  name: string;
  stage?: Stage;
  labels?: string[];
  before?: string[];
  after?: string[];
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
  parallel?: boolean;
  run(chunk: Chunk): void;
}

/** Registers a system. Valid only while the module loads. */
export declare function system(desc: SystemDesc): void;

/** What a capability's handler may do: read the World, queue commands, send. */
export interface CapabilityContext {
  readonly world: { get<V>(e: Entity, h: ComponentHandle<V>): V | undefined };
  readonly commands: Commands;
  send<V>(ch: ChannelHandle<V>, record: Partial<V>, payload?: ArrayBuffer | ArrayBufferView): void;
}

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

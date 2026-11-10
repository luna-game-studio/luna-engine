// The sketched `luna` authoring API: declarations only, for type-checking the rewritten
// examples (`examples/`). Registration goes through the module's registry from `module(name)`;
// a system's terms type the parameters of its `each` callback.

declare module "luna" {
  export type Entity = number;

  // ---- field types (as today) ----

  export interface Type<V> {
    readonly kind: string;
    readonly size: number;
    readonly count: number;
    /** Type-level only: the value a field of this type holds. */
    readonly __value?: V;
  }
  export interface ArrayType<V> extends Type<V[]> {
    readonly array: true;
  }
  export const u8: Type<number>, i8: Type<number>, u16: Type<number>, i16: Type<number>;
  export const u32: Type<number>, i32: Type<number>, f32: Type<number>, f64: Type<number>;
  export const bool: Type<boolean>, entity: Type<Entity>, u64: Type<bigint>, i64: Type<bigint>;
  export function array<V>(t: Type<V>, count: number): ArrayType<V>;

  export type Fields = Record<string, Type<unknown>>;
  export type Values<F extends Fields> = { -readonly [K in keyof F]: F[K] extends Type<infer V> ? V : never };

  // ---- handles ----

  export interface Component<F extends Fields = Fields> {
    readonly name: string;
    readonly __fields?: F;
  }
  export interface Channel<F extends Fields = Fields> {
    readonly name: string;
    readonly __record?: F;
  }
  export interface Blob {
    readonly name: string;
  }
  export type ValuesOf<H> = H extends Component<infer F> | Channel<infer F> ? Values<F> : never;

  // ---- rows: what `each` gets per query term ----

  /** A row of a `write` or `writeMarked` term: every field read and set like a property. */
  export type Row<F extends Fields> = Values<F>;
  /** A row of a `read` term: its fields are read-only. */
  export type ReadRow<F extends Fields> = {
    readonly [K in keyof F]: F[K] extends ArrayType<infer V> ? readonly V[] : F[K] extends Type<infer V> ? V : never;
  };

  interface Term<K extends "read" | "write" | "single", F extends Fields> {
    readonly __term?: [K, F];
  }
  type RowOf<T> = T extends Term<"read", infer F> ? ReadRow<F>
    : T extends Term<"write", infer F> ? Row<F>
    : T extends Term<"single", infer F> ? Readonly<Values<F>>
    : never;
  type Rows<T extends readonly unknown[]> = { [K in keyof T]: RowOf<T[K]> };

  // ---- what callbacks reach ----

  export type Stage = "startup" | "first" | "pre_update" | "fixed" | "update" | "post_update" | "render" | "last";

  export interface Commands {
    spawn(parts: [Component<any>, object][]): Entity;
    insert<F extends Fields>(e: Entity, h: Component<F>, values: Partial<Values<F>>): void;
    remove(e: Entity, h: Component<any>): void;
    despawn(e: Entity): void;
    attach(child: Entity, parent: Entity, before?: Entity): void;
    detach(e: Entity): void;
    setBlob(e: Entity, b: Blob, bytes: Uint8Array): void;
  }

  /** What a system run reaches besides its rows: declared reads, sends and commands. */
  export interface Context {
    /** `FixedTime.dt` in `fixed`, else `Time.delta`. */
    readonly dt: number;
    readonly step: number;
    get<F extends Fields>(e: Entity, h: Component<F>): Values<F> | undefined;
    blob(e: Entity, b: Blob): Uint8Array | undefined;
    send<F extends Fields>(ch: Channel<F>, record: Partial<Values<F>>, payload?: Uint8Array): void;
    readonly commands: Commands;
  }
  /** The row in progress of an `each`: its entity, and the run's context. */
  export interface It extends Context {
    readonly entity: Entity;
  }

  /** Today's chunk, for `chunks`: views indexed by row. */
  export interface Chunk extends Context {
    readonly len: number;
    entity(i: number): Entity;
    read(h: Component<any>): any;
    write(h: Component<any>): any;
  }

  export interface Query<T extends readonly unknown[]> {
    /** Every matched entity, as `each` on the system. */
    each(fn: (...rows: [...Rows<T>, It]) => void): void;
    /** The matched chunks, as `chunks` gets them. */
    chunks(): Iterable<Chunk>;
  }

  /** An event's header, beside its record. */
  export interface Event {
    readonly seq: number;
    readonly step: number;
    readonly resimulating: boolean;
    readonly payload: Uint8Array;
  }
  /** The records a channel got since this observer last ran. */
  export interface Events<F extends Fields> {
    readonly len: number;
    each(fn: (record: ReadRow<F>, event: Event) => void): void;
  }

  interface Ordered<Self> {
    stage(s: Stage): Self;
    fixed(): Self;
    after(...labels: string[]): Self;
    before(...labels: string[]): Self;
    labels(...labels: string[]): Self;
    /** Data a helper function touches; what the callback itself touches is found in it. */
    reads(...data: (Component<any> | Blob)[]): Self;
    writes(...data: (Component<any> | Blob)[]): Self;
    sends(...channels: Channel<any>[]): Self;
  }

  export interface SystemBuilder<T extends readonly unknown[]> extends Ordered<SystemBuilder<T>> {
    parallel(): SystemBuilder<T>;
    read<F extends Fields>(h: Component<F>): SystemBuilder<[...T, Term<"read", F>]>;
    write<F extends Fields>(h: Component<F>): SystemBuilder<[...T, Term<"write", F>]>;
    /** A write term that marks only the rows whose fields the callback sets. */
    writeMarked<F extends Fields>(h: Component<F>): SystemBuilder<[...T, Term<"write", F>]>;
    /** A component of its owner's singleton, read once per run: its default values if absent. */
    single<F extends Fields>(h: Component<F>): SystemBuilder<[...T, Term<"single", F>]>;
    with(...h: Component<any>[]): SystemBuilder<T>;
    without(...h: Component<any>[]): SystemBuilder<T>;
    changed(...h: Component<any>[]): SystemBuilder<T>;
    /** The system observes a channel: it runs on the records sent since its last run. */
    on<F extends Fields>(source: Channel<F>): ObserverBuilder<F>;
    /** The system observes a change log: it runs on the entities logged since its last run. */
    on<F extends Fields>(source: Change<F>): ChangeBuilder;
    /** Per matched entity: one row per term, then the row's `it`. */
    each(fn: (...rows: [...Rows<T>, It]) => void): void;
    /** Once per run: the query to iterate as the callback likes, and the run's context. */
    run(fn: (q: Query<T>, cx: Context) => void): void;
    /** Today's form: once per chunk. */
    chunks(fn: (chunk: Chunk) => void): void;
  }

  export interface ObserverBuilder<F extends Fields> extends Ordered<ObserverBuilder<F>> {
    /** Per record sent since the last run. */
    each(fn: (record: ReadRow<F>, it: Context & { readonly event: Event }) => void): void;
    /** Once per run, if any record came: the records, and the run's context. */
    run(fn: (events: Events<F>, cx: Context) => void): void;
  }

  export interface Change<F extends Fields> {
    readonly __change?: F;
  }
  /** Entities that got, whose `writeMarked`/`set` changed, or that lost component `h`. */
  export function added<F extends Fields>(h: Component<F>): Change<F>;
  export function changed<F extends Fields>(h: Component<F>): Change<F>;
  export function removed<F extends Fields>(h: Component<F>): Change<F>;
  export interface ChangeBuilder extends Ordered<ChangeBuilder> {
    each(fn: (e: Entity, it: Context) => void): void;
    run(fn: (entities: readonly Entity[], cx: Context) => void): void;
  }

  // ---- API tables ----

  export type StatusCode = "INVALID" | "NOT_FOUND" | "DENIED" | "CONFLICT" | "WRONG_PHASE" | "LIMIT" | "FAILED";
  export interface ApiTable<E> {
    readonly name: string;
    readonly minor: number;
    readonly __entries?: E;
  }
  export interface Entry {
    readonly __entry?: true;
  }
  export interface ChunkEntryContext {
    readonly world: { get<F extends Fields>(e: Entity, h: Component<F>): Values<F> | undefined };
  }
  export interface ExclusiveEntryContext extends ChunkEntryContext {
    readonly commands: Commands;
    send<F extends Fields>(ch: Channel<F>, record: Partial<Values<F>>): void;
  }
  /** An entry callable from a chunk: reads only the module's own components. */
  export function chunkEntry<I extends Fields, O extends Fields>(
    input: I, output: O,
    fn: (cx: ChunkEntryContext, input: Values<I>) => Partial<Values<O>>,
    opts?: { status?: StatusCode[] },
  ): Entry;
  /** An entry callable from exclusive code: its commands apply when it returns. */
  export function exclusiveEntry<I extends Fields, O extends Fields>(
    input: I, output: O,
    fn: (cx: ExclusiveEntryContext, input: Values<I>) => Partial<Values<O>>,
    opts?: { status?: StatusCode[] },
  ): Entry;

  // ---- capabilities ----

  export type ArgType = "integer" | "number" | "string" | "boolean" | "entity";
  type ArgValue<A> = A extends "integer" | "number" | "entity" ? number : A extends "string" ? string : A extends "boolean" ? boolean : never;
  export type Args<A extends Record<string, ArgType>> = { [K in keyof A]: ArgValue<A[K]> };
  export interface CapabilityContext {
    readonly world: { get<F extends Fields>(e: Entity, h: Component<F>): Values<F> | undefined };
    readonly commands: Commands;
    send<F extends Fields>(ch: Channel<F>, record: Partial<Values<F>>): void;
    invoke(id: string, args: object): any;
  }
  export interface CapabilityDesc<A extends Record<string, ArgType>> {
    effects: "read_only" | "mutating" | "destructive";
    args?: A;
    examples?: { args: Partial<Args<A>>; note: string }[];
  }

  // ---- the registry ----

  export interface Registry {
    /** The module's name, from its manifest. */
    readonly name: string;
    /** The module's singleton entity. */
    readonly singleton: Entity;
    component<F extends Fields>(name: string, fields: F, opts?: {
      default?: Partial<Values<F>>;
      flags?: ("output" | "transient" | "rollback")[];
    }): Component<F>;
    channel<F extends Fields>(name: string, fields: F, opts?: { capacity?: number; payloadBytes?: number }): Channel<F>;
    blob(name: string): Blob;
    symbol(name: string): number;
    system(name: string): SystemBuilder<[]>;
    use<E>(table: ApiTable<E>): E;
    provide(name: string, entries: Record<string, Entry>): void;
    capability<A extends Record<string, ArgType> = {}>(
      name: string, desc: CapabilityDesc<A>, handler: (cx: CapabilityContext, args: Args<A>) => unknown,
    ): void;
  }

  /** The registry of the module being loaded; `name` must be its manifest's name. */
  export function module(name: string): Registry;

  export class Status extends Error {
    constructor(code: StatusCode, message: string);
    readonly code: StatusCode;
  }

  export interface Test {
    readonly world: {
      get<F extends Fields>(e: Entity, h: Component<F>): Values<F> | undefined;
      spawn(parts: [Component<any>, object][]): Entity;
      query(...h: Component<any>[]): Entity[];
      singleton(name: string): Entity;
      events<F extends Fields>(ch: Channel<F>, since?: number): { len: number; next: number };
    };
    invoke(id: string, args: object): any;
    update(n?: number): void;
    fixed(n?: number): void;
    assert(ok: boolean, message?: string): void;
    equal(actual: unknown, expected: unknown, message?: string): void;
  }
}

/**
 * Plans as plain values. A generated model gives bindings (`Item.where(..)`,
 * `Item.get(key)`), conditions (`Item.stock.gt(0n)`) and write steps
 * (`binding.set({..})`, `Item.insert({..})`); `plan(...)` joins steps into
 * one statement whose last step is the result; a connection's `read` and
 * `write` fire it. Nothing is sent until a plan is fired, and a plan never
 * holds a connection.
 */
import { isPromise } from "node:util/types";
import { tableError } from "./errors.js";
import { Iid, type NativeTransactionContext } from "./index.js";
import { loadNative } from "./internal/native.js";
import type {
  NativeQueryLimits,
  NativeStep,
  NativeStepCondition,
  NativeStepModule,
  NativeStepProgram,
  NativeStepThing,
  NativeStepValue,
} from "./internal/native.js";
import type { ExecutionProgramExplanation } from "./explanation.js";
import { planNativeCall, planNativePromise } from "./internal/plan-internals.js";
import type { NativeProjectionHandle } from "./internal/projection.js";
import type { StagedTransaction } from "./internal/staged-transaction.js";

declare const selfOf: unique symbol;
declare const valueOf: unique symbol;
declare const kindOf: unique symbol;
declare const stageMark: unique symbol;
declare const out: unique symbol;
declare const modelOf: unique symbol;
declare const attrOf: unique symbol;
declare const domainOf: unique symbol;
declare const optionalOf: unique symbol;
declare const nullableOf: unique symbol;
declare const collectedOf: unique symbol;

// ---------------------------------------------------------------- types

/** Whether a plan only reads or also writes. */
export type Kind = "read" | "write";

/** A condition; `S` is the model whose class field it reads ("this binding"), `never` when none. */
export interface Pred<S> {
  readonly [selfOf]: S;
  and<S2>(other: Pred<S2>): Pred<S | S2>;
  or<S2>(other: Pred<S2>): Pred<S | S2>;
  not(): Pred<S>;
}

/** What a value of `V` compares with: an Integer and a Double compare with each other, as in TypeDB. */
type Comparable<V> = V extends bigint | number ? bigint | number : V;

// The receiver type limits text predicates to strings on both scalar expressions and multi-valued fields.
interface Comparisons<S, V, TextReceiver> {
  eq(other: V): Pred<S>;
  eq<S2>(other: Expr<S2, Comparable<V>>): Pred<S | S2>;
  ne(other: V): Pred<S>;
  ne<S2>(other: Expr<S2, Comparable<V>>): Pred<S | S2>;
  lt(other: V): Pred<S>;
  lt<S2>(other: Expr<S2, Comparable<V>>): Pred<S | S2>;
  le(other: V): Pred<S>;
  le<S2>(other: Expr<S2, Comparable<V>>): Pred<S | S2>;
  gt(other: V): Pred<S>;
  gt<S2>(other: Expr<S2, Comparable<V>>): Pred<S | S2>;
  ge(other: V): Pred<S>;
  ge<S2>(other: Expr<S2, Comparable<V>>): Pred<S | S2>;
  contains(this: TextReceiver, other: string): Pred<S>;
  contains<S2>(this: TextReceiver, other: Expr<S2, string>): Pred<S | S2>;
  startsWith(this: TextReceiver, other: string): Pred<S>;
  startsWith<S2>(this: TextReceiver, other: Expr<S2, string>): Pred<S | S2>;
  endsWith(this: TextReceiver, other: string): Pred<S>;
  endsWith<S2>(this: TextReceiver, other: Expr<S2, string>): Pred<S | S2>;
  like(this: TextReceiver, pattern: string): Pred<S>;
}

/** `V` is the operand domain. `Nullable` says whether its selected cell can be absent. */
export interface Expr<S, V, Nullable extends boolean = boolean> extends Comparisons<S, V extends Date ? V | string : V, Expr<S, string>> {
  readonly [selfOf]: S;
  readonly [valueOf]: V;
  readonly [nullableOf]: Nullable;
  add(other: V): Expr<S, V, Nullable>;
  add<S2, V2 extends Comparable<V>, N extends boolean>(other: Expr<S2, V2, N>): Expr<S | S2, Mixed<V, V2>, Nullable | N>;
  sub(other: V): Expr<S, V, Nullable>;
  sub<S2, V2 extends Comparable<V>, N extends boolean>(other: Expr<S2, V2, N>): Expr<S | S2, Mixed<V, V2>, Nullable | N>;
  mul(other: V): Expr<S, V, Nullable>;
  mul<S2, V2 extends Comparable<V>, N extends boolean>(other: Expr<S2, V2, N>): Expr<S | S2, Mixed<V, V2>, Nullable | N>;
  div(other: V): Expr<S, number, Nullable>;
  div<S2, N extends boolean>(other: Expr<S2, Comparable<V>, N>): Expr<S | S2, number, Nullable | N>;
  mod(other: V): Expr<S, V extends string ? number : V, Nullable>;
  mod<S2, V2 extends Comparable<V>, N extends boolean>(other: Expr<S2, V2, N>): Expr<S | S2, V extends string ? number : Mixed<V, V2>, Nullable | N>;
}

/** Arithmetic of an Integer and a Double gives a Double, as in TypeDB. */
type Mixed<V, V2> = V extends bigint ? V2 : V;

/** The TypeDB domain of a generated attribute, including domains with the same JS type. */
export interface StepAttributeDomain<D extends string> { readonly [domainOf]: D }
type DecimalField<S> = Field<S, StepAttributeDomain<"Decimal">, string>;

/** A field: a value that may be absent, sorted on, and grouped by as attribute `A`. */
export interface Field<S, A, V, Nullable extends boolean = boolean> extends Expr<S, V, Nullable> {
  readonly [attrOf]: A;
  /** The thing owns a value of this field. */
  isPresent(): Pred<S>;
  /** Sort by this field, largest first. */
  desc(): SortKey<S>;
}

interface ManyField<S, out V> extends Comparisons<S, V, ManyField<S, string>> {
  isPresent(): Pred<S>;
}

/** A descending sort key. */
export interface SortKey<S> { readonly [selfOf]: S; readonly descending: true }

/** A role of a relation model `S` played by `P`. */
export interface RoleRef<S, P> {
  /**
   * The relation links `player` in this role. As in TypeDB, a binding of a
   * family matches when some of its models play the role: the condition
   * narrows it to those. A write takes the binding only when all of them do.
   */
  eq<M>(player: Thing<M> & ([Extract<M, P>] extends [never] ? never : unknown)): Pred<S>;
}

/** The explained program; `String(..)` is its TypeQL. */
export type Explanation = ExecutionProgramExplanation & { toString(): string };

/** Fired, it gives `T`. */
export interface Plan<T, K extends Kind> {
  readonly [out]: T;
  readonly [kindOf]: K;
  /** The statements this plan sends, without a connection. */
  explain(): Explanation;
  /**
   * The canonical bytes of each plan this statement runs, in execution
   * order, without a connection: canonical JSON, the same in every SDK for
   * the same statement and caller values. A capture build records these
   * bytes for each plan it dispatches.
   */
  planBytes(): Uint8Array[];
}

/** A step that may stand before another step in `plan(...)`. */
export interface Stage<K extends Kind> {
  readonly [kindOf]: K;
  readonly [stageMark]: true;
}

/** A TypeQL variable of model `M`. */
export interface Thing<M> { readonly [modelOf]: M }

type SortTerm<S> = Expr<S, unknown> | SortKey<S>;

/** Rows of `R`. */
export interface Rows<R, K extends Kind> extends Plan<R[], K>, Stage<K> {
  sort(...keys: SortTerm<never>[]): Rows<R, K>;
  distinct(): Rows<R, K>;
  offset(rows: number): Rows<R, K>;
  limit(rows: number): Rows<R, K>;
  /** At most one row. */
  first(): Plan<R | null, K>;
  /** Exactly one row; anything else is refused. */
  one(): Plan<R, K>;
  /** The number of rows; after a write, reads nothing back. */
  count(): Plan<bigint, K>;
}

/** Rows a read answers. */
export interface ReadRows<R> extends Rows<R, "read"> {
  sort(...keys: SortTerm<never>[]): ReadRows<R>;
  distinct(): ReadRows<R>;
  offset(rows: number): ReadRows<R>;
  limit(rows: number): ReadRows<R>;
  exists(): Plan<boolean, "read">;
  reduce: Reduce<never>;
  groupBy<const F extends GroupFields<never>>(...keys: F): Grouped<GroupKeys<F>, never>;
}

type GroupKey<F> = F extends { readonly [attrOf]: infer A } ? A : F extends Thing<infer M> ? M : never;
/** A group key: a field, or a binding to group by its things (TypeQL's `groupby $p`). */
type GroupField<S> = Field<S, unknown, unknown> | Thing<unknown>;
/** One or more group keys; `S` as for {@link Pred}. */
type GroupFields<S> = readonly [GroupField<S>, ...GroupField<S>[]];
/** One key's attribute or model, or a tuple of them for several keys. */
type GroupKeys<F extends readonly unknown[]> = F extends readonly [infer One] ? GroupKey<One> : { -readonly [I in keyof F]: GroupKey<F[I]> };
type AggOuts<A extends readonly unknown[]> = { -readonly [I in keyof A]: A[I] extends Agg<infer V, unknown> ? V : never };
type Reduce<in S> = <const A extends readonly Agg<unknown, S>[]>(...aggregates: A) => Plan<AggOuts<A>, "read">;
type GroupReduce<G, in S> = <const A extends readonly Agg<unknown, S>[]>(...aggregates: A) => Plan<[G, AggOuts<A>][], "read">;

/** Rows grouped by one or more keys; `S` as for {@link Pred}. */
export interface Grouped<G, S> {
  reduce: GroupReduce<G, S>;
}

/** One reducer's output `V`; `S` as for {@link Pred}. */
export interface Agg<V, S> { readonly [out]: V; readonly [selfOf]: S }

/** An insert or put: the models it writes, one per row, and the thing it creates. */
export interface InsertedRows<M> extends Rows<M, "write">, Thing<M> {}

// Field descriptors, one per generated field: `A` the attribute model, `I`
// what a write accepts.
/** The key field. */
export interface Key<A, I> { readonly key: A; readonly input: I }
/** A required field. */
export interface One<A, I> { readonly one: A; readonly input: I }
/** A field holding at most one value. */
export interface Opt<A, I> { readonly opt: A; readonly input: I }
/** A field holding several values. */
export interface Many<A, I> { readonly many: A; readonly input: I }
/** A role played by `P`, required when `R` is true. */
export interface Role<P, R extends boolean, Keyed = never> {
  readonly role: P;
  readonly required: R;
  readonly keyed: Keyed;
}

declare const recordOf: unique symbol;
/** A validated relation record containing only the keys of its players. */
export interface WriteRecord<M> { readonly [recordOf]: M }

type InputOf<D> = D extends { readonly input: infer I } ? I : never;
type AttrOf<D> = D extends Key<infer A, unknown> | One<infer A, unknown> | Opt<infer A, unknown> | Many<infer A, unknown> ? A : never;
type ReadValue<A> = A extends { readonly value: infer V } ? V : never;
type FieldOn<S, D> = D extends Role<infer P, boolean, unknown> ? RoleRef<S, P>
  : (D extends Many<unknown, infer V> ? ManyField<S, V> : Field<S, AttrOf<D>, ReadValue<AttrOf<D>>, D extends Opt<unknown, unknown> ? true : false>)
    & (AttrOf<D> extends StepAttributeDomain<"Boolean" | "Duration" | "Vector"> ? Record<"lt" | "le" | "gt" | "ge", never> : unknown)
    & (AttrOf<D> extends StepAttributeDomain<"Decimal" | "Duration"> ? Record<"contains" | "startsWith" | "endsWith" | "like", never> : unknown)
    & (AttrOf<D> extends StepAttributeDomain<"Integer" | "Double" | "Decimal"> ? unknown : Record<"add" | "sub" | "mul" | "div" | "mod", never>);
type Settable<F> = { [N in keyof F]: F[N] extends One<unknown, unknown> | Opt<unknown, unknown> ? N : never }[keyof F];
type Required<F> = { [N in keyof F]: F[N] extends Key<unknown, unknown> | One<unknown, unknown> | Role<unknown, true, unknown> ? N : never }[keyof F];
type Players<F> = { [N in keyof F]: F[N] extends Role<unknown, boolean, unknown> ? N : never }[keyof F];
type Literal<D> = D extends Role<infer P, boolean, infer K> ? Thing<P> | K | readonly (Thing<P> | K)[] : D extends Many<unknown, infer I> ? readonly I[] : InputOf<D>;
type Input<D> = D extends Role<infer P, boolean, infer K> ? Thing<P> | K | readonly (Thing<P> | K)[] : D extends Many<unknown, infer I> ? readonly I[] : InputOf<D> | Expr<never, InputOf<D>>;
type LiteralInput<F> = { readonly [recordOf]?: never } & { readonly [N in keyof F as N extends Required<F> ? N : never]: Literal<F[N]> }
  & { readonly [N in keyof F as N extends Required<F> ? never : N]?: Literal<F[N]> };
type AnyInput<F> = { readonly [recordOf]?: never } & { readonly [N in keyof F as N extends Required<F> ? N : never]: Input<F[N]> }
  & { readonly [N in keyof F as N extends Required<F> ? never : N]?: Input<F[N]> };
type SetInput<M, F> = { readonly [N in Settable<F>]?: InputOf<F[N]> | Expr<M, InputOf<F[N]>> | (F[N] extends Opt<unknown, unknown> ? null : never) };
type PlayerInput<F> = { readonly [N in Players<F>]?: F[N] extends Role<infer P, boolean, unknown> ? Thing<P> : never };

/** The models an insert or put of rows writes. */
export interface WrittenMany<M> extends Plan<M[], "write"> {
  /** The number of rows written instead: each statement ends in `reduce $n = count;`, and their counts add up. */
  count(): Plan<bigint, "write">;
}

type BulkWrites<M, F, S> = Extract<F[keyof F], Many<unknown, unknown>> extends never ? {
  insert(rows: readonly (LiteralInput<F> | S | WriteRecord<S>)[]): WrittenMany<M>;
  put(rows: readonly (LiteralInput<F> | S | WriteRecord<S>)[]): WrittenMany<M>;
  putExact(rows: readonly (LiteralInput<F> | S | WriteRecord<S>)[]): WrittenMany<S>;
} : {};

/** A binding returning rows of `M`; `S` is the exact model declaring its fields. */
export type Binding<M, F, S> = {
  /** Match the given model or one of its subtypes (`isa`). */
  is(model: { all(): Thing<M> }): Pred<never>;
  /** Match the given concrete type alone (`isa!`). */
  isExact(model: { exact(): Thing<M> }): Pred<never>;
  where: (...conditions: Pred<S>[]) => Binding<M, F, S>;
  sort: (...keys: SortTerm<S>[]) => Binding<M, F, S>;
  distinct(): Binding<M, F, S>;
  offset(rows: number): Binding<M, F, S>;
  limit(rows: number): Binding<M, F, S>;
  /** Write the fields once per row and return the updated models. Use null to clear an optional field. */
  set: (values: SetInput<S, F>) => Rows<M, "write">;
  /** Delete the matched things; the plan answers their models as deleted snapshots. */
  delete(): Rows<M, "write">;
  /** Add players to the matched relations. */
  link(players: PlayerInput<F>): Rows<M, "write">;
  /** Remove players from the matched relations. */
  unlink(players: PlayerInput<F>): Rows<M, "write">;
  reduce: Reduce<S>;
  groupBy: <const G extends GroupFields<S>>(...keys: G) => Grouped<GroupKeys<G>, S>;
} & Omit<ReadRows<M>, "reduce" | "groupBy"> & Thing<M> & { readonly [N in keyof F]: FieldOn<never, F[N]> };

/** A generated model's value: field references and the ways to bind it. */
export type Model<M, F, K extends keyof F | null, S, Concrete extends boolean> = { readonly [N in keyof F]: FieldOn<S, F[N]> } & {
  /** Match a stored thing by its provider IID. */
  readonly iid: {
    eq(iid: Iid): Pred<S>;
    /**
     * Match the things whose IID is one of `iids`, as TypeQL's
     * `{ $x iid A; } or { $x iid B; }`. An empty set matches nothing: the
     * statement answers no rows and is not sent.
     */
    in(iids: readonly Iid[]): Pred<S>;
  };
  /** Things of this model (or a subtype) satisfying every condition. */
  where: (...conditions: Pred<S>[]) => Binding<M, F, S>;
  /** Every thing of this model (or a subtype). */
  all(): Binding<M, F, S>;
} & (Concrete extends true ? BulkWrites<M, F, S> & {
  exact(): Binding<S, F, S>;
  /** Insert the named fields, or every field a loaded or read model of this exact type holds. */
  insert(values: AnyInput<F> | S | WriteRecord<S>): InsertedRows<M>;
  /** Match this model or a subtype, creating this model if there is no match. */
  put(values: AnyInput<F> | S | WriteRecord<S>): InsertedRows<M>;
  /** Match only this concrete type before inserting (`put ... isa!`). */
  putExact(values: AnyInput<F> | S | WriteRecord<S>): InsertedRows<S>;
} : {}) & ([K] extends [null] ? {} : {
  get(key: InputOf<F[K & keyof F]>): Binding<M, F, S>;
} & (Concrete extends true ? {
  getExact(key: InputOf<F[K & keyof F]>): Binding<S, F, S>;
} : {}));

type AnyStage = Stage<Kind>;
type KindsOf<S extends readonly unknown[]> = { [I in keyof S]: S[I] extends { readonly [kindOf]: infer K } ? K : never }[number];
type PlanOf<S extends readonly AnyStage[], L> =
  [KindsOf<[...S, L]>] extends ["read"] ? (L extends ReadRows<infer R> ? ReadRows<R> : never)
  : L extends Rows<infer R, Kind> ? Rows<R, "write">
  : never;

/** A binding wrapped by `optional`: its cell is `null` where it does not match (TypeQL `try`). */
export interface Optional<M> { readonly [optionalOf]: M }
/** A binding wrapped by `collect`: its cell is an array of matching models. */
export interface Collected<M> { readonly [collectedOf]: M }
type Column = Thing<unknown> | Optional<unknown> | Collected<unknown> | Expr<never, unknown>;
type Cell<C, Absent> = C extends Optional<infer M> ? M | null
  : C extends Collected<infer M> ? M[]
  : C extends Thing<infer M> ? M
  : C extends Expr<never, infer V, infer N> ? V | Absent | (true extends N ? null : never) : never;
type Selected<C extends readonly Column[]> = {
  -readonly [I in keyof C]: Cell<C[I], Extract<C[number], Optional<unknown>> extends never ? never : null>;
};
type Writes<C extends readonly unknown[]> = "write" extends KindsOf<C> ? true : false;

/** A connection's staging of one plan; its result comes back from the fire. */
export interface Staged<T> { readonly [out]: T }

/** The transaction a block stages plans in; nothing is sent until the block returns. */
export interface Tx<K extends Kind> { stage<T>(plan: Plan<T, K>): Staged<T> }

/** The results of a block's staged plans, in order. */
export type Results<S extends readonly Staged<unknown>[]> = { -readonly [I in keyof S]: S[I] extends Staged<infer T> ? T : never };

/** A connection that fires plans. */
export interface StepConnection {
  /** Fire a read plan in its own read transaction. */
  read<T>(plan: Plan<T, "read">): Promise<T>;
  /** Stage read plans in one read transaction; resolves to their results. */
  read<const S extends readonly Staged<unknown>[]>(block: (tx: Tx<"read">) => S): Promise<Results<S>>;
  /** Fire a plan in its own write transaction and commit. */
  write<T>(plan: Plan<T, Kind>): Promise<T>;
  /** Stage plans in one write transaction, commit; resolves to their results. */
  write<const S extends readonly Staged<unknown>[]>(block: (tx: Tx<Kind>) => S): Promise<Results<S>>;
}

// ------------------------------------------------------------- runtime

/**
 * @internal What a generated package supplies: its projection, host value
 * encoding and decoding, and model hydration from positional cells.
 */
export interface StepPackage {
  projection(): NativeProjectionHandle;
  /**
   * A host value as the native literal of plan type `kind`. A value given for
   * a field is checked as construction checks it: a compared value by its
   * domain (`"domain"`), a looked-up key also against the attribute's
   * constraints (`"attribute"`), a written value also against its
   * ownership's (`"field"`).
   */
  literal(kind: string, value: unknown, field?: { readonly spec: StepFieldSpec; readonly check: StepValueCheck }): unknown;
  /** A value cell of plan type `kind`. */
  value(kind: string, raw: unknown): unknown;
  /** An attribute model `typeKey` holding `raw`. */
  attribute(typeKey: string, raw: unknown): unknown;
  /** A model cell. */
  model(cell: readonly unknown[]): object;
  /** A complete model of `typeKey`, loaded or read, as the named fields it holds. */
  fields(value: object, typeKey: string): Readonly<Record<string, unknown>>;
  /** Resolve a player of a relation write using this package's generated key lookup. */
  player(value: object): unknown;
}

/** The generated factories and their derived handles retain the issuing package. */
export const connectionPackages = new WeakMap<object, StepPackage>();
export function bindStepPackage<C extends object>(connection: C, pkg: StepPackage | undefined): C {
  if (pkg !== undefined) connectionPackages.set(connection, pkg);
  return connection;
}

function inPackage<T extends { readonly pkg: StepPackage }>(value: T, expected: StepPackage | undefined): T {
  if (expected !== undefined && value.pkg !== expected) throw tableError("generated_token_package_mismatch");
  return value;
}

/** @internal What a value given for a field is checked against; see {@link StepPackage.literal}. */
export type StepValueCheck = "domain" | "attribute" | "field";

/** @internal One generated field. */
export interface StepFieldSpec {
  /** Attribute label. */
  readonly attribute: string;
  /** `{owner, attribute}` identity JSON of the declaring ownership, as a plan writes it. */
  readonly owns: string;
  /** `{owner, attribute}` identity JSON of the field in its own model, which a refused value names. */
  readonly field: string;
  /** Plan value type. */
  readonly kind: string;
  /** Attribute model type key, for group keys. */
  readonly attributeType: string;
}

/** @internal One generated role. */
export interface StepRoleSpec { readonly role: string }

/** @internal One generated model. */
export interface StepModelSpec {
  readonly concrete: boolean;
  readonly type: string;
  readonly key: string | null;
  readonly fields: Readonly<Record<string, StepFieldSpec>>;
  readonly roles: Readonly<Record<string, StepRoleSpec>>;
}

type Self = Pick<StepBinding, "model" | "thing"> | null;
type FieldReceiver = (self: Self) => NativeStepThing;
type Decode = (outcome: Outcome, pkg: StepPackage) => unknown;
interface Outcome { readonly kind: string; readonly value?: unknown; readonly rows?: unknown[][] }
type CellDecoder = (cell: unknown, pkg: StepPackage) => unknown;

function native(): NativeStepModule {
  return loadNative();
}

function call<T>(operation: () => T): T {
  return planNativeCall(operation);
}

const COMPARATORS = {
  eq: "equal", ne: "not_equal", lt: "less", le: "less_or_equal", gt: "greater", ge: "greater_or_equal",
  contains: "contains", startsWith: "starts_with", endsWith: "ends_with", like: "like",
} as const;

class StepPred {
  declare readonly [selfOf]: unknown;
  constructor(readonly pkg: StepPackage, readonly lower: (self: Self) => NativeStepCondition) {}
  and(other: StepPred): StepPred {
    return new StepPred(this.pkg, (self) => call(() => native().NodeStepCondition.all([this.lower(self), inPackage(other, this.pkg).lower(self)])));
  }
  or(other: StepPred): StepPred {
    return new StepPred(this.pkg, (self) => call(() => native().NodeStepCondition.any([this.lower(self), inPackage(other, this.pkg).lower(self)])));
  }
  not(): StepPred {
    return new StepPred(this.pkg, (self) => call(() => this.lower(self).not()));
  }
}

/**
 * An expression's native value, or a host value of plan type `kind` as a
 * literal, checked now (for `field` as the package checks a field's value).
 */
function operand(
  pkg: StepPackage, kind: string, value: unknown, field?: { readonly spec: StepFieldSpec; readonly check: StepValueCheck },
): (self: Self) => NativeStepValue {
  if (value instanceof StepExpr) {
    const expr = inPackage(value, pkg);
    return (self) => expr.lower(self);
  }
  const literal = pkg.literal(kind, value, field);
  const lowered = call(() => native().NodeStepValue.literal(kind, literal));
  return () => lowered;
}

class StepExpr {
  declare readonly [selfOf]: unknown;
  declare readonly [valueOf]: unknown;
  constructor(
    readonly pkg: StepPackage,
    readonly kind: string,
    readonly lower: (self: Self) => NativeStepValue,
  ) {}

  compare(comparator: string, other: unknown): StepPred {
    const field = this instanceof StepField ? { spec: this.spec, check: "domain" as const } : undefined;
    const right = operand(this.pkg, this.kind, other, field);
    return new StepPred(this.pkg, (self) => call(() => this.lower(self).compare(comparator, right(self))));
  }

  arith(op: string, other: unknown): StepExpr {
    const kind = op === "div" || (op === "mod" && this.kind !== "integer") ? "double" : this.kind;
    const right = operand(this.pkg, this.kind, other);
    return new StepExpr(this.pkg, kind, (self) =>
      call(() => native().NodeStepValue.arith(op, this.lower(self), right(self))));
  }
}
for (const [name, comparator] of Object.entries(COMPARATORS)) {
  Object.defineProperty(StepExpr.prototype, name, {
    value(this: StepExpr, other: unknown) { return this.compare(comparator, other); },
  });
}
for (const op of ["add", "sub", "mul", "div", "mod"]) {
  Object.defineProperty(StepExpr.prototype, op, {
    value(this: StepExpr, other: unknown) { return this.arith(op, other); },
  });
}

class StepField extends StepExpr {
  declare readonly [attrOf]: unknown;
  constructor(
    pkg: StepPackage,
    readonly spec: StepFieldSpec,
    readonly receiver: FieldReceiver,
  ) {
    super(pkg, spec.kind, (self) => call(() => receiver(self).field(spec.attribute)));
  }
  toString(): string {
    const { owner, attribute } = JSON.parse(this.spec.owns) as { owner: { label: string }; attribute: string };
    return `<plan field ${owner.label}.${attribute}>`;
  }
  isPresent(): StepPred {
    return new StepPred(this.pkg, (self) => call(() => this.receiver(self).has(this.spec.attribute)));
  }
  desc(): StepSortKey {
    return new StepSortKey(this, "descending");
  }
}

class StepSortKey {
  declare readonly [selfOf]: unknown;
  readonly descending = true as const;
  constructor(readonly expr: StepExpr, readonly direction: string) {}
}

class StepRole {
  constructor(
    readonly pkg: StepPackage, readonly role: string, readonly receiver: FieldReceiver, readonly owner: StepModel,
  ) {}
  eq(player: { readonly thing: NativeStepThing }): StepPred {
    return new StepPred(this.pkg, (self) => call(() => this.receiver(self).links(this.role, thingOf(player, this.pkg))));
  }
}

function isThing(value: unknown): value is StepBinding | StepInsertedRows {
  return value instanceof StepBinding || value instanceof StepInsertedRows;
}

function thingOf(value: unknown, pkg: StepPackage): NativeStepThing {
  if (isThing(value)) return inPackage(value, pkg).thing;
  throw new TypeError("expected a model binding or insert");
}

/** @internal A generated schema function with thing or scalar operands. */
export function stepFunction<V>(
  pkg: StepPackage, name: string, kind: string, args: readonly (readonly [string | null, unknown])[],
): Expr<never, V, true> {
  const lowered = args.map(([domain, value]) => domain === null ? null : operand(pkg, domain, value));
  return new StepExpr(pkg, kind, (self) => call(() => {
    const values = args.map(([, value], index) => {
      const lower = lowered[index];
      return lower ? lower(self) : native().NodeStepValue.thing(thingOf(value, pkg));
    });
    return native().NodeStepValue.function(name, values);
  })) as unknown as Expr<never, V, true>;
}

/** The program a plan builds, once. */
const programs = new WeakMap<object, NativeStepProgram>();

/** A plan: how to build its native step, what it fires as, and how its outcome decodes. */
class StepPlan {
  declare readonly [out]: unknown;
  declare readonly [kindOf]: Kind;
  declare readonly [stageMark]: true;
  constructor(
    readonly pkg: StepPackage,
    readonly build: () => NativeStep,
    readonly decode: Decode,
    readonly expected: string,
  ) {}

  /** @internal Built within the query limits a connection was given; the default build is kept. */
  program(limits: NativeQueryLimits | null = null): NativeStepProgram {
    let program = limits === null ? programs.get(this) : undefined;
    if (program === undefined) {
      const step = this.build();
      program = call(() => native().NodeStepProgram.withProjection(this.pkg.projection(), step, limits));
      const result = JSON.parse(program.resultJson()) as { kind: string };
      if (result.kind !== this.expected) {
        throw tableError("internal_failure", `the plan answers ${result.kind}, typed as ${this.expected}`);
      }
      if (limits === null) programs.set(this, program);
    }
    return program;
  }

  explain(): Explanation {
    const program = this.program();
    const explanation = JSON.parse(call(() => program.explainJson())) as ExecutionProgramExplanation;
    // Not enumerable: the explanation stays equal to the traced program.
    Object.defineProperty(explanation, "toString", { value: () => call(() => program.explainText()) });
    return Object.freeze(explanation) as Explanation;
  }

  planBytes(): Uint8Array[] {
    const program = this.program();
    return call(() => program.planBytes());
  }
}

function rows(columns: readonly CellDecoder[], tuple: boolean): Decode {
  return (outcome, pkg) => (outcome.rows ?? []).map((row) =>
    tuple ? columns.map((decode, index) => decode(row[index], pkg)) : columns[0]!(row[0], pkg));
}

function narrowed(decode: Decode, narrow: "first" | "one"): Decode {
  return (outcome, pkg) => {
    const decoded = decode(outcome, pkg) as unknown[];
    return narrow === "first" ? decoded[0] ?? null : decoded[0];
  };
}

const counted: Decode = (outcome) => BigInt(outcome.value as number);
const existed: Decode = (outcome) => outcome.value as boolean;

const modelCell: CellDecoder = (cell, pkg) => pkg.model(cell as unknown[]);
const optionalModelCell: CellDecoder = (cell, pkg) => (cell === null ? null : pkg.model(cell as unknown[]));
const collectedModelCell: CellDecoder = (cell, pkg) => (cell as unknown[][]).map((member) => pkg.model(member));
const valueCell = (kind: string): CellDecoder => (cell, pkg) => (cell === null ? null : pkg.value(kind, cell));

/** Rows: a binding, a selection or written models. */
class StepRows extends StepPlan {
  constructor(
    pkg: StepPackage,
    build: () => NativeStep,
    readonly columns: readonly CellDecoder[],
    readonly tuple: boolean,
  ) {
    super(pkg, build, rows(columns, tuple), "rows");
  }

  protected window(apply: (step: NativeStep) => NativeStep): StepRows {
    return new StepRows(this.pkg, () => apply(this.build()), this.columns, this.tuple);
  }
  /** The thing a class field in a reducer means: a binding's own. */
  protected receiver(): Self { return null; }
  sort(...keys: readonly (StepExpr | StepSortKey)[]): StepRows {
    return this.window((step) => sorted(step, keys, this.receiver(), this.pkg));
  }
  distinct(): StepRows { return this.window((step) => call(() => step.distinct())); }
  offset(rows: number): StepRows { return this.window((step) => call(() => step.offset(rows))); }
  limit(rows: number): StepRows { return this.window((step) => call(() => step.limit(rows))); }
  first(): StepPlan {
    return new StepPlan(this.pkg, () => call(() => this.build().first()), narrowed(this.decode, "first"), "optional");
  }
  one(): StepPlan {
    return new StepPlan(this.pkg, () => call(() => this.build().one()), narrowed(this.decode, "one"), "one");
  }
  count(): StepPlan {
    return new StepPlan(this.pkg, () => call(() => this.build().count()), counted, "count");
  }
  exists(): StepPlan {
    return new StepPlan(this.pkg, () => call(() => this.build().exists()), existed, "exists");
  }
  reduce(...aggregates: readonly StepAgg[]): StepPlan {
    return new StepPlan(
      this.pkg,
      () => reduced(this.build(), [], aggregates, this.receiver(), this.pkg),
      (outcome, pkg) => decodeValues(outcome.rows?.[0] ?? [], aggregates, pkg),
      "values",
    );
  }
  /**
   * Group by one key or by several, keyed by a tuple of them. A field key
   * answers its attribute; a binding key groups by its things and answers
   * their models.
   */
  groupBy(...keys: readonly (StepField | StepBinding | StepInsertedRows)[]): { reduce(...aggregates: readonly StepAgg[]): StepPlan } {
    const group = (row: readonly unknown[], pkg: StepPackage) => {
      const values = keys.map((key, index) => (row[index] === null ? null
        : isThing(key) ? modelCell(row[index], pkg) : pkg.attribute(key.spec.attributeType, row[index])));
      return keys.length === 1 ? values[0] : values;
    };
    return {
      reduce: (...aggregates: readonly StepAgg[]) => new StepPlan(
        this.pkg,
        () => reduced(this.build(), keys, aggregates, this.receiver(), this.pkg),
        (outcome, pkg) => (outcome.rows ?? []).map((row) => [
          group(row, pkg),
          decodeValues(row.slice(keys.length), aggregates, pkg),
        ]),
        // TypeDB answers a group keyed by a thing as rows of models.
        keys.some(isThing) ? "rows" : "values",
      ),
    };
  }
}

function sorted(step: NativeStep, keys: readonly (StepExpr | StepSortKey)[], self: Self, pkg: StepPackage): NativeStep {
  const values = keys.map((key) => inPackage(key instanceof StepSortKey ? key.expr : key, pkg).lower(self));
  const directions = keys.map((key) => (key instanceof StepSortKey ? key.direction : "ascending"));
  return call(() => step.sort(values, directions));
}

function reduced(
  step: NativeStep, groups: readonly (StepExpr | StepBinding | StepInsertedRows)[], aggregates: readonly StepAgg[], self: Self, pkg: StepPackage,
): NativeStep {
  return call(() => step.reduce(
    groups.map((group) => isThing(group) ? native().NodeStepValue.thing(thingOf(group, pkg)) : inPackage(group, pkg).lower(self)),
    aggregates.map((aggregate) => aggregate.reducer),
    aggregates.map((aggregate) => aggregate.input === null ? null : inPackage(aggregate.input, pkg).lower(self)),
  ));
}

function decodeValues(row: readonly unknown[], aggregates: readonly StepAgg[], pkg: StepPackage): unknown[] {
  return aggregates.map((aggregate, index) => aggregate.decode(row[index] ?? null, pkg));
}

/** A reducer and how its output decodes. */
class StepAgg {
  declare readonly [out]: unknown;
  declare readonly [selfOf]: unknown;
  constructor(
    readonly reducer: string,
    readonly input: StepExpr | null,
    readonly decode: CellDecoder,
  ) {}
}

const numberCell: CellDecoder = (cell) => (cell === null ? null : cell === "-0" ? -0 : Number(cell));

/** The number of rows. */
export function count(): Agg<bigint, never> {
  return new StepAgg("count", null, (cell) => BigInt(cell as string)) as unknown as Agg<bigint, never>;
}
/** The sum of a numeric value; 0 over no rows. */
export function sum<S>(value: DecimalField<S>): Agg<string, S>;
export function sum<S, V extends bigint | number>(value: Expr<S, V>): Agg<V, S>;
export function sum<S, V>(value: Expr<S, V>): Agg<V, S> {
  const expr = value as unknown as StepExpr;
  return new StepAgg("sum", expr, valueCell(expr.kind)) as unknown as Agg<V, S>;
}
/** The smallest value; `null` over no rows. */
export function min<S, V>(value: Expr<S, V>): Agg<V | null, S> {
  const expr = value as unknown as StepExpr;
  return new StepAgg("min", expr, valueCell(expr.kind)) as unknown as Agg<V | null, S>;
}
/** The largest value; `null` over no rows. */
export function max<S, V>(value: Expr<S, V>): Agg<V | null, S> {
  const expr = value as unknown as StepExpr;
  return new StepAgg("max", expr, valueCell(expr.kind)) as unknown as Agg<V | null, S>;
}
/** The mean; `null` over no rows. */
export function mean<S>(value: Expr<S, bigint | number> | DecimalField<S>): Agg<number | null, S> {
  return new StepAgg("mean", value as unknown as StepExpr, numberCell) as unknown as Agg<number | null, S>;
}
/** The median; `null` over no rows. */
export function median<S>(value: Expr<S, bigint | number>): Agg<number | null, S> {
  return new StepAgg("median", value as unknown as StepExpr, numberCell) as unknown as Agg<number | null, S>;
}
/** The sample standard deviation; `null` over fewer than two rows. */
export function std<S>(value: Expr<S, bigint | number>): Agg<number | null, S> {
  return new StepAgg("std", value as unknown as StepExpr, numberCell) as unknown as Agg<number | null, S>;
}

/** A matched binding. */
class StepBinding extends StepRows {
  constructor(
    readonly model: StepModel,
    readonly thing: NativeStepThing,
    readonly windows: readonly ((step: NativeStep) => NativeStep)[] = [],
  ) {
    super(model.pkg, () => windows.reduce((step, apply) => apply(step), call(() => thing.step())), [modelCell], false);
  }

  toString(): string {
    return `<binding ${this.model.label}>`;
  }

  is(model: object): StepPred {
    return this.typeTest(model, true);
  }

  isExact(model: object): StepPred {
    return this.typeTest(model, false);
  }

  private typeTest(model: object, subtypes: boolean): StepPred {
    const target = stepModels.get(model);
    if (target === undefined) throw new TypeError("a type test requires a generated model");
    const { spec } = inPackage(target, this.pkg);
    return new StepPred(this.pkg, () => call(() => this.thing.is(spec.type, subtypes)));
  }

  where(...conditions: readonly StepPred[]): StepBinding {
    const self = { model: this.model, thing: this.thing };
    for (const condition of conditions) {
      const lowered = inPackage(condition, this.pkg).lower(self);
      self.thing = call(() => self.thing.and(lowered));
    }
    return this.model.binding(self.thing, this.windows);
  }

  protected override window(apply: (step: NativeStep) => NativeStep): StepBinding {
    return this.model.binding(this.thing, [...this.windows, apply]);
  }
  protected override receiver(): Self { return this; }
  override distinct(): StepBinding { return this.window((step) => call(() => step.distinct())); }
  override offset(rows: number): StepBinding { return this.window((step) => call(() => step.offset(rows))); }
  override limit(rows: number): StepBinding { return this.window((step) => call(() => step.limit(rows))); }

  /** The written models' rows. */
  private written(write: (step: NativeStep) => NativeStep): StepRows {
    return new StepRows(this.pkg, () => write(this.build()), [modelCell], false);
  }

  set(values: InputRow): StepRows {
    const owns: string[] = [];
    const clears: string[] = [];
    const lowered: ((self: Self) => NativeStepValue)[] = [];
    for (const [name, value] of fieldEntries(values)) {
      if (value === undefined) continue;
      const spec = this.model.field(name);
      if (value === null) {
        clears.push(spec.owns);
        continue;
      }
      owns.push(spec.owns);
      lowered.push(operand(this.pkg, spec.kind, value, { spec, check: "field" }));
    }
    return this.written((step) => {
      const fields = lowered.map((lower) => lower(this));
      // An empty set is still a write stage.
      const updated = fields.length || !clears.length ? call(() => step.set(this.thing, owns, fields)) : step;
      return clears.length ? call(() => updated.unset(this.pkg.projection(), this.thing, clears)) : updated;
    });
  }

  delete(): StepRows {
    return this.written((step) => call(() => step.delete(this.thing)));
  }

  private players(players: Readonly<Record<string, unknown>>, unlink: boolean): StepRows {
    const entries = Object.entries(players).filter(([, player]) => player !== undefined);
    return this.written((step) => entries.reduce(
      (current, [name, player]) => call(() => current.link(this.thing, this.model.role(name).role, thingOf(player, this.pkg), unlink)),
      step,
    ));
  }
  link(players: Readonly<Record<string, unknown>>): StepRows { return this.players(players, false); }
  unlink(players: Readonly<Record<string, unknown>>): StepRows { return this.players(players, true); }
}

function requiresLoadedModel(): never {
  throw tableError("step_binding_requires_loaded_model");
}

for (const prototype of [StepBinding.prototype, StepField.prototype]) {
  Object.defineProperties(prototype, {
    [Symbol.toPrimitive]: {
      value(this: StepBinding | StepField, hint: string) {
        return hint === "number" ? requiresLoadedModel() : this.toString();
      },
    },
    toJSON: { value: requiresLoadedModel },
  });
}

/** An insert or put of rows: their models, or with `count` their number. */
class StepWrittenMany extends StepPlan {
  constructor(pkg: StepPackage, step: NativeStep) {
    super(pkg, () => step, rows([modelCell], false), "rows");
  }
  count(): StepPlan {
    return new StepPlan(this.pkg, () => call(() => this.build().count()), counted, "count");
  }
}

/** An insert or put keeps its thing as a column and answers rows. */
class StepInsertedRows extends StepRows {
  constructor(pkg: StepPackage, step: NativeStep, readonly thing: NativeStepThing) {
    super(pkg, () => step, [modelCell], false);
  }
}

type InputRow = Readonly<Record<string, unknown>>;

function fieldEntries(row: InputRow): [string, unknown][] {
  const prototype: unknown = Object.getPrototypeOf(row);
  if (prototype !== Object.prototype && prototype !== null) {
    throw new TypeError("step fields must be a plain object");
  }
  return Object.entries(row);
}

/** A generated model's runtime. */
class StepModel {
  readonly fieldNames: ReadonlySet<string>;
  readonly bindingClass: new (model: StepModel, thing: NativeStepThing, windows: readonly ((step: NativeStep) => NativeStep)[]) => StepBinding;

  constructor(readonly pkg: StepPackage, readonly spec: StepModelSpec) {
    this.fieldNames = new Set(Object.keys(spec.fields));
    const model = this;
    // A binding's fields and roles read that binding.
    const Bound = class extends StepBinding {};
    for (const [name, field] of Object.entries(spec.fields)) {
      Object.defineProperty(Bound.prototype, name, {
        get(this: StepBinding) { return new StepField(pkg, field, () => this.thing); },
      });
    }
    for (const [name, role] of Object.entries(spec.roles)) {
      Object.defineProperty(Bound.prototype, name, {
        get(this: StepBinding) { return new StepRole(pkg, role.role, () => this.thing, model); },
      });
    }
    this.bindingClass = Bound;
  }

  get label(): string { return (JSON.parse(this.spec.type) as { label: string }).label; }

  receiver(name: string): FieldReceiver {
    return (self) => {
      if (self === null) throw tableError("query_plan_step_value_unbound", "a class field needs a receiving binding");
      if (self.model !== this) {
        const owner = this.label;
        throw new TypeError(`${owner}.${name} cannot be used on a ${self.model.label} binding. Bind ${owner} instead.`);
      }
      return self.thing;
    };
  }

  field(name: string): StepFieldSpec {
    const field = this.spec.fields[name];
    if (field === undefined) throw new TypeError(`the model has no field ${name}`);
    return field;
  }

  role(name: string): StepRoleSpec {
    const role = this.spec.roles[name];
    if (role === undefined) throw new TypeError(`the model has no role ${name}`);
    return role;
  }

  binding(thing: NativeStepThing, windows: readonly ((step: NativeStep) => NativeStep)[] = []): StepBinding {
    return new this.bindingClass(this, thing, windows);
  }

  matching(conditions: readonly StepPred[]): StepBinding {
    return this.binding(call(() => native().NodeStepThing.subtypes(this.spec.type))).where(...conditions);
  }

  get(key: unknown, exact = false): StepBinding {
    const name = this.spec.key;
    if (name === null) throw tableError("internal_failure", "get is only defined on a model with one key");
    const field = this.field(name);
    const value = operand(this.pkg, field.kind, key, { spec: field, check: "attribute" })(null);
    return this.binding(call(() => native().NodeStepThing.get(this.spec.type, field.attribute, value, exact)));
  }

  private input(values: InputRow) {
    const owns: string[] = [];
    const fieldValues: NativeStepValue[] = [];
    const roles: string[] = [];
    const things: NativeStepThing[] = [];
    // A field read from a binding; a row of a rows write takes literals.
    let matched = false;
    // A model writes the fields it holds, as if they were named.
    const entries = "__typebridgeModel" in values
      ? Object.entries(this.pkg.fields(values, this.spec.type))
      : fieldEntries(values);
    const named = new Map<string, unknown>();
    for (const [name, value] of entries) {
      if (value === undefined) continue;
      if (!Object.hasOwn(this.spec.roles, name)) this.field(name);
      named.set(name, value);
    }
    // Fields and players follow the schema, not the object's key order, so
    // one statement has one plan in every SDK.
    for (const [name, field] of Object.entries(this.spec.fields)) {
      if (!named.has(name)) continue;
      const value = named.get(name);
      // Only a non-empty array of arrays holds several vectors. The core
      // must see `[]` as one empty vector so it can reject it.
      const vector = field.kind.startsWith("vector(");
      const many = Array.isArray(value) && (!vector || (value.length > 0 && value.every(Array.isArray)));
      for (const item of many ? value : [value]) {
        if (item instanceof StepExpr) matched = true;
        owns.push(field.owns);
        fieldValues.push(operand(this.pkg, field.kind, item, { spec: field, check: "field" })(null));
      }
    }
    // A role given several players links each of them, as TypeQL's
    // `links (participant: $a, participant: $d)`.
    for (const name of Object.keys(this.spec.roles)) {
      if (!named.has(name)) continue;
      const players = named.get(name);
      for (const player of Array.isArray(players) ? players : [players]) {
        roles.push(this.role(name).role);
        const input = typeof player === "object" && player !== null && "__typebridgeModel" in player
          ? this.pkg.player(player) : player;
        things.push(thingOf(input, this.pkg));
      }
    }
    return { owns, fieldValues, roles, things, matched };
  }

  create(values: InputRow | InputRow[], verb: "insert" | "put" | "putExact"): StepPlan {
    const module = native();
    if (Array.isArray(values)) {
      const owns: string[][] = [];
      const literals: NativeStepValue[][] = [];
      const roles: string[][] = [];
      const players: NativeStepThing[][] = [];
      for (const row of values) {
        const input = this.input(row);
        if (input.matched) throw tableError("query_plan_step_rows_literal", "insert and put rows hold literal fields only");
        owns.push(input.owns);
        literals.push(input.fieldValues);
        roles.push(input.roles);
        players.push(input.things);
      }
      const step = call(() => verb === "insert"
        ? module.stepInsertMany(this.spec.type, owns, literals, roles, players)
        : module.stepPutMany(this.spec.type, owns, literals, roles, players, verb === "putExact"));
      return new StepWrittenMany(this.pkg, step);
    }
    const { owns, fieldValues, roles, things } = this.input(values);
    const created = call(() => verb === "insert"
      ? module.stepInsert(this.spec.type, owns, fieldValues, roles, things)
      : module.stepPut(this.spec.type, owns, fieldValues, roles, things, verb === "putExact"));
    return new StepInsertedRows(this.pkg, created.step, created.thing);
  }
}

/** The runtime of each generated model value. */
const stepModels = new WeakMap<object, StepModel>();

/**
 * @internal Define a generated model's value from its package and spec. The
 * generated package calls this once per model.
 */
export function defineModel<M, F, K extends keyof F | null, S, Concrete extends boolean>(
  pkg: StepPackage, spec: StepModelSpec, members: Readonly<Record<string, unknown>> = {},
): Model<M, F, K, S, Concrete> {
  const model = new StepModel(pkg, spec);
  const iidReceiver = model.receiver("iid");
  const pin = (self: Self, value: Iid) => {
    if (!(value instanceof Iid)) throw new TypeError("IID arguments require Iid values");
    const literal = native().NodeStepValue.literal("string", value.toString());
    return iidReceiver(self).iid().compare("equal", literal);
  };
  const value: Record<string, unknown> = {
    ...members,
    iid: Object.freeze({
      eq(value: Iid): StepPred {
        if (!(value instanceof Iid)) throw new TypeError("IID arguments require Iid values");
        return new StepPred(pkg, (self) => call(() => pin(self, value)));
      },
      in(values: readonly Iid[]): StepPred {
        if (!values.every((value) => value instanceof Iid)) throw new TypeError("IID arguments require Iid values");
        return new StepPred(pkg, (self) => call(() => native().NodeStepCondition.any(values.map((value) => pin(self, value)))));
      },
    }),
    where: (...conditions: StepPred[]) => model.matching(conditions),
    all: () => model.matching([]),
  };
  if (spec.concrete) {
    value["exact"] = () => model.binding(call(() => native().NodeStepThing.exact(spec.type)));
    for (const verb of ["insert", "put", "putExact"] as const) {
      value[verb] = (values: InputRow | InputRow[]) => model.create(values, verb);
    }
    if (spec.key !== null) value["getExact"] = (key: unknown) => model.get(key, true);
  }
  if (spec.key !== null) value["get"] = (key: unknown) => model.get(key);
  for (const [name, field] of Object.entries(spec.fields)) value[name] = new StepField(pkg, field, model.receiver(name));
  for (const [name, role] of Object.entries(spec.roles)) value[name] = new StepRole(pkg, role.role, model.receiver(name), model);
  const frozen = Object.freeze(value);
  stepModels.set(frozen, model);
  return frozen as unknown as Model<M, F, K, S, Concrete>;
}

function stageOf(value: unknown): StepPlan {
  if (value instanceof StepPlan) return value;
  throw new TypeError("plan(...) and tx.stage(...) take steps");
}

/** Join `steps` into one statement: they run in order, and the last one is the result. */
export function plan<const S extends readonly AnyStage[], L extends Rows<unknown, Kind>>(...steps: [...S, L]): PlanOf<S, L>;
export function plan(...steps: readonly unknown[]): unknown {
  const plans = steps.map(stageOf);
  const last = plans.at(-1);
  if (last === undefined) throw new TypeError("plan(...) needs a step");
  const build = () => {
    const built = plans.map((step) => inPackage(step, last.pkg).build());
    return call(() => native().stepPlan(built));
  };
  if (last instanceof StepRows) return new StepRows(last.pkg, build, last.columns, last.tuple);
  throw new TypeError("plan(...) ends with rows; take .count() or .first() from the plan it returns");
}

class StepModelColumn {
  readonly binding: StepBinding;
  constructor(readonly kind: "optional" | "collect", binding: unknown) {
    if (!(binding instanceof StepBinding)) throw new TypeError(`${kind}(...) takes a binding`);
    this.binding = binding;
  }
}

/** TypeQL `try`: the row is kept, with a `null` cell, where `binding` does not match. */
export function optional<M>(binding: Thing<M> & ReadRows<M>): Optional<M> {
  return new StepModelColumn("optional", binding) as unknown as Optional<M>;
}

/**
 * `target` is reachable from `source` in `minimum..maximum` hops of
 * `relation`, each hop from its `from` player to its `to` player: TypeQL's
 * disjunction of hop chains, one branch per length. State it on `target`,
 * as `target.where(reachable(...))`. Both roles belong to `relation`. The
 * core refuses a reversed range and a depth past its ceiling.
 */
export function reachable<S>(
  source: Thing<unknown>,
  target: Thing<unknown>,
  relation: { readonly where: (...conditions: Pred<S>[]) => unknown },
  from: RoleRef<NoInfer<S>, unknown>,
  to: RoleRef<NoInfer<S>, unknown>,
  hops: { readonly minimum: number; readonly maximum: number },
): Pred<never> {
  const owner = stepModels.get(relation as object);
  if (owner === undefined || !(from instanceof StepRole) || !(to instanceof StepRole) || from.owner !== owner || to.owner !== owner) {
    throw tableError("reachable_role_owner_mismatch");
  }
  const pkg = owner.pkg;
  const [start, end] = [thingOf(source, pkg), thingOf(target, pkg)];
  return new StepPred(pkg, () => call(() => native().NodeStepCondition.reachable(
    start, end, owner.spec.type, from.role, to.role, hops.minimum, hops.maximum,
  ))) as unknown as Pred<never>;
}

/** Gather each row's related models in IID order. A row with no matches gets an empty array. */
export function collect<M>(binding: Thing<M> & ReadRows<M>): Collected<M> {
  return new StepModelColumn("collect", binding) as unknown as Collected<M>;
}

type ColumnValue = StepBinding | StepInsertedRows | StepModelColumn | StepExpr;

function columnsOf(columns: readonly unknown[]): { kinds: string[]; things: (NativeStepThing | null)[]; values: (NativeStepValue | null)[]; decoders: CellDecoder[]; pkg: StepPackage } {
  let pkg: StepPackage | undefined;
  const kinds: string[] = [];
  const things: (NativeStepThing | null)[] = [];
  const values: (NativeStepValue | null)[] = [];
  const decoders: CellDecoder[] = [];
  for (const column of columns as readonly ColumnValue[]) {
    const source = column instanceof StepModelColumn ? column.binding : column;
    if (!(source instanceof StepExpr) && !isThing(source)) {
      throw new TypeError("a column is a binding, optional(binding), collect(binding) or a value");
    }
    pkg = inPackage(source, pkg).pkg;
    if (source instanceof StepExpr) {
      kinds.push("value"); things.push(null); values.push(source.lower(null));
      decoders.push(valueCell(source.kind));
    } else {
      const kind = column instanceof StepModelColumn ? column.kind : "model";
      kinds.push(kind); things.push(source.thing); values.push(null);
      decoders.push(kind === "model" ? modelCell : kind === "collect" ? collectedModelCell : optionalModelCell);
    }
  }
  if (pkg === undefined) throw new TypeError("select(...) needs a column");
  return { kinds, things, values, decoders, pkg };
}

/** Select the columns as the result: a tuple per row. */
export function select<const C extends readonly Column[]>(...columns: C): Writes<C> extends true ? Rows<Selected<C>, "write"> : ReadRows<Selected<C>>;
export function select(...columns: readonly unknown[]): unknown {
  const { kinds, things, values, decoders, pkg } = columnsOf(columns);
  return new StepRows(pkg, () => call(() => native().stepSelect(kinds, things, values)), decoders, true);
}

/** As `select`, for two bindings nothing connects: every pair of their matches; may stand before another step. */
export function cross<A, B>(left: Thing<A> & ReadRows<A>, right: Thing<B> & ReadRows<B>): ReadRows<[A, B]>;
export function cross(left: unknown, right: unknown): unknown {
  const pair = columnsOf([left, right]);
  return new StepRows(pair.pkg, () => call(() => native().stepCross(pair.things[0]!, pair.things[1]!)), pair.decoders, true);
}

// --------------------------------------------------------------- firing

class StagedPlan {
  declare readonly [out]: unknown;
  constructor(readonly plan: StepPlan) {}
}

/**
 * @internal Fire a plan or synchronous block on an owned or borrowed transaction.
 */
export async function fireSteps(
  connection: ((kind: Kind) => StagedTransaction | Promise<StagedTransaction>) | NativeTransactionContext,
  kind: Kind,
  target: unknown,
  pkg: StepPackage | undefined,
  limits: NativeQueryLimits | null,
): Promise<unknown> {
  const block = typeof target === "function";
  // Every staged plan fires, in staging order; a block returns the ones
  // whose results it wants.
  const staged: StagedPlan[] = [];
  let returned: readonly StagedPlan[];
  if (block) {
    let open: StagedPlan[] | undefined = staged;
    let value: unknown;
    try {
      value = target({
        stage(step: unknown) {
          if (!open) throw tableError("transaction_closed", "tx.stage is only available inside its transaction block");
          const plan = new StagedPlan(stageOf(step));
          open.push(plan);
          return plan;
        },
      });
    } finally {
      open = undefined;
    }
    if (!Array.isArray(value) || !value.every((entry) => staged.includes(entry as StagedPlan))) {
      const message = "a transaction block returns an array of the plans it staged";
      if (isPromise(value)) {
        try {
          await value;
        } catch (cause) {
          throw new TypeError(message, { cause });
        }
      }
      throw new TypeError(message);
    }
    returned = value.slice();
  } else {
    staged.push(new StagedPlan(stageOf(target)));
    returned = staged;
  }
  const programs = staged.map((entry) => inPackage(entry.plan, pkg).program(limits));
  function results(outcomeAt: (index: number) => string): unknown {
    const values = returned.map((entry) => {
      const outcome = JSON.parse(outcomeAt(staged.indexOf(entry))) as Outcome;
      return entry.plan.decode(outcome, entry.plan.pkg);
    });
    return block ? values : values[0];
  }
  if (typeof connection !== "function") {
    const outcomes: string[] = [];
    for (const program of programs) {
      outcomes.push(await planNativePromise(call(() => program.executeBorrowed(connection, kind === "read"))));
    }
    return results(index => outcomes[index]!);
  }
  const transaction = await connection(kind);
  try {
    const pending = programs.map((program) => call(() => program.stage(transaction.nativeHandle())));
    await transaction.commit();
    return results(index => call(() => pending[index]!.outcomeJson()));
  } finally {
    transaction.close();
  }
}

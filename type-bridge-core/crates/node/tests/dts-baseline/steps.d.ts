import { Iid, type NativeTransactionContext } from "./index.js";
import type { NativeQueryLimits } from "./internal/native.js";
import type { ExecutionProgramExplanation } from "./explanation.js";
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
export interface StepAttributeDomain<D extends string> {
    readonly [domainOf]: D;
}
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
export interface SortKey<S> {
    readonly [selfOf]: S;
    readonly descending: true;
}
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
export type Explanation = ExecutionProgramExplanation & {
    toString(): string;
};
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
export interface Thing<M> {
    readonly [modelOf]: M;
}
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
type GroupKey<F> = F extends {
    readonly [attrOf]: infer A;
} ? A : F extends Thing<infer M> ? M : never;
/** A group key: a field, or a binding to group by its things (TypeQL's `groupby $p`). */
type GroupField<S> = Field<S, unknown, unknown> | Thing<unknown>;
/** One or more group keys; `S` as for {@link Pred}. */
type GroupFields<S> = readonly [GroupField<S>, ...GroupField<S>[]];
/** One key's attribute or model, or a tuple of them for several keys. */
type GroupKeys<F extends readonly unknown[]> = F extends readonly [infer One] ? GroupKey<One> : {
    -readonly [I in keyof F]: GroupKey<F[I]>;
};
type AggOuts<A extends readonly unknown[]> = {
    -readonly [I in keyof A]: A[I] extends Agg<infer V, unknown> ? V : never;
};
type Reduce<in S> = <const A extends readonly Agg<unknown, S>[]>(...aggregates: A) => Plan<AggOuts<A>, "read">;
type GroupReduce<G, in S> = <const A extends readonly Agg<unknown, S>[]>(...aggregates: A) => Plan<[G, AggOuts<A>][], "read">;
/** Rows grouped by one or more keys; `S` as for {@link Pred}. */
export interface Grouped<G, S> {
    reduce: GroupReduce<G, S>;
}
/** One reducer's output `V`; `S` as for {@link Pred}. */
export interface Agg<V, S> {
    readonly [out]: V;
    readonly [selfOf]: S;
}
/** An insert or put: the models it writes, one per row, and the thing it creates. */
export interface InsertedRows<M> extends Rows<M, "write">, Thing<M> {
}
/** The key field. */
export interface Key<A, I> {
    readonly key: A;
    readonly input: I;
}
/** A required field. */
export interface One<A, I> {
    readonly one: A;
    readonly input: I;
}
/** A field holding at most one value. */
export interface Opt<A, I> {
    readonly opt: A;
    readonly input: I;
}
/** A field holding several values. */
export interface Many<A, I> {
    readonly many: A;
    readonly input: I;
}
/** A role played by `P`, required when `R` is true. */
export interface Role<P, R extends boolean, Keyed = never> {
    readonly role: P;
    readonly required: R;
    readonly keyed: Keyed;
}
declare const recordOf: unique symbol;
/** A validated relation record containing only the keys of its players. */
export interface WriteRecord<M> {
    readonly [recordOf]: M;
}
type InputOf<D> = D extends {
    readonly input: infer I;
} ? I : never;
type AttrOf<D> = D extends Key<infer A, unknown> | One<infer A, unknown> | Opt<infer A, unknown> | Many<infer A, unknown> ? A : never;
type ReadValue<A> = A extends {
    readonly value: infer V;
} ? V : never;
type FieldOn<S, D> = D extends Role<infer P, boolean, unknown> ? RoleRef<S, P> : (D extends Many<unknown, infer V> ? ManyField<S, V> : Field<S, AttrOf<D>, ReadValue<AttrOf<D>>, D extends Opt<unknown, unknown> ? true : false>) & (AttrOf<D> extends StepAttributeDomain<"Boolean" | "Duration" | "Vector"> ? Record<"lt" | "le" | "gt" | "ge", never> : unknown) & (AttrOf<D> extends StepAttributeDomain<"Decimal" | "Duration"> ? Record<"contains" | "startsWith" | "endsWith" | "like", never> : unknown) & (AttrOf<D> extends StepAttributeDomain<"Integer" | "Double" | "Decimal"> ? unknown : Record<"add" | "sub" | "mul" | "div" | "mod", never>);
type Settable<F> = {
    [N in keyof F]: F[N] extends One<unknown, unknown> | Opt<unknown, unknown> ? N : never;
}[keyof F];
type Required<F> = {
    [N in keyof F]: F[N] extends Key<unknown, unknown> | One<unknown, unknown> | Role<unknown, true, unknown> ? N : never;
}[keyof F];
type Players<F> = {
    [N in keyof F]: F[N] extends Role<unknown, boolean, unknown> ? N : never;
}[keyof F];
type Literal<D> = D extends Role<infer P, boolean, infer K> ? Thing<P> | K | readonly (Thing<P> | K)[] : D extends Many<unknown, infer I> ? readonly I[] : InputOf<D>;
type Input<D> = D extends Role<infer P, boolean, infer K> ? Thing<P> | K | readonly (Thing<P> | K)[] : D extends Many<unknown, infer I> ? readonly I[] : InputOf<D> | Expr<never, InputOf<D>>;
type LiteralInput<F> = {
    readonly [recordOf]?: never;
} & {
    readonly [N in keyof F as N extends Required<F> ? N : never]: Literal<F[N]>;
} & {
    readonly [N in keyof F as N extends Required<F> ? never : N]?: Literal<F[N]>;
};
type AnyInput<F> = {
    readonly [recordOf]?: never;
} & {
    readonly [N in keyof F as N extends Required<F> ? N : never]: Input<F[N]>;
} & {
    readonly [N in keyof F as N extends Required<F> ? never : N]?: Input<F[N]>;
};
type SetInput<M, F> = {
    readonly [N in Settable<F>]?: InputOf<F[N]> | Expr<M, InputOf<F[N]>> | (F[N] extends Opt<unknown, unknown> ? null : never);
};
type PlayerInput<F> = {
    readonly [N in Players<F>]?: F[N] extends Role<infer P, boolean, unknown> ? Thing<P> : never;
};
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
    is(model: {
        all(): Thing<M>;
    }): Pred<never>;
    /** Match the given concrete type alone (`isa!`). */
    isExact(model: {
        exact(): Thing<M>;
    }): Pred<never>;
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
} & Omit<ReadRows<M>, "reduce" | "groupBy"> & Thing<M> & {
    readonly [N in keyof F]: FieldOn<never, F[N]>;
};
/** A generated model's value: field references and the ways to bind it. */
export type Model<M, F, K extends keyof F | null, S, Concrete extends boolean> = {
    readonly [N in keyof F]: FieldOn<S, F[N]>;
} & {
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
type KindsOf<S extends readonly unknown[]> = {
    [I in keyof S]: S[I] extends {
        readonly [kindOf]: infer K;
    } ? K : never;
}[number];
type PlanOf<S extends readonly AnyStage[], L> = [
    KindsOf<[...S, L]>
] extends ["read"] ? (L extends ReadRows<infer R> ? ReadRows<R> : never) : L extends Rows<infer R, Kind> ? Rows<R, "write"> : never;
/** A binding wrapped by `optional`: its cell is `null` where it does not match (TypeQL `try`). */
export interface Optional<M> {
    readonly [optionalOf]: M;
}
/** A binding wrapped by `collect`: its cell is an array of matching models. */
export interface Collected<M> {
    readonly [collectedOf]: M;
}
type Column = Thing<unknown> | Optional<unknown> | Collected<unknown> | Expr<never, unknown>;
type Cell<C, Absent> = C extends Optional<infer M> ? M | null : C extends Collected<infer M> ? M[] : C extends Thing<infer M> ? M : C extends Expr<never, infer V, infer N> ? V | Absent | (true extends N ? null : never) : never;
type Selected<C extends readonly Column[]> = {
    -readonly [I in keyof C]: Cell<C[I], Extract<C[number], Optional<unknown>> extends never ? never : null>;
};
type Writes<C extends readonly unknown[]> = "write" extends KindsOf<C> ? true : false;
/** A connection's staging of one plan; its result comes back from the fire. */
export interface Staged<T> {
    readonly [out]: T;
}
/** The transaction a block stages plans in; nothing is sent until the block returns. */
export interface Tx<K extends Kind> {
    stage<T>(plan: Plan<T, K>): Staged<T>;
}
/** The results of a block's staged plans, in order. */
export type Results<S extends readonly Staged<unknown>[]> = {
    -readonly [I in keyof S]: S[I] extends Staged<infer T> ? T : never;
};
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
    literal(kind: string, value: unknown, field?: {
        readonly spec: StepFieldSpec;
        readonly check: StepValueCheck;
    }): unknown;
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
export declare const connectionPackages: WeakMap<object, StepPackage>;
export declare function bindStepPackage<C extends object>(connection: C, pkg: StepPackage | undefined): C;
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
export interface StepRoleSpec {
    readonly role: string;
}
/** @internal One generated model. */
export interface StepModelSpec {
    readonly concrete: boolean;
    readonly type: string;
    readonly key: string | null;
    readonly fields: Readonly<Record<string, StepFieldSpec>>;
    readonly roles: Readonly<Record<string, StepRoleSpec>>;
}
/** @internal A generated schema function with thing or scalar operands. */
export declare function stepFunction<V>(pkg: StepPackage, name: string, kind: string, args: readonly (readonly [string | null, unknown])[]): Expr<never, V, true>;
/** The number of rows. */
export declare function count(): Agg<bigint, never>;
/** The sum of a numeric value; 0 over no rows. */
export declare function sum<S>(value: DecimalField<S>): Agg<string, S>;
export declare function sum<S, V extends bigint | number>(value: Expr<S, V>): Agg<V, S>;
/** The smallest value; `null` over no rows. */
export declare function min<S, V>(value: Expr<S, V>): Agg<V | null, S>;
/** The largest value; `null` over no rows. */
export declare function max<S, V>(value: Expr<S, V>): Agg<V | null, S>;
/** The mean; `null` over no rows. */
export declare function mean<S>(value: Expr<S, bigint | number> | DecimalField<S>): Agg<number | null, S>;
/** The median; `null` over no rows. */
export declare function median<S>(value: Expr<S, bigint | number>): Agg<number | null, S>;
/** The sample standard deviation; `null` over fewer than two rows. */
export declare function std<S>(value: Expr<S, bigint | number>): Agg<number | null, S>;
/**
 * @internal Define a generated model's value from its package and spec. The
 * generated package calls this once per model.
 */
export declare function defineModel<M, F, K extends keyof F | null, S, Concrete extends boolean>(pkg: StepPackage, spec: StepModelSpec, members?: Readonly<Record<string, unknown>>): Model<M, F, K, S, Concrete>;
/** Join `steps` into one statement: they run in order, and the last one is the result. */
export declare function plan<const S extends readonly AnyStage[], L extends Rows<unknown, Kind>>(...steps: [...S, L]): PlanOf<S, L>;
/** TypeQL `try`: the row is kept, with a `null` cell, where `binding` does not match. */
export declare function optional<M>(binding: Thing<M> & ReadRows<M>): Optional<M>;
/**
 * `target` is reachable from `source` in `minimum..maximum` hops of
 * `relation`, each hop from its `from` player to its `to` player: TypeQL's
 * disjunction of hop chains, one branch per length. State it on `target`,
 * as `target.where(reachable(...))`. Both roles belong to `relation`. The
 * core refuses a reversed range and a depth past its ceiling.
 */
export declare function reachable<S>(source: Thing<unknown>, target: Thing<unknown>, relation: {
    readonly where: (...conditions: Pred<S>[]) => unknown;
}, from: RoleRef<NoInfer<S>, unknown>, to: RoleRef<NoInfer<S>, unknown>, hops: {
    readonly minimum: number;
    readonly maximum: number;
}): Pred<never>;
/** Gather each row's related models in IID order. A row with no matches gets an empty array. */
export declare function collect<M>(binding: Thing<M> & ReadRows<M>): Collected<M>;
/** Select the columns as the result: a tuple per row. */
export declare function select<const C extends readonly Column[]>(...columns: C): Writes<C> extends true ? Rows<Selected<C>, "write"> : ReadRows<Selected<C>>;
/** As `select`, for two bindings nothing connects: every pair of their matches; may stand before another step. */
export declare function cross<A, B>(left: Thing<A> & ReadRows<A>, right: Thing<B> & ReadRows<B>): ReadRows<[A, B]>;
/**
 * @internal Fire a plan or synchronous block on an owned or borrowed transaction.
 */
export declare function fireSteps(connection: ((kind: Kind) => StagedTransaction | Promise<StagedTransaction>) | NativeTransactionContext, kind: Kind, target: unknown, pkg: StepPackage | undefined, limits: NativeQueryLimits | null): Promise<unknown>;
export {};

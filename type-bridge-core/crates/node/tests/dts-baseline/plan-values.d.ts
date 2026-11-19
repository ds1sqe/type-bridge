import { PlanCondition, PlanExpr, PlanInput, PlanValue, type FieldToken } from "./plan.js";
/** @internal The recording supplies implicit input binding and ownership checks. */
export interface ValueRecorder {
    bind(value: unknown, floating?: boolean): PlanInput<unknown>;
}
/** Scalar identity for callers that only specify the host representation. */
export type HostQueryDomain<T> = unknown extends T ? string : [
    T
] extends [string] ? "String" : [
    T
] extends [bigint] ? "Integer" : [
    T
] extends [number] ? "Double" : [
    T
] extends [boolean] ? "Boolean" : [
    T
] extends [Date] ? "Date" | "DateTime" | "DateTimeTz" : never;
export type OrderedQueryDomain = "Integer" | "Double" | "Decimal" | "Date" | "DateTime" | "DateTimeTz" | "Duration";
type Operand<T> = T | Value<T, string> | Expr<T> | PlanInput<T>;
type Comparable<T, Domain extends string = string> = T | Value<T, Domain> | PlanInput<T>;
/** A typed scalar expression recorded through the shared core builder. */
export declare class Expr<T> {
    readonly raw: PlanExpr;
    private readonly recorder;
    private readonly scalar;
    /** @internal */
    constructor(raw: PlanExpr, recorder: ValueRecorder);
    private arithmetic;
    add(this: T extends bigint | number ? Expr<T> : never, other: Operand<T>): Expr<T>;
    sub(this: T extends bigint | number ? Expr<T> : never, other: Operand<T>): Expr<T>;
    mul(this: T extends bigint | number ? Expr<T> : never, other: Operand<T>): Expr<T>;
    div(this: T extends bigint | number ? Expr<T> : never, other: Operand<T>): Expr<number>;
}
/** A bound model field; plain operands become given inputs in its recording. */
export declare class Value<T, Domain extends string = HostQueryDomain<T>> {
    readonly raw: PlanValue;
    private readonly recorder;
    private readonly domain;
    private readonly scalar;
    /** @internal */
    constructor(raw: PlanValue, recorder: ValueRecorder);
    private comparison;
    eq(other: Comparable<T, Domain> | FieldToken<T, Domain>): PlanCondition;
    ne(other: Comparable<T, Domain> | FieldToken<T, Domain>): PlanCondition;
    lt(this: [Domain] extends [OrderedQueryDomain] ? Value<T, Domain> : never, other: Comparable<T, Domain> | FieldToken<T, Domain>): PlanCondition;
    le(this: [Domain] extends [OrderedQueryDomain] ? Value<T, Domain> : never, other: Comparable<T, Domain> | FieldToken<T, Domain>): PlanCondition;
    gt(this: [Domain] extends [OrderedQueryDomain] ? Value<T, Domain> : never, other: Comparable<T, Domain> | FieldToken<T, Domain>): PlanCondition;
    ge(this: [Domain] extends [OrderedQueryDomain] ? Value<T, Domain> : never, other: Comparable<T, Domain> | FieldToken<T, Domain>): PlanCondition;
    private stringComparison;
    contains(this: Value<string, "String">, other: Comparable<string, "String">): PlanCondition;
    startsWith(this: Value<string, "String">, other: Comparable<string, "String">): PlanCondition;
    endsWith(this: Value<string, "String">, other: Comparable<string, "String">): PlanCondition;
    like(this: Value<string, "String">, other: Comparable<string, "String">): PlanCondition;
    private arithmetic;
    add(this: T extends bigint | number ? Value<T> : never, other: Operand<T>): Expr<T>;
    sub(this: T extends bigint | number ? Value<T> : never, other: Operand<T>): Expr<T>;
    mul(this: T extends bigint | number ? Value<T> : never, other: Operand<T>): Expr<T>;
    div(this: T extends bigint | number ? Value<T> : never, other: Operand<T>): Expr<number>;
}
export {};

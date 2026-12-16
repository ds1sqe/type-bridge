/** The explained program of a plan: every statement it sends, built without provider I/O. */
export interface PlanExplanation {
    /** Canonical plan-shape fingerprint; excludes transported caller values. */
    readonly fingerprint: {
        readonly algorithm: string;
        readonly canonicalization: string;
        readonly domain: string;
        readonly digest: string;
    };
    readonly format: string;
    readonly required_capabilities: readonly string[];
    readonly operation: {
        readonly kind: "rows" | "count" | "exists" | "write";
        readonly returns?: "rows" | "matched";
    };
    readonly bindings: readonly {
        readonly id: number;
        readonly variable: string;
        readonly possible_types: readonly {
            readonly kind: "entity" | "relation" | "attribute";
            readonly label: string;
        }[];
    }[];
    readonly inputs: readonly {
        readonly public_name: string;
        readonly value_type: "string" | "long" | "double" | "boolean" | "date" | "datetime" | "datetime_tz" | "decimal" | "duration";
        readonly optional: boolean;
    }[];
    readonly given: {
        readonly row_count: number;
        readonly canonical_bytes: number;
    };
    readonly statements: readonly string[];
    readonly read_statements: number;
    readonly write_statements: number;
}
/** A JSON value carried verbatim from the explanation. */
export type ExplainedJson = null | boolean | number | string | readonly ExplainedJson[] | {
    readonly [key: string]: ExplainedJson;
};
/** Statement bounds over the statically possible branches; `max: null` is unbounded. */
export interface StatementCountRange {
    readonly min: number;
    readonly max: number | null;
}
/** One provider step of an {@link ExecutionProgramExplanation}, tagged by `kind`. */
export type ExplainedStep = {
    readonly kind: "bound";
    readonly plan: PlanExplanation;
    readonly statement_kinds: readonly ("read" | "write")[];
    readonly inlined_inputs: readonly string[];
} | {
    readonly kind: "provider_statement";
    readonly statement_kind: "read" | "write";
    readonly inlined_inputs: readonly string[];
    readonly plan: PlanExplanation;
} | {
    readonly kind: "result_template";
    readonly plan: ExplainedJson;
    readonly fingerprint: PlanExplanation["fingerprint"];
    readonly result_refs: readonly ExplainedJson[];
    readonly given: {
        readonly template_rows: number;
        readonly row_count: number | null;
        readonly canonical_bytes: number | null;
    };
    readonly dependency: ExplainedJson;
    readonly read_statements: number;
    readonly write_statements: number;
} | {
    readonly kind: "guard";
    readonly condition: ExplainedJson;
    readonly known: boolean | null;
    readonly step: ExplainedStep;
} | {
    readonly kind: "scope";
    readonly steps: readonly ExplainedStep[];
} | {
    readonly kind: "conditional";
    readonly condition: ExplainedJson;
    readonly known: boolean | null;
    readonly when_true: readonly ExplainedStep[];
    readonly when_false: readonly ExplainedStep[];
} | {
    readonly kind: "deferred_program";
    readonly template: ExplainedJson;
    readonly read_statements: StatementCountRange;
    readonly write_statements: StatementCountRange;
};
/**
 * Every statement a terminal or plan sends, in order
 * (`typebridge.execution-program-explanation/v1`). Given values are omitted;
 * embedded plan constants remain. Built without provider I/O.
 */
export interface ExecutionProgramExplanation {
    readonly format: "typebridge.execution-program-explanation/v1";
    /** Present when a proxy policy was not yet negotiated. */
    readonly provisional?: {
        readonly assumed_query_limits: Readonly<Record<string, number>>;
    };
    readonly fingerprint: PlanExplanation["fingerprint"];
    readonly possible_statement_limit_refusal?: number;
    readonly steps: readonly ExplainedStep[];
    readonly read_statements: StatementCountRange;
    readonly write_statements: StatementCountRange;
    /** The statement's lints, whatever their level; absent when it has none. */
    readonly lints?: readonly ExplainedLint[];
}
/** A lint of an explained statement: its code, the plan stage it was found at, and what it reports. */
export interface ExplainedLint {
    readonly code: string;
    readonly stage: number;
    readonly message: string;
}

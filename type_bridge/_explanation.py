"""Typed JSON returned by the core for an execution program."""

from __future__ import annotations

import json
from dataclasses import dataclass
from typing import Literal, NotRequired, TypedDict

from type_bridge_core import JsonValue, _program_explanation_text


class ExplainedType(TypedDict):
    """One possible schema type."""

    kind: Literal["entity", "relation", "attribute"]
    label: str


class ExplainedBinding(TypedDict):
    """Binding identity, provider variable, and possible schema types."""

    id: int
    variable: str
    possible_types: list[ExplainedType]


class ExplainedInput(TypedDict):
    """Input declaration without its transported values."""

    public_name: str
    value_type: Literal[
        "string",
        "long",
        "double",
        "boolean",
        "date",
        "datetime",
        "datetime_tz",
        "decimal",
        "duration",
    ]
    optional: bool


class ExplainedFingerprint(TypedDict):
    """Canonical plan-shape fingerprint, excluding transported caller values."""

    algorithm: str
    canonicalization: str
    digest: str
    domain: str


class ExplainedOperation(TypedDict):
    """Terminal kind and optional write result kind."""

    kind: Literal["rows", "count", "exists", "write"]
    returns: NotRequired[Literal["rows", "matched"]]


class ExplainedGiven(TypedDict):
    """Transport size without the input values."""

    row_count: int
    canonical_bytes: int


class ExplainedPlan(TypedDict):
    """A provider plan nested inside a program step."""

    fingerprint: ExplainedFingerprint
    format: str
    required_capabilities: list[str]
    operation: ExplainedOperation
    bindings: list[ExplainedBinding]
    inputs: list[ExplainedInput]
    given: ExplainedGiven
    statements: list[str]
    read_statements: int
    write_statements: int


class ExplainedStatementCount(TypedDict):
    """Statement bounds over the possible branches; `max` is None when unbounded."""

    min: int
    max: int | None


class ExplainedTemplateGiven(TypedDict):
    """Authored template rows; runtime sizes stay unknown until answers bind."""

    template_rows: int
    row_count: int | None
    canonical_bytes: int | None


class ExplainedProvisional(TypedDict):
    """Query limits assumed before a proxy policy was negotiated."""

    assumed_query_limits: dict[str, int]


class ExplainedBoundStep(TypedDict):
    """An exact rendered provider program."""

    kind: Literal["bound"]
    plan: ExplainedPlan
    statement_kinds: list[Literal["read", "write"]]
    inlined_inputs: list[str]


class ExplainedProviderStatementStep(TypedDict):
    """One physical dispatch of a plan whose snapshot and mutation are separated."""

    kind: Literal["provider_statement"]
    statement_kind: Literal["read", "write"]
    inlined_inputs: list[str]
    plan: ExplainedPlan


class ExplainedResultTemplateStep(TypedDict):
    """A plan template bound to preceding answers at execution."""

    kind: Literal["result_template"]
    plan: JsonValue
    fingerprint: ExplainedFingerprint
    result_refs: list[JsonValue]
    given: ExplainedTemplateGiven
    dependency: JsonValue
    read_statements: int
    write_statements: int


class ExplainedGuardStep(TypedDict):
    """A dispatched guard whose evidence must hold before the next step."""

    kind: Literal["guard"]
    condition: JsonValue
    known: bool | None
    step: ExplainedStep


class ExplainedScopeStep(TypedDict):
    """A nested program with local result-slot identities."""

    kind: Literal["scope"]
    steps: list[ExplainedStep]


class ExplainedConditionalStep(TypedDict):
    """Provider evidence chooses one branch at execution."""

    kind: Literal["conditional"]
    condition: JsonValue
    known: bool | None
    when_true: list[ExplainedStep]
    when_false: list[ExplainedStep]


class ExplainedDeferredProgramStep(TypedDict):
    """A native builder that constructs its plans from lookup evidence."""

    kind: Literal["deferred_program"]
    template: JsonValue
    read_statements: ExplainedStatementCount
    write_statements: ExplainedStatementCount


type ExplainedStep = (
    ExplainedBoundStep
    | ExplainedProviderStatementStep
    | ExplainedResultTemplateStep
    | ExplainedGuardStep
    | ExplainedScopeStep
    | ExplainedConditionalStep
    | ExplainedDeferredProgramStep
)


class ExplainedLint(TypedDict):
    """A lint of the statement, listed whatever its level."""

    code: str
    stage: int
    message: str


@dataclass(frozen=True)
class ExecutionProgramExplanation:
    """The ordered program one call sends (`typebridge.execution-program-explanation/v1`).

    A step plan’s `explain()` returns this value without a connection. The
    core includes plan constants and omits transported input values.
    """

    format: str
    fingerprint: ExplainedFingerprint
    steps: list[ExplainedStep]
    read_statements: ExplainedStatementCount
    write_statements: ExplainedStatementCount
    provisional: ExplainedProvisional | None = None
    possible_statement_limit_refusal: int | None = None
    lints: list[ExplainedLint] | None = None

    def __str__(self) -> str:
        """Render the provider statements and dependent templates in dispatch order."""
        present = {key: value for key, value in vars(self).items() if value is not None}
        return _program_explanation_text(json.dumps(present))

    @classmethod
    def from_json(cls, text: str) -> ExecutionProgramExplanation:
        """Decode the canonical JSON a native explain call returns."""
        return cls(**json.loads(text))

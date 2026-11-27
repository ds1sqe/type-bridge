"""Python SDK for generated TypeBridge applications."""

from __future__ import annotations

from type_bridge_core import Iid, RawQueryError, RawTransaction

from type_bridge import debug
from type_bridge.failure import CommitConflict, CommitOutcomeUnknown, CommitRejected, Failure
from type_bridge.plan import (
    ExecutionProgramExplanation,
    Plan,
    PlanExplanation,
    StagedPlan,
    StagedResultRef,
)
from type_bridge.session import (
    Connection,
    Database,
    TransactionContext,
)
from type_bridge.write_result import BatchWriteResult, WriteResult

__version__ = "3.0.0"


__all__ = [
    "Iid",
    "RawQueryError",
    "RawTransaction",
    "BatchWriteResult",
    "WriteResult",
    "Failure",
    "CommitConflict",
    "CommitRejected",
    "CommitOutcomeUnknown",
    # Database and session
    "Connection",
    "Database",
    "TransactionContext",
    # Typed plans for staged transactions
    "ExecutionProgramExplanation",
    "Plan",
    "PlanExplanation",
    "StagedPlan",
    "StagedResultRef",
    # Debug-record delivery
    "debug",
]

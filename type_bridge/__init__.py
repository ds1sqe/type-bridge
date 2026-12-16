"""Python SDK for generated TypeBridge applications."""

from __future__ import annotations

from type_bridge_core import (
    CommitConflict,
    CommitOutcomeUnknown,
    CommitRejected,
    ErrorCategory,
    ErrorCode,
    Failure,
    Iid,
    RawQueryError,
    RawTransaction,
    TypeBridgeError,
)

from type_bridge import debug
from type_bridge._explanation import ExecutionProgramExplanation
from type_bridge.plan import (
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
    "TypeBridgeError",
    "CommitRejected",
    "CommitConflict",
    "CommitOutcomeUnknown",
    "Failure",
    "ErrorCategory",
    "ErrorCode",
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

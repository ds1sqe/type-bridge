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
from type_bridge.session import Database

__version__ = "3.0.0rc0"


__all__ = [
    "Iid",
    "RawQueryError",
    "RawTransaction",
    "TypeBridgeError",
    "CommitRejected",
    "CommitConflict",
    "CommitOutcomeUnknown",
    "Failure",
    "ErrorCategory",
    "ErrorCode",
    "Database",
    # What `type_bridge.steps.Plan.explain()` returns
    "ExecutionProgramExplanation",
    # Debug-record delivery
    "debug",
]

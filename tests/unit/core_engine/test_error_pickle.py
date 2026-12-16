"""Every TypeBridge error survives pickle, ``copy.copy`` and ``copy.deepcopy``."""

import copy
import pickle

import pytest
from type_bridge_core import (
    CommitConflict,
    CommitOutcomeUnknown,
    CommitRejected,
    Failure,
    RawQueryError,
    TypeBridgeError,
    VersionError,
)

FAILURE = Failure(
    phase="commit",
    reason="conflict",
    lock_kind="exclusive",
    annotation=None,
    op_index=2,
    code="STC2",
)
ERRORS = [
    TypeBridgeError("invalid_input", "thing_deleted", "A deleted snapshot cannot be mutated"),
    CommitRejected("transaction", "commit_definitely_aborted", "rejected", failure=FAILURE),
    CommitConflict(
        "transaction",
        "commit_definitely_aborted",
        "conflict",
        path=[{"kind": "index", "value": 2}],
        details={"provider_code": {"kind": "text", "value": "STC2"}},
        failure=FAILURE,
    ),
    CommitOutcomeUnknown("transaction", "commit_outcome_unknown", "lost", retry_safe=False),
    RawQueryError("provider", "provider_operation_failed", "TypeDB text"),
    VersionError("server 3.12 is not supported"),
]


def _fields(error: TypeBridgeError) -> tuple[object, ...]:
    return (
        type(error),
        str(error),
        error.args,
        error.category,
        error.code,
        error.message,
        error.path,
        error.details,
        error.failure,
        error.retry_safe,
    )


@pytest.mark.parametrize("error", ERRORS, ids=lambda error: type(error).__name__)
def test_errors_round_trip_through_pickle_and_copy(error: TypeBridgeError) -> None:
    for clone in (
        pickle.loads(pickle.dumps(error)),
        copy.copy(error),
        copy.deepcopy(error),
    ):
        assert _fields(clone) == _fields(error)

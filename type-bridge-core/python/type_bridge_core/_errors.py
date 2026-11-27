"""The TypeBridge error types.

Every refusal or failure of a TypeBridge operation raises ``TypeBridgeError``
or one of its subclasses, with a ``category`` and a ``code`` from the core
code table and a ``message``. ``TypeError`` stays for a call whose argument
types are wrong.
"""

from __future__ import annotations

from typing import Literal, NamedTuple

from .error_codes import ErrorCategory, ErrorCode
from .json_types import JsonValue

__all__ = [
    "CommitConflict",
    "CommitOutcomeUnknown",
    "CommitRejected",
    "Failure",
    "RawQueryError",
    "TypeBridgeError",
    "VersionError",
]


class Failure(NamedTuple):
    """A value-free provider outcome: a proven rejection or an indeterminate commit.

    Values and the conflicting winner are never included. Whether a repeat is
    safe is ``TypeBridgeError.retry_safe``.

    A named tuple, so building an error imports nothing beyond ``typing``:
    an embedded interpreter whose standard library lacks the modules
    ``dataclasses`` pulls in can still raise one.
    """

    phase: Literal["query", "commit"]
    reason: Literal["conflict", "cardinality", "unique", "constraint", "other"] | None
    lock_kind: (
        Literal["exclusive", "require_deleted_key", "deleting_required_key", "unknown"] | None
    )
    annotation: Literal["abstract", "regex", "range", "values", "distinct", "unknown"] | None
    op_index: int | None
    code: str | None


class TypeBridgeError(Exception):
    """A TypeBridge refusal or failure.

    ``category`` and ``code`` are stable; ``message`` is diagnostic text.
    ``path`` and ``details`` locate and describe the failure without values.
    ``failure`` is the typed provider outcome, when the provider rejected the
    operation. ``retry_safe`` is false only when a commit outcome is unknown:
    repeating the whole transaction cannot then be proven not to apply twice.
    Safe to retry does not mean likely to succeed.
    """

    category: ErrorCategory
    code: ErrorCode
    message: str
    path: list[dict[str, JsonValue]]
    details: dict[str, dict[str, JsonValue]]
    failure: Failure | None
    retry_safe: bool

    def __init__(
        self,
        category: ErrorCategory,
        code: ErrorCode,
        message: str,
        path: list[dict[str, JsonValue]] | None = None,
        details: dict[str, dict[str, JsonValue]] | None = None,
        failure: Failure | None = None,
        retry_safe: bool = True,
    ) -> None:
        super().__init__(f"{code}: {message}")
        self.category = category
        self.code = code
        self.message = message
        self.path = [] if path is None else path
        self.details = {} if details is None else details
        self.failure = failure
        self.retry_safe = retry_safe

    def __reduce__(self) -> tuple[object, ...]:
        # The constructors take fields, not the message ``args`` holds, so
        # pickle and copy rebuild the exception from its args and attributes.
        return (_restore, (type(self), self.args, self.__dict__))


def _restore(
    cls: type[TypeBridgeError], args: tuple[object, ...], state: dict[str, object]
) -> TypeBridgeError:
    """Rebuild a pickled or copied error without calling its constructor."""
    error = cls.__new__(cls)
    Exception.__init__(error, *args)
    error.__dict__.update(state)
    return error


class CommitRejected(TypeBridgeError):  # noqa: N818 - shared SDK outcome name
    """The provider proves the transaction did not commit; nothing was stored."""


class CommitConflict(CommitRejected):
    """A concurrent commit won; run the whole transaction again on a fresh snapshot."""


class CommitOutcomeUnknown(TypeBridgeError):  # noqa: N818 - shared SDK outcome name
    """The commit may have applied; reconcile state before repeating it."""


class RawQueryError(TypeBridgeError):
    """A raw TypeQL query failed: the provider's refusal or a TypeBridge refusal.

    ``message`` is the provider's text, verbatim. ``details`` hold ``status``
    and, for a provider refusal, ``provider_code`` (the TypeDB code, such as
    ``INF2``).
    """


class VersionError(TypeBridgeError):
    """A driver or server version is outside the supported window.

    ``message`` keeps the version gate's own text, which names the detected
    versions and a remedy.
    """

    def __init__(
        self,
        message: str,
        code: ErrorCode = "provider_version_unsupported",
        category: ErrorCategory = "unsupported_capability",
        path: list[dict[str, JsonValue]] | None = None,
        details: dict[str, dict[str, JsonValue]] | None = None,
        failure: Failure | None = None,
        retry_safe: bool = True,
    ) -> None:
        super().__init__(category, code, message, path, details, failure, retry_safe)

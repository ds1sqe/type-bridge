"""TypeDB driver compatibility helpers.

Import driver-specific types from this module when using the optional Python driver.
"""

from __future__ import annotations

import importlib.metadata
import os
import re
import sys
from enum import Enum
from typing import TYPE_CHECKING, Never

import type_bridge_core as _core

# Re-exported from the Rust core so every Python default shares the same
# source as the Rust ConnectOptions/server defaults.
DEFAULT_HTTP_PORT: int = _core.DEFAULT_HTTP_PORT

_MISSING_DRIVER_MESSAGE = (
    "The Python TypeDB driver is required for this operation. Install "
    "type-bridge with the 'typedb-driver' extra to use direct typedb.driver "
    "APIs."
)

if TYPE_CHECKING:
    from typedb.driver import Credentials, DriverOptions, DriverTlsConfig, TypeDB

    class TransactionType(Enum):
        """Stable static surface for the optional driver's transaction enum."""

        READ = "read"
        WRITE = "write"
        SCHEMA = "schema"
else:
    try:
        from typedb.driver import Credentials, DriverOptions, TransactionType, TypeDB
    except ModuleNotFoundError:

        class TransactionType(Enum):
            """Native transaction type when the external Python driver is unavailable."""

            READ = "read"
            WRITE = "write"
            SCHEMA = "schema"

        class _UnavailableDriverClass:
            def __init__(self, *args: object, **kwargs: object) -> None:
                del args, kwargs
                raise_missing_typedb_driver()

            def __getattr__(self, name: str) -> Never:
                del name
                raise_missing_typedb_driver()

        class _UnavailableTypeDB:
            def __getattr__(self, name: str) -> Never:
                del name
                raise_missing_typedb_driver()

        Credentials = _UnavailableDriverClass
        DriverOptions = _UnavailableDriverClass
        TypeDB = _UnavailableTypeDB()


def raise_missing_typedb_driver() -> Never:
    """Raise the optional-driver error for direct Python driver use."""
    raise ImportError(_MISSING_DRIVER_MESSAGE)


def _load_tls_config() -> type[DriverTlsConfig]:
    """Import and return ``DriverTlsConfig`` from a supported typedb driver.

    Isolated so tests can patch ``type_bridge.typedb_driver._load_tls_config``
    without needing a real driver installed.
    """
    from typedb.driver import DriverTlsConfig

    return DriverTlsConfig


def _ensure_driver_interpreter_supported(installed: str) -> int | None:
    """Return the protocol band after rejecting unsafe native-wheel pairs.

    Driver metadata import can succeed even when its bundled native library is
    incompatible with the running interpreter. Keep this check ahead of every
    native constructor so a manually installed retired wheel cannot crash
    CPython 3.14 before TypeBridge can report the supported driver line.
    """
    import type_bridge.version as _version  # local import avoids circular dependency

    driver_band = _version.band(installed)
    if sys.version_info >= (3, 14) and driver_band != 10:
        raise _version.UnsupportedVersionError(
            f"Installed typedb-driver {installed!r} has no compatible native wheel "
            "for CPython 3.14. Install `type-bridge[typedb-driver]` "
            "(the 3.16 driver line) and target TypeDB 3.16 or newer."
        )
    return driver_band


def _root_ca_path(tls_root_ca: str | os.PathLike[str]) -> str:
    try:
        path = os.fspath(tls_root_ca)
    except TypeError as error:
        raise TypeError("tls_root_ca must be a string or path-like object") from error
    if not isinstance(path, str):
        raise TypeError("tls_root_ca must resolve to a string path")
    if not path:
        raise ValueError("tls_root_ca must not be empty")
    return path


def create_driver_options(
    is_tls_enabled: bool = False,
    *,
    tls_root_ca: str | os.PathLike[str] | None = None,
) -> DriverOptions:
    """Create TypeDB driver options for the retained driver lines.

    The same band map that drives the version gate drives option construction.
    Supported 3.16 drivers use the positional
    ``DriverOptions(tls_config)`` form.

    Args:
        is_tls_enabled: Whether to enable TLS for the driver connection.
        tls_root_ca: Optional PEM root-CA path for an enabled TLS connection.

    Returns:
        Configured ``DriverOptions`` instance.

    Raises:
        UnsupportedVersionError: When the installed driver version is outside
            the supported range (no known band).
        ValueError: When a root path is supplied while TLS is disabled or the
            root path is empty.
    """
    if tls_root_ca is not None and not is_tls_enabled:
        raise ValueError("tls_root_ca contradicts explicit TLS disablement")
    root_ca_path = None if tls_root_ca is None else _root_ca_path(tls_root_ca)

    installed = driver_version()
    b = _ensure_driver_interpreter_supported(installed)

    if b in (9, 10):
        driver_tls_config = _load_tls_config()
        if root_ca_path is not None:
            tls_config = driver_tls_config.enabled_with_root_ca(root_ca_path)
        elif is_tls_enabled:
            tls_config = driver_tls_config.enabled_with_native_root_ca()
        else:
            tls_config = driver_tls_config.disabled()
        return DriverOptions(tls_config)

    import type_bridge.version as _version  # local import avoids circular dependency

    min_v = _version.min_supported_version()
    max_l = _version.max_supported_line()
    if sys.version_info >= (3, 14):
        remediation = (
            "Install `type-bridge[typedb-driver]` (the 3.16 driver line on "
            "CPython 3.14) and target TypeDB 3.16 or newer."
        )
    else:
        remediation = (
            "Install `type-bridge[typedb-driver]` and select a driver line "
            "accepted by the target server."
        )
    raise _version.UnsupportedVersionError(
        f"Installed typedb-driver {installed!r} has no known protocol band; "
        f"supported driver lines fall in {min_v}–{max_l}.x. "
        f"{remediation}"
    )


def driver_version() -> str:
    """Return the installed typedb-driver package version.

    This is the one version fact Python computes itself: a Python-runtime
    metadata query that Rust cannot observe.  The result names whatever
    ``typedb-driver`` release is installed in the current environment, with a
    PEP 440 pre-release (``3.16.0rc0``) spelled as the SemVer pre-release the
    version gate reads (``3.16.0-rc0``).
    """
    return _semver_spelling(importlib.metadata.version("typedb-driver"))


_PEP440_PRERELEASE = re.compile(r"^(\d+\.\d+\.\d+)(a|b|rc)(\d+)$")


def _semver_spelling(version: str) -> str:
    match = _PEP440_PRERELEASE.fullmatch(version)
    return version if match is None else f"{match[1]}-{match[2]}{match[3]}"


def embedded_driver_version() -> str:
    """Return the typedb-driver version compiled into the Rust runtime.

    Every ORM transaction executes through the embedded Rust drivers; their
    accepted-band set is gated independently of the optional installed Python
    driver. The latter is consulted only for direct ``typedb.driver`` access.
    Delegates to ``type_bridge_core.embedded_driver_version``.

    Returns the embedded driver pin.  Use
    :func:`embedded_driver_versions` to get all compiled-in bands.
    """
    return _core.embedded_driver_version()


def embedded_driver_versions() -> dict[int, str]:
    """Return all driver versions compiled into the Rust runtime, keyed by band.

    Delegates to ``type_bridge_core.embedded_driver_versions``.  The default
    build returns ``{10: "3.16.0-rc0"}``.
    """
    return _core.embedded_driver_versions()


def server_version(
    address: str,
    *,
    http_port: int = DEFAULT_HTTP_PORT,
    tls: bool = False,
    tls_root_ca: str | os.PathLike[str] | None = None,
) -> str:
    """Return the TypeDB server version by probing its HTTP API.

    Delegates entirely to ``type_bridge_core.server_version``; no HTTP code
    lives here.  ``address`` follows the connect-address form ``"host:1729"``;
    the core layer derives the HTTP host from it and handles TLS.

    Args:
        address: Connect address in ``"host:port"`` form (e.g. ``"localhost:1729"``).
        http_port: HTTP API port (default 8000).
        tls: Whether to use HTTPS for the version probe.
        tls_root_ca: Optional PEM root-CA path for an explicitly enabled HTTPS
            probe. The root path does not enable TLS implicitly.

    Returns:
        Version string reported by the server (e.g. ``"3.13.6"``).

    Raises:
        type_bridge_core.VersionError: When the endpoint is unreachable or the
            response cannot be parsed.
        ValueError: When custom-root TLS configuration is contradictory or
            invalid.
    """
    if tls_root_ca is None:
        return _core.server_version(address, http_port, tls)
    if not tls:
        raise ValueError("tls_root_ca requires explicit tls=True")
    root_ca_path = _root_ca_path(tls_root_ca)
    return _core.server_version(address, http_port, tls, root_ca_path)


__all__ = [
    "Credentials",
    "DriverOptions",
    "TransactionType",
    "TypeDB",
    "create_driver_options",
    "driver_version",
    "embedded_driver_version",
    "embedded_driver_versions",
    "server_version",
]

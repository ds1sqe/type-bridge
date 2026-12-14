"""TypeDB version gate shim.

Re-exports the window/band surface from ``type_bridge_core`` (SSOT in
``crates/core/src/version.rs``) and defines ``UnsupportedVersionError`` as the
documented TypeBridge exception type.

No window literals, no comparison logic, and no band numbers live here — all
decisions are delegated to core.
"""

from __future__ import annotations

import type_bridge_core

# Plain re-exports — same style as type_bridge/coercion.py.  The raw core
# decision is intentionally NOT re-exported: ensure_supported() is the
# documented gate entry point (callers wanting the untranslated form can
# import type_bridge_core directly).
from type_bridge_core import band as band
from type_bridge_core import check_server_supported as _check_server_supported
from type_bridge_core import check_supported as _check_supported
from type_bridge_core import max_supported_line as max_supported_line
from type_bridge_core import min_supported_version as min_supported_version


class UnsupportedVersionError(type_bridge_core.VersionError):
    """Raised when the driver/server pair is below the admission floor or spans
    incompatible protocol bands.

    The exception message contains both detected version strings and a
    human-readable remediation hint (e.g. which ``typedb-driver`` version to
    install) so callers never need to parse protocol numbers.

    This is a subclass of ``type_bridge_core.VersionError``, so existing
    ``except type_bridge_core.VersionError`` catches work unchanged while
    callers that import only ``type_bridge`` can target this type directly.
    """


def ensure_supported(driver: str, server: str) -> None:
    """Assert that a driver/server pair meets the admission floor and protocol band.

    Translates ``type_bridge_core.VersionError`` into
    :class:`UnsupportedVersionError` so all version-gate failures surface as the
    documented TypeBridge exception type.  Contains no comparison logic — the
    decision is entirely core's.

    Args:
        driver: Installed driver version string (e.g. ``"3.16.0-rc0"``).
        server: Detected server version string (e.g. ``"3.16.0-rc0"``).

    Raises:
        UnsupportedVersionError: When the pair is below the admission floor or crosses
            protocol bands.  The message names both versions and a remediation
            hint.
    """
    try:
        _check_supported(driver, server)
    except type_bridge_core.VersionError as exc:
        raise UnsupportedVersionError(exc.message, exc.code, exc.category) from exc


def ensure_runtime_supported(server: str) -> None:
    """Check the embedded runtime's version admission for the detected server.

    TypeBridge 3.0 embeds one driver and supports only TypeDB 3.16 from
    ``3.16.0-rc0``. Connections refuse older servers. Newer lines are
    untested and unsupported. The runtime admits them with one warning
    per connection. Installing a different Python driver does not change
    the embedded driver.

    Args:
        server: Detected server version string.

    Raises:
        UnsupportedVersionError: When the server is below the admission floor
            or the embedded driver cannot serve it.
    """
    try:
        _check_server_supported(server)
    except type_bridge_core.VersionError as exc:
        min_v = min_supported_version()
        raise UnsupportedVersionError(
            f"TypeBridge's embedded runtime does not support server {server}: {exc.message} "
            f"(minimum admitted version {min_v}; use a type-bridge release "
            f"with a compatible embedded protocol driver)"
        ) from exc


__all__ = [
    "UnsupportedVersionError",
    "band",
    "ensure_runtime_supported",
    "ensure_supported",
    "max_supported_line",
    "min_supported_version",
]

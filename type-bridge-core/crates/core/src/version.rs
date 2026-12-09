//! TypeDB driver / server version gate.
//!
//! This module is the **single source of truth** for the TypeDB compatibility
//! window and protocol-band map.  Every consumer — `type-bridge-orm`,
//! `type-bridge-server`, and the `type_bridge_core` PyO3 extension — reads
//! from here.  Nothing else re-declares the window or band constants.
//!
//! ## Key items
//!
//! | Item | Role |
//! |------|------|
//! | [`MIN_SUPPORTED`](crate::version::MIN_SUPPORTED) | Floor of the support window (`3.16.0-rc0`) |
//! | [`MAX_SUPPORTED_LINE`](crate::version::MAX_SUPPORTED_LINE) | Newest measured line as `(major, minor)` (`3.16`) |
//! | [`window_contains`](crate::version::window_contains) | Admission predicate: at least `3.16.0-rc0` |
//! | [`semantic_profile_id`](crate::version::semantic_profile_id) | Map any supported patch release to its frozen schema semantic profile |
//! | [`GeneratedPackageRelease`](crate::version::GeneratedPackageRelease) | Semantic profiles a generated package connects with |
//! | [`band`](crate::version::band) | Band a driver natively speaks (data; measured against live servers) |
//! | [`server_accepted_bands`](crate::version::server_accepted_bands) | Bands a server accepts connections from (data; measured) |
//! | [`negotiate_server_band`](crate::version::negotiate_server_band) | Pick the embedded band to connect a server with |
//! | [`check_supported`](crate::version::check_supported) | Installed-driver gate: window + driver band ∈ server's accepted set |
//! | [`check_server_supported`](crate::version::check_server_supported) | Embedded-runtime gate: window + accepted ∩ embedded ≠ ∅ |
//! | [`server_version`](crate::version::server_version) | Released Boolean adapter for the HTTP version probe |
//! | [`server_version_plaintext`](crate::version::server_version_plaintext) | Explicit plaintext HTTP version probe |
//! | [`server_version_native_roots`](crate::version::server_version_native_roots) | HTTPS version probe using native trust roots |
//! | [`server_version_custom_root_ca`](crate::version::server_version_custom_root_ca) | HTTPS version probe using one custom CA bundle |
//! | [`VersionError`](crate::version::VersionError) | Typed error for all failure modes |
//!
//! ## Two gates, two questions
//!
//! [`check_supported`](crate::version::check_supported) answers *"is the
//! **installed** single-band Python driver
//! protocol-compatible with this server?"* — it tests whether the server accepts
//! the one driver band the user has installed
//! ([`server_accepted_bands`](crate::version::server_accepted_bands)).
//!
//! [`check_server_supported`](crate::version::check_server_supported) answers
//! *"does **this build** of type-bridge embed a driver that can serve this
//! server?"* — the embedded runtime can carry several bands at once (the
//! default build embeds them all), so it tests whether the server's accepted
//! band set intersects the embedded set.

use std::cmp::Ordering;
use std::ffi::OsString;
use std::fmt;
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

#[cfg(unix)]
use cap_fs_ext::OpenOptionsSyncExt as _;
use cap_fs_ext::{
    DirExt as _, FollowSymlinks, OpenOptionsFollowExt as _, OpenOptionsMaybeDirExt as _,
};
use cap_std::ambient_authority;
#[cfg(windows)]
use cap_std::fs::OpenOptionsExt as _;
use cap_std::fs::{Dir, OpenOptions};
use serde::Serialize;

// ---------------------------------------------------------------------------
// Version struct
// ---------------------------------------------------------------------------

/// A TypeDB version number (`major.minor.patch`, with an optional
/// pre-release suffix such as `-rc0`).
///
/// Supports the two-component shorthand (`"3.13"` → `patch = 0`), the
/// three-component form (`"3.13.6"`) and a three-component form with a
/// SemVer pre-release suffix (`"3.16.0-rc0"`).  The suffix is kept so the
/// version prints as the server reported it. The window check uses the
/// SemVer order, so `3.16.0-alpha` falls below the 3.16.0-rc0 floor; the profile
/// and band lookups read only `(major, minor)`, so a pre-release takes its
/// line's profile and band. Ordering is SemVer precedence, so
/// `3.16.0-rc0 < 3.16.0`; equality is structural.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Version {
    /// Major version component.
    pub major: u32,
    /// Minor version component.
    pub minor: u32,
    /// Patch version component.
    pub patch: u32,
    /// Pre-release suffix without its leading `-` (`rc0` in `3.16.0-rc0`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pre: Option<Box<str>>,
}

impl Ord for Version {
    /// SemVer precedence: the numbers first; a pre-release sorts below the
    /// same numbers without one; pre-release identifiers compare in order,
    /// numeric ones as numbers and below alphanumeric ones, alphanumeric
    /// ones as ASCII, and a longer list wins when all earlier ones are equal.
    fn cmp(&self, other: &Self) -> Ordering {
        // A numeric identifier's key is its digits without leading zeros,
        // shorter first, so numbers of any length compare as numbers.
        fn identifier(id: &str) -> (bool, usize, &str) {
            if id.bytes().all(|byte| byte.is_ascii_digit()) {
                let digits = id.trim_start_matches('0');
                (false, digits.len(), digits)
            } else {
                (true, 0, id)
            }
        }
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => a
                    .split('.')
                    .map(identifier)
                    .cmp(b.split('.').map(identifier)),
            })
            // `rc.01` and `rc.1` have equal precedence but are not equal.
            .then_with(|| self.pre.cmp(&other.pre))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Version {
    /// Construct a release `Version` from its three components.
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
            pre: None,
        }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        match &self.pre {
            Some(pre) => write!(f, "-{pre}"),
            None => Ok(()),
        }
    }
}

impl FromStr for Version {
    type Err = VersionError;

    /// Parse a version string.
    ///
    /// Accepts `"major.minor.patch"`, the two-component shorthand
    /// `"major.minor"` (patch defaults to `0`), and `"major.minor.patch-pre"`
    /// where `pre` is a SemVer pre-release: dot-separated, non-empty
    /// identifiers of ASCII letters, digits and `-`.  Any other form —
    /// including build metadata (`+...`) — is rejected.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Some((release, pre)) = s.split_once('-') {
            let valid_pre = pre.split('.').all(|identifier| {
                !identifier.is_empty()
                    && identifier
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            });
            return match release.parse::<Version>() {
                Ok(version) if valid_pre && release.split('.').count() == 3 => Ok(Version {
                    pre: Some(pre.into()),
                    ..version
                }),
                _ => Err(VersionError::Parse(format!(
                    "invalid version string: {s:?}"
                ))),
            };
        }
        let parts: Vec<&str> = s.split('.').collect();
        match parts.as_slice() {
            [maj, min] => {
                let major = maj
                    .parse::<u32>()
                    .map_err(|_| VersionError::Parse(format!("invalid version string: {s:?}")))?;
                let minor = min
                    .parse::<u32>()
                    .map_err(|_| VersionError::Parse(format!("invalid version string: {s:?}")))?;
                Ok(Version::new(major, minor, 0))
            }
            [maj, min, pat] => {
                let major = maj
                    .parse::<u32>()
                    .map_err(|_| VersionError::Parse(format!("invalid version string: {s:?}")))?;
                let minor = min
                    .parse::<u32>()
                    .map_err(|_| VersionError::Parse(format!("invalid version string: {s:?}")))?;
                let patch = pat
                    .parse::<u32>()
                    .map_err(|_| VersionError::Parse(format!("invalid version string: {s:?}")))?;
                Ok(Version::new(major, minor, patch))
            }
            _ => Err(VersionError::Parse(format!(
                "invalid version string: {s:?}"
            ))),
        }
    }
}

// ---------------------------------------------------------------------------
// Port constant (SSOT)
// ---------------------------------------------------------------------------

/// TypeDB's default HTTP API port, used by the `/v1/version` probe endpoint.
///
/// This is the single source of truth for the default; every binding that needs
/// a per-call fallback references this constant rather than hard-coding `8000`.
pub const DEFAULT_HTTP_PORT: u16 = 8000;

// A version response is one tiny JSON object. Keep the network allocation
// ceiling private so increasing it remains an explicit security review rather
// than an accidental consequence of an HTTP-client default.
const MAX_VERSION_RESPONSE_BYTES: usize = 4 * 1024;
const VERSION_PROBE_TIMEOUT: Duration = Duration::from_secs(10);

// ---------------------------------------------------------------------------
// Window constants (SSOT — declared exactly once, here)
// ---------------------------------------------------------------------------

/// Floor of the TypeDB support window (`3.16.0-rc0`, inclusive).
///
/// The window is what the embedded driver reaches. The pinned driver
/// (typedb-driver 3.16.0-rc0) speaks protocol 8.3, which only 3.16 servers
/// accept, so the floor is the first 3.16 release. Anything below it is
/// unsupported and must fail fast at connect.
pub static MIN_SUPPORTED: LazyLock<Version> = LazyLock::new(|| Version {
    pre: Some("rc0".into()),
    ..Version::new(3, 16, 0)
});

/// Newest measured TypeDB line as `(major, minor)`, inclusive.
///
/// Measured: 3.16.0-rc0 with the pinned 3.16.0-rc0 driver.
///
/// Since 2.3.2 this is not an admission ceiling. Newer lines are admitted
/// using this line's protocol and semantic assumptions, with a warning that
/// they are not tested or supported by this TypeBridge release.
pub const MAX_SUPPORTED_LINE: (u32, u32) = (3, 16);

/// Frozen schema semantic profile for every TypeDB 3.14 to 3.16 patch. The
/// identifier keeps the 3.13.6 release it was first measured on; those lines
/// changed no schema syntax, default or lowering.
pub const TYPEDB_3_13_SEMANTIC_PROFILE_ID: &str = "typedb-3.13.6/v1";

// ---------------------------------------------------------------------------
// Window predicate
// ---------------------------------------------------------------------------

/// Return `true` when `v` meets the minimum admitted version.
pub fn window_contains(v: &Version) -> bool {
    *v >= *MIN_SUPPORTED
}

/// Whether `v` is on a line newer than any measured by this release.
#[must_use]
pub fn newer_than_measured(v: &Version) -> bool {
    (v.major, v.minor) > MAX_SUPPORTED_LINE
}

/// Map a supported TypeDB patch release to its frozen schema semantic profile.
///
/// Semantic profiles describe one measured minor-line behavior contract, not
/// the server's literal patch string. Newer lines reuse the newest measured
/// profile without claiming they are tested or supported. Only versions below
/// the admission floor return `None`.
#[must_use]
pub fn semantic_profile_id(v: &Version) -> Option<&'static str> {
    if !window_contains(v) {
        return None;
    }
    match (v.major, v.minor).min(MAX_SUPPORTED_LINE) {
        (3, 14..=16) => Some(TYPEDB_3_13_SEMANTIC_PROFILE_ID),
        _ => None,
    }
}

/// A semantic profile whose generated packages and connected migrations can
/// run against a TypeDB server.
///
/// Only `typedb-3.13.6/v1` is listed. The servers they run on are the support
/// window's ([`window_contains`]); the connection gate refuses any other.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GeneratedPackageRelease {
    _profile: (),
}

impl GeneratedPackageRelease {
    /// Return the release for a generated package's semantic profile, or
    /// `None` when generated packages on that profile cannot connect.
    #[must_use]
    pub fn for_profile(profile: &str) -> Option<Self> {
        (profile == TYPEDB_3_13_SEMANTIC_PROFILE_ID).then_some(Self { _profile: () })
    }
}

// ---------------------------------------------------------------------------
// Protocol band map (SSOT — measured live)
// ---------------------------------------------------------------------------

/// Return the measured or assumed protocol band for a TypeDB version.
/// Newer lines use the newest measured band; below-floor versions are unmapped.
///
/// The band encodes which gRPC protocol revision a driver of this version
/// speaks — a driver connects successfully only to servers that accept its
/// band (see [`server_accepted_bands`]).  This map lets the gate detect the
/// mismatch **before** attempting a connection.
///
/// A band is a network protocol version: band 9 is protocol 8.2, band 10 is
/// protocol 8.3. A server accepts a driver whose protocol extension is not
/// newer than its own (measured; also `server/service/grpc/typedb_service.rs`
/// in the TypeDB 3.15.0 source).
///
/// | Minor line | Band |
/// |-----------|------|
/// | 3.14 | `9` (protocol 8.2, driver 3.14.0, measured live) |
/// | 3.15 | `9` (unmeasured) |
/// | 3.16 | `10` (protocol 8.3, driver 3.16.0-rc0, measured live on 3.16.0-rc0) |
/// | newer lines | newest measured line's band (unmeasured assumption) |
/// | below 3.14 | `None` |
///
/// When TypeDB ships a new minor line, measure it live and extend **both**
/// this map and [`server_accepted_bands`] — together they are the only data
/// the gate needs to cover the new version.
pub fn band(v: &Version) -> Option<u8> {
    match (v.major, v.minor).min(MAX_SUPPORTED_LINE) {
        (3, 14..=15) => Some(9),
        (3, 16) => Some(10),
        _ => None,
    }
}

/// Return the supported protocol bands for a server, native band first.
///
/// Measured: a 3.14.0 server accepts band 9 only (the 3.16.0-rc0 driver is
/// refused: "implements protocol version 8.3, while the server supports
/// network protocol version 8.2"); a 3.16.0-rc0 server accepts band 10 and
/// band 9, but the band 9 driver (3.14.0) cannot decode a vector and hangs on
/// any answer holding one. 3.15 is unmeasured. Newer lines reuse the newest
/// measured set; below-floor versions return an empty set.
/// Discover the version through HTTP or an exact caller declaration before
/// constructing a driver: probing an unknown version with a newer protocol
/// can crash a retired server.
pub fn server_accepted_bands(v: &Version) -> &'static [u8] {
    match (v.major, v.minor).min(MAX_SUPPORTED_LINE) {
        (3, 14..=15) => &[9],
        (3, 16) => &[10, 9],
        _ => &[],
    }
}

/// Pick the band an embedded runtime should use to connect to `server`.
///
/// Returns the first band in the server's accepted set (native band first,
/// so a build embedding the server's native driver prefers it) that is also
/// in `embedded_bands`, or `None` when the server is unmapped or no embedded
/// driver can serve it.  [`check_server_supported`] is the gate; this is the
/// selection that follows a passing gate.
pub fn negotiate_server_band(server: &Version, embedded_bands: &[u8]) -> Option<u8> {
    server_accepted_bands(server)
        .iter()
        .copied()
        .find(|b| embedded_bands.contains(b))
}

// ---------------------------------------------------------------------------
// Combined gate
// ---------------------------------------------------------------------------

/// Check driver/server admission and measured protocol assumptions.
///
/// Both conditions must hold simultaneously:
///
/// 1. Each endpoint is within the support window (`window_contains`).
/// 2. The server accepts the driver's native protocol band
///    (`band(driver) ∈ server_accepted_bands(server)`).
///
/// # Errors
///
/// Returns [`VersionError::Unsupported`] when either endpoint lies outside the
/// window, or [`VersionError::BandMismatch`] when the endpoints are in-window
/// but the server does not accept the driver's band.
pub fn check_supported(driver: &Version, server: &Version) -> Result<(), VersionError> {
    // Window check — each endpoint independently.
    if !window_contains(driver) {
        return Err(VersionError::Unsupported {
            component: "driver",
            found: driver.clone(),
        });
    }
    if !window_contains(server) {
        return Err(VersionError::Unsupported {
            component: "server",
            found: server.clone(),
        });
    }

    // Acceptance check: the server must accept the driver's native band.
    let driver_band = band(driver);
    match driver_band {
        Some(db) if server_accepted_bands(server).contains(&db) => Ok(()),
        // In-window but rejected (or unmapped — should not occur for any
        // currently-published TypeDB version; fail safe as a mismatch).
        _ => Err(VersionError::BandMismatch {
            driver: driver.clone(),
            server: server.clone(),
            driver_band: driver_band.unwrap_or(0),
            server_band: band(server).unwrap_or(0),
        }),
    }
}

/// Check admission using this build's embedded protocol assumptions.
///
/// This is the gate the embedded driver (the wheel / server binary / Node
/// binding) uses, as opposed to [`check_supported`], which gates an externally
/// **installed** single-band Python driver. The server is served when its
/// supported protocol band is present in `embedded_bands`.
///
/// The caller supplies `embedded_bands` from its compiled driver features;
/// core declares no band features and never hardcodes the embedded set.
///
/// # Errors
///
/// - [`VersionError::Unsupported`] when `server` is below the admission floor.
///   Newer lines reuse the newest measured protocol assumptions; they are
///   not tested or supported by this TypeBridge release.
/// - [`VersionError::EmbeddedUnavailable`] when `server` is in-window with
///   accepted bands, none of which this build compiled in.  Reachable only in
///   a non-default single-band build; the default build embeds every band an
///   in-window server accepts, so such a server is always served.
pub fn check_server_supported(server: &Version, embedded_bands: &[u8]) -> Result<(), VersionError> {
    // Keep the existing diagnostic class for servers below the admission floor.
    if !window_contains(server) {
        return Err(VersionError::Unsupported {
            component: "server",
            found: server.clone(),
        });
    }

    let accepted = server_accepted_bands(server);
    if accepted.is_empty() {
        // Defensive: every admitted version maps to a measured band set.
        return Err(VersionError::Unsupported {
            component: "server",
            found: server.clone(),
        });
    }

    if accepted.iter().any(|b| embedded_bands.contains(b)) {
        Ok(())
    } else {
        // In-window, mapped, but this build embeds no driver the server accepts.
        Err(VersionError::EmbeddedUnavailable {
            server: server.clone(),
        })
    }
}

// ---------------------------------------------------------------------------
// Feature gate (server capabilities by version line)
// ---------------------------------------------------------------------------

/// Server capabilities that only exist from a certain TypeDB version line.
///
/// Used to fail fast with an actionable versioned error instead of letting an
/// older server produce a syntax error for TypeQL it cannot parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feature {
    /// `@doc("...")` / `@meta("key", "value")` schema annotations (TypeDB 3.12+).
    SchemaAnnotations,
    /// `given` stage: parameterized multi-row query input (TypeDB 3.12+).
    GivenStage,
    /// `isset $x` (TypeDB 3.15+): a match reads an optional variable after
    /// `isset`, and a write block is `if { isset $x; } then { .. }` instead
    /// of the write-stage `try { .. }`.
    IsSet,
}

impl Feature {
    /// Human-readable feature name for error messages.
    pub fn name(self) -> &'static str {
        match self {
            Feature::SchemaAnnotations => "schema annotations (@doc/@meta)",
            Feature::GivenStage => "given-stage parameterized queries",
            Feature::IsSet => "isset and if write blocks",
        }
    }

    /// The minimum server version that supports this feature.
    pub fn minimum_version(self) -> Version {
        match self {
            Feature::SchemaAnnotations => Version::new(3, 12, 0),
            Feature::GivenStage => Version::new(3, 12, 0),
            Feature::IsSet => Version::new(3, 15, 0),
        }
    }

    /// Feature-specific remediation for the versioned error message.
    pub fn remediation(self) -> &'static str {
        match self {
            Feature::SchemaAnnotations => "remove the annotations from the schema",
            Feature::GivenStage => "use per-row queries instead",
            Feature::IsSet => "write the block as try { .. } and read optionals without isset",
        }
    }
}

/// Check that `server` supports `feature`.
///
/// # Errors
///
/// Returns [`VersionError::FeatureUnsupported`] when the server predates the
/// feature's minimum version line.
pub fn check_feature_supported(feature: Feature, server: &Version) -> Result<(), VersionError> {
    let required = feature.minimum_version();
    if (server.major, server.minor) < (required.major, required.minor) {
        return Err(VersionError::FeatureUnsupported {
            feature: feature.name(),
            server: server.clone(),
            required,
            remediation: feature.remediation(),
        });
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// HTTP probe helpers (pure / unit-testable)
// ---------------------------------------------------------------------------

/// Stable TLS configuration failures for explicit HTTPS version probes.
///
/// This type is deliberately separate from [`VersionError`].  `VersionError`
/// is a released, exhaustively matchable API, while TLS configuration is an
/// additive transport concern.  Callers can match these variants (or use
/// [`TlsConfigurationError::code`]) without parsing an operating-system error
/// string.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TlsConfigurationError {
    /// The platform trust store could not provide any usable roots.
    NativeRootsUnavailable,
    /// The configured custom root path does not identify a regular file.
    CustomRootCaNotFile {
        /// Path supplied by the caller.
        path: PathBuf,
    },
    /// The configured custom root file could not be read.
    CustomRootCaUnreadable {
        /// Path supplied by the caller.
        path: PathBuf,
    },
    /// The custom root bundle exceeds the bounded pre-I/O parser budget.
    CustomRootCaTooLarge {
        /// Path supplied by the caller.
        path: PathBuf,
    },
    /// The custom root file is empty, malformed, contains non-certificate PEM
    /// blocks, or contains a certificate that rustls cannot use as a root.
    CustomRootCaInvalidPem {
        /// Path supplied by the caller.
        path: PathBuf,
    },
    /// The statically selected rustls protocol configuration could not be
    /// constructed.
    ClientConfiguration,
}

impl TlsConfigurationError {
    /// Return the stable machine-readable diagnostic code.
    #[must_use]
    pub const fn code(&self) -> type_bridge_contract::error_code::ErrorCode {
        match self {
            Self::NativeRootsUnavailable => {
                type_bridge_contract::error_code::ErrorCode::TLS_NATIVE_ROOTS_UNAVAILABLE
            }
            Self::CustomRootCaNotFile { .. } => {
                type_bridge_contract::error_code::ErrorCode::TLS_CUSTOM_ROOT_CA_NOT_FILE
            }
            Self::CustomRootCaUnreadable { .. } => {
                type_bridge_contract::error_code::ErrorCode::TLS_CUSTOM_ROOT_CA_UNREADABLE
            }
            Self::CustomRootCaTooLarge { .. } => {
                type_bridge_contract::error_code::ErrorCode::TLS_CUSTOM_ROOT_CA_TOO_LARGE
            }
            Self::CustomRootCaInvalidPem { .. } => {
                type_bridge_contract::error_code::ErrorCode::TLS_CUSTOM_ROOT_CA_INVALID_PEM
            }
            Self::ClientConfiguration => {
                type_bridge_contract::error_code::ErrorCode::TLS_CLIENT_CONFIGURATION_INVALID
            }
        }
    }
}

impl fmt::Display for TlsConfigurationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TLS configuration error [{}]: ", self.code())?;
        match self {
            Self::NativeRootsUnavailable => {
                write!(
                    f,
                    "the platform trust store contains no usable certificates"
                )
            }
            Self::CustomRootCaNotFile { path } => write!(
                f,
                "custom root CA path is not a regular file: {}",
                path.display()
            ),
            Self::CustomRootCaUnreadable { path } => {
                write!(f, "custom root CA file cannot be read: {}", path.display())
            }
            Self::CustomRootCaTooLarge { path } => write!(
                f,
                "custom root CA file exceeds the 1 MiB bundle limit: {}",
                path.display()
            ),
            Self::CustomRootCaInvalidPem { path } => write!(
                f,
                "custom root CA file is not a valid PEM certificate bundle: {}",
                path.display()
            ),
            Self::ClientConfiguration => {
                write!(
                    f,
                    "the rustls client configuration could not be constructed"
                )
            }
        }
    }
}

impl std::error::Error for TlsConfigurationError {}

/// Failure returned by an explicit HTTP/HTTPS version probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionProbeError {
    /// Network, HTTP status, response parsing, or version parsing failure.
    Probe(VersionError),
    /// TLS trust material failed validation before any request was sent.
    TlsConfiguration(TlsConfigurationError),
}

impl VersionProbeError {
    /// Collapse the additive probe error onto the released [`VersionError`]
    /// surface used by [`server_version`].
    #[must_use]
    pub fn into_version_error(self) -> VersionError {
        match self {
            Self::Probe(error) => error,
            Self::TlsConfiguration(error) => VersionError::Probe(error.to_string()),
        }
    }
}

impl From<VersionError> for VersionProbeError {
    fn from(value: VersionError) -> Self {
        Self::Probe(value)
    }
}

impl From<TlsConfigurationError> for VersionProbeError {
    fn from(value: TlsConfigurationError) -> Self {
        Self::TlsConfiguration(value)
    }
}

impl fmt::Display for VersionProbeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Probe(error) => error.fmt(f),
            Self::TlsConfiguration(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for VersionProbeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Probe(error) => Some(error),
            Self::TlsConfiguration(error) => Some(error),
        }
    }
}

const MAX_CUSTOM_ROOT_CA_BYTES: u64 = 1024 * 1024;

fn validate_custom_root_pem_shape(
    configured_path: &Path,
    bytes: &[u8],
) -> Result<(), TlsConfigurationError> {
    const BEGIN_CERTIFICATE: &[u8] = b"-----BEGIN CERTIFICATE-----";
    const END_CERTIFICATE: &[u8] = b"-----END CERTIFICATE-----";

    let invalid = || TlsConfigurationError::CustomRootCaInvalidPem {
        path: configured_path.to_path_buf(),
    };
    let mut cursor = 0usize;
    let mut certificate_count = 0usize;

    while cursor < bytes.len() {
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        if cursor == bytes.len() {
            break;
        }
        if !bytes[cursor..].starts_with(BEGIN_CERTIFICATE) {
            return Err(invalid());
        }

        let body_start = cursor + BEGIN_CERTIFICATE.len();
        let end_offset = bytes[body_start..]
            .windows(END_CERTIFICATE.len())
            .position(|window| window == END_CERTIFICATE)
            .ok_or_else(&invalid)?;
        cursor = body_start + end_offset + END_CERTIFICATE.len();
        if bytes
            .get(cursor)
            .is_some_and(|byte| !byte.is_ascii_whitespace())
        {
            return Err(invalid());
        }
        certificate_count += 1;
    }

    if certificate_count == 0 {
        return Err(invalid());
    }
    Ok(())
}

fn parse_custom_root_store(
    configured_path: &Path,
    bytes: &[u8],
) -> Result<rustls::RootCertStore, TlsConfigurationError> {
    // Every vendored driver consumes the bundle through `read_to_string`, so
    // reject non-UTF-8 material at the shared boundary instead of allowing
    // different bands to classify the same bytes differently.
    std::str::from_utf8(bytes).map_err(|_| TlsConfigurationError::CustomRootCaInvalidPem {
        path: configured_path.to_path_buf(),
    })?;
    // `rustls-pemfile` intentionally skips text outside recognised PEM
    // sections and silently ignores unknown section labels. A trust bundle is
    // a closed input, so reject that material before asking it to decode the
    // certificate bodies.
    validate_custom_root_pem_shape(configured_path, bytes)?;

    let mut reader = BufReader::new(bytes);
    let mut roots = rustls::RootCertStore::empty();
    let mut certificate_count = 0usize;

    loop {
        let item = rustls_pemfile::read_one(&mut reader).map_err(|_| {
            TlsConfigurationError::CustomRootCaInvalidPem {
                path: configured_path.to_path_buf(),
            }
        })?;
        let Some(item) = item else {
            break;
        };
        let rustls_pemfile::Item::X509Certificate(certificate) = item else {
            return Err(TlsConfigurationError::CustomRootCaInvalidPem {
                path: configured_path.to_path_buf(),
            });
        };
        roots
            .add(certificate)
            .map_err(|_| TlsConfigurationError::CustomRootCaInvalidPem {
                path: configured_path.to_path_buf(),
            })?;
        certificate_count += 1;
    }

    if certificate_count == 0 {
        return Err(TlsConfigurationError::CustomRootCaInvalidPem {
            path: configured_path.to_path_buf(),
        });
    }

    Ok(roots)
}

/// One bounded, validated snapshot of a custom root CA bundle.
///
/// This is a hidden cross-crate implementation seam for the secure TypeDB
/// runtime. Path-based loaders retain both the resolved source parent and the
/// exact source file used for the bounded read; external path authorities can
/// instead supply already-captured bytes. Both paths copy the accepted bytes
/// once into a private snapshot. HTTP trust is built from cached parsed roots.
/// Driver-band lowering is allowed to read only the snapshot handle:
/// `/dev/fd/<fd>` where that path is `/proc`-backed (Linux), a private named
/// snapshot file on the remaining Unixes (macOS `/dev/fd` shares the open
/// file description, so re-opening it would inherit the descriptor offset),
/// or the current handle-derived path while Windows no-write/no-delete
/// handles keep both the snapshot parent and file pinned.
#[doc(hidden)]
#[derive(Clone)]
pub struct RetainedCustomRootCa(Arc<RetainedCustomRootCaInner>);

struct RetainedCustomRootCaInner {
    configured_path: PathBuf,
    bytes: Arc<[u8]>,
    roots: rustls::RootCertStore,
    // Path-based loaders retain their exact source identity. Authorities that
    // already captured bytes through their own directory handle do not need
    // to reopen or retain the caller-controlled source name here.
    _source_directory: Option<Dir>,
    _source_file: Option<std::fs::File>,
    snapshot_file: Mutex<Option<std::fs::File>>,
    #[cfg(windows)]
    snapshot_directory: Option<Dir>,
    #[cfg(any(
        windows,
        all(unix, not(any(target_os = "linux", target_os = "android")))
    ))]
    snapshot_path: PathBuf,
}

impl Drop for RetainedCustomRootCaInner {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            // The snapshot file and its parent deliberately deny delete
            // sharing while the material is live. Close those handles before
            // removing the private name and directory.
            let snapshot = match self.snapshot_file.get_mut() {
                Ok(snapshot) => snapshot,
                Err(poisoned) => poisoned.into_inner(),
            };
            drop(snapshot.take());
            drop(self.snapshot_directory.take());
            let _ = std::fs::remove_file(&self.snapshot_path);
            if let Some(parent) = self.snapshot_path.parent() {
                let _ = std::fs::remove_dir(parent);
            }
        }
        #[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
        {
            // The named snapshot lives in a private single-use directory;
            // remove both once no retained path is exposed anymore.
            let _ = std::fs::remove_file(&self.snapshot_path);
            if let Some(parent) = self.snapshot_path.parent() {
                let _ = std::fs::remove_dir(parent);
            }
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn create_custom_root_snapshot(
    configured_path: &Path,
    bytes: &[u8],
) -> Result<std::fs::File, TlsConfigurationError> {
    // `tempfile()` is anonymous on Unix. Only the retained descriptor can
    // reach this immutable-by-convention snapshot; configured-path writes,
    // renames, and parent swaps cannot change what a driver reads. This
    // requires the `/proc`-backed `/dev/fd` that hands every open of the
    // snapshot path an independent open file description, which only Linux
    // provides — the remaining Unixes use the named snapshot below.
    let mut snapshot =
        tempfile::tempfile().map_err(|_| TlsConfigurationError::CustomRootCaUnreadable {
            path: configured_path.to_path_buf(),
        })?;
    snapshot
        .write_all(bytes)
        .map_err(|_| TlsConfigurationError::CustomRootCaUnreadable {
            path: configured_path.to_path_buf(),
        })?;
    snapshot
        .flush()
        .map_err(|_| TlsConfigurationError::CustomRootCaUnreadable {
            path: configured_path.to_path_buf(),
        })?;
    snapshot.seek(SeekFrom::Start(0)).map_err(|_| {
        TlsConfigurationError::CustomRootCaUnreadable {
            path: configured_path.to_path_buf(),
        }
    })?;
    Ok(snapshot)
}

/// Create a private named snapshot for Unixes without a `/proc`-backed
/// `/dev/fd` (macOS and the BSDs), where opening `/dev/fd/<fd>` duplicates
/// the retained descriptor and would share its file offset. The snapshot
/// lives under a fresh mode-0700 temporary directory, so the configured
/// path's owner cannot influence what a driver reads from it.
#[cfg_attr(
    any(target_os = "linux", target_os = "android"),
    allow(dead_code, reason = "exercised directly by unit tests on Linux")
)]
#[cfg(unix)]
fn create_named_custom_root_snapshot(
    configured_path: &Path,
    bytes: &[u8],
) -> Result<(std::fs::File, PathBuf), TlsConfigurationError> {
    let unreadable = || TlsConfigurationError::CustomRootCaUnreadable {
        path: configured_path.to_path_buf(),
    };
    let temporary_directory = tempfile::Builder::new()
        .prefix("type-bridge-root-ca-")
        .tempdir()
        .map_err(|_| unreadable())?;
    let directory = Dir::open_ambient_dir(temporary_directory.path(), ambient_authority())
        .map_err(|_| unreadable())?;
    let snapshot_path = temporary_directory.path().join("root-ca.pem");
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(true)
        .create_new(true)
        .follow(FollowSymlinks::No);
    let mut snapshot = directory
        .open_with(Path::new("root-ca.pem"), &options)
        .map(cap_std::fs::File::into_std)
        .map_err(|_| unreadable())?;
    snapshot.write_all(bytes).map_err(|_| unreadable())?;
    snapshot.flush().map_err(|_| unreadable())?;
    snapshot
        .seek(SeekFrom::Start(0))
        .map_err(|_| unreadable())?;

    // Disable TempDir cleanup only after the complete snapshot exists; Drop
    // removes the private name and directory when the material retires.
    let retained_directory = temporary_directory.keep();
    debug_assert_eq!(snapshot_path.parent(), Some(retained_directory.as_path()));
    Ok((snapshot, snapshot_path))
}

#[cfg(windows)]
fn create_custom_root_snapshot(
    configured_path: &Path,
    bytes: &[u8],
) -> Result<(std::fs::File, Dir, PathBuf), TlsConfigurationError> {
    let temporary_directory = tempfile::Builder::new()
        .prefix("type-bridge-root-ca-")
        .tempdir()
        .map_err(|_| TlsConfigurationError::CustomRootCaUnreadable {
            path: configured_path.to_path_buf(),
        })?;
    let directory = Dir::open_ambient_dir(temporary_directory.path(), ambient_authority())
        .map_err(|_| TlsConfigurationError::CustomRootCaUnreadable {
            path: configured_path.to_path_buf(),
        })?;
    let snapshot_path = temporary_directory.path().join("root-ca.pem");
    let mut options = OpenOptions::new();
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    options
        .read(true)
        .write(true)
        .create_new(true)
        .follow(FollowSymlinks::No)
        .share_mode(FILE_SHARE_READ);
    let mut snapshot = directory
        .open_with(Path::new("root-ca.pem"), &options)
        .map(cap_std::fs::File::into_std)
        .map_err(|_| TlsConfigurationError::CustomRootCaUnreadable {
            path: configured_path.to_path_buf(),
        })?;
    snapshot
        .write_all(bytes)
        .map_err(|_| TlsConfigurationError::CustomRootCaUnreadable {
            path: configured_path.to_path_buf(),
        })?;
    snapshot
        .flush()
        .map_err(|_| TlsConfigurationError::CustomRootCaUnreadable {
            path: configured_path.to_path_buf(),
        })?;
    snapshot.seek(SeekFrom::Start(0)).map_err(|_| {
        TlsConfigurationError::CustomRootCaUnreadable {
            path: configured_path.to_path_buf(),
        }
    })?;

    // Disable TempDir cleanup only after the complete snapshot exists. The
    // retained handles above enforce no-write/no-delete semantics; Drop closes
    // them in the required order and removes this private namespace.
    let retained_directory = temporary_directory.keep();
    debug_assert_eq!(snapshot_path.parent(), Some(retained_directory.as_path()));
    Ok((snapshot, directory, snapshot_path))
}

#[cfg(not(any(unix, windows)))]
fn create_custom_root_snapshot(
    configured_path: &Path,
    _bytes: &[u8],
) -> Result<std::fs::File, TlsConfigurationError> {
    Err(TlsConfigurationError::CustomRootCaUnreadable {
        path: configured_path.to_path_buf(),
    })
}

impl fmt::Debug for RetainedCustomRootCa {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RetainedCustomRootCa")
            .field("configured_path", &self.0.configured_path)
            .field("bytes", &self.0.bytes.len())
            .finish_non_exhaustive()
    }
}

fn open_custom_root_parent_nofollow(
    path: &Path,
    configured_path: &Path,
) -> Result<(Dir, OsString), TlsConfigurationError> {
    let unreadable = || TlsConfigurationError::CustomRootCaUnreadable {
        path: configured_path.to_path_buf(),
    };
    let file_name = path
        .file_name()
        .map(OsString::from)
        .ok_or_else(unreadable)?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    // Anchor only at the filesystem root (or the current directory for a
    // relative path), then resolve each named directory through its preceding
    // retained descriptor. A single cap-std open with a multi-component path
    // would still be allowed to follow symlinks in intermediate components.
    let mut components = parent.components();
    let mut anchor = PathBuf::new();
    let mut saw_prefix = false;
    let mut saw_root = false;
    loop {
        match components.clone().next() {
            Some(Component::Prefix(prefix)) if !saw_prefix && !saw_root => {
                anchor.push(prefix.as_os_str());
                saw_prefix = true;
                let _ = components.next();
            }
            Some(Component::RootDir) if !saw_root => {
                anchor.push(Component::RootDir.as_os_str());
                saw_root = true;
                let _ = components.next();
            }
            _ => break,
        }
    }
    // Preserve Windows drive-relative semantics by using the drive prefix as
    // the ambient anchor; named components are still opened one at a time.
    if !saw_prefix && !saw_root {
        anchor.push(".");
    }

    let mut directory =
        Dir::open_ambient_dir(&anchor, ambient_authority()).map_err(|_| unreadable())?;
    let mut ancestors = Vec::new();
    for component in components {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                directory = match ancestors.pop() {
                    Some(parent) => parent,
                    None => directory
                        .open_parent_dir(ambient_authority())
                        .map_err(|_| unreadable())?,
                };
            }
            Component::Normal(name) => {
                let child = directory
                    .open_dir_nofollow(name)
                    .map_err(|_| unreadable())?;
                ancestors.push(directory);
                directory = child;
            }
            Component::Prefix(_) | Component::RootDir => return Err(unreadable()),
        }
    }

    Ok((directory, file_name))
}

impl RetainedCustomRootCa {
    /// Load and validate one already-physical custom root bundle without
    /// following any path component symlinks.
    ///
    /// Workspace and server callers use this entry point after their own
    /// confinement/canonicalization checks. All later HTTP and driver lowering
    /// consumes the cached roots or private byte snapshot.
    #[doc(hidden)]
    pub fn load(path: &Path) -> Result<Self, TlsConfigurationError> {
        Self::load_physical(path, path)
    }

    /// Resolve one raw binding path alias, then apply the physical no-follow
    /// loader while retaining the caller path in diagnostics.
    ///
    /// This entry point is deliberately distinct from [`Self::load`]: only
    /// language-binding inputs that have not already passed workspace or
    /// server confinement may follow a caller-supplied alias once.
    #[doc(hidden)]
    pub fn load_configured_alias(path: &Path) -> Result<Self, TlsConfigurationError> {
        Self::load_configured_alias_with_after_open(path, || {})
    }

    /// Validate and retain bytes already captured through an external path
    /// authority without reopening the diagnostic path.
    ///
    /// Server/workspace configuration loaders use this only after a bounded,
    /// regular-file read through their retained directory handle. All HTTP
    /// and driver consumers receive the private snapshot created here.
    #[doc(hidden)]
    pub fn load_captured_bytes(
        configured_path: &Path,
        bytes: Arc<[u8]>,
    ) -> Result<Self, TlsConfigurationError> {
        Self::from_captured_bytes(configured_path, bytes, None, None)
    }

    fn load_configured_alias_with_after_open<F>(
        configured_path: &Path,
        after_open: F,
    ) -> Result<Self, TlsConfigurationError>
    where
        F: FnOnce(),
    {
        let mut options = OpenOptions::new();
        options.read(true).follow(FollowSymlinks::Yes);
        // A directory must open (Windows needs backup semantics for that) so
        // the not-a-file classification below comes from the opened handle's
        // metadata on every platform, exactly as it does on Unix.
        options.maybe_dir(true);
        #[cfg(unix)]
        options.nonblock(true);
        #[cfg(windows)]
        {
            // Permit concurrent readers, but pin this exact opened identity
            // against writes, deletion, and replacement while it is captured.
            const FILE_SHARE_READ: u32 = 0x0000_0001;
            options.share_mode(FILE_SHARE_READ);
        }
        let file =
            cap_std::fs::File::open_ambient_with(configured_path, &options, ambient_authority())
                .map(cap_std::fs::File::into_std)
                .map_err(|_| TlsConfigurationError::CustomRootCaUnreadable {
                    path: configured_path.to_path_buf(),
                })?;

        // A raw binding path is allowed to traverse aliases, but it is opened
        // only once. Parent or final-component replacement after this point
        // cannot redirect the bytes consumed below.
        after_open();
        Self::load_open_file(configured_path, None, file)
    }

    fn load_physical(
        physical_path: &Path,
        configured_path: &Path,
    ) -> Result<Self, TlsConfigurationError> {
        let (directory, file_name) =
            open_custom_root_parent_nofollow(physical_path, configured_path)?;
        let mut options = OpenOptions::new();
        options.read(true).follow(FollowSymlinks::No);
        // A directory must open (Windows needs backup semantics for that) so
        // the not-a-file classification below comes from the opened handle's
        // metadata on every platform, exactly as it does on Unix.
        options.maybe_dir(true);
        #[cfg(unix)]
        options.nonblock(true);
        #[cfg(windows)]
        {
            // Permit the eager read-only opens performed by the vendored drivers,
            // but deny writes, deletion, and replacement while this handle lives.
            const FILE_SHARE_READ: u32 = 0x0000_0001;
            options.share_mode(FILE_SHARE_READ);
        }
        let file = directory
            .open_with(Path::new(&file_name), &options)
            .map(cap_std::fs::File::into_std)
            .map_err(|_| TlsConfigurationError::CustomRootCaUnreadable {
                path: configured_path.to_path_buf(),
            })?;
        Self::load_open_file(configured_path, Some(directory), file)
    }

    fn load_open_file(
        configured_path: &Path,
        source_directory: Option<Dir>,
        mut file: std::fs::File,
    ) -> Result<Self, TlsConfigurationError> {
        // Inspect and read the same open handle. The metadata check provides a
        // cheap rejection, while the limit-plus-one read remains authoritative if
        // another process grows the opened file.
        let before =
            file.metadata()
                .map_err(|_| TlsConfigurationError::CustomRootCaUnreadable {
                    path: configured_path.to_path_buf(),
                })?;
        if !before.is_file() {
            return Err(TlsConfigurationError::CustomRootCaNotFile {
                path: configured_path.to_path_buf(),
            });
        }
        if before.len() > MAX_CUSTOM_ROOT_CA_BYTES {
            return Err(TlsConfigurationError::CustomRootCaTooLarge {
                path: configured_path.to_path_buf(),
            });
        }

        let mut bytes = Vec::new();
        (&mut file)
            .take(MAX_CUSTOM_ROOT_CA_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| TlsConfigurationError::CustomRootCaUnreadable {
                path: configured_path.to_path_buf(),
            })?;
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_CUSTOM_ROOT_CA_BYTES {
            return Err(TlsConfigurationError::CustomRootCaTooLarge {
                path: configured_path.to_path_buf(),
            });
        }
        file.seek(SeekFrom::Start(0)).map_err(|_| {
            TlsConfigurationError::CustomRootCaUnreadable {
                path: configured_path.to_path_buf(),
            }
        })?;
        let mut verification_bytes = Vec::new();
        (&mut file)
            .take(MAX_CUSTOM_ROOT_CA_BYTES + 1)
            .read_to_end(&mut verification_bytes)
            .map_err(|_| TlsConfigurationError::CustomRootCaUnreadable {
                path: configured_path.to_path_buf(),
            })?;
        let after = file
            .metadata()
            .map_err(|_| TlsConfigurationError::CustomRootCaUnreadable {
                path: configured_path.to_path_buf(),
            })?;
        let timestamps_match = match (before.modified(), after.modified()) {
            (Ok(before), Ok(after)) => before == after,
            (Err(_), Err(_)) => true,
            _ => false,
        };
        if before.len() != after.len()
            || before.len() != u64::try_from(bytes.len()).unwrap_or(u64::MAX)
            || bytes != verification_bytes
            || !timestamps_match
        {
            return Err(TlsConfigurationError::CustomRootCaUnreadable {
                path: configured_path.to_path_buf(),
            });
        }
        file.seek(SeekFrom::Start(0)).map_err(|_| {
            TlsConfigurationError::CustomRootCaUnreadable {
                path: configured_path.to_path_buf(),
            }
        })?;
        Self::from_captured_bytes(configured_path, bytes.into(), source_directory, Some(file))
    }

    fn from_captured_bytes(
        configured_path: &Path,
        bytes: Arc<[u8]>,
        source_directory: Option<Dir>,
        source_file: Option<std::fs::File>,
    ) -> Result<Self, TlsConfigurationError> {
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_CUSTOM_ROOT_CA_BYTES {
            return Err(TlsConfigurationError::CustomRootCaTooLarge {
                path: configured_path.to_path_buf(),
            });
        }
        let roots = parse_custom_root_store(configured_path, &bytes)?;

        #[cfg(any(target_os = "linux", target_os = "android"))]
        let snapshot_file = create_custom_root_snapshot(configured_path, &bytes)?;
        #[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
        let (snapshot_file, snapshot_path) =
            create_named_custom_root_snapshot(configured_path, &bytes)?;
        #[cfg(windows)]
        let (snapshot_file, snapshot_directory, snapshot_path) =
            create_custom_root_snapshot(configured_path, &bytes)?;
        #[cfg(not(any(unix, windows)))]
        let snapshot_file = create_custom_root_snapshot(configured_path, &bytes)?;

        Ok(Self(Arc::new(RetainedCustomRootCaInner {
            configured_path: configured_path.to_path_buf(),
            bytes,
            roots,
            _source_directory: source_directory,
            _source_file: source_file,
            snapshot_file: Mutex::new(Some(snapshot_file)),
            #[cfg(windows)]
            snapshot_directory: Some(snapshot_directory),
            #[cfg(any(
                windows,
                all(unix, not(any(target_os = "linux", target_os = "android")))
            ))]
            snapshot_path,
        })))
    }

    /// Invoke one eager driver lowering operation with a path pinned to the
    /// private captured-byte snapshot.
    ///
    /// The closure must consume the file synchronously.  This matches all
    /// three supported driver constructors, which read the PEM before they
    /// return their TLS configuration object.
    #[doc(hidden)]
    pub fn with_driver_root_path<T>(
        &self,
        lower: impl FnOnce(&Path) -> T,
    ) -> Result<T, TlsConfigurationError> {
        let mut snapshot = self.0.snapshot_file.lock().map_err(|_| {
            TlsConfigurationError::CustomRootCaUnreadable {
                path: self.0.configured_path.clone(),
            }
        })?;
        let file =
            snapshot
                .as_mut()
                .ok_or_else(|| TlsConfigurationError::CustomRootCaUnreadable {
                    path: self.0.configured_path.clone(),
                })?;
        file.seek(SeekFrom::Start(0)).map_err(|_| {
            TlsConfigurationError::CustomRootCaUnreadable {
                path: self.0.configured_path.clone(),
            }
        })?;

        // Only the `/proc`-backed `/dev/fd` gives every open of the retained
        // path an independent open file description at offset zero; on the
        // remaining Unixes that open duplicates this descriptor, offset
        // included, so lowering hands out the named snapshot path instead.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let retained_path = {
            use std::os::fd::AsRawFd as _;
            PathBuf::from(format!("/dev/fd/{}", file.as_raw_fd()))
        };
        #[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
        let retained_path = self.0.snapshot_path.clone();

        #[cfg(windows)]
        let retained_path = winx::file::get_file_path(file).map_err(|_| {
            TlsConfigurationError::CustomRootCaUnreadable {
                path: self.0.configured_path.clone(),
            }
        })?;

        #[cfg(not(any(unix, windows)))]
        return Err(TlsConfigurationError::CustomRootCaUnreadable {
            path: self.0.configured_path.clone(),
        });

        #[cfg(any(unix, windows))]
        {
            Ok(lower(&retained_path))
        }
    }

    pub(crate) fn root_store(&self) -> rustls::RootCertStore {
        self.0.roots.clone()
    }

    #[cfg(test)]
    fn captured_bytes(&self) -> &[u8] {
        &self.0.bytes
    }
}

fn native_root_store_from_loaded(
    loaded: rustls_native_certs::CertificateResult,
) -> Result<rustls::RootCertStore, TlsConfigurationError> {
    let mut roots = rustls::RootCertStore::empty();
    let (valid_count, _) = roots.add_parsable_certificates(loaded.certs);
    if valid_count == 0 {
        return Err(TlsConfigurationError::NativeRootsUnavailable);
    }
    Ok(roots)
}

pub(crate) fn native_root_store() -> Result<rustls::RootCertStore, TlsConfigurationError> {
    // Platform stores are often heterogeneous. Individual unreadable or
    // malformed entries are not fatal when the same load produced at least
    // one certificate rustls can use.
    native_root_store_from_loaded(rustls_native_certs::load_native_certs())
}

pub(crate) fn tls_agent(
    roots: rustls::RootCertStore,
) -> Result<ureq::Agent, TlsConfigurationError> {
    tls_agent_with_handshake_timeout(roots, None)
}

pub(crate) fn tls_agent_with_handshake_timeout(
    roots: rustls::RootCertStore,
    handshake_timeout: Option<std::time::Duration>,
) -> Result<ureq::Agent, TlsConfigurationError> {
    // ureq's default rustls feature uses webpki roots.  Build the client
    // explicitly so `NativeRoots` means the operating-system store and a
    // custom mode trusts only the supplied PEM bundle.
    let config = rustls::ClientConfig::builder_with_provider(
        rustls::crypto::ring::default_provider().into(),
    )
    .with_protocol_versions(&[&rustls::version::TLS12, &rustls::version::TLS13])
    .map_err(|_| TlsConfigurationError::ClientConfiguration)?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(ureq::builder()
        .tls_connector(Arc::new(RustlsConnector(
            Arc::new(config),
            handshake_timeout,
        )))
        .redirects(0)
        .try_proxy_from_env(false)
        .build())
}

/// ureq's TLS hook over our rustls client configuration.
///
/// ureq's own rustls support is its `tls` feature, which also links
/// webpki-roots; this connector keeps the root store the caller chose.
struct RustlsConnector(Arc<rustls::ClientConfig>, Option<std::time::Duration>);

impl ureq::TlsConnector for RustlsConnector {
    fn connect(
        &self,
        dns_name: &str,
        mut io: Box<dyn ureq::ReadWrite>,
    ) -> Result<Box<dyn ureq::ReadWrite>, ureq::Error> {
        // URL hosts keep IPv6 brackets; server names do not.
        let host = dns_name
            .strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .unwrap_or(dns_name);
        let name = rustls::pki_types::ServerName::try_from(host)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidInput, error))?
            .to_owned();
        let mut connection = rustls::ClientConnection::new(Arc::clone(&self.0), name)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        if let Some(timeout) = self.1 {
            let socket = io
                .socket()
                .ok_or_else(|| std::io::Error::other("TLS handshake requires a bounded socket"))?;
            let read_timeout = socket.read_timeout()?;
            let write_timeout = socket.write_timeout()?;
            let result = connection.complete_io(&mut HandshakeIo {
                io: &mut io,
                deadline: std::time::Instant::now() + timeout,
                read_timeout,
                write_timeout,
            });
            if let Some(socket) = io.socket() {
                socket.set_read_timeout(read_timeout)?;
                socket.set_write_timeout(write_timeout)?;
            }
            result?;
        } else {
            connection.complete_io(&mut io)?;
        }
        Ok(Box::new(RustlsStream(rustls::StreamOwned::new(
            connection, io,
        ))))
    }
}

// Apply the remaining absolute handshake budget to each read/write, so a
// peer that trickles TLS records cannot restart the connection timeout.
struct HandshakeIo<'a> {
    io: &'a mut Box<dyn ureq::ReadWrite>,
    deadline: std::time::Instant,
    read_timeout: Option<std::time::Duration>,
    write_timeout: Option<std::time::Duration>,
}
impl HandshakeIo<'_> {
    fn remaining(
        &self,
        previous: Option<std::time::Duration>,
    ) -> std::io::Result<std::time::Duration> {
        let remaining = self
            .deadline
            .checked_duration_since(std::time::Instant::now())
            .filter(|duration| !duration.is_zero())
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "TLS handshake deadline exceeded",
                )
            })?;
        Ok(previous.map_or(remaining, |previous| previous.min(remaining)))
    }
}
impl std::io::Read for HandshakeIo<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let timeout = self.remaining(self.read_timeout)?;
        if let Some(socket) = self.io.socket() {
            socket.set_read_timeout(Some(timeout))?;
        }
        self.io.read(buffer)
    }
}
impl std::io::Write for HandshakeIo<'_> {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        let timeout = self.remaining(self.write_timeout)?;
        if let Some(socket) = self.io.socket() {
            socket.set_write_timeout(Some(timeout))?;
        }
        self.io.write(buffer)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.io.flush()
    }
}

#[derive(Debug)]
struct RustlsStream(rustls::StreamOwned<rustls::ClientConnection, Box<dyn ureq::ReadWrite>>);

impl ureq::ReadWrite for RustlsStream {
    fn socket(&self) -> Option<&std::net::TcpStream> {
        self.0.get_ref().socket()
    }
}

impl std::io::Read for RustlsStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buf)
    }
}

impl std::io::Write for RustlsStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

pub(crate) fn plaintext_agent() -> ureq::Agent {
    // The returned version authorizes the matching gRPC endpoint. Redirects
    // and ambient proxies could otherwise substitute a different authority.
    ureq::builder()
        .redirects(0)
        .try_proxy_from_env(false)
        .build()
}

/// Validate a custom root CA bundle without performing network I/O.
///
/// The file must be a regular file containing one or more PEM-encoded X.509
/// certificates and no other PEM block types.
pub fn validate_custom_root_ca(path: &Path) -> Result<(), TlsConfigurationError> {
    RetainedCustomRootCa::load_configured_alias(path).map(|_| ())
}

/// Derive the HTTP version endpoint URL from a gRPC-style address.
///
/// The address may be:
/// - `"host:port"` → host extracted, `port` discarded, HTTP port used.
/// - `"host"` → used as-is.
/// - `"scheme://host:port"` → scheme prefix stripped, then as above.
///
/// The default HTTP port is `8000`.  Pass `http_port` to override.
/// Pass `tls = true` to use `https://` instead of `http://`.
pub(crate) fn version_endpoint(address: &str, http_port: u16, tls: bool) -> String {
    // Strip any scheme prefix (e.g. "typedb://", "grpc://", "https://").
    let without_scheme = if let Some(pos) = address.find("://") {
        &address[pos + 3..]
    } else {
        address
    };

    // Extract host: drop trailing ":port" if present.
    let host = if let Some(colon_pos) = without_scheme.rfind(':') {
        &without_scheme[..colon_pos]
    } else {
        without_scheme
    };

    let scheme = if tls { "https" } else { "http" };
    format!("{scheme}://{host}:{http_port}/v1/version")
}

/// Parse the JSON body returned by TypeDB's `GET /v1/version` endpoint.
///
/// Expected shape: `{"distribution": "TypeDB CE", "version": "3.13.6"}`.
/// Any deviation — including a missing `version` field or an unparseable
/// version string — is returned as [`VersionError::Probe`].
pub(crate) fn parse_version_response(json: &str) -> Result<Version, VersionError> {
    let value: serde_json::Value = serde_json::from_str(json).map_err(|e| {
        VersionError::Probe(format!("failed to parse version response as JSON: {e}"))
    })?;

    let version_str = value
        .get("version")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            VersionError::Probe("version response JSON missing the \"version\" field".to_string())
        })?;

    version_str.parse::<Version>().map_err(|e| {
        VersionError::Probe(format!(
            "could not parse version field {version_str:?}: {e}"
        ))
    })
}

// ---------------------------------------------------------------------------
// HTTP probe (network)
// ---------------------------------------------------------------------------

use type_bridge_contract::failure::TransportKind;

const UNREACHABLE_PREFIX: &str = "could not reach TypeDB HTTP version endpoint: ";
const UNREACHABLE_GUIDANCE: &str =
    "; ensure the TypeDB HTTP endpoint is reachable and that the port is correct";

/// Request failure with TypeBridge-owned guidance; the URL and provider prose stay out.
fn probe_unreachable(kind: TransportKind) -> VersionError {
    VersionError::Probe(format!(
        "{UNREACHABLE_PREFIX}{}{UNREACHABLE_GUIDANCE}",
        kind.description()
    ))
}

fn probe_transport_failure(kind: TransportKind) -> VersionError {
    VersionError::Probe(format!(
        "HTTP version request failed: {}",
        kind.description()
    ))
}

fn transport_source_kind(
    error: &(dyn std::error::Error + 'static),
    remaining: u8,
) -> Option<TransportKind> {
    if remaining == 0 {
        return None;
    }
    if error.is::<rustls::Error>() {
        return Some(TransportKind::Tls);
    }
    if let Some(error) = error.downcast_ref::<std::io::Error>() {
        if let Some(kind) = error
            .get_ref()
            .and_then(|source| transport_source_kind(source, remaining - 1))
        {
            return Some(kind);
        }
        let kind = match error.kind() {
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => TransportKind::Timeout,
            std::io::ErrorKind::ConnectionRefused => TransportKind::Unavailable,
            std::io::ErrorKind::BrokenPipe
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::NotConnected => TransportKind::Closed,
            _ => TransportKind::Other,
        };
        if kind != TransportKind::Other {
            return Some(kind);
        }
    }
    error
        .source()
        .and_then(|source| transport_source_kind(source, remaining - 1))
}

fn io_transport_kind(error: &std::io::Error) -> Option<TransportKind> {
    transport_source_kind(error, 8)
}

fn http_transport_kind(error: &ureq::Error) -> TransportKind {
    if let Some(kind) = transport_source_kind(error, 8) {
        return kind;
    }
    match error {
        ureq::Error::Status(401 | 403, _) => TransportKind::Authentication,
        ureq::Error::Status(408 | 504, _) => TransportKind::Timeout,
        ureq::Error::Status(502 | 503, _) => TransportKind::Unavailable,
        ureq::Error::Transport(error) => match error.kind() {
            ureq::ErrorKind::Dns
            | ureq::ErrorKind::ConnectionFailed
            | ureq::ErrorKind::ProxyConnect => TransportKind::Unavailable,
            ureq::ErrorKind::ProxyUnauthorized => TransportKind::Authentication,
            ureq::ErrorKind::InsecureRequestHttpsOnly => TransportKind::Tls,
            _ => TransportKind::Other,
        },
        _ => TransportKind::Other,
    }
}

fn server_version_request(request: ureq::Request) -> Result<Version, VersionError> {
    server_version_request_with_timeout(request, VERSION_PROBE_TIMEOUT)
}

fn server_version_request_with_timeout(
    request: ureq::Request,
    timeout: Duration,
) -> Result<Version, VersionError> {
    let response = request
        .timeout(timeout)
        .call()
        .map_err(|error| probe_unreachable(http_transport_kind(&error)))?;
    let mut response_body = Vec::with_capacity(MAX_VERSION_RESPONSE_BYTES + 1);
    response
        .into_reader()
        .take((MAX_VERSION_RESPONSE_BYTES + 1) as u64)
        .read_to_end(&mut response_body)
        .map_err(|error| {
            probe_transport_failure(io_transport_kind(&error).unwrap_or(TransportKind::Other))
        })?;
    if response_body.len() > MAX_VERSION_RESPONSE_BYTES {
        return Err(VersionError::Probe(format!(
            "HTTP version response exceeds the {MAX_VERSION_RESPONSE_BYTES}-byte limit"
        )));
    }
    let response_body = std::str::from_utf8(&response_body)
        .map_err(|_| VersionError::Probe("HTTP version response is not valid UTF-8".to_owned()))?;

    parse_version_response(response_body).map_err(|e| match e {
        VersionError::Probe(_) => {
            VersionError::Probe("HTTP version response is invalid".to_owned())
        }
        other => other,
    })
}

/// Query the TypeDB HTTP API over plaintext HTTP.
///
/// This function never constructs a TLS client and is the only explicit probe
/// used by [`crate::version::server_version`] when its released `tls` argument
/// is `false`.
///
/// # Errors
///
/// Returns [`VersionProbeError::Probe`] for any network, HTTP, or response
/// parsing failure.
pub fn server_version_plaintext(
    address: &str,
    http_port: u16,
) -> Result<Version, VersionProbeError> {
    let url = version_endpoint(address, http_port, false);
    server_version_request(plaintext_agent().get(&url)).map_err(VersionProbeError::Probe)
}

/// Query the TypeDB HTTP API over HTTPS using native system trust roots.
///
/// Native roots are loaded eagerly, before the request is constructed.  This
/// enabled path does not retry through [`server_version_plaintext`].
///
/// # Errors
///
/// Returns [`VersionProbeError::TlsConfiguration`] if native roots cannot be
/// loaded, or [`VersionProbeError::Probe`] for network, HTTP, or response
/// parsing failures.
pub fn server_version_native_roots(
    address: &str,
    http_port: u16,
) -> Result<Version, VersionProbeError> {
    let agent = tls_agent(native_root_store()?)?;
    let url = version_endpoint(address, http_port, true);
    server_version_request(agent.get(&url)).map_err(VersionProbeError::Probe)
}

/// Query the TypeDB HTTP API over HTTPS using only a custom root CA bundle.
///
/// The PEM bundle is loaded and validated before a request is constructed.
/// This enabled path does not retry through [`server_version_plaintext`].
///
/// # Errors
///
/// Returns [`VersionProbeError::TlsConfiguration`] for an unreadable or
/// invalid root bundle, or [`VersionProbeError::Probe`] for network, HTTP, or
/// response parsing failures.
pub fn server_version_custom_root_ca(
    address: &str,
    http_port: u16,
    root_ca: &Path,
) -> Result<Version, VersionProbeError> {
    let material = RetainedCustomRootCa::load_configured_alias(root_ca)?;
    server_version_retained_custom_root_ca(address, http_port, &material)
}

/// Query the HTTPS version endpoint from already retained custom-root
/// material.
///
/// This hidden cross-crate seam prevents the secure runtime from reopening a
/// caller-controlled path after it has lowered the TypeDB driver bands.
#[doc(hidden)]
pub fn server_version_retained_custom_root_ca(
    address: &str,
    http_port: u16,
    material: &RetainedCustomRootCa,
) -> Result<Version, VersionProbeError> {
    let agent = tls_agent(material.root_store())?;
    let url = version_endpoint(address, http_port, true);
    server_version_request(agent.get(&url)).map_err(VersionProbeError::Probe)
}

/// Query the TypeDB HTTP API for the server version.
///
/// This is the released Boolean adapter.  `false` delegates to
/// [`server_version_plaintext`]; `true` delegates to
/// [`server_version_native_roots`].  New code that carries a typed TLS policy
/// should call the explicit function matching that policy.
///
/// # Errors
///
/// Returns [`VersionError::Probe`] for any TLS configuration, network, HTTP,
/// or parse failure.  The probe never silently returns a default.
pub fn server_version(address: &str, http_port: u16, tls: bool) -> Result<Version, VersionError> {
    let result = if tls {
        server_version_native_roots(address, http_port)
    } else {
        server_version_plaintext(address, http_port)
    };
    result.map_err(VersionProbeError::into_version_error)
}

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors produced by the version gate.
///
/// The `Display` impl produces human-readable messages that always name the
/// detected version(s) and the supported range or compatible-band remediation.
/// Protocol band numbers are **never** used alone in user-facing text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionError {
    /// One endpoint is below the minimum admitted version.
    ///
    /// Since 2.3.2 this existing variant is no longer produced for versions
    /// above the newest measured line; those are admitted with a warning.
    Unsupported {
        /// Which endpoint (`"driver"` or `"server"`).
        component: &'static str,
        /// The version that was detected.
        found: Version,
    },
    /// Both endpoints are in-window but speak different protocol bands.
    BandMismatch {
        /// The driver version.
        driver: Version,
        /// The server version.
        server: Version,
        /// Band of the driver.
        driver_band: u8,
        /// Band of the server.
        server_band: u8,
    },
    /// An in-window server whose protocol band is mapped, but this build of
    /// type-bridge did not embed a driver for that band.
    ///
    /// Only reachable in a non-default single-band build — the default build
    /// embeds every band, so any in-window server is served.
    EmbeddedUnavailable {
        /// The server version that has no embedded driver in this build.
        server: Version,
    },
    /// The HTTP probe failed (network, HTTP, or response-parse error).
    Probe(String),
    /// A version string could not be parsed.
    Parse(String),
    /// The server is in-window but predates a feature the schema requires.
    FeatureUnsupported {
        /// Human-readable feature name.
        feature: &'static str,
        /// The detected server version.
        server: Version,
        /// The minimum server version that supports the feature.
        required: Version,
        /// Feature-specific remediation appended to the error message.
        remediation: &'static str,
    },
    /// The server refused the embedded driver's network protocol at connect.
    ///
    /// Reached when a declared server version names a line the server is not
    /// on; detection reads the real version and refuses earlier.
    ProtocolRefused {
        /// The embedded driver's version.
        driver: Version,
        /// The server's own refusal, whitespace-normalized.
        server_message: String,
    },
}

/// Human-readable admission range used consistently in error messages.
/// Kept in step with [`MIN_SUPPORTED`] by a test; there is no upper refusal.
const WINDOW_HUMAN: &str = "3.16.0-rc0 or newer";

impl VersionError {
    /// Retain fixed HTTP probe diagnoses and locally authored version evidence.
    /// Unrecognized legacy probe strings may contain provider values.
    #[doc(hidden)]
    #[must_use]
    pub fn redacted_probe_description(&self) -> String {
        match self {
            Self::Probe(message) => {
                let fixed_transport = message
                    .strip_prefix("HTTP version request failed: ")
                    .or_else(|| {
                        message
                            .strip_prefix(UNREACHABLE_PREFIX)
                            .and_then(|rest| rest.strip_suffix(UNREACHABLE_GUIDANCE))
                    })
                    .and_then(TransportKind::from_description)
                    .is_some();
                if fixed_transport
                    || message
                        == &format!(
                            "HTTP version response exceeds the {MAX_VERSION_RESPONSE_BYTES}-byte limit"
                        )
                    || matches!(
                        message.as_str(),
                        "HTTP version response is not valid UTF-8"
                            | "HTTP version response is invalid"
                    )
                {
                    message.clone()
                } else {
                    format!(
                        "HTTP version request failed: {}",
                        TransportKind::Other.description()
                    )
                }
            }
            _ => self.to_string(),
        }
    }
}

impl fmt::Display for VersionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VersionError::Unsupported { component, found } => write!(
                f,
                "{component} version {found} is outside the admitted range ({WINDOW_HUMAN}); \
                 install a TypeDB {component} in the range {WINDOW_HUMAN}"
            ),
            VersionError::BandMismatch {
                driver,
                server,
                driver_band: _,
                server_band: _,
            } => {
                // Name the server line without prescribing an interpreter-incompatible
                // Python wheel; this core diagnostic is shared by every language.
                let server_line = format!("{}.{}", server.major, server.minor);
                write!(
                    f,
                    "driver {driver} is not protocol-compatible with server {server}; \
                     install a driver line supported by your interpreter and accepted \
                     by the server (server line {server_line}), or use a compatible \
                     server/interpreter combination"
                )
            }
            VersionError::EmbeddedUnavailable { server } => write!(
                f,
                "server {server} requires an embedded driver this build of type-bridge \
                 does not include; rebuild with default features (or use a type-bridge \
                 release built for this server line)"
            ),
            VersionError::Probe(msg) => write!(f, "version probe failed: {msg}"),
            VersionError::Parse(msg) => write!(f, "version parse error: {msg}"),
            VersionError::FeatureUnsupported {
                feature,
                server,
                required,
                remediation,
            } => {
                let required_line = format!("{}.{}", required.major, required.minor);
                write!(
                    f,
                    "{feature} require TypeDB {required_line} or newer; detected server \
                     {server} — upgrade the server to the {required_line} line or \
                     {remediation}"
                )
            }
            VersionError::ProtocolRefused {
                driver,
                server_message,
            } => write!(
                f,
                "the server does not speak the network protocol of driver {driver}; \
                 the server said: \"{server_message}\" Declare the server's real \
                 version, or leave it undeclared so it is read from the server"
            ),
        }
    }
}

impl std::error::Error for VersionError {}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod transport_diagnostic_tests {
    use super::*;

    #[test]
    fn http_transport_sources_keep_only_fixed_kinds() {
        let cases = [
            (
                std::io::Error::new(std::io::ErrorKind::TimedOut, "SECRET_SENTINEL"),
                TransportKind::Timeout,
            ),
            (
                std::io::Error::new(std::io::ErrorKind::ConnectionRefused, "SECRET_SENTINEL"),
                TransportKind::Unavailable,
            ),
            (
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    rustls::Error::General("SECRET_SENTINEL".to_owned()),
                ),
                TransportKind::Tls,
            ),
            (
                std::io::Error::new(std::io::ErrorKind::BrokenPipe, "SECRET_SENTINEL"),
                TransportKind::Closed,
            ),
            (
                std::io::Error::other("SECRET_SENTINEL timeout TLS"),
                TransportKind::Other,
            ),
        ];
        for (error, expected) in cases {
            let error = ureq::Error::from(error);
            let kind = http_transport_kind(&error);
            assert_eq!(kind, expected);
            let retained = probe_transport_failure(kind);
            assert_eq!(
                retained.redacted_probe_description(),
                format!("HTTP version request failed: {}", kind.description())
            );
            assert!(!format!("{retained:?}").contains("SECRET_SENTINEL"));
            let unreachable = probe_unreachable(kind);
            assert_eq!(
                unreachable.redacted_probe_description(),
                format!(
                    "could not reach TypeDB HTTP version endpoint: {}; ensure the TypeDB HTTP \
                     endpoint is reachable and that the port is correct",
                    kind.description()
                )
            );
        }
        let unauthorized = ureq::Error::Status(
            401,
            ureq::Response::new(401, "SECRET_SENTINEL", "SECRET_SENTINEL").unwrap(),
        );
        assert_eq!(
            http_transport_kind(&unauthorized),
            TransportKind::Authentication
        );
        assert!(
            !probe_unreachable(http_transport_kind(&unauthorized))
                .to_string()
                .contains("SECRET_SENTINEL")
        );
    }

    #[test]
    fn local_version_evidence_survives_and_unrecognized_probe_values_do_not() {
        let local = VersionError::Unsupported {
            component: "server",
            found: Version::new(3, 99, 0),
        };
        assert_eq!(local.redacted_probe_description(), local.to_string());
        let remote = VersionError::Probe("SECRET_SENTINEL timeout TLS".to_owned());
        assert_eq!(
            remote.redacted_probe_description(),
            "HTTP version request failed: other transport"
        );
        let forged = VersionError::Probe(format!(
            "{UNREACHABLE_PREFIX}timeout SECRET_SENTINEL{UNREACHABLE_GUIDANCE}"
        ));
        assert_eq!(
            forged.redacted_probe_description(),
            "HTTP version request failed: other transport"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TLS_TEMP_DIRECTORY: AtomicU64 = AtomicU64::new(0);

    // -- HTTPS through the rustls connector ------------------------------------

    const TEST_ROOT: &[u8] = include_bytes!("../../../../tests/fixtures/tls/root-ca.pem");
    const TEST_SERVER_CERT: &[u8] =
        include_bytes!("../../../../tests/fixtures/tls/server-cert.pem");
    const TEST_SERVER_KEY: &[u8] = include_bytes!("../../../../tests/fixtures/tls/server-key.pem");

    fn pem_roots(pem: &[u8]) -> rustls::RootCertStore {
        let mut roots = rustls::RootCertStore::empty();
        for cert in rustls_pemfile::certs(&mut &pem[..]) {
            roots
                .add(cert.expect("fixture certificate"))
                .expect("fixture root");
        }
        roots
    }

    /// Serve one HTTPS request on loopback with the test PKI's server
    /// certificate (valid for `localhost` and `127.0.0.1`); answer `ok`.
    fn serve_one_https_request() -> (u16, std::thread::JoinHandle<()>) {
        use std::io::{Read, Write};
        let certs = rustls_pemfile::certs(&mut &TEST_SERVER_CERT[..])
            .collect::<Result<Vec<_>, _>>()
            .expect("fixture server certificate");
        let key = rustls_pemfile::private_key(&mut &TEST_SERVER_KEY[..])
            .expect("fixture server key")
            .expect("one key");
        let config = rustls::ServerConfig::builder_with_provider(
            rustls::crypto::ring::default_provider().into(),
        )
        .with_safe_default_protocol_versions()
        .expect("server protocol versions")
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .expect("server certificate");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().expect("local address").port();
        let server = std::thread::spawn(move || {
            let (socket, _) = listener.accept().expect("accept");
            let connection = rustls::ServerConnection::new(Arc::new(config)).expect("session");
            let mut stream = rustls::StreamOwned::new(connection, socket);
            let mut request = Vec::new();
            let mut byte = [0u8; 1];
            // A client that refuses the certificate ends the handshake here.
            while !request.ends_with(b"\r\n\r\n") {
                match stream.read(&mut byte) {
                    Ok(1) => request.push(byte[0]),
                    _ => return,
                }
            }
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
            stream.conn.send_close_notify();
            let _ = stream.flush();
        });
        (port, server)
    }

    #[test]
    fn tls_agent_reaches_https_with_the_configured_root() {
        for host in ["localhost", "127.0.0.1"] {
            let (port, server) = serve_one_https_request();
            let agent = tls_agent(pem_roots(TEST_ROOT)).expect("TLS agent");
            let response = agent
                .get(&format!("https://{host}:{port}/"))
                .call()
                .expect("HTTPS request through the rustls connector");
            assert_eq!(response.into_string().expect("body"), "ok");
            server.join().expect("server thread");
        }
    }

    #[test]
    fn tls_agent_refuses_a_server_outside_the_configured_root() {
        let (port, server) = serve_one_https_request();
        // Another CA: the agent trusts only what it was given, never a
        // bundled or platform root.
        let other = include_bytes!("../tests/fixtures/valid-root.pem");
        let agent = tls_agent(pem_roots(other)).expect("TLS agent");
        let error = agent
            .get(&format!("https://localhost:{port}/"))
            .call()
            .expect_err("an untrusted server certificate is refused");
        assert_eq!(http_transport_kind(&error), TransportKind::Tls);
        server.join().expect("server thread");
    }

    // -- FromStr / Display ---------------------------------------------------

    #[test]
    fn parse_three_component() {
        let v: Version = "3.13.6".parse().unwrap();
        assert_eq!(v, Version::new(3, 13, 6));
    }

    #[test]
    fn parse_two_component_patch_zero() {
        let v: Version = "3.13".parse().unwrap();
        assert_eq!(v, Version::new(3, 13, 0));
    }

    #[test]
    fn parse_error_on_garbage() {
        assert!("not-a-version".parse::<Version>().is_err());
    }

    #[test]
    fn parse_prerelease_keeps_suffix_and_line() {
        for (text, minor, pre) in [
            ("3.16.0-rc0", 16, "rc0"),
            ("3.16.0-rc1", 16, "rc1"),
            ("3.0.0-alpha-9", 0, "alpha-9"),
            ("3.16.0-rc.1", 16, "rc.1"),
        ] {
            let v: Version = text.parse().unwrap();
            assert_eq!((v.major, v.minor, v.patch), (3, minor, 0));
            assert_eq!(v.pre.as_deref(), Some(pre));
            assert_eq!(v.to_string(), text);
        }
        assert!("3.16.0-rc0".parse::<Version>().unwrap() < Version::new(3, 16, 0));
        assert_ne!(
            "3.16.0-rc0".parse::<Version>().unwrap(),
            Version::new(3, 16, 0)
        );
    }

    #[test]
    fn parse_error_on_malformed_prerelease() {
        for text in [
            "3.16.x",
            "3.16.0-",
            "3.16.0-rc0.",
            "3.16.0-rc..1",
            "3.16.0-rc_0",
            "3.16.0-rc 0",
            "3.16.0-rc0+build",
            "3.16.0+build",
            "3.16-rc0",
            "-rc0",
            "3.16.0-rc0\n",
        ] {
            assert!(text.parse::<Version>().is_err(), "{text:?} must be refused");
        }
    }

    #[test]
    fn prerelease_is_admitted_as_its_line() {
        let rc: Version = "3.16.0-rc0".parse().unwrap();
        let release = Version::new(3, 16, 0);
        assert!(window_contains(&rc));
        assert!(!newer_than_measured(&rc));
        assert_eq!(semantic_profile_id(&rc), semantic_profile_id(&release));
        assert_eq!(band(&rc), band(&release));
        assert_eq!(server_accepted_bands(&rc), server_accepted_bands(&release));
        assert_eq!(check_server_supported(&rc, &[10]), Ok(()));
    }

    #[test]
    fn versions_order_by_semver_precedence() {
        let ascending = [
            "3.14.0-rc1",
            "3.14.0",
            "3.16.0-alpha",
            "3.16.0-rc.1",
            "3.16.0-rc.10",
            "3.16.0-rc.10.1",
            "3.16.0-rc0",
            "3.16.0-rc1",
            "3.16.0-rc10",
            "3.16.0",
            "3.16.1",
            "3.17.0",
        ];
        let versions: Vec<Version> = ascending.iter().map(|v| v.parse().unwrap()).collect();
        for pair in versions.windows(2) {
            assert!(pair[0] < pair[1], "{} < {}", pair[0], pair[1]);
            assert_eq!(
                pair[0].partial_cmp(&pair[1]),
                Some(std::cmp::Ordering::Less)
            );
        }
        // Numeric identifiers sort below alphanumeric ones.
        assert!("3.16.0-1".parse::<Version>().unwrap() < "3.16.0-a".parse().unwrap());
    }

    #[test]
    fn prerelease_numbers_compare_as_numbers_not_text() {
        let v = |s: &str| s.parse::<Version>().unwrap();
        // As text, "rc.10" sorts before "rc.9".
        assert!(v("3.16.0-rc.9") < v("3.16.0-rc.10"));
        // A number longer than u64 still compares as a number, by length.
        assert!(v("3.16.0-rc.99") < v("3.16.0-rc.123456789012345678901234567890"));
        // Equal precedence, different text: ordered, never `Equal`, not `==`.
        let (padded, plain) = (v("3.16.0-rc.01"), v("3.16.0-rc.1"));
        assert_ne!(padded, plain);
        assert_ne!(padded.cmp(&plain), std::cmp::Ordering::Equal);
        assert_eq!(padded.cmp(&plain), plain.cmp(&padded).reverse());
        assert!(padded > v("3.16.0-rc.0") && padded < v("3.16.0-rc.2"));
    }

    #[test]
    fn prerelease_of_the_floor_is_below_the_floor() {
        let floor_rc: Version = "3.16.0-alpha".parse().unwrap();
        assert!(floor_rc < *MIN_SUPPORTED);
        assert!(!window_contains(&floor_rc));
        assert_eq!(
            check_server_supported(&floor_rc, &[10]),
            Err(VersionError::Unsupported {
                component: "server",
                found: floor_rc.clone(),
            })
        );
        assert!(window_contains(&"3.16.0-rc0".parse().unwrap()));
        assert!(window_contains(&"3.16.1-rc0".parse().unwrap()));
    }

    #[test]
    fn version_round_trips_through_display_and_parse() {
        for text in ["3.14.0", "3.16.0-rc0", "3.16.0-rc.10", "3.0.0-alpha-9"] {
            let version: Version = text.parse().unwrap();
            assert_eq!(version.to_string(), text);
            assert_eq!(version.to_string().parse::<Version>().unwrap(), version);
        }
    }

    #[test]
    fn serde_keeps_release_shape_and_writes_prerelease() {
        let release = serde_json::to_value(Version::new(3, 14, 0)).unwrap();
        assert_eq!(
            release,
            serde_json::json!({"major": 3, "minor": 14, "patch": 0})
        );
        let rc: Version = "3.16.0-rc0".parse().unwrap();
        assert_eq!(
            serde_json::to_value(&rc).unwrap(),
            serde_json::json!({"major": 3, "minor": 16, "patch": 0, "pre": "rc0"})
        );
    }

    #[test]
    fn parse_error_on_single_component() {
        assert!("3".parse::<Version>().is_err());
    }

    #[test]
    fn display_round_trips() {
        let v = Version::new(3, 13, 6);
        assert_eq!(v.to_string(), "3.13.6");
        let v2 = Version::new(3, 13, 0);
        assert_eq!(v2.to_string(), "3.13.0");
    }

    // -- window_contains -----------------------------------------------------

    #[test]
    fn window_rejects_versions_below_floor() {
        assert!(!window_contains(&Version::new(3, 8, 0)));
        assert!(!window_contains(&Version::new(3, 10, 99)));
    }

    #[test]
    fn window_rejects_retired_lines_first_patch() {
        assert!(!window_contains(&Version::new(3, 11, 0)));
        assert!(!window_contains(&Version::new(3, 12, 0)));
        assert!(!window_contains(&Version::new(3, 13, 0)));
    }

    #[test]
    fn window_rejects_retired_lines_last_patch() {
        assert!(!window_contains(&Version::new(3, 14, 0)));
        assert!(!window_contains(&Version::new(3, 15, 99)));
        assert!(!window_contains(&Version::new(3, 11, 99)));
        assert!(!window_contains(&Version::new(3, 12, 99)));
        assert!(!window_contains(&Version::new(3, 13, 6)));
        assert!(!window_contains(&Version::new(3, 13, 99)));
    }

    #[test]
    fn window_accepts_3_16_0_rc0() {
        assert!(window_contains(&"3.16.0-rc0".parse().unwrap()));
    }

    #[test]
    fn window_accepts_the_3_16_line() {
        for version in [
            "3.16.0-rc0".parse().unwrap(),
            Version::new(3, 16, 0),
            Version::new(3, 16, 99),
        ] {
            assert!(window_contains(&version), "{version}");
            assert!(!newer_than_measured(&version), "{version}");
        }
    }

    #[test]
    fn server_3_16_prefers_band_10_and_shares_the_3_13_profile() {
        // Measured on 3.16.0-rc0: the 3.16.0-rc0 driver (band 10) and the
        // 3.14.0 driver (band 9) both connect; band 10 is native.
        let server: Version = "3.16.0-rc0".parse().unwrap();
        assert_eq!(server_accepted_bands(&server), &[10, 9]);
        assert_eq!(negotiate_server_band(&server, &[10]), Some(10));
        assert_eq!(negotiate_server_band(&server, &[9, 10]), Some(10));
        assert_eq!(negotiate_server_band(&server, &[9]), Some(9));
        assert_eq!(negotiate_server_band(&server, &[1]), None);
        assert_eq!(
            semantic_profile_id(&server),
            Some(TYPEDB_3_13_SEMANTIC_PROFILE_ID)
        );
        check_server_supported(&server, &[10]).expect("3.16.0-rc0 is in window");
    }

    #[test]
    fn newer_lines_use_the_newest_measured_profile_and_protocol() {
        let measured = Version::new(MAX_SUPPORTED_LINE.0, MAX_SUPPORTED_LINE.1, 0);
        assert!(!newer_than_measured(&Version::new(3, 16, 999)));
        for version in [Version::new(3, 17, 0), Version::new(4, 0, 0)] {
            assert!(window_contains(&version));
            assert!(newer_than_measured(&version));
            assert_eq!(
                semantic_profile_id(&version),
                semantic_profile_id(&measured)
            );
            assert_eq!(
                semantic_profile_id(&version),
                Some(TYPEDB_3_13_SEMANTIC_PROFILE_ID)
            );
            assert_eq!(band(&version), band(&measured));
            assert_eq!(
                server_accepted_bands(&version),
                server_accepted_bands(&measured)
            );
            assert_eq!(negotiate_server_band(&version, &[10]), Some(10));
            check_server_supported(&version, &[10]).unwrap();
            check_supported(&measured, &version).unwrap();
        }
    }

    #[test]
    fn window_rejects_2_9_0() {
        assert!(!window_contains(&Version::new(2, 9, 0)));
    }

    #[test]
    fn every_supported_patch_maps_to_its_frozen_semantic_profile() {
        for patch in [0, 1, 4, 5, 99] {
            assert_eq!(semantic_profile_id(&Version::new(3, 11, patch)), None);
            assert_eq!(semantic_profile_id(&Version::new(3, 12, patch)), None);
            assert_eq!(semantic_profile_id(&Version::new(3, 13, patch)), None);
            assert_eq!(semantic_profile_id(&Version::new(3, 14, patch)), None);
            assert_eq!(semantic_profile_id(&Version::new(3, 15, patch)), None);
            assert_eq!(
                semantic_profile_id(&Version::new(3, 16, patch)),
                Some(TYPEDB_3_13_SEMANTIC_PROFILE_ID)
            );
        }
    }

    #[test]
    fn unsupported_lines_have_no_semantic_profile() {
        for version in [Version::new(2, 12, 1), Version::new(3, 10, 99)] {
            assert_eq!(semantic_profile_id(&version), None);
        }
    }

    #[test]
    fn generated_packages_connect_only_on_the_listed_profile() {
        for retired in [Version::new(3, 11, 5), Version::new(3, 12, 1)] {
            assert_eq!(
                GeneratedPackageRelease::for_profile(&format!("typedb-{retired}/v1")),
                None
            );
        }
        assert_eq!(
            GeneratedPackageRelease::for_profile("typedb-3.14.0/v1"),
            None
        );
        assert!(GeneratedPackageRelease::for_profile(TYPEDB_3_13_SEMANTIC_PROFILE_ID).is_some());
    }

    // -- band ----------------------------------------------------------------

    #[test]
    fn retired_lines_have_no_active_band() {
        assert_eq!(band(&Version::new(3, 7, 0)), None);
        assert_eq!(band(&Version::new(3, 8, 1)), None);
        assert_eq!(band(&Version::new(3, 10, 4)), None);
    }

    #[test]
    fn retired_previous_lines_have_no_band() {
        assert_eq!(band(&Version::new(3, 11, 5)), None);
        assert_eq!(band(&Version::new(3, 12, 3)), None);
        assert_eq!(band(&Version::new(3, 13, 6)), None);
    }

    #[test]
    fn band_3_9_is_none() {
        // 3.9 was never released by TypeDB.
        assert_eq!(band(&Version::new(3, 9, 0)), None);
    }

    #[test]
    fn band_3_14_and_3_15_is_9_and_3_16_is_10() {
        assert_eq!(band(&Version::new(3, 14, 0)), Some(9));
        assert_eq!(band(&Version::new(3, 15, 0)), Some(9));
        assert_eq!(band(&Version::new(3, 16, 0)), Some(10));
        assert_eq!(band(&"3.16.0-rc0".parse().unwrap()), Some(10));
    }

    #[test]
    fn band_of_newer_lines_is_10() {
        assert_eq!(band(&Version::new(3, 17, 0)), Some(10));
    }

    #[test]
    fn band_2_x_is_none() {
        assert_eq!(band(&Version::new(2, 28, 0)), None);
    }

    // -- server_accepted_bands -------------------------------------------------

    #[test]
    fn retired_server_lines_accept_no_active_band() {
        assert!(server_accepted_bands(&Version::new(3, 8, 3)).is_empty());
        assert!(server_accepted_bands(&Version::new(3, 10, 4)).is_empty());
    }

    #[test]
    fn retired_previous_servers_have_no_active_band() {
        assert!(server_accepted_bands(&Version::new(3, 11, 5)).is_empty());
        assert!(server_accepted_bands(&Version::new(3, 12, 3)).is_empty());
        assert!(server_accepted_bands(&Version::new(3, 13, 6)).is_empty());
    }

    #[test]
    fn servers_accept_drivers_whose_protocol_is_not_newer() {
        // Measured: 3.14.0 refuses the 3.16.0-rc0 driver (protocol 8.3 against
        // 8.2) and accepts 3.14.0; 3.16.0-rc0 accepts both drivers.
        assert_eq!(server_accepted_bands(&Version::new(3, 14, 0)), &[9]);
        assert_eq!(server_accepted_bands(&Version::new(3, 15, 0)), &[9]);
        assert_eq!(server_accepted_bands(&Version::new(3, 16, 0)), &[10, 9]);
    }

    #[test]
    fn newer_server_uses_the_measured_set_and_retired_servers_remain_unmapped() {
        assert_eq!(server_accepted_bands(&Version::new(3, 17, 0)), &[10, 9]);
        assert!(server_accepted_bands(&Version::new(2, 28, 0)).is_empty());
    }

    // -- negotiate_server_band -------------------------------------------------

    #[test]
    fn negotiate_prefers_native_band_when_embedded() {
        // A build embedding bands 9 and 10 connects to a 3.16 server natively.
        assert_eq!(
            negotiate_server_band(&Version::new(3, 16, 0), &[9, 10]),
            Some(10)
        );
    }

    #[test]
    fn negotiate_3_14_requires_band9() {
        assert_eq!(
            negotiate_server_band(&Version::new(3, 14, 0), &[9, 10]),
            Some(9)
        );
        assert_eq!(negotiate_server_band(&Version::new(3, 14, 0), &[10]), None);
    }

    #[test]
    fn negotiate_none_when_no_overlap() {
        assert_eq!(negotiate_server_band(&Version::new(3, 11, 5), &[9]), None);
        assert_eq!(negotiate_server_band(&Version::new(3, 12, 3), &[9]), None);
        assert_eq!(negotiate_server_band(&Version::new(3, 13, 6), &[9]), None);
    }

    // -- check_supported -----------------------------------------------------

    #[test]
    fn check_retired_server_rejects_as_unsupported() {
        let err = check_supported(&Version::new(3, 16, 0), &Version::new(3, 10, 4)).unwrap_err();
        assert!(
            matches!(
                err,
                VersionError::Unsupported {
                    component: "server",
                    ..
                }
            ),
            "expected Unsupported(server), got {err:?}"
        );
    }

    #[test]
    fn check_retired_driver_rejects_as_unsupported() {
        let err = check_supported(&Version::new(3, 10, 0), &Version::new(3, 16, 0)).unwrap_err();
        assert!(
            matches!(
                err,
                VersionError::Unsupported {
                    component: "driver",
                    ..
                }
            ),
            "expected Unsupported(driver), got {err:?}"
        );
    }

    #[test]
    fn retired_driver_refuses_against_supported_servers() {
        for server in [Version::new(3, 16, 0), "3.16.0-rc0".parse().unwrap()] {
            for driver in [
                Version::new(3, 11, 5),
                Version::new(3, 12, 3),
                Version::new(3, 13, 6),
                Version::new(3, 14, 0),
                Version::new(3, 15, 0),
            ] {
                let error = check_supported(&driver, &server).unwrap_err();
                assert!(matches!(
                    error,
                    VersionError::Unsupported {
                        component: "driver",
                        ..
                    }
                ));
            }
        }
    }

    #[test]
    fn check_driver_3160_server_3160_accept() {
        assert!(check_supported(&Version::new(3, 16, 0), &Version::new(3, 16, 0)).is_ok());
    }

    #[test]
    fn retired_servers_refuse_before_band_negotiation() {
        for driver in [Version::new(3, 16, 0), "3.16.0-rc0".parse().unwrap()] {
            for server in [0, 5, 99].into_iter().flat_map(|patch| {
                [
                    Version::new(3, 11, patch),
                    Version::new(3, 12, patch),
                    Version::new(3, 13, patch),
                    Version::new(3, 14, patch),
                    Version::new(3, 15, patch),
                ]
            }) {
                let error = check_supported(&driver, &server).unwrap_err();
                assert!(
                    matches!(error, VersionError::Unsupported { component: "server", found } if found == server)
                );
            }
        }
    }

    #[test]
    fn check_band10_drivers_and_3_16_servers_accept_each_other() {
        // Measured: driver 3.16.0-rc0 against server 3.16.0-rc0.
        let window = || {
            [
                Version::new(3, 16, 0),
                "3.16.0-rc0".parse::<Version>().unwrap(),
            ]
        };
        for driver in window() {
            for server in window() {
                assert!(
                    check_supported(&driver, &server).is_ok(),
                    "{driver} x {server}"
                );
            }
        }
    }

    #[test]
    fn newer_driver_uses_the_newest_measured_band() {
        check_supported(&Version::new(3, 17, 0), &Version::new(3, 16, 0)).unwrap();
        check_supported(&Version::new(4, 0, 0), &Version::new(3, 16, 0)).unwrap();
    }

    #[test]
    fn check_driver_370_server_373_reject_window() {
        // 3.7.x is band-A-compatible but below the floor — window check fires.
        let err = check_supported(&Version::new(3, 7, 0), &Version::new(3, 7, 3)).unwrap_err();
        assert!(
            matches!(
                err,
                VersionError::Unsupported {
                    component: "driver",
                    ..
                }
            ),
            "expected Unsupported(driver), got {err:?}"
        );
    }

    #[test]
    fn check_server_2_28_reject_window() {
        let err = check_supported(&Version::new(3, 16, 0), &Version::new(2, 28, 0)).unwrap_err();
        assert!(
            matches!(
                err,
                VersionError::Unsupported {
                    component: "server",
                    ..
                }
            ),
            "expected Unsupported(server), got {err:?}"
        );
    }

    // -- check_server_supported ----------------------------------------------

    #[test]
    fn retired_servers_refuse_with_any_embedded_driver() {
        for server in [0, 5, 99].into_iter().flat_map(|patch| {
            [
                Version::new(3, 11, patch),
                Version::new(3, 13, patch),
                Version::new(3, 14, patch),
                Version::new(3, 15, patch),
            ]
        }) {
            for embedded in [&[10][..], &[9][..], &[1][..], &[][..]] {
                let error = check_server_supported(&server, embedded).unwrap_err();
                assert!(
                    matches!(error, VersionError::Unsupported { component: "server", found } if found == server)
                );
            }
        }
    }

    #[test]
    fn server_373_reject_window() {
        // Below the floor — window class, never a band/embedded message.
        let err = check_server_supported(&Version::new(3, 7, 3), &[10]).unwrap_err();
        assert!(
            matches!(
                err,
                VersionError::Unsupported {
                    component: "server",
                    ..
                }
            ),
            "expected Unsupported(server), got {err:?}"
        );
        assert!(
            err.to_string().contains("outside the admitted range"),
            "expected window message, got {err}"
        );
    }

    #[test]
    fn retired_3_12_server_is_unsupported_with_the_native_band() {
        let err = check_server_supported(&Version::new(3, 12, 3), &[10]).unwrap_err();
        assert!(
            matches!(
                err,
                VersionError::Unsupported {
                    component: "server",
                    ..
                }
            ),
            "expected Unsupported(server), got {err:?}"
        );
        assert!(err.to_string().contains("3.16.0-rc0 or newer"), "{err}");
    }

    #[test]
    fn servers_3_16_accept_band10() {
        assert!(check_server_supported(&"3.16.0-rc0".parse().unwrap(), &[10]).is_ok());
        assert!(check_server_supported(&Version::new(3, 16, 0), &[10]).is_ok());
    }

    #[test]
    fn server_3160_without_an_accepted_driver_is_unavailable() {
        let err = check_server_supported(&Version::new(3, 16, 0), &[1]).unwrap_err();
        assert!(
            matches!(err, VersionError::EmbeddedUnavailable { .. }),
            "expected EmbeddedUnavailable, got {err:?}"
        );
    }

    #[test]
    fn newer_servers_are_admitted_with_measured_protocol_assumptions() {
        check_server_supported(&Version::new(3, 17, 0), &[10]).unwrap();
        check_server_supported(&Version::new(4, 0, 0), &[10]).unwrap();
    }

    #[test]
    fn retired_server_is_unsupported_even_with_retained_bands() {
        let err = check_server_supported(&Version::new(3, 10, 4), &[10]).unwrap_err();
        assert!(
            matches!(
                err,
                VersionError::Unsupported {
                    component: "server",
                    ..
                }
            ),
            "expected Unsupported(server), got {err:?}"
        );
    }

    #[test]
    fn embedded_unavailable_message_names_server_no_forbidden_tokens() {
        let err = VersionError::EmbeddedUnavailable {
            server: Version::new(3, 11, 5),
        };
        let msg = err.to_string();
        assert!(
            msg.contains(&Version::new(3, 11, 5).to_string()),
            "missing server version: {msg}"
        );
        // The forbidden tokens must never appear in any gate message.
        for forbidden in ["band", "0.0.0"] {
            assert!(
                !msg.contains(forbidden),
                "embedded-unavailable message leaked forbidden token {forbidden:?}: {msg}"
            );
        }
    }

    #[test]
    fn check_server_supported_window_reject_no_forbidden_tokens() {
        // The window-class rejection from the embedded gate must also be clean.
        let err = check_server_supported(&Version::new(3, 7, 3), &[10]).unwrap_err();
        let msg = err.to_string();
        for forbidden in ["band", "0.0.0"] {
            assert!(
                !msg.contains(forbidden),
                "window rejection leaked forbidden token {forbidden:?}: {msg}"
            );
        }
    }

    // -- error Display -------------------------------------------------------

    #[test]
    fn unsupported_message_contains_version_and_window() {
        let err = VersionError::Unsupported {
            component: "server",
            found: Version::new(2, 28, 0),
        };
        let msg = err.to_string();
        assert!(msg.contains("2.28.0"), "missing detected version: {msg}");
        assert!(msg.contains("3.16.0-rc0"), "missing window floor: {msg}");
        assert!(
            msg.contains("or newer"),
            "unexpected admission ceiling: {msg}"
        );
    }

    #[test]
    fn window_human_tracks_the_admission_floor() {
        assert_eq!(WINDOW_HUMAN, format!("{} or newer", *MIN_SUPPORTED));
    }

    #[test]
    fn band_mismatch_message_contains_versions_and_remediation() {
        let err = VersionError::BandMismatch {
            driver: Version::new(4, 0, 0),
            server: Version::new(3, 14, 0),
            driver_band: 10,
            server_band: 9,
        };
        let msg = err.to_string();
        assert!(msg.contains("4.0.0"), "missing driver version: {msg}");
        assert!(
            msg.contains(&Version::new(3, 14, 0).to_string()),
            "missing server version: {msg}"
        );
        // Remediation must mention the server line.
        assert!(
            msg.contains("3.14"),
            "missing server line in remediation: {msg}"
        );
        // Must not expose bare band numbers as the primary explanation.
        assert!(
            !msg.starts_with("band"),
            "message starts with band number: {msg}"
        );
    }

    #[test]
    fn future_mismatch_does_not_prescribe_an_unavailable_driver() {
        let err = VersionError::BandMismatch {
            driver: Version::new(4, 0, 0),
            server: Version::new(3, 14, 0),
            driver_band: 10,
            server_band: 9,
        };
        let msg = err.to_string();
        assert!(msg.contains("4.0.0") && msg.contains("3.14.0"));
        assert!(!msg.contains("~3.14"), "unsafe driver prescription: {msg}");
        assert!(msg.contains("interpreter") && msg.contains("server"));
    }

    // -- version_endpoint ----------------------------------------------------

    #[test]
    fn endpoint_default_port() {
        assert_eq!(
            version_endpoint("localhost", 8000, false),
            "http://localhost:8000/v1/version"
        );
    }

    #[test]
    fn endpoint_port_override() {
        assert_eq!(
            version_endpoint("localhost", 9090, false),
            "http://localhost:9090/v1/version"
        );
    }

    #[test]
    fn endpoint_https() {
        assert_eq!(
            version_endpoint("db.example.com", 8000, true),
            "https://db.example.com:8000/v1/version"
        );
    }

    #[test]
    fn endpoint_strips_grpc_port() {
        // Typical gRPC address "host:1729" — port discarded, HTTP port used.
        assert_eq!(
            version_endpoint("myhost:1729", 8000, false),
            "http://myhost:8000/v1/version"
        );
    }

    #[test]
    fn endpoint_bare_host() {
        assert_eq!(
            version_endpoint("192.168.1.10", 8000, false),
            "http://192.168.1.10:8000/v1/version"
        );
    }

    #[test]
    fn endpoint_strips_scheme_prefix() {
        assert_eq!(
            version_endpoint("typedb://myhost:1729", 8000, false),
            "http://myhost:8000/v1/version"
        );
    }

    fn spawn_chunked_version_endpoint(chunks: Vec<Vec<u8>>) -> (u16, std::thread::JoinHandle<()>) {
        let listener =
            std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind a local version endpoint");
        let port = listener
            .local_addr()
            .expect("read the local version endpoint address")
            .port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept a version request");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("bound local version request reads");
            let mut request = Vec::with_capacity(1024);
            let mut buffer = [0_u8; 512];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let count = stream.read(&mut buffer).expect("read version request");
                assert_ne!(count, 0, "version request ended before its headers");
                request.extend_from_slice(&buffer[..count]);
                assert!(
                    request.len() <= 16 * 1024,
                    "version request headers exceeded the test ceiling"
                );
            }
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\n\
                      Content-Type: application/json\r\n\
                      Transfer-Encoding: chunked\r\n\
                      Connection: close\r\n\r\n",
                )
                .expect("write version response headers");
            for chunk in chunks {
                write!(stream, "{:x}\r\n", chunk.len()).expect("write chunk length");
                stream.write_all(&chunk).expect("write response chunk");
                stream.write_all(b"\r\n").expect("terminate response chunk");
            }
            stream
                .write_all(b"0\r\n\r\n")
                .expect("terminate chunked response");
        });
        (port, server)
    }

    #[test]
    fn chunked_version_response_within_the_frozen_bound_is_accepted() {
        let body = br#"{"distribution":"TypeDB CE","version":"3.13.6"}"#;
        let chunks = body.chunks(7).map(<[u8]>::to_vec).collect();
        let (port, server) = spawn_chunked_version_endpoint(chunks);

        let version = server_version_plaintext("127.0.0.1:1729", port)
            .expect("a bounded chunked version response is accepted");
        server.join().expect("local version endpoint completes");
        assert_eq!(version, Version::new(3, 13, 6));
    }

    #[test]
    fn oversized_chunked_version_response_is_rejected_at_cap_plus_one() {
        const BODY_SENTINEL: &[u8] = b"private-provider-body-sentinel";
        let mut body = Vec::with_capacity(MAX_VERSION_RESPONSE_BYTES + 1);
        while body.len() <= MAX_VERSION_RESPONSE_BYTES {
            body.extend_from_slice(BODY_SENTINEL);
        }
        body.truncate(MAX_VERSION_RESPONSE_BYTES + 1);
        let chunks = body.chunks(127).map(<[u8]>::to_vec).collect();
        let (port, server) = spawn_chunked_version_endpoint(chunks);

        let error = server_version_plaintext("127.0.0.1:1729", port)
            .expect_err("an oversized chunked response is rejected");
        server.join().expect("local version endpoint completes");
        let message = error.to_string();
        assert!(
            message.contains("4096-byte limit"),
            "bounded failure is stable: {message}"
        );
        assert!(
            !message.contains(std::str::from_utf8(BODY_SENTINEL).unwrap()),
            "response contents must not enter the probe diagnostic: {message}"
        );
    }

    #[test]
    fn version_probe_applies_an_overall_timeout_to_response_reads() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0))
            .expect("bind a stalled local version endpoint");
        let port = listener
            .local_addr()
            .expect("read stalled version endpoint address")
            .port();
        let server = std::thread::spawn(move || {
            let (_stream, _) = listener.accept().expect("accept a stalled version request");
            std::thread::sleep(Duration::from_millis(250));
        });
        let url = format!("http://127.0.0.1:{port}/v1/version");
        let started = std::time::Instant::now();

        let error = server_version_request_with_timeout(ureq::get(&url), Duration::from_millis(25))
            .expect_err("the response read must honor the overall request timeout");
        let elapsed = started.elapsed();
        server
            .join()
            .expect("stalled local version endpoint completes");
        assert!(
            matches!(error, VersionError::Probe(_)),
            "the timeout stays in the stable probe category: {error:?}"
        );
        assert!(
            elapsed < Duration::from_secs(2),
            "the bounded test request did not time out promptly: {elapsed:?}"
        );
    }

    #[test]
    fn plaintext_version_probe_rejects_redirected_authority() {
        let target =
            std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind a redirect target endpoint");
        target
            .set_nonblocking(true)
            .expect("make redirect target observation nonblocking");
        let target_port = target
            .local_addr()
            .expect("read redirect target address")
            .port();
        let redirect = std::net::TcpListener::bind(("127.0.0.1", 0))
            .expect("bind a redirecting version endpoint");
        let redirect_port = redirect
            .local_addr()
            .expect("read redirecting version endpoint address")
            .port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = redirect.accept().expect("accept redirected request");
            let response = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{target_port}/v1/version\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            stream
                .write_all(response.as_bytes())
                .expect("write redirect response");
        });

        let error = server_version_plaintext("127.0.0.1:1729", redirect_port)
            .expect_err("a redirect must not authorize the original provider endpoint");
        server
            .join()
            .expect("redirecting version endpoint completes");
        assert!(
            matches!(error, VersionProbeError::Probe(VersionError::Probe(_))),
            "the redirect stays in the stable probe category: {error:?}"
        );
        assert!(
            matches!(target.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock),
            "the version probe followed a redirect to another authority"
        );
    }

    #[test]
    fn native_roots_keep_usable_certificates_when_other_entries_fail() {
        let valid = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/valid-root.pem");
        let temporary = tempfile::tempdir().expect("create native-root test directory");
        let missing_directory = temporary.path().join("missing");
        let loaded = rustls_native_certs::load_certs_from_paths(
            Some(valid.as_path()),
            Some(missing_directory.as_path()),
        );
        assert!(
            !loaded.certs.is_empty(),
            "fixture must provide a certificate"
        );
        assert!(
            !loaded.errors.is_empty(),
            "missing directory must provide a deterministic load error"
        );

        let roots = native_root_store_from_loaded(loaded)
            .expect("usable roots must survive unrelated load errors");
        assert!(!roots.is_empty());
    }

    #[test]
    fn native_roots_fail_when_no_loaded_certificate_is_usable() {
        let mut loaded = rustls_native_certs::CertificateResult::default();
        loaded
            .certs
            .push(rustls::pki_types::CertificateDer::from(vec![0_u8; 8]));

        assert!(matches!(
            native_root_store_from_loaded(loaded),
            Err(TlsConfigurationError::NativeRootsUnavailable)
        ));
    }

    #[test]
    fn custom_root_validation_reports_stable_pre_io_errors() {
        let missing =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/does-not-exist.pem");
        let missing_error = validate_custom_root_ca(&missing).unwrap_err();
        assert_eq!(
            missing_error.code().as_str(),
            "tls_custom_root_ca_unreadable"
        );
        assert!(matches!(
            missing_error,
            TlsConfigurationError::CustomRootCaUnreadable { path } if path == missing
        ));

        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let directory_error = validate_custom_root_ca(&directory).unwrap_err();
        assert_eq!(
            directory_error.code().as_str(),
            "tls_custom_root_ca_not_file"
        );
        assert!(matches!(
            directory_error,
            TlsConfigurationError::CustomRootCaNotFile { path } if path == directory
        ));

        let invalid =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/invalid-root.pem");
        let invalid_error = validate_custom_root_ca(&invalid).unwrap_err();
        assert_eq!(
            invalid_error.code().as_str(),
            "tls_custom_root_ca_invalid_pem"
        );
        assert!(matches!(
            invalid_error,
            TlsConfigurationError::CustomRootCaInvalidPem { path } if path == invalid
        ));

        // Test thread names are `::`-separated paths, and `:` is not a legal
        // filename character on Windows.
        let discriminator = std::thread::current()
            .name()
            .unwrap_or("test")
            .replace(':', "-");
        let oversized = std::env::temp_dir().join(format!(
            "type-bridge-oversized-root-{}-{discriminator}.pem",
            std::process::id(),
        ));
        let file = std::fs::File::create(&oversized).expect("create oversized root fixture");
        file.set_len(MAX_CUSTOM_ROOT_CA_BYTES + 1)
            .expect("extend oversized root fixture");
        // Close the writable fixture handle before validating: the loader
        // opens the root CA denying concurrent writers, so a live writer
        // handle on Windows is a sharing violation, not a size failure.
        drop(file);
        let oversized_error = validate_custom_root_ca(&oversized).unwrap_err();
        std::fs::remove_file(&oversized).expect("remove oversized root fixture");
        assert_eq!(
            oversized_error.code().as_str(),
            "tls_custom_root_ca_too_large"
        );
        assert!(matches!(
            oversized_error,
            TlsConfigurationError::CustomRootCaTooLarge { path } if path == oversized
        ));
    }

    #[test]
    fn physical_loader_classifies_a_directory_as_not_file() {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .canonicalize()
            .expect("resolve physical crate directory");
        let error = match RetainedCustomRootCa::load(&directory) {
            Ok(_) => panic!("a directory must not load as a root CA"),
            Err(error) => error,
        };
        assert_eq!(error.code().as_str(), "tls_custom_root_ca_not_file");
        assert!(matches!(
            error,
            TlsConfigurationError::CustomRootCaNotFile { path } if path == directory
        ));
    }

    #[test]
    fn custom_root_parser_rejects_junk_and_unknown_pem_sections() {
        let path = Path::new("configured-root.pem");
        let valid = include_bytes!("../tests/fixtures/valid-root.pem");
        let cases = [
            [b"leading junk\n".as_slice(), valid].concat(),
            [valid.as_slice(), b"\ntrailing junk\n"].concat(),
            [
                b"-----BEGIN TYPEBRIDGE UNKNOWN-----\nAA==\n-----END TYPEBRIDGE UNKNOWN-----\n"
                    .as_slice(),
                valid,
            ]
            .concat(),
        ];

        for bytes in cases {
            assert!(matches!(
                parse_custom_root_store(path, &bytes),
                Err(TlsConfigurationError::CustomRootCaInvalidPem { path: rejected })
                    if rejected == path
            ));
        }

        let padded = [b" \t\r\n".as_slice(), valid.as_slice(), b"\n\r\t "].concat();
        assert!(parse_custom_root_store(path, &padded).is_ok());
    }

    #[test]
    fn custom_root_probe_rejects_material_before_network_io() {
        let missing =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/does-not-exist.pem");
        let error = server_version_custom_root_ca(
            "invalid host that must not be contacted",
            8000,
            &missing,
        )
        .unwrap_err();
        assert!(matches!(
            error,
            VersionProbeError::TlsConfiguration(
                TlsConfigurationError::CustomRootCaUnreadable { path }
            ) if path == missing
        ));
    }

    #[test]
    fn retained_custom_root_survives_configured_file_replacement() {
        let sequence = NEXT_TLS_TEMP_DIRECTORY.fetch_add(1, Ordering::Relaxed);
        let directory = std::env::temp_dir().join(format!(
            "type-bridge-core-root-replacement-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir(&directory).expect("create custom-root replacement directory");
        // load() requires an already-physical path; the ambient temp
        // directory may sit behind symlinked components (macOS /var).
        let directory = directory
            .canonicalize()
            .expect("resolve physical replacement directory");
        let configured = directory.join("configured.pem");
        let moved = directory.join("loaded.pem");
        let valid_root = include_bytes!("../tests/fixtures/valid-root.pem");
        std::fs::write(&configured, valid_root).expect("write original custom root");

        let material = RetainedCustomRootCa::load(&configured).expect("load original custom root");
        match std::fs::rename(&configured, &moved) {
            Ok(()) => std::fs::write(&configured, b"replacement is not a certificate\n")
                .expect("install replacement custom root"),
            Err(_) => {
                // Windows pins the source path with no-delete and read-only
                // sharing. Replacement and in-place mutation must both fail.
                assert!(
                    std::fs::write(&configured, b"replacement is not a certificate\n").is_err()
                );
            }
        }

        let driver_bytes = material
            .with_driver_root_path(|path| std::fs::read(path))
            .expect("derive retained driver path")
            .expect("read retained driver path");
        assert_eq!(driver_bytes, valid_root);
        assert_eq!(material.captured_bytes(), valid_root);
        assert!(!material.root_store().is_empty());
        tls_agent(material.root_store()).expect("HTTP TLS lowers captured original roots");

        drop(material);
        std::fs::remove_dir_all(&directory).expect("remove replacement directory");
    }

    #[test]
    fn retained_custom_root_survives_parent_directory_swap() {
        let sequence = NEXT_TLS_TEMP_DIRECTORY.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "type-bridge-core-root-parent-swap-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir(&root).expect("create parent-swap root");
        // load() requires an already-physical path; the ambient temp
        // directory may sit behind symlinked components (macOS /var).
        let root = root
            .canonicalize()
            .expect("resolve physical parent-swap root");
        let configured_parent = root.join("configured-parent");
        let moved_parent = root.join("loaded-parent");
        std::fs::create_dir(&configured_parent).expect("create configured parent");
        let configured = configured_parent.join("root.pem");
        let valid_root = include_bytes!("../tests/fixtures/valid-root.pem");
        std::fs::write(&configured, valid_root).expect("write original custom root");

        let material = RetainedCustomRootCa::load(&configured).expect("load original custom root");
        match std::fs::rename(&configured_parent, &moved_parent) {
            Ok(()) => {
                std::fs::create_dir(&configured_parent).expect("install replacement parent");
                std::fs::write(&configured, b"replacement is not a certificate\n")
                    .expect("install replacement parent custom root");
            }
            Err(_) => {
                // Windows' retained parent directory handle denies the swap.
                assert_eq!(std::fs::read(&configured).unwrap(), valid_root);
            }
        }

        let driver_bytes = material
            .with_driver_root_path(|path| std::fs::read(path))
            .expect("derive retained driver path")
            .expect("read retained driver path");
        assert_eq!(driver_bytes, valid_root);
        assert_eq!(material.captured_bytes(), valid_root);
        assert!(!material.root_store().is_empty());
        tls_agent(material.root_store()).expect("HTTP TLS lowers captured original roots");

        drop(material);
        std::fs::remove_dir_all(&root).expect("remove parent-swap directory");
    }

    #[test]
    fn retained_custom_root_snapshot_survives_in_place_source_overwrite() {
        let sequence = NEXT_TLS_TEMP_DIRECTORY.fetch_add(1, Ordering::Relaxed);
        let directory = std::env::temp_dir().join(format!(
            "type-bridge-core-root-overwrite-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir(&directory).expect("create custom-root overwrite directory");
        // load() requires an already-physical path; the ambient temp
        // directory may sit behind symlinked components (macOS /var).
        let directory = directory
            .canonicalize()
            .expect("resolve physical overwrite directory");
        let configured = directory.join("configured.pem");
        let valid_root = include_bytes!("../tests/fixtures/valid-root.pem");
        std::fs::write(&configured, valid_root).expect("write original custom root");

        let material = RetainedCustomRootCa::load(&configured).expect("load original custom root");
        match std::fs::write(&configured, b"overwritten source is not a certificate\n") {
            Ok(()) => assert_ne!(std::fs::read(&configured).unwrap(), valid_root),
            Err(_) => {
                // Windows' retained source handle denies a writer rather than
                // allowing the source inode to diverge after preparation.
                assert_eq!(std::fs::read(&configured).unwrap(), valid_root);
            }
        }

        let driver_bytes = material
            .with_driver_root_path(|path| std::fs::read(path))
            .expect("derive retained snapshot driver path")
            .expect("read retained snapshot driver path");
        assert_eq!(driver_bytes, valid_root);
        assert_eq!(material.captured_bytes(), valid_root);
        tls_agent(material.root_store()).expect("HTTP TLS lowers captured original roots");

        drop(material);
        std::fs::remove_dir_all(&directory).expect("remove overwrite directory");
    }

    #[cfg(unix)]
    #[test]
    fn named_custom_root_snapshot_path_rereads_independently_of_the_handle() {
        use std::io::Read as _;

        let valid_root = include_bytes!("../tests/fixtures/valid-root.pem");
        let (mut snapshot, snapshot_path) =
            create_named_custom_root_snapshot(Path::new("/configured/root.pem"), valid_root)
                .expect("create named custom-root snapshot");

        // Exhaust the retained handle the way an eager driver read does; a
        // dup-semantics path (macOS /dev/fd) would then read back empty.
        let mut consumed = Vec::new();
        snapshot
            .read_to_end(&mut consumed)
            .expect("consume the retained snapshot handle");
        assert_eq!(consumed, valid_root);
        assert_eq!(
            std::fs::read(&snapshot_path).expect("first independent path read"),
            valid_root
        );
        assert_eq!(
            std::fs::read(&snapshot_path).expect("second independent path read"),
            valid_root
        );

        drop(snapshot);
        std::fs::remove_file(&snapshot_path).expect("remove named snapshot");
        std::fs::remove_dir(snapshot_path.parent().expect("snapshot parent"))
            .expect("remove named snapshot directory");
    }

    #[cfg(unix)]
    #[test]
    fn configured_alias_retains_the_open_target_after_final_name_replacement() {
        use std::os::unix::fs::symlink;

        let sequence = NEXT_TLS_TEMP_DIRECTORY.fetch_add(1, Ordering::Relaxed);
        let directory = std::env::temp_dir().join(format!(
            "type-bridge-core-root-swap-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir(&directory).expect("create custom-root swap directory");
        let configured = directory.join("configured.pem");
        let replacement = directory.join("replacement.pem");
        let valid_root = include_bytes!("../tests/fixtures/valid-root.pem");
        std::fs::write(&configured, valid_root).expect("write initially resolved root");
        std::fs::write(&replacement, b"replacement is not a certificate")
            .expect("write replacement root");
        let material =
            RetainedCustomRootCa::load_configured_alias_with_after_open(&configured, || {
                std::fs::remove_file(&configured).expect("remove root after opening it");
                symlink(&replacement, &configured).expect("replace root name with a symlink");
            })
            .expect("the already-opened CA identity remains authoritative");

        assert_eq!(material.captured_bytes(), valid_root);
        drop(material);
        std::fs::remove_dir_all(&directory).expect("remove custom-root swap directory");
    }

    #[cfg(unix)]
    #[test]
    fn configured_alias_retains_the_open_target_after_parent_replacement() {
        let directory = tempfile::tempdir().expect("create parent-swap test directory");
        let active = directory.path().join("active");
        let retained = directory.path().join("retained");
        std::fs::create_dir(&active).expect("create active CA parent");
        let configured = active.join("root.pem");
        let valid_root = include_bytes!("../tests/fixtures/valid-root.pem");
        std::fs::write(&configured, valid_root).expect("write original root");

        let material =
            RetainedCustomRootCa::load_configured_alias_with_after_open(&configured, || {
                std::fs::rename(&active, &retained).expect("retain opened CA parent");
                std::fs::create_dir(&active).expect("create replacement CA parent");
                std::fs::write(active.join("root.pem"), b"replacement is not a certificate")
                    .expect("write replacement root");
            })
            .expect("the already-opened CA identity remains authoritative");

        assert_eq!(material.captured_bytes(), valid_root);
    }

    #[cfg(unix)]
    #[test]
    fn custom_root_accepts_a_caller_alias_but_reports_the_original_path() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().expect("create parent-symlink test directory");
        let actual_parent = directory.path().join("actual");
        let linked_parent = directory.path().join("linked");
        std::fs::create_dir(&actual_parent).expect("create actual CA parent");
        let configured = linked_parent.join("root.pem");
        std::fs::write(actual_parent.join("root.pem"), b"not a certificate")
            .expect("write invalid CA behind parent symlink");
        symlink(&actual_parent, &linked_parent).expect("create parent symlink");

        let error = RetainedCustomRootCa::load_configured_alias(&configured).unwrap_err();
        assert!(matches!(
            error,
            TlsConfigurationError::CustomRootCaInvalidPem { path } if path == configured
        ));

        std::fs::write(
            actual_parent.join("root.pem"),
            include_bytes!("../tests/fixtures/valid-root.pem"),
        )
        .expect("replace alias target with a valid CA");
        RetainedCustomRootCa::load_configured_alias(&configured)
            .expect("caller path alias resolves once and validates");
    }

    #[cfg(unix)]
    #[test]
    fn physical_custom_root_rejects_symlink_components() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().expect("create physical-path test directory");
        let actual_parent = directory.path().join("actual");
        let linked_parent = directory.path().join("linked");
        std::fs::create_dir(&actual_parent).expect("create actual CA parent");
        let target = actual_parent.join("root.pem");
        std::fs::write(&target, include_bytes!("../tests/fixtures/valid-root.pem"))
            .expect("write physical CA");
        symlink(&actual_parent, &linked_parent).expect("create parent alias");

        let through_parent_alias = linked_parent.join("root.pem");
        assert!(matches!(
            RetainedCustomRootCa::load(&through_parent_alias),
            Err(TlsConfigurationError::CustomRootCaUnreadable { path })
                if path == through_parent_alias
        ));

        let final_alias = actual_parent.join("root-alias.pem");
        symlink(&target, &final_alias).expect("create final-component alias");
        assert!(matches!(
            RetainedCustomRootCa::load(&final_alias),
            Err(TlsConfigurationError::CustomRootCaUnreadable { path }) if path == final_alias
        ));
    }

    #[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd"))]
    #[test]
    fn custom_root_fifo_is_rejected_within_a_bounded_deadline() {
        use std::sync::mpsc::{self, RecvTimeoutError};
        use std::time::Duration;

        let directory = tempfile::tempdir().expect("create FIFO test directory");
        let configured = directory.path().join("root.pem");
        rustix::fs::mkfifoat(
            rustix::fs::CWD,
            configured.as_path(),
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        )
        .expect("create root-CA FIFO");

        let worker_path = configured.clone();
        let (sender, receiver) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let _ = sender.send(validate_custom_root_ca(&worker_path));
        });
        let result = match receiver.recv_timeout(Duration::from_secs(2)) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => {
                // Release an implementation that accidentally performed a
                // blocking FIFO open so the test can join before failing.
                let _writer = std::fs::OpenOptions::new()
                    .write(true)
                    .open(&configured)
                    .expect("open FIFO writer to release blocked reader");
                worker.join().expect("join released FIFO reader");
                panic!("custom-root validation blocked while opening a FIFO");
            }
            Err(RecvTimeoutError::Disconnected) => {
                worker.join().expect("surface FIFO validation panic");
                panic!("FIFO validation worker disconnected without a result");
            }
        };
        worker.join().expect("join FIFO validation worker");

        assert!(matches!(
            result,
            Err(TlsConfigurationError::CustomRootCaNotFile { path }) if path == configured
        ));
    }

    // -- parse_version_response ----------------------------------------------

    #[test]
    fn parse_response_ok() {
        let json = r#"{"distribution":"TypeDB CE","version":"3.13.6"}"#;
        let v = parse_version_response(json).unwrap();
        assert_eq!(v, Version::new(3, 13, 6));
    }

    #[test]
    fn parse_response_missing_version_field() {
        let json = r#"{"distribution":"TypeDB CE"}"#;
        assert!(parse_version_response(json).is_err());
    }

    #[test]
    fn parse_response_invalid_json() {
        assert!(parse_version_response("not json").is_err());
    }

    #[test]
    fn parse_response_bad_version_string() {
        let json = r#"{"version":"latest"}"#;
        assert!(parse_version_response(json).is_err());
    }

    #[test]
    fn parse_response_prerelease() {
        let json = r#"{"distribution":"TypeDB CE","version":"3.16.0-rc0"}"#;
        let v = parse_version_response(json).unwrap();
        assert_eq!(v.to_string(), "3.16.0-rc0");
    }

    // -- feature gate ----------------------------------------------------------

    #[test]
    fn feature_gate_rejects_pre_312_server() {
        let server = Version::new(3, 11, 5);
        let err = check_feature_supported(Feature::SchemaAnnotations, &server).unwrap_err();
        match &err {
            VersionError::FeatureUnsupported {
                feature,
                server,
                required,
                remediation,
            } => {
                assert_eq!(*feature, "schema annotations (@doc/@meta)");
                assert_eq!(*server, Version::new(3, 11, 5));
                assert_eq!(*required, Version::new(3, 12, 0));
                assert_eq!(*remediation, "remove the annotations from the schema");
            }
            other => panic!("expected FeatureUnsupported, got {other:?}"),
        }
        let message = err.to_string();
        assert!(message.contains("3.12"));
        assert!(message.contains(&Version::new(3, 11, 5).to_string()));
        assert!(message.contains("upgrade the server"));
    }

    #[test]
    fn feature_gate_accepts_312_and_newer() {
        assert!(
            check_feature_supported(Feature::SchemaAnnotations, &Version::new(3, 12, 0)).is_ok()
        );
        assert!(
            check_feature_supported(Feature::SchemaAnnotations, &Version::new(3, 12, 7)).is_ok()
        );
        assert!(
            check_feature_supported(Feature::SchemaAnnotations, &Version::new(4, 0, 0)).is_ok()
        );
    }

    #[test]
    fn isset_starts_at_the_315_line() {
        let supported = |version: &str| {
            check_feature_supported(Feature::IsSet, &version.parse::<Version>().unwrap()).is_ok()
        };
        assert!(!supported("3.14.0"));
        assert!(supported("3.15.0-rc0"));
        assert!(supported("3.15.0"));
        assert!(supported("3.16.0-rc0"));
    }
}
